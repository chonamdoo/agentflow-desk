//! Pre-launch refusal for host configuration names the allow-list cannot
//! protect (design §9 v2.10.3 (e), ledger #321·#197).
//!
//! Landlock protects a host configuration directory (`~/.claude`, a
//! leader's `.codex`, ...) by object: a name, every link on its resolution
//! path and its resolved target that no write rule reaches cannot be
//! changed from inside the sandbox. The launch is refused before anything
//! runs, and the provider is not launchable, when separation from the
//! writable set cannot be shown:
//!
//! - **inside**: a directory walked while resolving the name (the parents of
//!   the name and of every intermediate link, and the target itself) is a
//!   writable root or lies beneath one;
//! - **contains**: a writable root lies beneath the existing target — by
//!   filesystem path, or by namespace ancestry (`..` from the root's
//!   descriptor across mount boundaries reaches the target), so a separate
//!   filesystem mounted beneath a protected directory is not "separate";
//! - a filesystem subtree mounted beneath a writable root holds a walked
//!   directory or the target;
//! - a writable root's descriptor is a deleted directory;
//! - the path cannot be resolved, or its mount cannot be identified.
//!
//! Containment is judged on objects, not on path strings: identity is
//! `(st_dev, st_ino)` and "beneath" is the path *within the filesystem*
//! (`st_dev` + the mount's root from `/proc/self/mountinfo` + the path below
//! the mount point), so a bind mount alias cannot hide an overlap. The
//! writable side is read from the descriptors the ruleset is built from
//! ([`crate::backend::Prepared::writable_roots`]) at check time, so a rename
//! of a writable root after it was opened does not unbind the check.
//!
//! Resolution follows the kernel's order: components are walked one by one,
//! each symlink is expanded where it is met and `..` is applied to the
//! already-resolved prefix; repeated `/` are ignored, while a trailing `/`
//! or a final `/.` requires a directory (a regular file there is `ENOTDIR`).

use std::ffi::{OsStr, OsString};
use std::os::fd::OwnedFd;
#[cfg(target_os = "linux")]
use std::os::fd::{AsRawFd, BorrowedFd};
use std::os::unix::ffi::OsStrExt;
#[cfg(any(target_os = "linux", target_os = "macos"))]
use std::os::unix::fs::MetadataExt;
#[cfg(target_os = "linux")]
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

/// Host configuration directory names protected under every protected
/// parent (HOME, the leader, the live worktree; ledger #197).
pub const HOST_CONFIG_NAMES: [&str; 8] = [
    ".Codex", ".agents", ".claude", ".codex", ".devin", ".gemini", ".omp", ".pi",
];

pub const AGY_ROOT_DIR: &str = ".gemini";
pub const AGY_STATE_SUBDIR: &str = "antigravity-cli";
pub const AGY_CONFIG_SUBDIR: &str = "config";
pub const AGY_SETTINGS_FILE: &str = "settings.json";

pub fn agy_protected_home_paths(caller_home: &Path) -> Vec<PathBuf> {
    let gemini = caller_home.join(AGY_ROOT_DIR);
    let mut out = vec![
        gemini.join(AGY_CONFIG_SUBDIR),
        gemini.join(AGY_STATE_SUBDIR).join(AGY_SETTINGS_FILE),
    ];
    for name in HOST_CONFIG_NAMES {
        if name != AGY_ROOT_DIR {
            out.push(caller_home.join(name));
        }
    }
    out
}

pub fn validate_agy_writable_state_dir(
    caller_home: &Path,
    candidate: &Path,
) -> Result<PathBuf, &'static str> {
    use std::path::Component;

    if !caller_home.is_absolute() || !candidate.is_absolute() {
        return Err("agy writable state dir and caller home must be absolute");
    }
    if candidate
        .components()
        .any(|c| matches!(c, Component::ParentDir | Component::CurDir))
    {
        return Err("agy writable state dir must not contain relative components");
    }
    let gemini = caller_home.join(AGY_ROOT_DIR);
    let state_base = gemini.join(AGY_STATE_SUBDIR);
    let config = gemini.join(AGY_CONFIG_SUBDIR);
    let settings = state_base.join(AGY_SETTINGS_FILE);
    if candidate == state_base || !candidate.starts_with(&state_base) {
        return Err("agy writable state dir must lie strictly beneath ~/.gemini/antigravity-cli");
    }
    if candidate == config
        || candidate.starts_with(&config)
        || candidate == settings
        || candidate.starts_with(&settings)
    {
        return Err("agy writable state dir must not overlap config or settings.json");
    }
    if let Ok(real_candidate) = std::fs::canonicalize(candidate) {
        let real_base = std::fs::canonicalize(&state_base)
            .map_err(|_| "agy state base directory could not be resolved")?;
        if real_candidate == real_base || !real_candidate.starts_with(&real_base) {
            return Err("agy writable state dir resolves outside ~/.gemini/antigravity-cli");
        }
        let real_settings = real_base.join(AGY_SETTINGS_FILE);
        if real_candidate == real_settings || real_candidate.starts_with(&real_settings) {
            return Err("agy writable state dir resolves to settings.json");
        }
        return Ok(real_candidate);
    }
    Ok(candidate.to_path_buf())
}

/// Symlink expansions allowed in one resolution (the kernel's limit).
const MAX_LINK_HOPS: usize = 40;

/// Why a protected name cannot be protected by the allow-list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Reason {
    /// A walked directory or the target is, or lies beneath, a writable root.
    InsideWritable,
    /// A writable root lies beneath the existing target.
    ContainsWritable,
    /// A writable root's descriptor is a deleted directory.
    DeletedWritable,
    /// The path or its mount could not be resolved.
    Unresolvable(String),
}

/// A protected name the launch is refused for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Conflict {
    pub name: PathBuf,
    pub resolved: PathBuf,
    /// Diagnostic only: where the writable root's descriptor points now.
    pub writable_root: PathBuf,
    pub reason: Reason,
}

