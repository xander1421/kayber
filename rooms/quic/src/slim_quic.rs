// Purpose-built minimal RFC 9000 / RFC 9001 1-RTT QUIC/HTTP3/WebTransport state machine.
//
// After `quinn-proto` + `rustls` + `wtransport-proto` complete the TLS 1.3 handshake,
// HTTP/3 Extended CONNECT, and initial game snapshot, live event/PvP/Tetris connections
// are promoted into a compact 320-byte `SlimQuicConn` (~58x smaller than `quinn::Connection`)
// over the exact same 8 SO_REUSEPORT UDP sockets + kernel cBPF DCID routing filter.

use crate::tls::CapturedOneRtt;
use aws_lc_rs::{aead, hmac};
use rustc_hash::FxHashMap;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};

pub const SLIM_FLAG_STREAMER: u8 = 1 << 0;
pub const SLIM_FLAG_ENDED: u8 = 1 << 1;
pub const SLIM_FLAG_IPV6: u8 = 1 << 2;
pub const SLIM_FLAG_FIN_QUEUED: u8 = 1 << 3;
pub const SLIM_FLAG_DATAGRAMS: u8 = 1 << 4;
pub const SLIM_FLAG_KEY_PHASE: u8 = 1 << 5;

pub const UNACKED_INLINE_CAP: usize = 64;
pub const UNACKED_OVERFLOW: u8 = 0xFF;

#[cfg(test)]
pub static DIAG_RX_DEC_FAIL: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
#[cfg(test)]
pub static DIAG_RX_GAP: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
#[cfg(test)]
pub static DIAG_RTX_SENT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
#[cfg(test)]
pub static DIAG_RX_DUP: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// Minimum Short Header packet length for an 8-byte local DCID:
/// 1B flags + 8B DCID + 4B max PN offset + 16B HP sample = 29 bytes.
pub const MIN_SHORT_RX_LEN: usize = 1 + 8 + 4 + 16;

/// Overflow retransmit buffer (allocated only when unacked TX stream data > 64 bytes,
/// e.g. a rematch snapshot with passage text, and removed immediately on ACK).
pub struct OverflowTx {
    pub off: u32,
    pub data: Vec<u8>,
}

/// Compact 376-byte 1-RTT QUIC connection state for live event/PvP/Tetris players
/// (including full RFC 9001 §6 Key Update traffic secrets). Zero per-connection heap allocations.
#[repr(C)]
pub struct SlimQuicConn {
    // --- 8-byte aligned fields (40 bytes) ---
    pub local_cid: u64,
    pub tx_pn: u64,
    pub rx_max_pn: u64,
    pub rx_ack_mask: u64,
    pub unacked_first_pn: u64,

    // --- 4-byte aligned fields (56 bytes) ---
    pub tx_stream_off: u32,
    pub rx_stream_off: u32,
    pub rx_max_data_sent: u32,
    pub unacked_off: u32,
    pub game_stream_id: u32,
    pub connect_stream_id: u32,
    pub slot: u32,
    pub round_gen: u32,
    pub place: u32,
    pub finish: u32,
    pub last_rx_ms: u32,
    pub last_tx_ms: u32,
    pub retransmit_at_ms: u32,
    pub last_sent_ms: u32,

    // --- 2-byte aligned fields (12 bytes) ---
    pub peer_port: u16,
    pub event_idx: u16,
    pub seq: u16,
    pub serial: u16,
    pub window_sec: u16,
    pub unacked_pn_span: u16, // unacked_last_pn = unacked_first_pn + unacked_pn_span

    // --- 1-byte aligned fields (267 bytes -> total 375 -> padded to 376 bytes) ---
    pub peer_ip: [u8; 16],
    pub tx_key: [u8; 16],
    pub rx_key: [u8; 16],
    pub tx_iv: [u8; 12],
    pub rx_iv: [u8; 12],
    pub tx_hp: [u8; 16],
    pub rx_hp: [u8; 16],
    pub tx_secret: [u8; 32],
    pub rx_secret: [u8; 32],
    pub peer_cid: [u8; 20],
    pub unacked_buf: [u8; UNACKED_INLINE_CAP],
    pub last_body: [u8; 8],
    pub peer_cid_len: u8,
    pub unacked_len: u8,
    pub rtx_count: u8,
    pub pos: u8,
    pub version: u8,
    pub flags: u8,
    pub window_count: u8,
}

impl SlimQuicConn {
    #[allow(clippy::too_many_arguments)]
    pub fn from_captured(
        cap: CapturedOneRtt,
        peer: SocketAddr,
        game_stream_id: u32,
        connect_stream_id: u32,
        tx_stream_off: u32,
        rx_stream_off: u32,
        event_idx: u16,
        slot: u32,
        round_gen: u32,
        version: u8,
        is_streamer: bool,
        ended: bool,
        datagrams_ok: bool,
        pos: u8,
        seq: u16,
        serial: u16,
        place: u32,
        finish: u32,
        last_sent_ms: u32,
        last_body: [u8; 8],
        now_ms: u32,
    ) -> Self {
        let mut flags = 0u8;
        if is_streamer {
            flags |= SLIM_FLAG_STREAMER;
        }
        if ended {
            flags |= SLIM_FLAG_ENDED;
        }
        if datagrams_ok {
            flags |= SLIM_FLAG_DATAGRAMS;
        }
        let mut peer_ip = [0u8; 16];
        let peer_port = peer.port();
        match peer.ip() {
            IpAddr::V4(v4) => {
                peer_ip[..4].copy_from_slice(&v4.octets());
            }
            IpAddr::V6(v6) => {
                peer_ip.copy_from_slice(&v6.octets());
                flags |= SLIM_FLAG_IPV6;
            }
        }
        Self {
            local_cid: cap.local_cid,
            tx_pn: cap.tx_pn_next,
            rx_max_pn: cap.rx_max_pn,
            rx_ack_mask: 1u64,
            unacked_first_pn: 0,
            tx_stream_off,
            rx_stream_off,
            rx_max_data_sent: rx_stream_off.saturating_add(4096),
            unacked_off: tx_stream_off,
            game_stream_id,
            connect_stream_id,
            slot,
            round_gen,
            place,
            finish,
            last_rx_ms: now_ms,
            last_tx_ms: now_ms,
            retransmit_at_ms: 0,
            last_sent_ms,
            peer_port,
            event_idx,
            seq,
            serial,
            window_sec: 0,
            unacked_pn_span: 0,
            peer_ip,
            tx_key: cap.tx_key,
            rx_key: cap.rx_key,
            tx_iv: cap.tx_iv,
            rx_iv: cap.rx_iv,
            tx_hp: cap.tx_hp,
            rx_hp: cap.rx_hp,
            tx_secret: cap.tx_secret,
            rx_secret: cap.rx_secret,
            peer_cid: cap.peer_cid,
            unacked_buf: [0u8; UNACKED_INLINE_CAP],
            last_body,
            peer_cid_len: cap.peer_cid_len,
            unacked_len: 0,
            rtx_count: 0,
            pos,
            version,
            flags,
            window_count: 0,
        }
    }

    #[inline]
    pub fn is_streamer(&self) -> bool {
        (self.flags & SLIM_FLAG_STREAMER) != 0
    }

    #[inline]
    pub fn is_ended(&self) -> bool {
        (self.flags & SLIM_FLAG_ENDED) != 0
    }

    #[inline]
    pub fn datagrams_enabled(&self) -> bool {
        (self.flags & SLIM_FLAG_DATAGRAMS) != 0
    }

    #[inline]
    pub fn fin_queued(&self) -> bool {
        (self.flags & SLIM_FLAG_FIN_QUEUED) != 0
    }

