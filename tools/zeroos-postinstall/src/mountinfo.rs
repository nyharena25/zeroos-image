//! Parser for `/proc/self/mountinfo` (proc(5)) and lookups on it.

/// Where the kernel publishes this process's mount table.
pub const MOUNTINFO_PATH: &str = "/proc/self/mountinfo";

/// One line of `mountinfo`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MountEntry {
    /// Unique ID of the mount.
    pub mount_id: u32,
    /// ID of the parent mount.
    pub parent_id: u32,
    /// Major device number of the file system.
    pub major: u32,
    /// Minor device number of the file system.
    pub minor: u32,
    /// Path inside the file system that forms the root of this mount (unescaped).
    pub root: String,
    /// Mount point relative to the process root (unescaped).
    pub mount_point: String,
    /// File-system type, for example `btrfs`.
    pub fs_type: String,
    /// Mount source, for example `/dev/mapper/luks-…` (unescaped).
    pub source: String,
    /// Per-superblock options, for example `rw,…,subvolid=256,subvol=/home`.
    pub super_options: String,
}

impl MountEntry {
    /// The Btrfs subvolume path of this mount (`subvol=` option), for example `/home`.
    pub fn subvol(&self) -> Option<&str> {
        self.super_options
            .split(',')
            .find_map(|o| o.strip_prefix("subvol="))
    }
}

/// Undoes the octal escapes (`\040` space, `\011` tab, `\012` newline, `\134` backslash).
pub fn unescape(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'\\'
            && i + 3 < b.len()
            && b[i + 1..i + 4].iter().all(|c| (b'0'..=b'7').contains(c))
        {
            let v = (b[i + 1] - b'0') as u32 * 64
                + (b[i + 2] - b'0') as u32 * 8
                + (b[i + 3] - b'0') as u32;
            if v <= 0xff {
                out.push(v as u8);
                i += 4;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Parses the whole table. Fails with the line number on a malformed line.
pub fn parse(text: &str) -> Result<Vec<MountEntry>, String> {
    let mut entries = Vec::new();
    for (n, line) in text.lines().enumerate() {
        if line.trim().is_empty() {
            continue;
        }
        let bad = || format!("mountinfo line {}: malformed", n + 1);
        let (left, right) = line.split_once(" - ").ok_or_else(bad)?;
        let f: Vec<&str> = left.split(' ').collect();
        let r: Vec<&str> = right.split(' ').collect();
        if f.len() < 6 || r.len() < 3 {
            return Err(bad());
        }
        let (major, minor) = f[2].split_once(':').ok_or_else(bad)?;
        entries.push(MountEntry {
            mount_id: f[0].parse().map_err(|_| bad())?,
            parent_id: f[1].parse().map_err(|_| bad())?,
            major: major.parse().map_err(|_| bad())?,
            minor: minor.parse().map_err(|_| bad())?,
            root: unescape(f[3]),
            mount_point: unescape(f[4]),
            fs_type: r[0].to_string(),
            source: unescape(r[1]),
            super_options: r[2].to_string(),
        });
    }
    Ok(entries)
}

/// True when `mount_point` is `path` or one of its ancestors.
fn covers(mount_point: &str, path: &str) -> bool {
    mount_point == "/"
        || path == mount_point
        || (path.starts_with(mount_point) && path.as_bytes().get(mount_point.len()) == Some(&b'/'))
}

/// The mount that holds `path` (an absolute, canonical path): the longest covering mount
/// point; among equal ones the last listed (the top of an over-mount stack).
pub fn containing<'a>(entries: &'a [MountEntry], path: &str) -> Option<&'a MountEntry> {
    let mut best: Option<&MountEntry> = None;
    for e in entries {
        if covers(&e.mount_point, path)
            && best.is_none_or(|b| e.mount_point.len() >= b.mount_point.len())
        {
            best = Some(e);
        }
    }
    best
}

/// The topmost mount whose mount point is exactly `path`, if any.
pub fn at<'a>(entries: &'a [MountEntry], path: &str) -> Option<&'a MountEntry> {
    entries.iter().rev().find(|e| e.mount_point == path)
}

