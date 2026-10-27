//! Run ledger storage (design §5 "쓰기"): the IO half of the ledger, outside
//! the pure `af-core`.
//!
//! Layout: `<common>/agent-flow/runs/<run>/ledger.jsonl` and the run lock
//! `ledger.lock` next to it. Every path component below the common dir is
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

use rustix::fs::{AtFlags, Mode, OFlags, fstat, fsync, openat, renameat, statat, unlinkat};
use serde_json::{Map, Value};

pub const LEDGER: &str = "ledger.jsonl";
pub const LOCK: &str = "ledger.lock";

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
    pub fn lock(&self) -> io::Result<RunLock> {
        for _ in 0..16 {
            let fd = openat(
                &self.dir,
                LOCK,
                OFlags::RDWR
                    | OFlags::CREATE
                    | OFlags::NOFOLLOW
                    | OFlags::NONBLOCK
                    | OFlags::CLOEXEC,
                Mode::from_raw_mode(0o600),
            )?;
            let held = fstat(&fd)?;
            if !rustix::fs::FileType::from_raw_mode(held.st_mode).is_file() {
                return Err(io::Error::other("run lock is not a regular file"));
            }
            let file = File::from(fd);
            file.lock()?;
            // The lock binds to the inode the path names now; a replaced
            // lock file means another holder may be on the new inode.
            match statat(&self.dir, LOCK, AtFlags::SYMLINK_NOFOLLOW) {
                Ok(now) if now.st_dev == held.st_dev && now.st_ino == held.st_ino => {
                    return Ok(RunLock { _file: file });
                }
                Ok(_) | Err(rustix::io::Errno::NOENT) => continue,
                Err(errno) => return Err(errno.into()),
            }
        }
        Err(io::Error::other("run lock file keeps being replaced"))
    }

    fn replace_ledger(&self, _lock: &RunLock, bytes: &[u8]) -> io::Result<()> {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let (name, fd) = loop {
            let name = format!(
                ".{LEDGER}.tmp-{}-{}",
                std::process::id(),
                COUNTER.fetch_add(1, Ordering::Relaxed)
            );
            match openat(
                &self.dir,
                name.as_str(),
                OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC,
                Mode::from_raw_mode(0o600),
            ) {
                Ok(fd) => break (name, fd),
                Err(rustix::io::Errno::EXIST) => continue,
                Err(errno) => return Err(errno.into()),
            }
        };
        let result = (|| -> io::Result<()> {
            let mut file = File::from(fd);
            file.write_all(bytes)?;
            file.sync_all()?;
            renameat(&self.dir, name.as_str(), &self.dir, LEDGER)?;
            fsync(&self.dir)?;
            Ok(())
        })();
        if result.is_err() {
            let _ = unlinkat(&self.dir, name.as_str(), AtFlags::empty());
        }
        result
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
        let current = self.read_ledger()?;
        let read = af_core::read(&current, &self.run);
        if read.error.is_some() || read.ledger.tail_hash() != expected_prev_hash {
            return Err(AppendError::Conflict);
        }
        let line = af_core::seal_next(&current, &self.run, unsealed)
            .map_err(|why| AppendError::Io(io::Error::other(why)))?;
        let mut next = current;
        next.extend_from_slice(&line);
        self.replace_ledger(&lock, &next)?;
        Ok(read.ledger.records.len() as u64 + 1)
    }
}
