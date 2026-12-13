// Invites live in URL fragments, outside HTTP request paths.
(() => {
  const endpoint = location.origin === "http://localhost:18793" ? "ws://localhost:18793/" : "wss://kayber-rooms.alexpruteanu.workers.dev/";
  let socket,
    snapshot,
    pending,
    status = "",
    round,
    position,
    sentAt,
    acknowledged;
  const invite = () => location.hash.match(/^#room=([a-f0-9]{32})$/)?.[1];
  // A configured HTTPS endpoint uses WebTransport only. Development pins are loopback-only.
  const pin =
    ["127.0.0.1", "localhost"].includes(location.hostname) &&
    (document.documentElement.dataset.racePin || sessionStorage.getItem("kayber-local-pin"));
  const quic = pin
    ? "https://127.0.0.1:4433/"
    : document.documentElement.dataset.raceH3;
  class QuicRoom {
    readyState = 0;
    sequence = 0;
    constructor(id) {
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
      this.control = control.writable.getWriter();
      this.progress = session.datagrams.writable.getWriter();
      await this.control.write(Uint8Array.of(1));
      this.readyState = 1;
      this.readProgress(session.datagrams.readable.getReader()).catch(() =>
        this.close(),
      );
      const input = control.readable
        .pipeThrough(new TextDecoderStream())
        .getReader();
      let buffer = "";
      while (true) {
        const { value, done } = await input.read();
        if (done) break;
        buffer += value;
        const lines = buffer.split("\n");
        buffer = lines.pop();
        for (const data of lines) {
          this.at = performance.now();
          this.state = JSON.parse(data);
          this.onmessage({ data });
        }
      }
      this.close();
    }
    async readProgress(reader) {
      while (true) {
        const { value, done } = await reader.read();
        if (done) return;
        const state = this.state;
        const serial = value[1] + 256 * value[2];
        if (
          value.length !== 13 ||
          !state ||
          state.ended ||
          state.round !== value[0] ||
          serial <= state.serial
        )
          continue;
        state.serial = serial;
        if (state.crowd) {
          const data = new DataView(
            value.buffer,
            value.byteOffset,
            value.byteLength,
          );
          state.place = data.getUint32(5, true);
          state.crowd = data.getUint32(9, true);
        }
        for (const p of state.players) if (!p.finish) p.pos = value[p.id + 2];
        this.onmessage({
          data: JSON.stringify({
            ...state,
            elapsed: state.elapsed + performance.now() - this.at,
          }),
        });
      }
    }
    send(msg) {
      let write;
      if (msg === "start") write = this.control.write(Uint8Array.of(2));
      else {
        const [round, pos] = msg.split(":").map(Number);
        const seq = ++this.sequence;
        const packet = Uint8Array.of(round, seq, seq >> 8, pos);
        write =
          pos === this.state.text.length
            ? this.control.write(Uint8Array.of(3, ...packet))
            : this.progress.write(packet);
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
  // Mirror the host's own snapshots. OBS Window Capture never joins the room.
  class StreamBoard {
    history = [];
    lineup = "";
    rounds = 3;
    titleText = "";
    accent = "#5ed5c4";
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
      this.doc.querySelector("main").innerHTML = this.svg(this.live);
      this.doc.querySelector("#rounds").disabled =
        this.history.length > 0 || (this.live.round > 0 && !this.live.ended);
      for (const button of this.doc.querySelectorAll("#save,#results,#reset"))
        button.disabled = !this.history.length;
    }
  }

  let board;
  function clearBoard() {
    if (board?.doc?.defaultView) board.win.close();
    board = null;
  }

  window.addEventListener("pagehide", clearBoard);
  function connect(id) {
    clearBoard();
    const previous = socket;
    socket = quic ? new QuicRoom(id) : new WebSocket(endpoint + id);
    previous?.close();
    const ws = socket;
    snapshot = null;
    round = position = sentAt = acknowledged = 0;
    status = id === "match" ? "Finding another racer…" : "Connecting…";
    pending = { status };
    if (id !== "match" && !id.startsWith("event/"))
      history.replaceState(null, "", "#room=" + id);
    ws.onmessage = ({ data }) => {
      if (ws !== socket) return;
      const state = JSON.parse(data);
      if (state.room) return connect(state.room);
      if (round !== state.round) {
        round = state.round;
        position = sentAt = 0;
      }
      acknowledged = state.players.find((p) => p.id === state.me).pos;
      status = "";
      snapshot = pending = state;
      if (!state.crowd && state.players[0]?.id === state.me) {
        board ??= new StreamBoard();
        board.update(state);
      }
    };
    ws.onclose = (e) => {
      if (ws !== socket || (snapshot?.crowd && snapshot.ended)) return;
      status =
        e.reason ||
        "Room unavailable or daily limit reached. Leave to race offline.";
      pending = { status };
      if (board?.doc?.defaultView && !board.win.closed)
        board.doc.querySelector("main").textContent = "Room disconnected";
    };
  }
  window.kayberRoom = (action, pos) => {
    if (action === "poll") {
      if (!pending) return "";
      const data = JSON.stringify(pending);
      pending = null;
      return data;
    }
    if (action === "create") connect(crypto.randomUUID().replaceAll("-", ""));
    if (action === "match") connect("match");
    if (action === "leave") {
      clearBoard();
      const old = socket;
      socket = snapshot = pending = null;
      old?.close();
      history.replaceState(null, "", location.pathname + location.search);
    }
    if (action === "start" && socket?.readyState === 1) socket.send("start");
    if (action === "stream")
      return board?.open() ?? "Stream tools unavailable.";
    if (action === "link")
      return invite()
        ? location.origin + location.pathname + location.hash
        : "";
    if (
      action === "progress" &&
      socket?.readyState === 1 &&
      snapshot &&
      !snapshot.ended
    ) {
      const now = performance.now();
      const interval = snapshot.crowd ? 1000 : 200;
      if (
        pos !== acknowledged &&
        ((pos !== position &&
          (now - sentAt >= interval || pos === snapshot.text.length)) ||
          now - sentAt >= interval * 2)
      ) {
        socket.send(round + ":" + pos);
        position = pos;
        sentAt = now;
      }
    }
    return "";
  };
  function route() {
    const event = location.hash.match(/^#event=(\d{10})$/);
    if (event) {
      if (quic) connect("event/" + event[1]);
      else
        pending = { status: "This host does not have an HTTP/3 event server." };
    } else if (invite()) connect(invite());
    else if (location.hash === "#race") pending = { open: true };
  }
  window.addEventListener("hashchange", route);
  route();
})();
