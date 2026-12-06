# zeroos-postinstall

The ZeroOS post-install tool. The owner runs it once, as root, after the first boot of a fresh
installation. It finishes what Anaconda does not automate on a disk shared with Windows:

- **Phase A**: creates the six Btrfs subvolumes of the design (`home`, `models`, `zeroai`,
  `containers`, `log`, `cache`) and a `.cache` subvolume for each user. It copies the existing
  data into them, appends their `/etc/fstab` lines and configures `snapper` for `home`.
- **Phase B**: checks that no firmware or MOK change is pending, enrols TPM2 + PIN (PCR 7) and a
  recovery key, and writes a LUKS header backup to external media.

The tool is interactive and idempotent. Every step that is already done is skipped, so you can
re-run it at any time. It never repartitions, never touches Windows (`nvme0n1p1` to `p4`),
never wipes or re-encrypts anything and never deletes data. It sends nothing over the network
and never stores a passphrase, PIN, recovery key or header on the internal disk.

| | |
|---|---|
| Design | `../ZeroOS/docs/os/components/zeroos-postinstall.md`, version 1 (approved by OS-191; tool decided by OS-129; Rust per OS-79) |
| Decision rows | OS-13, OS-36, OS-43, OS-44, OS-79, OS-121, OS-123, OS-129, OS-191 |
| Installed as | `/usr/bin/zeroos-postinstall`, by the image's `Containerfile` |
| Files | `/etc/fstab` (appended block), `/etc/snapper/configs/home`, `/var/lib/zeroos/postinstall.json`; temporary `/run/zeroos-postinstall/` |
| Status | P1, first version, not yet run on a VM (V-IM76) |
| Maintainer | The owner (last writer: Claude Code). This repository has no `MAINTAINERS.md` yet |

## Usage

```bash
sudo zeroos-postinstall                    # Phase A, then Phase B
sudo zeroos-postinstall --subvolumes-only  # Phase A only
zeroos-postinstall --check                 # checklist; exit 0 complete, 1 incomplete, 2 error
zeroos-postinstall --dry-run               # print what would run; change nothing
```

| Option | Root | Effect |
|---|---|---|
| none | yes | Phase A, then Phase B, interactively |
| `--subvolumes-only` | yes | Phase A only; exits 0 when it finished |
| `--check` | no | Reads the subvolumes, `/etc/fstab`, snapper, the LUKS2 tokens and the marker. Writes nothing |
| `--dry-run` | no | Prints every command and file write it would make. Writes nothing and does not mount the top-level |
| `--help`, `--version` | no | Prints help or version |

Only one option may be given at a time.

| Exit code | Meaning |
|---|---|
| 0 | Complete (or, with `--subvolumes-only` and `--dry-run`, the requested part finished) |
| 1 | A step is still open: reboot pending, TPM2 missing, firmware not confirmed, or the checklist is incomplete |
| 2 | Error: not root, `/var` not Btrfs on LUKS2, a copy failed, a backup path refused and abandoned, a corrupt marker. Nothing unsafe was done |

Without root, `--check` cannot run `btrfs subvolume list` or `cryptsetup luksDump --dump-json-metadata`. It uses the
marker's last recorded values for those items and says so on each line.

## After the install: the steps in order

The README of this repository describes the installation (section "Install the laptop"). After
the first boot and the MOK enrolment:

1. Open a terminal and run `sudo zeroos-postinstall`.
2. **Phase A** shows what it creates. On a fresh install it ends with "reboot to mount the new
   subvolumes". **Reboot.**
3. Run `sudo zeroos-postinstall` again. Phase A now configures snapper for `/var/home`, then
   Phase B starts:
   1. **Firmware and MOK.** The tool shows `fwupdmgr get-updates` (no metadata refresh),
      `mokutil --sb-state`, `--list-new` and `--list-enrolled`. If a firmware update or a MOK
      enrolment is pending, answer anything but `yes`. Apply it, reboot and re-run: binding the
      TPM2 to PCR 7 before a UEFI change would make the TPM2 slot stop working at the next boot.
   2. **TPM2 + PIN.** `systemd-cryptenroll` asks for a current LUKS passphrase and then for the
      new PIN, directly on your terminal. If the machine has no TPM2 (`/dev/tpmrm0` missing, for
      example a VM without vTPM), the step is skipped with a warning and the rest goes on.
   3. **Recovery key.** `systemd-cryptenroll` shows a generated key on your terminal. Write it
      down and keep it offline, away from the laptop (OS-36). Type `yes` when it is stored.
   4. **LUKS header backup.** Plug in a USB stick and give a new file name on it, for example
      `/run/media/<you>/<stick>/zeroos-luks-header.img`. The tool refuses any path on the
      internal disk or its LUKS volume, and any `tmpfs`. Unmount the stick and store it offline.
4. `zeroos-postinstall --check` should now exit 0.

Each step that is already done is skipped on a re-run. The header backup runs again when a
keyslot changed in the same run, because an older backup would not hold the new slots.

## What Phase A does, exactly

