//! `zeroos-kconfig-check [--json]`: verifies that the running kernel provides every option
//! ZeroOS relies on. Exit 0: all present; 1: at least one missing; 2: no readable config.
//! Read-only (design: docs/os/components/zeroos-kconfig-check.md, OS-87).

use std::fs;
use std::process::ExitCode;

use zeroos_kconfig_check::{
    EXIT_UNREADABLE, candidate_paths, check, exit_code, json_report, json_unreadable, read_first,
    text_report,
};

const HELP: &str = "\
Usage: zeroos-kconfig-check [--json]

Checks that the running kernel's configuration sets every option ZeroOS relies on
(the core and hardware lists of docs/os/02-kernel.md) to y or m.

Reads /usr/lib/modules/<release>/config, else /boot/config-<release>, and
/sys/kernel/security/lsm. Changes nothing.

Options:
  --json      print one JSON object instead of text lines
  -h, --help  print this help
  --version   print the version

Exit status: 0 every option present; 1 at least one missing; 2 no readable config.
";

fn main() -> ExitCode {
    let mut json = false;
    for arg in std::env::args().skip(1) {
        match arg.as_str() {
            "--json" => json = true,
            "-h" | "--help" => {
                print!("{HELP}");
                return ExitCode::SUCCESS;
            }
            "--version" => {
                println!("zeroos-kconfig-check {}", env!("CARGO_PKG_VERSION"));
                return ExitCode::SUCCESS;
            }
            other => {
                eprintln!("zeroos-kconfig-check: unknown argument {other:?}\n\n{HELP}");
                return ExitCode::from(EXIT_UNREADABLE as u8);
            }
        }
    }

    // The kernel release, as `uname -r` prints it.
    let release = fs::read_to_string("/proc/sys/kernel/osrelease")
        .map(|s| s.trim().to_owned())
        .unwrap_or_default();
    let candidates = candidate_paths(&release);
    let lsms = fs::read_to_string("/sys/kernel/security/lsm").ok();

    let Some((path, config)) = read_first(&candidates) else {
        if json {
            println!("{}", json_unreadable(&release, &candidates));
        } else {
            eprintln!("no readable kernel config for {release}");
        }
        return ExitCode::from(EXIT_UNREADABLE as u8);
    };

    let results = check(&config);
    if json {
        println!(
            "{}",
            json_report(&release, &path, &results, lsms.as_deref())
        );
    } else {
        print!("{}", text_report(&results, lsms.as_deref()));
    }
    ExitCode::from(exit_code(&results) as u8)
}
