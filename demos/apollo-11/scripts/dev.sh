#!/bin/sh
# Development and testing in one place. Nothing here opens a window except
# `run`. Needs the installed demo in data/ (the folder holding Lunar/ and
# Engine/).
#
#   scripts/dev.sh run               build and open the native player
#   scripts/dev.sh web [port]        build and serve the browser version (8080)
#   scripts/dev.sh check             lints (native and wasm) and tests
#   scripts/dev.sh shot T out.png    render the camera sequence T seconds in
#   scripts/dev.sh webtest           drive the browser version (WebGPU)
set -eu
cd "$(dirname "$0")/.."
OUT=target/devtest
PORT=8139
mkdir -p "$OUT"

need_data() {
  [ -f data/Lunar/Content/Paks/Lunar-WindowsNoEditor.pak ] || { echo "demo not found in data/" >&2; exit 1; }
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
  [ -f target/package/apollo-11.parts ] || sh scripts/pack.sh
}

command=${1:-help}
[ $# -eq 0 ] || shift
case $command in
run) need_data; exec cargo run -q --release --bin apollo-11 -- "$@" ;;
web) need_data; build_web; exec python3 scripts/serve.py "${1:-8080}" ;;
check)
  need_data
  cargo clippy -q --all-targets
  cargo clippy -q --lib --target wasm32-unknown-unknown
  cargo test -q --release
  ;;
shot) need_data; cargo run -q --release --example shot -- "$1" "${2:-$OUT/shot.png}" ;;
webtest)
  need_data; driver; build_web
  python3 scripts/serve.py "$PORT" >"$OUT/serve.log" 2>&1 &
  server=$!
  trap 'kill $server 2>/dev/null || true' EXIT INT TERM
  until curl -sf "http://127.0.0.1:$PORT/" >/dev/null; do sleep 0.1; done
  node tools/webtest/webtest.mjs "http://127.0.0.1:$PORT/" "$OUT"
  ;;
*) sed -n '2,/^set/p' "$0" | sed '$d; s/^# \{0,1\}//' ;;
esac