impl std::fmt::Display for Conflict {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let name = self.name.display();
        let resolved = self.resolved.display();
        let root = self.writable_root.display();
        match &self.reason {
            Reason::InsideWritable => write!(
                f,
                "protected_target_writable: {name} -> {resolved} is inside writable {root}"
            ),
            Reason::ContainsWritable => write!(
                f,
                "protected_target_writable: {name} -> {resolved} contains writable {root}"
            ),
            Reason::DeletedWritable => {
                write!(
                    f,
                    "protected_target_writable: writable root {root} is deleted"
                )
            }
            Reason::Unresolvable(why) => {
                write!(f, "protected_target_unresolvable: {name}: {why}")
            }
        }
    }
}

/// The outcome of resolving one path in kernel order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Resolution {
    /// The resolved path; for a dangling path, the path it would create.
    pub path: PathBuf,
    /// Location (symlink-free parent + name) of every symlink expanded.
    pub links: Vec<PathBuf>,
    /// Every existing directory walked (symlink-free), and the target if it
    /// exists.
    pub walked: Vec<PathBuf>,
    /// Whether the resolved path exists.
    pub exists: bool,
}

enum Part {
    Parent,
    /// `.` — and a trailing `/`: the prefix must be a directory.
    Dot,
    Name(OsString),
}

fn push_parts(pending: &mut Vec<Part>, path: &OsStr) {
    let bytes = path.as_bytes();
    let mut parts: Vec<Part> = bytes
        .split(|byte| *byte == b'/')
        .filter(|word| !word.is_empty())
        .map(|word| match word {
            b"." => Part::Dot,
            b".." => Part::Parent,
            name => Part::Name(OsStr::from_bytes(name).to_owned()),
        })
        .collect();
    if bytes.len() > 1 && bytes.ends_with(b"/") {
        parts.push(Part::Dot);
    }
    pending.extend(parts.into_iter().rev());
}

fn directory_required(pending: &[Part]) -> bool {
    !pending.is_empty()
}

/// Resolve an absolute path the way the kernel does: walk components,
/// expand each symlink where it is met, apply `..` to the resolved prefix.
/// A missing component makes the rest dangling (names are appended; a `..`
/// after it, a non-directory followed by anything — including a trailing
/// `/` or `/.` — or too many links is an error).
pub fn resolve(path: &Path) -> Result<Resolution, String> {
    if !path.is_absolute() {
        return Err(format!("not absolute: {}", path.display()));
    }
    let mut pending = Vec::new();
    push_parts(&mut pending, path.as_os_str());
    let mut current = PathBuf::from("/");
    let mut walked = vec![current.clone()];
    let mut links = Vec::new();
    let mut missing = false;
    while let Some(part) = pending.pop() {
        let name = match part {
            Part::Parent if missing => {
                return Err(format!(
                    "'..' after a missing component in {}",
                    path.display()
                ));
            }
            Part::Parent => {
                current.pop();
                continue;
            }
            Part::Dot => continue,
            Part::Name(name) => name,
        };
        let candidate = current.join(&name);
        if missing {
            current = candidate;
            continue;
        }
        match std::fs::symlink_metadata(&candidate) {
            Ok(meta) if meta.file_type().is_symlink() => {
                if links.len() >= MAX_LINK_HOPS {
                    return Err(format!("too many links in {}", path.display()));
                }
                let target = std::fs::read_link(&candidate)
                    .map_err(|error| format!("{}: {error}", candidate.display()))?;
                links.push(candidate);
                if target.is_absolute() {
                    current = PathBuf::from("/");
                }
                push_parts(&mut pending, target.as_os_str());
            }
            Ok(meta) => {
                if !meta.is_dir() && directory_required(&pending) {
                    return Err(format!(
                        "not a directory (ENOTDIR): {}",
                        candidate.display()
                    ));
                }
                walked.push(candidate.clone());
                current = candidate;
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                missing = true;
                current = candidate;
            }
            Err(error) => return Err(format!("{}: {error}", candidate.display())),
        }
    }
    Ok(Resolution {
        path: current,
        links,
        walked,
        exists: !missing,
    })
}

/// `(st_dev, st_ino)`.
pub type ObjectId = (u64, u64);

/// What the check knows about one object.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Facts {
    pub id: ObjectId,
    pub is_dir: bool,
    /// The path within its filesystem (mount root + path below the mount
    /// point); together with `id.0` it is alias-free.
    pub fs_path: PathBuf,
    /// Where the descriptor points in this namespace (diagnostics).
    pub shown: PathBuf,
    pub deleted: bool,
}

impl Facts {
    /// `self` is `other` or lies beneath it in the same filesystem.
    pub fn within(&self, other: &Facts) -> bool {
        self.id == other.id || (self.id.0 == other.id.0 && self.fs_path.starts_with(&other.fs_path))
    }
}

/// A writable root as the check sees it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Root {
    pub facts: Facts,
    /// Namespace ancestors (`..` walked from the descriptor up to `/`,
    /// across mount boundaries), nearest first, excluding the root itself.
    pub ancestors: Vec<ObjectId>,
    /// Filesystem subtrees mounted somewhere beneath the root in this
    /// namespace: `(st_dev, mount root)`; writes through the root reach them.
    pub mounted_below: Vec<(u64, PathBuf)>,
}

/// A writable root whose namespace ancestry reaches `target` lies beneath
/// it, whatever the devices of the mounts in between.
pub fn contains_by_ancestry(ancestors: &[ObjectId], target: ObjectId) -> bool {
    ancestors.contains(&target)
}

/// `object` lies in a filesystem subtree mounted beneath a writable root.
pub fn within_mounted(object: &Facts, mounted_below: &[(u64, PathBuf)]) -> bool {
    mounted_below
        .iter()
        .any(|(dev, root)| object.id.0 == *dev && object.fs_path.starts_with(root))
}

#[cfg(target_os = "linux")]
fn unescape_mountinfo(bytes: &[u8]) -> PathBuf {
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'\\' {
            let digits = bytes.get(index + 1..index + 4).unwrap_or_default();
            if digits.len() == 3 && digits.iter().all(|d| (b'0'..=b'7').contains(d)) {
                let value = digits
                    .iter()
                    .fold(0u32, |acc, d| acc * 8 + u32::from(d - b'0'));
                if let Ok(byte) = u8::try_from(value) {
                    out.push(byte);
                    index += 4;
                    continue;
                }
            }
        }
        out.push(bytes[index]);
        index += 1;
    }
    PathBuf::from(OsStr::from_bytes(&out))
}

