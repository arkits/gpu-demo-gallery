#!/bin/sh
set -eu
cd "$(dirname "$0")/.."
project=${1:-gsync-pendulum-port}
sh scripts/build-web.sh
big=$(find dist -type f -size +26214400c)
[ -z "$big" ] || { echo "Over the Pages file limit: $big" >&2; exit 1; }
git check-ignore -q dist/local/meshes.bin
wrangler() { npx --yes wrangler@4.168.0 "$@"; }
projects=$(wrangler pages project list)
if ! printf '%s\n' "$projects" | grep -Eq "[[:space:]]$project[[:space:]]"; then
  wrangler pages project create "$project" --production-branch main --force
fi
wrangler pages deploy dist --project-name "$project" --branch main
