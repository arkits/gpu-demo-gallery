#!/bin/sh
# Cross-builds dist/windows/MgaG200.exe. Needs mingw-w64 and the Rust target
# x86_64-pc-windows-gnu.
set -eu
cd "$(dirname "$0")/.."
cargo build --release --bin mga-g200 --target x86_64-pc-windows-gnu
mkdir -p dist/windows
cp target/x86_64-pc-windows-gnu/release/mga-g200.exe "dist/windows/MgaG200.exe"
ls -l dist/windows
