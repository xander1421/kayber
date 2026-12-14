const assert = require("node:assert/strict");
const fs = require("node:fs");
const vm = require("node:vm");
const test = require("node:test");
const tick = () => new Promise(resolve => setImmediate(resolve));

test("binary event frames survive fragmentation, coalescing and stale datagrams", async () => {
  const sent = [];
  let control, progress, now = 2000;
  function pipe(set) {
    return {
      readable: new ReadableStream({ start: set }),
      writable: new WritableStream({ write: data => sent.push([...data]) }),
    };
  }
  class WebTransport {
    closed = new Promise(() => {});
    datagrams = pipe(c => { progress = c; });
    createBidirectionalStream() { return pipe(c => { control = c; }); }
    close() {}
  }
  const window = { addEventListener() {} };
  vm.runInNewContext(fs.readFileSync(__dirname + "/../web/rooms.js", "utf8"), {
    window, WebTransport, TextDecoder, Uint8Array, performance: { now: () => now },
    location: { hostname: "localhost", hash: "#event=1234567890" },
    document: { documentElement: { dataset: { racePin: "[42]" } } },
  });
  await tick();
  const room = window.kayberRoom;
  assert.deepEqual(sent, [[3]]);
  const frame = Buffer.from([
    33,0, 1,2,1,2, 0,0, 24,252,255,255, 160,134,1,0, 0,0,0,0,
    1,0,0,0,0,0, 2,0,0,0,0,0, 97,98,99,
  ]);
  control.enqueue(frame.subarray(0,1));
  control.enqueue(frame.subarray(1,20));
  control.enqueue(frame.subarray(20));
  await tick();
  // Progress before the first poll must preserve the full state.
  const packet = Uint8Array.of(229,193,0,1,160,134,160,134);
  progress.enqueue(packet);
  await tick();
  const first = JSON.parse(room("pollBinary"));
  assert.equal(first.text, "abc");
  assert.equal(first.elapsed, -1000);
  assert.equal(first.place, 100000);
  assert.equal(first.crowd, 100000);
  assert.equal(first.serial, 485);
  progress.enqueue(packet);
  await tick();
  assert.equal(room("pollBinary"), null);
  const next = Uint8Array.of(230,129,1,2,1,0,160,134);
  control.enqueue(Uint8Array.of(8));
  control.enqueue(Uint8Array.of(0, ...next));
  await tick();
  assert.deepEqual(room("pollBinary"), next);
  room("progress", 2);
  now += 53;
  control.enqueue(Uint8Array.of(8,0,231,129,2,2,1,0,160,134));
  await tick();
  assert.equal(room("timing"), "Round trip 53 ms · Queued 0 ms");
  now = 2100;
  room("progress", 1);
  now = 2999;
  room("progress", 1);
  await tick();
  assert.deepEqual(sent.slice(1), [[2]]);
  now = 3000;
  room("progress", 1);
  now += 53;
  // The first small-event reply still honors the preceding large-event send.
  control.enqueue(Uint8Array.of(8,0,232,1,1,2,1,0,2,0));
  await tick();
  assert.equal(room("timing"), "Round trip 53 ms · Queued 900 ms");
  room("progress", 2);
  now = 3999;
  room("progress", 2);
  await tick();
  assert.deepEqual(sent.slice(1), [[2],[1]]);
  now = 4000;
  room("progress", 2);
  now = 4400;
  room("progress", 0);
  now = 4420;
  room("progress", 2);
  now = 4599;
  room("progress", 0);
  await tick();
  assert.deepEqual(sent.slice(1), [[2],[1],[2],[0],[2]]);
  now = 4600;
  room("progress", 0);
  room("progress", 3);
  await tick();
  assert.deepEqual(sent.slice(1), [[2],[1],[2],[0],[2],[0],[3]]);
  const end = Buffer.from(frame.subarray(0,32));
  end[0] = 30;
  end[3] = 3;
  end[21] = 3;
  control.enqueue(Buffer.concat([frame, end]));
  await tick();
  const result = JSON.parse(room("pollBinary"));
  assert.equal(result.ended, true);
  assert.equal(result.text, "abc");
  assert.equal(result.players[0].pos, 3);
});

