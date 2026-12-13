# Kayber races

## Hosted rooms

Open [Race](https://www.alexpruteanu.cloud/kayber/#race). Create a private room and copy the link. Anyone with the link may join while the lobby is open. The first connected player hosts. When that player disconnects the next connected player becomes host. The host can start with 2–10 racers and choose a rematch after the round. Find opponent pairs two people in the public queue. Bots and ghost races remain available offline.

The web app uses one WebSocket per active room. Matchmaking uses a separate short connection. The JavaScript poll function reads memory and makes no HTTP request. The server chooses a passage and starts after 3.5 seconds. Race duration is limited to 180 seconds. Correct mistakes to advance. The client reports positions, not text. Server arrival determines finish order. Network latency matters. This is casual scoring, with no identity verification or proof of typing. A disconnect removes the racer from the room including results.

The Cloudflare Worker routes by a random room identifier. Race state is transient. A separate Durable Object retains the UTC day and admission count. In rooms/wrangler.toml, DAILY_CONNECTIONS defaults to 64 across all rooms. Set it to 0 and redeploy to block new admissions. Each valid upgrade attempt, including a full room or matchmaking connection, uses one admission until exhausted. Existing sockets expire after ten minutes. The quota protects room capacity. Rejected requests can still incur charges. Set account-level spending limits for Workers and Durable Objects separately in Cloudflare Billing.

From the repository root, run `make web` to build the frontend. Run `cd rooms && wrangler deploy` to update the hosted service. The frontend uses the endpoint in web/rooms.js. Allow only trusted frontend origins in worker.js.

## Native HTTP/3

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

## One scheduled audience race

Set KAYBER_EVENT_START to a future Unix timestamp in seconds within 24 hours. This selects event-only mode for the server process. For example, to open a local event two minutes from now, run the following.

```sh
export KAYBER_EVENT_START=$(($(date +%s) + 120))
echo "http://127.0.0.1:8080/#event=$KAYBER_EVENT_START"
cargo run --release --locked --manifest-path rooms/quic/Cargo.toml
```

Share the same event URL with everyone on a configured host. Entries open five minutes before the start and close at the start. KAYBER_MAX_CONNECTIONS defaults to 128 with a maximum setting of 100000. Each admission consumes one event slot, including a disconnect. Reconnecting does not recover a slot. Unfinished entries retain their last position. No automatic scaling, persistence or cross-host coordination is provided.

One atomic byte stores each racer's position. Once per second a single scan computes the leader and the number ahead at each position. Equal progress shares a provisional rank. Finish order uses an atomic counter. Player updates are throttled to once per second plus the reliable finish message. Each racer sees personal rank and the leader. There is no broadcast of a complete player list.

```sh
cargo test --release --locked --manifest-path rooms/quic/Cargo.toml -- --nocapture
```

The 100000-player test covers progress updates, ranking and packet construction in memory. It excludes QUIC, encryption, handshakes, sockets and bandwidth. Measure those on a provisioned host before increasing capacity. At 100000 active racers, one 13-byte update per second for 180 seconds is 234 MB outbound payload before lobby traffic and protocol overhead. Cloudflare billing policies do not cap a separately hosted Rust process.

For the ten-browser room check, start both local servers in private-room mode. With Playwright installed and Chromium available, run `KAYBER_PIN='[...printed bytes...]' node rooms/test-quic.cjs` from the repository root. Set CHROMIUM to use a system browser. This exercises the web transport adapter, ten joins, overflow rejection, timing, host transfer, rematch and pairing.
