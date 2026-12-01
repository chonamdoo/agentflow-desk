use std::fs::{self, File, Metadata};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use crate::SkillBundleError;
use crate::fs_no_follow::open_dir_no_follow;

const RACY_WINDOW: Duration = Duration::from_secs(2);

pub(crate) type FileIdent = Option<(u64, u64)>;

#[cfg(unix)]
pub(crate) fn ident_of(meta: &Metadata) -> FileIdent {
    use std::os::unix::fs::MetadataExt;
    Some((meta.dev(), meta.ino()))
}

#[cfg(not(unix))]
pub(crate) fn ident_of(_meta: &Metadata) -> FileIdent {
    None
}

#[cfg(unix)]
type ChangeMarker = (i64, i64);
#[cfg(not(unix))]
type ChangeMarker = Option<SystemTime>;

/// Identity and change markers of an opened file: (dev, ino, len, mtime, ctime) on Unix, len, mtime and creation time elsewhere.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FileStamp {
    ident: FileIdent,
    pub(crate) len: u64,
    modified: Option<SystemTime>,
    changed: ChangeMarker,
}

impl FileStamp {
    #[cfg(unix)]
    pub(crate) fn of(meta: &Metadata) -> Self {
        use std::os::unix::fs::MetadataExt;
        Self {
            ident: ident_of(meta),
            len: meta.len(),
            modified: meta.modified().ok(),
            changed: (meta.ctime(), meta.ctime_nsec()),
        }
    }

    #[cfg(not(unix))]
    pub(crate) fn of(meta: &Metadata) -> Self {
        Self {
            ident: None,
            len: meta.len(),
            modified: meta.modified().ok(),
            changed: meta.created().ok(),
        }
    }

    #[cfg(unix)]
    fn changed_at(&self) -> Option<SystemTime> {
        let (secs, nanos) = self.changed;
        let nanos = u32::try_from(nanos).ok()?;
        let secs = u64::try_from(secs).ok()?;
        Some(SystemTime::UNIX_EPOCH + Duration::new(secs, nanos))
    }

    #[cfg(not(unix))]
    fn changed_at(&self) -> Option<SystemTime> {
        self.changed
    }

    /// Returns true when the file has been unchanged for longer than the timestamp granularity, so a later equal stamp proves no edit.
    pub(crate) fn is_settled(&self) -> bool {
        let newest = match (self.modified, self.changed_at()) {
            (Some(modified), Some(changed)) => modified.max(changed),
            _ => return false,
        };
        SystemTime::now()
            .duration_since(newest)
            .is_ok_and(|age| age >= RACY_WINDOW)
    }
}

/// A directory held open without following symlinks, read through the open handle where the platform allows.
pub(crate) struct HeldDir {
    handle: File,
    path: PathBuf,
    ident: FileIdent,
}

impl HeldDir {
    pub(crate) fn open(path: &Path) -> Result<Self, SkillBundleError> {
        let (handle, meta) = open_dir_no_follow(path)?;
        Ok(Self {
            handle,
            path: path.to_path_buf(),
            ident: ident_of(&meta),
        })
    }

    pub(crate) fn open_child(&self, name: &str) -> Result<Self, SkillBundleError> {
        let (handle, meta) = open_dir_no_follow(&self.child_access(name))?;
        Ok(Self {
            handle,
            path: self.path.join(name),
            ident: ident_of(&meta),
        })
    }

    #[cfg(target_os = "linux")]
    fn access(&self) -> PathBuf {
        use std::os::fd::AsRawFd;
        let via_fd = PathBuf::from(format!("/proc/self/fd/{}", self.handle.as_raw_fd()));
        if via_fd.is_dir() {
            via_fd
        } else {
            self.path.clone()
        }
    }

    #[cfg(not(target_os = "linux"))]
    fn access(&self) -> PathBuf {
        let _ = &self.handle;
        self.path.clone()
    }

    pub(crate) fn child_access(&self, name: &str) -> PathBuf {
        self.access().join(name)
    }

    pub(crate) fn entries(&self) -> Result<Vec<fs::DirEntry>, SkillBundleError> {
        let mut entries = Vec::new();
        for entry in fs::read_dir(self.access())? {
            entries.push(entry?);
        }
        entries.sort_by_key(fs::DirEntry::file_name);
        Ok(entries)
    }

    pub(crate) fn ensure_unmoved(&self) -> Result<(), SkillBundleError> {
        let meta = fs::symlink_metadata(&self.path)?;
        let same = meta.file_type().is_dir() && ident_of(&meta) == self.ident;
        if same {
            return Ok(());
        }
        Err(SkillBundleError::rejected(
            "source_changed",
            format!(
                "Directory {} was replaced while it was being read",
                self.path.display()
            ),
        ))
    }
}

#[cfg(all(test, unix))]
mod tests {
    use std::fs;
    use std::path::PathBuf;

    use super::HeldDir;

    fn scratch(label: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("safe-fs-{label}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("scratch");
        dir
    }

    fn swap_in_symlink(real: &PathBuf, outside: &PathBuf) {
        let parked = real.with_extension("parked");
        fs::rename(real, &parked).expect("park");
        std::os::unix::fs::symlink(outside, real).expect("symlink");
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_held_directory_keeps_reading_the_original_after_its_path_is_swapped() {
        let root = scratch("held");
        let real = root.join("references");
        let outside = root.join("outside");
        fs::create_dir_all(&real).expect("real");
        fs::create_dir_all(&outside).expect("outside");
        fs::write(real.join("x.md"), b"original").expect("original");
        fs::write(outside.join("x.md"), b"secret").expect("secret");

        let held = HeldDir::open(&real).expect("open");
        swap_in_symlink(&real, &outside);

        let names: Vec<_> = held
            .entries()
            .expect("entries")
            .into_iter()
            .map(|e| e.file_name())
            .collect();
        assert_eq!(names, ["x.md"]);
        let bytes = fs::read(held.child_access("x.md")).expect("read through the handle");
        assert_eq!(bytes, b"original");
        assert!(held.ensure_unmoved().is_err());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn replacing_a_held_directory_is_detected() {
        let root = scratch("unmoved");
        let real = root.join("references");
        let outside = root.join("outside");
        fs::create_dir_all(&real).expect("real");
        fs::create_dir_all(&outside).expect("outside");
        let held = HeldDir::open(&real).expect("open");
        held.ensure_unmoved().expect("still in place");
        swap_in_symlink(&real, &outside);
        assert_eq!(
            held.ensure_unmoved().expect_err("replaced").code(),
            "source_changed"
        );
        let _ = fs::remove_dir_all(&root);
    }
}
