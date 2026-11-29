#!/bin/sh
# Cross-builds dist/windows/Cascades.exe. Needs mingw-w64 and the Rust target
# x86_64-pc-windows-gnu.
set -eu
cd "$(dirname "$0")/.."
cargo build --release --bin cascades --target x86_64-pc-windows-gnu
mkdir -p dist/windows
cp target/x86_64-pc-windows-gnu/release/cascades.exe "dist/windows/Cascades.exe"
ls -l dist/windows
