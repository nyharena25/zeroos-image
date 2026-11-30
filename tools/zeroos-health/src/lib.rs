//! The ZeroOS health check: types, status rules and output formats.
//!
//! Design: `docs/os/components/zeroos-health.md`, version 2 (OS-182). The collectors that read
//! the live system are in [`collect`]; the root mode is in [`privileged`]; the journal metrics
//! entry is in [`metrics`]. Everything in this file is pure so it can be tested without a
//! running ZeroOS.

pub mod collect;
pub mod metrics;
pub mod parse;
pub mod privileged;

use serde_json::{Value, json};
use std::fs;
use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

/// Schema version of `health.json` (version 2 of the design).
pub const SCHEMA_VERSION: u64 = 2;
/// Where the main run writes its result.
pub const HEALTH_PATH: &str = "/run/zeroos/health.json";
/// Where the root mode writes its numbers.
pub const PRIVILEGED_PATH: &str = "/run/zeroos/privileged.json";
/// `privileged.json` older than this is ignored (25 hours, design section 2).
pub const PRIVILEGED_MAX_AGE_SECS: u64 = 25 * 3600;

/// The overall health status.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    /// Nothing needs attention.
    Ok,
    /// Something needs attention; the reasons say what.
    Degraded,
    /// The system is in maintenance or `/var` is almost full.
    Failed,
}

impl Status {
    /// The word written to `health.json`.
    pub fn as_str(self) -> &'static str {
        match self {
            Status::Ok => "ok",
            Status::Degraded => "degraded",
            Status::Failed => "failed",
        }
    }

    /// The exit code: 0, 1 or 2.
    pub fn exit_code(self) -> u8 {
        match self {
            Status::Ok => 0,
            Status::Degraded => 1,
            Status::Failed => 2,
        }
    }
}

/// Journal counts for one boot (OS-152).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct BootCounts {
    /// Entries of error priority or worse.
    pub errors: u64,
    /// SELinux denials (audit entries with `avc:  denied`).
    pub avc_denials: u64,
    /// Kernel entries of error priority or worse.
    pub kernel_errors: u64,
    /// Kernel error entries from the NVIDIA driver (`NVRM:`).
    pub nvidia_errors: u64,
    /// systemd "Unit failed" entries.
    pub failed_units: u64,
}

impl BootCounts {
    /// The five counts with their names, in schema order.
    pub fn named(&self) -> [(&'static str, u64); 5] {
        [
            ("errors", self.errors),
            ("avc_denials", self.avc_denials),
            ("kernel_errors", self.kernel_errors),
            ("nvidia_errors", self.nvidia_errors),
            ("failed_units", self.failed_units),
        ]
    }

    fn to_json(self) -> Value {
        Value::Object(
            self.named()
                .iter()
                .map(|(k, v)| ((*k).to_owned(), json!(v)))
                .collect(),
        )
    }
}

/// The names of the counts of `this` boot that exceed the whole `previous` boot. An empty list
/// means no regression (OS-152, OS-181).
pub fn regressions(this: &BootCounts, previous: &BootCounts) -> Vec<&'static str> {
    this.named()
        .iter()
        .zip(previous.named().iter())
        .filter(|((_, now), (_, before))| now > before)
        .map(|((name, _), _)| *name)
        .collect()
}

/// NVMe health values of one controller, from `nvme smart-log` (OS-166).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Nvme {
    /// Controller name, for example `nvme0`.
    pub name: String,
    /// Percentage of rated endurance used.
    pub wear_pct: Option<u64>,
    /// Media and data integrity errors.
    pub media_errors: Option<u64>,
    /// Composite temperature in degrees Celsius.
    pub temp_c: Option<i64>,
}

/// The readings of the root mode (OS-181).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Privileged {
    /// Number of files in `/etc` that differ from the image.
    pub etc_drift_count: Option<u64>,
    /// `match`, `mismatch` or `unknown` (V-54 settles the method).
    pub boot_check: String,
    /// One entry per NVMe controller.
    pub nvme: Vec<Nvme>,
}

