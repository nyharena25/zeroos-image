#!/usr/bin/env bash
# Parse and sanity-check the configuration files of the image.
#
# Run from the repository root: ci/check-configs.sh
# Exit status 0 when every check passes, 1 otherwise. Shell, jq and yq, not Python (OS-80):
# jq reads JSON; yq (pinned container, below) reads YAML, TOML and XML.
set -euo pipefail

ROOT=$(cd "$(dirname "$0")/.." && pwd)
cd "$ROOT"
SYS=system_files
REGISTRY=ghcr.io/nyharena25/zeroos
KEY_PATH=/etc/pki/containers/zeroos-cosign.pub
# mikefarah/yq v4.54.3 (MIT), pinned by digest like the other containers of the justfile.
YQ_IMAGE=mikefarah/yq:4.54.3@sha256:7834187596ad56fd5a81436114e0b0b9dd54c91bb43946d1f7145b2be5f9c3d2

errors=0
fail() {
    echo "error: $*" >&2
    errors=$((errors + 1))
}

yq() {
    docker run --rm -i -v "$ROOT:/workdir:ro" -w /workdir "$YQ_IMAGE" "$@"
}

# Non-empty lines that are not comments.
content_lines() {
    grep -Ev '^[[:space:]]*([#;]|$)' "$1" || true
}

### Signature policy fragment (JSON) ###################################################
policy=build_files/containers-policy-zeroos.json
entry=$(jq -c --arg r "$REGISTRY" '.[$r][0] // {}' "$policy")
[[ $(jq -r '.type' <<<"$entry") == sigstoreSigned ]] || fail "policy: type is not sigstoreSigned"
[[ $(jq -r '.keyPath' <<<"$entry") == "$KEY_PATH" ]] || fail "policy: keyPath is not $KEY_PATH"
[[ $(jq -c '.signedIdentity' <<<"$entry") == '{"type":"matchRepository"}' ]] \
    || fail "policy: signedIdentity is not matchRepository"

### registries.d (YAML) #################################################################
attach=$(yq ".docker[\"$REGISTRY\"][\"use-sigstore-attachments\"]" "$SYS/etc/containers/registries.d/zeroos.yaml")
[[ "$attach" == true ]] || fail "registries.d: sigstore attachments off"

### Kernel arguments (TOML) ##############################################################
for toml in "$SYS"/usr/lib/bootc/kargs.d/*.toml; do
    [[ -e "$toml" ]] || continue
    ok=$(yq -p toml -o json '.' "$toml" | jq '(.kargs | type) == "array" and all(.kargs[]; type == "string")')
    [[ "$ok" == true ]] || fail "$(basename "$toml"): kargs is not a list of strings"
done

### firewalld zones (XML) ################################################################
for zone in "$SYS"/etc/firewalld/zones/*.xml; do
    [[ -e "$zone" ]] || continue
    root=$(yq -p xml -o json '.' "$zone" | jq -r '[keys[] | select(startswith("+") | not)] | join(",")')
    [[ "$root" == zone ]] || fail "$(basename "$zone"): root element is not <zone>"
done

### Line formats ##########################################################################
for preset in "$SYS"/usr/lib/systemd/system-preset/*.preset; do
    [[ -e "$preset" ]] || continue
    while IFS= read -r line; do
        [[ "$line" =~ ^(enable|disable)\ [^[:space:]]+$ ]] || fail "$(basename "$preset"): bad line '$line'"
    done < <(content_lines "$preset")
done
for conf in "$SYS"/usr/lib/sysctl.d/*.conf; do
    [[ -e "$conf" ]] || continue
    while IFS= read -r line; do
        [[ "$line" =~ ^[a-z0-9_.-]+\ =\ [^[:space:]]+$ ]] || fail "$(basename "$conf"): bad line '$line'"
    done < <(content_lines "$conf")
done
for conf in "$SYS"/usr/lib/modprobe.d/*.conf; do
    [[ -e "$conf" ]] || continue
    while IFS= read -r line; do
        [[ "$line" =~ ^install\ [a-z0-9_-]+\ /bin/false$ ]] || fail "$(basename "$conf"): bad line '$line'"
    done < <(content_lines "$conf")
done

### Scripts a Containerfile runs directly ##################################################
for script in build_files/build.sh build_files/merge-containers-policy.sh installer/build.sh; do
    [[ -x "$script" ]] || fail "$script is not executable (a Containerfile runs it directly)"
done

### Installer kickstart (OS-37) ############################################################
# Windows shares the laptop's disk, so the kickstart names the payload only and never carries
# storage commands (no disk wipe, no "first disk found"). First word of each top-level
# command, skipping %post/%pre/%packages bodies.
kickstart=installer/zeroos.ks.in
ks_commands=$(content_lines "$kickstart" | awk '
    { word = $1 }
    word == "%end" { in_section = 0; next }
    word ~ /^%/ && word != "%include" { in_section = 1; next }
    !in_section { print word }')
while IFS= read -r word; do
    [[ -n "$word" ]] && fail "$(basename "$kickstart"): storage command '$word' is not allowed (OS-37)"
done < <(grep -xE 'autopart|btrfs|clearpart|ignoredisk|logvol|part|partition|raid|reqpart|volgroup|zerombr' <<<"$ks_commands" | sort -u || true)
[[ $(grep -cx bootc <<<"$ks_commands" || true) -eq 1 ]] || fail "$(basename "$kickstart"): needs exactly one bootc line"
grep -q '@PAYLOAD_SOURCE@' "$kickstart" || fail "$(basename "$kickstart"): payload source placeholder missing"
yq '.' installer/iso.yaml > /dev/null || fail "iso.yaml: not valid YAML"

### Public signing key ######################################################################
first=$(head -n 1 cosign.pub)
[[ "$first" == PLACEHOLDER* || "$first" == "-----BEGIN PUBLIC KEY-----" ]] || fail "cosign.pub: neither placeholder nor PEM"
if grep -q 'PRIVATE KEY' cosign.pub; then fail "cosign.pub: contains a private key"; fi

### Unfilled placeholders ###################################################################
while IFS= read -r path; do
    fail "$path: unfilled <owner>"
done < <(grep -rl --fixed-strings '<owner>' Containerfile build_files "$SYS" 2>/dev/null || true)

echo "check-configs: $errors error(s)"
(( errors == 0 ))