#[cfg(target_os = "linux")]
/// One `/proc/self/mountinfo` line: id, device, mount root, mount point.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MountLine {
    pub id: Vec<u8>,
    pub dev: Option<u64>,
    pub root: PathBuf,
    pub point: PathBuf,
}

#[cfg(target_os = "linux")]
fn parse_dev(field: &[u8]) -> Option<u64> {
    let text = std::str::from_utf8(field).ok()?;
    let (major, minor) = text.split_once(':')?;
    Some(libc::makedev(major.parse().ok()?, minor.parse().ok()?))
}

#[cfg(target_os = "linux")]
/// Parse mountinfo as bytes: separators and ids are ASCII, path fields are
/// restored as raw bytes, so a non-UTF-8 mount point elsewhere is harmless.
pub fn parse_mountinfo(table: &[u8]) -> Vec<MountLine> {
    table
        .split(|byte| *byte == b'\n')
        .filter_map(|line| {
            let fields: Vec<&[u8]> = line.split(|byte| *byte == b' ').collect();
            (fields.len() > 4).then(|| MountLine {
                id: fields[0].to_vec(),
                dev: parse_dev(fields[2]),
                root: unescape_mountinfo(fields[3]),
                point: unescape_mountinfo(fields[4]),
            })
        })
        .collect()
}

#[cfg(target_os = "linux")]
fn read_mountinfo() -> Result<Vec<MountLine>, String> {
    let table = std::fs::read("/proc/self/mountinfo")
        .map_err(|error| format!("/proc/self/mountinfo: {error}"))?;
    Ok(parse_mountinfo(&table))
}

#[cfg(target_os = "linux")]
const DELETED_SUFFIX: &[u8] = b" (deleted)";

#[cfg(target_os = "linux")]
fn metadata_of(fd: BorrowedFd<'_>) -> Result<std::fs::Metadata, String> {
    let raw = fd.as_raw_fd();
    let owned = fd
        .try_clone_to_owned()
        .map_err(|error| format!("fd {raw}: {error}"))?;
    std::fs::File::from(owned)
        .metadata()
        .map_err(|error| format!("fd {raw}: {error}"))
}

#[cfg(target_os = "linux")]
fn open_path(path: &Path, flags: libc::c_int) -> Result<OwnedFd, String> {
    std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_PATH | libc::O_CLOEXEC | flags)
        .open(path)
        .map(OwnedFd::from)
        .map_err(|error| format!("{}: {error}", path.display()))
}

#[cfg(target_os = "linux")]
/// Deleted means `nlink == 0`, or a ` (deleted)` mark that the name does not
/// back: a directory really named `… (deleted)` reopens to the same object.
fn is_deleted(shown: &Path, meta: &std::fs::Metadata) -> bool {
    if meta.nlink() == 0 {
        return true;
    }
    if !shown.as_os_str().as_bytes().ends_with(DELETED_SUFFIX) {
        return false;
    }
    std::fs::symlink_metadata(shown)
        .map(|again| (again.dev(), again.ino()) != (meta.dev(), meta.ino()))
        .unwrap_or(true)
}

#[cfg(target_os = "linux")]
/// Facts of an open descriptor, read now.
pub fn facts_of(fd: BorrowedFd<'_>, mounts: &[MountLine]) -> Result<Facts, String> {
    let raw = fd.as_raw_fd();
    let shown = std::fs::read_link(format!("/proc/self/fd/{raw}"))
        .map_err(|error| format!("fd {raw}: {error}"))?;
    let meta = metadata_of(fd)?;
    let deleted = is_deleted(&shown, &meta);
    let fdinfo = std::fs::read(format!("/proc/self/fdinfo/{raw}"))
        .map_err(|error| format!("fdinfo {raw}: {error}"))?;
    let mnt_id = fdinfo
        .split(|byte| *byte == b'\n')
        .find_map(|line| line.strip_prefix(b"mnt_id:"))
        .map(<[u8]>::trim_ascii)
        .ok_or_else(|| format!("fdinfo {raw}: no mnt_id"))?;
    let mount = mounts
        .iter()
        .find(|line| line.id == mnt_id)
        .ok_or_else(|| format!("fd {raw}: mount not in /proc/self/mountinfo"))?;
    let fs_path = if deleted {
        PathBuf::new()
    } else {
        let below = shown.strip_prefix(&mount.point).map_err(|_| {
            format!(
                "{} is not below its mount point {}",
                shown.display(),
                mount.point.display()
            )
        })?;
        mount.root.join(below)
    };
    Ok(Facts {
        id: (meta.dev(), meta.ino()),
        is_dir: meta.is_dir(),
        fs_path,
        shown,
        deleted,
    })
}

#[cfg(target_os = "linux")]
/// Facts of the object at a symlink-free path, read now.
fn facts_at(path: &Path, mounts: &[MountLine]) -> Result<Facts, String> {
    let fd = open_path(path, libc::O_NOFOLLOW)?;
    facts_of(std::os::fd::AsFd::as_fd(&fd), mounts)
}

#[cfg(target_os = "linux")]
/// Bound on `..` steps (deeper than any real hierarchy).
const MAX_ANCESTORS: usize = 4096;

#[cfg(target_os = "linux")]
/// Walk `..` from the descriptor (from the parent path for a non-directory)
/// to `/`, crossing mount boundaries as the kernel does.
fn namespace_ancestors(fd: BorrowedFd<'_>, facts: &Facts) -> Result<Vec<ObjectId>, String> {
    let mut current = if facts.is_dir {
        open_path(
            Path::new(&format!("/proc/self/fd/{}/..", fd.as_raw_fd())),
            libc::O_DIRECTORY,
        )?
    } else {
        let parent = facts
            .shown
            .parent()
            .ok_or_else(|| format!("{} has no parent", facts.shown.display()))?;
        open_path(parent, libc::O_DIRECTORY)?
    };
    let mut ancestors: Vec<ObjectId> = Vec::new();
    for _ in 0..MAX_ANCESTORS {
        let meta = metadata_of(std::os::fd::AsFd::as_fd(&current))?;
        let id = (meta.dev(), meta.ino());
        if ancestors.last() == Some(&id) {
            return Ok(ancestors);
        }
        ancestors.push(id);
        current = open_path(
            Path::new(&format!("/proc/self/fd/{}/..", current.as_raw_fd())),
            libc::O_DIRECTORY,
        )?;
    }
    Err(format!("{}: too many ancestors", facts.shown.display()))
}

