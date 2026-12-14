use bytes::Bytes;
use quinn_proto::{Connection, Dir, StreamId, VarInt};
use std::sync::OnceLock;
use wtransport_proto::{
    bytes::{BufferReader, BufferWriter, BytesWriter},
    datagram::Datagram,
    frame::{Frame, FrameKind},
    headers::Headers,
    ids::{SessionId, StreamId as WtStreamId},
    session::{SessionRequest, SessionResponse},
    settings::Settings,
    stream_header::StreamHeader,
    varint::VarInt as WtVarInt,
};

const MAX_CONNECT_HEADER: usize = 4096;

/// Pre-encoded static HTTP/3 control & response frames shared across all shards.
/// Zero heap allocations per connection for SETTINGS and 200/403/404/429 responses.
pub struct H3Static {
    pub control_settings: Box<[u8]>,
    pub resp_200: Box<[u8]>,
    pub resp_403: Box<[u8]>,
    pub resp_404: Box<[u8]>,
    pub resp_429: Box<[u8]>,
}

impl H3Static {
    pub fn get() -> &'static Self {
        static CACHE: OnceLock<H3Static> = OnceLock::new();
        CACHE.get_or_init(|| {
            let settings = Settings::builder()
                .qpack_max_table_capacity(WtVarInt::from_u32(0))
                .qpack_blocked_streams(WtVarInt::from_u32(0))
                .enable_connect_protocol()
                .enable_webtransport()
                .enable_h3_datagrams()
                .webtransport_max_sessions(WtVarInt::from_u32(1))
                .build();
            let s_frame = settings.generate_frame();
            let s_hdr = StreamHeader::new_control();
            let mut control = vec![0u8; s_hdr.write_size() + s_frame.write_size()];
            let mut w = BufferWriter::new(&mut control);
            s_hdr.write_to_buffer(&mut w).unwrap();
            s_frame.write_to_buffer(&mut w).unwrap();

            let encode_resp = |resp: SessionResponse| -> Box<[u8]> {
                let frame = resp.headers().generate_frame();
                let mut buf = vec![0u8; frame.write_size()];
                let mut w = BufferWriter::new(&mut buf);
                frame.write_to_buffer(&mut w).unwrap();
                buf.into_boxed_slice()
            };

            Self {
                control_settings: control.into_boxed_slice(),
                resp_200: encode_resp(SessionResponse::ok()),
                resp_403: encode_resp(SessionResponse::forbidden()),
                resp_404: encode_resp(SessionResponse::not_found()),
                resp_429: encode_resp(SessionResponse::too_many_requests()),
            }
        })
    }
}

pub enum H3Event {
    SessionRequest {
        origin: String,
        path: String,
    },
    GameStreamOpened,
    Closed,
}

#[derive(Copy, Clone, PartialEq, Eq)]
enum Phase {
    /// Waiting for QUIC handshake completion.
    Handshake,
    /// Sent server SETTINGS, waiting for Extended CONNECT stream & HEADERS.
    AwaitConnect,
    /// CONNECT 200 OK sent, waiting for WebTransport bidi game stream.
    AwaitGameStream,
    /// WebTransport game stream active; raw bytes flow with zero H3 overhead.
    Active,
    /// Rejected or closed.
    Closed,
}

/// Compact per-connection HTTP/3 + WebTransport state (~56 bytes when Active).
pub struct H3Conn {
    phase: Phase,
    connect_stream: Option<StreamId>,
    game_stream: Option<StreamId>,
    session_id: u64,
    game_tx_off: u64,
    game_rx_off: u64,
    // Allocated ONLY during the ~1 ms CONNECT HEADERS parse, freed immediately after.
    connect_buf: Option<Vec<u8>>,
    // Inline stack buffer for the 3-byte WebTransport bidi stream header (0x40 0x41 session_id).
    wt_hdr: [u8; 16],
    wt_hdr_len: u8,
}

impl H3Conn {
    pub fn new() -> Self {
        Self {
            phase: Phase::Handshake,
            connect_stream: None,
            game_stream: None,
            session_id: 0,
            game_tx_off: 0,
            game_rx_off: 0,
            connect_buf: None,
            wt_hdr: [0; 16],
            wt_hdr_len: 0,
        }
    }

    #[inline]
    pub fn game_stream(&self) -> Option<StreamId> {
        if self.phase == Phase::Active {
            self.game_stream
        } else {
            None
        }
    }

    #[inline]
    pub fn game_tx_off(&self) -> u64 {
        self.game_tx_off
    }

    #[inline]
    pub fn game_rx_off(&self) -> u64 {
        self.game_rx_off
    }

    #[inline]
    pub fn session_id(&self) -> u64 {
        self.session_id
    }

