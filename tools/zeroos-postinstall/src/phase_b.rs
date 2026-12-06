//! Phase B (design sections 2, 6, 8 and 9): firmware/MOK readiness, TPM2 + PIN, recovery key
//! and the offline LUKS header backup, in that strict order.
//!
//! No secret ever passes through this process: `systemd-cryptenroll` inherits the owner's
//! terminal, reads the passphrase and PIN itself and shows the recovery key itself (V-IM84).
//! The only thing this tool reads from the owner is "yes" and the backup path.

use std::io::{self, BufRead, Write};
use std::path::{Path, PathBuf};

use crate::exec::Exec;
use crate::fsops::Kind;
use crate::luks::{self, Destination, EnrolStep, Internal, Tokens};
use crate::mountinfo::{self, MountEntry};
use crate::runner::{Cmd, bin};
use crate::storage::Storage;
use crate::{Error, Result};

/// Reads the owner's answers. Implemented on standard input and by scripted answers in tests.
pub trait Ask {
    /// Prints `prompt` and returns one line without its newline, or `None` at end of input.
    fn line(&mut self, prompt: &str) -> Option<String>;
}

/// Answers read from standard input.
#[derive(Debug, Default)]
pub struct StdinAsk;

impl Ask for StdinAsk {
    fn line(&mut self, prompt: &str) -> Option<String> {
        print!("{prompt}");
        io::stdout().flush().ok()?;
        let mut s = String::new();
        match io::stdin().lock().read_line(&mut s) {
            Ok(0) | Err(_) => None,
            Ok(_) => Some(s.trim_end_matches(['\n', '\r']).to_string()),
        }
    }
}

/// True only for the exact answer `yes`.
fn confirmed(ask: &mut dyn Ask, prompt: &str) -> bool {
    ask.line(prompt).is_some_and(|a| a.trim() == "yes")
}

/// The outcome of Phase B.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Report {
    /// The LUKS2 header has a `systemd-tpm2` token.
    pub tpm2_pin_enrolled: bool,
    /// The LUKS2 header has a `systemd-recovery` token.
    pub recovery_key_present: bool,
    /// A header backup was written to verified external media (this run or an earlier one).
    pub luks_header_backed_up: bool,
    /// The owner stopped at the firmware/MOK question: exit 1.
    pub stopped_for_firmware: bool,
    /// Messages for the owner.
    pub notes: Vec<String>,
}

/// Reads the current tokens with `cryptsetup luksDump`.
pub fn read_tokens(exec: &Exec, device: &str) -> Result<Tokens> {
    let out = exec.read(&luks::luks_dump_cmd(device))?;
    if !out.success() {
        return Err(Error::new(format!(
            "cryptsetup luksDump {device} failed: {}",
            out.stderr.trim()
        )));
    }
    Ok(luks::parse_tokens(&out.stdout))
}

/// Shows the firmware and MOK state (read-only commands) and asks the owner to confirm that
/// nothing is pending that would change PCR 7 right after the bind (`docs/os/04`).
fn firmware_ready(exec: &Exec, ask: &mut dyn Ask) -> bool {
    println!("  Step 1: UEFI firmware and MOK, before binding the TPM2 to PCR 7");
    let reads = [
        Cmd::new(
            bin::FWUPDMGR,
            &[
                "get-updates",
                "--no-metadata-check",
                "--no-unreported-check",
            ],
        ),
        Cmd::new(bin::MOKUTIL, &["--sb-state"]),
        Cmd::new(bin::MOKUTIL, &["--list-new"]),
        Cmd::new(bin::MOKUTIL, &["--list-enrolled", "--short"]),
    ];
    for c in &reads {
        println!("  $ {c}");
        match exec.read(c) {
            Ok(o) => {
                for l in o.stdout.lines().chain(o.stderr.lines()).take(20) {
                    println!("    {l}");
                }
            }
            Err(e) => println!("    (not available: {e})"),
        }
    }
    println!(
        "  A pending UEFI firmware or CA update, or a MOK waiting for enrolment, changes PCR 7 \
         and would invalidate the TPM2 slot at the next boot. Apply them and reboot first."
    );
    confirmed(
        ask,
        "  Are all firmware updates applied and the MOK enrolled (reboot done)? Type yes to \
         bind the TPM2 to PCR 7 now: ",
    )
}

