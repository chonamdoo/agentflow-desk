//! Filesystem primitives of the install transaction (packaging r1 §5.1 (7),
//! design §14.1 v2.10.4).
//!
//! Every write is bound to a directory fd: a [`Root`] is opened once and each
//! path below it is walked component by component with
//! `openat(O_DIRECTORY|O_NOFOLLOW)`, so a parent replaced by a symlink after
//! the plan fails the walk instead of redirecting the write. Files are
//! replaced by an `O_EXCL|O_NOFOLLOW` staging file, fsync, `renameat` in the
//! same directory fd and a directory fsync. [`Root::write_checked`] re-reads
//! the current bytes through the same directory fd right before the write
//! and refuses when they are not the bytes the plan saw.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::fd::OwnedFd;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use rustix::fs::{
    AtFlags, Mode, OFlags, fchmod, fstat, fsync, mkdirat, openat, renameat, statat, symlinkat,
    unlinkat,
};

static COUNTER: AtomicU64 = AtomicU64::new(0);

/// `mode` (permission bits) as the platform's `mode_t` (32 bits on Linux,
/// 16 on macOS — §32.x feat/1b-darwin-port).
#[allow(clippy::useless_conversion)]
fn raw_mode(mode: u32) -> Mode {
    Mode::from_raw_mode(rustix::fs::RawMode::try_from(mode & 0o7777).unwrap_or(0))
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    af_core::ledger::sha256_hex(bytes)
}

/// Open without following a final symlink.
pub fn open_nofollow(path: &Path) -> io::Result<File> {
    OpenOptions::new()
        .read(true)
        .custom_flags((OFlags::NOFOLLOW | OFlags::CLOEXEC | OFlags::NONBLOCK).bits() as i32)
        .open(path)
}

#[derive(Debug)]
pub enum RegularRead {
    Missing,
    NotRegular,
    Bytes(Vec<u8>),
    Io(io::Error),
}

pub fn read_regular_kind(path: &Path) -> RegularRead {
    match fs::symlink_metadata(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return RegularRead::Missing,
        Err(e) => return RegularRead::Io(e),
        Ok(meta) if !meta.is_file() => return RegularRead::NotRegular,
        Ok(_) => {}
    }
    let mut file = match open_nofollow(path) {
        Ok(f) => f,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return RegularRead::Missing,
        Err(e) if rustix::io::Errno::from_io_error(&e) == Some(rustix::io::Errno::LOOP) => {
            return RegularRead::NotRegular;
        }
        Err(e) => return RegularRead::Io(e),
    };
    let mut bytes = Vec::new();
    if let Err(e) = file.read_to_end(&mut bytes) {
        if rustix::io::Errno::from_io_error(&e) == Some(rustix::io::Errno::ISDIR) {
            return RegularRead::NotRegular;
        }
        return RegularRead::Io(e);
    }
    RegularRead::Bytes(bytes)
}

/// The bytes of a regular file (never through a final symlink); `None` when absent.
pub fn read_regular(path: &Path) -> io::Result<Option<Vec<u8>>> {
    match read_regular_kind(path) {
        RegularRead::Missing => Ok(None),
        RegularRead::NotRegular => Err(io::Error::other(format!(
            "{} is not a regular file",
            path.display()
        ))),
        RegularRead::Bytes(bytes) => Ok(Some(bytes)),
        RegularRead::Io(e) => Err(e),
    }
}

/// The first existing component of `base/rel` (below `base`) that is a
/// symlink or not a directory where one is needed.
pub fn unsafe_component(base: &Path, rel: &Path) -> Option<PathBuf> {
    let mut current = base.to_path_buf();
    let parts: Vec<Component<'_>> = rel.components().collect();
    for (i, part) in parts.iter().enumerate() {
        current.push(part.as_os_str());
        match fs::symlink_metadata(&current) {
            Err(_) => return None,
            Ok(meta) if meta.file_type().is_symlink() => return Some(current),
            Ok(meta) if i + 1 < parts.len() && !meta.is_dir() => return Some(current),
            Ok(_) => {}
        }
    }
    None
}

/// `.<name>.af-staging.<pid>.<n>` — the only names [`Root`] stages under.
pub fn is_staging_name(name: &str) -> bool {
    let Some(rest) = name.strip_prefix('.') else {
        return false;
    };
    let Some((stem, tail)) = rest.rsplit_once(".af-staging.") else {
        return false;
    };
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    !stem.is_empty()
        && tail
            .split_once('.')
            .is_some_and(|(pid, n)| digits(pid) && digits(n))
}

/// A write refused because the target is not what the plan read.
pub const CHANGED: &str = "changed since the plan";

