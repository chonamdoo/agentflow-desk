//! Cgroup v2 execution scopes and leaves (CONTRACTS.md §4.1–§4.3, M0 K1).
//!
//! All cgroup filesystem operations are relative to an open directory fd
//! (`OwnedFd`) via `openat` / `mkdirat` / `unlinkat` without following
//! symlinks. Processes enter a leaf only by calling [`Leaf::join_self`], which
//! writes `"0"` to `cgroup.procs` using async-signal-safe, zero-allocation
//! syscalls; there is intentionally no API accepting an arbitrary PID for
//! `cgroup.procs`.

use std::fmt;
use std::fs::File;
use std::io::{self, Read};
use std::os::fd::OwnedFd;
use std::path::{Component, Path, PathBuf};

use rustix::fs::{FileType, Mode, OFlags, fstat, open, openat};
use serde::{Deserialize, Serialize};

/// Schema version of `scope.json` (CONTRACTS.md §4.2).
pub const SCOPE_SCHEMA: u32 = 1;

/// Execution scope grade (M0 supports Grade A only; CONTRACTS.md §4.1).
pub const GRADE_A: &str = "A";
pub const GRADE_C: &str = "C";
pub const GRADE_D: &str = "D";

/// Parsed representation of `<state>/scope.json` and `<run_dir>/scope.json`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScopeJson {
    pub schema: u32,
    pub root: PathBuf,
    pub grade: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub delegated: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state_root: Option<PathBuf>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path_env: Option<String>,
}

/// Failure during [`Root::init_checked`] or [`Root::ensure_from_run`],
/// separating missing Grade A prerequisites (`NoScope`, CLI exit 78) from
/// storage I/O errors.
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

const DIR_BASE_FLAGS: OFlags = OFlags::RDONLY
    .union(OFlags::DIRECTORY)
    .union(OFlags::CLOEXEC);

const DIR_NOFOLLOW_FLAGS: OFlags = DIR_BASE_FLAGS.union(OFlags::NOFOLLOW);

/// Normalize an absolute path into its normal components, rejecting relative
/// paths, `..`, or platform prefixes. Strips trailing `/` and `.` components
/// so callers cannot bypass final-component `O_NOFOLLOW` (Linux `path_resolution(7)`).
fn split_abs_normal_components(path: &Path) -> io::Result<Vec<std::ffi::OsString>> {
    if !path.is_absolute() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("path must be absolute: {}", path.display()),
        ));
    }
    let mut normals = Vec::new();
    for comp in path.components() {
        match comp {
            Component::RootDir | Component::CurDir => continue,
            Component::Normal(name) => normals.push(name.to_os_string()),
            Component::ParentDir | Component::Prefix(_) => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    format!("unsafe path component in {}", path.display()),
                ));
            }
        }
    }
    Ok(normals)
}

/// Open an existing directory allowing normal resolution on ancestral base
/// components (e.g. `/home -> /var/home`, `/var -> /private/var`, matching
/// `store.rs`) while strictly enforcing `O_NOFOLLOW` on the final component
/// via `openat(parent, final_name, O_NOFOLLOW)` — immune to trailing `/` or `/.`.
fn open_dir_nofollow(path: &Path) -> io::Result<OwnedFd> {
    let mut normals = split_abs_normal_components(path)?;
    let Some(final_name) = normals.pop() else {
        return open(c"/", DIR_NOFOLLOW_FLAGS, Mode::empty()).map_err(io::Error::from);
    };
    let mut parent_path = PathBuf::from("/");
    for part in normals {
        parent_path.push(part);
    }
    let parent_fd = open(&parent_path, DIR_BASE_FLAGS, Mode::empty())?;
    openat(
        &parent_fd,
        final_name.as_os_str(),
        DIR_NOFOLLOW_FLAGS,
        Mode::empty(),
    )
    .map_err(io::Error::from)
}

#[cfg(target_os = "linux")]
fn open_base_dir(path: &Path) -> io::Result<OwnedFd> {
    open(path, DIR_BASE_FLAGS, Mode::empty()).map_err(io::Error::from)
}

fn validate_abs_no_parent(path: &Path, label: &str) -> io::Result<()> {
    if !path.is_absolute() || path.components().any(|c| c == Component::ParentDir) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("invalid {label} path in scope.json: {}", path.display()),
        ));
    }
    Ok(())
}

/// Read and validate `<dir>/scope.json` without creating cgroup directories.
/// Works identically on all Unix targets so non-Linux platforms fail closed on
/// corrupt or unsupported `scope.json` files rather than returning `Ok(None)`.
pub(crate) fn read_scope_json_validated(
    dir: &Path,
    allow_missing_dir: bool,
    require_state_root: bool,
) -> io::Result<Option<ScopeJson>> {
    let dir_fd = match open_dir_nofollow(dir) {
        Ok(fd) => fd,
        Err(e) if allow_missing_dir && e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
    };
    read_scope_json_in_dir(&dir_fd, require_state_root)
}

pub fn read_scope_json_in_dir(
    dir_fd: &OwnedFd,
    require_state_root: bool,
) -> io::Result<Option<ScopeJson>> {
    let fd = match openat(
        dir_fd,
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
    File::from(fd).take(1 << 20).read_to_end(&mut bytes)?;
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
    if cfg.grade != GRADE_A && cfg.grade != GRADE_C && cfg.grade != GRADE_D {
        return Err(io::Error::new(
            io::ErrorKind::Unsupported,
            format!("unsupported scope grade {:?}", cfg.grade),
        ));
    }
    validate_abs_no_parent(&cfg.root, "root")?;
    if let Some(sr) = &cfg.state_root {
        validate_abs_no_parent(sr, "state_root")?;
    } else if require_state_root {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "run scope.json missing required 'state_root' field",
        ));
    }
    Ok(Some(cfg))
}

/// Read and validate `<dir>/scope.json` without creating cgroup directories.
pub fn read_scope_json(dir: &Path) -> io::Result<Option<ScopeJson>> {
    read_scope_json_validated(dir, true, false)
}

/// Parse `role-<pm|orchestrator>-<project>` directory name into `(role, project)`.
pub fn parse_role_scope_name(name: &str) -> Option<(&str, &str)> {
    let rest = name.strip_prefix("role-")?;
    let (role, project) = if let Some(p) = rest.strip_prefix("pm-") {
        ("pm", p)
    } else {
        let p = rest.strip_prefix("orchestrator-")?;
        ("orchestrator", p)
    };
    if project.is_empty()
        || !project
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    {
        return None;
    }
    Some((role, project))
}

#[cfg(target_os = "linux")]
mod linux {
    use std::ffi::CStr;
    use std::fs::{self, File};
    use std::io::{self, Read, Write};
    use std::os::fd::{AsRawFd, OwnedFd};
    use std::path::{Component, Path, PathBuf};
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::{Duration, Instant};

    use rustix::fs::{
        AtFlags, Dir, FileType, Mode, OFlags, fstat, fstatfs, fsync, lstat, mkdirat, open, openat,
        renameat, statat, unlinkat,
    };
    use rustix::process::{PidfdFlags, getpid, pidfd_open};

    use super::{
        DIR_NOFOLLOW_FLAGS, GRADE_A, GRADE_C, InitError, SCOPE_SCHEMA, ScopeJson, open_base_dir,
        open_dir_nofollow, parse_role_scope_name, read_scope_json_validated,
        split_abs_normal_components, validate_abs_no_parent,
    };

    const CGROUP2_SUPER_MAGIC: u64 = 0x6367_7270;
    const POLL_INTERVAL: Duration = Duration::from_millis(10);

    static SEQ: AtomicU64 = AtomicU64::new(0);

    /// Open handle to the cgroup v2 scope root directory (`scope.json`'s `root`).
    #[derive(Debug)]
    pub struct Root {
        dir: OwnedFd,
        path: PathBuf,
        mnt_id: u64,
        grade: String,
    }

    /// Open handle to a run scope (`<root>/run-<run>`).
    #[derive(Debug)]
    pub struct Scope {
        dir: OwnedFd,
        parent: OwnedFd,
        path: PathBuf,
        mnt_id: u64,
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
        mount_id: u64,
        mount_root: String,
        mount_point: PathBuf,
    }

    /// Tracks newly created cgroup directories `(parent_fd, name, st_dev, st_ino)`
    /// so a failed `init`/`ensure_from_run` rolls back only directories it created.
    /// When `published_guard` is set, `Drop` verifies `scope.json` was not
    /// concurrently published pointing to the same root by another caller.
    struct CreatedDirs {
        entries: Vec<(OwnedFd, String, u64, u64)>,
        published_guard: Option<(PathBuf, PathBuf)>,
    }

    impl CreatedDirs {
        fn new() -> Self {
            Self {
                entries: Vec::new(),
                published_guard: None,
            }
        }

        fn guard_against_published(&mut self, scope_dir: PathBuf, canonical_root: PathBuf) {
            self.published_guard = Some((scope_dir, canonical_root));
        }

        fn push(&mut self, parent: &OwnedFd, name: String, child: &OwnedFd) -> io::Result<()> {
            let st = fstat(child)?;
            let cloned_parent = parent.try_clone()?;
            self.entries
                .push((cloned_parent, name, st.st_dev, st.st_ino));
            Ok(())
        }

        fn disarm(&mut self) {
            self.entries.clear();
            self.published_guard = None;
        }
    }

    impl Drop for CreatedDirs {
        fn drop(&mut self) {
            if self.entries.is_empty() {
                return;
            }
            if let Some((scope_dir, canonical_root)) = &self.published_guard
                && read_scope_json_validated(scope_dir, true, false)
                    .ok()
                    .flatten()
                    .is_some_and(|cfg| cfg.root == *canonical_root)
            {
                self.entries.clear();
                return;
            }
            for (parent, name, st_dev, st_ino) in self.entries.drain(..).rev() {
                if same_dir_entry_ids(&parent, name.as_str(), st_dev, st_ino)
                    .ok()
                    .flatten()
                    == Some(true)
                {
                    let _ = unlinkat(&parent, name.as_str(), AtFlags::REMOVEDIR);
                }
            }
        }
    }

    fn is_cgroup_removed_err(e: &io::Error) -> bool {
        e.kind() == io::ErrorKind::NotFound || e.raw_os_error() == Some(libc::ENODEV)
    }

