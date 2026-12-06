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

/// `cryptsetup luksDump --dump-json-metadata <device>`: the LUKS2 header as JSON on stdout.
///
/// The plain dump cannot be used: cryptsetup 2.8 writes everything after the first
/// `systemd-tpm2` token's header (the token plugin's details and every later token, such as
/// `systemd-recovery`) to stderr, so a parser of stdout never sees the recovery token
/// (found on the first VM install, 2026-12-06).
pub fn luks_dump_cmd(device: &str) -> Cmd {
    Cmd::new(
        bin::CRYPTSETUP,
        &["luksDump", "--dump-json-metadata", device],
    )
}

/// Reads the token types from the `tokens` object of `cryptsetup luksDump --dump-json-metadata`.
/// Output that is not that JSON yields no tokens, so every enrolment step stays open.
pub fn parse_tokens(dump: &str) -> Tokens {
    let mut t = Tokens::default();
    let Ok(json) = serde_json::from_str::<serde_json::Value>(dump) else {
        return t;
    };
    if let Some(tokens) = json.get("tokens").and_then(|v| v.as_object()) {
        for token in tokens.values() {
            match token.get("type").and_then(|v| v.as_str()) {
                Some("systemd-tpm2") => t.tpm2 = true,
                Some("systemd-recovery") => t.recovery = true,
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

    const DUMP_NONE: &str =
        r#"{"keyslots":{"0":{"type":"luks2"}},"tokens":{},"segments":{},"digests":{},"config":{}}"#;

    /// Shape of the real dump of the VM install (2026-12-06), trimmed.
    const DUMP_BOTH: &str = r#"{"keyslots":{"0":{"type":"luks2"},"1":{"type":"luks2"},"2":{"type":"luks2"}},
"tokens":{"0":{"type":"systemd-tpm2","keyslots":["1"],"tpm2-pin":true},"1":{"type":"systemd-recovery","keyslots":["2"]}},
"segments":{},"digests":{},"config":{}}"#;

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
    fn other_token_types_and_non_json_count_as_absent() {
        let other = r#"{"tokens":{"0":{"type":"systemd-fido2","keyslots":["1"]}}}"#;
        assert_eq!(parse_tokens(other), Tokens::default());
        assert_eq!(
            parse_tokens(
                "Tokens:
  0: systemd-tpm2
"
            ),
            Tokens::default()
        );
        assert_eq!(parse_tokens(""), Tokens::default());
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
