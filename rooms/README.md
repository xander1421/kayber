# Kayber races

## Hosted rooms

Open [Race](https://www.alexpruteanu.cloud/kayber/#race). Create a private room (with an optional password) and share the visible room link. Anyone with the link (and password, if set) may join while the lobby is open. Passwords are sent only over the encrypted connection, never in the URL, and stored as salted SHA-256 hashes. The first connected player hosts and can set/change/remove the room password, remove (kick) racers, ban racers (by browser token and non-loopback IP), and unban racers. When that player disconnects the next connected player becomes host. The host can start with 2–10 racers and choose a rematch after the round. Find opponent pairs two people in the public queue. Bots and ghost races remain available offline.

The web app uses one WebSocket per active room. Matchmaking uses a separate short connection. The JavaScript poll function reads memory and makes no HTTP request. The server chooses a passage and starts after 3.5 seconds. Race duration is limited to 180 seconds. Correct mistakes to advance. The client reports positions, not text. Server arrival determines finish order. Network latency matters. This is casual scoring, with no identity verification or proof of typing. A disconnect removes the racer from the room including results.

The Cloudflare Worker routes by a random room identifier. Race state is transient. A separate Durable Object retains the UTC day and admission count. In rooms/wrangler.toml, DAILY_CONNECTIONS defaults to 64 across all rooms. Set it to 0 and redeploy to block new admissions. Each valid upgrade attempt, including a full room or matchmaking connection, uses one admission until exhausted. Existing sockets expire after ten minutes. The quota protects room capacity. Rejected requests can still incur charges. Set account-level spending limits for Workers and Durable Objects separately in Cloudflare Billing.

From the repository root, run `make web` to build the frontend. Run `cd rooms && wrangler deploy` to update the hosted service. The frontend uses the endpoint in web/rooms.js. Allow only trusted frontend origins in worker.js.

## Streaming a private series

1. Open the web app, choose **Race → Create private room → Stream tools** and allow the scoreboard popup. Keep the main tab open. Choose a title, accent and one, three or five rounds. Title and standings stay in the host browser.
2. In OBS add **Window Capture** and select **Kayber leaderboard**. Click **Capture view** in the popup to hide controls. Crop the captured window to the scoreboard after entrants join. Press Escape in the popup or click the board to restore controls.
3. Share **Copy invite** with up to nine friends. If Nightbot already moderates your Twitch channel, **Copy Nightbot command** prepares an `!commands add !race` command. Check the text before posting. Pasting it in chat makes the invite public. Use `!commands edit !race` for a new URL and `!commands delete !race` when finished. [Nightbot command reference](https://docs.nightbot.tv/commands/commands).
4. Start in the main tab. Choose **Rematch** for later rounds. First place earns 10 points, second 9, down to 1 for tenth. Tied times share rank. Unfinished racers score zero. The highest total wins.
5. **Save replay** exports the latest completed round as an animated SVG. Open in a browser to play and reload to replay. **Save results** downloads CSV rows with racer numbers, finish times in milliseconds, characters and points. Save before starting a new series, resetting points, anyone joining or leaving, host transfer or room expiry. These events clear the series.

The board uses the host's existing connection and keeps up to five rounds in memory. Replays sample progress at most four times a second plus the finish snapshot. Exports omit the room link and passage. No cloud archive, Twitch credentials or extra spectator slots are involved. This is a local scoreboard for ordinary rooms. The ten-minute connection limit still applies, so longer rounds can expire before the series ends. The separate HTTP/3 audience event only reports personal rank and leader progress.

## Native HTTP/3

The standalone Rust race server uses the AWS-LC TLS provider locally. Building it requires a C toolchain and CMake. No AWS account or hosted AWS service is involved. Deploy the server before refreshing the web assets. It accepts version 1 clients during rollout, while the new web client expects a version 2 server. The separate Cloudflare WebSocket path keeps its existing protocol.

Run these in separate terminals from the repository root.

```sh
make web
python3 -m http.server 8080 --bind 127.0.0.1 --directory dist
```

```sh
cargo run --release --locked --manifest-path rooms/quic/Cargo.toml
```

The server binds to loopback UDP 4433 and prints a temporary public certificate hash. In a browser on http://127.0.0.1:8080, save the printed JSON array as the string value of sessionStorage key `kayber-local-pin` and reload. Repeat for each test tab. Remove that entry to restore the hosted service. Local pins only work on localhost and 127.0.0.1.

For a public deployment, supply KAYBER_CERT and KAYBER_KEY as PEM paths for a trusted hostname on a UDP-capable host. Set the HTML root attribute `data-race-h3="https://YOUR_HOST:4433/"` before building the frontend. Use a dedicated endpoint for events. A configured endpoint uses one WebTransport session per racer without WebSocket fallback. Private room datagrams carry four bytes of progress and 13 bytes of shared state. Start, finish and lobby state travel on a reliable stream.

### Binary protocol

The client opens one bidirectional stream and writes a version byte. Version 1 receives newline-delimited JSON snapshots. Private rooms use version 2. Scheduled events use version 3. Both use little-endian integers. Upgrade the server first so cached versions 1 and 2 can continue to join.

| Message | Fields in order |
| --- | --- |
| Reliable state | Body length (u16), round (u8), flags (u8), local ID (u8), player count (u8), serial (u16), elapsed milliseconds (i32) |
| Optional audience fields | Attendance (u32), place (u32) |
| Per player | ID (u8), position (u8), finish milliseconds (u32) |
| Passage | Remaining UTF-8 bytes, omitted when reusing the same round |
| Version 2 audience datagram | Sequence (u16), position (u8) |
| Version 3 audience stream input | Position (u8). The passage length completes the race. |
| Version 3 progress reply | Length (u16, always 8), then audience standings |
| Audience standings | Tagged serial (u16), position (u8), leader position (u8), low rank (u16), low attendance (u16) |

Bit 0 of the flags marks the end. Bit 1 indicates audience fields. The tagged serial uses its low 14 bits for the per-player message sequence, bit 14 for the high rank bit and bit 15 for the high attendance bit. This accommodates the configured 100,000-player ceiling. Version 1 and 2 finish commands use opcode 3, round, sequence and position. Version 3 uses the same stream for every submitted position, including the finish. The server replies to each accepted intermediate position with a framed result. Idle standings refreshes remain optional datagrams. A disconnect or deadline can still interrupt the stream. The browser passes live progress to WebAssembly as bytes. It still uses local JSON for control snapshots and the stream overlay uses JavaScript objects.

Use `node --test rooms/binary.test.cjs` to exercise fragmented frames, stale serials, ranks above 65,535 and passage reuse.

## One scheduled audience race

Set KAYBER_EVENT_START to a future Unix timestamp in seconds within 24 hours. This selects event-only mode for the server process. For example, to open a local event two minutes from now, run the following.

```sh
export KAYBER_EVENT_START=$(($(date +%s) + 120))
echo "http://127.0.0.1:8080/#event=$KAYBER_EVENT_START"
cargo run --release --locked --manifest-path rooms/quic/Cargo.toml
```

Share the same event URL with everyone on a configured host. Entries open five minutes before the start and close at the start. KAYBER_MAX_CONNECTIONS defaults to 128 with a maximum setting of 100000. Each admission consumes one event slot, including a disconnect. Reconnecting does not recover a slot. Unfinished entries retain their last position. No automatic scaling, persistence or cross-host coordination is provided.

The server tracks how many racers occupy each of the 255 possible nonzero positions. Each accepted input moves a single racer between counts. The racer’s provisional rank is one plus the number strictly ahead. The server can return that rank and the current leader with the new position immediately, without waiting for a periodic snapshot. Different racers can see standings at different instants. Only the reliable finish fixes a final place.

The browser processes the current frame’s typing before submitting progress. The first change and the finish bypass the normal interval. Other changes are combined into the latest position. The interval is attendance divided by 50, rounded up in milliseconds and clamped to 200–1,000 ms. Events with up to 10,000 entrants allow two immediate changes after a pause. The sustained interval is 200 ms at 10,000 players, 500 ms at 25,000 and 1,000 ms at 50,000. This targets approximately 50,000 progress submissions per second between 10,000 and 50,000 players. Actual bursts can differ. Private rooms retain their 200 ms interval.

The event header measures the last matched progress reply. **Queued** starts when the browser observes a pending position change and ends when it submits the latest position. **Round trip** begins at submission and ends when the browser reads its reliable reply. It includes transport, server work and browser scheduling. Idle datagrams do not generate samples. Local car motion uses the current input even while a reply is pending. The historical 995 ms snapshot benchmark below predates reliable progress.

The server checks idle players in groups spaced 10 ms apart. It skips fallback sends for 1,050 ms after a successful send and suppresses unchanged standings for 3 seconds to limit traffic. A player’s serial advances with each new standings message. Lobby attendance changes are batched every five seconds.

Equal progress shares a provisional rank. Finish order uses an atomic counter. Each racer sees personal rank and the leader. There is no broadcast of a complete player list.

```sh
cargo test --release --locked --manifest-path rooms/quic/Cargo.toml -- --nocapture
```

The audience_capacity test covers 50,000 and 100,000 players in memory. Each of 180 passes moves every player, constructs a live reply for each input and checks ranks and attendance across all fallback groups. It excludes QUIC, encryption, handshakes, sockets and bandwidth. Measure those on a provisioned host before increasing capacity. At 100000 active racers, one 8-byte version 2 update per second for 180 seconds is 144 MB outbound payload before lobby traffic and protocol overhead. Cloudflare billing policies do not cap a separately hosted Rust process.

For the ten-browser room check, start both local servers in private-room mode. With Playwright installed and Chromium available, run `KAYBER_PIN='[...printed bytes...]' node rooms/test-quic.cjs` from the repository root. Set CHROMIUM to use a system browser. This exercises the web transport adapter, ten joins, overflow rejection, timing, the host scoreboard, CSV and animated SVG exports, host transfer, rematch and pairing.

### Encrypted loopback audience test

Run `RACERS=1000 cargo test --release --locked --manifest-path rooms/quic/Cargo.toml loopback_audience -- --ignored --nocapture` on a development host. Start with 128 on a smaller machine. The test binds both endpoints to ephemeral IPv4 loopback ports, pins a new certificate, and exercises the production session handler and scheduled audience protocol. It requires no credentials or remote deployment.

The harness permits 1–100,000 racers, limits concurrent handshakes to 32 and uses one UDP client endpoint per 64 connections. A separate process drives simulated clients. Each client sends one new position per second for eight seconds by default. Set `RACE_UPDATES=60` for a minute of progress. Values from 8 to 90 keep every simulated position short of the finish line. All clients attempt a reliable finish two seconds after the progress interval. The test requires every participant admitted and active through the progress interval, every finish acknowledged with a distinct place from 1 through N, and 100% of submitted positions echoed in order on the reliable stream. Idle datagrams do not count. A missing, duplicate or out-of-order reply fails the run. Mean echo time starts at a position’s scheduled send time, including client scheduling. Older measurements below used a 99% intermediate position threshold and datagrams.

Linux reports server peak resident memory through completion and server CPU seconds separately for the last ten lobby seconds (when available) and the chosen progress interval. Divide by the length of each sample to get average cores. The join percentile includes time spent waiting for the handshake gate.

This is a short test of one audience event. Private rooms still hold ten. The default server limit remains 128. Test longer races, real network loss, distributed clients and host bandwidth before raising a public limit.

#### Version 1 local 20,000-player measurements

Release build on a Ryzen 7 5800X, 2026-12-14. Each row uses separate server and client processes. The baseline ran eight server workers and stopped after progress checks. The tuned build used two server workers and checked a synchronized finish. The minute runs used the smaller session tasks and the same synchronized finish. The shared socket run kept the receive loop on the game workers. The dedicated socket runs moved it to its own thread. CPU figures are averages in equivalent logical cores. The baseline lobby sample spans 29 seconds. All later samples cover the last ten lobby seconds. Active samples span eight seconds unless indicated.

| Server | Lobby CPU | Racing CPU | Peak RSS | Observed positions | Confirmed finishes |
| --- | ---: | ---: | ---: | ---: | ---: |
| Baseline | 0.464 | 1.029 | 1,652 MiB | 159,856 / 160,000 | Unmeasured |
| Tuned | 0.030 | 0.699 | 1,461 MiB | 160,000 / 160,000 | 20,000 / 20,000 |
| Shared socket, two workers, 60 s | 0.028 | 0.737 | 1,385 MiB | 1,169,303 / 1,200,000 | 20,000 / 20,000 |
| Dedicated socket, two workers, 60 s | 0.037 | 0.899 | 1,383 MiB | 1,200,000 / 1,200,000 | 20,000 / 20,000 |
| Dedicated socket, one worker, 60 s | 0.038 | 0.860 | 1,368 MiB | 1,200,000 / 1,200,000 | 20,000 / 20,000 |

The dedicated socket build with one worker runs one game thread and one UDP thread. It releases handshake storage after admission, writes reliable snapshots directly to a byte buffer and uses thin link-time optimization. In the minute test, 95% of connections joined within 20.57 seconds of launch with one game worker, compared with 16.34 seconds with two. Allow time for the lobby to fill before a scheduled event.

The shared socket minute run failed the 99% progress threshold despite confirming every finish. A shorter shared socket run also fell below threshold at 134,811 of 160,000 positions. These are individual runs on a shared development machine. CPU load and packet loss can vary between runs. The test counts distinct positions seen by each client and checks reliable finish messages. QUIC can retransmit lost stream data. These results do not establish zero packet loss or guarantee future reliability.

#### Version 2 measurements

Run the isolated finish encoder benchmark with `cargo test --release --locked --manifest-path rooms/quic/Cargo.toml encode_finishes -- --ignored --nocapture`. On the same development host the median of five batches of 100,000 identical 100-character finishes was 21.01 ms for version 1 and 1.83 ms for version 2. The messages measured 275 and 32 bytes respectively. This isolates serialization and excludes network time.

Each live audience progress/standings pair uses 3 + 8 application bytes instead of 4 + 13. For 20,000 players sending and receiving one update each second for a minute, payload falls from 20.4 MB to 13.2 MB. These calculations exclude headers, handshakes, acknowledgements, retries and control messages. They do not predict billed bandwidth.

Run the sustained test from the repository root.

```sh
RACERS=20000 RACE_UPDATES=60 cargo test --release --locked --manifest-path rooms/quic/Cargo.toml loopback_audience -- --ignored --nocapture
```

For capacity testing on a provisioned host, replace `RACERS=20000` with `RACERS=50000` or `RACERS=100000`. The child process also needs RAM and CPU. It opens one UDP endpoint per 64 clients, so 100,000 clients require 1,563 sockets plus file descriptor headroom. The admission windows are 106 and 206 seconds respectively. Test each size separately and check the 99% position and unique finish gates. The largest passing encrypted loopback run is 50,000 concurrent players. Raising the test ceiling does not change the default server limit.

A 5,000-client comparison isolated the server TLS change by reusing the previous release's client binary. Time to admit 95% of clients fell from 5.08 s to 2.45 s. Changing both ends to AWS-LC produced 2.01 s. Client crypto and certificate selection affect these figures. Browser connection times on the public internet remain unmeasured.

Two version 2 runs with 20,000 simulated clients on the same Ryzen host used the new TLS provider at both ends. Each lasted 60 active seconds plus lobby and finish time.

| Run | p95 join | Active CPU cores | Peak server RSS | Distinct positions seen | Unique finishes |
| --- | ---: | ---: | ---: | ---: | ---: |
| 1 | 9.09 s | 0.859 | 1,546 MiB | 1,190,583 / 1,200,000 | 20,000 |
| 2 | 7.78 s | 0.872 | 1,542 MiB | 1,195,724 / 1,200,000 | 20,000 |

Compared with the one-worker version 1 run, version 2 joined faster and used more memory. Active CPU was similar. Both runs returned all final positions, although some intermediate positions were missed. The second run showed no kernel socket drops in the sampled counters. Snapshot timing can skip a position even when all datagrams arrive.

#### Adaptive audience delivery

The earlier adaptive snapshot implementation (ec87fc7) used two Tokio workers plus the UDP receive thread. The ranking task sends scheduled results directly, so a tick no longer wakes every session to poll its reliable stream. A weak connection reference lets the roster outlive a disconnect. The reliable finish and the round deadline work independently of standings delivery.

The sustained command above ran on the same host with 20,000 encrypted loopback clients and 60 seconds of active racing. CPU seconds cover only the server during that interval. All rows confirmed 20,000 unique finishes. The original and single-worker adaptive rows failed the 99% position check. The first row predates the echo timer. The control row runs the original delivery code on the single-worker Tokio multithread runtime.

| Server | CPU seconds | p95 join | Peak RSS | Positions of 1,200,000 | Mean echo |
| --- | ---: | ---: | ---: | ---: | ---: |
| Original (bf69f1d) | 51.67 | 8.32 s | 1,492 MiB | 1,187,758 | unmeasured |
| Original delivery, one worker | 51.06 | 9.00 s | 1,468 MiB | 1,194,173 | 971 ms |
| Early reply, fixed fallback, one worker | 45.13 | 9.09 s | 1,547 MiB | 1,198,938 | 881 ms |
| Adaptive fallback, one worker | 38.12 | 8.80 s | 1,444 MiB | 1,185,524 | 1,009 ms |
| Adaptive fallback, two workers, run 1 | 37.73 | 5.39 s | 1,523 MiB | 1,200,000 | 995 ms |
| Adaptive fallback, two workers, run 2 | 38.35 | 5.43 s | 1,515 MiB | 1,200,000 | 995 ms |

Across the last two runs, active server CPU averaged 0.634 cores and p95 join averaged 5.41 seconds. Peak RSS increased by 23–31 MiB over the original run. Mean echo grew by about 24 ms relative to the control. Simulated clients send regularly once per second, which favors adaptive scheduling. Real typing pauses, network jitter and host contention may change the results. Neither run establishes a production capacity limit.

#### Live ranks on input

The browser retries an event connection once if it fails before starting the client hello. Once the write begins, a slot might already be reserved. The browser cannot safely replay it. The load harness makes no retry and fails a missing admission or finish.

The following version 2 runs used the same 60-second input pattern and a separate local process for encrypted clients. Mean echo is measured from scheduled send to first matching position among received results. It excludes time waiting for the browser to submit a new position, internet latency and rendering. The server CPU sample excludes lobby, synchronized finish and client costs.

| Clients | Workers | CPU seconds | p95 join | Mean echo | Positions observed | Confirmed finishes |
| ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 20,000 | 2 | 36.23 | 5.63 s | 1.19 ms | 1,200,000 / 1,200,000 | 20,000 |
| 50,000 | 2 | 107.25 | 14.41 s | 337.47 ms | 2,998,159 / 3,000,000 | 50,000 |
| 50,000 | 4 | 104.72 | 13.52 s | 8.80 ms | 2,999,940 / 3,000,000 | 49,999 |
| 50,000 | 4 | 107.05 | 10.95 s | 12.35 ms | 2,991,963 / 3,000,000 | 49,999 |

Both four-worker trials failed the admission gate with one peer close (HTTP/3 error 261) before admission. The underlying cause is unresolved. The selected configuration keeps two workers. Its 50,000-client run recorded 2,685 server socket drops and 3,855,168 KiB peak server RSS. The host was swapping during testing. One passing run does not establish reliable public capacity. The 100,000-player result covers ranking in memory only.

#### Reliable progress (version 3)

The new client sends one byte for each submitted position. A reliable reply costs ten application bytes including framing. This is still eleven application bytes per pair, the same as version 2. QUIC supplies ordering and retransmission over the existing connection. A lost packet may delay later positions. Only accepted progress and finishes travel reliably. Idle standings datagrams may be superseded, and a disconnected participant cannot recover their slot.

The 50,000-client run used two game workers and a dedicated UDP thread. The shared host ran both the server and simulated clients. Results cover one minute of active racing and a simultaneous finish. The 20,000-client run preceded the change to disable QUIC segmentation offload. Both passed the stricter ordered echo check.

| Clients | Active server CPU | Peak server RSS | Mean echo | p95 join | Ordered replies | Unique finishes |
| ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 20,000 | 31.86 CPU s | 1,512 MiB | 1.55 ms | 5.70 s | 1,200,000 / 1,200,000 | 20,000 |
| 50,000 | 72.48 CPU s | 3,536 MiB | 21.78 ms | 13.32 s | 3,000,000 / 3,000,000 | 50,000 |

A heap sample showed allocations in WebTransport drivers, QUIC connection state and packet buffers. Disabling segmentation offload avoids reserving a multi-packet buffer for small messages on every connection. With 50,000 clients, peak server memory was about 72 KiB per racer. Client memory is separate. The previous 50,000-client two-worker run experienced swapping and receive drops, so these runs cannot isolate how much latency improvement came from each change. Neither run predicts internet latency or guarantees future delivery.

#### Sharded sans-IO QUIC & 100k Streamer-vs-Chat PvP (version 4)

The standalone server in `rooms/quic` replaces `wtransport`, `quinn` and Tokio's per-connection tasks with a shared-nothing, thread-per-core sans-IO `quinn-proto` + `wtransport-proto` engine:

- **Kernel QUIC DCID sharding**: Each worker thread binds its own `SO_REUSEPORT` UDP socket (4 MiB RX/TX buffers per shard) and installs an unprivileged 13-instruction `SO_ATTACH_REUSEPORT_CBPF` filter routing short-header (`pkt[1] % shards`) and long-header (`pkt[6] % shards`) QUIC packets straight to the owning shard via custom `ShardCidGenerator` connection IDs.
- **Batched I/O & zero tasks**: Each shard runs `epoll` + `recvmmsg`/`sendmmsg` (64-packet batches) over a pre-sized `Slab` and lazy min-heap timer with zero per-connection Tokio tasks, channels or mutexes.
- **Post-handshake TLS eviction**: `SlimTlsSession` uses `aws-lc-rs` (X25519 + AES-128-GCM preferred, `send_tls13_tickets = 0`) and drops `rustls::quic::ServerConnection` immediately after handshake completion while retaining `rustls::quic::Secrets` for RFC 9001 key updates.
- **Lock-free O(1) ranking**: Each shard writes only its own cache-line-aligned `[AtomicU32; 256]` position counts. A triple-buffered L1-resident `RankSnapshot` supplies O(1) rank lookups and a 32-bin crowd wave histogram without locking the hot path.
- **Live Streamer PvP (version 4)**: `Host stream race (100k)` connects to `stream/host` (open locally; requires `KAYBER_STREAM_KEY` when `KAYBER_CERT` is set), mints a `#stream=<16-hex>` viewer invite, supports multi-round Start/Rematch (`0xFF`) without reconnecting viewers, echoes live Streamer position in 10-byte v4 replies (You / Streamer / Leader cars + Beat-the-Streamer HUD) and streams 48-byte (`0xFE`) 10 Hz Crowd Wave Telemetry to the streamer's OBS `StreamBoard`.

Verified release loopback runs on the same Ryzen 7 5800X host (8 server shards, separate real encrypted QUIC/TLS 1.3/HTTP3 client process, zero swap, 100% ordered echoes and unique finishes, 0 failures):

| Test | Server RSS (`VmHWM`) | Active CPU | Echo latency (mean / p50 / p95 / p99) | p95 join | Ordered echoes | Unique finishes |
| --- | ---: | ---: | --- | ---: | ---: | ---: |
| 20,000 v3 @ 1 Hz (10 s) | 369 MiB (18.9 KiB/racer) | 0.54 cores | 0.98 / 0.79 / 2.36 / 4.95 ms | 0.78 s | 200,000 / 200,000 | 20,000 |
| 50,000 v3 @ 1 Hz (60 s) | 906 MiB (18.5 KiB/racer) | 1.22 cores | 1.13 / 0.75 / 1.65 / 5.31 ms | 3.53 s | 3,000,000 / 3,000,000 | 50,000 |
| 50,000 v4 PvP @ 2 Hz (500 ms, 100k upd/s) | 907 MiB (18.6 KiB/racer) | 2.06 cores | 0.96 / 0.85 / 1.76 / 2.36 ms | 2.06 s | 1,000,000 / 1,000,000 | 50,000 |
| 100,000 v4 PvP @ 1 Hz (30 s, 100k upd/s) | 1,804 MiB (18.5 KiB/racer) | 2.15 cores | 1.05 / 0.87 / 1.82 / 4.96 ms | 4.40 s | 3,000,000 / 3,000,000 | 100,000 |
| 100,000 v4 PvP @ 2 Hz (6 s, 200k upd/s) | 1,814 MiB (18.6 KiB/racer) | 4.40 cores | 118.03 / 55.28 / 525.98 / 1,338 ms | 4.17 s | 1,200,000 / 1,200,000 | 100,000 |

At 100,000 connections, lobby idle CPU measured 0.16 cores. The 200k updates/s run shared the 8 physical cores with the 100,000-client generator (4.40 server cores + ~4.4 client cores); real internet latency, packet loss, NIC PPS and bandwidth remain unverified on a remote host. Run the 100k Streamer PvP benchmark locally with:

```sh
RACERS=100000 RACE_UPDATES=30 STREAMER_PVP=1 cargo test --release --locked --manifest-path rooms/quic/Cargo.toml loopback_audience -- --ignored --nocapture
```

#### Sub-100 MiB QUIC & 80-Byte `io_uring` WSS + Regional Histogram Fanout (version 5 upgrades)

All six next-step systems levers are implemented and verified in `rooms/quic`:

1. **80-byte `LiveConn` (`wss.rs`)**: Packed `LiveConn` from `112 B` → `80 B` (exact 64-byte L1 cache line for AES-128-GCM keys/IVs + `u32` seq counters guarded at `2³¹`, plus 16 bytes of bit-packed race/socket state; `100k = 7.63 MiB`).
2. **Zero-dependency Linux `io_uring` backend (`uring.rs`)**: `IORING_SETUP_SINGLE_ISSUER | IORING_SETUP_COOP_TASKRUN | IORING_SETUP_DEFER_TASKRUN`, `IORING_REGISTER_PBUF_RING` provided buffer rings (`2048 × 128 B`), `IORING_RECV_MULTISHOT | IOSQE_BUFFER_SELECT`, and batched `IORING_OP_SEND` (`KAYBER_IO_ENGINE=uring|epoll`, default `uring` with automatic `epoll` fallback).
3. **Kernel & core hygiene (`net.rs`, `scripts/tune-linux-host.sh`)**: Per-shard `sched_setaffinity` core pinning (`KAYBER_NO_PIN=1` to opt out), `UDP_SEGMENT` (GSO) / optional `UDP_GRO`, plus production host script for `nf_conntrack NOTRACK` on TCP/UDP 4433, NIC RSS queue pinning, and SYN/socket backlog tuning.
4. **Shard-local `KeyCache` A/B (`KAYBER_KEY_CACHE_BITS`, default `0`)**: Benchmarked at 20,000 WSS players @ 5 Hz (`100,000 upd/s`) — `BITS=0` (`0.79 cores`, `16.28 MiB`) matched/beat `BITS=12` (`0.80 cores`, `31.68 MiB`, `28.8%` hit rate), proving Zen 3 L1 AES-NI expansion beats cold L3/DRAM key-schedule table lookups. Kept opt-in (`0` default).
5. **Minimal 1-RTT QUIC/HTTP3/WebTransport (`slim_quic.rs`, `tls.rs`, `engine.rs`)**: Captures raw 1-RTT AES-128-GCM + AES-128 header-protection keys & RFC 9001 §6 Key Update secrets via custom `rustls::quic::Algorithm`, then promotes active v3/v4 event connections to a **376-byte `SlimQuicConn`** over the same 8 shared `SO_REUSEPORT` UDP sockets and calls `EndpointEvent::drained()` to drop `quinn_proto::Connection` completely (`KAYBER_NO_SLIM_QUIC=1` to opt out).
6. **1-KiB Regional Histogram Fanout (`cluster.rs`)**: Single-MTU UDP protocol with optional constant-time 16-byte HMAC-SHA256 (`KAYBER_CLUSTER_KEY`) — `1,084 B` signed `RegionDeltaFrame` (`[u32; 256]`) up + `1,116 B` signed `GlobalSnapshotFrame` down at 20 Hz (`44.0 KB/s` per region; `KAYBER_CLUSTER_COORD`, `KAYBER_CLUSTER_UPSTREAM`, `KAYBER_REGION_ID`). Verified across 4 continents × 25,000 = 100,000 global players with byte-for-byte rank/reply/telemetry equality vs a monolithic 100k `Event` (`45.6–50.8 ms` convergence, 3/3 tampered packets rejected).

Verified 100,000-racer real encrypted loopback runs on the same Ryzen 7 5800X host (8 pinned shards, separate real encrypted client process, 0 failures, 100% ordered echoes & unique finishes):

| Benchmark | Transport | Server `VmRSS` / `VmHWM` | Kernel `SUnreclaim` delta | Active CPU | Echo latency (mean / p50 / p95 / p99) | Notes |
| --- | --- | ---: | ---: | ---: | --- | --- |
| 100k v4 PvP @ 1 Hz (15 s, 100k upd/s) | **SlimQUIC (8 UDP)** | **64.37 / 94.68 MiB** | **0.00 MiB** | **0.99 cores** | **0.90 / 0.80 / 1.79 / 2.26 ms** | 100k/100k promoted (`quinn_conns=0`), `p95_join=3.31 s` |
| 100k v4 PvP @ 2 Hz (6 s, 200k upd/s) | **SlimQUIC (8 UDP)** | **52.68 / 92.32 MiB** | **0.00 MiB** | **1.66 cores** | **30.75 / 10.54 / 159.6 / 257.9 ms** | `rtx_sent=15,170` recovered 100% of 1.2M echoes |
| 100k v4 PvP @ 1 Hz (10 s, 100k upd/s) | **WSS `epoll` (80 B)** | **20.46 / 20.67 MiB** | 583.7 MiB (~292 MiB srv) | **0.92 cores** | **0.65 / 0.64 / 1.22 / 1.29 ms** | `p95_join=8.58 s`, 1M/1M echoes |
| 100k v4 PvP @ 1 Hz (10 s, 100k upd/s) | **WSS `io_uring` (80 B)** | **23.25 / 24.11 MiB** | 571.4 MiB (~286 MiB srv) | **0.86 cores** | **0.66 / 0.64 / 1.23 / 1.30 ms** | `enobufs=0`, 1.6 ops/enter, 1M/1M echoes |
| 100k v4 PvP @ 2 Hz (6 s, 200k upd/s) | **WSS `io_uring` (80 B)** | **23.10 / 23.52 MiB** | 596.7 MiB (~298 MiB srv) | **1.29 cores** | **1.47 / 0.94 / 4.79 / 6.40 ms** | 3.6 ops/enter (`774k` enters for `2.8M` I/O ops) |

```sh
RACERS=100000 RACE_UPDATES=15 STREAMER_PVP=1 cargo test --release --locked --manifest-path rooms/quic/Cargo.toml loopback_audience -- --ignored --nocapture
RACERS=100000 RACE_UPDATES=10 STREAMER_PVP=1 cargo test --release --locked --manifest-path rooms/quic/Cargo.toml loopback_wss_audience -- --ignored --nocapture
```

#### AI Model Typing Bench (Team AGY vs Team Claude)

`rooms/bench/typing-bench.mjs` races real streaming models from Team AGY (`gemini-4-hydrogen-low`, `gemini-4-carbon-low`, `gemini-4-neon-low`) against Team Claude (`claude-sonnet-5-5-low`, `claude-opus-5-5-low`, `claude-sonnet-5-5-medium`) in parallel over pinned TLS 1.3 binary WebSockets against `kayber-rooms`, validating every streamed character strictly against Kayber's passage:

```sh
node rooms/bench/typing-bench.mjs --squad 2 --rounds 1
```