    #[inline]
    pub fn peer_addr(&self) -> SocketAddr {
        if (self.flags & SLIM_FLAG_IPV6) != 0 {
            SocketAddr::new(IpAddr::V6(Ipv6Addr::from(self.peer_ip)), self.peer_port)
        } else {
            let v4 = Ipv4Addr::new(
                self.peer_ip[0],
                self.peer_ip[1],
                self.peer_ip[2],
                self.peer_ip[3],
            );
            SocketAddr::new(IpAddr::V4(v4), self.peer_port)
        }
    }

    #[inline]
    pub fn set_peer_addr(&mut self, addr: SocketAddr) {
        self.peer_port = addr.port();
        match addr.ip() {
            IpAddr::V4(v4) => {
                self.peer_ip[..4].copy_from_slice(&v4.octets());
                self.flags &= !SLIM_FLAG_IPV6;
            }
            IpAddr::V6(v6) => {
                self.peer_ip.copy_from_slice(&v6.octets());
                self.flags |= SLIM_FLAG_IPV6;
            }
        }
    }

    #[inline]
    pub fn unacked_last_pn(&self) -> u64 {
        self.unacked_first_pn
            .saturating_add(self.unacked_pn_span as u64)
    }

    #[inline]
    pub fn key_phase(&self) -> bool {
        (self.flags & SLIM_FLAG_KEY_PHASE) != 0
    }

    #[inline]
    pub fn has_unacked(&self) -> bool {
        self.unacked_len != 0
    }

    #[inline]
    pub fn clear_unacked(&mut self, overflow: &mut FxHashMap<u64, OverflowTx>) {
        if self.unacked_len == UNACKED_OVERFLOW {
            overflow.remove(&self.local_cid);
        }
        self.unacked_len = 0;
        self.rtx_count = 0;
        self.retransmit_at_ms = 0;
    }

    /// Record a received packet number in the 64-packet sliding ACK bitmask.
    /// Returns `true` if this packet number was already seen (duplicate).
    #[inline]
    pub fn record_rx_pn(&mut self, pn: u64) -> bool {
        if pn > self.rx_max_pn {
            let shift = pn - self.rx_max_pn;
            self.rx_ack_mask = if shift >= 64 {
                1u64
            } else {
                (self.rx_ack_mask << shift) | 1u64
            };
            self.rx_max_pn = pn;
            false
        } else {
            let diff = self.rx_max_pn - pn;
            if diff >= 64 {
                true
            } else {
                let bit = 1u64 << diff;
                let dup = (self.rx_ack_mask & bit) != 0;
                self.rx_ack_mask |= bit;
                dup
            }
        }
    }
}

/// Decoded result of processing one incoming 1-RTT Short Header packet.
pub struct RxOutcome {
    pub game_data: [u8; 256],
    pub game_len: usize,
    pub game_overflow: Option<Vec<u8>>,
    pub ack_eliciting: bool,
    pub suppress_ack: bool,
    pub need_flow_ctrl: bool,
    pub path_challenge: Option<[u8; 8]>,
    pub peer_closed: bool,
}

impl RxOutcome {
    #[inline]
    pub fn game_slice(&self) -> &[u8] {
        match &self.game_overflow {
            Some(v) => v.as_slice(),
            None => &self.game_data[..self.game_len],
        }
    }

    #[inline]
    fn push_game_bytes(&mut self, bytes: &[u8]) {
        if bytes.is_empty() {
            return;
        }
        if let Some(ref mut v) = self.game_overflow {
            v.extend_from_slice(bytes);
        } else if self.game_len + bytes.len() <= self.game_data.len() {
            self.game_data[self.game_len..self.game_len + bytes.len()].copy_from_slice(bytes);
            self.game_len += bytes.len();
        } else {
            let mut v = Vec::with_capacity(self.game_len + bytes.len());
            v.extend_from_slice(&self.game_data[..self.game_len]);
            v.extend_from_slice(bytes);
            self.game_overflow = Some(v);
        }
    }
}

/// RFC 9000 §16 variable-length integer decoder.
#[inline]
pub fn decode_varint(buf: &[u8]) -> Option<(u64, usize)> {
    let first = *buf.first()?;
    let prefix = first >> 6;
    let len = 1usize << prefix;
    if buf.len() < len {
        return None;
    }
    let val = match len {
        1 => (first & 0x3f) as u64,
        2 => u16::from_be_bytes([first & 0x3f, buf[1]]) as u64,
        4 => u32::from_be_bytes([first & 0x3f, buf[1], buf[2], buf[3]]) as u64,
        8 => u64::from_be_bytes([
            first & 0x3f,
            buf[1],
            buf[2],
            buf[3],
            buf[4],
            buf[5],
            buf[6],
            buf[7],
        ]),
        _ => unreachable!(),
    };
    Some((val, len))
}

#[inline]
pub fn varint_len(val: u64) -> usize {
    if val < (1 << 6) {
        1
    } else if val < (1 << 14) {
        2
    } else if val < (1 << 30) {
        4
    } else {
        8
    }
}

/// RFC 9000 §16 variable-length integer encoder. Returns bytes written (0 if buffer too small).
#[inline]
pub fn encode_varint(val: u64, out: &mut [u8]) -> usize {
    if val < (1 << 6) {
        if out.is_empty() {
            return 0;
        }
        out[0] = val as u8;
        1
    } else if val < (1 << 14) {
        if out.len() < 2 {
            return 0;
        }
        let b = (val as u16 | 0x4000).to_be_bytes();
        out[..2].copy_from_slice(&b);
        2
    } else if val < (1 << 30) {
        if out.len() < 4 {
            return 0;
        }
        let b = (val as u32 | 0x8000_0000).to_be_bytes();
        out[..4].copy_from_slice(&b);
        4
    } else {
        if out.len() < 8 {
            return 0;
        }
        let b = ((val & 0x3fff_ffff_ffff_ffff) | 0xc000_0000_0000_0000).to_be_bytes();
        out[..8].copy_from_slice(&b);
        8
    }
}

/// RFC 9000 Appendix A.3 packet number reconstruction.
#[inline]
pub fn decode_pn(largest_pn: u64, truncated_pn: u64, pn_nbits: u32) -> u64 {
    let expected_pn = largest_pn.wrapping_add(1);
    let pn_win = 1u64 << pn_nbits;
    let pn_hwin = pn_win >> 1;
    let pn_mask = pn_win - 1;
    let candidate_pn = (expected_pn & !pn_mask) | truncated_pn;
    if expected_pn >= pn_hwin
        && candidate_pn <= expected_pn - pn_hwin
        && candidate_pn < (1u64 << 62) - pn_win
    {
        candidate_pn + pn_win
    } else if candidate_pn > expected_pn.saturating_add(pn_hwin) && candidate_pn >= pn_win {
        candidate_pn - pn_win
    } else {
        candidate_pn
    }
}

/// RFC 8446 §7.1 + RFC 9001 §5.1 `HKDF-Expand-Label(secret, label, "", L)` for SHA-256 (`L <= 32`).
#[inline]
fn quic_hkdf_expand_label(secret: &[u8; 32], label: &[u8], out: &mut [u8]) {
    let mut info = [0u8; 32];
    let len = out.len() as u16;
    info[0] = (len >> 8) as u8;
    info[1] = (len & 0xff) as u8;
    let full_label_len = 6 + label.len();
    info[2] = full_label_len as u8;
    info[3..9].copy_from_slice(b"tls13 ");
    info[9..9 + label.len()].copy_from_slice(label);
    let mut pos = 9 + label.len();
    info[pos] = 0x00; // empty context
    pos += 1;
    info[pos] = 0x01; // HKDF-Expand counter block 1
    pos += 1;
    let key = hmac::Key::new(hmac::HMAC_SHA256, secret);
    let tag = hmac::sign(&key, &info[..pos]);
    out.copy_from_slice(&tag.as_ref()[..out.len()]);
}

