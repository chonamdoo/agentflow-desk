//! The v1 active claim `<leader>/.agent-flow/runs/<run>/active` (design
//! §7.1, multi r1 D-M16, §32.9).
//!
//! The claim is a projection of the ledger's `ws.allocated`: it names the
//! run, its int ws, the checkout identity (path + the inode of the
//! checkout's registration entry `<common>/worktrees/<entry>`, so a checkout
//! re-created at the same path is a different checkout) and the seq of the
//! `ws.allocated` it projects. It is published atomically (`O_EXCL` temporary +
//! fsync + rename into real directories): a failed publish leaves the
//! previous claim, never a partial one (#323).

use std::fs;
use std::io::{self, Write};
use std::os::fd::AsFd;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

use af_boundary::repo::{Registration, read_regular_file_at};
use rustix::fs::{CWD, Mode, OFlags, openat};
use serde_json::{Value, json};

pub const SCHEMA: u64 = 1;
const MAX_CLAIM_BYTES: u64 = 64 * 1024;

pub fn dir(leader: &Path, run: &str) -> PathBuf {
    leader.join(".agent-flow").join("runs").join(run)
}

pub fn path(leader: &Path, run: &str) -> PathBuf {
    dir(leader, run).join("active")
}

fn read_active(dir: impl AsFd, name: &Path) -> Option<Value> {
    let (bytes, _) = read_regular_file_at(dir, name, Some(MAX_CLAIM_BYTES))?;
    serde_json::from_slice(&bytes).ok()
}

pub(crate) fn read(leader: &Path, run: &str) -> Option<Value> {
    if Path::new(run).file_name()?.to_str()? != run {
        return None;
    }
    let flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    let mut fd = openat(CWD, leader, flags, Mode::empty()).ok()?;
    for part in [".agent-flow", "runs", run] {
        fd = openat(&fd, part, flags, Mode::empty()).ok()?;
    }
    read_active(&fd, Path::new("active"))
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn read_active_accepts_legacy_json_within_limit() {
        let dir = std::env::temp_dir().join(format!("af-claim-format-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("claim.json");
        let legacy = json!({"checkout_identity": {"dev": 1, "ino": 2}});
        let mut bytes = serde_json::to_vec(&legacy).unwrap();
        bytes.resize(MAX_CLAIM_BYTES as usize, b' ');
        fs::write(&path, &bytes).unwrap();
        assert_eq!(read_active(CWD, &path), Some(legacy));

        bytes.push(b' ');
        fs::write(&path, &bytes).unwrap();
        assert!(read_active(CWD, &path).is_none());
        fs::write(&path, b"{").unwrap();
        assert!(read_active(CWD, &path).is_none());
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn read_active_requires_regular_file_without_following_links() {
        let dir = std::env::temp_dir().join(format!("af-claim-kind-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let fd = fs::File::open(&dir).unwrap();
        fs::write(dir.join("claim.json"), b"{}").unwrap();
        std::os::unix::fs::symlink("claim.json", dir.join("alias.json")).unwrap();
        assert!(read_active(&fd, Path::new("alias.json")).is_none());
        assert!(read_active(&fd, Path::new(".")).is_none());
        assert!(read_active(&fd, Path::new("missing")).is_none());
        fs::remove_dir_all(&dir).unwrap();
    }
}
