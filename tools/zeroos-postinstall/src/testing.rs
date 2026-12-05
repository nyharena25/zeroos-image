//! Test doubles for the runner and the file system (V-IM83).

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::io;
use std::path::{Path, PathBuf};

use crate::fsops::{Fs, Kind, Owner};
use crate::runner::{Cmd, Io, Output, Runner};

/// A runner answering by command-line prefix and recording every call.
pub struct MockRunner {
    rules: Vec<(String, Output)>,
    calls: RefCell<Vec<String>>,
}

impl MockRunner {
    pub fn new() -> Self {
        MockRunner {
            rules: Vec::new(),
            calls: RefCell::new(Vec::new()),
        }
    }

    /// Answers `out` to any command whose display form starts with `prefix` (first match).
    pub fn on(mut self, prefix: &str, out: Output) -> Self {
        self.rules.push((prefix.to_string(), out));
        self
    }

    pub fn calls(&self) -> Vec<String> {
        self.calls.borrow().clone()
    }
}

impl Runner for MockRunner {
    fn run(&self, cmd: &Cmd, io: Io) -> io::Result<Output> {
        let line = cmd.to_string();
        let tag = if io == Io::Inherit { "[tty] " } else { "" };
        self.calls.borrow_mut().push(format!("{tag}{line}"));
        for (p, out) in &self.rules {
            if line.starts_with(p.as_str()) {
                return Ok(out.clone());
            }
        }
        Ok(Output::failed(1, "unmocked command"))
    }
}

/// An in-memory tree that records every write call.
#[derive(Default)]
pub struct MockFs {
    pub files: RefCell<BTreeMap<PathBuf, String>>,
    pub dirs: RefCell<BTreeSet<PathBuf>>,
    pub subvols: RefCell<BTreeSet<PathBuf>>,
    pub devs: RefCell<BTreeMap<PathBuf, u64>>,
    pub writes: RefCell<Vec<String>>,
}

impl MockFs {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_file(self, p: &str, s: &str) -> Self {
        self.files.borrow_mut().insert(p.into(), s.into());
        self
    }

    pub fn with_dir(self, p: &str) -> Self {
        self.dirs.borrow_mut().insert(p.into());
        self
    }

    pub fn with_subvol(self, p: &str) -> Self {
        self.subvols.borrow_mut().insert(p.into());
        self
    }

    pub fn with_dev(self, p: &str, dev: u64) -> Self {
        self.devs.borrow_mut().insert(p.into(), dev);
        self
    }

    fn log(&self, s: String) {
        self.writes.borrow_mut().push(s);
    }
}

fn nf() -> io::Error {
    io::Error::new(io::ErrorKind::NotFound, "not found")
}

impl Fs for MockFs {
    fn read_to_string(&self, path: &Path) -> io::Result<String> {
        self.files.borrow().get(path).cloned().ok_or_else(nf)
    }

    fn kind(&self, path: &Path) -> io::Result<Kind> {
        Ok(if self.subvols.borrow().contains(path) {
            Kind::Subvolume
        } else if self.dirs.borrow().contains(path) {
            Kind::Directory
        } else if self.files.borrow().contains_key(path) {
            Kind::Other
        } else {
            Kind::Missing
        })
    }

    fn list_dirs(&self, dir: &Path) -> io::Result<Vec<String>> {
        let mut v: Vec<String> = self
            .dirs
            .borrow()
            .iter()
            .chain(self.subvols.borrow().iter())
            .filter(|p| p.parent() == Some(dir))
            .filter_map(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()))
            .filter(|n| !n.starts_with('.'))
            .collect();
        v.sort();
        v.dedup();
        Ok(v)
    }

    fn owner(&self, _path: &Path) -> io::Result<Owner> {
        Ok(Owner {
            uid: 1000,
            gid: 1000,
            mode: 0o700,
        })
    }

    fn device(&self, path: &Path) -> io::Result<u64> {
        self.devs.borrow().get(path).copied().ok_or_else(nf)
    }

    fn size(&self, path: &Path) -> io::Result<u64> {
        Ok(self.read_to_string(path)?.len() as u64)
    }

    fn canonicalize(&self, path: &Path) -> io::Result<PathBuf> {
        Ok(path.to_path_buf())
    }

    fn dir_has_entries(&self, dir: &Path) -> io::Result<bool> {
        Ok(self
            .dirs
            .borrow()
            .iter()
            .chain(self.files.borrow().keys())
            .any(|p| p.parent() == Some(dir)))
    }

    fn write_file(&self, path: &Path, contents: &str, _mode: u32) -> io::Result<()> {
        self.log(format!("write {}", path.display()));
        self.files
            .borrow_mut()
            .insert(path.to_path_buf(), contents.to_string());
        Ok(())
    }

    fn create_dir_all(&self, path: &Path, _mode: u32) -> io::Result<()> {
        self.log(format!("mkdir {}", path.display()));
        self.dirs.borrow_mut().insert(path.to_path_buf());
        Ok(())
    }

    fn remove_dir(&self, path: &Path) -> io::Result<()> {
        self.log(format!("rmdir {}", path.display()));
        self.dirs.borrow_mut().remove(path);
        Ok(())
    }

    fn remove_file(&self, path: &Path) -> io::Result<()> {
        self.log(format!("rm {}", path.display()));
        self.files.borrow_mut().remove(path);
        Ok(())
    }

    fn rename(&self, from: &Path, to: &Path) -> io::Result<()> {
        self.log(format!("rename {} {}", from.display(), to.display()));
        let file = self.files.borrow_mut().remove(from);
        if let Some(s) = file {
            self.files.borrow_mut().insert(to.to_path_buf(), s);
        }
        let was_subvol = self.subvols.borrow_mut().remove(from);
        if was_subvol {
            self.subvols.borrow_mut().insert(to.to_path_buf());
        }
        let was_dir = self.dirs.borrow_mut().remove(from);
        if was_dir {
            self.dirs.borrow_mut().insert(to.to_path_buf());
        }
        Ok(())
    }

    fn chown(&self, path: &Path, uid: u32, gid: u32) -> io::Result<()> {
        self.log(format!("chown {} {uid}:{gid}", path.display()));
        Ok(())
    }

    fn chmod(&self, path: &Path, mode: u32) -> io::Result<()> {
        self.log(format!("chmod {} {mode:o}", path.display()));
        Ok(())
    }
}
