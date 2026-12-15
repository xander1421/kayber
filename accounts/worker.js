import { billing } from "./billing.js";
import { DurableObject } from "cloudflare:workers";
import {
  generateRegistrationOptions,
  generateAuthenticationOptions,
  verifyRegistrationResponse,
  verifyAuthenticationResponse,
} from "@simplewebauthn/server";
import { providers, authorize, identify } from "./oauth.js";
import {
  VAULT_DOMAIN_PREFIX,
  VAULT_GAMES,
  MEGA_SKINS,
  SKIN_BY_SLUG,
  CHEST_TIERS,
  ACHIEVEMENTS,
  ACHIEVEMENT_BY_ID,
  GLASS_UNLOCK_THRESHOLD,
  computePointsForRun,
  evaluateRunAchievements,
  rollSkinForChest,
  b64urlEncode,
  b64urlDecode,
  hexBytes,
  buildCanonicalNftPayload,
  derivePqKeypairFromSeed,
  signCanonicalPayloadHybrid,
  validateWalletAddress,
  renderNftCardSvg,
} from "./vault.js";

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
      CREATE TABLE IF NOT EXISTS vault_wallets (
        uid TEXT PRIMARY KEY,
        points INTEGER NOT NULL DEFAULT 0,
        lifetime_points INTEGER NOT NULL DEFAULT 0,
        equipped_skin TEXT NOT NULL DEFAULT 'default',
        chests_opened INTEGER NOT NULL DEFAULT 0,
        guest_merged INTEGER NOT NULL DEFAULT 0,
        updated INTEGER NOT NULL
      );
      CREATE TABLE IF NOT EXISTS vault_awards (
        award_id TEXT PRIMARY KEY,
        uid TEXT NOT NULL,
        game TEXT NOT NULL,
        points INTEGER NOT NULL,
        score INTEGER NOT NULL,
        metric INTEGER NOT NULL,
        created INTEGER NOT NULL
      );
      CREATE INDEX IF NOT EXISTS vault_awards_uid_time ON vault_awards(uid, created);
      CREATE TABLE IF NOT EXISTS vault_editions (
        skin_slug TEXT PRIMARY KEY,
        minted INTEGER NOT NULL DEFAULT 0
      );
      CREATE TABLE IF NOT EXISTS vault_seq (
        k TEXT PRIMARY KEY,
        n INTEGER NOT NULL DEFAULT 0
      );
      CREATE TABLE IF NOT EXISTS vault_nfts (
        token_id TEXT PRIMARY KEY,
        skin_slug TEXT NOT NULL,
        edition INTEGER NOT NULL,
        max_supply INTEGER NOT NULL,
        rarity TEXT NOT NULL,
        chest_tier TEXT NOT NULL,
        owner_uid TEXT NOT NULL,
        owner_handle TEXT NOT NULL,
        minted_at INTEGER NOT NULL,
        metadata_json TEXT NOT NULL,
        payload_sha256 TEXT NOT NULL,
        signature_b64 TEXT NOT NULL,
        pq_sig_b64 TEXT NOT NULL DEFAULT '',
        claimed_wallet TEXT NOT NULL DEFAULT ''
      );
      CREATE INDEX IF NOT EXISTS vault_nfts_owner ON vault_nfts(owner_uid, minted_at DESC);
      CREATE TABLE IF NOT EXISTS vault_achievements (
        uid TEXT NOT NULL,
        ach_id TEXT NOT NULL,
        unlocked_at INTEGER NOT NULL,
        PRIMARY KEY (uid, ach_id)
      );
    `);
    try {
      this.sql.exec("ALTER TABLE vault_nfts ADD COLUMN pq_sig_b64 TEXT NOT NULL DEFAULT ''");
    } catch {
      // Column already exists
    }
    this._vaultKeysPromise = null;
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
  issueSession(uid, session) {
    this.ctx.storage.transactionSync(() => {
      this.sql.exec("DELETE FROM sessions WHERE expires < ?", Date.now());
      this.sql.exec(
        "INSERT INTO sessions VALUES(?,?,?)",
        session,
        uid,
        Date.now() + ttl * 1000,
      );
    });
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
      this.sql.exec("DELETE FROM vault_wallets WHERE uid=?", uid);
      this.sql.exec("DELETE FROM vault_awards WHERE uid=?", uid);
      this.sql.exec("DELETE FROM vault_nfts WHERE owner_uid=?", uid);
      this.sql.exec("DELETE FROM vault_achievements WHERE uid=?", uid);
    });
  }
  async ensureVaultKeys() {
    if (!this._vaultKeysPromise) {
      this._vaultKeysPromise = (async () => {
        let stored = await this.ctx.storage.get("vault_pq_hybrid_keys_v1");
        if (!stored) {
          const kp = await crypto.subtle.generateKey("Ed25519", true, ["sign", "verify"]);
          const privJwk = await crypto.subtle.exportKey("jwk", kp.privateKey);
          const pubJwk = await crypto.subtle.exportKey("jwk", kp.publicKey);
          const pubRaw = new Uint8Array(await crypto.subtle.exportKey("raw", kp.publicKey));

          const pqSeed = crypto.getRandomValues(new Uint8Array(32));
          const pqKp = derivePqKeypairFromSeed(pqSeed);
          const pqPubSha = hexBytes(await crypto.subtle.digest("SHA-256", pqKp.publicKey));

          stored = {
            privJwk,
            pubJwk,
            pubRawB64: b64urlEncode(pubRaw),
            pubHex: hexBytes(pubRaw),
            pqSeedB64: b64urlEncode(pqSeed),
            pqPubB64: b64urlEncode(pqKp.publicKey),
            pqPubSha256: pqPubSha,
            createdAt: Date.now(),
          };
          await this.ctx.storage.put("vault_pq_hybrid_keys_v1", stored);
        }
        const edPrivateKey = await crypto.subtle.importKey(
          "jwk",
          stored.privJwk,
          { name: "Ed25519" },
          false,
          ["sign"],
        );
        const edPublicKey = await crypto.subtle.importKey(
          "jwk",
          stored.pubJwk,
          { name: "Ed25519" },
          true,
          ["verify"],
        );
        const pqKp = derivePqKeypairFromSeed(b64urlDecode(stored.pqSeedB64));
        return {
          edPrivateKey,
          edPublicKey,
          pqSecretKey: pqKp.secretKey,
          pqPublicKey: pqKp.publicKey,
          pubJwk: stored.pubJwk,
          pubRawB64: stored.pubRawB64,
          pubHex: stored.pubHex,
          pqPubB64: stored.pqPubB64,
          pqPubSha256: stored.pqPubSha256,
          createdAt: stored.createdAt,
        };
      })().catch((err) => {
        this._vaultKeysPromise = null;
        throw err;
      });
    }
    return this._vaultKeysPromise;
  }
  async vaultPublicKey(origin) {
    const keys = await this.ensureVaultKeys();
    return {
      scheme: "PQ-Hybrid-ML-DSA-65+Ed25519-v1",
      issuer: origin,
      domain_prefix: VAULT_DOMAIN_PREFIX,
      ml_dsa65: {
        standard: "NIST FIPS 204 (ML-DSA-65 / Dilithium3)",
        security_level: "NIST Level 3 (192-bit Post-Quantum)",
        pubkey_bytes: keys.pqPublicKey.length,
        sig_bytes: 3309,
        raw_b64url: keys.pqPubB64,
        sha256_fingerprint: keys.pqPubSha256,
      },
      ed25519: {
        standard: "RFC 8032 (Ed25519)",
        pubkey_bytes: 32,
        sig_bytes: 64,
        jwk: keys.pubJwk,
        raw_b64url: keys.pubRawB64,
        raw_hex: keys.pubHex,
      },
      created_at: new Date(keys.createdAt).toISOString(),
    };
  }
  vaultCatalog() {
    const rows = this.sql.exec("SELECT skin_slug, minted FROM vault_editions").toArray();
    const mintedMap = {};
    for (const r of rows) mintedMap[r.skin_slug] = r.minted;
    const genesisHolder =
      this.sql
        .exec(
          "SELECT owner_handle, token_id, minted_at FROM vault_nfts WHERE skin_slug='genesis-patron' ORDER BY edition ASC LIMIT 1",
        )
        .toArray()[0] || null;
    return {
      skins: MEGA_SKINS.map((s) => ({
        ...s,
        minted: mintedMap[s.slug] || 0,
      })),
      chests: Object.values(CHEST_TIERS),
      achievementsCatalog: ACHIEVEMENTS,
      glassThreshold: GLASS_UNLOCK_THRESHOLD,
      genesisPatronHolder: genesisHolder
        ? {
            handle: genesisHolder.owner_handle,
            token_id: genesisHolder.token_id,
            minted_at: genesisHolder.minted_at,
          }
        : null,
    };
  }
  async _mintExclusiveNft(uid, skinSlug, sourceLabel, origin) {
    const skin = SKIN_BY_SLUG.get(skinSlug);
    if (!skin) return { ok: false, error: "Unknown skin" };
    const keys = await this.ensureVaultKeys();
    const now = Date.now();

    const reserved = this.ctx.storage.transactionSync(() => {
      this._ensureWalletRow(uid, now);
      const already =
        this.sql
          .exec(
            "SELECT token_id FROM vault_nfts WHERE owner_uid=? AND skin_slug=? LIMIT 1",
            uid,
            skinSlug,
          )
          .toArray()[0] || null;
      if (already) return { ok: true, alreadyOwned: true, tokenId: already.token_id };

      const curMinted =
        this.sql
          .exec("SELECT minted FROM vault_editions WHERE skin_slug=?", skinSlug)
          .toArray()[0]?.minted || 0;
      if (skin.maxSupply > 0 && curMinted >= skin.maxSupply) {
        return { ok: false, soldOut: true };
      }

      const nextEdition = curMinted + 1;
      this.sql.exec(
        "INSERT INTO vault_editions(skin_slug, minted) VALUES(?,1) ON CONFLICT(skin_slug) DO UPDATE SET minted=minted+1",
        skinSlug,
      );
      this.sql.exec(
        "INSERT INTO vault_seq(k, n) VALUES('nft',1) ON CONFLICT(k) DO UPDATE SET n=n+1",
      );
      const seq = this.sql.exec("SELECT n FROM vault_seq WHERE k='nft'").one().n;
      const suffix = hex(crypto.getRandomValues(new Uint8Array(2)));
      const tokenId = `KBR-${String(seq).padStart(6, "0")}-${suffix}`;

      const handle =
        this.sql
          .exec("SELECT handle FROM arcade_handles WHERE uid=?", uid)
          .toArray()[0]?.handle || "Player-" + uid.slice(0, 6);

      const payload = buildCanonicalNftPayload({
        tokenId,
        skin,
        edition: nextEdition,
        chestTier: sourceLabel,
        ownerHandle: handle,
        mintedAt: now,
        origin,
      });
      const canonicalJson = JSON.stringify(payload);

      this.sql.exec(
        "INSERT INTO vault_nfts(token_id, skin_slug, edition, max_supply, rarity, chest_tier, owner_uid, owner_handle, minted_at, metadata_json, payload_sha256, signature_b64, pq_sig_b64, claimed_wallet) VALUES(?,?,?,?,?,?,?,?,?,?,?,?,?,?)",
        tokenId,
        skin.slug,
        nextEdition,
        skin.maxSupply,
        skin.rarity,
        sourceLabel,
        uid,
        handle,
        now,
        canonicalJson,
        "",
        "",
        "",
        "",
      );
      return { ok: true, reserved: true, tokenId, skin, edition: nextEdition, handle, canonicalJson, payload };
    });

    if (!reserved.ok || reserved.alreadyOwned) return reserved;

    const { payloadSha256, signatureB64, pqSigB64 } = await signCanonicalPayloadHybrid(
      keys.edPrivateKey,
      keys.pqSecretKey,
      reserved.canonicalJson,
    );
    this.sql.exec(
      "UPDATE vault_nfts SET payload_sha256=?, signature_b64=?, pq_sig_b64=? WHERE token_id=?",
      payloadSha256,
      signatureB64,
      pqSigB64,
      reserved.tokenId,
    );

    return {
      ok: true,
      minted: true,
      nft: {
        token_id: reserved.tokenId,
        skin_slug: reserved.skin.slug,
        skin_id: reserved.skin.id,
        edition: reserved.edition,
        max_supply: reserved.skin.maxSupply,
        rarity: reserved.skin.rarity,
        chest_tier: sourceLabel,
        owner_handle: reserved.handle,
        minted_at: now,
        payload_sha256: payloadSha256,
        signature_b64: signatureB64,
        pq_sig_b64: pqSigB64,
        claimed_wallet: "",
        canonical_json: reserved.canonicalJson,
        metadata: reserved.payload,
      },
    };
  }
  async _grantAchievements(uid, candidateIds, origin) {
    const now = Date.now();
    const res = this.ctx.storage.transactionSync(() => {
      this._ensureWalletRow(uid, now);
      const unlockedNow = [];
      let bonusPts = 0;
      for (const id of candidateIds) {
        const spec = ACHIEVEMENT_BY_ID.get(id);
        if (!spec) continue;
        const exists = this.sql
          .exec("SELECT 1 FROM vault_achievements WHERE uid=? AND ach_id=?", uid, id)
          .toArray()[0];
        if (!exists) {
          this.sql.exec(
            "INSERT INTO vault_achievements(uid, ach_id, unlocked_at) VALUES(?,?,?)",
            uid,
            id,
            now,
          );
          unlockedNow.push({ ...spec, unlocked_at: now });
          bonusPts += spec.rewardPoints;
        }
      }
      if (bonusPts > 0) {
        this.sql.exec(
          "UPDATE vault_wallets SET points=points+?, lifetime_points=lifetime_points+?, updated=? WHERE uid=?",
          bonusPts,
          bonusPts,
          now,
          uid,
        );
      }
      const totalUnlocked = this.sql
        .exec("SELECT count(*) AS n FROM vault_achievements WHERE uid=?", uid)
        .one().n;
      const wallet = this.sql
        .exec("SELECT points, lifetime_points FROM vault_wallets WHERE uid=?", uid)
        .toArray()[0];
      return { unlockedNow, bonusPts, totalUnlocked, wallet };
    });

    let glassNft = null;
    if (res.totalUnlocked >= GLASS_UNLOCK_THRESHOLD) {
      const minted = await this._mintExclusiveNft(
        uid,
        "crystal-glass",
        "First 3 Achievements Reward",
        origin,
      );
      if (minted.minted) glassNft = minted.nft;
    }
    return {
      unlockedNow: res.unlockedNow,
      achievementBonus: res.bonusPts,
      totalUnlocked: res.totalUnlocked,
      glassNft,
      points: res.wallet.points,
      lifetimePoints: res.wallet.lifetime_points,
    };
  }
  async vaultGrantPlanPerk(uid, plan, origin) {
    const minted = [];
    if (plan === "monthly" || plan === "annual") {
      const r = await this._mintExclusiveNft(
        uid,
        "genesis-patron",
        "First Pro Subscriber Ever (1/1)",
        origin,
      );
      if (r.minted) minted.push(r.nft);
    } else if (plan === "founder") {
      const r = await this._mintExclusiveNft(
        uid,
        "eternal-founder",
        "Lifetime Supporter License",
        origin,
      );
      if (r.minted) minted.push(r.nft);
    }
    return { ok: true, plan: plan || null, minted };
  }
  _ensureWalletRow(uid, now) {
    this.sql.exec(
      "INSERT OR IGNORE INTO vault_wallets(uid, points, lifetime_points, equipped_skin, chests_opened, guest_merged, updated) VALUES(?,0,0,'default',0,0,?)",
      uid,
      now,
    );
    return this.sql
      .exec(
        "SELECT points, lifetime_points, equipped_skin, chests_opened, guest_merged FROM vault_wallets WHERE uid=?",
        uid,
      )
      .toArray()[0];
  }
  vaultState(uid) {
    const now = Date.now();
    const wallet = this._ensureWalletRow(uid, now);
    const handleRow = this.sql
      .exec("SELECT handle FROM arcade_handles WHERE uid=?", uid)
      .toArray()[0];
    const nfts = this.sql
      .exec(
        "SELECT token_id, skin_slug, edition, max_supply, rarity, chest_tier, owner_handle, minted_at, metadata_json, payload_sha256, signature_b64, pq_sig_b64, claimed_wallet FROM vault_nfts WHERE owner_uid=? ORDER BY minted_at DESC",
        uid,
      )
      .toArray()
      .map((r) => ({
        token_id: r.token_id,
        skin_slug: r.skin_slug,
        skin_id: SKIN_BY_SLUG.get(r.skin_slug)?.id || 0,
        edition: r.edition,
        max_supply: r.max_supply,
        rarity: r.rarity,
        chest_tier: r.chest_tier,
        owner_handle: r.owner_handle,
        minted_at: r.minted_at,
        payload_sha256: r.payload_sha256,
        signature_b64: r.signature_b64,
        pq_sig_b64: r.pq_sig_b64 || "",
        claimed_wallet: r.claimed_wallet || "",
        canonical_json: r.metadata_json,
        metadata: JSON.parse(r.metadata_json),
      }));
    const achRows = this.sql
      .exec("SELECT ach_id, unlocked_at FROM vault_achievements WHERE uid=? ORDER BY unlocked_at ASC", uid)
      .toArray();
    const unlockedAchievements = {};
    for (const a of achRows) unlockedAchievements[a.ach_id] = a.unlocked_at;
    const catalog = this.vaultCatalog();
    return {
      handle: handleRow?.handle || "",
      points: wallet.points,
      lifetimePoints: wallet.lifetime_points,
      equippedSkin: wallet.equipped_skin,
      equippedSkinId: SKIN_BY_SLUG.get(wallet.equipped_skin)?.id || 0,
      chestsOpened: wallet.chests_opened,
      guestMerged: Boolean(wallet.guest_merged),
      unlockedAchievements,
      nfts,
      ...catalog,
    };
  }
  async vaultAward(uid, game, rawRunId, score, metric, origin) {
    if (!VAULT_GAMES.has(game)) return { ok: false, error: "Invalid game" };
    const runId = cleanHandle(rawRunId).replace(/[^a-zA-Z0-9._:-]/g, "");
    if (!runId || runId.length < 4) return { ok: false, error: "Invalid runId" };
    const earned = computePointsForRun(game, score, metric);
    if (earned <= 0) return { ok: true, awarded: 0, duplicate: false };
    const now = Date.now();
    const awardId = uid + ":" + game + ":" + runId;
    const baseRes = this.ctx.storage.transactionSync(() => {
      const wallet = this._ensureWalletRow(uid, now);
      const exists = this.sql
        .exec("SELECT points FROM vault_awards WHERE award_id=?", awardId)
        .toArray()[0];
      if (exists) {
        return {
          ok: true,
          awarded: 0,
          duplicate: true,
          points: wallet.points,
          lifetimePoints: wallet.lifetime_points,
          gamesPlayedCount: 0,
          chestsOpened: wallet.chests_opened,
        };
      }
      // Rolling 60-second anti-abuse cap (max 8 runs / 1200 pts per minute per account)
      const recent = this.sql
        .exec(
          "SELECT count(*) AS cnt, coalesce(sum(points),0) AS pts FROM vault_awards WHERE uid=? AND created>?",
          uid,
          now - 60000,
        )
        .one();
      if (recent.cnt >= 8 || recent.pts >= 1200) {
        return {
          ok: true,
          awarded: 0,
          throttled: true,
          points: wallet.points,
          lifetimePoints: wallet.lifetime_points,
          gamesPlayedCount: 0,
          chestsOpened: wallet.chests_opened,
        };
      }
      const grant = Math.min(earned, 1200 - recent.pts);
      this.sql.exec(
        "INSERT INTO vault_awards(award_id, uid, game, points, score, metric, created) VALUES(?,?,?,?,?,?,?)",
        awardId,
        uid,
        game,
        grant,
        Math.max(0, Math.floor(Number(score) || 0)),
        Math.max(0, Math.floor(Number(metric) || 0)),
        now,
      );
      this.sql.exec(
        "UPDATE vault_wallets SET points=points+?, lifetime_points=lifetime_points+?, updated=? WHERE uid=?",
        grant,
        grant,
        now,
        uid,
      );
      const updated = this.sql
        .exec("SELECT points, lifetime_points, chests_opened FROM vault_wallets WHERE uid=?", uid)
        .toArray()[0];
      const gamesPlayedCount = this.sql
        .exec("SELECT count(DISTINCT game) AS n FROM vault_awards WHERE uid=?", uid)
        .one().n;
      return {
        ok: true,
        awarded: grant,
        duplicate: false,
        points: updated.points,
        lifetimePoints: updated.lifetime_points,
        gamesPlayedCount,
        chestsOpened: updated.chests_opened,
      };
    });

    if (baseRes.duplicate || baseRes.throttled) return baseRes;

    const candidates = evaluateRunAchievements({
      game,
      score,
      metric,
      gamesPlayedCount: baseRes.gamesPlayedCount,
      chestsOpened: baseRes.chestsOpened,
    });
    const ach = await this._grantAchievements(uid, candidates, origin);
    return {
      ok: true,
      awarded: baseRes.awarded,
      achievementBonus: ach.achievementBonus,
      unlockedNow: ach.unlockedNow,
      rewardNft: ach.glassNft,
      duplicate: false,
      points: ach.points,
      lifetimePoints: ach.lifetimePoints,
    };
  }
  async vaultMergeGuest(uid, rawGuestPoints, rawGuestAchs, origin) {
    const pts = Math.max(0, Math.min(3000, Math.floor(Number(rawGuestPoints) || 0)));
    const validAchs = Array.isArray(rawGuestAchs)
      ? rawGuestAchs.filter((id) => typeof id === "string" && ACHIEVEMENT_BY_ID.has(id)).slice(0, 6)
      : [];
    const now = Date.now();
    const baseRes = this.ctx.storage.transactionSync(() => {
      const wallet = this._ensureWalletRow(uid, now);
      if (wallet.guest_merged) {
        return {
          ok: true,
          merged: 0,
          points: wallet.points,
          lifetimePoints: wallet.lifetime_points,
          alreadyMerged: true,
        };
      }
      if (pts > 0 || validAchs.length > 0) {
        this.sql.exec(
          "UPDATE vault_wallets SET points=points+?, lifetime_points=lifetime_points+?, guest_merged=1, updated=? WHERE uid=?",
          pts,
          pts,
          now,
          uid,
        );
      }
      const updated = this.sql
        .exec("SELECT points, lifetime_points FROM vault_wallets WHERE uid=?", uid)
        .toArray()[0];
      return {
        ok: true,
        merged: pts,
        points: updated.points,
        lifetimePoints: updated.lifetime_points,
        alreadyMerged: false,
      };
    });

    if (!baseRes.alreadyMerged && validAchs.length > 0) {
      const ach = await this._grantAchievements(uid, validAchs, origin);
      return {
        ok: true,
        merged: baseRes.merged,
        unlockedNow: ach.unlockedNow,
        rewardNft: ach.glassNft,
        points: ach.points,
        lifetimePoints: ach.lifetimePoints,
      };
    }
    return baseRes;
  }
  async vaultOpenChest(uid, chestId, origin) {
    const chest = CHEST_TIERS[chestId];
    if (!chest) return { ok: false, status: 400, error: "Unknown chest tier" };
    const keys = await this.ensureVaultKeys();
    const now = Date.now();

    // Atomic deduction + global edition & token sequence reservation
    const reserved = this.ctx.storage.transactionSync(() => {
      const wallet = this._ensureWalletRow(uid, now);
      if (wallet.points < chest.cost) {
        return {
          ok: false,
          status: 400,
          error: `Need ${chest.cost} pts (you have ${wallet.points})`,
          points: wallet.points,
        };
      }
      const edRows = this.sql.exec("SELECT skin_slug, minted FROM vault_editions").toArray();
      const mintedBySlug = {};
      for (const r of edRows) mintedBySlug[r.skin_slug] = r.minted;

      const skin = rollSkinForChest(chestId, mintedBySlug);
      const nextEdition = (mintedBySlug[skin.slug] || 0) + 1;
      this.sql.exec(
        "INSERT INTO vault_editions(skin_slug, minted) VALUES(?,1) ON CONFLICT(skin_slug) DO UPDATE SET minted=minted+1",
        skin.slug,
      );

      this.sql.exec(
        "INSERT INTO vault_seq(k, n) VALUES('nft',1) ON CONFLICT(k) DO UPDATE SET n=n+1",
      );
      const seq = this.sql.exec("SELECT n FROM vault_seq WHERE k='nft'").one().n;
      const suffix = hex(crypto.getRandomValues(new Uint8Array(2)));
      const tokenId = `KBR-${String(seq).padStart(6, "0")}-${suffix}`;

      const ownedBefore =
        this.sql
          .exec(
            "SELECT count(*) AS n FROM vault_nfts WHERE owner_uid=? AND skin_slug=?",
            uid,
            skin.slug,
          )
          .one().n > 0;
      const bonusPoints = ownedBefore ? Math.round(chest.cost * 0.25) : 0;

      const handle =
        this.sql
          .exec("SELECT handle FROM arcade_handles WHERE uid=?", uid)
          .toArray()[0]?.handle || "Player-" + uid.slice(0, 6);

      const payload = buildCanonicalNftPayload({
        tokenId,
        skin,
        edition: nextEdition,
        chestTier: chestId,
        ownerHandle: handle,
        mintedAt: now,
        origin,
      });
      const canonicalJson = JSON.stringify(payload);

      this.sql.exec(
        "UPDATE vault_wallets SET points=points-?+?, chests_opened=chests_opened+1, updated=? WHERE uid=?",
        chest.cost,
        bonusPoints,
        now,
        uid,
      );
      this.sql.exec(
        "INSERT INTO vault_nfts(token_id, skin_slug, edition, max_supply, rarity, chest_tier, owner_uid, owner_handle, minted_at, metadata_json, payload_sha256, signature_b64, pq_sig_b64, claimed_wallet) VALUES(?,?,?,?,?,?,?,?,?,?,?,?,?,?)",
        tokenId,
        skin.slug,
        nextEdition,
        skin.maxSupply,
        skin.rarity,
        chestId,
        uid,
        handle,
        now,
        canonicalJson,
        "",
        "",
        "",
        "",
      );
      const updated = this.sql
        .exec(
          "SELECT points, lifetime_points, equipped_skin, chests_opened FROM vault_wallets WHERE uid=?",
          uid,
        )
        .toArray()[0];

      return {
        ok: true,
        tokenId,
        skin,
        edition: nextEdition,
        handle,
        canonicalJson,
        payload,
        duplicate: ownedBefore,
        bonusPoints,
        wallet: updated,
      };
    });

    if (!reserved.ok) return reserved;

    // Sign canonical ERC-721 metadata payload with Hybrid Post-Quantum ML-DSA-65 + Ed25519
    const { payloadSha256, signatureB64, pqSigB64 } = await signCanonicalPayloadHybrid(
      keys.edPrivateKey,
      keys.pqSecretKey,
      reserved.canonicalJson,
    );
    this.sql.exec(
      "UPDATE vault_nfts SET payload_sha256=?, signature_b64=?, pq_sig_b64=? WHERE token_id=?",
      payloadSha256,
      signatureB64,
      pqSigB64,
      reserved.tokenId,
    );

    const ach =
      reserved.wallet.chests_opened >= 3
        ? await this._grantAchievements(uid, ["chest_3"], origin)
        : {
            unlockedNow: [],
            achievementBonus: 0,
            glassNft: null,
            points: reserved.wallet.points,
            lifetimePoints: reserved.wallet.lifetime_points,
          };

    return {
      ok: true,
      duplicate: reserved.duplicate,
      bonusPoints: reserved.bonusPoints,
      achievementBonus: ach.achievementBonus,
      unlockedNow: ach.unlockedNow,
      rewardNft: ach.glassNft,
      points: ach.points,
      lifetimePoints: ach.lifetimePoints,
      chestsOpened: reserved.wallet.chests_opened,
      equippedSkin: reserved.wallet.equipped_skin,
      nft: {
        token_id: reserved.tokenId,
        skin_slug: reserved.skin.slug,
        skin_id: reserved.skin.id,
        edition: reserved.edition,
        max_supply: reserved.skin.maxSupply,
        rarity: reserved.skin.rarity,
        chest_tier: chestId,
        owner_handle: reserved.handle,
        minted_at: now,
        payload_sha256: payloadSha256,
        signature_b64: signatureB64,
        pq_sig_b64: pqSigB64,
        claimed_wallet: "",
        canonical_json: reserved.canonicalJson,
        metadata: reserved.payload,
      },
    };
  }
  vaultEquip(uid, skinSlug) {
    const now = Date.now();
    return this.ctx.storage.transactionSync(() => {
      this._ensureWalletRow(uid, now);
      if (skinSlug !== "default") {
        if (!SKIN_BY_SLUG.has(skinSlug)) return { ok: false, status: 400, error: "Unknown skin" };
        const owns =
          this.sql
            .exec(
              "SELECT count(*) AS n FROM vault_nfts WHERE owner_uid=? AND skin_slug=?",
              uid,
              skinSlug,
            )
            .one().n > 0;
        if (!owns) return { ok: false, status: 403, error: "Skin not owned yet" };
      }
      this.sql.exec(
        "UPDATE vault_wallets SET equipped_skin=?, updated=? WHERE uid=?",
        skinSlug,
        now,
        uid,
      );
      return {
        ok: true,
        equippedSkin: skinSlug,
        equippedSkinId: SKIN_BY_SLUG.get(skinSlug)?.id || 0,
      };
    });
  }
  vaultClaimWallet(uid, tokenId, rawWallet) {
    const walletAddr = validateWalletAddress(rawWallet);
    if (!walletAddr) {
      return { ok: false, status: 400, error: "Enter valid EVM (0x...) or Solana wallet address" };
    }
    const row = this.sql
      .exec("SELECT owner_uid FROM vault_nfts WHERE token_id=?", tokenId)
      .toArray()[0];
    if (!row || row.owner_uid !== uid) {
      return { ok: false, status: 404, error: "NFT not found in your vault" };
    }
    this.sql.exec(
      "UPDATE vault_nfts SET claimed_wallet=? WHERE token_id=? AND owner_uid=?",
      walletAddr,
      tokenId,
      uid,
    );
    return { ok: true, token_id: tokenId, claimed_wallet: walletAddr };
  }
  async vaultGetNft(tokenId, origin) {
    const row = this.sql
      .exec(
        "SELECT token_id, skin_slug, edition, max_supply, rarity, chest_tier, owner_handle, minted_at, metadata_json, payload_sha256, signature_b64, pq_sig_b64, claimed_wallet FROM vault_nfts WHERE token_id=?",
        tokenId,
      )
      .toArray()[0];
    if (!row) return null;
    const keys = await this.ensureVaultKeys();
    const metadata = JSON.parse(row.metadata_json);
    return {
      ...metadata,
      vault: {
        token_id: row.token_id,
        issuer: origin,
        scheme: "PQ-Hybrid-ML-DSA-65+Ed25519-v1",
        domain_prefix: VAULT_DOMAIN_PREFIX,
        public_key_url: `${origin}/kayber/api/nft/public-key`,
        ml_dsa65_pubkey_sha256: keys.pqPubSha256,
        ed25519_pubkey_hex: keys.pubHex,
        payload_sha256: row.payload_sha256,
        signature_ml_dsa65: row.pq_sig_b64 || null,
        signature_ed25519: row.signature_b64,
        claimed_wallet: row.claimed_wallet || null,
      },
      canonical_json: row.metadata_json,
    };
  }
  vaultGetNftRecord(tokenId) {
    return (
      this.sql
        .exec(
          "SELECT token_id, skin_slug, edition, max_supply, rarity, chest_tier, owner_handle, minted_at, payload_sha256, signature_b64, pq_sig_b64 FROM vault_nfts WHERE token_id=?",
          tokenId,
        )
        .toArray()[0] || null
    );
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
  if (action === "vault/catalog" && req.method === "GET") {
    return Response.json(await directory.vaultCatalog(), {
      status: 200,
      headers: {
        "Cache-Control": "public, max-age=10",
        "Access-Control-Allow-Origin": "*",
      },
    });
  }
  if (action === "nft/public-key" && req.method === "GET") {
    return Response.json(await directory.vaultPublicKey(origin), {
      status: 200,
      headers: {
        "Cache-Control": "public, max-age=300",
        "Access-Control-Allow-Origin": "*",
      },
    });
  }
  if (action.startsWith("nft/") && req.method === "GET") {
    const rest = action.slice(4);
    if (rest.endsWith("/image.svg")) {
      const tokenId = decodeURIComponent(rest.slice(0, -10));
      if (!/^KBR-[0-9]{6}-[a-f0-9]{4}$/.test(tokenId)) return json({ error: "Invalid token ID" }, 400);
      const rec = await directory.vaultGetNftRecord(tokenId);
      if (!rec) return json({ error: "NFT not found" }, 404);
      return new Response(renderNftCardSvg(rec), {
        status: 200,
        headers: {
          "Content-Type": "image/svg+xml; charset=utf-8",
          "Cache-Control": "public, max-age=3600",
          "Access-Control-Allow-Origin": "*",
        },
      });
    }
    const tokenId = decodeURIComponent(rest);
    if (!/^KBR-[0-9]{6}-[a-f0-9]{4}$/.test(tokenId)) return json({ error: "Invalid token ID" }, 400);
    const nft = await directory.vaultGetNft(tokenId, origin);
    if (!nft) return json({ error: "NFT not found" }, 404);
    return Response.json(nft, {
      status: 200,
      headers: {
        "Cache-Control": "public, max-age=30",
        "Access-Control-Allow-Origin": "*",
      },
    });
  }
  const callback = action.startsWith("callback/");
  const authHeader = req.headers.get("Authorization") || "";
  const bearerMatch = /^Bearer ([a-f0-9]{64})$/.exec(authHeader);
  const bearerToken = bearerMatch ? bearerMatch[1] : null;
  const contentType = (req.headers.get("Content-Type") || "").split(";")[0].trim().toLowerCase();
  if (
    !callback &&
    (req.method !== "POST" ||
      contentType !== "application/json" ||
      (!bearerToken && req.headers.get("Origin") !== origin))
  )
    return json({}, 403);
  if (
    bearerToken &&
    (callback ||
      action === "begin" ||
      action === "finish" ||
      action === "desktop/issue" ||
      action === "delete")
  )
    return json({}, 403);
  if (Number(req.headers.get("Content-Length") || 0) > 600000)
    return json({}, 413);
  const body = callback ? {} : await req.json();
  const token = bearerToken || readCookie("session");
  const session = token ? await hash(token) : null;
  const account = session ? await directory.session(session) : null;
  const enabled = providers(env);
  if (action === "session") return json({ account, providers: enabled });
  if (action === "desktop/issue") {
    if (!account) return json({ error: "Sign in required" }, 401);
    const desktopSecret = random();
    await directory.issueSession(account.uid, await hash(desktopSecret));
    return json({
      token: desktopSecret,
      uid: account.uid,
      provider: account.provider,
      expiresInDays: 30,
    });
  }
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
  if (action === "vault/state") {
    if (!account) {
      const catalog = await directory.vaultCatalog();
      return json({ account: null, ...catalog });
    }
    const st = await directory.vaultState(account.uid);
    return json({ account: { ...account, handle: st.handle }, ...st });
  }
  if (action === "vault/award") {
    if (!account) return json({ error: "Sign in required" }, 401);
    const game = typeof body?.game === "string" ? body.game.toLowerCase() : "";
    const runId = typeof body?.runId === "string" ? body.runId : "";
    const res = await directory.vaultAward(account.uid, game, runId, body?.score, body?.metric, origin);
    return json(res, res.ok ? 200 : 400);
  }
  if (action === "vault/merge-guest") {
    if (!account) return json({ error: "Sign in required" }, 401);
    return json(await directory.vaultMergeGuest(account.uid, body?.guestPoints, body?.guestAchievements, origin));
  }
  if (action === "vault/sync-perks") {
    if (!account) return json({ error: "Sign in required" }, 401);
    try {
      const bill = await billing(env, env.HISTORY.getByName(account.uid), {
        action: "restore",
        uid: account.uid,
      });
      if (bill?.plan) {
        return json(await directory.vaultGrantPlanPerk(account.uid, bill.plan, origin));
      }
      return json({ ok: true, plan: null, minted: [] });
    } catch {
      return json({ ok: true, plan: null, minted: [] });
    }
  }
  if (action === "vault/open-chest") {
    if (!account) return json({ error: "Sign in required" }, 401);
    const chest = typeof body?.chest === "string" ? body.chest.toLowerCase() : "";
    const res = await directory.vaultOpenChest(account.uid, chest, origin);
    return json(res, res.ok ? 200 : res.status || 400);
  }
  if (action === "vault/equip") {
    if (!account) return json({ error: "Sign in required" }, 401);
    const skin = typeof body?.skin === "string" ? body.skin.toLowerCase() : "default";
    const res = await directory.vaultEquip(account.uid, skin);
    return json(res, res.ok ? 200 : res.status || 400);
  }
  if (action === "vault/claim-wallet") {
    if (!account) return json({ error: "Sign in required" }, 401);
    const tokenId = typeof body?.tokenId === "string" ? body.tokenId.trim() : "";
    const wallet = typeof body?.wallet === "string" ? body.wallet.trim() : "";
    const res = await directory.vaultClaimWallet(account.uid, tokenId, wallet);
    return json(res, res.ok ? 200 : res.status || 400);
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
      if (result?.plan && !result.error) {
        try {
          const perk = await directory.vaultGrantPlanPerk(account.uid, result.plan, origin);
          if (perk?.minted?.length) result.mintedPerks = perk.minted;
        } catch {}
      }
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
