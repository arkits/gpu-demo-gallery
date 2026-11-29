#!/bin/sh
set -eu
cd "$(dirname "$0")/.."
case ${1:-run} in
  run) [ "$#" -eq 0 ] || shift; cargo run --locked --release -- "$@" ;;
  shot)
    mkdir -p target/devtest
    cargo run --locked --release -- --shot "${3:-target/devtest/gallery.png}" --seconds "${2:-2.75}" ;;
  web) sh scripts/build-web.sh ;;
  check)
    cargo fmt --check
    cargo test --locked
    cargo check --locked --target wasm32-unknown-unknown --lib ;;
  *) echo "Usage: $0 run|shot|web|check" >&2; exit 2 ;;
esac
