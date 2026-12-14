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
    tagline: "Sub-zero crystalline facet shader with glacial cyan Fresnel rim.",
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
    tagline: "Matte obsidian PCB traces pulsing with live emerald signal buses.",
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
    tagline: "Mirror-polished vapor chrome reflecting neon magenta-cyan horizons.",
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
    tagline: "Folded Damascus steel ripple grain anodized in royal indigo & bronze.",
    palette: ["#0f101d", "#1c1f36", "#818cf8", "#f59e0b", "#eef2ff"],
    accent: "#818cf8",
    secondary: "#f59e0b",
  },
  {
    id: 5,
    slug: "obsidian-magma",
    name: "Obsidian Magma",
    rarity: "Legendary",
    maxSupply: 500,
    tagline: "Fractured volcanic basalt cracked by glowing molten core fissures.",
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
    tagline: "CNC-brushed 24-karat bullion finish with incandescent solar specular.",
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
    tagline: "Thin-film iridescent rainbow diffraction across diamond-cut facets.",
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
    tagline: "Absorptive void core haloed by gold-to-teal relativistic photon fire.",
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
    unlockHint: "Unlock your first 3 achievements to earn for free across all 5 games.",
    tagline: "True refractive clear crystal glass with chromatic dispersion & icy Fresnel edges.",
    palette: ["#0b131b", "#182838", "#e0f2fe", "#7dd3fc", "#ffffff"],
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
    unlockHint: "Exclusive 1-of-1 minted only to the first person ever to buy a Kayber Pro subscription.",
    tagline: "One-of-one liquid imperial platinum crowned with living solar-gold filigree.",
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
    tagline: "Forged astral titanium enclosing a deep-space sapphire-gold starlight core.",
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

// Renders a crisp standalone ERC-721 collectible SVG card for GET /kayber/api/nft/:id/image.svg
export function renderNftCardSvg(record) {
  const skin = SKIN_BY_SLUG.get(record.skin_slug) || MEGA_SKINS[0];
  const [bg0, bg1, acc, sec, fg] = skin.palette;
  const editionStr =
    record.max_supply > 0
      ? `#${record.edition} / ${record.max_supply}`
      : `#${record.edition}`;
  const shortHash = (record.payload_sha256 || "").slice(0, 16);
  const shortPq = (record.pq_sig_b64 || record.signature_b64 || "").slice(0, 22);
  const mintedDate = new Date(record.minted_at || Date.now()).toISOString().slice(0, 10);

  return `<?xml version="1.0" encoding="UTF-8"?>
<svg xmlns="http://www.w3.org/2000/svg" width="600" height="840" viewBox="0 0 600 840">
  <defs>
    <linearGradient id="bg" x1="0" y1="0" x2="1" y2="1">
      <stop offset="0%" stop-color="${bg0}"/>
      <stop offset="55%" stop-color="${bg1}"/>
      <stop offset="100%" stop-color="${bg0}"/>
    </linearGradient>
    <linearGradient id="rim" x1="0" y1="0" x2="1" y2="1">
      <stop offset="0%" stop-color="${acc}"/>
      <stop offset="50%" stop-color="${sec}"/>
      <stop offset="100%" stop-color="${acc}"/>
    </linearGradient>
    <radialGradient id="orb" cx="50%" cy="42%" r="48%">
      <stop offset="0%" stop-color="${fg}" stop-opacity="0.95"/>
      <stop offset="28%" stop-color="${acc}" stop-opacity="0.85"/>
      <stop offset="68%" stop-color="${sec}" stop-opacity="0.32"/>
      <stop offset="100%" stop-color="${bg0}" stop-opacity="0"/>
    </radialGradient>
    <pattern id="grid" width="28" height="28" patternUnits="userSpaceOnUse">
      <path d="M 28 0 L 0 0 0 28" fill="none" stroke="${sec}" stroke-opacity="0.09" stroke-width="1"/>
    </pattern>
  </defs>
  <rect width="600" height="840" rx="28" fill="url(#bg)"/>
  <rect width="600" height="840" rx="28" fill="url(#grid)"/>
  <rect x="14" y="14" width="572" height="812" rx="22" fill="none" stroke="url(#rim)" stroke-width="3" stroke-opacity="0.88"/>
  <rect x="26" y="26" width="548" height="788" rx="16" fill="none" stroke="${sec}" stroke-width="1" stroke-opacity="0.22"/>

  <!-- Top rarity + edition header -->
  <rect x="44" y="46" width="154" height="32" rx="16" fill="${acc}" fill-opacity="0.18" stroke="${acc}" stroke-width="1.2"/>
  <text x="121" y="67" text-anchor="middle" fill="${fg}" font-family="ui-monospace,SFMono-Regular,Menlo,monospace" font-size="13" font-weight="700" letter-spacing="2">${escSvg(record.rarity.toUpperCase())}</text>
  <text x="554" y="68" text-anchor="end" fill="${sec}" font-family="ui-monospace,SFMono-Regular,Menlo,monospace" font-size="16" font-weight="700">${escSvg(editionStr)}</text>

  <!-- Center 3D faceted crystal / totem emblem -->
  <circle cx="300" cy="316" r="196" fill="url(#orb)"/>
  <g transform="translate(300,316)">
    <polygon points="0,-138 118,-68 118,68 0,138 -118,68 -118,-68" fill="${bg0}" fill-opacity="0.72" stroke="url(#rim)" stroke-width="3"/>
    <polygon points="0,-138 118,-68 0,0" fill="${acc}" fill-opacity="0.46"/>
    <polygon points="118,-68 118,68 0,0" fill="${sec}" fill-opacity="0.34"/>
    <polygon points="118,68 0,138 0,0" fill="${acc}" fill-opacity="0.22"/>
    <polygon points="0,138 -118,68 0,0" fill="${sec}" fill-opacity="0.48"/>
    <polygon points="-118,68 -118,-68 0,0" fill="${acc}" fill-opacity="0.62"/>
    <polygon points="-118,-68 0,-138 0,0" fill="${fg}" fill-opacity="0.28"/>
    <polygon points="0,-72 62,-36 62,36 0,72 -62,36 -62,-36" fill="none" stroke="${fg}" stroke-opacity="0.75" stroke-width="1.8"/>
    <ellipse cx="0" cy="0" rx="168" ry="48" transform="rotate(-18)" fill="none" stroke="${sec}" stroke-opacity="0.65" stroke-width="2" stroke-dasharray="10 6"/>
    <ellipse cx="0" cy="0" rx="154" ry="42" transform="rotate(14)" fill="none" stroke="${acc}" stroke-opacity="0.55" stroke-width="1.5"/>
  </g>

  <!-- Title & Tagline -->
  <text x="46" y="556" fill="${sec}" font-family="ui-monospace,SFMono-Regular,Menlo,monospace" font-size="13" letter-spacing="2.2">KAYBER × BRICK 3D MEGA SKIN NFT</text>
  <text x="46" y="602" fill="${fg}" font-family="system-ui,-apple-system,Segoe UI,sans-serif" font-size="36" font-weight="800">${escSvg(skin.name)}</text>
  <text x="46" y="636" fill="${fg}" fill-opacity="0.75" font-family="system-ui,-apple-system,Segoe UI,sans-serif" font-size="15">${escSvg(skin.tagline.slice(0, 62))}</text>

  <!-- Cryptographic certificate footer -->
  <rect x="44" y="672" width="512" height="118" rx="12" fill="#080a0e" fill-opacity="0.72" stroke="${sec}" stroke-opacity="0.28"/>
  <text x="64" y="700" fill="${sec}" font-family="ui-monospace,SFMono-Regular,Menlo,monospace" font-size="12">TOKEN: ${escSvg(record.token_id)}  ·  OWNER: ${escSvg(record.owner_handle)}</text>
  <text x="64" y="726" fill="${fg}" fill-opacity="0.82" font-family="ui-monospace,SFMono-Regular,Menlo,monospace" font-size="12">SHA256: ${escSvg(shortHash)}…  ·  MINTED: ${escSvg(mintedDate)}</text>
  <text x="64" y="752" fill="${acc}" font-family="ui-monospace,SFMono-Regular,Menlo,monospace" font-size="12">ML-DSA-65: ${escSvg(shortPq)}… (3,309B PQ)</text>
  <text x="64" y="776" fill="${fg}" fill-opacity="0.60" font-family="ui-monospace,SFMono-Regular,Menlo,monospace" font-size="11">POST-QUANTUM FIPS 204 + ED25519 · ALEXPRUTEANU.CLOUD/VAULT</text>
</svg>`;
}
