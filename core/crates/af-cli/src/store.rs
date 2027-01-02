//! Run ledger storage (design §5 "쓰기"): the IO half of the ledger, outside
//! the pure `af-core`.
//!
//! Layout: `<common>/agent-flow/runs/<run>/ledger.jsonl` and the run lock
//! `ledger.lock` (with its inode anchor `ledger.lock.anchor`) next to it. Every path component below the common dir is
//! opened with `O_NOFOLLOW` relative to its parent directory fd. Writes go
//! through the storage primitive — `O_EXCL` temporary file (0600), file
//! fsync, `renameat` over the ledger, directory fsync — so a reader sees
//! the old or the new ledger, never a torn line. Appends happen only under
//! the run's `flock`, bound to the lock file's inode (no PID is recorded
//! or reclaimed, #124·#226), and only when the tail still has the hash the
//! caller computed its Decision from (`append(record, expected_prev_hash)`).

use std::fs::File;
use std::io::{self, Read, Write};
use std::os::fd::OwnedFd;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use rustix::fs::{
    AtFlags, Dir, FileType, Mode, OFlags, fstat, fsync, linkat, openat, renameat, statat, unlinkat,
};
use serde_json::{Map, Value};

pub const LEDGER: &str = "ledger.jsonl";
pub(crate) const PREPARED_LEDGER_SYNC: &str = "ledger.cleanup-sync.pending";

pub(crate) fn check_cleanup_deadline(deadline: Option<Instant>) -> io::Result<()> {
    if deadline.is_some_and(|limit| Instant::now() >= limit) {
        Err(io::Error::new(io::ErrorKind::TimedOut, "budget_expired"))
    } else {
        Ok(())
    }
}

pub(crate) fn is_prepared_ledger_name(name: &str) -> bool {
    let Some((pid, seq)) = name
        .strip_prefix(".ledger.jsonl.tmp-")
        .and_then(|suffix| suffix.split_once('-'))
    else {
        return false;
    };
    pid.parse::<u32>()
        .is_ok_and(|n| n > 0 && n.to_string() == pid)
        && seq.parse::<u64>().is_ok_and(|n| n.to_string() == seq)
}

pub(crate) fn is_owned_prepared_ledger(stat: &rustix::fs::Stat) -> bool {
    FileType::from_raw_mode(stat.st_mode).is_file()
        && stat.st_uid == rustix::process::geteuid().as_raw()
        && stat.st_nlink == 1
        && stat.st_mode & 0o077 == 0
}

fn cleanup_sync_stat(dir: &OwnedFd, name: &str) -> io::Result<Option<rustix::fs::Stat>> {
    match statat(dir, name, AtFlags::SYMLINK_NOFOLLOW) {
        Ok(st) if is_cleanup_sync_record(&st) => Ok(Some(st)),
        Ok(_) => Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "invalid cleanup sync record",
        )),
        Err(rustix::io::Errno::NOENT) => Ok(None),
        Err(e) => Err(e.into()),
    }
}

fn is_cleanup_sync_record(st: &rustix::fs::Stat) -> bool {
    is_owned_prepared_ledger(st) && st.st_mode & 0o7777 == 0o600 && st.st_size == 0
}

pub(crate) fn cleanup_sync_pending(dir: &OwnedFd, name: &str) -> io::Result<bool> {
    Ok(cleanup_sync_stat(dir, name)?.is_some())
}

pub(crate) fn arm_cleanup_sync(
    dir: &OwnedFd,
    name: &str,
    check_budget: impl Fn() -> io::Result<()>,
) -> io::Result<()> {
    arm_cleanup_sync_inner(dir, name, &check_budget)
}

fn arm_cleanup_sync_inner(
    dir: &OwnedFd,
    name: &str,
    check_budget: &dyn Fn() -> io::Result<()>,
) -> io::Result<()> {
    check_budget()?;
    let fd = match openat(
        dir,
        name,
        OFlags::NOFOLLOW
            | OFlags::NONBLOCK
            | OFlags::CLOEXEC
            | OFlags::WRONLY
            | OFlags::CREATE
            | OFlags::EXCL,
        Mode::from_raw_mode(0o600),
    ) {
        Ok(fd) => fd,
        Err(rustix::io::Errno::EXIST) => {
            cleanup_sync_stat(dir, name)?;
            check_budget()?;
            openat(
                dir,
                name,
                OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC | OFlags::RDONLY,
                Mode::empty(),
            )?
        }
        Err(e) => return Err(e.into()),
    };
    let held = fstat(&fd)?;
    if !cleanup_sync_stat(dir, name)?.is_some_and(|st| {
        is_cleanup_sync_record(&held) && st.st_dev == held.st_dev && st.st_ino == held.st_ino
    }) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "cleanup sync record changed",
        ));
    }
    check_budget()?;
    fsync(&fd)?;
    check_budget()?;
    fsync(dir)?;
    Ok(())
}

pub(crate) fn finish_cleanup_sync(
    dir: &OwnedFd,
    name: &str,
    check_budget: impl Fn() -> io::Result<()>,
    sync: impl FnOnce() -> io::Result<()>,
) -> io::Result<()> {
    let mut sync = Some(sync);
    finish_cleanup_sync_inner(dir, name, &check_budget, &mut || match sync.take() {
        Some(f) => f(),
        None => Ok(()),
    })
}

fn finish_cleanup_sync_inner(
    dir: &OwnedFd,
    name: &str,
    check_budget: &dyn Fn() -> io::Result<()>,
    sync: &mut dyn FnMut() -> io::Result<()>,
) -> io::Result<()> {
    let Some(held) = cleanup_sync_stat(dir, name)? else {
        return Ok(());
    };
    check_budget()?;
    crate::seams::fault("cleanup.before_sync").map_err(|(msg, _)| io::Error::other(msg))?;
    check_budget()?;
    sync()?;
    if !cleanup_sync_stat(dir, name)?
        .is_some_and(|st| st.st_dev == held.st_dev && st.st_ino == held.st_ino)
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "cleanup sync record changed",
        ));
    }
    check_budget()?;
    unlinkat(dir, name, AtFlags::empty())?;
    Ok(())
}

/// `(dev, ino, size, mtime_s, mtime_ns)` of the ledger ([`RunDir::ledger_stamp`]).
pub type LedgerStamp = (u64, u64, i64, i64, i64);
pub const LOCK: &str = "ledger.lock";
/// A hard link to the lock file made when the lock is created: it pins the
/// lock inode so a replaced lock file is detected (#140).
pub const LOCK_ANCHOR: &str = "ledger.lock.anchor";
/// Serialization lock between `abort.intent` publication and ledger commits
/// (CONTRACTS.md §2.3, M0 I10).
pub const COMMIT_GATE: &str = "commit.gate";
pub const COMMIT_GATE_OWNER: &str = "commit.gate.owner";

#[cfg(test)]
std::thread_local! {
    static TEST_FAIL_REPLACE_DIR_SYNC: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}
/// Default timeout for acquiring `commit.gate` (CONTRACTS.md §2.3: 1s -> busy).
pub const COMMIT_GATE_TIMEOUT: Duration = Duration::from_secs(1);

fn replaced(what: &str) -> io::Error {
    io::Error::other(format!(
        "run lock {what}; refusing to write (lock replaced?)"
    ))
}

/// The T3 kill seam (design §19 T3, §32.x PR 15): `AF_TEST_KILL_BEFORE` /
/// `AF_TEST_KILL_AFTER` naming a record type make this process SIGKILL
/// itself right before / right after it durably appends the first record of
/// that type — the controller dies at an append, as in production.
fn kill_seam(var: &str, kind: &str) {
    if kind.is_empty() || std::env::var(var).ok().as_deref() != Some(kind) {
        return;
    }
    let _ = rustix::process::kill_process(rustix::process::getpid(), rustix::process::Signal::KILL);
    // Never go on past the seam, even if the signal could not be sent.
    std::process::abort();
}

const DIR_FLAGS: OFlags = OFlags::RDONLY
    .union(OFlags::DIRECTORY)
    .union(OFlags::NOFOLLOW)
    .union(OFlags::CLOEXEC);

/// An open run directory.
pub struct RunDir {
    dir: OwnedFd,
    common: PathBuf,
    run: String,
    reported_appends: Option<Arc<Mutex<Vec<u64>>>>,
}

struct FlockFileGuard(File);

impl Drop for FlockFileGuard {
    fn drop(&mut self) {
        let _ = self.0.unlock();
    }
}

/// The held run lock. Dropping it releases the lock.
pub struct RunLock {
    _file: FlockFileGuard,
    owner_dir: Option<OwnedFd>,
}

pub enum RunLockEviction {
    StaleOrFrozen,
    AfterWait,
}

impl Drop for RunLock {
    fn drop(&mut self) {
        if let Some(ref dir) = self.owner_dir {
            let _ = unlinkat(dir, "ledger.lock.owner", AtFlags::empty());
        }
    }
}

/// The held `commit.gate` flock serializing `abort.intent` publication with
/// ledger commits (CONTRACTS.md §2.3). Dropping it releases the lock.
pub struct CommitGateLock {
    _file: FlockFileGuard,
    dir: OwnedFd,
    dev: i128,
    ino: i128,
    record_owner: bool,
}

impl Drop for CommitGateLock {
    fn drop(&mut self) {
        if self.record_owner {
            let _ = unlinkat(&self.dir, COMMIT_GATE_OWNER, AtFlags::empty());
        }
    }
}

impl CommitGateLock {
    /// Re-verify that `<run_dir>/commit.gate` still resolves (without following symlinks)
    /// to the exact inode we locked (#140, #129 M3).
    pub fn verify_inode(&self) -> io::Result<()> {
        let now = statat(&self.dir, COMMIT_GATE, AtFlags::SYMLINK_NOFOLLOW)?;
        if i128::from(now.st_dev) != self.dev || i128::from(now.st_ino) != self.ino {
            return Err(io::Error::other(
                "commit.gate was replaced while held; refusing to commit",
            ));
        }
        Ok(())
    }
}

/// Acquire `<run_dir>/commit.gate` flock via `dir_fd` with `O_NOFOLLOW` and
/// regular-file verification, waiting up to `timeout` (1s). Only abort's
/// `publish_abort_intent` (`allow_evict = true`) runs CONTRACTS.md §6.5(e)
/// holder eviction; appenders & `reconcile_live` (`allow_evict = false`) never
/// kill `af abort` inside Step 2's unbounded directory `fsync` (`#51` B1, `#53` M1).
/// Returns `Ok(None)` when `AF_TEST_DISABLE=commit_gate` is active (test builds only).
pub fn lock_commit_gate_in(
    dir_fd: &OwnedFd,
    timeout: Duration,
) -> io::Result<Option<CommitGateLock>> {
    lock_commit_gate_in_with_budget(dir_fd, timeout, None, false)
}

pub fn lock_commit_gate_in_with_budget(
    dir_fd: &OwnedFd,
    timeout: Duration,
    budget_deadline: Option<Instant>,
    allow_evict: bool,
) -> io::Result<Option<CommitGateLock>> {
    lock_commit_gate_inner(dir_fd, timeout, budget_deadline, allow_evict, true)
}