test("hosted rooms still send text commands and receive JSON", () => {
  let socket;
  const sent = [];
  class WebSocket {
    readyState = 1;
    constructor() { socket = this; }
    send(value) { sent.push(value); }
  }
  const window = { addEventListener() {} };
  vm.runInNewContext(fs.readFileSync(__dirname + "/../web/rooms.js", "utf8"), {
    window, WebSocket, TextDecoder, performance: { now: () => 2000 },
    location: { hostname: "example.test", hash: "" },
    document: { documentElement: { dataset: {} } },
  });
  const room = window.kayberRoom;
  room("match");
  const state = { round: 3, me: 2, text: "abc", players: [{ id: 1, pos: 0 }, { id: 2, pos: 0 }] };
  socket.onmessage({ data: JSON.stringify(state) });
  assert.deepEqual(JSON.parse(room("pollBinary")), state);
  room("progress", 1);
  assert.deepEqual(sent, ["3:1"]);
});

test("event retries once before hello and never replays a possible admission", async () => {
  for (const failBefore of [0, 1, 2]) {
    let attempts = 0, writes = 0;
    class WebTransport {
      closed = new Promise(() => {});
      datagrams = { writable: new WritableStream() };
      constructor() {
        if (++attempts <= failBefore) this.ready = Promise.reject(Error("handshake"));
      }
      createBidirectionalStream() {
        return { writable: new WritableStream({ write() { writes++; throw Error("lost"); } }) };
      }
      close() {}
    }
    const window = { addEventListener() {} };
    vm.runInNewContext(fs.readFileSync(__dirname + "/../web/rooms.js", "utf8"), {
      window, WebTransport, TextDecoder, Uint8Array,
      location: { hostname: "localhost", hash: "#event=1234567890" },
      document: { documentElement: { dataset: { racePin: "[42]" } } },
    });
    await tick();
    assert.equal(attempts, failBefore ? 2 : 1);
    assert.equal(writes, failBefore === 2 ? 0 : 1);
    assert.match(JSON.parse(window.kayberRoom("pollBinary")).status, /unavailable/);
  }
});

test("v4 stream PvP handles 10-byte streamer echoes, 48-byte crowd telemetry and 0xFF start", async () => {
  const sent = [];
  let control, now = 1000;
  function pipe(set) {
    return {
      readable: new ReadableStream({ start: set }),
      writable: new WritableStream({ write: data => sent.push([...data]) }),
    };
  }
  class WebTransport {
    closed = new Promise(() => {});
    datagrams = pipe(() => {});
    createBidirectionalStream() { return pipe(c => { control = c; }); }
    close() {}
  }
  const window = { addEventListener() {} };
  vm.runInNewContext(fs.readFileSync(__dirname + "/../web/rooms.js", "utf8"), {
    window, WebTransport, TextDecoder, Uint8Array, performance: { now: () => now },
    location: { origin: "http://localhost:8080", pathname: "/kayber/", hostname: "localhost", hash: "#stream=0123456789abcdef" },
    document: { documentElement: { dataset: { racePin: "[42]" } } },
    sessionStorage: { getItem: () => null },
  });
  await tick();
  const room = window.kayberRoom;
  assert.deepEqual(sent, [[4]]);
  // 3 players: id=1 (You), id=2 (Leader), id=3 (Streamer), text="abc", crowd=100000
  const init = Buffer.from([
    39,0, 1,2,1,3, 0,0, 0,0,0,0, 160,134,1,0, 0,0,0,0,
    1,0,0,0,0,0, 2,0,0,0,0,0, 3,0,0,0,0,0, 97,98,99,
  ]);
  control.enqueue(init);
  await tick();
  const first = JSON.parse(room("pollBinary"));
  assert.equal(first.crowd, 100000);
  assert.equal(first.players.length, 3);
  room("progress", 2);
  now += 12;
  // v4 10-byte reply: serial=1, pos=2, leader=3, rank=500, crowd=100000, streamer_pos=1, flags=2
  const v4 = Uint8Array.of(10,0, 1,128, 2, 3, 244,1, 160,134, 1, 2);
  control.enqueue(v4);
  await tick();
  assert.equal(room("timing"), "Round trip 12 ms · Queued 0 ms");
  const delta = room("pollBinary");
  assert.equal(delta.length, 10);
  assert.equal(delta[8], 1);
  // 48-byte Crowd Telemetry frame (0xFE sentinel) must be cleanly consumed without error
  const telem = new Uint8Array(50);
  telem[0] = 48;
  telem[2] = 0xfe;
  control.enqueue(telem);
  await tick();
  room("start");
  await tick();
  assert.deepEqual(sent.at(-1), [255]);
});

