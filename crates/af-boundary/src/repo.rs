//! Repository facts the hooks read without running git: registered
//! checkouts, a checkout's registration identity, HEAD and refs (design
//! §5 on-disk pointers, §7.1 checkout identity).

use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// The registration of a linked worktree: `<common>/worktrees/<entry>`
/// (its inode — a checkout re-created at the same path gets a new one).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Registration {
    pub entry: String,
    pub dev: u64,
    pub ino: u64,
}

fn canonical(path: &Path) -> Option<PathBuf> {
    fs::canonicalize(path).ok()
}

/// The two-way registration of `checkout` (`<checkout>/.git` names
/// `<common>/worktrees/<entry>`, whose `gitdir` names `<checkout>/.git`).
pub fn registration(common: &Path, checkout: &Path) -> Option<Registration> {
    let dotgit = checkout.join(".git");
    let meta = fs::symlink_metadata(&dotgit).ok()?;
    if !meta.is_file() {
        return None;
    }
    let text = fs::read_to_string(&dotgit).ok()?;
    let gitdir = text.trim_end().strip_prefix("gitdir: ")?;
    let gitdir = if Path::new(gitdir).is_absolute() {
        PathBuf::from(gitdir)
    } else {
        checkout.join(gitdir)
    };
    let gitdir = canonical(&gitdir)?;
    let worktrees = canonical(&common.join("worktrees"))?;
    if gitdir.parent()? != worktrees {
        return None;
    }
    let back = fs::read_to_string(gitdir.join("gitdir")).ok()?;
    if canonical(Path::new(back.trim_end()))? != canonical(&dotgit)? {
        return None;
    }
    let entry_meta = fs::metadata(&gitdir).ok()?;
    Some(Registration {
        entry: gitdir.file_name()?.to_string_lossy().into_owned(),
        dev: entry_meta.dev(),
        ino: entry_meta.ino(),
    })
}

/// Every registered checkout (the leader and `<common>/worktrees/*`), canonical.
pub fn checkouts(leader: &Path, common: &Path) -> Vec<PathBuf> {
    let mut out = vec![canonical(leader).unwrap_or_else(|| leader.to_path_buf())];
    if let Ok(entries) = fs::read_dir(common.join("worktrees")) {
        for entry in entries.flatten() {
            if let Ok(text) = fs::read_to_string(entry.path().join("gitdir"))
                && let Some(parent) = Path::new(text.trim_end()).parent()
            {
                let path = canonical(parent).unwrap_or_else(|| parent.to_path_buf());
                if !out.contains(&path) {
                    out.push(path);
                }
            }
        }
    }
    out
}

/// The git dir of a checkout (`.git` dir, or the `gitdir:` target).
pub fn git_dir(checkout: &Path) -> Option<PathBuf> {
    let dotgit = checkout.join(".git");
    let meta = fs::symlink_metadata(&dotgit).ok()?;
    if meta.is_dir() {
        return canonical(&dotgit);
    }
    let text = fs::read_to_string(&dotgit).ok()?;
    let gitdir = text.trim_end().strip_prefix("gitdir: ")?;
    canonical(&checkout.join(gitdir))
}

/// The common dir of a git dir (`commondir` file, or itself).
pub fn common_of(git_dir: &Path) -> PathBuf {
    match fs::read_to_string(git_dir.join("commondir")) {
        Ok(text) => {
            let rel = text.trim_end();
            canonical(&git_dir.join(rel)).unwrap_or_else(|| git_dir.join(rel))
        }
        Err(_) => git_dir.to_path_buf(),
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Head {
    /// `refs/heads/<b>`, or `None` when detached.
    pub branch: Option<String>,
    pub oid: Option<String>,
}

/// A ref's oid: loose ref file, else `packed-refs`.
pub fn resolve_ref(common: &Path, name: &str) -> Option<String> {
    if let Ok(text) = fs::read_to_string(common.join(name)) {
        let oid = text.trim();
        if oid.len() >= 40 && oid.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Some(oid.to_owned());
        }
    }
    let packed = fs::read_to_string(common.join("packed-refs")).ok()?;
    packed.lines().find_map(|line| {
        let (oid, refname) = line.split_once(' ')?;
        (refname == name && !oid.starts_with('#')).then(|| oid.to_owned())
    })
}

/// HEAD of a git dir whose refs live in `common`.
pub fn head(git_dir: &Path, common: &Path) -> Option<Head> {
    let text = fs::read_to_string(git_dir.join("HEAD")).ok()?;
    let text = text.trim();
    match text.strip_prefix("ref: ") {
        Some(name) => Some(Head {
            branch: Some(name.to_owned()),
            oid: resolve_ref(common, name),
        }),
        None => Some(Head {
            branch: None,
            oid: Some(text.to_owned()),
        }),
    }
}
