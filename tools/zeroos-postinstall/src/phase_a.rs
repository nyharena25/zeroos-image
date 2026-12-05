//! Phase A (design sections 2, 9 and 11): Btrfs subvolumes, their seeding, the `/etc/fstab`
//! block and the `snapper` `home` configuration.
//!
//! Order and safety rules:
//!
//! 1. The Btrfs top-level (`subvolid=5`) is mounted on [`crate::TOP_MOUNT`] and always
//!    unmounted again, also on error or panic ([`TopMount`]).
//! 2. Every target is classified before anything changes: an existing subvolume is kept, a
//!    free name is created, a plain directory under a target name stops the run.
//! 3. A new subvolume is created as `<name>.zeroos-partial`, seeded with
//!    `cp -a --preserve=all --reflink=auto <mount point>/. <partial>/`, and renamed to `<name>`
//!    only when the copy succeeded. An interrupted copy is resumed on the next run. Source data
//!    is never deleted.
//! 4. `/etc/fstab` is written only after every subvolume is ready, through a candidate file
//!    checked by `findmnt --verify`.
//! 5. `snapper create-config` needs `/var/home` mounted from the `home` subvolume, so on a
//!    fresh install it waits for the reboot and the next run.

use std::collections::BTreeSet;
use std::io;
use std::path::{Path, PathBuf};

use crate::exec::Exec;
use crate::fsops::Kind;
use crate::mountinfo::{self, MountEntry};
use crate::runner::{Cmd, bin};
use crate::storage::Storage;
use crate::subvol::{self, CacheAction, OLD_CACHE_NAME, PARTIAL_SUFFIX, TARGETS, TopAction};
use crate::{Error, RUN_DIR, Result, TOP_MOUNT, fstab, snapper};

/// The outcome of Phase A (planned outcome under `--dry-run`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Report {
    /// The six subvolumes and the per-user `.cache` subvolumes exist.
    pub subvolumes_ready: bool,
    /// `/etc/fstab` has a line for each mount point.
    pub fstab_ready: bool,
    /// The `snapper` `home` configuration has the design's values.
    pub snapper_ready: bool,
    /// A mount point is not yet backed by its subvolume.
    pub reboot_recommended: bool,
    /// Messages for the owner (kept data, pending steps).
    pub notes: Vec<String>,
}

/// How Phase A sees the top-level.
enum TopView {
    /// Mounted at this path (a real run).
    Mounted(PathBuf),
    /// Known from `btrfs subvolume list -a` (dry run as root).
    Listed(BTreeSet<String>),
    /// Unknown (dry run without root): every target is shown as "create if missing".
    Unknown,
}

impl TopView {
    /// Kind of `rel` (a path relative to the top-level).
    fn kind(&self, exec: &Exec, rel: &str) -> io::Result<Kind> {
        match self {
            TopView::Mounted(top) => exec.fs.kind(&top.join(rel)),
            TopView::Listed(set) if set.contains(rel) => Ok(Kind::Subvolume),
            TopView::Listed(_) | TopView::Unknown => Ok(Kind::Missing),
        }
    }

    /// Path of `rel` as commands should see it.
    fn path(&self, rel: &str) -> PathBuf {
        match self {
            TopView::Mounted(top) => top.join(rel),
            _ => Path::new(TOP_MOUNT).join(rel),
        }
    }
}

/// Keeps the top-level mounted; unmounts it and removes the mount point when dropped.
pub struct TopMount<'e, 'a> {
    exec: &'e Exec<'a>,
    mounted: bool,
}

impl<'e, 'a> TopMount<'e, 'a> {
    /// Mounts `subvolid=5` of `storage`'s mapping on [`TOP_MOUNT`] (mode `0700`), first
    /// unmounting a leftover from an interrupted run.
    pub fn mount(exec: &'e Exec<'a>, storage: &Storage, mounts: &[MountEntry]) -> Result<Self> {
        exec.mkdir(Path::new(RUN_DIR), 0o700)?;
        exec.mkdir(Path::new(TOP_MOUNT), 0o700)?;
        if mountinfo::at(mounts, TOP_MOUNT).is_some() {
            exec.change(&Cmd::new(bin::UMOUNT, &[TOP_MOUNT]))?;
        }
        exec.change(&Cmd::new(
            bin::MOUNT,
            &["-o", "subvolid=5", &storage.mapper_path, TOP_MOUNT],
        ))?;
        Ok(TopMount {
            exec,
            mounted: true,
        })
    }
}

