#!/bin/sh
# Deploys the browser version with the bundled content to Cloudflare Pages.
# Needs `npx wrangler login` once, or CLOUDFLARE_API_TOKEN.
set -eu
cd "$(dirname "$0")/.."
project=${1:-design-garage-port}
sh scripts/build-web.sh
[ -f dist/local/assets.json ] || sh scripts/content.sh
printf '%s\n' '<!doctype html><title>Not found</title><p>Not found.</p>' > dist/404.html
cat > dist/_headers <<'H'
/local/*
  Cache-Control: public, max-age=604800
/local/assets.json
  Cache-Control: public, max-age=0, must-revalidate
/pkg/*
  Cache-Control: public, max-age=0, must-revalidate
H
big=$(find dist -type f -size +26214400c)
[ -z "$big" ] || { echo "Over the Pages file limit: $big" >&2; exit 1; }
git check-ignore -q dist/local/assets.json || { echo "refusing: dist/local is not git-ignored" >&2; exit 1; }
wrangler() { npx --yes wrangler@4.168.0 "$@"; }
if ! wrangler pages project list | grep -Eq "[[:space:]]$project[[:space:]]"; then
  wrangler pages project create "$project" --production-branch main --force
fi
wrangler pages deploy dist --project-name "$project" --branch main --commit-dirty=true
