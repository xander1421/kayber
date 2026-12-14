// One transient coordinator per invitation. No account, keystrokes or profile data.
const capacity = 10;
const streamCapacity = 2000;
const origins = new Set([
  "https://www.alexpruteanu.cloud",
  "https://kayber.vercel.app",
  "https://www.kayker.alexpruteanu.cloud",
]);
import texts from "./passages.json";

const encoder = new TextEncoder();
const maxPasswordBytes = 64;
const maxAuthFails = 10;
const maxRoomBans = 64;
const LEADERBOARD_GAMES = new Set(["tetris", "racing", "snake", "bowling"]);
const LEADERBOARD_KINDS = new Set(["human", "agent"]);
const LEADERBOARD_CAP = 100;
const LEADERBOARD_SCORE_CAP = {
  tetris: 9_999_999,
  racing: 9_999_999,
  snake: 9_999_999,
  bowling: 300,
};

function corsHeaders(req, methods = "GET, POST, OPTIONS") {
  const origin = req.headers.get("Origin") || "*";
  const allow =
    origins.has(origin) ||
    /^https?:\/\/(localhost|127\.0\.0\.1)(:\d+)?$/.test(origin)
      ? origin
      : "*";
  return {
    "Access-Control-Allow-Origin": allow,
    "Access-Control-Allow-Methods": methods,
    "Access-Control-Allow-Headers": "Content-Type",
    "Access-Control-Max-Age": "86400",
  };
}

function jsonResponse(req, body, status = 200, extraHeaders = {}) {
  return new Response(JSON.stringify(body), {
    status,
    headers: {
      "Content-Type": "application/json; charset=utf-8",
      ...corsHeaders(req),
      ...extraHeaders,
    },
  });
}

function cleanText(val, maxLen) {
  if (typeof val !== "string") return "";
  return val
    .replace(/[\u0000-\u001f\u007f<>]/g, "")
    .trim()
    .slice(0, maxLen);
}
const tetrisSeeds = [
  "9e3779b97f4a7c15",
  "c2b2ae3d27d4eb4f",
  "165667b19e3779f9",
  "85ebca77c2b2ae63",
  "27d4eb2f165667c5",
  "a24baed4963ee407",
  "9fb21c651e98df25",
  "d1b54a32d192ed03",
  "6c62272e07bb0142",
  "bf58476d1ce4e5b9",
  "94d049bb133111eb",
  "ff51afd7ed558ccd",
  "c4ceb9fe1a85ec53",
  "3c79ac492ba7b653",
  "1c69b3f74ac4ae35",
  "7e75eed1a2b3c4d5",
];

function isLoopbackIp(ip) {
  return !ip || ip === "127.0.0.1" || ip === "::1" || ip === "::ffff:127.0.0.1";
}

function validCid(cid) {
  return typeof cid === "string" && /^[a-f0-9]{32}$/.test(cid) ? cid : "";
}

async function hashPassword(salt, password) {
  const pwBytes = encoder.encode(password);
  const input = new Uint8Array(salt.length + pwBytes.length);
  input.set(salt);
  input.set(pwBytes, salt.length);
  return new Uint8Array(await crypto.subtle.digest("SHA-256", input));
}

function equalBytes(a, b) {
  if (!a || !b || a.length !== b.length) return false;
  let diff = 0;
  for (let i = 0; i < a.length; i++) diff |= a[i] ^ b[i];
  return diff === 0;
}

