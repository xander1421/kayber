#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
DIST_DIR="$ROOT_DIR/dist"

echo "[1/3] Building keybr-app for wasm32-unknown-unknown (--release)..."
cargo build \
  --manifest-path "$ROOT_DIR/Cargo.toml" \
  -p keybr-app \
  --lib \
  --target wasm32-unknown-unknown \
  --release

WASM_FILE="$ROOT_DIR/target/wasm32-unknown-unknown/release/keybr_app.wasm"

echo "[2/3] Generating JS/WASM bindings with wasm-bindgen..."
mkdir -p "$DIST_DIR/pkg"
wasm-bindgen \
  --target web \
  --out-dir "$DIST_DIR/pkg" \
  --no-typescript \
  "$WASM_FILE"

echo "[3/3] Copying web shell & configurable ad-slot scripts to $DIST_DIR..."
cp "$ROOT_DIR/web/index.html" "$DIST_DIR/index.html"
cp "$ROOT_DIR/web/ads.js" "$DIST_DIR/ads.js"

echo "Done! Serve locally with:"
echo "  python3 -m http.server 8080 --directory \"$DIST_DIR\""
