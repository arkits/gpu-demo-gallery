#!/bin/sh
# Cross-builds dist/windows/Stone Giant.exe. Needs mingw-w64 and the Rust target
# x86_64-pc-windows-gnu.
set -eu
cd "$(dirname "$0")/.."
cargo build --release --bin stone-giant --target x86_64-pc-windows-gnu
mkdir -p dist/windows
cp target/x86_64-pc-windows-gnu/release/stone-giant.exe "dist/windows/Stone Giant.exe"
ls -l dist/windows