test("private room password lock, kick, ban and unban wire protocol", async () => {
  const sent = [];
  let control;
  function pipe(set) {
    return {
      readable: new ReadableStream({ start: set }),
      writable: new WritableStream({ write: data => sent.push([...data]) }),
    };
  }
  class WebTransport {
    closed = new Promise(() => {});
    datagrams = pipe(() => {});
    createBidirectionalStream() { return pipe(c => { control = c; }); }
    close() {}
  }
  const store = new Map();
  const window = { addEventListener() {} };
  vm.runInNewContext(fs.readFileSync(__dirname + "/../web/rooms.js", "utf8"), {
    window, WebTransport, TextDecoder, TextEncoder, Uint8Array,
    performance: { now: () => 1000 },
    crypto: require("node:crypto").webcrypto,
    localStorage: { getItem: k => store.get(k) ?? null, setItem: (k, v) => store.set(k, v) },
    history: { replaceState() {} },
    location: { origin: "http://localhost:8080", pathname: "/kayber/", hostname: "localhost", hash: "#room=" + "a".repeat(32) },
    document: { documentElement: { dataset: { racePin: "[42]" } } },
  });
  await tick();
  const room = window.kayberRoom;
  // Guest joined with 0x05 auth hello (ver=2, 16-byte cid, pw_len=0)
  assert.equal(sent[0][0], 5);
  assert.equal(sent[0][1], 2);
  assert.equal(sent[0][18], 0);
  // Server responds with NOTICE_PASSWORD_REQUIRED (code 1)
  const msg = Buffer.from("This room requires a password.");
  const notice = Buffer.concat([Buffer.from([msg.length + 3, 0, 0xfd, 0xfd, 1]), msg]);
  control.enqueue(notice);
  await tick();
  const prompt = JSON.parse(room("poll"));
  assert.equal(prompt.auth_required, true);
  assert.match(prompt.status, /password/i);

  // Guest unlocks with password "secret"
  room("unlock", "secret");
  await tick();
  assert.equal(sent[1][0], 5);
  assert.equal(sent[1][1], 2);
  assert.equal(sent[1][18], 6);
  assert.equal(Buffer.from(sent[1].slice(19)).toString(), "secret");

  // Server sends locked state (flags = 4, me = 1, 2 players: id 1 host & id 2 guest)
  const state = Buffer.from([
    22,0, 0,4,1,2, 0,0, 0,0,0,0,
    1,0,0,0,0,0, 2,0,0,0,0,0,
  ]);
  control.enqueue(state);
  await tick();
  const joined = JSON.parse(room("poll"));
  assert.equal(joined.locked, true);
  assert.equal(joined.players.length, 2);

  // Host kicks, bans, receives ban list, unbans, and changes password
  room("kick", 2);
  room("ban", 2);
  await tick();
  assert.deepEqual(sent.slice(2), [[4, 2], [5, 2]]);
  control.enqueue(Uint8Array.of(5, 0, 0xfd, 0xfc, 1, 7, 2));
  await tick();
  const withBan = JSON.parse(room("poll"));
  assert.deepEqual(withBan.banned, [{ id: 7, seat: 2 }]);

  room("unban", 7);
  room("setPassword", "newpw");
  await tick();
  assert.deepEqual(sent.slice(4), [[7, 7], [6, 5, 110, 101, 119, 112, 119]]);
});

