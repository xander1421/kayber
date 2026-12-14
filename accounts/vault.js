// Shared Mega Skin NFT catalog, chest tiers, point calculators, and
// Hybrid Post-Quantum (NIST FIPS 204 ML-DSA-65 + RFC 8032 Ed25519) ERC-721 signer
// for Kayber & Brick 3D Arcade Vault.

import { ml_dsa65 } from "@noble/post-quantum/ml-dsa.js";

export const VAULT_DOMAIN_PREFIX = "kayber-vault-nft-v1\n";
export const VAULT_GAMES = new Set(["tetris", "racing", "snake", "bowling", "kayber"]);

export const MEGA_SKINS = [
  {
    id: 1,
    slug: "cryo-glacier",
    name: "Cryo Glacier",
    rarity: "Rare",
    maxSupply: 0, // 0 = open edition
    tagline: "Bead-blasted arctic sapphire aluminum with translucent glacier-cut facets.",
    palette: ["#09131c", "#142738", "#38bdf8", "#a5f3fc", "#ecfeff"],
    accent: "#38bdf8",
    secondary: "#a5f3fc",
  },
  {
    id: 2,
    slug: "emerald-matrix",
    name: "Emerald Circuit",
    rarity: "Rare",
    maxSupply: 0,
    tagline: "Stealth anodized carbon hardware with surgical emerald bevel inlays.",
    palette: ["#07120d", "#0e2219", "#10b981", "#6ee7b7", "#ecfdf5"],
    accent: "#10b981",
    secondary: "#6ee7b7",
  },
  {
    id: 3,
    slug: "synth-chrome",
    name: "Synthwave Chrome",
    rarity: "Epic",
    maxSupply: 2500,
    tagline: "Mirror-grade dark PVD vapor titanium reflecting a rose-cyan studio horizon.",
    palette: ["#12091c", "#241136", "#f43f8e", "#22d3ee", "#fdf4ff"],
    accent: "#f43f8e",
    secondary: "#22d3ee",
  },
  {
    id: 4,
    slug: "damascus-titanium",
    name: "Royal Damascus",
    rarity: "Epic",
    maxSupply: 2500,
    tagline: "Acid-etched blued Swedish Damasteel billet paired with champagne-gold chamfers.",
    palette: ["#0f101d", "#1c1f36", "#d4a24c", "#818cf8", "#eef2ff"],
    accent: "#d4a24c",
    secondary: "#818cf8",
  },
  {
    id: 5,
    slug: "obsidian-magma",
    name: "Obsidian Magma",
    rarity: "Legendary",
    maxSupply: 500,
    tagline: "Bead-blasted volcanic basalt with recessed hairline ember seams.",
    palette: ["#120908", "#24120e", "#ff4d1c", "#ffb020", "#fff5eb"],
    accent: "#ff4d1c",
    secondary: "#ffb020",
  },
  {
    id: 6,
    slug: "solar-gold",
    name: "24K Sovereign Gold",
    rarity: "Legendary",
    maxSupply: 500,
    tagline: "Satin-brushed 24-karat bullion chassis set against deep obsidian negative space.",
    palette: ["#141006", "#29200c", "#fbbf24", "#fef08a", "#fffbeb"],
    accent: "#fbbf24",
    secondary: "#fef08a",
  },
  {
    id: 7,
    slug: "prismatic-holo",
    name: "Prismatic Holo Diamond",
    rarity: "Mythic",
    maxSupply: 100,
    tagline: "Optical anti-reflective coated titanium with razor thin-film spectral dispersion.",
    palette: ["#0d0d17", "#1a182e", "#e879f9", "#38bdf8", "#ffffff"],
    accent: "#e879f9",
    secondary: "#38bdf8",
  },
  {
    id: 8,
    slug: "event-horizon",
    name: "Event Horizon Singularity",
    rarity: "Mythic",
    maxSupply: 100,
    source: "chest",
    tagline: "Absorptive Vantablack titanium edged by amber-to-teal Doppler photon fire.",
    palette: ["#06070a", "#10131a", "#ffaa5c", "#72bec0", "#fff4de"],
    accent: "#ffaa5c",
    secondary: "#72bec0",
  },
  {
    id: 9,
    slug: "crystal-glass",
    name: "Crystal Glass",
    rarity: "Exclusive",
    maxSupply: 0,
    source: "achievements",
    unlockHint: "Unlock any 3 achievements to earn for free across all 5 games.",
    tagline: "Optical refractive crystal glass with dual-softbox reflections and icy dispersion.",
    palette: ["#0b131b", "#182838", "#bae6fd", "#f0f9ff", "#ffffff"],
    accent: "#bae6fd",
    secondary: "#f0f9ff",
  },
  {
    id: 10,
    slug: "genesis-patron",
    name: "Genesis Patron",
    rarity: "One-of-One",
    maxSupply: 1,
    source: "first_subscription",
    unlockHint: "Exclusive 1-of-1 minted solely to the first Kayber Pro subscriber in history.",
    tagline: "One-of-one brushed 950 imperial platinum framed with 24K crown-gold bevels.",
    palette: ["#101116", "#232530", "#fde047", "#f8fafc", "#ffffff"],
    accent: "#fde047",
    secondary: "#f8fafc",
  },
  {
    id: 11,
    slug: "eternal-founder",
    name: "Eternal Founder",
    rarity: "Founder",
    maxSupply: 0,
    source: "lifetime_license",
    unlockHint: "Minted exclusively for every Lifetime Supporter license holder.",
    tagline: "Forged midnight-sapphire titanium inlaid with aventurine gold starlight glints.",
    palette: ["#090b16", "#151a33", "#60a5fa", "#fbbf24", "#f8fafc"],
    accent: "#60a5fa",
    secondary: "#fbbf24",
  },
];

