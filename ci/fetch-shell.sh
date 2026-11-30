#!/usr/bin/env bash
# Puts zeroos-shell at the commit pinned in shell.ref into a folder, for the image build's named
# build context `shell` (OS-185, recipe "Shell install").
#
# Usage: ci/fetch-shell.sh SOURCE DEST
#   SOURCE  a clone URL (CI: https://github.com/nyharena25/zeroos-shell.git) or a local checkout
#           (just build: ../zeroos-shell)
#   DEST    an empty or missing folder
# Fails unless DEST ends up exactly at the pinned commit.
set -euo pipefail

src=${1:?usage: ci/fetch-shell.sh SOURCE DEST}
dest=${2:?usage: ci/fetch-shell.sh SOURCE DEST}
ref=$(tr -d '[:space:]' < shell.ref)
if [[ ! "$ref" =~ ^[0-9a-f]{40}$ ]]; then
    echo "shell.ref must hold a full 40-character commit hash, got '$ref'" >&2
    exit 1
fi

git clone --quiet --no-checkout "$src" "$dest"
git -C "$dest" -c advice.detachedHead=false checkout --quiet "$ref"
head=$(git -C "$dest" rev-parse HEAD)
if [[ "$head" != "$ref" ]]; then
    echo "zeroos-shell is at $head, not the pinned $ref" >&2
    exit 1
fi
echo "zeroos-shell at $ref in $dest"