fn lock_commit_gate_inner(
    dir_fd: &OwnedFd,
    timeout: Duration,
    budget_deadline: Option<Instant>,
    allow_evict: bool,
    record_owner: bool,
) -> io::Result<Option<CommitGateLock>> {
    if crate::seams::disabled("commit_gate") {
        return Ok(None);
    }
    let overall_dl = budget_deadline.unwrap_or_else(|| {
        if allow_evict {
            Instant::now() + timeout.saturating_mul(2) + Duration::from_secs(2)
        } else {
            Instant::now() + timeout
        }
    });
    let open_verified = || -> io::Result<(File, rustix::fs::Stat)> {
        let fd = match openat(
            dir_fd,
            COMMIT_GATE,
            OFlags::RDWR | OFlags::CREATE | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
            Mode::from_raw_mode(0o600),
        ) {
            Ok(fd) => fd,
            Err(rustix::io::Errno::LOOP) => {
                return Err(io::Error::other("commit.gate is a symlink"));
            }
            Err(errno) => return Err(errno.into()),
        };
        let held = fstat(&fd)?;
        if !rustix::fs::FileType::from_raw_mode(held.st_mode).is_file() {
            return Err(io::Error::other("commit.gate is not a regular file"));
        }
        Ok((File::from(fd), held))
    };
    let finish_gate = |file: FlockFileGuard,
                       held: rustix::fs::Stat|
     -> io::Result<CommitGateLock> {
        let now = statat(dir_fd, COMMIT_GATE, AtFlags::SYMLINK_NOFOLLOW)?;
        if now.st_dev != held.st_dev || now.st_ino != held.st_ino {
            return Err(io::Error::other(
                "commit.gate was replaced while waiting for it",
            ));
        }
        let dir_clone = dir_fd.try_clone()?;
        if record_owner {
            let verb = std::env::args().nth(1).unwrap_or_else(|| "af".to_owned());
            crate::control::write_owner_in_dir_best_effort(&dir_clone, COMMIT_GATE_OWNER, &verb);
        }
        Ok(CommitGateLock {
            _file: file,
            dir: dir_clone,
            dev: i128::from(held.st_dev),
            ino: i128::from(held.st_ino),
            record_owner,
        })
    };
    let timeout_or_final_try = || -> io::Result<Option<CommitGateLock>> {
        let (file, held) = open_verified()?;
        match file.try_lock() {
            Ok(()) => return finish_gate(FlockFileGuard(file), held).map(Some),
            Err(std::fs::TryLockError::WouldBlock) => {}
            Err(std::fs::TryLockError::Error(e)) => return Err(e),
        }
        Err(io::Error::new(
            io::ErrorKind::TimedOut,
            "commit.gate is held; try again",
        ))
    };

    let mut phase_dl = overall_dl.min(Instant::now() + timeout);
    let mut evicted_once = false;
    loop {
        if Instant::now() >= overall_dl {
            return timeout_or_final_try();
        }
        let (file, held) = open_verified()?;
        let slice = phase_dl
            .saturating_duration_since(Instant::now())
            .min(Duration::from_millis(100));
        if af_sandbox::flock_exclusive_slice(&file, slice)? {
            return finish_gate(FlockFileGuard(file), held).map(Some);
        }
        let now = Instant::now();
        if now >= phase_dl {
            if !allow_evict
                || evicted_once
                || now >= overall_dl
                || crate::seams::disabled("lock_evidence")
            {
                return timeout_or_final_try();
            }
            evicted_once = true;
            let st_now = statat(dir_fd, COMMIT_GATE, AtFlags::SYMLINK_NOFOLLOW)?;
            if st_now.st_dev != held.st_dev || st_now.st_ino != held.st_ino {
                return Err(io::Error::other(
                    "commit.gate was replaced while waiting for it",
                ));
            }
            let cur = crate::control::current_holder_evidence_in(
                &file,
                Some(dir_fd),
                Some(COMMIT_GATE_OWNER),
            );
            let owner = crate::control::read_owner_in_dir(dir_fd, COMMIT_GATE_OWNER);
            // Concurrent `af abort` holds `commit.gate` during Step 2's unbounded dir `fsync`
            // (`§12` L651): only evict another `abort` holder if stopped (`#70` m8, `#83` M2, `#85` m6).
            let live_concurrent_abort = cur.is_some_and(|c| {
                crate::control::is_live_abort_holder(c.pid, c.start_time, owner.as_ref())
            });
            let kill_dl = overall_dl.min(now + Duration::from_secs(2));
            let killed = if !live_concurrent_abort && let Some(ev) = cur {
                crate::control::kill_commit_gate_holder_checked_in(
                    &file,
                    Some(dir_fd),
                    Some(COMMIT_GATE_OWNER),
                    Some(ev),
                    kill_dl,
                )?
            } else {
                false
            };
            if !killed {
                return timeout_or_final_try();
            }
            if file.try_lock().is_ok() {
                return finish_gate(FlockFileGuard(file), held).map(Some);
            }
            phase_dl = overall_dl.min(Instant::now() + timeout);
        }
    }
}

pub enum AppendError {
    /// The tail moved since the caller read it (or no longer reads as a
    /// valid ledger): recompute the Decision.
    Conflict,
    /// `abort.intent` is present on this run; non-abort records are refused
    /// (CONTRACTS.md §2.3, §6.5).
    AbortedIntent,
    /// `renameat` already published the new ledger, only directory `fsync` failed (`#69` B1, `#70` B2).
    DurabilityPending(io::Error),
    Io(io::Error),
}

impl From<io::Error> for AppendError {
    fn from(error: io::Error) -> Self {
        AppendError::Io(error)
    }
}

impl RunDir {
    pub(crate) fn report_appends(&mut self, appends: Arc<Mutex<Vec<u64>>>) {
        self.reported_appends = Some(appends);
    }

    /// Directory handles survive rename: after releasing a lock for an
    /// observation, reopen the canonical path and reject an inode replacement.
    pub fn same_directory(&self, other: &Self) -> io::Result<bool> {
        self.same_directory_fd(&other.dir)
    }

    pub(crate) fn same_directory_fd(&self, other: &OwnedFd) -> io::Result<bool> {
        let original = fstat(&self.dir)?;
        let fresh = fstat(other)?;
        Ok(original.st_dev == fresh.st_dev && original.st_ino == fresh.st_ino)
    }

    pub(crate) fn directory_fd(&self) -> &OwnedFd {
        &self.dir
    }

    /// Repository common git dir for this run.
    pub fn common(&self) -> &Path {
        &self.common
    }

    /// Acquire `<run_dir>/commit.gate` flock (CONTRACTS.md §2.3, non-evicting).
    pub fn lock_commit_gate(&self, timeout: Duration) -> io::Result<Option<CommitGateLock>> {
        lock_commit_gate_in(&self.dir, timeout)
    }

    pub fn lock_commit_gate_with_budget(
        &self,
        timeout: Duration,
        budget_deadline: Option<Instant>,
    ) -> io::Result<Option<CommitGateLock>> {
        lock_commit_gate_inner(&self.dir, timeout, budget_deadline, false, false)
    }

    pub(crate) fn lock_cleanup_gate(
        &self,
        timeout: Duration,
    ) -> io::Result<Option<CommitGateLock>> {
        lock_commit_gate_inner(&self.dir, timeout, None, false, !cfg!(target_os = "linux"))
    }

    /// Open `<common>/agent-flow/runs/<run>/`. `NotFound` means no such run.
    pub fn open(common: &Path, run: &str) -> io::Result<RunDir> {
        let base = rustix::fs::open(
            common,
            OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC,
            Mode::empty(),
        )?;
        let root = openat(&base, "agent-flow", DIR_FLAGS, Mode::empty())?;
        let runs = openat(&root, "runs", DIR_FLAGS, Mode::empty())?;
        let dir = openat(&runs, run, DIR_FLAGS, Mode::empty())?;
        Ok(RunDir {
            dir,
            common: common.to_path_buf(),
            run: run.to_owned(),
            reported_appends: None,
        })
    }

    /// Create `<common>/agent-flow/runs/<run>/` (0700; `runs/` is created
    /// when missing). An existing run directory is an error (`AlreadyExists`):
    /// a run id names one run.
    pub fn create(common: &Path, run: &str) -> io::Result<RunDir> {
        let base = rustix::fs::open(
            common,
            OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC,
            Mode::empty(),
        )?;
        let root = openat(&base, "agent-flow", DIR_FLAGS, Mode::empty())?;
        match rustix::fs::mkdirat(&root, "runs", Mode::from_raw_mode(0o700)) {
            Ok(()) | Err(rustix::io::Errno::EXIST) => {}
            Err(errno) => return Err(errno.into()),
        }
        let runs = openat(&root, "runs", DIR_FLAGS, Mode::empty())?;
        rustix::fs::mkdirat(&runs, run, Mode::from_raw_mode(0o700))?;
        fsync(&runs)?;
        let dir = openat(&runs, run, DIR_FLAGS, Mode::empty())?;
        Ok(RunDir {
            dir,
            common: common.to_path_buf(),
            run: run.to_owned(),
            reported_appends: None,
        })
    }

    /// Write the first ledger of a new run (the run lock held; the run
    /// directory has no ledger yet). `bytes` were sealed by `seal_next`.
    pub fn write_genesis(
        &self,
        lock: &RunLock,
        bytes: &[u8],
        before_publish: impl FnOnce() -> io::Result<()>,
    ) -> io::Result<()> {
        if self.has(LEDGER) {
            return Err(io::Error::other("the run already has a ledger"));
        }
        let read = af_core::read(bytes, &self.run);
        if read.error.is_some() {
            return Err(io::Error::other("the genesis ledger does not read back"));
        }
        self.replace_file_checked(lock, LEDGER, bytes, before_publish)
    }

    /// Walk one component at a time: NOFOLLOW on a slash-containing name
    /// protects only its last component. Keep each verified parent fd.
    fn subdir(&self, path: &str, create: bool) -> io::Result<OwnedFd> {
        let parts: Vec<_> = path.split('/').collect();
        if parts
            .iter()
            .any(|part| part.is_empty() || *part == "." || *part == "..")
        {
            return Err(io::Error::other(format!(
                "{path}: not a plain relative path"
            )));
        }
        let mut parent = self.dir.try_clone()?;
        for part in parts {
            if create {
                match rustix::fs::mkdirat(&parent, part, Mode::from_raw_mode(0o700)) {
                    Ok(()) => fsync(&parent)?,
                    Err(rustix::io::Errno::EXIST) => {}
                    Err(errno) => return Err(errno.into()),
                }
            }
            parent = openat(&parent, part, DIR_FLAGS, Mode::empty())?;
        }
        Ok(parent)
    }

    /// Create `subdir` and its parents (0700), without following any symlink.
    pub fn ensure_dir(&self, _lock: &RunLock, subdir: &str) -> io::Result<()> {
        self.subdir(subdir, true).map(|_| ())
    }

    pub fn write_reference(
        &self,
        _lock: &RunLock,
        subdir: &str,
        name: &str,
        bytes: &[u8],
    ) -> io::Result<()> {
        let sub = self.subdir(subdir, true)?;
        let fd = openat(
            &sub,
            name,
            OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC,
            Mode::from_raw_mode(0o400),
        )?;
        let mut file = File::from(fd);
        file.write_all(bytes)?;
        file.sync_all()?;
        fsync(&sub)?;
        Ok(())
    }

    /// Write `bytes` as `<subdir>/<name>` of the run directory (0700 dir,
    /// 0600 file; staging + fsync + rename). Never the ledger (INV-6).
    pub fn write_in(
        &self,
        _lock: &RunLock,
        subdir: &str,
        name: &str,
        bytes: &[u8],
    ) -> io::Result<()> {
        let sub = self.subdir(subdir, true)?;
        let tmp = format!(".{name}.tmp-{}", std::process::id());
        let fd = openat(
            &sub,
            tmp.as_str(),
            OFlags::WRONLY | OFlags::CREATE | OFlags::TRUNC | OFlags::NOFOLLOW | OFlags::CLOEXEC,
            Mode::from_raw_mode(0o600),
        )?;
        let result = (|| -> io::Result<()> {
            let mut file = File::from(fd);
            file.write_all(bytes)?;
            file.sync_all()?;
            renameat(&sub, tmp.as_str(), &sub, name)?;
            fsync(&sub)?;
            Ok(())
        })();
        if result.is_err() {
            let _ = unlinkat(&sub, tmp.as_str(), AtFlags::empty());
        }
        result
    }