export const ACHIEVEMENTS = [
  {
    id: "first_run",
    name: "First Blood",
    description: "Complete your first game in Tetris 3D, Racing 3D, Snake 3D, Bowling 3D, or Kayber 3D.",
    rewardPoints: 50,
    icon: "⚡",
  },
  {
    id: "arcade_10k",
    name: "10K High Roller",
    description: "Score 10,000+ in a single Tetris 3D, Racing 3D, or Snake 3D run.",
    rewardPoints: 100,
    icon: "🏆",
  },
  {
    id: "bowling_pro",
    name: "Alley Striker",
    description: "Score 150+ or bowl 3+ strikes in a full 10-frame Bowling 3D game.",
    rewardPoints: 100,
    icon: "🎳",
  },
  {
    id: "kayber_60",
    name: "Velocity Typist",
    description: "Finish a Kayber 3D typing lesson at 60+ WPM with 92%+ accuracy.",
    rewardPoints: 100,
    icon: "⌨",
  },
  {
    id: "multi_3",
    name: "Triple Threat",
    description: "Finish runs across 3 different games on the site.",
    rewardPoints: 120,
    icon: "🎮",
  },
  {
    id: "chest_3",
    name: "Vault Breaker",
    description: "Open 3 Mega Skin chests in the Vault.",
    rewardPoints: 150,
    icon: "⬡",
  },
];

export const ACHIEVEMENT_BY_ID = new Map(ACHIEVEMENTS.map((a) => [a.id, a]));
export const GLASS_UNLOCK_THRESHOLD = 3;

export function evaluateRunAchievements({ game, score, metric, gamesPlayedCount, chestsOpened }) {
  const earned = [];
  const s = Math.floor(Number(score) || 0);
  const m = Math.floor(Number(metric) || 0);
  if (s > 0 || m > 0) earned.push("first_run");
  if ((game === "tetris" || game === "racing" || game === "snake") && s >= 10000) {
    earned.push("arcade_10k");
  }
  if (game === "bowling" && (s >= 150 || m >= 3)) {
    earned.push("bowling_pro");
  }
  if (game === "kayber" && s >= 60 && m >= 92) {
    earned.push("kayber_60");
  }
  if ((gamesPlayedCount || 0) >= 3) {
    earned.push("multi_3");
  }
  if ((chestsOpened || 0) >= 3) {
    earned.push("chest_3");
  }
  return earned;
}