    fn is_removed_errno(errno: rustix::io::Errno) -> bool {
        matches!(errno, rustix::io::Errno::NOENT | rustix::io::Errno::NODEV)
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

    /// Resolve the kernel path of an open directory fd via `/proc/self/fd/<N>`,
    /// returning `NotFound` if the directory itself has been unlinked.
    ///
    /// Checks `fstat(fd).st_nlink == 0` first, and on kernfs (where `st_nlink`
    /// stays `2` after `rmdir`) disambiguates a trailing `" (deleted)"` suffix
    /// by checking whether `lstat(link)` resolves to the exact same `(dev, ino)`
    /// — so a real directory literally named `"... (deleted)"` is NOT falsely
    /// classified as deleted.
    fn fd_kernel_path(fd: &OwnedFd) -> io::Result<PathBuf> {
        let st = match fstat(fd) {
            Ok(st) => st,
            Err(errno) if is_removed_errno(errno) => {
                return Err(io::Error::new(
                    io::ErrorKind::NotFound,
                    "opened directory fd was removed",
                ));
            }
            Err(errno) => return Err(errno.into()),
        };
        if st.st_nlink == 0 {
            return Err(io::Error::new(
                io::ErrorKind::NotFound,
                "opened directory fd has nlink=0 (deleted)",
            ));
        }
        let link = fs::read_link(format!("/proc/self/fd/{}", fd.as_raw_fd()))?;
        let text = link.to_string_lossy();
        if text.ends_with(" (deleted)") {
            match lstat(&link) {
                Ok(path_st) if path_st.st_dev == st.st_dev && path_st.st_ino == st.st_ino => {}
                Ok(_) => {
                    return Err(io::Error::new(
                        io::ErrorKind::NotFound,
                        format!("opened directory fd was deleted: {text}"),
                    ));
                }
                Err(errno) if is_removed_errno(errno) => {
                    return Err(io::Error::new(
                        io::ErrorKind::NotFound,
                        format!("opened directory fd was deleted: {text}"),
                    ));
                }
                Err(errno) => return Err(errno.into()),
            }
        }
        if !link.is_absolute() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("non-absolute /proc/self/fd target: {}", link.display()),
            ));
        }
        Ok(link)
    }

    /// Return `Ok(true)` ONLY when the directory referenced by `fd` itself is
    /// confirmed unlinked/removed (`st_nlink == 0`, or `/proc/self/fd` has
    /// `" (deleted)"` and `lstat` specifically returns `ENOENT`/`ENODEV` or a
    /// different `(dev, ino)`). Propagates `EACCES`/`EPERM`/missing-`/proc`
    /// errors instead of conflating them with deletion.
    fn is_dir_gone(fd: &OwnedFd) -> io::Result<bool> {
        let st = match fstat(fd) {
            Ok(st) => st,
            Err(errno) if is_removed_errno(errno) => return Ok(true),
            Err(errno) => return Err(errno.into()),
        };
        if st.st_nlink == 0 {
            return Ok(true);
        }
        let link = fs::read_link(format!("/proc/self/fd/{}", fd.as_raw_fd()))?;
        let text = link.to_string_lossy();
        if !text.ends_with(" (deleted)") {
            return Ok(false);
        }
        match lstat(&link) {
            Ok(path_st) => Ok(path_st.st_dev != st.st_dev || path_st.st_ino != st.st_ino),
            Err(errno) if is_removed_errno(errno) => Ok(true),
            Err(errno) => Err(errno.into()),
        }
    }

    fn fd_mount_id(fd: &OwnedFd) -> io::Result<u64> {
        let info = fs::read_to_string(format!("/proc/self/fdinfo/{}", fd.as_raw_fd()))?;
        for line in info.lines() {
            if let Some(rest) = line.strip_prefix("mnt_id:") {
                return rest.trim().parse::<u64>().map_err(|e| {
                    io::Error::new(
                        io::ErrorKind::InvalidData,
                        format!("invalid mnt_id in fdinfo: {e}"),
                    )
                });
            }
        }
        Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "mnt_id not found in /proc/self/fdinfo",
        ))
    }

    /// Open an existing cgroup2 directory without creating anything, verifying
    /// `CGROUP2_SUPER_MAGIC`, kernel path equality with `expected`, and `mnt_id`.
    /// Preserves `ErrorKind::NotFound` when the directory does not exist.
    fn open_verified_cgroup2_root(expected: &Path) -> io::Result<(OwnedFd, PathBuf, u64)> {
        if !expected.is_absolute() || expected.components().any(|c| c == Component::ParentDir) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("invalid cgroup2 root path: {}", expected.display()),
            ));
        }
        let fd = open_dir_nofollow(expected)?;
        if !is_cgroup2_fd(&fd)? {
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                format!("{} is not on a cgroup v2 filesystem", expected.display()),
            ));
        }
        let actual = fd_kernel_path(&fd)?;
        if actual != expected {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!(
                    "opened cgroup2 root {} resolved to unexpected path {}",
                    expected.display(),
                    actual.display()
                ),
            ));
        }
        let mnt_id = fd_mount_id(&fd)?;
        Ok((fd, actual, mnt_id))
    }

    /// Verify a child directory opened relative to a pinned `Root` or `Scope`
    /// resides on cgroup2, on the exact same mount (`mnt_id`), and at the
    /// exact expected subtree path (`parent_path/name`).
    fn verify_child_cgroup2(
        parent_mnt_id: u64,
        parent_path: &Path,
        name: &str,
        child_fd: &OwnedFd,
    ) -> io::Result<()> {
        if !is_cgroup2_fd(child_fd)? {
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                format!("cgroup child {name:?} is not on a cgroup v2 filesystem"),
            ));
        }
        let child_mnt_id = fd_mount_id(child_fd)?;
        if child_mnt_id != parent_mnt_id {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                format!(
                    "cgroup child {name:?} is on mount {child_mnt_id}, expected pinned mount {parent_mnt_id}"
                ),
            ));
        }
        let actual = fd_kernel_path(child_fd)?;
        let expected = parent_path.join(name);
        if actual != expected {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                format!(
                    "cgroup child {name:?} resolved to {}, outside expected {}",
                    actual.display(),
                    expected.display()
                ),
            ));
        }
        Ok(())
    }

    /// Ensure `target` exists on cgroup2 without creating directories on any
    /// non-cgroup2 filesystem. Resolves existing ancestral prefix normally
    /// (enforcing `O_NOFOLLOW` on `target` itself if it already exists), proves
    /// cgroup2 + `mnt_id`, then creates missing components via `mkdirat` +
    /// `openat(O_NOFOLLOW)` + `verify_child_cgroup2`, recording newly created
    /// directories in `created` for rollback on error.
    fn ensure_cgroup2_dir(
        target: &Path,
        expected_mnt_id: Option<u64>,
    ) -> Result<(OwnedFd, PathBuf, u64, CreatedDirs), InitError> {
        validate_root_path(target)?;
        let normals = split_abs_normal_components(target).map_err(|e| {
            InitError::NoScope(format!("invalid scope root {}: {e}", target.display()))
        })?;
        let mut cur = PathBuf::from("/");
        for part in normals {
            cur.push(part);
        }
        let mut missing_rev: Vec<String> = Vec::new();
        loop {
            let open_res = if missing_rev.is_empty() {
                open_dir_nofollow(&cur)
            } else {
                open_base_dir(&cur)
            };
            match open_res {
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
                    let base_mnt_id = fd_mount_id(&fd).map_err(|e| {
                        InitError::NoScope(format!(
                            "cannot read mount id for {}: {e}",
                            cur.display()
                        ))
                    })?;
                    if let Some(expected) = expected_mnt_id
                        && base_mnt_id != expected
                    {
                        return Err(InitError::NoScope(format!(
                            "cgroup2 root {} resolved to mount {base_mnt_id}, expected caller mount {expected}",
                            cur.display()
                        )));
                    }
                    let mut cur_path = fd_kernel_path(&fd).map_err(|e| {
                        InitError::NoScope(format!(
                            "cannot resolve kernel path for {}: {e}",
                            cur.display()
                        ))
                    })?;
                    let mut parent = fd;
                    let mut created = CreatedDirs::new();
                    for comp in missing_rev.iter().rev() {
                        let mut did_create = false;
                        match mkdirat(&parent, comp.as_str(), Mode::from_raw_mode(0o755)) {
                            Ok(()) => did_create = true,
                            Err(rustix::io::Errno::EXIST) => {}
                            Err(errno) => {
                                let e: io::Error = errno.into();
                                return Err(InitError::NoScope(format!(
                                    "cannot create cgroup2 directory {} under {}: {e}",
                                    comp,
                                    target.display()
                                )));
                            }
                        }
                        let child =
                            match openat(&parent, comp.as_str(), DIR_NOFOLLOW_FLAGS, Mode::empty())
                            {
                                Ok(child_fd) => child_fd,
                                Err(errno) => {
                                    if did_create {
                                        let _ =
                                            unlinkat(&parent, comp.as_str(), AtFlags::REMOVEDIR);
                                    }
                                    let e: io::Error = errno.into();
                                    return Err(InitError::NoScope(format!(
                                        "cannot open created cgroup2 directory {}: {e}",
                                        target.display()
                                    )));
                                }
                            };
                        if let Err(e) = verify_child_cgroup2(base_mnt_id, &cur_path, comp, &child) {
                            if did_create
                                && let Ok(st) = fstat(&child)
                                && same_dir_entry_ids(&parent, comp.as_str(), st.st_dev, st.st_ino)
                                    .ok()
                                    .flatten()
                                    == Some(true)
                            {
                                let _ = unlinkat(&parent, comp.as_str(), AtFlags::REMOVEDIR);
                            }
                            return Err(InitError::NoScope(format!(
                                "created cgroup2 directory {} failed verification: {e}",
                                target.display()
                            )));
                        }
                        if did_create && let Err(e) = created.push(&parent, comp.clone(), &child) {
                            match fstat(&child) {
                                Ok(st)
                                    if same_dir_entry_ids(
                                        &parent,
                                        comp.as_str(),
                                        st.st_dev,
                                        st.st_ino,
                                    )
                                    .ok()
                                    .flatten()
                                        != Some(true) => {}
                                _ => {
                                    let _ = unlinkat(&parent, comp.as_str(), AtFlags::REMOVEDIR);
                                }
                            }
                            return Err(InitError::Io(e));
                        }
                        cur_path = cur_path.join(comp);
                        parent = child;
                    }
                    return Ok((parent, cur_path, base_mnt_id, created));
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

    /// Open or create `state` allowing standard ancestral symlinks (e.g.
    /// `/home -> /var/home`, matching `store.rs`) while enforcing `O_NOFOLLOW`
    /// on `state` itself and every newly created sub-component beneath the
    /// nearest existing ancestor, fsyncing each parent after `mkdirat` (ledger #140).
    fn ensure_state_dir(state: &Path) -> io::Result<OwnedFd> {
        let normals = split_abs_normal_components(state)?;
        let mut cur = PathBuf::from("/");
        for part in normals {
            cur.push(part);
        }
        let mut missing_rev: Vec<std::ffi::OsString> = Vec::new();
        loop {
            let open_res = if missing_rev.is_empty() {
                open_dir_nofollow(&cur)
            } else {
                open_base_dir(&cur)
            };
            match open_res {
                Ok(mut parent) => {
                    for comp in missing_rev.iter().rev() {
                        match mkdirat(&parent, comp.as_os_str(), Mode::from_raw_mode(0o700)) {
                            Ok(()) => fsync(&parent)?,
                            Err(rustix::io::Errno::EXIST) => {}
                            Err(errno) => return Err(errno.into()),
                        }
                        parent =
                            openat(&parent, comp.as_os_str(), DIR_NOFOLLOW_FLAGS, Mode::empty())?;
                    }
                    return Ok(parent);
                }
                Err(e) if e.kind() == io::ErrorKind::NotFound => {
                    let Some(name) = cur.file_name() else {
                        return Err(e);
                    };
                    missing_rev.push(name.to_os_string());
                    if !cur.pop() {
                        return Err(e);
                    }
                }
                Err(e) => return Err(e),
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

    fn split_ascii_ws(s: &str) -> impl Iterator<Item = &str> {
        s.split([' ', '\t']).filter(|part| !part.is_empty())
    }

    fn parse_mountinfo(text: &str) -> Vec<Cgroup2Mount> {
        let mut out = Vec::new();
        for line in text.split('\n') {
            let Some((left, right)) = line.split_once(" - ") else {
                continue;
            };
            let mut rparts = split_ascii_ws(right);
            if rparts.next() != Some("cgroup2") {
                continue;
            }
            let lparts: Vec<&str> = split_ascii_ws(left).collect();
            if lparts.len() < 5 {
                continue;
            }
            let Ok(mount_id) = lparts[0].parse::<u64>() else {
                continue;
            };
            out.push(Cgroup2Mount {
                mount_id,
                mount_root: unescape_mountinfo(lparts[3]),
                mount_point: PathBuf::from(unescape_mountinfo(lparts[4])),
            });
        }
        out
    }

    /// Parse the `0::` unified cgroup v2 path from `/proc/self/cgroup`.
    /// Splits strictly on `\n` (never stripping `\r` or trailing spaces).
    fn parse_self_cgroup_v2(text: &str) -> Option<String> {
        text.split('\n')
            .find_map(|line| line.strip_prefix("0::"))
            .map(str::to_owned)
    }

    fn mount_covers_cgroup(mount_root: &str, cgroup_rel: &str) -> bool {
        if mount_root == "/" {
            return cgroup_rel.starts_with('/');
        }
        let mr = mount_root.trim_end_matches('/');
        cgroup_rel == mr || cgroup_rel.starts_with(&format!("{mr}/"))
    }

    fn select_default_root(
        mountinfo: &str,
        self_cgroup: &str,
        mut verify_self_dir: impl FnMut(&Cgroup2Mount, &Path) -> bool,
    ) -> Result<(PathBuf, u64), InitError> {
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
        // Collect all mounts covering `self_cg`, preferring full root mount
        // (`/`, `/sys/fs/cgroup` first), then most-specific covering mount.
        let mut candidates: Vec<&Cgroup2Mount> = mounts
            .iter()
            .filter(|m| mount_covers_cgroup(&m.mount_root, &self_cg))
            .collect();
        if candidates.is_empty() {
            return Err(InitError::NoScope(format!(
                "no cgroup v2 mount in /proc/self/mountinfo covers caller cgroup {self_cg:?}"
            )));
        }
        candidates.sort_by_key(|m| {
            if m.mount_root == "/" {
                (
                    0u8,
                    usize::from(m.mount_point != Path::new("/sys/fs/cgroup")),
                    0usize,
                )
            } else {
                (1u8, 0usize, usize::MAX - m.mount_root.len())
            }
        });

        let mut saw_no_parent = false;
        for mount in candidates {
            let rel = if mount.mount_root == "/" {
                self_cg.trim_start_matches('/')
            } else {
                let mr = mount.mount_root.trim_end_matches('/');
                self_cg
                    .strip_prefix(mr)
                    .unwrap_or("")
                    .trim_start_matches('/')
            };
            if rel.is_empty() {
                saw_no_parent = true;
                continue;
            }
            let self_dir = mount.mount_point.join(rel);
            if !verify_self_dir(mount, &self_dir) {
                continue;
            }
            if let Some(parent) = self_dir.parent() {
                return Ok((parent.join("afdesk"), mount.mount_id));
            }
            saw_no_parent = true;
        }
        if saw_no_parent {
            return Err(InitError::NoScope(format!(
                "caller cgroup {self_cg:?} is at a cgroup v2 mount root with no visible parent; pass --root explicitly"
            )));
        }
        Err(InitError::NoScope(format!(
            "no verified cgroup v2 mount in /proc/self/mountinfo matches caller cgroup {self_cg:?}"
        )))
    }

    fn default_root_from_live_proc() -> Result<(PathBuf, u64), InitError> {
        let mountinfo = fs::read_to_string("/proc/self/mountinfo")
            .map_err(|e| InitError::NoScope(format!("cannot read /proc/self/mountinfo: {e}")))?;
        let self_cg = fs::read_to_string("/proc/self/cgroup")
            .map_err(|e| InitError::NoScope(format!("cannot read /proc/self/cgroup: {e}")))?;
        select_default_root(&mountinfo, &self_cg, |mount, self_dir| {
            let Ok(fd) = open_dir_nofollow(self_dir) else {
                return false;
            };
            is_cgroup2_fd(&fd).unwrap_or(false)
                && fd_mount_id(&fd).is_ok_and(|id| id == mount.mount_id)
        })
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
                Ok(0) => return Err(io::Error::from(io::ErrorKind::WriteZero)),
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

    /// Return `Ok(true)` if `dir` has `populated 0` OR if `dir` itself is
    /// confirmed removed (`is_dir_gone`). Returns `Ok(false)` when `populated 1`.
    /// NEVER treats a missing `cgroup.events` on a still-existing directory
    /// (such as the cgroup2 hierarchy root) as empty.
    fn check_empty_or_gone(dir: &OwnedFd) -> io::Result<bool> {
        match populated_at(dir) {
            Ok(false) => Ok(true),
            Ok(true) => Ok(false),
            Err(e) if is_cgroup_removed_err(&e) => {
                if is_dir_gone(dir)? {
                    Ok(true)
                } else {
                    Err(e)
                }
            }
            Err(e) => Err(e),
        }
    }

    /// Write `1` to `cgroup.kill`. If `cgroup.kill` returns `ENOENT`/`ENODEV`,
    /// return `Ok(true)` ONLY if `dir` itself is confirmed gone (`is_dir_gone`);
    /// a still-existing directory missing `cgroup.kill` always returns `Err`.
    fn write_kill_or_confirm_empty(dir: &OwnedFd) -> io::Result<bool> {
        match write_at(dir, c"cgroup.kill", b"1") {
            Ok(()) => Ok(false),
            Err(e) if is_cgroup_removed_err(&e) => {
                if is_dir_gone(dir)? {
                    Ok(true)
                } else {
                    Err(e)
                }
            }
            Err(e) => Err(e),
        }
    }

    fn kill_dirfd(dir: &OwnedFd, deadline: Instant) -> io::Result<bool> {
        // First confirm current populated state; if already empty or deleted,
        // return true immediately. If the deadline has already expired while
        // still populated, skip issuing a kill past the deadline.
        if check_empty_or_gone(dir)? {
            return Ok(true);
        }

        let start = Instant::now();
        if start >= deadline {
            return Ok(false);
        }
        let total = deadline.saturating_duration_since(start);
        let halfway = start + total / 2;

        if write_kill_or_confirm_empty(dir)? {
            return Ok(true);
        }

        let mut retried = false;
        loop {
            if check_empty_or_gone(dir)? {
                return Ok(true);
            }
            let now = Instant::now();
            if now >= deadline {
                return Ok(false);
            }
            if !retried && now >= halfway {
                retried = true;
                if write_kill_or_confirm_empty(dir)? {
                    return Ok(true);
                }
                if check_empty_or_gone(dir)? {
                    return Ok(true);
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

    fn check_remove_deadline(deadline: Option<Instant>) -> io::Result<()> {
        if deadline.is_some_and(|limit| Instant::now() >= limit) {
            return Err(io::Error::new(io::ErrorKind::TimedOut, "budget_expired"));
        }
        Ok(())
    }

    fn same_dir_entry_ids(
        parent: &OwnedFd,
        name: &str,
        st_dev: u64,
        st_ino: u64,
    ) -> io::Result<Option<bool>> {
        let current = match statat(parent, name, AtFlags::SYMLINK_NOFOLLOW) {
            Ok(st) => st,
            Err(errno) if is_removed_errno(errno) => return Ok(None),
            Err(errno) => return Err(errno.into()),
        };
        Ok(Some(current.st_dev == st_dev && current.st_ino == st_ino))
    }

    /// Check whether `parent/name` still refers to the same inode as `dir`.
    /// Returns `Ok(None)` when `parent/name` is already gone (`ENOENT`/`ENODEV`),
    /// `Ok(Some(true))` when it matches, and `Ok(Some(false))` when a different
    /// cgroup replaced it concurrently.
    fn same_dir_entry(parent: &OwnedFd, name: &str, dir: &OwnedFd) -> io::Result<Option<bool>> {
        let mine = match fstat(dir) {
            Ok(st) => st,
            Err(errno) if is_removed_errno(errno) => return Ok(None),
            Err(errno) => return Err(errno.into()),
        };
        same_dir_entry_ids(parent, name, mine.st_dev, mine.st_ino)
    }

    fn list_child_dirs(dir: &OwnedFd) -> io::Result<Vec<String>> {
        list_child_dirs_matching(dir, "", None).map(|(names, _)| names)
    }

    fn list_child_dirs_matching(
        dir: &OwnedFd,
        prefix: &str,
        deadline: Option<Instant>,
    ) -> io::Result<(Vec<String>, bool)> {
        let expired = || deadline.is_some_and(|dl| Instant::now() >= dl);
        if expired() {
            return Ok((Vec::new(), false));
        }
        // Open an independent fd for `.` so concurrent callers sharing `&Root`
        // or `&Scope` never contend on a shared directory offset.
        let scan = openat(dir, c".", DIR_NOFOLLOW_FLAGS, Mode::empty())?;
        let mut iter = Dir::new(scan)?;
        let mut names = Vec::new();
        loop {
            if expired() {
                return Ok((names, false));
            }
            let Some(entry) = iter.next() else { break };
            let entry = entry?;
            let Ok(name) = entry.file_name().to_str() else {
                continue;
            };
            if name == "." || name == ".." || !name.starts_with(prefix) {
                continue;
            }
            let is_dir = match entry.file_type() {
                FileType::Directory => true,
                FileType::Unknown => {
                    match statat(dir, entry.file_name(), AtFlags::SYMLINK_NOFOLLOW) {
                        Ok(st) => FileType::from_raw_mode(st.st_mode) == FileType::Directory,
                        Err(errno) if is_removed_errno(errno) => continue,
                        Err(errno) => return Err(errno.into()),
                    }
                }
                _ => false,
            };
            if is_dir {
                names.push(name.to_owned());
            }
        }
        if expired() {
            return Ok((names, false));
        }
        names.sort_unstable();
        Ok((names, !expired()))
    }

    fn write_scope_json(
        state: &Path,
        cfg: &ScopeJson,
        on_published: impl FnOnce(),
    ) -> io::Result<()> {
        let state_fd = ensure_state_dir(state)?;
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

        let mut published = false;
        let res = (|| -> io::Result<()> {
            let mut file = File::from(tmp_fd);
            file.write_all(&bytes)?;
            file.sync_all()?;
            renameat(&state_fd, tmp_name.as_str(), &state_fd, "scope.json")?;
            published = true;
            on_published();
            fsync(&state_fd)?;
            Ok(())
        })();
        if !published && res.is_err() {
            let _ = unlinkat(&state_fd, tmp_name.as_str(), AtFlags::empty());
        }
        res
    }

    fn check_cgroup_type_valid(
        dir: &OwnedFd,
        level: &str,
        root_path: &Path,
    ) -> Result<(), InitError> {
        match read_at(dir, c"cgroup.type") {
            Ok(ty) => {
                let trimmed = ty.trim();
                if trimmed == "domain invalid" || trimmed == "threaded" {
                    return Err(InitError::NoScope(format!(
                        "{level} cgroup.type under {} is {trimmed:?} (cannot host domain processes)",
                        root_path.display()
                    )));
                }
                Ok(())
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(InitError::NoScope(format!(
                "{level} cgroup.type is not readable under {}: {e}",
                root_path.display()
            ))),
        }
    }

    fn proc_stat_start_time(pid: u32) -> Option<(char, u64)> {
        let text = fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
        let close = text.rfind(')')?;
        let rest = text.get(close + 2..)?;
        let mut fields = rest.split_ascii_whitespace();
        let state = fields.next()?.chars().next()?;
        // Field 3 is state (index 0 here); field 22 (starttime) is index 19.
        let start = fields.nth(18)?.parse::<u64>().ok()?;
        Some((state, start))
    }

    fn probe_owner_is_dead(name: &str) -> bool {
        let Some(rest) = name.strip_prefix(".afdesk-init-probe-") else {
            return false;
        };
        let parts: Vec<&str> = rest.split('-').collect();
        match parts.as_slice() {
            // Current format: .afdesk-init-probe-<pid>-<start_time>-<seq>
            [pid_s, start_s, _seq] => {
                let (Ok(pid), Ok(start)) = (pid_s.parse::<u32>(), start_s.parse::<u64>()) else {
                    return false;
                };
                match proc_stat_start_time(pid) {
                    None => true,
                    Some((state, cur_start)) => cur_start != start || state == 'Z',
                }
            }
            // Legacy 2-part format: .afdesk-init-probe-<pid>-<seq>
            [pid_s, _seq] => {
                let Ok(pid) = pid_s.parse::<u32>() else {
                    return false;
                };
                match proc_stat_start_time(pid) {
                    None => true,
                    Some((state, _)) => state == 'Z',
                }
            }
            _ => false,
        }
    }

    /// Best-effort cleanup of orphaned `.afdesk-init-probe-*` directories left
    /// behind by previously killed `init`/`ensure_from_run` calls so a root
    /// with tight `cgroup.max.descendants` (e.g. 2) is not permanently wedged.
    fn cleanup_stale_probes(root_fd: &OwnedFd) {
        let Ok(children) = list_child_dirs(root_fd) else {
            return;
        };
        for name in children {
            if !probe_owner_is_dead(&name) {
                continue;
            }
            let Ok(probe_fd) = openat(root_fd, name.as_str(), DIR_NOFOLLOW_FLAGS, Mode::empty())
            else {
                continue;
            };
            if !matches!(populated_at(&probe_fd), Ok(false)) {
                continue;
            }
            if let Ok(sub_dirs) = list_child_dirs(&probe_fd) {
                for sub in sub_dirs {
                    let _ = unlinkat(&probe_fd, sub.as_str(), AtFlags::REMOVEDIR);
                }
            }
            let _ = unlinkat(root_fd, name.as_str(), AtFlags::REMOVEDIR);
        }
    }

    /// Probe Grade A controls at 2 levels (`<root>/.afdesk-init-probe-.../leaf`)
    /// so delegated roots whose own top-level `cgroup.kill`/`cgroup.freeze` are
    /// root-owned work (#10/#17), while `cgroup.max.depth=1` and `domain invalid`
    /// subtrees are rejected. Cleans stale dead probes first and propagates
    /// probe cleanup errors if the probe passed.
    fn probe_cgroup2_controls(root_fd: &OwnedFd, root_path: &Path) -> Result<(), InitError> {
        cleanup_stale_probes(root_fd);
        let self_pid = std::process::id();
        let self_start = proc_stat_start_time(self_pid).map_or(0, |(_, s)| s);
        let probe_name = format!(
            ".afdesk-init-probe-{self_pid}-{self_start}-{}",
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
            let probe_fd = openat(
                root_fd,
                probe_name.as_str(),
                DIR_NOFOLLOW_FLAGS,
                Mode::empty(),
            )
            .map_err(|errno| {
                let e: io::Error = errno.into();
                InitError::NoScope(format!(
                    "cannot open probe directory under {}: {e}",
                    root_path.display()
                ))
            })?;

            // Scope level (level 1): cgroup.type, cgroup.kill, cgroup.freeze, cgroup.events.
            check_cgroup_type_valid(&probe_fd, "scope", root_path)?;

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

            // Leaf level (level 2): verify `run-<id>/<leaf>` depth is allowed
            // and leaf controls are accessible and domain-valid.
            mkdirat(&probe_fd, c"leaf", Mode::from_raw_mode(0o755)).map_err(|errno| {
                let e: io::Error = errno.into();
                InitError::NoScope(format!(
                    "cannot create leaf cgroup (depth 2) under {}: {e}",
                    root_path.display()
                ))
            })?;
            let leaf_result = (|| -> Result<(), InitError> {
                let leaf_fd = openat(&probe_fd, c"leaf", DIR_NOFOLLOW_FLAGS, Mode::empty())
                    .map_err(|errno| {
                        let e: io::Error = errno.into();
                        InitError::NoScope(format!(
                            "cannot open probe leaf under {}: {e}",
                            root_path.display()
                        ))
                    })?;
                check_cgroup_type_valid(&leaf_fd, "leaf", root_path)?;
                openat(
                    &leaf_fd,
                    c"cgroup.procs",
                    OFlags::WRONLY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
                    Mode::empty(),
                )
                .map_err(|errno| {
                    let e: io::Error = errno.into();
                    InitError::NoScope(format!(
                        "leaf cgroup.procs is not writable under {}: {e}",
                        root_path.display()
                    ))
                })?;
                openat(
                    &leaf_fd,
                    c"cgroup.kill",
                    OFlags::WRONLY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
                    Mode::empty(),
                )
                .map_err(|errno| {
                    let e: io::Error = errno.into();
                    InitError::NoScope(format!(
                        "leaf cgroup.kill is not writable under {}: {e}",
                        root_path.display()
                    ))
                })?;
                let leaf_events = read_at(&leaf_fd, c"cgroup.events").map_err(|e| {
                    InitError::NoScope(format!(
                        "leaf cgroup.events is not readable under {}: {e}",
                        root_path.display()
                    ))
                })?;
                parse_cgroup_event(&leaf_events, "populated").map_err(|e| {
                    InitError::NoScope(format!(
                        "leaf cgroup.events under {} lacks 'populated': {e}",
                        root_path.display()
                    ))
                })?;
                Ok(())
            })();
            let leaf_cleanup = match unlinkat(&probe_fd, c"leaf", AtFlags::REMOVEDIR) {
                Ok(()) => Ok(()),
                Err(errno) if is_removed_errno(errno) => Ok(()),
                Err(errno) => Err(io::Error::from(errno)),
            };
            leaf_result?;
            leaf_cleanup.map_err(|e| {
                InitError::NoScope(format!(
                    "failed to remove probe leaf under {}: {e}",
                    root_path.display()
                ))
            })
        })();

        let probe_cleanup = match unlinkat(root_fd, probe_name.as_str(), AtFlags::REMOVEDIR) {
            Ok(()) => Ok(()),
            Err(errno) if is_removed_errno(errno) => Ok(()),
            Err(errno) => Err(io::Error::from(errno)),
        };
        probe_result?;
        probe_cleanup.map_err(|e| {
            InitError::NoScope(format!(
                "failed to remove probe directory under {}: {e}",
                root_path.display()
            ))
        })
    }

    fn inspect_cgroup_controls(dir: &OwnedFd) -> io::Result<()> {
        for control in [c"cgroup.kill", c"cgroup.freeze"] {
            statat(dir, control, AtFlags::SYMLINK_NOFOLLOW)?;
        }
        parse_cgroup_event(&read_at(dir, c"cgroup.events")?, "populated")?;
        Ok(())
    }

    fn inspect_cgroup_root_controls(
        dir: &OwnedFd,
        path: &Path,
        mount_id: u64,
        hierarchy_root: bool,
    ) -> Result<(), InitError> {
        match read_at(dir, c"cgroup.type") {
            Ok(kind) if kind.trim() == "domain" => {}
            Ok(_) => {
                return Err(InitError::NoScope(format!(
                    "{} cannot host domain cgroups",
                    path.display()
                )));
            }
            Err(err) if hierarchy_root && err.kind() == io::ErrorKind::NotFound => {}
            Err(err) => return Err(InitError::Io(err)),
        }
        match inspect_cgroup_controls(dir) {
            Ok(()) => return Ok(()),
            Err(err) if hierarchy_root && err.kind() == io::ErrorKind::NotFound => {}
            Err(err) => return Err(InitError::Io(err)),
        }
        let children = list_child_dirs(dir).map_err(InitError::Io)?;
        if children.into_iter().any(|name| {
            openat(dir, name.as_str(), DIR_NOFOLLOW_FLAGS, Mode::empty()).is_ok_and(|child| {
                verify_child_cgroup2(mount_id, path, &name, &child).is_ok()
                    && inspect_cgroup_controls(&child).is_ok()
            })
        }) {
            return Ok(());
        }
        Err(InitError::NoScope(format!(
            "{}: no visible cgroup controls",
            path.display()
        )))
    }

    fn inspect_cgroup_capacity(
        dir: &OwnedFd,
        path: &Path,
        depth: u64,
        hierarchy_root: bool,
    ) -> Result<(), InitError> {
        let limit =
            |file| match read_at(dir, file) {
                Ok(raw) if raw.trim() == "max" => Ok(None),
                Err(err) if hierarchy_root && err.kind() == io::ErrorKind::NotFound => Ok(None),
                Ok(raw) => raw.trim().parse::<u64>().map(Some).map_err(|err| {
                    InitError::NoScope(format!("{}: {file:?}: {err}", path.display()))
                }),
                Err(err) => Err(InitError::Io(err)),
            };
        if limit(c"cgroup.max.depth")?.is_some_and(|max| max < depth) {
            return Err(InitError::NoScope(format!(
                "{}: cgroup.max.depth does not allow a scope and leaf",
                path.display()
            )));
        }
        if let Some(max) = limit(c"cgroup.max.descendants")? {
            let stat = read_at(dir, c"cgroup.stat").map_err(InitError::Io)?;
            let count: u64 = stat
                .lines()
                .find_map(|line| line.strip_prefix("nr_descendants "))
                .and_then(|value| value.parse().ok())
                .ok_or_else(|| {
                    InitError::NoScope(format!("{}: missing nr_descendants", path.display()))
                })?;
            if max.saturating_sub(count) < 2 {
                return Err(InitError::NoScope(format!(
                    "{}: cgroup.max.descendants does not allow a scope and leaf",
                    path.display()
                )));
            }
        }
        Ok(())
    }

    fn check_proc_locks_readable(path: &Path) -> Result<(), InitError> {
        let mut file = File::open(path)
            .map_err(|e| InitError::NoScope(format!("{} is not readable: {e}", path.display())))?;
        let mut buf = [0u8; 64];
        file.read(&mut buf)
            .map_err(|e| InitError::NoScope(format!("{} cannot be read: {e}", path.display())))?;
        Ok(())
    }

    pub fn proc_locks_readable() -> bool {
        check_proc_locks_readable(Path::new("/proc/locks")).is_ok()
    }

    fn check_landlock_ruleset() -> Result<(), InitError> {
        use ::landlock::{ABI, AccessFs, CompatLevel, Compatible as _, Ruleset, RulesetAttr as _};
        let created = Ruleset::default()
            .set_compatibility(CompatLevel::HardRequirement)
            .handle_access(AccessFs::from_write(ABI::V3))
            .map_err(|e| InitError::NoScope(format!("landlock ruleset configuration failed: {e}")))?
            .create()
            .map_err(|e| InitError::NoScope(format!("landlock ruleset creation failed: {e}")))?;
        let fd: Option<OwnedFd> = created.into();
        if fd.is_none() {
            return Err(InitError::NoScope(
                "landlock kernel returned no ruleset fd".to_owned(),
            ));
        }
        Ok(())
    }

    fn check_landlock(backend: crate::Backend, test_ruleset: bool) -> Result<(), InitError> {
        match backend {
            crate::Backend::Landlock { .. } => {
                if test_ruleset {
                    check_landlock_ruleset()?;
                }
                Ok(())
            }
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

    fn check_grade_a_non_mutating(
        proc_locks_path: &Path,
        backend: crate::Backend,
        test_ruleset: bool,
    ) -> Result<(), InitError> {
        check_proc_locks_readable(proc_locks_path)?;
        check_landlock(backend, test_ruleset)?;
        if test_ruleset {
            crate::landlock::probe_clone3_seccomp().map_err(InitError::NoScope)?;
        }
        Ok(())
    }

    /// Testable Grade A validation entrypoint (used by unit tests with injectable
    /// `/proc/locks` path and Landlock backend probe).
    pub(crate) fn init_with_probes(
        state: &Path,
        root: Option<&Path>,
        proc_locks_path: &Path,
        backend: crate::Backend,
        test_ruleset: bool,
        delegated: bool,
    ) -> Result<Root, InitError> {
        let (target, expected_mnt_id) = match root {
            Some(path) => {
                validate_root_path(path)?;
                (path.to_path_buf(), None)
            }
            None => {
                let (path, mnt_id) = default_root_from_live_proc()?;
                (path, Some(mnt_id))
            }
        };

        // Run cheap non-mutating Grade A checks before creating any cgroup dirs.
        check_grade_a_non_mutating(proc_locks_path, backend, test_ruleset)?;

        let (dir, canonical, mnt_id, mut created) = ensure_cgroup2_dir(&target, expected_mnt_id)?;
        created.guard_against_published(state.to_path_buf(), canonical.clone());
        probe_cgroup2_controls(&dir, &canonical)?;

        let cfg = ScopeJson {
            schema: SCOPE_SCHEMA,
            root: canonical.clone(),
            grade: GRADE_A.to_owned(),
            delegated,
            state_root: None,
            path_env: None,
        };
        // Disarm rollback the instant `renameat` publishes `scope.json` so a
        // subsequent `fsync(&state_fd)` failure never removes the published root.
        write_scope_json(state, &cfg, || created.disarm()).map_err(InitError::Io)?;

        Ok(Root {
            dir,
            path: canonical,
            mnt_id,
            grade: GRADE_A.to_owned(),
        })
    }

    fn common_cgroup_ancestor(a: &str, b: &str) -> String {
        let a_parts: Vec<&str> = a.split('/').filter(|s| !s.is_empty()).collect();
        let b_parts: Vec<&str> = b.split('/').filter(|s| !s.is_empty()).collect();
        let mut common = Vec::new();
        for (x, y) in a_parts.iter().zip(b_parts.iter()) {
            if x == y {
                common.push(*x);
            } else {
                break;
            }
        }
        if common.is_empty() {
            "/".to_owned()
        } else {
            format!("/{}", common.join("/"))
        }
    }

    /// Return a non-fatal diagnostic hint if the calling (non-root) process sits
    /// outside the delegated common ancestor for `root` (Linux cgroup v2 common-
    /// ancestor rule: unprivileged `join_self` requires write permission on
    /// `<common_ancestor>/cgroup.procs`).
    pub fn join_self_hint(root: &Root) -> Option<String> {
        if rustix::process::geteuid().is_root() {
            return None;
        }
        let mountinfo = fs::read_to_string("/proc/self/mountinfo").ok()?;
        let proc_cg = fs::read_to_string("/proc/self/cgroup").ok()?;
        let self_cg = parse_self_cgroup_v2(&proc_cg)?;
        let mnt_id = fd_mount_id(&root.dir).ok()?;
        let fd_path = fd_kernel_path(&root.dir).ok()?;
        let mounts = parse_mountinfo(&mountinfo);
        let mount = mounts.iter().find(|m| m.mount_id == mnt_id)?;
        let root_cg = root_cgroup_rel_for_mount(&fd_path, mount)?;
        let ancestor = common_cgroup_ancestor(&self_cg, &root_cg);
        let ancestor_rel = if mount.mount_root == "/" {
            ancestor.trim_start_matches('/')
        } else {
            let mr = mount.mount_root.trim_end_matches('/');
            ancestor.strip_prefix(mr)?.trim_start_matches('/')
        };
        let ancestor_procs = if ancestor_rel.is_empty() {
            mount.mount_point.join("cgroup.procs")
        } else {
            mount.mount_point.join(ancestor_rel).join("cgroup.procs")
        };
        if open(
            &ancestor_procs,
            OFlags::WRONLY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
            Mode::empty(),
        )
        .is_ok()
        {
            return None;
        }
        Some(format!(
            "caller cgroup {self_cg} shares unwritable common ancestor {ancestor} with {}; \
             unprivileged join_self requires running inside the delegated subtree (or via `systemd-run --user --scope`)",
            root.path.display()
        ))
    }

    impl Root {
        /// Open a run's pinned scope from `<run_dir>/scope.json` (read-only;
        /// never creates cgroup directories). Returns `Ok(None)` if `scope.json`
        /// does not exist, and `Err(ErrorKind::NotFound)` if `run_dir` or the
        /// pinned cgroup root directory is missing.
        pub fn from_run(run_dir: &Path) -> io::Result<Option<Root>> {
            Self::from_dir(run_dir, false, true)
        }

        /// Open the template scope from `<state>/scope.json` (read-only; never
        /// creates cgroup directories). Returns `Ok(None)` if `<state>` or
        /// `scope.json` does not exist, and `Err(ErrorKind::NotFound)` if the
        /// configured cgroup root directory is missing.
        pub fn from_template(state: &Path) -> io::Result<Option<Root>> {
            Self::from_dir(state, true, false)
        }

        /// Open an already-existing cgroup2 root at `path` (read-only; never creates directories).
        /// Returns `Ok(None)` if `path` does not exist (`NotFound`), `Ok(Some(Root))` if valid,
        /// and `Err` if opening or cgroup2 verification fails.
        pub fn open_existing_path(path: &Path) -> io::Result<Option<Root>> {
            match open_verified_cgroup2_root(path) {
                Ok((root_fd, actual_path, mnt_id)) => Ok(Some(Root {
                    dir: root_fd,
                    path: actual_path,
                    mnt_id,
                    grade: GRADE_A.to_owned(),
                })),
                Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
                Err(e) => Err(e),
            }
        }

        pub fn open_recorded_path(path: &Path) -> io::Result<Option<Root>> {
            split_abs_normal_components(path)?;
            let mountinfo = fs::read_to_string("/proc/self/mountinfo")?;
            let mount = parse_mountinfo(&mountinfo)
                .into_iter()
                .filter(|mount| path.starts_with(&mount.mount_point))
                .max_by_key(|mount| mount.mount_point.as_os_str().len())
                .ok_or_else(|| {
                    io::Error::new(
                        io::ErrorKind::InvalidData,
                        "recorded root is outside cgroup2",
                    )
                })?;
            let (mut dir, mut actual, mnt_id) = open_verified_cgroup2_root(&mount.mount_point)?;
            if mnt_id != mount.mount_id {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "recorded root mount changed",
                ));
            }
            let relative = path
                .strip_prefix(&mount.mount_point)
                .map_err(io::Error::other)?;
            for part in relative {
                let name = part.to_str().ok_or_else(|| {
                    io::Error::new(io::ErrorKind::InvalidData, "recorded root is not UTF-8")
                })?;
                let child = match openat(&dir, part, DIR_NOFOLLOW_FLAGS, Mode::empty()) {
                    Ok(child) => child,
                    Err(rustix::io::Errno::NOENT) => return Ok(None),
                    Err(e) => return Err(e.into()),
                };
                verify_child_cgroup2(mnt_id, &actual, name, &child)?;
                actual.push(part);
                dir = child;
            }
            Ok(Some(Root {
                dir,
                path: actual,
                mnt_id,
                grade: GRADE_A.to_owned(),
            }))
        }

        fn from_dir(
            dir: &Path,
            allow_missing_dir: bool,
            require_state_root: bool,
        ) -> io::Result<Option<Root>> {
            let Some(cfg) = read_scope_json_validated(dir, allow_missing_dir, require_state_root)?
            else {
                return Ok(None);
            };
            if cfg.grade != GRADE_A {
                return Err(io::Error::new(
                    io::ErrorKind::Unsupported,
                    format!("Root requires Grade A scope, found {:?}", cfg.grade),
                ));
            }
            let (root_fd, actual_path, mnt_id) = open_verified_cgroup2_root(&cfg.root)?;
            Ok(Some(Root {
                dir: root_fd,
                path: actual_path,
                mnt_id,
                grade: cfg.grade,
            }))
        }

        /// Open a run's pinned scope from `<run_dir>/scope.json`, recreating
        /// the cgroup2 root directory if it vanished after a reboot, and ALWAYS
        /// re-verifying Grade A prerequisites and controls (CONTRACTS.md §4.2,
        /// called by `af scope exec`).
        pub fn ensure_from_run(run_dir: &Path) -> Result<Option<Root>, InitError> {
            Self::ensure_from_dir(run_dir, false, true)
        }

        pub fn ensure_from_template(state: &Path) -> Result<Option<Root>, InitError> {
            Self::ensure_from_dir(state, true, false)
        }

        fn ensure_from_dir(
            dir: &Path,
            allow_missing_dir: bool,
            require_state_root: bool,
        ) -> Result<Option<Root>, InitError> {
            let Some(cfg) = read_scope_json_validated(dir, allow_missing_dir, require_state_root)
                .map_err(|e| {
                if e.kind() == io::ErrorKind::Unsupported {
                    InitError::NoScope(e.to_string())
                } else {
                    InitError::Io(e)
                }
            })?
            else {
                return Ok(None);
            };
            if cfg.grade != GRADE_A {
                return Err(InitError::NoScope(format!(
                    "Root requires Grade A scope, found {:?}",
                    cfg.grade
                )));
            }
            check_delegate_keeper(&cfg)?;
            check_grade_a_non_mutating(Path::new("/proc/locks"), crate::probe(), true)?;
            match open_verified_cgroup2_root(&cfg.root) {
                Ok((fd, actual_path, mnt_id)) => {
                    probe_cgroup2_controls(&fd, &actual_path)?;
                    Ok(Some(Root {
                        dir: fd,
                        path: actual_path,
                        mnt_id,
                        grade: cfg.grade,
                    }))
                }
                Err(e) if e.kind() == io::ErrorKind::NotFound => {
                    let (fd, actual_path, mnt_id, mut created) =
                        ensure_cgroup2_dir(&cfg.root, None)?;
                    if actual_path != cfg.root {
                        return Err(InitError::NoScope(format!(
                            "recreated cgroup2 root {} resolved to unexpected path {}",
                            cfg.root.display(),
                            actual_path.display()
                        )));
                    }
                    // For ensure_from_run, `run_dir/scope.json` already pins
                    // `cfg.root`; keep the recreated root if probe succeeds or
                    // if another caller concurrently started using it.
                    if let Err(err) = probe_cgroup2_controls(&fd, &actual_path) {
                        if list_child_dirs(&fd).is_ok_and(|c| !c.is_empty()) {
                            created.disarm();
                        }
                        return Err(err);
                    }
                    created.disarm();
                    Ok(Some(Root {
                        dir: fd,
                        path: actual_path,
                        mnt_id,
                        grade: cfg.grade,
                    }))
                }
                Err(e) => Err(InitError::NoScope(format!(
                    "cannot open pinned scope root {}: {e}",
                    cfg.root.display()
                ))),
            }
        }

        /// Validate Grade A environment requirements and write `<state>/scope.json`.
        pub fn init(state: &Path, root: Option<&Path>) -> io::Result<Root> {
            Self::init_checked(state, root).map_err(io::Error::from)
        }

        /// Like [`Root::init`], returning [`InitError`] so CLI can distinguish
        /// `no_scope` (exit 78) from storage I/O failures.
        pub fn init_checked(state: &Path, root: Option<&Path>) -> Result<Root, InitError> {
            init_with_probes(
                state,
                root,
                Path::new("/proc/locks"),
                crate::probe(),
                true,
                false,
            )
        }

        pub fn init_delegated(state: &Path, root: &Path) -> Result<Root, InitError> {
            init_with_probes(
                state,
                Some(root),
                Path::new("/proc/locks"),
                crate::probe(),
                true,
                true,
            )
        }

        pub fn inspect_grade_a_root(cfg: &ScopeJson) -> Result<(), InitError> {
            use rustix::fs::{Access, accessat};
            check_delegate_keeper(cfg)?;
            let (fd, actual_path, mount_id) =
                open_verified_cgroup2_root(&cfg.root).map_err(InitError::Io)?;
            accessat(
                &fd,
                c".",
                Access::WRITE_OK | Access::EXEC_OK,
                AtFlags::EACCESS,
            )
            .map_err(|err| InitError::NoScope(format!("{}: {err}", actual_path.display())))?;
            let mountinfo = fs::read_to_string("/proc/self/mountinfo").map_err(InitError::Io)?;
            let mount = parse_mountinfo(&mountinfo)
                .into_iter()
                .find(|m| m.mount_id == mount_id)
                .ok_or_else(|| {
                    InitError::NoScope(format!("cgroup mount {mount_id} is no longer visible"))
                })?;
            let hierarchy_root = |path: &Path| mount.mount_root == "/" && path == mount.mount_point;
            let at_hierarchy_root = hierarchy_root(&actual_path);
            inspect_cgroup_root_controls(&fd, &actual_path, mount_id, at_hierarchy_root)?;
            inspect_cgroup_capacity(&fd, &actual_path, 2, at_hierarchy_root)?;
            let ancestors = actual_path
                .ancestors()
                .skip(1)
                .take_while(|p| p.starts_with(&mount.mount_point));
            for (generation, path) in ancestors.enumerate() {
                let (parent, _, parent_mount) =
                    open_verified_cgroup2_root(path).map_err(InitError::Io)?;
                if parent_mount != mount_id {
                    return Err(InitError::NoScope(format!(
                        "{}: cgroup ancestor crosses mounts",
                        path.display()
                    )));
                }
                inspect_cgroup_capacity(
                    &parent,
                    path,
                    generation as u64 + 3,
                    hierarchy_root(path),
                )?;
            }
            Ok(())
        }

        pub fn init_grade_c(
            state: &Path,
            root: Option<&Path>,
        ) -> Result<(PathBuf, String, Option<String>), InitError> {
            let root_path = root.unwrap_or(state).to_path_buf();
            validate_abs_no_parent(&root_path, "root")
                .map_err(|error| InitError::NoScope(error.to_string()))?;
            let pidfd = pidfd_open(getpid(), PidfdFlags::empty()).map_err(|error| {
                InitError::NoScope(format!("Grade C requires pidfd_open: {error}"))
            })?;
            // SAFETY: 자기 pidfd에 신호 번호 0을 전달해 지원 여부만 확인한다.
            if unsafe {
                libc::syscall(
                    libc::SYS_pidfd_send_signal,
                    pidfd.as_raw_fd(),
                    0,
                    std::ptr::null::<libc::siginfo_t>(),
                    0,
                )
            } != 0
            {
                let error = io::Error::last_os_error();
                return Err(InitError::NoScope(format!(
                    "Grade C requires pidfd_send_signal: {error}"
                )));
            }
            let cfg = ScopeJson {
                schema: SCOPE_SCHEMA,
                root: root_path.clone(),
                grade: GRADE_C.to_owned(),
                delegated: false,
                state_root: None,
                path_env: None,
            };
            write_scope_json(state, &cfg, || {}).map_err(InitError::Io)?;
            Ok((root_path, GRADE_C.to_owned(), None))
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
                mnt_id: self.mnt_id,
                grade: self.grade.clone(),
            })
        }

        fn create_scope_dir(&self, name: &str, run_label: String) -> io::Result<Scope> {
            match mkdirat(&self.dir, name, Mode::from_raw_mode(0o755)) {
                Ok(()) | Err(rustix::io::Errno::EXIST) => {}
                Err(errno) => return Err(errno.into()),
            }
            let dir = openat(&self.dir, name, DIR_NOFOLLOW_FLAGS, Mode::empty())?;
            verify_child_cgroup2(self.mnt_id, &self.path, name, &dir)?;
            Ok(Scope {
                dir,
                parent: self.dir.try_clone()?,
                path: self.path.join(name),
                mnt_id: self.mnt_id,
                name: name.to_owned(),
                run: run_label,
            })
        }

        fn open_scope_dir(&self, name: &str, run_label: String) -> io::Result<Option<Scope>> {
            let dir = match openat(&self.dir, name, DIR_NOFOLLOW_FLAGS, Mode::empty()) {
                Ok(fd) => fd,
                Err(errno) if is_removed_errno(errno) => return Ok(None),
                Err(errno) => return Err(errno.into()),
            };
            verify_child_cgroup2(self.mnt_id, &self.path, name, &dir)?;
            Ok(Some(Scope {
                dir,
                parent: self.dir.try_clone()?,
                path: self.path.join(name),
                mnt_id: self.mnt_id,
                name: name.to_owned(),
                run: run_label,
            }))
        }

        /// Create (if absent) and open scope `run-<run>`.
        pub fn scope(&self, run: &str) -> io::Result<Scope> {
            validate_component(run, "run")?;
            let name = format!("run-{run}");
            self.create_scope_dir(&name, run.to_owned())
        }

        /// Open an existing scope `run-<run>` without creating it.
        pub fn open_scope(&self, run: &str) -> io::Result<Option<Scope>> {
            validate_component(run, "run")?;
            let name = format!("run-{run}");
            self.open_scope_dir(&name, run.to_owned())
        }

        /// Create (if absent) and open role scope `role-<role>-<project>`.
        pub fn role_scope(&self, role: &str, project: &str) -> io::Result<Scope> {
            let dir_name = role_scope_dir_name(role, project)?;
            self.create_scope_dir(&dir_name, dir_name.clone())
        }

        /// Open an existing role scope `role-<role>-<project>` without creating it.
        pub fn open_role_scope(&self, role: &str, project: &str) -> io::Result<Option<Scope>> {
            let dir_name = role_scope_dir_name(role, project)?;
            self.open_scope_dir(&dir_name, dir_name.clone())
        }

        /// List active `(role, project)` role scopes under this root.
        pub fn role_scopes(&self) -> io::Result<Vec<(String, String)>> {
            let dirs = list_child_dirs(&self.dir)?;
            Ok(dirs
                .into_iter()
                .filter_map(|d| {
                    parse_role_scope_name(&d).map(|(r, p)| (r.to_owned(), p.to_owned()))
                })
                .collect())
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

        /// Create (if absent) and open a start scope (`start-<request_id>`, CONTRACTS.md §4.6).
        pub fn start_scope(&self, request_id: &str) -> io::Result<Leaf> {
            self.start_scope_with_prefix(request_id, false)
        }

        /// Create (if absent) and open a start scope (`start-<request_id>`, or legacy 12-char
        /// prefix when `legacy_prefix_12` is set by the `start_scope_unique` test seam).
        pub fn start_scope_with_prefix(
            &self,
            request_id: &str,
            legacy_prefix_12: bool,
        ) -> io::Result<Leaf> {
            let name = start_scope_name(request_id, legacy_prefix_12)?;
            match mkdirat(&self.dir, name.as_str(), Mode::from_raw_mode(0o755)) {
                Ok(()) | Err(rustix::io::Errno::EXIST) => {}
                Err(errno) => return Err(errno.into()),
            }
            let dir = openat(&self.dir, name.as_str(), DIR_NOFOLLOW_FLAGS, Mode::empty())?;
            verify_child_cgroup2(self.mnt_id, &self.path, &name, &dir)?;
            Ok(Leaf {
                dir,
                parent: self.dir.try_clone()?,
                name,
            })
        }

        /// Open an existing start scope (`start-<request_id>`) without creating it.
        pub fn open_start_scope(&self, request_id: &str) -> io::Result<Option<Leaf>> {
            self.open_start_scope_with_prefix(request_id, false)
        }

        /// Open an existing start scope (`start-<request_id>`, or legacy 12-char prefix when
        /// `legacy_prefix_12` is set by the `start_scope_unique` test seam) without creating it.
        pub fn open_start_scope_with_prefix(
            &self,
            request_id: &str,
            legacy_prefix_12: bool,
        ) -> io::Result<Option<Leaf>> {
            let name = start_scope_name(request_id, legacy_prefix_12)?;
            let dir = match openat(&self.dir, name.as_str(), DIR_NOFOLLOW_FLAGS, Mode::empty()) {
                Ok(fd) => fd,
                Err(errno) if is_removed_errno(errno) => return Ok(None),
                Err(errno) => return Err(errno.into()),
            };
            verify_child_cgroup2(self.mnt_id, &self.path, &name, &dir)?;
            Ok(Some(Leaf {
                dir,
                parent: self.dir.try_clone()?,
                name,
            }))
        }

        /// List `start-<id>` subdirectories under this root.
        pub fn start_scopes(&self) -> io::Result<Vec<String>> {
            list_child_dirs_matching(&self.dir, "start-", None).map(|(names, _)| names)
        }

        pub fn start_scopes_until(&self, deadline: Instant) -> io::Result<(Vec<String>, bool)> {
            list_child_dirs_matching(&self.dir, "start-", Some(deadline))
        }
    }

    pub(super) fn start_scope_name(request_id: &str, legacy_prefix_12: bool) -> io::Result<String> {
        let canonical = request_id.to_ascii_lowercase();
        validate_component(&canonical, "request_id")?;
        let suffix = if legacy_prefix_12 {
            let prefix: String = canonical.chars().take(12).collect();
            validate_component(&prefix, "start_scope")?;
            prefix
        } else {
            canonical
        };
        let full = format!("start-{suffix}");
        validate_component(&full, "start_scope")?;
        Ok(full)
    }

    impl Scope {
        pub fn run(&self) -> &str {
            &self.run
        }

        pub fn try_clone(&self) -> io::Result<Scope> {
            Ok(Scope {
                dir: self.dir.try_clone()?,
                parent: self.parent.try_clone()?,
                path: self.path.clone(),
                mnt_id: self.mnt_id,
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
            let dir = openat(&self.dir, name, DIR_NOFOLLOW_FLAGS, Mode::empty())?;
            verify_child_cgroup2(self.mnt_id, &self.path, name, &dir)?;
            Ok(Leaf {
                dir,
                parent: self.dir.try_clone()?,
                name: name.to_owned(),
            })
        }

        /// Open an existing leaf `<scope>/<name>` without creating it.
        pub fn open_leaf(&self, name: &str) -> io::Result<Option<Leaf>> {
            validate_component(name, "leaf")?;
            let dir = match openat(&self.dir, name, DIR_NOFOLLOW_FLAGS, Mode::empty()) {
                Ok(fd) => fd,
                Err(errno) if is_removed_errno(errno) => return Ok(None),
                Err(errno) => return Err(errno.into()),
            };
            verify_child_cgroup2(self.mnt_id, &self.path, name, &dir)?;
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
                match openat(&self.dir, name.as_str(), DIR_NOFOLLOW_FLAGS, Mode::empty()) {
                    Ok(dir) => {
                        match verify_child_cgroup2(self.mnt_id, &self.path, &name, &dir) {
                            Ok(()) => {}
                            Err(e) if is_cgroup_removed_err(&e) => continue,
                            Err(e) => return Err(e),
                        }
                        out.push(Leaf {
                            dir,
                            parent: self.dir.try_clone()?,
                            name,
                        });
                    }
                    Err(errno) if is_removed_errno(errno) => continue,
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
        /// any returning `EBUSY`), verify inode identity against `self.dir`,
        /// then `rmdir` this scope. Returns `true` if removed or already gone,
        /// `false` if populated, busy, or replaced by a different inode.
        /// Callers managing run lifecycle serialize create vs remove under the
        /// run lock / ownership boundary.
        pub fn remove(&self) -> io::Result<bool> {
            self.remove_with_deadline(None)
        }

        pub fn remove_until(&self, deadline: Instant) -> io::Result<bool> {
            self.remove_with_deadline(Some(deadline))
        }

        fn remove_with_deadline(&self, deadline: Option<Instant>) -> io::Result<bool> {
            check_remove_deadline(deadline)?;
            match self.populated() {
                Ok(true) => return Ok(false),
                Ok(false) => {}
                Err(e) if is_cgroup_removed_err(&e) => {
                    if is_dir_gone(&self.dir)? {
                        return Ok(matches!(
                            same_dir_entry(&self.parent, &self.name, &self.dir)?,
                            None | Some(true)
                        ));
                    }
                    return Err(e);
                }
                Err(e) => return Err(e),
            }
            for leaf in self.leaves()? {
                let _ = leaf.remove_with_deadline(deadline)?;
            }
            match same_dir_entry(&self.parent, &self.name, &self.dir)? {
                None => return Ok(true),
                Some(false) => return Ok(false),
                Some(true) => {}
            }
            check_remove_deadline(deadline)?;
            match unlinkat(&self.parent, self.name.as_str(), AtFlags::REMOVEDIR) {
                Ok(()) => Ok(true),
                Err(errno) if is_removed_errno(errno) => Ok(true),
                Err(rustix::io::Errno::BUSY | rustix::io::Errno::NOTEMPTY) => Ok(false),
                Err(errno) => Err(errno.into()),
            }
        }
    }

    impl Leaf {
        pub fn name(&self) -> &str {
            &self.name
        }

        pub fn is_gone(&self) -> io::Result<bool> {
            is_dir_gone(&self.dir)
        }

        pub fn try_clone(&self) -> io::Result<Leaf> {
            Ok(Leaf {
                dir: self.dir.try_clone()?,
                parent: self.parent.try_clone()?,
                name: self.name.clone(),
            })
        }

        /// Return `(st_dev, st_ino)` for this leaf directory fd so in-process
        /// admission can serialize concurrent spawns targeting the exact same leaf.
        #[allow(clippy::unnecessary_cast)]
        pub(crate) fn dir_id(&self) -> io::Result<(u64, u64)> {
            let st = rustix::fs::fstat(&self.dir).map_err(io::Error::from)?;
            Ok((st.st_dev as u64, st.st_ino as u64))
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
                    Ok(_) => return Err(io::Error::from(io::ErrorKind::WriteZero)),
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

        pub fn absent_or_empty(&self) -> io::Result<bool> {
            let st = fstat(&self.dir)?;
            match same_dir_entry_ids(&self.parent, &self.name, st.st_dev, st.st_ino)? {
                None => is_dir_gone(&self.dir),
                Some(true) => self.populated().map(|populated| !populated),
                Some(false) => Ok(false),
            }
        }

        pub fn kill(&self, deadline: Instant) -> io::Result<bool> {
            kill_dirfd(&self.dir, deadline)
        }

        /// Confirm `populated() == false` and inode identity before `rmdir`.
        /// Returns `false` if populated, busy, or replaced by a different inode.
        /// Lifecycle callers serialize create vs remove under the run lock.
        pub fn remove(&self) -> io::Result<bool> {
            self.remove_with_deadline(None)
        }

        pub fn remove_until(&self, deadline: Instant) -> io::Result<bool> {
            self.remove_with_deadline(Some(deadline))
        }

        fn remove_with_deadline(&self, deadline: Option<Instant>) -> io::Result<bool> {
            check_remove_deadline(deadline)?;
            match populated_at(&self.dir) {
                Ok(true) => return Ok(false),
                Ok(false) => {}
                Err(e) if is_cgroup_removed_err(&e) => {
                    if is_dir_gone(&self.dir)? {
                        return Ok(matches!(
                            same_dir_entry(&self.parent, &self.name, &self.dir)?,
                            None | Some(true)
                        ));
                    }
                    return Err(e);
                }
                Err(e) => return Err(e),
            }
            match same_dir_entry(&self.parent, &self.name, &self.dir)? {
                None => return Ok(true),
                Some(false) => return Ok(false),
                Some(true) => {}
            }
            check_remove_deadline(deadline)?;
            match unlinkat(&self.parent, self.name.as_str(), AtFlags::REMOVEDIR) {
                Ok(()) => Ok(true),
                Err(errno) if is_removed_errno(errno) => Ok(true),
                Err(rustix::io::Errno::BUSY | rustix::io::Errno::NOTEMPTY) => Ok(false),
                Err(errno) => Err(errno.into()),
            }
        }
    }

    fn root_cgroup_rel_for_mount(root_path: &Path, mount: &Cgroup2Mount) -> Option<String> {
        let rel = root_path.strip_prefix(&mount.mount_point).ok()?;
        let mr = mount.mount_root.trim_end_matches('/');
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

    fn root_cgroup_rel_from(
        root_path: &Path,
        mount_id: Option<u64>,
        mountinfo: &str,
    ) -> Option<String> {
        let mounts = parse_mountinfo(mountinfo);
        let chosen = match mount_id {
            Some(id) => mounts.iter().find(|m| m.mount_id == id)?,
            None => mounts
                .iter()
                .filter(|m| root_path == m.mount_point || root_path.starts_with(&m.mount_point))
                .max_by_key(|m| m.mount_point.as_os_str().len())?,
        };
        root_cgroup_rel_for_mount(root_path, chosen)
    }

    /// Relative path of `proc_cgroup` beneath `root`, e.g. `run-<id>/worker-1`
    /// or `start-<id>`.
    pub(crate) fn relative_under_root(
        root_path: &Path,
        mount_id: Option<u64>,
        mountinfo: &str,
        proc_cgroup: &str,
    ) -> Option<String> {
        let self_cg = parse_self_cgroup_v2(proc_cgroup)?;
        let root_cg = root_cgroup_rel_from(root_path, mount_id, mountinfo)?;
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

    pub fn cgroup2_mount_point() -> io::Result<PathBuf> {
        let mountinfo = fs::read_to_string("/proc/self/mountinfo")?;
        let mounts = parse_mountinfo(&mountinfo);
        mounts
            .into_iter()
            .find(|m| m.mount_root == "/")
            .map(|m| m.mount_point)
            .or_else(|| {
                let p = PathBuf::from("/sys/fs/cgroup");
                if p.is_dir() { Some(p) } else { None }
            })
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "cgroup v2 mount not found"))
    }

    pub fn current_process_cgroup_path() -> io::Result<PathBuf> {
        let cg = fs::read_to_string("/proc/self/cgroup")?;
        let rel = parse_self_cgroup_v2(&cg)
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "no cgroup v2 entry"))?;
        let mount = cgroup2_mount_point()?;
        Ok(mount.join(rel.trim_start_matches('/')))
    }

    pub fn is_under_systemd_user_manager() -> bool {
        let Ok(cg) = fs::read_to_string("/proc/self/cgroup") else {
            return false;
        };
        let Some(rel) = parse_self_cgroup_v2(&cg) else {
            return false;
        };
        Path::new(&rel).starts_with(systemd_user_manager_path())
    }

    pub fn systemd_user_manager_path() -> PathBuf {
        let uid = rustix::process::geteuid().as_raw();
        PathBuf::from(format!("/user.slice/user-{uid}.slice/user@{uid}.service"))
    }

    fn check_delegate_keeper(cfg: &ScopeJson) -> Result<(), InitError> {
        if cfg.delegated
            && !(is_systemd_delegated_root(&cfg.root)
                && cfg.root.parent().is_some_and(|service| {
                    fs::read_to_string(service.join("keeper/cgroup.events"))
                        .is_ok_and(|events| events.lines().any(|line| line == "populated 1"))
                }))
        {
            return Err(InitError::NoScope(
                "delegated scope keeper is not ready".to_owned(),
            ));
        }
        Ok(())
    }

    fn is_systemd_delegated_root(root: &Path) -> bool {
        let Ok(mount) = cgroup2_mount_point() else {
            return false;
        };
        let manager = systemd_user_manager_path();
        let hierarchy = mount.join(manager.strip_prefix("/").unwrap_or(&manager));
        root.starts_with(hierarchy)
            && root
                .parent()
                .and_then(Path::file_name)
                .is_some_and(|unit| unit == "afdesk-root.service")
            && root
                .file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| {
                    name == "afdesk"
                        || (cfg!(feature = "test-seams") && name.starts_with("afdesk-unfixed-"))
                })
    }

    pub fn pid_cgroup_rel(pid: u32) -> io::Result<String> {
        let text = fs::read_to_string(format!("/proc/{pid}/cgroup"))?;
        parse_self_cgroup_v2(&text)
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "no cgroup v2 entry"))
    }

    /// Return the relative path under `root` (`run-.../...`, `role-.../...`,
    /// `start-...`) if the calling process's `/proc/self/cgroup` is inside
    /// `root`, resolving `root` via its opened fd (`/proc/self/fd` + `mnt_id`).
    pub fn self_scope_rel(root: &Root) -> io::Result<Option<String>> {
        let fd_path = fd_kernel_path(&root.dir)?;
        let mnt_id = fd_mount_id(&root.dir)?;
        let mountinfo = fs::read_to_string("/proc/self/mountinfo")?;
        let proc_cg = fs::read_to_string("/proc/self/cgroup")?;
        Ok(relative_under_root(
            &fd_path,
            Some(mnt_id),
            &mountinfo,
            &proc_cg,
        ))
    }

    fn role_scope_dir_name(role: &str, project: &str) -> io::Result<String> {
        if !matches!(role, "pm" | "orchestrator") {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("invalid role name: {role:?}"),
            ));
        }
        validate_component(project, "project")?;
        if project.contains('.') {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("invalid role project id: {project:?}"),
            ));
        }
        Ok(format!("role-{role}-{project}"))
    }

    fn parse_role_cgroup_v2(proc_cgroup: &str) -> Option<(String, String, Option<String>)> {
        let self_cg = parse_self_cgroup_v2(proc_cgroup)?;
        let segs: Vec<&str> = self_cg.split('/').filter(|s| !s.is_empty()).collect();
        for (idx, seg) in segs.iter().enumerate() {
            if let Some((role, project)) = parse_role_scope_name(seg) {
                let child = segs.get(idx + 1).copied();
                return Some((
                    role.to_owned(),
                    project.to_owned(),
                    child.map(str::to_owned),
                ));
            }
        }
        None
    }

    /// Return `(role, project, leaf)` if `/proc/self/cgroup` is inside `role-<role>-<project>`.
    pub fn self_role_cgroup() -> io::Result<Option<(String, String, Option<String>)>> {
        let proc_cg = fs::read_to_string("/proc/self/cgroup")?;
        Ok(parse_role_cgroup_v2(&proc_cg))
    }

    /// Return `(run, leaf)` if the calling process's `/proc/self/cgroup` is inside
    /// `<root>/run-<run>/<leaf>`.
    pub fn self_leaf(root: &Root) -> io::Result<Option<(String, String)>> {
        Ok(self_scope_rel(root)?.and_then(|rel| parse_run_leaf(&rel)))
    }

    /// True if `pid` is currently inside `<root>/run-<run>` (strictly scoped to THAT run,
    /// NEVER walking above `run-<run>`) AND `cgroup.events` has `frozen 1` at `run-<run>`
    /// or a descendant sub-cgroup along `pid`'s cgroup path (CONTRACTS.md §6.5(d)).
    pub fn pid_in_frozen_scope(root: &Root, run: &str, pid: u32) -> io::Result<bool> {
        validate_component(run, "run")?;
        let fd_path = fd_kernel_path(&root.dir)?;
        let mnt_id = fd_mount_id(&root.dir)?;
        let mountinfo = fs::read_to_string("/proc/self/mountinfo")?;
        let proc_cg = match fs::read_to_string(format!("/proc/{pid}/cgroup")) {
            Ok(s) => s,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(false),
            Err(e) => return Err(e),
        };
        let Some(rel) = relative_under_root(&fd_path, Some(mnt_id), &mountinfo, &proc_cg) else {
            return Ok(false);
        };
        let expected_scope = format!("run-{run}");
        let sub_rel = if rel == expected_scope {
            ""
        } else if let Some(rest) = rel.strip_prefix(&format!("{expected_scope}/")) {
            rest
        } else {
            return Ok(false);
        };
        let dir_flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
        let mut cur = match openat(&root.dir, expected_scope.as_str(), dir_flags, Mode::empty()) {
            Ok(fd) => fd,
            Err(errno) if is_removed_errno(errno) => return Ok(false),
            Err(errno) => return Err(errno.into()),
        };
        if has_frozen_event(&cur)? {
            return Ok(true);
        }
        for comp in sub_rel.split('/').filter(|s| !s.is_empty()) {
            validate_component(comp, "cgroup_sub")?;
            cur = match openat(&cur, comp, dir_flags, Mode::empty()) {
                Ok(fd) => fd,
                Err(errno) if is_removed_errno(errno) => return Ok(false),
                Err(errno) => return Err(errno.into()),
            };
            if has_frozen_event(&cur)? {
                return Ok(true);
            }
        }
        Ok(false)
    }

    fn has_frozen_event(dir_fd: &OwnedFd) -> io::Result<bool> {
        use std::io::Read as _;
        let fd = match openat(
            dir_fd,
            "cgroup.events",
            OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
            Mode::empty(),
        ) {
            Ok(fd) => fd,
            Err(errno) if is_removed_errno(errno) => return Ok(false),
            Err(errno) => return Err(errno.into()),
        };
        let mut s = String::new();
        File::from(fd).take(4096).read_to_string(&mut s)?;
        Ok(s.lines().any(|l| l.trim() == "frozen 1"))
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn absent_or_empty_checks_original_cgroup_identity() {
            let tmp =
                std::env::temp_dir().join(format!("af-leaf-stop-proof-{}", std::process::id()));
            let path = tmp.join("task-t1-1");
            std::fs::create_dir_all(&path).unwrap();
            let open_dir = |path: &Path| open(path, DIR_NOFOLLOW_FLAGS, Mode::empty()).unwrap();
            let leaf = Leaf {
                dir: open_dir(&path),
                parent: open_dir(&tmp),
                name: "task-t1-1".into(),
            };
            let events = path.join("cgroup.events");
            std::fs::write(&events, b"populated 1\n").unwrap();
            assert!(!leaf.absent_or_empty().unwrap());
            std::fs::write(&events, b"invalid events\n").unwrap();
            assert!(leaf.absent_or_empty().is_err());
            std::fs::write(&events, b"populated 0\n").unwrap();
            assert!(leaf.absent_or_empty().unwrap());

            let renamed = tmp.join("renamed");
            std::fs::rename(&path, &renamed).unwrap();
            assert!(!leaf.absent_or_empty().unwrap());
            std::fs::create_dir(&path).unwrap();
            std::fs::write(&events, b"populated 0\n").unwrap();
            assert!(!leaf.absent_or_empty().unwrap());
            std::fs::remove_dir_all(&path).unwrap();
            std::fs::remove_dir_all(&renamed).unwrap();
            assert!(leaf.absent_or_empty().unwrap());
            std::fs::remove_dir(&tmp).unwrap();
        }

        #[test]
        fn role_cgroup_v2_keeps_all_descendants_inside_role_scope() {
            assert_eq!(
                parse_role_cgroup_v2("0::/afdesk/role-pm-p1/session-1\n"),
                Some((
                    "pm".to_owned(),
                    "p1".to_owned(),
                    Some("session-1".to_owned())
                ))
            );
            assert_eq!(
                parse_role_cgroup_v2("0::/afdesk/role-pm-p1/custom-leaf/nested\n"),
                Some((
                    "pm".to_owned(),
                    "p1".to_owned(),
                    Some("custom-leaf".to_owned())
                ))
            );
            assert_eq!(
                parse_role_cgroup_v2("0::/afdesk/role-orchestrator-global/sub.slice\n"),
                Some((
                    "orchestrator".to_owned(),
                    "global".to_owned(),
                    Some("sub.slice".to_owned())
                ))
            );
            assert_eq!(
                parse_role_cgroup_v2("0::/afdesk/role-pm-p1\n"),
                Some(("pm".to_owned(), "p1".to_owned(), None))
            );
            assert_eq!(
                parse_role_cgroup_v2("0::/user.slice/role-pm-p1.scope\n"),
                None
            );
        }

        #[test]
        fn start_scope_scan_respects_deadline_and_filters_root_entries() {
            let path = std::env::temp_dir().join(format!("af-start-scan-{}", std::process::id()));
            for name in ["start-b", "run-other", "start-a"] {
                fs::create_dir_all(path.join(name)).unwrap();
            }
            let dir = open(&path, DIR_NOFOLLOW_FLAGS, Mode::empty()).unwrap();
            assert_eq!(
                list_child_dirs_matching(&dir, "start-", Some(Instant::now())).unwrap(),
                (Vec::new(), false)
            );
            assert_eq!(
                list_child_dirs_matching(
                    &dir,
                    "start-",
                    Some(Instant::now() + Duration::from_secs(2))
                )
                .unwrap(),
                (vec!["start-a".to_owned(), "start-b".to_owned()], true)
            );
            fs::remove_dir_all(path).unwrap();
        }

        #[test]
        fn mountinfo_and_default_root_parsing() {
            let mi = "35 29 0:30 / /sys/fs/cgroup rw,nosuid,nodev,noexec,relatime shared:8 - cgroup2 cgroup2 rw,nsdelegate\n";
            assert_eq!(
                select_default_root(
                    mi,
                    "0::/user.slice/user-501.slice/session-4.scope",
                    |_, _| true,
                )
                .unwrap(),
                (
                    PathBuf::from("/sys/fs/cgroup/user.slice/user-501.slice/afdesk"),
                    35
                )
            );
            // Caller at mount root (rel.is_empty()) has no visible parent -> NoScope.
            assert!(matches!(
                select_default_root(mi, "0::/", |_, _| true),
                Err(InitError::NoScope(_))
            ));
            assert!(matches!(
                select_default_root("35 29 0:1 / /proc rw - proc proc rw\n", "0::/a", |_, _| {
                    true
                }),
                Err(InitError::NoScope(_))
            ));
            // Unrelated bind mount must NOT be chosen as fallback.
            let sub_only = "40 29 0:30 /other /mnt/other-cg rw - cgroup2 cgroup2 rw\n";
            assert!(
                select_default_root(sub_only, "0::/user.slice/session-1.scope", |_, _| true)
                    .is_err(),
                "unrelated cgroup2 mount must be refused"
            );
            // Caller at sub-mount root (rel.is_empty()) -> NoScope.
            assert!(matches!(
                select_default_root(sub_only, "0::/other", |_, _| true),
                Err(InitError::NoScope(_))
            ));
            // Matching sub-mount with visible parent works.
            assert_eq!(
                select_default_root(sub_only, "0::/other/work/shell", |_, _| true).unwrap(),
                (PathBuf::from("/mnt/other-cg/work/afdesk"), 40)
            );
            // Mount verifier rejecting mismatched mnt_id refuses mount.
            assert!(matches!(
                select_default_root(sub_only, "0::/other/work/shell", |_, _| false),
                Err(InitError::NoScope(_))
            ));
            // When mount_id is Some(missing_id), root_cgroup_rel_from must NOT fall back to path match.
            assert_eq!(
                root_cgroup_rel_from(Path::new("/sys/fs/cgroup/afdesk"), Some(9999), mi),
                None
            );
        }

        #[test]
        fn relative_and_self_leaf_parsing_preserves_whitespace() {
            let mi = "35 29 0:30 / /sys/fs/cgroup rw - cgroup2 cgroup2 rw\n\
                      99 29 0:30 / /tmp/alias\\040cg rw - cgroup2 cgroup2 rw\n";
            let root = Path::new("/sys/fs/cgroup/afdesk-dev/afdesk");
            let rel = relative_under_root(
                root,
                Some(35),
                mi,
                "0::/afdesk-dev/afdesk/run-0192f3a4/worker-1\n",
            )
            .unwrap();
            assert_eq!(
                parse_run_leaf(&rel),
                Some(("0192f3a4".to_owned(), "worker-1".to_owned()))
            );
            // Trailing space in a leaf name is preserved (only \r/\n stripped).
            let rel_ws = relative_under_root(
                root,
                Some(35),
                mi,
                "0::/afdesk-dev/afdesk/run-0192f3a4/leaf \n",
            )
            .unwrap();
            assert_eq!(
                parse_run_leaf(&rel_ws),
                Some(("0192f3a4".to_owned(), "leaf ".to_owned()))
            );
            // Literal " (deleted)" in a live leaf name is NOT stripped.
            let rel_del = relative_under_root(
                root,
                Some(35),
                mi,
                "0::/afdesk-dev/afdesk/run-0192f3a4/leaf (deleted)\n",
            )
            .unwrap();
            assert_eq!(
                parse_run_leaf(&rel_del),
                Some(("0192f3a4".to_owned(), "leaf (deleted)".to_owned()))
            );
            // Nested sub-cgroup inside a leaf still identifies the leaf.
            let nested = relative_under_root(
                root,
                Some(35),
                mi,
                "0::/afdesk-dev/afdesk/run-0192f3a4/worker-1/sub",
            )
            .unwrap();
            assert_eq!(
                parse_run_leaf(&nested),
                Some(("0192f3a4".to_owned(), "worker-1".to_owned()))
            );
            // Sibling prefix must NOT match.
            assert_eq!(
                relative_under_root(
                    root,
                    Some(35),
                    mi,
                    "0::/afdesk-dev/afdesk-other/run-0192f3a4/worker-1"
                ),
                None
            );
            // Start scope is under root, but not a run leaf.
            let start_rel = relative_under_root(
                root,
                Some(35),
                mi,
                "0::/afdesk-dev/afdesk/start-0192f3a4abcd",
            )
            .unwrap();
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
        fn init_fails_cleanly_on_missing_prereqs_and_symlinked_state() {
            let tmp = std::env::temp_dir().join(format!(
                "af-k1-unit-{}-{}",
                std::process::id(),
                SEQ.fetch_add(1, Ordering::Relaxed)
            ));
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
                false,
                false,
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
                check_landlock(crate::Backend::Unavailable { abi: Some(2) }, false),
                Err(InitError::NoScope(_))
            ));
            assert!(matches!(
                check_landlock(crate::Backend::Unavailable { abi: None }, false),
                Err(InitError::NoScope(_))
            ));

            // Symlinked state directory is rejected by write_scope_json (O_NOFOLLOW).
            let real_state = tmp.join("real-state");
            fs::create_dir_all(&real_state).unwrap();
            let link_state = tmp.join("link-state");
            std::os::unix::fs::symlink(&real_state, &link_state).unwrap();
            let cfg = ScopeJson {
                schema: SCOPE_SCHEMA,
                root: PathBuf::from("/sys/fs/cgroup/afdesk"),
                grade: GRADE_A.to_owned(),
                delegated: false,
                state_root: None,
                path_env: None,
            };
            assert!(write_scope_json(&link_state, &cfg, || {}).is_err());
            assert!(
                write_scope_json(
                    &PathBuf::from(format!("{}/", link_state.display())),
                    &cfg,
                    || {}
                )
                .is_err()
            );
            assert!(write_scope_json(&link_state.join("."), &cfg, || {}).is_err());
            assert!(!real_state.join("scope.json").exists());

            // Ancestral symlink (e.g. /home -> /var/home) succeeds while
            // enforcing O_NOFOLLOW on newly created sub-components.
            let real_home = tmp.join("real-home");
            fs::create_dir_all(&real_home).unwrap();
            let home_link = tmp.join("home-link");
            std::os::unix::fs::symlink(&real_home, &home_link).unwrap();
            let nested_state = home_link.join("nested").join("state");
            let mut disarmed = false;
            write_scope_json(&nested_state, &cfg, || disarmed = true).unwrap();
            assert!(disarmed);
            let read_back = read_scope_json_validated(&nested_state, false, false)
                .unwrap()
                .expect("scope.json readable through ancestral symlink");
            assert_eq!(read_back, cfg);

            let _ = fs::remove_dir_all(&tmp);
        }

        #[test]
        fn from_run_requires_state_root_and_never_creates_missing_root() {
            let tmp = std::env::temp_dir().join(format!(
                "af-k1-fromrun-{}-{}",
                std::process::id(),
                SEQ.fetch_add(1, Ordering::Relaxed)
            ));
            let _ = fs::remove_dir_all(&tmp);
            fs::create_dir_all(&tmp).unwrap();

            // Missing state_root in run scope.json is rejected.
            let run_no_sr = tmp.join("run-no-sr");
            fs::create_dir_all(&run_no_sr).unwrap();
            fs::write(
                run_no_sr.join("scope.json"),
                r#"{"schema":1,"root":"/sys/fs/cgroup/nonexistent-afdesk-k1","grade":"A"}"#,
            )
            .unwrap();
            let err = Root::from_run(&run_no_sr).unwrap_err();
            assert_eq!(err.kind(), io::ErrorKind::InvalidData);

            // Missing cgroup root directory returns NotFound without creating it.
            let missing_root = tmp.join("should-not-be-created");
            let run_ok_json = tmp.join("run-missing-root");
            fs::create_dir_all(&run_ok_json).unwrap();
            fs::write(
                run_ok_json.join("scope.json"),
                format!(
                    r#"{{"schema":1,"root":"{}","grade":"A","state_root":"{}"}}"#,
                    missing_root.display(),
                    tmp.display()
                ),
            )
            .unwrap();
            let err = Root::from_run(&run_ok_json).unwrap_err();
            assert_eq!(err.kind(), io::ErrorKind::NotFound);
            assert!(
                !missing_root.exists(),
                "from_run must NEVER create missing root directory"
            );

            let _ = fs::remove_dir_all(&tmp);
        }

        #[test]
        fn kill_dirfd_does_not_claim_empty_when_cgroup_kill_missing_on_populated_dir() {
            let tmp = std::env::temp_dir().join(format!(
                "af-k1-kill-{}-{}",
                std::process::id(),
                SEQ.fetch_add(1, Ordering::Relaxed)
            ));
            let _ = fs::remove_dir_all(&tmp);
            fs::create_dir_all(&tmp).unwrap();
            fs::write(tmp.join("cgroup.events"), "populated 1\nfrozen 0\n").unwrap();
            let fd = open_dir_nofollow(&tmp).unwrap();
            // No cgroup.kill file present while populated 1 -> MUST return Err, never Ok(true).
            let res = kill_dirfd(&fd, Instant::now() + Duration::from_secs(1));
            assert!(
                res.is_err(),
                "missing cgroup.kill on populated dir must error, got {res:?}"
            );
            // Already-expired deadline returns Ok(false) without touching cgroup.kill.
            let expired = Instant::now()
                .checked_sub(Duration::from_secs(1))
                .unwrap_or_else(Instant::now);
            let res_exp = kill_dirfd(&fd, expired);
            assert!(!res_exp.unwrap());

            // Existing directory missing cgroup.events must NEVER return Ok(true).
            let no_events = tmp.join("no-events");
            fs::create_dir_all(&no_events).unwrap();
            let no_events_fd = open_dir_nofollow(&no_events).unwrap();
            assert!(!is_dir_gone(&no_events_fd).unwrap());
            assert!(
                check_empty_or_gone(&no_events_fd).is_err(),
                "existing dir missing cgroup.events must error, never Ok(true)"
            );
            assert!(
                kill_dirfd(&no_events_fd, Instant::now() + Duration::from_secs(1)).is_err(),
                "kill_dirfd on existing dir missing cgroup.events must error"
            );

            // A real directory literally named "... (deleted)" is NOT treated as deleted.
            let lit_del = tmp.join("keep (deleted)");
            fs::create_dir_all(&lit_del).unwrap();
            let lit_fd = open_dir_nofollow(&lit_del).unwrap();
            assert!(!is_dir_gone(&lit_fd).unwrap());
            assert_eq!(fd_kernel_path(&lit_fd).unwrap(), lit_del);

            // An actually unlinked directory IS detected as gone.
            let gone_dir = tmp.join("to-remove");
            fs::create_dir_all(&gone_dir).unwrap();
            let gone_fd = open_dir_nofollow(&gone_dir).unwrap();
            fs::remove_dir(&gone_dir).unwrap();
            assert!(is_dir_gone(&gone_fd).unwrap());
            assert!(check_empty_or_gone(&gone_fd).unwrap());

            // Non-grade-A scope.json maps to InitError::NoScope in ensure_from_run.
            let run_bad_grade = tmp.join("run-grade-b");
            fs::create_dir_all(&run_bad_grade).unwrap();
            fs::write(
                run_bad_grade.join("scope.json"),
                format!(
                    r#"{{"schema":1,"root":"/sys/fs/cgroup/afdesk","grade":"B","state_root":"{}"}}"#,
                    tmp.display()
                ),
            )
            .unwrap();
            assert!(matches!(
                Root::ensure_from_run(&run_bad_grade),
                Err(InitError::NoScope(_))
            ));

            // Leaf::remove returns Ok(false) when inode was replaced at parent/name.
            let parent_dir2 = tmp.join("replace-parent-2");
            let leaf_dir2 = parent_dir2.join("leaf-b");
            fs::create_dir_all(&leaf_dir2).unwrap();
            fs::write(leaf_dir2.join("cgroup.events"), "populated 0\nfrozen 0\n").unwrap();
            let leaf_handle2 = Leaf {
                dir: open_dir_nofollow(&leaf_dir2).unwrap(),
                parent: open_dir_nofollow(&parent_dir2).unwrap(),
                name: "leaf-b".to_owned(),
            };
            let moved = parent_dir2.join("leaf-b-old");
            fs::rename(&leaf_dir2, &moved).unwrap();
            fs::create_dir(&leaf_dir2).unwrap();
            assert!(
                !leaf_handle2.remove().unwrap(),
                "remove() must return Ok(false) when name now points to a different inode"
            );
            assert!(leaf_dir2.is_dir(), "new directory must NOT be removed");

            // Leaf::remove also returns Ok(false) when orig dir was deleted AND replaced by a new dir.
            let parent_dir3 = tmp.join("replace-parent-3");
            let leaf_dir3 = parent_dir3.join("leaf-c");
            fs::create_dir_all(&leaf_dir3).unwrap();
            let leaf_handle3 = Leaf {
                dir: open_dir_nofollow(&leaf_dir3).unwrap(),
                parent: open_dir_nofollow(&parent_dir3).unwrap(),
                name: "leaf-c".to_owned(),
            };
            fs::remove_dir(&leaf_dir3).unwrap();
            fs::create_dir(&leaf_dir3).unwrap();
            assert!(
                !leaf_handle3.remove().unwrap(),
                "remove() must return Ok(false) when deleted dir was replaced by new inode"
            );
            assert!(leaf_dir3.is_dir(), "replacement directory must remain");

            // write_kill_or_confirm_empty rejects missing cgroup.kill on live dir even when populated 0.
            let empty_no_kill = tmp.join("empty-no-kill");
            fs::create_dir_all(&empty_no_kill).unwrap();
            fs::write(
                empty_no_kill.join("cgroup.events"),
                "populated 0\nfrozen 0\n",
            )
            .unwrap();
            let empty_no_kill_fd = open_dir_nofollow(&empty_no_kill).unwrap();
            assert!(
                write_kill_or_confirm_empty(&empty_no_kill_fd).is_err(),
                "missing cgroup.kill on live dir must error even when populated 0"
            );

            // CreatedDirs::drop does NOT unlink a root concurrently published in scope.json.
            let guard_state = tmp.join("guard-state");
            let guard_root = tmp.join("guard-root");
            fs::create_dir_all(&guard_state).unwrap();
            fs::create_dir_all(&guard_root).unwrap();
            let guard_parent_fd = open_dir_nofollow(&tmp).unwrap();
            let guard_root_fd = open_dir_nofollow(&guard_root).unwrap();
            let guard_cfg = ScopeJson {
                schema: SCOPE_SCHEMA,
                root: guard_root.clone(),
                grade: GRADE_A.to_owned(),
                delegated: false,
                state_root: None,
                path_env: None,
            };
            write_scope_json(&guard_state, &guard_cfg, || {}).unwrap();
            {
                let mut cd = CreatedDirs::new();
                cd.push(&guard_parent_fd, "guard-root".to_owned(), &guard_root_fd)
                    .unwrap();
                cd.guard_against_published(guard_state.clone(), guard_root.clone());
            }
            assert!(
                guard_root.is_dir(),
                "CreatedDirs::drop must NOT delete a root concurrently published in scope.json"
            );

            // Stale probe owner detection.
            assert!(probe_owner_is_dead(".afdesk-init-probe-4000000-1-0"));
            let my_pid = std::process::id();
            let my_start = proc_stat_start_time(my_pid).unwrap().1;
            assert!(!probe_owner_is_dead(&format!(
                ".afdesk-init-probe-{my_pid}-{my_start}-0"
            )));

            let _ = fs::remove_dir_all(&tmp);
        }
    }
}

#[cfg(not(target_os = "linux"))]
mod stub {
    use std::fs;
    use std::io::{self, Write};
    use std::path::{Path, PathBuf};
    use std::time::Instant;

    use serde_json::json;

    use super::{
        GRADE_C, GRADE_D, InitError, SCOPE_SCHEMA, read_scope_json_validated,
        validate_abs_no_parent,
    };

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

    pub fn cgroup2_mount_point() -> io::Result<PathBuf> {
        unsupported()
    }

    pub fn current_process_cgroup_path() -> io::Result<PathBuf> {
        unsupported()
    }

    pub fn is_under_systemd_user_manager() -> bool {
        false
    }

    pub fn pid_cgroup_rel(_pid: u32) -> io::Result<String> {
        unsupported()
    }

    pub fn join_self_hint(_root: &Root) -> Option<String> {
        None
    }

    impl Root {
        pub fn from_run(run_dir: &Path) -> io::Result<Option<Root>> {
            match read_scope_json_validated(run_dir, false, true)? {
                None => Ok(None),
                Some(cfg) => {
                    if cfg.grade == GRADE_D || cfg.grade == GRADE_C {
                        Ok(Some(Root {
                            path: cfg.root,
                            grade: cfg.grade,
                        }))
                    } else {
                        unsupported()
                    }
                }
            }
        }

        pub fn from_template(state: &Path) -> io::Result<Option<Root>> {
            match read_scope_json_validated(state, true, false)? {
                None => Ok(None),
                Some(cfg) => {
                    if cfg.grade == GRADE_D || cfg.grade == GRADE_C {
                        Ok(Some(Root {
                            path: cfg.root,
                            grade: cfg.grade,
                        }))
                    } else {
                        unsupported()
                    }
                }
            }
        }

        pub fn open_existing_path(path: &Path) -> io::Result<Option<Root>> {
            Ok(Some(Root {
                path: path.to_path_buf(),
                grade: GRADE_D.to_owned(),
            }))
        }

        pub fn open_recorded_path(_path: &Path) -> io::Result<Option<Root>> {
            unsupported()
        }

        pub fn ensure_from_run(run_dir: &Path) -> Result<Option<Root>, InitError> {
            Self::ensure_from_dir(run_dir, false, true)
        }

        pub fn ensure_from_template(state: &Path) -> Result<Option<Root>, InitError> {
            Self::ensure_from_dir(state, true, false)
        }

        fn ensure_from_dir(
            dir: &Path,
            allow_missing_dir: bool,
            require_state_root: bool,
        ) -> Result<Option<Root>, InitError> {
            let res = read_scope_json_validated(dir, allow_missing_dir, require_state_root)
                .map_err(|e| {
                    if e.kind() == io::ErrorKind::Unsupported {
                        InitError::NoScope(e.to_string())
                    } else {
                        InitError::Io(e)
                    }
                })?;
            match res {
                None => Ok(None),
                Some(cfg) => {
                    if cfg.grade == GRADE_D || cfg.grade == GRADE_C {
                        Ok(Some(Root {
                            path: cfg.root,
                            grade: cfg.grade,
                        }))
                    } else {
                        Err(InitError::NoScope(
                            "Grade A requires cgroups v2 on Linux".to_owned(),
                        ))
                    }
                }
            }
        }

        pub fn init(state: &Path, root: Option<&Path>) -> io::Result<Root> {
            Self::init_checked(state, root).map_err(io::Error::from)
        }

        pub fn init_checked(state: &Path, root: Option<&Path>) -> Result<Root, InitError> {
            Self::init_checked_with_grade(state, root, None)
        }

        pub fn init_checked_with_grade(
            state: &Path,
            root: Option<&Path>,
            grade_opt: Option<&str>,
        ) -> Result<Root, InitError> {
            let grade = grade_opt.unwrap_or(GRADE_D);
            if grade != GRADE_D {
                return Err(InitError::NoScope(format!(
                    "macOS supports Grade D execution scope only (requested {grade:?})"
                )));
            }
            let target = match root {
                Some(r) => {
                    validate_abs_no_parent(r, "root").map_err(InitError::Io)?;
                    fs::create_dir_all(r).map_err(InitError::Io)?;
                    r.to_path_buf()
                }
                None => {
                    let d = state.join("afdesk");
                    fs::create_dir_all(&d).map_err(InitError::Io)?;
                    d
                }
            };
            fs::create_dir_all(state).map_err(InitError::Io)?;
            let dir_fd = super::open_dir_nofollow(state).map_err(InitError::Io)?;
            let payload = json!({
                "schema": SCOPE_SCHEMA,
                "root": target,
                "grade": GRADE_D,
            });
            let mut bytes = serde_json::to_vec_pretty(&payload)
                .map_err(|e| InitError::Io(io::Error::other(e)))?;
            bytes.push(b'\n');
            let tmp_name = format!(".scope.json.tmp-{}", std::process::id());
            let fd = rustix::fs::openat(
                &dir_fd,
                &tmp_name,
                rustix::fs::OFlags::WRONLY
                    | rustix::fs::OFlags::CREATE
                    | rustix::fs::OFlags::TRUNC
                    | rustix::fs::OFlags::NOFOLLOW
                    | rustix::fs::OFlags::CLOEXEC,
                rustix::fs::Mode::from_raw_mode(0o600),
            )
            .map_err(|e| InitError::Io(e.into()))?;
            let mut file = fs::File::from(fd);
            file.write_all(&bytes).map_err(InitError::Io)?;
            file.sync_all().map_err(InitError::Io)?;
            drop(file);
            rustix::fs::renameat(&dir_fd, &tmp_name, &dir_fd, "scope.json")
                .map_err(|e| InitError::Io(e.into()))?;
            rustix::fs::fsync(&dir_fd).map_err(|e| InitError::Io(e.into()))?;
            Ok(Root {
                path: target,
                grade: GRADE_D.to_owned(),
            })
        }

        pub fn init_grade_c(
            _state: &Path,
            _root: Option<&Path>,
        ) -> Result<(PathBuf, String, Option<String>), InitError> {
            Err(InitError::NoScope(
                "Grade C is only supported on Linux".to_owned(),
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

        pub fn scope(&self, run: &str) -> io::Result<Scope> {
            #[cfg(target_os = "macos")]
            if self.grade != GRADE_D {
                return unsupported();
            }
            Ok(Scope {
                run: run.to_owned(),
            })
        }

        pub fn open_scope(&self, _run: &str) -> io::Result<Option<Scope>> {
            Ok(None)
        }

        pub fn scopes(&self) -> io::Result<Vec<String>> {
            Ok(Vec::new())
        }

        pub fn role_scope(&self, _role: &str, _project: &str) -> io::Result<Scope> {
            unsupported()
        }

        pub fn open_role_scope(&self, _role: &str, _project: &str) -> io::Result<Option<Scope>> {
            Ok(None)
        }

        pub fn role_scopes(&self) -> io::Result<Vec<(String, String)>> {
            Ok(Vec::new())
        }

        pub fn start_scope(&self, request_id: &str) -> io::Result<Leaf> {
            Ok(Leaf {
                name: format!("start-{request_id}"),
            })
        }

        pub fn start_scope_with_prefix(
            &self,
            request_id: &str,
            _legacy_prefix_12: bool,
        ) -> io::Result<Leaf> {
            self.start_scope(request_id)
        }

        pub fn open_start_scope(&self, _request_id: &str) -> io::Result<Option<Leaf>> {
            Ok(None)
        }

        pub fn open_start_scope_with_prefix(
            &self,
            request_id: &str,
            _legacy_prefix_12: bool,
        ) -> io::Result<Option<Leaf>> {
            self.open_start_scope(request_id)
        }

        pub fn start_scopes(&self) -> io::Result<Vec<String>> {
            Ok(Vec::new())
        }

        pub fn start_scopes_until(&self, _deadline: Instant) -> io::Result<(Vec<String>, bool)> {
            Ok((Vec::new(), true))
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

        pub fn leaf(&self, name: &str) -> io::Result<Leaf> {
            Ok(Leaf {
                name: name.to_owned(),
            })
        }

        pub fn open_leaf(&self, _name: &str) -> io::Result<Option<Leaf>> {
            Ok(None)
        }

        pub fn leaves(&self) -> io::Result<Vec<Leaf>> {
            Ok(Vec::new())
        }

        pub fn members(&self) -> io::Result<Vec<u32>> {
            Ok(Vec::new())
        }

        pub fn populated(&self) -> io::Result<bool> {
            Ok(false)
        }

        pub fn freeze_nowait(&self) -> io::Result<()> {
            Ok(())
        }

        pub fn wait_frozen(&self, _deadline: Instant) -> io::Result<bool> {
            Ok(true)
        }

        pub fn thaw(&self) -> io::Result<()> {
            Ok(())
        }

        pub fn frozen(&self) -> io::Result<bool> {
            Ok(false)
        }

        pub fn kill(&self, _deadline: Instant) -> io::Result<bool> {
            Ok(true)
        }

        pub fn remove(&self) -> io::Result<bool> {
            Ok(true)
        }

        pub fn remove_until(&self, _deadline: Instant) -> io::Result<bool> {
            Ok(true)
        }
    }

    impl Leaf {
        pub fn name(&self) -> &str {
            &self.name
        }

        pub fn is_gone(&self) -> io::Result<bool> {
            Ok(true)
        }

        pub fn try_clone(&self) -> io::Result<Leaf> {
            Ok(Leaf {
                name: self.name.clone(),
            })
        }

        pub fn join_self(&self) -> io::Result<()> {
            Ok(())
        }

        pub fn members(&self) -> io::Result<Vec<u32>> {
            Ok(Vec::new())
        }

        pub fn populated(&self) -> io::Result<bool> {
            Ok(false)
        }

        pub fn absent_or_empty(&self) -> io::Result<bool> {
            unsupported()
        }

        pub fn kill(&self, _deadline: Instant) -> io::Result<bool> {
            Ok(true)
        }

        pub fn remove(&self) -> io::Result<bool> {
            Ok(true)
        }

        pub fn remove_until(&self, _deadline: Instant) -> io::Result<bool> {
            Ok(true)
        }
    }

    pub fn self_role_cgroup() -> io::Result<Option<(String, String, Option<String>)>> {
        Ok(None)
    }

    pub fn self_leaf(_root: &Root) -> io::Result<Option<(String, String)>> {
        Ok(None)
    }

    pub fn self_scope_rel(_root: &Root) -> io::Result<Option<String>> {
        Ok(None)
    }

    pub fn pid_in_frozen_scope(_root: &Root, _run: &str, _pid: u32) -> io::Result<bool> {
        Ok(false)
    }
}

#[cfg(target_os = "linux")]
pub use linux::{
    Leaf, Root, Scope, cgroup2_mount_point, current_process_cgroup_path,
    is_under_systemd_user_manager, join_self_hint, pid_cgroup_rel, pid_in_frozen_scope,
    proc_locks_readable, self_leaf, self_role_cgroup, self_scope_rel, systemd_user_manager_path,
};
#[cfg(not(target_os = "linux"))]
pub use stub::{
    Leaf, Root, Scope, cgroup2_mount_point, current_process_cgroup_path,
    is_under_systemd_user_manager, join_self_hint, pid_cgroup_rel, pid_in_frozen_scope, self_leaf,
    self_role_cgroup, self_scope_rel,
};

#[cfg(test)]
mod common_tests {
    use super::*;
    use std::fs;
    use std::sync::atomic::{AtomicU64, Ordering};

    static TEST_SEQ: AtomicU64 = AtomicU64::new(0);

    #[test]
    fn service_shaped_manual_root_stays_manual_in_schema_one() {
        let root = "/sys/fs/cgroup/user.slice/user-501.slice/user@501.service/app.slice/afdesk-root.service/afdesk";
        let mut value = serde_json::json!({"schema": 1, "root": root, "grade": "A"});
        let manual: ScopeJson = serde_json::from_value(value.clone()).unwrap();
        assert_eq!(manual.root, Path::new(root));
        assert!(!manual.delegated);
        assert_eq!(serde_json::to_value(&manual).unwrap(), value);
        value["delegated"] = true.into();
        let delegated: ScopeJson = serde_json::from_value(value.clone()).unwrap();
        assert_eq!(delegated.root, manual.root);
        assert!(delegated.delegated);
        assert_eq!(serde_json::to_value(&delegated).unwrap(), value);
    }

    #[test]
    fn read_scope_json_allows_ancestral_symlink_and_rejects_bad_files() {
        let tmp = std::env::temp_dir().join(format!(
            "af-k1-common-{}-{}",
            std::process::id(),
            TEST_SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&tmp);
        let real_parent = tmp.join("real-parent");
        let state = real_parent.join("state");
        fs::create_dir_all(&state).unwrap();
        let sym_parent = tmp.join("sym-parent");
        std::os::unix::fs::symlink(&real_parent, &sym_parent).unwrap();
        let via_sym = sym_parent.join("state");

        // Missing scope.json -> Ok(None).
        assert_eq!(read_scope_json(&via_sym).unwrap(), None);

        // Valid scope.json read through symlinked ancestor -> Ok(Some).
        let json =
            r#"{"schema":1,"root":"/sys/fs/cgroup/afdesk","grade":"A","state_root":"/tmp/state"}"#;
        fs::write(state.join("scope.json"), json).unwrap();
        let cfg = read_scope_json_validated(&via_sym, false, true)
            .unwrap()
            .expect("valid scope.json");
        assert_eq!(cfg.root, PathBuf::from("/sys/fs/cgroup/afdesk"));
        assert_eq!(cfg.grade, GRADE_A);

        // Symlinked final state directory itself is rejected (ELOOP), including trailing / and /.
        let sym_state = tmp.join("sym-state");
        std::os::unix::fs::symlink(&state, &sym_state).unwrap();
        assert!(read_scope_json_validated(&sym_state, false, false).is_err());
        assert!(
            read_scope_json_validated(
                &PathBuf::from(format!("{}/", sym_state.display())),
                false,
                false
            )
            .is_err()
        );
        assert!(read_scope_json_validated(&sym_state.join("."), false, false).is_err());

        // Unsupported grade -> ErrorKind::Unsupported.
        fs::write(
            state.join("scope.json"),
            r#"{"schema":1,"root":"/sys/fs/cgroup/afdesk","grade":"B","state_root":"/tmp/state"}"#,
        )
        .unwrap();
        assert_eq!(
            read_scope_json_validated(&via_sym, false, true)
                .unwrap_err()
                .kind(),
            io::ErrorKind::Unsupported
        );

        let _ = fs::remove_dir_all(&tmp);
    }

    #[cfg(not(target_os = "linux"))]
    #[test]
    fn non_linux_stub_validates_scope_json_and_maps_no_scope() {
        let tmp = std::env::temp_dir().join(format!(
            "af-k1-stub-{}-{}",
            std::process::id(),
            TEST_SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&tmp);
        fs::create_dir_all(&tmp).unwrap();
        assert!(Root::from_template(&tmp).unwrap().is_none());
        fs::write(tmp.join("scope.json"), "{broken").unwrap();
        assert!(Root::from_template(&tmp).is_err());
        fs::write(
            tmp.join("scope.json"),
            r#"{"schema":1,"root":"/sys/fs/cgroup/afdesk","grade":"B","state_root":"/tmp/state"}"#,
        )
        .unwrap();
        assert!(matches!(
            Root::ensure_from_run(&tmp),
            Err(InitError::NoScope(_))
        ));
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn ensure_from_template_returns_none_without_writing_scope_json() {
        let tmp = std::env::temp_dir().join(format!(
            "af-cgroup-template-missing-{}-{}",
            std::process::id(),
            TEST_SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&tmp);
        fs::create_dir_all(&tmp).unwrap();
        assert!(Root::ensure_from_template(&tmp).unwrap().is_none());
        assert!(!tmp.join("scope.json").exists());
        let _ = fs::remove_dir_all(&tmp);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn start_scope_name_uses_full_uuid_by_default_and_prefix_only_when_legacy() {
        let r1 = "01960000-0000-7000-8000-000000000001";
        let r2 = "01960000-0000-7000-8000-000000000002";
        assert_eq!(
            super::linux::start_scope_name(r1, false).unwrap(),
            format!("start-{r1}")
        );
        assert_eq!(
            super::linux::start_scope_name(&r1.to_ascii_uppercase(), false).unwrap(),
            format!("start-{r1}")
        );
        assert_ne!(
            super::linux::start_scope_name(r1, false).unwrap(),
            super::linux::start_scope_name(r2, false).unwrap()
        );
        assert_eq!(
            super::linux::start_scope_name(r1, true).unwrap(),
            "start-01960000-000"
        );
        assert_eq!(
            super::linux::start_scope_name(r1, true).unwrap(),
            super::linux::start_scope_name(r2, true).unwrap()
        );
    }
}