/// Runs Phase B. `backed_up_before` is the marker's `luks_header_backed_up`.
pub fn run(
    exec: &Exec,
    storage: &Storage,
    mounts: &[MountEntry],
    backed_up_before: bool,
    ask: &mut dyn Ask,
) -> Result<Report> {
    println!("Phase B: encryption hardening and offline backup");
    let dev = storage.luks_device.as_str();
    let mut report = Report::default();
    let tokens = read_tokens(exec, dev)?;
    let tpm_present = exec.fs.kind(Path::new(luks::TPM_DEVICE))? != Kind::Missing;
    let steps = luks::plan_enrolment(tokens, tpm_present);
    report.tpm2_pin_enrolled = tokens.tpm2;
    report.recovery_key_present = tokens.recovery;

    if steps.contains(&EnrolStep::Tpm2Pin) && !exec.dry_run && !firmware_ready(exec, ask) {
        report.stopped_for_firmware = true;
        report.luks_header_backed_up = backed_up_before;
        report.notes.push(
            "stopped before the TPM2 bind: apply the firmware updates, enrol the MOK, reboot, \
             then run zeroos-postinstall again"
                .to_string(),
        );
        return Ok(report);
    }

    let mut enrolled = false;
    if tokens.tpm2 {
        println!("  Step 2: TPM2 + PIN slot already present: skipped");
    }
    if tokens.recovery {
        println!("  Step 3: recovery key slot already present: skipped");
    }
    for step in steps {
        match step {
            EnrolStep::Tpm2Pin => {
                println!(
                    "  Step 2: TPM2 + PIN. systemd-cryptenroll asks for a current LUKS \
                     passphrase, then for the new PIN, directly on this terminal."
                );
                run_enrol(exec, &luks::tpm2_enrol_cmd(dev))?;
                enrolled = !exec.dry_run;
            }
            EnrolStep::Tpm2Unavailable => {
                println!(
                    "  Step 2: warning: TPM2 device not found ({})",
                    luks::TPM_DEVICE
                );
                report.notes.push(
                    "TPM2 device not found: enable the firmware TPM (or attach a vTPM) and run \
                     zeroos-postinstall again to enrol TPM2 + PIN"
                        .to_string(),
                );
            }
            EnrolStep::RecoveryKey => {
                println!(
                    "  Step 3: recovery key. systemd-cryptenroll asks for a current LUKS \
                     passphrase and shows the key on this terminal only. Write it down and \
                     keep it offline, away from the laptop (OS-36)."
                );
                run_enrol(exec, &luks::recovery_enrol_cmd(dev))?;
                enrolled = !exec.dry_run;
                if !exec.dry_run
                    && !confirmed(
                        ask,
                        "  Type yes once the recovery key is written down and stored offline: ",
                    )
                {
                    report.notes.push(
                        "the recovery key was enrolled but its offline copy was not confirmed; \
                         if it is lost, enrol a new one (systemd-cryptenroll --wipe-slot=recovery \
                         --recovery-key)"
                            .to_string(),
                    );
                }
            }
        }
    }
    if enrolled {
        let now = read_tokens(exec, dev)?;
        report.tpm2_pin_enrolled = now.tpm2;
        report.recovery_key_present = now.recovery;
    }

    // Step 4: header backup, again whenever a keyslot changed in this run.
    if backed_up_before && !enrolled {
        println!("  Step 4: LUKS header backup already made: skipped");
        report.luks_header_backed_up = true;
        return Ok(report);
    }
    if exec.dry_run {
        println!("  Step 4: would ask for a path on external media, check it, then run:");
        exec.change(&luks::header_backup_cmd(dev, "<external path>"))?;
        return Ok(report);
    }
    header_backup(exec, storage, mounts, ask)?;
    report.luks_header_backed_up = true;
    Ok(report)
}

/// Runs one `systemd-cryptenroll` on the owner's terminal.
fn run_enrol(exec: &Exec, cmd: &Cmd) -> Result<()> {
    match exec.interactive(cmd)? {
        None | Some(0) => Ok(()),
        Some(code) => Err(Error::new(format!(
            "{} failed (exit {code}); no keyslot was changed by this step. Run \
             zeroos-postinstall again",
            cmd.program
        ))),
    }
}

/// Collects what must never hold the backup.
fn internal_of(exec: &Exec, storage: &Storage) -> Internal {
    let st_devs = ["/", "/sysroot", "/etc", "/var", "/var/home", "/var/tmp"]
        .iter()
        .filter_map(|p| exec.fs.device(Path::new(p)).ok())
        .collect();
    Internal {
        devices: storage.internal_devices.clone(),
        st_devs,
    }
}