test("Cloudflare Worker RaceRoom enforces password, kick, ban, IP ban and unban", async () => {
  const { EventTarget, Event } = globalThis;
  class MockSocket extends EventTarget {
    readyState = 1;
    sent = [];
    closed = null;
    accept() {}
    send(d) { this.sent.push(JSON.parse(d)); }
    close(code, reason) {
      if (this.readyState === 3) return;
      this.readyState = 3;
      this.closed = { code, reason };
      this.dispatchEvent(new Event("close"));
    }
    emitMessage(data) {
      const ev = new Event("message");
      ev.data = data;
      this.dispatchEvent(ev);
    }
  }
  const source = fs.readFileSync(__dirname + "/worker.js", "utf8")
    .replace(/^import texts from "\.\/passages\.json";/m, `const texts = ${fs.readFileSync(__dirname + "/passages.json", "utf8")};`)
    .replace(/export default \{[\s\S]*?\n\};\n/, "")
    .replace(/export class RaceRoom/, "class RaceRoom") + "\nmodule.exports = { RaceRoom };";
  const mod = { exports: {} };
  let lastSocket;
  vm.runInNewContext(source, {
    module: mod,
    URL,
    Response: class { constructor(_, init) { this.init = init; } },
    WebSocketPair: class {
      constructor() {
        const s = new MockSocket();
        lastSocket = s;
        this[0] = s;
        this[1] = s;
      }
    },
    crypto: require("node:crypto").webcrypto,
    TextEncoder,
    Uint8Array,
    setTimeout,
    clearTimeout,
  });
  const room = new mod.exports.RaceRoom({ storage: {} }, { DAILY_CONNECTIONS: "64" });
  const connect = (ip = "127.0.0.1") => {
    room.fetch({
      url: "https://example.test/" + "a".repeat(32) + "?v=2",
      headers: { get: (k) => (k === "CF-Connecting-IP" ? ip : null) },
    });
    return lastSocket;
  };
  const wait = () => new Promise((r) => setTimeout(r, 10));

  // Host creates password-protected room
  const host = connect("127.0.0.1");
  host.emitMessage(JSON.stringify({ join: true, cid: "1".repeat(32), pw: "alpha" }));
  await wait();
  assert.equal(host.sent.at(-1).locked, true);
  assert.equal(host.sent.at(-1).players.length, 1);

  // Guest without password rejected (error 1)
  const g0 = connect("203.0.113.5");
  g0.emitMessage(JSON.stringify({ join: true, cid: "2".repeat(32), pw: "" }));
  await wait();
  assert.equal(g0.sent.at(-1).error, 1);
  assert.equal(g0.closed.code, 4004);

  // Guest with wrong password rejected (error 2)
  const gWrong = connect("203.0.113.5");
  gWrong.emitMessage(JSON.stringify({ join: true, cid: "2".repeat(32), pw: "bad" }));
  await wait();
  assert.equal(gWrong.sent.at(-1).error, 2);
  assert.equal(gWrong.closed.code, 4005);

  // Guest with right password admitted
  const g1 = connect("203.0.113.5");
  g1.emitMessage(JSON.stringify({ join: true, cid: "2".repeat(32), pw: "alpha" }));
  await wait();
  assert.equal(host.sent.at(-1).players.length, 2);
  const g1Id = g1.sent.at(-1).me;

  // Guest cannot kick host or change password
  g1.emitMessage("kick:1");
  g1.emitMessage("pw:");
  await wait();
  assert.equal(host.readyState, 1);
  assert.equal(host.sent.at(-1).locked, true);

  // Host kicks guest -> guest gets error 4 and CAN rejoin
  host.emitMessage("kick:" + g1Id);
  await wait();
  assert.equal(g1.sent.at(-1).error, 4);
  assert.equal(host.sent.at(-1).players.length, 1);

  const g1Re = connect("203.0.113.5");
  g1Re.emitMessage(JSON.stringify({ join: true, cid: "2".repeat(32), pw: "alpha" }));
  await wait();
  assert.equal(host.sent.at(-1).players.length, 2);

  // Host bans guest -> guest gets error 3, host receives banned list
  host.emitMessage("ban:" + g1Re.sent.at(-1).me);
  await wait();
  assert.equal(g1Re.sent.at(-1).error, 3);
  assert.equal(host.sent.at(-1).banned.length, 1);
  const banId = host.sent.at(-1).banned[0].id;

  // Banned guest cannot rejoin (even with right password OR fresh cid from same public IP!)
  const g1Banned = connect("203.0.113.99");
  g1Banned.emitMessage(JSON.stringify({ join: true, cid: "2".repeat(32), pw: "alpha" }));
  await wait();
  assert.equal(g1Banned.sent.at(-1).error, 3);

  const g1FreshCidSameIp = connect("203.0.113.5");
  g1FreshCidSameIp.emitMessage(JSON.stringify({ join: true, cid: "9".repeat(32), pw: "alpha" }));
  await wait();
  assert.equal(g1FreshCidSameIp.sent.at(-1).error, 3);

  // Host unbans -> guest CAN rejoin
  host.emitMessage("unban:" + banId);
  await wait();
  assert.equal(host.sent.at(-1).banned, undefined);

  const g1Unbanned = connect("203.0.113.5");
  g1Unbanned.emitMessage(JSON.stringify({ join: true, cid: "2".repeat(32), pw: "alpha" }));
  await wait();
  assert.equal(host.sent.at(-1).players.length, 2);

  // Host clears password -> guest joins unlocked
  host.emitMessage("pw:");
  await wait();
  assert.equal(host.sent.at(-1).locked, false);
  const g2 = connect("203.0.113.8");
  g2.emitMessage(JSON.stringify({ join: true, cid: "3".repeat(32), pw: "" }));
  await wait();
  assert.equal(host.sent.at(-1).players.length, 3);
  host.close();
  g1Unbanned.close();
  g2.close();
});