export const SKIN_BY_SLUG = new Map(MEGA_SKINS.map((s) => [s.slug, s]));

export const CHEST_TIERS = {
  bronze: {
    id: "bronze",
    name: "Bronze Crate",
    cost: 150,
    tagline: "Fast starter drop — 1 to 2 games to unlock.",
    weights: { Rare: 700, Epic: 250, Legendary: 45, Mythic: 5 }, // out of 1000
  },
  quantum: {
    id: "quantum",
    name: "Quantum Vault",
    cost: 500,
    tagline: "High Epic & Legendary odds with 4% Mythic pull.",
    weights: { Rare: 250, Epic: 500, Legendary: 210, Mythic: 40 },
  },
  singularity: {
    id: "singularity",
    name: "Singularity Chest",
    cost: 1500,
    tagline: "Zero Rares — guaranteed Epic+ and massive 20% Mythic pull.",
    weights: { Rare: 0, Epic: 250, Legendary: 550, Mythic: 200 },
  },
};

export const RARITY_ORDER = ["Mythic", "Legendary", "Epic", "Rare"];

export function computePointsForRun(game, score, metric) {
  const s = Math.max(0, Math.floor(Number(score) || 0));
  const m = Math.max(0, Math.floor(Number(metric) || 0));
  switch (game) {
    case "tetris":
      if (s <= 0 && m <= 0) return 0;
      return Math.min(400, Math.max(15, Math.floor(s / 80) + m * 8));
    case "racing":
      if (s <= 0 && m <= 0) return 0;
      return Math.min(400, Math.max(15, Math.floor(s / 90) + m * 6));
    case "snake":
      if (s <= 0 && m <= 0) return 0;
      return Math.min(400, Math.max(15, Math.floor(s / 60) + m * 7));
    case "bowling":
      if (s <= 0) return 0;
      return Math.min(450, Math.max(25, Math.min(300, s) + Math.min(12, m) * 18));
    case "kayber": {
      // score = WPM (0..300), metric = accuracy_pct (0..100)
      const wpm = Math.min(300, s);
      const acc = Math.min(100, m) / 100;
      if (wpm < 5 || acc < 0.3) return 0;
      return Math.min(250, Math.max(15, Math.round(wpm * acc * 1.4)));
    }
    default:
      return 0;
  }
}

function randomUint32() {
  const buf = new Uint32Array(1);
  crypto.getRandomValues(buf);
  return buf[0];
}

// CSPRNG weighted chest roll that respects remaining supply caps and gracefully falls back
// to lower/available tiers if a Mythic/Legendary supply cap is completely sold out.
export function rollSkinForChest(chestId, mintedBySlug) {
  const chest = CHEST_TIERS[chestId];
  if (!chest) throw Error("Unknown chest tier");

  // Only chest-pool skins (ids 1..8) roll from chests; Exclusive / 1-of-1 / Founder skins are earned directly
  const chestPool = MEGA_SKINS.filter((s) => !s.source || s.source === "chest");

  const availableByRarity = {};
  for (const rarity of RARITY_ORDER) {
    availableByRarity[rarity] = chestPool.filter((s) => {
      if (s.rarity !== rarity) return false;
      if (s.maxSupply <= 0) return true;
      return (mintedBySlug[s.slug] || 0) < s.maxSupply;
    });
  }

  // Filter weights to rarities that still have available supply
  const active = [];
  let totalW = 0;
  for (const [rarity, w] of Object.entries(chest.weights)) {
    if (w > 0 && availableByRarity[rarity]?.length > 0) {
      active.push([rarity, w]);
      totalW += w;
    }
  }
  if (totalW <= 0) {
    const fallback = chestPool.filter((s) => s.maxSupply <= 0);
    return fallback[randomUint32() % fallback.length];
  }

  let pick = randomUint32() % totalW;
  let chosenRarity = active[active.length - 1][0];
  for (const [rarity, w] of active) {
    if (pick < w) {
      chosenRarity = rarity;
      break;
    }
    pick -= w;
  }

  const pool = availableByRarity[chosenRarity];
  return pool[randomUint32() % pool.length];
}

