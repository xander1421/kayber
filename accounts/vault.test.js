import test from "node:test";
import assert from "node:assert/strict";
import {
  MEGA_SKINS,
  SKIN_BY_SLUG,
  CHEST_TIERS,
  ACHIEVEMENTS,
  GLASS_UNLOCK_THRESHOLD,
  computePointsForRun,
  evaluateRunAchievements,
  rollSkinForChest,
  buildCanonicalNftPayload,
  derivePqKeypairFromSeed,
  signCanonicalPayloadHybrid,
  verifyCanonicalPayloadHybrid,
  validateWalletAddress,
  renderNftCardSvg,
  b64urlDecode,
  b64urlEncode,
} from "./vault.js";

test("hybrid FIPS 204 ML-DSA-65 + Ed25519 signs and verifies canonical ERC-721 NFT, rejecting any 1-bit tamper", async () => {
  const edKp = await crypto.subtle.generateKey("Ed25519", true, ["sign", "verify"]);
  const pqSeed = crypto.getRandomValues(new Uint8Array(32));
  const pqKp = derivePqKeypairFromSeed(pqSeed);

  assert.equal(pqKp.publicKey.length, 1952);
  assert.equal(pqKp.secretKey.length, 4032);

  const payload = buildCanonicalNftPayload({
    tokenId: "KBR-000001-abcd",
    skin: MEGA_SKINS[7], // Event Horizon Singularity (Mythic)
    edition: 1,
    chestTier: "singularity",
    ownerHandle: "Alex",
    mintedAt: 1797280000000,
    origin: "https://www.alexpruteanu.cloud",
  });
  const canonicalJson = JSON.stringify(payload);
  const { payloadSha256, signatureB64, pqSigB64 } = await signCanonicalPayloadHybrid(
    edKp.privateKey,
    pqKp.secretKey,
    canonicalJson,
  );

  assert.equal(payloadSha256.length, 64);
  assert.equal(b64urlDecode(signatureB64).length, 64);
  assert.equal(b64urlDecode(pqSigB64).length, 3309);

  // Positive check
  const ok = await verifyCanonicalPayloadHybrid(
    edKp.publicKey,
    pqKp.publicKey,
    canonicalJson,
    signatureB64,
    pqSigB64,
  );
  assert.deepEqual(ok, { edOk: true, pqOk: true, valid: true });

  // Contrastive tamper #1: alter payload edition from 1 to 2
  const tamperedJson = canonicalJson.replace('"edition":1', '"edition":2');
  const badPayload = await verifyCanonicalPayloadHybrid(
    edKp.publicKey,
    pqKp.publicKey,
    tamperedJson,
    signatureB64,
    pqSigB64,
  );
  assert.deepEqual(badPayload, { edOk: false, pqOk: false, valid: false });

  // Contrastive tamper #2: flip 1 bit in ML-DSA-65 signature
  const pqBytes = b64urlDecode(pqSigB64);
  pqBytes[123] ^= 0x01;
  const badPq = await verifyCanonicalPayloadHybrid(
    edKp.publicKey,
    pqKp.publicKey,
    canonicalJson,
    signatureB64,
    b64urlEncode(pqBytes),
  );
  assert.deepEqual(badPq, { edOk: true, pqOk: false, valid: false });

  // Contrastive tamper #3: flip 1 bit in Ed25519 signature
  const edBytes = b64urlDecode(signatureB64);
  edBytes[10] ^= 0x01;
  const badEd = await verifyCanonicalPayloadHybrid(
    edKp.publicKey,
    pqKp.publicKey,
    canonicalJson,
    b64urlEncode(edBytes),
    pqSigB64,
  );
  assert.deepEqual(badEd, { edOk: false, pqOk: true, valid: false });
});

