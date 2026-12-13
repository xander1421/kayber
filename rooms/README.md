# Kayber races

## Hosted rooms

Open [Race](https://www.alexpruteanu.cloud/kayber/#race). Create a private room and copy the link. Anyone with the link may join while the lobby is open. The first connected player hosts. When that player disconnects the next connected player becomes host. The host can start with 2–10 racers and choose a rematch after the round. Find opponent pairs two people in the public queue. Bots and ghost races remain available offline.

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

One atomic byte stores each racer's position. The lobby refreshes changed attendance at five-second intervals and the browser runs the countdown. Once per second during a race, a single scan records positions, the leader and the number ahead at each position. The server sends that snapshot in groups spaced 10 ms apart. At maximum group count the last group receives the same ranking up to 790 ms later, before network delay. If position, rank, leader and attendance are unchanged, the server skips repeat datagrams for up to two ticks. It refreshes on the third tick to recover from lost updates. The reliable finish bypasses this filter.

Equal progress shares a provisional rank. Finish order uses an atomic counter. Player updates are throttled to once per second plus the reliable finish message. Each racer sees personal rank and the leader. There is no broadcast of a complete player list.

```sh
cargo test --release --locked --manifest-path rooms/quic/Cargo.toml -- --nocapture
```

The 100000-player test covers progress updates, ranking and packet construction in memory. It excludes QUIC, encryption, handshakes, sockets and bandwidth. Measure those on a provisioned host before increasing capacity. At 100000 active racers, one 13-byte update per second for 180 seconds is 234 MB outbound payload before lobby traffic and protocol overhead. Cloudflare billing policies do not cap a separately hosted Rust process.

For the ten-browser room check, start both local servers in private-room mode. With Playwright installed and Chromium available, run `KAYBER_PIN='[...printed bytes...]' node rooms/test-quic.cjs` from the repository root. Set CHROMIUM to use a system browser. This exercises the web transport adapter, ten joins, overflow rejection, timing, the host scoreboard, CSV and animated SVG exports, host transfer, rematch and pairing.

### Encrypted loopback audience test

Run `RACERS=1000 cargo test --release --locked --manifest-path rooms/quic/Cargo.toml loopback_audience -- --ignored --nocapture` on a development host. Start with 128 on a smaller machine. The test binds both endpoints to ephemeral IPv4 loopback ports, pins a new certificate, and exercises the production session handler and scheduled audience protocol. It requires no credentials or remote deployment.

The harness permits 1–20,000 racers, limits concurrent handshakes to 32 and uses one UDP client endpoint per 64 connections. A separate process drives simulated clients. Each client sends one new position per second for eight seconds by default. Set `RACE_UPDATES=60` for a minute of progress. Values from 8 to 90 keep every simulated position short of the finish line. All clients attempt a reliable finish two seconds after the progress interval. The test requires every participant admitted and active through the progress interval, every finish acknowledged with a distinct place from 1 through N, and at least 99% of intermediate positions observed. A missing progress datagram can be superseded by the next update. A missing finish fails the run.

Linux reports server peak resident memory through completion and server CPU seconds separately for the last ten lobby seconds (when available) and the chosen progress interval. Divide by the length of each sample to get average cores. The join percentile includes time spent waiting for the handshake gate.

This is a short test of one audience event. Private rooms still hold ten. The default server limit remains 128. Test longer races, real network loss, distributed clients and host bandwidth before raising a public limit.

#### Local 20,000-player measurements

Release build on a Ryzen 7 5800X, 2026-12-14. Each row uses separate server and client processes. The baseline ran eight server workers and stopped after progress checks. The tuned build used two server workers and checked a synchronized finish. The minute runs used the smaller session tasks and the same synchronized finish. The shared socket run kept the receive loop on the game workers. The dedicated socket runs moved it to its own thread. CPU figures are averages in equivalent logical cores. The baseline lobby sample spans 29 seconds. All later samples cover the last ten lobby seconds. Active samples span eight seconds unless indicated.

| Server | Lobby CPU | Racing CPU | Peak RSS | Observed positions | Confirmed finishes |
| --- | ---: | ---: | ---: | ---: | ---: |
| Baseline | 0.464 | 1.029 | 1,652 MiB | 159,856 / 160,000 | Unmeasured |
| Tuned | 0.030 | 0.699 | 1,461 MiB | 160,000 / 160,000 | 20,000 / 20,000 |
| Shared socket, two workers, 60 s | 0.028 | 0.737 | 1,385 MiB | 1,169,303 / 1,200,000 | 20,000 / 20,000 |
| Dedicated socket, two workers, 60 s | 0.037 | 0.899 | 1,383 MiB | 1,200,000 / 1,200,000 | 20,000 / 20,000 |
| Dedicated socket, one worker, 60 s | 0.038 | 0.860 | 1,368 MiB | 1,200,000 / 1,200,000 | 20,000 / 20,000 |

The final build runs one game thread and one UDP thread. It releases handshake storage after admission, writes reliable snapshots directly to a byte buffer and uses thin link-time optimization. In the minute test, 95% of connections joined within 20.57 seconds of launch with one game worker, compared with 16.34 seconds with two. Allow time for the lobby to fill before a scheduled event.

The shared socket minute run failed the 99% progress threshold despite confirming every finish. A shorter shared socket run also fell below threshold at 134,811 of 160,000 positions. These are individual runs on a shared development machine. CPU load and packet loss can vary between runs. The test counts distinct positions seen by each client and checks reliable finish messages. QUIC can retransmit lost stream data. These results do not establish zero packet loss or guarantee future reliability.
