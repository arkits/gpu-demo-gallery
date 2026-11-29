#!/bin/sh
# Development commands (the demo folder in data/, or SLED_DATA).
#   scripts/dev.sh run                      native window
#   scripts/dev.sh shot SECONDS PRESET OUT   a native frame after holding thrust
#   scripts/dev.sh web                      build the site into dist/cloudflare (no upload)
#   scripts/dev.sh check                    format, wasm build, tests
set -eu
cd "$(dirname "$0")/.."
case ${1:-run} in
  run) cargo run --release -- --data "${SLED_DATA:-data}" ;;
  shot) cargo run --release --example run -- "${4:-target/shot.png}" "${2:-9}" "${3:-1}" ;;
  web) sh scripts/deploy-cloudflare.sh --prepare ;;
  check)
    cargo fmt --check
    cargo check --release --lib --target wasm32-unknown-unknown
    cargo test --release ;;
  *) echo "Usage: $0 run|shot|web|check" >&2; exit 2 ;;
esac