#[cfg(any(test, feature = "test-seams"))]
pub mod faults {
    //! Crash injection for tests: the Nth durable mutation (counted
    //! from 1) fails before it happens, as if the process died there.
    use std::cell::Cell;
    thread_local! {
        pub static FAIL_AT: Cell<Option<usize>> = const { Cell::new(None) };
        pub static COUNT: Cell<usize> = const { Cell::new(0) };
    }
    #[cfg(test)]
    pub fn arm(at: Option<usize>) {
        FAIL_AT.with(|f| f.set(at));
        COUNT.with(|c| c.set(0));
    }
    #[cfg(test)]
    pub fn count() -> usize {
        COUNT.with(Cell::get)
    }

    /// One install-touching unit test at a time across the whole crate
    /// (install, recover, gc): a child one test's install forks inherits
    /// every other thread's lease fds until it execs, so tests in different
    /// modules must share this one lock, not a lock per module.
    #[cfg(test)]
    pub fn serial() -> std::sync::MutexGuard<'static, ()> {
        static SERIAL: std::sync::Mutex<()> = std::sync::Mutex::new(());
        SERIAL
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    #[cfg(test)]
    thread_local! {
        /// Runs after the staging file is written and fsynced, before the
        /// final re-check and rename (the window a concurrent edit can hit).
        pub static BEFORE_RENAME: std::cell::RefCell<Option<Box<dyn Fn()>>> =
            const { std::cell::RefCell::new(None) };
    }
    #[cfg(test)]
    pub fn before_rename() {
        BEFORE_RENAME.with(|h| {
            if let Some(hook) = h.borrow().as_ref() {
                hook();
            }
        });
    }
}

fn mutation() -> io::Result<()> {
    #[cfg(any(test, feature = "test-seams"))]
    {
        let at = faults::FAIL_AT.with(|f| f.get());
        #[cfg(feature = "test-seams")]
        let at = at.or_else(|| {
            std::env::var("AF_TEST_INSTALL_FAIL_AT")
                .ok()?
                .parse::<usize>()
                .ok()
        });
        let n = faults::COUNT.with(|c| {
            c.set(c.get() + 1);
            c.get()
        });
        if at == Some(n) {
            return Err(io::Error::other("injected crash"));
        }
    }
    Ok(())
}

/// A durable-mutation point for the crash-injection counter (test builds
/// only; a no-op otherwise).
pub fn mutation_point() -> io::Result<()> {
    mutation()
}

const DIR_FLAGS: OFlags = OFlags::RDONLY
    .union(OFlags::DIRECTORY)
    .union(OFlags::NOFOLLOW)
    .union(OFlags::CLOEXEC);

fn name_of(rel: &Path) -> io::Result<(PathBuf, String)> {
    let parent = rel.parent().unwrap_or(Path::new("")).to_path_buf();
    let name = rel
        .file_name()
        .ok_or_else(|| io::Error::other("path has no file name"))?
        .to_string_lossy()
        .into_owned();
    Ok((parent, name))
}

fn symlinked(path: &Path) -> io::Error {
    io::Error::other(format!(
        "{} is a symlink or not a directory (refusing to write through it)",
        path.display()
    ))
}

/// A directory whose descendants are written only through fds.
pub struct Root {
    fd: OwnedFd,
    path: PathBuf,
}

