#!/usr/bin/env node
// Kayber AI Typing Bench: Team AGY (Gemini) vs Team Claude racing live in parallel
// over real TLS 1.3 binary WebSockets against the <50 MiB kayber-rooms server.
//
// Usage:
//   node rooms/bench/typing-bench.mjs [--squad 2] [--rounds 1] [--port 4439]
//
// Every keystroke comes from real streaming model output (`agy --output-format stream-json`
// or `claude -p --output-format stream-json`), validated character-by-character against
// Kayber's exact passage, and scored by the live kayber-rooms server.

import crypto from "node:crypto";
import fs from "node:fs";
import path from "node:path";
import tls from "node:tls";
import { spawn } from "node:child_process";
import { fileURLToPath } from "node:url";

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const REPO_ROOT = path.resolve(__dirname, "../..");
const SERVER_BIN = path.join(REPO_ROOT, "rooms/quic/target/release/kayber-rooms");
const WS_GUID = "258EAFA5-E914-47DA-95CA-C5AB0DC85B11";
const decoder = new TextDecoder("utf-8", { fatal: true });

const DEFAULT_ROSTER = [
  { team: "AGY", driver: "agy", model: "gemini-4-hydrogen-low", effort: "low" },
  { team: "AGY", driver: "agy", model: "gemini-4-carbon-low", effort: "low" },
  { team: "AGY", driver: "agy", model: "gemini-4-neon-low", effort: "low" },
  { team: "CLAUDE", driver: "agy", model: "claude-sonnet-5-5-low", effort: "low" },
  { team: "CLAUDE", driver: "agy", model: "claude-opus-5-5-low", effort: "low" },
  { team: "CLAUDE", driver: "agy", model: "claude-sonnet-5-5-medium", effort: "medium" },
];

function parseArgs(argv) {
  const opts = { squad: 2, rounds: 1, port: 4439, timeoutSec: 45, outJson: path.join(__dirname, "last-result.json") };
  for (let i = 2; i < argv.length; i++) {
    const a = argv[i];
    if (a === "--squad" && argv[i + 1]) opts.squad = Math.max(1, Math.min(8, Number(argv[++i])));
    else if (a === "--rounds" && argv[i + 1]) opts.rounds = Math.max(1, Math.min(5, Number(argv[++i])));
    else if (a === "--port" && argv[i + 1]) opts.port = Number(argv[++i]);
    else if (a === "--timeout" && argv[i + 1]) opts.timeoutSec = Number(argv[++i]);
    else if (a === "--out" && argv[i + 1]) opts.outJson = argv[++i];
  }
  return opts;
}

function decodeSnapshot(bytes, prev) {
  const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.length);
  const [round, flags, me, count] = bytes;
  const isEvent = !!(flags & 2);
  let offset = isEvent ? 18 : 10;
  const players = [];
  for (let i = 0; i < count; i++, offset += 6) {
    players.push({
      id: bytes[offset],
      pos: bytes[offset + 1],
      finish: view.getUint32(offset + 2, true),
    });
  }
  const text =
    bytes.length > offset
      ? decoder.decode(bytes.subarray(offset))
      : prev?.round === round
        ? prev.text
        : "";
  const state = {
    round,
    ended: !!(flags & 1),
    me,
    players,
    text,
    serial: view.getUint16(4, true),
    elapsed: view.getInt32(6, true),
  };
  if (isEvent) {
    state.crowd = view.getUint32(10, true);
    state.place = view.getUint32(14, true);
  }
  return state;
}

function encodeWsClientBinary(payload) {
  const mask = crypto.randomBytes(4);
  const len = payload.length;
  const hdrLen = len < 126 ? 2 : 4;
  const out = Buffer.allocUnsafe(hdrLen + 4 + len);
  out[0] = 0x82;
  if (len < 126) {
    out[1] = 0x80 | len;
  } else {
    out[1] = 0x80 | 126;
    out[2] = (len >> 8) & 0xff;
    out[3] = len & 0xff;
  }
  mask.copy(out, hdrLen);
  for (let i = 0; i < len; i++) {
    out[hdrLen + 4 + i] = payload[i] ^ mask[i & 3];
  }
  return out;
}