#[cfg(target_os = "linux")]
fn root_of(fd: &OwnedFd, mounts: &[MountLine]) -> Result<Root, Conflict> {
    let borrowed = std::os::fd::AsFd::as_fd(fd);
    let facts = facts_of(borrowed, mounts)
        .map_err(|why| unresolvable(Path::new("<writable root>"), why))?;
    if facts.deleted {
        return Err(conflict(
            Path::new(""),
            Path::new(""),
            &facts.shown,
            Reason::DeletedWritable,
        ));
    }
    let ancestors = namespace_ancestors(borrowed, &facts)
        .map_err(|why| unresolvable(Path::new("<writable root>"), why))?;
    let mounted_below = if facts.is_dir {
        mounts
            .iter()
            .filter(|line| line.point != facts.shown && line.point.starts_with(&facts.shown))
            .filter_map(|line| line.dev.map(|dev| (dev, line.root.clone())))
            .collect()
    } else {
        Vec::new()
    };
    Ok(Root {
        facts,
        ancestors,
        mounted_below,
    })
}

fn conflict(name: &Path, resolved: &Path, root: &Path, reason: Reason) -> Conflict {
    Conflict {
        name: name.to_path_buf(),
        resolved: resolved.to_path_buf(),
        writable_root: root.to_path_buf(),
        reason,
    }
}

fn unresolvable(name: &Path, why: String) -> Conflict {
    conflict(name, name, Path::new(""), Reason::Unresolvable(why))
}

#[cfg(target_os = "linux")]
fn check_name(
    name: &Path,
    writable: &[Root],
    mounts: &[MountLine],
    require_exists: bool,
) -> Result<(), Conflict> {
    let resolution = resolve(name).map_err(|why| unresolvable(name, why))?;
    if require_exists && !resolution.exists {
        return Err(unresolvable(
            name,
            "mandatory authority root is absent".into(),
        ));
    }
    let mut walked = Vec::with_capacity(resolution.walked.len() + 1);
    for path in &resolution.walked {
        walked.push(facts_at(path, mounts).map_err(|why| unresolvable(name, why))?);
    }
    // The final object is opened on its own: a target reached through `/`
    // or a trailing `..` is not the last directory walked.
    let target = if resolution.exists {
        let facts = facts_at(&resolution.path, mounts).map_err(|why| unresolvable(name, why))?;
        walked.push(facts.clone());
        Some(facts)
    } else {
        None
    };
    for root in writable {
        if walked
            .iter()
            .any(|facts| facts.within(&root.facts) || within_mounted(facts, &root.mounted_below))
        {
            return Err(conflict(
                name,
                &resolution.path,
                &root.facts.shown,
                Reason::InsideWritable,
            ));
        }
        let contains = |target: &Facts| {
            target.is_dir
                && (root.facts.within(target) || contains_by_ancestry(&root.ancestors, target.id))
        };
        if target.as_ref().is_some_and(contains) {
            return Err(conflict(
                name,
                &resolution.path,
                &root.facts.shown,
                Reason::ContainsWritable,
            ));
        }
    }
    Ok(())
}

#[cfg(target_os = "linux")]
/// Refuse when a host configuration name under a protected parent cannot be
/// shown separate from the writable set (see the module documentation).
/// `writable` are the descriptors of every write rule actually granted.
pub fn check(parents: &[PathBuf], writable: &[OwnedFd]) -> Result<(), Conflict> {
    let mounts = read_mountinfo().map_err(|why| unresolvable(Path::new("<mountinfo>"), why))?;
    let mut roots = Vec::with_capacity(writable.len());
    for fd in writable {
        roots.push(root_of(fd, &mounts)?);
    }
    for parent in parents {
        for name in HOST_CONFIG_NAMES {
            check_name(&parent.join(name), &roots, &mounts, false)?;
        }
    }
    Ok(())
}

/// The real path a descriptor names now (`F_GETPATH`).
#[cfg(target_os = "macos")]
fn fd_path(fd: &OwnedFd) -> Result<PathBuf, String> {
    use std::os::fd::AsRawFd as _;
    let mut buf = vec![0u8; libc::PATH_MAX as usize + 1];
    // SAFETY: F_GETPATH writes a NUL-terminated path of at most PATH_MAX bytes.
    let rc = unsafe { libc::fcntl(fd.as_raw_fd(), libc::F_GETPATH, buf.as_mut_ptr()) };
    if rc < 0 {
        return Err(std::io::Error::last_os_error().to_string());
    }
    let end = buf.iter().position(|b| *b == 0).unwrap_or(buf.len());
    Ok(PathBuf::from(OsStr::from_bytes(&buf[..end])))
}

/// macOS (§32.x feat/1b-darwin-port, Seatbelt): writes into a protected
/// host configuration name are denied by the profile itself (its last
/// rules), so the only launch that cannot be kept safe is a writable root
/// that lies beneath a protected name — the denial would cut the run's own
/// write set. That is refused before anything runs (`ContainsWritable`).
#[cfg(target_os = "macos")]
pub fn check(parents: &[PathBuf], writable: &[OwnedFd]) -> Result<(), Conflict> {
    let mut roots = Vec::with_capacity(writable.len());
    for fd in writable {
        let path = fd_path(fd).map_err(|why| unresolvable(Path::new("<writable root>"), why))?;
        roots.push(std::fs::canonicalize(&path).unwrap_or(path));
    }
    for parent in parents {
        let base = std::fs::canonicalize(parent).unwrap_or_else(|_| parent.clone());
        for name in HOST_CONFIG_NAMES {
            let named = base.join(name);
            let target = std::fs::canonicalize(&named).ok();
            for protected in std::iter::once(&named).chain(target.as_ref()) {
                if let Some(root) = roots.iter().find(|root| root.starts_with(protected)) {
                    return Err(conflict(&named, protected, root, Reason::ContainsWritable));
                }
            }
        }
    }
    Ok(())
}

