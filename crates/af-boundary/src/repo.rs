//! Repository facts the hooks read without running git: registered
//! checkouts, a checkout's registration identity, HEAD and refs (design
//! §5 on-disk pointers, §7.1 checkout identity).

use std::fs;
use std::io::{self, Read};
use std::os::fd::AsFd;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use rustix::fs::{AtFlags, CWD, FileType, Mode, OFlags, Stat, fstat, openat, statat};
use serde::{Deserialize, Serialize};

/// The registration of a linked worktree: `<common>/worktrees/<entry>`
/// (its inode and birth time — a checkout re-created at the same path is a
/// new entry even when the filesystem reuses the inode number).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Registration {
    pub entry: String,
    pub dev: u64,
    pub ino: u64,
    /// The entry's birth time in ns (`statx` `STATX_BTIME`); `None` where
    /// the filesystem does not report one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub btime_ns: Option<u64>,
}

impl Registration {
    pub fn matches_opened(&self, entry_path: &Path, directory: &fs::File) -> bool {
        let Ok(meta) = directory.metadata() else {
            return false;
        };
        let (ino, birth) = effective_identity(entry_path, meta.ino(), opened_btime_ns(directory));
        meta.is_dir() && self.dev == meta.dev() && self.ino == ino && self.btime_ns == birth
    }
}

#[cfg(target_os = "linux")]
fn opened_btime_ns(directory: &fs::File) -> Option<u64> {
    use rustix::fs::{AtFlags, StatxFlags};
    birth_from_statx(rustix::fs::statx(directory, "", AtFlags::EMPTY_PATH, StatxFlags::BTIME).ok()?)
}

#[cfg(not(target_os = "linux"))]
fn opened_btime_ns(directory: &fs::File) -> Option<u64> {
    let since = directory
        .metadata()
        .ok()?
        .created()
        .ok()?
        .duration_since(std::time::UNIX_EPOCH)
        .ok()?;
    u64::try_from(since.as_nanos()).ok()
}

/// The birth time of `path` in nanoseconds, when the filesystem reports it.
#[cfg(target_os = "linux")]
pub fn btime_ns(path: &Path) -> Option<u64> {
    use rustix::fs::{AtFlags, CWD, StatxFlags};
    birth_from_statx(
        rustix::fs::statx(CWD, path, AtFlags::SYMLINK_NOFOLLOW, StatxFlags::BTIME).ok()?,
    )
}

#[cfg(target_os = "linux")]
fn birth_from_statx(st: rustix::fs::Statx) -> Option<u64> {
    use rustix::fs::StatxFlags;
    if st.stx_mask & StatxFlags::BTIME.bits() == 0 {
        return None;
    }
    let secs = u64::try_from(st.stx_btime.tv_sec).ok()?;
    secs.checked_mul(1_000_000_000)?
        .checked_add(u64::from(st.stx_btime.tv_nsec))
}

/// The birth time of `path` in nanoseconds (`st_birthtime`, not following
/// a final symlink; §32.x feat/1b-darwin-port).
#[cfg(not(target_os = "linux"))]
pub fn btime_ns(path: &Path) -> Option<u64> {
    let created = fs::symlink_metadata(path).ok()?.created().ok()?;
    let since = created.duration_since(std::time::UNIX_EPOCH).ok()?;
    u64::try_from(since.as_nanos()).ok()
}

fn canonical(path: &Path) -> Option<PathBuf> {
    fs::canonicalize(path).ok()
}

pub fn read_regular_file_at(
    dir: impl AsFd,
    path: &Path,
    max_bytes: Option<u64>,
) -> Option<(Vec<u8>, Stat)> {
    let before = statat(&dir, path, AtFlags::SYMLINK_NOFOLLOW).ok()?;
    if !FileType::from_raw_mode(before.st_mode).is_file() {
        return None;
    }
    let fd = openat(
        &dir,
        path,
        OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
        Mode::empty(),
    )
    .ok()?;
    let stat = fstat(&fd).ok()?;
    if !FileType::from_raw_mode(stat.st_mode).is_file()
        || (before.st_dev, before.st_ino) != (stat.st_dev, stat.st_ino)
    {
        return None;
    }
    let size = u64::try_from(stat.st_size).ok()?;
    if max_bytes.is_some_and(|limit| size > limit) {
        return None;
    }
    let mut bytes = Vec::new();
    fs::File::from(fd)
        .take(size.checked_add(1)?)
        .read_to_end(&mut bytes)
        .ok()?;
    (bytes.len() as u64 == size).then_some((bytes, stat))
}

pub fn read_git_pointer_at(dir: impl AsFd, path: &Path) -> Option<(String, Stat)> {
    let (bytes, stat) = read_regular_file_at(dir, path, Some(4096))?;
    Some((String::from_utf8(bytes).ok()?, stat))
}