    pub fn on_connected(&mut self, conn: &mut Connection) {
        if self.phase != Phase::Handshake {
            return;
        }
        self.phase = Phase::AwaitConnect;
        if let Some(ctrl) = conn.streams().open(Dir::Uni) {
            let _ = conn.send_stream(ctrl).write(&H3Static::get().control_settings);
        }
    }

    pub fn accept_session<FE, FG>(
        &mut self,
        conn: &mut Connection,
        mut on_event: FE,
        mut on_game_data: FG,
    ) where
        FE: FnMut(&mut Self, &mut Connection, H3Event),
        FG: FnMut(&mut Self, &mut Connection, &[u8]),
    {
        if let Some(cs) = self.connect_stream {
            let _ = conn.send_stream(cs).write(&H3Static::get().resp_200);
            self.phase = Phase::AwaitGameStream;
            if let Some(gs) = self.game_stream {
                self.read_game_stream(conn, gs, &mut on_event, &mut on_game_data);
            }
        }
    }

    pub fn reject_session(&mut self, conn: &mut Connection, status: u16) {
        let bytes = match status {
            403 => &H3Static::get().resp_403,
            429 => &H3Static::get().resp_429,
            _ => &H3Static::get().resp_404,
        };
        if let Some(cs) = self.connect_stream {
            let mut s = conn.send_stream(cs);
            let _ = s.write(bytes);
            let _ = s.finish();
        }
        self.phase = Phase::Closed;
    }

    /// Accept any newly opened peer streams and drain readable streams.
    /// Invokes `on_event` for lifecycle transitions and `on_game_data` for raw game bytes.
    pub fn poll_streams<FE, FG>(
        &mut self,
        conn: &mut Connection,
        mut on_event: FE,
        mut on_game_data: FG,
    ) where
        FE: FnMut(&mut Self, &mut Connection, H3Event),
        FG: FnMut(&mut Self, &mut Connection, &[u8]),
    {
        // Accept any new peer unidirectional streams (control / QPACK) — leave open, drain below.
        while let Some(uni_id) = conn.streams().accept(Dir::Uni) {
            self.drain_uni(conn, uni_id);
        }

        // Accept any new peer bidirectional streams (CONNECT or WebTransport game stream).
        while let Some(bi_id) = conn.streams().accept(Dir::Bi) {
            if self.connect_stream.is_none() && self.phase == Phase::AwaitConnect {
                self.connect_stream = Some(bi_id);
                self.read_connect_stream(conn, bi_id, &mut on_event);
            } else if self.game_stream.is_none()
                && matches!(self.phase, Phase::AwaitGameStream | Phase::AwaitConnect)
            {
                // Some clients pipeline opening the WT bidi stream right after CONNECT.
                self.game_stream = Some(bi_id);
                self.read_game_stream(conn, bi_id, &mut on_event, &mut on_game_data);
            } else {
                let _ = conn.recv_stream(bi_id).stop(VarInt::from_u32(0));
            }
        }
    }

    pub fn on_stream_readable<FE, FG>(
        &mut self,
        conn: &mut Connection,
        id: StreamId,
        mut on_event: FE,
        mut on_game_data: FG,
    ) where
        FE: FnMut(&mut Self, &mut Connection, H3Event),
        FG: FnMut(&mut Self, &mut Connection, &[u8]),
    {
        if id.dir() == Dir::Uni {
            self.drain_uni(conn, id);
            return;
        }
        if Some(id) == self.connect_stream {
            self.read_connect_stream(conn, id, &mut on_event);
            return;
        }
        if Some(id) == self.game_stream {
            self.read_game_stream(conn, id, &mut on_event, &mut on_game_data);
        }
    }

    fn drain_uni(&mut self, conn: &mut Connection, id: StreamId) {
        let mut recv = conn.recv_stream(id);
        let Ok(mut chunks) = recv.read(true) else {
            return;
        };
        let mut budget = 4096usize;
        while budget > 0 {
            match chunks.next(budget) {
                Ok(Some(chunk)) => {
                    budget = budget.saturating_sub(chunk.bytes.len());
                }
                _ => break,
            }
        }
        let _ = chunks.finalize();
    }

