//! Pure parsers for the sources the collectors read: time stamps, dates, `/proc/pressure`,
//! the Secure Boot EFI variable, Btrfs `error_stats`, journal JSON lines, `nvme smart-log`
//! JSON and `bootc status` JSON. No input or output happens here.

use crate::Nvme;
use serde_json::Value;

/// Days since 1970-01-01 for a proleptic Gregorian date (Howard Hinnant's algorithm).
pub fn days_from_civil(y: i64, m: u32, d: u32) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let mp = i64::from((m + 9) % 12);
    let doy = (153 * mp + 2) / 5 + i64::from(d) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// The date for a number of days since 1970-01-01, as (year, month, day).
pub fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let y = yoe + era * 400 + i64::from(m <= 2);
    (y, m, d)
}

/// Formats seconds since the epoch as `YYYY-MM-DDTHH:MM:SSZ` (UTC).
pub fn format_rfc3339(secs: u64) -> String {
    let days = (secs / 86_400) as i64;
    let rem = secs % 86_400;
    let (y, m, d) = civil_from_days(days);
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z",
        rem / 3600,
        rem % 3600 / 60,
        rem % 60
    )
}

/// Parses `YYYY-MM-DD` into days since the epoch.
pub fn parse_date(s: &str) -> Option<i64> {
    let mut it = s.get(..10)?.split('-');
    let y = it.next()?.parse().ok()?;
    let m = it.next()?.parse().ok()?;
    let d = it.next()?.parse().ok()?;
    if !(1..=12).contains(&m) || !(1..=31).contains(&d) {
        return None;
    }
    Some(days_from_civil(y, m, d))
}

/// Parses the `YYYY-MM-DDTHH:MM:SSZ` form written by [`format_rfc3339`].
pub fn parse_rfc3339(s: &str) -> Option<u64> {
    let days = parse_date(s)?;
    let t = s.get(11..19)?;
    let mut it = t.split(':');
    let h: u64 = it.next()?.parse().ok()?;
    let mi: u64 = it.next()?.parse().ok()?;
    let se: u64 = it.next()?.parse().ok()?;
    u64::try_from(days)
        .ok()
        .map(|d| d * 86_400 + h * 3600 + mi * 60 + se)
}

/// The `avg60` value of the `some` line of a `/proc/pressure/*` file.
pub fn psi_some_avg60(text: &str) -> Option<f64> {
    text.lines()
        .find(|l| l.starts_with("some "))?
        .split_whitespace()
        .find_map(|f| f.strip_prefix("avg60="))?
        .parse()
        .ok()
}

/// Secure Boot state from the raw `SecureBoot` EFI variable: four attribute bytes, then one
/// value byte (1 = enabled).
pub fn secure_boot_from_efivar(bytes: &[u8]) -> Option<bool> {
    bytes.get(4).map(|b| *b == 1)
}

/// Sum of the counters of a Btrfs `devinfo/<devid>/error_stats` file (`write_errs 0` …).
pub fn btrfs_error_sum(text: &str) -> Option<u64> {
    let mut sum = 0u64;
    let mut seen = false;
    for line in text.lines() {
        let n: u64 = line.split_whitespace().nth(1)?.parse().ok()?;
        sum += n;
        seen = true;
    }
    seen.then_some(sum)
}

/// The `MESSAGE` field of a journal JSON entry when it is a string (the journal writes
/// non-UTF-8 messages as byte arrays, which are skipped).
fn message(entry: &Value) -> &str {
    entry.get("MESSAGE").and_then(Value::as_str).unwrap_or("")
}

fn transport(entry: &Value) -> &str {
    entry
        .get("_TRANSPORT")
        .and_then(Value::as_str)
        .unwrap_or("")
}

/// Counts from the output of `journalctl -p err -o json`: (all errors, kernel errors, NVIDIA
/// driver errors). Lines that are not JSON are ignored.
pub fn count_error_entries(output: &str) -> (u64, u64, u64) {
    let (mut all, mut kernel, mut nvidia) = (0, 0, 0);
    for entry in output
        .lines()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
    {
        all += 1;
        if transport(&entry) == "kernel" {
            kernel += 1;
            if message(&entry).contains("NVRM:") {
                nvidia += 1;
            }
        }
    }
    (all, kernel, nvidia)
}

/// Counts SELinux denials in the output of `journalctl _TRANSPORT=audit -o json`.
pub fn count_avc_denials(output: &str) -> u64 {
    output
        .lines()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .filter(|e| {
            let m = message(e);
            m.contains("avc:") && m.contains("denied")
        })
        .count() as u64
}

/// Counts JSON entries in a `journalctl -o json` output.
pub fn count_entries(output: &str) -> u64 {
    output
        .lines()
        .filter(|l| serde_json::from_str::<Value>(l).is_ok())
        .count() as u64
}

/// NVMe values from `nvme smart-log -o json`. nvme-cli reports the composite temperature in
/// kelvin; a value above 200 is converted to Celsius.
pub fn nvme_from_smart_log(name: &str, text: &str) -> Nvme {
    let v: Value = serde_json::from_str(text).unwrap_or(Value::Null);
    let temp_c = v["temperature"]
        .as_i64()
        .map(|t| if t > 200 { t - 273 } else { t });
    Nvme {
        name: name.to_owned(),
        wear_pct: v["percent_used"].as_u64(),
        media_errors: v["media_errors"].as_u64(),
        temp_c,
    }
}

