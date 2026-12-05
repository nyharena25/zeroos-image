//! LUKS2 metadata and the offline header backup guard (design section 2, Phase B; V-IM84).

use crate::runner::{Cmd, bin};

/// Device node of the kernel's TPM 2.0 resource manager.
pub const TPM_DEVICE: &str = "/dev/tpmrm0";

/// Which `systemd-cryptenroll` tokens the LUKS2 header carries.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Tokens {
    /// A `systemd-tpm2` token (TPM2 + PIN keyslot) is present.
    pub tpm2: bool,
    /// A `systemd-recovery` token (recovery key keyslot) is present.
    pub recovery: bool,
}

/// `cryptsetup luksDump <device>`.
pub fn luks_dump_cmd(device: &str) -> Cmd {
    Cmd::new(bin::CRYPTSETUP, &["luksDump", device])
}

/// Reads the token types from the `Tokens:` section of `cryptsetup luksDump`.
pub fn parse_tokens(dump: &str) -> Tokens {
    let mut t = Tokens::default();
    let mut in_tokens = false;
    for line in dump.lines() {
        if !line.starts_with([' ', '\t']) {
            in_tokens = line.trim_end() == "Tokens:";
            continue;
        }
        if !in_tokens {
            continue;
        }
        // Token header lines look like "  0: systemd-tpm2"; their details follow, indented
        // with a tab ("\tKeyslot:    1").
        let s = line.trim();
        if let Some((n, ty)) = s.split_once(':')
            && !n.is_empty()
            && n.bytes().all(|b| b.is_ascii_digit())
        {
            match ty.trim() {
                "systemd-tpm2" => t.tpm2 = true,
                "systemd-recovery" => t.recovery = true,
                _ => {}
            }
        }
    }
    t
}

/// One step of the enrolment orchestrator.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EnrolStep {
    /// Run `systemd-cryptenroll --tpm2-device=auto --tpm2-pcrs=7 --tpm2-with-pin=yes`.
    Tpm2Pin,
    /// The TPM2 slot is missing but `/dev/tpmrm0` is absent: warn and continue.
    Tpm2Unavailable,
    /// Run `systemd-cryptenroll --recovery-key`.
    RecoveryKey,
}

/// The enrolment steps still to run, in order; tokens already present are skipped.
pub fn plan_enrolment(tokens: Tokens, tpm_present: bool) -> Vec<EnrolStep> {
    let mut steps = Vec::new();
    if !tokens.tpm2 {
        steps.push(if tpm_present {
            EnrolStep::Tpm2Pin
        } else {
            EnrolStep::Tpm2Unavailable
        });
    }
    if !tokens.recovery {
        steps.push(EnrolStep::RecoveryKey);
    }
    steps
}

/// `systemd-cryptenroll` for the TPM2 + PIN keyslot bound to PCR 7 (`docs/os/04`).
pub fn tpm2_enrol_cmd(device: &str) -> Cmd {
    Cmd::new(
        bin::SYSTEMD_CRYPTENROLL,
        &[
            "--tpm2-device=auto",
            "--tpm2-pcrs=7",
            "--tpm2-with-pin=yes",
            device,
        ],
    )
}

/// `systemd-cryptenroll --recovery-key`; the key is shown on the owner's terminal only.
pub fn recovery_enrol_cmd(device: &str) -> Cmd {
    Cmd::new(bin::SYSTEMD_CRYPTENROLL, &["--recovery-key", device])
}

/// `cryptsetup luksHeaderBackup <device> --header-backup-file <dest>`.
pub fn header_backup_cmd(device: &str, dest: &str) -> Cmd {
    Cmd::new(
        bin::CRYPTSETUP,
        &["luksHeaderBackup", device, "--header-backup-file", dest],
    )
}

/// What is known about a proposed backup destination's file system.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Destination {
    /// Source of the mount holding the destination directory (from `mountinfo`).
    pub mount_source: String,
    /// File-system type of that mount.
    pub fs_type: String,
    /// The mount source and every block device under it (`lsblk --inverse` paths).
    pub ancestors: Vec<String>,
    /// `st_dev` of the destination directory.
    pub st_dev: u64,
}

/// What must never hold the backup.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Internal {
    /// The LUKS mapping, the LUKS partition and the internal disk (`lsblk --inverse` paths).
    pub devices: Vec<String>,
    /// `st_dev` of `/`, `/var`, `/var/home` and the other system mounts on the internal disk.
    pub st_devs: Vec<u64>,
}

