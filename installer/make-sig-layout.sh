#!/usr/bin/env bash
# make-sig-layout.sh FULL SIG: copy of the OCI layout FULL (written by `cosign save`) without the
# image's layer blobs: index, manifests, configs and the signature's layers only. The installer
# verifies this small copy, since cosign reads the layout it verifies and the full payload (about
# 8 GiB) needs more memory than the installer has (V-IM75); see installer/zeroos.ks.in.
set -euo pipefail
full=$1; sig=$2
mkdir -p "$sig/blobs/sha256"
cp "$full/oci-layout" "$full/index.json" "$sig/"
blob() { cp "$full/blobs/sha256/${1#sha256:}" "$sig/blobs/sha256/"; }
while IFS=$'\t' read -r kind digest; do
  blob "$digest"
  m="$full/blobs/sha256/${digest#sha256:}"
  blob "$(jq -r '.config.digest' "$m")"
  if [[ "$kind" == dev.cosignproject.cosign/sigs ]]; then
    jq -r '.layers[].digest' "$m" | while read -r l; do blob "$l"; done
  fi
done < <(jq -r '.manifests[] | [.annotations.kind, .digest] | @tsv' "$full/index.json")
