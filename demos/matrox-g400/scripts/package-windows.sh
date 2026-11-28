#!/bin/sh
# Cross-builds dist/windows/MatroxG400.exe. Needs mingw-w64 and the Rust target
# x86_64-pc-windows-gnu.
set -eu
cd "$(dirname "$0")/.."
cargo build --release --bin matrox-g400 --target x86_64-pc-windows-gnu
mkdir -p dist/windows
cp target/x86_64-pc-windows-gnu/release/matrox-g400.exe "dist/windows/MatroxG400.exe"
ls -l dist/windows