test("Cloudflare Worker RaceRoom runs Stream PvP and Tetris Battle Royale with OBS telemetry", async () => {
  class MockSocket {
    readyState = 1;
    sent = [];
    closed = null;
    listeners = { message: [], close: [], error: [] };
    accept() {}
    addEventListener(type, fn) {
      this.listeners[type]?.push(fn);
    }
    send(data) {
      this.sent.push(JSON.parse(data));
    }
    close(code, reason) {
      if (this.readyState === 3) return;
      this.readyState = 3;
      this.closed = { code, reason };
      for (const fn of this.listeners.close) fn({ code, reason });
    }
    emitMessage(data) {
      for (const fn of this.listeners.message) fn({ data });
    }
  }
  const source = fs
    .readFileSync(__dirname + "/worker.js", "utf8")
    .replace(/^import texts from "\.\/passages\.json";/m, `const texts = ${fs.readFileSync(__dirname + "/passages.json", "utf8")};`)
    .replace(/export default \{[\s\S]*?\n\};\n/, "")
    .replace(/export class RaceRoom/, "class RaceRoom") + "\nmodule.exports = { RaceRoom };";
  const mod = { exports: {} };
  let lastSocket;
  vm.runInNewContext(source, {
    module: mod,
    URL,
    Response: class { constructor(_, init) { this.init = init; } },
    WebSocketPair: class {
      constructor() {
        const s = new MockSocket();
        lastSocket = s;
        this[0] = s;
        this[1] = s;
      }
    },
    crypto: require("node:crypto").webcrypto,
    TextEncoder,
    Uint8Array,
    setTimeout,
    clearTimeout,
  });

  const room = new mod.exports.RaceRoom({ storage: {} }, { DAILY_CONNECTIONS: "64" });
  const sid = "0123456789abcdef";
  const connect = (ip) => {
    room.fetch({
      url: `https://example.test/tetris-stream/${sid}?v=2`,
      headers: { get: (k) => (k === "CF-Connecting-IP" ? ip : null) },
    });
    return lastSocket;
  };
  const wait = () => new Promise((r) => setTimeout(r, 15));

  const streamer = connect("198.51.100.1");
  streamer.emitMessage(JSON.stringify({ join: true, cid: "1".repeat(32), pw: "streamkey" }));
  await wait();
  const s0 = streamer.sent.at(-1);
  assert.equal(s0.me, 3);
  assert.equal(s0.crowd, 1);
  assert.equal(s0.locked, true);
  assert.equal(s0.text, sid);
  assert.equal(s0.telemetry.crowd, 1);
  assert.equal(s0.telemetry.wave.length, 32);

  // Viewer without password rejected
  const vBad = connect("198.51.100.2");
  vBad.emitMessage(JSON.stringify({ join: true, cid: "2".repeat(32), pw: "" }));
  await wait();
  assert.equal(vBad.sent.at(-1).error, 1);

  // Viewer joins with password
  const viewer = connect("198.51.100.2");
  viewer.emitMessage(JSON.stringify({ join: true, cid: "2".repeat(32), pw: "streamkey" }));
  await wait();
  assert.equal(viewer.sent.at(-1).me, 1);
  assert.equal(viewer.sent.at(-1).crowd, 2);
  assert.equal(streamer.sent.at(-1).crowd, 2);

  // Streamer starts round 1 (synced 7-bag 16-hex seed)
  streamer.emitMessage("start");
  await wait();
  assert.equal(streamer.sent.at(-1).round, 1);
  assert.match(streamer.sent.at(-1).text, /^[a-f0-9]{16}$/);
  assert.equal(viewer.sent.at(-1).text, streamer.sent.at(-1).text);

  // Fast-forward past countdown and test live garbage attack + progress
  room.start = Date.now() - 500;
  streamer.emitMessage("atk:3");
  await wait();
  assert.deepEqual(viewer.sent.at(-1), { attack: 3, from: "Streamer" });

  viewer.emitMessage("1:12");
  await new Promise((r) => setTimeout(r, 150));
  assert.equal(streamer.sent.at(-1).telemetry.beatingStreamer, 1);
  assert.equal(streamer.sent.at(-1).telemetry.leader, 12);

  streamer.close();
  viewer.close();
});
