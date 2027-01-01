//! The repository id `<common>/agent-flow/repo-id` (design §3 v2.10.10·v2.10.11
//! incl. the third-review amendment, #140): a UUIDv7 created once (`O_EXCL`
//! temporary + hard link: the first writer wins, a crash leaves either nothing
//! or the whole id), never derived from a path or an inode. Every run records
//! it as `run.created.repo_id`. A missing or malformed file is restored from
//! the ids the **active** runs record when they agree; with no active run
//! recording one, `start`/`install` create a fresh id (ended runs do not
//! count); disagreeing active runs are an error resolved by aborting them.
//! A new id is never issued while an active run records one.

use std::collections::BTreeSet;
use std::fs;
use std::io::{self, Read, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

use af_core::record::Payload;

use crate::fsutil;

pub fn path(common: &Path) -> PathBuf {
    common.join("agent-flow").join("repo-id")
}

/// A lowercase UUIDv7.
pub fn is_uuidv7(id: &str) -> bool {
    let bytes = id.as_bytes();
    bytes.len() == 36
        && bytes.iter().enumerate().all(|(i, b)| match i {
            8 | 13 | 18 | 23 => *b == b'-',
            _ => b.is_ascii_digit() || (b'a'..=b'f').contains(b),
        })
        && bytes[14] == b'7'
        && matches!(bytes[19], b'8' | b'9' | b'a' | b'b')
}

#[cfg(feature = "test-seams")]
fn counter_path_for_seed(seed_path: &Path) -> PathBuf {
    if let Ok(state) = crate::state_root::state_root(&crate::state_root::Env::from_process()) {
        return state.join(".af-test-id-counter");
    }
    let name = seed_path
        .file_name()
        .map_or_else(|| "seed".to_owned(), |n| n.to_string_lossy().into_owned());
    seed_path.with_file_name(format!(".{name}.counter"))
}

#[cfg(feature = "test-seams")]
fn open_regular_nofollow(
    path: &Path,
    flags: rustix::fs::OFlags,
    mode: rustix::fs::Mode,
) -> io::Result<fs::File> {
    let fd = rustix::fs::open(
        path,
        flags
            | rustix::fs::OFlags::NOFOLLOW
            | rustix::fs::OFlags::NONBLOCK
            | rustix::fs::OFlags::CLOEXEC,
        mode,
    )
    .map_err(|e| io::Error::from_raw_os_error(e.raw_os_error()))?;
    let file = fs::File::from(fd);
    if !file.metadata()?.is_file() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("seam file is not a regular file: {}", path.display()),
        ));
    }
    Ok(file)
}

#[cfg(feature = "test-seams")]
fn read_regular_nofollow(path: &Path) -> io::Result<Vec<u8>> {
    let mut file =
        open_regular_nofollow(path, rustix::fs::OFlags::RDONLY, rustix::fs::Mode::empty())?;
    let mut buf = Vec::new();
    file.read_to_end(&mut buf)?;
    Ok(buf)
}

#[cfg(feature = "test-seams")]
fn lock_sibling(
    parent: &Path,
    base_name: &str,
    lock_timeout: std::time::Duration,
) -> io::Result<fs::File> {
    use std::time::{Duration, Instant};

    let lock_path = parent.join(format!(".{base_name}.lock"));
    let lock_file = open_regular_nofollow(
        &lock_path,
        rustix::fs::OFlags::CREATE | rustix::fs::OFlags::RDWR,
        rustix::fs::Mode::from_raw_mode(0o600),
    )?;
    let deadline = Instant::now() + lock_timeout;
    loop {
        match rustix::fs::flock(
            &lock_file,
            rustix::fs::FlockOperation::NonBlockingLockExclusive,
        ) {
            Ok(()) => return Ok(lock_file),
            Err(err) if err == rustix::io::Errno::WOULDBLOCK || err == rustix::io::Errno::INTR => {
                if Instant::now() >= deadline {
                    return Err(io::Error::new(
                        io::ErrorKind::TimedOut,
                        format!(
                            "timed out waiting for counter lock {} after {:?}",
                            lock_path.display(),
                            lock_timeout
                        ),
                    ));
                }
                std::thread::sleep(Duration::from_millis(2));
            }
            Err(err) => return Err(io::Error::from_raw_os_error(err.raw_os_error())),
        }
    }
}

