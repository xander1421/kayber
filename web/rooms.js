// Invites live in URL fragments, outside HTTP request paths.
(() => {
  const endpoint = location.origin === "http://localhost:18793" ? "ws://localhost:18793/" : "wss://kayber-rooms.alexpruteanu.workers.dev/";
  let socket,
    snapshot,
    pending,
    pendingDelta,
    status = "",
    round,
    position,
    sentAt,
    pacedAt,
    queuedAt,
    acknowledged,
    activeStreamId = "",
    authTarget = "",
    bannedList = [],
    fallbackCid = "";
  const invite = () => location.hash.match(/^#room=([a-f0-9]{32})$/)?.[1];
  const streamInvite = () => location.hash.match(/^#stream=([a-f0-9]{16})$/)?.[1];
  const textEncoder = typeof TextEncoder !== "undefined" ? new TextEncoder() : null;
  function utf8Bytes(str) {
    if (!str) return new Uint8Array(0);
    if (textEncoder) return textEncoder.encode(str);
    return Uint8Array.from(str, (c) => c.charCodeAt(0) & 0xff);
  }
  function randomHex32() {
    if (typeof crypto !== "undefined" && crypto.randomUUID)
      return crypto.randomUUID().replaceAll("-", "");
    let s = "";
    for (let i = 0; i < 32; i++) s += Math.floor(Math.random() * 16).toString(16);
    return s;
  }
  function clientIdHex() {
    try {
      if (typeof localStorage !== "undefined") {
        let id = localStorage.getItem("kayber-client-id");
        if (!/^[a-f0-9]{32}$/.test(id || "")) {
          id = randomHex32();
          localStorage.setItem("kayber-client-id", id);
        }
        return id;
      }
    } catch {}
    return (fallbackCid ||= randomHex32());
  }
  function buildAuthHello(innerHello, password) {
    const cidHex = clientIdHex();
    const pwBytes = utf8Bytes(password);
    if (pwBytes.length > 64) throw Error("Password must be 64 bytes or fewer.");
    const out = new Uint8Array(19 + pwBytes.length);
    out[0] = 5;
    out[1] = innerHello;
    for (let i = 0; i < 16; i++)
      out[2 + i] = parseInt(cidHex.slice(i * 2, i * 2 + 2), 16);
    out[18] = pwBytes.length;
    out.set(pwBytes, 19);
    return out;
  }
  // A configured HTTPS endpoint uses WebTransport only. Development pins are loopback-only.
  const pin =
    ["127.0.0.1", "localhost"].includes(location.hostname) &&
    (document.documentElement.dataset.racePin || sessionStorage.getItem("kayber-local-pin"));
  const quic = pin
    ? "https://127.0.0.1:4433/"
    : document.documentElement.dataset.raceH3;
  const wssBase =
    document.documentElement.dataset.raceWss ||
    (!pin && quic && typeof WebTransport === "undefined"
      ? quic.replace(/^https:/, "wss:")
      : "");
  const nativeRace = !!(quic || wssBase);
  const textDecoder = new TextDecoder("utf-8", { fatal: true });
  // The reliable stream can split a frame anywhere, including its length prefix.
  function decodeState(bytes, previous) {
    const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.length);
    const [round, flags, me, count] = bytes;
    const event = !!(flags & 2);
    let offset = event ? 18 : 10;
    if (flags > 7 || !count || count > 10 || bytes.length < offset + count * 6)
      throw Error("Invalid race frame");
    const players = [];
    for (let i = 0; i < count; i++, offset += 6) {
      const id = bytes[offset];
      if (!id || id > 10 || players.some(p => p.id === id))
        throw Error("Invalid racer");
      players.push({ id, pos: bytes[offset + 1], finish: view.getUint32(offset + 2, true) });
    }
    if (!players.some(p => p.id === me)) throw Error("Missing racer");
    const text = bytes.length > offset
      ? textDecoder.decode(bytes.subarray(offset))
      : previous?.round === round ? previous.text : "";
    if (round && !text) throw Error("Missing passage");
    const state = {
      round, ended: !!(flags & 1), locked: !!(flags & 4), me, players, text,
      serial: view.getUint16(4, true), elapsed: view.getInt32(6, true),
    };
    if (event) {
      state.crowd = view.getUint32(10, true);
      state.place = view.getUint32(14, true);
    }
    return state;
  }

  class QuicRoom {
    readyState = 0;
    sequence = 0;
    samples = [];
    timing = "";
    constructor(id, password = "") {
      this.isStream = id.startsWith("stream/");
      this.isEvent = id.startsWith("event/");
      this.password = password;
      this.open(id).catch(() => this.close("HTTP/3 connection unavailable."));
    }
    async open(id) {
      const options = pin
        ? {
            serverCertificateHashes: [
              { algorithm: "sha-256", value: Uint8Array.from(JSON.parse(pin)) },
            ],
          }
        : {};
      const session = (this.session = new WebTransport(quic + id, options));
      session.closed.then(
        (info) => this.close(info.reason),
        () => this.close("HTTP/3 session closed."),
      );
      await session.ready;
      const control = await session.createBidirectionalStream();
      if (this.readyState === 3) return;
      this.control = control.writable.getWriter();
      this.progress = session.datagrams.writable.getWriter();
      this.helloStarted = true;
      const hello =
        this.isStream || (this.isEvent && id.includes("?host="))
          ? 4
          : this.isEvent
            ? 3
            : 2;
      const useAuth =
        (!this.isEvent && !this.isStream && id !== "match") ||
        (this.isStream && !!this.password);
      await this.control.write(
        useAuth ? buildAuthHello(hello, this.password) : Uint8Array.of(hello),
      );
      if (this.readyState === 3) return;
      this.readyState = 1;
      this.readProgress(session.datagrams.readable.getReader()).catch(() =>
        this.close(),
      );
      const input = control.readable.getReader();
      let rest = new Uint8Array(0);
      while (true) {
        const { value, done } = await input.read();
        if (done) break;
        let data = value;
        if (rest.length) {
          data = new Uint8Array(rest.length + value.length);
          data.set(rest);
          data.set(value, rest.length);
        }
        while (data.length >= 2) {
          const size = data[0] + 256 * data[1];
          const echo = (size === 8 || size === 10) && this.state?.crowd;
          const telemetry = size === 48 && data.length >= 3 && data[2] === 0xfe;
          const notice =
            size >= 3 && data.length >= 4 && data[2] === 0xfd && data[3] === 0xfd;
          const banList =
            size >= 3 && data.length >= 4 && data[2] === 0xfd && data[3] === 0xfc;
          if (!echo && !telemetry && !notice && !banList && (size < 10 || size > 512))
            throw Error("Invalid race frame length");
          if (data.length < size + 2) break;
          if (notice) {
            const code = data[4];
            const reason = textDecoder.decode(data.subarray(5, size + 2));
            this.onnotice?.({ code, status: reason });
            this.close(reason);
            return;
          }
          if (banList) {
            const count = data[4];
            const list = [];
            for (let i = 0; i < count && 5 + i * 2 + 1 < size + 2; i++) {
              list.push({ id: data[5 + i * 2], seat: data[6 + i * 2] });
            }
            this.onbans?.(list);
            data = data.subarray(size + 2);
            continue;
          }
          if (telemetry) {
            const view = new DataView(data.buffer, data.byteOffset + 2, 48);
            this.ontelemetry?.({
              ended: !!(data[3] & 1),
              streamerFinished: !!(data[3] & 2),
              crowd: view.getUint32(2, true),
              finished: view.getUint32(6, true),
              beatingStreamer: view.getUint32(10, true),
              leader: data[16],
              median: data[17],
              wave: Array.from(data.subarray(18, 50)),
            });
            data = data.subarray(50);
            continue;
          }
          if (echo) {
            // Only ordered replies can measure a round trip. Idle datagrams
            // may overtake them or contain the same position.
            const index = this.samples.findIndex(sample => sample.pos === data[4]);
            if (index >= 0) {
              const sample = this.samples[index];
              this.samples.splice(0, index + 1);
              const reply = Math.round(performance.now() - sample.sent);
              this.timing = `Round trip ${reply} ms · Queued ${sample.wait} ms`;
            }
            this.applyProgress(data.subarray(2, size + 2));
            data = data.subarray(size + 2);
            continue;
          }
          this.at = performance.now();
          this.state = decodeState(data.subarray(2, size + 2), this.state);
          this.onmessage({ data: this.state });
          data = data.subarray(size + 2);
        }
        rest = data.slice();
      }
      this.close();
    }
    async readProgress(reader) {
      while (true) {
        const { value, done } = await reader.read();
        if (done) return;
        this.applyProgress(value);
      }
    }
    applyProgress(value) {
      const state = this.state;
      if (!state || state.ended) return;
      const event = !!state.crowd;
      if (
        event
          ? value.length !== 8 && value.length !== 10
          : value.length !== 13 || value[0] !== state.round
      )
        return;
      const serial = event ? value[0] | ((value[1] & 63) << 8) : value[1] | (value[2] << 8);
      if (serial <= state.serial) return;
      state.serial = serial;
      if (event) {
        state.place = value[4] | (value[5] << 8) | ((value[1] & 64) << 10);
        state.crowd = value[6] | (value[7] << 8) | ((value[1] & 128) << 9);
        for (const p of state.players) {
          if (p.finish) continue;
          if (p.id === state.me) p.pos = value[2];
          else if (p.id === 2) p.pos = value[3];
          else if (p.id === 3 && value.length === 10) p.pos = value[8];
        }
      } else {
        for (const p of state.players)
          if (!p.finish) p.pos = value[p.id + 2];
      }
      this.onmessage({
        data: { ...state, elapsed: state.elapsed + performance.now() - this.at },
        delta: value,
      });
    }
    send(msg, pos, sent, wait) {
      let write;
      if (msg === "start")
        write = this.control.write(Uint8Array.of(this.state?.crowd ? 255 : 2));
      else if (msg === "kick")
        write = this.control.write(Uint8Array.of(4, pos & 0xff));
      else if (msg === "ban")
        write = this.control.write(Uint8Array.of(5, pos & 0xff));
      else if (msg === "unban")
        write = this.control.write(Uint8Array.of(7, pos & 0xff));
      else if (msg === "setPassword") {
        const pwBytes = utf8Bytes(pos || "");
        if (pwBytes.length > 64) return;
        const buf = new Uint8Array(2 + pwBytes.length);
        buf[0] = this.state?.crowd ? 0xfd : 6;
        buf[1] = pwBytes.length;
        buf.set(pwBytes, 2);
        write = this.control.write(buf);
      } else if (this.state.crowd) {
        // The passage length marks the finish on reliable crowd streams.
        if (pos !== this.state.text.length) {
          // Bound outstanding samples on a stalled connection.
          if (this.samples.length === 32) this.samples.shift();
          this.samples.push({ pos, sent, wait });
        }
        write = this.control.write(Uint8Array.of(pos));
      } else {
        const seq = ++this.sequence;
        if (pos === this.state.text.length)
          write = this.control.write(Uint8Array.of(3, msg, seq, seq >> 8, pos));
        else write = this.progress.write(Uint8Array.of(msg, seq, seq >> 8, pos));
      }
      write.catch(() => this.close());
    }
    close(reason) {
      if (this.readyState === 3) return;
      this.readyState = 3;
      this.session?.close();
      this.onclose?.({ reason });
    }
  }
  // Extracted-AEAD TLS 1.3 binary WebSocket transport (<50 MiB server RSS at 100k users).
  class WssRoom {
    readyState = 0;
    samples = [];
    timing = "";
    constructor(id, password = "") {
      this.isStream = id.startsWith("stream/");
      this.isEvent = id.startsWith("event/");
      this.password = password;
      const ws = (this.ws = new WebSocket(wssBase + id));
      ws.binaryType = "arraybuffer";
      ws.onopen = () => {
        if (this.readyState === 3) return;
        this.helloStarted = true;
        this.readyState = 1;
        const hello = this.isStream || (this.isEvent && id.includes("?host=")) ? 4 : 3;
        ws.send(
          this.isStream && this.password
            ? buildAuthHello(hello, this.password)
            : Uint8Array.of(hello),
        );
      };
      ws.onmessage = ({ data: raw }) => {
        const data = new Uint8Array(raw);
        if (data.length < 2) return;
        const size = data[0] + 256 * data[1];
        if (data.length < size + 2) return;
        if (size >= 3 && data[2] === 0xfd && data[3] === 0xfd) {
          const code = data[4];
          const reason = textDecoder.decode(data.subarray(5, size + 2));
          this.onnotice?.({ code, status: reason });
          this.close(reason);
          return;
        }
        if (size === 48 && data[2] === 0xfe) {
          const view = new DataView(data.buffer, data.byteOffset + 2, 48);
          this.ontelemetry?.({
            ended: !!(data[3] & 1),
            streamerFinished: !!(data[3] & 2),
            crowd: view.getUint32(2, true),
            finished: view.getUint32(6, true),
            beatingStreamer: view.getUint32(10, true),
            leader: data[16],
            median: data[17],
            wave: Array.from(data.subarray(18, 50)),
          });
          return;
        }
        if ((size === 8 || size === 10) && this.state?.crowd) {
          const index = this.samples.findIndex((s) => s.pos === data[4]);
          if (index >= 0) {
            const sample = this.samples[index];
            this.samples.splice(0, index + 1);
            this.timing = `Round trip ${Math.round(performance.now() - sample.sent)} ms · Queued ${sample.wait} ms`;
          }
          const value = data.subarray(2, size + 2);
          const serial = value[0] | ((value[1] & 63) << 8);
          if (serial <= this.state.serial) return;
          this.state.serial = serial;
          this.state.place = value[4] | (value[5] << 8) | ((value[1] & 64) << 10);
          this.state.crowd = value[6] | (value[7] << 8) | ((value[1] & 128) << 9);
          for (const p of this.state.players) {
            if (p.finish) continue;
            if (p.id === this.state.me) p.pos = value[2];
            else if (p.id === 2) p.pos = value[3];
            else if (p.id === 3 && size === 10) p.pos = value[8];
          }
          this.onmessage({
            data: { ...this.state, elapsed: this.state.elapsed + performance.now() - this.at },
            delta: value,
          });
          return;
        }
        this.at = performance.now();
        this.state = decodeState(data.subarray(2, size + 2), this.state);
        this.onmessage({ data: this.state });
      };
      ws.onclose = (e) => this.close(e.reason || "WSS race session closed.");
      ws.onerror = () => this.close("WSS race connection unavailable.");
    }
    send(msg, pos, sent, wait) {
      if (this.readyState !== 1) return;
      if (msg === "start") this.ws.send(Uint8Array.of(255));
      else if (msg === "setPassword") {
        const pwBytes = utf8Bytes(pos || "");
        if (pwBytes.length > 64) return;
        const buf = new Uint8Array(2 + pwBytes.length);
        buf[0] = 0xfd;
        buf[1] = pwBytes.length;
        buf.set(pwBytes, 2);
        this.ws.send(buf);
      } else {
        if (pos !== this.state.text.length) {
          if (this.samples.length === 32) this.samples.shift();
          this.samples.push({ pos, sent, wait });
        }
        this.ws.send(Uint8Array.of(pos));
      }
    }
    close(reason) {
      if (this.readyState === 3) return;
      this.readyState = 3;
      this.ws?.close();
      this.onclose?.({ reason });
    }
  }
  // Mirror the host's own snapshots. OBS Window Capture never joins the room.
  class StreamBoard {
    history = [];
    lineup = "";
    rounds = 3;
    titleText = "";
    accent = "#5ed5c4";
    telemetry = null;
    updateCrowd(state, telem) {
      this.telemetry = telem;
      this.crowdMode = true;
      this.live = {
        round: state.round,
        length: state.round ? state.text.length : 1,
        ms: Math.max(0, Math.min(180000, Math.round(state.elapsed || 0))),
        ended: state.ended,
        players: state.players,
        crowd: telem?.crowd ?? state.crowd ?? 1,
        place: state.place || 0,
      };
      this.render();
    }
    crowdSvg() {
      const r = this.live;
      const t = this.telemetry || {
        crowd: r.crowd,
        finished: 0,
        beatingStreamer: 0,
        leader: 0,
        median: 0,
        wave: new Array(32).fill(0),
      };
      const title = this.titleText.trim() || "Kayber Stream Race";
      const escaped = title
        .replaceAll("&", "&amp;")
        .replaceAll("<", "&lt;")
        .replaceAll(">", "&gt;");
      const color = this.accent;
      const me = r.players.find((p) => p.id === 3) || r.players[0] || { pos: 0, finish: 0 };
      const len = Math.max(1, r.length);
      const xOf = (pos) => (24 + (Math.min(pos, len) * 512) / len).toFixed(1);
      const pct = t.crowd ? ((t.beatingStreamer * 100) / t.crowd).toFixed(1) : "0.0";
      const phase = !r.round ? "Lobby" : r.ended ? "Results" : r.ms ? "Live PvP" : "Starting";
      const wpm =
        r.round && (me.finish || r.ms)
          ? Math.round((me.pos * 12000) / (me.finish || r.ms)) + " wpm"
          : "–";
      const bars = t.wave
        .map((v, i) => {
          const h = Math.max(2, Math.round((v * 82) / 255));
          return `<rect x="${24 + i * 16}" y="${190 - h}" width="13" height="${h}" rx="2" fill="${color}" fill-opacity="${v ? "0.45" : "0.12"}"/>`;
        })
        .join("");
      const sx = xOf(me.pos);
      const lx = xOf(t.leader);
      const mx = xOf(t.median);
      return `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 560 250" font-family="system-ui, sans-serif" font-size="14" fill="#f6f7fa">
        <title>${escaped} · ${phase}</title>
        <rect width="560" height="250" fill="#14161b"/>
        <text x="20" y="30" font-weight="700" font-size="19">${escaped}</text>
        <text x="540" y="30" fill="${color}" text-anchor="end">${phase} · Round ${r.round || "–"}</text>
        <g font-size="12" fill="#abb3c2">
          <text x="24" y="60">RACERS</text>
          <text x="196" y="60">BEATING STREAMER</text>
          <text x="396" y="60">STREAMER PACE</text>
        </g>
        <g font-size="22" font-weight="700">
          <text x="24" y="86">${t.crowd.toLocaleString("en-US")}</text>
          <text x="196" y="86" fill="#ffa15d">${t.beatingStreamer.toLocaleString("en-US")} <tspan font-size="13" fill="#abb3c2">(${pct}%)</tspan></text>
          <text x="396" y="86" fill="${color}">${wpm}</text>
        </g>
        ${bars}
        <line x1="${mx}" y1="104" x2="${mx}" y2="196" stroke="#7d8699" stroke-dasharray="3 3" stroke-width="1.5"/>
        <line x1="${lx}" y1="104" x2="${lx}" y2="196" stroke="#f4c44f" stroke-width="2.5"/>
        <line x1="${sx}" y1="100" x2="${sx}" y2="200" stroke="${color}" stroke-width="3"/>
        <g font-size="12" fill="#cfd6e3">
          <text x="24" y="222" fill="${color}">■ Streamer (#${(t.beatingStreamer + 1).toLocaleString("en-US")})</text>
          <text x="210" y="222" fill="#f4c44f">■ Leader (${Math.round((t.leader * 100) / len)}%)</text>
          <text x="370" y="222" fill="#9ca5b5">┊ Median · ${t.finished.toLocaleString("en-US")} finished</text>
        </g>
      </svg>`;
    }
    update(state) {
      if (
        !Number.isInteger(state.round) ||
        !Number.isFinite(state.elapsed) ||
        state.players.length > 10 ||
        state.players.some(
          (p) => ![p.id, p.finish, p.pos].every(Number.isSafeInteger),
        )
      )
        return;
      const lineup = state.players.map((p) => p.id).join(",");
      // Room seats are reused. Never credit a replacement with another player's points.
      if (this.lineup !== lineup) {
        this.history = [];
        this.live = null;
        this.lineup = lineup;
      }
      if (this.live?.round !== state.round) {
        if (this.history.length === this.rounds) this.history = [];
        this.live = {
          round: state.round,
          frames: [],
          length: state.text.length,
        };
      }
      const live = this.live;
      if (live.ended) return;
      const ms = Math.max(0, Math.min(180000, Math.round(state.elapsed)));
      live.players = state.players;
      live.ms = ms;
      live.ended = state.ended;
      const frames = live.frames;
      if (
        state.round &&
        !state.ended &&
        (!frames.length || ms - frames.at(-1).ms >= 250)
      ) {
        frames.push({ ms, positions: state.players.map((p) => p.pos) });
      }
      if (state.ended && frames.length) {
        // The last reliable finish can overtake a datagram with a later local timestamp.
        while (frames.length && frames.at(-1).ms >= ms) frames.pop();
        frames.push({ ms, positions: state.players.map((p) => p.pos) });
        this.history.unshift(live);
      }
      this.render();
    }

    rank(race, player) {
      if (!player.finish) return 0;
      return (
        1 +
        race.players.filter((p) => p.finish && p.finish < player.finish).length
      );
    }

    points(id) {
      return this.history.reduce((sum, race) => {
        const rank = this.rank(
          race,
          race.players.find((p) => p.id === id),
        );
        return sum + (rank ? 11 - rank : 0);
      }, 0);
    }

    // Both the captured board and the downloadable replay are script-free SVG.
    svg(race, replay = false) {
      const title = this.titleText.trim() || "Kayber";
      const escaped = title
        .replaceAll("&", "&amp;")
        .replaceAll("<", "&lt;")
        .replaceAll(">", "&gt;");
      const color = this.accent;
      const width = (n) => ((n * 212) / Math.max(1, race.length)).toFixed(1);
      const scores = race.ended && !replay && this.history.length > 0;
      const players = race.players.slice();
      if (!replay)
        players.sort(
          (a, b) =>
            (scores && this.points(b.id) - this.points(a.id)) ||
            (a.finish || Infinity) - (b.finish || Infinity) ||
            b.pos - a.pos,
        );
      let phase = race.ms ? "Live" : "Starting";
      if (!race.round) phase = "Lobby";
      if (race.ended) phase = "Results";
      if (scores)
        phase =
          this.history.length === this.rounds
            ? "Final standings"
            : "Standings · " + this.history.length + " / " + this.rounds;
      if (replay) phase = "Replay";
      const height = 88 + players.length * 40;
      const svg = [
        `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 560 ${height}" font-family="system-ui, sans-serif" font-size="15" fill="#f6f7fa">
        <title>${escaped} · ${phase}</title>
        <rect width="560" height="${height}" fill="#14161b"/>
        <text x="18" y="30" font-weight="700" font-size="19">${escaped}</text>
        <text x="542" y="30" fill="${color}" text-anchor="end">${phase}</text>
        <g fill="#abb3c2" font-size="13"><text x="18" y="59">Round ${race.round || "–"}</text>
        <text x="126" y="59">Progress</text><text x="448" y="59" text-anchor="end">Pace / time</text>
        <text x="542" y="59" text-anchor="end">${replay ? "Finish" : "Points"}</text></g>`,
      ];
      players.forEach((p, i) => {
        const clock = p.finish || race.ms;
        const value = p.finish
          ? (p.finish / 1000).toFixed(2) + " s"
          : race.ended
            ? "DNF"
            : !clock
              ? "–"
              : Math.round((p.pos * 12000) / clock) + " wpm";
        const rank = this.rank(race, p);
        svg.push(`<g transform="translate(0 ${90 + i * 40})">
          <text x="18">Racer ${p.id}</text>
          <rect x="126" y="-10" rx="4" width="212" height="8" fill="#30353e"/>
          <rect x="126" y="-10" rx="4" width="${width(p.pos)}" height="8" fill="${color}">`);
        if (replay && race.ms > 0) {
          const frames = race.frames;
          const times = frames.map((f) => f.ms / race.ms);
          const values = frames.map((f) => width(f.positions[i]));
          if (times[0] > 0) {
            times.unshift(0);
            values.unshift(0);
          }
          svg.push(
            `<animate attributeName="width" values="${values.join(";")}" keyTimes="${times.join(";")}" dur="${race.ms}ms" fill="freeze"/>`,
          );
        }
        svg.push('</rect><g text-anchor="end">');
        if (replay)
          svg.push(
            `<set attributeName="visibility" to="hidden" dur="${p.finish || race.ms}ms"/>`,
          );
        svg.push(
          `<text x="448">${value}</text><text x="542" font-weight="700">${replay ? (p.finish ? "#" + rank : "–") : this.points(p.id)}</text></g></g>`,
        );
      });
      return svg.join("") + "</svg>";
    }

    open() {
      if (!this.live) return "No scoreboard yet.";
      if (this.doc?.defaultView && !this.win.closed) {
        this.win.focus();
        return "";
      }
      const win = window.open("", "_blank", "popup,width=560,height=800");
      if (!win) return "Allow pop-ups to open Stream tools.";
      this.win = win;
      const doc = (this.doc = win.document);
      doc.title = "Kayber leaderboard";
      doc.documentElement.lang = "en";
      doc.head.insertAdjacentHTML(
        "beforeend",
        `<style>
        body { margin:0; background:#14161b; color:#f6f7fa; font:15px/1.5 system-ui,sans-serif; color-scheme:dark }
        svg { display:block; width:100% }
        section { border-top:1px solid #343843; padding:16px }
        .row { display:flex; flex-wrap:wrap; align-items:center; gap:10px; margin-bottom:12px }
        button, input, select { border-radius:6px; border:1px solid #565c68; padding:6px 9px; font:inherit }
        button { cursor:pointer; background:#292e36 }
        button:hover { border-color:#fd9660 }
        button:disabled { opacity:.5; cursor:default }
        p { margin:6px 0; color:#bec5d2; font-size:14px }
        #capture { background:#fea36d; color:#17191d; font-weight:600 }
      </style>`,
      );
      doc.body.innerHTML = `<main></main><section>
        <div class="row"><label>Title <input maxlength="18" placeholder="Kayber" size="12"></label>
          <label>Accent <select><option value="#5ed5c4">Mint</option><option value="#ffa15d">Orange</option><option value="#c1a6ff">Lilac</option></select></label>
          <label>Rounds <select id="rounds"><option>1</option><option>3</option><option>5</option></select></label></div>
        <div class="row"><button id="capture">Capture view</button><button id="save">Save replay</button>
          <button id="results">Save results</button><button id="reset">Reset points</button></div>
        <p>Use Window Capture in OBS. Press Escape or click the board to restore controls.</p>
        <p>First place earns 10 points, second earns 9 and so on. Unfinished races earn zero. Use Rematch for each round. A new series or lineup clears the standings.</p>
        <p>Save before anyone leaves. Open the latest round’s SVG in a browser to replay. CSV results cover the current series.</p>
      </section>`;
      const find = (selector) => doc.querySelector(selector);
      find("input").value = this.titleText;
      find("select").value = this.accent;
      find("#rounds").value = this.rounds;
      find("#rounds").onchange = () => {
        const count = Number(find("#rounds").value);
        if ([1, 3, 5].includes(count)) this.rounds = count;
      };
      find("input").oninput = find("select").onchange = () => {
        this.titleText = find("input").value;
        this.accent = find("select").value;
        this.render();
      };
      find("#capture").onclick = () => (find("section").hidden = true);
      find("main").onclick = () => (find("section").hidden = false);
      doc.onkeydown = (e) => {
        if (e.key === "Escape") find("section").hidden = false;
      };
      find("#reset").onclick = () => {
        if (!win.confirm("Clear the saved rounds and points in this window?"))
          return;
        this.history = [];
        this.render();
      };
      find("#save").onclick = () => {
        const race = this.history[0];
        if (race)
          this.download(
            "round-" + race.round + ".svg",
            "image/svg+xml",
            this.svg(race, true),
          );
      };
      find("#results").onclick = () => {
        const rows = ["round,racer,finish_ms,characters,points"];
        for (const race of this.history.slice().reverse()) {
          for (const p of race.players) {
            const rank = this.rank(race, p);
            const points = rank ? 11 - rank : 0;
            rows.push(
              [race.round, p.id, p.finish || "", p.pos, points].join(","),
            );
          }
        }
        this.download("results.csv", "text/csv", rows.join("\r\n"));
      };
      this.render();
      return "";
    }

    download(name, type, content) {
      const a = this.doc.createElement("a");
      a.href = URL.createObjectURL(new Blob([content], { type }));
      a.download = "kayber-" + name;
      a.click();
      setTimeout(() => URL.revokeObjectURL(a.href), 1000);
    }

    render() {
      if (!this.doc?.defaultView || this.win.closed) return;
      this.doc.querySelector("main").innerHTML = this.crowdMode
        ? this.crowdSvg()
        : this.svg(this.live);
      this.doc.querySelector("#rounds").disabled =
        this.crowdMode ||
        this.history.length > 0 ||
        (this.live.round > 0 && !this.live.ended);
      for (const button of this.doc.querySelectorAll("#save,#results,#reset"))
        button.disabled = this.crowdMode || !this.history.length;
    }
  }

  let board;
  function clearBoard() {
    if (board?.doc?.defaultView) board.win.close();
    board = null;
  }

  window.addEventListener("pagehide", clearBoard);
  function connect(id, retried = false, password = "") {
    clearBoard();
    const previous = socket;
    const useWss =
      wssBase && (id.startsWith("event/") || id.startsWith("stream/"));
    const isWorkerStream = !useWss && !quic && id.startsWith("stream/");
    const isWorkerPrivate =
      !useWss && !quic && id !== "match" && !id.startsWith("event/") && !id.startsWith("stream/");
    const isWorkerV2 = isWorkerPrivate || isWorkerStream;
    socket = useWss
      ? new WssRoom(id, password)
      : quic
        ? new QuicRoom(id, password)
        : new WebSocket(endpoint + id + (isWorkerV2 ? "?v=2" : ""));
    previous?.close();
    const ws = socket;
    if (isWorkerStream) ws.isStream = true;
    if (isWorkerV2) {
      ws.onopen = () => {
        if (ws !== socket) return;
        ws.send(JSON.stringify({ join: true, cid: clientIdHex(), pw: password || "" }));
      };
    }
    snapshot = null;
    bannedList = [];
    round = position = acknowledged = 0;
    sentAt = pacedAt = -Infinity;
    queuedAt = null;
    status = id === "match" ? "Finding another racer…" : "Connecting…";
    activeStreamId = id.startsWith("stream/") && id !== "stream/host" && !id.startsWith("stream/host?")
      ? id.slice(7).split("?")[0]
      : "";
    pendingDelta = null;
    pending = { status };
    if (id !== "match" && !id.startsWith("event/") && !id.startsWith("stream/"))
      history.replaceState(null, "", "#room=" + id);
    const handleNotice = ({ code, status: reason }) => {
      if (ws !== socket) return;
      ws.notice = { code, status: reason };
      const needAuth = code === 1 || code === 2;
      authTarget = needAuth ? id : "";
      status = reason;
      pendingDelta = null;
      pending = needAuth ? { status: reason, auth_required: true } : { status: reason };
    };
    ws.onnotice = handleNotice;
    ws.onbans = (list) => {
      if (ws !== socket) return;
      bannedList = list;
      if (snapshot) {
        snapshot = { ...snapshot, banned: bannedList };
        pendingDelta = null;
        pending = snapshot;
      }
    };
    ws.ontelemetry = (telem) => {
      if (ws !== socket || !snapshot) return;
      if (telem.crowd > 0) snapshot.crowd = telem.crowd;
      board ??= new StreamBoard();
      board.updateCrowd(snapshot, telem);
    };
    ws.onmessage = ({ data, delta }) => {
      if (ws !== socket) return;
      const state = typeof data === "string" ? JSON.parse(data) : data;
      if (state.error) {
        handleNotice({ code: state.error, status: state.status });
        return;
      }
      if (state.room) return connect(state.room);
      authTarget = "";
      if (state.crowd && state.me === 3 && state.round === 0 && /^[a-f0-9]{16}$/.test(state.text)) {
        activeStreamId = state.text;
        if (typeof history !== "undefined")
          history.replaceState(null, "", "#stream=" + activeStreamId);
      }
      if (round !== state.round) {
        round = state.round;
        position = 0;
        sentAt = pacedAt = -Infinity;
        queuedAt = null;
      }
      acknowledged = state.players.find((p) => p.id === state.me).pos;
      status = "";
      if (typeof data === "string") {
        bannedList = Array.isArray(state.banned) ? state.banned : [];
      } else if (!state.crowd && state.players[0]?.id === state.me) {
        if (bannedList.length) state.banned = bannedList;
      } else {
        bannedList = [];
      }
      // A delta must never displace a control frame the game has not polled yet.
      pendingDelta = !pending || pendingDelta ? delta : null;
      snapshot = pending = state;
      if (!state.crowd && state.players[0]?.id === state.me) {
        board ??= new StreamBoard();
        board.update(state);
      } else if (state.crowd && state.me === 3) {
        board ??= new StreamBoard();
        board.updateCrowd(state, state.telemetry || board.telemetry);
      }
    };
    ws.onclose = (e) => {
      if (ws !== socket || (snapshot?.crowd && snapshot.ended && !ws.isStream)) return;
      if (ws.notice) return;
      // Once the hello write starts the server may already have assigned
      // a permanent race slot, even if the browser never sees its reply.
      if (quic && (id.startsWith("event/") || id.startsWith("stream/")) && !retried && !ws.helloStarted)
        return connect(id, true, password);
      status =
        e.reason ||
        "Room unavailable or daily limit reached. Leave to race offline.";
      pendingDelta = null;
      pending = { status };
      if (board?.doc?.defaultView && !board.win.closed)
        board.doc.querySelector("main").textContent = "Room disconnected";
    };
  }
  window.kayberRoom = (action, pos) => {
    if (action === "timing") return socket?.timing ?? "";
    if (action === "hasH3") return "1";
    if (action === "poll" || action === "pollBinary") {
      if (!pending) return action === "poll" ? "" : null;
      const data = action === "pollBinary" && pendingDelta ? pendingDelta : JSON.stringify(pending);
      pending = pendingDelta = null;
      return data;
    }
    if (action === "create") {
      const pw = typeof pos === "string" ? pos : "";
      if (utf8Bytes(pw).length > 64) {
        pending = { status: "Password must be 64 bytes or fewer." };
        return "";
      }
      connect(randomHex32(), false, pw);
    }
    if (action === "match") connect("match");
    if (action === "hostStream") {
      const pw = typeof pos === "string" ? pos : "";
      if (utf8Bytes(pw).length > 64) {
        pending = { status: "Password must be 64 bytes or fewer." };
        return "";
      }
      if (!nativeRace) {
        const sid = randomHex32().slice(0, 16);
        history.replaceState(null, "", "#stream=" + sid);
        connect("stream/" + sid, false, pw);
      } else {
        const key = sessionStorage.getItem("kayber-stream-key");
        connect(key ? "stream/host?key=" + encodeURIComponent(key) : "stream/host", false, pw);
      }
    }
    if (action === "unlock") {
      const pw = typeof pos === "string" ? pos : "";
      if (authTarget) {
        if (utf8Bytes(pw).length > 64) {
          pending = { status: "Password must be 64 bytes or fewer.", auth_required: true };
          return "";
        }
        connect(authTarget, false, pw);
      }
    }
    if (action === "leave") {
      clearBoard();
      const old = socket;
      socket = snapshot = pending = pendingDelta = null;
      activeStreamId = authTarget = "";
      bannedList = [];
      old?.close();
      history.replaceState(null, "", location.pathname + location.search);
    }
    if (action === "start" && socket?.readyState === 1) socket.send("start");
    if ((action === "kick" || action === "ban" || action === "unban") && socket?.readyState === 1) {
      if (socket instanceof QuicRoom) socket.send(action, Number(pos) || 0);
      else if (!(socket instanceof WssRoom)) socket.send(action + ":" + (Number(pos) || 0));
    }
    if (action === "setPassword" && socket?.readyState === 1) {
      const pw = typeof pos === "string" ? pos : "";
      if (utf8Bytes(pw).length > 64) return "";
      if (socket instanceof QuicRoom || socket instanceof WssRoom)
        socket.send("setPassword", pw);
      else socket.send("pw:" + pw);
    }
    if (action === "stream")
      return board?.open() ?? "Stream tools unavailable.";
    if (action === "link")
      return activeStreamId
        ? location.origin + location.pathname + "#stream=" + activeStreamId
        : invite()
          ? location.origin + location.pathname + location.hash
          : "";
    if (
      action === "progress" &&
      socket?.readyState === 1 &&
      snapshot &&
      !snapshot.ended
    ) {
      const now = performance.now();
      // Streamer updates at 10 Hz (100 ms) so all 100k viewers see smooth rival motion.
      // Live v4 stream servers sustain 100k updates/s (200 ms up to 20k, 500 ms at 50k, 1000 ms at 100k).
      // Legacy v3 scheduled events retain their 50k updates/s curve.
      const interval =
        snapshot.crowd && snapshot.me === 3
          ? 100
          : socket?.isStream
            ? Math.max(200, Math.min(1000, Math.ceil((snapshot.crowd || 0) / 100)))
            : Math.max(200, Math.min(1000, Math.ceil((snapshot.crowd || 0) / 50)));
      // Small events can bank one extra send while idle. Two quick keys
      // then go out immediately, with the same sustained rate as before.
      const burst = snapshot.crowd && snapshot.crowd <= (socket?.isStream ? 20000 : 10000);
      const due = burst ? pacedAt : sentAt + interval;
      if (pos === position) queuedAt = null;
      else queuedAt ??= now;
      if (
        pos !== acknowledged &&
        ((pos !== position &&
          (now >= due || pos === snapshot.text.length)) ||
          (pos === position && now - sentAt >= interval * 2))
      ) {
        if (socket instanceof QuicRoom || socket instanceof WssRoom)
          socket.send(round, pos, now, Math.round(now - (queuedAt ?? now)));
        else socket.send(round + ":" + pos);
        queuedAt = null;
        position = pos;
        pacedAt = burst ? Math.max(now, pacedAt + interval) : now + interval;
        sentAt = now;
      }
    }
    return "";
  };
  function route() {
    const event = location.hash.match(/^#event=(\d{10})(?:&host=([\w-]+))?$/);
    if (event) {
      if (nativeRace) connect("event/" + event[1] + (event[2] ? "?host=" + event[2] : ""));
      else
        pending = { status: "This host does not have an HTTP/3 event server." };
    } else if (streamInvite()) {
      connect("stream/" + streamInvite());
    } else if (invite()) connect(invite());
    else if (location.hash === "#race") pending = { open: true };
  }
  window.addEventListener("hashchange", route);
  route();
})();
