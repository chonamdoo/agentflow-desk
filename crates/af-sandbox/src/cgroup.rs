//! Cgroup v2 execution scopes and leaves (CONTRACTS.md §4.1–§4.3, M0 K1).
//!
//! All cgroup filesystem operations are relative to an open directory fd
//! (`OwnedFd`) via `openat` / `mkdirat` / `unlinkat` without following
//! symlinks. Processes enter a leaf only by calling [`Leaf::join_self`], which
//! writes `"0"` to `cgroup.procs` using async-signal-safe syscalls; there is
//! intentionally no API accepting an arbitrary PID for `cgroup.procs`.

use std::fmt;
use std::io;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

/// Schema version of `scope.json` (CONTRACTS.md §4.2).
pub const SCOPE_SCHEMA: u32 = 1;

/// Execution scope grade (M0 supports Grade A only; CONTRACTS.md §4.1).
pub const GRADE_A: &str = "A";

/// Parsed representation of `<state>/scope.json` and `<run_dir>/scope.json`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScopeJson {
    pub schema: u32,
    pub root: PathBuf,
    pub grade: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state_root: Option<PathBuf>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path_env: Option<String>,
}

/// Failure during [`Root::init_checked`], separating missing Grade A
/// prerequisites (`NoScope`, CLI exit 78) from storage I/O errors.
#[derive(Debug)]
pub enum InitError {
    NoScope(String),
    Io(io::Error),
}

impl fmt::Display for InitError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            InitError::NoScope(msg) => write!(f, "{msg}"),
            InitError::Io(err) => write!(f, "{err}"),
        }
    }
}

impl std::error::Error for InitError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            InitError::NoScope(_) => None,
            InitError::Io(err) => Some(err),
        }
    }
}

impl From<InitError> for io::Error {
    fn from(err: InitError) -> Self {
        match err {
            InitError::NoScope(msg) => io::Error::new(io::ErrorKind::Unsupported, msg),
            InitError::Io(e) => e,
        }
    }
}

#[cfg(target_os = "linux")]
mod linux {
    use std::ffi::CStr;
    use std::fs::{self, File};
    use std::io::{self, Read, Write};
    use std::os::fd::OwnedFd;
    use std::path::{Component, Path, PathBuf};
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::{Duration, Instant};

    use rustix::fs::{
        AtFlags, Dir, FileType, Mode, OFlags, fstat, fstatfs, fsync, mkdirat, open, openat,
        renameat, statat, unlinkat,
    };

    use super::{GRADE_A, InitError, SCOPE_SCHEMA, ScopeJson};

    const CGROUP2_SUPER_MAGIC: u64 = 0x6367_7270;
    const POLL_INTERVAL: Duration = Duration::from_millis(10);

    const DIR_FLAGS: OFlags = OFlags::RDONLY
        .union(OFlags::DIRECTORY)
        .union(OFlags::NOFOLLOW)
        .union(OFlags::CLOEXEC);

    static SEQ: AtomicU64 = AtomicU64::new(0);

    /// Open handle to the cgroup v2 scope root directory (`scope.json`'s `root`).
    #[derive(Debug)]
    pub struct Root {
        dir: OwnedFd,
        path: PathBuf,
        grade: String,
    }

    /// Open handle to a run scope (`<root>/run-<run>`).
    #[derive(Debug)]
    pub struct Scope {
        dir: OwnedFd,
        parent: OwnedFd,
        name: String,
        run: String,
    }

    /// Open handle to a leaf cgroup (`<scope>/<leaf>` or `start-<id>`).
    #[derive(Debug)]
    pub struct Leaf {
        dir: OwnedFd,
        parent: OwnedFd,
        name: String,
    }

    #[derive(Clone, Debug, PartialEq, Eq)]
    struct Cgroup2Mount {
        mount_root: String,
        mount_point: PathBuf,
    }

