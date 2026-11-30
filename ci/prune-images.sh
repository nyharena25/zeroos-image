#!/usr/bin/env bash
# Prunes old versions of the ZeroOS image package in GHCR (CI design version 2, OS-184).
#
# Keeps the newest KEEP image digests and every digest tagged `stable` or `testing`; deletes the
# other image versions and the cosign signature and attestation tags (sha256-<hex>.sig, .att) of
# the digests it deletes only, so no kept image loses its signature.
#
# Usage: ci/prune-images.sh [--apply]      (without --apply: dry run, prints what it would delete)
# Environment: OWNER (default nyharena25), PACKAGE (default zeroos), KEEP (default 14);
#   VERSIONS_JSON, a file holding the API listing, replaces the network read (tests, V-IM81).
set -euo pipefail

owner=${OWNER:-nyharena25}
package=${PACKAGE:-zeroos}
keep=${KEEP:-14}
apply=false
[[ "${1:-}" == "--apply" ]] && apply=true

if [[ -n "${VERSIONS_JSON:-}" ]]; then
    versions=$(<"$VERSIONS_JSON")
else
    versions=$(gh api --paginate "/users/$owner/packages/container/$package/versions" | jq -s 'add')
fi

# The ids to delete, one per line: old image versions, then their .sig and .att versions.
ids=$(jq -r --argjson keep "$keep" '
    def tags: (.metadata.container.tags // []);
    def is_sig: any(tags[]; test("^sha256-[0-9a-f]{64}\\.(sig|att)$"));
    def hex: ltrimstr("sha256:");
    . as $all
    | [ $all[] | select(is_sig | not) ] | sort_by(.created_at) | reverse
    | . as $images
    | ($images[:$keep] + [ $images[] | select(any(tags[]; . == "stable" or . == "testing")) ])
    | map(.name) | unique
    | . as $kept
    | [ $images[] | select(.name as $n | $kept | index($n) | not) ]
    | . as $drop
    | ($drop | map(.name | hex)) as $drop_hex
    | ($drop | map(.id))
      + [ $all[] | select(is_sig)
                 | select(any(tags[]; (split(".")[0] | ltrimstr("sha256-")) as $h | $drop_hex | index($h)))
                 | .id ]
    | .[]' <<<"$versions")

if [[ -z "$ids" ]]; then
    echo "prune: nothing to delete (keep $keep)"
    exit 0
fi
count=$(wc -l <<<"$ids")
if ! $apply; then
    echo "prune: dry run, would delete $count version(s):"
    echo "$ids"
    exit 0
fi
while IFS= read -r id; do
    gh api -X DELETE "/users/$owner/packages/container/$package/versions/$id" > /dev/null
    echo "prune: deleted version $id"
done <<<"$ids"
