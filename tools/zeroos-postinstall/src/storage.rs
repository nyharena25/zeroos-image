//! Preflight inspector (design section 2): checks that `/var` is Btrfs inside an open LUKS2
//! mapping and resolves the LUKS block device and the Btrfs UUID.

use std::collections::HashMap;

use crate::exec::Exec;
use crate::mountinfo::{self, MountEntry};
use crate::runner::{Cmd, bin};
use crate::{Error, Result};

/// The verified storage stack under `/var`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Storage {
    /// Device-mapper name of the open LUKS mapping, for example `luks-0f3c…`.
    pub mapper_name: String,
    /// `/dev/mapper/<mapper_name>`, the device holding the Btrfs file system.
    pub mapper_path: String,
    /// The LUKS2 block device under the mapping, for example `/dev/nvme0n1p7`.
    pub luks_device: String,
    /// UUID of the Btrfs file system (used in `/etc/fstab`).
    pub btrfs_uuid: String,
    /// The mapping and every block device under it (partition, disk), as `lsblk` paths. A LUKS
    /// header backup may never land on any of them (V-IM84).
    pub internal_devices: Vec<String>,
    /// Subvolume path `/var` is mounted from, for example `/root` (Fedora Atomic) or `/var`.
    pub var_subvol: String,
    /// True when `cryptsetup status` confirmed the mapping (root only); false when only the
    /// udev data of `lsblk` was read (`--check` and `--dry-run` without root).
    pub confirmed_by_cryptsetup: bool,
}

/// One device line of `lsblk -P`: column name to value.
pub type LsblkRow = HashMap<String, String>;

/// Parses `lsblk -P` output (`KEY="value"` pairs, one device per line).
pub fn parse_lsblk_pairs(text: &str) -> Vec<LsblkRow> {
    let mut rows = Vec::new();
    for line in text.lines() {
        let mut row = LsblkRow::new();
        let mut rest = line.trim();
        while let Some(eq) = rest.find("=\"") {
            let key = rest[..eq].trim().to_string();
            let after = &rest[eq + 2..];
            let Some(end) = after.find('"') else { break };
            row.insert(key, unescape_hex(&after[..end]));
            rest = &after[end + 1..];
        }
        if !row.is_empty() {
            rows.push(row);
        }
    }
    rows
}