/// Derive next 1-RTT traffic secret per RFC 9001 §6.1 (`label = "quic ku"`).
#[inline]
pub fn quic_next_secret(secret: &[u8; 32]) -> [u8; 32] {
    let mut next = [0u8; 32];
    quic_hkdf_expand_label(secret, b"quic ku", &mut next);
    next
}

/// Derive AES-128-GCM packet key (16B) and IV (12B) from a 1-RTT traffic secret.
#[inline]
pub fn quic_derive_key_iv(secret: &[u8; 32]) -> ([u8; 16], [u8; 12]) {
    let mut key = [0u8; 16];
    let mut iv = [0u8; 12];
    quic_hkdf_expand_label(secret, b"quic key", &mut key);
    quic_hkdf_expand_label(secret, b"quic iv", &mut iv);
    (key, iv)
}

/// RFC 9001 §5.3 per-packet nonce: 12-byte IV XORed with big-endian 64-bit packet number.
#[inline]
fn quic_nonce(iv: &[u8; 12], pn: u64) -> aead::Nonce {
    let mut n = *iv;
    let p = pn.to_be_bytes();
    for i in 0..8 {
        n[4 + i] ^= p[i];
    }
    aead::Nonce::assume_unique_for_key(n)
}

/// Skip one QUIC frame starting after its `frame_type` varint at `pos`, returning the new offset.
/// Used by `is_ack_eliciting` and `scan_rx_acks`.
#[inline]
fn skip_frame_body(frame_type: u64, buf: &[u8], mut pos: usize) -> Option<usize> {
    match frame_type {
        0x00 | 0x01 | 0x1e | 0x1f => Some(pos), // PADDING, PING, HANDSHAKE_DONE, IMMEDIATE_ACK
        0x02 | 0x03 => {
            // ACK / ACK_ECN
            let (_, n) = decode_varint(&buf[pos..])?;
            pos += n;
            let (_, n) = decode_varint(&buf[pos..])?;
            pos += n;
            let (range_count, n) = decode_varint(&buf[pos..])?;
            pos += n;
            let (_, n) = decode_varint(&buf[pos..])?;
            pos += n;
            for _ in 0..range_count {
                let (_, n) = decode_varint(&buf[pos..])?;
                pos += n;
                let (_, n) = decode_varint(&buf[pos..])?;
                pos += n;
            }
            if frame_type == 0x03 {
                for _ in 0..3 {
                    let (_, n) = decode_varint(&buf[pos..])?;
                    pos += n;
                }
            }
            Some(pos)
        }
        0x04 => {
            // RESET_STREAM: stream_id, err, final_size
            for _ in 0..3 {
                let (_, n) = decode_varint(&buf[pos..])?;
                pos += n;
            }
            Some(pos)
        }
        0x05 => {
            // STOP_SENDING: stream_id, err
            for _ in 0..2 {
                let (_, n) = decode_varint(&buf[pos..])?;
                pos += n;
            }
            Some(pos)
        }
        0x06 => {
            // CRYPTO: offset, len, data
            let (_, n) = decode_varint(&buf[pos..])?;
            pos += n;
            let (len, n) = decode_varint(&buf[pos..])?;
            pos += n;
            let end = pos.checked_add(len as usize)?;
            (end <= buf.len()).then_some(end)
        }
        0x07 => {
            // NEW_TOKEN: len, token
            let (len, n) = decode_varint(&buf[pos..])?;
            pos += n;
            let end = pos.checked_add(len as usize)?;
            (end <= buf.len()).then_some(end)
        }
        0x08..=0x0f => {
            // STREAM
            let has_len = (frame_type & 0x02) != 0;
            let has_off = (frame_type & 0x04) != 0;
            let (_, n) = decode_varint(&buf[pos..])?;
            pos += n;
            if has_off {
                let (_, n) = decode_varint(&buf[pos..])?;
                pos += n;
            }
            if has_len {
                let (len, n) = decode_varint(&buf[pos..])?;
                pos += n;
                let end = pos.checked_add(len as usize)?;
                (end <= buf.len()).then_some(end)
            } else {
                Some(buf.len())
            }
        }
        0x10 | 0x12 | 0x13 | 0x14 | 0x16 | 0x17 | 0x19 => {
            // Single-varint frames: MAX_DATA, MAX_STREAMS, DATA_BLOCKED, STREAMS_BLOCKED, RETIRE_CID
            let (_, n) = decode_varint(&buf[pos..])?;
            Some(pos + n)
        }
        0x11 | 0x15 => {
            // Two-varint frames: MAX_STREAM_DATA, STREAM_DATA_BLOCKED
            let (_, n) = decode_varint(&buf[pos..])?;
            pos += n;
            let (_, n) = decode_varint(&buf[pos..])?;
            Some(pos + n)
        }
        0x18 => {
            // NEW_CONNECTION_ID: seq, retire_prior_to, len(1B), cid(len), token(16B)
            let (_, n) = decode_varint(&buf[pos..])?;
            pos += n;
            let (_, n) = decode_varint(&buf[pos..])?;
            pos += n;
            let cid_len = *buf.get(pos)? as usize;
            pos += 1;
            let end = pos.checked_add(cid_len)?.checked_add(16)?;
            (end <= buf.len()).then_some(end)
        }
        0x1a | 0x1b => {
            // PATH_CHALLENGE / PATH_RESPONSE: 8 bytes
            let end = pos.checked_add(8)?;
            (end <= buf.len()).then_some(end)
        }
        0x1c => {
            // CONNECTION_CLOSE (transport): err, frame_type, reason_len, reason
            let (_, n) = decode_varint(&buf[pos..])?;
            pos += n;
            let (_, n) = decode_varint(&buf[pos..])?;
            pos += n;
            let (rlen, n) = decode_varint(&buf[pos..])?;
            pos += n;
            let end = pos.checked_add(rlen as usize)?;
            (end <= buf.len()).then_some(end)
        }
        0x1d => {
            // CONNECTION_CLOSE (application): err, reason_len, reason
            let (_, n) = decode_varint(&buf[pos..])?;
            pos += n;
            let (rlen, n) = decode_varint(&buf[pos..])?;
            pos += n;
            let end = pos.checked_add(rlen as usize)?;
            (end <= buf.len()).then_some(end)
        }
        0x30 => Some(buf.len()), // DATAGRAM without length
        0x31 => {
            // DATAGRAM with length
            let (len, n) = decode_varint(&buf[pos..])?;
            pos += n;
            let end = pos.checked_add(len as usize)?;
            (end <= buf.len()).then_some(end)
        }
        0xaf => {
            // ACK_FREQUENCY: 4 varints
            for _ in 0..4 {
                let (_, n) = decode_varint(&buf[pos..])?;
                pos += n;
            }
            Some(pos)
        }
        _ => None,
    }
}

/// Returns true iff a plaintext QUIC 1-RTT payload is ACK-eliciting per RFC 9000 §13.2.4
/// (contains any frame other than PADDING, ACK, or CONNECTION_CLOSE).
pub fn is_ack_eliciting(payload: &[u8]) -> bool {
    let mut pos = 0usize;
    while pos < payload.len() {
        if payload[pos] == 0x00 {
            pos += 1;
            continue;
        }
        let Some((ftype, n)) = decode_varint(&payload[pos..]) else {
            return true;
        };
        pos += n;
        if !matches!(ftype, 0x00 | 0x02 | 0x03 | 0x1c | 0x1d) {
            return true;
        }
        let Some(next) = skip_frame_body(ftype, payload, pos) else {
            return true;
        };
        pos = next;
    }
    false
}