/// True when `path` is currently a mount of the Btrfs subvolume `/<name>`.
pub fn mounted_from_subvol(entries: &[MountEntry], path: &str, name: &str) -> bool {
    at(entries, path).is_some_and(|e| {
        e.fs_type == "btrfs" && e.subvol().map(|s| s.trim_start_matches('/')) == Some(name)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A Fedora Atomic style table: the `root` subvolume at /sysroot, /var a bind mount of the
    /// deployment's var, /var/home its own subvolume, a USB stick and /tmp.
    pub const SAMPLE: &str = "\
22 1 0:33 /root/ostree/deploy/default/deploy/abc.0 / ro,relatime shared:1 - btrfs /dev/mapper/luks-1111 rw,seclabel,compress=zstd:1,ssd,discard=async,space_cache=v2,subvolid=256,subvol=/root
23 22 0:33 /root /sysroot ro,relatime shared:2 - btrfs /dev/mapper/luks-1111 rw,seclabel,compress=zstd:1,subvolid=256,subvol=/root
45 22 0:33 /root/ostree/deploy/default/var /var rw,relatime shared:5 - btrfs /dev/mapper/luks-1111 rw,seclabel,compress=zstd:1,subvolid=256,subvol=/root
50 45 0:40 / /var/home rw,noatime shared:9 - btrfs /dev/mapper/luks-1111 rw,seclabel,compress=zstd:1,subvolid=257,subvol=/home
60 22 0:45 / /tmp rw,nosuid,nodev shared:12 - tmpfs tmpfs rw,seclabel,size=4000000k
70 22 8:17 / /run/media/owner/My\\040Stick rw,nosuid,nodev shared:20 - exfat /dev/sdb1 rw,uid=1000
";

    #[test]
    fn parses_fields_and_unescapes() {
        let e = parse(SAMPLE).unwrap();
        assert_eq!(e.len(), 6);
        assert_eq!(e[2].mount_point, "/var");
        assert_eq!(e[2].root, "/root/ostree/deploy/default/var");
        assert_eq!(e[2].fs_type, "btrfs");
        assert_eq!(e[2].source, "/dev/mapper/luks-1111");
        assert_eq!(e[2].subvol(), Some("/root"));
        assert_eq!((e[5].major, e[5].minor), (8, 17));
        assert_eq!(e[5].mount_point, "/run/media/owner/My Stick");
    }

    #[test]
    fn rejects_malformed_lines() {
        assert!(parse("22 1 0:33 / /\n").is_err());
        assert!(parse("x 1 0:33 / / rw - btrfs /dev/x rw\n").is_err());
    }

    #[test]
    fn containing_picks_the_longest_mount_point() {
        let e = parse(SAMPLE).unwrap();
        assert_eq!(containing(&e, "/var").unwrap().mount_id, 45);
        assert_eq!(containing(&e, "/var/home/owner").unwrap().mount_id, 50);
        assert_eq!(containing(&e, "/var/homeless").unwrap().mount_id, 45);
        assert_eq!(containing(&e, "/etc").unwrap().mount_id, 22);
        assert_eq!(containing(&e, "/tmp/x").unwrap().fs_type, "tmpfs");
    }

    #[test]
    fn subvolume_mount_detection() {
        let e = parse(SAMPLE).unwrap();
        assert!(mounted_from_subvol(&e, "/var/home", "home"));
        assert!(!mounted_from_subvol(&e, "/var/log", "log"));
        assert!(!mounted_from_subvol(&e, "/var", "var"));
    }

    #[test]
    fn unescape_leaves_plain_backslashes() {
        assert_eq!(unescape(r"a\040b"), "a b");
        assert_eq!(unescape(r"a\b"), r"a\b");
        assert_eq!(unescape(r"a\13"), r"a\13");
    }
}