impl Drop for TopMount<'_, '_> {
    fn drop(&mut self) {
        if !self.mounted {
            return;
        }
        match self.exec.change(&Cmd::new(bin::UMOUNT, &[TOP_MOUNT])) {
            Ok(()) => {
                if let Err(e) = self.exec.remove_dir(Path::new(TOP_MOUNT)) {
                    eprintln!("zeroos-postinstall: warning: {e}");
                }
            }
            Err(e) => eprintln!(
                "zeroos-postinstall: warning: could not unmount {TOP_MOUNT}: {e}; run \
                 `umount {TOP_MOUNT}` as root"
            ),
        }
    }
}

/// `cp -a --preserve=all --reflink=auto <from>/. <to>/`: copies contents and the directory's
/// own attributes, keeping owners, modes, ACLs, extended attributes and SELinux labels.
/// Within one Btrfs file system `--reflink=auto` shares extents instead of duplicating them.
pub fn seed_cmd(from: &Path, to: &Path) -> Cmd {
    Cmd::new(
        bin::CP,
        &[
            "-a".to_string(),
            "--preserve=all".to_string(),
            "--reflink=auto".to_string(),
            format!("{}/.", from.display()),
            format!("{}/", to.display()),
        ],
    )
}

/// `btrfs subvolume create <path>`.
pub fn create_subvol_cmd(path: &Path) -> Cmd {
    Cmd::new(
        bin::BTRFS,
        &[
            "subvolume".to_string(),
            "create".to_string(),
            path.display().to_string(),
        ],
    )
}

/// Runs Phase A. Under `--dry-run` (`exec.dry_run`) it prints every planned command and
/// write and changes nothing.
pub fn run(exec: &Exec, storage: &Storage, mounts: &[MountEntry]) -> Result<Report> {
    let mut report = Report::default();
    println!("Phase A: Btrfs subvolumes, /etc/fstab, snapper");

    let _guard;
    let view = if exec.dry_run {
        let out = exec.read(&Cmd::new(bin::BTRFS, &["subvolume", "list", "-a", "/var"]));
        println!("  would create {RUN_DIR} and {TOP_MOUNT} (mode 700)");
        println!(
            "  would run: {} -o subvolid=5 {} {TOP_MOUNT}",
            bin::MOUNT,
            storage.mapper_path
        );
        match out {
            Ok(o) if o.success() => TopView::Listed(subvol::parse_subvolume_list(&o.stdout)),
            _ => {
                println!(
                    "  (subvolume list needs root: each subvolume below is created only if \
                     missing)"
                );
                TopView::Unknown
            }
        }
    } else {
        _guard = TopMount::mount(exec, storage, mounts)?;
        TopView::Mounted(PathBuf::from(TOP_MOUNT))
    };

    // 1. Classify every target before changing anything.
    let mut actions = Vec::new();
    for t in &TARGETS {
        let kind = view
            .kind(exec, t.name)
            .map_err(|e| Error::new(format!("cannot inspect top-level {:?}: {e}", t.name)))?;
        actions.push((*t, subvol::classify(t, kind)?));
    }

    // 2. Create and seed the missing subvolumes.
    let mut home_created = false;
    for (t, action) in &actions {
        match action {
            TopAction::Keep => {
                println!("  {} exists: kept", t.name);
                let live = mountinfo::mounted_from_subvol(mounts, t.mount_point, t.name);
                if !live
                    && exec
                        .fs
                        .dir_has_entries(Path::new(t.mount_point))
                        .unwrap_or(false)
                {
                    report.notes.push(format!(
                        "subvolume {} already existed and is not mounted yet; after the reboot \
                         it hides the current files of {} (they are not deleted)",
                        t.name, t.mount_point
                    ));
                }
            }
            TopAction::Create => {
                create_and_seed(exec, &view, t.name, Path::new(t.mount_point), &mut report)?;
                home_created |= t.name == "home";
            }
        }
    }

    // 3. Per-user .cache subvolumes in an existing home (a new home got them while seeding).
    if !home_created {
        user_caches(exec, &view, &mut report)?;
    }
    report.subvolumes_ready = true;

    // 4. /etc/fstab.
    report.fstab_ready = update_fstab(exec, storage, &mut report)?;

    // 5. snapper.
    report.snapper_ready = configure_snapper(exec, mounts, &mut report)?;

    report.reboot_recommended = TARGETS
        .iter()
        .any(|t| !mountinfo::mounted_from_subvol(mounts, t.mount_point, t.name));
    if report.reboot_recommended {
        report.notes.push(
            "reboot to mount the new subvolumes (for example /var/home and /var/log), then \
             run zeroos-postinstall again"
                .to_string(),
        );
    }
    Ok(report)
}