/// Everything the main run collected. `None` means the source could not be read.
#[derive(Debug, Clone, Default)]
pub struct Health {
    /// systemd's `SystemState`, for example `running` or `degraded`.
    pub system_state: Option<String>,
    /// Number of failed units now.
    pub failed_units: Option<u64>,
    /// Used percentage of `/sysroot`.
    pub root_used_pct: Option<u64>,
    /// Used percentage of `/var`.
    pub var_used_pct: Option<u64>,
    /// Memory pressure, `some avg60`.
    pub memory_pressure_avg60: Option<f64>,
    /// `Enforcing`, `Permissive` or `Disabled`.
    pub selinux: Option<String>,
    /// firewalld's default zone.
    pub firewall_default_zone: Option<String>,
    /// True when a deployment is staged for the next boot.
    pub update_staged: Option<bool>,
    /// The dGPU's `runtime_status`, for example `suspended`.
    pub dgpu_runtime: Option<String>,
    /// True when Secure Boot is on.
    pub secure_boot: Option<bool>,
    /// Days until the private layer's pull token expires; `None` also when the file is absent.
    pub private_layer_token_days_left: Option<i64>,
    /// Journal counts of this boot.
    pub this_boot: Option<BootCounts>,
    /// Journal counts of the previous boot.
    pub previous_boot: Option<BootCounts>,
    /// Sum of Btrfs device error counters.
    pub btrfs_device_errors: Option<u64>,
    /// Battery power draw in watts.
    pub battery_power_w: Option<f64>,
    /// Battery charge in percent.
    pub battery_pct: Option<u64>,
    /// CPU package temperature in degrees Celsius.
    pub cpu_temp_c: Option<f64>,
    /// The root mode's readings, when fresh.
    pub privileged: Option<Privileged>,
}

/// Applies the status rules of the design (06, OS-60, OS-181) and returns the status with its
/// reasons. A value that is `None` never changes the status by itself; `/etc` drift never does.
pub fn evaluate(h: &Health) -> (Status, Vec<String>) {
    let mut reasons = Vec::new();
    let mut failed = false;

    if h.system_state.as_deref() == Some("maintenance") {
        failed = true;
        reasons.push("system in maintenance".to_owned());
    }
    if let Some(pct) = h.var_used_pct {
        if pct >= 98 {
            failed = true;
            reasons.push(format!("/var {pct} % used"));
        } else if pct >= 90 {
            reasons.push(format!("/var {pct} % used"));
        }
    }
    if let Some(n) = h.failed_units.filter(|n| *n > 0) {
        reasons.push(format!("{n} failed unit(s)"));
    }
    if let Some(mode) = h.selinux.as_deref().filter(|m| *m != "Enforcing") {
        reasons.push(format!("SELinux {mode}"));
    }
    if let Some(zone) = h
        .firewall_default_zone
        .as_deref()
        .filter(|z| *z != "zeroos-external")
    {
        reasons.push(format!("firewall default zone {zone}"));
    }
    if let Some(days) = h.private_layer_token_days_left.filter(|d| *d <= 14) {
        reasons.push(format!("private layer token expires in {days} day(s)"));
    }
    if let (Some(this), Some(prev)) = (&h.this_boot, &h.previous_boot) {
        let up = regressions(this, prev);
        if !up.is_empty() {
            reasons.push(format!("boot regression: {}", up.join(", ")));
        }
    }
    if let Some(n) = h.btrfs_device_errors.filter(|n| *n > 0) {
        reasons.push(format!("{n} Btrfs device error(s)"));
    }
    if let Some(p) = &h.privileged {
        if p.boot_check == "mismatch" {
            reasons.push("/boot or initramfs does not match the deployment".to_owned());
        }
        for d in &p.nvme {
            if let Some(w) = d.wear_pct.filter(|w| *w >= 80) {
                reasons.push(format!("{} wear {w} %", d.name));
            }
            if let Some(e) = d.media_errors.filter(|e| *e > 0) {
                reasons.push(format!("{} {e} media error(s)", d.name));
            }
        }
    }

    let status = if failed {
        Status::Failed
    } else if reasons.is_empty() {
        Status::Ok
    } else {
        Status::Degraded
    };
    (status, reasons)
}

