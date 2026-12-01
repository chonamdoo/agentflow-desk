use std::fs::Metadata;
#[cfg(unix)]
use std::time::Duration;
use std::time::SystemTime;

#[cfg(unix)]
const RACY_WINDOW: Duration = Duration::from_secs(2);

/// Identity and change markers of an opened file: (dev, ino, len, mtime, ctime) on Unix; length only elsewhere, where nothing is ever trusted from the cache.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FileStamp {
    #[cfg(unix)]
    ident: (u64, u64),
    pub(crate) len: u64,
    #[cfg(unix)]
    modified: Option<SystemTime>,
    #[cfg(unix)]
    changed: (i64, i64),
}

impl FileStamp {
    #[cfg(unix)]
    pub(crate) fn of(meta: &Metadata) -> Self {
        use std::os::unix::fs::MetadataExt;
        Self {
            ident: (meta.dev(), meta.ino()),
            len: meta.len(),
            modified: meta.modified().ok(),
            changed: (meta.ctime(), meta.ctime_nsec()),
        }
    }

    #[cfg(not(unix))]
    pub(crate) fn of(meta: &Metadata) -> Self {
        Self { len: meta.len() }
    }

    #[cfg(unix)]
    fn changed_at(&self) -> Option<SystemTime> {
        let (secs, nanos) = self.changed;
        let nanos = u32::try_from(nanos).ok()?;
        let secs = u64::try_from(secs).ok()?;
        Some(SystemTime::UNIX_EPOCH + Duration::new(secs, nanos))
    }

    /// Returns true when the file has been unchanged for longer than the timestamp granularity, so a later equal stamp proves no edit.
    #[cfg(unix)]
    pub(crate) fn is_settled(&self, now: SystemTime) -> bool {
        let newest = match (self.modified, self.changed_at()) {
            (Some(modified), Some(changed)) => modified.max(changed),
            _ => return false,
        };
        now.duration_since(newest)
            .is_ok_and(|age| age >= RACY_WINDOW)
    }

    /// Always false off Unix: modification and creation times can be set by the file's owner, so they never prove a file is unchanged.
    #[cfg(not(unix))]
    pub(crate) fn is_settled(&self, _now: SystemTime) -> bool {
        false
    }
}

/// Kind of a directory entry as reported without following links.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(unix), allow(dead_code))]
pub(crate) enum ItemKind {
    File,
    Dir,
    Symlink,
    Other,
}

/// One entry of a held directory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DirItem {
    pub(crate) name: String,
    pub(crate) kind: ItemKind,
}

#[cfg(unix)]
pub(crate) use unix::HeldDir;

#[cfg(not(unix))]
pub(crate) use unsupported::HeldDir;

#[cfg(unix)]
mod unix {
    use std::fs::File;
    use std::path::Path;

    use rustix::fs::{AtFlags, Dir, FileType, Mode, OFlags, openat, statat};

    use super::{DirItem, ItemKind};
    use crate::SkillBundleError;

    fn io_error(errno: rustix::io::Errno) -> SkillBundleError {
        SkillBundleError::Io(std::io::Error::from(errno))
    }

    fn kind_of(file_type: FileType) -> ItemKind {
        match file_type {
            FileType::RegularFile => ItemKind::File,
            FileType::Directory => ItemKind::Dir,
            FileType::Symlink => ItemKind::Symlink,
            _ => ItemKind::Other,
        }
    }

    /// A directory held open by descriptor without following symlinks; every operation below it is relative to that descriptor, so no path can be swapped underneath it.
    pub(crate) struct HeldDir {
        fd: rustix::fd::OwnedFd,
    }

    impl HeldDir {
        pub(crate) fn open(path: &Path) -> Result<Self, SkillBundleError> {
            let flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
            match rustix::fs::open(path, flags, Mode::empty()) {
                Ok(fd) => Ok(Self { fd }),
                Err(errno) => {
                    let is_symlink = std::fs::symlink_metadata(path)
                        .map(|meta| meta.file_type().is_symlink())
                        .unwrap_or(false);
                    if is_symlink {
                        return Err(SkillBundleError::rejected(
                            "symlink_rejected",
                            format!("Symlink rejected: {}", path.display()),
                        ));
                    }
                    Err(io_error(errno))
                }
            }
        }

