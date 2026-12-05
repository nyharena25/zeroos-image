# ZeroOS image recipe (docs/os/03). Stages:
#   ctx     build-only files, bind-mounted into RUN steps and never part of an image
#   tools   builds the ZeroOS Rust tools (tools/*); only their binaries reach the image
#   laptop  the desktop image for the laptop (x86_64)
# TODO(OS-28): add a zero-common stage shared by laptop and a twin stage
#   (FROM quay.io/fedora/fedora-bootc), both built for x86_64 and aarch64 (docs/os/11).

FROM scratch AS ctx
COPY build_files /
COPY system_files /system_files
COPY cosign.pub /cosign.pub

# Rust tools (OS-79). rust:1.100-slim (Debian 13) pinned by digest; rustup installs the exact
# toolchain of each tool's rust-toolchain.toml (1.100.1, OS-95). --locked builds from the
# committed Cargo.lock. The binaries link only glibc, which Fedora 45 provides.
FROM docker.io/library/rust:1.100-slim@sha256:24516ae4487ab804e3db145c93f7240e58e225587ab9b7c62ea31a218727bf67 AS tools
COPY tools/zeroos-kconfig-check /src/zeroos-kconfig-check
WORKDIR /src/zeroos-kconfig-check
RUN cargo build --release --locked
COPY tools/zeroos-health /src/zeroos-health
WORKDIR /src/zeroos-health
RUN cargo build --release --locked
COPY tools/zeroos-postinstall /src/zeroos-postinstall
WORKDIR /src/zeroos-postinstall
RUN cargo build --release --locked
# The Rust services of zeroos-shell (OS-185), from the commit in shell.ref, with their own pinned
# toolchain; build_files/install-shell.sh copies the binaries.
# hadolint ignore=DL3022
COPY --from=shell helpers/zeroos-gpu-status /src/zeroos-gpu-status
WORKDIR /src/zeroos-gpu-status
RUN cargo build --release --locked
# hadolint ignore=DL3022
COPY --from=shell krunner /src/zeroos-krunner-zeroai
WORKDIR /src/zeroos-krunner-zeroai
RUN cargo build --release --locked
# hadolint ignore=DL3022
COPY --from=shell tools/zeroos-gen /src/zeroos-gen
WORKDIR /src/zeroos-gen
RUN cargo build --release --locked

# Base (OS-01): Aurora-DX nvidia-open, pinned by digest; its kernel is never replaced (OS-02).
# Tracking rule (OS-03, docs/os/02): build from `stable` unless its kernel branch is end-of-life
# and `latest` carries a supported one. The daily track-base workflow (ci/track-base.sh, OS-183)
# applies it and opens a pull request that rewrites the two lines below.
# Pinned by ci/track-base.sh on 2026-12-01: tag stable, kernel 7.3.4-300.fc45.x86_64.
FROM ghcr.io/ublue-os/aurora-dx-nvidia-open:stable@sha256:55a4657b3072c7f2a9db248ad700e98217a2f33d00e35c0b1c4b4314f5432e9c AS laptop

LABEL org.opencontainers.image.title="ZeroOS" \
      org.opencontainers.image.description="Personal bootc image for one laptop, derived from Aurora-DX nvidia-open" \
      org.opencontainers.image.source="https://github.com/nyharena25/zeroos-image" \
      org.opencontainers.image.licenses="Apache-2.0"

# Configuration files, packages, signature policy, telemetry and the firewall default zone,
# in the order of docs/os/03's sketch: see build_files/build.sh.
RUN --mount=type=bind,from=ctx,source=/,target=/ctx \
    --mount=type=cache,dst=/var/cache \
    --mount=type=cache,dst=/var/log \
    --mount=type=tmpfs,dst=/tmp \
    /ctx/build.sh

# The compiled QML module org.zeroos.files (zeroos-files.md), built against the base's own Qt and
# KDE Frameworks; its build packages are removed in the same step.
RUN --mount=type=bind,from=ctx,source=/,target=/ctx \
    --mount=type=bind,from=shell,source=/,target=/shell \
    --mount=type=cache,dst=/var/cache \
    --mount=type=cache,dst=/var/log \
    --mount=type=tmpfs,dst=/tmp \
    /ctx/build-qml-modules.sh /shell
# zeroos-shell (OS-185): every aligned component, listed by name in build_files/install-shell.sh,
# from the build context `shell` (zeroos-shell at the commit in shell.ref; ci/fetch-shell.sh, `just
# build` and CI pass it) and the Rust services built in the tools stage. /etc/xdg/kdeglobals
# (system_files) names the look-and-feel org.zeroos.desktop as the default.
RUN --mount=type=bind,from=ctx,source=/,target=/ctx \
    --mount=type=bind,from=shell,source=/,target=/shell \
    --mount=type=bind,from=tools,source=/src,target=/tools \
    /ctx/install-shell.sh /shell /tools

# zeroos-kconfig-check (OS-87): checks the running kernel's options; run by the CI smoke test.
COPY --from=tools /src/zeroos-kconfig-check/target/release/zeroos-kconfig-check /usr/libexec/zeroos/zeroos-kconfig-check
# zeroos-health (OS-182): its units, system user and /run/zeroos come from system_files.
COPY --from=tools /src/zeroos-health/target/release/zeroos-health /usr/libexec/zeroos/zeroos-health

# zeroos-postinstall (OS-129, OS-191): run once by the owner after the first boot; no unit runs it.
COPY --from=tools /src/zeroos-postinstall/target/release/zeroos-postinstall /usr/bin/zeroos-postinstall
RUN bootc container lint
