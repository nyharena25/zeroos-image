#!/usr/bin/env bash
# Offline tests of the CI scripts (CI design version 2, OS-184): the tracking rule (V-IM82) and
# the prune selection (V-IM81, selection part; the delete rights are checked in CI).
# Usage: tests/ci/run.sh   (from the repository root). Exit 0 when every test passes.
set -euo pipefail

root=$(pwd)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
failures=0
expect() {
    local name=$1 want=$2 got=$3
    if [[ "$got" == "$want" ]]; then
        echo "PASS  $name"
    else
        echo "FAIL  $name: want [$want], got [$got]"
        failures=$((failures + 1))
    fi
}

### Tracking rule ##################################################################
d1=sha256:$(printf '1%.0s' {1..64})
d2=sha256:$(printf '2%.0s' {1..64})
cat > "$work/eol.json" <<'EOF'
{"releases":[{"moniker":"mainline","version":"7.4-rc3","iseol":false},
 {"moniker":"stable","version":"7.3.5","iseol":false},
 {"moniker":"stable","version":"7.2.15","iseol":true},
 {"moniker":"longterm","version":"6.18.64","iseol":false}]}
EOF
cat > "$work/ok.json" <<'EOF'
{"releases":[{"moniker":"stable","version":"7.3.5","iseol":false},
 {"moniker":"stable","version":"7.2.16","iseol":false}]}
EOF
cat > "$work/unlisted.json" <<'EOF'
{"releases":[{"moniker":"stable","version":"7.3.5","iseol":false}]}
EOF
printf '# Pinned by ci/track-base.sh on 2026-11-22: tag latest, kernel 7.3.4.\nFROM ghcr.io/ublue-os/aurora-dx-nvidia-open:latest@%s AS laptop\n' "$d2" > "$work/Containerfile"

run_rule() {
    RELEASES_JSON=$1 STABLE_KERNEL=7.2.11-300.fc45.x86_64 STABLE_DIGEST=$d1 \
        LATEST_KERNEL=7.3.4-300.fc45.x86_64 LATEST_DIGEST=$d2 \
        bash "$root/ci/track-base.sh" "$work/Containerfile"
}

out=$(run_rule "$work/eol.json")
expect "end-of-life stable branch picks latest" "tag=latest" "$(grep '^tag=' <<<"$out")"
expect "same digest leaves the Containerfile unchanged" "changed=false" "$(grep '^changed=' <<<"$out")"

out=$(run_rule "$work/unlisted.json")
expect "a branch kernel.org no longer lists counts as end-of-life" "tag=latest" "$(grep '^tag=' <<<"$out")"

out=$(run_rule "$work/ok.json")
expect "supported stable branch picks stable" "tag=stable" "$(grep '^tag=' <<<"$out")"
expect "a new digest rewrites the Containerfile" "changed=true" "$(grep '^changed=' <<<"$out")"
expect "FROM line rewritten" "FROM ghcr.io/ublue-os/aurora-dx-nvidia-open:stable@$d1 AS laptop" \
    "$(grep '^FROM' "$work/Containerfile")"
expect "pin comment rewritten" "1" "$(grep -c '^# Pinned by ci/track-base.sh on .*: tag stable, kernel 7.2.11' "$work/Containerfile")"

### Prune selection ################################################################
# Five image digests (a newest … e oldest); stable on d, testing on a; keep 2.
# Kept: a, b (newest two), d (stable). Dropped: c, e and their .sig/.att.
hex() { printf "%.0s$1" {1..64}; }
cat > "$work/versions.json" <<EOF
[
 {"id":1,"name":"sha256:$(hex a)","created_at":"2026-11-30T05:00:00Z","metadata":{"container":{"tags":["testing"]}}},
 {"id":2,"name":"sha256:$(hex b)","created_at":"2026-11-29T05:00:00Z","metadata":{"container":{"tags":[]}}},
 {"id":3,"name":"sha256:$(hex c)","created_at":"2026-11-28T05:00:00Z","metadata":{"container":{"tags":[]}}},
 {"id":4,"name":"sha256:$(hex d)","created_at":"2026-11-27T05:00:00Z","metadata":{"container":{"tags":["stable"]}}},
 {"id":5,"name":"sha256:$(hex e)","created_at":"2026-11-26T05:00:00Z","metadata":{"container":{"tags":[]}}},
 {"id":11,"name":"sha256:$(hex f)","created_at":"2026-11-30T05:01:00Z","metadata":{"container":{"tags":["sha256-$(hex a).sig"]}}},
 {"id":13,"name":"sha256:$(hex 1)","created_at":"2026-11-28T05:01:00Z","metadata":{"container":{"tags":["sha256-$(hex c).sig"]}}},
 {"id":14,"name":"sha256:$(hex 2)","created_at":"2026-11-27T05:01:00Z","metadata":{"container":{"tags":["sha256-$(hex d).sig"]}}},
 {"id":15,"name":"sha256:$(hex 3)","created_at":"2026-11-26T05:01:00Z","metadata":{"container":{"tags":["sha256-$(hex e).att"]}}}
]
EOF
out=$(VERSIONS_JSON="$work/versions.json" KEEP=2 bash "$root/ci/prune-images.sh")
ids=$(sed -n '2,$p' <<<"$out" | sort -n | tr '\n' ' ')
expect "prune drops old digests and only their signatures" "3 5 13 15 " "$ids"
out=$(VERSIONS_JSON="$work/versions.json" KEEP=14 bash "$root/ci/prune-images.sh")
expect "nothing to prune under the keep count" "prune: nothing to delete (keep 14)" "$out"

echo "ci tests: $failures failure(s)"
[[ $failures -eq 0 ]]