        fn open_entry(
            &self,
            name: &str,
            flags: OFlags,
        ) -> Result<rustix::fd::OwnedFd, SkillBundleError> {
            let flags = flags | OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
            match openat(&self.fd, name, flags, Mode::empty()) {
                Ok(fd) => Ok(fd),
                Err(errno) => {
                    let is_symlink =
                        statat(&self.fd, name, AtFlags::SYMLINK_NOFOLLOW).is_ok_and(|stat| {
                            FileType::from_raw_mode(stat.st_mode) == FileType::Symlink
                        });
                    if is_symlink {
                        return Err(SkillBundleError::rejected(
                            "symlink_rejected",
                            format!("Symlink rejected: {name}"),
                        ));
                    }
                    Err(io_error(errno))
                }
            }
        }

        pub(crate) fn open_child(&self, name: &str) -> Result<Self, SkillBundleError> {
            Ok(Self {
                fd: self.open_entry(name, OFlags::DIRECTORY)?,
            })
        }

        pub(crate) fn open_file(
            &self,
            name: &str,
        ) -> Result<(File, std::fs::Metadata), SkillBundleError> {
            let file = File::from(self.open_entry(name, OFlags::NONBLOCK)?);
            let meta = file.metadata()?;
            if !meta.file_type().is_file() {
                return Err(SkillBundleError::rejected(
                    "non_regular_file",
                    format!("Not a regular file: {name}"),
                ));
            }
            Ok((file, meta))
        }

        pub(crate) fn entries(&self) -> Result<Vec<DirItem>, SkillBundleError> {
            let mut dir = Dir::read_from(&self.fd).map_err(io_error)?;
            let mut items = Vec::new();
            while let Some(entry) = dir.read() {
                let entry = entry.map_err(io_error)?;
                let raw = entry.file_name().to_bytes();
                if raw == b"." || raw == b".." {
                    continue;
                }
                let name = std::str::from_utf8(raw)
                    .map_err(|_| {
                        SkillBundleError::rejected(
                            "path_not_allowed",
                            format!("Non-UTF-8 file name {:?}", String::from_utf8_lossy(raw)),
                        )
                    })?
                    .to_string();
                let mut kind = kind_of(entry.file_type());
                if entry.file_type() == FileType::Unknown {
                    kind = statat(&self.fd, name.as_str(), AtFlags::SYMLINK_NOFOLLOW)
                        .map(|stat| kind_of(FileType::from_raw_mode(stat.st_mode)))
                        .map_err(io_error)?;
                }
                items.push(DirItem { name, kind });
            }
            items.sort_by(|a, b| a.name.cmp(&b.name));
            Ok(items)
        }
    }
}

#[cfg(not(unix))]
mod unsupported {
    use std::fs::File;
    use std::path::Path;

    use super::DirItem;
    use crate::SkillBundleError;

    fn refuse() -> SkillBundleError {
        SkillBundleError::rejected(
            "intake_unsupported_platform",
            "release add needs descriptor-relative directory reads, which this platform does not provide",
        )
    }

    /// Placeholder for platforms without descriptor-relative reads: every operation refuses, so `release add` fails closed.
    pub(crate) struct HeldDir;

    impl HeldDir {
        pub(crate) fn open(_path: &Path) -> Result<Self, SkillBundleError> {
            Err(refuse())
        }

        pub(crate) fn open_child(&self, _name: &str) -> Result<Self, SkillBundleError> {
            Err(refuse())
        }

        pub(crate) fn open_file(
            &self,
            _name: &str,
        ) -> Result<(File, std::fs::Metadata), SkillBundleError> {
            Err(refuse())
        }

        pub(crate) fn entries(&self) -> Result<Vec<DirItem>, SkillBundleError> {
            Err(refuse())
        }
    }
}

#[cfg(all(test, unix))]
mod tests {
    use std::fs;
    use std::io::Read;
    use std::path::{Path, PathBuf};

    use super::{HeldDir, ItemKind};