/// Creates `<name>.zeroos-partial` (or resumes it), seeds it from `source`, renames it.
fn create_and_seed(
    exec: &Exec,
    view: &TopView,
    name: &str,
    source: &Path,
    report: &mut Report,
) -> Result<()> {
    let partial_rel = format!("{name}{PARTIAL_SUFFIX}");
    let partial = view.path(&partial_rel);
    match view.kind(exec, &partial_rel)? {
        Kind::Missing => exec.change(&create_subvol_cmd(&partial))?,
        Kind::Subvolume => println!("  resuming the interrupted copy into {partial_rel}"),
        _ => {
            return Err(Error::new(format!(
                "top-level {partial_rel:?} exists and is not a subvolume; rename it by hand"
            )));
        }
    }

    let source_kind = exec.fs.kind(source)?;
    if name == "home" && matches!(source_kind, Kind::Directory | Kind::Subvolume) {
        // Each user's ~/.cache becomes its own subvolume before the copy, so cp fills it.
        for user in exec.fs.list_dirs(source)? {
            let user_src = source.join(&user);
            let user_dst = partial.join(&user);
            let cache_src_kind = exec.fs.kind(&user_src.join(".cache"))?;
            if !matches!(
                cache_src_kind,
                Kind::Missing | Kind::Directory | Kind::Subvolume
            ) {
                report.notes.push(format!(
                    "{}/.cache is a link or a file: left as it is",
                    user_src.display()
                ));
                continue;
            }
            exec.mkdir(&user_dst, 0o700)?;
            let cache_rel = format!("{partial_rel}/{user}/.cache");
            if view.kind(exec, &cache_rel)? == Kind::Missing {
                exec.change(&create_subvol_cmd(&user_dst.join(".cache")))?;
            }
            if cache_src_kind == Kind::Missing {
                let o = exec.fs.owner(&user_src)?;
                exec.set_owner(&user_dst.join(".cache"), o.uid, o.gid, 0o700)?;
            }
        }
    }
    if matches!(source_kind, Kind::Directory | Kind::Subvolume) {
        println!("  seeding {name} from {}", source.display());
        exec.change(&seed_cmd(source, &partial))?;
    }
    exec.rename(&partial, &view.path(name))?;
    println!("  {name} created");
    if matches!(source_kind, Kind::Directory | Kind::Subvolume) {
        report.notes.push(format!(
            "{name} was seeded from {}; the original files stay there, hidden under the mount \
             after the reboot (not deleted)",
            source.display()
        ));
    }
    Ok(())
}

/// Makes every user's `.cache` in the `home` subvolume a subvolume of its own.
fn user_caches(exec: &Exec, view: &TopView, report: &mut Report) -> Result<()> {
    let users = match view {
        TopView::Mounted(top) => exec.fs.list_dirs(&top.join("home"))?,
        _ => exec
            .fs
            .list_dirs(Path::new("/var/home"))
            .unwrap_or_default(),
    };
    for user in users {
        let rel = format!("home/{user}/.cache");
        let kind = match view {
            TopView::Mounted(_) => view.kind(exec, &rel)?,
            TopView::Listed(set) if set.contains(&rel) => Kind::Subvolume,
            // Dry run: look at the live tree; an unreadable home shows as a conversion.
            _ => exec
                .fs
                .kind(&Path::new("/var/home").join(&user).join(".cache"))
                .unwrap_or(Kind::Directory),
        };
        let cache = view.path(&rel);
        match subvol::classify_cache(kind) {
            CacheAction::Keep => {}
            CacheAction::Create => {
                exec.change(&create_subvol_cmd(&cache))?;
                let o = exec.fs.owner(&view.path(&format!("home/{user}")))?;
                exec.set_owner(&cache, o.uid, o.gid, 0o700)?;
                println!("  {user}/.cache subvolume created");
            }
            CacheAction::Convert => {
                let old_rel = format!("home/{user}/{OLD_CACHE_NAME}");
                if view.kind(exec, &old_rel)? != Kind::Missing {
                    return Err(Error::new(format!(
                        "/var/home/{user}/{OLD_CACHE_NAME} exists from an earlier run; check \
                         and remove it by hand, then re-run"
                    )));
                }
                let partial_rel = format!("home/{user}/.cache{PARTIAL_SUFFIX}");
                let partial = view.path(&partial_rel);
                if view.kind(exec, &partial_rel)? == Kind::Missing {
                    exec.change(&create_subvol_cmd(&partial))?;
                }
                exec.change(&seed_cmd(&cache, &partial))?;
                exec.rename(&cache, &view.path(&old_rel))?;
                exec.rename(&partial, &cache)?;
                println!("  {user}/.cache converted to a subvolume");
                report.notes.push(format!(
                    "the old /var/home/{user}/.cache was kept as {OLD_CACHE_NAME}; remove it \
                     once you are satisfied"
                ));
            }
            CacheAction::Skip => report.notes.push(format!(
                "/var/home/{user}/.cache is a link or a file: left as it is"
            )),
        }
    }
    Ok(())
}

