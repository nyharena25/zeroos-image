//! The journal metrics entry (OS-170): one structured entry per run, sent with the journal's
//! native protocol, so `journalctl MESSAGE_ID=<id>` gives 30 days of local history.

use crate::{Health, Status};
use std::os::unix::net::UnixDatagram;

/// The fixed message ID of the metrics entries.
pub const METRICS_MESSAGE_ID: &str = "529698a03faa449387c9c8c29cc770ca";
/// The journal's native socket.
pub const JOURNAL_SOCKET: &str = "/run/systemd/journal/socket";

/// Builds the native-protocol datagram: one `KEY=value` line per field, numbers and state
/// words only. Unknown values are left out.
pub fn entry(h: &Health, status: Status) -> String {
    let mut fields: Vec<(&str, String)> = vec![
        (
            "MESSAGE",
            format!("zeroos-health status={}", status.as_str()),
        ),
        ("MESSAGE_ID", METRICS_MESSAGE_ID.to_owned()),
        ("PRIORITY", "6".to_owned()),
        ("SYSLOG_IDENTIFIER", "zeroos-health".to_owned()),
        ("ZEROOS_HEALTH_STATUS", status.as_str().to_owned()),
    ];
    let mut opt = |k: &'static str, v: Option<String>| {
        if let Some(v) = v {
            fields.push((k, v));
        }
    };
    opt("ZEROOS_POWER_W", h.battery_power_w.map(|v| v.to_string()));
    opt("ZEROOS_BATTERY_PCT", h.battery_pct.map(|v| v.to_string()));
    opt("ZEROOS_CPU_TEMP_C", h.cpu_temp_c.map(|v| v.to_string()));
    opt(
        "ZEROOS_MEM_PSI_AVG60",
        h.memory_pressure_avg60.map(|v| v.to_string()),
    );
    opt(
        "ZEROOS_DGPU",
        h.dgpu_runtime.clone().filter(|s| !s.contains('\n')),
    );
    opt("ZEROOS_VAR_USED_PCT", h.var_used_pct.map(|v| v.to_string()));
    fields.iter().map(|(k, v)| format!("{k}={v}\n")).collect()
}

/// Sends the entry; an error leaves `health.json` unaffected (design section 13).
pub fn send(h: &Health, status: Status) -> std::io::Result<()> {
    let sock = UnixDatagram::unbound()?;
    sock.send_to(entry(h, status).as_bytes(), JOURNAL_SOCKET)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn entry_fields() {
        let h = Health {
            battery_power_w: Some(12.9),
            battery_pct: Some(81),
            dgpu_runtime: Some("suspended".into()),
            ..Default::default()
        };
        let e = entry(&h, Status::Ok);
        assert!(e.contains("MESSAGE_ID=529698a03faa449387c9c8c29cc770ca\n"));
        assert!(e.contains("ZEROOS_POWER_W=12.9\n"));
        assert!(e.contains("ZEROOS_DGPU=suspended\n"));
        assert!(!e.contains("ZEROOS_CPU_TEMP_C"));
        assert!(e.lines().all(|l| l.contains('=')));
    }
}