#[cfg(feature = "test-seams")]
fn parse_counter_file(value_path: &Path, create_if_missing: bool) -> io::Result<u64> {
    match read_regular_nofollow(value_path) {
        Ok(bytes) => {
            let raw = String::from_utf8(bytes).map_err(|e| {
                io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("non-UTF-8 counter file {}: {e}", value_path.display()),
                )
            })?;
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("corrupt empty counter file {}", value_path.display()),
                ));
            }
            trimmed.parse::<u64>().map_err(|e| {
                io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("invalid counter file {}: {e}", value_path.display()),
                )
            })
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound && create_if_missing => Ok(0),
        Err(e) => Err(e),
    }
}

#[cfg(feature = "test-seams")]
/// Lockless, non-mutating counter read using `O_RDONLY | O_NOFOLLOW | O_NONBLOCK`
/// and regular-file validation. Because [`atomic_next_u64`] publishes via atomic
/// `rename`, a lockless read sees a complete prior or next value without ever
/// creating a `.lock` file during read-only commands such as `af status`.
pub fn atomic_peek_u64(value_path: &Path) -> io::Result<u64> {
    parse_counter_file(value_path, false)
}

#[cfg(feature = "test-seams")]
/// Crash-safe monotonic counter update backed by a sibling `.lock` file with
/// bounded lock wait, `O_NOFOLLOW | O_NONBLOCK` regular-file verification, and
/// atomic `O_EXCL` staging + `fsync` + `rename` + dir `fsync` (never truncates
/// the value file in place).
pub fn atomic_next_u64(
    value_path: &Path,
    create_if_missing: bool,
    lock_timeout: std::time::Duration,
) -> io::Result<u64> {
    use std::io::Write;
    use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};

    let parent = value_path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    if create_if_missing {
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(parent)?;
    } else if !parent.is_dir() {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            format!("counter parent directory missing: {}", parent.display()),
        ));
    }

    let file_name = value_path
        .file_name()
        .ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("counter path has no filename: {}", value_path.display()),
            )
        })?
        .to_string_lossy();
    let base = file_name.trim_start_matches('.');
    let _lock_file = lock_sibling(parent, base, lock_timeout)?;

    let current = parse_counter_file(value_path, create_if_missing)?;
    let next_val = current.checked_add(1).ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            format!("counter overflow in {}", value_path.display()),
        )
    })?;

    let pid = std::process::id();
    let mut suffix: u64 = 0;
    let (tmp_path, mut tmp_file) = loop {
        let candidate = parent.join(format!(".{base}.tmp-{pid}-{suffix}"));
        match fs::OpenOptions::new()
            .create_new(true)
            .write(true)
            .mode(0o600)
            .open(&candidate)
        {
            Ok(f) => break (candidate, f),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
                suffix = suffix.saturating_add(1);
            }
            Err(e) => return Err(e),
        }
    };

    let write_res = (|| -> io::Result<()> {
        tmp_file.write_all(format!("{next_val}\n").as_bytes())?;
        tmp_file.sync_all()?;
        drop(tmp_file);
        fs::rename(&tmp_path, value_path)?;
        let dir_fd = fs::File::open(parent)?;
        dir_fd.sync_all()?;
        Ok(())
    })();
    if let Err(e) = write_res {
        let _ = fs::remove_file(&tmp_path);
        return Err(e);
    }

    Ok(current)
}

