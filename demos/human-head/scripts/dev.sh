#!/bin/sh
# Development commands. Needs the demo folder in data/ (or HUMAN_HEAD_DATA) with asm/ from
# tools/hh_compile.py.
#   scripts/dev.sh check                 format, lint (native and wasm), tests
#   scripts/dev.sh shot PRESET SECONDS OUT.png [VIEW]   a native frame (1280 x 800)
#   scripts/dev.sh web                   build the site into dist/cloudflare (no upload)
#   scripts/dev.sh webtest [webgpu|webgl] drive the site in headless Chrome
#   scripts/dev.sh all                   check, shots, web, both web tests
set -eu
cd "$(dirname "$0")/.."
data=${HUMAN_HEAD_DATA:-data}
OUT=target/devtest
PORT=${PORT:-8766}
mkdir -p "$OUT"
tools() {
  if [ ! -d target/tools/webtest/node_modules/playwright-core ]; then
    npm install --silent --no-fund --no-audit --ignore-scripts \
      --prefix target/tools/webtest playwright-core@1.64.1
  fi
  PLAYWRIGHT_FROM=$PWD/target/tools/webtest
  export PLAYWRIGHT_FROM
}
webtest() {
  tools
  (cd dist/cloudflare && exec python3 -m http.server "$PORT" >/dev/null 2>&1) &
  server=$!
  trap 'kill $server 2>/dev/null' EXIT
  sleep 1
  node tools/webtest/webtest.mjs "http://127.0.0.1:$PORT/" "$OUT" show "$1"
  kill $server 2>/dev/null || true
}
case ${1:-} in
  check)
    cargo fmt --all -- --check
    cargo clippy -q --release --all-targets -- -D warnings
    cargo clippy -q --release --lib -p human-head --target wasm32-unknown-unknown -- -D warnings
    cargo test -q --release
    ;;
  shot)
    cargo build -q --release --example shot
    target/release/examples/shot "$data" "$4" 1280 800 "$2" "$3" "${5:-0}"
    ;;
  web) sh scripts/deploy-cloudflare.sh --prepare ;;
  webtest) webtest "${2:-webgpu}" ;;
  all)
    sh "$0" check
    for p in 0 1 2 3 4 5; do sh "$0" shot "$p" 0 "$OUT/native-p$p.png"; done
    sh "$0" web
    webtest webgpu
    webtest webgl
    ;;
  *) sed -n '2,9p' "$0"; exit 1 ;;
esac
