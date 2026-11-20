//! The v1 active claim `<leader>/.agent-flow/runs/<run>/active` (design
//! §7.1, multi r1 D-M16, §32.9).
//!
//! The claim is a projection of the ledger's `ws.allocated`: it names the
//! run, its int ws, the checkout identity (path + the inode of the
//! checkout's registration entry `<common>/worktrees/<entry>`, so a checkout
//! re-created at the same path is a different checkout) and the seq of the
//! `ws.allocated` it projects. `continue` re-creates a lost claim from the
//! ledger byte for byte. It is published atomically (`O_EXCL` temporary +
//! fsync + rename into real directories): a failed publish leaves the
//! previous claim, never a partial one (#323).

use std::fs;
use std::io::{self, Write};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

use af_boundary::repo::Registration;
use serde_json::json;

pub const SCHEMA: u64 = 1;

pub fn dir(leader: &Path, run: &str) -> PathBuf {
    leader.join(".agent-flow").join("runs").join(run)
}

pub fn path(leader: &Path, run: &str) -> PathBuf {
    dir(leader, run).join("active")
}

/// The claim bytes (canonical JSON + LF) of `ws.allocated` seq `seq`.
pub fn body(
    run: &str,
    ws: &str,
    checkout: &Path,
    registration: &Registration,
    seq: u64,
) -> Vec<u8> {
    let value = json!({
        "schema": SCHEMA,
        "run": run,
        "ws": ws,
        "checkout_identity": {
            "path": checkout.to_string_lossy(),
            "entry": registration.entry,
            "dev": registration.dev,
            "ino": registration.ino,
        },
        "ws_allocated_seq": seq,
    });
    let mut bytes = af_core::ledger::canonical(&value);
    bytes.push(b'\n');
    bytes
}

fn real_dir(path: &Path, mode: u32) -> io::Result<()> {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.is_dir() && !meta.file_type().is_symlink() => Ok(()),
        Ok(_) => Err(io::Error::other(format!(
            "{} is not a real directory",
            path.display()
        ))),
        Err(e) if e.kind() == io::ErrorKind::NotFound => match fs::create_dir(path) {
            Ok(()) => {
                fs::set_permissions(path, fs::Permissions::from_mode(mode))?;
                Ok(())
            }
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => real_dir(path, mode),
            Err(e) => Err(e),
        },
        Err(e) => Err(e),
    }
}

/// Publish `bytes` as the claim of `run`.
pub fn publish(leader: &Path, run: &str, bytes: &[u8]) -> io::Result<()> {
    let agent_flow = leader.join(".agent-flow");
    real_dir(&agent_flow, 0o755)?;
    real_dir(&agent_flow.join("runs"), 0o755)?;
    let directory = dir(leader, run);
    real_dir(&directory, 0o755)?;
    let tmp = directory.join(format!(".active.tmp-{}", std::process::id()));
    let result = (|| -> io::Result<()> {
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o644)
            .custom_flags(rustix::fs::OFlags::NOFOLLOW.bits() as i32)
            .open(&tmp)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        fs::rename(&tmp, path(leader, run))?;
        if let Ok(d) = fs::File::open(&directory) {
            let _ = d.sync_all();
        }
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result
}

/// Remove the claim of `run`; one already gone is released (#371).
pub fn release(leader: &Path, run: &str) -> io::Result<bool> {
    let released = match fs::remove_file(path(leader, run)) {
        Ok(()) => true,
        Err(e) if e.kind() == io::ErrorKind::NotFound => false,
        Err(e) => return Err(e),
    };
    // The run's claim directory is ours; an empty one goes with the claim.
    let _ = fs::remove_dir(dir(leader, run));
    Ok(released)
}

pub fn exists_checked(leader: &Path, run: &str) -> io::Result<bool> {
    match fs::symlink_metadata(path(leader, run)) {
        Ok(_) => Ok(true),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e),
    }
}

pub fn exists(leader: &Path, run: &str) -> bool {
    exists_checked(leader, run).unwrap_or(false)
}