/// Builds `health.json` (schema version 2) from the collected values and the time stamp.
pub fn health_json(h: &Health, ts: &str) -> Value {
    let (status, reasons) = evaluate(h);
    let boot_regression = match (&h.this_boot, &h.previous_boot) {
        (Some(t), Some(p)) => json!(!regressions(t, p).is_empty()),
        _ => Value::Null,
    };
    let p = h.privileged.as_ref();
    json!({
        "v": SCHEMA_VERSION,
        "ts": ts,
        "status": status.as_str(),
        "reasons": reasons,
        "system_state": h.system_state,
        "failed_units": h.failed_units,
        "root_used_pct": h.root_used_pct,
        "var_used_pct": h.var_used_pct,
        "memory_pressure_avg60": h.memory_pressure_avg60,
        "errors_this_boot": h.this_boot.map(|b| b.errors),
        "selinux": h.selinux,
        "firewall_default_zone": h.firewall_default_zone,
        "update_staged": h.update_staged,
        "dgpu_runtime": h.dgpu_runtime,
        "secure_boot": h.secure_boot,
        "private_layer_token_days_left": h.private_layer_token_days_left,
        "boot_regression": boot_regression,
        "boot_counts": {
            "this": h.this_boot.map(BootCounts::to_json),
            "previous": h.previous_boot.map(BootCounts::to_json),
        },
        "btrfs_device_errors": h.btrfs_device_errors,
        "battery_power_w": h.battery_power_w,
        "battery_pct": h.battery_pct,
        "cpu_temp_c": h.cpu_temp_c,
        "etc_drift_count": p.and_then(|p| p.etc_drift_count),
        "boot_check": p.map_or("unknown", |p| p.boot_check.as_str()),
        "nvme": p.map(|p| p.nvme.iter().map(nvme_json).collect::<Vec<_>>()),
    })
}

fn nvme_json(d: &Nvme) -> Value {
    json!({"name": d.name, "wear_pct": d.wear_pct, "media_errors": d.media_errors, "temp_c": d.temp_c})
}

/// Builds `privileged.json` (schema version 1).
pub fn privileged_json(p: &Privileged, ts: &str) -> Value {
    json!({
        "v": 1,
        "ts": ts,
        "etc_drift_count": p.etc_drift_count,
        "boot_check": p.boot_check,
        "nvme": p.nvme.iter().map(nvme_json).collect::<Vec<_>>(),
    })
}

/// Reads `privileged.json` back; `None` when it is missing, malformed or older than
/// [`PRIVILEGED_MAX_AGE_SECS`] at `now` (seconds since the epoch).
pub fn privileged_from_json(v: &Value, now: u64) -> Option<Privileged> {
    let ts = parse::parse_rfc3339(v.get("ts")?.as_str()?)?;
    if now.saturating_sub(ts) > PRIVILEGED_MAX_AGE_SECS {
        return None;
    }
    let nvme = v
        .get("nvme")?
        .as_array()?
        .iter()
        .map(|d| Nvme {
            name: d["name"].as_str().unwrap_or("nvme").to_owned(),
            wear_pct: d["wear_pct"].as_u64(),
            media_errors: d["media_errors"].as_u64(),
            temp_c: d["temp_c"].as_i64(),
        })
        .collect();
    Some(Privileged {
        etc_drift_count: v["etc_drift_count"].as_u64(),
        boot_check: v["boot_check"].as_str().unwrap_or("unknown").to_owned(),
        nvme,
    })
}

