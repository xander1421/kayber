#!/usr/bin/env bash
set -euo pipefail
unset KAYBER_CERT KAYBER_KEY KAYBER_EVENT_START KAYBER_MAX_CONNECTIONS
export WRANGLER_SEND_METRICS=false
cargo build --release --locked --manifest-path rooms/quic/Cargo.toml
work=$(mktemp -d)
cleanup() {
  if [[ -n ${worker:-} ]]; then kill "$worker" 2>/dev/null || true; wait "$worker" 2>/dev/null || true; fi
  if [[ -n ${race:-} ]]; then kill "$race" 2>/dev/null || true; fi
  rm -rf "$work"
}
trap cleanup EXIT
trap 'exit 130' INT TERM
rooms/quic/target/release/kayber-rooms >"$work/race" &
race=$!
for i in {1..60}; do
  grep -q '^Local certificate hash' "$work/race" && break
  sleep .1
done
pin=$(sed -n 's/^Local certificate hash //p' "$work/race")
[[ -n $pin ]] && kill -0 "$race" || exit 1
args=(--local --ip 127.0.0.1 --port 18793 --var "RACE_PIN:$pin")
if [[ ${1:-} != check ]]; then
  python3 staging/keychain.py "${args[@]}" &
  worker=$!
  wait "$worker"
  exit
fi

rm -f target/staging-passed.sha256
bash staging/promote.sh manifest > "$work/before"
# A separate config directory prevents Wrangler loading staging/.dev.vars.
sed -e "s|main = .*|main = \"$PWD/staging/test-worker.js\"|" \
    -e "s|./dodo.js|$PWD/staging/dodo.js|" -e "s|../dist|$PWD/dist|" staging/wrangler.toml > "$work/wrangler.toml"
wrangler dev --config "$work/wrangler.toml" --persist-to "$work/state" "${args[@]}" >"$work/worker" 2>&1 &
worker=$!
for i in {1..100}; do
  kill -0 "$worker" || { cat "$work/worker"; exit 1; }
  if curl -fsS http://localhost:18793/kayber/ 2>/dev/null |grep -F "data-race-pin=\"$pin\"" >/dev/null; then break; fi
  sleep .2
done
curl -fsS http://localhost:18793/kayber/ |grep -F "data-race-pin=\"$pin\"" >/dev/null || { tail -30 "$work/worker"; exit 1; }
export NODE_PATH="$PWD/staging/node_modules" CHROMIUM="${CHROMIUM:-/usr/bin/chromium}"
node --test accounts/billing.test.js support/support.test.js rooms/binary.test.cjs
cargo test --release --locked --manifest-path rooms/quic/Cargo.toml
node staging/sso.cjs
node staging/test.cjs
KAYBER_PIN="$pin" KAYBER_STAGING=1 node rooms/test-quic.cjs
bash staging/promote.sh manifest > "$work/after"
cmp "$work/before" "$work/after"
cp "$work/after" target/staging-passed.sha256