/// The two-way registration of `checkout` (`<checkout>/.git` names
/// `<common>/worktrees/<entry>`, whose `gitdir` names `<checkout>/.git`).
pub fn registration(common: &Path, checkout: &Path) -> Option<Registration> {
    let dotgit = checkout.join(".git");
    let (text, _) = read_git_pointer_at(CWD, &dotgit)?;
    let gitdir = text.trim_end().strip_prefix("gitdir: ")?;
    let gitdir = if Path::new(gitdir).is_absolute() {
        PathBuf::from(gitdir)
    } else {
        checkout.join(gitdir)
    };
    let gitdir = canonical(&gitdir)?;
    let worktrees = canonical(&common.join("worktrees"))?;
    if gitdir.parent()? != worktrees {
        return None;
    }
    let (back, _) = read_git_pointer_at(CWD, &gitdir.join("gitdir"))?;
    if canonical(Path::new(back.trim_end()))? != canonical(&dotgit)? {
        return None;
    }
    let entry_meta = fs::metadata(&gitdir).ok()?;
    if !entry_meta.is_dir() {
        return None;
    }
    let (ino, btime_ns) = effective_identity(&gitdir, entry_meta.ino(), btime_ns(&gitdir));
    Some(Registration {
        entry: gitdir.file_name()?.to_string_lossy().into_owned(),
        dev: entry_meta.dev(),
        ino,
        btime_ns,
    })
}

#[cfg(feature = "test-seams")]
fn path_identity(path: &Path) -> (u64, Option<u64>) {
    let canon = canonical(path).unwrap_or_else(|| path.to_path_buf());
    let digest = af_core::ledger::sha256_bytes(canon.as_os_str().as_encoded_bytes());
    let ino = u64::from_le_bytes([
        digest[0], digest[1], digest[2], digest[3], digest[4], digest[5], digest[6], digest[7],
    ]);
    let btime = u64::from_le_bytes([
        digest[8], digest[9], digest[10], digest[11], digest[12], digest[13], digest[14],
        digest[15],
    ]);
    (ino, Some(btime))
}

#[cfg(feature = "test-seams")]
fn parse_identity_mode(raw: Option<&std::ffi::OsStr>) -> Result<bool, String> {
    let Some(val) = raw.filter(|v| !v.is_empty()) else {
        return Ok(false);
    };
    match val.to_str() {
        Some("path") => Ok(true),
        Some(other) => Err(format!(
            "invalid AF_TEST_IDENTITY={other:?} (only 'path' is supported)"
        )),
        None => Err("invalid non-UTF-8 AF_TEST_IDENTITY".to_owned()),
    }
}

#[cfg(feature = "test-seams")]
fn identity_mode_active() -> bool {
    match parse_identity_mode(std::env::var_os("AF_TEST_IDENTITY").as_deref()) {
        Ok(active) => active,
        Err(msg) => {
            eprintln!("af: {msg}");
            std::process::exit(1);
        }
    }
}

#[cfg(feature = "test-seams")]
fn effective_identity(
    path: &Path,
    real_ino: u64,
    real_btime_ns: Option<u64>,
) -> (u64, Option<u64>) {
    if identity_mode_active() {
        return path_identity(path);
    }
    (real_ino, real_btime_ns)
}

#[cfg(not(feature = "test-seams"))]
#[inline]
fn effective_identity(
    _path: &Path,
    real_ino: u64,
    real_btime_ns: Option<u64>,
) -> (u64, Option<u64>) {
    (real_ino, real_btime_ns)
}

/// Whether `entry_path` (`<common>/worktrees/<entry>`) matches a recorded
/// `ws.allocated.identity`.
///
/// In default builds (and when `AF_TEST_IDENTITY` is unset), this preserves the
/// exact baseline `dev` + `ino` check with zero `canonical()` or `btime_ns`
/// overhead. Under `AF_TEST_IDENTITY=path` (`test-seams` only), both synthetic
/// `ino` and `btime_ns` derived from the canonical path are validated.
pub fn entry_matches(
    entry_path: &Path,
    expected_dev: u64,
    expected_ino: u64,
    expected_btime_ns: Option<u64>,
) -> io::Result<bool> {
    let meta = fs::symlink_metadata(entry_path)?;
    if !meta.is_dir() {
        return Ok(false);
    }
    #[cfg(feature = "test-seams")]
    if identity_mode_active() {
        let (ino, actual_btime) = path_identity(entry_path);
        return Ok(meta.dev() == expected_dev
            && ino == expected_ino
            && expected_btime_ns.is_none_or(|exp| actual_btime == Some(exp)));
    }
    let _ = expected_btime_ns;
    Ok(meta.dev() == expected_dev && meta.ino() == expected_ino)
}

