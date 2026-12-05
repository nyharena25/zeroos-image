//! `zeroos-postinstall`: the interactive, idempotent root tool run once after the first boot of
//! a fresh ZeroOS installation.
//!
//! Design: `docs/os/components/zeroos-postinstall.md`, version 1 (approved by OS-191; tool
//! decided by OS-129; Rust per OS-79). It completes what Anaconda does not automate on a disk
//! shared with Windows:
//!
//! - **Phase A** ([`phase_a`]): the six Btrfs subvolumes of `docs/os/04` plus a nested
//!   `<user>/.cache` per user, their `/etc/fstab` block ([`fstab`]) and the `snapper` `home`
//!   configuration ([`snapper`]).
//! - **Phase B** ([`phase_b`]): UEFI/MOK readiness, TPM2 + PIN enrolment, recovery key and the
//!   offline LUKS header backup ([`luks`]).
//! - The non-secret completion marker ([`marker`]) and the read-only `--check` ([`check`]).
//!
//! Every external program runs through the [`runner::Runner`] trait by absolute path with a
//! fixed argument vector, never through a shell (AGENTS.md section 3); every file change goes
//! through the [`fsops::Fs`] trait. Both are mocked in the unit tests (V-IM83). Secrets
//! (passphrase, PIN, recovery key) never pass through this process: `systemd-cryptenroll`
//! inherits the owner's terminal (V-IM84).

pub mod check;
pub mod cli;
pub mod exec;
pub mod fsops;
pub mod fstab;
pub mod luks;
pub mod marker;
pub mod mountinfo;
pub mod phase_a;
pub mod phase_b;
pub mod runner;
pub mod snapper;
pub mod storage;
pub mod subvol;

#[cfg(test)]
pub(crate) mod testing;

use std::fmt;

/// Exit code: everything is complete (or the requested step finished).
pub const EXIT_COMPLETE: u8 = 0;
/// Exit code: a step is still open (reboot, firmware, TPM, owner abort).
pub const EXIT_INCOMPLETE: u8 = 1;
/// Exit code: an error; nothing unsafe was done.
pub const EXIT_ERROR: u8 = 2;

/// Private working directory under `/run`, mode `0700` (design section 4).
pub const RUN_DIR: &str = "/run/zeroos-postinstall";
/// Temporary mount point of the Btrfs top-level (`subvolid=5`), removed on exit.
pub const TOP_MOUNT: &str = "/run/zeroos-postinstall/btrfs-top";
/// Advisory lock held for the whole of a mutating run (design section 12).
pub const LOCK_PATH: &str = "/run/zeroos-postinstall/lock";

/// An error that stops the run with exit code 2.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Error(pub String);

impl Error {
    /// Builds an error from any message.
    pub fn new(msg: impl Into<String>) -> Self {
        Error(msg.into())
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Error {}

impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Self {
        Error(e.to_string())
    }
}

/// Result type of this crate.
pub type Result<T> = std::result::Result<T, Error>;
