//! `--check` (design sections 4 and 9): reads the subvolumes, `/etc/fstab`, the `snapper`
//! configuration, the LUKS2 tokens and the marker, prints a checklist and returns the exit
//! code: 0 complete, 1 incomplete. It never writes anything.
//!
//! Without root some sources cannot be read (`btrfs subvolume list`, `cryptsetup luksDump`,
//! other users' homes); the marker's last recorded value is used for those, and the checklist
//! says so.

use std::io;
use std::path::Path;

use crate::exec::Exec;
use crate::marker::{MARKER_PATH, Marker};
use crate::mountinfo::{self, MountEntry};
use crate::runner::{Cmd, bin};
use crate::storage::Storage;
use crate::subvol::{self, TARGETS};
use crate::{EXIT_COMPLETE, EXIT_INCOMPLETE, Result, fstab, luks, snapper};

/// Where a checklist value came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    /// Read from the live system.
    Live,
    /// The marker's last recorded value (the live source needs root).
    Marker,
}

/// The state `--check` found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct State {
    /// The six subvolumes and the per-user `.cache` subvolumes exist.
    pub subvolumes_ready: (bool, Source),
    /// Every mount point is mounted from its subvolume (no reboot pending).
    pub subvolumes_mounted: bool,
    /// `/etc/fstab` has a line for each mount point.
    pub fstab_ready: bool,
    /// The snapper `home` configuration has the design's values.
    pub snapper_ready: (bool, Source),
    /// A `systemd-tpm2` token is present.
    pub tpm2_pin_enrolled: (bool, Source),
    /// A `systemd-recovery` token is present.
    pub recovery_key_present: (bool, Source),
    /// A header backup was made (only the marker knows).
    pub luks_header_backed_up: bool,
}

impl State {
    /// True when every step is complete and no reboot is pending.
    pub fn complete(&self) -> bool {
        self.subvolumes_ready.0
            && self.subvolumes_mounted
            && self.fstab_ready
            && self.snapper_ready.0
            && self.tpm2_pin_enrolled.0
            && self.recovery_key_present.0
            && self.luks_header_backed_up
    }

    /// The exit code: 0 complete, 1 incomplete.
    pub fn exit_code(&self) -> u8 {
        if self.complete() {
            EXIT_COMPLETE
        } else {
            EXIT_INCOMPLETE
        }
    }

    /// The checklist printed by `--check`.
    pub fn checklist(&self) -> String {
        let line = |ok: bool, src: Source, text: &str| {
            format!(
                "[{}] {text}{}\n",
                if ok { "x" } else { " " },
                if src == Source::Marker {
                    " (last recorded; run as root to read it live)"
                } else {
                    ""
                }
            )
        };
        let mut s = String::new();
        s += &line(
            self.subvolumes_ready.0,
            self.subvolumes_ready.1,
            "Btrfs subvolumes home, models, zeroai, containers, log, cache, <user>/.cache",
        );
        s += &line(
            self.subvolumes_mounted,
            Source::Live,
            "subvolumes mounted (otherwise: reboot)",
        );
        s += &line(self.fstab_ready, Source::Live, "/etc/fstab entries");
        s += &line(
            self.snapper_ready.0,
            self.snapper_ready.1,
            "snapper home configuration",
        );
        s += &line(
            self.tpm2_pin_enrolled.0,
            self.tpm2_pin_enrolled.1,
            "TPM2 + PIN keyslot",
        );
        s += &line(
            self.recovery_key_present.0,
            self.recovery_key_present.1,
            "recovery key keyslot",
        );
        s += &line(
            self.luks_header_backed_up,
            Source::Marker,
            "LUKS header backup on external media",
        );
        s
    }
}

/// Reads the marker: `Ok(None)` when it does not exist yet; an error when it is unreadable or
/// not schema version 1.
pub fn read_marker(exec: &Exec) -> Result<Option<Marker>> {
    match exec.fs.read_to_string(Path::new(MARKER_PATH)) {
        Ok(text) => Marker::from_json(&text)
            .map(Some)
            .map_err(|e| crate::Error::new(format!("{MARKER_PATH}: {e}"))),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(crate::Error::new(format!("cannot read {MARKER_PATH}: {e}"))),
    }
}

