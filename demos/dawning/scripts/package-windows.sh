#!/bin/sh
# Cross-builds dist/windows/AtiDawning.exe. Needs mingw-w64 and the Rust target
# x86_64-pc-windows-gnu.
set -eu
cd "$(dirname "$0")/.."
cargo build --release --bin ati-dawning --target x86_64-pc-windows-gnu
mkdir -p dist/windows
cp target/x86_64-pc-windows-gnu/release/ati-dawning.exe "dist/windows/AtiDawning.exe"
ls -l dist/windows
