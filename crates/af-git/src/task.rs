//! Executable private task Git foundation (§7.1a).
//!
//! `collect_after_stop` requires the caller to prove quiescence. This module
//! proves object/history boundaries, not that a worker has stopped.
pub mod journal;

use rustix::fs::{self as rf, AtFlags, Mode, OFlags};
use serde::{Deserialize, Serialize};
use std::ffi::OsString;
use std::fs::File;
use std::io::{self, Read, Write};
use std::os::fd::{AsRawFd, OwnedFd};
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

type Result<T> = io::Result<T>;
fn invalid(message: impl Into<String>) -> io::Error {
    io::Error::other(message.into())
}
const DIRECTORY: OFlags = OFlags::RDONLY
    .union(OFlags::DIRECTORY)
    .union(OFlags::NOFOLLOW)
    .union(OFlags::CLOEXEC);

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Identity {
    pub dev: u64,
    pub ino: u64,
}
fn identity(fd: &OwnedFd) -> Result<Identity> {
    let stat = rf::fstat(fd)?;
    Ok(Identity {
        #[cfg(target_os = "macos")]
        dev: u64::from(stat.st_dev.cast_unsigned()),
        #[cfg(not(target_os = "macos"))]
        dev: stat.st_dev,
        ino: stat.st_ino,
    })
}
struct Link {
    parent: OwnedFd,
    name: OsString,
    id: Identity,
}
struct Dir {
    fd: OwnedFd,
    links: Vec<Link>,
    path: PathBuf,
}
impl Dir {
    fn open(path: &Path) -> Result<Self> {
        if !path.is_absolute() {
            return Err(invalid("task paths must be absolute"));
        }
        let mut dir = Self {
            fd: rf::open("/", DIRECTORY, Mode::empty())?,
            links: Vec::new(),
            path: PathBuf::from("/"),
        };
        for part in path.components() {
            match part {
                Component::RootDir => {}
                Component::Normal(name) => dir = dir.descend(name)?,
                _ => return Err(invalid("noncanonical task path")),
            }
        }
        dir.check_owner()?;
        Ok(dir)
    }
    fn check_owner(&self) -> Result<()> {
        if rf::fstat(&self.fd)?.st_uid != rustix::process::getuid().as_raw() {
            return Err(invalid("foreign-owned task directory"));
        }
        Ok(())
    }
    fn child(&self, name: &std::ffi::OsStr) -> Result<Self> {
        let dir = self.descend(name)?;
        dir.check_owner()?;
        Ok(dir)
    }
    // Ancestors such as /tmp may belong to root. Pin their identities while
    // enforcing ownership on the actual source/destination directories.
    fn descend(&self, name: &std::ffi::OsStr) -> Result<Self> {
        let fd = rf::openat(&self.fd, name, DIRECTORY, Mode::empty())?;
        let mut links = Vec::new();
        for link in &self.links {
            links.push(Link {
                parent: rustix::io::dup(&link.parent)?,
                name: link.name.clone(),
                id: link.id,
            });
        }
        links.push(Link {
            parent: rustix::io::dup(&self.fd)?,
            name: name.to_owned(),
            id: identity(&fd)?,
        });
        Ok(Self {
            fd,
            links,
            path: self.path.join(name),
        })
    }
    fn create(&self, name: &str) -> Result<Self> {
        component(name)?;
        rf::mkdirat(&self.fd, name, Mode::RWXU)?;
        rf::fsync(&self.fd)?;
        self.child(name.as_ref())
    }
    fn verify(&self) -> Result<()> {
        self.check_owner()?;
        for link in &self.links {
            let fd = rf::openat(&link.parent, &link.name, DIRECTORY, Mode::empty())?;
            if identity(&fd)? != link.id {
                return Err(invalid("task path identity was replaced"));
            }
        }
        Ok(())
    }
    fn cwd(&self) -> PathBuf {
        #[cfg(target_os = "linux")]
        let path = format!("/proc/self/fd/{}", self.fd.as_raw_fd());
        #[cfg(not(target_os = "linux"))]
        let path = format!("/dev/fd/{}", self.fd.as_raw_fd());
        path.into()
    }
    fn names(&self, max_entries: u64) -> Result<Vec<String>> {
        let mut out = Vec::new();
        for entry in rf::Dir::read_from(&self.fd)? {
            let entry = entry?;
            let name = entry
                .file_name()
                .to_str()
                .map_err(|_| invalid("non-UTF8 object name"))?;
            if name != "." && name != ".." {
                if out.len() as u64 >= max_entries {
                    return Err(invalid("object entries exceeded their bound"));
                }
                out.push(name.to_owned());
            }
        }
        out.sort();
        Ok(out)
    }
}
fn component(name: &str) -> Result<()> {
    if name.is_empty()
        || name.len() > 255
        || name == "."
        || name == ".."
        || name.starts_with('-')
        || !name
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"-_.".contains(&c))
    {
        return Err(invalid("invalid task generation component"));
    }
    Ok(())
}
fn oid(value: &str) -> Result<()> {
    if value.len() != 40
        || !value
            .bytes()
            .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
    {
        return Err(invalid("expected a full SHA1 OID"));
    }
    Ok(())
}
fn task_ref(value: &str) -> Result<()> {
    if !value.starts_with("refs/heads/af/")
        || value.split('/').count() != 6
        || !value.ends_with("/head")
        || value.split('/').any(|s| component(s).is_err())
        || value.contains("..")
    {
        return Err(invalid("expected a full task ref"));
    }
    Ok(())
}

