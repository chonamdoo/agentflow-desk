//! Install target judgement (packaging r1 §4.6, #15·#29·#155·#158·#200).
//!
//! (1) the main worktree of a git repository is installed; (2) a linked
//! worktree is never installed — the leader install is reused (rc 0) or
//! required (rc 2), with no writes; (3) a `<marker>/worktrees` container,
//! HOME, the filesystem root, a symlinked root, a non-directory and a
//! non-git directory are refused. `--root` names exactly the checkout top
//! or fails; it is never folded into the caller's cwd.

use std::fs;
use std::path::{Path, PathBuf};

/// Host and kit directories whose `worktrees/` child is a worktree container.
pub const WORKTREE_MARKERS: [&str; 6] = [
    ".agent-flow",
    ".claude",
    ".codex",
    ".Codex",
    ".omp",
    ".agents",
];

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Target {
    /// The main worktree; `common` is `<leader>/.git` (canonical).
    Leader { leader: PathBuf, common: PathBuf },
    /// A linked worktree of `leader`.
    Linked {
        worktree: PathBuf,
        leader: PathBuf,
        common: PathBuf,
    },
}

/// The leader checkout of a common dir: its parent, when the common dir is
/// a non-bare `.git` directory.
pub fn leader_of(common: &Path) -> Option<PathBuf> {
    (common.file_name()? == ".git").then(|| common.parent().map(Path::to_path_buf))?
}

fn is_container(path: &Path) -> bool {
    path.file_name().is_some_and(|n| n == "worktrees")
        && path
            .parent()
            .and_then(Path::file_name)
            .is_some_and(|m| WORKTREE_MARKERS.iter().any(|w| m == *w))
}

/// Resolve the install target. `root` is the `--root` value (relative to
/// `cwd`); `home` is the judged HOME when known.
pub fn resolve(root: Option<&str>, cwd: &Path, home: Option<&Path>) -> Result<Target, String> {
    let given = root.map(|r| cwd.join(r));
    let path = given.clone().unwrap_or_else(|| cwd.to_path_buf());
    let meta = fs::symlink_metadata(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    if meta.file_type().is_symlink() {
        return Err(format!(
            "{} is a symlink; pass the real checkout path",
            path.display()
        ));
    }
    if !meta.is_dir() {
        return Err(format!("{} is not a directory", path.display()));
    }
    let canonical = fs::canonicalize(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    let home = home.and_then(|h| fs::canonicalize(h).ok());
    let refuse_place = |p: &Path| -> Result<(), String> {
        if p == Path::new("/") {
            return Err("the filesystem root is not a project".to_owned());
        }
        if home.as_deref() == Some(p) {
            return Err(format!(
                "{} is the home directory, not a project",
                p.display()
            ));
        }
        if is_container(p) {
            return Err(format!(
                "{} is a worktrees container, not a project",
                p.display()
            ));
        }
        Ok(())
    };
    refuse_place(&canonical)?;
    let location = af_git::locate(&canonical).map_err(|e| match e {
        af_git::CommonDirError::NotARepository => format!(
            "{} is not inside a git repository (run `git init` first)",
            canonical.display()
        ),
        other => other.to_string(),
    })?;
    let top = location.top;
    if given.is_some() && top != canonical {
        return Err(format!(
            "--root {} resolves to {}; pass the checkout root",
            canonical.display(),
            top.display()
        ));
    }
    refuse_place(&top)?;
    let common = location.common;
    let leader = leader_of(&common).ok_or_else(|| {
        format!(
            "{}: unsupported repository layout (bare or separate git dir)",
            common.display()
        )
    })?;
    if location.linked {
        Ok(Target::Linked {
            worktree: top,
            leader,
            common,
        })
    } else if leader == top {
        Ok(Target::Leader { leader, common })
    } else {
        Err(format!(
            "{}: unsupported repository layout (git dir is not {}/.git)",
            top.display(),
            top.display()
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn containers_are_marker_worktrees_dirs() {
        assert!(is_container(Path::new("/r/.claude/worktrees")));
        assert!(is_container(Path::new("/h/.codex/worktrees")));
        assert!(!is_container(Path::new("/r/worktrees")));
        assert!(!is_container(Path::new("/r/.claude/worktrees/x")));
    }

    #[test]
    fn leader_is_the_parent_of_a_dot_git_common_dir() {
        assert_eq!(leader_of(Path::new("/r/.git")), Some(PathBuf::from("/r")));
        assert_eq!(leader_of(Path::new("/r/repo.git")), None);
    }
}
