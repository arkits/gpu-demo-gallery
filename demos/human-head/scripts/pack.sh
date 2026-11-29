#!/bin/sh
# Packs the files the demo reads and the music, and writes the browser's download
# manifest. Needs the demo in data/ (or HUMAN_HEAD_DATA) with asm/ from tools/hh_compile.py.
#   scripts/pack.sh target/package/human-head.xz
set -eu
cd "$(dirname "$0")/.."
data=${HUMAN_HEAD_DATA:-data}
out=$1
dest=$(dirname "$out")
manifest=$dest/assets.json
if [ -f "$out" ] && [ -f "$manifest" ] &&
   [ -z "$(find -L crates scripts/pack.sh "$data/" -newer "$out" -type f | head -1)" ]; then exit 0; fi
mkdir -p target/package "$dest"
cp "$data/audio/background.mp3" "$dest/background.mp3"
cargo run -q --release --example pack -- "$data" target/package/data.pack
xz -T0 -6 -c --check=crc32 target/package/data.pack > "$out.tmp"
cargo run -q --release --example pack -- "$data" "$out.tmp" verify
mv "$out.tmp" "$out"
rm target/package/data.pack
python3 scripts/pack_parts.py "$out"
ls -l "$out"
