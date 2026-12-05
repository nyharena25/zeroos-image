//! The completion marker `/var/lib/zeroos/postinstall.json` (design section 4, schema `v: 1`).
//!
//! It holds timestamps and booleans only: never a secret, a key, a PIN, a passphrase or a path
//! (V-IM84).

use serde::{Deserialize, Serialize};

/// Path of the marker.
pub const MARKER_PATH: &str = "/var/lib/zeroos/postinstall.json";
/// Directory of the marker.
pub const MARKER_DIR: &str = "/var/lib/zeroos";
/// The schema version this tool writes and reads.
pub const SCHEMA_VERSION: u32 = 1;

/// Schema version 1 of `postinstall.json`; the field names are the design's.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Marker {
    /// Schema version, always 1.
    pub v: u32,
    /// UTC time of the last write, `YYYY-MM-DDTHH:MM:SSZ`.
    pub ts: String,
    /// The six subvolumes and the per-user `.cache` subvolumes exist.
    pub subvolumes_ready: bool,
    /// `/etc/fstab` has a line for each of the six mount points.
    pub fstab_ready: bool,
    /// `/etc/snapper/configs/home` exists with the design's values.
    pub snapper_ready: bool,
    /// A mount point is not yet backed by its subvolume: reboot to activate.
    pub reboot_recommended: bool,
    /// The LUKS2 header has a `systemd-tpm2` token.
    pub tpm2_pin_enrolled: bool,
    /// The LUKS2 header has a `systemd-recovery` token.
    pub recovery_key_present: bool,
    /// A header backup was written to verified external media.
    pub luks_header_backed_up: bool,
}

impl Marker {
    /// A marker with every flag false.
    pub fn empty(ts: String) -> Self {
        Marker {
            v: SCHEMA_VERSION,
            ts,
            subvolumes_ready: false,
            fstab_ready: false,
            snapper_ready: false,
            reboot_recommended: false,
            tpm2_pin_enrolled: false,
            recovery_key_present: false,
            luks_header_backed_up: false,
        }
    }

    /// Serialises to pretty JSON with a final newline.
    pub fn to_json(&self) -> String {
        let mut s = serde_json::to_string_pretty(self).expect("marker serialises");
        s.push('\n');
        s
    }

    /// Parses a marker, refusing other schema versions and unknown fields.
    pub fn from_json(text: &str) -> Result<Self, String> {
        let m: Marker = serde_json::from_str(text).map_err(|e| e.to_string())?;
        if m.v != SCHEMA_VERSION {
            return Err(format!("unsupported schema version {}", m.v));
        }
        Ok(m)
    }

    /// True when every step is complete and no reboot is pending.
    pub fn complete(&self) -> bool {
        self.subvolumes_ready
            && self.fstab_ready
            && self.snapper_ready
            && !self.reboot_recommended
            && self.tpm2_pin_enrolled
            && self.recovery_key_present
            && self.luks_header_backed_up
    }
}

/// Formats seconds since the Unix epoch as `YYYY-MM-DDTHH:MM:SSZ`.
pub fn format_rfc3339(secs: u64) -> String {
    let days = (secs / 86_400) as i64;
    let rem = secs % 86_400;
    // Howard Hinnant's civil_from_days.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z",
        rem / 3600,
        rem % 3600 / 60,
        rem % 60
    )
}

/// The current time as [`format_rfc3339`].
pub fn now() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    format_rfc3339(secs)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn serialises_exactly_the_schema_fields() {
        let m = Marker::empty("2026-12-05T10:00:00Z".into());
        let v: serde_json::Value = serde_json::from_str(&m.to_json()).unwrap();
        let mut keys: Vec<_> = v.as_object().unwrap().keys().cloned().collect();
        keys.sort();
        assert_eq!(
            keys,
            [
                "fstab_ready",
                "luks_header_backed_up",
                "reboot_recommended",
                "recovery_key_present",
                "snapper_ready",
                "subvolumes_ready",
                "tpm2_pin_enrolled",
                "ts",
                "v"
            ]
        );
        assert_eq!(v["v"], 1);
        assert!(m.to_json().ends_with('\n'));
    }

    #[test]
    fn round_trip_and_completion() {
        let mut m = Marker::empty("2026-12-05T10:00:00Z".into());
        assert!(!m.complete());
        m.subvolumes_ready = true;
        m.fstab_ready = true;
        m.snapper_ready = true;
        m.tpm2_pin_enrolled = true;
        m.recovery_key_present = true;
        m.luks_header_backed_up = true;
        assert!(m.complete());
        assert_eq!(Marker::from_json(&m.to_json()).unwrap(), m);
        m.reboot_recommended = true;
        assert!(!m.complete());
    }

    #[test]
    fn refuses_other_versions_and_extra_fields() {
        let mut j: serde_json::Value =
            serde_json::from_str(&Marker::empty("t".into()).to_json()).unwrap();
        j["v"] = 2.into();
        assert!(Marker::from_json(&j.to_string()).is_err());
        j["v"] = 1.into();
        j["backup_path"] = "/run/media/x".into();
        assert!(Marker::from_json(&j.to_string()).is_err());
    }

    #[test]
    fn rfc3339() {
        assert_eq!(format_rfc3339(0), "1970-01-01T00:00:00Z");
        assert_eq!(format_rfc3339(1_796_212_800), "2026-12-02T12:00:00Z");
    }
}
