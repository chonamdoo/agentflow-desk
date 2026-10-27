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
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};

use rustix::fs::{AtFlags, Mode, OFlags, fstat, fsync, linkat, openat, renameat, statat, unlinkat};
use serde_json::{Map, Value};

pub const LEDGER: &str = "ledger.jsonl";
pub const LOCK: &str = "ledger.lock";
/// A hard link to the lock file made when the lock is created: it pins the
/// lock inode so a replaced lock file is detected (#140).
pub const LOCK_ANCHOR: &str = "ledger.lock.anchor";

fn replaced(what: &str) -> io::Error {
    io::Error::other(format!(
        "run lock {what}; refusing to write (lock replaced?)"
    ))
}

const DIR_FLAGS: OFlags = OFlags::RDONLY
    .union(OFlags::DIRECTORY)
    .union(OFlags::NOFOLLOW)
    .union(OFlags::CLOEXEC);

/// An open run directory.
pub struct RunDir {
    dir: OwnedFd,
    run: String,
}

/// The held run lock. Dropping it releases the lock.
pub struct RunLock {
    _file: File,
}

pub enum AppendError {
    /// The tail moved since the caller read it (or no longer reads as a
    /// valid ledger): recompute the Decision.
    Conflict,
    Io(io::Error),
}

impl From<io::Error> for AppendError {
    fn from(error: io::Error) -> Self {
        AppendError::Io(error)
    }
}

impl RunDir {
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
            run: run.to_owned(),
        })
    }

    /// The ledger bytes; a missing ledger file reads as no bytes (which
    /// `af-core` reports as corruption, never as an empty run).
    pub fn read_ledger(&self) -> io::Result<Vec<u8>> {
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

    /// Take the run lock (blocking).
    ///
    /// The lock file's inode is pinned by its hard-link anchor
    /// (`ledger.lock.anchor`), created together with it on first use. After
    /// `flock`, the held fd, `ledger.lock` and the anchor must name one inode;
    /// a lock that was deleted, recreated, renamed over, symlinked or whose
    /// anchor was swapped is never trusted (#140: fail-closed, no write).
    pub fn lock(&self) -> io::Result<RunLock> {
        self.create_lock_once()?;
        let mut attempts = 0;
        let fd = loop {
            match openat(
                &self.dir,
                LOCK,
                OFlags::RDWR | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
                Mode::empty(),
            ) {
                Ok(fd) => break fd,
                // Another creator links the anchor first and the lock name
                // right after; anything longer is a deleted lock.
                Err(rustix::io::Errno::NOENT) if attempts < 200 => {
                    attempts += 1;
                    std::thread::sleep(std::time::Duration::from_millis(5));
                }
                Err(rustix::io::Errno::NOENT) => return Err(replaced("is missing")),
                Err(rustix::io::Errno::LOOP) => return Err(replaced("is a symlink")),
                Err(errno) => return Err(errno.into()),
            }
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
        if !(same(LOCK) && same(LOCK_ANCHOR)) {
            return Err(replaced("was replaced while waiting for it"));
        }
        Ok(RunLock { _file: file })
    }

    /// Create `ledger.lock` and its anchor on the run's first lock. A lock
    /// name without an anchor is refused; an existing anchor is judged after
    /// `flock` in [`RunDir::lock`].
    fn create_lock_once(&self) -> io::Result<()> {
        match statat(&self.dir, LOCK_ANCHOR, AtFlags::SYMLINK_NOFOLLOW) {
            Ok(_) => return Ok(()),
            Err(rustix::io::Errno::NOENT) => {}
            Err(errno) => return Err(errno.into()),
        }
        match statat(&self.dir, LOCK, AtFlags::SYMLINK_NOFOLLOW) {
            Ok(_) => return Err(replaced("exists without its anchor")),
            Err(rustix::io::Errno::NOENT) => {}
            Err(errno) => return Err(errno.into()),
        }
        let (name, fd) = self.exclusive_temp(LOCK)?;
        let result = (|| -> io::Result<()> {
            File::from(fd).sync_all()?;
            match linkat(
                &self.dir,
                name.as_str(),
                &self.dir,
                LOCK_ANCHOR,
                AtFlags::empty(),
            ) {
                Ok(()) => {}
                // Another process created the lock first.
                Err(rustix::io::Errno::EXIST) => return Ok(()),
                Err(errno) => return Err(errno.into()),
            }
            linkat(&self.dir, name.as_str(), &self.dir, LOCK, AtFlags::empty())
                .map_err(|_| replaced("appeared while its anchor was created"))?;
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

    fn replace_ledger(&self, lock: &RunLock, bytes: &[u8]) -> io::Result<()> {
        self.replace_file(lock, LEDGER, bytes)
    }

    /// Replace the run-dir file `target` with `bytes` under the run lock
    /// (staging + fsync + rename + dir fsync).
    fn replace_file(&self, _lock: &RunLock, target: &str, bytes: &[u8]) -> io::Result<()> {
        let (name, fd) = self.exclusive_temp(target)?;
        let result = (|| -> io::Result<()> {
            let mut file = File::from(fd);
            file.write_all(bytes)?;
            file.sync_all()?;
            renameat(&self.dir, name.as_str(), &self.dir, target)?;
            fsync(&self.dir)?;
            Ok(())
        })();
        if result.is_err() {
            let _ = unlinkat(&self.dir, name.as_str(), AtFlags::empty());
        }
        result
    }

    /// Whether the run dir holds `name` (no symlink following).
    pub fn has(&self, name: &str) -> bool {
        statat(&self.dir, name, AtFlags::SYMLINK_NOFOLLOW).is_ok()
    }

    /// Write a sidecar next to the ledger (never the ledger itself: INV-6).
    pub fn write_sidecar(&self, lock: &RunLock, name: &str, bytes: &[u8]) -> io::Result<()> {
        assert!(name != LEDGER && name != LOCK && name != LOCK_ANCHOR);
        self.replace_file(lock, name, bytes)
    }

    /// `append(record, expected_prev_hash)`: seal `unsealed` as the next
    /// record if the tail hash is still `expected_prev_hash`, under the run
    /// lock. Returns the new record's `seq`.
    pub fn append(
        &self,
        unsealed: Map<String, Value>,
        expected_prev_hash: &str,
    ) -> Result<u64, AppendError> {
        let lock = self.lock()?;
        self.append_locked(&lock, unsealed, expected_prev_hash)
    }

    /// [`RunDir::append`] for a caller that already holds the run lock.
    pub fn append_locked(
        &self,
        lock: &RunLock,
        unsealed: Map<String, Value>,
        expected_prev_hash: &str,
    ) -> Result<u64, AppendError> {
        let current = self.read_ledger()?;
        let read = af_core::read(&current, &self.run);
        if read.error.is_some() || read.ledger.tail_hash() != expected_prev_hash {
            return Err(AppendError::Conflict);
        }
        let line = af_core::seal_next(&current, &self.run, unsealed)
            .map_err(|why| AppendError::Io(io::Error::other(why)))?;
        let mut next = current;
        next.extend_from_slice(&line);
        self.replace_ledger(lock, &next)?;
        Ok(read.ledger.records.len() as u64 + 1)
    }
}
