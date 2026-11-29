#!/bin/sh
# Packs the demo's resources losslessly in parts for the 25 MiB Pages limit.
# Needs xz.
set -eu
cd "$(dirname "$0")/.."
data=${STONE_GIANT_DATA:-data}
mkdir -p target/package/packs
pack() { cargo run -q --release --example pack -- "$@"; }
rm -f target/package/packs/*.pack
pack "$data" target/package/packs
i=0
for p in target/package/packs/stone-giant-*.pack; do
  out=target/package/stone-giant-$i.xz
  if [ -f "$out" ] && [ "$out" -nt examples/pack.rs ] && [ -z "$(find -L "$data/bundle" -newer "$out" -type f | head -1)" ] && cmp -s "$p" "target/package/packs.prev/$(basename "$p")" 2>/dev/null; then :; else
    xz -T0 -9 -c --check=crc32 "$p" > "$out.tmp"
    mv "$out.tmp" "$out"
  fi
  i=$((i + 1))
done
pack "$data" target/package/packs verify
rm -f target/package/stone-giant-$i.xz target/package/stone-giant-$((i + 1)).xz
echo $i > target/package/stone-giant.parts
rm -rf target/package/packs.prev
mv target/package/packs target/package/packs.prev
big=$(find target/package -maxdepth 1 -name '*.xz' -size +26214400c)
[ -z "$big" ] || { echo "over the 25 MiB Pages limit: $big" >&2; exit 1; }
ls -l target/package/