export function b64urlEncode(bytes) {
  const arr = bytes instanceof Uint8Array ? bytes : new Uint8Array(bytes);
  let bin = "";
  for (let i = 0; i < arr.length; i++) bin += String.fromCharCode(arr[i]);
  return btoa(bin).replace(/\+/g, "-").replace(/\//g, "_").replace(/=+$/g, "");
}

export function b64urlDecode(str) {
  const pad = str.length % 4 === 0 ? "" : "=".repeat(4 - (str.length % 4));
  const b64 = str.replace(/-/g, "+").replace(/_/g, "/") + pad;
  const bin = atob(b64);
  const out = new Uint8Array(bin.length);
  for (let i = 0; i < bin.length; i++) out[i] = bin.charCodeAt(i);
  return out;
}

export function hexBytes(bytes) {
  return Array.from(new Uint8Array(bytes), (b) => b.toString(16).padStart(2, "0")).join("");
}

// Canonical ERC-721 compatible metadata payload (deterministic key order for hybrid PQ signing)
export function buildCanonicalNftPayload({
  tokenId,
  skin,
  edition,
  chestTier,
  ownerHandle,
  mintedAt,
  origin,
}) {
  const editionLabel =
    skin.maxSupply > 0 ? `#${edition} / ${skin.maxSupply}` : `#${edition}`;
  return {
    standard: "ERC-721-Compatible/PQ-Hybrid-ML-DSA-65+Ed25519-v1",
    token_id: tokenId,
    name: `${skin.name} ${editionLabel}`,
    description: `${skin.tagline} Post-quantum FIPS 204 ML-DSA-65 + Ed25519 signed 3D WebGL2 Mega Skin playable across Tetris 3D, Racing 3D, Snake 3D, Bowling 3D, and Kayber 3D.`,
    image: `${origin}/kayber/api/nft/${encodeURIComponent(tokenId)}/image.svg`,
    external_url: `${origin}/vault/?token=${encodeURIComponent(tokenId)}`,
    issuer: origin,
    skin_id: skin.id,
    skin_slug: skin.slug,
    rarity: skin.rarity,
    edition,
    max_supply: skin.maxSupply,
    chest_tier: chestTier,
    minted_by: ownerHandle,
    minted_at: new Date(mintedAt).toISOString(),
    attributes: [
      { trait_type: "Rarity", value: skin.rarity },
      { trait_type: "Mega Skin", value: skin.name },
      { trait_type: "Shader ID", value: skin.id },
      { trait_type: "Edition", value: edition },
      { trait_type: "Max Supply", value: skin.maxSupply > 0 ? skin.maxSupply : "Open" },
      { trait_type: "Chest", value: CHEST_TIERS[chestTier]?.name || chestTier },
      { trait_type: "Acquisition", value: CHEST_TIERS[chestTier]?.name || chestTier },
      { trait_type: "Cryptography", value: "Post-Quantum FIPS 204 ML-DSA-65 + Ed25519" },
      { trait_type: "Games", value: "Tetris 3D, Racing 3D, Snake 3D, Bowling 3D, Kayber 3D" },
    ],
  };
}

export function derivePqKeypairFromSeed(seedBytes) {
  return ml_dsa65.keygen(seedBytes);
}

export async function signCanonicalPayloadHybrid(edPrivateKey, pqSecretKey, canonicalJson) {
  const bytes = new TextEncoder().encode(VAULT_DOMAIN_PREFIX + canonicalJson);
  const digest = await crypto.subtle.digest("SHA-256", bytes);
  const edSig = await crypto.subtle.sign("Ed25519", edPrivateKey, bytes);
  const pqSig = ml_dsa65.sign(bytes, pqSecretKey);
  return {
    payloadSha256: hexBytes(digest),
    signatureB64: b64urlEncode(edSig),
    pqSigB64: b64urlEncode(pqSig),
  };
}

export async function verifyCanonicalPayloadHybrid(
  edPublicKey,
  pqPublicKey,
  canonicalJson,
  signatureB64,
  pqSigB64,
) {
  const bytes = new TextEncoder().encode(VAULT_DOMAIN_PREFIX + canonicalJson);
  const edOk = await crypto.subtle.verify(
    "Ed25519",
    edPublicKey,
    b64urlDecode(signatureB64),
    bytes,
  );
  const pqOk = ml_dsa65.verify(b64urlDecode(pqSigB64), bytes, pqPublicKey);
  return { edOk, pqOk, valid: edOk && pqOk };
}

export function validateWalletAddress(addr) {
  if (typeof addr !== "string") return "";
  const s = addr.trim();
  // EVM 0x + 40 hex chars OR Solana base58 32..44 chars
  if (/^0x[a-fA-F0-9]{40}$/.test(s)) return s;
  if (/^[1-9A-HJ-NP-Za-km-z]{32,44}$/.test(s)) return s;
  return "";
}

function escSvg(s) {
  return String(s ?? "")
    .replaceAll("&", "&amp;")
    .replaceAll("<", "&lt;")
    .replaceAll(">", "&gt;")
    .replaceAll('"', "&quot;");
}

// Renders a Swiss-watch-style Hardware Foundry Assay Certificate SVG for GET /kayber/api/nft/:id/image.svg
export function renderNftCardSvg(record) {
  const skin = SKIN_BY_SLUG.get(record.skin_slug) || MEGA_SKINS[0];
  const [bg0, bg1, acc, sec, fg] = skin.palette;
  const editionStr =
    record.max_supply > 0
      ? `NO. ${String(record.edition).padStart(3, "0")} / ${String(record.max_supply).padStart(3, "0")}`
      : `NO. ${String(record.edition).padStart(4, "0")} · OPEN`;
  const shortHash = (record.payload_sha256 || "").slice(0, 20);
  const shortPq = (record.pq_sig_b64 || record.signature_b64 || "").slice(0, 24);
  const mintedDate = new Date(record.minted_at || Date.now()).toISOString().slice(0, 10);

  return `<?xml version="1.0" encoding="UTF-8"?>
<svg xmlns="http://www.w3.org/2000/svg" width="600" height="840" viewBox="0 0 600 840">
  <defs>
    <linearGradient id="plate" x1="0" y1="0" x2="0.4" y2="1">
      <stop offset="0%" stop-color="#0b0c10"/>
      <stop offset="52%" stop-color="${bg0}"/>
      <stop offset="100%" stop-color="#07080b"/>
    </linearGradient>
    <linearGradient id="swatch" x1="0" y1="0" x2="1" y2="1">
      <stop offset="0%" stop-color="${bg1}"/>
      <stop offset="55%" stop-color="${acc}" stop-opacity="0.48"/>
      <stop offset="100%" stop-color="${sec}" stop-opacity="0.22"/>
    </linearGradient>
    <linearGradient id="edge" x1="0" y1="0" x2="1" y2="1">
      <stop offset="0%" stop-color="${fg}" stop-opacity="0.85"/>
      <stop offset="45%" stop-color="${acc}"/>
      <stop offset="100%" stop-color="${sec}" stop-opacity="0.65"/>
    </linearGradient>
    <pattern id="microgrid" width="24" height="24" patternUnits="userSpaceOnUse">
      <path d="M 24 0 L 0 0 0 24" fill="none" stroke="${fg}" stroke-opacity="0.035" stroke-width="1"/>
    </pattern>
  </defs>

  <!-- Architectural dark anodized assay plate -->
  <rect width="600" height="840" rx="16" fill="url(#plate)"/>
  <rect width="600" height="840" rx="16" fill="url(#microgrid)"/>
  <rect x="18" y="18" width="564" height="804" rx="10" fill="none" stroke="${fg}" stroke-opacity="0.14" stroke-width="1"/>
  <rect x="26" y="26" width="548" height="788" rx="6" fill="none" stroke="${acc}" stroke-opacity="0.28" stroke-width="1"/>

  <!-- Precision corner registration ticks -->
  <path d="M40 52 V40 H52 M560 52 V40 H548 M40 788 V800 H52 M560 788 V800 H548" fill="none" stroke="${acc}" stroke-width="1.5" stroke-opacity="0.8"/>

  <!-- Foundry header row -->
  <text x="52" y="72" fill="${fg}" fill-opacity="0.58" font-family="ui-monospace,SFMono-Regular,Menlo,monospace" font-size="11" letter-spacing="2.4">KAYBER HARDWARE FOUNDRY · ASSAY</text>
  <text x="548" y="72" text-anchor="end" fill="${acc}" font-family="ui-monospace,SFMono-Regular,Menlo,monospace" font-size="12" font-weight="700" letter-spacing="1.4">${escSvg(editionStr)}</text>
  <line x1="52" y1="88" x2="548" y2="88" stroke="${fg}" stroke-opacity="0.10" stroke-width="1"/>

  <!-- Central isometric milled architectural monolith specimen -->
  <rect x="52" y="114" width="496" height="360" rx="8" fill="#08090d" stroke="${fg}" stroke-opacity="0.09" stroke-width="1"/>
  <rect x="52" y="114" width="496" height="360" rx="8" fill="url(#swatch)" fill-opacity="0.30"/>
  <g transform="translate(300,294)">
    <!-- Subtle measurement crosshairs -->
    <line x1="-195" y1="0" x2="195" y2="0" stroke="${fg}" stroke-opacity="0.07" stroke-width="1"/>
    <line x1="0" y1="-138" x2="0" y2="138" stroke="${fg}" stroke-opacity="0.07" stroke-width="1"/>
    <circle cx="0" cy="0" r="126" fill="none" stroke="${acc}" stroke-opacity="0.16" stroke-width="1" stroke-dasharray="3 6"/>
    <!-- Isometric sculpted block (Keycap / Tetromino silhouette) -->
    <polygon points="0,-106 96,-52 0,4 -96,-52" fill="${bg1}" stroke="url(#edge)" stroke-width="1.6"/>
    <polygon points="0,-78 66,-42 0,-6 -66,-42" fill="${acc}" fill-opacity="0.22" stroke="${fg}" stroke-opacity="0.38" stroke-width="1"/>
    <polygon points="-96,-52 0,4 0,108 -96,52" fill="${bg0}" stroke="${acc}" stroke-opacity="0.55" stroke-width="1.4"/>
    <polygon points="96,-52 0,4 0,108 96,52" fill="${bg1}" fill-opacity="0.92" stroke="${sec}" stroke-opacity="0.6" stroke-width="1.4"/>
    <line x1="0" y1="4" x2="0" y2="108" stroke="${fg}" stroke-opacity="0.65" stroke-width="1.2"/>
    <polygon points="-76,-34 -14,2 -14,76 -76,40" fill="${acc}" fill-opacity="0.10"/>
    <polygon points="76,-34 14,2 14,76 76,40" fill="${sec}" fill-opacity="0.14"/>
  </g>
  <text x="68" y="458" fill="${fg}" fill-opacity="0.45" font-family="ui-monospace,SFMono-Regular,Menlo,monospace" font-size="10" letter-spacing="1.6">SHADER ID ${String(skin.id).padStart(2, "0")} · 5-GAME PBR FINISH</text>
  <text x="532" y="458" text-anchor="end" fill="${acc}" font-family="ui-monospace,SFMono-Regular,Menlo,monospace" font-size="10" font-weight="700" letter-spacing="1.8">${escSvg(record.rarity.toUpperCase())}</text>

  <!-- Specimen title & material spec -->
  <text x="52" y="528" fill="${fg}" font-family="system-ui,-apple-system,Segoe UI,sans-serif" font-size="38" font-weight="700" letter-spacing="-0.8">${escSvg(skin.name)}</text>
  <text x="52" y="558" fill="${fg}" fill-opacity="0.64" font-family="system-ui,-apple-system,Segoe UI,sans-serif" font-size="14">${escSvg(skin.tagline.slice(0, 68))}</text>

  <!-- Palette calibration chips -->
  <rect x="52" y="582" width="38" height="10" rx="2" fill="${bg0}" stroke="${fg}" stroke-opacity="0.2"/>
  <rect x="96" y="582" width="38" height="10" rx="2" fill="${bg1}" stroke="${fg}" stroke-opacity="0.2"/>
  <rect x="140" y="582" width="38" height="10" rx="2" fill="${acc}"/>
  <rect x="184" y="582" width="38" height="10" rx="2" fill="${sec}"/>
  <rect x="228" y="582" width="38" height="10" rx="2" fill="${fg}"/>

  <!-- Cryptographic Assay Ledger -->
  <line x1="52" y1="620" x2="548" y2="620" stroke="${fg}" stroke-opacity="0.12" stroke-width="1"/>
  <text x="52" y="646" fill="${fg}" fill-opacity="0.44" font-family="ui-monospace,SFMono-Regular,Menlo,monospace" font-size="10" letter-spacing="1.4">TOKEN SERIAL</text>
  <text x="52" y="666" fill="${fg}" font-family="ui-monospace,SFMono-Regular,Menlo,monospace" font-size="13" font-weight="600">${escSvg(record.token_id)}</text>

  <text x="320" y="646" fill="${fg}" fill-opacity="0.44" font-family="ui-monospace,SFMono-Regular,Menlo,monospace" font-size="10" letter-spacing="1.4">HOLDER · DATE</text>
  <text x="320" y="666" fill="${fg}" font-family="ui-monospace,SFMono-Regular,Menlo,monospace" font-size="13">${escSvg(record.owner_handle)} · ${escSvg(mintedDate)}</text>

  <text x="52" y="704" fill="${fg}" fill-opacity="0.44" font-family="ui-monospace,SFMono-Regular,Menlo,monospace" font-size="10" letter-spacing="1.4">SHA-256 PAYLOAD DIGEST</text>
  <text x="52" y="724" fill="${fg}" fill-opacity="0.82" font-family="ui-monospace,SFMono-Regular,Menlo,monospace" font-size="12">${escSvg(shortHash)}…</text>

  <text x="320" y="704" fill="${fg}" fill-opacity="0.44" font-family="ui-monospace,SFMono-Regular,Menlo,monospace" font-size="10" letter-spacing="1.4">NIST FIPS 204 ML-DSA-65: 3,309 B</text>
  <text x="320" y="724" fill="${acc}" font-family="ui-monospace,SFMono-Regular,Menlo,monospace" font-size="12">${escSvg(shortPq)}…</text>

  <line x1="52" y1="752" x2="548" y2="752" stroke="${fg}" stroke-opacity="0.10" stroke-width="1"/>
  <text x="52" y="778" fill="${fg}" fill-opacity="0.48" font-family="ui-monospace,SFMono-Regular,Menlo,monospace" font-size="10.5" letter-spacing="1.2">POST-QUANTUM FIPS 204 ML-DSA-65 + ED25519 · ALEXPRUTEANU.CLOUD/VAULT</text>
</svg>`;
}
