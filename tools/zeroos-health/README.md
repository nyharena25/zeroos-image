# zeroos-health

The ZeroOS health check. Every five minutes it reads the system's state, writes
`/run/zeroos/health.json` with a status (`ok`, `degraded`, `failed`) and its reasons, and adds one
entry to the journal so the numbers keep 30 days of history. A root mode, once a day and at boot,
collects the three readings that need root (`/etc` drift, the `/boot` check, NVMe health) as
numbers. It reads only; it repairs nothing, sends nothing out, and never wakes the RTX GPU.

| | |
|---|---|
| Design | `../ZeroOS/docs/os/components/zeroos-health.md`, version 2 (approved by OS-182; choices OS-181; Rust per OS-79) |
| Installed as | `/usr/libexec/zeroos/zeroos-health`, built by the `tools` stage of the `Containerfile` |
| Units | `zeroos-health.service` and `.timer` (every 5 min, user `zeroos-health`), `zeroos-health-privileged.service` and `.timer` (2 min after boot, then daily, root); enabled by `10-zeroos.preset` |
| Files | `/run/zeroos/health.json`, `/run/zeroos/privileged.json` (schemas in [`docs/api/health-json.md`](../../docs/api/health-json.md)) |
| Status | P1, first version |
| Maintainer | The owner (last writer: Claude Code) |

## Usage

```bash
cat /run/zeroos/health.json | jq '{status, reasons}'     # what needs attention
systemctl start zeroos-health.service                     # run it now
journalctl MESSAGE_ID=529698a03faa449387c9c8c29cc770ca \
  -o json --since -1d | jq -r '[.ZEROOS_POWER_W, .ZEROOS_CPU_TEMP_C] | @tsv'   # history
```

`zeroos-health` writes the file and exits 0 (ok), 1 (degraded) or 2 (failed).
`zeroos-health privileged` must run as root; as anyone else it exits 2 and writes nothing.

## What each reason means and what to do

| Reason | Meaning | What to do |
|---|---|---|
| `N failed unit(s)` | systemd has failed units | `systemctl --failed`, then the unit's journal |
| `/var N % used` | `/var` is 90 % full or more (98 % makes the status `failed`) | Free space: old snapshots, container images, caches |
| `system in maintenance` | systemd is in maintenance mode | Boot the previous deployment from the menu |
| `SELinux Permissive` or `Disabled` | SELinux is not enforcing | `setenforce 1`; find why it changed |
| `firewall default zone X` | The default zone is not `zeroos-external` | `firewall-cmd --set-default-zone=zeroos-external` |
| `private layer token expires in N day(s)` | The pull token of the avatar layer expires within 14 days | Rotate it (docs/os components, private layer) |
| `boot regression: …` | This boot already has more of the listed counts than the whole previous boot | Look at the new errors; if they came with an update, consider `bootc rollback` |
| `N Btrfs device error(s)` | The Btrfs device error counters are not zero | `btrfs device stats`, a scrub, and check the backups |
| `/boot or initramfs does not match the deployment` | The boot files differ from what the booted deployment shipped | Treat as possible tampering (IR procedures of the security specification) |
| `nvmeN wear N %` | The SSD used 80 % or more of its rated endurance | Plan a replacement; check the backups |
| `nvmeN N media error(s)` | The SSD reported media errors | Check the backups now; plan a replacement |

A value that could not be read is `null` in the file and never changes the status by itself.
The `/etc` drift count is information only.

## Build and test

Inside the `zeroos-dev` box, from the repository root:

```bash
just tools
```

That runs `cargo fmt --check`, `cargo clippy -- -D warnings`, the tests (status rules V-IM63,
boot comparison V-IM77, parsers, the atomic write, the journal entry), the documentation gate and
`cargo deny check licenses` for every tool under `tools/`.

To run it by hand on a machine that is not ZeroOS, without root, map a scratch folder over
`/run/zeroos` with bubblewrap:

```bash
d=$(mktemp -d)
bwrap --dev-bind / / --tmpfs /run --bind /run/systemd /run/systemd --bind /run/dbus /run/dbus \
  --bind "$d" /run/zeroos ./target/release/zeroos-health; cat "$d/health.json"
```

Dependencies: `serde_json`, `zbus` (D-Bus) and `rustix` (`statvfs`, `geteuid`), with their own
dependencies, all on the `deny.toml` allowlist (V-IM62). The tool runs `journalctl`, `bootc`,
`ostree` and `nvme` from the base image with fixed arguments, never a shell.
