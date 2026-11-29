# Instructions for AI agents working on zeroos-image

The full rules are `../ZeroOS/AGENTS.md` in the sibling checkout of the ZeroOS design repository; they win on any conflict with this file. This file is the short version for this repository (OS-107).

## What this repository is

The public recipe of the signed bootc image of ZeroOS (OS-01, OS-25): `Containerfile`, `build_files/`, `system_files/`, the installer, its CI and signing. The target tree is `../ZeroOS/docs/project-tree.md`, section 5; the design documents are the image components of `../ZeroOS/docs/os/components/` (OS-83 to OS-90).

## Before you change anything

- The code written before 2026-11-28 is a frozen scaffold (OS-46). It is aligned with its approved design documents, change by change; if the code shows a design is wrong, stop and change the design first.
- Every component ships with its documentation (`../ZeroOS/AGENTS.md` section 11).
- Nothing private ever enters this public repository: no secrets, no cosign private key, no avatar asset (AG-71).

## Checks

```bash
just check
```

It runs, as the CI lint job does: actionlint, hadolint, ShellCheck, the configuration check, the kickstart check, `git diff --check`, the forbidden-file guard and gitleaks. The lint tools run in pinned containers, so `just check` needs Docker or Podman with a `docker` command. Paste its output in your delivery report; mark any step you could not run `NOT RUN` with the reason. `just build` builds the laptop stage locally (a 5.2 GiB base pull).

## Git

- Branches: `agent/<agent>/<area>` or `fix/<agent>/<ticket>`; never work on `main`; no `develop` branch.
- Conventional Commits; add files by name, never `git add -A`.
- Never commit `.env` files, keys, tokens, passwords, model files, archives, or files over 5 MB.
- Push or merge only when the owner asks. `main` is protected: pull request and green `Lint` and `Build laptop image` checks (OS-105).