/// Writes `contents` to `path` atomically: a temporary file in the same folder, mode 0644,
/// then a rename, so readers never see a partial file.
pub fn write_atomic(path: &Path, contents: &str) -> std::io::Result<()> {
    let dir = path.parent().unwrap_or(Path::new("."));
    let tmp = dir.join(format!(
        ".{}.{}",
        path.file_name().and_then(|n| n.to_str()).unwrap_or("out"),
        std::process::id()
    ));
    let mut f = fs::File::create(&tmp)?;
    f.write_all(contents.as_bytes())?;
    f.sync_all()?;
    fs::set_permissions(&tmp, fs::Permissions::from_mode(0o644))?;
    fs::rename(&tmp, path)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn healthy() -> Health {
        Health {
            system_state: Some("running".into()),
            failed_units: Some(0),
            var_used_pct: Some(40),
            selinux: Some("Enforcing".into()),
            firewall_default_zone: Some("zeroos-external".into()),
            private_layer_token_days_left: Some(60),
            this_boot: Some(BootCounts::default()),
            previous_boot: Some(BootCounts {
                errors: 3,
                ..Default::default()
            }),
            btrfs_device_errors: Some(0),
            privileged: Some(Privileged {
                etc_drift_count: Some(12),
                boot_check: "match".into(),
                nvme: vec![Nvme {
                    name: "nvme0".into(),
                    wear_pct: Some(3),
                    media_errors: Some(0),
                    temp_c: Some(38),
                }],
            }),
            ..Default::default()
        }
    }

    #[test]
    fn healthy_is_ok_and_drift_does_not_count() {
        let (s, r) = evaluate(&healthy());
        assert_eq!(s, Status::Ok, "{r:?}");
        assert!(r.is_empty());
    }

    #[test]
    fn unknowns_do_not_change_the_status() {
        let (s, _) = evaluate(&Health::default());
        assert_eq!(s, Status::Ok);
    }

    /// One status-rule test case: a change to a healthy state and the reason it must give.
    type Case = (fn(&mut Health), &'static str);

    // V-IM63: each degraded rule gives its reason.
    #[test]
    fn degraded_rules() {
        let cases: Vec<Case> = vec![
            (|h| h.failed_units = Some(2), "2 failed unit(s)"),
            (|h| h.var_used_pct = Some(91), "/var 91 % used"),
            (
                |h| h.selinux = Some("Permissive".into()),
                "SELinux Permissive",
            ),
            (
                |h| h.firewall_default_zone = Some("public".into()),
                "firewall default zone public",
            ),
            (
                |h| h.private_layer_token_days_left = Some(10),
                "private layer token expires in 10 day(s)",
            ),
            (
                |h| h.btrfs_device_errors = Some(1),
                "1 Btrfs device error(s)",
            ),
            (
                |h| h.privileged.as_mut().unwrap().boot_check = "mismatch".into(),
                "/boot or initramfs does not match the deployment",
            ),
            (
                |h| h.privileged.as_mut().unwrap().nvme[0].wear_pct = Some(80),
                "nvme0 wear 80 %",
            ),
            (
                |h| h.privileged.as_mut().unwrap().nvme[0].media_errors = Some(1),
                "nvme0 1 media error(s)",
            ),
        ];
        for (change, reason) in cases {
            let mut h = healthy();
            change(&mut h);
            let (s, r) = evaluate(&h);
            assert_eq!(s, Status::Degraded, "{reason}");
            assert_eq!(r, vec![reason.to_owned()]);
        }
    }

    #[test]
    fn failed_rules() {
        let mut h = healthy();
        h.var_used_pct = Some(98);
        assert_eq!(evaluate(&h).0, Status::Failed);
        let mut h = healthy();
        h.system_state = Some("maintenance".into());
        assert_eq!(evaluate(&h).0, Status::Failed);
        assert_eq!(Status::Failed.exit_code(), 2);
    }

    // V-IM77: a count of this boot above the whole previous boot is a regression.
    #[test]
    fn boot_regression() {
        let prev = BootCounts {
            errors: 5,
            avc_denials: 0,
            kernel_errors: 1,
            nvidia_errors: 0,
            failed_units: 0,
        };
        let same = BootCounts { errors: 2, ..prev };
        assert!(regressions(&same, &prev).is_empty());
        let worse = BootCounts {
            avc_denials: 1,
            failed_units: 1,
            ..same
        };
        assert_eq!(
            regressions(&worse, &prev),
            vec!["avc_denials", "failed_units"]
        );
        let mut h = healthy();
        h.previous_boot = Some(prev);
        h.this_boot = Some(worse);
        let v = health_json(&h, "2026-11-30T12:00:00Z");
        assert_eq!(v["status"], "degraded");
        assert_eq!(v["boot_regression"], true);
        assert_eq!(
            v["reasons"][0],
            "boot regression: avc_denials, failed_units"
        );
    }

    #[test]
    fn json_schema() {
        let v = health_json(&healthy(), "2026-11-30T12:00:00Z");
        assert_eq!(v["v"], 2);
        assert_eq!(v["status"], "ok");
        assert_eq!(v["etc_drift_count"], 12);
        assert_eq!(v["boot_check"], "match");
        assert_eq!(v["nvme"][0]["temp_c"], 38);
        let v = health_json(&Health::default(), "t");
        assert!(v["boot_regression"].is_null());
        assert_eq!(v["boot_check"], "unknown");
        assert!(v["nvme"].is_null());
    }

    #[test]
    fn privileged_round_trip_and_age() {
        let p = healthy().privileged.unwrap();
        let v = privileged_json(&p, "2026-11-30T12:00:00Z");
        let now = parse::parse_rfc3339("2026-11-30T13:00:00Z").unwrap();
        assert_eq!(privileged_from_json(&v, now), Some(p));
        let late = now + PRIVILEGED_MAX_AGE_SECS;
        assert_eq!(privileged_from_json(&v, late), None);
    }

    #[test]
    fn atomic_write() {
        let dir = std::env::temp_dir().join(format!("zeroos-health-test-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("health.json");
        write_atomic(&path, "{}\n").unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "{}\n");
        let mode = fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o644);
        fs::remove_dir_all(&dir).unwrap();
    }
}
