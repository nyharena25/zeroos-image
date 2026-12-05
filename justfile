# One command for every check of zeroos-image (OS-102); the CI lint job calls the same targets.
set shell := ["bash", "-euo", "pipefail", "-c"]

# Base commit for the checks that compare with it; CI passes the pull request's base.
base := env("BASE", "origin/main")

# Run every check, in order; stops at the first failure.
check: actionlint hadolint shellcheck configs ci-test kickstart tools diff-check files secrets

# GitHub workflows (actionlint, pinned container).
actionlint:
    docker run --rm -v "$PWD:/repo" -w /repo rhysd/actionlint:1.7.12@sha256:b1934ee5f1c509618f2508e6eb47ee0d3520686341fec936f3b79331f9315667 -color

# Containerfiles (hadolint, pinned container).
hadolint:
    for f in Containerfile installer/Containerfile; do echo "== $f"; docker run --rm -i hadolint/hadolint:v2.15.1@sha256:32dac94127fd60b7b7e3fbfc65e1383b9b5e25c9bfd7b8536de7a539fe68a12d < "$f"; done

# Shell scripts (ShellCheck, pinned container).
shellcheck:
    docker run --rm -v "$PWD:/mnt" koalaman/shellcheck:v0.11.0@sha256:61862eba1fcf09a484ebcc6feea46f1782532571a34ed51fedf90dd25f925a8d build_files/build.sh build_files/install-shell.sh build_files/build-qml-modules.sh build_files/merge-containers-policy.sh installer/build.sh installer/make-sig-layout.sh ci/check-files.sh ci/check-configs.sh ci/track-base.sh ci/prune-images.sh ci/fetch-shell.sh tests/smoke.sh tests/ci/run.sh

# Configuration files (jq, and yq in a pinned container; OS-80).
configs:
    ci/check-configs.sh

# Offline tests of the CI scripts: the tracking rule (V-IM82) and the prune selection (V-IM81).
ci-test:
    tests/ci/run.sh

# Smoke checks, step 1, on a built image (default: the local `just build` result).
smoke image="localhost/zeroos:dev":
    tests/smoke.sh {{image}}

# Rust tools under tools/ (OS-79): rustfmt, clippy with warnings as errors, tests, the
# documentation gate (missing_docs denied, rustdoc warnings fail) and cargo-deny licences.
# Each tool pins its toolchain in rust-toolchain.toml (OS-95).
tools:
    for d in tools/*/; do echo "== $d"; (cd "$d" && cargo fmt --check && cargo clippy --all-targets --locked -- -D warnings && cargo test --locked && RUSTDOCFLAGS="-D warnings" cargo doc --no-deps --locked && cargo deny check licenses); done

# Installer kickstart, Fedora 45 syntax (pykickstart via pipx).
kickstart:
    ks=$(mktemp); zeros=0000000000000000000000000000000000000000000000000000000000000000; sed -e "s|@PAYLOAD_SOURCE@|ghcr.io/nyharena25/zeroos@sha256:$zeros|" -e "s|@PAYLOAD_TARGET@|ghcr.io/nyharena25/zeroos:testing|" installer/zeroos.ks.in > "$ks"; pipx run --spec pykickstart==3.77 ksvalidator -v F45 "$ks"; rm -f "$ks"

# Trailing spaces and conflict markers since the base commit (OS-99).
diff-check:
    git diff --check {{base}}

# Forbidden files since the base commit (OS-98).
files:
    ci/check-files.sh {{base}}

# Secrets in the commits since the base commit (OS-98).
secrets:
    gitleaks git --config .gitleaks.toml --log-opts="{{base}}..HEAD" .

# Build the laptop stage locally (pulls the 5.2 GiB base image).
build:
    src=$(mktemp -d); trap 'rm -rf "$src"' EXIT; ci/fetch-shell.sh "${SHELL_REPO:-../zeroos-shell}" "$src/zeroos-shell"; podman build --build-context shell="$src/zeroos-shell" --target laptop -t localhost/zeroos:dev .
