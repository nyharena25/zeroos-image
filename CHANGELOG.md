# Changelog

User-visible changes to the ZeroOS image, newest first. Decision rows (OS-xx) are in the design
repository, `../ZeroOS/docs/os/13-decisions.md`.

## Unreleased

### Added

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

- The signature-policy merge and the configuration check are shell with jq and yq instead of
  Python (OS-80); CI no longer installs PyYAML.
