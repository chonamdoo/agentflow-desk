use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};

use thiserror::Error;

const DESK_SERVER_LOCK_FILENAME: &str = "desk.server.lock";
const LEGACY_TS_HOME_MARKERS: &[&str] = &[
    "server.json",
    "agentflow.db",
    "codeden.db",
    "install-token",
    "remote-access.json",
];
static LOCK_TMP_SEQ: AtomicU64 = AtomicU64::new(1);

#[derive(Debug, Error)]
pub enum LockError {
    #[error("failed to acquire exclusive server lock (symlink rejected): {0}")]
    SymlinkRejected(PathBuf),
    #[error("lock home is not a directory: {0}")]
    NotDirectory(PathBuf),
    #[error("refusing to share lock home with legacy TS data directory: {0}")]
    SharesLegacyTsHome(PathBuf),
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
        Self::acquire_with_hooks(home_dir, false, || {}, || {})
    }

    pub fn acquire_dedicated(home_dir: &Path) -> Result<Self, LockError> {
        Self::acquire_with_hooks(home_dir, true, || {}, || {})
    }

    fn acquire_with_hooks<F1, F2>(
        home_dir: &Path,
        reject_ts_home_markers: bool,
        before_unlink: F1,
        after_create: F2,
    ) -> Result<Self, LockError>
    where
        F1: FnOnce(),
        F2: FnOnce(),
    {
        #[cfg(unix)]
        let normalized_home = normalize_lock_home_probe(home_dir);
        #[cfg(not(unix))]
        let normalized_home = home_dir.to_path_buf();
        let home_dir = normalized_home.as_path();

        #[cfg(unix)]
        if let Ok(meta) = fs::symlink_metadata(home_dir) {
            if meta.file_type().is_symlink() {
                return Err(LockError::SymlinkRejected(home_dir.to_path_buf()));
            }
            if !meta.is_dir() {
                return Err(LockError::NotDirectory(home_dir.to_path_buf()));
            }
        }

        fs::create_dir_all(home_dir).map_err(|source| LockError::Io {
            path: home_dir.to_path_buf(),
            source,
        })?;
        let _mutex_guard = acquire_home_mutex(home_dir)?;
        if reject_ts_home_markers {
            for marker in LEGACY_TS_HOME_MARKERS {
                if fs::symlink_metadata(home_dir.join(marker)).is_ok() {
                    return Err(LockError::SharesLegacyTsHome(home_dir.to_path_buf()));
                }
            }
        }
        let lock_path = home_dir.join(DESK_SERVER_LOCK_FILENAME);

        match create_pid_lock_via_link(&lock_path) {
            Ok((dev, ino)) => {
                return Ok(finish_acquired_lock(home_dir, lock_path, dev, ino));
            }
            Err(LockError::AlreadyHeld(_)) => {}
            Err(err) => return Err(err),
        }

        let Some(owner) = read_lock_owner(&lock_path)? else {
            let (dev, ino) = create_pid_lock_via_link(&lock_path)?;
            return Ok(finish_acquired_lock(home_dir, lock_path, dev, ino));
        };
        if let Some(pid) = owner.pid
            && is_pid_alive(pid)
        {
            return Err(LockError::AlreadyHeldByPid {
                pid,
                path: lock_path,
            });
        }
        if owner.pid.is_none() && owner.size > 0 {
            return Err(LockError::AlreadyHeld(lock_path));
        }

        let reclaim_guard = acquire_reclaim_guard(&lock_path)?;
        before_unlink();
        if !reclaim_guard.is_still_owned() {
            return Err(LockError::AlreadyHeld(lock_path));
        }
        unlink_if_unchanged_stale(&lock_path, &owner)?;
        let (dev, ino) = create_pid_lock_via_link(&lock_path)?;
        after_create();
        if !reclaim_guard.is_still_owned() {
            remove_if_same_inode(&lock_path, dev, ino);
            return Err(LockError::AlreadyHeld(lock_path));
        }
        drop(reclaim_guard);
        Ok(finish_acquired_lock(home_dir, lock_path, dev, ino))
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
        #[cfg(unix)]
        let (dev, ino) = (self.dev, self.ino);
        #[cfg(not(unix))]
        let (dev, ino) = (0, 0);
        remove_if_owned_file(&self.lock_path, dev, ino);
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

#[cfg(not(unix))]
fn fnv1a_64(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in bytes {
        hash ^= u64::from(b);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    hash
}

#[cfg(not(unix))]
fn mutex_lock_path(home_dir: &Path) -> PathBuf {
    let canonical = fs::canonicalize(home_dir).unwrap_or_else(|_| home_dir.to_path_buf());
    let hash = fnv1a_64(canonical.to_string_lossy().as_bytes());
    std::env::temp_dir().join(format!("afdesk-lock-mutex-{hash:016x}.lock"))
}

#[cfg(unix)]
fn normalize_lock_home_probe(path: &Path) -> PathBuf {
    use std::os::unix::ffi::{OsStrExt, OsStringExt};

    let mut slice = path.as_os_str().as_bytes();
    loop {
        while slice.len() > 1 && slice[slice.len() - 1] == b'/' {
            slice = &slice[..slice.len() - 1];
        }
        if slice.len() > 2 && slice.ends_with(b"/.") {
            slice = &slice[..slice.len() - 2];
        } else if slice == b"/." {
            slice = b"/";
        } else {
            break;
        }
    }
    PathBuf::from(std::ffi::OsString::from_vec(slice.to_vec()))
}

#[cfg(unix)]
fn acquire_home_mutex(home_dir: &Path) -> Result<HomeMutexGuard, LockError> {
    use std::os::unix::fs::OpenOptionsExt;

    let trimmed = normalize_lock_home_probe(home_dir);
    if let Ok(meta) = fs::symlink_metadata(&trimmed)
        && meta.file_type().is_symlink()
    {
        return Err(LockError::SymlinkRejected(trimmed));
    }

    let mut options = OpenOptions::new();
    options.read(true).custom_flags(libc::O_NOFOLLOW);
    let file = options.open(&trimmed).map_err(|err| {
        if let Ok(meta) = fs::symlink_metadata(&trimmed)
            && meta.file_type().is_symlink()
        {
            return LockError::SymlinkRejected(trimmed.clone());
        }
        LockError::Io {
            path: trimmed.clone(),
            source: err,
        }
    })?;
    let meta = file.metadata().map_err(|source| LockError::Io {
        path: trimmed.clone(),
        source,
    })?;
    if !meta.is_dir() {
        return Err(LockError::NotDirectory(trimmed));
    }
    file.lock().map_err(|source| LockError::Io {
        path: trimmed,
        source,
    })?;
    Ok(HomeMutexGuard { file })
}

#[cfg(not(unix))]
fn acquire_home_mutex(home_dir: &Path) -> Result<HomeMutexGuard, LockError> {
    let mutex_path = mutex_lock_path(home_dir);
    let mut options = OpenOptions::new();
    options.read(true).write(true).create(true);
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

fn finish_acquired_lock(home_dir: &Path, lock_path: PathBuf, dev: u64, ino: u64) -> DeskServerLock {
    let _ = (dev, ino);
    DeskServerLock {
        home_dir: home_dir.to_path_buf(),
        lock_path,
        #[cfg(unix)]
        dev,
        #[cfg(unix)]
        ino,
        released: false,
    }
}

fn remove_if_owned_file(path: &Path, expected_dev: u64, expected_ino: u64) {
    if is_owned_regular_file(path, expected_dev, expected_ino) {
        let _ = fs::remove_file(path);
    }
}

fn remove_if_same_inode(path: &Path, expected_dev: u64, expected_ino: u64) {
    remove_if_owned_file(path, expected_dev, expected_ino);
}

fn is_owned_regular_file(path: &Path, expected_dev: u64, expected_ino: u64) -> bool {
    let Ok(meta) = fs::symlink_metadata(path) else {
        return false;
    };
    if meta.file_type().is_symlink() || !meta.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        meta.dev() == expected_dev && meta.ino() == expected_ino
    }
    #[cfg(not(unix))]
    {
        let _ = (expected_dev, expected_ino);
        let expected_body = format!("{}\n", std::process::id());
        fs::read_to_string(path).is_ok_and(|body| body == expected_body)
    }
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

pub fn parse_lock_pid(raw: &str) -> Option<u32> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.starts_with('0')
        || !trimmed.bytes().all(|b| b.is_ascii_digit())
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

#[cfg(unix)]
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

#[cfg(windows)]
pub fn is_pid_alive(pid: u32) -> bool {
    let filter = format!("PID eq {pid}");
    let needle = format!(",\"{pid}\",");
    match Command::new("tasklist")
        .args(["/FI", &filter, "/NH", "/FO", "CSV"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .output()
    {
        Ok(out) => {
            if !out.status.success() {
                return true;
            }
            let stdout = String::from_utf8_lossy(&out.stdout);
            stdout.lines().any(|line| line.contains(&needle))
        }
        Err(_) => true,
    }
}

#[cfg(not(any(unix, windows)))]
pub fn is_pid_alive(_pid: u32) -> bool {
    true
}

struct ReclaimGuard {
    path: PathBuf,
    dev: u64,
    ino: u64,
}

impl ReclaimGuard {
    fn is_still_owned(&self) -> bool {
        is_owned_regular_file(&self.path, self.dev, self.ino)
    }
}

impl Drop for ReclaimGuard {
    fn drop(&mut self) {
        remove_if_owned_file(&self.path, self.dev, self.ino);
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    struct TempHome {
        path: PathBuf,
    }

    impl TempHome {
        pub fn new(tag: &str) -> Self {
            let seq = LOCK_TMP_SEQ.fetch_add(1, Ordering::Relaxed);
            let nanos = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0);
            let path = std::env::temp_dir().join(format!(
                "af-desk-lock-test-{tag}-{}-{nanos}-{seq}",
                std::process::id()
            ));
            fs::create_dir_all(&path).expect("create temp lock home");
            Self { path }
        }
    }

    impl Drop for TempHome {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.path);
        }
    }

    fn spawn_dead_pid() -> u32 {
        #[cfg(unix)]
        let mut child = Command::new("/bin/sh")
            .arg("-c")
            .arg("exit 0")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("spawn exited child");
        #[cfg(windows)]
        let mut child = Command::new("cmd")
            .args(["/C", "exit", "0"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("spawn exited child");
        let pid = child.id();
        let _ = child.wait();
        pid
    }

    #[test]
    fn reclaim_aborts_before_unlink_when_guard_lost() {
        let home = TempHome::new("before-unlink");
        let lock_path = home.path.join(DESK_SERVER_LOCK_FILENAME);
        let reclaim_path = home
            .path
            .join(format!("{DESK_SERVER_LOCK_FILENAME}.reclaim"));
        let dead_pid = spawn_dead_pid();
        let stale_body = format!("{dead_pid}\n");
        fs::write(&lock_path, &stale_body).expect("write stale lock");

        let res = DeskServerLock::acquire_with_hooks(
            &home.path,
            false,
            || {
                fs::remove_file(&reclaim_path).expect("remove reclaim guard");
                fs::write(&reclaim_path, "999999\n").expect("replace reclaim guard");
            },
            || panic!("after_create hook must not execute when guard is lost before unlink"),
        );

        assert!(matches!(res, Err(LockError::AlreadyHeld(_))));
        assert_eq!(
            fs::read_to_string(&lock_path).expect("read preserved stale lock"),
            stale_body
        );
        assert_eq!(
            fs::read_to_string(&reclaim_path).expect("read foreign reclaim guard"),
            "999999\n"
        );
    }

    #[test]
    fn reclaim_rolls_back_created_lock_when_guard_lost_after_create() {
        let home = TempHome::new("after-create");
        let lock_path = home.path.join(DESK_SERVER_LOCK_FILENAME);
        let reclaim_path = home
            .path
            .join(format!("{DESK_SERVER_LOCK_FILENAME}.reclaim"));
        let dead_pid = spawn_dead_pid();
        fs::write(&lock_path, format!("{dead_pid}\n")).expect("write stale lock");

        let res = DeskServerLock::acquire_with_hooks(
            &home.path,
            false,
            || {},
            || {
                fs::remove_file(&reclaim_path).expect("delete reclaim guard after create");
            },
        );

        assert!(matches!(res, Err(LockError::AlreadyHeld(_))));
        assert!(!lock_path.exists());
    }

    #[test]
    fn reclaim_does_not_unlink_foreign_lock_when_guard_lost_after_create() {
        let home = TempHome::new("foreign-after-create");
        let lock_path = home.path.join(DESK_SERVER_LOCK_FILENAME);
        let reclaim_path = home
            .path
            .join(format!("{DESK_SERVER_LOCK_FILENAME}.reclaim"));
        let dead_pid = spawn_dead_pid();
        fs::write(&lock_path, format!("{dead_pid}\n")).expect("write stale lock");

        let res = DeskServerLock::acquire_with_hooks(
            &home.path,
            false,
            || {},
            || {
                fs::remove_file(&reclaim_path).expect("delete reclaim guard after create");
                fs::remove_file(&lock_path).expect("remove created lock");
                fs::write(&lock_path, "777\n").expect("create foreign lock");
            },
        );

        assert!(matches!(res, Err(LockError::AlreadyHeld(_))));
        assert_eq!(
            fs::read_to_string(&lock_path).expect("read foreign lock"),
            "777\n"
        );
    }
}