    fn validate_component(name: &str, label: &str) -> io::Result<()> {
        if name.is_empty()
            || name == "."
            || name == ".."
            || name.contains('/')
            || name.contains('\0')
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("invalid {label} name: {name:?}"),
            ));
        }
        Ok(())
    }

    fn validate_root_path(path: &Path) -> Result<(), InitError> {
        if !path.is_absolute() {
            return Err(InitError::NoScope(format!(
                "scope root must be an absolute path: {}",
                path.display()
            )));
        }
        if path.components().any(|c| c == Component::ParentDir) {
            return Err(InitError::NoScope(format!(
                "scope root must not contain '..': {}",
                path.display()
            )));
        }
        Ok(())
    }

    #[allow(clippy::unnecessary_cast)]
    fn is_cgroup2_fd(fd: &OwnedFd) -> io::Result<bool> {
        let st = fstatfs(fd)?;
        Ok((st.f_type as u64) == CGROUP2_SUPER_MAGIC)
    }

    fn open_dir_nofollow(path: &Path) -> io::Result<OwnedFd> {
        open(path, DIR_FLAGS, Mode::empty()).map_err(io::Error::from)
    }

    fn open_base_dir(path: &Path) -> io::Result<OwnedFd> {
        open(
            path,
            OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC,
            Mode::empty(),
        )
        .map_err(io::Error::from)
    }

    fn open_cgroup2_dir(path: &Path) -> Result<OwnedFd, InitError> {
        let fd = open_dir_nofollow(path).map_err(|e| match e.kind() {
            io::ErrorKind::NotFound | io::ErrorKind::PermissionDenied => {
                InitError::NoScope(format!("cgroup2 root {} unavailable: {e}", path.display()))
            }
            _ => InitError::NoScope(format!("cannot open {}: {e}", path.display())),
        })?;
        match is_cgroup2_fd(&fd) {
            Ok(true) => Ok(fd),
            Ok(false) => Err(InitError::NoScope(format!(
                "{} is not on a cgroup v2 filesystem",
                path.display()
            ))),
            Err(e) => Err(InitError::NoScope(format!(
                "statfs failed on {}: {e}",
                path.display()
            ))),
        }
    }

    /// Ensure `target` exists on cgroup2 without creating directories on any
    /// non-cgroup2 filesystem. Walks existing ancestors first to prove cgroup2,
    /// then creates missing components via `mkdirat` + `openat(O_NOFOLLOW)`.
    fn ensure_cgroup2_dir(target: &Path) -> Result<OwnedFd, InitError> {
        validate_root_path(target)?;
        // Find the deepest existing ancestor.
        let mut cur = target.to_path_buf();
        let mut missing_rev: Vec<String> = Vec::new();
        loop {
            match open_dir_nofollow(&cur) {
                Ok(fd) => {
                    match is_cgroup2_fd(&fd) {
                        Ok(true) => {}
                        Ok(false) => {
                            return Err(InitError::NoScope(format!(
                                "{} is not on a cgroup v2 filesystem",
                                cur.display()
                            )));
                        }
                        Err(e) => {
                            return Err(InitError::NoScope(format!(
                                "statfs failed on {}: {e}",
                                cur.display()
                            )));
                        }
                    }
                    let mut parent = fd;
                    for comp in missing_rev.iter().rev() {
                        match mkdirat(&parent, comp.as_str(), Mode::from_raw_mode(0o755)) {
                            Ok(()) | Err(rustix::io::Errno::EXIST) => {}
                            Err(errno) => {
                                let e: io::Error = errno.into();
                                return Err(InitError::NoScope(format!(
                                    "cannot create cgroup2 directory {} under {}: {e}",
                                    comp,
                                    target.display()
                                )));
                            }
                        }
                        parent = openat(&parent, comp.as_str(), DIR_FLAGS, Mode::empty()).map_err(
                            |e| {
                                InitError::NoScope(format!(
                                    "cannot open created cgroup2 directory {}: {e}",
                                    target.display()
                                ))
                            },
                        )?;
                    }
                    if !is_cgroup2_fd(&parent).unwrap_or(false) {
                        return Err(InitError::NoScope(format!(
                            "{} is not on a cgroup v2 filesystem",
                            target.display()
                        )));
                    }
                    return Ok(parent);
                }
                Err(e) if e.kind() == io::ErrorKind::NotFound => {
                    let Some(name) = cur.file_name().and_then(|s| s.to_str()) else {
                        return Err(InitError::NoScope(format!(
                            "cgroup2 path {} has non-UTF-8 or missing ancestor",
                            target.display()
                        )));
                    };
                    missing_rev.push(name.to_owned());
                    if !cur.pop() {
                        return Err(InitError::NoScope(format!(
                            "no existing ancestor for {}",
                            target.display()
                        )));
                    }
                }
                Err(e) => {
                    return Err(InitError::NoScope(format!(
                        "cannot access {}: {e}",
                        cur.display()
                    )));
                }
            }
        }
    }

    fn unescape_mountinfo(raw: &str) -> String {
        let bytes = raw.as_bytes();
        let mut out = Vec::with_capacity(bytes.len());
        let mut i = 0;
        while i < bytes.len() {
            if bytes[i] == b'\\'
                && i + 3 < bytes.len()
                && bytes[i + 1..i + 4]
                    .iter()
                    .all(|b| (b'0'..=b'7').contains(b))
            {
                let val = ((bytes[i + 1] - b'0') << 6)
                    | ((bytes[i + 2] - b'0') << 3)
                    | (bytes[i + 3] - b'0');
                out.push(val);
                i += 4;
            } else {
                out.push(bytes[i]);
                i += 1;
            }
        }
        String::from_utf8_lossy(&out).into_owned()
    }

    fn parse_mountinfo(text: &str) -> Vec<Cgroup2Mount> {
        let mut out = Vec::new();
        for line in text.lines() {
            let Some((left, right)) = line.split_once(" - ") else {
                continue;
            };
            let mut rparts = right.split_whitespace();
            if rparts.next() != Some("cgroup2") {
                continue;
            }
            let lparts: Vec<&str> = left.split_whitespace().collect();
            if lparts.len() < 5 {
                continue;
            }
            out.push(Cgroup2Mount {
                mount_root: unescape_mountinfo(lparts[3]),
                mount_point: PathBuf::from(unescape_mountinfo(lparts[4])),
            });
        }
        out
    }

    fn parse_self_cgroup_v2(text: &str) -> Option<String> {
        text.lines()
            .find_map(|line| line.strip_prefix("0::"))
            .map(str::trim)
            .map(str::to_owned)
    }

    fn default_root_from_proc(mountinfo: &str, self_cgroup: &str) -> Result<PathBuf, InitError> {
        let mounts = parse_mountinfo(mountinfo);
        if mounts.is_empty() {
            return Err(InitError::NoScope(
                "cgroup v2 is not mounted in /proc/self/mountinfo".to_owned(),
            ));
        }
        let self_cg = parse_self_cgroup_v2(self_cgroup).ok_or_else(|| {
            InitError::NoScope(
                "unified cgroup v2 entry (0::) not found in /proc/self/cgroup".into(),
            )
        })?;
        // Prefer full root mount (`/`), otherwise match longest mount_root prefix of self_cg.
        let mount = mounts
            .iter()
            .filter(|m| m.mount_root == "/")
            .min_by_key(|m| m.mount_point != Path::new("/sys/fs/cgroup"))
            .or_else(|| {
                mounts
                    .iter()
                    .filter(|m| {
                        let mr = m.mount_root.trim_end_matches('/');
                        self_cg == m.mount_root
                            || (!mr.is_empty() && self_cg.starts_with(&format!("{mr}/")))
                    })
                    .max_by_key(|m| m.mount_root.len())
            })
            .unwrap_or(&mounts[0]);
        let rel = if mount.mount_root == "/" {
            self_cg.trim_start_matches('/')
        } else if let Some(rest) = self_cg.strip_prefix(&mount.mount_root) {
            rest.trim_start_matches('/')
        } else {
            self_cg.trim_start_matches('/')
        };
        if rel.is_empty() {
            Ok(mount.mount_point.join("afdesk"))
        } else {
            let self_dir = mount.mount_point.join(rel);
            Ok(self_dir
                .parent()
                .unwrap_or(&mount.mount_point)
                .join("afdesk"))
        }
    }

    fn read_at(dir: &OwnedFd, name: &CStr) -> io::Result<String> {
        let fd = openat(
            dir,
            name,
            OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
            Mode::empty(),
        )?;
        let mut out = String::new();
        File::from(fd).read_to_string(&mut out)?;
        Ok(out)
    }

    fn write_at(dir: &OwnedFd, name: &CStr, data: &[u8]) -> io::Result<()> {
        let fd = openat(
            dir,
            name,
            OFlags::WRONLY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
            Mode::empty(),
        )?;
        let mut written = 0;
        while written < data.len() {
            match rustix::io::write(&fd, &data[written..]) {
                Ok(0) => {
                    return Err(io::Error::new(
                        io::ErrorKind::WriteZero,
                        "short write to cgroup control file",
                    ));
                }
                Ok(n) => written += n,
                Err(rustix::io::Errno::INTR) => continue,
                Err(errno) => return Err(errno.into()),
            }
        }
        Ok(())
    }

    fn parse_cgroup_event(events: &str, key: &str) -> io::Result<bool> {
        for line in events.lines() {
            let mut parts = line.split_whitespace();
            if parts.next() == Some(key) {
                return match parts.next() {
                    Some("1") => Ok(true),
                    Some("0") => Ok(false),
                    other => Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        format!("unexpected cgroup.events value for {key}: {other:?}"),
                    )),
                };
            }
        }
        Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("missing {key:?} in cgroup.events"),
        ))
    }

    fn read_small_at<T>(
        dir: &OwnedFd,
        name: &CStr,
        parse: impl FnOnce(&str) -> io::Result<T>,
    ) -> io::Result<T> {
        let fd = openat(
            dir,
            name,
            OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
            Mode::empty(),
        )?;
        let mut buf = [0u8; 256];
        let mut len = 0usize;
        loop {
            if len == buf.len() {
                let mut out = buf.to_vec();
                File::from(fd).read_to_end(&mut out)?;
                let text = std::str::from_utf8(&out)
                    .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
                return parse(text);
            }
            match rustix::io::read(&fd, &mut buf[len..]) {
                Ok(0) => {
                    let text = std::str::from_utf8(&buf[..len])
                        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
                    return parse(text);
                }
                Ok(n) => len += n,
                Err(rustix::io::Errno::INTR) => continue,
                Err(errno) => return Err(errno.into()),
            }
        }
    }

    fn populated_at(dir: &OwnedFd) -> io::Result<bool> {
        read_small_at(dir, c"cgroup.events", |text| {
            parse_cgroup_event(text, "populated")
        })
    }

    fn events_frozen_at(dir: &OwnedFd) -> io::Result<bool> {
        read_small_at(dir, c"cgroup.events", |text| {
            parse_cgroup_event(text, "frozen")
        })
    }

    fn members_at(dir: &OwnedFd) -> io::Result<Vec<u32>> {
        let text = read_at(dir, c"cgroup.procs")?;
        let mut pids = Vec::new();
        for line in text.lines() {
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            let pid = trimmed.parse::<u32>().map_err(|e| {
                io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("invalid pid in cgroup.procs ({trimmed:?}): {e}"),
                )
            })?;
            pids.push(pid);
        }
        Ok(pids)
    }

    fn kill_dirfd(dir: &OwnedFd, deadline: Instant) -> io::Result<bool> {
        let start = Instant::now();
        let total = deadline.saturating_duration_since(start);
        let halfway = start + total / 2;

        match write_at(dir, c"cgroup.kill", b"1") {
            Ok(()) => {}
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(true),
            Err(e) => return Err(e),
        }

        let mut retried = false;
        loop {
            match populated_at(dir) {
                Ok(false) => return Ok(true),
                Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(true),
                Err(e) => return Err(e),
                Ok(true) => {}
            }
            let now = Instant::now();
            if now >= deadline {
                return Ok(false);
            }
            if !retried && now >= halfway {
                retried = true;
                match write_at(dir, c"cgroup.kill", b"1") {
                    Ok(()) => {}
                    Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(true),
                    Err(e) => return Err(e),
                }
                match populated_at(dir) {
                    Ok(false) => return Ok(true),
                    Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(true),
                    Err(e) => return Err(e),
                    Ok(true) => {}
                }
            }
            let next_wakeup = if !retried {
                halfway.min(deadline)
            } else {
                deadline
            };
            let sleep_for =
                POLL_INTERVAL.min(next_wakeup.saturating_duration_since(Instant::now()));
            if !sleep_for.is_zero() {
                std::thread::sleep(sleep_for);
            }
        }
    }

    fn list_child_dirs(dir: &OwnedFd) -> io::Result<Vec<String>> {
        // Open an independent fd for `.` so concurrent callers sharing `&Root`
        // or `&Scope` never contend on a shared directory offset.
        let scan = openat(dir, c".", DIR_FLAGS, Mode::empty())?;
        let iter = Dir::new(scan)?;
        let mut names = Vec::new();
        for entry in iter {
            let entry = entry?;
            let Ok(name) = entry.file_name().to_str() else {
                continue;
            };
            if name == "." || name == ".." {
                continue;
            }
            let is_dir = match entry.file_type() {
                FileType::Directory => true,
                FileType::Unknown => {
                    let st = statat(dir, entry.file_name(), AtFlags::SYMLINK_NOFOLLOW)?;
                    FileType::from_raw_mode(st.st_mode) == FileType::Directory
                }
                _ => false,
            };
            if is_dir {
                names.push(name.to_owned());
            }
        }
        names.sort_unstable();
        Ok(names)
    }

    fn read_scope_json_in(dir: &Path) -> io::Result<Option<ScopeJson>> {
        let dir_fd = match open_base_dir(dir) {
            Ok(fd) => fd,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e),
        };
        let fd = match openat(
            &dir_fd,
            c"scope.json",
            OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
            Mode::empty(),
        ) {
            Ok(fd) => fd,
            Err(rustix::io::Errno::NOENT) => return Ok(None),
            Err(errno) => return Err(errno.into()),
        };
        if !FileType::from_raw_mode(fstat(&fd)?.st_mode).is_file() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "scope.json is not a regular file",
            ));
        }
        let mut bytes = Vec::new();
        File::from(fd).read_to_end(&mut bytes)?;
        let cfg: ScopeJson = serde_json::from_slice(&bytes).map_err(|e| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                format!("invalid scope.json: {e}"),
            )
        })?;
        if cfg.schema != SCOPE_SCHEMA {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("unsupported scope.json schema {}", cfg.schema),
            ));
        }
        if cfg.grade != GRADE_A {
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                format!("unsupported scope grade {:?}", cfg.grade),
            ));
        }
        if !cfg.root.is_absolute() || cfg.root.components().any(|c| c == Component::ParentDir) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("invalid scope.json root path: {}", cfg.root.display()),
            ));
        }
        Ok(Some(cfg))
    }

    /// Read and validate `<dir>/scope.json` without creating cgroup directories.
    pub fn read_scope_json(dir: &Path) -> io::Result<Option<ScopeJson>> {
        read_scope_json_in(dir)
    }

    fn write_scope_json(state: &Path, cfg: &ScopeJson) -> io::Result<()> {
        fs::create_dir_all(state)?;
        let state_fd = open_base_dir(state)?;
        let mut bytes =
            serde_json::to_vec(cfg).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
        bytes.push(b'\n');

        let pid = std::process::id();
        let (tmp_name, tmp_fd) = loop {
            let n = SEQ.fetch_add(1, Ordering::Relaxed);
            let name = format!(".scope.json.tmp-{pid}-{n}");
            match openat(
                &state_fd,
                name.as_str(),
                OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC,
                Mode::from_raw_mode(0o600),
            ) {
                Ok(fd) => break (name, fd),
                Err(rustix::io::Errno::EXIST) => continue,
                Err(errno) => return Err(errno.into()),
            }
        };

        let res = (|| -> io::Result<()> {
            let mut file = File::from(tmp_fd);
            file.write_all(&bytes)?;
            file.sync_all()?;
            renameat(&state_fd, tmp_name.as_str(), &state_fd, "scope.json")?;
            fsync(&state_fd)?;
            Ok(())
        })();
        if res.is_err() {
            let _ = unlinkat(&state_fd, tmp_name.as_str(), AtFlags::empty());
        }
        res
    }

    fn probe_cgroup2_controls(root_fd: &OwnedFd, root_path: &Path) -> Result<(), InitError> {
        let probe_name = format!(
            ".afdesk-init-probe-{}-{}",
            std::process::id(),
            SEQ.fetch_add(1, Ordering::Relaxed)
        );
        mkdirat(root_fd, probe_name.as_str(), Mode::from_raw_mode(0o755)).map_err(|errno| {
            let e: io::Error = errno.into();
            InitError::NoScope(format!(
                "cgroup2 root {} is not writable (mkdir failed: {e})",
                root_path.display()
            ))
        })?;

        let probe_result = (|| -> Result<(), InitError> {
            let probe_fd = openat(root_fd, probe_name.as_str(), DIR_FLAGS, Mode::empty()).map_err(
                |errno| {
                    let e: io::Error = errno.into();
                    InitError::NoScope(format!(
                        "cannot open probe directory under {}: {e}",
                        root_path.display()
                    ))
                },
            )?;

            // cgroup.kill must exist and be writable.
            openat(
                &probe_fd,
                c"cgroup.kill",
                OFlags::WRONLY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
                Mode::empty(),
            )
            .map_err(|errno| {
                let e: io::Error = errno.into();
                InitError::NoScope(format!(
                    "cgroup.kill is not writable under {}: {e}",
                    root_path.display()
                ))
            })?;

            // cgroup.freeze must exist and be readable/writable.
            let freeze_fd = openat(
                &probe_fd,
                c"cgroup.freeze",
                OFlags::RDWR | OFlags::NOFOLLOW | OFlags::CLOEXEC,
                Mode::empty(),
            )
            .map_err(|errno| {
                let e: io::Error = errno.into();
                InitError::NoScope(format!(
                    "cgroup.freeze is not writable under {}: {e}",
                    root_path.display()
                ))
            })?;
            rustix::io::write(&freeze_fd, b"0").map_err(|errno| {
                let e: io::Error = errno.into();
                InitError::NoScope(format!(
                    "cannot write to cgroup.freeze under {}: {e}",
                    root_path.display()
                ))
            })?;

            // cgroup.events must exist, be readable, and report `populated`.
            let events = read_at(&probe_fd, c"cgroup.events").map_err(|e| {
                InitError::NoScope(format!(
                    "cgroup.events is not readable under {}: {e}",
                    root_path.display()
                ))
            })?;
            parse_cgroup_event(&events, "populated").map_err(|e| {
                InitError::NoScope(format!(
                    "cgroup.events under {} lacks 'populated': {e}",
                    root_path.display()
                ))
            })?;

            Ok(())
        })();

        let _ = unlinkat(root_fd, probe_name.as_str(), AtFlags::REMOVEDIR);
        probe_result
    }

    fn check_proc_locks_readable(path: &Path) -> Result<(), InitError> {
        let mut file = File::open(path)
            .map_err(|e| InitError::NoScope(format!("{} is not readable: {e}", path.display())))?;
        let mut buf = [0u8; 64];
        file.read(&mut buf)
            .map_err(|e| InitError::NoScope(format!("{} cannot be read: {e}", path.display())))?;
        Ok(())
    }

    fn check_landlock(backend: crate::Backend) -> Result<(), InitError> {
        match backend {
            crate::Backend::Landlock { .. } => Ok(()),
            crate::Backend::Unavailable { abi: Some(abi) } => Err(InitError::NoScope(format!(
                "landlock ABI {abi} is below required ABI {}",
                crate::REQUIRED_ABI
            ))),
            crate::Backend::Unavailable { abi: None } => Err(InitError::NoScope(
                "landlock is not supported by the kernel".to_owned(),
            )),
            crate::Backend::Seatbelt => Err(InitError::NoScope(
                "landlock is required for Grade A scopes".to_owned(),
            )),
        }
    }

    /// Testable Grade A validation entrypoint (used by unit tests with injectable
    /// `/proc/locks` path and Landlock backend probe).
    pub(crate) fn init_with_probes(
        state: &Path,
        root: Option<&Path>,
        proc_locks_path: &Path,
        backend: crate::Backend,
    ) -> Result<Root, InitError> {
        let target = match root {
            Some(path) => {
                validate_root_path(path)?;
                path.to_path_buf()
            }
            None => {
                let mountinfo = fs::read_to_string("/proc/self/mountinfo").map_err(|e| {
                    InitError::NoScope(format!("cannot read /proc/self/mountinfo: {e}"))
                })?;
                let self_cg = fs::read_to_string("/proc/self/cgroup").map_err(|e| {
                    InitError::NoScope(format!("cannot read /proc/self/cgroup: {e}"))
                })?;
                default_root_from_proc(&mountinfo, &self_cg)?
            }
        };

        let dir = ensure_cgroup2_dir(&target)?;
        let canonical = fs::canonicalize(&target).unwrap_or(target);
        probe_cgroup2_controls(&dir, &canonical)?;
        check_proc_locks_readable(proc_locks_path)?;
        check_landlock(backend)?;

        let cfg = ScopeJson {
            schema: SCOPE_SCHEMA,
            root: canonical.clone(),
            grade: GRADE_A.to_owned(),
            state_root: None,
            path_env: None,
        };
        write_scope_json(state, &cfg).map_err(InitError::Io)?;

        Ok(Root {
            dir,
            path: canonical,
            grade: GRADE_A.to_owned(),
        })
    }

    impl Root {
        /// Open a run's pinned scope from `<run_dir>/scope.json`. Returns
        /// `Ok(None)` if `scope.json` does not exist.
        pub fn from_run(run_dir: &Path) -> io::Result<Option<Root>> {
            Self::from_dir(run_dir, false)
        }

        /// Open the template scope from `<state>/scope.json`. Returns
        /// `Ok(None)` if `<state>` or `scope.json` does not exist.
        pub fn from_template(state: &Path) -> io::Result<Option<Root>> {
            Self::from_dir(state, true)
        }

        fn from_dir(dir: &Path, allow_missing_dir: bool) -> io::Result<Option<Root>> {
            if !allow_missing_dir && !dir.exists() {
                // Distinguish missing run_dir (NotFound) from missing scope.json.
                open_base_dir(dir)?;
            }
            let Some(cfg) = read_scope_json_in(dir)? else {
                return Ok(None);
            };
            let root_fd = match open_cgroup2_dir(&cfg.root) {
                Ok(fd) => fd,
                Err(InitError::NoScope(_)) if !cfg.root.exists() => {
                    // Reboot recovery (CONTRACTS.md §4.2): recreate root on cgroup2.
                    ensure_cgroup2_dir(&cfg.root).map_err(io::Error::from)?
                }
                Err(e) => return Err(io::Error::from(e)),
            };
            Ok(Some(Root {
                dir: root_fd,
                path: cfg.root,
                grade: cfg.grade,
            }))
        }

        /// Validate Grade A environment requirements and write `<state>/scope.json`.
        pub fn init(state: &Path, root: Option<&Path>) -> io::Result<Root> {
            Self::init_checked(state, root).map_err(io::Error::from)
        }

        /// Like [`Root::init`], returning [`InitError`] so CLI can distinguish
        /// `no_scope` (exit 78) from storage I/O failures.
        pub fn init_checked(state: &Path, root: Option<&Path>) -> Result<Root, InitError> {
            init_with_probes(state, root, Path::new("/proc/locks"), crate::probe())
        }

        pub fn path(&self) -> &Path {
            &self.path
        }

        pub fn grade(&self) -> &str {
            &self.grade
        }

        pub fn try_clone(&self) -> io::Result<Root> {
            Ok(Root {
                dir: self.dir.try_clone()?,
                path: self.path.clone(),
                grade: self.grade.clone(),
            })
        }

        /// Create (if absent) and open scope `run-<run>`.
        pub fn scope(&self, run: &str) -> io::Result<Scope> {
            validate_component(run, "run")?;
            let name = format!("run-{run}");
            match mkdirat(&self.dir, name.as_str(), Mode::from_raw_mode(0o755)) {
                Ok(()) | Err(rustix::io::Errno::EXIST) => {}
                Err(errno) => return Err(errno.into()),
            }
            let dir = openat(&self.dir, name.as_str(), DIR_FLAGS, Mode::empty())?;
            if !is_cgroup2_fd(&dir)? {
                return Err(io::Error::new(
                    io::ErrorKind::Unsupported,
                    "scope is not on cgroup v2",
                ));
            }
            Ok(Scope {
                dir,
                parent: self.dir.try_clone()?,
                name,
                run: run.to_owned(),
            })
        }

        /// Open an existing scope `run-<run>` without creating it.
        pub fn open_scope(&self, run: &str) -> io::Result<Option<Scope>> {
            validate_component(run, "run")?;
            let name = format!("run-{run}");
            let dir = match openat(&self.dir, name.as_str(), DIR_FLAGS, Mode::empty()) {
                Ok(fd) => fd,
                Err(rustix::io::Errno::NOENT) => return Ok(None),
                Err(errno) => return Err(errno.into()),
            };
            if !is_cgroup2_fd(&dir)? {
                return Err(io::Error::new(
                    io::ErrorKind::Unsupported,
                    "scope is not on cgroup v2",
                ));
            }
            Ok(Some(Scope {
                dir,
                parent: self.dir.try_clone()?,
                name,
                run: run.to_owned(),
            }))
        }

        /// List active run IDs (`run-<run>` subdirectories under this root).
        pub fn scopes(&self) -> io::Result<Vec<String>> {
            let dirs = list_child_dirs(&self.dir)?;
            Ok(dirs
                .into_iter()
                .filter_map(|d| d.strip_prefix("run-").map(str::to_owned))
                .filter(|r| !r.is_empty())
                .collect())
        }

        /// Create (if absent) and open a start scope (`start-<prefix12>`, CONTRACTS.md §4.6).
        pub fn start_scope(&self, request_id: &str) -> io::Result<Leaf> {
            let prefix = start_scope_name(request_id)?;
            match mkdirat(&self.dir, prefix.as_str(), Mode::from_raw_mode(0o755)) {
                Ok(()) | Err(rustix::io::Errno::EXIST) => {}
                Err(errno) => return Err(errno.into()),
            }
            let dir = openat(&self.dir, prefix.as_str(), DIR_FLAGS, Mode::empty())?;
            if !is_cgroup2_fd(&dir)? {
                return Err(io::Error::new(
                    io::ErrorKind::Unsupported,
                    "start scope is not on cgroup v2",
                ));
            }
            Ok(Leaf {
                dir,
                parent: self.dir.try_clone()?,
                name: prefix,
            })
        }

        /// Open an existing start scope (`start-<prefix12>`) without creating it.
        pub fn open_start_scope(&self, request_id: &str) -> io::Result<Option<Leaf>> {
            let prefix = start_scope_name(request_id)?;
            let dir = match openat(&self.dir, prefix.as_str(), DIR_FLAGS, Mode::empty()) {
                Ok(fd) => fd,
                Err(rustix::io::Errno::NOENT) => return Ok(None),
                Err(errno) => return Err(errno.into()),
            };
            Ok(Some(Leaf {
                dir,
                parent: self.dir.try_clone()?,
                name: prefix,
            }))
        }

        /// List `start-<id>` subdirectories under this root.
        pub fn start_scopes(&self) -> io::Result<Vec<String>> {
            let dirs = list_child_dirs(&self.dir)?;
            Ok(dirs
                .into_iter()
                .filter(|d| d.starts_with("start-"))
                .collect())
        }
    }

    fn start_scope_name(request_id: &str) -> io::Result<String> {
        validate_component(request_id, "request_id")?;
        let prefix: String = request_id.chars().take(12).collect();
        validate_component(&prefix, "start_scope")?;
        Ok(format!("start-{prefix}"))
    }

    impl Scope {
        pub fn run(&self) -> &str {
            &self.run
        }

        pub fn try_clone(&self) -> io::Result<Scope> {
            Ok(Scope {
                dir: self.dir.try_clone()?,
                parent: self.parent.try_clone()?,
                name: self.name.clone(),
                run: self.run.clone(),
            })
        }

        /// Create (if absent) and open leaf `<scope>/<name>`.
        pub fn leaf(&self, name: &str) -> io::Result<Leaf> {
            validate_component(name, "leaf")?;
            match mkdirat(&self.dir, name, Mode::from_raw_mode(0o755)) {
                Ok(()) | Err(rustix::io::Errno::EXIST) => {}
                Err(errno) => return Err(errno.into()),
            }
            let dir = openat(&self.dir, name, DIR_FLAGS, Mode::empty())?;
            if !is_cgroup2_fd(&dir)? {
                return Err(io::Error::new(
                    io::ErrorKind::Unsupported,
                    "leaf is not on cgroup v2",
                ));
            }
            Ok(Leaf {
                dir,
                parent: self.dir.try_clone()?,
                name: name.to_owned(),
            })
        }

        /// Open an existing leaf `<scope>/<name>` without creating it.
        pub fn open_leaf(&self, name: &str) -> io::Result<Option<Leaf>> {
            validate_component(name, "leaf")?;
            let dir = match openat(&self.dir, name, DIR_FLAGS, Mode::empty()) {
                Ok(fd) => fd,
                Err(rustix::io::Errno::NOENT) => return Ok(None),
                Err(errno) => return Err(errno.into()),
            };
            Ok(Some(Leaf {
                dir,
                parent: self.dir.try_clone()?,
                name: name.to_owned(),
            }))
        }

        /// Open handles to every child leaf directory under this scope.
        pub fn leaves(&self) -> io::Result<Vec<Leaf>> {
            let names = list_child_dirs(&self.dir)?;
            let mut out = Vec::with_capacity(names.len());
            for name in names {
                match openat(&self.dir, name.as_str(), DIR_FLAGS, Mode::empty()) {
                    Ok(dir) => out.push(Leaf {
                        dir,
                        parent: self.dir.try_clone()?,
                        name,
                    }),
                    Err(rustix::io::Errno::NOENT) => continue,
                    Err(errno) => return Err(errno.into()),
                }
            }
            Ok(out)
        }

        /// Direct PIDs in `<scope>/cgroup.procs`. Note: workers live in leaf
        /// cgroups, so use [`Scope::populated`] to test whether the scope subtree
        /// is empty.
        pub fn members(&self) -> io::Result<Vec<u32>> {
            members_at(&self.dir)
        }

        /// Whether any live process exists in this scope or any descendant leaf
        /// (`<scope>/cgroup.events` `populated 1`).
        pub fn populated(&self) -> io::Result<bool> {
            populated_at(&self.dir)
        }

        /// Write `1` to `<scope>/cgroup.freeze` without waiting (even when empty).
        pub fn freeze_nowait(&self) -> io::Result<()> {
            write_at(&self.dir, c"cgroup.freeze", b"1")
        }

        /// Poll `<scope>/cgroup.events` (`frozen 1`) every 10 ms until `deadline`.
        pub fn wait_frozen(&self, deadline: Instant) -> io::Result<bool> {
            loop {
                if events_frozen_at(&self.dir)? {
                    return Ok(true);
                }
                let now = Instant::now();
                if now >= deadline {
                    return Ok(false);
                }
                let sleep_for = POLL_INTERVAL.min(deadline.saturating_duration_since(now));
                if !sleep_for.is_zero() {
                    std::thread::sleep(sleep_for);
                }
            }
        }

        /// Write `0` to `<scope>/cgroup.freeze`.
        pub fn thaw(&self) -> io::Result<()> {
            write_at(&self.dir, c"cgroup.freeze", b"0")
        }

        /// Whether `<scope>/cgroup.freeze` is set to `1`.
        pub fn frozen(&self) -> io::Result<bool> {
            read_small_at(&self.dir, c"cgroup.freeze", |text| match text.trim() {
                "1" => Ok(true),
                "0" => Ok(false),
                other => Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("unexpected cgroup.freeze value: {other:?}"),
                )),
            })
        }

        /// Kill all processes in this scope subtree (`cgroup.kill = 1`),
        /// polling `populated()` until `deadline` and re-writing `1` once at
        /// half remaining time if still populated.
        pub fn kill(&self, deadline: Instant) -> io::Result<bool> {
            kill_dirfd(&self.dir, deadline)
        }

        /// Confirm `populated() == false`, remove empty leaves first (keeping
        /// any returning `EBUSY`), then `rmdir` this scope. Returns `true` if
        /// the scope directory was removed (or already gone).
        pub fn remove(&self) -> io::Result<bool> {
            match self.populated() {
                Ok(true) => return Ok(false),
                Ok(false) => {}
                Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(true),
                Err(e) => return Err(e),
            }
            for leaf in self.leaves()? {
                let _ = leaf.remove()?;
            }
            match unlinkat(&self.parent, self.name.as_str(), AtFlags::REMOVEDIR) {
                Ok(()) | Err(rustix::io::Errno::NOENT) => Ok(true),
                Err(rustix::io::Errno::BUSY | rustix::io::Errno::NOTEMPTY) => Ok(false),
                Err(errno) => Err(errno.into()),
            }
        }
    }

    impl Leaf {
        pub fn name(&self) -> &str {
            &self.name
        }

        pub fn try_clone(&self) -> io::Result<Leaf> {
            Ok(Leaf {
                dir: self.dir.try_clone()?,
                parent: self.parent.try_clone()?,
                name: self.name.clone(),
            })
        }

        /// Join the calling process to this leaf by writing `"0"` to
        /// `cgroup.procs`. Async-signal-safe (zero heap allocation, pure
        /// syscalls) so it is safe to call inside `pre_exec`.
        pub fn join_self(&self) -> io::Result<()> {
            let fd = openat(
                &self.dir,
                c"cgroup.procs",
                OFlags::WRONLY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
                Mode::empty(),
            )?;
            loop {
                match rustix::io::write(&fd, b"0") {
                    Ok(1) => return Ok(()),
                    Ok(_) => {
                        return Err(io::Error::new(
                            io::ErrorKind::WriteZero,
                            "short write to cgroup.procs",
                        ));
                    }
                    Err(rustix::io::Errno::INTR) => continue,
                    Err(errno) => return Err(errno.into()),
                }
            }
        }

        pub fn members(&self) -> io::Result<Vec<u32>> {
            members_at(&self.dir)
        }

        pub fn populated(&self) -> io::Result<bool> {
            populated_at(&self.dir)
        }

        pub fn kill(&self, deadline: Instant) -> io::Result<bool> {
            kill_dirfd(&self.dir, deadline)
        }

        pub fn remove(&self) -> io::Result<bool> {
            match populated_at(&self.dir) {
                Ok(true) => return Ok(false),
                Ok(false) => {}
                Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(true),
                Err(e) => return Err(e),
            }
            match unlinkat(&self.parent, self.name.as_str(), AtFlags::REMOVEDIR) {
                Ok(()) | Err(rustix::io::Errno::NOENT) => Ok(true),
                Err(rustix::io::Errno::BUSY | rustix::io::Errno::NOTEMPTY) => Ok(false),
                Err(errno) => Err(errno.into()),
            }
        }
    }

    fn root_cgroup_rel_from(root_path: &Path, mountinfo: &str) -> Option<String> {
        let mounts = parse_mountinfo(mountinfo);
        let best = mounts
            .iter()
            .filter(|m| root_path == m.mount_point || root_path.starts_with(&m.mount_point))
            .max_by_key(|m| m.mount_point.as_os_str().len())?;
        let rel = root_path.strip_prefix(&best.mount_point).ok()?;
        let mr = best.mount_root.trim_end_matches('/');
        let rel_str = rel.to_string_lossy();
        let rel_trimmed = rel_str.trim_matches('/');
        if rel_trimmed.is_empty() {
            Some(if mr.is_empty() {
                "/".to_owned()
            } else {
                mr.to_owned()
            })
        } else if mr.is_empty() {
            Some(format!("/{rel_trimmed}"))
        } else {
            Some(format!("{mr}/{rel_trimmed}"))
        }
    }

    /// Relative path of `proc_cgroup` beneath `root`, e.g. `run-<id>/worker-1`
    /// or `start-<id>`.
    pub(crate) fn relative_under_root(
        root_path: &Path,
        mountinfo: &str,
        proc_cgroup: &str,
    ) -> Option<String> {
        let self_cg = parse_self_cgroup_v2(proc_cgroup)?;
        let self_cg = self_cg.strip_suffix(" (deleted)").unwrap_or(&self_cg);
        let root_cg = root_cgroup_rel_from(root_path, mountinfo)?;
        let suffix = if root_cg == "/" {
            self_cg.strip_prefix('/')?
        } else {
            self_cg
                .strip_prefix(&root_cg)
                .and_then(|rest| rest.strip_prefix('/'))?
        };
        if suffix.is_empty() {
            None
        } else {
            Some(suffix.to_owned())
        }
    }

    fn parse_run_leaf(rel: &str) -> Option<(String, String)> {
        let mut parts = rel.split('/');
        let first = parts.next()?;
        let second = parts.next()?;
        let run = first.strip_prefix("run-")?;
        if run.is_empty() || second.is_empty() {
            return None;
        }
        Some((run.to_owned(), second.to_owned()))
    }

    /// Return `(run, leaf)` if the calling process's `/proc/self/cgroup` is inside
    /// `<root>/run-<run>/<leaf>`.
    pub fn self_leaf(root: &Root) -> io::Result<Option<(String, String)>> {
        let mountinfo = fs::read_to_string("/proc/self/mountinfo")?;
        let proc_cg = fs::read_to_string("/proc/self/cgroup")?;
        Ok(relative_under_root(&root.path, &mountinfo, &proc_cg)
            .and_then(|rel| parse_run_leaf(&rel)))
    }

    /// Return the relative path under `root` (`run-.../...`, `role-.../...`,
    /// `start-...`) if the calling process's `/proc/self/cgroup` is inside `root`.
    pub fn self_scope_rel(root: &Root) -> io::Result<Option<String>> {
        let mountinfo = fs::read_to_string("/proc/self/mountinfo")?;
        let proc_cg = fs::read_to_string("/proc/self/cgroup")?;
        Ok(relative_under_root(&root.path, &mountinfo, &proc_cg))
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn mountinfo_and_default_root_parsing() {
            let mi = "35 29 0:30 / /sys/fs/cgroup rw,nosuid,nodev,noexec,relatime shared:8 - cgroup2 cgroup2 rw,nsdelegate\n";
            assert_eq!(
                default_root_from_proc(mi, "0::/user.slice/user-501.slice/session-4.scope")
                    .unwrap(),
                PathBuf::from("/sys/fs/cgroup/user.slice/user-501.slice/afdesk")
            );
            assert_eq!(
                default_root_from_proc(mi, "0::/").unwrap(),
                PathBuf::from("/sys/fs/cgroup/afdesk")
            );
            assert!(
                default_root_from_proc("35 29 0:1 / /proc rw - proc proc rw\n", "0::/").is_err()
            );
        }

        #[test]
        fn relative_and_self_leaf_parsing() {
            let mi = "35 29 0:30 / /sys/fs/cgroup rw - cgroup2 cgroup2 rw\n\
                      99 29 0:30 / /tmp/alias\\040cg rw - cgroup2 cgroup2 rw\n";
            let root = Path::new("/sys/fs/cgroup/afdesk-dev/afdesk");
            let rel = relative_under_root(root, mi, "0::/afdesk-dev/afdesk/run-0192f3a4/worker-1")
                .unwrap();
            assert_eq!(
                parse_run_leaf(&rel),
                Some(("0192f3a4".to_owned(), "worker-1".to_owned()))
            );
            // Nested sub-cgroup inside a leaf still identifies the leaf.
            let nested =
                relative_under_root(root, mi, "0::/afdesk-dev/afdesk/run-0192f3a4/worker-1/sub")
                    .unwrap();
            assert_eq!(
                parse_run_leaf(&nested),
                Some(("0192f3a4".to_owned(), "worker-1".to_owned()))
            );
            // Sibling prefix must NOT match!
            assert_eq!(
                relative_under_root(
                    root,
                    mi,
                    "0::/afdesk-dev/afdesk-other/run-0192f3a4/worker-1"
                ),
                None
            );
            // Start scope is under root, but not a run leaf.
            let start_rel =
                relative_under_root(root, mi, "0::/afdesk-dev/afdesk/start-0192f3a4abcd").unwrap();
            assert_eq!(start_rel, "start-0192f3a4abcd");
            assert_eq!(parse_run_leaf(&start_rel), None);
        }

        #[test]
        fn cgroup_events_parsing_is_strict() {
            assert!(!parse_cgroup_event("populated 0\nfrozen 0\n", "populated").unwrap());
            assert!(parse_cgroup_event("populated 1\nfrozen 0\n", "populated").unwrap());
            assert!(parse_cgroup_event("populated 0\nfrozen 1\n", "frozen").unwrap());
            assert!(parse_cgroup_event("frozen 0\n", "populated").is_err());
            assert!(parse_cgroup_event("populated maybe\n", "populated").is_err());
        }

        #[test]
        fn init_fails_cleanly_when_landlock_or_proc_locks_or_cgroup2_missing() {
            let tmp = std::env::temp_dir().join(format!("af-k1-unit-{}", std::process::id()));
            let _ = fs::remove_dir_all(&tmp);
            fs::create_dir_all(&tmp).unwrap();
            let state = tmp.join("state");

            // Non-cgroup2 root fails cleanly with NoScope.
            let non_cg = tmp.join("not-cg");
            fs::create_dir_all(&non_cg).unwrap();
            let err = init_with_probes(
                &state,
                Some(&non_cg),
                Path::new("/proc/locks"),
                crate::Backend::Landlock { abi: 4 },
            )
            .unwrap_err();
            assert!(matches!(err, InitError::NoScope(_)), "{err:?}");
            assert!(!state.join("scope.json").exists());

            // Missing /proc/locks and unavailable Landlock checks return NoScope.
            assert!(matches!(
                check_proc_locks_readable(&tmp.join("missing-locks")),
                Err(InitError::NoScope(_))
            ));
            assert!(matches!(
                check_landlock(crate::Backend::Unavailable { abi: Some(2) }),
                Err(InitError::NoScope(_))
            ));
            assert!(matches!(
                check_landlock(crate::Backend::Unavailable { abi: None }),
                Err(InitError::NoScope(_))
            ));

            let _ = fs::remove_dir_all(&tmp);
        }
    }
}

