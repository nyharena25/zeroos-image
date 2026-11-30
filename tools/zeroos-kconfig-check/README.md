# zeroos-kconfig-check

Verifies that the running kernel provides every option ZeroOS relies on. It reads the kernel's
configuration file and the list of active security modules, prints one line per option, and
changes nothing.

| | |
|---|---|
| Design | `../ZeroOS/docs/os/components/zeroos-kconfig-check.md` (approved by OS-87; Rust per OS-79); option lists from `docs/os/02-kernel.md` |
| Installed as | `/usr/libexec/zeroos/zeroos-kconfig-check`, built by the `tools` stage of the `Containerfile` |
| Used by | The owner, `zeroos-health` (planned) and the CI smoke test before promotion (planned, `zeroos-image-ci`) |
| Status | P1, first version |
| Maintainer | The owner (last writer: Claude Code) |

## Usage

```bash
/usr/libexec/zeroos/zeroos-kconfig-check          # text, one line per option
/usr/libexec/zeroos/zeroos-kconfig-check --json   # one JSON object
```

It reads `/proc/sys/kernel/osrelease` (the release `uname -r` prints), then the first readable of
`/usr/lib/modules/<release>/config` and `/boot/config-<release>`, and `/sys/kernel/security/lsm`.
An option passes when the file has the line `CONFIG_<name>=y` or `CONFIG_<name>=m`.

| Exit status | Meaning | What to do |
|---|---|---|
| 0 | Every option present | Nothing |
| 1 | At least one option missing; the `MISSING` lines name them | A base image update dropped an option: hold the update and decide on the base bump (design, section 13) |
| 2 | No readable kernel configuration, or an unknown argument | Check where the kernel installs its configuration (V-IM40) |

Text output, as the bash sketch of `docs/os/02-kernel.md` prints it:

```text
OK       core      CGROUPS
MISSING  core      ZRAM
OK       hardware  USB4
active LSMs: lockdown,capability,landlock,yama,selinux,bpf
```

JSON output when a configuration was read:

```json
{"kernel_release": "7.3.4-300.fc45.x86_64",
 "config_path": "/usr/lib/modules/7.3.4-300.fc45.x86_64/config",
 "results": [{"group": "core", "option": "CGROUPS", "present": true}],
 "missing": 0, "active_lsms": "lockdown,capability,landlock,yama,selinux,bpf", "exit_code": 0}
```

`active_lsms` is `null` when `/sys/kernel/security/lsm` cannot be read. When no configuration can
be read: `{"kernel_release": "…", "error": "no readable kernel config", "tried": ["…", "…"], "exit_code": 2}`.

The option lists change only together with `docs/os/02-kernel.md` and a new version of the design
document.

## Build and test

Inside the `zeroos-dev` box (`../ZeroOS/tools/dev/distrobox.ini`), from the repository root:

```bash
just tools
```

That runs, for every tool under `tools/`: `cargo fmt --check`, `cargo clippy -- -D warnings`,
`cargo test` (including V-IM42: one option removed gives exit 1 naming it; no readable
configuration gives exit 2), the documentation gate (`missing_docs` denied, rustdoc warnings fail)
and `cargo deny check licenses`. `rust-toolchain.toml` pins Rust 1.100.1 (OS-95).

Dependencies: the Rust standard library and `serde_json` (MIT or Apache-2.0) with its own
dependencies, all on the `deny.toml` allowlist (V-IM41).
