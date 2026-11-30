//! Checks that a Linux kernel configuration provides every option ZeroOS relies on.
//!
//! The option lists, the text output and the exit codes follow the bash sketch of
//! `docs/os/02-kernel.md` in the design repository (OS-87); the `--json` output is the same
//! result as one object, for `zeroos-health` and CI. Nothing here writes anywhere: the tool
//! only reads the kernel configuration file and the list of active security modules.

use std::fs;
use std::path::{Path, PathBuf};

/// Options every ZeroOS system needs (cgroups, namespaces, security modules, sched_ext,
/// encryption, filesystems, zram, EFI stub, TPM), in the order of `docs/os/02-kernel.md`.
pub const CORE: &[&str] = &[
    "CGROUPS",
    "MEMCG",
    "CGROUP_PIDS",
    "CGROUP_SCHED",
    "BLK_CGROUP",
    "CGROUP_BPF",
    "PSI",
    "NAMESPACES",
    "USER_NS",
    "PID_NS",
    "NET_NS",
    "SECCOMP_FILTER",
    "BPF_SYSCALL",
    "AUDIT",
    "SECURITY_SELINUX",
    "SECURITY_LANDLOCK",
    "SECURITY_YAMA",
    "SECURITY_LOCKDOWN_LSM",
    "SCHED_CLASS_EXT",
    "DEBUG_INFO_BTF",
    "PREEMPT_DYNAMIC",
    "MODULE_SIG",
    "DM_CRYPT",
    "BTRFS_FS",
    "EXT4_FS",
    "VFAT_FS",
    "OVERLAY_FS",
    "FUSE_FS",
    "ZRAM",
    "EFI_STUB",
    "TCG_TPM",
];

/// Drivers for the devices measured on the Gigabyte G6 KF (`docs/os/01-hardware.md`): NVMe,
/// Intel graphics, Intel Wi-Fi, Realtek Ethernet, HD audio, KVM, the Intel IOMMU and USB4.
pub const HARDWARE: &[&str] = &[
    "BLK_DEV_NVME",
    "DRM_I915",
    "IWLWIFI",
    "R8169",
    "SND_HDA_INTEL",
    "KVM_INTEL",
    "INTEL_IOMMU",
    "USB4",
];

/// Exit status when every option is present.
pub const EXIT_OK: i32 = 0;
/// Exit status when at least one option is missing.
pub const EXIT_MISSING: i32 = 1;
/// Exit status when no kernel configuration file could be read.
pub const EXIT_UNREADABLE: i32 = 2;

/// The result of checking one option.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OptionResult {
    /// The list the option belongs to: `"core"` or `"hardware"`.
    pub group: &'static str,
    /// The option name without its `CONFIG_` prefix, for example `"ZRAM"`.
    pub name: &'static str,
    /// True when the configuration sets the option to `y` or `m`.
    pub present: bool,
}

/// The configuration file paths to try for a kernel release, in order: Fedora installs the
/// configuration beside the modules; `/boot` is the fallback of the bash sketch.
pub fn candidate_paths(release: &str) -> Vec<PathBuf> {
    vec![
        PathBuf::from(format!("/usr/lib/modules/{release}/config")),
        PathBuf::from(format!("/boot/config-{release}")),
    ]
}

/// Returns the first candidate that can be read, with its contents, or `None` when none can.
pub fn read_first(candidates: &[PathBuf]) -> Option<(PathBuf, String)> {
    candidates.iter().find_map(|path| {
        fs::read_to_string(path)
            .ok()
            .map(|text| (path.clone(), text))
    })
}

/// True when `config` contains a line `CONFIG_<name>=y` or `CONFIG_<name>=m`, exactly as the
/// bash sketch's `grep -Eq "^CONFIG_<name>=(y|m)$"`.
pub fn has_option(config: &str, name: &str) -> bool {
    let key = format!("CONFIG_{name}=");
    config.lines().any(|line| {
        line.strip_prefix(key.as_str())
            .is_some_and(|value| value == "y" || value == "m")
    })
}

/// Checks every option of [`CORE`] then [`HARDWARE`] against `config`.
pub fn check(config: &str) -> Vec<OptionResult> {
    let groups: [(&'static str, &[&'static str]); 2] = [("core", CORE), ("hardware", HARDWARE)];
    groups
        .iter()
        .flat_map(|(group, names)| {
            names.iter().map(move |name| OptionResult {
                group,
                name,
                present: has_option(config, name),
            })
        })
        .collect()
}

/// The exit status for a set of results: [`EXIT_MISSING`] if any option is missing, else
/// [`EXIT_OK`].
pub fn exit_code(results: &[OptionResult]) -> i32 {
    if results.iter().all(|r| r.present) {
        EXIT_OK
    } else {
        EXIT_MISSING
    }
}

