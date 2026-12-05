//! The `snapper` configuration of the `home` subvolume (design section 4; `docs/os/04`,
//! OS-123).

use std::collections::HashMap;

use crate::runner::{Cmd, bin};

/// Name of the snapper configuration.
pub const CONFIG_NAME: &str = "home";
/// Path of the configuration file snapper writes.
pub const CONFIG_PATH: &str = "/etc/snapper/configs/home";
/// The subvolume the configuration covers.
pub const SUBVOLUME: &str = "/var/home";

/// The values the design requires, in order. `ALLOW_USERS` is empty so no user, the owner
/// included, can compare or delete snapshots without root (OS-123).
pub const SETTINGS: [(&str, &str); 7] = [
    ("ALLOW_USERS", ""),
    ("TIMELINE_CREATE", "yes"),
    ("TIMELINE_LIMIT_HOURLY", "24"),
    ("TIMELINE_LIMIT_DAILY", "7"),
    ("TIMELINE_LIMIT_WEEKLY", "4"),
    ("TIMELINE_LIMIT_MONTHLY", "0"),
    ("TIMELINE_LIMIT_YEARLY", "0"),
];

/// Parses a snapper configuration (`KEY="value"` lines) into a map.
pub fn parse(text: &str) -> HashMap<String, String> {
    text.lines()
        .map(str::trim)
        .filter(|l| !l.starts_with('#'))
        .filter_map(|l| l.split_once('='))
        .map(|(k, v)| (k.trim().to_string(), v.trim().trim_matches('"').to_string()))
        .collect()
}

/// The required settings that are missing or different in `text`.
pub fn missing_settings(text: &str) -> Vec<(&'static str, &'static str)> {
    let cur = parse(text);
    SETTINGS
        .iter()
        .copied()
        .filter(|(k, v)| cur.get(*k).map(String::as_str) != Some(*v))
        .collect()
}

/// True when every required setting has its value.
pub fn is_ready(text: &str) -> bool {
    missing_settings(text).is_empty()
}

/// `snapper --no-dbus -c home create-config /var/home`.
pub fn create_config_cmd() -> Cmd {
    Cmd::new(
        bin::SNAPPER,
        &["--no-dbus", "-c", CONFIG_NAME, "create-config", SUBVOLUME],
    )
}

/// `snapper --no-dbus -c home set-config KEY=value …` for the given settings.
pub fn set_config_cmd(settings: &[(&str, &str)]) -> Cmd {
    let mut args = vec![
        "--no-dbus".to_string(),
        "-c".to_string(),
        CONFIG_NAME.to_string(),
        "set-config".to_string(),
    ];
    args.extend(settings.iter().map(|(k, v)| format!("{k}={v}")));
    Cmd {
        program: bin::SNAPPER,
        args,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DEFAULT_TEMPLATE: &str = "\
# subvolume to snapshot
SUBVOLUME=\"/var/home\"
ALLOW_USERS=\"\"
TIMELINE_CREATE=\"yes\"
TIMELINE_LIMIT_HOURLY=\"10\"
TIMELINE_LIMIT_DAILY=\"10\"
TIMELINE_LIMIT_WEEKLY=\"0\"
TIMELINE_LIMIT_MONTHLY=\"10\"
TIMELINE_LIMIT_YEARLY=\"10\"
";

    #[test]
    fn finds_the_values_that_differ() {
        let m = missing_settings(DEFAULT_TEMPLATE);
        let keys: Vec<_> = m.iter().map(|(k, _)| *k).collect();
        assert_eq!(
            keys,
            [
                "TIMELINE_LIMIT_HOURLY",
                "TIMELINE_LIMIT_DAILY",
                "TIMELINE_LIMIT_WEEKLY",
                "TIMELINE_LIMIT_MONTHLY",
                "TIMELINE_LIMIT_YEARLY"
            ]
        );
        assert!(!is_ready(DEFAULT_TEMPLATE));
    }

    #[test]
    fn ready_when_every_value_matches() {
        let text: String = SETTINGS
            .iter()
            .map(|(k, v)| format!("{k}=\"{v}\"\n"))
            .collect();
        assert!(is_ready(&text));
        assert!(!is_ready(
            &text.replace("ALLOW_USERS=\"\"", "ALLOW_USERS=\"owner\"")
        ));
    }

    #[test]
    fn set_config_arguments() {
        assert_eq!(
            set_config_cmd(&SETTINGS[..2]).to_string(),
            "/usr/bin/snapper --no-dbus -c home set-config ALLOW_USERS= TIMELINE_CREATE=yes"
        );
    }
}