impl Root {
    pub fn open(path: &Path) -> io::Result<Root> {
        let fd = rustix::fs::open(path, DIR_FLAGS, Mode::empty())?;
        Ok(Root {
            fd,
            path: path.to_path_buf(),
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The fd of `rel` (a directory), walked without following symlinks;
    /// missing components are created (`mode`) when `create`.
    fn dir(&self, rel: &Path, create: Option<u32>) -> io::Result<OwnedFd> {
        let mut fd = rustix::io::dup(&self.fd)?;
        let mut walked = self.path.clone();
        for part in rel.components() {
            let Component::Normal(name) = part else {
                return Err(io::Error::other("unexpected path component"));
            };
            walked.push(name);
            let next = match openat(&fd, name, DIR_FLAGS, Mode::empty()) {
                Ok(next) => next,
                Err(rustix::io::Errno::NOENT) if create.is_some() => {
                    mutation()?;
                    match mkdirat(&fd, name, raw_mode(create.unwrap_or(0o755))) {
                        Ok(()) | Err(rustix::io::Errno::EXIST) => {}
                        Err(e) => return Err(e.into()),
                    }
                    fsync(&fd)?;
                    openat(&fd, name, DIR_FLAGS, Mode::empty()).map_err(|e| match e {
                        rustix::io::Errno::LOOP | rustix::io::Errno::NOTDIR => symlinked(&walked),
                        other => other.into(),
                    })?
                }
                Err(rustix::io::Errno::LOOP | rustix::io::Errno::NOTDIR) => {
                    return Err(symlinked(&walked));
                }
                Err(e) => return Err(e.into()),
            };
            fd = next;
        }
        Ok(fd)
    }

    pub fn ensure_dir(&self, rel: &Path, mode: u32) -> io::Result<()> {
        self.dir(rel, Some(mode)).map(drop)
    }

    fn read_in_capped(
        dir: &OwnedFd,
        name: &str,
        max_bytes: Option<usize>,
    ) -> io::Result<Option<Vec<u8>>> {
        let fd = match openat(
            dir,
            name,
            OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
            Mode::empty(),
        ) {
            Ok(fd) => fd,
            Err(rustix::io::Errno::NOENT) => return Ok(None),
            Err(rustix::io::Errno::LOOP) => {
                return Err(io::Error::other(format!("{name} is a symlink")));
            }
            Err(e) => return Err(e.into()),
        };
        let stat = fstat(&fd)?;
        if !rustix::fs::FileType::from_raw_mode(stat.st_mode).is_file() {
            return Err(io::Error::other(format!("{name} is not a regular file")));
        }
        if let Some(limit) = max_bytes
            && u64::try_from(stat.st_size).is_ok_and(|sz| sz > limit as u64)
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("{name} exceeds {limit} bytes"),
            ));
        }
        let mut bytes = Vec::new();
        let mut file = File::from(fd);
        match max_bytes {
            Some(limit) => {
                file.take((limit as u64).saturating_add(1))
                    .read_to_end(&mut bytes)?;
                if bytes.len() > limit {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        format!("{name} exceeds {limit} bytes"),
                    ));
                }
            }
            None => {
                file.read_to_end(&mut bytes)?;
            }
        }
        Ok(Some(bytes))
    }

    fn read_in(dir: &OwnedFd, name: &str) -> io::Result<Option<Vec<u8>>> {
        Self::read_in_capped(dir, name, None)
    }

    fn read_maybe_capped(
        &self,
        rel: &Path,
        max_bytes: Option<usize>,
    ) -> io::Result<Option<Vec<u8>>> {
        let (parent, name) = name_of(rel)?;
        match self.dir(&parent, None) {
            Ok(dir) => Self::read_in_capped(&dir, &name, max_bytes),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e),
        }
    }

    /// The bytes of `rel` read through the walked directory fd.
    pub fn read(&self, rel: &Path) -> io::Result<Option<Vec<u8>>> {
        self.read_maybe_capped(rel, None)
    }

    /// The bytes of `rel` read through the walked directory fd, refusing with
    /// `InvalidData` without reading past `max_bytes + 1` bytes when larger.
    pub fn read_capped(&self, rel: &Path, max_bytes: usize) -> io::Result<Option<Vec<u8>>> {
        self.read_maybe_capped(rel, Some(max_bytes))
    }

    #[cfg(target_os = "linux")]
    fn inode_is_executing(dev: u64, ino: u64) -> io::Result<bool> {
        use std::os::unix::fs::MetadataExt;
        for entry in fs::read_dir("/proc")? {
            let Ok(entry) = entry else {
                continue;
            };
            let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
                continue;
            };
            if name.is_empty() || !name.bytes().all(|b| b.is_ascii_digit()) {
                continue;
            }
            if let Ok(meta) = fs::metadata(entry.path().join("exe"))
                && meta.dev() == dev
                && meta.ino() == ino
            {
                return Ok(true);
            }
        }
        Ok(false)
    }

    #[cfg(target_os = "linux")]
    pub(crate) fn fence_executable_replacement(
        &self,
        rel: &Path,
        replacement: Option<&[u8]>,
    ) -> io::Result<Option<OwnedFd>> {
        let (parent, name) = name_of(rel)?;
        let dir = match self.dir(&parent, None) {
            Ok(dir) => dir,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e),
        };
        let Some(bytes) = Self::read_in(&dir, &name)? else {
            return Ok(None);
        };
        if replacement == Some(bytes.as_slice()) {
            return Ok(None);
        }
        let fd = match openat(
            &dir,
            name.as_str(),
            OFlags::WRONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
            Mode::empty(),
        ) {
            Ok(fd) => fd,
            Err(rustix::io::Errno::ACCESS) => {
                let ro = openat(
                    &dir,
                    name.as_str(),
                    OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
                    Mode::empty(),
                )?;
                let open = fstat(&ro)?;
                let named = rustix::fs::statat(&dir, name.as_str(), AtFlags::SYMLINK_NOFOLLOW)?;
                if !rustix::fs::FileType::from_raw_mode(open.st_mode).is_file()
                    || (open.st_dev, open.st_ino) != (named.st_dev, named.st_ino)
                {
                    return Err(io::Error::other(
                        "installed executable changed while opening the replacement fence",
                    ));
                }
                let euid = rustix::process::geteuid().as_raw();
                if open.st_uid != euid || (open.st_mode & 0o200) != 0 {
                    return Err(io::Error::from(rustix::io::Errno::ACCESS));
                }
                if Self::inode_is_executing(open.st_dev, open.st_ino)? {
                    return Err(io::Error::from(rustix::io::Errno::TXTBSY));
                }
                return Ok(None);
            }
            Err(e) => return Err(e.into()),
        };
        let open = fstat(&fd)?;
        let named = rustix::fs::statat(&dir, name.as_str(), AtFlags::SYMLINK_NOFOLLOW)?;
        if !rustix::fs::FileType::from_raw_mode(open.st_mode).is_file()
            || (open.st_dev, open.st_ino) != (named.st_dev, named.st_ino)
        {
            return Err(io::Error::other(
                "installed executable changed while opening the replacement fence",
            ));
        }
        Ok(Some(fd))
    }

    pub fn entry_exists(&self, rel: &Path) -> io::Result<bool> {
        let (parent, name) = name_of(rel)?;
        match self.dir(&parent, None).and_then(|dir| {
            rustix::fs::statat(&dir, name.as_str(), AtFlags::SYMLINK_NOFOLLOW).map_err(Into::into)
        }) {
            Ok(_) => Ok(true),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
            Err(e) => Err(e),
        }
    }

    fn staging(dir: &OwnedFd, name: &str, mode: u32) -> io::Result<(String, OwnedFd)> {
        loop {
            let staging = format!(
                ".{name}.af-staging.{}.{}",
                std::process::id(),
                COUNTER.fetch_add(1, Ordering::Relaxed)
            );
            match openat(
                dir,
                staging.as_str(),
                OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC,
                raw_mode(mode),
            ) {
                Ok(fd) => return Ok((staging, fd)),
                Err(rustix::io::Errno::EXIST) => continue,
                Err(e) => return Err(e.into()),
            }
        }
    }

    /// Replace `rel` with `bytes`. `expect` is the digest the plan saw
    /// (`Some(None)` = absent); a different current state refuses with
    /// [`CHANGED`] and writes nothing.
    pub fn write_checked(
        &self,
        rel: &Path,
        bytes: &[u8],
        mode: u32,
        expect: Option<Option<&str>>,
    ) -> io::Result<()> {
        let (parent, name) = name_of(rel)?;
        let dir = self.dir(&parent, Some(0o755))?;
        let unchanged = || -> io::Result<()> {
            if let Some(expected) = expect {
                let current = Self::read_in(&dir, &name)?;
                let digest = current.as_deref().map(sha256_hex);
                if digest.as_deref() != expected {
                    return Err(io::Error::other(format!("{}: {CHANGED}", rel.display())));
                }
            }
            Ok(())
        };
        unchanged()?;
        mutation()?;
        let (staging, fd) = Self::staging(&dir, &name, mode)?;
        let result = (|| -> io::Result<()> {
            let mut file = File::from(fd);
            file.write_all(bytes)?;
            fchmod(&file, raw_mode(mode))?;
            file.sync_all()?;
            #[cfg(test)]
            faults::before_rename();
            // Again right before the rename, through the same dir fd: an
            // edit made while the staging file was written is never replaced.
            unchanged()?;
            renameat(&dir, staging.as_str(), &dir, name.as_str())?;
            fsync(&dir)?;
            Ok(())
        })();
        if result.is_err() {
            let _ = unlinkat(&dir, staging.as_str(), AtFlags::empty());
        }
        result
    }

    pub fn write(&self, rel: &Path, bytes: &[u8], mode: u32) -> io::Result<()> {
        self.write_checked(rel, bytes, mode, None)
    }

    /// Replace `rel` with a symlink to `target`.
    pub fn symlink(&self, target: &Path, rel: &Path) -> io::Result<()> {
        let (parent, name) = name_of(rel)?;
        let dir = self.dir(&parent, Some(0o755))?;
        mutation()?;
        let staging = format!(
            ".{name}.af-staging.{}.{}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed)
        );
        symlinkat(target, &dir, staging.as_str())?;
        if let Err(e) = renameat(&dir, staging.as_str(), &dir, name.as_str()) {
            let _ = unlinkat(&dir, staging.as_str(), AtFlags::empty());
            return Err(e.into());
        }
        fsync(&dir)?;
        Ok(())
    }

    /// Remove the file `rel` (absent = done).
    pub fn remove(&self, rel: &Path) -> io::Result<()> {
        let (parent, name) = name_of(rel)?;
        let dir = match self.dir(&parent, None) {
            Ok(dir) => dir,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(e) => return Err(e),
        };
        mutation()?;
        match unlinkat(&dir, name.as_str(), AtFlags::empty()) {
            Ok(()) | Err(rustix::io::Errno::NOENT) => {}
            Err(e) => return Err(e.into()),
        }
        fsync(&dir)?;
        Ok(())
    }

    /// Remove the regular file `rel` only while it still holds the bytes of
    /// `expect` (a sha256), judged through the same directory fd right
    /// before the unlink; different bytes refuse with [`CHANGED`] and keep
    /// the file. Absent = done.
    pub fn remove_checked(&self, rel: &Path, expect: &str) -> io::Result<()> {
        let (parent, name) = name_of(rel)?;
        let dir = match self.dir(&parent, None) {
            Ok(dir) => dir,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(e) => return Err(e),
        };
        match Self::read_in(&dir, &name)? {
            None => return Ok(()),
            Some(bytes) if sha256_hex(&bytes) == expect => {}
            Some(_) => return Err(io::Error::other(format!("{}: {CHANGED}", rel.display()))),
        }
        mutation()?;
        match unlinkat(&dir, name.as_str(), AtFlags::empty()) {
            Ok(()) | Err(rustix::io::Errno::NOENT) => {}
            Err(e) => return Err(e.into()),
        }
        fsync(&dir)?;
        Ok(())
    }

    /// Remove the directory `rel` when it is empty (absent, not empty or not
    /// a directory = left as it is).
    pub fn remove_empty_dir(&self, rel: &Path) -> io::Result<()> {
        let (parent, name) = name_of(rel)?;
        let dir = match self.dir(&parent, None) {
            Ok(dir) => dir,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(e) => return Err(e),
        };
        mutation()?;
        match unlinkat(&dir, name.as_str(), AtFlags::REMOVEDIR) {
            Ok(()) => fsync(&dir)?,
            Err(
                rustix::io::Errno::NOENT
                | rustix::io::Errno::NOTEMPTY
                | rustix::io::Errno::EXIST
                | rustix::io::Errno::NOTDIR,
            ) => {}
            Err(e) => return Err(e.into()),
        }
        Ok(())
    }

    /// Remove the staging files a killed install left below `rel`
    /// (`.<name>.af-staging.<pid>.<n>`, files and symlinks only; directories
    /// are walked without following symlinks). Returns what was removed.
    pub fn sweep_staging(&self, rel: &Path) -> io::Result<Vec<String>> {
        let mut removed = Vec::new();
        let entries = match fs::read_dir(self.path.join(rel)) {
            Ok(entries) => entries,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(removed),
            Err(e) => return Err(e),
        };
        if unsafe_component(&self.path, rel).is_some() {
            return Ok(removed);
        }
        for entry in entries {
            let entry = entry?;
            let name = entry.file_name().to_string_lossy().into_owned();
            let kind = entry.file_type()?;
            let child = rel.join(&name);
            if kind.is_dir() {
                removed.extend(self.sweep_staging(&child)?);
            } else if is_staging_name(&name) {
                self.remove(&child)?;
                removed.push(child.to_string_lossy().into_owned());
            }
        }
        Ok(removed)
    }

    /// Remove the directory `rel` and everything below it (absent = done).
    /// Directories are walked without following symlinks: a symlink or file
    /// entry is unlinked as itself, never through. `rel` itself must be a
    /// real directory below real directories.
    pub fn remove_tree(&self, rel: &Path) -> io::Result<()> {
        match fs::symlink_metadata(self.path.join(rel)) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(e) => return Err(e),
            Ok(m) if !m.is_dir() => return Err(symlinked(&self.path.join(rel))),
            Ok(_) => {}
        }
        if let Some(bad) = unsafe_component(&self.path, rel) {
            return Err(symlinked(&bad));
        }
        let mut names: Vec<(String, bool)> = Vec::new();
        for entry in fs::read_dir(self.path.join(rel))? {
            let entry = entry?;
            names.push((
                entry.file_name().to_string_lossy().into_owned(),
                entry.file_type()?.is_dir(),
            ));
        }
        names.sort();
        for (name, dir) in names {
            let child = rel.join(&name);
            if dir {
                self.remove_tree(&child)?;
            } else {
                self.remove(&child)?;
            }
        }
        self.remove_empty_dir(rel)
    }

    fn rename_noreplace(dir: &OwnedFd, from: &str, to: &str) -> io::Result<()> {
        #[cfg(any(target_os = "macos", target_os = "linux"))]
        let res = rustix::fs::renameat_with(dir, from, dir, to, rustix::fs::RenameFlags::NOREPLACE);
        #[cfg(not(any(target_os = "macos", target_os = "linux")))]
        let res = renameat(dir, from, dir, to);
        match res {
            Ok(()) => Ok(()),
            Err(
                rustix::io::Errno::NOSYS | rustix::io::Errno::OPNOTSUPP | rustix::io::Errno::INVAL,
            ) => renameat(dir, from, dir, to).map_err(io::Error::from),
            Err(e) => Err(e.into()),
        }
    }

    /// Write `files` into a unique staging directory beside `rel` and rename
    /// it into `rel` atomically through the parent directory fd. Any write
    /// error or concurrent destination conflict removes the staging directory
    /// and leaves `rel` untouched.
    pub fn write_dir_tree_atomic<S, B, I>(
        &self,
        rel: &Path,
        files: I,
        mode: u32,
        allow_empty_existing: bool,
    ) -> io::Result<()>
    where
        S: AsRef<str>,
        B: AsRef<[u8]>,
        I: IntoIterator<Item = (S, B)>,
    {
        let (parent, name) = name_of(rel)?;
        let parent_dir = self.dir(&parent, Some(0o755))?;
        mutation()?;
        let staging = loop {
            let candidate = format!(
                ".{name}.af-staging.{}.{}",
                std::process::id(),
                COUNTER.fetch_add(1, Ordering::Relaxed)
            );
            match mkdirat(&parent_dir, candidate.as_str(), raw_mode(0o755)) {
                Ok(()) => break candidate,
                Err(rustix::io::Errno::EXIST) => continue,
                Err(e) => return Err(e.into()),
            }
        };
        let stage_rel = if parent.as_os_str().is_empty() {
            PathBuf::from(&staging)
        } else {
            parent.join(&staging)
        };
        let result = (|| -> io::Result<()> {
            for (file_rel, bytes) in files {
                let file_rel = file_rel.as_ref();
                let file_path = Path::new(file_rel);
                if file_rel.is_empty()
                    || !file_path
                        .components()
                        .all(|c| matches!(c, Component::Normal(_)))
                {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidInput,
                        format!("{file_rel}: not a plain relative path"),
                    ));
                }
                let target = stage_rel.join(file_path);
                self.write_checked(&target, bytes.as_ref(), mode, Some(None))?;
            }
            let stage_fd = openat(
                &parent_dir,
                staging.as_str(),
                OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
                Mode::empty(),
            )?;
            fsync(&stage_fd)?;
            drop(stage_fd);
            #[cfg(test)]
            faults::before_rename();
            match statat(&parent_dir, name.as_str(), AtFlags::SYMLINK_NOFOLLOW) {
                Ok(st) => {
                    let is_dir = rustix::fs::FileType::from_raw_mode(st.st_mode).is_dir();
                    if !allow_empty_existing || !is_dir {
                        return Err(io::Error::new(
                            io::ErrorKind::AlreadyExists,
                            format!("{} already exists", rel.display()),
                        ));
                    }
                }
                Err(rustix::io::Errno::NOENT) => {}
                Err(e) => return Err(e.into()),
            }
            let rename_res = if !allow_empty_existing {
                Self::rename_noreplace(&parent_dir, staging.as_str(), name.as_str())
            } else {
                renameat(&parent_dir, staging.as_str(), &parent_dir, name.as_str())
                    .map_err(io::Error::from)
            };
            match rename_res {
                Ok(()) => {
                    fsync(&parent_dir)?;
                    Ok(())
                }
                Err(e)
                    if matches!(
                        rustix::io::Errno::from_io_error(&e),
                        Some(
                            rustix::io::Errno::EXIST
                                | rustix::io::Errno::NOTEMPTY
                                | rustix::io::Errno::NOTDIR
                        )
                    ) =>
                {
                    Err(io::Error::new(
                        io::ErrorKind::AlreadyExists,
                        format!("{} already exists", rel.display()),
                    ))
                }
                Err(e) => Err(e),
            }
        })();
        if result.is_err() {
            let _ = self.remove_tree(&stage_rel);
        }
        result
    }

    /// Move `from` to `to` (both below this root; `to`'s parent is created).
    pub fn rename(&self, from: &Path, to: &Path) -> io::Result<()> {
        let (from_parent, from_name) = name_of(from)?;
        let (to_parent, to_name) = name_of(to)?;
        let from_dir = self.dir(&from_parent, None)?;
        let to_dir = self.dir(&to_parent, Some(0o700))?;
        mutation()?;
        renameat(&from_dir, from_name.as_str(), &to_dir, to_name.as_str())?;
        fsync(&to_dir)?;
        fsync(&from_dir)?;
        Ok(())
    }
}