/// Gathers the state. Fails (exit 2) only when the marker is corrupt or `/etc/fstab` is
/// unreadable.
pub fn gather(exec: &Exec, storage: &Storage, mounts: &[MountEntry]) -> Result<State> {
    let marker = read_marker(exec)?;
    let m = |f: fn(&Marker) -> bool| marker.as_ref().is_some_and(f);

    let subvolumes_mounted = TARGETS
        .iter()
        .all(|t| mountinfo::mounted_from_subvol(mounts, t.mount_point, t.name));

    let listed = exec
        .read(&Cmd::new(bin::BTRFS, &["subvolume", "list", "-a", "/var"]))
        .ok()
        .filter(|o| o.success())
        .map(|o| subvol::parse_subvolume_list(&o.stdout));
    let subvolumes_ready = match listed {
        Some(set) => {
            let users = exec
                .fs
                .list_dirs(Path::new("/var/home"))
                .unwrap_or_default();
            let ok = TARGETS.iter().all(|t| set.contains(t.name))
                && users
                    .iter()
                    .all(|u| set.contains(&format!("home/{u}/.cache")));
            (ok, Source::Live)
        }
        None if subvolumes_mounted => (true, Source::Live),
        None => (m(|x| x.subvolumes_ready), Source::Marker),
    };

    let fstab_text = match exec.fs.read_to_string(Path::new(fstab::FSTAB_PATH)) {
        Ok(t) => t,
        Err(e) if e.kind() == io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(crate::Error::new(format!("cannot read /etc/fstab: {e}"))),
    };
    let fstab_ready = fstab::is_ready(&fstab_text, &TARGETS);

    let snapper_ready = match exec.fs.read_to_string(Path::new(snapper::CONFIG_PATH)) {
        Ok(t) => (snapper::is_ready(&t), Source::Live),
        Err(e) if e.kind() == io::ErrorKind::NotFound => (false, Source::Live),
        Err(_) => (m(|x| x.snapper_ready), Source::Marker),
    };

    let (tpm2, recovery) = match exec.read(&luks::luks_dump_cmd(&storage.luks_device)) {
        Ok(o) if o.success() => {
            let t = luks::parse_tokens(&o.stdout);
            ((t.tpm2, Source::Live), (t.recovery, Source::Live))
        }
        _ => (
            (m(|x| x.tpm2_pin_enrolled), Source::Marker),
            (m(|x| x.recovery_key_present), Source::Marker),
        ),
    };

    Ok(State {
        subvolumes_ready,
        subvolumes_mounted,
        fstab_ready,
        snapper_ready,
        tpm2_pin_enrolled: tpm2,
        recovery_key_present: recovery,
        luks_header_backed_up: m(|x| x.luks_header_backed_up),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runner::Output;
    use crate::testing::{MockFs, MockRunner};

    fn storage() -> Storage {
        Storage {
            mapper_name: "luks-1111".into(),
            mapper_path: "/dev/mapper/luks-1111".into(),
            luks_device: "/dev/nvme0n1p7".into(),
            btrfs_uuid: "aaaa-bbbb".into(),
            internal_devices: vec![],
            var_subvol: "/root".into(),
            confirmed_by_cryptsetup: false,
        }
    }

    #[test]
    fn fresh_install_is_incomplete_and_writes_nothing() {
        let fs = MockFs::new().with_file("/etc/fstab", "UUID=a / btrfs subvol=root 0 0\n");
        let r = MockRunner::new();
        let ex = Exec::new(&r, &fs, false);
        let s = gather(&ex, &storage(), &[]).unwrap();
        assert_eq!(s.exit_code(), EXIT_INCOMPLETE);
        assert!(fs.writes.borrow().is_empty());
        assert!(s.checklist().contains("[ ] /etc/fstab entries"));
    }

    #[test]
    fn complete_system_exits_zero() {
        let mut mi = String::new();
        for (i, t) in TARGETS.iter().enumerate() {
            mi.push_str(&format!(
                "{} 1 0:{} / {} rw - btrfs /dev/mapper/luks-1111 rw,subvol=/{}\n",
                50 + i,
                40 + i,
                t.mount_point,
                t.name
            ));
        }
        let mounts = mountinfo::parse(&mi).unwrap();
        let mut marker = Marker::empty("2026-12-05T10:00:00Z".into());
        marker.luks_header_backed_up = true;
        let snap: String = snapper::SETTINGS
            .iter()
            .map(|(k, v)| format!("{k}=\"{v}\"\n"))
            .collect();
        let fs = MockFs::new()
            .with_file(
                "/etc/fstab",
                &fstab::plan("", "a", &TARGETS).new_text.unwrap(),
            )
            .with_file(snapper::CONFIG_PATH, &snap)
            .with_file(MARKER_PATH, &marker.to_json());
        let r = MockRunner::new().on(
            "/usr/bin/cryptsetup luksDump",
            Output::ok(
                r#"{"tokens":{"0":{"type":"systemd-tpm2"},"1":{"type":"systemd-recovery"}}}"#,
            ),
        );
        let ex = Exec::new(&r, &fs, false);
        let s = gather(&ex, &storage(), &mounts).unwrap();
        assert_eq!(s.exit_code(), EXIT_COMPLETE, "{}", s.checklist());
    }

    #[test]
    fn corrupt_marker_is_an_error() {
        let fs = MockFs::new().with_file(MARKER_PATH, "{\"v\": 7}");
        let r = MockRunner::new();
        let ex = Exec::new(&r, &fs, false);
        assert!(gather(&ex, &storage(), &[]).is_err());
    }
}
