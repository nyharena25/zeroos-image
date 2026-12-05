//! `zeroos-postinstall`: completes a fresh ZeroOS installation after the first boot.
//! Design: docs/os/components/zeroos-postinstall.md, version 1 (OS-191, OS-129).
//! Exit codes: 0 complete, 1 a step is still open, 2 error.

use std::fs::OpenOptions;
use std::path::Path;
use std::process::ExitCode;

use zeroos_postinstall::cli::{self, HELP, Mode};
use zeroos_postinstall::exec::Exec;
use zeroos_postinstall::fsops::{Fs, RealFs};
use zeroos_postinstall::marker::{self, MARKER_DIR, MARKER_PATH, Marker};
use zeroos_postinstall::phase_b::{self, StdinAsk};
use zeroos_postinstall::runner::SystemRunner;
use zeroos_postinstall::storage::{self, Storage};
use zeroos_postinstall::{
    EXIT_COMPLETE, EXIT_ERROR, EXIT_INCOMPLETE, Error, LOCK_PATH, RUN_DIR, Result, check,
    mountinfo, phase_a,
};

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mode = match cli::parse(&args) {
        Ok(m) => m,
        Err(e) => {
            eprintln!("zeroos-postinstall: {e}\n\n{HELP}");
            return ExitCode::from(EXIT_ERROR);
        }
    };
    match mode {
        Mode::Help => {
            print!("{HELP}");
            ExitCode::SUCCESS
        }
        Mode::Version => {
            println!("zeroos-postinstall {}", env!("CARGO_PKG_VERSION"));
            ExitCode::SUCCESS
        }
        _ => match run(mode) {
            Ok(code) => ExitCode::from(code),
            Err(e) => {
                eprintln!("zeroos-postinstall: error: {e}");
                ExitCode::from(EXIT_ERROR)
            }
        },
    }
}

/// Takes the advisory lock for a mutating run; it is released when the file is dropped.
fn lock() -> Result<std::fs::File> {
    let fs = RealFs;
    fs.create_dir_all(Path::new(RUN_DIR), 0o700)?;
    fs.chmod(Path::new(RUN_DIR), 0o700)?;
    let f = OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(LOCK_PATH)?;
    rustix::fs::flock(&f, rustix::fs::FlockOperation::NonBlockingLockExclusive).map_err(|_| {
        Error::new(format!(
            "another zeroos-postinstall is running ({LOCK_PATH} is locked)"
        ))
    })?;
    Ok(f)
}

/// Writes the marker atomically, `root:root` `0644`.
fn write_marker(exec: &Exec, m: &Marker) -> Result<()> {
    exec.mkdir(Path::new(MARKER_DIR), 0o755)?;
    let tmp = format!("{MARKER_PATH}.tmp");
    exec.write_file(Path::new(&tmp), &m.to_json(), 0o644)?;
    exec.rename(Path::new(&tmp), Path::new(MARKER_PATH))
}

/// Refreshes the token flags from the LUKS2 header (best effort).
fn refresh_tokens(exec: &Exec, storage: &Storage, m: &mut Marker) {
    if let Ok(t) = phase_b::read_tokens(exec, &storage.luks_device) {
        m.tpm2_pin_enrolled = t.tpm2;
        m.recovery_key_present = t.recovery;
    }
}

fn print_notes(notes: &[String]) {
    for n in notes {
        println!("  note: {n}");
    }
}

fn run(mode: Mode) -> Result<u8> {
    let root = rustix::process::geteuid().is_root();
    if mode.mutates() && !root {
        return Err(Error::new(
            "this needs root: run `sudo zeroos-postinstall` (or --check / --dry-run without root)",
        ));
    }
    let runner = SystemRunner;
    let fs = RealFs;
    let exec = Exec::new(&runner, &fs, mode == Mode::DryRun);
    let _lock = if mode.mutates() { Some(lock()?) } else { None };

    let mounts = mountinfo::parse(&fs.read_to_string(Path::new(mountinfo::MOUNTINFO_PATH))?)
        .map_err(Error::new)?;
    let storage = storage::preflight(&exec, &mounts, root)?;
    println!(
        "/var: Btrfs {} on {} (LUKS2 {})",
        storage.btrfs_uuid, storage.mapper_path, storage.luks_device
    );

    match mode {
        Mode::Check => {
            let state = check::gather(&exec, &storage, &mounts)?;
            print!("{}", state.checklist());
            Ok(state.exit_code())
        }
        Mode::DryRun => {
            println!("Dry run: nothing below is changed.");
            let prior = check::read_marker(&exec)?;
            let a = phase_a::run(&exec, &storage, &mounts)?;
            print_notes(&a.notes);
            let backed_up = prior.is_some_and(|m| m.luks_header_backed_up);
            phase_b::run(&exec, &storage, &mounts, backed_up, &mut StdinAsk)?;
            println!("  would write {MARKER_PATH}");
            println!("Dry run finished: nothing was changed.");
            Ok(EXIT_COMPLETE)
        }
        Mode::Full | Mode::SubvolumesOnly => {
            let prior = check::read_marker(&exec)?;
            let mut m = prior
                .clone()
                .unwrap_or_else(|| Marker::empty(marker::now()));
            let a = phase_a::run(&exec, &storage, &mounts)?;
            m.subvolumes_ready = a.subvolumes_ready;
            m.fstab_ready = a.fstab_ready;
            m.snapper_ready = a.snapper_ready;
            m.reboot_recommended = a.reboot_recommended;
            refresh_tokens(&exec, &storage, &mut m);
            m.ts = marker::now();
            write_marker(&exec, &m)?;
            print_notes(&a.notes);
            if mode == Mode::SubvolumesOnly {
                println!("Phase A done. Status: {MARKER_PATH}");
                return Ok(EXIT_COMPLETE);
            }

            if !rustix::termios::isatty(std::io::stdin()) {
                return Err(Error::new(
                    "Phase B needs an interactive terminal (systemd-cryptenroll asks for the \
                     passphrase and PIN on it)",
                ));
            }
            let backed_up = prior.is_some_and(|p| p.luks_header_backed_up);
            let b = phase_b::run(&exec, &storage, &mounts, backed_up, &mut StdinAsk);
            match b {
                Ok(b) => {
                    m.tpm2_pin_enrolled = b.tpm2_pin_enrolled;
                    m.recovery_key_present = b.recovery_key_present;
                    m.luks_header_backed_up = b.luks_header_backed_up;
                    m.ts = marker::now();
                    write_marker(&exec, &m)?;
                    print_notes(&b.notes);
                }
                Err(e) => {
                    refresh_tokens(&exec, &storage, &mut m);
                    m.ts = marker::now();
                    write_marker(&exec, &m)?;
                    return Err(e);
                }
            }
            if m.complete() {
                println!("All steps complete. Status: {MARKER_PATH}");
                Ok(EXIT_COMPLETE)
            } else {
                println!(
                    "Some steps are still open (see the notes); run zeroos-postinstall again \
                     once they are resolved. `zeroos-postinstall --check` shows the checklist."
                );
                if m.reboot_recommended {
                    println!("Reboot now to mount the new subvolumes.");
                }
                Ok(EXIT_INCOMPLETE)
            }
        }
        Mode::Help | Mode::Version => Ok(EXIT_COMPLETE),
    }
}