#[cfg(feature = "test-seams")]
pub fn seeded_random_bytes(n: usize) -> io::Result<Option<Vec<u8>>> {
    let seed_var = match std::env::var("AF_TEST_ID_SEED") {
        Ok(v) if !v.is_empty() => v,
        Ok(_) | Err(std::env::VarError::NotPresent) => return Ok(None),
        Err(std::env::VarError::NotUnicode(_)) => {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "AF_TEST_ID_SEED is not valid UTF-8",
            ));
        }
    };
    let seed_path = Path::new(&seed_var);
    let seed = read_regular_nofollow(seed_path)?;
    let counter_path = counter_path_for_seed(seed_path);
    let counter = atomic_next_u64(&counter_path, true, std::time::Duration::from_secs(5))?;

    let mut out = Vec::with_capacity(n);
    let mut block: u64 = 0;
    while out.len() < n {
        let mut input = Vec::with_capacity(seed.len() + 16);
        input.extend_from_slice(&seed);
        input.extend_from_slice(&counter.to_le_bytes());
        if block > 0 {
            input.extend_from_slice(&block.to_le_bytes());
        }
        let digest = af_core::ledger::sha256_bytes(&input);
        let take = (n - out.len()).min(digest.len());
        out.extend_from_slice(&digest[..take]);
        block += 1;
    }
    Ok(Some(out))
}

#[cfg(not(feature = "test-seams"))]
pub fn seeded_random_bytes(_n: usize) -> io::Result<Option<Vec<u8>>> {
    Ok(None)
}

/// Random bytes from `AF_TEST_ID_SEED` (under `test-seams`) or `/dev/urandom`.
pub fn random_bytes(n: usize) -> io::Result<Vec<u8>> {
    if let Some(seeded) = seeded_random_bytes(n)? {
        return Ok(seeded);
    }
    let mut buf = vec![0u8; n];
    fs::File::open("/dev/urandom")?.read_exact(&mut buf)?;
    Ok(buf)
}

/// A new UUIDv7 (ms timestamp — or seeded prefix under `AF_TEST_ID_SEED` — version 7, variant 10).
pub fn uuidv7() -> io::Result<String> {
    let mut b = if let Some(seeded) = seeded_random_bytes(16)? {
        seeded
    } else {
        let ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_millis() as u64);
        let mut buf = vec![0u8; 16];
        fs::File::open("/dev/urandom")?.read_exact(&mut buf)?;
        buf[..6].copy_from_slice(&ms.to_be_bytes()[2..]);
        buf
    };
    b[6] = 0x70 | (b[6] & 0x0f);
    b[8] = 0x80 | (b[8] & 0x3f);
    let h: String = b.iter().map(|x| format!("{x:02x}")).collect();
    Ok(format!(
        "{}-{}-{}-{}-{}",
        &h[0..8],
        &h[8..12],
        &h[12..16],
        &h[16..20],
        &h[20..32]
    ))
}

/// The recorded id; `NotFound` when absent, `InvalidData` when malformed.
pub fn read(common: &Path) -> io::Result<String> {
    let file = path(common);
    let bytes = fsutil::read_regular(&file)?
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "no repo-id"))?;
    let text = String::from_utf8(bytes).unwrap_or_default();
    let id = text.strip_suffix('\n').unwrap_or(&text);
    if is_uuidv7(id) {
        Ok(id.to_owned())
    } else {
        Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("{} is not a UUIDv7 repository id", file.display()),
        ))
    }
}