/// Explicit collection bounds. These are object-copy bounds, not spend SLOs.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Limits {
    pub bytes: u64,
    pub files: u64,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Allocation {
    pub path: PathBuf,
    pub base: String,
    pub branch: String,
    pub root_identity: Identity,
    pub git_identity: Identity,
    pub objects_identity: Identity,
    pub controller_path: PathBuf,
    pub controller_identity: Identity,
}
#[derive(Clone, Debug)]
pub struct Quarantine {
    path: PathBuf,
    candidate: String,
    base: String,
    identity: Identity,
    controller_path: PathBuf,
    controller_identity: Identity,
    branch: String,
}
impl Quarantine {
    pub fn path(&self) -> &Path {
        &self.path
    }
    pub fn candidate(&self) -> &str {
        &self.candidate
    }
    pub fn base(&self) -> &str {
        &self.base
    }
}
/// Both refs participate in one Git ref transaction; integration never moves.
#[derive(Clone, Copy, Debug)]
pub struct ImportGuard<'a> {
    pub integration_ref: &'a str,
    pub expected_integration: &'a str,
    pub task_ref: &'a str,
    pub expected_task: Option<&'a str>,
}
/// Caller supplies the installation-pinned Git path; there is no PATH lookup.
pub struct Git {
    binary: PathBuf,
    timeout: Duration,
}
impl Git {
    pub fn new(binary: PathBuf, timeout: Duration) -> Result<Self> {
        if !binary.is_absolute() || timeout.is_zero() {
            return Err(invalid("explicit pinned Git and timeout required"));
        }
        Ok(Self { binary, timeout })
    }
    fn run(&self, dir: &Dir, args: &[&str]) -> Result<Vec<u8>> {
        self.run_input(dir, args, None)
    }
    fn run_input(&self, dir: &Dir, args: &[&str], input: Option<&[u8]>) -> Result<Vec<u8>> {
        dir.verify()?;
        let mut child = Command::new(&self.binary)
            .args([
                "-c",
                "core.hooksPath=/dev/null",
                "-c",
                "core.fsmonitor=false",
                "-c",
                "core.commitGraph=false",
                "-c",
                "gc.auto=0",
                "-c",
                "gc.autoDetach=false",
                "-c",
                "maintenance.auto=false",
                "-c",
                "commit.gpgsign=false",
                "-c",
                "tag.gpgsign=false",
                "-c",
                "user.name=agent-flow",
                "-c",
                "user.email=agent-flow@invalid",
            ])
            .args(args)
            .current_dir(dir.cwd())
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .env("LC_ALL", "C")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_NO_REPLACE_OBJECTS", "1")
            .env("GIT_GRAFT_FILE", "/dev/null")
            .env("GIT_TERMINAL_PROMPT", "0")
            .stdin(if input.is_some() {
                Stdio::piped()
            } else {
                Stdio::null()
            })
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()?;
        if let Some(input) = input {
            let result = child.stdin.take().expect("piped stdin").write_all(input);
            if let Err(error) = result {
                let _ = child.kill();
                let _ = child.wait();
                return Err(error);
            }
        }
        fn drain(mut input: impl Read) -> Result<Vec<u8>> {
            let mut kept = Vec::new();
            let mut buf = [0u8; 8192];
            let mut overflow = false;
            loop {
                let n = input.read(&mut buf)?;
                if n == 0 {
                    break;
                }
                if kept.len() + n <= 1024 * 1024 {
                    kept.extend_from_slice(&buf[..n]);
                } else {
                    overflow = true;
                }
            }
            if overflow {
                Err(invalid("Git output exceeded its bound"))
            } else {
                Ok(kept)
            }
        }
        let stdout = child.stdout.take().expect("piped stdout");
        let stderr = child.stderr.take().expect("piped stderr");
        let out = std::thread::spawn(move || drain(stdout));
        let err = std::thread::spawn(move || drain(stderr));
        let start = Instant::now();
        let status = loop {
            if let Some(status) = child.try_wait()? {
                break status;
            }
            if start.elapsed() >= self.timeout {
                let _ = child.kill();
                let _ = child.wait();
                return Err(invalid("task Git timed out"));
            }
            std::thread::sleep(Duration::from_millis(2));
        };
        let stdout = out
            .join()
            .map_err(|_| invalid("Git stdout reader failed"))??;
        let stderr = err
            .join()
            .map_err(|_| invalid("Git stderr reader failed"))??;
        if !status.success() {
            return Err(invalid(format!(
                "task Git failed: {}",
                String::from_utf8_lossy(&stderr)
            )));
        }
        dir.verify()?;
        Ok(stdout)
    }
    /// Fresh private repository. Existing names are never adopted or removed.
    /// Failure leaves an unpublished generation for identity-based recovery.
    pub fn allocate(
        &self,
        common: &Path,
        parent: &Path,
        name: &str,
        base: &str,
        branch: &str,
        limits: Limits,
    ) -> Result<Allocation> {
        oid(base)?;
        task_ref(branch)?;
        component(name)?;
        let controller = Dir::open(common)?;
        let source = controller.child("objects".as_ref())?;
        let root = Dir::open(parent)?.create(name)?;
        self.run(&root, &["init", "--template=", "."])?;
        let git = root.child(".git".as_ref())?;
        let objects = git.child("objects".as_ref())?;
        copy_objects(&source, &objects, limits, false, false)?;
        validate_packs(self, &git, &objects)?;
        self.run(&root, &["fsck", "--strict", "--no-reflogs", base])?;
        self.run(&root, &["update-ref", branch, base, &"0".repeat(40)])?;
        self.run(&root, &["symbolic-ref", "HEAD", branch])?;
        self.run(&root, &["reset", "--hard", base])?;
        source.verify()?;
        root.verify()?;
        Ok(Allocation {
            path: root.path.clone(),
            base: base.into(),
            branch: branch.into(),
            root_identity: identity(&root.fd)?,
            git_identity: identity(&git.fd)?,
            objects_identity: identity(&objects.fd)?,
            controller_path: controller.path,
            controller_identity: identity(&controller.fd)?,
        })
    }
    /// Import only into the protected controller repository pinned at allocation.
    /// The managed launcher must deny the worker writes to this repository.
    pub fn publish_task(
        &self,
        quarantine: &Quarantine,
        guard: ImportGuard<'_>,
        limits: Limits,
    ) -> Result<()> {
        task_ref(guard.task_ref)?;
        oid(guard.expected_integration)?;
        if let Some(previous) = guard.expected_task {
            oid(previous)?;
        }
        let run = quarantine
            .branch
            .split('/')
            .nth(3)
            .ok_or_else(|| invalid("missing task run"))?;
        if guard.task_ref != quarantine.branch
            || guard.integration_ref != format!("refs/heads/int-{run}")
        {
            return Err(invalid("publication refs differ from the allocation"));
        }
        let source = Dir::open(&quarantine.path)?;
        if identity(&source.fd)? != quarantine.identity {
            return Err(invalid("quarantine identity changed"));
        }
        let controller = Dir::open(&quarantine.controller_path)?;
        if identity(&controller.fd)? != quarantine.controller_identity {
            return Err(invalid("controller repository identity changed"));
        }
        self.run(
            &source,
            &["fsck", "--strict", "--no-reflogs", &quarantine.candidate],
        )?;
        self.run(
            &source,
            &[
                "merge-base",
                "--is-ancestor",
                &quarantine.base,
                &quarantine.candidate,
            ],
        )?;
        let objects = source.child("objects".as_ref())?;
        let target = controller.child("objects".as_ref())?;
        copy_objects(&objects, &target, limits, true, true)?;
        validate_packs(self, &controller, &target)?;
        self.run(
            &controller,
            &[
                "--git-dir=.",
                "fsck",
                "--strict",
                "--no-reflogs",
                &quarantine.candidate,
            ],
        )?;
        source.verify()?;
        objects.verify()?;
        target.verify()?;
        controller.verify()?;
        let zero = "0".repeat(40);
        let transaction = format!(
            "start\nverify {} {}\nupdate {} {} {}\nprepare\ncommit\n",
            guard.integration_ref,
            guard.expected_integration,
            guard.task_ref,
            quarantine.candidate,
            guard.expected_task.unwrap_or(&zero)
        );
        self.run_input(
            &controller,
            &["--git-dir=.", "update-ref", "--stdin"],
            Some(transaction.as_bytes()),
        )?;
        Ok(())
    }
    /// No privileged Git reads the task Gitdir. Caller must first prove stop.
    pub fn collect_after_stop(
        &self,
        allocation: &Allocation,
        parent: &Path,
        name: &str,
        candidate: &str,
        handoff_sha: &str,
        limits: Limits,
    ) -> Result<Quarantine> {
        oid(candidate)?;
        oid(handoff_sha)?;
        if candidate != handoff_sha {
            return Err(invalid("handoff SHA differs from candidate"));
        }
        let root = Dir::open(&allocation.path)?;
        let git = root.child(".git".as_ref())?;
        let objects = git.child("objects".as_ref())?;
        if identity(&root.fd)? != allocation.root_identity
            || identity(&git.fd)? != allocation.git_identity
            || identity(&objects.fd)? != allocation.objects_identity
        {
            return Err(invalid("task allocation identity changed"));
        }
        let quarantine = Dir::open(parent)?.create(name)?;
        self.run(&quarantine, &["init", "--bare", "--template=", "."])?;
        let target = quarantine.child("objects".as_ref())?;
        copy_objects(&objects, &target, limits, true, false)?;
        validate_packs(self, &quarantine, &target)?;
        self.run(
            &quarantine,
            &["fsck", "--strict", "--no-reflogs", candidate],
        )?;
        self.run(
            &quarantine,
            &["merge-base", "--is-ancestor", &allocation.base, candidate],
        )?;
        self.run(
            &quarantine,
            &[
                "update-ref",
                "refs/heads/candidate",
                candidate,
                &"0".repeat(40),
            ],
        )?;
        root.verify()?;
        git.verify()?;
        objects.verify()?;
        quarantine.verify()?;
        Ok(Quarantine {
            path: quarantine.path.clone(),
            candidate: candidate.into(),
            base: allocation.base.clone(),
            identity: identity(&quarantine.fd)?,
            controller_path: allocation.controller_path.clone(),
            controller_identity: allocation.controller_identity,
            branch: allocation.branch.clone(),
        })
    }
}
fn hex(s: &str, n: usize) -> bool {
    s.len() == n
        && s.bytes()
            .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
}
fn copy_objects(
    source: &Dir,
    target: &Dir,
    limits: Limits,
    private: bool,
    existing: bool,
) -> Result<()> {
    let mut left = limits;
    for name in source.names(258)? {
        let sub = source.child(name.as_ref())?;
        if name == "info" {
            if rf::statat(&sub.fd, "alternates", AtFlags::SYMLINK_NOFOLLOW).is_ok() {
                return Err(invalid("task objects must not use alternates"));
            }
            continue;
        }
        if name != "pack" && !hex(&name, 2) {
            return Err(invalid("unsupported object directory"));
        }
        let dest = match target.child(name.as_ref()) {
            Ok(d) => d,
            Err(e) if e.kind() == io::ErrorKind::NotFound => target.create(&name)?,
            Err(e) => return Err(e),
        };
        for file in sub.names(left.files)? {
            // Count every entry, including discarded worker pack indexes.
            left.files = left
                .files
                .checked_sub(1)
                .ok_or_else(|| invalid("object count exceeded its bound"))?;
            if name == "pack" {
                let Some((stem, extension)) = file.rsplit_once('.') else {
                    return Err(invalid("unsupported pack entry"));
                };
                if !stem.strip_prefix("pack-").is_some_and(|s| hex(s, 40))
                    || !["pack", "idx", "rev", "bitmap", "keep"].contains(&extension)
                {
                    return Err(invalid("unsupported pack entry"));
                }
                if extension != "pack" {
                    continue;
                }
            } else if !hex(&file, 38) {
                return Err(invalid("unsupported loose object name"));
            }
            let input = rf::openat(
                &sub.fd,
                &file,
                OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
                Mode::empty(),
            )?;
            let before = rf::fstat(&input)?;
            if rf::FileType::from_raw_mode(before.st_mode) != rf::FileType::RegularFile
                || before.st_uid != rustix::process::getuid().as_raw()
                || (private && before.st_nlink != 1)
            {
                return Err(invalid("unsafe object file"));
            }
            let mut output = match rf::openat(
                &dest.fd,
                &file,
                OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC,
                Mode::RUSR | Mode::WUSR,
            ) {
                Ok(fd) => Some(File::from(fd)),
                Err(rustix::io::Errno::EXIST) if existing => {
                    let fd = rf::openat(
                        &dest.fd,
                        &file,
                        OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
                        Mode::empty(),
                    )?;
                    let stat = rf::fstat(&fd)?;
                    if rf::FileType::from_raw_mode(stat.st_mode) != rf::FileType::RegularFile
                        || stat.st_uid != rustix::process::getuid().as_raw()
                    {
                        return Err(invalid("unsafe existing controller object"));
                    }
                    // Existing content is revalidated by fsck before publication.
                    None
                }
                Err(error) => return Err(error.into()),
            };
            let mut input = File::from(input);
            let mut buf = [0u8; 64 * 1024];
            loop {
                let n = input.read(&mut buf)?;
                if n == 0 {
                    break;
                }
                left.bytes = left
                    .bytes
                    .checked_sub(n as u64)
                    .ok_or_else(|| invalid("object bytes exceeded their bound"))?;
                if let Some(output) = output.as_mut() {
                    output.write_all(&buf[..n])?;
                }
            }
            if let Some(output) = output {
                output.sync_all()?;
            }
            let after = rf::fstat(&input)?;
            if (
                before.st_dev,
                before.st_ino,
                before.st_size,
                before.st_mtime,
                before.st_mtime_nsec,
                before.st_ctime,
                before.st_ctime_nsec,
            ) != (
                after.st_dev,
                after.st_ino,
                after.st_size,
                after.st_mtime,
                after.st_mtime_nsec,
                after.st_ctime,
                after.st_ctime_nsec,
            ) {
                return Err(invalid("object changed during collection"));
            }
            sub.verify()?;
            dest.verify()?;
        }
        rf::fsync(&dest.fd)?;
    }
    source.verify()?;
    target.verify()?;
    Ok(())
}
fn validate_packs(git: &Git, control: &Dir, objects: &Dir) -> Result<()> {
    let pack = objects.child("pack".as_ref())?;
    for file in pack.names(u64::MAX)? {
        if file.ends_with(".pack") {
            let path = objects.path.join("pack").join(&file);
            git.run(
                control,
                &[
                    "index-pack",
                    "--strict",
                    path.to_str().ok_or_else(|| invalid("non-UTF8 pack path"))?,
                ],
            )?;
        }
    }
    Ok(())
}