/// No separation check on this system: it refuses, so nothing is launched
/// without one.
#[cfg(not(any(target_os = "linux", target_os = "macos")))]
pub fn check(parents: &[PathBuf], _writable: &[OwnedFd]) -> Result<(), Conflict> {
    match parents.first() {
        None => Ok(()),
        Some(parent) => Err(unresolvable(
            parent,
            "the host configuration separation check is not available on this system".into(),
        )),
    }
}

/// Check whole controller-owned roots against every granted writable FD.
/// Managed launches require this in addition to host configuration checks.
#[cfg(target_os = "linux")]
pub fn check_roots(protected: &[PathBuf], writable: &[OwnedFd]) -> Result<(), Conflict> {
    check_roots_with(protected, writable, true)
}

#[cfg(target_os = "linux")]
pub fn check_optional_roots(protected: &[PathBuf], writable: &[OwnedFd]) -> Result<(), Conflict> {
    check_roots_with(protected, writable, false)
}

#[cfg(target_os = "linux")]
fn check_roots_with(
    protected: &[PathBuf],
    writable: &[OwnedFd],
    require_exists: bool,
) -> Result<(), Conflict> {
    if protected.is_empty() {
        return Ok(());
    }
    let mounts = read_mountinfo().map_err(|why| unresolvable(Path::new("<mountinfo>"), why))?;
    let roots = writable
        .iter()
        .map(|fd| root_of(fd, &mounts))
        .collect::<Result<Vec<_>, _>>()?;
    for name in protected {
        check_name(name, &roots, &mounts, require_exists)?;
    }
    Ok(())
}

/// Whole-root checks on Darwin refuse overlap before creating the child.
/// This complements the Seatbelt deny rules; no nested allow is used to
/// override protection, and descriptor/path uncertainty never grants access.
#[cfg(target_os = "macos")]
pub fn check_roots(protected: &[PathBuf], writable: &[OwnedFd]) -> Result<(), Conflict> {
    check_roots_with(protected, writable, true)
}

#[cfg(target_os = "macos")]
pub fn check_optional_roots(protected: &[PathBuf], writable: &[OwnedFd]) -> Result<(), Conflict> {
    check_roots_with(protected, writable, false)
}