/// Write `id` as the repo-id: `replace` renames over a damaged file,
/// otherwise the first writer wins (hard link, `EEXIST` keeps the other).
fn write(common: &Path, id: &str, replace: bool) -> io::Result<()> {
    let runtime = common.join("agent-flow");
    match fs::create_dir(&runtime) {
        Ok(()) => {}
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
        Err(e) => return Err(e),
    }
    let tmp = runtime.join(format!(".repo-id.tmp-{}-{}", std::process::id(), uuidv7()?));
    let result = (|| -> io::Result<()> {
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o644)
            .custom_flags(rustix::fs::OFlags::NOFOLLOW.bits() as i32)
            .open(&tmp)?;
        file.write_all(format!("{id}\n").as_bytes())?;
        file.sync_all()?;
        if replace {
            fs::rename(&tmp, path(common))?;
        } else {
            match fs::hard_link(&tmp, path(common)) {
                Ok(()) => {}
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
                Err(e) => return Err(e),
            }
        }
        if let Ok(d) = fs::File::open(&runtime) {
            let _ = d.sync_all();
        }
        Ok(())
    })();
    let _ = fs::remove_file(&tmp);
    result
}

/// Every `run.created.repo_id` an **active** run records (3차 리뷰): a run
/// that ended (`run.done`/`run.aborted`, or the damaged-ledger terminal
/// marker `aborted.json`) does not count. The valid prefix of a damaged
/// ledger counts while it is not aborted (its `run.created` is genesis).
pub fn recorded(common: &Path) -> BTreeSet<String> {
    let mut ids = BTreeSet::new();
    let Ok(entries) = fs::read_dir(common.join("agent-flow").join("runs")) else {
        return ids;
    };
    for entry in entries.flatten() {
        let run = entry.file_name().to_string_lossy().into_owned();
        if fs::symlink_metadata(entry.path().join("aborted.json")).is_ok() {
            continue;
        }
        let Ok(Some(bytes)) = fsutil::read_regular(&entry.path().join("ledger.jsonl")) else {
            continue;
        };
        let read = af_core::read(&bytes, &run);
        let ended = read
            .ledger
            .records
            .last()
            .is_some_and(|r| matches!(r.payload, Payload::RunDone(_) | Payload::RunAborted(_)));
        if ended {
            continue;
        }
        for record in &read.ledger.records {
            if let Payload::RunCreated(created) = &record.payload
                && let Some(id) = &created.repo_id
                && is_uuidv7(id)
            {
                ids.insert(id.clone());
            }
        }
    }
    ids
}

/// The id a controller verb uses (`start`, `abort`, `install`): the file when
/// it reads; otherwise the agreeing record of the active runs (written back
/// atomically), or a fresh id when no active run records one;
/// `InvalidData` when the active runs disagree.
pub fn resolve(common: &Path) -> io::Result<String> {
    if let Ok(id) = read(common) {
        return Ok(id);
    }
    // Restore or replace only under the repository lock, re-reading after it
    // is held (최종 리뷰 개정, Codex 2): concurrent callers converge on one id.
    let runtime = common.join("agent-flow");
    match fs::create_dir(&runtime) {
        Ok(()) => {}
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
        Err(e) => return Err(e),
    }
    let lock = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(runtime.join("worktree-create.lock"))?;
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
    loop {
        match lock.try_lock() {
            Ok(()) => break,
            Err(fs::TryLockError::WouldBlock) => {
                if std::time::Instant::now() >= deadline {
                    return Err(io::Error::new(
                        io::ErrorKind::TimedOut,
                        "worktree-create.lock timed out while resolving repo-id",
                    ));
                }
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            Err(fs::TryLockError::Error(e)) => return Err(e),
        }
    }
    resolve_under_lock(common)
}

pub fn resolve_under_lock(common: &Path) -> io::Result<String> {
    let damaged = match read(common) {
        Ok(id) => return Ok(id),
        Err(e) if e.kind() == io::ErrorKind::NotFound => None,
        Err(e) if e.kind() == io::ErrorKind::InvalidData => Some(e),
        Err(e) => return Err(e),
    };
    let ids = recorded(common);
    let id = match ids.len() {
        0 => uuidv7()?,
        1 => ids.into_iter().next().expect("one"),
        _ => {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!(
                    "{}the active runs record different repository ids ({}) — abort the runs of the \
                     ids that are not this repository's (`af abort --run <id>`), then start again",
                    damaged.map_or_else(String::new, |e| format!("{e}; ")),
                    ids.into_iter().collect::<Vec<_>>().join(", ")
                ),
            ));
        }
    };
    write(common, &id, damaged.is_some())?;
    read(common)
}