/// True when `bootc status --format json` reports a staged deployment.
pub fn bootc_staged(text: &str) -> Option<bool> {
    let v: Value = serde_json::from_str(text).ok()?;
    Some(!v.get("status")?.get("staged").is_none_or(Value::is_null))
}

/// The value of a top-level `key = YYYY-MM-DD` line of a small TOML file, with or without
/// quotes. Enough for `/etc/zeroos/private-layer.toml` (`token_expires = <date>`, OS-60)
/// without a TOML library.
pub fn toml_date_value<'a>(text: &'a str, key: &str) -> Option<&'a str> {
    text.lines().find_map(|line| {
        let (k, v) = line.split_once('=')?;
        (k.trim() == key).then(|| v.split('#').next().unwrap_or("").trim().trim_matches('"'))
    })
}

/// Number of changed files in `ostree admin config-diff` output (one non-empty line each).
pub fn config_diff_count(text: &str) -> u64 {
    text.lines().filter(|l| !l.trim().is_empty()).count() as u64
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates_round_trip() {
        assert_eq!(days_from_civil(1970, 1, 1), 0);
        assert_eq!(
            civil_from_days(days_from_civil(2026, 11, 30)),
            (2026, 11, 30)
        );
        assert_eq!(civil_from_days(days_from_civil(2028, 2, 29)), (2028, 2, 29));
        let secs = 1_796_040_000; // 2026-11-30T12:00:00Z
        assert_eq!(format_rfc3339(secs), "2026-11-30T12:00:00Z");
        assert_eq!(parse_rfc3339("2026-11-30T12:00:00Z"), Some(secs));
        assert_eq!(parse_date("2027-02-28"), Some(days_from_civil(2027, 2, 28)));
        assert_eq!(parse_date("2027-13-01"), None);
    }

    #[test]
    fn psi() {
        let t = "some avg10=0.00 avg60=1.25 avg300=0.40 total=12\nfull avg10=0.00 avg60=0.50 avg300=0.00 total=3\n";
        assert_eq!(psi_some_avg60(t), Some(1.25));
        assert_eq!(psi_some_avg60(""), None);
    }

    #[test]
    fn secure_boot() {
        assert_eq!(secure_boot_from_efivar(&[6, 0, 0, 0, 1]), Some(true));
        assert_eq!(secure_boot_from_efivar(&[6, 0, 0, 0, 0]), Some(false));
        assert_eq!(secure_boot_from_efivar(&[6]), None);
    }

    #[test]
    fn btrfs() {
        let t = "write_errs 0\nread_errs 2\nflush_errs 0\ncorruption_errs 1\ngeneration_errs 0\n";
        assert_eq!(btrfs_error_sum(t), Some(3));
        assert_eq!(btrfs_error_sum(""), None);
    }

    #[test]
    fn journal_counts() {
        let err = concat!(
            r#"{"PRIORITY":"3","_TRANSPORT":"kernel","MESSAGE":"NVRM: Xid 79"}"#,
            "\n",
            r#"{"PRIORITY":"3","_TRANSPORT":"kernel","MESSAGE":"i915 error"}"#,
            "\n",
            r#"{"PRIORITY":"3","_TRANSPORT":"journal","MESSAGE":[1,2,3]}"#,
            "\n",
            "not json\n"
        );
        assert_eq!(count_error_entries(err), (3, 2, 1));
        let audit = concat!(
            r#"{"MESSAGE":"avc:  denied  { read } for pid=1"}"#,
            "\n",
            r#"{"MESSAGE":"avc:  granted  { setenforce }"}"#,
            "\n"
        );
        assert_eq!(count_avc_denials(audit), 1);
        assert_eq!(count_entries("{}\n{}\n\n"), 2);
    }

    #[test]
    fn nvme() {
        let t = r#"{"critical_warning":0,"temperature":311,"percent_used":4,"media_errors":0}"#;
        let n = nvme_from_smart_log("nvme0", t);
        assert_eq!(
            (n.wear_pct, n.media_errors, n.temp_c),
            (Some(4), Some(0), Some(38))
        );
        assert_eq!(nvme_from_smart_log("nvme0", "x").wear_pct, None);
    }

    #[test]
    fn bootc() {
        assert_eq!(
            bootc_staged(r#"{"status":{"staged":{"image":{}},"booted":{}}}"#),
            Some(true)
        );
        assert_eq!(
            bootc_staged(r#"{"status":{"staged":null,"booted":{}}}"#),
            Some(false)
        );
        assert_eq!(bootc_staged(r#"{"status":{"booted":{}}}"#), Some(false));
        assert_eq!(bootc_staged("nope"), None);
    }

    #[test]
    fn config_diff() {
        assert_eq!(config_diff_count("M    hosts\nA    zeroos/x.toml\n\n"), 2);
    }

    #[test]
    fn toml_date() {
        let t = "version = 1\nimage = \"ghcr.io/nyharena25/zeroos-private-layer\"\ntoken_expires = 2027-02-28 # renew\n";
        assert_eq!(toml_date_value(t, "token_expires"), Some("2027-02-28"));
        assert_eq!(
            toml_date_value("token_expires = \"2027-02-28\"", "token_expires"),
            Some("2027-02-28")
        );
        assert_eq!(toml_date_value(t, "missing"), None);
    }
}
