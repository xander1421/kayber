// Invites live in URL fragments, outside HTTP request paths.
(() => {
  const endpoint = "wss://kayber-rooms.alexpruteanu.workers.dev/";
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
    sessionStorage.getItem("kayber-local-pin");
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
  function connect(id) {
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
    };
    ws.onclose = (e) => {
      if (ws !== socket || (snapshot?.crowd && snapshot.ended)) return;
      status =
        e.reason ||
        "Room unavailable or daily limit reached. Leave to race offline.";
      pending = { status };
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
      const old = socket;
      socket = snapshot = pending = null;
      old?.close();
      history.replaceState(null, "", location.pathname + location.search);
    }
    if (action === "start" && socket?.readyState === 1) socket.send("start");
    if (action === "link") return location.href;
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