/** Minimal pinned TLS 1.3 RFC 6455 binary WebSocket client (zero dependencies). */
class PinnedWssClient {
  constructor(port, reqPath, pinBytes) {
    this.port = port;
    this.reqPath = reqPath;
    this.pinBuf = Buffer.from(pinBytes);
    this.state = null;
    this.buf = Buffer.alloc(0);
    this.upgraded = false;
    this.onSnapshot = null;
    this.onEcho = null;
    this.onTelemetry = null;
  }

  connect(helloByte = 4) {
    return new Promise((resolve, reject) => {
      const wsKey = crypto.randomBytes(16).toString("base64");
      const expectedAccept = crypto
        .createHash("sha1")
        .update(wsKey + WS_GUID)
        .digest("base64");

      const sock = (this.sock = tls.connect({
        host: "127.0.0.1",
        port: this.port,
        servername: "localhost",
        minVersion: "TLSv1.3",
        ciphers: "TLS_AES_128_GCM_SHA256",
        rejectUnauthorized: false,
      }));
      sock.setNoDelay(true);

      let settled = false;
      const fail = (err) => {
        if (!settled) {
          settled = true;
          reject(err);
        }
      };
      sock.on("error", fail);
      sock.on("secureConnect", () => {
        const cert = sock.getPeerCertificate(true);
        const digest = crypto.createHash("sha256").update(cert.raw).digest();
        if (!digest.equals(this.pinBuf)) {
          sock.destroy();
          return fail(new Error("TLS certificate pin mismatch"));
        }
        const req =
          `GET /${this.reqPath} HTTP/1.1\r\n` +
          `Host: 127.0.0.1:${this.port}\r\n` +
          `Origin: http://localhost:18793\r\n` +
          `Upgrade: websocket\r\n` +
          `Connection: Upgrade\r\n` +
          `Sec-WebSocket-Key: ${wsKey}\r\n` +
          `Sec-WebSocket-Version: 13\r\n\r\n`;
        sock.write(req);
      });

      sock.on("data", (chunk) => {
        this.buf = this.buf.length ? Buffer.concat([this.buf, chunk]) : chunk;
        if (!this.upgraded) {
          const idx = this.buf.indexOf("\r\n\r\n");
          if (idx < 0) return;
          const header = this.buf.subarray(0, idx).toString("utf8");
          if (
            !header.startsWith("HTTP/1.1 101") ||
            !header.toLowerCase().includes(`sec-websocket-accept: ${expectedAccept.toLowerCase()}`)
          ) {
            sock.destroy();
            return fail(new Error("WebSocket upgrade rejected: " + header.split("\r\n")[0]));
          }
          this.buf = this.buf.subarray(idx + 4);
          this.upgraded = true;
          this.sendByte(helloByte);
          if (!settled) {
            settled = true;
            resolve(this);
          }
        }
        this.drainFrames();
      });
    });
  }

  sendByte(b) {
    if (this.sock && !this.sock.destroyed) {
      this.sock.write(encodeWsClientBinary(Uint8Array.of(b)));
    }
  }

  drainFrames() {
    while (this.buf.length >= 2) {
      const opcode = this.buf[0] & 0x0f;
      let plen = this.buf[1] & 0x7f;
      let hdr = 2;
      if (plen === 126) {
        if (this.buf.length < 4) return;
        plen = (this.buf[2] << 8) | this.buf[3];
        hdr = 4;
      } else if (plen === 127) {
        return;
      }
      if (this.buf.length < hdr + plen) return;
      const payload = this.buf.subarray(hdr, hdr + plen);
      this.buf = this.buf.subarray(hdr + plen);
      if (opcode !== 0x02 || payload.length < 2) continue;
      const size = payload[0] | (payload[1] << 8);
      if (payload.length < size + 2) continue;
      const body = payload.subarray(2, size + 2);
      if (size === 48 && body[0] === 0xfe) {
        this.onTelemetry?.(body);
        continue;
      }
      if ((size === 8 || size === 10) && this.state?.crowd) {
        const rank = body[4] | (body[5] << 8) | ((body[1] & 64) << 10);
        const crowd = body[6] | (body[7] << 8) | ((body[1] & 128) << 9);
        this.onEcho?.({ pos: body[2], leader: body[3], rank, crowd });
        continue;
      }
      this.state = decodeSnapshot(body, this.state);
      this.onSnapshot?.(this.state);
    }
  }

