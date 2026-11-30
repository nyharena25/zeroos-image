//! Collectors of the main run (design section 2). Each returns `None` when its source cannot
//! be read, so an unreadable source becomes `null` in `health.json` and never changes the
//! status by itself. None of them needs root (OS-124); whether each works as the
//! `zeroos-health` user on the image is test V-IM74. None of them touches the NVIDIA driver
//! (OS-40): the dGPU state is read from sysfs only.

use crate::{BootCounts, Health, PRIVILEGED_PATH, parse, privileged_from_json};
use std::fs;
use std::path::Path;
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

/// systemd's "Unit failed" message ID, from the base image's `systemd.catalog`.
pub const UNIT_FAILED_MESSAGE_ID: &str = "d9b373ed55a64feb8242e02dbe79a49c";
/// The journal reader binary (Fedora has merged `/usr/sbin` into `/usr/bin`).
pub const JOURNALCTL: &str = "/usr/bin/journalctl";
/// The bootc binary.
pub const BOOTC: &str = "/usr/bin/bootc";
/// The private layer's configuration file (OS-60).
pub const PRIVATE_LAYER_TOML: &str = "/etc/zeroos/private-layer.toml";

/// Seconds since the epoch, now.
pub fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Collects every value of the main run.
pub fn collect_all() -> Health {
    let now = now_secs();
    let (system_state, failed_units) = systemd_state();
    let (battery_power_w, battery_pct) = battery();
    Health {
        system_state,
        failed_units,
        root_used_pct: used_pct("/sysroot"),
        var_used_pct: used_pct("/var"),
        memory_pressure_avg60: fs::read_to_string("/proc/pressure/memory")
            .ok()
            .and_then(|t| parse::psi_some_avg60(&t)),
        selinux: selinux_mode(),
        firewall_default_zone: firewall_default_zone(),
        update_staged: run(BOOTC, &["status", "--format", "json"])
            .and_then(|out| parse::bootc_staged(&out)),
        dgpu_runtime: dgpu_runtime_status(),
        secure_boot: fs::read(
            "/sys/firmware/efi/efivars/SecureBoot-8be4df61-93ca-11d2-aa0d-00e098032b8c",
        )
        .ok()
        .and_then(|b| parse::secure_boot_from_efivar(&b)),
        private_layer_token_days_left: token_days_left(now),
        this_boot: boot_counts("0"),
        previous_boot: boot_counts("-1"),
        btrfs_device_errors: btrfs_device_errors(),
        battery_power_w,
        battery_pct,
        cpu_temp_c: cpu_package_temp(),
        privileged: fs::read_to_string(PRIVILEGED_PATH)
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .and_then(|v| privileged_from_json(&v, now)),
    }
}

