#!/bin/sh
# Moves a port that still sits beside this repository (../NAME, with its own
# .git) into demos/NAME: merges the commits it gained since it was imported,
# keeps its old .git in ../_standalone-git, moves the folder (with its
# git-ignored data/ and target/) and stops hiding demos/NAME.
#   scripts/absorb.sh NAME...
set -eu
cd "$(dirname "$0")/.."
old=../_standalone-git
for name in "$@"; do
  src=../$name
  [ -d "$src/.git" ] || { echo "$name: no $src/.git" >&2; exit 1; }
  status=$(git -C "$src" status --porcelain)
  [ -z "$status" ] || {
    echo "$name: commit its changes first" >&2; exit 1; }
  [ ! -e "demos/$name" ] || { echo "$name: demos/$name already exists" >&2; exit 1; }
  [ ! -e "$old/$name.git" ] || { echo "$name: $old/$name.git already exists" >&2; exit 1; }
  git fetch -q "$src" main:refs/import/"$name" --force
  if ! git merge-base --is-ancestor refs/import/"$name" HEAD; then
    git merge -q --no-edit -X subtree="demos/$name/" refs/import/"$name" \
      -m "Merge later commits of $name from its own repository"
  fi
  [ ! -e "demos/$name" ] || { echo "$name: merge populated demos/$name" >&2; exit 1; }
  mkdir -p "$old" demos
  mv "$src" "demos/$name"
  if ! mv "demos/$name/.git" "$old/$name.git"; then
    mv "demos/$name" "$src"
    exit 1
  fi
  if [ "$(git config --bool core.sparseCheckout)" = true ]; then
    patterns=$(git sparse-checkout list)
    patterns=$(printf '%s\n' "$patterns" | grep -Fxv "!/demos/$name/" || true)
    if printf '%s\n' "$patterns" | grep -q '^!'; then
      printf '%s\n' "$patterns" | git sparse-checkout set --no-cone --stdin
    else
      git sparse-checkout disable
    fi
  fi
  status=$(git status --porcelain -- "demos/$name")
  [ -z "$status" ] || {
    echo "$name: moved, but demos/$name differs from the merged tree:" >&2
    printf '%s\n' "$status" >&2; exit 1; }
  echo "$name: now demos/$name"
done