/// Checks a backup destination against the internal LUKS volume and disk. Refusal is
/// unconditional (design section 6): the same device number as a system path, a mount that is
/// not a block device (`tmpfs`, `overlay`: memory, not offline media), an unresolvable device
/// chain, or any shared device with the internal stack.
pub fn check_destination(dest: &Destination, internal: &Internal) -> Result<(), String> {
    if internal.st_devs.contains(&dest.st_dev) {
        return Err("the destination is on the internal LUKS volume".into());
    }
    if !dest.mount_source.starts_with("/dev/") {
        return Err(format!(
            "the destination is on {} ({}), not on an external block device",
            dest.fs_type, dest.mount_source
        ));
    }
    if dest.ancestors.is_empty() {
        return Err(format!(
            "cannot resolve the block devices under {}",
            dest.mount_source
        ));
    }
    if let Some(d) = dest.ancestors.iter().find(|d| internal.devices.contains(d)) {
        return Err(format!(
            "the destination is on {d}, part of the internal disk or its LUKS volume"
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const DUMP_NONE: &str = "\
LUKS header information
Version:       \t2
Epoch:         \t3
UUID:          \t1111

Data segments:
  0: crypt
\toffset: 16777216 [bytes]

Keyslots:
  0: luks2
\tKey:        512 bits

Tokens:
Digests:
  0: pbkdf2
";

    const DUMP_BOTH: &str = "\
LUKS header information
Version:       \t2

Keyslots:
  0: luks2
  1: luks2
  2: luks2
Tokens:
  0: systemd-tpm2
\ttpm2-hash-pcrs:   7
\ttpm2-pin:         true
\tKeyslot:    1
  1: systemd-recovery
\tKeyslot:    2
Digests:
  0: pbkdf2
";

    #[test]
    fn no_tokens() {
        assert_eq!(parse_tokens(DUMP_NONE), Tokens::default());
    }

    #[test]
    fn both_tokens() {
        assert_eq!(
            parse_tokens(DUMP_BOTH),
            Tokens {
                tpm2: true,
                recovery: true
            }
        );
    }

    #[test]
    fn token_names_outside_the_tokens_section_do_not_count() {
        let dump = "Keyslots:\n  0: systemd-tpm2\nTokens:\n  0: systemd-recovery\n";
        assert_eq!(
            parse_tokens(dump),
            Tokens {
                tpm2: false,
                recovery: true
            }
        );
    }

    #[test]
    fn enrolment_skips_present_tokens_and_warns_without_tpm() {
        let none = Tokens::default();
        assert_eq!(
            plan_enrolment(none, true),
            [EnrolStep::Tpm2Pin, EnrolStep::RecoveryKey]
        );
        assert_eq!(
            plan_enrolment(none, false),
            [EnrolStep::Tpm2Unavailable, EnrolStep::RecoveryKey]
        );
        let tpm = Tokens {
            tpm2: true,
            recovery: false,
        };
        assert_eq!(plan_enrolment(tpm, false), [EnrolStep::RecoveryKey]);
        assert!(plan_enrolment(parse_tokens(DUMP_BOTH), true).is_empty());
    }

    #[test]
    fn enrol_commands_are_fixed() {
        assert_eq!(
            tpm2_enrol_cmd("/dev/nvme0n1p7").to_string(),
            "/usr/bin/systemd-cryptenroll --tpm2-device=auto --tpm2-pcrs=7 --tpm2-with-pin=yes /dev/nvme0n1p7"
        );
        assert_eq!(
            header_backup_cmd("/dev/nvme0n1p7", "/run/media/o/USB/h.img").args,
            [
                "luksHeaderBackup",
                "/dev/nvme0n1p7",
                "--header-backup-file",
                "/run/media/o/USB/h.img"
            ]
        );
    }

    fn internal() -> Internal {
        Internal {
            devices: vec![
                "/dev/mapper/luks-1111".into(),
                "/dev/nvme0n1p7".into(),
                "/dev/nvme0n1".into(),
            ],
            st_devs: vec![40, 41],
        }
    }

    fn usb() -> Destination {
        Destination {
            mount_source: "/dev/sdb1".into(),
            fs_type: "exfat".into(),
            ancestors: vec!["/dev/sdb1".into(), "/dev/sdb".into()],
            st_dev: 2065,
        }
    }

    #[test]
    fn external_usb_is_accepted() {
        assert_eq!(check_destination(&usb(), &internal()), Ok(()));
    }

    #[test]
    fn var_tmp_on_the_luks_volume_is_refused() {
        let d = Destination {
            mount_source: "/dev/mapper/luks-1111".into(),
            fs_type: "btrfs".into(),
            ancestors: vec!["/dev/mapper/luks-1111".into()],
            st_dev: 99,
        };
        assert!(
            check_destination(&d, &internal())
                .unwrap_err()
                .contains("internal")
        );
        let same_dev = Destination {
            st_dev: 41,
            ..usb()
        };
        assert!(check_destination(&same_dev, &internal()).is_err());
    }

    #[test]
    fn tmpfs_is_refused() {
        let d = Destination {
            mount_source: "tmpfs".into(),
            fs_type: "tmpfs".into(),
            ancestors: vec![],
            st_dev: 50,
        };
        assert!(
            check_destination(&d, &internal())
                .unwrap_err()
                .contains("tmpfs")
        );
    }

    #[test]
    fn other_partitions_of_the_internal_disk_are_refused() {
        let windows = Destination {
            mount_source: "/dev/nvme0n1p3".into(),
            fs_type: "ntfs3".into(),
            ancestors: vec!["/dev/nvme0n1p3".into(), "/dev/nvme0n1".into()],
            st_dev: 66,
        };
        assert!(
            check_destination(&windows, &internal())
                .unwrap_err()
                .contains("/dev/nvme0n1")
        );
        let unresolved = Destination {
            ancestors: vec![],
            ..usb()
        };
        assert!(check_destination(&unresolved, &internal()).is_err());
    }
}
