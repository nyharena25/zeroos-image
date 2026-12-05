//! Running external programs: one small trait, so the decision logic can be tested with mocked
//! outputs (V-IM83).
//!
//! Every program is named by an absolute path from [`bin`] and gets a fixed argument vector.
//! Nothing is ever passed to a shell (AGENTS.md section 3, design section 6).

use std::fmt;
use std::process::{Command, Stdio};

/// Absolute paths of the system programs this tool runs. On Fedora 45 `/usr/sbin` is merged
/// into `/usr/bin`, so every program lives under `/usr/bin`.
pub mod bin {
    /// `btrfs` from btrfs-progs.
    pub const BTRFS: &str = "/usr/bin/btrfs";
    /// `cp` from coreutils, used for seeding subvolumes with `-a --preserve=all`.
    pub const CP: &str = "/usr/bin/cp";
    /// `cryptsetup`.
    pub const CRYPTSETUP: &str = "/usr/bin/cryptsetup";
    /// `findmnt` from util-linux.
    pub const FINDMNT: &str = "/usr/bin/findmnt";
    /// `fwupdmgr` from fwupd.
    pub const FWUPDMGR: &str = "/usr/bin/fwupdmgr";
    /// `lsblk` from util-linux.
    pub const LSBLK: &str = "/usr/bin/lsblk";
    /// `mokutil`.
    pub const MOKUTIL: &str = "/usr/bin/mokutil";
    /// `mount` from util-linux.
    pub const MOUNT: &str = "/usr/bin/mount";
    /// `snapper`.
    pub const SNAPPER: &str = "/usr/bin/snapper";
    /// `systemctl`.
    pub const SYSTEMCTL: &str = "/usr/bin/systemctl";
    /// `systemd-cryptenroll`.
    pub const SYSTEMD_CRYPTENROLL: &str = "/usr/bin/systemd-cryptenroll";
    /// `umount` from util-linux.
    pub const UMOUNT: &str = "/usr/bin/umount";
}

/// One command line: an absolute program path and its arguments.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cmd {
    /// Absolute path of the program (one of [`bin`]).
    pub program: &'static str,
    /// The arguments, passed as they are (no shell, no globbing).
    pub args: Vec<String>,
}

impl Cmd {
    /// Builds a command from a program path and its arguments.
    pub fn new<S: AsRef<str>>(program: &'static str, args: &[S]) -> Self {
        Cmd {
            program,
            args: args.iter().map(|a| a.as_ref().to_string()).collect(),
        }
    }
}

impl fmt::Display for Cmd {
    /// A readable form for `--dry-run` and error messages only; it is never executed.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.program)?;
        for a in &self.args {
            let plain = !a.is_empty()
                && a.chars()
                    .all(|c| c.is_ascii_alphanumeric() || "-_./=:,@+".contains(c));
            if plain {
                write!(f, " {a}")?;
            } else {
                write!(f, " '{}'", a.replace('\'', r"'\''"))?;
            }
        }
        Ok(())
    }
}

/// How the child's standard streams are connected.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Io {
    /// Output captured for parsing; standard input is `/dev/null`; `LC_ALL=C`.
    Capture,
    /// Standard input, output and error inherited from the owner's terminal. Used for
    /// `systemd-cryptenroll`, so no secret ever passes through this process (V-IM84).
    Inherit,
}

/// What a finished command returned.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Output {
    /// The exit code, or `None` when the child was killed by a signal.
    pub code: Option<i32>,
    /// Captured standard output (empty with [`Io::Inherit`]).
    pub stdout: String,
    /// Captured standard error (empty with [`Io::Inherit`]).
    pub stderr: String,
}

impl Output {
    /// True when the command exited with status 0.
    pub fn success(&self) -> bool {
        self.code == Some(0)
    }

    /// A successful output with the given standard output (for tests and mocks).
    pub fn ok(stdout: &str) -> Self {
        Output {
            code: Some(0),
            stdout: stdout.to_string(),
            stderr: String::new(),
        }
    }

    /// A failed output with the given exit code and standard error (for tests and mocks).
    pub fn failed(code: i32, stderr: &str) -> Self {
        Output {
            code: Some(code),
            stdout: String::new(),
            stderr: stderr.to_string(),
        }
    }
}

/// Runs external programs. Implemented by [`SystemRunner`] and by mocks in the tests.
pub trait Runner {
    /// Runs `cmd` to completion. An `Err` means the program could not be started; a non-zero
    /// exit is an `Ok` whose [`Output::success`] is false.
    fn run(&self, cmd: &Cmd, io: Io) -> std::io::Result<Output>;
}

/// The real runner, built on `std::process::Command` (no shell).
#[derive(Debug, Default, Clone, Copy)]
pub struct SystemRunner;

impl Runner for SystemRunner {
    fn run(&self, cmd: &Cmd, io: Io) -> std::io::Result<Output> {
        let mut c = Command::new(cmd.program);
        c.args(&cmd.args);
        match io {
            Io::Capture => {
                c.env("LC_ALL", "C").stdin(Stdio::null());
                let out = c.output()?;
                Ok(Output {
                    code: out.status.code(),
                    stdout: String::from_utf8_lossy(&out.stdout).into_owned(),
                    stderr: String::from_utf8_lossy(&out.stderr).into_owned(),
                })
            }
            Io::Inherit => {
                let status = c
                    .stdin(Stdio::inherit())
                    .stdout(Stdio::inherit())
                    .stderr(Stdio::inherit())
                    .status()?;
                Ok(Output {
                    code: status.code(),
                    ..Output::default()
                })
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn display_quotes_only_unusual_arguments() {
        let c = Cmd::new(bin::CP, &["-a", "/var/home/.", "/run/x y/"]);
        assert_eq!(c.to_string(), "/usr/bin/cp -a /var/home/. '/run/x y/'");
    }

    #[test]
    fn every_program_path_is_absolute() {
        for p in [
            bin::BTRFS,
            bin::CP,
            bin::CRYPTSETUP,
            bin::FINDMNT,
            bin::FWUPDMGR,
            bin::LSBLK,
            bin::MOKUTIL,
            bin::MOUNT,
            bin::SNAPPER,
            bin::SYSTEMCTL,
            bin::SYSTEMD_CRYPTENROLL,
            bin::UMOUNT,
        ] {
            assert!(p.starts_with("/usr/bin/"), "{p}");
        }
    }
}
