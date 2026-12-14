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
