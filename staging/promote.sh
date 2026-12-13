#!/usr/bin/env bash
# Seal only the files served to players and the release race server. Never deploy here.
set -euo pipefail
export LC_ALL=C
receipt=target/staging-passed.sha256
manifest() {
  local snippets
  snippets=$(grep -oE 'snippets/keybr-app-[a-f0-9]+/inline[0-9]+\.js' dist/pkg/keybr_app.js | sort -u)
  [[ -n "$snippets" ]]
  (
    cd dist
    sha256sum index.html ads.js account.js support.js rooms.js keybr-rs.svg privacy/index.html pkg/keybr_app{.js,_bg.wasm}
    for snippet in $snippets; do sha256sum "pkg/$snippet"; done
  )
  sha256sum rooms/quic/target/release/kayber-rooms
}
if [[ ${1:-} == manifest ]]; then
  manifest
  exit
fi
[[ -s "$receipt" ]] || { echo "Run make staging-check first." >&2; exit 1; }
current=$(manifest)
[[ "$current" == "$(cat "$receipt")" ]] || { echo "Build changed. Repeat make staging-check." >&2; exit 1; }
id=$(sha256sum "$receipt" | cut -d' ' -f1)
out="target/promoted/$id"
if [[ ! -d "$out" ]]; then
  mkdir -p target/promoted
  temp=$(mktemp -d target/promoted/.pending.XXXXXX)
  trap 'rm -rf "$temp"' EXIT
  while read -r hash file; do
    if [[ "$file" == rooms/quic/target/release/kayber-rooms ]]; then
      install -m755 "$file" "$temp/kayber-rooms"
      echo "$hash  kayber-rooms"
    else
      install -Dm644 "dist/$file" "$temp/web/$file"
      echo "$hash  web/$file"
    fi
  done < "$receipt" > "$temp/SHA256SUMS"
  (cd "$temp" && sha256sum -c --quiet SHA256SUMS)
  mv -T "$temp" "$out"
fi
(cd "$out" && sha256sum -c --quiet SHA256SUMS)
echo "Verified local release candidate at $out"
