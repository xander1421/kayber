import { billing } from "./billing.js";
import { DurableObject } from "cloudflare:workers";
import {
  generateRegistrationOptions,
  generateAuthenticationOptions,
  verifyRegistrationResponse,
  verifyAuthenticationResponse,
} from "@simplewebauthn/server";
import { providers, authorize, identify } from "./oauth.js";

const hex = (bytes) =>
  Array.from(new Uint8Array(bytes), (b) =>
    b.toString(16).padStart(2, "0"),
  ).join("");
const random = () => hex(crypto.getRandomValues(new Uint8Array(32)));
const hash = async (value) =>
  hex(await crypto.subtle.digest("SHA-256", new TextEncoder().encode(value)));
const ttl = 30 * 86400;
const base = "/kayber/api/";
const json = (data, status = 200) =>
  Response.json(data, { status, headers: { "Cache-Control": "no-store" } });
const redirect = (path) =>
  new Response(null, {
    status: 303,
    headers: {
      Location: path,
      "Cache-Control": "no-store",
      "Referrer-Policy": "no-referrer",
    },
  });
function loginError(reason) {
  // Fixed categories only. Never log callback parameters, headers or provider bodies.
  console.warn("Kayber sign-in", reason);
  const res = redirect("/kayber/#login-error");
  res.headers.set("X-Kayber-Login", reason);
  return res;
}
function cookie(res, name, value, seconds) {
  res.headers.append(
    "Set-Cookie",
    "__Host-kayber-" +
      name +
      "=" +
      value +
      "; Path=/; Secure; HttpOnly; SameSite=Lax; Max-Age=" +
      seconds,
  );
  return res;
}

const ARCADE_GAMES = new Set(["tetris", "racing", "snake", "bowling"]);
const ARCADE_SCORE_CAP = {
  tetris: 9_999_999,
  racing: 9_999_999,
  snake: 9_999_999,
  bowling: 300,
};
const cleanHandle = (v) =>
  typeof v === "string"
    ? v
        .replace(/[\u0000-\u001f\u007f<>]/g, "")
        .trim()
        .slice(0, 32)
    : "";

