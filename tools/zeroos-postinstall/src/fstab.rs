//! The `# zeroos-postinstall` block of `/etc/fstab` (design section 4).
//!
//! The block is only ever appended. Existing lines are kept byte for byte, and a target whose
//! mount point already has a line (written by Anaconda, by hand, or by an earlier run) gets no
//! second line, so a re-run adds nothing.

use crate::subvol::Target;

/// Path of the mount table.
pub const FSTAB_PATH: &str = "/etc/fstab";
/// Candidate written and verified with `findmnt --verify` before it replaces `/etc/fstab`.
pub const FSTAB_CANDIDATE: &str = "/etc/fstab.zeroos-postinstall.new";
/// First words of the block's header comment.
pub const MARKER: &str = "# zeroos-postinstall";
/// Mount options of every subvolume (`docs/os/04`), before `subvol=`.
pub const OPTIONS: &str = "noatime,compress=zstd:1,discard=async";

/// The `/etc/fstab` line of one subvolume.
pub fn entry_line(uuid: &str, t: &Target) -> String {
    format!(
        "UUID={uuid} {} btrfs {OPTIONS},subvol={} 0 0",
        t.mount_point, t.name
    )
}

/// One active line of `/etc/fstab`, split into its first four fields.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Line {
    /// The mount point, octal escapes undone, without a trailing `/`.
    pub mount_point: String,
    /// The file-system type.
    pub fs_type: String,
    /// The mount options.
    pub options: String,
}

/// The active (non-comment) lines.
pub fn lines(text: &str) -> Vec<Line> {
    text.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .filter_map(|l| {
            let f: Vec<&str> = l.split_whitespace().collect();
            let mp = crate::mountinfo::unescape(f.get(1)?);
            let mp = if mp.len() > 1 {
                mp.trim_end_matches('/').to_string()
            } else {
                mp
            };
            Some(Line {
                mount_point: mp,
                fs_type: f.get(2).unwrap_or(&"").to_string(),
                options: f.get(3).unwrap_or(&"").to_string(),
            })
        })
        .collect()
}

/// True when a line already mounts the target: same mount point, or a Btrfs line naming the
/// same subvolume elsewhere (Anaconda may write `/home` with `subvol=home`, and `/home` is a
/// link to `/var/home` on Fedora Atomic; a second line would mount it twice).
pub fn covers(line: &Line, t: &Target) -> bool {
    line.mount_point == t.mount_point
        || (line.fs_type == "btrfs"
            && line.options.split(',').any(|o| {
                o.strip_prefix("subvol=")
                    .is_some_and(|v| v.trim_start_matches('/') == t.name)
            }))
}

/// The result of planning the block.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Plan {
    /// The new file text, or `None` when nothing needs adding.
    pub new_text: Option<String>,
    /// Targets that get a new line.
    pub added: Vec<Target>,
    /// Targets whose mount point already had a line (kept as it is).
    pub already_present: Vec<Target>,
}

/// Plans the update: appends one line per target no existing line covers ([`covers`]).
pub fn plan(existing: &str, uuid: &str, targets: &[Target]) -> Plan {
    let present = lines(existing);
    let (already_present, added): (Vec<Target>, Vec<Target>) = targets
        .iter()
        .copied()
        .partition(|t| present.iter().any(|l| covers(l, t)));
    if added.is_empty() {
        return Plan {
            new_text: None,
            added,
            already_present,
        };
    }
    let mut text = existing.to_string();
    if !text.is_empty() && !text.ends_with('\n') {
        text.push('\n');
    }
    text.push_str(MARKER);
    text.push_str(": Btrfs subvolumes of docs/os/04 (OS-129). Appended once; never removed.\n");
    for t in &added {
        text.push_str(&entry_line(uuid, t));
        text.push('\n');
    }
    Plan {
        new_text: Some(text),
        added,
        already_present,
    }
}

/// True when every target is covered by a line.
pub fn is_ready(existing: &str, targets: &[Target]) -> bool {
    let present = lines(existing);
    targets.iter().all(|t| present.iter().any(|l| covers(l, t)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::subvol::TARGETS;

    const ANACONDA: &str = "\
# /etc/fstab
# Created by anaconda
UUID=aaaa-bbbb /                       btrfs   subvol=root,compress=zstd:1,x-systemd.device-timeout=0 0 0
UUID=cccc      /boot                   ext4    defaults        1 2
UUID=DDDD-EEEE /boot/efi               vfat    umask=0077,shortname=winnt 0 2
UUID=aaaa-bbbb /var/home/              btrfs   subvol=home,compress=zstd:1 0 0";

    #[test]
    fn line_format_matches_the_design() {
        assert_eq!(
            entry_line("aaaa-bbbb", &TARGETS[4]),
            "UUID=aaaa-bbbb /var/log btrfs noatime,compress=zstd:1,discard=async,subvol=log 0 0"
        );
    }

    #[test]
    fn appends_only_missing_mount_points_and_keeps_existing_lines() {
        let p = plan(ANACONDA, "aaaa-bbbb", &TARGETS);
        let text = p.new_text.unwrap();
        assert!(text.starts_with(ANACONDA));
        assert_eq!(p.already_present, vec![TARGETS[0]]);
        assert_eq!(p.added.len(), 5);
        assert!(!text.contains("subvol=home 0 0\n"));
        assert_eq!(text.matches(MARKER).count(), 1);
        assert!(text.ends_with("subvol=cache 0 0\n"));
        assert!(is_ready(&text, &TARGETS));
        assert!(!is_ready(ANACONDA, &TARGETS));
    }

    #[test]
    fn rerun_adds_nothing() {
        let first = plan(ANACONDA, "aaaa-bbbb", &TARGETS).new_text.unwrap();
        let second = plan(&first, "aaaa-bbbb", &TARGETS);
        assert_eq!(second.new_text, None);
        assert!(second.added.is_empty());
        assert_eq!(second.already_present.len(), 6);
    }

    #[test]
    fn commented_lines_do_not_count() {
        let text = "#UUID=x /var/log btrfs subvol=log 0 0\n";
        let p = plan(text, "u", &TARGETS);
        assert_eq!(p.added.len(), 6);
        assert!(p.new_text.unwrap().starts_with(text));
    }

    #[test]
    fn a_home_line_for_the_same_subvolume_counts() {
        let text = "UUID=a /home btrfs subvol=/home,compress=zstd:1 0 0\n";
        let p = plan(text, "a", &TARGETS);
        assert_eq!(p.already_present, vec![TARGETS[0]]);
        assert!(!p.new_text.unwrap().contains(" /var/home "));
    }

    #[test]
    fn empty_file() {
        let p = plan("", "u", &TARGETS);
        assert!(p.new_text.unwrap().starts_with(MARKER));
    }
}