/// Resolves a proposed destination file and checks it with [`luks::check_destination`].
pub fn inspect_destination(
    exec: &Exec,
    storage: &Storage,
    mounts: &[MountEntry],
    answer: &str,
) -> std::result::Result<PathBuf, String> {
    let path = Path::new(answer.trim());
    if !path.is_absolute() {
        return Err(
            "give an absolute path, for example /run/media/<you>/<stick>/luks-header.img".into(),
        );
    }
    let name = path.file_name().ok_or("the path must name a file")?;
    let parent = path.parent().ok_or("the path must name a file")?;
    let parent = exec
        .fs
        .canonicalize(parent)
        .map_err(|e| format!("cannot open {}: {e}", parent.display()))?;
    if !matches!(
        exec.fs.kind(&parent).map_err(|e| e.to_string())?,
        Kind::Directory | Kind::Subvolume
    ) {
        return Err(format!("{} is not a directory", parent.display()));
    }
    let dest = parent.join(name);
    if exec.fs.kind(&dest).map_err(|e| e.to_string())? != Kind::Missing {
        return Err(format!(
            "{} already exists; choose a new file name",
            dest.display()
        ));
    }
    let parent_str = parent.to_string_lossy();
    let mount = mountinfo::containing(mounts, &parent_str)
        .ok_or_else(|| format!("no mount holds {parent_str}"))?;
    let st_dev = exec.fs.device(&parent).map_err(|e| e.to_string())?;
    let ancestors = if mount.source.starts_with("/dev/") {
        let cmd = Cmd::new(
            bin::LSBLK,
            &[
                "--noheadings",
                "--inverse",
                "--list",
                "--output",
                "PATH",
                &mount.source,
            ],
        );
        match exec.read(&cmd) {
            Ok(o) if o.success() => o
                .stdout
                .lines()
                .map(str::trim)
                .filter(|l| !l.is_empty())
                .map(String::from)
                .collect(),
            _ => Vec::new(),
        }
    } else {
        Vec::new()
    };
    let d = Destination {
        mount_source: mount.source.clone(),
        fs_type: mount.fs_type.clone(),
        ancestors,
        st_dev,
    };
    luks::check_destination(&d, &internal_of(exec, storage))?;
    Ok(dest)
}

