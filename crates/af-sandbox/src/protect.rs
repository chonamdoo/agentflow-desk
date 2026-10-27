//! Pre-launch refusal for host configuration links into the writable set
//! (design §9 v2.10.2 (e), ledger #321).
//!
//! Landlock protects a host configuration directory (`~/.claude`, a
//! leader's `.codex`, ...) by inode: a link name and its resolved target
//! outside every writable rule cannot be written. When the name, or the
//! target it resolves to (existing or dangling), lies inside a path the
//! profile can write, an allow-list cannot express that protection. The
//! launch is then refused before anything runs, and the provider is not
//! launchable.

use std::path::{Component, Path, PathBuf};

/// Host configuration directory names protected under every protected
/// parent (HOME, the leader, the live worktree; ledger #197).
pub const HOST_CONFIG_NAMES: [&str; 7] = [
    ".Codex", ".agents", ".claude", ".codex", ".devin", ".omp", ".pi",
];

/// Symlink hops followed before giving up (the kernel's limit is 40).
const MAX_LINK_HOPS: usize = 40;

/// A protected name that resolves into the writable set.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Conflict {
    pub name: PathBuf,
    pub resolved: PathBuf,
    pub writable_root: PathBuf,
}

impl std::fmt::Display for Conflict {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "protected_target_writable: {} -> {} is inside writable {}",
            self.name.display(),
            self.resolved.display(),
            self.writable_root.display()
        )
    }
}

fn lexical_normalize(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            Component::ParentDir => {
                out.pop();
            }
            Component::CurDir => {}
            other => out.push(other.as_os_str()),
        }
    }
    out
}

/// Where `path` points, following symlinks even when the final target does
/// not exist (a dangling link resolves to the path it would create).
pub fn resolve(path: &Path) -> PathBuf {
    let mut current = lexical_normalize(path);
    for _ in 0..MAX_LINK_HOPS {
        if let Ok(real) = std::fs::canonicalize(&current) {
            return real;
        }
        match std::fs::read_link(&current) {
            Ok(target) => {
                let base = current.parent().map(Path::to_path_buf).unwrap_or_default();
                current = lexical_normalize(&base.join(target));
            }
            Err(_) => {
                // The final component does not exist: resolve the parent.
                let (Some(parent), Some(name)) = (current.parent(), current.file_name()) else {
                    return current;
                };
                return resolve(parent).join(name);
            }
        }
    }
    current
}

fn inside(path: &Path, roots: &[PathBuf]) -> Option<PathBuf> {
    roots.iter().find(|root| path.starts_with(root)).cloned()
}

/// Refuse when a host configuration name under a protected parent, or the
/// target it resolves to, lies inside a writable root.
pub fn check(parents: &[PathBuf], writable: &[PathBuf]) -> Result<(), Conflict> {
    let roots: Vec<PathBuf> = writable.iter().map(|root| resolve(root)).collect();
    for parent in parents {
        let real_parent = resolve(parent);
        for name in HOST_CONFIG_NAMES {
            let located = real_parent.join(name);
            let resolved = resolve(&parent.join(name));
            let hit = inside(&located, &roots).or_else(|| inside(&resolved, &roots));
            if let Some(writable_root) = hit {
                return Err(Conflict {
                    name: parent.join(name),
                    resolved,
                    writable_root,
                });
            }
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

    #[test]
    fn links_into_the_writable_set_conflict_existing_or_dangling() {
        let tree = Tree::new("links");
        let home = tree.0.join("home");
        let scratch = tree.0.join("scratch");
        let writable = [scratch.clone()];
        assert_eq!(check(std::slice::from_ref(&home), &writable), Ok(()));

        symlink(tree.0.join("outside/state"), home.join(".claude")).unwrap();
        assert_eq!(
            check(std::slice::from_ref(&home), &writable),
            Ok(()),
            "dangling outside"
        );
        std::fs::remove_file(home.join(".claude")).unwrap();

        symlink(scratch.join("state"), home.join(".codex")).unwrap();
        let conflict = check(std::slice::from_ref(&home), &writable).unwrap_err();
        assert_eq!(conflict.name, home.join(".codex"));
        assert_eq!(conflict.resolved, scratch.join("state"));
        std::fs::create_dir(scratch.join("state")).unwrap();
        assert!(
            check(std::slice::from_ref(&home), &writable).is_err(),
            "existing inside"
        );
        std::fs::remove_file(home.join(".codex")).unwrap();

        symlink("../scratch/./x/../state2", home.join(".pi")).unwrap();
        assert!(
            check(std::slice::from_ref(&home), &writable).is_err(),
            "relative dangling"
        );
        std::fs::remove_file(home.join(".pi")).unwrap();

        assert!(
            check(std::slice::from_ref(&scratch), &writable).is_err(),
            "a protected parent inside the writable set"
        );
    }

    #[test]
    fn conflicting_candidates_are_not_launchable() {
        let conflict = Conflict {
            name: "/h/.claude".into(),
            resolved: "/s/x".into(),
            writable_root: "/s".into(),
        };
        let backend = crate::backend::classify_abi(7);
        let picked = launchable_checked(
            backend,
            vec![("fixture-a", Ok(())), ("fixture-b", Err(conflict.clone()))],
        );
        assert_eq!(picked, ["fixture-a"]);
        let none = launchable_checked(
            crate::backend::classify_abi(2),
            vec![("fixture-a", Ok::<(), Conflict>(()))],
        );
        assert!(none.is_empty());
        assert!(
            conflict
                .to_string()
                .starts_with("protected_target_writable: ")
        );
    }
}
