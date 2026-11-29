#!/bin/sh
# Packs the user's demo files losslessly in parts for the 25 MiB Pages limit.
# Needs xz.
set -eu
cd "$(dirname "$0")/.."
data=${CASCADES_DATA:-data}
mkdir -p target/package/packs
pack() { cargo run -q --release --example pack -- "$@"; }
rm -f target/package/packs/*.pack
pack "$data" target/package/packs
i=0
for p in target/package/packs/cascades-*.pack; do
  out=target/package/cascades-$i.xz
  if [ -f "$out" ] && [ "$out" -nt src/data.rs ] && [ "$out" -nt src/files.rs ] && [ -z "$(find -L "$data" -newer "$out" -type f | head -1)" ]; then :; else
    xz -T0 -9e -c --check=crc32 "$p" > "$out.tmp"
    mv "$out.tmp" "$out"
  fi
  i=$((i + 1))
done
pack "$data" target/package/packs verify
rm -f target/package/cascades-$i.xz target/package/cascades-$((i + 1)).xz
echo $i > target/package/cascades.parts
rm -r target/package/packs
ls -l target/package/