/// The text report: one line per option (`OK` or `MISSING`, group padded to nine characters,
/// name), then the active security modules, as the bash sketch prints them.
pub fn text_report(results: &[OptionResult], lsms: Option<&str>) -> String {
    let mut out = String::new();
    for r in results {
        let status = if r.present { "OK      " } else { "MISSING " };
        out.push_str(&format!("{status} {:<9} {}\n", r.group, r.name));
    }
    out.push_str(&format!(
        "active LSMs: {}\n",
        lsms.map(str::trim).unwrap_or("unreadable")
    ));
    out
}

/// The JSON report for a configuration that was read: release, path, every result, the
/// missing count, the active security modules (null if unreadable) and the exit code.
pub fn json_report(
    release: &str,
    path: &Path,
    results: &[OptionResult],
    lsms: Option<&str>,
) -> serde_json::Value {
    let items: Vec<serde_json::Value> = results
        .iter()
        .map(|r| serde_json::json!({"group": r.group, "option": r.name, "present": r.present}))
        .collect();
    serde_json::json!({
        "kernel_release": release,
        "config_path": path.display().to_string(),
        "results": items,
        "missing": results.iter().filter(|r| !r.present).count(),
        "active_lsms": lsms.map(str::trim),
        "exit_code": exit_code(results),
    })
}

/// The JSON report when no configuration could be read.
pub fn json_unreadable(release: &str, candidates: &[PathBuf]) -> serde_json::Value {
    serde_json::json!({
        "kernel_release": release,
        "error": "no readable kernel config",
        "tried": candidates.iter().map(|p| p.display().to_string()).collect::<Vec<_>>(),
        "exit_code": EXIT_UNREADABLE,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A configuration with every option set, `=m` for the drivers.
    fn full_config() -> String {
        let mut text = String::from("# test config\n");
        for name in CORE {
            text.push_str(&format!("CONFIG_{name}=y\n"));
        }
        for name in HARDWARE {
            text.push_str(&format!("CONFIG_{name}=m\n"));
        }
        text
    }

    #[test]
    fn full_config_passes() {
        let results = check(&full_config());
        assert_eq!(results.len(), CORE.len() + HARDWARE.len());
        assert!(results.iter().all(|r| r.present));
        assert_eq!(exit_code(&results), EXIT_OK);
    }

    // V-IM42: one option removed gives exit 1 and names it.
    #[test]
    fn removed_option_is_missing() {
        let config = full_config().replace("CONFIG_ZRAM=y\n", "# CONFIG_ZRAM is not set\n");
        let results = check(&config);
        assert_eq!(exit_code(&results), EXIT_MISSING);
        let report = text_report(&results, Some("lockdown,yama\n"));
        assert!(report.contains("MISSING  core      ZRAM\n"));
        assert!(report.contains("OK       hardware  USB4\n"));
        assert!(report.ends_with("active LSMs: lockdown,yama\n"));
    }

    #[test]
    fn only_y_and_m_count() {
        assert!(has_option("CONFIG_ZRAM=y", "ZRAM"));
        assert!(has_option("CONFIG_ZRAM=m", "ZRAM"));
        assert!(!has_option("CONFIG_ZRAM=n", "ZRAM"));
        assert!(!has_option("CONFIG_ZRAM=\"y\"", "ZRAM"));
        assert!(!has_option("CONFIG_ZRAM_WRITEBACK=y", "ZRAM"));
        assert!(!has_option("# CONFIG_ZRAM=y", "ZRAM"));
    }

    // V-IM42: no readable config gives exit 2.
    #[test]
    fn no_readable_config() {
        let candidates = vec![PathBuf::from("/nonexistent/zeroos-kconfig-check/config")];
        assert!(read_first(&candidates).is_none());
        let value = json_unreadable("7.3.4-300.fc45.x86_64", &candidates);
        assert_eq!(value["exit_code"], EXIT_UNREADABLE);
    }

    #[test]
    fn json_matches_text() {
        let config = full_config().replace("CONFIG_USB4=m\n", "");
        let results = check(&config);
        let value = json_report("r", Path::new("/c"), &results, None);
        assert_eq!(value["missing"], 1);
        assert_eq!(value["exit_code"], EXIT_MISSING);
        assert!(value["active_lsms"].is_null());
        assert_eq!(
            text_report(&results, None).lines().last(),
            Some("active LSMs: unreadable")
        );
    }

    #[test]
    fn candidates_follow_the_sketch() {
        let paths = candidate_paths("7.3.4");
        assert_eq!(paths[0], PathBuf::from("/usr/lib/modules/7.3.4/config"));
        assert_eq!(paths[1], PathBuf::from("/boot/config-7.3.4"));
    }
}
