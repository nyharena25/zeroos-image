//! File-system access behind a trait, so Phase A and the checks can be tested on an in-memory
//! tree and `--dry-run` can be shown to write nothing (V-IM83).

use std::fs;
use std::io::{self, Write};
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::Path;

/// Inode number of the root directory of every Btrfs subvolume (`BTRFS_FIRST_FREE_OBJECTID`).
pub const BTRFS_SUBVOL_ROOT_INO: u64 = 256;

/// What a path is, as far as this tool cares.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// Nothing at that path.
    Missing,
    /// The root directory of a Btrfs subvolume.
    Subvolume,
    /// A plain directory.
    Directory,
    /// A symbolic link (never followed).
    Symlink,
    /// A regular file or any other kind of node.
    Other,
}

/// Owner, group and mode of a path.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Owner {
    /// Numeric user ID.
    pub uid: u32,
    /// Numeric group ID.
    pub gid: u32,
    /// Permission bits (`0o7777` mask).
    pub mode: u32,
}

/// File-system reads and writes. Writes are only ever called by [`crate::exec::Exec`], which
/// skips them under `--dry-run`.
pub trait Fs {
    /// Reads a whole text file.
    fn read_to_string(&self, path: &Path) -> io::Result<String>;
    /// Classifies a path without following a final symbolic link. A missing path is
    /// `Ok(Kind::Missing)`, not an error.
    fn kind(&self, path: &Path) -> io::Result<Kind>;
    /// Names of the sub-directories of `dir` (symbolic links and names starting with `.`
    /// excluded), sorted.
    fn list_dirs(&self, dir: &Path) -> io::Result<Vec<String>>;
    /// Owner, group and mode of a path (not following a final symbolic link).
    fn owner(&self, path: &Path) -> io::Result<Owner>;
    /// Device number (`st_dev`) of the file system holding `path`.
    fn device(&self, path: &Path) -> io::Result<u64>;
    /// Size in bytes of a regular file.
    fn size(&self, path: &Path) -> io::Result<u64>;
    /// The absolute path with every symbolic link and `..` resolved.
    fn canonicalize(&self, path: &Path) -> io::Result<std::path::PathBuf>;
    /// True when the directory exists and holds at least one entry.
    fn dir_has_entries(&self, dir: &Path) -> io::Result<bool>;
    /// Writes a new file with `mode`, flushed to disk; an existing file is replaced.
    fn write_file(&self, path: &Path, contents: &str, mode: u32) -> io::Result<()>;
    /// Creates a directory and its missing parents; the last component gets `mode`.
    fn create_dir_all(&self, path: &Path, mode: u32) -> io::Result<()>;
    /// Removes an empty directory.
    fn remove_dir(&self, path: &Path) -> io::Result<()>;
    /// Removes a file.
    fn remove_file(&self, path: &Path) -> io::Result<()>;
    /// Renames within one file system (`rename(2)`).
    fn rename(&self, from: &Path, to: &Path) -> io::Result<()>;
    /// Changes the owner and group of a path.
    fn chown(&self, path: &Path, uid: u32, gid: u32) -> io::Result<()>;
    /// Changes the permission bits of a path.
    fn chmod(&self, path: &Path, mode: u32) -> io::Result<()>;
}

/// The real file system.
#[derive(Debug, Default, Clone, Copy)]
pub struct RealFs;

impl Fs for RealFs {
    fn read_to_string(&self, path: &Path) -> io::Result<String> {
        fs::read_to_string(path)
    }

    fn kind(&self, path: &Path) -> io::Result<Kind> {
        let md = match fs::symlink_metadata(path) {
            Ok(md) => md,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Kind::Missing),
            Err(e) => return Err(e),
        };
        let ft = md.file_type();
        if ft.is_symlink() {
            return Ok(Kind::Symlink);
        }
        if !ft.is_dir() {
            return Ok(Kind::Other);
        }
        // A subvolume root has inode 256 and its own anonymous device number, different from
        // its parent's (the parent check rules out inode 256 on another file system).
        let parent_dev = path
            .parent()
            .and_then(|p| fs::symlink_metadata(p).ok())
            .map(|p| p.dev());
        if md.ino() == BTRFS_SUBVOL_ROOT_INO && parent_dev != Some(md.dev()) {
            Ok(Kind::Subvolume)
        } else {
            Ok(Kind::Directory)
        }
    }

    fn list_dirs(&self, dir: &Path) -> io::Result<Vec<String>> {
        let mut names = Vec::new();
        for entry in fs::read_dir(dir)? {
            let entry = entry?;
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.starts_with('.') {
                continue;
            }
            if entry.file_type()?.is_dir() {
                names.push(name);
            }
        }
        names.sort();
        Ok(names)
    }

    fn owner(&self, path: &Path) -> io::Result<Owner> {
        let md = fs::symlink_metadata(path)?;
        Ok(Owner {
            uid: md.uid(),
            gid: md.gid(),
            mode: md.mode() & 0o7777,
        })
    }

    fn device(&self, path: &Path) -> io::Result<u64> {
        Ok(fs::metadata(path)?.dev())
    }

    fn size(&self, path: &Path) -> io::Result<u64> {
        Ok(fs::metadata(path)?.len())
    }

    fn canonicalize(&self, path: &Path) -> io::Result<std::path::PathBuf> {
        fs::canonicalize(path)
    }

    fn dir_has_entries(&self, dir: &Path) -> io::Result<bool> {
        match fs::read_dir(dir) {
            Ok(mut it) => Ok(it.next().is_some()),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
            Err(e) => Err(e),
        }
    }

    fn write_file(&self, path: &Path, contents: &str, mode: u32) -> io::Result<()> {
        let mut f = fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .open(path)?;
        f.set_permissions(fs::Permissions::from_mode(mode))?;
        f.write_all(contents.as_bytes())?;
        f.sync_all()
    }

    fn create_dir_all(&self, path: &Path, mode: u32) -> io::Result<()> {
        if !path.exists() {
            fs::create_dir_all(path)?;
            fs::set_permissions(path, fs::Permissions::from_mode(mode))?;
        }
        Ok(())
    }

    fn remove_dir(&self, path: &Path) -> io::Result<()> {
        fs::remove_dir(path)
    }

    fn remove_file(&self, path: &Path) -> io::Result<()> {
        fs::remove_file(path)
    }

    fn rename(&self, from: &Path, to: &Path) -> io::Result<()> {
        fs::rename(from, to)
    }

    fn chown(&self, path: &Path, uid: u32, gid: u32) -> io::Result<()> {
        std::os::unix::fs::lchown(path, Some(uid), Some(gid))
    }

    fn chmod(&self, path: &Path, mode: u32) -> io::Result<()> {
        fs::set_permissions(path, fs::Permissions::from_mode(mode))
    }
}
