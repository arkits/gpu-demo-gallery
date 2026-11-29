#!/bin/sh
# Development and testing in one place. Nothing here opens a window except
# `run` and `open`. Needs the installed demo in data/ (the folder holding
# bundle/), or STONE_GIANT_DATA.
#
#   scripts/dev.sh run [args]        build and open the native player in front
#   scripts/dev.sh open              build and open the macOS app
#   scripts/dev.sh web [port]        build and serve the browser version (8080)
#   scripts/dev.sh check             format, lints (native and wasm) and tests
#   scripts/dev.sh shot T out.png    render the demo T seconds in (Enter at 31 s)
#   scripts/dev.sh smoke [secs]      run the native player in a hidden window
#   scripts/dev.sh webtest           drive the browser version (WebGPU)
#   scripts/dev.sh package           macOS app and Windows exe
#   scripts/dev.sh all               check, smoke, webtest
set -eu
cd "$(dirname "$0")/.."
STONE_GIANT_DATA=${STONE_GIANT_DATA:-$PWD/data}
export STONE_GIANT_DATA
OUT=target/devtest
PORT=8137
mkdir -p "$OUT"

need_data() {
  [ -d "$STONE_GIANT_DATA" ] || { echo "demo not found: $STONE_GIANT_DATA" >&2; exit 1; }
}
# Installs the browser driver under target/, not globally; uses installed Chrome.
driver() {
  if [ ! -d target/tools/webtest/node_modules/playwright-core ]; then
    npm install --silent --no-fund --no-audit --ignore-scripts \
      --prefix target/tools/webtest playwright-core@1.64.1
  fi
  PLAYWRIGHT_FROM=$PWD/target/tools/webtest
  export PLAYWRIGHT_FROM
}
build_web() {
  sh scripts/build-web.sh >"$OUT/build-web.log" 2>&1 || { cat "$OUT/build-web.log"; exit 1; }
  sh scripts/pack.sh >"$OUT/pack.log" 2>&1 || { cat "$OUT/pack.log"; exit 1; }
}

command=${1:-help}
[ $# -eq 0 ] || shift
case $command in
run) need_data; exec cargo run -q --release --bin stone-giant -- "$@" "$STONE_GIANT_DATA" ;;
open) sh scripts/package-macos.sh >"$OUT/package.log" 2>&1 || { cat "$OUT/package.log"; exit 1; }
  open "dist/Stone Giant.app" ;;
web) need_data; build_web; exec python3 scripts/serve.py "${1:-8080}" ;;
check)
  need_data
  cargo fmt --check
  cargo clippy -q --all-targets -- -D warnings
  cargo clippy -q --lib --target wasm32-unknown-unknown -- -D warnings
  cargo test -q --release
  ;;
shot) need_data; cargo run -q --release --example run -- --enter 31 --shot "$1" "${2:-$OUT/shot.png}" ;;
smoke)
  need_data
  cargo build -q --release --bin stone-giant
  target/release/stone-giant --smoke "${1:-30}" "$STONE_GIANT_DATA" | tee "$OUT/smoke.log"
  grep -q '^frames [1-9][0-9]* state Idle' "$OUT/smoke.log"
  ;;
webtest)
  need_data; driver; build_web
  python3 scripts/serve.py "$PORT" >"$OUT/serve.log" 2>&1 &
  server=$!
  trap 'kill $server 2>/dev/null || true' EXIT INT TERM
  until curl -sf "http://127.0.0.1:$PORT/" >/dev/null; do sleep 0.1; done
  node tools/webtest/webtest.mjs "http://127.0.0.1:$PORT/" "$OUT"
  ;;
package) sh scripts/package-macos.sh; sh scripts/package-windows.sh ;;
all) for c in check smoke webtest; do echo "== $c"; sh "$0" $c; done; echo "all passed" ;;
*) sed -n '2,/^set/p' "$0" | sed '$d; s/^# \{0,1\}//' ;;
esac