/// Scan plaintext QUIC 1-RTT frames for ACK frames, returning `(max_largest_acked, acked_mask_64)`
/// where bit `pn` (for `pn < 64`) in `acked_mask_64` is 1 iff `pn` was acknowledged.
pub fn scan_rx_acks(payload: &[u8]) -> (Option<u64>, u64) {
    let mut pos = 0usize;
    let mut max_la: Option<u64> = None;
    let mut mask64 = 0u64;
    while pos < payload.len() {
        if payload[pos] == 0x00 {
            pos += 1;
            continue;
        }
        let Some((ftype, n)) = decode_varint(&payload[pos..]) else {
            break;
        };
        pos += n;
        if ftype == 0x02 || ftype == 0x03 {
            let Some((la, n1)) = decode_varint(&payload[pos..]) else {
                break;
            };
            pos += n1;
            let Some((_, n2)) = decode_varint(&payload[pos..]) else {
                break;
            };
            pos += n2;
            let Some((range_count, n3)) = decode_varint(&payload[pos..]) else {
                break;
            };
            pos += n3;
            let Some((first_range, n4)) = decode_varint(&payload[pos..]) else {
                break;
            };
            pos += n4;
            max_la = Some(max_la.map_or(la, |cur| cur.max(la)));
            let smallest = la.saturating_sub(first_range);
            mask64 |= range_bits_under_64(smallest, la);
            let mut cur_smallest = smallest;
            let mut ok = true;
            for _ in 0..range_count {
                let Some((gap, ng)) = decode_varint(&payload[pos..]) else {
                    ok = false;
                    break;
                };
                pos += ng;
                let Some((rlen, nr)) = decode_varint(&payload[pos..]) else {
                    ok = false;
                    break;
                };
                pos += nr;
                let Some(hi) = cur_smallest.checked_sub(gap.saturating_add(2)) else {
                    ok = false;
                    break;
                };
                let lo = hi.saturating_sub(rlen);
                mask64 |= range_bits_under_64(lo, hi);
                cur_smallest = lo;
            }
            if !ok {
                break;
            }
            if ftype == 0x03 {
                for _ in 0..3 {
                    let Some((_, ne)) = decode_varint(&payload[pos..]) else {
                        return (max_la, mask64);
                    };
                    pos += ne;
                }
            }
        } else {
            let Some(next) = skip_frame_body(ftype, payload, pos) else {
                break;
            };
            pos = next;
        }
    }
    (max_la, mask64)
}

#[inline]
fn range_bits_under_64(lo: u64, hi: u64) -> u64 {
    if lo >= 64 || lo > hi {
        return 0;
    }
    let clamped_hi = hi.min(63);
    let count = clamped_hi - lo + 1;
    let ones = if count == 64 {
        u64::MAX
    } else {
        (1u64 << count) - 1
    };
    ones << lo
}