export class Directory extends DurableObject {
  constructor(ctx, env) {
    super(ctx, env);
    this.sql = ctx.storage.sql;
    this.sql.exec(`
      CREATE TABLE IF NOT EXISTS users (identity TEXT PRIMARY KEY, uid TEXT UNIQUE, provider TEXT, credential TEXT);
      CREATE TABLE IF NOT EXISTS sessions (token TEXT PRIMARY KEY, uid TEXT, expires INTEGER);
      CREATE INDEX IF NOT EXISTS owners ON sessions(uid);
      CREATE INDEX IF NOT EXISTS expiry ON sessions(expires);
      CREATE TABLE IF NOT EXISTS flows (token TEXT PRIMARY KEY, challenge TEXT, expires INTEGER);
      CREATE INDEX IF NOT EXISTS stale ON flows(expires);
      CREATE TABLE IF NOT EXISTS arcade_handles (uid TEXT PRIMARY KEY, handle TEXT NOT NULL, updated INTEGER NOT NULL);
      CREATE TABLE IF NOT EXISTS arcade_scores (
        game TEXT NOT NULL,
        uid TEXT NOT NULL,
        handle TEXT NOT NULL,
        score INTEGER NOT NULL,
        metric INTEGER NOT NULL DEFAULT 0,
        level INTEGER NOT NULL DEFAULT 1,
        updated INTEGER NOT NULL,
        PRIMARY KEY (game, uid)
      );
      CREATE INDEX IF NOT EXISTS arcade_rank ON arcade_scores(game, score DESC, metric DESC, updated ASC);
    `);
  }
  begin(token, flow) {
    this.sql.exec("DELETE FROM flows WHERE expires < ?", Date.now());
    this.sql.exec(
      "INSERT INTO flows VALUES(?,?,?)",
      token,
      JSON.stringify(flow),
      Date.now() + 600000,
    );
  }
  consume(token) {
    const row = this.sql
      .exec(
        "DELETE FROM flows WHERE token=? RETURNING challenge,expires",
        token,
      )
      .toArray()[0];
    return row && row.expires > Date.now() ? JSON.parse(row.challenge) : null;
  }
  credential(id) {
    const row = this.sql
      .exec("SELECT credential FROM users WHERE identity=?", id)
      .toArray()[0];
    return row ? JSON.parse(row.credential) : null;
  }
  login(identity, provider, credential, session, previousCounter) {
    return this.ctx.storage.transactionSync(() => {
      const row = this.sql
        .exec("SELECT uid,credential FROM users WHERE identity=?", identity)
        .toArray()[0];
      const uid = row?.uid || crypto.randomUUID();
      if (provider === "passkey" && row) {
        if (
          previousCounter === null ||
          JSON.parse(row.credential).counter !== previousCounter
        )
          throw Error("Stale credential");
        this.sql.exec(
          "UPDATE users SET credential=? WHERE identity=?",
          JSON.stringify(credential),
          identity,
        );
      }
      if (!row) {
        if (provider === "passkey" && previousCounter !== null)
          throw Error("Unknown credential");
        this.sql.exec(
          "INSERT INTO users VALUES(?,?,?,?)",
          identity,
          uid,
          provider,
          JSON.stringify(credential),
        );
      }
      this.sql.exec("DELETE FROM sessions WHERE expires < ?", Date.now());
      this.sql.exec(
        "INSERT INTO sessions VALUES(?,?,?)",
        session,
        uid,
        Date.now() + ttl * 1000,
      );
      return { uid, provider };
    });
  }
  session(token) {
    return (
      this.sql
        .exec(
          "SELECT users.uid,provider FROM sessions JOIN users USING(uid) WHERE token=? AND expires>?",
          token,
          Date.now(),
        )
        .toArray()[0] || null
    );
  }
  logout(token) {
    this.sql.exec("DELETE FROM sessions WHERE token=?", token);
  }
  remove(uid) {
    this.ctx.storage.transactionSync(() => {
      this.sql.exec("DELETE FROM sessions WHERE uid=?", uid);
      this.sql.exec("DELETE FROM users WHERE uid=?", uid);
      this.sql.exec("DELETE FROM arcade_handles WHERE uid=?", uid);
      this.sql.exec("DELETE FROM arcade_scores WHERE uid=?", uid);
    });
  }
  arcadeProfile(uid) {
    const h = this.sql
      .exec("SELECT handle FROM arcade_handles WHERE uid=?", uid)
      .toArray()[0];
    const rows = this.sql
      .exec(
        "SELECT game, score, metric, level, updated FROM arcade_scores WHERE uid=?",
        uid,
      )
      .toArray();
    const bests = {};
    for (const r of rows) {
      bests[r.game] = {
        score: r.score,
        metric: r.metric,
        level: r.level,
        ts: r.updated,
      };
    }
    return { handle: h?.handle || "", bests };
  }
  setArcadeHandle(uid, rawHandle) {
    const handle = cleanHandle(rawHandle);
    if (!handle) throw Error("Invalid handle");
    const now = Date.now();
    this.ctx.storage.transactionSync(() => {
      this.sql.exec(
        "INSERT INTO arcade_handles(uid, handle, updated) VALUES(?,?,?) ON CONFLICT(uid) DO UPDATE SET handle=excluded.handle, updated=excluded.updated",
        uid,
        handle,
        now,
      );
      this.sql.exec(
        "UPDATE arcade_scores SET handle=? WHERE uid=?",
        handle,
        uid,
      );
    });
    return { ok: true, handle };
  }
  arcadeTopForGame(game) {
    return this.sql
      .exec(
        "SELECT handle AS name, score, metric, level, updated AS ts FROM arcade_scores WHERE game=? ORDER BY score DESC, metric DESC, updated ASC LIMIT 100",
        game,
      )
      .toArray()
      .map((r) => ({ ...r, verified: true }));
  }
  arcadeLeaderboard(gameParam) {
    if (gameParam === "all") {
      const games = {};
      for (const g of ARCADE_GAMES) games[g] = this.arcadeTopForGame(g);
      return { game: "all", cap: 100, updatedAt: Date.now(), games };
    }
    return {
      game: gameParam,
      cap: 100,
      updatedAt: Date.now(),
      humans: this.arcadeTopForGame(gameParam),
    };
  }
  submitArcadeScore(uid, game, rawHandle, score, metric, level) {
    const now = Date.now();
    return this.ctx.storage.transactionSync(() => {
      const existingHandle = this.sql
        .exec("SELECT handle FROM arcade_handles WHERE uid=?", uid)
        .toArray()[0]?.handle;
      const handle =
        cleanHandle(rawHandle) ||
        existingHandle ||
        "Player-" + uid.slice(0, 6);
      this.sql.exec(
        "INSERT INTO arcade_handles(uid, handle, updated) VALUES(?,?,?) ON CONFLICT(uid) DO UPDATE SET handle=excluded.handle, updated=excluded.updated",
        uid,
        handle,
        now,
      );
      this.sql.exec(
        "UPDATE arcade_scores SET handle=? WHERE uid=?",
        handle,
        uid,
      );
      const prev = this.sql
        .exec(
          "SELECT score, metric FROM arcade_scores WHERE game=? AND uid=?",
          game,
          uid,
        )
        .toArray()[0];
      let improved = true;
      if (
        prev &&
        (score < prev.score || (score === prev.score && metric <= prev.metric))
      ) {
        improved = false;
      } else {
        this.sql.exec(
          "INSERT INTO arcade_scores(game, uid, handle, score, metric, level, updated) VALUES(?,?,?,?,?,?,?) ON CONFLICT(game, uid) DO UPDATE SET handle=excluded.handle, score=excluded.score, metric=excluded.metric, level=excluded.level, updated=excluded.updated",
          game,
          uid,
          handle,
          score,
          metric,
          level,
          now,
        );
      }
      const bestRow = this.sql
        .exec(
          "SELECT score, metric, level, updated FROM arcade_scores WHERE game=? AND uid=?",
          game,
          uid,
        )
        .toArray()[0];
      const ahead = this.sql
        .exec(
          "SELECT count(*) AS n FROM arcade_scores WHERE game=? AND (score > ? OR (score = ? AND metric > ?) OR (score = ? AND metric = ? AND updated < ?))",
          game,
          bestRow.score,
          bestRow.score,
          bestRow.metric,
          bestRow.score,
          bestRow.metric,
          bestRow.updated,
        )
        .one().n;
      const total = this.sql
        .exec("SELECT count(*) AS n FROM arcade_scores WHERE game=?", game)
        .one().n;
      return {
        ok: true,
        game,
        handle,
        improved,
        rank: ahead + 1,
        total,
        best: bestRow.score,
        top: this.arcadeTopForGame(game),
      };
    });
  }
  counts() {
    return this.sql
      .exec("SELECT provider,count(*) AS accounts FROM users GROUP BY provider")
      .toArray();
  }
}

