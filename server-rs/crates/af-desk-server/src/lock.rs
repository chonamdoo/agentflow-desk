use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};

use thiserror::Error;

const DESK_SERVER_LOCK_FILENAME: &str = "desk.server.lock";
const DESK_SERVER_MUTEX_FILENAME: &str = "desk.server.lock.mutex";
static LOCK_TMP_SEQ: AtomicU64 = AtomicU64::new(1);

#[derive(Debug, Error)]
pub enum LockError {
    #[error("failed to acquire exclusive server lock (symlink rejected): {0}")]
    SymlinkRejected(PathBuf),
    #[error("failed to acquire exclusive server lock (already held by pid {pid}): {path}")]
    AlreadyHeldByPid { pid: u32, path: PathBuf },
    #[error("failed to acquire exclusive server lock (already held): {0}")]
    AlreadyHeld(PathBuf),
    #[error("exclusive server lock I/O error at {path}: {source}")]
    Io {
        path: PathBuf,
        source: std::io::Error,
    },
}

pub struct DeskServerLock {
    home_dir: PathBuf,
    lock_path: PathBuf,
    #[cfg(unix)]
    dev: u64,
    #[cfg(unix)]
    ino: u64,
    released: bool,
}

impl DeskServerLock {
    pub fn acquire(home_dir: &Path) -> Result<Self, LockError> {
        fs::create_dir_all(home_dir).map_err(|source| LockError::Io {
            path: home_dir.to_path_buf(),
            source,
        })?;
        let _mutex_guard = acquire_home_mutex(home_dir)?;
        let lock_path = home_dir.join(DESK_SERVER_LOCK_FILENAME);

        for attempt in 0..2 {
            match create_pid_lock_via_link(&lock_path) {
                Ok((dev, ino)) => {
                    let _ = (dev, ino);
                    return Ok(Self {
                        home_dir: home_dir.to_path_buf(),
                        lock_path,
                        #[cfg(unix)]
                        dev,
                        #[cfg(unix)]
                        ino,
                        released: false,
                    });
                }
                Err(LockError::AlreadyHeld(_)) if attempt == 0 => {
                    reclaim_stale_lock(&lock_path)?;
                }
                Err(err) => return Err(err),
            }
        }
        Err(LockError::AlreadyHeld(lock_path))
    }

    pub fn lock_path(&self) -> &Path {
        &self.lock_path
    }

    pub fn release(&mut self) {
        if self.released {
            return;
        }
        self.released = true;
        let Ok(_mutex_guard) = acquire_home_mutex(&self.home_dir) else {
            return;
        };
        let Ok(meta) = fs::symlink_metadata(&self.lock_path) else {
            return;
        };
        if meta.file_type().is_symlink() || !meta.is_file() {
            return;
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            if meta.dev() != self.dev || meta.ino() != self.ino {
                return;
            }
        }
        let _ = fs::remove_file(&self.lock_path);
    }
}

impl Drop for DeskServerLock {
    fn drop(&mut self) {
        self.release();
    }
}

struct HomeMutexGuard {
    file: File,
}

impl Drop for HomeMutexGuard {
    fn drop(&mut self) {
        let _ = self.file.unlock();
    }
}

fn acquire_home_mutex(home_dir: &Path) -> Result<HomeMutexGuard, LockError> {
    let mutex_path = home_dir.join(DESK_SERVER_MUTEX_FILENAME);
    let mut options = OpenOptions::new();
    options.read(true).write(true).create(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
        options.custom_flags(libc::O_NOFOLLOW);
    }
    let file = options.open(&mutex_path).map_err(|err| {
        if let Ok(meta) = fs::symlink_metadata(&mutex_path)
            && meta.file_type().is_symlink()
        {
            return LockError::SymlinkRejected(mutex_path.clone());
        }
        LockError::Io {
            path: mutex_path.clone(),
            source: err,
        }
    })?;
    let meta = file.metadata().map_err(|source| LockError::Io {
        path: mutex_path.clone(),
        source,
    })?;
    if !meta.is_file() {
        return Err(LockError::AlreadyHeld(mutex_path));
    }
    file.lock().map_err(|source| LockError::Io {
        path: mutex_path,
        source,
    })?;
    Ok(HomeMutexGuard { file })
}

fn create_pid_lock_via_link(lock_path: &Path) -> Result<(u64, u64), LockError> {
    let seq = LOCK_TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let pid = std::process::id();
    let file_name = lock_path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or(DESK_SERVER_LOCK_FILENAME);
    let tmp_path = lock_path.with_file_name(format!("{file_name}.tmp-{pid}-{seq}"));

    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
        options.custom_flags(libc::O_NOFOLLOW);
    }

    let mut file = options.open(&tmp_path).map_err(|source| LockError::Io {
        path: tmp_path.clone(),
        source,
    })?;

    let write_res = (|| -> std::io::Result<(u64, u64)> {
        writeln!(file, "{pid}")?;
        file.sync_all()?;
        let meta = file.metadata()?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            Ok((meta.dev(), meta.ino()))
        }
        #[cfg(not(unix))]
        {
            let _ = meta;
            Ok((0, 0))
        }
    })();

    drop(file);

    let (dev, ino) = match write_res {
        Ok(ids) => ids,
        Err(source) => {
            let _ = fs::remove_file(&tmp_path);
            return Err(LockError::Io {
                path: tmp_path,
                source,
            });
        }
    };

    let link_res = fs::hard_link(&tmp_path, lock_path);
    let _ = fs::remove_file(&tmp_path);
    match link_res {
        Ok(()) => Ok((dev, ino)),
        Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => {
            if let Ok(meta) = fs::symlink_metadata(lock_path)
                && meta.file_type().is_symlink()
            {
                return Err(LockError::SymlinkRejected(lock_path.to_path_buf()));
            }
            Err(LockError::AlreadyHeld(lock_path.to_path_buf()))
        }
        Err(source) => Err(LockError::Io {
            path: lock_path.to_path_buf(),
            source,
        }),
    }
}