/// Undoes `lsblk`'s `\xNN` escapes.
fn unescape_hex(s: &str) -> String {
    let mut out = Vec::new();
    let b = s.as_bytes();
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'\\'
            && b.get(i + 1) == Some(&b'x')
            && i + 3 < b.len()
            && let Some(v) = std::str::from_utf8(&b[i + 2..i + 4])
                .ok()
                .and_then(|h| u8::from_str_radix(h, 16).ok())
        {
            out.push(v);
            i += 4;
            continue;
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// The `lsblk` command listing `device` and every device under it (`--inverse`).
pub fn lsblk_chain_cmd(device: &str) -> Cmd {
    Cmd::new(
        bin::LSBLK,
        &[
            "--noheadings",
            "--inverse",
            "--pairs",
            "--output",
            "NAME,PATH,TYPE,FSTYPE,FSVER,UUID",
            device,
        ],
    )
}

/// Parses `cryptsetup status` into `(type, device)`, for example `("LUKS2", "/dev/nvme0n1p7")`.
pub fn parse_cryptsetup_status(text: &str) -> Option<(String, String)> {
    let mut ty = None;
    let mut dev = None;
    for line in text.lines() {
        let line = line.trim();
        if let Some(v) = line.strip_prefix("type:") {
            ty = Some(v.trim().to_string());
        } else if let Some(v) = line.strip_prefix("device:") {
            dev = Some(v.trim().to_string());
        }
    }
    Some((ty?, dev?))
}

/// Checks the stack under `/var` and resolves it. `use_cryptsetup` is true for root runs,
/// which confirm the mapping with `cryptsetup status`.
pub fn preflight(exec: &Exec, mounts: &[MountEntry], use_cryptsetup: bool) -> Result<Storage> {
    let var = mountinfo::containing(mounts, "/var")
        .ok_or_else(|| Error::new("no mount holds /var in /proc/self/mountinfo"))?;
    if var.fs_type != "btrfs" {
        return Err(Error::new(format!(
            "/var is on {} ({}), not Btrfs; ZeroOS expects Btrfs inside LUKS2 (docs/os/04)",
            var.fs_type, var.source
        )));
    }
    let var_subvol = var.subvol().unwrap_or("/").to_string();

    let out = exec.read(&lsblk_chain_cmd(&var.source))?;
    if !out.success() {
        return Err(Error::new(format!(
            "lsblk cannot read {}: {}",
            var.source,
            out.stderr.trim()
        )));
    }
    let rows = parse_lsblk_pairs(&out.stdout);
    let get = |r: &LsblkRow, k: &str| r.get(k).cloned().unwrap_or_default();
    let top = rows
        .first()
        .ok_or_else(|| Error::new(format!("lsblk printed nothing for {}", var.source)))?;
    if get(top, "TYPE") != "crypt" {
        return Err(Error::new(format!(
            "/var's device {} is not an open LUKS mapping (lsblk type {:?}); ZeroOS expects \
             Btrfs inside LUKS2 (docs/os/04)",
            var.source,
            get(top, "TYPE")
        )));
    }
    let btrfs_uuid = get(top, "UUID");
    if get(top, "FSTYPE") != "btrfs" || btrfs_uuid.is_empty() {
        return Err(Error::new(format!(
            "{} holds no Btrfs file system with a UUID",
            var.source
        )));
    }
    let mapper_name = get(top, "NAME");
    let mapper_path = format!("/dev/mapper/{mapper_name}");
    let luks_row = rows
        .iter()
        .skip(1)
        .find(|r| get(r, "FSTYPE") == "crypto_LUKS")
        .ok_or_else(|| Error::new(format!("no LUKS device found under {mapper_path}")))?;
    let mut luks_device = get(luks_row, "PATH");
    let internal_devices: Vec<String> = rows
        .iter()
        .map(|r| get(r, "PATH"))
        .filter(|p| !p.is_empty())
        .collect();

    if use_cryptsetup {
        let out = exec.read(&Cmd::new(bin::CRYPTSETUP, &["status", &mapper_name]))?;
        let (ty, dev) = parse_cryptsetup_status(&out.stdout)
            .filter(|_| out.success())
            .ok_or_else(|| {
                Error::new(format!(
                    "cryptsetup status {mapper_name} failed: {}",
                    out.stderr.trim()
                ))
            })?;
        if ty != "LUKS2" {
            return Err(Error::new(format!(
                "{mapper_path} is {ty}, not LUKS2; ZeroOS expects LUKS2 (docs/os/04)"
            )));
        }
        luks_device = dev;
    } else if get(luks_row, "FSVER") != "2" {
        return Err(Error::new(format!(
            "{luks_device} is LUKS version {:?}, not 2",
            get(luks_row, "FSVER")
        )));
    }

    Ok(Storage {
        mapper_name,
        mapper_path,
        luks_device,
        btrfs_uuid,
        internal_devices,
        var_subvol,
        confirmed_by_cryptsetup: use_cryptsetup,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fsops::RealFs;
    use crate::runner::Output;
    use crate::testing::MockRunner;

    pub const LSBLK_CHAIN: &str = "\
NAME=\"luks-1111\" PATH=\"/dev/mapper/luks-1111\" TYPE=\"crypt\" FSTYPE=\"btrfs\" FSVER=\"\" UUID=\"aaaa-bbbb\"
NAME=\"nvme0n1p7\" PATH=\"/dev/nvme0n1p7\" TYPE=\"part\" FSTYPE=\"crypto_LUKS\" FSVER=\"2\" UUID=\"1111\"
NAME=\"nvme0n1\" PATH=\"/dev/nvme0n1\" TYPE=\"disk\" FSTYPE=\"\" FSVER=\"\" UUID=\"\"
";

    const STATUS: &str = "\
/dev/mapper/luks-1111 is active and is in use.
  type:    LUKS2
  cipher:  aes-xts-plain64
  keysize: 512 bits
  device:  /dev/nvme0n1p7
  sector size:  512
";

    fn mounts() -> Vec<MountEntry> {
        mountinfo::parse(
            "45 22 0:33 /root/ostree/deploy/default/var /var rw - btrfs /dev/mapper/luks-1111 rw,subvolid=256,subvol=/root\n",
        )
        .unwrap()
    }

    #[test]
    fn lsblk_pairs_and_escapes() {
        let rows = parse_lsblk_pairs("NAME=\"a\" PATH=\"/dev/x\\x20y\" FSVER=\"\"\n");
        assert_eq!(rows[0]["PATH"], "/dev/x y");
        assert_eq!(rows[0]["FSVER"], "");
    }

    #[test]
    fn cryptsetup_status_type_and_device() {
        assert_eq!(
            parse_cryptsetup_status(STATUS),
            Some(("LUKS2".into(), "/dev/nvme0n1p7".into()))
        );
        assert_eq!(parse_cryptsetup_status("nothing"), None);
    }

    #[test]
    fn preflight_resolves_the_stack_as_root() {
        let r = MockRunner::new()
            .on("/usr/bin/lsblk", Output::ok(LSBLK_CHAIN))
            .on("/usr/bin/cryptsetup status luks-1111", Output::ok(STATUS));
        let ex = Exec::new(&r, &RealFs, false);
        let s = preflight(&ex, &mounts(), true).unwrap();
        assert_eq!(s.mapper_path, "/dev/mapper/luks-1111");
        assert_eq!(s.luks_device, "/dev/nvme0n1p7");
        assert_eq!(s.btrfs_uuid, "aaaa-bbbb");
        assert_eq!(s.var_subvol, "/root");
        assert_eq!(s.internal_devices.len(), 3);
    }

    #[test]
    fn preflight_without_root_uses_lsblk_only() {
        let r = MockRunner::new().on("/usr/bin/lsblk", Output::ok(LSBLK_CHAIN));
        let ex = Exec::new(&r, &RealFs, false);
        let s = preflight(&ex, &mounts(), false).unwrap();
        assert!(!s.confirmed_by_cryptsetup);
        assert!(r.calls().iter().all(|c| !c.contains("cryptsetup")));
    }

    #[test]
    fn preflight_refuses_non_btrfs_and_non_luks() {
        let r = MockRunner::new();
        let ex = Exec::new(&r, &RealFs, false);
        let ext4 = mountinfo::parse("1 0 8:2 / /var rw - ext4 /dev/sda2 rw\n").unwrap();
        assert!(
            preflight(&ex, &ext4, false)
                .unwrap_err()
                .0
                .contains("not Btrfs")
        );

        let plain = "NAME=\"sda2\" PATH=\"/dev/sda2\" TYPE=\"part\" FSTYPE=\"btrfs\" FSVER=\"\" UUID=\"u\"\n";
        let r = MockRunner::new().on("/usr/bin/lsblk", Output::ok(plain));
        let ex = Exec::new(&r, &RealFs, false);
        assert!(
            preflight(&ex, &mounts(), false)
                .unwrap_err()
                .0
                .contains("not an open LUKS")
        );

        let r = MockRunner::new()
            .on("/usr/bin/lsblk", Output::ok(LSBLK_CHAIN))
            .on(
                "/usr/bin/cryptsetup status",
                Output::ok(&STATUS.replace("LUKS2", "LUKS1")),
            );
        let ex = Exec::new(&r, &RealFs, false);
        assert!(
            preflight(&ex, &mounts(), true)
                .unwrap_err()
                .0
                .contains("not LUKS2")
        );
    }
}
