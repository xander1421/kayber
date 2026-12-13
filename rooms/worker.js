// One transient coordinator per invitation. No account, keystrokes or profile data.
const capacity = 10;
const origins = new Set([
  "https://www.alexpruteanu.cloud",
  "https://kayber.vercel.app",
  "https://www.kayker.alexpruteanu.cloud",
]);
import texts from "./passages.json";

export default {
  async fetch(req, env) {
    const url = new URL(req.url);
    if (req.headers.get("Upgrade")?.toLowerCase() !== "websocket")
      return new Response("WebSocket required", { status: 426 });
    if (
      !origins.has(req.headers.get("Origin")) &&
      !["localhost", "127.0.0.1"].includes(url.hostname)
    )
      return new Response(null, { status: 403 });
    if (!/^\/(match|[a-f0-9]{32})$/.test(url.pathname))
      return new Response(null, { status: 404 });
    // Gate before creating a room. Both matchmaking and room sockets use a slot.
    const permit = await env.ROOMS.getByName("daily-budget").fetch(
      "https://internal/admit",
    );
    if (!permit.ok)
      return new Response("Daily room limit reached", { status: 429 });
    return env.ROOMS.getByName(url.pathname).fetch(req);
  },
};

export class RaceRoom {
  constructor(ctx, env) {
    this.storage = ctx.storage;
    this.dailyLimit = Number(env.DAILY_CONNECTIONS);
  }
  async admit() {
    const day = Math.floor(Date.now() / 86400000);
    const allowed = await this.storage.transaction(async (txn) => {
      const record = await txn.get("budget");
      const used = record?.day === day ? record.used : 0;
      if (!(used < this.dailyLimit)) return false;
      await txn.put("budget", { day, used: used + 1 });
      return true;
    });
    return new Response(null, { status: allowed ? 204 : 429 });
  }
  players = new Map();
  round = 0;
  start = 0;
  text = "";
  ended = false;

  fetch(req) {
    if (new URL(req.url).pathname === "/admit") return this.admit();
    const [client, socket] = Object.values(new WebSocketPair());
    socket.accept();
    const response = new Response(null, { status: 101, webSocket: client });
    if (new URL(req.url).pathname === "/match") {
      const other = this.waiting;
      if (other?.readyState === 1) {
        this.waiting = null;
        const room = crypto.randomUUID().replaceAll("-", "");
        for (const peer of [other, socket]) {
          peer.send(JSON.stringify({ room }));
          peer.close(1000, "Matched");
        }
      } else {
        this.waiting = socket;
        const timeout = setTimeout(
          () =>
            socket.close(4000, "No match yet. Try again or invite a friend."),
          60000,
        );
        socket.addEventListener("close", () => {
          clearTimeout(timeout);
          if (this.waiting === socket) this.waiting = null;
        });
      }
      return response;
    }
    if (this.players.size >= capacity || (this.start && !this.ended)) {
      socket.close(4001, "Room full or race underway. Ask for a new invite.");
      return response;
    }
    const id = Array.from({ length: capacity }, (_, i) => i + 1).find(
      (n) => ![...this.players.values()].some((p) => p.id === n),
    );
    const player = { id, pos: 0, finish: 0 };
    this.players.set(socket, player);
    const expire = setTimeout(
      () => socket.close(4002, "Room expired after 10 minutes."),
      600000,
    );
    const leave = () => {
      clearTimeout(expire);
      if (!this.players.delete(socket)) return;
      if (!this.players.size) {
        clearTimeout(this.deadline);
        this.start = 0;
        this.round = 0;
        this.ended = false;
        this.text = "";
      } else this.broadcast();
    };
    socket.addEventListener("close", leave);
    socket.addEventListener("error", leave);
    let windowStart = Date.now(),
      messages = 0;
    socket.addEventListener("message", ({ data }) => {
      const now = Date.now();
      if (now - windowStart >= 1000) {
        messages = 0;
        windowStart = now;
      }
      if (typeof data !== "string" || data.length > 80 || ++messages > 12)
        return socket.close(4003, "Invalid updates");
      if (!this.players.has(socket)) return;
      if (data === "start") {
        if (
          socket !== this.players.keys().next().value ||
          this.players.size < 2 ||
          (this.start && !this.ended)
        )
          return;
        this.round++;
        this.ended = false;
        const choices = texts.filter((t) => t !== this.text);
        this.text = choices[Math.floor(Math.random() * choices.length)];
        this.start = now + 3500;
        for (const p of this.players.values()) {
          p.pos = 0;
          p.finish = 0;
        }
        clearTimeout(this.deadline);
        this.deadline = setTimeout(() => {
          this.ended = true;
          this.broadcast();
        }, 183500);
      } else {
        const match = /^(\d+):(\d+)$/.exec(data);
        if (
          !match ||
          +match[1] !== this.round ||
          !this.start ||
          now < this.start ||
          this.ended ||
          player.finish
        )
          return;
        const pos = Number(match[2]);
        if (
          pos > this.text.length ||
          pos === player.pos ||
          pos > 2 + (now - this.start) / 30
        )
          return;
        player.pos = pos;
        if (pos === this.text.length) player.finish = now - this.start;
        else {
          // Coalesce ten players' updates into one shared snapshot per 120 ms.
          this.flush ??= setTimeout(() => {
            this.flush = null;
            this.broadcast();
          }, 120);
          return;
        }
      }
      this.broadcast();
    });
    this.broadcast();
    return response;
  }

  broadcast() {
    const players = [...this.players.values()];
    if (players.length && players.every((p) => p.finish)) {
      this.ended = true;
      clearTimeout(this.deadline);
    }
    const state = {
      players,
      round: this.round,
      text: this.text,
      elapsed: this.start ? Date.now() - this.start : 0,
      ended: this.ended,
    };
    for (const [socket, p] of this.players) {
      if (socket.readyState === 1)
        socket.send(JSON.stringify({ ...state, me: p.id }));
    }
  }
}