fn reclaim_stale_lock(lock_path: &Path) -> Result<(), LockError> {
    let owner = match read_lock_owner(lock_path) {
        Ok(Some(info)) => info,
        Ok(None) => return Ok(()),
        Err(err) => return Err(err),
    };

    if let Some(pid) = owner.pid
        && is_pid_alive(pid)
    {
        return Err(LockError::AlreadyHeldByPid {
            pid,
            path: lock_path.to_path_buf(),
        });
    }
    if owner.pid.is_none() && owner.size > 0 {
        return Err(LockError::AlreadyHeld(lock_path.to_path_buf()));
    }

    let _guard = acquire_reclaim_guard(lock_path)?;
    unlink_if_unchanged_stale(lock_path, &owner)
}

fn unlink_if_unchanged_stale(path: &Path, expected: &LockOwnerInfo) -> Result<(), LockError> {
    let verified = match read_lock_owner(path) {
        Ok(Some(info)) => info,
        Ok(None) => return Ok(()),
        Err(err) => return Err(err),
    };
    if verified.dev != expected.dev
        || verified.ino != expected.ino
        || verified.pid != expected.pid
        || verified.pid.is_some_and(is_pid_alive)
        || (verified.pid.is_none() && verified.size > 0)
    {
        return Err(LockError::AlreadyHeld(path.to_path_buf()));
    }

    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(source) => Err(LockError::Io {
            path: path.to_path_buf(),
            source,
        }),
    }
}

struct LockOwnerInfo {
    pid: Option<u32>,
    size: u64,
    dev: u64,
    ino: u64,
}

fn read_lock_owner(lock_path: &Path) -> Result<Option<LockOwnerInfo>, LockError> {
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW);
    }

    let mut file = match options.open(lock_path) {
        Ok(f) => f,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(err) => {
            if let Ok(meta) = fs::symlink_metadata(lock_path)
                && meta.file_type().is_symlink()
            {
                return Err(LockError::SymlinkRejected(lock_path.to_path_buf()));
            }
            return Err(LockError::Io {
                path: lock_path.to_path_buf(),
                source: err,
            });
        }
    };

    let meta = file.metadata().map_err(|source| LockError::Io {
        path: lock_path.to_path_buf(),
        source,
    })?;
    if !meta.is_file() {
        return Err(LockError::AlreadyHeld(lock_path.to_path_buf()));
    }
    let mut raw = String::new();
    file.read_to_string(&mut raw)
        .map_err(|source| LockError::Io {
            path: lock_path.to_path_buf(),
            source,
        })?;

    let (dev, ino) = {
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            (meta.dev(), meta.ino())
        }
        #[cfg(not(unix))]
        {
            (0, 0)
        }
    };

    Ok(Some(LockOwnerInfo {
        pid: parse_lock_pid(&raw),
        size: meta.len(),
        dev,
        ino,
    }))
}

fn parse_lock_pid(raw: &str) -> Option<u32> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.starts_with('0') || !trimmed.bytes().all(|b| b.is_ascii_digit())
    {
        return None;
    }
    let pid = trimmed.parse::<u32>().ok()?;
    if pid == 0 || pid > i32::MAX as u32 {
        return None;
    }
    Some(pid)
}

pub fn interpret_kill_probe(success: bool, stderr: &str) -> bool {
    if success {
        return true;
    }
    !stderr.to_ascii_lowercase().contains("no such process")
}

pub fn is_pid_alive(pid: u32) -> bool {
    let pid_arg = pid.to_string();
    for kill_bin in ["/bin/kill", "/usr/bin/kill"] {
        match Command::new(kill_bin)
            .args(["-0", &pid_arg])
            .env("LC_ALL", "C")
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .output()
        {
            Ok(out) => {
                let stderr = String::from_utf8_lossy(&out.stderr);
                return interpret_kill_probe(out.status.success(), &stderr);
            }
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => continue,
            Err(_) => return true,
        }
    }
    true
}

struct ReclaimGuard {
    path: PathBuf,
    dev: u64,
    ino: u64,
}

impl Drop for ReclaimGuard {
    fn drop(&mut self) {
        let Ok(meta) = fs::symlink_metadata(&self.path) else {
            return;
        };
        if meta.file_type().is_symlink() || !meta.is_file() {
            return;
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            if meta.dev() != self.dev || meta.ino() != self.ino {
                return;
            }
        }
        let _ = fs::remove_file(&self.path);
    }
}

fn acquire_reclaim_guard(lock_path: &Path) -> Result<ReclaimGuard, LockError> {
    let file_name = lock_path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or(DESK_SERVER_LOCK_FILENAME);
    let reclaim_path = lock_path.with_file_name(format!("{file_name}.reclaim"));

    for attempt in 0..2 {
        match create_pid_lock_via_link(&reclaim_path) {
            Ok((dev, ino)) => {
                return Ok(ReclaimGuard {
                    path: reclaim_path,
                    dev,
                    ino,
                });
            }
            Err(LockError::AlreadyHeld(_)) if attempt == 0 => {
                let Some(owner) = read_lock_owner(&reclaim_path)? else {
                    continue;
                };
                if owner.pid.is_none() || owner.pid.is_some_and(is_pid_alive) {
                    return Err(LockError::AlreadyHeld(reclaim_path));
                }
                unlink_if_unchanged_stale(&reclaim_path, &owner)?;
            }
            Err(err) => return Err(err),
        }
    }
    Err(LockError::AlreadyHeld(reclaim_path))
}
