#!/bin/sh
set -eu
cd "$(dirname "$0")/.."
for file in meshes textures; do
  test -s "data/$file.bin" || { echo "Missing data/$file.bin. Run scripts/content.py first." >&2; exit 1; }
done
version=$(sed -n '/^name = "wasm-bindgen"$/{n;s/version = "\(.*\)"/\1/p;}' Cargo.lock)
bindgen=${WASM_BINDGEN:-target/tools/bin/wasm-bindgen}
if ! "$bindgen" --version 2>/dev/null | grep -qx "wasm-bindgen $version"; then
  cargo install --quiet --locked --root target/tools "wasm-bindgen-cli@$version"
  bindgen=target/tools/bin/wasm-bindgen
fi
cargo build --locked --release --lib --target wasm32-unknown-unknown
mkdir -p dist/local
"$bindgen" --target web --no-typescript --out-dir dist/pkg \
  "${CARGO_TARGET_DIR:-target}/wasm32-unknown-unknown/release/gsync_pendulum.wasm"
cp web/index.html web/style.css web/player.js dist/
cp data/meshes.bin data/textures.bin dist/local/
cat > dist/_headers <<'HEADERS'
/local/*
  Cache-Control: public, max-age=0, must-revalidate
/pkg/*
  Cache-Control: public, max-age=0, must-revalidate
HEADERS
printf '%s\n' '<!doctype html><title>Not found</title><p>Not found.</p>' > dist/404.html