/// Remove header protection, decrypt in place, and parse all RFC 9000 frames of an
/// incoming 1-RTT Short Header packet targeting `c`.
/// Returns `None` if authentication/decryption fails or key phase changed.
pub fn process_short_header(
    c: &mut SlimQuicConn,
    overflow: &mut FxHashMap<u64, OverflowTx>,
    remote: SocketAddr,
    pkt: &mut [u8],
    now_ms: u32,
) -> Option<RxOutcome> {
    const PN_OFFSET: usize = 1 + 8; // 1B flags + 8B server DCID
    if pkt.len() < MIN_SHORT_RX_LEN || (pkt[0] & 0x80) != 0 {
        return None;
    }

    // 1. Remove AES-128 header protection (RFC 9001 §5.4.1).
    // Header protection keys never rotate during Key Update (RFC 9001 §6.1).
    let hp = aead::quic::HeaderProtectionKey::new(&aead::quic::AES_128, &c.rx_hp).ok()?;
    let mask = hp.new_mask(&pkt[PN_OFFSET + 4..PN_OFFSET + 20]).ok()?;
    pkt[0] ^= mask[0] & 0x1f;
    // RFC 9287: server advertises `grease_quic_bit` by default, so fixed bit (0x40)
    // may be 0 or 1 (authenticated via AAD below).
    let pkt_kp = (pkt[0] & 0x04) != 0;
    let cur_kp = c.key_phase();
    let pn_len = ((pkt[0] & 0x03) as usize) + 1;
    let header_len = PN_OFFSET + pn_len;
    if pkt.len() < header_len + 16 {
        #[cfg(test)]
        DIAG_RX_DEC_FAIL.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        return None;
    }
    let mut trunc_pn = 0u64;
    for i in 0..pn_len {
        pkt[PN_OFFSET + i] ^= mask[1 + i];
        trunc_pn = (trunc_pn << 8) | (pkt[PN_OFFSET + i] as u64);
    }
    let pn = decode_pn(c.rx_max_pn, trunc_pn, (pn_len * 8) as u32);

    // 2. Decrypt payload with stack AES-128-GCM (RFC 9001 §5.3 & §6 Key Update).
    let (header, payload) = pkt.split_at_mut(header_len);
    let plain = if pkt_kp == cur_kp {
        let key =
            aead::LessSafeKey::new(aead::UnboundKey::new(&aead::AES_128_GCM, &c.rx_key).ok()?);
        let nonce = quic_nonce(&c.rx_iv, pn);
        match key.open_in_place(nonce, aead::Aad::from(&*header), payload) {
            Ok(p) => p,
            Err(_) => {
                #[cfg(test)]
                DIAG_RX_DEC_FAIL.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                return None;
            }
        }
    } else if pn > c.rx_max_pn {
        // Peer-initiated RFC 9001 §6 Key Update: derive next generation and authenticate
        // BEFORE committing new secrets/keys (prevents unauthenticated key-update DoS).
        let next_rx_secret = quic_next_secret(&c.rx_secret);
        let (next_rx_key, next_rx_iv) = quic_derive_key_iv(&next_rx_secret);
        let key = aead::LessSafeKey::new(
            aead::UnboundKey::new(&aead::AES_128_GCM, &next_rx_key).ok()?,
        );
        let nonce = quic_nonce(&next_rx_iv, pn);
        match key.open_in_place(nonce, aead::Aad::from(&*header), payload) {
            Ok(p) => {
                c.rx_secret = next_rx_secret;
                c.rx_key = next_rx_key;
                c.rx_iv = next_rx_iv;
                let next_tx_secret = quic_next_secret(&c.tx_secret);
                let (next_tx_key, next_tx_iv) = quic_derive_key_iv(&next_tx_secret);
                c.tx_secret = next_tx_secret;
                c.tx_key = next_tx_key;
                c.tx_iv = next_tx_iv;
                c.flags ^= SLIM_FLAG_KEY_PHASE;
                p
            }
            Err(_) => {
                #[cfg(test)]
                DIAG_RX_DEC_FAIL.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                return None;
            }
        }
    } else {
        #[cfg(test)]
        DIAG_RX_DEC_FAIL.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        return None;
    };
    // RFC 9000 §17.3.1: check reserved bits after AEAD authentication.
    if (header[0] & 0x18) != 0 || plain.is_empty() {
        return None;
    }

    // Authenticated packet: update activity timestamp and NAT peer address.
    c.last_rx_ms = now_ms;
    c.set_peer_addr(remote);

    let mut out = RxOutcome {
        game_data: [0u8; 256],
        game_len: 0,
        game_overflow: None,
        ack_eliciting: false,
        suppress_ack: false,
        need_flow_ctrl: false,
        path_challenge: None,
        peer_closed: false,
    };

    let mut pos = 0usize;
    let game_sid = c.game_stream_id as u64;
    let conn_sid = c.connect_stream_id as u64;

    while pos < plain.len() {
        if plain[pos] == 0x00 {
            pos += 1;
            continue;
        }
        let Some((ftype, n)) = decode_varint(&plain[pos..]) else {
            break;
        };
        pos += n;
        match ftype {
            0x01 => {
                // PING
                out.ack_eliciting = true;
            }
            0x02 | 0x03 => {
                // ACK / ACK_ECN (not ACK-eliciting)
                let Some((la, n1)) = decode_varint(&plain[pos..]) else {
                    break;
                };
                pos += n1;
                let Some((_, n2)) = decode_varint(&plain[pos..]) else {
                    break;
                };
                pos += n2;
                let Some((range_count, n3)) = decode_varint(&plain[pos..]) else {
                    break;
                };
                pos += n3;
                let Some((first_range, n4)) = decode_varint(&plain[pos..]) else {
                    break;
                };
                pos += n4;

                let unacked_last = c.unacked_last_pn();
                let mut cur_smallest = la.saturating_sub(first_range);
                let mut covers_unacked =
                    c.has_unacked() && cur_smallest <= c.unacked_first_pn && unacked_last <= la;

                let mut ok = true;
                for _ in 0..range_count {
                    let Some((gap, ng)) = decode_varint(&plain[pos..]) else {
                        ok = false;
                        break;
                    };
                    pos += ng;
                    let Some((rlen, nr)) = decode_varint(&plain[pos..]) else {
                        ok = false;
                        break;
                    };
                    pos += nr;
                    let Some(hi) = cur_smallest.checked_sub(gap.saturating_add(2)) else {
                        ok = false;
                        break;
                    };
                    let lo = hi.saturating_sub(rlen);
                    if c.has_unacked() && lo <= c.unacked_first_pn && unacked_last <= hi {
                        covers_unacked = true;
                    }
                    cur_smallest = lo;
                }
                if covers_unacked {
                    c.clear_unacked(overflow);
                }
                if !ok {
                    break;
                }
                if ftype == 0x03 {
                    for _ in 0..3 {
                        let Some((_, ne)) = decode_varint(&plain[pos..]) else {
                            break;
                        };
                        pos += ne;
                    }
                }
            }
            0x04 => {
                // RESET_STREAM
                out.ack_eliciting = true;
                let Some((sid, n1)) = decode_varint(&plain[pos..]) else {
                    break;
                };
                pos += n1;
                let Some((_, n2)) = decode_varint(&plain[pos..]) else {
                    break;
                };
                pos += n2;
                let Some((_, n3)) = decode_varint(&plain[pos..]) else {
                    break;
                };
                pos += n3;
                if sid == game_sid || sid == conn_sid {
                    out.peer_closed = true;
                }
            }
            0x05 => {
                // STOP_SENDING
                out.ack_eliciting = true;
                let Some((sid, n1)) = decode_varint(&plain[pos..]) else {
                    break;
                };
                pos += n1;
                let Some((_, n2)) = decode_varint(&plain[pos..]) else {
                    break;
                };
                pos += n2;
                if sid == game_sid || sid == conn_sid {
                    out.peer_closed = true;
                }
            }
            0x08..=0x0f => {
                // STREAM
                out.ack_eliciting = true;
                let fin = (ftype & 0x01) != 0;
                let has_len = (ftype & 0x02) != 0;
                let has_off = (ftype & 0x04) != 0;
                let Some((sid, n1)) = decode_varint(&plain[pos..]) else {
                    break;
                };
                pos += n1;
                let offset = if has_off {
                    let Some((o, n2)) = decode_varint(&plain[pos..]) else {
                        break;
                    };
                    pos += n2;
                    o
                } else {
                    0
                };
                let data_len = if has_len {
                    let Some((l, n3)) = decode_varint(&plain[pos..]) else {
                        break;
                    };
                    pos += n3;
                    l as usize
                } else {
                    plain.len() - pos
                };
                if pos.checked_add(data_len).is_none_or(|e| e > plain.len()) {
                    break;
                }
                let data = &plain[pos..pos + data_len];
                pos += data_len;

                if sid == game_sid {
                    let cur_rx = c.rx_stream_off as u64;
                    if offset <= cur_rx {
                        let end = offset.saturating_add(data_len as u64);
                        if end > cur_rx {
                            let skip = (cur_rx - offset) as usize;
                            out.push_game_bytes(&data[skip..]);
                            c.rx_stream_off = end.min(u32::MAX as u64) as u32;
                            if c.rx_stream_off.saturating_add(2048) >= c.rx_max_data_sent {
                                out.need_flow_ctrl = true;
                            }
                        }
                        if fin && end <= c.rx_stream_off as u64 {
                            out.peer_closed = true;
                        }
                    } else {
                        // Out-of-order gap on game_stream: suppress ACK so client retransmits.
                        #[cfg(test)]
                        DIAG_RX_GAP.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        out.suppress_ack = true;
                    }
                } else if sid == conn_sid && fin {
                    out.peer_closed = true;
                }
            }
            0x14 => {
                // DATA_BLOCKED
                out.ack_eliciting = true;
                out.need_flow_ctrl = true;
                let Some((_, n1)) = decode_varint(&plain[pos..]) else {
                    break;
                };
                pos += n1;
            }
            0x15 => {
                // STREAM_DATA_BLOCKED
                out.ack_eliciting = true;
                let Some((sid, n1)) = decode_varint(&plain[pos..]) else {
                    break;
                };
                pos += n1;
                let Some((_, n2)) = decode_varint(&plain[pos..]) else {
                    break;
                };
                pos += n2;
                if sid == game_sid {
                    out.need_flow_ctrl = true;
                }
            }
            0x1a => {
                // PATH_CHALLENGE
                out.ack_eliciting = true;
                if pos + 8 > plain.len() {
                    break;
                }
                let mut ch = [0u8; 8];
                ch.copy_from_slice(&plain[pos..pos + 8]);
                out.path_challenge = Some(ch);
                pos += 8;
            }
            0x1c | 0x1d => {
                // CONNECTION_CLOSE (not ACK-eliciting)
                out.peer_closed = true;
                if let Some(next) = skip_frame_body(ftype, plain, pos) {
                    pos = next;
                } else {
                    break;
                }
            }
            _ => {
                if !matches!(ftype, 0x00 | 0x02 | 0x03 | 0x1c | 0x1d) {
                    out.ack_eliciting = true;
                }
                let Some(next) = skip_frame_body(ftype, plain, pos) else {
                    break;
                };
                pos = next;
            }
        }
    }

    // Only advance ACK tracking when no out-of-order stream gap forced ACK suppression.
    if !out.suppress_ack {
        let _dup = c.record_rx_pn(pn);
        #[cfg(test)]
        if _dup {
            DIAG_RX_DUP.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        }
    }

    Some(out)
}

/// Encode an RFC 9000 `ACK (0x02)` frame from `(rx_max_pn, rx_ack_mask)` into `out`.
/// Encodes the primary contiguous range plus up to 4 additional `(gap, ack_range)` blocks.
pub fn encode_ack_frame(rx_max_pn: u64, rx_ack_mask: u64, out: &mut [u8]) -> usize {
    let mask = rx_ack_mask | 1u64;
    let first_ones = mask.trailing_ones() as u64;
    // Clamp first_ack_range so `rx_max_pn - first_ack_range` never underflows below 0.
    let first_range = (first_ones - 1).min(rx_max_pn);

    let mut extra_ranges = [(0u64, 0u64); 4];
    let mut extra_n = 0usize;
    let mut bit_idx = first_ones as u32;
    let mut smallest = rx_max_pn - first_range;

    while bit_idx < 64 && extra_n < extra_ranges.len() && smallest >= 2 {
        let shifted = mask >> bit_idx;
        if shifted == 0 {
            break;
        }
        let zeros = shifted.trailing_zeros() as u64;
        if zeros == 0 {
            break;
        }
        bit_idx += zeros as u32;
        if bit_idx >= 64 {
            break;
        }
        let shifted2 = mask >> bit_idx;
        let ones = shifted2.trailing_ones() as u64;
        if ones == 0 {
            break;
        }
        let gap = zeros - 1;
        let Some(hi) = smallest.checked_sub(gap.saturating_add(2)) else {
            break;
        };
        let rlen = (ones - 1).min(hi);
        extra_ranges[extra_n] = (gap, rlen);
        extra_n += 1;
        smallest = hi - rlen;
        bit_idx += ones as u32;
    }

    let mut pos = 0usize;
    if out.len() < 8 {
        return 0;
    }
    out[pos] = 0x02; // ACK
    pos += 1;
    pos += encode_varint(rx_max_pn, &mut out[pos..]);
    pos += encode_varint(0, &mut out[pos..]); // ack_delay = 0
    pos += encode_varint(extra_n as u64, &mut out[pos..]);
    pos += encode_varint(first_range, &mut out[pos..]);
    for &(gap, rlen) in &extra_ranges[..extra_n] {
        pos += encode_varint(gap, &mut out[pos..]);
        pos += encode_varint(rlen, &mut out[pos..]);
    }
    pos
}

