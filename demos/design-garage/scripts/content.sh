#!/bin/sh
# Bakes the original Design Garage files (data/ -> the installed "Design Garage" folder) into the
# web content: dist/local (git-ignored, never committed).
set -eu
cd "$(dirname "$0")/.."
cargo run --locked --release -- --data "${DESIGN_GARAGE_DATA:-data}" --bake target/bake
python3 scripts/pack.py target/bake dist/local
