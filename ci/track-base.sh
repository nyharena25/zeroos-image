#!/usr/bin/env bash
# Kernel tracking rule for the base image (OS-03, docs/os/02; CI design version 2, OS-184).
#
# Reads the kernel of Aurora-DX nvidia-open's `stable` and `latest` tags (label `ostree.linux`),
# compares their branches with kernel.org's releases.json, picks the tag the rule selects:
#   `stable`, unless its kernel branch is end-of-life and `latest` carries a supported one,
# and rewrites the Containerfile's `FROM … AS laptop` line when that tag's digest differs.
# A branch is end-of-life when kernel.org marks it so or no longer lists it.
#
# Usage: ci/track-base.sh [CONTAINERFILE]
# Prints `changed=true|false`, `tag=…`, `digest=…`, `kernel=…` (also to $GITHUB_OUTPUT if set).
# For tests (V-IM82), these variables replace the network reads:
#   RELEASES_JSON   path of a releases.json file
#   STABLE_KERNEL, STABLE_DIGEST, LATEST_KERNEL, LATEST_DIGEST
# Shell, jq and skopeo, not Python (OS-80).
set -euo pipefail

containerfile=${1:-Containerfile}
repo=ghcr.io/ublue-os/aurora-dx-nvidia-open

# inspect TAG -> "<digest> <kernel>"
inspect() {
    local tag=$1 json
    json=$(skopeo inspect --no-tags "docker://$repo:$tag")
    jq -r '.Digest + " " + (.Labels["ostree.linux"] // "")' <<<"$json"
}

# shellcheck disable=SC2153 # STABLE_DIGEST and the LATEST_* inputs come from the environment (tests)
if [[ -n "${STABLE_KERNEL:-}" ]]; then
    stable_digest=$STABLE_DIGEST stable_kernel=$STABLE_KERNEL
    latest_digest=$LATEST_DIGEST latest_kernel=$LATEST_KERNEL
else
    read -r stable_digest stable_kernel < <(inspect stable)
    read -r latest_digest latest_kernel < <(inspect latest)
fi

if [[ -n "${RELEASES_JSON:-}" ]]; then
    releases=$(<"$RELEASES_JSON")
else
    releases=$(curl --proto '=https' --tlsv1.2 -fsSL https://www.kernel.org/releases.json)
fi

# branch 7.3.4-300.fc45.x86_64 -> 7.3
branch() { sed -E 's/^([0-9]+\.[0-9]+).*/\1/' <<<"$1"; }

# supported BRANCH -> exit 0 when kernel.org lists the branch and does not mark it end-of-life
supported() {
    jq -e --arg b "$1" '
        any(.releases[]; (.version | startswith($b + ".") or . == $b or startswith($b + "-"))
                         and (.iseol | not))' <<<"$releases" > /dev/null
}

sb=$(branch "$stable_kernel")
lb=$(branch "$latest_kernel")
if supported "$sb"; then
    tag=stable digest=$stable_digest kernel=$stable_kernel
elif supported "$lb"; then
    tag=latest digest=$latest_digest kernel=$latest_kernel
else
    echo "warning: neither stable ($sb) nor latest ($lb) carries a supported kernel branch; keeping stable" >&2
    tag=stable digest=$stable_digest kernel=$stable_kernel
fi

if [[ ! "$digest" =~ ^sha256:[0-9a-f]{64}$ ]]; then
    echo "error: no valid digest for $repo:$tag: '$digest'" >&2
    exit 1
fi

new_from="FROM $repo:$tag@$digest AS laptop"
old_from=$(grep -E '^FROM .* AS laptop$' "$containerfile")
changed=false
if [[ "$old_from" != "$new_from" ]]; then
    changed=true
    tmp=$(mktemp)
    awk -v new="$new_from" -v note="# Pinned by ci/track-base.sh on $(date -u +%Y-%m-%d): tag $tag, kernel $kernel." '
        /^# Pinned by ci\/track-base\.sh/ { print note; next }
        /^FROM .* AS laptop$/ { print new; next }
        { print }' "$containerfile" > "$tmp"
    cat "$tmp" > "$containerfile"
    rm -f "$tmp"
fi

out=$(printf 'changed=%s\ntag=%s\ndigest=%s\nkernel=%s\n' "$changed" "$tag" "$digest" "$kernel")
echo "$out"
if [[ -n "${GITHUB_OUTPUT:-}" ]]; then
    echo "$out" >> "$GITHUB_OUTPUT"
fi
