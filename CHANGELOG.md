# Changelog

User-visible changes to the ZeroOS image, newest first. Decision rows (OS-xx) are in the design
repository, `../ZeroOS/docs/os/13-decisions.md`.

## Unreleased

### Fixed

- Btrfs compression (`zstd:1`) is now active: `zeroos-btrfs-options.service` remounts `/var/home`
  once the subvolumes exist, because the root's first mount had no compression and the
  subvolumes' fstab option was ignored (VM, V-10). `snapper-cleanup.timer` is enabled, so the
  24/7/4 snapshot limits are applied (V-11).
- Installer: ZeroOS's bootloader stays on ZeroOS's own EFI partition. bootupd installed shim and
  GRUB on the disk's first ESP (Windows') and replaced its fallback loader; the kickstart now
  moves them to the ESP mounted at `/boot/efi` and restores the other ESPs from a snapshot (V-38).
- `zeroos-postinstall` reads the LUKS tokens from `cryptsetup luksDump --dump-json-metadata`:
  cryptsetup 2.8 prints every token after the first `systemd-tpm2` one on stderr, so a re-run
  did not see the recovery key and offered to enrol another (VM install, V-IM83).
- The unit states of `10-zeroos.preset` are applied in the image: an Anaconda bootc install has
  no first boot for systemd, so rootful Docker and Podman sockets stayed enabled and the
  `zeroos-health` timers disabled (found by the VM install, V-IM03).
- Offline installer: the `%pre` signature check verifies a copy of the payload layout without the
  image's layers, so it no longer runs out of memory in a 4 GiB installer (V-IM75).
- Installer ISO CI job (`Build installer ISO`) now runs on `ubuntu-22.04` (kernel `6.8`) using
  Docker BuildKit and `image-builder-cli`'s own Podman as a temporary workaround for
  `osbuild/osbuild#2579` on kernel `7.0`.
- Installer build installs `pykickstart` so `ksvalidator` validates the kickstart (PR #19).

### Added

- The rest of the shell at `zeroos-shell` `cf27a17`: theme version 2 (Carbon, Light, Nord,
  Violet with their Aurorae decorations), the theme switcher, dock, Today, Control Center,
  overview and spacedesk plasmoids, the Spaces shortcut and notification defaults, the compiled
  `org.zeroos.files` QML module, and `zeroos-gen` (OS-223 to OS-232, OS-237, OS-256).
- Offline installer (OS-129): the ISO embeds the signed image saved by `cosign save`, checks its
  signature with the ZeroOS key in the kickstart's `%pre`, and installs it from
  `oci:/usr/lib/zeroos/payload:zeroos`, so the install needs no network.
- `zeroos-postinstall` (`tools/zeroos-postinstall/`, OS-129, design version 1 approved by
  OS-191): the post-install CLI that creates the six Btrfs subvolumes of docs/os/04 plus a
  per-user `.cache` subvolume, appends their `/etc/fstab` block, configures snapper for `home`,
  and walks the owner through firmware/MOK readiness, TPM2 + PIN, recovery key and the offline
  LUKS header backup. `--check`, `--dry-run`, `--subvolumes-only`. Installed as
  `/usr/bin/zeroos-postinstall`.
- Aligned `zeroos-shell` desktop components (theme, panels, Spaces, layouts, `zeroos-gpu-status`,
  `zeroos-krunner-zeroai`) installed at the commit pinned in `shell.ref` (`6bf1336`, PRs #8, #9,
  #17; OS-185).
- CI v2 pipeline (PRs #7, #10–#14, #16; OS-183, OS-184, OS-190): Aurora kernel tracking rule
  (`track-base.yml`), container smoke tests (`tests/smoke.sh`), Trivy critical-fixable
  vulnerability gate (`ci/trivyignore`), signed compact package-only SPDX SBOM and build
  provenance attestations (`--tlog-upload=false`), `testing` → `stable` promotion, digest pruning
  (keep 14), and real `cosign.pub`.
- Rootful Podman (`podman.socket`, `podman-auto-update.timer`) disabled in `10-zeroos.preset`
  alongside Docker, with commented `zeroos-backup` timer lines staged for P3 (PR #3; OS-121).
- Image packages of docs/os/09 layer 1: gcc, clang, llvm, cmake, ninja-build, meson, gdb, git,
  git-lfs, gh, just, jq, ripgrep, TeX Live (scheme-medium), latexmk, hunspell-fr, hunspell-en,
  snapper, pam-u2f, tpm2-tss, restic (names checked against Fedora 45 in the base, V-32).
- Pandoc 3.14 from its upstream static release, pinned by SHA-256, because Fedora 45 has no
  `pandoc` package (OS-180). Typst is not in the image; mise installs it per project.
- zram swap (half of RAM up to 8 GiB, zstd), systemd-oomd limits and the `user@` drop-in,
  logind lid and power-key behaviour, systemd manager defaults and the ZeroOS audit rules, with
  contents exactly as in docs/os 04, 05, 06 and 08 (recipe correction 82).
- `zeroos-kconfig-check` (Rust, OS-87): checks the running kernel's options; run by the CI smoke
  test.
- `zeroos-health` (Rust, OS-182): writes `/run/zeroos/health.json` every five minutes as its own
  user, with root readings at boot and daily from `zeroos-health-privileged`; both timers are
  enabled by the preset.

### Changed

- Laptop base updated to `aurora-dx-nvidia-open:stable` (kernel `7.3.4-300.fc45.x86_64`, PR #15),
  and installer base repinned to current `fedora-bootc:45` digest (PR #18).
- The signature-policy merge and the configuration check are shell with jq and yq instead of
  Python (OS-80); CI no longer installs PyYAML.
