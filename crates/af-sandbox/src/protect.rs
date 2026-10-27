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
//! - **contains**: a writable root lies beneath the existing target;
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
use std::os::fd::{AsRawFd, BorrowedFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

/// Host configuration directory names protected under every protected
/// parent (HOME, the leader, the live worktree; ledger #197).
pub const HOST_CONFIG_NAMES: [&str; 7] = [
    ".Codex", ".agents", ".claude", ".codex", ".devin", ".omp", ".pi",
];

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

fn unescape_mountinfo(field: &str) -> PathBuf {
    let bytes = field.as_bytes();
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

/// `(mount root, mount point)` of mount `mnt_id`.
fn mount_of(mnt_id: &str) -> Result<(PathBuf, PathBuf), String> {
    let table = std::fs::read_to_string("/proc/self/mountinfo")
        .map_err(|error| format!("/proc/self/mountinfo: {error}"))?;
    table
        .lines()
        .map(|line| line.split(' ').collect::<Vec<_>>())
        .find(|fields| fields.first() == Some(&mnt_id) && fields.len() > 4)
        .map(|fields| (unescape_mountinfo(fields[3]), unescape_mountinfo(fields[4])))
        .ok_or_else(|| format!("mount {mnt_id} not in /proc/self/mountinfo"))
}

const DELETED_SUFFIX: &[u8] = b" (deleted)";

/// Facts of an open descriptor, read now.
pub fn facts_of(fd: BorrowedFd<'_>) -> Result<Facts, String> {
    let raw = fd.as_raw_fd();
    let shown = std::fs::read_link(format!("/proc/self/fd/{raw}"))
        .map_err(|error| format!("fd {raw}: {error}"))?;
    let owned = fd
        .try_clone_to_owned()
        .map_err(|error| format!("fd {raw}: {error}"))?;
    let meta = std::fs::File::from(owned)
        .metadata()
        .map_err(|error| format!("fd {raw}: {error}"))?;
    let deleted = shown.as_os_str().as_bytes().ends_with(DELETED_SUFFIX) || meta.nlink() == 0;
    let fdinfo = std::fs::read_to_string(format!("/proc/self/fdinfo/{raw}"))
        .map_err(|error| format!("fdinfo {raw}: {error}"))?;
    let mnt_id = fdinfo
        .lines()
        .find_map(|line| line.strip_prefix("mnt_id:"))
        .map(str::trim)
        .ok_or_else(|| format!("fdinfo {raw}: no mnt_id"))?
        .to_owned();
    let (mount_root, mount_point) = mount_of(&mnt_id)?;
    let fs_path = if deleted {
        PathBuf::new()
    } else {
        let below = shown.strip_prefix(&mount_point).map_err(|_| {
            format!(
                "{} is not below its mount point {}",
                shown.display(),
                mount_point.display()
            )
        })?;
        mount_root.join(below)
    };
    Ok(Facts {
        id: (meta.dev(), meta.ino()),
        is_dir: meta.is_dir(),
        fs_path,
        shown,
        deleted,
    })
}

/// Facts of the object at a symlink-free path, read now.
fn facts_at(path: &Path) -> Result<Facts, String> {
    let file = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_PATH | libc::O_NOFOLLOW | libc::O_CLOEXEC)
        .open(path)
        .map_err(|error| format!("{}: {error}", path.display()))?;
    let fd = OwnedFd::from(file);
    facts_of(std::os::fd::AsFd::as_fd(&fd))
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

fn check_name(name: &Path, writable: &[Facts]) -> Result<(), Conflict> {
    let resolution = resolve(name).map_err(|why| unresolvable(name, why))?;
    let mut walked = Vec::with_capacity(resolution.walked.len());
    for path in &resolution.walked {
        walked.push(facts_at(path).map_err(|why| unresolvable(name, why))?);
    }
    let target = if resolution.exists && resolution.walked.last() == Some(&resolution.path) {
        walked.last()
    } else {
        None
    };
    for root in writable {
        if walked.iter().any(|facts| facts.within(root)) {
            return Err(conflict(
                name,
                &resolution.path,
                &root.shown,
                Reason::InsideWritable,
            ));
        }
        if target.is_some_and(|target| target.is_dir && root.within(target)) {
            return Err(conflict(
                name,
                &resolution.path,
                &root.shown,
                Reason::ContainsWritable,
            ));
        }
    }
    Ok(())
}

/// Refuse when a host configuration name under a protected parent cannot be
/// shown separate from the writable set (see the module documentation).
/// `writable` are the descriptors of every write rule actually granted.
pub fn check(parents: &[PathBuf], writable: &[OwnedFd]) -> Result<(), Conflict> {
    let mut roots = Vec::with_capacity(writable.len());
    for fd in writable {
        let facts = facts_of(std::os::fd::AsFd::as_fd(fd))
            .map_err(|why| unresolvable(Path::new("<writable root>"), why))?;
        if facts.deleted {
            return Err(conflict(
                Path::new(""),
                Path::new(""),
                &facts.shown,
                Reason::DeletedWritable,
            ));
        }
        roots.push(facts);
    }
    for parent in parents {
        for name in HOST_CONFIG_NAMES {
            check_name(&parent.join(name), &roots)?;
        }
    }
    Ok(())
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
        let facts = facts_of(std::os::fd::AsFd::as_fd(&fd)).unwrap();
        let again = facts_at(&home.join(".claude")).unwrap();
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
            unescape_mountinfo("/a\\040b\\011c\\134d"),
            PathBuf::from("/a b\tc\\d")
        );
        assert_eq!(unescape_mountinfo("/plain"), PathBuf::from("/plain"));
        assert_eq!(unescape_mountinfo("/tail\\04"), PathBuf::from("/tail\\04"));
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
}
