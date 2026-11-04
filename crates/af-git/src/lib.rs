//! Git observation under the controller git environment (design §7.2).
//!
//! Common-directory resolution below resolves the git common dir that holds the runtime root
//! (`<common>/agent-flow/`, design §5·§16). It reads git's own on-disk
//! pointers (`.git` directory or `gitdir:` file, then `commondir`) and runs
//! no git binary. The separate [`task`] module executes installation-pinned
//! Git against controller-owned repositories and requires caller-proven stop
//! and directory protection; the environment (`GIT_DIR`, `GIT_COMMON_DIR`, …) is not
//! consulted. Anything unexpected is an error — the path is never guessed
//! and never folded into the leader (#124, #27·#29).
#![forbid(unsafe_code)]

use std::fmt;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

#[derive(Debug)]
pub enum CommonDirError {
    /// No `.git` entry in `start` or any ancestor.
    NotARepository,
    /// A `.git` entry exists but does not lead to a usable git dir.
    Broken {
        path: PathBuf,
        why: String,
    },
    Io {
        path: PathBuf,
        error: io::Error,
    },
}

impl fmt::Display for CommonDirError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotARepository => write!(f, "not inside a git repository"),
            Self::Broken { path, why } => write!(f, "{}: {why}", path.display()),
            Self::Io { path, error } => write!(f, "{}: {error}", path.display()),
        }
    }
}

fn broken(path: &Path, why: &str) -> CommonDirError {
    CommonDirError::Broken {
        path: path.to_path_buf(),
        why: why.to_owned(),
    }
}

/// The single-line path stored in a `gitdir:` file or `commondir` file,
/// resolved against `base` when relative.
fn pointer(file: &Path, prefix: &str, base: &Path) -> Result<PathBuf, CommonDirError> {
    let text = fs::read_to_string(file).map_err(|error| CommonDirError::Io {
        path: file.to_path_buf(),
        error,
    })?;
    let line = text
        .strip_suffix('\n')
        .unwrap_or(&text)
        .strip_prefix(prefix)
        .ok_or_else(|| broken(file, "unexpected content"))?;
    if line.is_empty() || line.contains('\n') {
        return Err(broken(file, "unexpected content"));
    }
    let path = Path::new(line);
    Ok(if path.is_absolute() {
        path.to_path_buf()
    } else {
        base.join(path)
    })
}

fn is_dir(path: &Path) -> bool {
    fs::metadata(path).is_ok_and(|m| m.is_dir())
}

/// Where a working directory sits in a repository: the checkout top (the
/// directory holding `.git`), whether that checkout is a linked worktree
/// (`.git` is a `gitdir:` file) and the canonical common dir.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Location {
    pub top: PathBuf,
    pub linked: bool,
    pub common: PathBuf,
}

/// [`common_dir`] plus the checkout that holds `start`.
pub fn locate(start: &Path) -> Result<Location, CommonDirError> {
    let common = common_dir(start)?;
    for dir in start.ancestors() {
        if let Ok(meta) = fs::symlink_metadata(dir.join(".git")) {
            return Ok(Location {
                top: dir.to_path_buf(),
                linked: meta.is_file(),
                common,
            });
        }
    }
    Err(CommonDirError::NotARepository)
}

/// The git common dir for a process whose working directory is `start`
/// (absolute), canonicalised.
pub fn common_dir(start: &Path) -> Result<PathBuf, CommonDirError> {
    for dir in start.ancestors() {
        let dotgit = dir.join(".git");
        let meta = match fs::symlink_metadata(&dotgit) {
            Ok(meta) => meta,
            Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
            Err(error) => {
                return Err(CommonDirError::Io {
                    path: dotgit,
                    error,
                });
            }
        };
        let gitdir = if meta.is_dir() {
            dotgit.clone()
        } else if meta.is_file() {
            pointer(&dotgit, "gitdir: ", dir)?
        } else {
            return Err(broken(&dotgit, "neither a directory nor a gitdir file"));
        };
        if !is_dir(&gitdir) {
            return Err(broken(&dotgit, "names a git dir that does not exist"));
        }
        let commondir_file = gitdir.join("commondir");
        let common = if fs::symlink_metadata(&commondir_file).is_ok() {
            pointer(&commondir_file, "", &gitdir)?
        } else {
            gitdir
        };
        if !(is_dir(&common.join("objects")) && common.join("HEAD").is_file()) {
            return Err(broken(&common, "is not a git common dir"));
        }
        return fs::canonicalize(&common).map_err(|error| CommonDirError::Io {
            path: common,
            error,
        });
    }
    Err(CommonDirError::NotARepository)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("af-git-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn fake_git_dir(path: &Path) {
        fs::create_dir_all(path.join("objects")).unwrap();
        fs::write(path.join("HEAD"), "ref: refs/heads/main\n").unwrap();
    }

    #[test]
    fn leader_and_linked_checkout_resolve_to_one_common_dir() {
        let root = scratch("linked");
        let leader = root.join("leader");
        fake_git_dir(&leader.join(".git"));
        let wt_gitdir = leader.join(".git/worktrees/w");
        fs::create_dir_all(&wt_gitdir).unwrap();
        fs::write(wt_gitdir.join("commondir"), "../..\n").unwrap();
        let linked = root.join("w");
        fs::create_dir_all(linked.join("sub")).unwrap();
        fs::write(
            linked.join(".git"),
            format!("gitdir: {}\n", wt_gitdir.display()),
        )
        .unwrap();
        let expected = fs::canonicalize(leader.join(".git")).unwrap();
        assert_eq!(common_dir(&leader).unwrap(), expected);
        assert_eq!(common_dir(&linked.join("sub")).unwrap(), expected);
        let at_leader = locate(&leader).unwrap();
        assert!(!at_leader.linked && at_leader.top == leader);
        let at_linked = locate(&linked.join("sub")).unwrap();
        assert!(at_linked.linked && at_linked.top == linked && at_linked.common == expected);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn broken_pointers_are_errors_not_guesses() {
        let root = scratch("broken");
        fs::write(root.join(".git"), "gitdir: /nonexistent/af\n").unwrap();
        assert!(matches!(
            common_dir(&root),
            Err(CommonDirError::Broken { .. })
        ));
        fs::write(root.join(".git"), "garbage").unwrap();
        assert!(matches!(
            common_dir(&root),
            Err(CommonDirError::Broken { .. })
        ));
        fs::remove_dir_all(root).unwrap();
    }
}

pub mod task;
