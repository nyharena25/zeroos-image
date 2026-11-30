# CI: build, sign, smoke, scan, promote, track

Design: `../ZeroOS/docs/os/components/zeroos-image-ci.md`, version 2 (OS-184; choices OS-183).
Two workflows: `.github/workflows/build.yml` and `.github/workflows/track-base.yml`.

## `build.yml`

| Job | Runs on | Does | Gate |
|---|---|---|---|
| `lint` | Every pull request and push | `just` targets: actionlint, hadolint, ShellCheck, configs, kickstart, Rust tools, CI script tests, diff check, file guard, gitleaks | Required check `Lint` |
| `build` | Every pull request and push | Verifies the base with `keys/ublue-os.pub`, fetches `zeroos-shell` at the commit in `shell.ref` (`ci/fetch-shell.sh`, the build context `shell`, OS-185), builds the `laptop` stage. Pull requests: runs `tests/smoke.sh` on the local image. On `main` (push, daily schedule, manual run): pushes `testing`, signs the digest with cosign (legacy format, which bootc reads), verifies the signature, attaches an SPDX SBOM (syft) and a build provenance statement with `cosign attest` | Required check `Build laptop image` |
| `smoke` | `main` only, after `build` | Pulls the signed digest and runs `tests/smoke.sh` (step 1: container checks). Step 2, a VM boot, follows after V-IM12 | Blocks `promote` |
| `scan` | `main` only, after `build` | Trivy on the signed digest; report kept 30 days as an artifact; fails on critical vulnerabilities that have a fix unless `ci/trivyignore` lists them | Blocks `promote` |
| `promote` | `main` only, after `smoke` and `scan` | `skopeo copy` of the digest to `:stable` (tag only, no rebuild), verifies the signature on `stable`, then `ci/prune-images.sh --apply` keeps the newest 14 digests plus `stable` and `testing` with their signatures | — |
| `installer` | `main` pushes and manual runs, after `build` | Builds the installer ISO (see `installer/`) | — |

## `track-base.yml`

Daily on `main`: `ci/track-base.sh` reads the `ostree.linux` label of Aurora's `stable` and
`latest`, checks their kernel branches against kernel.org's `releases.json` (end-of-life when
marked so or no longer listed) and picks `stable` unless its branch is end-of-life and
`latest`'s is supported. When the Containerfile's `FROM … AS laptop` line differs, it pushes a
branch `ci/base-<digest prefix>`, opens one pull request and starts `build.yml` on it with
`workflow_dispatch` (pull requests opened with `GITHUB_TOKEN` start no workflow by themselves).
Merge the pull request only after `Lint` and `Build laptop image` pass on it.

## Secrets

| Secret | Used by | Note |
|---|---|---|
| `COSIGN_PRIVATE_KEY`, `COSIGN_PASSWORD` | `build` (sign, attest) | Its public half is `cosign.pub`; `build` fails if they do not match. Offline copy in the USB database (OS-36). Loss or compromise: IR-04 of the security specification |
| `GITHUB_TOKEN` | Every job | Package writes and deletes (`build`, `promote`), branch, pull request and dispatch (`track-base`) |

Until `cosign.pub` holds the real public key and the secrets are set, nothing is published:
`build` stops at "Check the signing key" on `main`, and `smoke`, `scan` and `promote` are skipped.

## Running the checks locally

```bash
just ci-test                 # tracking rule (V-IM82) and prune selection (V-IM81) on fixtures
just build && just smoke     # build the laptop stage (zeroos-shell from ../zeroos-shell at shell.ref,
                             # or SHELL_REPO=<url>), then the smoke checks on it
VERSIONS_JSON=listing.json ci/prune-images.sh   # dry run of the prune selection on a saved listing
```

## Accepting a vulnerability

Add the CVE identifier to `ci/trivyignore`, with a comment line above it giving the reason, the
date and who decided (the owner), in a pull request of its own.

## Moving the shell pin

`shell.ref` holds the full commit hash of `zeroos-shell` that the image installs. Change it in a
pull request of its own once the new `zeroos-shell` commit is on its `main`; the build refuses a
clone that is not exactly at that commit.