// Append once by lesson timestamp. The sequence number lets each client fetch a delta.
export class History extends DurableObject {
  constructor(ctx, env) {
    super(ctx, env);
    this.sql = ctx.storage.sql;
    this.sql.exec(
      "CREATE TABLE IF NOT EXISTS lessons(seq INTEGER PRIMARY KEY, stamp INTEGER UNIQUE, result TEXT)",
    );
  }
  exchange(cursor, rows) {
    return this.ctx.storage.transactionSync(() => {
      const max = this.sql
        .exec("SELECT coalesce(max(seq),0) AS n FROM lessons")
        .one().n;
      if (cursor > max) cursor = 0;
      for (const row of rows) {
        this.sql.exec(
          "INSERT OR IGNORE INTO lessons(stamp,result) VALUES(?,?)",
          row.timestamp_ms,
          JSON.stringify(row),
        );
      }
      if (
        this.sql.exec("SELECT coalesce(max(seq),0) AS n FROM lessons").one().n >
        10000
      )
        throw Error("History full");
      const page = this.sql
        .exec(
          "SELECT seq,result FROM lessons WHERE seq>? ORDER BY seq LIMIT 26",
          cursor,
        )
        .toArray();
      const more = page.length > 25;
      if (more) page.pop();
      return {
        cursor: page.at(-1)?.seq ?? cursor,
        results: page.map((r) => JSON.parse(r.result)),
        more,
      };
    });
  }
  async purchase() {
    return (await this.ctx.storage.get("purchase")) ?? {};
  }
  async replacePurchase(revision, value) {
    return this.ctx.storage.transaction(async (tx) => {
      if ((await tx.get("purchase"))?.revision !== revision) return false;
      await tx.put("purchase", { ...value, revision: crypto.randomUUID() });
      return true;
    });
  }
  async remove() {
    await this.ctx.storage.deleteAll();
  }
}

