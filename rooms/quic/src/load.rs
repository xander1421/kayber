// Local-only real encrypted QUIC/TLS 1.3/HTTP3/WebTransport load harness.
// Both server and clients perform genuine TLS 1.3 + AES-128-GCM encryption,
// HTTP/3 SETTINGS, Extended CONNECT, WebTransport bidi framing, 100% ordered
// progress echoes, and unique finish-place verification on IPv4 loopback.
use crate::{
    STREAM_EVENT, STREAM_PVP, default_shards,
    engine::{build_transport_config, start_server},
    event::{Event, MAX},
    h3::H3Static,
    net::{BATCH, Epoll, UdpBatch, bind_client_socket},
    tls::{CertIdentity, client::SlimClientConfig},
};
use anyhow::{Result, bail, ensure};
use bytes::BytesMut;
use quinn_proto::{
    ClientConfig as QuinnClientConfig, Connection, ConnectionHandle, DatagramEvent, Dir, Endpoint,
    EndpointConfig, Event as QuicEvent, StreamEvent, StreamId, VarInt,
};
use rustc_hash::FxHashMap;
use slab::Slab;
use std::{
    cmp::Reverse,
    collections::BinaryHeap,
    env,
    net::SocketAddr,
    os::fd::AsRawFd,
    sync::{Arc, atomic::Ordering::Relaxed},
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use wtransport_proto::{
    bytes::{BufferReader, BufferWriter},
    frame::{Frame, FrameKind},
    headers::Headers,
    ids::{SessionId, StreamId as WtStreamId},
    session::{SessionRequest, SessionResponse},
    varint::VarInt as WtVarInt,
};

fn update_count() -> Result<usize> {
    let updates: usize = env::var("RACE_UPDATES")
        .unwrap_or_else(|_| "8".into())
        .parse()?;
    ensure!((8..=90).contains(&updates));
    Ok(updates)
}

fn race_hz() -> Result<usize> {
    let hz: usize = env::var("RACE_HZ")
        .unwrap_or_else(|_| "1".into())
        .parse()?;
    ensure!((1..=10).contains(&hz));
    Ok(hz)
}

fn kernel_slab_kib() -> Option<u64> {
    let txt = std::fs::read_to_string("/proc/meminfo").ok()?;
    for line in txt.lines() {
        if let Some(rest) = line.strip_prefix("SUnreclaim:") {
            return rest.split_whitespace().next()?.parse().ok();
        }
    }
    None
}

#[test]
#[ignore = "manual local load test"]
fn loopback_audience() -> Result<()> {
    let n: usize = env::var("RACERS")
        .unwrap_or_else(|_| "128".into())
        .parse()?;
    ensure!((1..=MAX).contains(&n));
    let updates = update_count()?;
    let hz = race_hz()?;
    let pvp = env::var("STREAMER_PVP").ok().as_deref() == Some("1");
    let shards = default_shards();
    let slab_before = kernel_slab_kib();

    let identity = CertIdentity::self_signed(&["127.0.0.1"])?;
    let pin = identity.sha256;
    // Allow sufficient lobby join window (scales cleanly for 50k–100k encrypted handshakes).
    let delay = env::var("RACE_DELAY")
        .ok()
        .and_then(|v| v.parse::<u64>().ok())
        .unwrap_or_else(|| 6 + (n as u64 / 3000).max(1) + if n >= 50_000 { 10 } else { 0 });
    let start_epoch = SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs() + delay;
    let event = Event::at(n, start_epoch, shards, None)?;
    ensure!(updates < event.text().len());
    let race_start = event.start_time().unwrap();

    let server = start_server(
        "127.0.0.1:0",
        identity,
        true,
        n,
        shards,
        Some(event.clone()),
        None,
        std::sync::Arc::new(std::sync::Mutex::new(rustc_hash::FxHashMap::default())),
    )?;
    let server_port = server.addr.port();
    let version = if pvp { STREAM_PVP } else { STREAM_EVENT };
    let race_secs = updates.div_ceil(hz) as u64;

    eprintln!(
        "sharded sans-IO QUIC ({shards} shards), binary v{version}: {n} racers, {updates} updates @ {hz} Hz (delay={delay}s)"
    );
    let mut child = std::process::Command::new(std::env::current_exe()?)
        .args([
            "--ignored",
            "--exact",
            "load::audience_clients",
            "--nocapture",
        ])
        .env("RACERS", n.to_string())
        .env("RACE_UPDATES", updates.to_string())
        .env("RACE_HZ", hz.to_string())
        .env("STREAMER_PVP", if pvp { "1" } else { "0" })
        .env("TEST_PORT", server_port.to_string())
        .env("TEST_PIN", serde_json::to_string(&pin)?)
        .env("TEST_START", start_epoch.to_string())
        .spawn()?;

    if delay >= 11 {
        sleep_until(race_start - Duration::from_secs(10));
        let idle = cpu_time();
        sleep_until(race_start);
        if let (Some(before), Some(after)) = (idle, cpu_time()) {
            eprintln!(
                "server CPU seconds during last ten lobby seconds: {:.3}",
                after - before
            );
        }
    } else {
        sleep_until(race_start);
    }

    let cpu = cpu_time();
    sleep_until(race_start + Duration::from_secs(race_secs));
    let simultaneous = server.shared.active_connections();
    let slab_during = kernel_slab_kib();
    let status_during = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    let rss_during = status_during
        .lines()
        .find(|l| l.starts_with("VmRSS:"))
        .unwrap_or("");
    let hwm_during = status_during
        .lines()
        .find(|l| l.starts_with("VmHWM:"))
        .unwrap_or("");
    server.shared.print_mem_diag();
    if let (Some(b), Some(d)) = (slab_before, slab_during) {
        eprintln!(
            "during_race server {rss_during} ({hwm_during}) | kernel SUnreclaim delta={:.2} MiB",
            d.saturating_sub(b) as f64 / 1024.0
        );
    }
    let admitted = event.joined.load(Relaxed) as usize;
    let progressed = event
        .slots
        .iter()
        .filter(|s| s.load(Relaxed) as usize == updates)
        .count();

    if let (Some(before), Some(after)) = (cpu, cpu_time()) {
        eprintln!(
            "server CPU seconds during {race_secs}s race ({} updates/s): {:.3} ({:.2} cores)",
            n * hz,
            after - before,
            (after - before) / race_secs as f64
        );
    }

    let success = loop {
        if let Some(status) = child.try_wait()? {
            break status.success();
        }
        if race_start.elapsed() > Duration::from_secs(race_secs + 35) {
            let _ = child.kill();
            let _ = child.wait();
            bail!("client timeout");
        }
        thread::sleep(Duration::from_millis(50));
    };

    let status_txt = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    let hwm = status_txt
        .lines()
        .find(|l| l.starts_with("VmHWM:"))
        .unwrap_or("");
    let rss = status_txt
        .lines()
        .find(|l| l.starts_with("VmRSS:"))
        .unwrap_or("");
    let finished = event.finished.load(Relaxed) as usize;
    eprintln!(
        "requested={n} admitted={admitted} active_at_{race_secs}s={simultaneous} final_progress={progressed} finished={finished} server {hwm} ({rss})"
    );
    server.stop();
    ensure!(
        success && admitted == n && simultaneous == n && finished == n,
        "gate failed: success={success} admitted={admitted}/{n} active={simultaneous}/{n} finished={finished}/{n}"
    );
    Ok(())
}

fn sleep_until(target: Instant) {
    let now = Instant::now();
    if target > now {
        thread::sleep(target - now);
    }
}

fn cpu_time() -> Option<f64> {
    let stat = std::fs::read_to_string("/proc/self/stat").ok()?;
    let mut fields = stat.rsplit_once(')')?.1.split_whitespace().skip(11);
    let user = fields.next()?.parse::<u64>().ok()?;
    let system = fields.next()?.parse::<u64>().ok()?;
    let hz = unsafe { libc::sysconf(libc::_SC_CLK_TCK) };
    if hz <= 0 {
        return None;
    }
    Some((user + system) as f64 / hz as f64)
}

#[derive(Copy, Clone, PartialEq, Eq)]
enum ClientPhase {
    QuicHandshake,
    AwaitConnectResp,
    AwaitInitSnap,
    Racing,
    AwaitFinish,
    Done,
}

struct SimClient {
    global_idx: usize,
    is_streamer: bool,
    handle: ConnectionHandle,
    conn: Connection,
    connect_stream: Option<StreamId>,
    game_stream: Option<StreamId>,
    phase: ClientPhase,
    next_timeout: Option<Instant>,
    timer_gen: u64,
    in_dirty: bool,
    // Small read buffer for CONNECT response or partial binary frames.
    rx_buf: Vec<u8>,
    joined_at: Duration,
    finish_pos: u8,
    send_at: Instant,
    sent: usize,
    received: usize,
    prev_serial: u16,
    place: usize,
    telemetry_frames: usize,
    streamer_echoes_seen: usize,
}

struct WorkerResult {
    places: Vec<usize>,
    join_times: Vec<Duration>,
    latencies_us: Vec<u32>,
    received: usize,
    telemetry_frames: usize,
    streamer_echoes: usize,
    failures: usize,
    first_err: Option<String>,
}

fn encode_connect_request(port: u16, path: &str) -> Box<[u8]> {
    let uri = format!("https://127.0.0.1:{port}/{path}");
    let mut req = SessionRequest::new(uri).expect("valid WT URI");
    req.insert("origin", "http://localhost:18793").unwrap();
    let frame = req.headers().generate_frame();
    let mut buf = vec![0u8; frame.write_size()];
    let mut w = BufferWriter::new(&mut buf);
    frame.write_to_buffer(&mut w).unwrap();
    buf.into_boxed_slice()
}

fn encode_wt_bidi_hello(session_id: StreamId, version: u8) -> [u8; 8] {
    let sid = SessionId::try_from_session_stream(
        WtStreamId::new(WtVarInt::try_from_u64(u64::from(session_id)).unwrap()),
    )
    .unwrap();
    let frame = Frame::new_webtransport(sid);
    let mut buf = [0u8; 8];
    let mut w = BufferWriter::new(&mut buf);
    frame.write_to_buffer(&mut w).unwrap();
    let n = w.offset();
    buf[n] = version;
    buf
}

fn wt_bidi_hello_len(session_id: StreamId) -> usize {
    let sid = SessionId::try_from_session_stream(
        WtStreamId::new(WtVarInt::try_from_u64(u64::from(session_id)).unwrap()),
    )
    .unwrap();
    Frame::new_webtransport(sid).write_size() + 1
}

#[test]
#[ignore = "spawned by loopback_audience"]
fn audience_clients() -> Result<()> {
    let n: usize = env::var("RACERS")?.parse()?;
    ensure!((1..=MAX).contains(&n));
    let updates = update_count()?;
    let hz = race_hz()?;
    let pvp = env::var("STREAMER_PVP").ok().as_deref() == Some("1");
    let port: u16 = env::var("TEST_PORT")?.parse()?;
    let seconds: u64 = env::var("TEST_START")?.parse()?;
    let start = Instant::now()
        + (UNIX_EPOCH + Duration::from_secs(seconds)).duration_since(SystemTime::now())?;
    let pin: [u8; 32] = serde_json::from_str(&env::var("TEST_PIN")?)?;
    let server_addr: SocketAddr = format!("127.0.0.1:{port}").parse()?;

    let num_workers = env::var("CLIENT_WORKERS")
        .ok()
        .and_then(|v| v.parse::<usize>().ok())
        .unwrap_or_else(|| n.min(8).max(1));
    let slim_client = SlimClientConfig::pinned(pin)?;
    let transport = build_transport_config();
    let mut quinn_client = QuinnClientConfig::new(slim_client);
    quinn_client.transport_config(transport);

    let viewer_connect = Arc::new(encode_connect_request(port, &format!("event/{seconds}")));
    let streamer_connect = Arc::new(encode_connect_request(
        port,
        &format!("event/{seconds}?host=local"),
    ));
    let _ = H3Static::get();

    let began = Instant::now();
    let mut handles = Vec::with_capacity(num_workers);
    for wid in 0..num_workers {
        let count = n / num_workers + usize::from(wid < n % num_workers);
        let offset = (n / num_workers) * wid + wid.min(n % num_workers);
        let quinn_client = quinn_client.clone();
        let viewer_connect = viewer_connect.clone();
        let streamer_connect = streamer_connect.clone();
        handles.push(thread::Builder::new().name(format!("cli-{wid}")).spawn(move || {
            run_client_worker(
                wid,
                offset,
                count,
                server_addr,
                quinn_client,
                viewer_connect,
                streamer_connect,
                began,
                start,
                updates,
                hz,
                pvp,
            )
        })?);
    }

    let mut places = vec![false; n];
    let mut join_times = Vec::with_capacity(n);
    let mut all_lat_us = Vec::new();
    let mut total_received = 0usize;
    let mut total_telem = 0usize;
    let mut total_streamer_echoes = 0usize;
    let mut failures = 0usize;
    let mut first_err = None;

    for h in handles {
        let r = h.join().expect("client worker thread panicked")?;
        failures += r.failures;
        if first_err.is_none() {
            first_err = r.first_err;
        }
        total_received += r.received;
        total_telem += r.telemetry_frames;
        total_streamer_echoes += r.streamer_echoes;
        join_times.extend(r.join_times);
        all_lat_us.extend(r.latencies_us);
        for p in r.places {
            assert!((1..=n).contains(&p), "out-of-range place {p}");
            assert!(!places[p - 1], "duplicate place {p}");
            places[p - 1] = true;
        }
    }

    if let Some(err) = first_err {
        eprintln!("first client error: {err}");
    }
    join_times.sort_unstable();
    all_lat_us.sort_unstable();
    let mean_us = if all_lat_us.is_empty() {
        0.0
    } else {
        all_lat_us.iter().map(|&x| x as f64).sum::<f64>() / all_lat_us.len() as f64
    };
    let p50 = all_lat_us.get(all_lat_us.len() / 2).copied().unwrap_or(0);
    let p95 = all_lat_us.get(all_lat_us.len() * 95 / 100).copied().unwrap_or(0);
    let p99 = all_lat_us.get(all_lat_us.len() * 99 / 100).copied().unwrap_or(0);

    let status_txt = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    let cli_hwm = status_txt
        .lines()
        .find(|l| l.starts_with("VmHWM:"))
        .unwrap_or("");
    eprintln!(
        "echo latency: mean={:.2} ms p50={:.2} ms p95={:.2} ms p99={:.2} ms",
        mean_us / 1000.0,
        p50 as f64 / 1000.0,
        p95 as f64 / 1000.0,
        p99 as f64 / 1000.0,
    );
    if pvp {
        eprintln!(
            "streamer PvP: telemetry_frames={total_telem} viewer_streamer_echoes={total_streamer_echoes}"
        );
    }
    eprintln!(
        "requested={n} confirmed_finishes={} failures={failures} ordered_echoes={total_received}/{} p95_join_from_launch={:?} client {cli_hwm}",
        join_times.len(),
        updates * n,
        join_times.get(join_times.len() * 95 / 100),
    );
    ensure!(
        join_times.len() == n && total_received == n * updates && failures == 0,
        "client gate failed: finishes={}/{n} echoes={total_received}/{} failures={failures}",
        join_times.len(),
        n * updates
    );
    if pvp {
        ensure!(total_telem > 0 && total_streamer_echoes > 0);
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn run_client_worker(
    _wid: usize,
    offset: usize,
    count: usize,
    server_addr: SocketAddr,
    quinn_client: QuinnClientConfig,
    viewer_connect: Arc<Box<[u8]>>,
    streamer_connect: Arc<Box<[u8]>>,
    began: Instant,
    start: Instant,
    updates: usize,
    hz: usize,
    pvp: bool,
) -> Result<WorkerResult> {
    let socket = bind_client_socket("127.0.0.1:0")?;
    let fd = socket.as_raw_fd();
    let epoll = Epoll::new()?;
    epoll.add_read(fd, 1)?;

    let mut endpoint = Endpoint::new(Arc::new(EndpointConfig::default()), None, false, None);
    let mut batch = UdpBatch::new();
    let mut clients: Slab<SimClient> = Slab::with_capacity(count);
    let mut handle_map: FxHashMap<ConnectionHandle, usize> =
        FxHashMap::with_capacity_and_hasher(count, Default::default());
    let mut timers: BinaryHeap<Reverse<(Instant, usize, u64)>> =
        BinaryHeap::with_capacity(count * 2);
    // Scheduled application send queue: (send_time, slab_idx)
    let mut send_heap: BinaryHeap<Reverse<(Instant, usize)>> = BinaryHeap::with_capacity(count);
    let mut dirty: Vec<usize> = Vec::with_capacity(256);
    let mut tx_scratch = Vec::with_capacity(2048);
    let mut resp_scratch = Vec::with_capacity(2048);

    let step = Duration::from_millis((1000 / hz as u64).max(1));
    let race_secs = updates.div_ceil(hz) as u64;
    let finish_at = start + Duration::from_secs(race_secs + 2);
    let hard_deadline = start + Duration::from_secs(race_secs + 28);
    let version = if pvp { STREAM_PVP } else { STREAM_EVENT };
    let expected_echo_len = if pvp { 10usize } else { 8usize };

    let mut next_launch = 0usize;
    let mut handshaking = 0usize;
    let max_in_flight = 64usize;
    let mut done_count = 0usize;
    let mut failures = 0usize;
    let mut first_err: Option<String> = None;

    let mut places = Vec::with_capacity(count);
    let mut join_times = Vec::with_capacity(count);
    let mut latencies_us = Vec::with_capacity(count * updates);
    let mut total_received = 0usize;
    let mut total_telem = 0usize;
    let mut total_streamer_echoes = 0usize;

    let mut evs = [libc::epoll_event { events: 0, u64: 0 }; 4];

    while done_count + failures < count && Instant::now() < hard_deadline {
        let now = Instant::now();

        // 1. Launch new handshakes up to concurrency cap.
        while next_launch < count && handshaking < max_in_flight {
            let global_idx = offset + next_launch;
            next_launch += 1;
            let (ch, conn) =
                endpoint.connect(now, quinn_client.clone(), server_addr, "127.0.0.1")?;
            let is_streamer = pvp && global_idx == 0;
            let spread_window = (500 / hz).max(1) as u64;
            let spread_ms = 200 + (global_idx as u64 % spread_window);
            let slab_idx = clients.insert(SimClient {
                global_idx,
                is_streamer,
                handle: ch,
                conn,
                connect_stream: None,
                game_stream: None,
                phase: ClientPhase::QuicHandshake,
                next_timeout: None,
                timer_gen: 0,
                in_dirty: false,
                rx_buf: Vec::new(),
                joined_at: Duration::ZERO,
                finish_pos: 0,
                send_at: start + Duration::from_millis(spread_ms),
                sent: 0,
                received: 0,
                prev_serial: 0,
                place: 0,
                telemetry_frames: 0,
                streamer_echoes_seen: 0,
            });
            handle_map.insert(ch, slab_idx);
            handshaking += 1;
            mark_dirty_c(&mut clients, &mut dirty, slab_idx);
        }

        // 2. Fire scheduled progress & finish writes.
        while let Some(&Reverse((due, slab_idx))) = send_heap.peek() {
            if due > now {
                break;
            }
            send_heap.pop();
            let Some(c) = clients.get_mut(slab_idx) else {
                continue;
            };
            if c.phase == ClientPhase::Racing {
                if c.sent < updates {
                    c.sent += 1;
                    let byte = [c.sent as u8];
                    if let Some(gs) = c.game_stream {
                        let _ = c.conn.send_stream(gs).write(&byte);
                    }
                    let next_due = if c.sent < updates {
                        c.send_at + step * (c.sent as u32)
                    } else {
                        // Spread finish bursts lightly over 400 ms or send together at finish_at.
                        finish_at + Duration::from_millis((c.global_idx % 200) as u64)
                    };
                    send_heap.push(Reverse((next_due, slab_idx)));
                    mark_dirty_c(&mut clients, &mut dirty, slab_idx);
                } else {
                    if c.received != updates {
                        // Wait a brief grace moment if final echo is still in flight.
                        if now < finish_at + Duration::from_secs(4) {
                            send_heap.push(Reverse((now + Duration::from_millis(20), slab_idx)));
                            continue;
                        }
                        if first_err.is_none() {
                            first_err = Some(format!(
                                "client {} missing echoes before finish: {}/{updates}",
                                c.global_idx, c.received
                            ));
                        }
                        failures += 1;
                        c.phase = ClientPhase::Done;
                        continue;
                    }
                    c.phase = ClientPhase::AwaitFinish;
                    let fin = [c.finish_pos];
                    if let Some(gs) = c.game_stream {
                        let _ = c.conn.send_stream(gs).write(&fin);
                    }
                    mark_dirty_c(&mut clients, &mut dirty, slab_idx);
                }
            }
        }

        // 3. Flush dirty transmits before waiting.
        flush_dirty_c(
            fd,
            now,
            &mut endpoint,
            &mut clients,
            &mut handle_map,
            &mut timers,
            &mut dirty,
            &mut batch,
            &mut tx_scratch,
        );

        // 4. Compute epoll sleep time.
        let mut wait = Duration::from_millis(5);
        if let Some(&Reverse((t, _, _))) = timers.peek() {
            wait = wait.min(t.saturating_duration_since(now));
        }
        if let Some(&Reverse((t, _))) = send_heap.peek() {
            wait = wait.min(t.saturating_duration_since(now));
        }
        let wait_ms = if next_launch < count && handshaking < max_in_flight {
            0
        } else {
            (wait.as_millis() as i32).clamp(1, 20)
        };
        let n_ev = epoll.wait(&mut evs, wait_ms)?;
        let now = Instant::now();

        // 5. Receive UDP batches.
        if n_ev > 0 {
            loop {
                let rcount = batch.recv(fd);
                if rcount == 0 {
                    break;
                }
                for i in 0..rcount {
                    let Some((remote, slice)) = batch.rx_packet(i) else {
                        continue;
                    };
                    let data = BytesMut::from(slice);
                    resp_scratch.clear();
                    match endpoint.handle(now, remote, None, None, data, &mut resp_scratch) {
                        Some(DatagramEvent::ConnectionEvent(ch, ev)) => {
                            if let Some(&slab_idx) = handle_map.get(&ch) {
                                if let Some(c) = clients.get_mut(slab_idx) {
                                    c.conn.handle_event(ev);
                                }
                                poll_client_events(
                                    slab_idx,
                                    now,
                                    began,
                                    step,
                                    version,
                                    expected_echo_len,
                                    pvp,
                                    &viewer_connect,
                                    &streamer_connect,
                                    &mut clients,
                                    &mut handshaking,
                                    &mut send_heap,
                                    &mut done_count,
                                    &mut failures,
                                    &mut first_err,
                                    &mut places,
                                    &mut join_times,
                                    &mut latencies_us,
                                    &mut total_received,
                                    &mut total_telem,
                                    &mut total_streamer_echoes,
                                );
                                mark_dirty_c(&mut clients, &mut dirty, slab_idx);
                            }
                        }
                        Some(DatagramEvent::Response(t)) => {
                            batch.queue_tx(fd, t.destination, &resp_scratch[..t.size]);
                        }
                        _ => {}
                    }
                }
                flush_dirty_c(
                    fd,
                    now,
                    &mut endpoint,
                    &mut clients,
                    &mut handle_map,
                    &mut timers,
                    &mut dirty,
                    &mut batch,
                    &mut tx_scratch,
                );
                if rcount < BATCH {
                    break;
                }
            }
        }

        // 6. Process QUIC timers.
        while let Some(&Reverse((deadline, slab_idx, tgen))) = timers.peek() {
            if deadline > now {
                break;
            }
            timers.pop();
            let valid = clients
                .get(slab_idx)
                .is_some_and(|c| c.timer_gen == tgen && c.next_timeout == Some(deadline));
            if !valid {
                continue;
            }
            if let Some(c) = clients.get_mut(slab_idx) {
                c.next_timeout = None;
                c.conn.handle_timeout(now);
            }
            poll_client_events(
                slab_idx,
                now,
                began,
                step,
                version,
                expected_echo_len,
                pvp,
                &viewer_connect,
                &streamer_connect,
                &mut clients,
                &mut handshaking,
                &mut send_heap,
                &mut done_count,
                &mut failures,
                &mut first_err,
                &mut places,
                &mut join_times,
                &mut latencies_us,
                &mut total_received,
                &mut total_telem,
                &mut total_streamer_echoes,
            );
            mark_dirty_c(&mut clients, &mut dirty, slab_idx);
        }
        if timers.len() > clients.len().saturating_mul(4) + 1024 {
            timers.retain(|&Reverse((deadline, slab_idx, tgen))| {
                clients
                    .get(slab_idx)
                    .is_some_and(|c| c.timer_gen == tgen && c.next_timeout == Some(deadline))
            });
        }
    }

    // Count any timed-out unfinished clients as failures.
    for (_, c) in clients.iter() {
        if c.phase != ClientPhase::Done {
            failures += 1;
            if first_err.is_none() {
                first_err = Some(format!(
                    "client {} timed out in phase {:?} (sent={} recv={})",
                    c.global_idx, c.phase as u8, c.sent, c.received
                ));
            }
        }
    }

    Ok(WorkerResult {
        places,
        join_times,
        latencies_us,
        received: total_received,
        telemetry_frames: total_telem,
        streamer_echoes: total_streamer_echoes,
        failures,
        first_err,
    })
}

#[inline]
fn mark_dirty_c(clients: &mut Slab<SimClient>, dirty: &mut Vec<usize>, slab_idx: usize) {
    if let Some(c) = clients.get_mut(slab_idx) {
        if !c.in_dirty {
            c.in_dirty = true;
            dirty.push(slab_idx);
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn flush_dirty_c(
    fd: i32,
    now: Instant,
    endpoint: &mut Endpoint,
    clients: &mut Slab<SimClient>,
    handle_map: &mut FxHashMap<ConnectionHandle, usize>,
    timers: &mut BinaryHeap<Reverse<(Instant, usize, u64)>>,
    dirty: &mut Vec<usize>,
    batch: &mut UdpBatch,
    tx_scratch: &mut Vec<u8>,
) {
    let mut idx = 0;
    while idx < dirty.len() {
        let slab_idx = dirty[idx];
        idx += 1;
        let mut drained = false;
        if let Some(c) = clients.get_mut(slab_idx) {
            c.in_dirty = false;
            loop {
                tx_scratch.clear();
                match c.conn.poll_transmit(now, 1, tx_scratch) {
                    Some(t) => batch.queue_tx(fd, t.destination, &tx_scratch[..t.size]),
                    None => break,
                }
            }
            while let Some(ep_ev) = c.conn.poll_endpoint_events() {
                if ep_ev.is_drained() {
                    drained = true;
                }
                if let Some(conn_ev) = endpoint.handle_event(c.handle, ep_ev) {
                    c.conn.handle_event(conn_ev);
                    loop {
                        tx_scratch.clear();
                        match c.conn.poll_transmit(now, 1, tx_scratch) {
                            Some(t) => batch.queue_tx(fd, t.destination, &tx_scratch[..t.size]),
                            None => break,
                        }
                    }
                }
            }
            if !drained {
                let next = c.conn.poll_timeout();
                if next != c.next_timeout {
                    c.next_timeout = next;
                    c.timer_gen = c.timer_gen.wrapping_add(1);
                    if let Some(t) = next {
                        timers.push(Reverse((t, slab_idx, c.timer_gen)));
                    }
                }
            }
        }
        if drained {
            let c = clients.remove(slab_idx);
            handle_map.remove(&c.handle);
        }
    }
    dirty.clear();
    batch.flush_tx(fd);
}

#[allow(clippy::too_many_arguments)]
fn poll_client_events(
    slab_idx: usize,
    now: Instant,
    began: Instant,
    step: Duration,
    version: u8,
    expected_echo_len: usize,
    pvp: bool,
    viewer_connect: &[u8],
    streamer_connect: &[u8],
    clients: &mut Slab<SimClient>,
    handshaking: &mut usize,
    send_heap: &mut BinaryHeap<Reverse<(Instant, usize)>>,
    done_count: &mut usize,
    failures: &mut usize,
    first_err: &mut Option<String>,
    places: &mut Vec<usize>,
    join_times: &mut Vec<Duration>,
    latencies_us: &mut Vec<u32>,
    total_received: &mut usize,
    total_telem: &mut usize,
    total_streamer_echoes: &mut usize,
) {
    let Some(c) = clients.get_mut(slab_idx) else {
        return;
    };
    while let Some(ev) = c.conn.poll() {
        match ev {
            QuicEvent::Connected => {
                if c.phase == ClientPhase::QuicHandshake {
                    if let Some(ctrl) = c.conn.streams().open(Dir::Uni) {
                        let _ = c.conn.send_stream(ctrl).write(&H3Static::get().control_settings);
                    }
                    if let Some(cs) = c.conn.streams().open(Dir::Bi) {
                        c.connect_stream = Some(cs);
                        let req = if c.is_streamer {
                            streamer_connect
                        } else {
                            viewer_connect
                        };
                        let _ = c.conn.send_stream(cs).write(req);
                        c.phase = ClientPhase::AwaitConnectResp;
                    }
                }
            }
            QuicEvent::ConnectionLost { reason } => {
                if c.phase != ClientPhase::Done {
                    if matches!(
                        c.phase,
                        ClientPhase::QuicHandshake
                            | ClientPhase::AwaitConnectResp
                            | ClientPhase::AwaitInitSnap
                    ) {
                        *handshaking = handshaking.saturating_sub(1);
                    }
                    if first_err.is_none() {
                        *first_err = Some(format!(
                            "client {} lost connection in phase {:?}: {reason}",
                            c.global_idx, c.phase as u8
                        ));
                    }
                    *failures += 1;
                    c.phase = ClientPhase::Done;
                }
            }
            QuicEvent::Stream(StreamEvent::Opened { dir }) => {
                while let Some(id) = c.conn.streams().accept(dir) {
                    if dir == Dir::Uni {
                        drain_stream(&mut c.conn, id);
                    }
                }
            }
            QuicEvent::Stream(StreamEvent::Readable { id }) => {
                if id.dir() == Dir::Uni {
                    drain_stream(&mut c.conn, id);
                    continue;
                }
                if Some(id) == c.connect_stream && c.phase == ClientPhase::AwaitConnectResp {
                    read_into(&mut c.conn, id, &mut c.rx_buf);
                    let mut reader = BufferReader::new(&c.rx_buf);
                    if let Ok(Some(frame)) = Frame::read_from_buffer(&mut reader) {
                        if matches!(frame.kind(), FrameKind::Headers) {
                            let ok = Headers::with_frame(&frame)
                                .ok()
                                .and_then(|h| SessionResponse::try_from(h).ok())
                                .is_some_and(|r| r.code().into_inner() == 200);
                            c.rx_buf.clear();
                            c.rx_buf.shrink_to_fit();
                            if ok {
                                if let Some(gs) = c.conn.streams().open(Dir::Bi) {
                                    c.game_stream = Some(gs);
                                    let hdr = encode_wt_bidi_hello(id, version);
                                    let len = wt_bidi_hello_len(id);
                                    let _ = c.conn.send_stream(gs).write(&hdr[..len]);
                                    c.phase = ClientPhase::AwaitInitSnap;
                                }
                            } else {
                                *handshaking = handshaking.saturating_sub(1);
                                if first_err.is_none() {
                                    *first_err = Some(format!("client {} non-200 CONNECT", c.global_idx));
                                }
                                *failures += 1;
                                c.phase = ClientPhase::Done;
                            }
                        }
                    }
                } else if Some(id) == c.game_stream {
                    read_into(&mut c.conn, id, &mut c.rx_buf);
                    process_game_frames(
                        slab_idx,
                        c,
                        now,
                        began,
                        step,
                        expected_echo_len,
                        pvp,
                        handshaking,
                        send_heap,
                        done_count,
                        failures,
                        first_err,
                        places,
                        join_times,
                        latencies_us,
                        total_received,
                        total_telem,
                        total_streamer_echoes,
                    );
                }
            }
            QuicEvent::DatagramReceived => {
                while let Some(d) = c.conn.datagrams().recv() {
                    // Idle datagrams have 1-byte qstream_id + 8-byte compact body = 9 bytes.
                    let _ = d;
                }
            }
            _ => {}
        }
    }
}

fn drain_stream(conn: &mut Connection, id: StreamId) {
    let mut recv = conn.recv_stream(id);
    if let Ok(mut chunks) = recv.read(true) {
        while let Ok(Some(_)) = chunks.next(4096) {}
    }
}

fn read_into(conn: &mut Connection, id: StreamId, buf: &mut Vec<u8>) {
    let mut recv = conn.recv_stream(id);
    if let Ok(mut chunks) = recv.read(true) {
        while let Ok(Some(ch)) = chunks.next(4096) {
            buf.extend_from_slice(&ch.bytes);
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn process_game_frames(
    slab_idx: usize,
    c: &mut SimClient,
    now: Instant,
    began: Instant,
    step: Duration,
    expected_echo_len: usize,
    pvp: bool,
    handshaking: &mut usize,
    send_heap: &mut BinaryHeap<Reverse<(Instant, usize)>>,
    done_count: &mut usize,
    failures: &mut usize,
    first_err: &mut Option<String>,
    places: &mut Vec<usize>,
    join_times: &mut Vec<Duration>,
    latencies_us: &mut Vec<u32>,
    total_received: &mut usize,
    total_telem: &mut usize,
    total_streamer_echoes: &mut usize,
) {
    let mut offset = 0usize;
    while c.rx_buf.len() - offset >= 2 {
        let len = u16::from_le_bytes([c.rx_buf[offset], c.rx_buf[offset + 1]]) as usize;
        if c.rx_buf.len() - offset < len + 2 {
            break;
        }
        let body = &c.rx_buf[offset + 2..offset + 2 + len];
        offset += len + 2;

        // Ignore 48-byte Streamer Crowd Telemetry frames except counting them!
        if len == 48 && body[0] == 0xFE {
            c.telemetry_frames += 1;
            *total_telem += 1;
            continue;
        }

        match c.phase {
            ClientPhase::AwaitInitSnap => {
                let count = body.get(3).copied().unwrap_or(0) as usize;
                let header_bytes = 18 + count * 6;
                if len <= header_bytes || body[0] != 1 || body[1] != 2 {
                    *handshaking = handshaking.saturating_sub(1);
                    if first_err.is_none() {
                        *first_err = Some(format!("client {} bad initial snapshot len={len}", c.global_idx));
                    }
                    *failures += 1;
                    c.phase = ClientPhase::Done;
                    break;
                }
                c.finish_pos = (len - header_bytes) as u8;
                c.joined_at = began.elapsed();
                c.phase = ClientPhase::Racing;
                *handshaking = handshaking.saturating_sub(1);
                send_heap.push(Reverse((c.send_at, slab_idx)));
            }
            ClientPhase::Racing => {
                if len != expected_echo_len {
                    if first_err.is_none() {
                        *first_err = Some(format!(
                            "client {} unexpected frame len={len} (expected {expected_echo_len})",
                            c.global_idx
                        ));
                    }
                    *failures += 1;
                    c.phase = ClientPhase::Done;
                    break;
                }
                let serial = u16::from_le_bytes([body[0], body[1]]) & 0x3fff;
                let pos = body[2] as usize;
                if serial <= c.prev_serial || c.received >= c.sent || pos != c.received + 1 {
                    if first_err.is_none() {
                        *first_err = Some(format!(
                            "client {} bad echo serial={serial} prev={} pos={pos} expected={}",
                            c.global_idx,
                            c.prev_serial,
                            c.received + 1
                        ));
                    }
                    *failures += 1;
                    c.phase = ClientPhase::Done;
                    break;
                }
                if pvp && !c.is_streamer && body[8] > 0 {
                    c.streamer_echoes_seen += 1;
                    *total_streamer_echoes += 1;
                }
                let sched = c.send_at + step * (c.received as u32);
                let lat_us = now.saturating_duration_since(sched).as_micros() as u32;
                latencies_us.push(lat_us);
                c.prev_serial = serial;
                c.received += 1;
                *total_received += 1;
            }
            ClientPhase::AwaitFinish => {
                let count = body.get(3).copied().unwrap_or(0) as usize;
                let expected_fin = 18 + count * 6;
                if len != expected_fin || body[1] != 3 || body[19] != c.finish_pos {
                    if first_err.is_none() {
                        *first_err = Some(format!(
                            "client {} bad finish frame len={len} flags={} pos={}",
                            c.global_idx,
                            body.get(1).copied().unwrap_or(0),
                            body.get(19).copied().unwrap_or(0),
                        ));
                    }
                    *failures += 1;
                    c.phase = ClientPhase::Done;
                    break;
                }
                let place = u32::from_le_bytes(body[14..18].try_into().unwrap()) as usize;
                c.place = place;
                c.phase = ClientPhase::Done;
                places.push(place);
                join_times.push(c.joined_at);
                *done_count += 1;
                c.conn.close(now, VarInt::from_u32(0), bytes::Bytes::new());
            }
            _ => {}
        }
    }
    if offset > 0 {
        c.rx_buf.drain(..offset);
        if c.rx_buf.is_empty() && c.rx_buf.capacity() > 64 {
            c.rx_buf = Vec::new();
        }
    }
}