    fn read_connect_stream<FE>(
        &mut self,
        conn: &mut Connection,
        id: StreamId,
        on_event: &mut FE,
    ) where
        FE: FnMut(&mut Self, &mut Connection, H3Event),
    {
        if self.phase != Phase::AwaitConnect {
            // Session already established: drain capsules / detect close FIN.
            let mut closed = false;
            {
                let mut recv = conn.recv_stream(id);
                match recv.read(true) {
                    Ok(mut chunks) => loop {
                        match chunks.next(1024) {
                            Ok(Some(_)) => {}
                            Ok(None) => {
                                closed = true;
                                break;
                            }
                            Err(_) => break,
                        }
                    },
                    Err(_) => closed = true,
                }
            }
            if closed {
                self.phase = Phase::Closed;
                on_event(self, conn, H3Event::Closed);
            }
            return;
        }

        let mut buf = self.connect_buf.take().unwrap_or_else(|| Vec::with_capacity(256));
        let mut eof = false;
        {
            let mut recv = conn.recv_stream(id);
            match recv.read(true) {
                Ok(mut chunks) => loop {
                    let rem = MAX_CONNECT_HEADER.saturating_sub(buf.len());
                    if rem == 0 {
                        eof = true;
                        break;
                    }
                    match chunks.next(rem) {
                        Ok(Some(chunk)) => buf.extend_from_slice(&chunk.bytes),
                        Ok(None) => {
                            eof = true;
                            break;
                        }
                        Err(_) => break,
                    }
                },
                Err(_) => eof = true,
            }
        }

        let mut parsed_req = None;
        let mut protocol_err = false;
        let mut consumed = 0usize;
        while consumed < buf.len() {
            let mut reader = BufferReader::new(&buf[consumed..]);
            match Frame::read_from_buffer(&mut reader) {
                Ok(Some(frame)) => {
                    consumed += reader.offset();
                    match frame.kind() {
                        FrameKind::Exercise(_) => continue,
                        FrameKind::Headers => {
                            match Headers::with_frame(&frame)
                                .and_then(|h| SessionRequest::try_from(h).map_err(|_| wtransport_proto::error::ErrorCode::Message))
                            {
                                Ok(req) => {
                                    let origin = req.get("origin").unwrap_or("").to_owned();
                                    let path = req.path().trim_start_matches('/').to_owned();
                                    parsed_req = Some((origin, path));
                                    break;
                                }
                                Err(_) => {
                                    protocol_err = true;
                                    break;
                                }
                            }
                        }
                        _ => {
                            protocol_err = true;
                            break;
                        }
                    }
                }
                Ok(None) => break,
                Err(_) => {
                    protocol_err = true;
                    break;
                }
            }
        }

        if protocol_err {
            self.phase = Phase::Closed;
            on_event(self, conn, H3Event::Closed);
            return;
        }

        if let Some((origin, path)) = parsed_req {
            self.session_id = u64::from(id);
            // Free CONNECT buffer immediately; never retain handshake memory.
            drop(buf);
            on_event(self, conn, H3Event::SessionRequest { origin, path });
            return;
        }

        if eof {
            self.phase = Phase::Closed;
            on_event(self, conn, H3Event::Closed);
            return;
        }

        if consumed > 0 {
            buf.drain(..consumed);
        }
        self.connect_buf = Some(buf);
    }