/// Creates missing mount points and appends the fstab block. Returns `fstab_ready`.
fn update_fstab(exec: &Exec, storage: &Storage, report: &mut Report) -> Result<bool> {
    for t in &TARGETS {
        if exec.fs.kind(Path::new(t.mount_point))? == Kind::Missing {
            exec.mkdir(Path::new(t.mount_point), 0o755)?;
        }
    }
    let fstab_path = Path::new(fstab::FSTAB_PATH);
    let existing = match exec.fs.read_to_string(fstab_path) {
        Ok(s) => s,
        Err(e) if e.kind() == io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(Error::new(format!("cannot read /etc/fstab: {e}"))),
    };
    let plan = fstab::plan(&existing, &storage.btrfs_uuid, &TARGETS);
    for t in &plan.already_present {
        println!("  /etc/fstab already mounts {}: line kept", t.mount_point);
    }
    let Some(text) = plan.new_text else {
        let out = exec.read(&Cmd::new(bin::FINDMNT, &["--verify"]))?;
        if !out.success() {
            report.notes.push(format!(
                "findmnt --verify reports problems in /etc/fstab outside the zeroos-postinstall \
                 block: {}",
                out.stdout.trim()
            ));
        }
        return Ok(true);
    };
    let candidate = Path::new(fstab::FSTAB_CANDIDATE);
    exec.write_file(candidate, &text, 0o644)?;
    let verify = Cmd::new(
        bin::FINDMNT,
        &["--verify", "--tab-file", fstab::FSTAB_CANDIDATE],
    );
    if exec.dry_run {
        exec.change(&verify)?;
    } else {
        let out = exec.read(&verify)?;
        if !out.success() {
            exec.remove_file(candidate)?;
            return Err(Error::new(format!(
                "findmnt --verify rejected the new /etc/fstab (left unchanged): {} {}",
                out.stdout.trim(),
                out.stderr.trim()
            )));
        }
    }
    exec.rename(candidate, fstab_path)?;
    exec.change(&Cmd::new(bin::SYSTEMCTL, &["daemon-reload"]))?;
    let added: Vec<&str> = plan.added.iter().map(|t| t.mount_point).collect();
    println!("  /etc/fstab: added {}", added.join(", "));
    Ok(true)
}