    /// The bytes of `<subdir>/<name>` (`None` when absent; never follows a
    /// symlink and never reads a non-regular file).
    pub fn read_in(&self, subdir: &str, name: &str) -> io::Result<Option<Vec<u8>>> {
        self.read_in_inner(subdir, name, None)
    }

    pub fn read_in_bounded(
        &self,
        subdir: &str,
        name: &str,
        max_bytes: usize,
    ) -> io::Result<Option<Vec<u8>>> {
        self.read_in_inner(subdir, name, Some(max_bytes))
    }

    pub(crate) fn read_fd_bounded(
        fd: OwnedFd,
        max_bytes: Option<usize>,
        label: &str,
    ) -> io::Result<Vec<u8>> {
        let st = fstat(&fd)?;
        if !rustix::fs::FileType::from_raw_mode(st.st_mode).is_file() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("{label} is not a regular file"),
            ));
        }
        let mut bytes = Vec::new();
        let mut file = File::from(fd);
        if let Some(limit) = max_bytes {
            let over = || {
                io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("{label} exceeds {limit} bytes"),
                )
            };
            if u64::try_from(st.st_size).unwrap_or(u64::MAX) > limit as u64 {
                return Err(over());
            }
            file.take((limit as u64).saturating_add(1))
                .read_to_end(&mut bytes)?;
            if bytes.len() > limit {
                return Err(over());
            }
        } else {
            file.read_to_end(&mut bytes)?;
        }
        Ok(bytes)
    }

    fn read_in_inner(
        &self,
        subdir: &str,
        name: &str,
        max_bytes: Option<usize>,
    ) -> io::Result<Option<Vec<u8>>> {
        let sub = match self.subdir(subdir, false) {
            Ok(fd) => fd,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error),
        };
        let fd = match openat(
            &sub,
            name,
            OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
            Mode::empty(),
        ) {
            Ok(fd) => fd,
            Err(rustix::io::Errno::NOENT) => return Ok(None),
            Err(errno) => return Err(errno.into()),
        };
        Self::read_fd_bounded(fd, max_bytes, &format!("{subdir}/{name}")).map(Some)
    }

    pub(crate) fn read_sidecar(&self, name: &str) -> io::Result<Option<Vec<u8>>> {
        let fd = match openat(
            &self.dir,
            name,
            OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
            Mode::empty(),
        ) {
            Ok(fd) => fd,
            Err(rustix::io::Errno::NOENT) => return Ok(None),
            Err(e) => return Err(io::Error::from(e)),
        };
        if !rustix::fs::FileType::from_raw_mode(fstat(&fd)?.st_mode).is_file() {
            return Err(io::Error::other(format!("{name} is not a regular file")));
        }
        let mut bytes = Vec::new();
        File::from(fd).read_to_end(&mut bytes)?;
        Ok(Some(bytes))
    }

    pub(crate) fn read_sidecar_bounded(&self, name: &str, max_bytes: u64) -> Option<Vec<u8>> {
        af_boundary::repo::read_regular_file_at(&self.dir, Path::new(name), Some(max_bytes))
            .map(|(bytes, _)| bytes)
    }

    pub fn run(&self) -> &str {
        &self.run
    }

    /// The ledger bytes; a missing ledger file reads as no bytes (which
    /// `af-core` reports as corruption, never as an empty run).
    pub fn read_ledger(&self) -> io::Result<Vec<u8>> {
        self.read_ledger_inner(false)
    }

    /// Read-only variant of [`Self::read_ledger`] that NEVER logs to `AF_TEST_FAULT_LOG` (#189 #19).
    pub fn read_ledger_quiet(&self) -> io::Result<Vec<u8>> {
        self.read_ledger_inner(true)
    }

    pub fn read_ledger_from(&self, offset: u64) -> io::Result<Option<Vec<u8>>> {
        use std::io::{Read, Seek, SeekFrom};

        const MAX_TAIL_READ_BYTES: u64 = 64 * 1024 * 1024;
        #[cfg(feature = "test-seams")]
        if std::env::var("AF_TEST_FAULT")
            .ok()
            .is_some_and(|v| v.contains("ledger.corrupt_on_read"))
            && crate::seams::fault_fail_quiet("ledger.corrupt_on_read")
        {
            return Ok(None);
        }
        let fd = match openat(
            &self.dir,
            LEDGER,
            OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
            Mode::empty(),
        ) {
            Ok(fd) => fd,
            Err(rustix::io::Errno::NOENT) => return Ok(None),
            Err(errno) => return Err(errno.into()),
        };
        let st = fstat(&fd)?;
        if !rustix::fs::FileType::from_raw_mode(st.st_mode).is_file() {
            return Err(io::Error::other("ledger is not a regular file"));
        }
        let size = u64::try_from(st.st_size).unwrap_or(0);
        if size < offset || size.saturating_sub(offset) > MAX_TAIL_READ_BYTES {
            return Ok(None);
        }
        let mut file = File::from(fd);
        file.seek(SeekFrom::Start(offset))?;
        let mut bytes = Vec::new();
        file.take(MAX_TAIL_READ_BYTES + 1).read_to_end(&mut bytes)?;
        if bytes.len() as u64 > MAX_TAIL_READ_BYTES {
            return Ok(None);
        }
        Ok(Some(bytes))
    }

    fn read_ledger_inner(&self, quiet: bool) -> io::Result<Vec<u8>> {
        #[cfg(feature = "test-seams")]
        if std::env::var("AF_TEST_FAULT")
            .ok()
            .is_some_and(|v| v.contains("ledger.corrupt_on_read"))
        {
            let triggered = if quiet {
                crate::seams::fault_fail_quiet("ledger.corrupt_on_read")
            } else {
                crate::seams::fault_fail("ledger.corrupt_on_read")
            };
            if triggered {
                return Ok(b"{corrupt\n".to_vec());
            }
        }
        #[cfg(not(feature = "test-seams"))]
        let _ = quiet;
        let fd = match openat(
            &self.dir,
            LEDGER,
            // O_NONBLOCK: a FIFO must not wait for a writer before the type check.
            OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
            Mode::empty(),
        ) {
            Ok(fd) => fd,
            Err(rustix::io::Errno::NOENT) => return Ok(Vec::new()),
            Err(errno) => return Err(errno.into()),
        };
        if !rustix::fs::FileType::from_raw_mode(fstat(&fd)?.st_mode).is_file() {
            return Err(io::Error::other("ledger is not a regular file"));
        }
        let mut bytes = Vec::new();
        File::from(fd).read_to_end(&mut bytes)?;
        Ok(bytes)
    }

    /// What the ledger name is when it exists as something other than a
    /// regular file: `directory|symlink|fifo|socket|device` (`other` for a
    /// type none of those names). One no-follow `fstatat`, nothing opened (so a
    /// FIFO cannot block). `None` for a regular file and for an absent name;
    /// other errors are returned.
    pub fn ledger_not_regular(&self) -> io::Result<Option<&'static str>> {
        use rustix::fs::FileType;
        match statat(&self.dir, LEDGER, AtFlags::SYMLINK_NOFOLLOW) {
            Ok(st) => Ok(match FileType::from_raw_mode(st.st_mode) {
                FileType::RegularFile => None,
                FileType::Directory => Some("directory"),
                FileType::Symlink => Some("symlink"),
                FileType::Fifo => Some("fifo"),
                FileType::Socket => Some("socket"),
                FileType::CharacterDevice | FileType::BlockDevice => Some("device"),
                _ => Some("other"),
            }),
            Err(rustix::io::Errno::NOENT) => Ok(None),
            Err(errno) => Err(errno.into()),
        }
    }

    /// The ledger's `(dev, ino, size, mtime_s, mtime_ns)` without reading it
    /// (`None`: absent) — what `status --watch` compares between reads
    /// (§32.x feat/1b-observability 1: one `fstatat`, no lock).
    // The `stat` field types differ between targets (the darwin port).
    #[allow(clippy::unnecessary_cast)]
    pub fn ledger_stamp(&self) -> io::Result<Option<LedgerStamp>> {
        match statat(&self.dir, LEDGER, AtFlags::SYMLINK_NOFOLLOW) {
            Ok(st) => Ok(Some((
                st.st_dev as u64,
                st.st_ino as u64,
                st.st_size as i64,
                st.st_mtime as i64,
                st.st_mtime_nsec as i64,
            ))),
            Err(rustix::io::Errno::NOENT) => Ok(None),
            Err(errno) => Err(errno.into()),
        }
    }

    /// Unbounded blocking `flock` helper restricted strictly to unit tests (`CONTRACTS §6.5`
    /// prohibits unbounded `file.lock()` in operational paths).
    #[cfg(test)]
    pub fn lock(&self) -> io::Result<RunLock> {
        self.ensure_lock_names(false)?;
        let fd = match openat(
            &self.dir,
            LOCK,
            OFlags::RDWR | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
            Mode::empty(),
        ) {
            Ok(fd) => fd,
            Err(rustix::io::Errno::NOENT) => return Err(replaced("disappeared")),
            Err(rustix::io::Errno::LOOP) => return Err(replaced("is a symlink")),
            Err(errno) => return Err(errno.into()),
        };
        let held = fstat(&fd)?;
        if !rustix::fs::FileType::from_raw_mode(held.st_mode).is_file() {
            return Err(replaced("is not a regular file"));
        }
        let same = |name: &str| {
            statat(&self.dir, name, AtFlags::SYMLINK_NOFOLLOW)
                .is_ok_and(|now| now.st_dev == held.st_dev && now.st_ino == held.st_ino)
        };
        // Judge before waiting (a replaced lock may be held forever) and
        // again after acquiring (it may be replaced while we wait).
        if !same(LOCK_ANCHOR) {
            return Err(replaced("is not the inode its anchor pins"));
        }
        let file = File::from(fd);
        file.lock()?;
        let file = FlockFileGuard(file);
        if !(same(LOCK) && same(LOCK_ANCHOR)) {
            return Err(replaced("was replaced while waiting for it"));
        }
        {
            let owner_dir = self.dir.try_clone().ok();
            if let Some(ref d) = owner_dir {
                let verb = std::env::args().nth(1).unwrap_or_else(|| "af".to_owned());
                crate::control::write_owner_in_dir_best_effort(d, "ledger.lock.owner", &verb);
            }
            Ok(RunLock {
                _file: file,
                owner_dir,
            })
        }
    }

    pub fn try_lock_until(&self, deadline: std::time::Instant) -> io::Result<RunLock> {
        let timed_out = || {
            io::Error::new(
                io::ErrorKind::TimedOut,
                "the bound has passed; the run lock was not tried",
            )
        };
        let interrupted_err = || {
            io::Error::new(
                io::ErrorKind::Interrupted,
                "interrupted while waiting for run lock",
            )
        };
        if af_sandbox::interrupted() {
            return Err(interrupted_err());
        }
        if std::time::Instant::now() >= deadline {
            return Err(timed_out());
        }
        self.ensure_lock_names(false)?;
        let lock_path = self
            .common
            .join("agent-flow")
            .join("runs")
            .join(&self.run)
            .join(LOCK);
        loop {
            if af_sandbox::interrupted() {
                return Err(interrupted_err());
            }
            let now = std::time::Instant::now();
            if now >= deadline {
                return Err(timed_out());
            }
            let (file, held) = self.open_verified_run_lock()?;
            let now = std::time::Instant::now();
            if now >= deadline {
                return Err(timed_out());
            }
            let slice = deadline
                .saturating_duration_since(now)
                .min(Duration::from_millis(200));
            if af_sandbox::flock_exclusive_slice(&file, slice)? {
                let file = FlockFileGuard(file);
                if std::time::Instant::now() >= deadline {
                    drop(file);
                    return Err(timed_out());
                }
                let lock = self.finish_run_lock(file, &held)?;
                if std::time::Instant::now() >= deadline {
                    drop(lock);
                    return Err(timed_out());
                }
                return Ok(lock);
            }
            if af_sandbox::interrupted() {
                return Err(interrupted_err());
            }
            let now = std::time::Instant::now();
            if now >= deadline {
                return Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    "the run lock is held; try again",
                ));
            }
            if !crate::seams::disabled("lock_evidence")
                && statat(&self.dir, LOCK_ANCHOR, AtFlags::SYMLINK_NOFOLLOW)
                    .is_ok_and(|a| a.st_dev == held.st_dev && a.st_ino == held.st_ino)
            {
                let cur = crate::control::current_holder_evidence_in(
                    &file,
                    Some(&self.dir),
                    Some("ledger.lock.owner"),
                );
                let kill_dl = deadline.min(now + Duration::from_secs(3));
                if crate::control::kill_lock_holder_if_expired_or_frozen_in(
                    &file,
                    Some(&self.dir),
                    Some("ledger.lock.owner"),
                    &lock_path,
                    cur,
                    kill_dl,
                )? {
                    if std::time::Instant::now() < deadline
                        && let Ok((f2, h2)) = self.open_verified_run_lock()
                        && f2.try_lock().is_ok()
                    {
                        let lock = self.finish_run_lock(FlockFileGuard(f2), &h2)?;
                        if std::time::Instant::now() < deadline {
                            return Ok(lock);
                        }
                        drop(lock);
                        return Err(timed_out());
                    }
                    continue;
                }
            }
        }
    }

    /// Acquire the run lock with CONTRACTS.md §6.5(a)(b) holder kill: wait up to `wait`
    /// (bounded by `deadline`), if timed out kill the verified `/proc/locks` holder
    /// via pidfd (unless `AF_TEST_DISABLE=lock_evidence`), then wait up to `wait` again.
    pub fn lock_timeout_or_kill_holder(
        &self,
        wait: std::time::Duration,
        deadline: std::time::Instant,
    ) -> io::Result<RunLock> {
        self.lock_timeout_with_policy(wait, deadline, true)
    }

    /// Acquire the run lock with explicit CONTRACTS.md §6.5 holder-kill eligibility:
    /// - `allow_wait_kill == true`: abort/promotion/empty-confirm (§6.5(a)(b)) may evict
    ///   the verified FLOCK holder after waiting `wait` (5s).
    /// - `allow_wait_kill == false`: non-aborted `live`/`done` (§6.1, §6.5(c)(d)) NEVER kills
    ///   a healthy holder after 5s; it evicts ONLY if the holder is inside a frozen scope
    ///   (§6.5(d)) OR its verified `.owner` record is >= 60s old (§6.5(c)).
    fn open_verified_run_lock(&self) -> io::Result<(File, rustix::fs::Stat)> {
        let fd = match openat(
            &self.dir,
            LOCK,
            OFlags::RDWR | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
            Mode::empty(),
        ) {
            Ok(fd) => fd,
            Err(rustix::io::Errno::NOENT) => return Err(replaced("disappeared")),
            Err(rustix::io::Errno::LOOP) => return Err(replaced("is a symlink")),
            Err(errno) => return Err(errno.into()),
        };
        let held = fstat(&fd)?;
        if !rustix::fs::FileType::from_raw_mode(held.st_mode).is_file() {
            return Err(replaced("is not a regular file"));
        }
        if !statat(&self.dir, LOCK_ANCHOR, AtFlags::SYMLINK_NOFOLLOW)
            .is_ok_and(|now| now.st_dev == held.st_dev && now.st_ino == held.st_ino)
        {
            return Err(replaced("is not the inode its anchor pins"));
        }
        Ok((File::from(fd), held))
    }

    fn finish_run_lock(
        &self,
        file: FlockFileGuard,
        held: &rustix::fs::Stat,
    ) -> io::Result<RunLock> {
        let same = |name: &str| {
            statat(&self.dir, name, AtFlags::SYMLINK_NOFOLLOW)
                .is_ok_and(|now| now.st_dev == held.st_dev && now.st_ino == held.st_ino)
        };
        if !(same(LOCK) && same(LOCK_ANCHOR)) {
            return Err(replaced("was replaced while waiting for it"));
        }
        let owner_dir = self.dir.try_clone().ok();
        if let Some(ref d) = owner_dir {
            let verb = std::env::args().nth(1).unwrap_or_else(|| "af".to_owned());
            crate::control::write_owner_in_dir_best_effort(d, "ledger.lock.owner", &verb);
        }
        Ok(RunLock {
            _file: file,
            owner_dir,
        })
    }

    pub fn lock_timeout_with_policy(
        &self,
        wait: std::time::Duration,
        deadline: std::time::Instant,
        allow_wait_kill: bool,
    ) -> io::Result<RunLock> {
        let eviction = if allow_wait_kill {
            RunLockEviction::AfterWait
        } else {
            RunLockEviction::StaleOrFrozen
        };
        self.lock_timeout_while(wait, deadline, eviction, || Ok(true))?
            .ok_or_else(|| io::Error::other("run lock eligibility changed"))
    }

    pub fn lock_timeout_while(
        &self,
        wait: Duration,
        deadline: Instant,
        eviction: RunLockEviction,
        mut eligible: impl FnMut() -> io::Result<bool>,
    ) -> io::Result<Option<RunLock>> {
        if !eligible()? {
            return Ok(None);
        }
        if Instant::now() >= deadline {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                format!("run {} lock held past deadline", self.run),
            ));
        }
        self.ensure_lock_names(false)?;
        let lock_path = self
            .common
            .join("agent-flow")
            .join("runs")
            .join(&self.run)
            .join(LOCK);
        let mut phase_dl = deadline.min(Instant::now() + wait);
        let mut evicted_once = false;
        let mut cooldown_until: Option<Instant> = None;
        loop {
            if af_sandbox::interrupted() {
                return Err(io::Error::new(
                    io::ErrorKind::Interrupted,
                    "interrupted while waiting for run lock",
                ));
            }
            let now = Instant::now();
            if now >= deadline {
                return self
                    .try_run_lock_timeout_fallback(&format!(
                        "run {} lock held past deadline",
                        self.run
                    ))
                    .map(Some);
            }
            let (file, held) = self.open_verified_run_lock()?;
            // Keep full 200ms `flock` slice even during eviction cooldown (`#85` m5).
            let slice = phase_dl
                .saturating_duration_since(now)
                .min(Duration::from_millis(200));
            if af_sandbox::flock_exclusive_slice(&file, slice)? {
                return self.finish_run_lock(FlockFileGuard(file), &held).map(Some);
            }
            if af_sandbox::interrupted() {
                return Err(io::Error::new(
                    io::ErrorKind::Interrupted,
                    "interrupted while waiting for run lock",
                ));
            }
            let now = Instant::now();
            if !eligible()? {
                return Ok(None);
            }
            if now >= deadline {
                return self
                    .try_run_lock_timeout_fallback(&format!(
                        "run {} lock held past deadline",
                        self.run
                    ))
                    .map(Some);
            }
            if matches!(eviction, RunLockEviction::AfterWait) {
                if now >= phase_dl {
                    if evicted_once || crate::seams::disabled("lock_evidence") {
                        return self
                            .try_run_lock_timeout_fallback(&format!(
                                "run {} lock held past deadline",
                                self.run
                            ))
                            .map(Some);
                    }
                    evicted_once = true;
                    let cur_holder = crate::control::current_holder_evidence_in(
                        &file,
                        Some(&self.dir),
                        Some("ledger.lock.owner"),
                    );
                    if !eligible()? {
                        return Ok(None);
                    }
                    let kill_dl = deadline.min(now + Duration::from_secs(2));
                    let killed = cur_holder.is_some()
                        && statat(&self.dir, LOCK_ANCHOR, AtFlags::SYMLINK_NOFOLLOW)
                            .is_ok_and(|a| a.st_dev == held.st_dev && a.st_ino == held.st_ino)
                        && crate::control::kill_lock_holder_on_file_checked_in(
                            &file,
                            Some(&self.dir),
                            Some("ledger.lock.owner"),
                            cur_holder,
                            kill_dl,
                        )?;
                    if !killed {
                        return self
                            .try_run_lock_timeout_fallback(&format!(
                                "run {} lock held past deadline",
                                self.run
                            ))
                            .map(Some);
                    }
                    if let Ok((f2, h2)) = self.open_verified_run_lock()
                        && f2.try_lock().is_ok()
                    {
                        return self.finish_run_lock(FlockFileGuard(f2), &h2).map(Some);
                    }
                    // CONTRACTS.md §12: at most one verified kill + second `min(wait, rem)` phase.
                    phase_dl = deadline.min(Instant::now() + wait);
                }
            } else {
                if now >= phase_dl {
                    return self
                        .try_run_lock_timeout_fallback(&format!(
                            "run {} lock held past deadline",
                            self.run
                        ))
                        .map(Some);
                }
                if matches!(eviction, RunLockEviction::StaleOrFrozen)
                    && cooldown_until.is_none_or(|c| now >= c)
                    && !crate::seams::disabled("lock_evidence")
                    && statat(&self.dir, LOCK_ANCHOR, AtFlags::SYMLINK_NOFOLLOW)
                        .is_ok_and(|a| a.st_dev == held.st_dev && a.st_ino == held.st_ino)
                {
                    let cur = crate::control::current_holder_evidence_in(
                        &file,
                        Some(&self.dir),
                        Some("ledger.lock.owner"),
                    );
                    if !eligible()? {
                        return Ok(None);
                    }
                    if cur.is_some()
                        && crate::control::kill_lock_holder_if_expired_or_frozen_in(
                            &file,
                            Some(&self.dir),
                            Some("ledger.lock.owner"),
                            &lock_path,
                            cur,
                            phase_dl.min(now + Duration::from_secs(2)),
                        )?
                    {
                        cooldown_until = None;
                        if let Ok((f2, h2)) = self.open_verified_run_lock()
                            && f2.try_lock().is_ok()
                        {
                            return self.finish_run_lock(FlockFileGuard(f2), &h2).map(Some);
                        }
                        continue;
                    }
                    cooldown_until = Some(Instant::now() + Duration::from_millis(25));
                }
            }
        }
    }

    /// Acquire the run lock bounded by `wait`, re-evaluating §6.5(c) aged `.owner`
    /// (`>= owner_stale_ttl_ns()`) and §6.5(d) frozen-scope holder continuously on every
    /// kernel-blocking `flock` slice up to `wait` (CONTRACTS.md §6.5, `#51` M2, `#53` M2,
    /// non-evicting at exact `wait == TTL` boundary per `#70` M4).
    fn try_run_lock_timeout_fallback(&self, msg: &str) -> io::Result<RunLock> {
        let (file, held) = self.open_verified_run_lock()?;
        match file.try_lock() {
            Ok(()) => return self.finish_run_lock(FlockFileGuard(file), &held),
            Err(std::fs::TryLockError::WouldBlock) => {}
            Err(std::fs::TryLockError::Error(e)) => return Err(e),
        }
        Err(io::Error::new(io::ErrorKind::TimedOut, msg.to_owned()))
    }

    pub fn lock_timeout_with_stale_or_frozen(&self, wait: Duration) -> io::Result<RunLock> {
        self.lock_timeout_with_stale_or_frozen_inner(wait, true)
    }

    pub fn lock_timeout_with_stale_or_frozen_ignoring_interrupt(
        &self,
        wait: Duration,
    ) -> io::Result<RunLock> {
        self.lock_timeout_with_stale_or_frozen_inner(wait, false)
    }

    fn lock_timeout_with_stale_or_frozen_inner(
        &self,
        wait: Duration,
        check_interrupted: bool,
    ) -> io::Result<RunLock> {
        let deadline = Instant::now() + wait;
        if wait.is_zero() {
            self.ensure_lock_names(false)?;
            let (file, held) = self.open_verified_run_lock()?;
            if file.try_lock().is_ok() {
                return self.finish_run_lock(FlockFileGuard(file), &held);
            }
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "the run lock is held; try again",
            ));
        }
        self.ensure_lock_names(false)?;
        let lock_path = self
            .common
            .join("agent-flow")
            .join("runs")
            .join(&self.run)
            .join(LOCK);
        loop {
            if check_interrupted && af_sandbox::interrupted() {
                return Err(io::Error::new(
                    io::ErrorKind::Interrupted,
                    "interrupted while waiting for run lock",
                ));
            }
            let now = Instant::now();
            if now >= deadline {
                return self.try_run_lock_timeout_fallback("the run lock is held; try again");
            }
            let (file, held) = self.open_verified_run_lock()?;
            let slice = deadline
                .saturating_duration_since(now)
                .min(Duration::from_millis(200));
            if af_sandbox::flock_exclusive_slice(&file, slice)? {
                return self.finish_run_lock(FlockFileGuard(file), &held);
            }
            if check_interrupted && af_sandbox::interrupted() {
                return Err(io::Error::new(
                    io::ErrorKind::Interrupted,
                    "interrupted while waiting for run lock",
                ));
            }
            let now = Instant::now();
            if now >= deadline {
                return self.try_run_lock_timeout_fallback("the run lock is held; try again");
            }
            if !crate::seams::disabled("lock_evidence")
                && statat(&self.dir, LOCK_ANCHOR, AtFlags::SYMLINK_NOFOLLOW)
                    .is_ok_and(|a| a.st_dev == held.st_dev && a.st_ino == held.st_ino)
            {
                let cur = crate::control::current_holder_evidence_in(
                    &file,
                    Some(&self.dir),
                    Some("ledger.lock.owner"),
                );
                let kill_dl = deadline.min(now + Duration::from_secs(3));
                if crate::control::kill_lock_holder_if_expired_or_frozen_in(
                    &file,
                    Some(&self.dir),
                    Some("ledger.lock.owner"),
                    &lock_path,
                    cur,
                    kill_dl,
                )? {
                    if let Ok((f2, h2)) = self.open_verified_run_lock()
                        && f2.try_lock().is_ok()
                    {
                        return self.finish_run_lock(FlockFileGuard(f2), &h2);
                    }
                    continue;
                }
            }
        }
    }

    /// Acquire the run lock with explicit `timeout` using bounded kernel-blocking
    /// `flock` slices (visible in `/proc/locks` wait chains without hanging indefinitely).
    pub fn lock_timeout(&self, timeout: std::time::Duration) -> io::Result<RunLock> {
        self.lock_until(Instant::now() + timeout)
    }

    pub(crate) fn lock_until(&self, deadline: Instant) -> io::Result<RunLock> {
        self.ensure_lock_names(false)?;
        loop {
            let (file, held) = self.open_verified_run_lock()?;
            match file.try_lock() {
                Ok(()) => return self.finish_run_lock(FlockFileGuard(file), &held),
                Err(std::fs::TryLockError::WouldBlock) => {}
                Err(std::fs::TryLockError::Error(e)) => return Err(e),
            }
            if af_sandbox::interrupted() {
                return Err(io::Error::new(
                    io::ErrorKind::Interrupted,
                    "interrupted while waiting for run lock",
                ));
            }
            let slice = deadline
                .saturating_duration_since(Instant::now())
                .min(Duration::from_millis(200));
            if slice.is_zero() {
                return Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    "the run lock is held; try again",
                ));
            }
            if af_sandbox::flock_exclusive_slice(&file, slice)? {
                return self.finish_run_lock(FlockFileGuard(file), &held);
            }
            if af_sandbox::interrupted() {
                return Err(io::Error::new(
                    io::ErrorKind::Interrupted,
                    "interrupted while waiting for run lock",
                ));
            }
            if std::time::Instant::now() >= deadline {
                return Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    "the run lock is held; try again",
                ));
            }
        }
    }

    fn present(&self, name: &str) -> io::Result<Option<rustix::fs::Stat>> {
        match statat(&self.dir, name, AtFlags::SYMLINK_NOFOLLOW) {
            Ok(stat) => Ok(Some(stat)),
            Err(rustix::io::Errno::NOENT) => Ok(None),
            Err(errno) => Err(errno.into()),
        }
    }

    /// Make both lock names exist. They are made by linking one `O_EXCL`
    /// temporary file to both names; an interruption between the links
    /// leaves one name, which is repaired by linking the survivor to the
    /// missing name, in either order. Two names on two inodes are left for
    /// [`RunDir::lock`] to refuse. `stop_after_first_link` lets tests
    /// interrupt the initialisation.
    fn ensure_lock_names(&self, stop_after_first_link: bool) -> io::Result<()> {
        for _ in 0..8 {
            match (self.present(LOCK_ANCHOR)?, self.present(LOCK)?) {
                (Some(_), Some(_)) => return Ok(()),
                (Some(anchor), None) => self.relink(LOCK_ANCHOR, &anchor, LOCK)?,
                (None, Some(lock)) => self.relink(LOCK, &lock, LOCK_ANCHOR)?,
                (None, None) => {
                    self.create_lock_names(stop_after_first_link)?;
                    if stop_after_first_link {
                        return Ok(());
                    }
                }
            }
        }
        Err(io::Error::other("run lock names keep changing"))
    }

    fn relink(&self, from: &str, survivor: &rustix::fs::Stat, to: &str) -> io::Result<()> {
        if !rustix::fs::FileType::from_raw_mode(survivor.st_mode).is_file() {
            return Err(replaced(
                "survivor of an interrupted initialisation is not a regular file",
            ));
        }
        match linkat(&self.dir, from, &self.dir, to, AtFlags::empty()) {
            // EXIST: another process repaired it; NOENT: the survivor went
            // away. Either way the caller looks again.
            Ok(()) | Err(rustix::io::Errno::EXIST) | Err(rustix::io::Errno::NOENT) => {}
            Err(errno) => return Err(errno.into()),
        }
        fsync(&self.dir)?;
        Ok(())
    }

    fn create_lock_names(&self, stop_after_first_link: bool) -> io::Result<()> {
        let (name, fd) = self.exclusive_temp(LOCK)?;
        let result = (|| -> io::Result<()> {
            File::from(fd).sync_all()?;
            for target in [LOCK_ANCHOR, LOCK] {
                match linkat(
                    &self.dir,
                    name.as_str(),
                    &self.dir,
                    target,
                    AtFlags::empty(),
                ) {
                    Ok(()) => {}
                    // Another process created this name first. Linking our
                    // temporary to the other name would pin a second inode,
                    // so stop: the caller looks again and links the survivor.
                    Err(rustix::io::Errno::EXIST) => break,
                    Err(errno) => return Err(errno.into()),
                }
                if stop_after_first_link {
                    break;
                }
            }
            Ok(())
        })();
        let _ = unlinkat(&self.dir, name.as_str(), AtFlags::empty());
        fsync(&self.dir)?;
        result
    }

    /// A new `.<base>.tmp-<pid>-<n>` file (`O_EXCL`, 0600) in the run dir.
    fn exclusive_temp(&self, base: &str) -> io::Result<(String, OwnedFd)> {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        loop {
            let name = format!(
                ".{base}.tmp-{}-{}",
                std::process::id(),
                COUNTER.fetch_add(1, Ordering::Relaxed)
            );
            match openat(
                &self.dir,
                name.as_str(),
                OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC,
                Mode::from_raw_mode(0o600),
            ) {
                Ok(fd) => return Ok((name, fd)),
                Err(rustix::io::Errno::EXIST) => continue,
                Err(errno) => return Err(errno.into()),
            }
        }
    }

    fn replace_ledger_with_fault(
        &self,
        lock: &RunLock,
        bytes: &[u8],
        reservation_fault: bool,
        before_rename: impl FnOnce() -> Result<Option<CommitGateLock>, AppendError>,
    ) -> Result<(), AppendError> {
        self.replace_file_split_with_fault(lock, LEDGER, bytes, reservation_fault, |name| {
            let gate = before_rename()?;
            renameat(&self.dir, name, &self.dir, LEDGER)
                .map_err(|errno| AppendError::Io(errno.into()))?;
            drop(gate);
            Ok(())
        })
    }

    pub(crate) fn cleanup_prepared_ledgers(
        &self,
        _lock: &RunLock,
        deadline: Instant,
    ) -> io::Result<bool> {
        self.cleanup_prepared_ledgers_checked(
            || check_cleanup_deadline(Some(deadline)),
            || fsync(&self.dir).map_err(Into::into),
        )
    }

    fn cleanup_prepared_ledgers_checked(
        &self,
        check_budget: impl Fn() -> io::Result<()>,
        sync: impl Fn() -> io::Result<()>,
    ) -> io::Result<bool> {
        check_budget()?;
        finish_cleanup_sync(&self.dir, PREPARED_LEDGER_SYNC, &check_budget, &sync)?;
        let entries = Dir::read_from(&self.dir)?;
        let mut removed = false;
        for entry in entries {
            check_budget()?;
            let entry = entry?;
            let Ok(name) = entry.file_name().to_str() else {
                continue;
            };
            if !is_prepared_ledger_name(name) {
                continue;
            }
            let Some(held) = self.present(name)?.filter(is_owned_prepared_ledger) else {
                continue;
            };
            if !removed {
                arm_cleanup_sync(&self.dir, PREPARED_LEDGER_SYNC, &check_budget)?;
            }
            if !self.present(name)?.is_some_and(|st| {
                is_owned_prepared_ledger(&st)
                    && st.st_dev == held.st_dev
                    && st.st_ino == held.st_ino
            }) {
                return Err(io::Error::other("prepared ledger changed before cleanup"));
            }
            check_budget()?;
            unlinkat(&self.dir, name, AtFlags::empty())?;
            removed = true;
            crate::seams::fault("cleanup.prepared_unlinked")
                .map_err(|(msg, _)| io::Error::other(msg))?;
        }
        if removed {
            finish_cleanup_sync(&self.dir, PREPARED_LEDGER_SYNC, &check_budget, sync)?;
        }
        Ok(removed)
    }

    /// Replace the run-dir file `target` with `bytes` under the run lock
    /// (staging + fsync + rename + dir fsync), distinguishing pre-rename failures
    /// (`Io`) from post-rename directory-sync durability failure (`DurabilityPending`).
    #[cfg(test)]
    pub(crate) fn inject_next_replace_dir_sync_failure() {
        TEST_FAIL_REPLACE_DIR_SYNC.with(|c| c.set(true));
    }

    fn replace_file_split(
        &self,
        lock: &RunLock,
        target: &str,
        bytes: &[u8],
        commit: impl FnOnce(&str) -> Result<(), AppendError>,
    ) -> Result<(), AppendError> {
        self.replace_file_split_with_fault(lock, target, bytes, false, commit)
    }

    fn replace_file_split_with_fault(
        &self,
        _lock: &RunLock,
        target: &str,
        bytes: &[u8],
        reservation_fault: bool,
        commit: impl FnOnce(&str) -> Result<(), AppendError>,
    ) -> Result<(), AppendError> {
        let (name, fd) = self.exclusive_temp(target)?;
        let write_sync_rename = (|| -> Result<(), AppendError> {
            let mut file = File::from(fd);
            file.write_all(bytes)?;
            file.sync_all()?;
            commit(&name)
        })();
        if let Err(e) = write_sync_rename {
            let _ = unlinkat(&self.dir, name.as_str(), AtFlags::empty());
            return Err(e);
        }
        #[cfg(test)]
        if TEST_FAIL_REPLACE_DIR_SYNC.with(|c| c.replace(false)) {
            return Err(AppendError::DurabilityPending(io::Error::other(
                "injected dir fsync EIO",
            )));
        }
        #[cfg(feature = "test-seams")]
        if target == LEDGER
            && std::env::var("AF_TEST_COMMAND_FAULT").ok().as_deref() == Some("after_rename")
        {
            return Err(AppendError::DurabilityPending(io::Error::other(
                "injected command directory sync failure",
            )));
        }
        if target == LEDGER
            && reservation_fault
            && crate::seams::verify_reservation_after_rename_fault()
        {
            return Err(AppendError::DurabilityPending(io::Error::other(
                "injected command directory sync failure",
            )));
        }
        if let Err(e) = fsync(&self.dir) {
            return Err(AppendError::DurabilityPending(e.into()));
        }
        Ok(())
    }

    /// Replace the run-dir file `target` with `bytes` under the run lock
    /// (staging + fsync + rename + dir fsync).
    fn replace_file(&self, lock: &RunLock, target: &str, bytes: &[u8]) -> io::Result<()> {
        self.replace_file_checked(lock, target, bytes, || Ok(()))
    }

    fn replace_file_checked(
        &self,
        lock: &RunLock,
        target: &str,
        bytes: &[u8],
        before_rename: impl FnOnce() -> io::Result<()>,
    ) -> io::Result<()> {
        self.replace_file_split(lock, target, bytes, |name| {
            before_rename().map_err(AppendError::Io)?;
            renameat(&self.dir, name, &self.dir, target)
                .map_err(|errno| AppendError::Io(errno.into()))
        })
        .map_err(|e| match e {
            AppendError::DurabilityPending(ioe) | AppendError::Io(ioe) => ioe,
            AppendError::Conflict | AppendError::AbortedIntent => {
                io::Error::other("unexpected replace error")
            }
        })
    }

    /// Every entry below `<subdir>/` for an export (§32.x `feat/1b-export`):
    /// sorted relative paths with what was found. Nothing is followed: each
    /// name is judged by `lstat` against its parent fd, a regular file is
    /// opened `O_NOFOLLOW` and checked again with `fstat`, a symlink's target
    /// is never read. Directories deeper than `max_depth` are not entered;
    /// a file larger than `max_bytes` is not read. A missing `<subdir>` is
    /// no entry.
    pub fn collect(
        &self,
        subdir: &str,
        max_depth: usize,
        max_bytes: u64,
    ) -> io::Result<Vec<(String, Found)>> {
        let mut out = Vec::new();
        match statat(&self.dir, subdir, AtFlags::SYMLINK_NOFOLLOW) {
            Err(rustix::io::Errno::NOENT) => return Ok(out),
            Err(errno) => return Err(errno.into()),
            Ok(st) => match rustix::fs::FileType::from_raw_mode(st.st_mode) {
                rustix::fs::FileType::Directory => {}
                rustix::fs::FileType::Symlink => {
                    out.push((subdir.to_owned(), Found::Symlink));
                    return Ok(out);
                }
                _ => {
                    out.push((subdir.to_owned(), Found::NotRegular));
                    return Ok(out);
                }
            },
        }
        let fd = openat(&self.dir, subdir, DIR_FLAGS, Mode::empty())?;
        walk(&fd, subdir, 1, max_depth, max_bytes, &mut out)?;
        af_core::sort::by(&mut out, &mut |a, b| a.0.as_bytes().cmp(b.0.as_bytes()));
        Ok(out)
    }

    /// Whether the run dir holds `name` (no symlink following).
    pub fn has(&self, name: &str) -> bool {
        statat(&self.dir, name, AtFlags::SYMLINK_NOFOLLOW).is_ok()
    }

    /// Checked existence test for `name` (no symlink following): returns `Ok(false)`
    /// ONLY on `ENOENT`; propagates `EACCES`/`EIO`/etc. (fail-closed).
    pub fn has_checked(&self, name: &str) -> io::Result<bool> {
        match statat(&self.dir, name, AtFlags::SYMLINK_NOFOLLOW) {
            Ok(_) => Ok(true),
            Err(rustix::io::Errno::NOENT) => Ok(false),
            Err(errno) => Err(errno.into()),
        }
    }

    pub fn read_abort_intent(&self) -> io::Result<Option<crate::scope::AbortIntent>> {
        crate::scope::read_abort_intent_in_dirfd(&self.dir, &self.run)
    }

    pub(crate) fn valid_aborted_marker(&self) -> io::Result<bool> {
        crate::scope::valid_aborted_marker_in_dirfd(&self.dir, self)
    }

    pub(crate) fn aborted_marker_for_recovery(&self) -> io::Result<crate::scope::AbortedMarker> {
        use crate::scope::AbortedMarker;

        match self.valid_aborted_marker() {
            Ok(true) => Ok(AbortedMarker::Valid),
            Ok(false) => Ok(AbortedMarker::Missing),
            Err(e) if e.kind() == io::ErrorKind::InvalidData => Ok(AbortedMarker::Invalid),
            Err(e) => Err(e),
        }
    }

    /// Write a sidecar next to the ledger (never the ledger itself: INV-6).
    pub fn write_sidecar(&self, lock: &RunLock, name: &str, bytes: &[u8]) -> io::Result<()> {
        assert!(name != LEDGER && name != LOCK && name != LOCK_ANCHOR && name != COMMIT_GATE);
        self.replace_file(lock, name, bytes)
    }

    pub(crate) fn mark_verify_cleanup(&self, _lock: &RunLock, deadline: Instant) -> io::Result<()> {
        check_cleanup_deadline(Some(deadline))?;
        match openat(
            &self.dir,
            "verify.cleanup.pending",
            OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC,
            Mode::from_raw_mode(0o600),
        ) {
            Ok(_) | Err(rustix::io::Errno::EXIST) => {}
            Err(e) => return Err(e.into()),
        }
        check_cleanup_deadline(Some(deadline))?;
        fsync(&self.dir)?;
        Ok(())
    }

    pub(crate) fn clear_verify_cleanup(
        &self,
        _lock: &RunLock,
        deadline: Instant,
    ) -> io::Result<()> {
        check_cleanup_deadline(Some(deadline))?;
        match unlinkat(&self.dir, "verify.cleanup.pending", AtFlags::empty()) {
            Ok(()) | Err(rustix::io::Errno::NOENT) => Ok(()),
            Err(e) => Err(e.into()),
        }
    }

    /// `append(record, expected_prev_hash)` for a caller that holds the run
    /// lock: seal `unsealed` as the next record if the tail hash is still
    /// `expected_prev_hash`. Returns the new record's `seq`.
    pub fn append_locked(
        &self,
        lock: &RunLock,
        unsealed: Map<String, Value>,
        expected_prev_hash: &str,
    ) -> Result<u64, AppendError> {
        self.append_locked_inner(lock, unsealed, expected_prev_hash, None, || Ok(|| Ok(())))
    }

    pub(crate) fn append_locked_checked<F: FnOnce() -> io::Result<()>>(
        &self,
        lock: &RunLock,
        unsealed: Map<String, Value>,
        expected_prev_hash: &str,
        before_gate: impl FnOnce() -> io::Result<F>,
    ) -> Result<u64, AppendError> {
        self.append_locked_inner(lock, unsealed, expected_prev_hash, None, before_gate)
    }

    /// Like [`append_locked`], for a caller that ALREADY holds `commit.gate`
    /// (e.g. `Effect::Done` serializing leader fast-forward with `run.done`).
    pub fn append_locked_with_gate(
        &self,
        lock: &RunLock,
        unsealed: Map<String, Value>,
        expected_prev_hash: &str,
        held_gate: Option<&CommitGateLock>,
    ) -> Result<u64, AppendError> {
        self.append_locked_inner(lock, unsealed, expected_prev_hash, held_gate, || {
            Ok(|| Ok(()))
        })
    }

    fn append_locked_inner<F: FnOnce() -> io::Result<()>>(
        &self,
        lock: &RunLock,
        unsealed: Map<String, Value>,
        expected_prev_hash: &str,
        held_gate: Option<&CommitGateLock>,
        before_gate: impl FnOnce() -> io::Result<F>,
    ) -> Result<u64, AppendError> {
        let current = self.read_ledger()?;
        let read = af_core::read(&current, &self.run);
        if read.error.is_some() || read.ledger.tail_hash() != expected_prev_hash {
            return Err(AppendError::Conflict);
        }
        let kind = unsealed
            .get("type")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned();
        let line = af_core::seal_next(&current, &self.run, unsealed)
            .map_err(|why| AppendError::Io(io::Error::other(why)))?;
        let mut next = current;
        next.extend_from_slice(&line);

        self.replace_file_split(lock, LEDGER, &next, |name| {
            let pre_rename = before_gate()?;
            // CONTRACTS.md §2.3 & M0 I10: abort.intent 확인부터 원장 rename까지 게이트를 잡는다.
            let commit_gate = if kind != "run.aborted" {
                let gate = if held_gate.is_some() {
                    None
                } else {
                    self.lock_commit_gate(COMMIT_GATE_TIMEOUT)?
                };
                if self.has_checked("abort.intent")? {
                    return Err(AppendError::AbortedIntent);
                }
                crate::seams::fault("append.checked")
                    .map_err(|(m, _)| AppendError::Io(io::Error::other(m)))?;
                gate
            } else {
                None
            };
            if let Some(g) = held_gate.or(commit_gate.as_ref()) {
                g.verify_inode()?;
            }
            kill_seam("AF_TEST_KILL_BEFORE", &kind);
            pre_rename()?;
            renameat(&self.dir, name, &self.dir, LEDGER)
                .map_err(|errno| AppendError::Io(errno.into()))
        })?;
        kill_seam("AF_TEST_KILL_AFTER", &kind);
        let seq = read.ledger.records.len() as u64 + 1;
        if kind != "run.aborted"
            && let Some(appends) = &self.reported_appends
        {
            appends.lock().expect("append report lock").push(seq);
        }
        Ok(seq)
    }

    /// A bounded internal action's effects and receipt share one commit point.
    /// No external process/filesystem effect may be placed in this batch.
    pub fn append_batch_locked(
        &self,
        lock: &RunLock,
        records: Vec<Map<String, Value>>,
        expected_prev_hash: &str,
    ) -> Result<(), AppendError> {
        self.append_batch_with_bound(lock, records, expected_prev_hash, None, false)
            .map(|_| ())
    }

    pub fn append_verify_reservation_locked(
        &self,
        lock: &RunLock,
        records: Vec<Map<String, Value>>,
        expected_prev_hash: &str,
        pin_stacks: usize,
    ) -> Result<Vec<u64>, AppendError> {
        self.append_batch_with_bound(
            lock,
            records,
            expected_prev_hash,
            Some(1usize.saturating_add(pin_stacks)),
            true,
        )
    }

    fn append_batch_with_bound(
        &self,
        lock: &RunLock,
        records: Vec<Map<String, Value>>,
        expected_prev_hash: &str,
        max_len: Option<usize>,
        reservation_fault: bool,
    ) -> Result<Vec<u64>, AppendError> {
        if records.is_empty() || max_len.is_some_and(|max| records.len() > max) {
            return Err(io::Error::other("invalid action batch size").into());
        }
        let mut bytes = self.read_ledger()?;
        let read = af_core::read(&bytes, &self.run);
        if read.error.is_some() || read.ledger.tail_hash() != expected_prev_hash {
            return Err(AppendError::Conflict);
        }
        let base_seq = read.ledger.records.len() as u64;
        let count = records.len() as u64;
        let kinds: Vec<String> = records
            .iter()
            .map(|r| {
                r.get("type")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_owned()
            })
            .collect();
        for record in records {
            let line = af_core::seal_next(&bytes, &self.run, record).map_err(io::Error::other)?;
            bytes.extend_from_slice(&line);
        }
        self.replace_ledger_with_fault(lock, &bytes, reservation_fault, || {
            let gate = if kinds.iter().any(|k| k != "run.aborted") {
                let gate = self.lock_commit_gate(COMMIT_GATE_TIMEOUT)?;
                if self.has_checked("abort.intent")? {
                    return Err(AppendError::AbortedIntent);
                }
                crate::seams::fault("append.checked")
                    .map_err(|(m, _)| AppendError::Io(io::Error::other(m)))?;
                gate
            } else {
                None
            };
            if let Some(g) = gate.as_ref() {
                g.verify_inode()?;
            }
            for kind in &kinds {
                kill_seam("AF_TEST_KILL_BEFORE", kind);
            }
            Ok(gate)
        })?;
        for kind in &kinds {
            kill_seam("AF_TEST_KILL_AFTER", kind);
        }
        Ok(((base_seq + 1)..=(base_seq + count)).collect())
    }

    /// Fsync the run directory fd (without taking a new run lock).
    pub fn fsync_dir(&self) -> io::Result<()> {
        fsync(&self.dir).map_err(Into::into)
    }

    /// A fresh resolver confirms the visible ledger's durability under lock.
    pub fn confirm_durable(&self, _lock: &RunLock) -> io::Result<()> {
        #[cfg(feature = "test-seams")]
        if std::env::var("AF_TEST_COMMAND_FAULT").ok().as_deref() == Some("after_rename") {
            return Err(io::Error::other("command durability remains unknown"));
        }
        let fd = openat(
            &self.dir,
            LEDGER,
            OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
            Mode::empty(),
        )?;
        fsync(&fd)?;
        fsync(&self.dir)?;
        Ok(())
    }
}

