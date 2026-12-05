//! Command-line parsing (design section 4):
//! `zeroos-postinstall [--check | --dry-run | --subvolumes-only] [--help | --version]`.

/// What the owner asked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// No flag: Phase A, then Phase B, interactively (root).
    Full,
    /// `--subvolumes-only`: Phase A only (root).
    SubvolumesOnly,
    /// `--check`: read the state and exit 0 (complete), 1 (incomplete) or 2 (error).
    Check,
    /// `--dry-run`: print the planned commands and writes; change nothing.
    DryRun,
    /// `--help`.
    Help,
    /// `--version`.
    Version,
}

impl Mode {
    /// True for the modes that change the system and therefore need root.
    pub fn mutates(self) -> bool {
        matches!(self, Mode::Full | Mode::SubvolumesOnly)
    }
}

/// The text of `--help`.
pub const HELP: &str = "\
Usage: sudo zeroos-postinstall [--check | --dry-run | --subvolumes-only]
       zeroos-postinstall --help | --version

Completes a fresh ZeroOS installation, once, after the first boot. Safe to re-run: every
step that is already done is skipped.

Without an option (root): Phase A, then Phase B.
  Phase A  creates the Btrfs subvolumes home, models, zeroai, containers, log, cache and a
           .cache subvolume per user, adds them to /etc/fstab and configures snapper for
           home (after the reboot that mounts /var/home).
  Phase B  checks firmware updates and MOK enrolment, enrols TPM2 + PIN (PCR 7) and a
           recovery key with systemd-cryptenroll on your terminal, and writes a LUKS header
           backup to external media.

Options:
  --check            read the state only; exit 0 complete, 1 incomplete, 2 error
  --dry-run          print what would be run and written; change nothing
  --subvolumes-only  run Phase A only (root)
  -h, --help         print this help
  --version          print the version

Exit codes: 0 complete, 1 a step is still open (reboot, firmware, TPM, abort), 2 error.
Status file: /var/lib/zeroos/postinstall.json (no secrets).
";

/// Parses the arguments (without the program name).
pub fn parse<S: AsRef<str>>(args: &[S]) -> Result<Mode, String> {
    let args: Vec<&str> = args.iter().map(AsRef::as_ref).collect();
    match args.as_slice() {
        [] => Ok(Mode::Full),
        ["--check"] => Ok(Mode::Check),
        ["--dry-run"] => Ok(Mode::DryRun),
        ["--subvolumes-only"] => Ok(Mode::SubvolumesOnly),
        ["-h"] | ["--help"] => Ok(Mode::Help),
        ["--version"] => Ok(Mode::Version),
        [one] => Err(format!("unknown option {one:?}")),
        _ => Err("at most one option is allowed".to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn modes() {
        assert_eq!(parse::<&str>(&[]), Ok(Mode::Full));
        assert_eq!(parse(&["--check"]), Ok(Mode::Check));
        assert_eq!(parse(&["--dry-run"]), Ok(Mode::DryRun));
        assert_eq!(parse(&["--subvolumes-only"]), Ok(Mode::SubvolumesOnly));
        assert_eq!(parse(&["-h"]), Ok(Mode::Help));
        assert_eq!(parse(&["--version"]), Ok(Mode::Version));
    }

    #[test]
    fn rejects_unknown_and_combined_options() {
        assert!(parse(&["--force"]).is_err());
        assert!(parse(&["--check", "--dry-run"]).is_err());
        assert!(parse(&["--dry-run", "--subvolumes-only"]).is_err());
    }

    #[test]
    fn only_full_and_subvolumes_only_mutate() {
        assert!(Mode::Full.mutates());
        assert!(Mode::SubvolumesOnly.mutates());
        assert!(!Mode::Check.mutates());
        assert!(!Mode::DryRun.mutates());
    }
}