/// Step 4: asks for an external path until one passes the guard, then backs the header up
/// with mode `0600`. An empty answer aborts (exit 2, design section 9).
fn header_backup(
    exec: &Exec,
    storage: &Storage,
    mounts: &[MountEntry],
    ask: &mut dyn Ask,
) -> Result<()> {
    println!(
        "  Step 4: LUKS header backup. Plug in a USB stick (it is mounted under \
         /run/media/<you>/), then give a new file name on it. The internal disk is refused."
    );
    // The stick may have been mounted after this run started: read the table again.
    let fresh = exec
        .fs
        .read_to_string(Path::new(mountinfo::MOUNTINFO_PATH))
        .ok()
        .and_then(|t| mountinfo::parse(&t).ok());
    let mounts = fresh.as_deref().unwrap_or(mounts);
    let dest = loop {
        let Some(answer) = ask.line("  Backup file path (empty to stop): ") else {
            return Err(Error::new("no backup path given; header backup not made"));
        };
        if answer.trim().is_empty() {
            return Err(Error::new(
                "header backup stopped by the owner; run zeroos-postinstall again",
            ));
        }
        match inspect_destination(exec, storage, mounts, &answer) {
            Ok(d) => break d,
            Err(why) => {
                println!("  Refused: {why}. The backup must sit on offline external media.")
            }
        }
    };
    let dest_str = dest.to_string_lossy().into_owned();
    // The file is created with mode 0600 from the start (umask 077 inherited by cryptsetup).
    let old = rustix::process::umask(rustix::fs::Mode::from_raw_mode(0o077));
    let res = exec.change(&luks::header_backup_cmd(&storage.luks_device, &dest_str));
    rustix::process::umask(old);
    res?;
    let size = exec.fs.size(&dest)?;
    if size == 0 {
        return Err(Error::new(format!(
            "{dest_str} is empty: the header backup failed"
        )));
    }
    // cryptsetup ran as root under umask 077, so the file is root's and 0600 already; chmod
    // again explicitly. FAT and exFAT sticks keep no Unix modes: warn, the backup is still
    // valid.
    match exec.fs.chmod(&dest, 0o600) {
        Ok(()) => println!("  Header backup written ({size} bytes, mode 600)."),
        Err(e) => println!(
            "  Header backup written ({size} bytes); warning: mode 600 not kept by this file \
             system ({e})."
        ),
    }
    println!("  Unmount the stick and store it offline, away from the laptop.");
    // The path itself is never stored: the marker holds booleans only (V-IM84).
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runner::Output;
    use crate::testing::{MockFs, MockRunner};

    struct Script(Vec<&'static str>);

    impl Ask for Script {
        fn line(&mut self, _prompt: &str) -> Option<String> {
            if self.0.is_empty() {
                None
            } else {
                Some(self.0.remove(0).to_string())
            }
        }
    }

    fn storage() -> Storage {
        Storage {
            mapper_name: "luks-1111".into(),
            mapper_path: "/dev/mapper/luks-1111".into(),
            luks_device: "/dev/nvme0n1p7".into(),
            btrfs_uuid: "aaaa-bbbb".into(),
            internal_devices: vec![
                "/dev/mapper/luks-1111".into(),
                "/dev/nvme0n1p7".into(),
                "/dev/nvme0n1".into(),
            ],
            var_subvol: "/root".into(),
            confirmed_by_cryptsetup: true,
        }
    }

    const BOTH: &str =
        r#"{"tokens":{"0":{"type":"systemd-tpm2"},"1":{"type":"systemd-recovery"}}}"#;

    #[test]
    fn everything_done_skips_every_step() {
        let fs = MockFs::new().with_file("/dev/tpmrm0", "");
        let r = MockRunner::new().on("/usr/bin/cryptsetup luksDump", Output::ok(BOTH));
        let ex = Exec::new(&r, &fs, false);
        let rep = run(&ex, &storage(), &[], true, &mut Script(vec![])).unwrap();
        assert!(rep.tpm2_pin_enrolled && rep.recovery_key_present && rep.luks_header_backed_up);
        assert_eq!(r.calls().len(), 1);
    }

    #[test]
    fn firmware_not_confirmed_stops_before_any_enrolment() {
        let fs = MockFs::new().with_file("/dev/tpmrm0", "");
        let r = MockRunner::new().on(
            "/usr/bin/cryptsetup luksDump",
            Output::ok(r#"{"tokens":{}}"#),
        );
        let ex = Exec::new(&r, &fs, false);
        let rep = run(&ex, &storage(), &[], false, &mut Script(vec!["no"])).unwrap();
        assert!(rep.stopped_for_firmware);
        assert!(!r.calls().iter().any(|c| c.contains("systemd-cryptenroll")));
    }

    #[test]
    fn enrolment_runs_on_the_terminal_then_backs_up() {
        let mounts = mountinfo::parse(
            "45 22 0:33 /root/ostree/deploy/default/var /var rw - btrfs /dev/mapper/luks-1111 rw,subvol=/root\n\
             70 22 8:17 / /run/media/o/USB rw - exfat /dev/sdb1 rw\n",
        )
        .unwrap();
        let fs = MockFs::new()
            .with_file("/dev/tpmrm0", "")
            .with_dir("/run/media/o/USB")
            .with_dir("/var/tmp")
            .with_dev("/run/media/o/USB", 2065)
            .with_dev("/var", 40)
            .with_dev("/var/tmp", 40);
        let r = MockRunner::new()
            .on(
                "/usr/bin/cryptsetup luksDump",
                Output::ok(r#"{"tokens":{}}"#),
            )
            .on("/usr/bin/lsblk", Output::ok("/dev/sdb1\n/dev/sdb\n"))
            .on("", Output::ok(""));
        let ex = Exec::new(&r, &fs, false);
        // Answers: firmware ready, recovery key stored, a refused internal path, a USB path.
        let mut ask = Script(vec![
            "yes",
            "yes",
            "/var/tmp/h.img",
            "/run/media/o/USB/h.img",
        ]);
        let res = run(&ex, &storage(), &mounts, false, &mut ask);
        let calls = r.calls();
        assert!(calls.contains(
            &"[tty] /usr/bin/systemd-cryptenroll --tpm2-device=auto --tpm2-pcrs=7 --tpm2-with-pin=yes /dev/nvme0n1p7"
                .to_string()
        ));
        assert!(calls.contains(
            &"[tty] /usr/bin/systemd-cryptenroll --recovery-key /dev/nvme0n1p7".to_string()
        ));
        assert!(calls.contains(
            &"/usr/bin/cryptsetup luksHeaderBackup /dev/nvme0n1p7 --header-backup-file /run/media/o/USB/h.img"
                .to_string()
        ));
        assert!(!calls.iter().any(|c| c.contains("/var/tmp/h.img")));
        // The mock cryptsetup writes no file, so the size check fails: success is never
        // claimed without a non-empty backup.
        assert!(res.unwrap_err().0.contains("not found"));
    }

    #[test]
    fn dry_run_phase_b_changes_nothing() {
        let fs = MockFs::new();
        let r = MockRunner::new().on(
            "/usr/bin/cryptsetup luksDump",
            Output::ok(r#"{"tokens":{}}"#),
        );
        let ex = Exec::new(&r, &fs, true);
        let rep = run(&ex, &storage(), &[], false, &mut Script(vec![])).unwrap();
        assert!(!rep.luks_header_backed_up);
        assert_eq!(
            r.calls(),
            ["/usr/bin/cryptsetup luksDump --dump-json-metadata /dev/nvme0n1p7"]
        );
        assert!(fs.writes.borrow().is_empty());
    }
}
