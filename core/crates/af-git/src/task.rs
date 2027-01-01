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
#[cfg(target_os = "linux")]
use std::os::fd::AsRawFd;
use std::os::fd::OwnedFd;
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
                parent: rustix::io::fcntl_dupfd_cloexec(&link.parent, 0)?,
                name: link.name.clone(),
                id: link.id,
            });
        }
        links.push(Link {
            parent: rustix::io::fcntl_dupfd_cloexec(&self.fd, 0)?,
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
    fn enter(&self, command: &mut Command) -> Result<()> {
        #[cfg(target_os = "linux")]
        command.current_dir(format!("/proc/self/fd/{}", self.fd.as_raw_fd()));
        #[cfg(not(target_os = "linux"))]
        af_sandbox::supervise::enter_directory(
            command,
            rustix::io::fcntl_dupfd_cloexec(&self.fd, 0)?,
        );
        Ok(())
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
/// Git omits dangling aliases from for-each-ref; inspect the pinned loose ref
/// as well so recovery cannot mistake an alias for an absent/direct ref.
fn reject_symbolic_ref(controller: &Dir, name: &str) -> Result<()> {
    let mut parts: Vec<_> = name.split('/').collect();
    let leaf = parts
        .pop()
        .ok_or_else(|| invalid("missing ref component"))?;
    let mut dir = Dir::open(&controller.path)?;
    for part in parts {
        component(part)?;
        dir = match dir.child(part.as_ref()) {
            Ok(dir) => dir,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(error) => return Err(error),
        };
    }
    let fd = match rf::openat(
        &dir.fd,
        leaf,
        OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
        Mode::empty(),
    ) {
        Ok(fd) => fd,
        Err(rustix::io::Errno::NOENT) => return Ok(()),
        Err(error) => return Err(error.into()),
    };
    let before = rf::fstat(&fd)?;
    if rf::FileType::from_raw_mode(before.st_mode) != rf::FileType::RegularFile
        || before.st_uid != rustix::process::getuid().as_raw()
        || before.st_nlink != 1
        || before.st_size > 4096
    {
        return Err(invalid("unsafe loose publication ref"));
    }
    let mut file = File::from(fd);
    let mut bytes = Vec::new();
    Read::by_ref(&mut file).take(4097).read_to_end(&mut bytes)?;
    if !same_stat(&before, &rf::fstat(&file)?)
        || !same_stat(
            &before,
            &rf::statat(&dir.fd, leaf, AtFlags::SYMLINK_NOFOLLOW)?,
        )
    {
        return Err(invalid("publication ref changed during observation"));
    }
    if bytes.starts_with(b"ref:") {
        return Err(invalid("publication ref is a symbolic alias"));
    }
    let value =
        std::str::from_utf8(&bytes).map_err(|_| invalid("invalid publication ref bytes"))?;
    oid(value.strip_suffix('\n').unwrap_or(value))?;
    dir.verify()?;
    controller.verify()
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

/// Explicit object input/export bounds, including discarded metadata and the
/// generated pack plus index. Preparation additionally allows 4 MiB/4096 entries
/// for Git metadata (depth <= 32). These are not spend SLOs.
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
/// Errors before ref dispatch are refusals. After dispatch an I/O/timeout or
/// postcheck error cannot prove whether Git committed: reobserve pinned refs.
#[derive(Debug)]
pub enum PublicationError {
    Refused(io::Error),
    Unknown(io::Error),
}
impl From<io::Error> for PublicationError {
    fn from(error: io::Error) -> Self {
        Self::Refused(error)
    }
}
impl std::fmt::Display for PublicationError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Refused(e) => write!(f, "publication refused: {e}"),
            Self::Unknown(e) => {
                write!(f, "publication outcome unknown; reobserve pinned refs: {e}")
            }
        }
    }
}
impl std::error::Error for PublicationError {}
#[derive(Debug, PartialEq, Eq)]
pub struct PublicationRefs {
    pub integration: Option<String>,
    pub task: Option<String>,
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
        self.run_io(dir, args, input, None)
    }
    fn run_io(
        &self,
        dir: &Dir,
        args: &[&str],
        input: Option<&[u8]>,
        output: Option<(File, u64)>,
    ) -> Result<Vec<u8>> {
        dir.verify()?;
        let mut command = Command::new(&self.binary);
        dir.enter(&mut command)?;
        let mut child = command
            .args([
                "-c",
                "core.hooksPath=/dev/null",
                "-c",
                "core.fsmonitor=false",
                "-c",
                "core.commitGraph=false",
                "-c",
                "pack.writeReverseIndex=false",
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
        let out = std::thread::spawn(move || {
            if let Some((mut file, bound)) = output {
                let mut input = stdout;
                let mut left = bound;
                let mut buf = [0u8; 65536];
                loop {
                    let n = input.read(&mut buf)?;
                    if n == 0 {
                        break;
                    }
                    left = left
                        .checked_sub(n as u64)
                        .ok_or_else(|| invalid("object bytes exceeded their bound"))?;
                    file.write_all(&buf[..n])?;
                }
                file.sync_all()?;
                Ok(Vec::new())
            } else {
                drain(stdout)
            }
        });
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
    /// The source is the trusted controller or our validated quarantine,
    /// never the worker Gitdir. Pack output is streamed under the byte bound.
    fn export_closure(&self, source: &Dir, target: &Dir, tip: &str, limits: Limits) -> Result<()> {
        let objects = target.child("objects".as_ref())?;
        let pack = objects.child("pack".as_ref())?;
        let stage = unique("tmp_pack");
        let raw = format!("{stage}.pack");
        let idx = format!("{stage}.idx");
        let fd = rf::openat(
            &pack.fd,
            &raw,
            OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC,
            Mode::RUSR | Mode::WUSR,
        )?;
        self.run_io(
            source,
            &["--git-dir=.", "pack-objects", "--stdout", "--revs"],
            Some(format!("{tip}\n").as_bytes()),
            Some((File::from(fd), limits.bytes)),
        )?;
        let raw_path = format!("objects/pack/{raw}");
        let idx_path = format!("objects/pack/{idx}");
        let hash = self.run(
            target,
            &[
                "--git-dir=.",
                "index-pack",
                "--strict",
                "--index-version=2",
                "-o",
                &idx_path,
                &raw_path,
            ],
        )?;
        let hash = std::str::from_utf8(&hash)
            .map_err(|_| invalid("invalid pack hash"))?
            .trim();
        oid(hash)?;
        let mut bytes = 0u64;
        for name in [&raw, &idx] {
            let fd = rf::openat(
                &pack.fd,
                name,
                OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
                Mode::empty(),
            )?;
            let stat = rf::fstat(&fd)?;
            bytes = bytes
                .checked_add(
                    u64::try_from(stat.st_size)
                        .map_err(|_| invalid("invalid generated pack size"))?,
                )
                .ok_or_else(|| invalid("object bytes exceeded their bound"))?;
            if bytes > limits.bytes || limits.files < 2 {
                return Err(invalid("generated pack exceeded object bounds"));
            }
            rf::fsync(&fd)?;
        }
        for (name, extension) in [(&raw, "pack"), (&idx, "idx")] {
            let final_name = format!("pack-{hash}.{extension}");
            rf::linkat(&pack.fd, name, &pack.fd, &final_name, AtFlags::empty())?;
            rf::unlinkat(&pack.fd, name, AtFlags::empty())?;
        }
        rf::fsync(&pack.fd)?;
        self.run(
            target,
            &[
                "--git-dir=.",
                "fsck",
                "--strict",
                "--no-reflogs",
                "--no-dangling",
                "--no-progress",
                tip,
            ],
        )?;
        inspect_objects(&objects, limits, true)?;
        source.verify()?;
        target.verify()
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
        self.export_closure(&controller, &git, base, limits)?;
        self.run(
            &root,
            &[
                "fsck",
                "--strict",
                "--no-reflogs",
                "--no-dangling",
                "--no-progress",
                base,
            ],
        )?;
        self.run(&root, &["update-ref", branch, base, &"0".repeat(40)])?;
        self.run(&root, &["symbolic-ref", "HEAD", branch])?;
        self.run(&root, &["reset", "--hard", base])?;
        // Git does not promise fsync for all HEAD/config/index/ref files.
        // Finish those writes before an allocation can gain a durable receipt.
        let mut sync_bound = Limits {
            bytes: limits.bytes.saturating_add(4 * 1024 * 1024),
            files: limits.files.saturating_add(4096),
        };
        sync_private_tree(&git, &mut sync_bound, 0)?;
        rf::fsync(&root.fd)?;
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
    ) -> std::result::Result<(), PublicationError> {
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
            return Err(invalid("publication refs differ from the allocation").into());
        }
        let source = Dir::open(&quarantine.path)?;
        if identity(&source.fd)? != quarantine.identity {
            return Err(invalid("quarantine identity changed").into());
        }
        let controller = Dir::open(&quarantine.controller_path)?;
        if identity(&controller.fd)? != quarantine.controller_identity {
            return Err(invalid("controller repository identity changed").into());
        }
        reject_symbolic_ref(&controller, guard.integration_ref)?;
        reject_symbolic_ref(&controller, guard.task_ref)?;
        // Refuse a known symbolic alias early. The transaction also uses
        // --no-deref, so a concurrent alias replacement cannot redirect writes.
        let refs = self.run(
            &controller,
            &[
                "--git-dir=.",
                "for-each-ref",
                "--format=%(refname) %(symref)",
                guard.integration_ref,
                guard.task_ref,
            ],
        )?;
        let refs = std::str::from_utf8(&refs).map_err(|_| invalid("invalid ref metadata"))?;
        for line in refs.lines() {
            let (name, symbolic) = line
                .split_once(' ')
                .ok_or_else(|| invalid("invalid ref metadata"))?;
            if (name == guard.integration_ref || name == guard.task_ref) && !symbolic.is_empty() {
                return Err(invalid("publication refs must not be symbolic aliases").into());
            }
        }
        self.run(
            &source,
            &[
                "fsck",
                "--strict",
                "--no-reflogs",
                "--no-dangling",
                "--no-progress",
                &quarantine.candidate,
            ],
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
        // Only controller-owned Git reads the validated quarantine. Export a
        // reachable closure into another private store before shared writes.
        let export = source.create(&unique("export"))?;
        self.run(&export, &["init", "--bare", "--template=", "."])?;
        self.export_closure(&source, &export, &quarantine.candidate, limits)?;
        let objects = export.child("objects".as_ref())?;
        let target = controller.child("objects".as_ref())?;
        copy_objects(&objects, &target, limits, true, true)?;
        self.run(
            &controller,
            &[
                "--git-dir=.",
                "rev-list",
                "--objects",
                "--quiet",
                "--missing=error",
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
            &["--git-dir=.", "update-ref", "--no-deref", "--stdin"],
            Some(transaction.as_bytes()),
        )
        .map_err(PublicationError::Unknown)?;
        Ok(())
    }
    /// Controller-only FF: verify the published exact task candidate and CAS
    /// the owned integration ref without dereferencing a symbolic alias.
    pub fn advance_integration(
        &self,
        quarantine: &Quarantine,
        expected: &str,
    ) -> std::result::Result<(), PublicationError> {
        oid(expected)?;
        let refs = self.publication_refs(quarantine)?;
        if refs.task.as_deref() != Some(quarantine.candidate.as_str())
            || refs.integration.as_deref() != Some(expected)
        {
            return Err(invalid("integration CAS precondition changed").into());
        }
        let controller = Dir::open(&quarantine.controller_path)?;
        if identity(&controller.fd)? != quarantine.controller_identity {
            return Err(invalid("controller identity changed").into());
        }
        let run = quarantine
            .branch
            .split('/')
            .nth(3)
            .ok_or_else(|| invalid("missing run"))?;
        let integration = format!("refs/heads/int-{run}");
        reject_symbolic_ref(&controller, &integration)?;
        reject_symbolic_ref(&controller, &quarantine.branch)?;
        let transaction = format!(
            "start\nverify {} {}\nupdate {} {} {}\nprepare\ncommit\n",
            quarantine.branch, quarantine.candidate, integration, quarantine.candidate, expected
        );
        self.run_input(
            &controller,
            &["--git-dir=.", "update-ref", "--no-deref", "--stdin"],
            Some(transaction.as_bytes()),
        )
        .map_err(PublicationError::Unknown)?;
        Ok(())
    }
    /// Read actual refs from the allocation-pinned controller after an Unknown.
    /// Observation does not retry, move integration, or adopt another repository.
    pub fn publication_refs(&self, quarantine: &Quarantine) -> Result<PublicationRefs> {
        let controller = Dir::open(&quarantine.controller_path)?;
        if identity(&controller.fd)? != quarantine.controller_identity {
            return Err(invalid("controller repository identity changed"));
        }
        let run = quarantine
            .branch
            .split('/')
            .nth(3)
            .ok_or_else(|| invalid("missing task run"))?;
        let integration = format!("refs/heads/int-{run}");
        reject_symbolic_ref(&controller, &integration)?;
        reject_symbolic_ref(&controller, &quarantine.branch)?;
        let bytes = self.run(
            &controller,
            &[
                "--git-dir=.",
                "for-each-ref",
                "--format=%(refname) %(objectname) %(symref)",
                &integration,
                &quarantine.branch,
            ],
        )?;
        let text =
            std::str::from_utf8(&bytes).map_err(|_| invalid("invalid publication ref output"))?;
        let mut refs = PublicationRefs {
            integration: None,
            task: None,
        };
        for line in text.lines() {
            let mut fields = line.splitn(3, ' ');
            let name = fields
                .next()
                .ok_or_else(|| invalid("invalid publication ref output"))?;
            let value = fields
                .next()
                .ok_or_else(|| invalid("invalid publication ref output"))?;
            let symbolic = fields
                .next()
                .ok_or_else(|| invalid("invalid publication ref output"))?;
            if (name == integration || name == quarantine.branch) && !symbolic.is_empty() {
                return Err(invalid("publication ref is a symbolic alias"));
            }
            oid(value)?;
            if name == integration {
                refs.integration = Some(value.into());
            }
            if name == quarantine.branch {
                refs.task = Some(value.into());
            }
        }
        reject_symbolic_ref(&controller, &integration)?;
        reject_symbolic_ref(&controller, &quarantine.branch)?;
        Ok(refs)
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
            &[
                "fsck",
                "--strict",
                "--no-reflogs",
                "--no-dangling",
                "--no-progress",
                candidate,
            ],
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
/// Bounded component-FD traversal, only before exposing the generation to a
/// worker. A successful syscall ordering is not a power-loss experiment.
fn sync_private_tree(dir: &Dir, left: &mut Limits, depth: u32) -> Result<()> {
    if depth > 32 {
        return Err(invalid("private Git metadata nesting exceeded its bound"));
    }
    dir.verify()?;
    for name in dir.names(left.files)? {
        left.files = left
            .files
            .checked_sub(1)
            .ok_or_else(|| invalid("private Git metadata count exceeded its bound"))?;
        let before = rf::statat(&dir.fd, &name, AtFlags::SYMLINK_NOFOLLOW)?;
        match rf::FileType::from_raw_mode(before.st_mode) {
            rf::FileType::Directory => {
                let child = dir.child(name.as_ref())?;
                sync_private_tree(&child, left, depth + 1)?;
            }
            rf::FileType::RegularFile => {
                if before.st_uid != rustix::process::getuid().as_raw() || before.st_nlink != 1 {
                    return Err(invalid("unsafe private Git metadata"));
                }
                left.bytes = left
                    .bytes
                    .checked_sub(
                        u64::try_from(before.st_size)
                            .map_err(|_| invalid("invalid private Git metadata size"))?,
                    )
                    .ok_or_else(|| invalid("private Git metadata bytes exceeded their bound"))?;
                let fd = rf::openat(
                    &dir.fd,
                    &name,
                    OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
                    Mode::empty(),
                )?;
                if !same_stat(&before, &rf::fstat(&fd)?) {
                    return Err(invalid("private Git metadata changed before sync"));
                }
                rf::fsync(&fd)?;
                if !same_stat(&before, &rf::fstat(&fd)?)
                    || !same_stat(
                        &before,
                        &rf::statat(&dir.fd, &name, AtFlags::SYMLINK_NOFOLLOW)?,
                    )
                {
                    return Err(invalid("private Git metadata changed during sync"));
                }
            }
            _ => return Err(invalid("unsafe private Git metadata")),
        }
    }
    rf::fsync(&dir.fd)?;
    dir.verify()
}
fn unique(prefix: &str) -> String {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    format!(
        "{prefix}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    )
}
fn hex(s: &str, n: usize) -> bool {
    s.len() == n
        && s.bytes()
            .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
}
struct ObjectInput {
    directory: String,
    directory_identity: Identity,
    name: String,
    stat: rf::Stat,
    copy: bool,
}
fn same_stat(a: &rf::Stat, b: &rf::Stat) -> bool {
    (
        a.st_dev,
        a.st_ino,
        a.st_mode,
        a.st_uid,
        a.st_nlink,
        a.st_size,
        a.st_mtime,
        a.st_mtime_nsec,
        a.st_ctime,
        a.st_ctime_nsec,
    ) == (
        b.st_dev,
        b.st_ino,
        b.st_mode,
        b.st_uid,
        b.st_nlink,
        b.st_size,
        b.st_mtime,
        b.st_mtime_nsec,
        b.st_ctime,
        b.st_ctime_nsec,
    )
}
/// Inspect and charge the whole input before the first destination write.
fn inspect_objects(source: &Dir, limits: Limits, private: bool) -> Result<Vec<ObjectInput>> {
    let mut left = limits;
    let mut inputs = Vec::new();
    for directory in source.names(258)? {
        if directory != "info" && directory != "pack" && !hex(&directory, 2) {
            return Err(invalid("unsupported object directory"));
        }
        let sub = source.child(directory.as_ref())?;
        for name in sub.names(left.files)? {
            left.files = left
                .files
                .checked_sub(1)
                .ok_or_else(|| invalid("object count exceeded its bound"))?;
            let copy = if directory == "info" {
                if name == "alternates" || name == "http-alternates" {
                    return Err(invalid("task objects must not use alternates"));
                }
                false
            } else if directory == "pack" {
                let (stem, extension) = name
                    .rsplit_once('.')
                    .ok_or_else(|| invalid("unsupported pack entry"))?;
                if !stem.strip_prefix("pack-").is_some_and(|s| hex(s, 40))
                    || !["pack", "idx", "rev", "bitmap", "keep"].contains(&extension)
                {
                    return Err(invalid("unsupported pack entry"));
                }
                extension == "pack"
            } else {
                if !hex(&name, 38) {
                    return Err(invalid("unsupported loose object name"));
                }
                true
            };
            let stat = rf::statat(&sub.fd, &name, AtFlags::SYMLINK_NOFOLLOW)?;
            if rf::FileType::from_raw_mode(stat.st_mode) != rf::FileType::RegularFile
                || stat.st_uid != rustix::process::getuid().as_raw()
                || (private && stat.st_nlink != 1)
            {
                return Err(invalid("unsafe object file or metadata"));
            }
            let size = u64::try_from(stat.st_size).map_err(|_| invalid("invalid object size"))?;
            left.bytes = left
                .bytes
                .checked_sub(size)
                .ok_or_else(|| invalid("object bytes exceeded their bound"))?;
            inputs.push(ObjectInput {
                directory: directory.clone(),
                directory_identity: identity(&sub.fd)?,
                name,
                stat,
                copy,
            });
        }
        sub.verify()?;
    }
    source.verify()?;
    Ok(inputs)
}
fn copy_objects(
    source: &Dir,
    target: &Dir,
    limits: Limits,
    private: bool,
    existing: bool,
) -> Result<()> {
    use std::sync::atomic::{AtomicU64, Ordering};
    static TEMP: AtomicU64 = AtomicU64::new(0);
    let mut inputs = inspect_objects(source, limits, private)?;
    if existing {
        for entry in &mut inputs {
            if entry.directory == "pack" && entry.name.ends_with(".idx") {
                entry.copy = true;
            }
        }
    }
    for entry in &inputs {
        if !entry.copy {
            continue;
        }
        let sub = source.child(entry.directory.as_ref())?;
        if identity(&sub.fd)? != entry.directory_identity {
            return Err(invalid("object directory changed"));
        }
        let fd = rf::openat(
            &sub.fd,
            &entry.name,
            OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
            Mode::empty(),
        )?;
        if !same_stat(&rf::fstat(&fd)?, &entry.stat) {
            return Err(invalid("object changed before copy"));
        }
        let dest = match target.child(entry.directory.as_ref()) {
            Ok(d) => d,
            Err(e) if e.kind() == io::ErrorKind::NotFound => target.create(&entry.directory)?,
            Err(e) => return Err(e),
        };
        let prefix = if entry.directory == "pack" {
            "tmp_pack_"
        } else {
            "tmp_obj_"
        };
        let temporary = format!(
            "{prefix}{}-{}",
            std::process::id(),
            TEMP.fetch_add(1, Ordering::Relaxed)
        );
        let fd_out = rf::openat(
            &dest.fd,
            &temporary,
            OFlags::RDWR | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC,
            Mode::RUSR | Mode::WUSR,
        )?;
        let mut output = File::from(fd_out);
        let mut input = File::from(fd);
        let expected =
            u64::try_from(entry.stat.st_size).map_err(|_| invalid("invalid object size"))?;
        let copied = io::copy(
            &mut Read::by_ref(&mut input).take(expected + 1),
            &mut output,
        )?;
        if copied != expected
            || !same_stat(&rf::fstat(&input)?, &entry.stat)
            || !same_stat(
                &rf::statat(&sub.fd, &entry.name, AtFlags::SYMLINK_NOFOLLOW)?,
                &entry.stat,
            )
        {
            return Err(invalid("object changed during copy"));
        }
        output.sync_all()?;
        sub.verify()?;
        dest.verify()?;
        match rf::linkat(
            &dest.fd,
            &temporary,
            &dest.fd,
            &entry.name,
            AtFlags::empty(),
        ) {
            Ok(()) => {}
            Err(rustix::io::Errno::EXIST) if existing => {
                let other_fd = rf::openat(
                    &dest.fd,
                    &entry.name,
                    OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
                    Mode::empty(),
                )?;
                let other_stat = rf::fstat(&other_fd)?;
                if rf::FileType::from_raw_mode(other_stat.st_mode) != rf::FileType::RegularFile
                    || other_stat.st_uid != rustix::process::getuid().as_raw()
                    || other_stat.st_size != entry.stat.st_size
                {
                    return Err(invalid("conflicting existing controller object"));
                }
                use std::io::{Seek, SeekFrom};
                input.seek(SeekFrom::Start(0))?;
                let mut other = File::from(other_fd);
                let mut left = [0u8; 65536];
                let mut right = [0u8; 65536];
                loop {
                    let n = input.read(&mut left)?;
                    if n == 0 {
                        break;
                    }
                    other.read_exact(&mut right[..n])?;
                    if left[..n] != right[..n] {
                        return Err(invalid("conflicting existing controller object"));
                    }
                }
                if !same_stat(&rf::fstat(&other)?, &other_stat) {
                    return Err(invalid("controller object changed"));
                }
            }
            Err(error) => return Err(error.into()),
        }
        rf::fsync(&dest.fd)?;
        rf::unlinkat(&dest.fd, &temporary, AtFlags::empty())?;
        rf::fsync(&dest.fd)?;
    }
    for entry in inputs {
        let sub = source.child(entry.directory.as_ref())?;
        if identity(&sub.fd)? != entry.directory_identity
            || !same_stat(
                &rf::statat(&sub.fd, &entry.name, AtFlags::SYMLINK_NOFOLLOW)?,
                &entry.stat,
            )
        {
            return Err(invalid("object input changed after copy"));
        }
        sub.verify()?;
    }
    source.verify()?;
    target.verify()?;
    Ok(())
}
fn validate_packs(git: &Git, control: &Dir, objects: &Dir) -> Result<()> {
    let pack = objects.child("pack".as_ref())?;
    for file in pack.names(u64::MAX)? {
        if file.ends_with(".pack") {
            let relative = objects
                .path
                .strip_prefix(&control.path)
                .map_err(|_| invalid("pack is outside its pinned controller directory"))?;
            let path = relative.join("pack").join(&file);
            git.run(
                control,
                &[
                    "index-pack",
                    path.to_str().ok_or_else(|| invalid("non-UTF8 pack path"))?,
                ],
            )?;
        }
    }
    Ok(())
}