/// What [`RunDir::collect`] found at one path.
pub enum Found {
    File(Vec<u8>),
    Symlink,
    NotRegular,
    TooDeep,
    TooLarge(u64),
    /// A name that is not valid UTF-8.
    BadName,
}

fn walk(
    dir: &OwnedFd,
    at: &str,
    depth: usize,
    max_depth: usize,
    max_bytes: u64,
    out: &mut Vec<(String, Found)>,
) -> io::Result<()> {
    let mut names = Vec::new();
    for entry in rustix::fs::Dir::read_from(dir)? {
        let entry = entry?;
        let name = entry.file_name().to_bytes();
        if name == b"." || name == b".." {
            continue;
        }
        names.push(name.to_vec());
    }
    for raw in names {
        let Ok(name) = String::from_utf8(raw) else {
            out.push((format!("{at}/"), Found::BadName));
            continue;
        };
        let path = format!("{at}/{name}");
        let st = match statat(dir, name.as_str(), AtFlags::SYMLINK_NOFOLLOW) {
            Ok(st) => st,
            Err(rustix::io::Errno::NOENT) => continue,
            Err(errno) => return Err(errno.into()),
        };
        match rustix::fs::FileType::from_raw_mode(st.st_mode) {
            rustix::fs::FileType::Symlink => out.push((path, Found::Symlink)),
            rustix::fs::FileType::Directory if depth >= max_depth => {
                out.push((path, Found::TooDeep))
            }
            rustix::fs::FileType::Directory => {
                let sub = openat(dir, name.as_str(), DIR_FLAGS, Mode::empty())?;
                walk(&sub, &path, depth + 1, max_depth, max_bytes, out)?;
            }
            rustix::fs::FileType::RegularFile => {
                let fd = match openat(
                    dir,
                    name.as_str(),
                    OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
                    Mode::empty(),
                ) {
                    Ok(fd) => fd,
                    Err(rustix::io::Errno::NOENT) => continue,
                    Err(rustix::io::Errno::LOOP) => {
                        out.push((path, Found::Symlink));
                        continue;
                    }
                    Err(errno) => return Err(errno.into()),
                };
                let held = fstat(&fd)?;
                if !rustix::fs::FileType::from_raw_mode(held.st_mode).is_file() {
                    out.push((path, Found::NotRegular));
                    continue;
                }
                let size = u64::try_from(held.st_size).unwrap_or(u64::MAX);
                if size > max_bytes {
                    out.push((path, Found::TooLarge(size)));
                    continue;
                }
                let mut bytes = Vec::new();
                File::from(fd).take(max_bytes + 1).read_to_end(&mut bytes)?;
                if bytes.len() as u64 > max_bytes {
                    out.push((path, Found::TooLarge(bytes.len() as u64)));
                    continue;
                }
                out.push((path, Found::File(bytes)));
            }
            _ => out.push((path, Found::NotRegular)),
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn append_report_excludes_another_handle_and_failed_writes() {
        let root = std::env::temp_dir().join(crate::start::nonce().unwrap());
        let run = "0192f3a4-5b6c-7000-8000-000000000004";
        std::fs::create_dir_all(root.join("agent-flow")).unwrap();
        let mut dir = RunDir::create(&root, run).unwrap();
        let other = RunDir::open(&root, run).unwrap();
        let genesis = serde_json::json!({
            "schema": 1, "run": run, "ts": "2026-01-01T00:00:00Z",
            "actor": {"kind": "human"}, "type": "run.created",
            "payload": {
                "kit_version": "2.0.0-alpha.0", "render_format": "1",
                "pricing_digest": "0".repeat(64), "prompt_protocol_digest": "0".repeat(64),
                "providers": [], "host_compat": {"host": "claude", "registered": false, "roles": []},
                "enforcement": "none", "integration_base_oid": "0".repeat(40),
                "cost": {"coverage": "controller_spawned_only"}
            }
        });
        let genesis =
            af_core::ledger::seal_genesis(run, genesis.as_object().unwrap().clone()).unwrap();
        dir.write_genesis(&dir.lock().unwrap(), &genesis, || Ok(()))
            .unwrap();
        let report = Arc::new(Mutex::new(Vec::new()));
        dir.report_appends(report.clone());
        let record = serde_json::json!({
            "schema": 1, "run": run, "ts": "2026-01-01T00:00:00Z",
            "actor": {"kind": "controller"}, "type": "run.blocked",
            "payload": {"reason": "gate_unavailable"}
        });
        let record = record.as_object().unwrap();
        for (handle, expected) in [(&dir, 2), (&other, 3), (&dir, 4)] {
            let lock = handle.lock().unwrap();
            let current = af_core::read(&handle.read_ledger().unwrap(), run);
            assert!(matches!(
                handle.append_locked(&lock, record.clone(), current.ledger.tail_hash()),
                Ok(seq) if seq == expected
            ));
        }
        let lock = dir.lock().unwrap();
        assert!(matches!(
            dir.append_locked(&lock, record.clone(), af_core::GENESIS),
            Err(AppendError::Conflict)
        ));
        assert_eq!(*report.lock().unwrap(), [2, 4]);
        drop(lock);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn prepared_unlink_cut_leaves_sync_for_the_next_pass() {
        let root = std::env::temp_dir().join(format!("af-prepared-cut-{}", std::process::id()));
        std::fs::create_dir_all(root.join("agent-flow")).unwrap();
        let dir = RunDir::create(&root, "0192f3a4-5b6c-7001-8000-000000000001").unwrap();
        let (name, file) = dir.exclusive_temp(LEDGER).unwrap();
        drop(file);
        let present = || dir.has_checked(&name).unwrap();
        assert!(present());

        let result = dir.cleanup_prepared_ledgers_checked(
            || {
                if present() {
                    Ok(())
                } else {
                    Err(io::ErrorKind::TimedOut.into())
                }
            },
            || panic!("fsync must not start after the unlink reaches the deadline"),
        );
        assert_eq!(result.unwrap_err().kind(), io::ErrorKind::TimedOut);
        assert!(!present());
        assert!(cleanup_sync_pending(&dir.dir, PREPARED_LEDGER_SYNC).unwrap());

        let synced = std::cell::Cell::new(false);
        let removed = dir
            .cleanup_prepared_ledgers_checked(
                || Ok(()),
                || {
                    synced.set(true);
                    fsync(&dir.dir).map_err(Into::into)
                },
            )
            .unwrap();
        assert!(synced.get());
        assert!(!removed);
        assert!(!cleanup_sync_pending(&dir.dir, PREPARED_LEDGER_SYNC).unwrap());
        assert!(!dir.has(LEDGER));
        std::fs::remove_dir_all(root).unwrap();
    }

    /// §14.1: the ledger name's kind, from one no-follow `fstatat` — a regular
    /// file (even an unreadable one) and an absent name are not "not regular".
    #[test]
    fn the_ledger_name_kind_is_read_without_following_or_opening_it() {
        use std::os::unix::fs::{PermissionsExt, symlink};
        let base_tmp = if cfg!(target_os = "macos") {
            PathBuf::from("/tmp")
        } else {
            std::env::temp_dir()
        };
        let root = base_tmp.join(format!("af-store-kind-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let run = "0192f3a4-5b6c-7000-8000-000000000004";
        let run_path = root.join("agent-flow/runs").join(run);
        std::fs::create_dir_all(&run_path).unwrap();
        let dir = RunDir::open(&root, run).unwrap();
        let ledger = run_path.join(LEDGER);
        assert_eq!(dir.ledger_not_regular().unwrap(), None, "absent");
        std::fs::write(&ledger, b"{}\n").unwrap();
        assert_eq!(dir.ledger_not_regular().unwrap(), None, "regular");
        std::fs::set_permissions(&ledger, std::fs::Permissions::from_mode(0o000)).unwrap();
        assert_eq!(
            dir.ledger_not_regular().unwrap(),
            None,
            "unreadable regular"
        );
        std::fs::remove_file(&ledger).unwrap();
        std::fs::create_dir(&ledger).unwrap();
        assert_eq!(dir.ledger_not_regular().unwrap(), Some("directory"));
        std::fs::remove_dir(&ledger).unwrap();
        symlink(root.join("missing"), &ledger).unwrap();
        assert_eq!(
            dir.ledger_not_regular().unwrap(),
            Some("symlink"),
            "dangling"
        );
        std::fs::remove_file(&ledger).unwrap();
        std::fs::write(root.join("target"), b"{}\n").unwrap();
        symlink(root.join("target"), &ledger).unwrap();
        assert_eq!(
            dir.ledger_not_regular().unwrap(),
            Some("symlink"),
            "to a file"
        );
        std::fs::remove_file(&ledger).unwrap();
        #[cfg(target_os = "linux")]
        {
            rustix::fs::mknodat(
                rustix::fs::CWD,
                &ledger,
                rustix::fs::FileType::Fifo,
                Mode::from_raw_mode(0o600),
                0,
            )
            .unwrap();
            assert_eq!(dir.ledger_not_regular().unwrap(), Some("fifo"));
            std::fs::remove_file(&ledger).unwrap();
        }
        let _socket = std::os::unix::net::UnixListener::bind(&ledger).unwrap();
        assert_eq!(dir.ledger_not_regular().unwrap(), Some("socket"));
        drop(_socket);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn nested_sidecars_never_walk_an_intermediate_symlink() {
        let root = std::env::temp_dir().join(format!("af-store-nested-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let run = "0192f3a4-5b6c-7000-8000-000000000003";
        let run_path = root.join("agent-flow/runs").join(run);
        let outside = root.join("outside");
        std::fs::create_dir_all(run_path.join("bundle")).unwrap();
        std::fs::create_dir_all(outside.join("big")).unwrap();
        std::fs::write(outside.join("big/SKILL.md"), b"pinned bytes\n").unwrap();
        std::os::unix::fs::symlink(&outside, run_path.join("bundle/skills")).unwrap();
        let dir = RunDir::open(&root, run).unwrap();
        let lock = dir.lock().unwrap();
        assert!(dir.read_in("bundle/skills/big", "SKILL.md").is_err());
        assert!(dir.ensure_dir(&lock, "bundle/skills/newdir").is_err());
        assert!(!outside.join("newdir").exists());
        assert!(
            dir.write_in(&lock, "bundle/skills/big", "new", b"bad")
                .is_err()
        );
        assert!(!outside.join("big/new").exists());
        assert_eq!(
            std::fs::read(outside.join("big/SKILL.md")).unwrap(),
            b"pinned bytes\n"
        );
        dir.ensure_dir(&lock, "bundle/real/deep").unwrap();
        dir.write_in(&lock, "bundle/real/deep", "good", b"ok")
            .unwrap();
        assert_eq!(
            dir.read_in("bundle/real/deep", "good").unwrap(),
            Some(b"ok".to_vec())
        );
        assert!(dir.ensure_dir(&lock, "bundle/new/../escape").is_err());
        assert!(!run_path.join("bundle/new").exists());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_lock_initialisation_interrupted_after_the_first_link_resumes() {
        let root = std::env::temp_dir().join(format!("af-store-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let run = "0192f3a4-5b6c-7000-8000-000000000001";
        let dir_path = root.join("agent-flow/runs").join(run);
        std::fs::create_dir_all(&dir_path).unwrap();
        let dir = RunDir::open(&root, run).unwrap();

        dir.ensure_lock_names(true).unwrap();
        assert!(dir_path.join(LOCK_ANCHOR).is_file());
        assert!(!dir_path.join(LOCK).exists());

        drop(dir.lock().unwrap());
        let anchor = std::fs::metadata(dir_path.join(LOCK_ANCHOR)).unwrap();
        let lock = std::fs::metadata(dir_path.join(LOCK)).unwrap();
        use std::os::unix::fs::MetadataExt;
        assert_eq!(anchor.ino(), lock.ino());
        assert_eq!(lock.nlink(), 2);
        let names: Vec<_> = std::fs::read_dir(&dir_path)
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(names.len(), 2, "{names:?}");
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_creator_that_loses_the_anchor_race_does_not_pin_a_second_inode() {
        use std::os::unix::fs::MetadataExt;
        let root = std::env::temp_dir().join(format!("af-store-race-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let run = "0192f3a4-5b6c-7000-8000-000000000002";
        let dir_path = root.join("agent-flow/runs").join(run);
        std::fs::create_dir_all(&dir_path).unwrap();
        let dir = RunDir::open(&root, run).unwrap();

        // The winner linked only the anchor so far; the loser saw no names
        // and runs its own creation.
        dir.create_lock_names(true).unwrap();
        dir.create_lock_names(false).unwrap();
        drop(dir.lock().unwrap());
        let anchor = std::fs::metadata(dir_path.join(LOCK_ANCHOR)).unwrap();
        let lock = std::fs::metadata(dir_path.join(LOCK)).unwrap();
        assert_eq!(anchor.ino(), lock.ino());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn commit_gate_owner_sidecar_is_removed_on_drop() {
        let root = std::env::temp_dir().join(format!("af-store-gate-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let run = "0192f3a4-5b6c-7000-8000-000000000004";
        let dir_path = root.join("agent-flow/runs").join(run);
        std::fs::create_dir_all(&dir_path).unwrap();
        let dir_fd = std::os::fd::OwnedFd::from(std::fs::File::open(&dir_path).unwrap());
        let gate = lock_commit_gate_in(&dir_fd, Duration::from_secs(1))
            .unwrap()
            .expect("commit gate should be acquired");
        let owner_path = dir_path.join(COMMIT_GATE_OWNER);
        let raw = std::fs::read_to_string(&owner_path).expect("commit.gate.owner written");
        let val: serde_json::Value = serde_json::from_str(&raw).unwrap();
        assert_eq!(val["pid"].as_u64(), Some(u64::from(std::process::id())));
        gate.verify_inode().unwrap();
        drop(gate);
        assert!(
            !owner_path.exists(),
            "commit.gate.owner must be removed when CommitGateLock drops"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn run_lock_rechecks_eligibility_after_wait_and_before_eviction() {
        let root = std::env::temp_dir().join(format!("af-store-stale-{}", std::process::id()));
        let run = "0192f3a4-5b6c-7000-8000-000000000006";
        std::fs::create_dir_all(root.join("agent-flow/runs").join(run)).unwrap();
        let dir = RunDir::open(&root, run).unwrap();
        let held = dir.lock().unwrap();
        let mut checks = 0;
        let result = dir.lock_timeout_while(
            Duration::from_millis(25),
            Instant::now() + Duration::from_secs(2),
            RunLockEviction::AfterWait,
            || {
                checks += 1;
                Ok(checks < 3)
            },
        );
        assert!(matches!(result, Ok(None)));
        assert_eq!(checks, 3);
        assert!(
            matches!(dir.lock_timeout(Duration::ZERO), Err(e) if e.kind() == io::ErrorKind::TimedOut)
        );
        drop(held);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn append_error_distinguishes_durability_pending_and_commit_gate_caps_within_budget() {
        let root = std::env::temp_dir().join(format!("af-store-r3-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let run = "0192f3a4-5b6c-7000-8000-000000000005";
        let dir_path = root.join("agent-flow/runs").join(run);
        std::fs::create_dir_all(&dir_path).unwrap();
        let dir_fd = std::os::fd::OwnedFd::from(std::fs::File::open(&dir_path).unwrap());

        // Per-lock step cap must abort at `wait` (80ms) even when `budget_deadline` is 20s!
        let _holder = lock_commit_gate_in_with_budget(
            &dir_fd,
            Duration::from_secs(1),
            Some(Instant::now() + Duration::from_secs(20)),
            false,
        )
        .unwrap();
        let t0 = Instant::now();
        let busy = lock_commit_gate_in_with_budget(
            &dir_fd,
            Duration::from_millis(80),
            Some(Instant::now() + Duration::from_secs(20)),
            true,
        );
        let el = t0.elapsed();
        assert!(matches!(busy, Err(ref e) if e.kind() == io::ErrorKind::TimedOut));
        assert!(
            el < Duration::from_secs(2),
            "wait must honor per-lock cap (elapsed {el:?})"
        );

        // Fault-injected `replace_file_split` directory fsync failure (`#85` M2):
        // `renameat` MUST already have landed the updated ledger on disk and returned `DurabilityPending`,
        // then `confirm_durable` fsyncs the directory cleanly.
        drop(_holder);
        let dir = RunDir::open(&root, run).unwrap();
        let lock = dir.lock().unwrap();
        RunDir::inject_next_replace_dir_sync_failure();
        let res = dir.replace_file_split(&lock, LEDGER, b"line-1\n", |name| {
            renameat(&dir.dir, name, &dir.dir, LEDGER)
                .map_err(|errno| AppendError::Io(errno.into()))
        });
        assert!(
            matches!(res, Err(AppendError::DurabilityPending(_))),
            "expected DurabilityPending after injected dir fsync failure"
        );
        assert_eq!(
            std::fs::read(dir_path.join(LEDGER)).unwrap(),
            b"line-1\n",
            "renameat must already have published new ledger before dir fsync failed"
        );
        dir.confirm_durable(&lock).unwrap();
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn append_batch_locked_accepts_arbitrary_fanout_batch_size() {
        let root = std::env::temp_dir().join(format!("af-store-batch-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let run = "0192f3a4-5b6c-7000-8000-000000000006";
        let run_path = root.join("agent-flow/runs").join(run);
        std::fs::create_dir_all(&run_path).unwrap();
        let mut created = crate::start::record(
            "run.created",
            serde_json::json!({
                "kit_version": "x",
                "render_format": "r",
                "pricing_digest": "d",
                "prompt_protocol_digest": "d",
                "providers": [],
                "host_compat": {"host": "claude", "registered": true, "roles": []},
                "enforcement": "none",
                "integration_base_oid": "b0",
                "cost": {"coverage": "c"},
            }),
            crate::start::controller_actor(),
            None,
            None,
        );
        created.insert("run".into(), serde_json::json!(run));
        let line = af_core::ledger::seal_genesis(run, created).unwrap();
        std::fs::write(run_path.join(LEDGER), line).unwrap();
        let dir = RunDir::open(&root, run).unwrap();
        let lock = dir.lock().unwrap();
        let read = af_core::read(&dir.read_ledger_quiet().unwrap(), run);
        assert_eq!(read.error, None);
        let tail = read.ledger.tail_hash().to_owned();
        let batch: Vec<_> = (1..=5)
            .map(|i| {
                let mut rec = crate::start::record(
                    "attempt.reserved",
                    serde_json::json!({
                        "task": format!("t{i}"),
                        "attempt": 1,
                        "nonce": format!("n{i}"),
                        "cause": "resume",
                    }),
                    crate::start::controller_actor(),
                    Some(&format!("t{i}")),
                    Some(1),
                );
                rec.insert("run".into(), serde_json::json!(run));
                rec
            })
            .collect();
        assert!(dir.append_batch_locked(&lock, batch, &tail).is_ok());
        let after = af_core::read(&dir.read_ledger_quiet().unwrap(), run);
        assert_eq!(after.error, None);
        assert_eq!(after.ledger.records.len(), 6);
        drop(lock);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn try_lock_until_never_attempts_past_deadline() {
        let root = std::env::temp_dir().join(format!("af-store-late-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let run = "0192f3a4-5b6c-7000-8000-000000000005";
        std::fs::create_dir_all(root.join("agent-flow/runs").join(run)).unwrap();
        let dir = RunDir::open(&root, run).unwrap();
        let past = std::time::Instant::now() - std::time::Duration::from_secs(1);
        let late = dir.try_lock_until(past);
        assert_eq!(late.err().map(|e| e.kind()), Some(io::ErrorKind::TimedOut));
        let soon = std::time::Instant::now() + std::time::Duration::from_secs(5);
        assert!(dir.try_lock_until(soon).is_ok());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn try_lock_until_never_acquires_after_last_sleep() {
        let root = std::env::temp_dir().join(format!("af-store-lastsleep-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let run = "0192f3a4-5b6c-7000-8000-000000000006";
        std::fs::create_dir_all(root.join("agent-flow/runs").join(run)).unwrap();
        let dir = RunDir::open(&root, run).unwrap();
        let mut late = 0usize;
        for _ in 0..10 {
            let held = dir.lock().unwrap();
            let deadline = std::time::Instant::now() + std::time::Duration::from_millis(50);
            let releaser = std::thread::spawn(move || {
                std::thread::sleep(std::time::Duration::from_millis(45));
                drop(held);
            });
            let result = dir.try_lock_until(deadline);
            let returned_at = std::time::Instant::now();
            releaser.join().unwrap();
            if result.is_ok() && returned_at >= deadline {
                late += 1;
            }
        }
        assert_eq!(late, 0);
        let _ = std::fs::remove_dir_all(&root);
    }
}
