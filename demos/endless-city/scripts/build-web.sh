#!/bin/sh
set -eu
cd "$(dirname "$0")/.."
version=$(sed -n '/^name = "wasm-bindgen"$/{n;s/version = "\(.*\)"/\1/p;}' Cargo.lock)
bindgen=target/tools/bin/wasm-bindgen
if ! "$bindgen" --version 2>/dev/null | grep -qx "wasm-bindgen $version"; then
  cargo install --quiet --locked --root target/tools "wasm-bindgen-cli@$version"
fi
files="detail-parts.txt scene.bin norm.bin disp.bin city_music_loop.mp3 dronemachine02.mp3 preload_dronemystery.mp3 preload_dronesci-fi01.mp3 preload_dronewind03.mp3"
for file in $files; do
  test -s "data/$file" || { echo "Missing data/$file. Run scripts/content.py first." >&2; exit 1; }
done
cargo build --locked --release --lib --target wasm32-unknown-unknown
mkdir -p dist/local
"$bindgen" --target web --no-typescript --out-dir dist/pkg \
  target/wasm32-unknown-unknown/release/endless_city.wasm
cp web/index.html web/player.js dist/
for file in $files; do cp "data/$file" dist/local/; done
while IFS= read -r file; do
  case "$file" in
    detail-[0-9][0-9].bin) cp "data/$file" dist/local/ ;;
    *) echo "Invalid texture detail file: $file" >&2; exit 1 ;;
  esac
done < data/detail-parts.txt
printf '%s\n' '<!doctype html><title>Not found</title><p>Not found.</p>' > dist/404.html
cat > dist/_headers <<'HEADERS'
/local/*
  Cache-Control: public, max-age=0, must-revalidate
/pkg/*
  Cache-Control: public, max-age=0, must-revalidate
HEADERS