async function handle(req, env) {
  const url = new URL(req.url);
  const origin = env.ORIGIN;
  const action = url.pathname.slice(base.length);
  if (url.origin !== origin || !url.pathname.startsWith(base))
    return json({}, 404);
  if (
    !(
      await env.LIMIT.limit({
        key: req.headers.get("CF-Connecting-IP") || "local",
      })
    ).success
  )
    return json({}, 429);
  const directory = env.DIRECTORY.getByName("kayber");
  const readCookie = (name) =>
    (req.headers.get("Cookie") || "")
      .split(/;\s*/)
      .find((x) => x.startsWith("__Host-kayber-" + name + "="))
      ?.split("=")[1];
  if (
    action === "counts" &&
    env.COUNT_TOKEN &&
    req.headers.get("Authorization") === "Bearer " + env.COUNT_TOKEN
  )
    return json(await directory.counts());
  if (action === "arcade/leaderboard" && req.method === "GET") {
    const g = (url.searchParams.get("game") || "all").toLowerCase();
    if (g !== "all" && !ARCADE_GAMES.has(g)) return json({ error: "Unknown game" }, 400);
    return Response.json(await directory.arcadeLeaderboard(g), {
      status: 200,
      headers: { "Cache-Control": "public, max-age=5" },
    });
  }
  const callback = action.startsWith("callback/");
  if (
    !callback &&
    (req.method !== "POST" ||
      req.headers.get("Origin") !== origin ||
      req.headers.get("Content-Type") !== "application/json")
  )
    return json({}, 403);
  if (Number(req.headers.get("Content-Length") || 0) > 600000)
    return json({}, 413);
  const body = callback ? {} : await req.json();
  const token = readCookie("session");
  const session = token ? await hash(token) : null;
  const account = session ? await directory.session(session) : null;
  const enabled = providers(env);
  if (action === "session") return json({ account, providers: enabled });
  if (action === "arcade/profile") {
    if (!account) return json({ account: null, bests: {} });
    const prof = await directory.arcadeProfile(account.uid);
    return json({
      account: { ...account, handle: prof.handle },
      bests: prof.bests,
    });
  }
  if (action === "arcade/handle") {
    if (!account) return json({ error: "Sign in required" }, 401);
    const handle = cleanHandle(body?.handle);
    if (!handle) return json({ error: "Handle required" }, 400);
    return json(await directory.setArcadeHandle(account.uid, handle));
  }
  if (action === "arcade/score") {
    if (!account) return json({ error: "Sign in required" }, 401);
    const game = typeof body?.game === "string" ? body.game.toLowerCase() : "";
    if (!ARCADE_GAMES.has(game)) return json({ error: "Invalid game" }, 400);
    const score = Math.floor(Number(body?.score));
    const maxScore = ARCADE_SCORE_CAP[game];
    if (!Number.isFinite(score) || score <= 0 || score > maxScore)
      return json({ error: `Score must be 1..${maxScore}` }, 400);
    const metric = Math.max(0, Math.min(999_999, Math.floor(Number(body?.metric) || 0)));
    const level = Math.max(0, Math.min(999, Math.floor(Number(body?.level) || 1)));
    return json(
      await directory.submitArcadeScore(
        account.uid,
        game,
        body?.name || body?.handle || "",
        score,
        metric,
        level,
      ),
    );
  }
  if (action === "logout") {
    if (session) await directory.logout(session);
    return cookie(json({}), "session", "", 0);
  }
  if (action === "billing") {
    if (!account || body.uid !== account.uid) return json({}, 401);
    try {
      const result = await billing(
        env,
        env.HISTORY.getByName(account.uid),
        body,
      );
      return json(result, result.error || 200);
    } catch {
      return json({}, 502);
    }
  }
  if (action === "sync" || action === "delete") {
    if (!account || body.uid !== account.uid) return json({}, 401);
    const store = env.HISTORY.getByName(account.uid);
    if (action === "delete") {
      await directory.remove(account.uid);
      await store.remove();
      return cookie(json({}), "session", "", 0);
    }
    const { cursor, rows } = body;
    if (
      !Number.isSafeInteger(cursor) ||
      cursor < 0 ||
      !Array.isArray(rows) ||
      rows.length > 25 ||
      rows.some(
        (r) =>
          !Number.isSafeInteger(r?.timestamp_ms) ||
          !Array.isArray(r.histogram?.samples) ||
          !Number.isFinite(r.speed_cpm) ||
          JSON.stringify(r).length > 60000,
      )
    )
      return json({}, 400);
    return json(await store.exchange(cursor, rows));
  }
  const rpID = url.hostname;
  if (action === "begin") {
    const flow = random();
    const kind = body.kind;
    let options, verifier;
    if (kind === "register") {
      options = await generateRegistrationOptions({
        rpID,
        rpName: "Kayber",
        userName: "Kayber " + random().slice(0, 8),
        authenticatorSelection: {
          residentKey: "required",
          userVerification: "required",
        },
        attestationType: "none",
      });
    } else if (kind === "login") {
      options = await generateAuthenticationOptions({
        rpID,
        userVerification: "required",
      });
    } else if (enabled.includes(kind)) {
      verifier = random();
      options = await authorize(kind, env, random(), verifier);
    } else return json({}, 400);
    await directory.begin(await hash(flow), {
      kind,
      challenge: options.challenge,
      verifier,
    });
    return cookie(json(options), "flow", flow, 600);
  }
  if (action !== "finish" && !callback) return json({}, 404);
  const flow = readCookie("flow");
  const saved = flow && (await directory.consume(await hash(flow)));
  if (!saved)
    return callback ? loginError(flow ? "expired" : "cookie") : json({}, 401);
  const { kind, challenge, verifier } = saved;
  let provider = "passkey",
    identity,
    credential = null,
    counter = null;
  if (callback) {
    if (
      action !== "callback/" + kind ||
      !enabled.includes(kind) ||
      challenge !== url.searchParams.get("state") ||
      !url.searchParams.get("code")
    )
      return loginError(url.searchParams.has("error") ? "declined" : "state");
    provider = kind;
    identity = await hash(
      kind +
        ":" +
        (await identify(kind, env, url.searchParams.get("code"), verifier)),
    );
  } else {
    const response = body.response;
    const common = {
      response,
      expectedChallenge: challenge,
      expectedOrigin: origin,
      expectedRPID: rpID,
      requireUserVerification: true,
    };
    if (kind === "register") {
      const result = await verifyRegistrationResponse(common);
      if (!result.verified) return json({}, 401);
      const c = result.registrationInfo.credential;
      credential = {
        id: c.id,
        publicKey: [...c.publicKey],
        counter: c.counter,
      };
      identity = await hash("passkey:" + c.id);
    } else if (kind === "login") {
      identity = await hash("passkey:" + response.id);
      credential = await directory.credential(identity);
      if (!credential) return json({}, 401);
      const result = await verifyAuthenticationResponse({
        ...common,
        credential: {
          ...credential,
          publicKey: Uint8Array.from(credential.publicKey),
        },
      });
      if (!result.verified) return json({}, 401);
      counter = credential.counter;
      credential.counter = result.authenticationInfo.newCounter;
    } else return json({}, 401);
  }
  const secret = random();
  const signedIn = await directory.login(
    identity,
    provider,
    credential,
    await hash(secret),
    counter,
  );
  if (session) await directory.logout(session);
  const result = callback ? redirect("/kayber/#account") : json(signedIn);
  cookie(result, "flow", "", 0);
  return cookie(result, "session", secret, ttl);
}
export default {
  async fetch(req, env) {
    try {
      return await handle(req, env);
    } catch (error) {
      if (!new URL(req.url).pathname.startsWith(base + "callback/"))
        return json({}, 400);
      return loginError(
        /^(token|profile)-(\d{3}|missing|code|id)$/.test(error.message)
          ? error.message
          : "service",
      );
    }
  },
};