/// Every registered checkout (the leader and `<common>/worktrees/*`), canonical.
pub fn checkouts(leader: &Path, common: &Path) -> Vec<PathBuf> {
    let mut out = vec![canonical(leader).unwrap_or_else(|| leader.to_path_buf())];
    if let Ok(entries) = fs::read_dir(common.join("worktrees")) {
        for entry in entries.flatten() {
            if let Ok(text) = fs::read_to_string(entry.path().join("gitdir"))
                && let Some(parent) = Path::new(text.trim_end()).parent()
            {
                let path = canonical(parent).unwrap_or_else(|| parent.to_path_buf());
                if !out.contains(&path) {
                    out.push(path);
                }
            }
        }
    }
    out
}

/// The git dir of a checkout (`.git` dir, or the `gitdir:` target).
pub fn git_dir(checkout: &Path) -> Option<PathBuf> {
    let dotgit = checkout.join(".git");
    let meta = fs::symlink_metadata(&dotgit).ok()?;
    if meta.is_dir() {
        return canonical(&dotgit);
    }
    let text = fs::read_to_string(&dotgit).ok()?;
    let gitdir = text.trim_end().strip_prefix("gitdir: ")?;
    canonical(&checkout.join(gitdir))
}

/// The common dir of a git dir (`commondir` file, or itself).
pub fn common_of(git_dir: &Path) -> PathBuf {
    match fs::read_to_string(git_dir.join("commondir")) {
        Ok(text) => {
            let rel = text.trim_end();
            canonical(&git_dir.join(rel)).unwrap_or_else(|| git_dir.join(rel))
        }
        Err(_) => git_dir.to_path_buf(),
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Head {
    /// `refs/heads/<b>`, or `None` when detached.
    pub branch: Option<String>,
    pub oid: Option<String>,
}

/// A ref's oid: loose ref file, else `packed-refs`.
pub fn resolve_ref(common: &Path, name: &str) -> Option<String> {
    if let Ok(text) = fs::read_to_string(common.join(name)) {
        let oid = text.trim();
        if oid.len() >= 40 && oid.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Some(oid.to_owned());
        }
    }
    let packed = fs::read_to_string(common.join("packed-refs")).ok()?;
    packed.lines().find_map(|line| {
        let (oid, refname) = line.split_once(' ')?;
        (refname == name && !oid.starts_with('#')).then(|| oid.to_owned())
    })
}

/// HEAD of a git dir whose refs live in `common`.
pub fn head(git_dir: &Path, common: &Path) -> Option<Head> {
    let text = fs::read_to_string(git_dir.join("HEAD")).ok()?;
    let text = text.trim();
    match text.strip_prefix("ref: ") {
        Some(name) => Some(Head {
            branch: Some(name.to_owned()),
            oid: resolve_ref(common, name),
        }),
        None => Some(Head {
            branch: None,
            oid: Some(text.to_owned()),
        }),
    }
}

#[cfg(test)]
mod seam_tests {
    use super::*;

    #[test]
    fn entry_matches_preserves_baseline_dev_ino_and_validates_identity_mode() {
        let dir =
            std::env::temp_dir().join(format!("af-boundary-repo-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let meta = fs::symlink_metadata(&dir).unwrap();

        #[cfg(not(feature = "test-seams"))]
        {
            // Baseline checks dev+ino only and does not fail on btime_ns mismatches/absence.
            assert!(entry_matches(&dir, meta.dev(), meta.ino(), Some(12345)).unwrap());
            assert!(entry_matches(&dir, meta.dev(), meta.ino(), None).unwrap());
            assert!(!entry_matches(&dir, meta.dev(), meta.ino() ^ 1, None).unwrap());
        }
        #[cfg(feature = "test-seams")]
        {
            assert_eq!(parse_identity_mode(None), Ok(false));
            assert_eq!(
                parse_identity_mode(Some(std::ffi::OsStr::new(""))),
                Ok(false)
            );
            assert_eq!(
                parse_identity_mode(Some(std::ffi::OsStr::new("path"))),
                Ok(true)
            );
            assert!(parse_identity_mode(Some(std::ffi::OsStr::new("invalid"))).is_err());

            let (det_ino, det_bt) = path_identity(&dir);
            assert!(det_bt.is_some());
            assert_eq!(path_identity(&dir), (det_ino, det_bt));
            if std::env::var_os("AF_TEST_IDENTITY").is_none_or(|v| v.is_empty()) {
                assert!(entry_matches(&dir, meta.dev(), meta.ino(), Some(999_999)).unwrap());
                assert!(!entry_matches(&dir, meta.dev(), meta.ino() ^ 1, None).unwrap());
            }
        }
        let _ = fs::remove_dir_all(&dir);
    }
}