    fn read_game_stream<FE, FG>(
        &mut self,
        conn: &mut Connection,
        id: StreamId,
        on_event: &mut FE,
        on_game_data: &mut FG,
    ) where
        FE: FnMut(&mut Self, &mut Connection, H3Event),
        FG: FnMut(&mut Self, &mut Connection, &[u8]),
    {
        if self.phase == Phase::AwaitGameStream {
            // Read small WT bidi stream header (FrameKind::WebTransport = 0x41 + session_id).
            let mut extra = [0u8; 64];
            let mut extra_len = 0usize;
            let mut closed = false;
            {
                let mut recv = conn.recv_stream(id);
                match recv.read(true) {
                    Ok(mut chunks) => {
                        while (self.wt_hdr_len as usize) < self.wt_hdr.len() {
                            let need = self.wt_hdr.len() - self.wt_hdr_len as usize;
                            match chunks.next(need) {
                                Ok(Some(chunk)) => {
                                    let n = chunk.bytes.len();
                                    self.game_rx_off += n as u64;
                                    self.wt_hdr[self.wt_hdr_len as usize..self.wt_hdr_len as usize + n]
                                        .copy_from_slice(&chunk.bytes);
                                    self.wt_hdr_len += n as u8;
                                    // Check if WT frame header is now complete.
                                    let mut reader = BufferReader::new(&self.wt_hdr[..self.wt_hdr_len as usize]);
                                    match Frame::read_from_buffer(&mut reader) {
                                        Ok(Some(frame)) => {
                                            if let Some(sid) = frame.session_id() {
                                                let expected = SessionId::try_from_session_stream(
                                                    WtStreamId::new(WtVarInt::try_from_u64(self.session_id).unwrap()),
                                                ).ok();
                                                if Some(sid) == expected {
                                                    let consumed = reader.offset();
                                                    let rem = self.wt_hdr_len as usize - consumed;
                                                    if rem > 0 {
                                                        extra[..rem].copy_from_slice(
                                                            &self.wt_hdr[consumed..self.wt_hdr_len as usize],
                                                        );
                                                        extra_len = rem;
                                                    }
                                                    self.wt_hdr_len = 0;
                                                    self.phase = Phase::Active;
                                                    break;
                                                } else {
                                                    closed = true;
                                                    break;
                                                }
                                            } else if matches!(frame.kind(), FrameKind::Exercise(_)) {
                                                let consumed = reader.offset();
                                                let rem = self.wt_hdr_len as usize - consumed;
                                                self.wt_hdr.copy_within(consumed..self.wt_hdr_len as usize, 0);
                                                self.wt_hdr_len = rem as u8;
                                            } else {
                                                closed = true;
                                                break;
                                            }
                                        }
                                        Ok(None) => continue,
                                        Err(_) => {
                                            closed = true;
                                            break;
                                        }
                                    }
                                }
                                Ok(None) => {
                                    closed = true;
                                    break;
                                }
                                Err(_) => break,
                            }
                        }
                    }
                    Err(_) => closed = true,
                }
            }
            if !closed
                && self.phase == Phase::AwaitGameStream
                && self.wt_hdr_len as usize == self.wt_hdr.len()
            {
                closed = true;
            }
            if closed {
                self.phase = Phase::Closed;
                on_event(self, conn, H3Event::Closed);
                return;
            }
            if self.phase == Phase::Active {
                on_event(self, conn, H3Event::GameStreamOpened);
                if extra_len > 0 {
                    on_game_data(self, conn, &extra[..extra_len]);
                }
            } else {
                return;
            }
        }

        if self.phase != Phase::Active {
            return;
        }

        // Fast path: read raw game bytes straight into a stack scratch buffer!
        let mut scratch = [0u8; 256];
        loop {
            let mut n = 0usize;
            let mut closed = false;
            {
                let mut recv = conn.recv_stream(id);
                match recv.read(true) {
                    Ok(mut chunks) => {
                        while n < scratch.len() {
                            match chunks.next(scratch.len() - n) {
                                Ok(Some(chunk)) => {
                                    let len = chunk.bytes.len();
                                    self.game_rx_off += len as u64;
                                    scratch[n..n + len].copy_from_slice(&chunk.bytes);
                                    n += len;
                                }
                                Ok(None) => {
                                    closed = true;
                                    break;
                                }
                                Err(_) => break,
                            }
                        }
                    }
                    Err(_) => closed = true,
                }
            }
            if n > 0 {
                on_game_data(self, conn, &scratch[..n]);
                if self.phase != Phase::Active {
                    return;
                }
            }
            if closed {
                self.phase = Phase::Closed;
                on_event(self, conn, H3Event::Closed);
                return;
            }
            if n < scratch.len() {
                break;
            }
        }
    }

    #[inline]
    pub fn write_game(&mut self, conn: &mut Connection, data: &[u8]) -> bool {
        let Some(id) = self.game_stream() else {
            return false;
        };
        match conn.send_stream(id).write(data) {
            Ok(written) => {
                self.game_tx_off += written as u64;
                written == data.len()
            }
            Err(_) => false,
        }
    }

    pub fn finish_game(&mut self, conn: &mut Connection) {
        if let Some(id) = self.game_stream() {
            let _ = conn.send_stream(id).finish();
        }
    }

    #[inline]
    pub fn send_datagram(&self, conn: &mut Connection, payload: &[u8]) -> bool {
        if self.phase != Phase::Active || payload.len() > 24 {
            return false;
        }
        let Ok(qvar) = WtVarInt::try_from_u64(self.session_id / 4) else {
            return false;
        };
        let mut buf = [0u8; 32];
        let mut w = BufferWriter::new(&mut buf);
        if w.put_varint(qvar).is_err() || w.put_bytes(payload).is_err() {
            return false;
        }
        let len = w.offset();
        conn.datagrams()
            .send(Bytes::copy_from_slice(&buf[..len]), true)
            .is_ok()
    }

    #[inline]
    pub fn recv_datagram(&self, conn: &mut Connection, out: &mut [u8; 32]) -> Option<usize> {
        let raw = conn.datagrams().recv()?;
        let dgram = Datagram::read(&raw).ok()?;
        let expected = self.session_id / 4;
        if dgram.qstream_id().into_varint().into_inner() != expected {
            return None;
        }
        let payload = dgram.payload();
        if payload.len() > out.len() {
            return None;
        }
        out[..payload.len()].copy_from_slice(payload);
        Some(payload.len())
    }
}