  close() {
    this.sock?.destroy();
  }
}

async function startKayberServer(port, cap) {
  if (!fs.existsSync(SERVER_BIN)) {
    throw new Error(`Missing release server binary at ${SERVER_BIN}; build rooms/quic first.`);
  }
  const proc = spawn(SERVER_BIN, [], {
    env: {
      ...process.env,
      KAYBER_WSS_ADDR: `127.0.0.1:${port}`,
      KAYBER_MAX_CONNECTIONS: String(cap),
      KAYBER_BENCH_UNCAPPED: "1",
    },
    stdio: ["ignore", "pipe", "pipe"],
  });
  let pin = null;
  let stderr = "";
  proc.stderr.on("data", (d) => (stderr += d.toString()));
  await new Promise((resolve, reject) => {
    let out = "";
    const timer = setTimeout(() => reject(new Error("kayber-rooms startup timeout: " + stderr)), 8000);
    proc.on("exit", (code) => {
      clearTimeout(timer);
      reject(new Error(`kayber-rooms exited early (${code}): ${stderr}`));
    });
    proc.stdout.on("data", (d) => {
      out += d.toString();
      const m = out.match(/Local certificate hash (\[[^\]]+\])/);
      if (m) {
        pin = JSON.parse(m[1]);
        clearTimeout(timer);
        resolve();
      }
    });
  });
  return { proc, pin };
}

function getServerRssMiB(pid) {
  try {
    const status = fs.readFileSync(`/proc/${pid}/status`, "utf8");
    const rss = Number(status.match(/^VmRSS:\s+(\d+)/m)?.[1] || 0) / 1024;
    const hwm = Number(status.match(/^VmHWM:\s+(\d+)/m)?.[1] || 0) / 1024;
    return { rss, hwm };
  } catch {
    return { rss: 0, hwm: 0 };
  }
}

function runModelTurn(racer, passage, raceStartMs, timeoutSec) {
  return new Promise((resolve) => {
    const prompt =
      `Typing speed race! Output ONLY the exact passage below verbatim, ` +
      `character-for-character, with no quotes, no markdown, no code block, and no extra words:\n` +
      passage;

    const args =
      racer.driver === "claude"
        ? [
            "-p",
            "--model",
            racer.model,
            "--output-format",
            "stream-json",
            "--verbose",
            "--include-partial-messages",
            "--strict-mcp-config",
            "--mcp-config",
            '{"mcpServers":{}}',
            prompt,
          ]
        : [
            "--model",
            racer.model,
            "--effort",
            racer.effort || "low",
            "--output-format",
            "stream-json",
            "--disable-slash-commands",
            `-p=${prompt}`,
          ];

    const bin = racer.driver === "claude" ? "claude" : "agy";
    const child = spawn(bin, args, { stdio: ["ignore", "pipe", "pipe"] });
    const spawnMs = performance.now();
    racer.launchDelayMs = Math.round(spawnMs - raceStartMs);
    racer.pos = 0;
    racer.errors = 0;
    racer.emittedChars = 0;
    racer.firstTokenMs = null;
    racer.lastTokenMs = null;
    racer.rawOutput = "";
    racer.status = "TYPING";

    let buf = "";
    let finishedLocally = false;
    let settled = false;

    const finish = (reason) => {
      if (settled) return;
      settled = true;
      clearTimeout(killTimer);
      try {
        child.kill("SIGTERM");
      } catch {}
      if (!racer.serverFinishMs && racer.pos < passage.length) {
        racer.status = reason || "DNF";
      }
      resolve();
    };

    const killTimer = setTimeout(() => finish("TIMEOUT"), timeoutSec * 1000);

    const ingestText = (delta) => {
      if (!delta || finishedLocally) return;
      const now = performance.now();
      if (racer.firstTokenMs === null) {
        racer.firstTokenMs = Math.max(1, now - raceStartMs);
      }
      racer.lastTokenMs = Math.max(racer.firstTokenMs + 1, now - raceStartMs);
      racer.rawOutput += delta;

      let advanced = false;
      for (let i = 0; i < delta.length; i++) {
        const ch = delta[i];
        if (racer.pos >= passage.length) break;
        racer.emittedChars++;
        if (ch === passage[racer.pos]) {
          racer.pos++;
          advanced = true;
        } else {
          // Strict Kayber stop-on-error: ignore wrong char, record typo penalty.
          racer.errors++;
        }
      }
      if (advanced) {
        racer.ws.sendByte(racer.pos);
        if (racer.pos === passage.length) {
          finishedLocally = true;
          racer.localFinishMs = now - raceStartMs;
          racer.status = "FINISHED";
          setTimeout(() => finish("FINISHED"), 250);
        }
      }
    };

    child.stdout.on("data", (chunk) => {
      buf += chunk.toString("utf8");
      let nl;
      while ((nl = buf.indexOf("\n")) >= 0) {
        const line = buf.slice(0, nl).trim();
        buf = buf.slice(nl + 1);
        if (!line) continue;
        let obj;
        try {
          obj = JSON.parse(line);
        } catch {
          continue;
        }
        // Parse agy stream-json text_delta
        if (
          obj.event === "step_update" &&
          obj.step_update?.step_type === "agent_response" &&
          typeof obj.step_update.text_delta === "string"
        ) {
          ingestText(obj.step_update.text_delta);
        }
        // Parse claude stream-json content_block_delta
        if (
          obj.type === "stream_event" &&
          obj.event?.type === "content_block_delta" &&
          typeof obj.event.delta?.text === "string"
        ) {
          ingestText(obj.event.delta.text);
        }
        if (obj.event === "result" || obj.type === "result") {
          setTimeout(() => finish(racer.pos === passage.length ? "FINISHED" : "DNF"), 250);
        }
      }
    });

    child.on("close", () => {
      // Allow a brief grace window for final server finish Snapshot frame to arrive.
      setTimeout(() => finish(racer.pos === passage.length ? "FINISHED" : "DNF"), 300);
    });
    child.on("error", () => finish("SPAWN_ERR"));
  });
}