1. Takes the lock `/run/zeroos-postinstall/lock`, so two runs cannot race.
2. Checks that `/var` is Btrfs inside an open LUKS2 mapping, using `/proc/self/mountinfo`,
   `lsblk` and `cryptsetup status`.
3. Mounts the Btrfs top-level (`subvolid=5`) on `/run/zeroos-postinstall/btrfs-top` (mode
   `0700`). It always unmounts it again and removes the directory, even after an error.
4. Classifies each of the six names at the top-level before changing anything:
   - an existing **subvolume** is kept untouched (for example a `home` Anaconda already made);
   - a **free** name is created;
   - a **plain directory, file or link** under that name stops the run with exit 2. Rename it
     by hand, then re-run.
5. Creates each missing subvolume as `<name>.zeroos-partial` and fills it with
   `cp -a --preserve=all --reflink=auto <mount point>/. <partial>/`. Owners, modes, ACLs,
   extended attributes and SELinux labels are kept, and on Btrfs the copy shares extents
   instead of using space twice. Only after the copy succeeds is the subvolume renamed to its
   name. If a copy fails (for example on a full disk), nothing more happens and `/etc/fstab` is
   not touched. The next run resumes into the same partial subvolume. The original files stay
   where they are, hidden under the new mount after the reboot. Remove them by hand once you
   are satisfied (boot a live USB, or mount the old subvolume elsewhere).
6. Gives each user a `.cache` subvolume (`/var/home/<user>/.cache`), which is not part of the
   `home` snapshots:
   - for a new `home`, it is created before the copy, so the copy fills it;
   - in an existing `home`, a missing `.cache` becomes an empty subvolume (owner's user, mode
     `0700`). A plain `.cache` directory is copied into a new subvolume and then moved aside to
     `.cache.zeroos-postinstall-old`, which the tool never deletes. Log out of the desktop
     first, so no program writes to the old cache.
7. Creates the missing mount points and appends one block to `/etc/fstab`:

   ```text
   # zeroos-postinstall: Btrfs subvolumes of docs/os/04 (OS-129). Appended once; never removed.
   UUID=<btrfs-uuid> /var/home btrfs noatime,compress=zstd:1,discard=async,subvol=home 0 0
   ```

   A target already covered by any line is skipped: a line with the same mount point, or a
   Btrfs line with the same `subvol=` (Anaconda may mount `home` at `/home`). Existing lines
   are never changed or removed, so a re-run adds nothing. The new file is first written as
   `/etc/fstab.zeroos-postinstall.new` and checked with `findmnt --verify --tab-file`. Only
   then does it replace `/etc/fstab`, followed by `systemctl daemon-reload`. A rejected
   candidate is removed and `/etc/fstab` stays as it was.
8. Configures snapper once `/var/home` is mounted from the `home` subvolume (that is, after
   the reboot): `snapper --no-dbus -c home create-config /var/home`, then `set-config` with
   `ALLOW_USERS=""`, `TIMELINE_CREATE="yes"`, `TIMELINE_LIMIT_HOURLY="24"`, `DAILY="7"`,
   `WEEKLY="4"`, `MONTHLY="0"`, `YEARLY="0"` (OS-123). An existing configuration with other
   values is corrected.

| Subvolume | Mount point | In snapshots |
|---|---|---|
| `home` | `/var/home` | yes, hourly (24/7/4) |
| `models` | `/var/lib/zeroai-models` | no |
| `zeroai` | `/var/lib/zeroai` | no |
| `containers` | `/var/lib/containers` | no |
| `log` | `/var/log` | no |
| `cache` | `/var/cache` | no |
| `home/<user>/.cache` | `/var/home/<user>/.cache` (nested, no fstab line) | no |

## Status file: `/var/lib/zeroos/postinstall.json`

The file is `root:root`, mode `0644`, and is written atomically after each phase. It holds
booleans and one timestamp only: never a secret, a key, a PIN or a path (V-IM84).

```json
{
  "v": 1,
  "ts": "2026-12-05T10:00:00Z",
  "subvolumes_ready": true,
  "fstab_ready": true,
  "snapper_ready": false,
  "reboot_recommended": true,
  "tpm2_pin_enrolled": false,
  "recovery_key_present": false,
  "luks_header_backed_up": false
}
```

| Field | Meaning |
|---|---|
| `v` | Schema version, `1`. Another version or an unknown field makes `--check` exit 2 |
| `ts` | UTC time of the last write |
| `subvolumes_ready` | The six subvolumes and the per-user `.cache` subvolumes exist |
| `fstab_ready` | `/etc/fstab` covers the six mount points |
| `snapper_ready` | `/etc/snapper/configs/home` has the values above |
| `reboot_recommended` | A mount point is not yet backed by its subvolume |
| `tpm2_pin_enrolled` | The LUKS2 header has a `systemd-tpm2` token |
| `recovery_key_present` | The LUKS2 header has a `systemd-recovery` token |
| `luks_header_backed_up` | A header backup was written to verified external media |

## Messages and what to do

