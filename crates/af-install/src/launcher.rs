//! The installed launcher (packaging r1 §4.2, design §6, #151·#368·#372).
//!
//! The launcher is the installed binary itself. "Running the installed
//! copy" is judged from the record, not the path shape: the file at
//! `binary.path`, opened without following symlinks, must be the inode of
//! `/proc/self/exe`. A relay verifies the target (owner, mode, digest)
//! through the same fd it then executes.

use std::fs::{self, File};
use std::io::Read;
use std::os::unix::fs::MetadataExt;
use std::path::Path;

use crate::fsutil;
use crate::kitjson::KitRecord;

use af_boundary::LAUNCHER_NAMES;

/// Whether this process runs the recorded installed binary.
pub fn running_installed(record: &KitRecord) -> bool {
    let Ok(exe) = crate::self_exe().and_then(fs::metadata) else {
        return false;
    };
    let Ok(file) = fsutil::open_nofollow(&record.binary_path()) else {
        return false;
    };
    file.metadata()
        .is_ok_and(|m| m.dev() == exe.dev() && m.ino() == exe.ino())
}

/// Whether `file` (an fd that was verified) is the inode this process runs.
pub fn is_running(file: &File) -> bool {
    let Ok(exe) = crate::self_exe().and_then(fs::metadata) else {
        return false;
    };
    file.metadata()
        .is_ok_and(|m| m.dev() == exe.dev() && m.ino() == exe.ino())
}

/// Open the recorded binary and check it is ours to execute: a regular
/// file owned by this user, no group/other write bit, bytes matching
/// `binary.sha256`. The returned fd is the verified inode.
pub fn verify_binary(record: &KitRecord) -> Result<File, String> {
    let path = record.binary_path();
    let shown = crate::status::display_kit_path(&path);
    let mut file = fsutil::open_nofollow(&path).map_err(|e| format!("{shown}: {e}"))?;
    let meta = file.metadata().map_err(|e| e.to_string())?;
    if !meta.is_file() {
        return Err(format!("{shown} is not a regular file"));
    }
    if meta.uid() != rustix::process::geteuid().as_raw() {
        return Err(format!("{shown} is not owned by this user"));
    }
    if meta.mode() & 0o100 == 0 {
        return Err(format!("{} is not executable by its owner", path.display()));
    }
    if meta.mode() & 0o022 != 0 {
        return Err(format!("{shown} is group- or world-writable"));
    }
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes).map_err(|e| e.to_string())?;
    if fsutil::sha256_hex(&bytes) != record.binary_sha256() {
        return Err(format!("{shown} differs from the recorded digest"));
    }
    Ok(file)
}

/// `_launcher_as_bare` (design §6, #372): a command word is the bare
/// launcher when it is one of [`LAUNCHER_NAMES`], or a path whose realpath
/// (relative words against `cwd`) is the recorded installed binary and
/// whose bytes still match the record. `~` words and relative words
/// without a cwd are never accepted.
pub fn launcher_as_bare(word: &str, cwd: Option<&Path>, record: Option<&KitRecord>) -> bool {
    if LAUNCHER_NAMES.contains(&word) {
        return true;
    }
    if word.starts_with('~') || !word.contains('/') {
        return false;
    }
    let Some(record) = record else {
        return false;
    };
    let path = if Path::new(word).is_absolute() {
        Path::new(word).to_path_buf()
    } else {
        match cwd {
            Some(cwd) => cwd.join(word),
            None => return false,
        }
    };
    let (Ok(real), Ok(recorded)) = (
        fs::canonicalize(&path),
        fs::canonicalize(record.binary_path()),
    ) else {
        return false;
    };
    real == recorded && verify_binary(record).is_ok()
}
