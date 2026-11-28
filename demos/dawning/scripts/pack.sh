#!/bin/sh
# Packs the user's demo files losslessly: scripts/pack.sh OUT.xz, with the music inside as
# Dawning.ras holds it, in parts of at most 24 MiB for Cloudflare Pages beside it, and
# assets.json naming them. Needs xz.
set -eu
cd "$(dirname "$0")/.."
data=${DAWNING_DATA:-data}
out=$1
dest=$(dirname "$out")
manifest=$dest/assets.json
if [ -f "$out" ] && [ -f "$manifest" ] &&
   [ -z "$(find -L src scripts/pack.sh scripts/pack_parts.py "$data" -newer "$out" -type f | head -1)" ]; then exit 0; fi
mkdir -p target/package "$dest"
rm -f "$dest"/*.flac "$dest"/*.part
# The music, cleofin1-6s.wav, stays inside the pack as Dawning.ras holds it (ADPCM).
cargo run -q --release --example pack -- "$data" target/package/data.pack
xz -T0 -9 -c --check=crc32 target/package/data.pack > "$out.tmp"
cargo run -q --release --example pack -- "$data" "$out.tmp" verify
mv "$out.tmp" "$out"
rm target/package/data.pack
python3 scripts/pack_parts.py "$out"
ls -l "$dest"
