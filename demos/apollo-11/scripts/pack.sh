#!/bin/sh
# Packs the pak files the demo reads, losslessly, in xz parts under the 25 MiB
# Pages limit: target/package/apollo-11-N.xz and apollo-11.parts. Needs xz and
# the installed demo in data/ (the folder holding Lunar/ and Engine/).
set -eu
cd "$(dirname "$0")/.."
packs=target/package/packs
pack() { cargo run -q --release --example pack -- "$@"; }
rm -rf "$packs"
pack "$packs"
pack "$packs" verify
i=0
for p in "$packs"/apollo-11-*.pack; do
  n=${p##*/apollo-11-}; n=${n%.pack}
  out=target/package/apollo-11-$n.xz
  prev=target/package/packs.prev/apollo-11-$n.pack
  if [ -f "$out" ] && cmp -s "$p" "$prev"; then :; else
    xz -T0 -9 -c --check=crc32 "$p" > "$out.tmp"
    mv "$out.tmp" "$out"
  fi
  i=$((i + 1))
done
# parts left over from a larger pack
n=$i
while [ -f "target/package/apollo-11-$n.xz" ]; do rm "target/package/apollo-11-$n.xz"; n=$((n + 1)); done
echo $i > target/package/apollo-11.parts
rm -rf target/package/packs.prev
mv "$packs" target/package/packs.prev
big=$(find target/package -maxdepth 1 -name '*.xz' -size +26214400c)
[ -z "$big" ] || { echo "over the 25 MiB Pages limit: $big" >&2; exit 1; }
du -sh target/package/*.xz | tail -1; echo "$i parts"