/// `YYYY-MM-DDTHH:MM:SSZ` (UTC) — record metadata only.
pub fn now_rfc3339() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let days = i64::try_from(secs / 86_400).unwrap_or(0);
    let rem = secs % 86_400;
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z",
        rem / 3_600,
        rem % 3_600 / 60,
        rem % 60
    )
}

/// `{pretty JSON}\n` with sorted keys.
pub fn json_bytes(value: &serde_json::Value) -> Vec<u8> {
    let mut out = serde_json::to_vec_pretty(value).expect("JSON values serialise");
    out.push(b'\n');
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("af-fsutil-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn a_parent_replaced_by_a_symlink_is_never_written_through() {
        let base = scratch("swap");
        let inside = base.join("root");
        fs::create_dir_all(inside.join("a/b")).unwrap();
        let outside = base.join("outside");
        fs::create_dir_all(&outside).unwrap();
        let root = Root::open(&inside).unwrap();
        // The plan saw a real directory; it is swapped for a symlink before the write.
        fs::rename(inside.join("a/b"), inside.join("a/b.old")).unwrap();
        symlink(&outside, inside.join("a/b")).unwrap();
        let error = root.write(Path::new("a/b/f"), b"x", 0o644).unwrap_err();
        assert!(error.to_string().contains("symlink"), "{error}");
        assert_eq!(fs::read_dir(&outside).unwrap().count(), 0);
        assert!(root.read(Path::new("a/b/f")).is_err());
        fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn write_checked_refuses_a_file_changed_since_the_plan() {
        let base = scratch("checked");
        let root = Root::open(&base).unwrap();
        root.write(Path::new("d/f"), b"one", 0o644).unwrap();
        let planned = sha256_hex(b"one");
        fs::write(base.join("d/f"), b"user edit").unwrap();
        let error = root
            .write_checked(Path::new("d/f"), b"two", 0o644, Some(Some(&planned)))
            .unwrap_err();
        assert!(error.to_string().contains(CHANGED));
        assert_eq!(fs::read(base.join("d/f")).unwrap(), b"user edit");
        let error = root
            .write_checked(Path::new("d/g"), b"two", 0o644, Some(Some(&planned)))
            .unwrap_err();
        assert!(error.to_string().contains(CHANGED));
        root.write_checked(Path::new("d/g"), b"two", 0o644, Some(None))
            .unwrap();
        fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn an_edit_made_while_the_staging_file_is_written_is_never_replaced() {
        let base = scratch("staging-window");
        let root = Root::open(&base).unwrap();
        root.write(Path::new("d/f"), b"one", 0o644).unwrap();
        let planned = sha256_hex(b"one");
        let target = base.join("d/f");
        faults::BEFORE_RENAME.with(|h| {
            *h.borrow_mut() = Some(Box::new(move || {
                fs::write(&target, b"saved meanwhile").unwrap()
            }));
        });
        let error = root
            .write_checked(Path::new("d/f"), b"two", 0o644, Some(Some(&planned)))
            .unwrap_err();
        faults::BEFORE_RENAME.with(|h| *h.borrow_mut() = None);
        assert!(error.to_string().contains(CHANGED), "{error}");
        assert_eq!(fs::read(base.join("d/f")).unwrap(), b"saved meanwhile");
        let names: Vec<String> = fs::read_dir(base.join("d"))
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, vec!["f".to_owned()]);
        fs::remove_dir_all(base).unwrap();
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn fence_executable_replacement_allows_idle_readonly_binary() {
        use std::os::unix::fs::PermissionsExt;

        let base = scratch("fence-ro-idle");
        let root = Root::open(&base).unwrap();
        root.write(Path::new("bin/af"), b"old-binary", 0o555)
            .unwrap();
        fs::set_permissions(base.join("bin/af"), fs::Permissions::from_mode(0o555)).unwrap();
        let fence = root
            .fence_executable_replacement(Path::new("bin/af"), Some(b"new-binary"))
            .unwrap();
        assert!(fence.is_none());
        root.write_checked(Path::new("bin/af"), b"new-binary", 0o755, None)
            .unwrap();
        assert_eq!(
            root.read(Path::new("bin/af")).unwrap().unwrap(),
            b"new-binary"
        );
        fs::remove_dir_all(base).unwrap();
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn fence_executable_replacement_refuses_running_readonly_binary_with_txtbsy() {
        use std::os::unix::fs::PermissionsExt;

        let base = scratch("fence-ro-busy");
        let sleep_src = Path::new("/bin/sleep");
        assert!(sleep_src.is_file(), "/bin/sleep required");
        fs::create_dir_all(base.join("bin")).unwrap();
        let installed = base.join("bin/af");
        fs::copy(sleep_src, &installed).unwrap();
        fs::set_permissions(&installed, fs::Permissions::from_mode(0o555)).unwrap();
        let mut child = std::process::Command::new(&installed)
            .arg("30")
            .spawn()
            .unwrap();
        let root = Root::open(&base).unwrap();
        let err = root
            .fence_executable_replacement(Path::new("bin/af"), Some(b"new-binary"))
            .unwrap_err();
        assert_eq!(
            err.raw_os_error(),
            Some(rustix::io::Errno::TXTBSY.raw_os_error()),
            "expected ETXTBSY, got {err}"
        );
        let _ = child.kill();
        let _ = child.wait();
        assert!(
            root.fence_executable_replacement(Path::new("bin/af"), Some(b"new-binary"))
                .unwrap()
                .is_none()
        );
        fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn read_capped_enforces_limit_before_full_read_and_preserves_nofollow() {
        let base = scratch("read-capped");
        let root = Root::open(&base).unwrap();
        root.write(Path::new("d/exact.txt"), b"12345", 0o644)
            .unwrap();
        root.write(Path::new("d/over.txt"), &vec![b'x'; 1024], 0o644)
            .unwrap();
        symlink(base.join("d/exact.txt"), base.join("d/link.txt")).unwrap();

        assert_eq!(
            root.read_capped(Path::new("d/missing.txt"), 5).unwrap(),
            None
        );
        assert_eq!(
            root.read_capped(Path::new("d/exact.txt"), 5)
                .unwrap()
                .as_deref(),
            Some(&b"12345"[..])
        );
        let err_one_over = root.read_capped(Path::new("d/exact.txt"), 4).unwrap_err();
        assert_eq!(err_one_over.kind(), io::ErrorKind::InvalidData);
        let err_big = root.read_capped(Path::new("d/over.txt"), 64).unwrap_err();
        assert_eq!(err_big.kind(), io::ErrorKind::InvalidData);
        let err_link = root.read_capped(Path::new("d/link.txt"), 64).unwrap_err();
        assert!(err_link.to_string().contains("symlink"), "{err_link}");
        fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn write_dir_tree_atomic_cleans_up_on_error_and_blocks_concurrent_conflict() {
        let base = scratch("tree-atomic");
        let root = Root::open(&base).unwrap();

        let bad_tree = [
            ("SKILL.md", b"# ok\n".as_slice()),
            ("../escape.md", b"nope"),
        ];
        let err = root
            .write_dir_tree_atomic(Path::new("skills/retryable"), bad_tree, 0o644, false)
            .unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::InvalidInput);
        assert!(!base.join("skills/retryable").exists());
        assert_eq!(fs::read_dir(base.join("skills")).unwrap().count(), 0);

        let good_tree = [
            ("SKILL.md", b"# imported\n".as_slice()),
            ("references/guide.md", b"guide\n"),
        ];
        root.write_dir_tree_atomic(Path::new("skills/retryable"), good_tree, 0o644, false)
            .unwrap();
        assert_eq!(
            fs::read(base.join("skills/retryable/references/guide.md")).unwrap(),
            b"guide\n"
        );
        let entries: Vec<String> = fs::read_dir(base.join("skills"))
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(entries, vec!["retryable".to_owned()]);

        let race_dest = base.join("skills/raced");
        let race_dest_clone = race_dest.clone();
        faults::BEFORE_RENAME.with(|h| {
            *h.borrow_mut() = Some(Box::new(move || {
                if !race_dest_clone.exists() {
                    fs::create_dir_all(&race_dest_clone).unwrap();
                    fs::write(race_dest_clone.join("SKILL.md"), b"concurrent").unwrap();
                }
            }));
        });
        let race_err = root
            .write_dir_tree_atomic(Path::new("skills/raced"), good_tree, 0o644, false)
            .unwrap_err();
        faults::BEFORE_RENAME.with(|h| *h.borrow_mut() = None);
        assert_eq!(race_err.kind(), io::ErrorKind::AlreadyExists, "{race_err}");
        assert_eq!(fs::read(race_dest.join("SKILL.md")).unwrap(), b"concurrent");
        assert!(!race_dest.join("references/guide.md").exists());

        let empty_dest = base.join("skills/empty-ok");
        fs::create_dir_all(&empty_dest).unwrap();
        root.write_dir_tree_atomic(Path::new("skills/empty-ok"), good_tree, 0o644, true)
            .unwrap();
        assert_eq!(
            fs::read(empty_dest.join("SKILL.md")).unwrap(),
            b"# imported\n"
        );

        let all_names: Vec<String> = fs::read_dir(base.join("skills"))
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert!(
            all_names.iter().all(|n| !is_staging_name(n)),
            "leftover staging entries: {all_names:?}"
        );
        fs::remove_dir_all(base).unwrap();
    }
}
