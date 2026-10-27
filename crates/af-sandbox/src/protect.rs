//! Pre-launch refusal for host configuration names the allow-list cannot
//! protect (design §9 v2.10.3 (e), ledger #321·#197).
//!
//! Landlock protects a host configuration directory (`~/.claude`, a
//! leader's `.codex`, ...) by inode: a name, every link on its resolution
//! path and its resolved target outside every writable rule cannot be
//! changed from inside the sandbox. The launch is refused before anything
//! runs, and the provider is not launchable, when
//!
//! - the name's location or its resolved target (existing or dangling) lies
//!   inside a writable root, or a writable root lies beneath either of them
//!   (containment is checked both ways);
//! - a symlink on the resolution path lies inside a writable root (the
//!   sandbox could replace it after launch and redirect the name);
//! - the path cannot be resolved (refused, never assumed safe).
//!
//! Resolution follows the kernel's order: components are walked one by
//! one, each symlink is expanded where it is met and `..` is applied to the
//! already-resolved prefix. There is no lexical normalisation beforehand.
//! The writable roots are the paths of the descriptors the ruleset is built
//! from ([`crate::backend::Prepared::writable_roots`]), so the check and the
//! Landlock rules name the same opened objects.

use std::ffi::OsString;
use std::path::{Component, Path, PathBuf};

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
    /// The location or target lies inside a writable root.
    InsideWritable,
    /// A writable root lies beneath the location or target.
    ContainsWritable,
    /// A symlink on the resolution path lies inside a writable root.
    WritableLink(PathBuf),
    /// The path could not be resolved.
    Unresolvable(String),
}

/// A protected name the launch is refused for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Conflict {
    pub name: PathBuf,
    pub resolved: PathBuf,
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
            Reason::WritableLink(link) => write!(
                f,
                "protected_target_writable: {name} resolves through link {} inside writable {root}",
                link.display()
            ),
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
    /// Whether the resolved path exists.
    pub exists: bool,
}

enum Part {
    Parent,
    Name(OsString),
}

fn push_parts(pending: &mut Vec<Part>, path: &Path) {
    let parts: Vec<Part> = path
        .components()
        .filter_map(|component| match component {
            Component::ParentDir => Some(Part::Parent),
            Component::Normal(name) => Some(Part::Name(name.to_owned())),
            Component::RootDir | Component::CurDir | Component::Prefix(_) => None,
        })
        .collect();
    pending.extend(parts.into_iter().rev());
}

/// Resolve an absolute path the way the kernel does: walk components,
/// expand each symlink where it is met, apply `..` to the resolved prefix.
/// A missing component makes the rest dangling (names are appended; a `..`
/// after it, a non-directory in the middle or too many links is an error).
pub fn resolve(path: &Path) -> Result<Resolution, String> {
    if !path.is_absolute() {
        return Err(format!("not absolute: {}", path.display()));
    }
    let mut pending = Vec::new();
    push_parts(&mut pending, path);
    let mut current = PathBuf::from("/");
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
                push_parts(&mut pending, &target);
            }
            Ok(meta) => {
                if !meta.is_dir() && !pending.is_empty() {
                    return Err(format!("not a directory: {}", candidate.display()));
                }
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
        exists: !missing,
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

fn check_name(name: &Path, location: &Path, writable: &[PathBuf]) -> Result<(), Conflict> {
    let resolution = resolve(name)
        .map_err(|why| conflict(name, name, Path::new(""), Reason::Unresolvable(why)))?;
    for root in writable {
        if let Some(link) = resolution.links.iter().find(|link| link.starts_with(root)) {
            return Err(conflict(
                name,
                &resolution.path,
                root,
                Reason::WritableLink(link.clone()),
            ));
        }
        for protected in [location, resolution.path.as_path()] {
            if protected.starts_with(root) {
                return Err(conflict(
                    name,
                    &resolution.path,
                    root,
                    Reason::InsideWritable,
                ));
            }
            if root.starts_with(protected) {
                return Err(conflict(
                    name,
                    &resolution.path,
                    root,
                    Reason::ContainsWritable,
                ));
            }
        }
    }
    Ok(())
}

/// Refuse when a host configuration name under a protected parent cannot be
/// protected by the allow-list (see the module documentation). `writable`
/// must be the resolved paths of every write rule actually granted.
pub fn check(parents: &[PathBuf], writable: &[PathBuf]) -> Result<(), Conflict> {
    for parent in parents {
        let real_parent = resolve(parent)
            .map_err(|why| conflict(parent, parent, Path::new(""), Reason::Unresolvable(why)))?;
        for name in HOST_CONFIG_NAMES {
            let location = real_parent.path.join(name);
            check_name(&parent.join(name), &location, writable)?;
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

    fn reason(result: Result<(), Conflict>) -> Reason {
        result.unwrap_err().reason
    }

    #[test]
    fn links_into_the_writable_set_conflict_existing_or_dangling() {
        let tree = Tree::new("links");
        let home = tree.0.join("home");
        let scratch = tree.0.join("scratch");
        let writable = [scratch.clone()];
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
            reason(check(&[alias.join("..")], std::slice::from_ref(&scratch))),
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
            reason(check(
                std::slice::from_ref(&home),
                std::slice::from_ref(&scratch)
            )),
            Reason::WritableLink(bridge.clone())
        );
        std::fs::remove_file(home.join(".claude")).unwrap();

        std::fs::create_dir_all(home.join(".claude/cache")).unwrap();
        assert_eq!(
            reason(check(
                std::slice::from_ref(&home),
                &[home.join(".claude/cache")]
            )),
            Reason::ContainsWritable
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
        let a = tree.0.join("outside/a");
        let b = tree.0.join("outside/b");
        symlink(&b, &a).unwrap();
        symlink(&a, &b).unwrap();
        assert!(resolve(&a).is_err(), "link loop");
        assert!(resolve(Path::new("relative")).is_err());
        let missing = resolve(&tree.0.join("outside/none/deeper")).unwrap();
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
