#!/bin/sh
# run | shot [scene] [out.png] | web | serve | check
set -eu
cd "$(dirname "$0")/.."
case ${1:-run} in
  run) [ "$#" -eq 0 ] || shift; cargo run --locked --release -- "$@" ;;
  shot) mkdir -p target/shots; cargo run --locked --release -- --shot "${3:-target/shots/shot.png}" --scene "${2:-Default}" --width 1600 --height 900 --iterations 256 ;;
  web) sh scripts/build-web.sh; [ -f dist/local/assets.json ] || sh scripts/content.sh ;;
  serve) cd dist && python3 -m http.server 8642 ;;
  check)
    cargo check --locked
    cargo check --locked --target wasm32-unknown-unknown --lib
    cargo test --locked --release ;;
  *) echo "Usage: $0 run|shot|web|serve|check" >&2; exit 2 ;;
esac
