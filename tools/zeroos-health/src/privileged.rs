//! The root mode, `zeroos-health privileged` (OS-181): the three readings that need root,
//! written as numbers and match words only to `/run/zeroos/privileged.json`. It runs fixed
//! programs with fixed arguments, never a shell, and writes nothing else.

use crate::collect::run;
use crate::{Nvme, Privileged, parse};
use std::fs;

/// The ostree binary, for `ostree admin config-diff` (OS-143).
pub const OSTREE: &str = "/usr/bin/ostree";
/// The nvme-cli binary, for `nvme smart-log` (OS-166).
pub const NVME: &str = "/usr/bin/nvme";

/// True when the process runs as root.
pub fn is_root() -> bool {
    rustix::process::geteuid().is_root()
}

/// Collects the root-only readings.
pub fn collect() -> Privileged {
    Privileged {
        etc_drift_count: run(OSTREE, &["admin", "config-diff"])
            .map(|out| parse::config_diff_count(&out)),
        // OS-144: the source of the expected checksums is V-54; until it is settled the check
        // reports `unknown` rather than guess.
        boot_check: "unknown".to_owned(),
        nvme: nvme_controllers()
            .into_iter()
            .map(|name| {
                let dev = format!("/dev/{name}");
                run(NVME, &["smart-log", "-o", "json", &dev])
                    .map(|out| parse::nvme_from_smart_log(&name, &out))
                    .unwrap_or(Nvme {
                        name,
                        ..Default::default()
                    })
            })
            .collect(),
    }
}

/// The NVMe controller names (`nvme0`, …) under `/sys/class/nvme`, sorted.
pub fn nvme_controllers() -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir("/sys/class/nvme")
        .map(|it| {
            it.flatten()
                .filter_map(|e| e.file_name().into_string().ok())
                .filter(|n| n.starts_with("nvme"))
                .collect()
        })
        .unwrap_or_default();
    names.sort();
    names
}