#[cfg(not(target_os = "linux"))]
mod stub {
    use std::io;
    use std::path::{Path, PathBuf};
    use std::time::Instant;

    use super::{InitError, ScopeJson};

    #[derive(Debug)]
    pub struct Root {
        path: PathBuf,
        grade: String,
    }

    #[derive(Debug)]
    pub struct Scope {
        run: String,
    }

    #[derive(Debug)]
    pub struct Leaf {
        name: String,
    }

    fn unsupported<T>() -> io::Result<T> {
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "cgroups v2 are only supported on Linux",
        ))
    }

    pub fn read_scope_json(_dir: &Path) -> io::Result<Option<ScopeJson>> {
        Ok(None)
    }

    impl Root {
        pub fn from_run(_run_dir: &Path) -> io::Result<Option<Root>> {
            Ok(None)
        }

        pub fn from_template(_state: &Path) -> io::Result<Option<Root>> {
            Ok(None)
        }

        pub fn init(state: &Path, root: Option<&Path>) -> io::Result<Root> {
            Self::init_checked(state, root).map_err(io::Error::from)
        }

        pub fn init_checked(_state: &Path, _root: Option<&Path>) -> Result<Root, InitError> {
            Err(InitError::NoScope(
                "cgroups v2 are only supported on Linux".to_owned(),
            ))
        }

        pub fn path(&self) -> &Path {
            &self.path
        }

        pub fn grade(&self) -> &str {
            &self.grade
        }

        pub fn try_clone(&self) -> io::Result<Root> {
            Ok(Root {
                path: self.path.clone(),
                grade: self.grade.clone(),
            })
        }

        pub fn scope(&self, _run: &str) -> io::Result<Scope> {
            unsupported()
        }

        pub fn open_scope(&self, _run: &str) -> io::Result<Option<Scope>> {
            unsupported()
        }

        pub fn scopes(&self) -> io::Result<Vec<String>> {
            unsupported()
        }

        pub fn start_scope(&self, _request_id: &str) -> io::Result<Leaf> {
            unsupported()
        }

        pub fn open_start_scope(&self, _request_id: &str) -> io::Result<Option<Leaf>> {
            unsupported()
        }

        pub fn start_scopes(&self) -> io::Result<Vec<String>> {
            unsupported()
        }
    }

    impl Scope {
        pub fn run(&self) -> &str {
            &self.run
        }

        pub fn try_clone(&self) -> io::Result<Scope> {
            Ok(Scope {
                run: self.run.clone(),
            })
        }

        pub fn leaf(&self, _name: &str) -> io::Result<Leaf> {
            unsupported()
        }

        pub fn open_leaf(&self, _name: &str) -> io::Result<Option<Leaf>> {
            unsupported()
        }

        pub fn leaves(&self) -> io::Result<Vec<Leaf>> {
            unsupported()
        }

        pub fn members(&self) -> io::Result<Vec<u32>> {
            unsupported()
        }

        pub fn populated(&self) -> io::Result<bool> {
            unsupported()
        }

        pub fn freeze_nowait(&self) -> io::Result<()> {
            unsupported()
        }

        pub fn wait_frozen(&self, _deadline: Instant) -> io::Result<bool> {
            unsupported()
        }

        pub fn thaw(&self) -> io::Result<()> {
            unsupported()
        }

        pub fn frozen(&self) -> io::Result<bool> {
            unsupported()
        }

        pub fn kill(&self, _deadline: Instant) -> io::Result<bool> {
            unsupported()
        }

        pub fn remove(&self) -> io::Result<bool> {
            unsupported()
        }
    }

    impl Leaf {
        pub fn name(&self) -> &str {
            &self.name
        }

        pub fn try_clone(&self) -> io::Result<Leaf> {
            Ok(Leaf {
                name: self.name.clone(),
            })
        }

        pub fn join_self(&self) -> io::Result<()> {
            unsupported()
        }

        pub fn members(&self) -> io::Result<Vec<u32>> {
            unsupported()
        }

        pub fn populated(&self) -> io::Result<bool> {
            unsupported()
        }

        pub fn kill(&self, _deadline: Instant) -> io::Result<bool> {
            unsupported()
        }

        pub fn remove(&self) -> io::Result<bool> {
            unsupported()
        }
    }

    pub fn self_leaf(_root: &Root) -> io::Result<Option<(String, String)>> {
        Ok(None)
    }

    pub fn self_scope_rel(_root: &Root) -> io::Result<Option<String>> {
        Ok(None)
    }
}

#[cfg(target_os = "linux")]
pub use linux::{Leaf, Root, Scope, read_scope_json, self_leaf, self_scope_rel};
#[cfg(not(target_os = "linux"))]
pub use stub::{Leaf, Root, Scope, read_scope_json, self_leaf, self_scope_rel};
