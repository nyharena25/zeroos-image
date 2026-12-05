//! The single gate between decisions and changes: every command that changes the system and
//! every file write goes through [`Exec`], which only prints it under `--dry-run`.

use std::path::Path;

use crate::fsops::Fs;
use crate::runner::{Cmd, Io, Output, Runner};
use crate::{Error, Result};

/// Runs reads always and changes only when not in dry-run mode.
pub struct Exec<'a> {
    /// The command runner.
    pub runner: &'a dyn Runner,
    /// The file system.
    pub fs: &'a dyn Fs,
    /// When true, changes are printed as `would …` and never performed.
    pub dry_run: bool,
}

impl<'a> Exec<'a> {
    /// Builds an executor.
    pub fn new(runner: &'a dyn Runner, fs: &'a dyn Fs, dry_run: bool) -> Self {
        Exec {
            runner,
            fs,
            dry_run,
        }
    }

    /// Runs a read-only command with captured output, also under `--dry-run`. A non-zero exit
    /// is returned as an `Ok` output; only a failure to start is an error.
    pub fn read(&self, cmd: &Cmd) -> Result<Output> {
        self.runner
            .run(cmd, Io::Capture)
            .map_err(|e| Error::new(format!("cannot run {}: {e}", cmd.program)))
    }

    /// Runs a command that changes the system, with captured output. Fails on a non-zero
    /// exit, quoting the command's standard error. Under `--dry-run` it only prints.
    pub fn change(&self, cmd: &Cmd) -> Result<()> {
        if self.dry_run {
            println!("  would run: {cmd}");
            return Ok(());
        }
        let out = self.read(cmd)?;
        if out.success() {
            Ok(())
        } else {
            Err(Error::new(format!(
                "{cmd} failed (exit {}): {}",
                out.code.map_or("signal".to_string(), |c| c.to_string()),
                out.stderr.trim()
            )))
        }
    }

    /// Runs a command on the owner's terminal (inherited standard streams) and returns its
    /// exit code. Under `--dry-run` it only prints and returns `Ok(None)`.
    pub fn interactive(&self, cmd: &Cmd) -> Result<Option<i32>> {
        if self.dry_run {
            println!("  would run on the terminal: {cmd}");
            return Ok(None);
        }
        let out = self
            .runner
            .run(cmd, Io::Inherit)
            .map_err(|e| Error::new(format!("cannot run {}: {e}", cmd.program)))?;
        Ok(Some(out.code.unwrap_or(-1)))
    }

    /// Writes a file with `mode`.
    pub fn write_file(&self, path: &Path, contents: &str, mode: u32) -> Result<()> {
        if self.dry_run {
            println!(
                "  would write {} ({} bytes, mode {mode:o})",
                path.display(),
                contents.len()
            );
            return Ok(());
        }
        self.fs
            .write_file(path, contents, mode)
            .map_err(|e| Error::new(format!("cannot write {}: {e}", path.display())))
    }

    /// Creates a directory (and parents) with `mode`.
    pub fn mkdir(&self, path: &Path, mode: u32) -> Result<()> {
        if self.dry_run {
            println!(
                "  would create directory {} (mode {mode:o})",
                path.display()
            );
            return Ok(());
        }
        self.fs
            .create_dir_all(path, mode)
            .map_err(|e| Error::new(format!("cannot create {}: {e}", path.display())))
    }

    /// Renames a path.
    pub fn rename(&self, from: &Path, to: &Path) -> Result<()> {
        if self.dry_run {
            println!("  would rename {} to {}", from.display(), to.display());
            return Ok(());
        }
        self.fs.rename(from, to).map_err(|e| {
            Error::new(format!(
                "cannot rename {} to {}: {e}",
                from.display(),
                to.display()
            ))
        })
    }

    /// Sets owner, group and mode of a path.
    pub fn set_owner(&self, path: &Path, uid: u32, gid: u32, mode: u32) -> Result<()> {
        if self.dry_run {
            println!(
                "  would set {} to {uid}:{gid} mode {mode:o}",
                path.display()
            );
            return Ok(());
        }
        self.fs
            .chown(path, uid, gid)
            .and_then(|()| self.fs.chmod(path, mode))
            .map_err(|e| Error::new(format!("cannot set owner of {}: {e}", path.display())))
    }

    /// Removes a file this tool created (a rejected candidate file).
    pub fn remove_file(&self, path: &Path) -> Result<()> {
        if self.dry_run {
            println!("  would remove {}", path.display());
            return Ok(());
        }
        self.fs
            .remove_file(path)
            .map_err(|e| Error::new(format!("cannot remove {}: {e}", path.display())))
    }

    /// Removes an empty directory this tool created (the top-level mount point).
    pub fn remove_dir(&self, path: &Path) -> Result<()> {
        if self.dry_run {
            println!("  would remove directory {}", path.display());
            return Ok(());
        }
        self.fs
            .remove_dir(path)
            .map_err(|e| Error::new(format!("cannot remove {}: {e}", path.display())))
    }
}