| Message | Meaning | What to do |
|---|---|---|
| `this needs root` | A mutating run started without root | `sudo zeroos-postinstall` |
| `another zeroos-postinstall is running` | The lock is held | Wait for the other run, or check `ps` |
| `/var is on … not Btrfs` / `not an open LUKS mapping` / `not LUKS2` | The install does not have the ZeroOS layout | Reinstall with Btrfs on LUKS2 (README, "Partitioning beside Windows") |
| `the Btrfs top-level already has a plain directory named …` | A directory blocks a subvolume name | Mount `subvolid=5` elsewhere, look at it, rename it, re-run |
| `cp … failed` | Seeding a subvolume failed (often a full disk) | Free space, re-run; the copy resumes |
| `findmnt --verify rejected the new /etc/fstab` | The candidate did not verify; `/etc/fstab` unchanged | Read the quoted output; fix the reported line by hand |
| `snapper waits until /var/home is mounted …` | First run on a fresh install | Reboot, re-run |
| `stopped before the TPM2 bind` | You did not confirm firmware/MOK readiness | Apply updates, enrol the MOK, reboot, re-run |
| `TPM2 device not found` | `/dev/tpmrm0` is missing | Enable the firmware TPM (or a vTPM), re-run |
| `systemd-cryptenroll failed` | Wrong passphrase or cancelled | Re-run; no keyslot was changed by that step |
| `Refused: …` | The backup path is on the internal disk, its LUKS volume, `tmpfs`, or cannot be resolved | Give a path on a mounted USB stick |
| `warning: mode 600 not kept by this file system` | FAT/exFAT sticks keep no Unix modes | The backup is valid; keep the stick offline |
| `…postinstall.json: unsupported schema version` | Marker from another version, or edited | Move it aside; a full run writes a new one |

## Recovery

- **Disk does not unlock with TPM2 + PIN** (for example after a firmware or Secure Boot change):
  type the recovery key, or a LUKS passphrase, at the boot prompt. Then re-enrol:
  `sudo systemd-cryptenroll --wipe-slot=tpm2 <luks-device>` and run `sudo zeroos-postinstall`.
- **Lost recovery key** while the disk still unlocks:
  `sudo systemd-cryptenroll --wipe-slot=recovery --recovery-key <luks-device>`, then make a
  new header backup (set `luks_header_backed_up` to `false` in the marker and re-run the tool, or
  run `cryptsetup luksHeaderBackup` to external media by hand).
- **Damaged LUKS header**: from a live USB,
  `cryptsetup luksHeaderRestore <luks-device> --header-backup-file <backup>`, then unlock with
  any passphrase or the recovery key that was valid when the backup was made.
- **Undo Phase A**: delete the `# zeroos-postinstall` block from `/etc/fstab` and reboot. The
  original files under the mount points are visible again. The subvolumes stay on disk until
  you delete them (`btrfs subvolume delete`, with the top-level mounted).

## Build and test

Inside the `zeroos-dev` box, from the repository root:

```bash
just tools
```

That runs, for every tool under `tools/`: `cargo fmt --check`,
`cargo clippy --all-targets --locked -- -D warnings`, `cargo test --locked`, the documentation
gate `RUSTDOCFLAGS="-D warnings" cargo doc --no-deps --locked` (every public item is
documented: `missing_docs = "deny"`) and `cargo deny check licenses` (V-IM85).

The unit tests (V-IM83) run on mocked command outputs and an in-memory file tree, so they need
neither root nor a Btrfs disk. They cover `mountinfo` parsing, the preflight checks, the
`/etc/fstab` block (re-run adds nothing, existing lines kept), `luksDump` token detection, the
enrolment plan, the marker schema, the backup-path guard, `--check`, and that `--dry-run`
makes no write and runs no changing command.

The end-to-end test V-IM76 runs on the VM install of V-IM75, never on the laptop first: run the
tool, reboot, inspect `findmnt`, `snapper list`, `cryptsetup luksDump --dump-json-metadata`, run it again and check
that nothing changes. V-IM84 tries `/var/tmp` and `/tmp` as backup paths.

### How the code is laid out

| Module | Part of the design |
|---|---|
| `cli` | Status marker and CLI formatter: option parsing, help |
| `runner` | The one command-runner trait; absolute program paths (`/usr/bin/…`, merged `/usr/sbin` on Fedora 45) |
| `fsops`, `exec` | The file-system trait, and the single gate that turns changes into "would …" lines under `--dry-run` |
| `mountinfo`, `storage` | Preflight inspector |
| `subvol`, `phase_a`, `fstab`, `snapper` | Subvolume and migration engine; fstab and snapper configurator |
| `luks`, `phase_b` | Precondition verifier, enrolment orchestrator, offline header backup runner |
| `marker`, `check` | Status marker, `--check` |

Dependencies: `serde` and `serde_json` (the marker) and `rustix` (`geteuid`, `flock`, `umask`,
`isatty`), with their own dependencies, all on the `deny.toml` allowlist. External programs
(`btrfs`, `cp`, `cryptsetup`, `findmnt`, `fwupdmgr`, `lsblk`, `mokutil`, `mount`, `snapper`,
`systemctl`, `systemd-cryptenroll`, `umount`) come from the base image and run with fixed
arguments, never through a shell.