    fn scratch(label: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("safe-fs-{label}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("scratch");
        dir
    }

    fn swap_in_symlink(real: &Path, outside: &Path) {
        fs::rename(real, real.with_extension("parked")).expect("park");
        std::os::unix::fs::symlink(outside, real).expect("symlink");
    }

    fn must_fail<T>(
        result: Result<T, crate::SkillBundleError>,
        what: &str,
    ) -> crate::SkillBundleError {
        match result {
            Ok(_) => panic!("{what}"),
            Err(err) => err,
        }
    }

    fn read_through(dir: &HeldDir, name: &str) -> Vec<u8> {
        let (mut file, _) = dir.open_file(name).expect("open file");
        let mut bytes = Vec::new();
        file.read_to_end(&mut bytes).expect("read");
        bytes
    }

    #[test]
    fn a_held_directory_keeps_reading_the_original_after_its_path_is_swapped() {
        let root = scratch("held");
        let real = root.join("references");
        let outside = root.join("outside");
        fs::create_dir_all(&real).expect("real");
        fs::create_dir_all(&outside).expect("outside");
        fs::write(real.join("x.md"), b"original").expect("original");
        fs::write(outside.join("y.md"), b"secret").expect("secret");

        let held = HeldDir::open(&real).expect("open");
        swap_in_symlink(&real, &outside);

        let names: Vec<_> = held
            .entries()
            .expect("entries")
            .into_iter()
            .map(|item| (item.name, item.kind))
            .collect();
        assert_eq!(names, [("x.md".to_string(), ItemKind::File)]);
        assert_eq!(read_through(&held, "x.md"), b"original");
        assert!(held.open_file("y.md").is_err());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_subdirectory_swapped_for_a_symlink_after_enumeration_cannot_be_opened() {
        let root = scratch("child-swap");
        let tree = root.join("tree");
        let outside = root.join("outside");
        fs::create_dir_all(tree.join("references")).expect("references");
        fs::create_dir_all(&outside).expect("outside");
        fs::write(tree.join("references/x.md"), b"original").expect("original");
        fs::write(outside.join("x.md"), b"secret").expect("secret");

        let held = HeldDir::open(&tree).expect("open");
        let listed = held.entries().expect("entries");
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].kind, ItemKind::Dir);

        swap_in_symlink(&tree.join("references"), &outside);

        let err = held
            .open_child("references")
            .err()
            .expect("the swapped entry must not open");
        assert_eq!(err.code(), "symlink_rejected");
        assert_eq!(fs::read(outside.join("x.md")).expect("outside"), b"secret");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_file_swapped_for_a_symlink_after_enumeration_cannot_be_opened() {
        let root = scratch("file-swap");
        let tree = root.join("tree");
        fs::create_dir_all(&tree).expect("tree");
        let secret = root.join("secret.txt");
        fs::write(&secret, b"secret").expect("secret");
        fs::write(tree.join("x.md"), b"original").expect("original");

        let held = HeldDir::open(&tree).expect("open");
        assert_eq!(held.entries().expect("entries")[0].kind, ItemKind::File);
        fs::remove_file(tree.join("x.md")).expect("remove");
        std::os::unix::fs::symlink(&secret, tree.join("x.md")).expect("symlink");

        let err = must_fail(held.open_file("x.md"), "must not follow");
        assert_eq!(err.code(), "symlink_rejected");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn children_of_a_held_directory_are_opened_relative_to_the_handle_not_the_path() {
        let root = scratch("child-via-handle");
        let tree = root.join("tree");
        let lookalike = root.join("lookalike");
        fs::create_dir_all(tree.join("references")).expect("references");
        fs::create_dir_all(lookalike.join("references")).expect("lookalike");
        fs::write(tree.join("references/x.md"), b"original").expect("original");
        fs::write(lookalike.join("references/x.md"), b"secret").expect("secret");

        let held = HeldDir::open(&tree).expect("open");
        swap_in_symlink(&tree, &lookalike);

        let child = held
            .open_child("references")
            .expect("child of the original");
        assert_eq!(read_through(&child, "x.md"), b"original");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn opening_the_root_refuses_a_symlink_and_a_regular_file() {
        let root = scratch("root-kinds");
        let real = root.join("real");
        fs::create_dir_all(&real).expect("real");
        let link = root.join("link");
        std::os::unix::fs::symlink(&real, &link).expect("link");
        assert_eq!(
            HeldDir::open(&link).err().expect("symlink root").code(),
            "symlink_rejected"
        );
        let file = root.join("file");
        fs::write(&file, b"x").expect("file");
        assert!(HeldDir::open(&file).is_err());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn fifos_are_reported_and_refused_without_blocking() {
        let root = scratch("fifo");
        let tree = root.join("tree");
        fs::create_dir_all(&tree).expect("tree");
        let fifo = tree.join("pipe");
        let status = std::process::Command::new("mkfifo")
            .arg(&fifo)
            .status()
            .expect("mkfifo");
        assert!(status.success());
        let held = HeldDir::open(&tree).expect("open");
        assert_eq!(held.entries().expect("entries")[0].kind, ItemKind::Other);
        assert_eq!(
            must_fail(held.open_file("pipe"), "fifo").code(),
            "non_regular_file"
        );
        let _ = fs::remove_dir_all(&root);
    }
}
