#!/bin/sh
# Packs the files the demo reads and writes the browser's download manifest.
#   scripts/pack.sh target/package/sled.xz
set -eu
cd "$(dirname "$0")/.."
data=${SLED_DATA:-data}
out=$1
dest=$(dirname "$out")
mkdir -p "$dest"
cargo run -q --release --example pack -- "$data" "$dest/data.pack"
xz -T0 -6 -c --check=crc32 "$dest/data.pack" > "$out.tmp"
cargo run -q --release --example pack -- "$data" "$out.tmp" verify
mv "$out.tmp" "$out"
rm "$dest/data.pack"
python3 scripts/pack_parts.py "$out"
ls -l "$out"
