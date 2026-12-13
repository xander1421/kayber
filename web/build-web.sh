#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
DIST_DIR="$ROOT_DIR/dist"
TARGET_DIR="${CARGO_TARGET_DIR:-$ROOT_DIR/target}"

command -v wasm-bindgen >/dev/null || {
  echo "Install wasm-bindgen-cli matching Cargo.lock before building the web app." >&2
  exit 1
}

echo "[1/3] Building keybr-app for wasm32-unknown-unknown (--release)..."
# Preserve target_features for wasm-bindgen.
CARGO_TARGET_WASM32_UNKNOWN_UNKNOWN_RUSTFLAGS="${CARGO_TARGET_WASM32_UNKNOWN_UNKNOWN_RUSTFLAGS:-} --remap-path-prefix=$HOME=~" \
CARGO_PROFILE_RELEASE_STRIP=debuginfo cargo build \
  --manifest-path "$ROOT_DIR/Cargo.toml" \
  --target-dir "$TARGET_DIR" --locked \
  -p keybr-app \
  --lib \
  --target wasm32-unknown-unknown \
  --release

WASM_FILE="$TARGET_DIR/wasm32-unknown-unknown/release/keybr_app.wasm"

echo "[2/3] Generating JS/WASM bindings with wasm-bindgen..."
mkdir -p "$DIST_DIR/pkg"
wasm-bindgen \
  --target web \
  --out-dir "$DIST_DIR/pkg" \
  --no-typescript \
  "$WASM_FILE"

echo "[3/3] Copying web shell & configurable ad-slot scripts to $DIST_DIR..."
cp "$ROOT_DIR/packaging/keybr-rs.svg" "$DIST_DIR/keybr-rs.svg"
cp "$ROOT_DIR/web/index.html" "$DIST_DIR/index.html"
cp "$ROOT_DIR/web/ads.js" "$DIST_DIR/ads.js"
cp "$ROOT_DIR/web/rooms.js" "$DIST_DIR/rooms.js"
cp "$ROOT_DIR/web/support.js" "$DIST_DIR/support.js"
cp "$ROOT_DIR/web/account.js" "$DIST_DIR/account.js"
mkdir -p "$DIST_DIR/privacy"
cp "$ROOT_DIR/web/privacy/index.html" "$DIST_DIR/privacy/index.html"

echo "Done! Serve locally with:"
echo "  python3 -m http.server 8080 --bind 127.0.0.1 --directory \"$DIST_DIR\""
