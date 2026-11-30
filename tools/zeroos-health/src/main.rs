//! `zeroos-health`: writes the ZeroOS health state to `/run/zeroos/health.json` and one
//! journal metrics entry, exiting 0 (ok), 1 (degraded) or 2 (failed).
//! `zeroos-health privileged` (root only) writes `/run/zeroos/privileged.json`.
//! Design: docs/os/components/zeroos-health.md, version 2 (OS-182).

use std::path::Path;
use std::process::ExitCode;

use zeroos_health::{
    HEALTH_PATH, PRIVILEGED_PATH, collect, evaluate, health_json, metrics, parse, privileged,
    privileged_json, write_atomic,
};

const HELP: &str = "\
Usage: zeroos-health [privileged]

Without an argument (the 5-minute timer, as user zeroos-health): reads the system's state,
writes /run/zeroos/health.json and one journal entry, and exits 0 (ok), 1 (degraded) or
2 (failed). The reasons are listed in the file.

privileged (root only, the daily timer): writes the /etc drift count, the /boot check and
NVMe health to /run/zeroos/privileged.json and exits 0; exits 2 when not root.

Options:
  -h, --help  print this help
  --version   print the version
";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args
        .iter()
        .map(String::as_str)
        .collect::<Vec<_>>()
        .as_slice()
    {
        [] => main_run(),
        ["privileged"] => privileged_run(),
        ["-h"] | ["--help"] => {
            print!("{HELP}");
            ExitCode::SUCCESS
        }
        ["--version"] => {
            println!("zeroos-health {}", env!("CARGO_PKG_VERSION"));
            ExitCode::SUCCESS
        }
        other => {
            eprintln!("zeroos-health: unknown arguments {other:?}\n\n{HELP}");
            ExitCode::from(2)
        }
    }
}

fn main_run() -> ExitCode {
    let health = collect::collect_all();
    let (status, _) = evaluate(&health);
    let ts = parse::format_rfc3339(collect::now_secs());
    let text = format!("{}\n", health_json(&health, &ts));
    if let Err(e) = write_atomic(Path::new(HEALTH_PATH), &text) {
        eprintln!("zeroos-health: cannot write {HEALTH_PATH}: {e}");
        return ExitCode::from(2);
    }
    if let Err(e) = metrics::send(&health, status) {
        eprintln!("zeroos-health: journal metrics entry skipped: {e}");
    }
    ExitCode::from(status.exit_code())
}

fn privileged_run() -> ExitCode {
    if !privileged::is_root() {
        eprintln!("zeroos-health: privileged mode needs root");
        return ExitCode::from(2);
    }
    let p = privileged::collect();
    let ts = parse::format_rfc3339(collect::now_secs());
    let text = format!("{}\n", privileged_json(&p, &ts));
    match write_atomic(Path::new(PRIVILEGED_PATH), &text) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("zeroos-health: cannot write {PRIVILEGED_PATH}: {e}");
            ExitCode::from(2)
        }
    }
}
