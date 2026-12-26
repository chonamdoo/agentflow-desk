use std::fs::{self, File, Metadata, OpenOptions};
use std::io::{self, ErrorKind};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::os::unix::io::{AsRawFd, RawFd};
use std::path::{Path, PathBuf};
use std::sync::Arc;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct DirectoryId {
    device: u64,
    inode: u64,
}

impl DirectoryId {
    fn from_metadata(meta: &Metadata) -> Self {
        Self {
            device: meta.dev(),
            inode: meta.ino(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PathBinding {
    Same,
    Missing,
    Replaced,
    Unknown,
}

#[derive(Debug, Clone)]
pub enum WorktreeProbe {
    Missing,
    Inaccessible(String),
    Present(Arc<WorktreeIdentity>),
}

#[derive(Debug)]
pub struct WorktreeIdentity {
    path: PathBuf,
    id: DirectoryId,
    handle: File,
}

impl WorktreeIdentity {
    pub fn capture(path: &Path) -> WorktreeProbe {
        let canonical = match fs::canonicalize(path) {
            Ok(canonical) => canonical,
            Err(err) => return probe_from_error(&err),
        };
        match Self::open(canonical) {
            Ok(identity) => WorktreeProbe::Present(Arc::new(identity)),
            Err(err) => probe_from_error(&err),
        }
    }

    fn open(path: PathBuf) -> io::Result<Self> {
        let handle = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC)
            .open(&path)?;
        let id = DirectoryId::from_metadata(&handle.metadata()?);
        let identity = Self { path, id, handle };
        if identity.binding() != PathBinding::Same {
            return Err(io::Error::other(
                "directory changed while it was being opened",
            ));
        }
        Ok(identity)
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn id(&self) -> DirectoryId {
        self.id
    }

    pub fn raw_fd(&self) -> RawFd {
        self.handle.as_raw_fd()
    }

    pub fn fingerprint(&self) -> Option<String> {
        let meta = self.handle.metadata().ok()?;
        af_desk_db::worktree_claims::worktree_fingerprint(&self.path, &meta)
    }

    pub fn same_directory(&self, other: &Self) -> bool {
        self.id == other.id
    }

    pub fn same_filesystem(&self, other: &Self) -> bool {
        self.id.device == other.id.device
    }

    pub fn binding(&self) -> PathBinding {
        match fs::symlink_metadata(&self.path) {
            Ok(meta) if meta.is_dir() && DirectoryId::from_metadata(&meta) == self.id => {
                PathBinding::Same
            }
            Ok(_) => PathBinding::Replaced,
            Err(err) if is_absence(&err) => PathBinding::Missing,
            Err(_) => PathBinding::Unknown,
        }
    }

    pub fn is_displaced(&self) -> bool {
        matches!(self.binding(), PathBinding::Missing | PathBinding::Replaced)
    }
}

fn is_absence(err: &io::Error) -> bool {
    matches!(err.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory)
}

fn probe_from_error(err: &io::Error) -> WorktreeProbe {
    if is_absence(err) {
        WorktreeProbe::Missing
    } else {
        WorktreeProbe::Inaccessible(err.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct TempRoot(PathBuf);

    impl TempRoot {
        pub fn new() -> Self {
            let root = std::env::temp_dir().join(format!("af-wt-id-{}", uuid::Uuid::new_v4()));
            fs::create_dir_all(&root).expect("temp root");
            Self(root)
        }
    }

    impl Drop for TempRoot {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn present(path: &Path) -> Arc<WorktreeIdentity> {
        match WorktreeIdentity::capture(path) {
            WorktreeProbe::Present(identity) => identity,
            other => panic!("expected a directory, got {other:?}"),
        }
    }

    #[test]
    fn worktree_identity_separates_absence_from_access_errors() {
        let root = TempRoot::new();
        assert!(matches!(
            WorktreeIdentity::capture(&root.0.join("absent")),
            WorktreeProbe::Missing
        ));
        assert!(matches!(
            probe_from_error(&io::Error::from(ErrorKind::PermissionDenied)),
            WorktreeProbe::Inaccessible(_)
        ));

        let looped = root.0.join("looped");
        std::os::unix::fs::symlink(&looped, &looped).expect("self symlink");
        assert!(matches!(
            WorktreeIdentity::capture(&looped),
            WorktreeProbe::Inaccessible(_)
        ));
    }

    #[test]
    fn worktree_identity_detects_replacement_at_the_same_path() {
        let root = TempRoot::new();
        let dir = root.0.join("wt");
        fs::create_dir(&dir).expect("original");
        let original = present(&dir);
        assert_eq!(original.binding(), PathBinding::Same);

        fs::remove_dir(&dir).expect("remove original");
        assert_eq!(original.binding(), PathBinding::Missing);

        fs::create_dir(&dir).expect("replacement");
        let replacement = present(&dir);
        assert_eq!(original.binding(), PathBinding::Replaced);
        assert!(original.is_displaced());
        assert!(!replacement.is_displaced());
        assert!(!original.same_directory(&replacement));
    }

    #[test]
    fn worktree_identity_fingerprint_follows_the_git_registration() {
        let root = TempRoot::new();
        let dir = root.0.join("wt");
        fs::create_dir(&dir).expect("worktree");
        let identity = present(&dir);
        assert!(identity.fingerprint().is_none());

        let register = |name: &str| {
            let admin = root.0.join(name);
            fs::create_dir(&admin).expect("admin folder");
            let git_entry = dir.join(".git");
            fs::write(&git_entry, format!("gitdir: {}\n", admin.display())).expect("gitfile");
            fs::write(admin.join("gitdir"), git_entry.display().to_string()).expect("gitdir");
            identity.fingerprint().expect("registered fingerprint")
        };
        let first = register("first");
        assert_eq!(identity.fingerprint(), Some(first.clone()));
        assert_ne!(register("second"), first);
        assert_eq!(identity.binding(), PathBinding::Same);

        fs::rename(&dir, root.0.join("moved")).expect("move worktree");
        assert!(identity.fingerprint().is_none());
    }
}