/// Creates or corrects the snapper `home` configuration. Returns `snapper_ready`.
fn configure_snapper(exec: &Exec, mounts: &[MountEntry], report: &mut Report) -> Result<bool> {
    if !mountinfo::mounted_from_subvol(mounts, snapper::SUBVOLUME, "home") {
        report.notes.push(
            "snapper waits until /var/home is mounted from the home subvolume (after the \
             reboot); run zeroos-postinstall again then"
                .to_string(),
        );
        return Ok(false);
    }
    match exec.fs.read_to_string(Path::new(snapper::CONFIG_PATH)) {
        Ok(text) => {
            let missing = snapper::missing_settings(&text);
            if missing.is_empty() {
                println!("  snapper home configuration: already correct");
            } else {
                exec.change(&snapper::set_config_cmd(&missing))?;
                println!("  snapper home configuration: corrected");
            }
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            exec.change(&snapper::create_config_cmd())?;
            exec.change(&snapper::set_config_cmd(&snapper::SETTINGS))?;
            println!("  snapper home configuration: created");
        }
        Err(e) => {
            return Err(Error::new(format!(
                "cannot read {}: {e}",
                snapper::CONFIG_PATH
            )));
        }
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runner::Output;
    use crate::testing::{MockFs, MockRunner};

    fn storage() -> Storage {
        Storage {
            mapper_name: "luks-1111".into(),
            mapper_path: "/dev/mapper/luks-1111".into(),
            luks_device: "/dev/nvme0n1p7".into(),
            btrfs_uuid: "aaaa-bbbb".into(),
            internal_devices: vec![],
            var_subvol: "/root".into(),
            confirmed_by_cryptsetup: true,
        }
    }

    /// A fresh install: only `root` at the top-level, /var a bind mount of the deployment.
    fn fresh_mounts() -> Vec<MountEntry> {
        mountinfo::parse(
            "45 22 0:33 /root/ostree/deploy/default/var /var rw - btrfs /dev/mapper/luks-1111 rw,subvolid=256,subvol=/root\n",
        )
        .unwrap()
    }

    fn all_mounted() -> Vec<MountEntry> {
        let mut s = String::from(
            "45 22 0:33 /root/ostree/deploy/default/var /var rw - btrfs /dev/mapper/luks-1111 rw,subvolid=256,subvol=/root\n",
        );
        for (i, t) in TARGETS.iter().enumerate() {
            s.push_str(&format!(
                "{} 45 0:{} / {} rw - btrfs /dev/mapper/luks-1111 rw,subvolid={},subvol=/{}\n",
                50 + i,
                40 + i,
                t.mount_point,
                300 + i,
                t.name
            ));
        }
        mountinfo::parse(&s).unwrap()
    }

    fn fresh_fs() -> MockFs {
        MockFs::new()
            .with_dir("/var/home")
            .with_dir("/var/home/owner")
            .with_dir("/var/home/owner/.cache")
            .with_dir("/var/log")
            .with_dir("/var/cache")
            .with_dir("/var/lib/containers")
            .with_file("/etc/fstab", "UUID=aaaa-bbbb / btrfs subvol=root 0 0\n")
    }

    fn is_mutating(call: &str) -> bool {
        [
            "/usr/bin/mount",
            "/usr/bin/umount",
            "/usr/bin/cp",
            "/usr/bin/btrfs subvolume create",
            "/usr/bin/systemctl",
            "/usr/bin/snapper",
            "/usr/bin/systemd-cryptenroll",
            "/usr/bin/cryptsetup luksHeaderBackup",
        ]
        .iter()
        .any(|p| call.contains(p))
    }

    #[test]
    fn dry_run_writes_nothing_and_runs_only_reads() {
        let fs = fresh_fs();
        let r = MockRunner::new();
        let ex = Exec::new(&r, &fs, true);
        let rep = run(&ex, &storage(), &fresh_mounts()).unwrap();
        assert!(fs.writes.borrow().is_empty(), "{:?}", fs.writes.borrow());
        assert!(r.calls().iter().all(|c| !is_mutating(c)), "{:?}", r.calls());
        assert!(rep.reboot_recommended);
        assert!(!rep.snapper_ready);
    }

    #[test]
    fn fresh_install_creates_seeds_and_appends_fstab() {
        let fs = fresh_fs();
        let r = MockRunner::new().on("", Output::ok(""));
        let ex = Exec::new(&r, &fs, false);
        let rep = run(&ex, &storage(), &fresh_mounts()).unwrap();
        let calls = r.calls();
        let top = TOP_MOUNT;
        assert_eq!(
            calls[0],
            format!("/usr/bin/mount -o subvolid=5 /dev/mapper/luks-1111 {top}")
        );
        // The home subvolume is built as a partial, the user's cache first, then the copy.
        let i_create = calls
            .iter()
            .position(|c| c.ends_with(&format!("subvolume create {top}/home.zeroos-partial")))
            .unwrap();
        let i_cache = calls
            .iter()
            .position(|c| c.ends_with("home.zeroos-partial/owner/.cache"))
            .unwrap();
        let i_cp = calls
            .iter()
            .position(|c| c.starts_with("/usr/bin/cp -a --preserve=all --reflink=auto /var/home/."))
            .unwrap();
        assert!(i_create < i_cache && i_cache < i_cp);
        // No copy from a missing source (/var/lib/zeroai does not exist).
        assert!(!calls.iter().any(|c| c.contains("/var/lib/zeroai/.")));
        // fstab written through the verified candidate, then daemon-reload, then unmount.
        assert!(
            calls
                .iter()
                .any(|c| c.contains("findmnt --verify --tab-file"))
        );
        let fstab = fs.files.borrow()["/etc/fstab".as_ref() as &Path].clone();
        assert!(fstab.starts_with("UUID=aaaa-bbbb / btrfs subvol=root 0 0\n"));
        assert_eq!(fstab.matches("subvol=").count(), 7);
        assert!(calls.contains(&"/usr/bin/systemctl daemon-reload".to_string()));
        assert_eq!(calls.last().unwrap(), &format!("/usr/bin/umount {top}"));
        // Missing mount points are created; nothing is ever removed but the top mount point.
        let writes = fs.writes.borrow();
        assert!(writes.contains(&"mkdir /var/lib/zeroai-models".to_string()));
        assert!(
            writes
                .iter()
                .filter(|w| w.starts_with("rm"))
                .all(|w| w == &format!("rmdir {top}"))
        );
        assert!(rep.reboot_recommended && rep.fstab_ready && !rep.snapper_ready);
    }

    #[test]
    fn plain_directory_at_top_level_stops_before_any_change() {
        let fs = fresh_fs().with_dir(&format!("{TOP_MOUNT}/log"));
        let r = MockRunner::new().on("", Output::ok(""));
        let ex = Exec::new(&r, &fs, false);
        let e = run(&ex, &storage(), &fresh_mounts()).unwrap_err();
        assert!(e.0.contains("plain directory named \"log\""));
        assert!(
            !r.calls()
                .iter()
                .any(|c| c.contains("subvolume create") || c.contains("/usr/bin/cp"))
        );
        assert_eq!(
            r.calls().last().unwrap(),
            &format!("/usr/bin/umount {TOP_MOUNT}")
        );
    }

    #[test]
    fn complete_system_changes_nothing() {
        let mut fs = MockFs::new()
            .with_dir("/var/home/owner")
            .with_subvol(&format!("{TOP_MOUNT}/home/owner/.cache"))
            .with_dir(&format!("{TOP_MOUNT}/home/owner"));
        for t in &TARGETS {
            fs = fs
                .with_subvol(&format!("{TOP_MOUNT}/{}", t.name))
                .with_dir(t.mount_point);
        }
        let fstab_text = fstab::plan("", "aaaa-bbbb", &TARGETS).new_text.unwrap();
        let snap: String = snapper::SETTINGS
            .iter()
            .map(|(k, v)| format!("{k}=\"{v}\"\n"))
            .collect();
        let fs = fs
            .with_file("/etc/fstab", &fstab_text)
            .with_file(snapper::CONFIG_PATH, &snap);
        let r = MockRunner::new().on("", Output::ok(""));
        let ex = Exec::new(&r, &fs, false);
        let rep = run(&ex, &storage(), &all_mounted()).unwrap();
        let changes: Vec<_> = r
            .calls()
            .into_iter()
            .filter(|c| is_mutating(c) && !c.contains("mount"))
            .collect();
        assert!(changes.is_empty(), "{changes:?}");
        assert!(!fs.writes.borrow().iter().any(|w| w.starts_with("write")));
        assert!(rep.subvolumes_ready && rep.fstab_ready && rep.snapper_ready);
        assert!(!rep.reboot_recommended);
    }

    #[test]
    fn existing_home_gets_user_cache_converted_and_snapper_configured() {
        let mut fs = MockFs::new()
            .with_subvol(&format!("{TOP_MOUNT}/home"))
            .with_dir(&format!("{TOP_MOUNT}/home/owner"))
            .with_dir(&format!("{TOP_MOUNT}/home/owner/.cache"))
            .with_file("/etc/fstab", "");
        for t in &TARGETS {
            fs = fs.with_dir(t.mount_point);
        }
        let r = MockRunner::new().on("", Output::ok(""));
        let ex = Exec::new(&r, &fs, false);
        let rep = run(&ex, &storage(), &all_mounted()).unwrap();
        let calls = r.calls();
        let writes = fs.writes.borrow();
        assert!(writes.contains(&format!(
            "rename {TOP_MOUNT}/home/owner/.cache {TOP_MOUNT}/home/owner/{OLD_CACHE_NAME}"
        )));
        assert!(writes.contains(&format!(
            "rename {TOP_MOUNT}/home/owner/.cache.zeroos-partial {TOP_MOUNT}/home/owner/.cache"
        )));
        assert!(calls.iter().any(|c| c.contains("create-config /var/home")));
        assert!(calls.iter().any(|c| c.contains("set-config ALLOW_USERS=")));
        assert!(rep.snapper_ready);
    }
}