/// Runs a program with fixed arguments (never a shell) and returns its standard output when it
/// exits successfully.
pub fn run(program: &str, args: &[&str]) -> Option<String> {
    let out = Command::new(program).args(args).output().ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

/// Runs `journalctl` for one boot with extra arguments and returns its JSON output. An exit
/// with an error message (no such boot, no permission) gives `None`; an exit without a message
/// is treated as "no entries" (some journalctl versions exit 1 when nothing matches).
fn journal(boot: &str, extra: &[&str]) -> Option<String> {
    let mut args = vec!["-b", boot, "-o", "json", "-q", "--no-pager"];
    args.extend_from_slice(extra);
    let out = Command::new(JOURNALCTL).args(&args).output().ok()?;
    if out.status.success() || out.stderr.is_empty() {
        Some(String::from_utf8_lossy(&out.stdout).into_owned())
    } else {
        None
    }
}

/// Journal counts of one boot (`0` this boot, `-1` the previous one) (OS-152, OS-181).
pub fn boot_counts(boot: &str) -> Option<BootCounts> {
    let errors = journal(boot, &["-p", "err"])?;
    let (errors, kernel_errors, nvidia_errors) = parse::count_error_entries(&errors);
    let avc_denials = parse::count_avc_denials(&journal(boot, &["_TRANSPORT=audit"])?);
    let failed_units = parse::count_entries(&journal(
        boot,
        &[&format!("MESSAGE_ID={UNIT_FAILED_MESSAGE_ID}")],
    )?);
    Some(BootCounts {
        errors,
        avc_denials,
        kernel_errors,
        nvidia_errors,
        failed_units,
    })
}

/// systemd's `SystemState` and the number of failed units, over the system bus.
pub fn systemd_state() -> (Option<String>, Option<u64>) {
    let Ok(conn) = zbus::blocking::Connection::system() else {
        return (None, None);
    };
    let state = zbus::blocking::Proxy::new(
        &conn,
        "org.freedesktop.systemd1",
        "/org/freedesktop/systemd1",
        "org.freedesktop.systemd1.Manager",
    )
    .ok()
    .and_then(|p| p.get_property::<String>("SystemState").ok());
    type Unit = (
        String,
        String,
        String,
        String,
        String,
        String,
        zbus::zvariant::OwnedObjectPath,
        u32,
        String,
        zbus::zvariant::OwnedObjectPath,
    );
    let failed = conn
        .call_method(
            Some("org.freedesktop.systemd1"),
            "/org/freedesktop/systemd1",
            Some("org.freedesktop.systemd1.Manager"),
            "ListUnitsFiltered",
            &(vec!["failed"],),
        )
        .ok()
        .and_then(|m| m.body().deserialize::<Vec<Unit>>().ok())
        .map(|units| units.len() as u64);
    (state, failed)
}

/// firewalld's default zone, over the system bus.
pub fn firewall_default_zone() -> Option<String> {
    let conn = zbus::blocking::Connection::system().ok()?;
    conn.call_method(
        Some("org.fedoraproject.FirewallD1"),
        "/org/fedoraproject/FirewallD1",
        Some("org.fedoraproject.FirewallD1"),
        "getDefaultZone",
        &(),
    )
    .ok()?
    .body()
    .deserialize::<String>()
    .ok()
}

/// Used percentage of a filesystem, rounded up like `df`.
pub fn used_pct(path: &str) -> Option<u64> {
    let s = rustix::fs::statvfs(path).ok()?;
    let used = s.f_blocks.saturating_sub(s.f_bfree);
    let total = used + s.f_bavail;
    (total > 0).then(|| (used * 100).div_ceil(total))
}

/// `Enforcing`, `Permissive`, or `Disabled` when the SELinux filesystem is absent.
pub fn selinux_mode() -> Option<String> {
    if !Path::new("/sys/fs/selinux").exists() {
        return Some("Disabled".to_owned());
    }
    match fs::read_to_string("/sys/fs/selinux/enforce").ok()?.trim() {
        "1" => Some("Enforcing".to_owned()),
        "0" => Some("Permissive".to_owned()),
        _ => None,
    }
}

/// The NVIDIA display device's `runtime_status`, found by vendor `0x10de` and PCI class
/// `0x03xxxx`, read from sysfs only (OS-40).
pub fn dgpu_runtime_status() -> Option<String> {
    for entry in fs::read_dir("/sys/bus/pci/devices").ok()?.flatten() {
        let dir = entry.path();
        let vendor = fs::read_to_string(dir.join("vendor")).unwrap_or_default();
        let class = fs::read_to_string(dir.join("class")).unwrap_or_default();
        if vendor.trim() == "0x10de" && class.trim().starts_with("0x03") {
            return fs::read_to_string(dir.join("power/runtime_status"))
                .ok()
                .map(|s| s.trim().to_owned());
        }
    }
    None
}

/// Days until the private layer's pull token expires (`token_expires` in its TOML file).
pub fn token_days_left(now: u64) -> Option<i64> {
    let text = fs::read_to_string(PRIVATE_LAYER_TOML).ok()?;
    let expires = parse::parse_date(parse::toml_date_value(&text, "token_expires")?)?;
    Some(expires - (now / 86_400) as i64)
}

/// Sum of the error counters of every device of every mounted Btrfs filesystem.
pub fn btrfs_device_errors() -> Option<u64> {
    let mut total = 0;
    let mut seen = false;
    for fsdir in fs::read_dir("/sys/fs/btrfs").ok()?.flatten() {
        let Ok(devs) = fs::read_dir(fsdir.path().join("devinfo")) else {
            continue;
        };
        for dev in devs.flatten() {
            if let Some(n) = fs::read_to_string(dev.path().join("error_stats"))
                .ok()
                .and_then(|t| parse::btrfs_error_sum(&t))
            {
                total += n;
                seen = true;
            }
        }
    }
    seen.then_some(total)
}

/// Battery power in watts (`power_now`, else `current_now` × `voltage_now`) and charge in
/// percent, from `/sys/class/power_supply/BAT0`.
pub fn battery() -> (Option<f64>, Option<u64>) {
    let dir = Path::new("/sys/class/power_supply/BAT0");
    let num = |name: &str| -> Option<f64> {
        fs::read_to_string(dir.join(name)).ok()?.trim().parse().ok()
    };
    let power = num("power_now")
        .map(|uw| uw / 1e6)
        .or_else(|| Some(num("current_now")? * num("voltage_now")? / 1e12))
        .map(|w| (w * 10.0).round() / 10.0);
    let pct = num("capacity").map(|p| p as u64);
    (power, pct)
}

/// CPU package temperature in degrees Celsius, from the hwmon device named `coretemp`.
pub fn cpu_package_temp() -> Option<f64> {
    for entry in fs::read_dir("/sys/class/hwmon").ok()?.flatten() {
        let dir = entry.path();
        if fs::read_to_string(dir.join("name")).ok()?.trim() == "coretemp" {
            let milli: f64 = fs::read_to_string(dir.join("temp1_input"))
                .ok()?
                .trim()
                .parse()
                .ok()?;
            return Some(milli / 1000.0);
        }
    }
    None
}
