#!/usr/bin/env bash
# Merge ZeroOS entries into the containers signature policy of the base image (docs/os/03, OS-25).
#
# Usage: merge-containers-policy.sh FRAGMENT POLICY [POLICY...]
#
# FRAGMENT maps registry scopes to policy requirements for the "docker" transport
# (containers-policy.json(5)). The POLICY paths are listed in containers/image's order of
# precedence; only the first one that exists is in effect, so the scopes are merged into that
# file in place, keeping every entry the base image already ships. Aurora and Fedora 45 ship
# no /etc/containers/policy.json: their policy is /usr/share/containers/policy.json. Writing a
# new /etc copy instead would freeze a snapshot of the vendor policy into mutable /etc.
# A scope that the base already defines differently is an error, so a base change is noticed
# instead of silently overwritten. Runs at image build time only. Shell and jq, not Python (OS-80).
set -euo pipefail

if (( $# < 2 )); then
    echo "usage: merge-containers-policy.sh FRAGMENT POLICY [POLICY...]" >&2
    exit 2
fi
fragment=$1
shift

policy=""
for candidate in "$@"; do
    if [[ -f "$candidate" ]]; then
        policy=$candidate
        break
    fi
done
if [[ -z "$policy" ]]; then
    echo "no containers policy found in: $*" >&2
    exit 1
fi

# Scopes the base already defines with different requirements.
conflicts=$(jq -r --slurpfile frag "$fragment" '
    (.transports.docker // {}) as $docker
    | $frag[0] | to_entries[]
    | select($docker[.key] != null and $docker[.key] != .value)
    | .key' "$policy")
if [[ -n "$conflicts" ]]; then
    while IFS= read -r scope; do
        echo "$policy: $scope already has a different policy" >&2
    done <<<"$conflicts"
    exit 1
fi

tmp="$policy.tmp"
jq --indent 4 --slurpfile frag "$fragment" \
    '.transports.docker = ((.transports.docker // {}) + $frag[0])' "$policy" > "$tmp"
chmod 0644 "$tmp"
mv -f "$tmp" "$policy"
jq -r 'keys[]' "$fragment" | while IFS= read -r scope; do
    echo "$policy: policy for $scope set"
done