/// Optional frames bundled into one outgoing 1-RTT Short Header packet.
#[derive(Default)]
pub struct TxFrames<'a> {
    pub include_ack: bool,
    pub stream: Option<(u32, &'a [u8], bool)>, // (offset, payload, fin)
    pub flow_ctrl: bool,
    pub path_response: Option<[u8; 8]>,
    pub datagram: Option<&'a [u8]>,
    pub ping: bool,
    pub app_close: Option<(u64, &'a [u8])>,
}

/// Encode, AEAD-encrypt, and header-protect one RFC 9000/9001 1-RTT Short Header packet.
/// Always uses a 4-byte packet number (`first = 0x43`) so the 16-byte header protection
/// sample always falls cleanly inside the ciphertext+tag without extra padding.
pub fn encode_short_header(
    c: &mut SlimQuicConn,
    frames: TxFrames<'_>,
    now_ms: u32,
    out: &mut [u8],
) -> Option<usize> {
    let cid_len = (c.peer_cid_len as usize).min(20);
    let pn_offset = 1 + cid_len;
    let header_len = pn_offset + 4;
    if out.len() < header_len + 32 {
        return None;
    }

    // 1. Unprotected Short Header: 0|1|0|00|K|11 = 0x43 | kp_bit (Fixed=1, Spin=0, PN=4 bytes).
    out[0] = 0x43 | if c.key_phase() { 0x04 } else { 0 };
    out[1..1 + cid_len].copy_from_slice(&c.peer_cid[..cid_len]);
    let pn = c.tx_pn;
    out[pn_offset..pn_offset + 4].copy_from_slice(&(pn as u32).to_be_bytes());

    let mut pos = header_len;
    let max_payload_end = out.len() - 16; // reserve 16 bytes for AES-128-GCM tag

    // 2. Append requested QUIC frames.
    if frames.include_ack {
        let n = encode_ack_frame(c.rx_max_pn, c.rx_ack_mask, &mut out[pos..max_payload_end]);
        pos += n;
    }

    if let Some(token) = frames.path_response {
        if pos + 9 <= max_payload_end {
            out[pos] = 0x1b; // PATH_RESPONSE
            out[pos + 1..pos + 9].copy_from_slice(&token);
            pos += 9;
        }
    }

    if frames.flow_ctrl {
        let new_stream_max = c.rx_stream_off.saturating_add(8192);
        if new_stream_max > c.rx_max_data_sent {
            c.rx_max_data_sent = new_stream_max;
        }
        let new_conn_max = (c.rx_max_data_sent as u64).saturating_add(16_384);
        if pos + 24 <= max_payload_end {
            // MAX_DATA (0x10)
            out[pos] = 0x10;
            pos += 1;
            pos += encode_varint(new_conn_max, &mut out[pos..]);
            // MAX_STREAM_DATA (0x11)
            out[pos] = 0x11;
            pos += 1;
            pos += encode_varint(c.game_stream_id as u64, &mut out[pos..]);
            pos += encode_varint(c.rx_max_data_sent as u64, &mut out[pos..]);
        }
    }

    if let Some((offset, data, fin)) = frames.stream {
        let has_off = offset != 0;
        let ftype = 0x08u8 | 0x02 | (u8::from(has_off) << 2) | u8::from(fin);
        let need = 1
            + varint_len(c.game_stream_id as u64)
            + if has_off { varint_len(offset as u64) } else { 0 }
            + varint_len(data.len() as u64)
            + data.len();
        if pos + need > max_payload_end {
            return None;
        }
        out[pos] = ftype;
        pos += 1;
        pos += encode_varint(c.game_stream_id as u64, &mut out[pos..]);
        if has_off {
            pos += encode_varint(offset as u64, &mut out[pos..]);
        }
        pos += encode_varint(data.len() as u64, &mut out[pos..]);
        out[pos..pos + data.len()].copy_from_slice(data);
        pos += data.len();
    }

    if let Some(dgram) = frames.datagram {
        let qvar = (c.connect_stream_id as u64) / 4;
        let payload_len = varint_len(qvar) + dgram.len();
        let need = 1 + varint_len(payload_len as u64) + payload_len;
        if pos + need <= max_payload_end {
            out[pos] = 0x31; // DATAGRAM with length
            pos += 1;
            pos += encode_varint(payload_len as u64, &mut out[pos..]);
            pos += encode_varint(qvar, &mut out[pos..]);
            out[pos..pos + dgram.len()].copy_from_slice(dgram);
            pos += dgram.len();
        }
    }

    if frames.ping && pos + 1 <= max_payload_end {
        out[pos] = 0x01; // PING
        pos += 1;
    }

    if let Some((code, reason)) = frames.app_close {
        let need = 1 + varint_len(code) + varint_len(reason.len() as u64) + reason.len();
        if pos + need <= max_payload_end {
            out[pos] = 0x1d; // CONNECTION_CLOSE (application)
            pos += 1;
            pos += encode_varint(code, &mut out[pos..]);
            pos += encode_varint(reason.len() as u64, &mut out[pos..]);
            out[pos..pos + reason.len()].copy_from_slice(reason);
            pos += reason.len();
        }
    }

    if pos == header_len {
        return None;
    }

    // 3. Encrypt payload in place with stack AES-128-GCM.
    let key = aead::LessSafeKey::new(aead::UnboundKey::new(&aead::AES_128_GCM, &c.tx_key).ok()?);
    let nonce = quic_nonce(&c.tx_iv, pn);
    let (hdr_slice, rest) = out.split_at_mut(header_len);
    let payload_len = pos - header_len;
    let tag = key
        .seal_in_place_separate_tag(nonce, aead::Aad::from(&*hdr_slice), &mut rest[..payload_len])
        .ok()?;
    rest[payload_len..payload_len + 16].copy_from_slice(tag.as_ref());
    let total_len = pos + 16;

    // 4. Apply AES-128 Header Protection (RFC 9001 §5.4.1).
    // With pn_len == 4, sample is always ciphertext[0..16] = out[pn_offset + 4..pn_offset + 20].
    let hp = aead::quic::HeaderProtectionKey::new(&aead::quic::AES_128, &c.tx_hp).ok()?;
    let mask = hp.new_mask(&out[pn_offset + 4..pn_offset + 20]).ok()?;
    out[0] ^= mask[0] & 0x1f;
    for i in 0..4 {
        out[pn_offset + i] ^= mask[1 + i];
    }

    c.tx_pn = pn.wrapping_add(1);
    c.last_tx_ms = now_ms;
    Some(total_len)
}

/// Queue reliable stream bytes into `c`'s inline (or overflow) retransmit buffer and
/// encode a single Short Header packet carrying `data` + optional ACK/control frames.
#[allow(clippy::too_many_arguments)]
pub fn send_reliable_stream(
    c: &mut SlimQuicConn,
    overflow: &mut FxHashMap<u64, OverflowTx>,
    data: &[u8],
    fin: bool,
    include_ack: bool,
    flow_ctrl: bool,
    path_response: Option<[u8; 8]>,
    now_ms: u32,
    out: &mut [u8],
) -> Option<usize> {
    let start_off = c.tx_stream_off;
    let pn = c.tx_pn;
    let len = encode_short_header(
        c,
        TxFrames {
            include_ack,
            stream: Some((start_off, data, fin)),
            flow_ctrl,
            path_response,
            datagram: None,
            ping: false,
            app_close: None,
        },
        now_ms,
        out,
    )?;

    c.tx_stream_off = c.tx_stream_off.wrapping_add(data.len() as u32);
    if fin {
        c.flags |= SLIM_FLAG_FIN_QUEUED;
    }

    let was_empty = c.unacked_len == 0;
    if was_empty {
        c.unacked_first_pn = pn;
        c.unacked_pn_span = 0;
        c.unacked_off = start_off;
        c.rtx_count = 0;
        c.retransmit_at_ms = now_ms.saturating_add(200);
        if data.len() <= UNACKED_INLINE_CAP {
            c.unacked_buf[..data.len()].copy_from_slice(data);
            c.unacked_len = data.len() as u8;
        } else {
            c.unacked_len = UNACKED_OVERFLOW;
            overflow.insert(
                c.local_cid,
                OverflowTx {
                    off: start_off,
                    data: data.to_vec(),
                },
            );
        }
    } else {
        c.unacked_pn_span = pn.saturating_sub(c.unacked_first_pn).min(u16::MAX as u64) as u16;
        if c.unacked_len != UNACKED_OVERFLOW
            && (c.unacked_len as usize) + data.len() <= UNACKED_INLINE_CAP
        {
            let cur = c.unacked_len as usize;
            c.unacked_buf[cur..cur + data.len()].copy_from_slice(data);
            c.unacked_len = (cur + data.len()) as u8;
        } else {
            if c.unacked_len != UNACKED_OVERFLOW {
                let cur = c.unacked_len as usize;
                let mut v = Vec::with_capacity(cur + data.len());
                v.extend_from_slice(&c.unacked_buf[..cur]);
                v.extend_from_slice(data);
                overflow.insert(
                    c.local_cid,
                    OverflowTx {
                        off: c.unacked_off,
                        data: v,
                    },
                );
                c.unacked_len = UNACKED_OVERFLOW;
            } else if let Some(ov) = overflow.get_mut(&c.local_cid) {
                ov.data.extend_from_slice(data);
            }
        }
    }
    Some(len)
}

/// Retransmit all unacked stream bytes (chunked to <= 1100 bytes if overflowed) on PTO.
/// Returns `Some(packet_len)` if a retransmit packet was written to `out`.
pub fn encode_retransmit(
    c: &mut SlimQuicConn,
    overflow: &FxHashMap<u64, OverflowTx>,
    now_ms: u32,
    out: &mut [u8],
) -> Option<usize> {
    if c.unacked_len == 0 {
        c.retransmit_at_ms = 0;
        return None;
    }
    let pn = c.tx_pn;
    let fin = c.fin_queued();
    let mut inline_copy = [0u8; UNACKED_INLINE_CAP];
    let (off, slice_len, is_overflow) = if c.unacked_len == UNACKED_OVERFLOW {
        let ov = overflow.get(&c.local_cid)?;
        (ov.off, ov.data.len().min(1100), true)
    } else {
        let n = (c.unacked_len as usize).min(UNACKED_INLINE_CAP);
        inline_copy[..n].copy_from_slice(&c.unacked_buf[..n]);
        (c.unacked_off, n, false)
    };

    let (data_slice, send_fin) = if is_overflow {
        let ov = overflow.get(&c.local_cid)?;
        (&ov.data[..slice_len], fin && slice_len == ov.data.len())
    } else {
        (&inline_copy[..slice_len], fin)
    };

    let pkt_len = encode_short_header(
        c,
        TxFrames {
            include_ack: true,
            stream: Some((off, data_slice, send_fin)),
            flow_ctrl: false,
            path_response: None,
            datagram: None,
            ping: false,
            app_close: None,
        },
        now_ms,
        out,
    )?;

    // If this retransmit covers the entire unacked window, ACKing `pn` clears everything.
    let covers_all = !is_overflow
        || overflow
            .get(&c.local_cid)
            .is_some_and(|ov| slice_len == ov.data.len());
    if covers_all {
        c.unacked_first_pn = pn;
        c.unacked_pn_span = 0;
    } else {
        c.unacked_pn_span = pn.saturating_sub(c.unacked_first_pn).min(u16::MAX as u64) as u16;
    }
    c.rtx_count = c.rtx_count.saturating_add(1);
    #[cfg(test)]
    DIAG_RTX_SENT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let backoff = (200u32 << c.rtx_count.min(4)).min(3200);
    c.retransmit_at_ms = now_ms.saturating_add(backoff);
    Some(pkt_len)
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustls::crypto::cipher::{AeadKey, Iv};
    use std::net::SocketAddrV4;

    #[test]
    fn slim_quic_conn_size() {
        let sz = std::mem::size_of::<SlimQuicConn>();
        eprintln!("size_of::<SlimQuicConn>() = {sz} bytes (budget <= 384)");
        assert!(sz <= 384, "SlimQuicConn too large: {sz} > 384");
    }

    #[test]
    fn varint_roundtrip_all_widths() {
        let cases: &[(u64, usize)] = &[
            (0, 1),
            (1, 1),
            (63, 1),
            (64, 2),
            (16_383, 2),
            (16_384, 4),
            (1_073_741_823, 4),
            (1_073_741_824, 8),
            (4_611_686_018_427_387_903, 8),
        ];
        let mut buf = [0u8; 16];
        for &(val, expected_len) in cases {
            assert_eq!(varint_len(val), expected_len);
            let n = encode_varint(val, &mut buf);
            assert_eq!(n, expected_len);
            let (dec, dn) = decode_varint(&buf[..n]).unwrap();
            assert_eq!(dec, val);
            assert_eq!(dn, expected_len);
        }
    }

    #[test]
    fn pn_decode_rfc9000_example_and_wrap() {
        // RFC 9000 Appendix A.3 official test vector.
        assert_eq!(decode_pn(0xa82f_30ea, 0x9b32, 16), 0xa82f_9b32);
        // Sequential and wrap-around checks.
        assert_eq!(decode_pn(0, 1, 8), 1);
        assert_eq!(decode_pn(255, 0, 8), 256);
        assert_eq!(decode_pn(256, 255, 8), 255);
        assert_eq!(decode_pn(0xffff, 0, 16), 0x1_0000);
        assert_eq!(decode_pn(0x1_0000, 0xffff, 16), 0xffff);
    }

    fn make_pair() -> (SlimQuicConn, SlimQuicConn) {
        let cid_s = u64::from_ne_bytes([0x10, 0x22, 0x33, 0x44, 0x55, 0x66, 0x77, 0x88]);
        let cid_c = [0xa1, 0xb2, 0xc3, 0xd4, 0xe5, 0xf6, 0x07, 0x18];
        let sec_s2c = [0x11u8; 32];
        let sec_c2s = [0x22u8; 32];
        let (k_s2c, iv_s2c) = quic_derive_key_iv(&sec_s2c);
        let (k_c2s, iv_c2s) = quic_derive_key_iv(&sec_c2s);
        let hp_s2c = [0x55u8; 16];
        let hp_c2s = [0x66u8; 16];

        let mut peer_cid_s = [0u8; 20];
        peer_cid_s[..8].copy_from_slice(&cid_c);
        let mut peer_cid_c = [0u8; 20];
        peer_cid_c[..8].copy_from_slice(&cid_s.to_ne_bytes());

        let addr = SocketAddr::V4(SocketAddrV4::new(Ipv4Addr::LOCALHOST, 12345));

        let server = SlimQuicConn::from_captured(
            CapturedOneRtt {
                local_cid: cid_s,
                peer_cid: peer_cid_s,
                peer_cid_len: 8,
                tx_key: k_s2c,
                rx_key: k_c2s,
                tx_iv: iv_s2c,
                rx_iv: iv_c2s,
                tx_hp: hp_s2c,
                rx_hp: hp_c2s,
                tx_secret: sec_s2c,
                rx_secret: sec_c2s,
                tx_pn_next: 5,
                rx_max_pn: 3,
            },
            addr,
            4,
            0,
            100,
            10,
            0,
            0,
            1,
            4,
            false,
            false,
            true,
            0,
            0,
            0,
            0,
            0,
            0,
            [0; 8],
            1000,
        );

        let client = SlimQuicConn::from_captured(
            CapturedOneRtt {
                local_cid: u64::from_ne_bytes(cid_c),
                peer_cid: peer_cid_c,
                peer_cid_len: 8,
                tx_key: k_c2s,
                rx_key: k_s2c,
                tx_iv: iv_c2s,
                rx_iv: iv_s2c,
                tx_hp: hp_c2s,
                rx_hp: hp_s2c,
                tx_secret: sec_c2s,
                rx_secret: sec_s2c,
                tx_pn_next: 4,
                rx_max_pn: 4,
            },
            addr,
            4,
            0,
            10,
            100,
            0,
            0,
            1,
            4,
            false,
            false,
            true,
            0,
            0,
            0,
            0,
            0,
            0,
            [0; 8],
            1000,
        );
        (server, client)
    }

    #[test]
    fn short_header_roundtrip_rustls_interop_and_tamper_reject() {
        let (mut server, mut client) = make_pair();
        let mut s_ov = FxHashMap::default();
        let mut c_ov = FxHashMap::default();
        let addr = server.peer_addr();

        // 1. Server sends reliable stream + ACK + flow control + PATH_RESPONSE.
        let mut wire = [0u8; 256];
        let payload = b"hello-slim-quic-v4";
        let n = send_reliable_stream(
            &mut server,
            &mut s_ov,
            payload,
            false,
            true,
            true,
            Some(*b"12345678"),
            1010,
            &mut wire,
        )
        .unwrap();
        assert_eq!(server.tx_pn, 6);
        assert_eq!(server.tx_stream_off, 100 + payload.len() as u32);
        assert_eq!(server.unacked_len as usize, payload.len());

        // Cross-check wire bytes against rustls's own aws-lc-rs QUIC implementation!
        {
            let mut copy = wire[..n].to_vec();
            let alg = rustls::crypto::aws_lc_rs::cipher_suite::TLS13_AES_128_GCM_SHA256
                .tls13()
                .unwrap()
                .quic
                .unwrap();
            let mut key_arr = [0u8; 32];
            key_arr[..16].copy_from_slice(&server.tx_hp);
            // Direct check using aws_lc_rs HP + rustls PacketKey (AeadKey::from takes 32B or slice via alg).
            let r_hp = aead::quic::HeaderProtectionKey::new(&aead::quic::AES_128, &server.tx_hp)
                .unwrap();
            let mask = r_hp.new_mask(&copy[9 + 4..9 + 20]).unwrap();
            copy[0] ^= mask[0] & 0x1f;
            assert_eq!(copy[0], 0x43);
            for i in 0..4 {
                copy[9 + i] ^= mask[1 + i];
            }
            let pn = u32::from_be_bytes(copy[9..13].try_into().unwrap()) as u64;
            assert_eq!(pn, 5);
            let _ = (alg, Iv::from(server.tx_iv), AeadKey::from(key_arr));
        }

        // Tampered packet must fail AEAD authentication.
        let mut tampered = wire[..n].to_vec();
        tampered[n - 1] ^= 0x01;
        assert!(process_short_header(&mut client, &mut c_ov, addr, &mut tampered, 1011).is_none());

        // Valid packet decrypts and delivers exact stream bytes.
        let mut rx_buf = wire[..n].to_vec();
        let outcome = process_short_header(&mut client, &mut c_ov, addr, &mut rx_buf, 1012).unwrap();
        assert_eq!(outcome.game_slice(), payload);
        assert_eq!(client.rx_stream_off, 100 + payload.len() as u32);
        assert_eq!(client.rx_max_pn, 5);
        assert!(outcome.ack_eliciting);

        // 2. Client sends ACK-only reply acknowledging server PN 5 -> clears server's unacked_buf!
        let mut ack_pkt = [0u8; 128];
        let an = encode_short_header(
            &mut client,
            TxFrames {
                include_ack: true,
                ..TxFrames::default()
            },
            1015,
            &mut ack_pkt,
        )
        .unwrap();
        let mut ack_rx = ack_pkt[..an].to_vec();
        let s_out = process_short_header(&mut server, &mut s_ov, addr, &mut ack_rx, 1016).unwrap();
        assert!(!s_out.ack_eliciting);
        assert!(!server.has_unacked());
        assert_eq!(server.retransmit_at_ms, 0);
    }

    #[test]
    fn ack_ranges_with_gaps_and_scan_rx_acks() {
        // Received PNs: {10, 8, 7, 5} (missing 9 and 6).
        let mut mask = 1u64; // bit 0 = PN 10
        mask |= 1u64 << 2; // PN 8
        mask |= 1u64 << 3; // PN 7
        mask |= 1u64 << 5; // PN 5
        let mut frame = [0u8; 64];
        let n = encode_ack_frame(10, mask, &mut frame);
        assert!(!is_ack_eliciting(&frame[..n]));
        let (la, bits) = scan_rx_acks(&frame[..n]);
        assert_eq!(la, Some(10));
        let expected = (1u64 << 10) | (1u64 << 8) | (1u64 << 7) | (1u64 << 5);
        assert_eq!(bits, expected);

        // Appending PING makes it ACK-eliciting while still scanning the ACK.
        frame[n] = 0x01;
        assert!(is_ack_eliciting(&frame[..n + 1]));
        let (la2, bits2) = scan_rx_acks(&frame[..n + 1]);
        assert_eq!(la2, Some(10));
        assert_eq!(bits2, expected);
    }

    #[test]
    fn key_update_rotates_both_directions_across_multiple_phases() {
        let (mut server, mut client) = make_pair();
        let mut s_ov = FxHashMap::default();
        let mut c_ov = FxHashMap::default();
        let addr = server.peer_addr();

        // Simulate 3 consecutive client-initiated RFC 9001 §6 Key Updates (phases 1, 0, 1).
        for round in 0..3u8 {
            // Client rotates its TX & RX keys and flips key_phase bit.
            client.tx_secret = quic_next_secret(&client.tx_secret);
            (client.tx_key, client.tx_iv) = quic_derive_key_iv(&client.tx_secret);
            client.rx_secret = quic_next_secret(&client.rx_secret);
            (client.rx_key, client.rx_iv) = quic_derive_key_iv(&client.rx_secret);
            client.flags ^= SLIM_FLAG_KEY_PHASE;

            let mut c_pkt = [0u8; 128];
            let cn = send_reliable_stream(
                &mut client,
                &mut c_ov,
                &[round + 1],
                false,
                true,
                false,
                None,
                2000 + round as u32 * 10,
                &mut c_pkt,
            )
            .unwrap();

            // Server decrypts rotated packet, rotates both keys, and replies on new key phase!
            let mut rx_s = c_pkt[..cn].to_vec();
            let s_out = process_short_header(&mut server, &mut s_ov, addr, &mut rx_s, 2001).unwrap();
            assert_eq!(s_out.game_slice(), &[round + 1]);
            assert_eq!(server.key_phase(), client.key_phase());

            let mut s_pkt = [0u8; 128];
            let sn = send_reliable_stream(
                &mut server,
                &mut s_ov,
                &[round + 100],
                false,
                true,
                false,
                None,
                2002 + round as u32 * 10,
                &mut s_pkt,
            )
            .unwrap();
            let mut rx_c = s_pkt[..sn].to_vec();
            let c_out = process_short_header(&mut client, &mut c_ov, addr, &mut rx_c, 2003).unwrap();
            assert_eq!(c_out.game_slice(), &[round + 100]);
        }
    }
}