test("point calculators award bounded points across all 5 games and reject empty runs", () => {
  assert.equal(computePointsForRun("tetris", 0, 0), 0);
  assert.equal(computePointsForRun("tetris", 8000, 20), 260);
  assert.equal(computePointsForRun("tetris", 9_999_999, 999), 400);
  assert.equal(computePointsForRun("racing", 9000, 30), 280);
  assert.equal(computePointsForRun("snake", 3000, 15), 155);
  assert.equal(computePointsForRun("bowling", 300, 12), 450);
  assert.equal(computePointsForRun("bowling", 140, 2), 176);
  assert.equal(computePointsForRun("kayber", 95, 97), 129);
  assert.equal(computePointsForRun("kayber", 2, 100), 0);
});

test("chest roller respects Mythic and Legendary supply caps strictly", () => {
  const soldOutMythics = { "prismatic-holo": 100, "event-horizon": 100 };
  for (let i = 0; i < 400; i++) {
    const s = rollSkinForChest("singularity", soldOutMythics);
    assert.notEqual(s.rarity, "Mythic");
  }
  assert.equal(CHEST_TIERS.bronze.cost, 150);
  assert.equal(CHEST_TIERS.quantum.cost, 500);
  assert.equal(CHEST_TIERS.singularity.cost, 1500);
});

test("wallet validation and collectible SVG card escaping work cleanly", () => {
  assert.equal(
    validateWalletAddress("0x742d35Cc6634C0532925a3b844Bc454e4438f44e"),
    "0x742d35Cc6634C0532925a3b844Bc454e4438f44e",
  );
  assert.equal(
    validateWalletAddress("7xKXtg2CW87d97TXJSDpbD5jBkheTqA83TZRuJosgAsU"),
    "7xKXtg2CW87d97TXJSDpbD5jBkheTqA83TZRuJosgAsU",
  );
  assert.equal(validateWalletAddress("<script>alert(1)</script>"), "");

  const svg = renderNftCardSvg({
    token_id: "KBR-000001-abcd",
    skin_slug: "event-horizon",
    edition: 1,
    max_supply: 100,
    rarity: "Mythic",
    owner_handle: "Alex<>&",
    minted_at: 1797280000000,
    payload_sha256: "abcdef0123456789abcdef0123456789",
    pq_sig_b64: "PQSIGTEST12345678901234567890",
  });
  assert.ok(svg.includes("ML-DSA-65:"));
  assert.ok(svg.includes("POST-QUANTUM FIPS 204"));
  assert.ok(svg.includes("Alex&lt;&gt;&amp;"));
});

test("exclusive skins (Crystal Glass, Genesis Patron 1/1, Eternal Founder) never drop from random chests and achievements evaluate cleanly", () => {
  assert.equal(SKIN_BY_SLUG.get("crystal-glass").id, 9);
  assert.equal(SKIN_BY_SLUG.get("genesis-patron").id, 10);
  assert.equal(SKIN_BY_SLUG.get("genesis-patron").maxSupply, 1);
  assert.equal(SKIN_BY_SLUG.get("eternal-founder").id, 11);
  assert.equal(GLASS_UNLOCK_THRESHOLD, 3);
  assert.equal(ACHIEVEMENTS.length, 6);

  for (let i = 0; i < 400; i++) {
    const s = rollSkinForChest("singularity", {});
    assert.ok(s.id >= 1 && s.id <= 8, "exclusive skins must not drop from chests");
  }

  const tetrisAchs = evaluateRunAchievements({ game: "tetris", score: 12000, metric: 30, gamesPlayedCount: 3, chestsOpened: 0 });
  assert.ok(tetrisAchs.includes("first_run"));
  assert.ok(tetrisAchs.includes("arcade_10k"));
  assert.ok(tetrisAchs.includes("multi_3"));

  const bowlAchs = evaluateRunAchievements({ game: "bowling", score: 170, metric: 3, gamesPlayedCount: 1, chestsOpened: 3 });
  assert.ok(bowlAchs.includes("bowling_pro"));
  assert.ok(bowlAchs.includes("chest_3"));

  const kayberAchs = evaluateRunAchievements({ game: "kayber", score: 78, metric: 96, gamesPlayedCount: 1, chestsOpened: 0 });
  assert.ok(kayberAchs.includes("kayber_60"));
});