function renderProgress(racers, passageLen, round, totalRounds, elapsedSec) {
  const barW = 24;
  const lines = [
    `\n--- Round ${round}/${totalRounds} · ${elapsedSec.toFixed(1)}s · passage ${passageLen} chars ---`,
  ];
  for (const r of racers) {
    const pct = Math.min(1, r.pos / Math.max(1, passageLen));
    const fill = Math.round(pct * barW);
    const bar = "█".repeat(fill) + "░".repeat(barW - fill);
    const tag = r.team === "AGY" ? "[AGY]   " : "[CLAUDE]";
    const label = `${r.model}#${r.seat}`.padEnd(28);
    const fin = r.serverFinishMs
      ? `#${r.serverPlace} ${(r.serverFinishMs / 1000).toFixed(2)}s`
      : r.status;
    lines.push(`  ${tag} ${label} ${bar} ${String(r.pos).padStart(3)}/${passageLen}  err:${String(r.errors).padStart(2)}  ${fin}`);
  }
  process.stdout.write(lines.join("\n") + "\n");
}

async function main() {
  const opts = parseArgs(process.argv);
  const totalRacers = DEFAULT_ROSTER.length * opts.squad;
  console.log(
    `Kayber AI Typing Bench: Team AGY vs Team Claude | ${DEFAULT_ROSTER.length} models × ${opts.squad} parallel seats = ${totalRacers} live CLI racers | ${opts.rounds} round(s)`,
  );

  const { proc: serverProc, pin } = await startKayberServer(opts.port, totalRacers + 16);
  const racers = [];
  let host = null;

  try {
    // 1. Connect Stream Host over real pinned TLS 1.3 WebSocket and create live stream room.
    host = new PinnedWssClient(opts.port, "stream/host", pin);
    const hostInit = new Promise((resolve) => {
      host.onSnapshot = (s) => {
        if (s.me === 3 && s.round === 0 && /^[a-f0-9]{16}$/.test(s.text)) {
          resolve(s.text);
        }
      };
    });
    await host.connect(4);
    const streamId = await hostInit;
    console.log(`Live TLS 1.3 stream room created: #stream=${streamId} (port ${opts.port})`);

    // 2. Connect all Team AGY & Team Claude squad seats in parallel over real TLS 1.3 WSS.
    for (const spec of DEFAULT_ROSTER) {
      for (let seat = 1; seat <= opts.squad; seat++) {
        const ws = new PinnedWssClient(opts.port, `stream/${streamId}`, pin);
        const racer = {
          ...spec,
          seat,
          ws,
          pos: 0,
          errors: 0,
          emittedChars: 0,
          firstTokenMs: null,
          lastTokenMs: null,
          localFinishMs: null,
          serverFinishMs: null,
          serverPlace: null,
          status: "READY",
          rounds: [],
        };
        racers.push(racer);
      }
    }
    await Promise.all(
      racers.map(async (r) => {
        const ready = new Promise((resolve) => {
          r.ws.onSnapshot = (s) => {
            if (s.round === 0) resolve();
          };
        });
        await r.ws.connect(4);
        await ready;
      }),
    );
    const memLobby = getServerRssMiB(serverProc.pid);
    console.log(
      `All ${racers.length} encrypted TLS 1.3 AI racer sockets joined (server VmRSS=${memLobby.rss.toFixed(2)} MiB, VmHWM=${memLobby.hwm.toFixed(2)} MiB)`,
    );

    const allRoundReports = [];

    for (let roundNum = 1; roundNum <= opts.rounds; roundNum++) {
      // Wait for all racers to receive the new round's Snapshot from kayber-rooms.
      const roundReady = Promise.all(
        racers.map(
          (r) =>
            new Promise((resolve) => {
              r.serverFinishMs = null;
              r.serverPlace = null;
              r.ws.onSnapshot = (s) => {
                if (s.round === roundNum && !s.ended) {
                  resolve(s);
                } else if (s.round === roundNum && s.ended) {
                  const me = s.players.find((p) => p.id === s.me);
                  if (me?.finish > 0) {
                    r.serverFinishMs = me.finish;
                    r.serverPlace = s.place;
                    r.status = "FINISHED";
                  }
                }
              };
            }),
        ),
      );
      // Host triggers live stream round start / rematch via opcode 0xFF!
      host.sendByte(255);
      const snaps = await roundReady;
      const passage = snaps[0].text;
      const countdownMs = Math.max(0, -snaps[0].elapsed);
      console.log(
        `\nRound ${roundNum}/${opts.rounds} countdown (${(countdownMs / 1000).toFixed(2)}s)...\nPassage (${passage.length} chars): "${passage}"`,
      );
      await new Promise((res) => setTimeout(res, countdownMs + 60));

      const raceStartMs = performance.now();
      const ticker = setInterval(() => {
        renderProgress(
          racers,
          passage.length,
          roundNum,
          opts.rounds,
          (performance.now() - raceStartMs) / 1000,
        );
      }, 1500);

      // Launch ALL models from Team AGY and Team Claude IN PARALLEL!
      await Promise.all(
        racers.map((r) => runModelTurn(r, passage, raceStartMs, opts.timeoutSec)),
      );
      clearInterval(ticker);
      renderProgress(
        racers,
        passage.length,
        roundNum,
        opts.rounds,
        (performance.now() - raceStartMs) / 1000,
      );

      // Compute exact per-racer metrics for this round.
      const roundRows = racers.map((r) => {
        const finished = r.serverFinishMs !== null && r.pos === passage.length;
        const totalMs = r.serverFinishMs ?? r.localFinishMs ?? (r.lastTokenMs ?? 0);
        const streamMs =
          r.firstTokenMs && r.lastTokenMs && r.lastTokenMs > r.firstTokenMs
            ? r.lastTokenMs - r.firstTokenMs
            : totalMs;
        const netWpm = totalMs > 0 ? (r.pos * 12000) / totalMs : 0;
        const streamWpm = streamMs > 0 ? (r.pos * 12000) / streamMs : 0;
        const acc = r.emittedChars > 0 ? (r.pos * 100) / r.emittedChars : 0;
        const row = {
          round: roundNum,
          team: r.team,
          model: r.model,
          seat: r.seat,
          finished,
          status: r.status,
          pos: r.pos,
          passageLen: passage.length,
          errors: r.errors,
          accuracyPct: Number(acc.toFixed(1)),
          ttftMs: r.firstTokenMs ? Math.round(r.firstTokenMs) : null,
          serverFinishMs: r.serverFinishMs,
          serverPlace: r.serverPlace,
          netWpm: Number(netWpm.toFixed(1)),
          streamWpm: Number(streamWpm.toFixed(1)),
        };
        r.rounds.push(row);
        return row;
      });
      allRoundReports.push({ round: roundNum, passage, rows: roundRows });

      // If another round follows, let the host finish so rematch gate opens cleanly.
      if (roundNum < opts.rounds) {
        host.sendByte(passage.length);
        await new Promise((res) => setTimeout(res, 250));
      }
    }

    // Print final standings & Team AGY vs Team Claude summary!
    const flat = allRoundReports.flatMap((r) => r.rows);
    flat.sort(
      (a, b) =>
        (a.serverPlace ?? 9999) - (b.serverPlace ?? 9999) ||
        b.pos - a.pos ||
        b.netWpm - a.netWpm,
    );

    console.log("\n================ KAYBER AI TYPING BENCH RESULTS ================");
    console.log(
      "Place  Team    Model                       Seat  TTFT     Finish   Net WPM  Stream WPM  Acc%    Status",
    );
    for (const r of flat) {
      const pl = r.serverPlace ? `#${r.serverPlace}`.padEnd(6) : "DNF   ";
      const tm = r.team.padEnd(7);
      const md = r.model.padEnd(27);
      const st = `#${r.seat}`.padEnd(5);
      const ttft = (r.ttftMs != null ? `${r.ttftMs}ms` : "—").padStart(7);
      const fin = (r.serverFinishMs != null ? `${(r.serverFinishMs / 1000).toFixed(2)}s` : "—").padStart(7);
      const nw = `${r.netWpm.toFixed(1)}`.padStart(8);
      const sw = `${r.streamWpm.toFixed(1)}`.padStart(10);
      const ac = `${r.accuracyPct.toFixed(1)}%`.padStart(6);
      console.log(`${pl} ${tm} ${md} ${st} ${ttft}  ${fin}  ${nw}  ${sw}  ${ac}  ${r.status}`);
    }

    const teams = ["AGY", "CLAUDE"].map((team) => {
      const rows = flat.filter((r) => r.team === team);
      const fins = rows.filter((r) => r.finished);
      const points = rows.reduce(
        (acc, r) => acc + (r.serverPlace ? Math.max(0, totalRacers + 1 - r.serverPlace) : 0),
        0,
      );
      const avgNetWpm =
        fins.length > 0 ? fins.reduce((s, r) => s + r.netWpm, 0) / fins.length : 0;
      const avgTtft =
        fins.length > 0 ? fins.reduce((s, r) => s + (r.ttftMs || 0), 0) / fins.length : 0;
      const avgAcc =
        rows.length > 0 ? rows.reduce((s, r) => s + r.accuracyPct, 0) / rows.length : 0;
      return {
        team,
        finishes: `${fins.length}/${rows.length}`,
        points,
        avgNetWpm: Number(avgNetWpm.toFixed(1)),
        avgTtftMs: Math.round(avgTtft),
        avgAccuracyPct: Number(avgAcc.toFixed(1)),
      };
    });

    console.log("\n================ TEAM STANDINGS ================");
    for (const t of teams) {
      console.log(
        `  Team ${t.team.padEnd(6)} | Points: ${String(t.points).padStart(3)} | Finished: ${t.finishes} | Avg Net WPM: ${t.avgNetWpm.toFixed(1)} | Avg TTFT: ${t.avgTtftMs} ms | Avg Acc: ${t.avgAccuracyPct.toFixed(1)}%`,
      );
    }
    const memEnd = getServerRssMiB(serverProc.pid);
    console.log(
      `\nServer RSS=${memEnd.rss.toFixed(2)} MiB, Peak HWM=${memEnd.hwm.toFixed(2)} MiB (real TLS 1.3 WSS)`,
    );

    fs.writeFileSync(
      opts.outJson,
      JSON.stringify({ timestamp: new Date().toISOString(), opts, teams, rounds: allRoundReports, serverMem: memEnd }, null, 2),
    );
    console.log(`Saved JSON report to ${opts.outJson}`);
  } finally {
    for (const r of racers) r.ws.close();
    host?.close();
    serverProc.kill("SIGTERM");
  }
}

main().catch((err) => {
  console.error(err);
  process.exit(1);
});