/// The id after `install` (§3): [`resolve`].
pub fn ensure_for_install(common: &Path) -> io::Result<String> {
    resolve(common)
}

#[cfg(all(test, feature = "test-seams"))]
mod atomic_counter_tests {
    use super::*;
    use std::os::unix::fs::symlink;
    use std::time::Duration;

    #[test]
    fn atomic_next_and_peek_are_crash_safe_and_reject_symlinks_corrupt_and_timeout() {
        let dir = std::env::temp_dir().join(format!("af-repoid-counter-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        let p = dir.join(".af-test-id-counter");
        assert_eq!(
            atomic_next_u64(&p, false, Duration::from_secs(1))
                .unwrap_err()
                .kind(),
            io::ErrorKind::NotFound
        );
        assert_eq!(
            atomic_next_u64(&p, true, Duration::from_secs(1)).unwrap(),
            0
        );
        // Lock file must NOT have double dots (`..af-test-id-counter.lock`).
        assert!(dir.join(".af-test-id-counter.lock").is_file());
        assert!(!dir.join("..af-test-id-counter.lock").exists());
        // Lockless peek reads without incrementing and never creates a `.lock` file.
        let ro_path = dir.join("readonly-clock");
        fs::write(&ro_path, "42\n").unwrap();
        assert_eq!(atomic_peek_u64(&ro_path).unwrap(), 42);
        assert!(!dir.join(".readonly-clock.lock").exists());
        assert_eq!(atomic_peek_u64(&p).unwrap(), 1);
        assert_eq!(atomic_peek_u64(&p).unwrap(), 1);
        assert_eq!(
            atomic_next_u64(&p, true, Duration::from_secs(1)).unwrap(),
            1
        );
        assert_eq!(fs::read_to_string(&p).unwrap(), "2\n");

        // Symlink value file must be rejected (O_NOFOLLOW).
        let link_p = dir.join("sym-counter");
        symlink(&p, &link_p).unwrap();
        assert!(atomic_next_u64(&link_p, false, Duration::from_secs(1)).is_err());

        // Directory value path must be rejected (not a regular file).
        let sub_dir = dir.join("dir-counter");
        fs::create_dir(&sub_dir).unwrap();
        assert!(atomic_next_u64(&sub_dir, false, Duration::from_secs(1)).is_err());

        // Empty/corrupt file fails loudly (never silently resets to 0).
        fs::write(&p, "").unwrap();
        assert_eq!(
            atomic_next_u64(&p, true, Duration::from_secs(1))
                .unwrap_err()
                .kind(),
            io::ErrorKind::InvalidData
        );
        fs::write(&p, "not-a-number\n").unwrap();
        assert_eq!(
            atomic_next_u64(&p, false, Duration::from_secs(1))
                .unwrap_err()
                .kind(),
            io::ErrorKind::InvalidData
        );

        // Bounded lock wait times out if sibling lock is held.
        fs::write(&p, "10\n").unwrap();
        let lock_file = fs::OpenOptions::new()
            .create(true)
            .read(true)
            .write(true)
            .truncate(false)
            .open(dir.join(".af-test-id-counter.lock"))
            .unwrap();
        rustix::fs::flock(&lock_file, rustix::fs::FlockOperation::LockExclusive).unwrap();
        assert_eq!(
            atomic_next_u64(&p, false, Duration::from_millis(20))
                .unwrap_err()
                .kind(),
            io::ErrorKind::TimedOut
        );
        drop(lock_file);
        assert_eq!(
            atomic_next_u64(&p, false, Duration::from_secs(1)).unwrap(),
            10
        );

        let _ = fs::remove_dir_all(&dir);
    }
}
