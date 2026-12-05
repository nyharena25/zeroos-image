//! The subvolume table of `docs/os/04` (design section 2) and the pure decisions on it.

use std::collections::BTreeSet;

use crate::fsops::Kind;
use crate::{Error, Result};

/// One top-level subvolume and where it is mounted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Target {
    /// Subvolume name directly under the Btrfs top-level (`subvolid=5`).
    pub name: &'static str,
    /// Mount point in `/etc/fstab`.
    pub mount_point: &'static str,
}

/// The six subvolumes of `docs/os/04`, in creation order.
pub const TARGETS: [Target; 6] = [
    Target {
        name: "home",
        mount_point: "/var/home",
    },
    Target {
        name: "models",
        mount_point: "/var/lib/zeroai-models",
    },
    Target {
        name: "zeroai",
        mount_point: "/var/lib/zeroai",
    },
    Target {
        name: "containers",
        mount_point: "/var/lib/containers",
    },
    Target {
        name: "log",
        mount_point: "/var/log",
    },
    Target {
        name: "cache",
        mount_point: "/var/cache",
    },
];

/// Suffix of a subvolume being seeded; renamed to its final name only after the copy
/// succeeded, so an interrupted copy is never mistaken for a finished subvolume.
pub const PARTIAL_SUFFIX: &str = ".zeroos-partial";
/// Name a plain per-user `.cache` directory is moved to when it is replaced by a subvolume.
/// It is never deleted by this tool.
pub const OLD_CACHE_NAME: &str = ".cache.zeroos-postinstall-old";

/// What Phase A does with one top-level target.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TopAction {
    /// The subvolume exists: left untouched (design section 2 invariant).
    Keep,
    /// The name is free: create the subvolume and seed it.
    Create,
}

/// Decides what to do with a top-level name, given what is there now. A plain directory, a
/// link or a file under the target name is refused: this tool never moves or deletes data at
/// the top-level.
pub fn classify(t: &Target, kind: Kind) -> Result<TopAction> {
    match kind {
        Kind::Subvolume => Ok(TopAction::Keep),
        Kind::Missing => Ok(TopAction::Create),
        Kind::Directory => Err(Error::new(format!(
            "the Btrfs top-level already has a plain directory named {:?}, not a subvolume; \
             refusing to touch it. Inspect it as root (mount -o subvolid=5 \
             /dev/mapper/luks-… /mnt), rename it by hand, then re-run",
            t.name
        ))),
        Kind::Symlink | Kind::Other => Err(Error::new(format!(
            "the Btrfs top-level already has a non-directory entry named {:?}; refusing to \
             touch it. Rename it by hand, then re-run",
            t.name
        ))),
    }
}

/// What to do with one user's `~/.cache` inside the `home` subvolume.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CacheAction {
    /// Already a subvolume.
    Keep,
    /// Missing: create an empty subvolume owned by the user, mode `0700`.
    Create,
    /// A plain directory: seed a new subvolume from it, then move the old directory aside to
    /// [`OLD_CACHE_NAME`] (kept, never deleted).
    Convert,
    /// A link or a file: left alone, with a warning.
    Skip,
}

/// Decides what to do with a user's `.cache`.
pub fn classify_cache(kind: Kind) -> CacheAction {
    match kind {
        Kind::Subvolume => CacheAction::Keep,
        Kind::Missing => CacheAction::Create,
        Kind::Directory => CacheAction::Convert,
        Kind::Symlink | Kind::Other => CacheAction::Skip,
    }
}

/// Parses `btrfs subvolume list -a <path>` into subvolume paths relative to the top-level,
/// for example `home` and `home/owner/.cache`.
pub fn parse_subvolume_list(text: &str) -> BTreeSet<String> {
    text.lines()
        .filter_map(|l| l.split_once(" path ").map(|(_, p)| p.trim()))
        .map(|p| p.strip_prefix("<FS_TREE>/").unwrap_or(p).to_string())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn existing_subvolumes_are_kept_and_missing_ones_created() {
        assert_eq!(classify(&TARGETS[0], Kind::Subvolume), Ok(TopAction::Keep));
        assert_eq!(classify(&TARGETS[1], Kind::Missing), Ok(TopAction::Create));
    }

    #[test]
    fn a_plain_directory_at_the_top_level_is_refused() {
        let e = classify(&TARGETS[4], Kind::Directory).unwrap_err();
        assert!(e.0.contains("plain directory named \"log\""));
        assert!(classify(&TARGETS[4], Kind::Other).is_err());
        assert!(classify(&TARGETS[4], Kind::Symlink).is_err());
    }

    #[test]
    fn cache_decisions() {
        assert_eq!(classify_cache(Kind::Subvolume), CacheAction::Keep);
        assert_eq!(classify_cache(Kind::Missing), CacheAction::Create);
        assert_eq!(classify_cache(Kind::Directory), CacheAction::Convert);
        assert_eq!(classify_cache(Kind::Symlink), CacheAction::Skip);
    }

    #[test]
    fn subvolume_list_paths() {
        let out = "\
ID 256 gen 900 top level 5 path <FS_TREE>/root
ID 257 gen 901 top level 5 path <FS_TREE>/home
ID 260 gen 905 top level 257 path <FS_TREE>/home/owner/.cache
";
        let s = parse_subvolume_list(out);
        assert!(s.contains("home"));
        assert!(s.contains("root"));
        assert!(s.contains("home/owner/.cache"));
        assert!(!s.contains("log"));
    }

    #[test]
    fn targets_match_docs_os_04() {
        let names: Vec<_> = TARGETS.iter().map(|t| t.name).collect();
        assert_eq!(
            names,
            ["home", "models", "zeroai", "containers", "log", "cache"]
        );
    }
}