export default {
  async fetch(req, env) {
    const url = new URL(req.url);
    if (url.pathname.startsWith("/api/")) {
      if (req.method === "OPTIONS") {
        return new Response(null, { status: 204, headers: corsHeaders(req) });
      }
      if (url.pathname === "/api/benchmarks/spec" && req.method === "GET") {
        return jsonResponse(
          req,
          {
            name: "Kayber & Brick 3D Arcade AI Agent Benchmark",
            version: "1.0",
            site: "https://www.alexpruteanu.cloud/benchmarks",
            games: {
              tetris: {
                url: "https://www.alexpruteanu.cloud/tetris/",
                metric: "lines",
                maxScore: LEADERBOARD_SCORE_CAP.tetris,
                browserApi: "window.brickBench",
              },
              racing: {
                url: "https://www.alexpruteanu.cloud/racing/",
                metric: "cars_overtaken",
                maxScore: LEADERBOARD_SCORE_CAP.racing,
                browserApi: "window.brickBench",
              },
              snake: {
                url: "https://www.alexpruteanu.cloud/snake/",
                metric: "apples",
                maxScore: LEADERBOARD_SCORE_CAP.snake,
                browserApi: "window.brickBench",
              },
              bowling: {
                url: "https://www.alexpruteanu.cloud/bowling/",
                metric: "strikes",
                maxScore: LEADERBOARD_SCORE_CAP.bowling,
                browserApi: "window.brickBench",
              },
            },
            endpoints: {
              leaderboard: "GET /api/leaderboard?game=tetris|racing|snake|bowling|all",
              submit: "POST /api/leaderboard/submit",
            },
          },
          200,
          { "Cache-Control": "public, max-age=300" },
        );
      }
      if (
        (url.pathname === "/api/leaderboard" && req.method === "GET") ||
        (url.pathname === "/api/leaderboard/submit" && req.method === "POST")
      ) {
        return env.ROOMS.getByName("leaderboard-v1").fetch(req);
      }
      return jsonResponse(req, { error: "Not found" }, 404);
    }
    if (req.headers.get("Upgrade")?.toLowerCase() !== "websocket")
      return new Response("WebSocket required", { status: 426 });
    if (
      !origins.has(req.headers.get("Origin")) &&
      !["localhost", "127.0.0.1"].includes(url.hostname)
    )
      return new Response(null, { status: 403 });
    if (!/^\/(match|[a-f0-9]{32}|tetris\/[a-f0-9]{32}|stream\/[a-f0-9]{16}|tetris-stream\/[a-f0-9]{16})$/.test(url.pathname))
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
  isTetris = false;
  isStream = false;
  streamId = "";
  streamer = null;
  lastChatAtkAt = 0;
  round = 0;
  start = 0;
  text = "";
  ended = false;
  passwordSalt = null;
  passwordHash = null;
  bans = [];
  nextBanId = 0;
  authFails = new Map();
  submitRates = new Map();

  async handleLeaderboardGet(req, url) {
    const gameParam = (url.searchParams.get("game") || "all").toLowerCase();
    if (gameParam === "all") {
      const games = {};
      for (const g of LEADERBOARD_GAMES) {
        const [humans, agents] = await Promise.all([
          this.storage.get(`lb:${g}:human`),
          this.storage.get(`lb:${g}:agent`),
        ]);
        games[g] = {
          humans: Array.isArray(humans) ? humans : [],
          agents: Array.isArray(agents) ? agents : [],
        };
      }
      return jsonResponse(
        req,
        { game: "all", cap: LEADERBOARD_CAP, updatedAt: Date.now(), games },
        200,
        { "Cache-Control": "public, max-age=5" },
      );
    }
    if (!LEADERBOARD_GAMES.has(gameParam)) {
      return jsonResponse(req, { error: "Unknown game" }, 400);
    }
    const [humans, agents] = await Promise.all([
      this.storage.get(`lb:${gameParam}:human`),
      this.storage.get(`lb:${gameParam}:agent`),
    ]);
    return jsonResponse(
      req,
      {
        game: gameParam,
        cap: LEADERBOARD_CAP,
        updatedAt: Date.now(),
        humans: Array.isArray(humans) ? humans : [],
        agents: Array.isArray(agents) ? agents : [],
      },
      200,
      { "Cache-Control": "public, max-age=5" },
    );
  }

  async handleLeaderboardSubmit(req) {
    const ip =
      req.headers.get("CF-Connecting-IP") ||
      req.headers.get("X-Forwarded-For")?.split(",")[0]?.trim() ||
      "local";
    const now = Date.now();
    const recent = (this.submitRates.get(ip) || []).filter((t) => now - t < 60_000);
    if (recent.length >= 24) {
      return jsonResponse(req, { error: "Rate limit exceeded; retry in a minute." }, 429);
    }
    recent.push(now);
    this.submitRates.set(ip, recent);

    let body;
    try {
      const raw = await req.text();
      if (raw.length > 2048) return jsonResponse(req, { error: "Payload too large" }, 413);
      body = JSON.parse(raw);
    } catch {
      return jsonResponse(req, { error: "Invalid JSON" }, 400);
    }

    const game = typeof body?.game === "string" ? body.game.toLowerCase() : "";
    const kind = typeof body?.kind === "string" ? body.kind.toLowerCase() : "human";
    if (!LEADERBOARD_GAMES.has(game)) return jsonResponse(req, { error: "Invalid game" }, 400);
    if (!LEADERBOARD_KINDS.has(kind)) return jsonResponse(req, { error: "Invalid kind" }, 400);

    const name = cleanText(body?.name, 32);
    if (name.length < 1) return jsonResponse(req, { error: "Name is required" }, 400);

    const score = Math.floor(Number(body?.score));
    const maxScore = LEADERBOARD_SCORE_CAP[game];
    if (!Number.isFinite(score) || score <= 0 || score > maxScore) {
      return jsonResponse(req, { error: `Score must be 1..${maxScore}` }, 400);
    }

    const metric = Math.max(0, Math.min(999_999, Math.floor(Number(body?.metric) || 0)));
    const level = Math.max(0, Math.min(999, Math.floor(Number(body?.level) || 0)));
    const provider = cleanText(body?.provider, 24);
    const harness = cleanText(body?.harness, 32);
    const seed = cleanText(String(body?.seed ?? ""), 24);
    const ticks = Math.max(0, Math.min(100_000_000, Math.floor(Number(body?.ticks) || 0)));
    const traceHash =
      typeof body?.trace_hash === "string" && /^[a-f0-9]{16,64}$/i.test(body.trace_hash.trim())
        ? body.trace_hash.trim().toLowerCase()
        : "";

    const entry = {
      name,
      score,
      metric,
      level,
      ...(provider ? { provider } : {}),
      ...(harness ? { harness } : {}),
      ...(seed ? { seed } : {}),
      ...(ticks ? { ticks } : {}),
      ...(traceHash ? { trace_hash: traceHash } : {}),
      ts: now,
    };

    const key = `lb:${game}:${kind}`;
    const norm = name.toLowerCase();
    const result = await this.storage.transaction(async (txn) => {
      const existing = await txn.get(key);
      const list = Array.isArray(existing) ? [...existing] : [];
      const idx = list.findIndex((e) => (e.name || "").toLowerCase() === norm);
      let improved = true;
      if (idx >= 0) {
        const prev = list[idx];
        if (score > prev.score || (score === prev.score && metric > (prev.metric || 0))) {
          list[idx] = entry;
        } else {
          improved = false;
        }
      } else {
        list.push(entry);
      }
      list.sort((a, b) => b.score - a.score || (b.metric || 0) - (a.metric || 0) || a.ts - b.ts);
      const trimmed = list.slice(0, LEADERBOARD_CAP);
      await txn.put(key, trimmed);
      const rank = trimmed.findIndex((e) => (e.name || "").toLowerCase() === norm) + 1;
      return { rank, total: trimmed.length, improved, top: trimmed };
    });

    return jsonResponse(req, { ok: true, game, kind, ...result, entry }, 200);
  }

  isBanned(cid, ip) {
    const pubIp = isLoopbackIp(ip) ? "" : ip;
    return this.bans.some(
      (b) => (cid && b.cid === cid) || (pubIp && b.ip === pubIp),
    );
  }

  allocateBanId() {
    for (let i = 0; i < 255; i++) {
      this.nextBanId = (this.nextBanId % 255) + 1;
      if (!this.bans.some((b) => b.id === this.nextBanId)) return this.nextBanId;
    }
    return 1;
  }

  reject(socket, error, status, closeCode) {
    if (socket.readyState === 1) {
      socket.send(JSON.stringify({ error, status }));
    }
    socket.close(closeCode, status);
  }

  fetch(req) {
    const url = new URL(req.url);
    if (url.pathname === "/admit") return this.admit();
    if (url.pathname === "/api/leaderboard" && req.method === "GET")
      return this.handleLeaderboardGet(req, url);
    if (url.pathname === "/api/leaderboard/submit" && req.method === "POST")
      return this.handleLeaderboardSubmit(req);
    if (url.pathname.startsWith("/tetris/") || url.pathname.startsWith("/tetris-stream/"))
      this.isTetris = true;
    if (url.pathname.startsWith("/stream/") || url.pathname.startsWith("/tetris-stream/")) {
      this.isStream = true;
      this.streamId = url.pathname.split("/")[2] || "";
    }
    const [client, socket] = Object.values(new WebSocketPair());
    socket.accept();
    const response = new Response(null, { status: 101, webSocket: client });
    if (url.pathname === "/match") {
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
    const ip =
      req.headers.get("CF-Connecting-IP") ||
      req.headers.get("X-Forwarded-For")?.split(",")[0]?.trim() ||
      "";
    const awaitJoin = url.searchParams.get("v") === "2";
    let joined = false;
    let joining = false;
    let player = null;
    let expire = null;
    let joinTimeout = null;
    const leave = () => {
      clearTimeout(expire);
      clearTimeout(joinTimeout);
      if (!this.players.delete(socket)) return;
      if (this.streamer === socket) {
        this.streamer = this.players.keys().next().value || null;
        if (this.streamer) {
          const nextHost = this.players.get(this.streamer);
          if (nextHost) nextHost.id = 3;
        }
      }
      if (!this.players.size) {
        clearTimeout(this.deadline);
        this.start = 0;
        this.round = 0;
        this.ended = false;
        this.text = "";
        this.streamer = null;
        this.lastChatAtkAt = 0;
        this.passwordSalt = null;
        this.passwordHash = null;
        this.bans = [];
        this.nextBanId = 0;
        this.authFails.clear();
      } else this.broadcast();
    };
    socket.addEventListener("close", leave);
    socket.addEventListener("error", leave);

    const completeJoin = async (rawCid, rawPw) => {
      if (joined || joining) return;
      joining = true;
      clearTimeout(joinTimeout);
      const cid = validCid(rawCid);
      const pw = typeof rawPw === "string" ? rawPw : "";
      if (encoder.encode(pw).length > maxPasswordBytes) {
        return this.reject(socket, 2, "Password too long.", 4003);
      }
      if (this.isBanned(cid, ip)) {
        return this.reject(socket, 3, "You are banned from this room.", 4006);
      }
      let createdLock = false;
      if (this.players.size === 0 && !this.passwordHash && pw) {
        const salt = new Uint8Array(16);
        crypto.getRandomValues(salt);
        const hash = await hashPassword(salt, pw);
        if (socket.readyState !== 1) return;
        if (this.players.size === 0 && !this.passwordHash) {
          this.passwordSalt = salt;
          this.passwordHash = hash;
          createdLock = true;
        }
      }
      if (!createdLock && this.passwordHash) {
        const key = ip || cid || "anon";
        if ((this.authFails.get(key) || 0) >= maxAuthFails) {
          return this.reject(
            socket,
            5,
            "Too many wrong password attempts. Try again later.",
            4008,
          );
        }
        if (!pw) {
          return this.reject(socket, 1, "This room requires a password.", 4004);
        }
        const expected = this.passwordHash;
        const actual = await hashPassword(this.passwordSalt, pw);
        if (socket.readyState !== 1) return;
        if (!equalBytes(actual, expected)) {
          if (this.authFails.size < 256 || this.authFails.has(key)) {
            this.authFails.set(key, (this.authFails.get(key) || 0) + 1);
          }
          return this.reject(socket, 2, "Wrong password. Try again.", 4005);
        }
      }
      if (socket.readyState !== 1) return;
      if (this.isBanned(cid, ip)) {
        return this.reject(socket, 3, "You are banned from this room.", 4006);
      }
      const cap = this.isStream ? streamCapacity : capacity;
      if (this.players.size >= cap || (this.start && !this.ended)) {
        return this.reject(
          socket,
          6,
          "Room full or race underway. Ask for a new invite.",
          4001,
        );
      }
      let id;
      if (this.isStream) {
        if (!this.streamer) {
          this.streamer = socket;
          id = 3;
        } else {
          id = 1;
        }
      } else {
        id = Array.from({ length: capacity }, (_, i) => i + 1).find(
          (n) => ![...this.players.values()].some((p) => p.id === n),
        );
      }
      player = { id, pos: 0, finish: 0, cid, ip };
      joined = true;
      this.players.set(socket, player);
      expire = setTimeout(
        () => socket.close(4002, "Room expired after 10 minutes."),
        600000,
      );
      this.broadcast();
    };

    let windowStart = Date.now(),
      messages = 0;
    socket.addEventListener("message", async ({ data }) => {
      const now = Date.now();
      if (now - windowStart >= 1000) {
        messages = 0;
        windowStart = now;
      }
      if (typeof data !== "string" || data.length > 180 || ++messages > 12)
        return socket.close(4003, "Invalid updates");
      if (!joined) {
        if (!awaitJoin || joining) return;
        let msg;
        try {
          msg = JSON.parse(data);
        } catch {
          return socket.close(4003, "Invalid join");
        }
        if (!msg || msg.join !== true) return socket.close(4003, "Invalid join");
        await completeJoin(msg.cid, msg.pw);
        return;
      }
      if (!this.players.has(socket)) return;
      const isHost = this.isStream
        ? socket === this.streamer
        : socket === this.players.keys().next().value;
      if (data === "start") {
        if (!isHost || (!this.isStream && this.players.size < 2) || (this.start && !this.ended))
          return;
        this.round++;
        this.ended = false;
        if (this.isTetris) {
          this.text = tetrisSeeds[this.round % tetrisSeeds.length];
        } else {
          const choices = texts.filter((t) => t !== this.text);
          this.text = choices[Math.floor(Math.random() * choices.length)];
        }
        this.start = now + 3500;
        for (const p of this.players.values()) {
          p.pos = 0;
          p.finish = 0;
        }
        clearTimeout(this.deadline);
        this.deadline = setTimeout(
          () => {
            this.ended = true;
            this.broadcast();
          },
          this.isTetris ? 303500 : 183500,
        );
      } else if (this.isTetris && data.startsWith("atk:")) {
        if (!this.start || now < this.start || this.ended || player.finish)
          return;
        const lines = Number(data.slice(4));
        if (!Number.isInteger(lines) || lines < 1 || lines > 4) return;
        if (this.isStream) {
          if (socket === this.streamer) {
            const payload = JSON.stringify({ attack: lines, from: "Streamer" });
            for (const [sock, p] of this.players) {
              if (sock !== socket && !p.finish && sock.readyState === 1) {
                sock.send(payload);
              }
            }
          } else if (now - this.lastChatAtkAt >= 1200 && this.streamer?.readyState === 1) {
            this.lastChatAtkAt = now;
            this.streamer.send(JSON.stringify({ attack: 1, from: "Chat" }));
          }
          return;
        }
        const payload = JSON.stringify({ attack: lines, from: player.id });
        for (const [sock, p] of this.players) {
          if (sock !== socket && !p.finish && sock.readyState === 1) {
            sock.send(payload);
          }
        }
        return;
      } else if (this.isTetris && data.startsWith("topout:")) {
        const match = /^topout:(\d+):(\d+)$/.exec(data);
        if (
          !match ||
          +match[1] !== this.round ||
          !this.start ||
          now < this.start ||
          this.ended ||
          player.finish
        )
          return;
        const lines = Number(match[2]);
        if (lines > 250) return;
        player.pos = lines;
        player.finish = Math.max(1, now - this.start);
      } else if (data.startsWith("kick:") || data.startsWith("ban:")) {
        if (!isHost) return;
        const isBan = data.startsWith("ban:");
        const targetId = Number(data.slice(isBan ? 4 : 5));
        if (!Number.isInteger(targetId) || targetId === player.id) return;
        let targetSock = null;
        let target = null;
        for (const [sock, p] of this.players) {
          if (p.id === targetId) {
            targetSock = sock;
            target = p;
            break;
          }
        }
        if (!targetSock) return;
        this.players.delete(targetSock);
        if (isBan) {
          const pubIp = isLoopbackIp(target.ip) ? "" : target.ip;
          if (target.cid || pubIp) {
            this.bans = this.bans.filter(
              (b) =>
                !(
                  (target.cid && b.cid === target.cid) ||
                  (pubIp && b.ip === pubIp)
                ),
            );
            if (this.bans.length >= maxRoomBans) this.bans.shift();
            this.bans.push({
              id: this.allocateBanId(),
              seat: target.id,
              cid: target.cid,
              ip: pubIp,
            });
          }
          this.reject(targetSock, 3, "You are banned from this room.", 4006);
        } else {
          this.reject(
            targetSock,
            4,
            "You were removed from the room by the host.",
            4007,
          );
        }
      } else if (data.startsWith("unban:")) {
        if (!isHost) return;
        const banId = Number(data.slice(6));
        if (!Number.isInteger(banId) || banId < 0) return;
        if (banId === 0) this.bans = [];
        else this.bans = this.bans.filter((b) => b.id !== banId);
      } else if (data.startsWith("pw:")) {
        if (!isHost) return;
        const nextPw = data.slice(3);
        if (encoder.encode(nextPw).length > maxPasswordBytes) return;
        if (!nextPw) {
          this.passwordSalt = null;
          this.passwordHash = null;
        } else {
          const salt = new Uint8Array(16);
          crypto.getRandomValues(salt);
          const hash = await hashPassword(salt, nextPw);
          if (
            !this.players.has(socket) ||
            (this.isStream
              ? socket !== this.streamer
              : socket !== this.players.keys().next().value)
          )
            return;
          this.passwordSalt = salt;
          this.passwordHash = hash;
        }
        this.authFails.clear();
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
        if (this.isTetris) {
          if (pos > 250 || pos === player.pos) return;
          player.pos = pos;
          this.flush ??= setTimeout(() => {
            this.flush = null;
            this.broadcast();
          }, 120);
          return;
        }
        if (
          pos > this.text.length ||
          pos === player.pos ||
          pos > 2 + (now - this.start) / 30
        )
          return;
        player.pos = pos;
        if (pos === this.text.length) player.finish = Math.max(1, now - this.start);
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
    if (awaitJoin) {
      joinTimeout = setTimeout(() => {
        if (!joined) socket.close(4003, "Join timeout");
      }, 10000);
    } else {
      completeJoin("", "");
    }
    return response;
  }

  broadcast() {
    if (this.isStream) return this.broadcastStream();
    const players = [...this.players.values()].map(({ id, pos, finish }) => ({
      id,
      pos,
      finish,
    }));
    const done = this.isTetris
      ? players.filter((p) => !p.finish).length <= 1
      : players.every((p) => p.finish);
    if (this.start && players.length && done) {
      this.ended = true;
      clearTimeout(this.deadline);
    }
    const hostSocket = this.players.keys().next().value;
    const banned = this.bans.map(({ id, seat }) => ({ id, seat }));
    const state = {
      players,
      round: this.round,
      text: this.text,
      elapsed: this.start ? Date.now() - this.start : 0,
      ended: this.ended,
      locked: !!this.passwordHash,
    };
    for (const [socket, p] of this.players) {
      if (socket.readyState === 1) {
        const payload =
          socket === hostSocket && banned.length
            ? { ...state, me: p.id, banned }
            : { ...state, me: p.id };
        socket.send(JSON.stringify(payload));
      }
    }
  }

  broadcastStream() {
    const all = [...this.players.entries()];
    const crowd = all.length;
    if (!crowd) return;
    let finished = 0;
    let leaderPos = 0;
    let leaderFinish = 0;
    const streamerP = this.streamer ? this.players.get(this.streamer) : null;
    const streamerPos = streamerP?.pos || 0;
    const streamerFinish = streamerP?.finish || 0;
    const positions = [];
    for (const [, p] of all) {
      if (p.finish) finished++;
      if (
        p.pos > leaderPos ||
        (p.pos === leaderPos && p.finish && (!leaderFinish || p.finish < leaderFinish))
      ) {
        leaderPos = p.pos;
        leaderFinish = p.finish;
      }
      positions.push(p.pos);
    }
    const done = this.isTetris
      ? crowd > 1
        ? crowd - finished <= 1
        : finished === crowd
      : finished === crowd;
    if (this.start && done) {
      this.ended = true;
      clearTimeout(this.deadline);
    }

    // Build 32-bucket crowd wave histogram and Beat-the-Streamer count for OBS overlay
    const maxPos = Math.max(1, this.isTetris ? Math.max(leaderPos, 20) : this.text.length || 1);
    const counts = new Array(32).fill(0);
    let beatingStreamer = 0;
    for (const [sock, p] of all) {
      const b = Math.min(31, Math.floor((p.pos / maxPos) * 31));
      counts[b]++;
      if (sock !== this.streamer) {
        const ahead = this.isTetris
          ? p.pos > streamerPos || (!p.finish && streamerFinish > 0)
          : (p.finish > 0 && (!streamerFinish || p.finish < streamerFinish)) ||
            (!p.finish && !streamerFinish && p.pos > streamerPos);
        if (ahead) beatingStreamer++;
      }
    }
    const maxBucket = Math.max(1, ...counts);
    const wave = counts.map((n) => Math.round((n / maxBucket) * 255));
    positions.sort((a, b) => a - b);
    const median = positions[Math.floor(positions.length / 2)] || 0;
    const telemetry = {
      ended: this.ended,
      streamerFinished: streamerFinish > 0,
      crowd,
      finished,
      beatingStreamer,
      leader: leaderPos,
      median,
      wave,
    };

    const elapsed = this.start ? Date.now() - this.start : 0;
    const text = this.round === 0 ? this.streamId : this.text;
    const locked = !!this.passwordHash;
    for (const [socket, p] of all) {
      if (socket.readyState !== 1) continue;
      let ahead = 0;
      for (const [, other] of all) {
        const better = this.isTetris
          ? other.pos > p.pos || (!other.finish && p.finish > 0)
          : (other.finish > 0 && (!p.finish || other.finish < p.finish)) ||
            (!other.finish && !p.finish && other.pos > p.pos);
        if (better) ahead++;
      }
      const isMeStreamer = socket === this.streamer;
      const players = isMeStreamer
        ? [
            { id: 3, pos: p.pos, finish: p.finish },
            { id: 2, pos: leaderPos, finish: leaderFinish },
          ]
        : [
            { id: 1, pos: p.pos, finish: p.finish },
            { id: 2, pos: leaderPos, finish: leaderFinish },
            { id: 3, pos: streamerPos, finish: streamerFinish },
          ];
      const payload = {
        players,
        crowd,
        place: ahead + 1,
        round: this.round,
        text,
        elapsed,
        ended: this.ended,
        locked,
        me: isMeStreamer ? 3 : 1,
      };
      if (isMeStreamer) payload.telemetry = telemetry;
      socket.send(JSON.stringify(payload));
    }
  }
}