#[cfg(target_os = "macos")]
fn check_roots_with(
    protected: &[PathBuf],
    writable: &[OwnedFd],
    require_exists: bool,
) -> Result<(), Conflict> {
    let mut roots = Vec::new();
    for fd in writable {
        let shown = fd_path(fd).map_err(|why| unresolvable(Path::new("<writable root>"), why))?;
        let path =
            std::fs::canonicalize(&shown).map_err(|e| unresolvable(&shown, e.to_string()))?;
        let file = std::fs::File::from(
            fd.try_clone()
                .map_err(|e| unresolvable(&shown, e.to_string()))?,
        );
        let descriptor = file
            .metadata()
            .map_err(|e| unresolvable(&shown, e.to_string()))?;
        let named = std::fs::metadata(&path).map_err(|e| unresolvable(&shown, e.to_string()))?;
        if (descriptor.dev(), descriptor.ino()) != (named.dev(), named.ino()) {
            return Err(unresolvable(
                &shown,
                "writable descriptor no longer matches its path".into(),
            ));
        }
        roots.push((path, (descriptor.dev(), descriptor.ino())));
    }
    for name in protected {
        let resolution = resolve(name).map_err(|why| unresolvable(name, why))?;
        if require_exists && !resolution.exists {
            return Err(unresolvable(
                name,
                "mandatory authority root is absent".into(),
            ));
        }
        for (root, id) in &roots {
            for walked in &resolution.walked {
                let meta =
                    std::fs::metadata(walked).map_err(|e| unresolvable(name, e.to_string()))?;
                if walked.starts_with(root) || (meta.dev(), meta.ino()) == *id {
                    return Err(conflict(
                        name,
                        &resolution.path,
                        root,
                        Reason::InsideWritable,
                    ));
                }
            }
            if resolution.exists {
                let meta = std::fs::metadata(&resolution.path)
                    .map_err(|e| unresolvable(name, e.to_string()))?;
                if meta.is_dir() && root.starts_with(&resolution.path) {
                    return Err(conflict(
                        name,
                        &resolution.path,
                        root,
                        Reason::ContainsWritable,
                    ));
                }
                for ancestor in root.ancestors() {
                    let parent = std::fs::metadata(ancestor)
                        .map_err(|e| unresolvable(name, e.to_string()))?;
                    if (parent.dev(), parent.ino()) == (meta.dev(), meta.ino()) {
                        return Err(conflict(
                            name,
                            &resolution.path,
                            root,
                            Reason::ContainsWritable,
                        ));
                    }
                }
            }
        }
    }
    Ok(())
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
pub fn check_roots(protected: &[PathBuf], writable: &[OwnedFd]) -> Result<(), Conflict> {
    check(protected, writable)
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
pub fn check_optional_roots(protected: &[PathBuf], writable: &[OwnedFd]) -> Result<(), Conflict> {
    check(protected, writable)
}

/// Candidates that may launch: none without a backend, and none whose
/// protected names conflict with the writable set.
pub fn launchable_checked<T>(
    backend: crate::Backend,
    candidates: Vec<(T, Result<(), Conflict>)>,
) -> Vec<T> {
    crate::launchable(backend, candidates)
        .into_iter()
        .filter_map(|(candidate, check)| check.ok().map(|()| candidate))
        .collect()
}

#[cfg(target_os = "linux")]
#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    struct Tree(PathBuf);

    impl Tree {
        fn new(tag: &str) -> Tree {
            let root = std::env::temp_dir()
                .join(format!("af-sandbox-protect-{tag}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&root);
            for dir in ["home", "scratch", "outside"] {
                std::fs::create_dir_all(root.join(dir)).unwrap();
            }
            Tree(std::fs::canonicalize(root).unwrap())
        }
    }

    #[test]
    fn whole_protected_roots_and_aliases_cannot_overlap_writable_rules() {
        let tree = Tree::new("whole-roots");
        let writable = |path: &Path| vec![OwnedFd::from(std::fs::File::open(path).unwrap())];
        let home = tree.0.join("home");
        let outside = tree.0.join("outside");
        assert!(check_roots(std::slice::from_ref(&outside), &writable(&home)).is_ok());
        let nested = home.join("objects");
        std::fs::create_dir(&nested).unwrap();
        // A protected directory may have arbitrary data beneath it, not just
        // host configuration names; its objects child must also stay separate.
        assert!(check(std::slice::from_ref(&home), &writable(&nested)).is_ok());
        assert!(check_roots(std::slice::from_ref(&home), &writable(&nested)).is_err());
        assert!(check_roots(std::slice::from_ref(&nested), &writable(&home)).is_err());
        let alias = tree.0.join("alias");
        symlink(&home, &alias).unwrap();
        assert!(check_roots(&[alias], &writable(&home)).is_err());
        let file = outside.join("controller-record");
        std::fs::write(&file, "controller bytes").unwrap();
        let hardlink = home.join("worker-name");
        std::fs::hard_link(&file, &hardlink).unwrap();
        assert!(check_roots(&[file], &writable(&hardlink)).is_err());
    }

    #[test]
    fn review_missing_whole_authority_root_is_unresolvable() {
        let tree = Tree::new("missing-authority");
        let writable = vec![OwnedFd::from(
            std::fs::File::open(tree.0.join("home")).unwrap(),
        )];
        let outside = tree.0.join("outside");
        assert!(check_roots(std::slice::from_ref(&outside), &writable).is_ok());
        let missing = outside.join("absent-authority");
        let error = check_roots(std::slice::from_ref(&missing), &writable)
            .expect_err("missing authority root was accepted");
        assert_eq!(error.name, missing);
        assert!(matches!(error.reason, Reason::Unresolvable(_)));
    }

    impl Drop for Tree {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn open(path: &Path) -> OwnedFd {
        OwnedFd::from(
            std::fs::OpenOptions::new()
                .read(true)
                .custom_flags(libc::O_PATH | libc::O_CLOEXEC)
                .open(path)
                .unwrap(),
        )
    }

    fn reason(result: Result<(), Conflict>) -> Reason {
        result.unwrap_err().reason
    }

    #[test]
    fn links_into_the_writable_set_conflict_existing_or_dangling() {
        let tree = Tree::new("links");
        let home = tree.0.join("home");
        let scratch = tree.0.join("scratch");
        let writable = [open(&scratch)];
        let parents = std::slice::from_ref(&home);
        assert_eq!(check(parents, &writable), Ok(()));

        symlink(tree.0.join("outside/state"), home.join(".claude")).unwrap();
        assert_eq!(check(parents, &writable), Ok(()), "dangling outside");
        std::fs::remove_file(home.join(".claude")).unwrap();

        symlink(scratch.join("state"), home.join(".codex")).unwrap();
        let found = check(parents, &writable).unwrap_err();
        assert_eq!(found.name, home.join(".codex"));
        assert_eq!(found.resolved, scratch.join("state"));
        assert_eq!(found.reason, Reason::InsideWritable);
        std::fs::create_dir(scratch.join("state")).unwrap();
        assert!(check(parents, &writable).is_err(), "existing inside");
        std::fs::remove_file(home.join(".codex")).unwrap();

        symlink("../scratch/./x/../state2", home.join(".pi")).unwrap();
        assert!(
            matches!(reason(check(parents, &writable)), Reason::Unresolvable(_)),
            "'..' after a missing component is an error, not a guess"
        );
        std::fs::remove_file(home.join(".pi")).unwrap();

        assert_eq!(
            reason(check(std::slice::from_ref(&scratch), &writable)),
            Reason::InsideWritable,
            "a protected parent inside the writable set"
        );
    }

    #[test]
    fn every_host_config_name_including_agy_state_conflicts_with_a_link_into_the_writable_set() {
        assert!(HOST_CONFIG_NAMES.contains(&".gemini"));
        assert!(HOST_CONFIG_NAMES.contains(&".agents"));
        for name in HOST_CONFIG_NAMES {
            let tree = Tree::new(&format!("each-{}", name.trim_start_matches('.')));
            let home = tree.0.join("home");
            let scratch = tree.0.join("scratch");
            let writable = [open(&scratch)];
            let parents = std::slice::from_ref(&home);
            symlink(scratch.join("state"), home.join(name)).unwrap();
            let found = check(parents, &writable).unwrap_err();
            assert_eq!(found.name, home.join(name), "{name}");
            assert_eq!(found.reason, Reason::InsideWritable, "{name}");
        }
    }

    #[test]
    fn dot_dot_is_applied_after_symlink_expansion() {
        let tree = Tree::new("dotdot");
        let scratch = tree.0.join("scratch");
        std::fs::create_dir(scratch.join("inner")).unwrap();
        let alias = tree.0.join("alias");
        symlink(scratch.join("inner"), &alias).unwrap();
        let resolved = resolve(&alias.join("..")).unwrap();
        assert_eq!(resolved.path, scratch, "kernel order, not lexical");
        assert_eq!(resolved.links, std::slice::from_ref(&alias));
        assert_eq!(
            reason(check(&[alias.join("..")], &[open(&scratch)])),
            Reason::InsideWritable
        );
    }

    #[test]
    fn writable_intermediate_links_and_reverse_containment_conflict() {
        let tree = Tree::new("chain");
        let home = tree.0.join("home");
        let scratch = tree.0.join("scratch");
        let bridge = scratch.join("bridge");
        symlink(tree.0.join("outside/state"), &bridge).unwrap();
        symlink(&bridge, home.join(".claude")).unwrap();
        assert_eq!(
            reason(check(std::slice::from_ref(&home), &[open(&scratch)])),
            Reason::InsideWritable,
            "the bridge's parent is walked"
        );
        std::fs::remove_file(home.join(".claude")).unwrap();

        std::fs::create_dir_all(home.join(".claude/cache")).unwrap();
        assert_eq!(
            reason(check(
                std::slice::from_ref(&home),
                &[open(&home.join(".claude/cache"))]
            )),
            Reason::ContainsWritable
        );
    }

    #[test]
    fn identity_is_the_object_not_the_path() {
        let tree = Tree::new("identity");
        let home = tree.0.join("home");
        let scratch = tree.0.join("scratch");
        let fd = open(&scratch);
        // The writable root is renamed to the protected name after it was
        // opened: the descriptor still names the same object.
        std::fs::rename(&scratch, home.join(".claude")).unwrap();
        assert_eq!(
            reason(check(
                std::slice::from_ref(&home),
                std::slice::from_ref(&fd)
            )),
            Reason::InsideWritable
        );
        let mounts = read_mountinfo().unwrap();
        let facts = facts_of(std::os::fd::AsFd::as_fd(&fd), &mounts).unwrap();
        let again = facts_at(&home.join(".claude"), &mounts).unwrap();
        assert_eq!(facts.id, again.id);
        assert!(facts.within(&again) && again.within(&facts));
        let other = Facts {
            id: (facts.id.0, facts.id.1 + 1),
            fs_path: PathBuf::from("/elsewhere"),
            ..facts.clone()
        };
        assert!(!other.within(&facts), "different object, unrelated fs path");
        let alias = Facts {
            id: (facts.id.0, facts.id.1 + 1),
            fs_path: facts.fs_path.join("sub"),
            ..facts.clone()
        };
        assert!(
            alias.within(&facts),
            "beneath by filesystem path, whatever the mount path"
        );
        let other_fs = Facts {
            id: (facts.id.0 + 1, facts.id.1 + 1),
            fs_path: facts.fs_path.join("sub"),
            ..facts.clone()
        };
        assert!(!other_fs.within(&facts), "same fs path on another device");
    }

    #[test]
    fn deleted_writable_roots_are_refused() {
        let tree = Tree::new("deleted");
        let gone = tree.0.join("outside/gone");
        std::fs::create_dir(&gone).unwrap();
        let fd = open(&gone);
        std::fs::remove_dir(&gone).unwrap();
        assert_eq!(
            reason(check(&[tree.0.join("home")], std::slice::from_ref(&fd))),
            Reason::DeletedWritable
        );
    }

    #[test]
    fn mountinfo_fields_are_unescaped() {
        assert_eq!(
            unescape_mountinfo(b"/a\\040b\\011c\\134d"),
            PathBuf::from("/a b\tc\\d")
        );
        assert_eq!(unescape_mountinfo(b"/plain"), PathBuf::from("/plain"));
        assert_eq!(unescape_mountinfo(b"/tail\\04"), PathBuf::from("/tail\\04"));
    }

    #[test]
    fn mountinfo_is_parsed_as_bytes() {
        let table = b"25 1 0:22 / / rw - overlay overlay rw\n\
            26 25 0:23 / /mnt/\xff\xfe rw - tmpfs tmpfs rw\n\
            27 25 0:24 /sub /data\\040x rw - ext4 /dev/x rw\n";
        let lines = parse_mountinfo(table);
        assert_eq!(
            lines.len(),
            3,
            "a non-UTF-8 mount point does not spoil the table"
        );
        assert_eq!(
            lines[1].point,
            PathBuf::from(OsStr::from_bytes(b"/mnt/\xff\xfe"))
        );
        assert_eq!(lines[2].id, b"27");
        assert_eq!(lines[2].dev, Some(libc::makedev(0, 24)));
        assert_eq!(lines[2].root, PathBuf::from("/sub"));
        assert_eq!(lines[2].point, PathBuf::from("/data x"));
    }

    #[test]
    fn ancestry_and_mounted_subtrees_decide_containment_across_devices() {
        let target = (7, 100);
        assert!(contains_by_ancestry(&[(9, 2), target, (7, 1)], target));
        assert!(!contains_by_ancestry(&[(9, 2), (7, 1)], target));
        let tree = Tree::new("ancestry");
        let mounts = read_mountinfo().unwrap();
        let cache = tree.0.join("home/.claude/cache");
        std::fs::create_dir_all(&cache).unwrap();
        let fd = open(&cache);
        let facts = facts_of(std::os::fd::AsFd::as_fd(&fd), &mounts).unwrap();
        let ancestors = namespace_ancestors(std::os::fd::AsFd::as_fd(&fd), &facts).unwrap();
        let claude = facts_at(&tree.0.join("home/.claude"), &mounts).unwrap();
        let root = facts_at(Path::new("/"), &mounts).unwrap();
        assert_eq!(ancestors.first(), Some(&claude.id), "nearest first");
        assert_eq!(ancestors.last(), Some(&root.id), "up to /");
        let object = Facts {
            id: (42, 1),
            fs_path: PathBuf::from("/mounted/tree/x"),
            ..claude.clone()
        };
        assert!(within_mounted(
            &object,
            &[(42, PathBuf::from("/mounted/tree"))]
        ));
        assert!(!within_mounted(
            &object,
            &[(43, PathBuf::from("/mounted/tree"))]
        ));
    }

    #[test]
    fn a_name_that_ends_like_a_deleted_mark_is_not_deleted() {
        let tree = Tree::new("named-deleted");
        let named = tree.0.join("outside/scratch (deleted)");
        std::fs::create_dir(&named).unwrap();
        let fd = open(&named);
        let mounts = read_mountinfo().unwrap();
        assert!(
            !facts_of(std::os::fd::AsFd::as_fd(&fd), &mounts)
                .unwrap()
                .deleted
        );
        std::fs::remove_dir(&named).unwrap();
        assert!(
            facts_of(std::os::fd::AsFd::as_fd(&fd), &mounts)
                .unwrap()
                .deleted
        );
    }

    #[test]
    fn resolution_errors_are_reported() {
        let tree = Tree::new("errors");
        let file = tree.0.join("outside/file");
        std::fs::write(&file, b"x").unwrap();
        assert!(
            resolve(&file.join("below")).is_err(),
            "non-directory in the middle"
        );
        for suffix in ["/", "/.", "//", "/./"] {
            let raw = format!("{}{suffix}", file.display());
            assert!(resolve(Path::new(&raw)).is_err(), "{raw}: ENOTDIR");
        }
        let dir = tree.0.join("outside");
        let doubled = format!("{}//outside//", tree.0.display());
        assert_eq!(
            resolve(Path::new(&doubled)).unwrap().path,
            dir,
            "repeated '/' ignored"
        );
        assert_eq!(
            resolve(&file).unwrap().path,
            file,
            "a file without a suffix resolves"
        );
        let a = tree.0.join("outside/a");
        let b = tree.0.join("outside/b");
        symlink(&b, &a).unwrap();
        symlink(&a, &b).unwrap();
        assert!(resolve(&a).is_err(), "link loop");
        assert!(resolve(Path::new("relative")).is_err());
        let missing = resolve(&tree.0.join("outside/none/deeper/")).unwrap();
        assert!(!missing.exists);
        assert_eq!(missing.path, tree.0.join("outside/none/deeper"));
    }

    #[test]
    fn conflicting_candidates_are_not_launchable() {
        let found = Conflict {
            name: "/h/.claude".into(),
            resolved: "/s/x".into(),
            writable_root: "/s".into(),
            reason: Reason::InsideWritable,
        };
        let backend = crate::backend::classify_abi(7);
        let picked = launchable_checked(
            backend,
            vec![("fixture-a", Ok(())), ("fixture-b", Err(found.clone()))],
        );
        assert_eq!(picked, ["fixture-a"]);
        let none = launchable_checked(
            crate::backend::classify_abi(2),
            vec![("fixture-a", Ok::<(), Conflict>(()))],
        );
        assert!(none.is_empty());
        assert!(found.to_string().starts_with("protected_target_writable: "));
    }

    // #12 O-19: each test below kills one survivor of the cargo-mutants run
    // on this file (2026-11-07 `2546f66` missed.txt; re-run 2026-11-08).

    #[test]
    fn the_root_alone_resolves_to_the_root() {
        // `push_parts`: a lone `/` is not "a trailing slash after a name".
        let got = resolve(Path::new("/")).unwrap();
        assert_eq!(got.path, PathBuf::from("/"));
        assert!(got.exists && got.links.is_empty());
        assert_eq!(got.walked, vec![PathBuf::from("/")]);
    }

    #[test]
    fn a_lookup_error_other_than_not_found_is_an_error_not_a_missing_name() {
        // `resolve`: ENAMETOOLONG is not ENOENT — the name is not "absent".
        let tree = Tree::new("enametoolong");
        let long = tree.0.join("outside").join("n".repeat(300));
        assert!(resolve(&long).is_err());
        assert!(resolve(&tree.0.join("outside/absent")).is_ok_and(|r| !r.exists));
    }

    #[test]
    fn a_mountinfo_line_needs_five_fields() {
        assert!(parse_mountinfo(b"1 2 0:5 /").is_empty());
        assert_eq!(parse_mountinfo(b"1 2 0:5 / /m").len(), 1);
    }

    #[test]
    fn opened_paths_are_path_only_and_close_on_exec() {
        let tree = Tree::new("open-flags");
        for flags in [0, libc::O_NOFOLLOW] {
            let fd = open_path(&tree.0.join("home"), flags).unwrap();
            let raw = std::os::fd::AsRawFd::as_raw_fd(&fd);
            // SAFETY: fcntl queries on a descriptor this test owns.
            let (fd_flags, fl) = unsafe {
                (
                    libc::fcntl(raw, libc::F_GETFD),
                    libc::fcntl(raw, libc::F_GETFL),
                )
            };
            assert!(fd_flags & libc::FD_CLOEXEC != 0, "close-on-exec");
            assert!(fl & libc::O_PATH != 0, "path-only");
        }
    }

    #[test]
    fn a_caller_flag_reaches_the_open() {
        // `open_path`: O_NOFOLLOW opens the link itself, not its target.
        let tree = Tree::new("open-nofollow");
        let link = tree.0.join("link");
        symlink(tree.0.join("home"), &link).unwrap();
        let fd = open_path(&link, libc::O_NOFOLLOW).unwrap();
        let meta = std::fs::File::from(fd).metadata().unwrap();
        assert!(meta.file_type().is_symlink());
    }

    #[test]
    fn a_live_name_that_is_not_the_object_is_not_a_deleted_mark() {
        // `is_deleted`: only a ` (deleted)` suffix triggers the reopen check.
        let tree = Tree::new("not-deleted");
        let home = tree.0.join("home");
        let other = std::fs::symlink_metadata(tree.0.join("outside")).unwrap();
        assert!(!is_deleted(&home, &other));
    }

    #[test]
    fn mounts_below_a_root_are_its_mounted_subtrees_but_not_its_own_mount() {
        let tree = Tree::new("mounted-below");
        let home = tree.0.join("home");
        let mut mounts = read_mountinfo().unwrap();
        let own = MountLine {
            id: b"9001".to_vec(),
            dev: Some(7),
            root: PathBuf::from("/own"),
            point: home.clone(),
        };
        let below = MountLine {
            id: b"9002".to_vec(),
            dev: Some(8),
            root: PathBuf::from("/sub"),
            point: home.join("mnt"),
        };
        mounts.extend([own, below]);
        let root = root_of(&open(&home), &mounts).unwrap();
        assert_eq!(root.mounted_below, vec![(8, PathBuf::from("/sub"))]);
    }
}

#[cfg(test)]
mod host_config_tests {
    use super::*;

    #[test]
    fn host_config_names_include_agy_paths_and_stay_sorted() {
        assert!(HOST_CONFIG_NAMES.contains(&".gemini"));
        assert!(HOST_CONFIG_NAMES.contains(&".agents"));
        assert!(HOST_CONFIG_NAMES.windows(2).all(|w| w[0] < w[1]));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn macos_check_refuses_writable_roots_beneath_agy_host_config_names() {
        use std::os::fd::OwnedFd;
        use std::sync::atomic::{AtomicU64, Ordering};

        static NEXT: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "af-protect-macos-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&root);
        let home = root.join("home");
        std::fs::create_dir_all(&home).unwrap();
        for name in [".gemini", ".agents"] {
            let nested = home.join(name).join("writable");
            std::fs::create_dir_all(&nested).unwrap();
            let fd = OwnedFd::from(std::fs::File::open(&nested).unwrap());
            let found = check(std::slice::from_ref(&home), &[fd]).unwrap_err();
            assert_eq!(found.reason, Reason::ContainsWritable, "{name}");
        }
        let _ = std::fs::remove_dir_all(&root);
    }
}
