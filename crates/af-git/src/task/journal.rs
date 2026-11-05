//! Durable controller-owned task generation allocation, before worker launch.
//!
//! Allocation and launch-once ownership are durable; process death still
//! requires independent supervision evidence before collection.
use super::{Allocation, Dir, Git, Identity, Limits, component, identity, invalid, oid, task_ref};
use rustix::fs::{self as rf, AtFlags, FlockOperation, Mode, OFlags};
use serde::{Deserialize, Serialize};
use std::fs::File;
use std::io::{self, Read, Write};
use std::os::fd::OwnedFd;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

/// Reserved sibling journal of a managed generation's private `checkout/`.
pub const MANAGED_JOURNAL: &str = ".af-managed-task";

const MAX_RECORD: u64 = 256 * 1024;
static STAGING: AtomicU64 = AtomicU64::new(0);

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Request {
    pub common: PathBuf,
    pub parent: PathBuf,
    pub name: String,
    pub generation: u32,
    pub base: String,
    pub branch: String,
    pub limits: Limits,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Intent {
    schema: u32,
    request: Request,
    controller: Identity,
    parent: Identity,
    journal: Identity,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct Prepared {
    schema: u32,
    intent: Intent,
    allocation: Allocation,
}
#[derive(Debug)]
pub enum Preparation {
    Ready(Allocation),
    /// A directory without a durable allocation identity is never adopted.
    Uncertain {
        path: PathBuf,
    },
}
/// A process named without relying on a reusable PID alone. The caller must
/// observe these fields from the held child / its exclusive supervisor.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Process {
    pub pid: u32,
    pub start_time: u64,
    pub pgid: u32,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct LaunchOwner {
    pub boot_epoch: String,
    pub attempt: u64,
    pub invocation: String,
    pub supervisor: Process,
    pub child: Process,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct Launch {
    schema: u32,
    prepared: Prepared,
    owner: LaunchOwner,
}

/// Only a newly published record permits the caller to release its held child.
/// An existing record is an observation, even when the requested bytes match.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LaunchClaim {
    Granted,
    Existing(LaunchOwner),
}

/// One controller-owned directory per generation. The launcher must keep this
/// directory outside all worker write scopes; its lock file is never unlinked.
pub struct Journal {
    dir: Dir,
    lock: OwnedFd,
    cleanup_staging: bool,
}
impl Journal {
    pub fn open(path: &Path) -> io::Result<Self> {
        let dir = Dir::open(path)?;
        if let Some(link) = dir.links.last() {
            rf::fsync(&link.parent)?;
        }
        dir.verify()?;
        let lock = rf::openat(
            &dir.fd,
            "allocation.lock",
            OFlags::RDWR | OFlags::CREATE | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
            Mode::RUSR | Mode::WUSR,
        )?;
        regular_owned(&lock)?;
        if rf::fstat(&lock)?.st_nlink != 1 {
            return Err(invalid("allocation lock has extra links"));
        }
        rf::flock(&lock, FlockOperation::NonBlockingLockExclusive)?;
        rf::fsync(&lock)?;
        rf::fsync(&dir.fd)?;
        let journal = Self {
            dir,
            lock,
            cleanup_staging: true,
        };
        journal.verify()?;
        Ok(journal)
    }
    fn verify(&self) -> io::Result<()> {
        self.dir.verify()?;
        regular_owned(&self.lock)?;
        let current = rf::openat(
            &self.dir.fd,
            "allocation.lock",
            OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
            Mode::empty(),
        )?;
        regular_owned(&current)?;
        if identity(&current)? != identity(&self.lock)? || rf::fstat(&current)?.st_nlink != 1 {
            return Err(invalid("allocation lock identity changed"));
        }
        Ok(())
    }
    fn read(&self, name: &str) -> io::Result<Option<Vec<u8>>> {
        self.verify()?;
        let fd = match rf::openat(
            &self.dir.fd,
            name,
            OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
            Mode::empty(),
        ) {
            Ok(fd) => fd,
            Err(rustix::io::Errno::NOENT) => return Ok(None),
            Err(error) => return Err(error.into()),
        };
        regular_owned(&fd)?;
        let mut before = rf::fstat(&fd)?;
        if before.st_nlink != 1 {
            if !self.cleanup_staging {
                return Err(invalid(
                    "owner observation encountered an unfinished publication",
                ));
            }
            // Under the exclusive lease, finish the exact crash-left atomic
            // publication. Unknown external hardlinks remain a refusal.
            let staging = self.dir.names(4096)?.into_iter().find(|entry| {
                entry.starts_with(".stage-")
                    && rf::statat(&self.dir.fd, entry, AtFlags::SYMLINK_NOFOLLOW).is_ok_and(|s| {
                        (s.st_dev, s.st_ino, s.st_mode)
                            == (before.st_dev, before.st_ino, before.st_mode)
                    })
            });
            match (before.st_nlink, staging) {
                (2, Some(staging)) => {
                    rf::unlinkat(&self.dir.fd, staging, AtFlags::empty())?;
                    rf::fsync(&self.dir.fd)?;
                    before = rf::fstat(&fd)?;
                    if before.st_nlink != 1 {
                        return Err(invalid("allocation staging link did not converge"));
                    }
                }
                _ => return Err(invalid("allocation record has foreign links")),
            }
        }
        let mut input = File::from(fd);
        let mut bytes = Vec::new();
        Read::by_ref(&mut input)
            .take(MAX_RECORD + 1)
            .read_to_end(&mut bytes)?;
        if bytes.len() as u64 > MAX_RECORD {
            return Err(invalid("allocation record exceeds its bound"));
        }
        let after = rf::fstat(&input)?;
        let current = rf::statat(&self.dir.fd, name, AtFlags::SYMLINK_NOFOLLOW)?;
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
        ) || (current.st_dev, current.st_ino, current.st_mode)
            != (before.st_dev, before.st_ino, before.st_mode)
        {
            return Err(invalid("allocation record changed while reading"));
        }
        self.verify()?;
        Ok(Some(bytes))
    }
    fn write_once(&self, name: &str, bytes: &[u8]) -> io::Result<()> {
        self.verify()?;
        if bytes.len() as u64 > MAX_RECORD {
            return Err(invalid("allocation record exceeds its bound"));
        }
        if let Some(existing) = self.read(name)? {
            return if existing == bytes {
                rf::fsync(&self.dir.fd)?;
                Ok(())
            } else {
                Err(invalid("allocation record conflicts with the request"))
            };
        }
        let mut selected = None;
        for _ in 0..64 {
            let number = STAGING.fetch_add(1, Ordering::Relaxed);
            let name = format!(".stage-{}-{number}", std::process::id());
            match rf::openat(
                &self.dir.fd,
                &name,
                OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC,
                Mode::RUSR | Mode::WUSR,
            ) {
                Ok(fd) => {
                    selected = Some((name, File::from(fd)));
                    break;
                }
                Err(rustix::io::Errno::EXIST) => continue,
                Err(error) => return Err(error.into()),
            }
        }
        let (staging, mut output) =
            selected.ok_or_else(|| invalid("allocation staging names exhausted"))?;
        output.write_all(bytes)?;
        output.sync_all()?;
        let staged = rf::fstat(&output)?;
        let current = rf::statat(&self.dir.fd, &staging, AtFlags::SYMLINK_NOFOLLOW)?;
        if (staged.st_dev, staged.st_ino, staged.st_mode)
            != (current.st_dev, current.st_ino, current.st_mode)
        {
            return Err(invalid("allocation staging identity changed"));
        }
        self.verify()?;
        // linkat publishes without replacement on Linux and macOS. A torn,
        // unpublished staging file is preserved and never treated as a record.
        rf::linkat(&self.dir.fd, &staging, &self.dir.fd, name, AtFlags::empty())?;
        rf::fsync(&self.dir.fd)?;
        self.verify()?;
        let linked = rf::statat(&self.dir.fd, name, AtFlags::SYMLINK_NOFOLLOW)?;
        if (linked.st_dev, linked.st_ino, linked.st_mode)
            != (staged.st_dev, staged.st_ino, staged.st_mode)
        {
            return Err(invalid("published allocation identity changed"));
        }
        rf::unlinkat(&self.dir.fd, &staging, AtFlags::empty())?;
        rf::fsync(&self.dir.fd)?;
        self.verify()?;
        Ok(())
    }
    pub fn begin(&self, request: Request) -> io::Result<Intent> {
        component(&request.name)?;
        oid(&request.base)?;
        task_ref(&request.branch)?;
        if request.generation == 0 || request.limits.bytes == 0 || request.limits.files == 0 {
            return Err(invalid("positive generation and object bounds required"));
        }
        let controller = Dir::open(&request.common)?;
        let parent = Dir::open(&request.parent)?;
        let task_path = request.parent.join(&request.name);
        if self.dir.path.starts_with(&task_path) || task_path.starts_with(&self.dir.path) {
            return Err(invalid(
                "allocation journal and task workspace must be separate",
            ));
        }
        let intent = Intent {
            schema: 1,
            request,
            controller: identity(&controller.fd)?,
            parent: identity(&parent.fd)?,
            journal: identity(&self.dir.fd)?,
        };
        self.write_once("intent.json", &encode(&intent)?)?;
        self.check_intent(&intent)?;
        Ok(intent)
    }
    fn check_intent(&self, intent: &Intent) -> io::Result<()> {
        if intent.schema != 1 || identity(&self.dir.fd)? != intent.journal {
            return Err(invalid("unsupported or replaced allocation journal"));
        }
        let bytes = self
            .read("intent.json")?
            .ok_or_else(|| invalid("allocation intent missing"))?;
        if bytes != encode(intent)? {
            return Err(invalid("allocation intent conflicts"));
        }
        let controller = Dir::open(&intent.request.common)?;
        let parent = Dir::open(&intent.request.parent)?;
        if identity(&controller.fd)? != intent.controller || identity(&parent.fd)? != intent.parent
        {
            return Err(invalid("allocation source or parent identity changed"));
        }
        Ok(())
    }
    fn check_allocation_binding(&self, intent: &Intent, allocation: &Allocation) -> io::Result<()> {
        self.check_intent(intent)?;
        let request = &intent.request;
        if allocation.path != request.parent.join(&request.name)
            || allocation.base != request.base
            || allocation.branch != request.branch
            || allocation.controller_path != request.common
            || allocation.controller_identity != intent.controller
        {
            return Err(invalid("prepared allocation differs from its intent"));
        }
        Ok(())
    }
    fn check_allocation(&self, intent: &Intent, allocation: &Allocation) -> io::Result<()> {
        self.check_allocation_binding(intent, allocation)?;
        let root = Dir::open(&allocation.path)?;
        let git = root.child(".git".as_ref())?;
        let objects = git.child("objects".as_ref())?;
        if identity(&root.fd)? != allocation.root_identity
            || identity(&git.fd)? != allocation.git_identity
            || identity(&objects.fd)? != allocation.objects_identity
        {
            return Err(invalid("prepared allocation directory identity changed"));
        }
        root.verify()?;
        git.verify()?;
        objects.verify()?;
        Ok(())
    }
    fn recorded_prepared(&self, intent: &Intent) -> io::Result<Option<Prepared>> {
        self.check_intent(intent)?;
        let Some(bytes) = self.read("prepared.json")? else {
            return Ok(None);
        };
        let prepared: Prepared = serde_json::from_slice(&bytes)
            .map_err(|_| invalid("corrupt allocation preparation"))?;
        if prepared.schema != 1 || &prepared.intent != intent {
            return Err(invalid("unsupported or conflicting allocation preparation"));
        }
        self.check_allocation_binding(intent, &prepared.allocation)?;
        Ok(Some(prepared))
    }
    fn prepared(&self, intent: &Intent) -> io::Result<Option<Prepared>> {
        let prepared = self.recorded_prepared(intent)?;
        if let Some(value) = &prepared {
            self.check_allocation(intent, &value.allocation)?;
        }
        Ok(prepared)
    }
    /// Observe the published, immutable allocation identity without opening
    /// worker-mutable root/Git/objects. This grants no adoption, launch, stop
    /// proof or collection permission. External anchors/records must validate.
    pub fn registered_allocation(&self, intent: &Intent) -> io::Result<Option<Allocation>> {
        let prepared = self.recorded_prepared(intent)?;
        let manifest = self.read("manifest.json")?;
        match (prepared, manifest) {
            (_, None) => Ok(None),
            (Some(prepared), Some(bytes)) if bytes == encode(&prepared)? => {
                if self.read("prepared.json")?.as_deref() != Some(bytes.as_slice()) {
                    return Err(invalid("manifest and preparation bytes differ"));
                }
                Ok(Some(prepared.allocation))
            }
            _ => Err(invalid("manifest has no matching immutable preparation")),
        }
    }
    pub fn prepare(&self, git: &Git, intent: &Intent) -> io::Result<Preparation> {
        if let Some(prepared) = self.prepared(intent)? {
            return Ok(Preparation::Ready(prepared.allocation));
        }
        let request = &intent.request;
        let parent = Dir::open(&request.parent)?;
        match rf::statat(&parent.fd, &request.name, AtFlags::SYMLINK_NOFOLLOW) {
            Ok(_) => {
                return Ok(Preparation::Uncertain {
                    path: request.parent.join(&request.name),
                });
            }
            Err(rustix::io::Errno::NOENT) => {}
            Err(error) => return Err(error.into()),
        }
        let allocation = git.allocate(
            &request.common,
            &request.parent,
            &request.name,
            &request.base,
            &request.branch,
            request.limits,
        )?;
        self.check_allocation(intent, &allocation)?;
        let prepared = Prepared {
            schema: 1,
            intent: intent.clone(),
            allocation: allocation.clone(),
        };
        self.write_once("prepared.json", &encode(&prepared)?)?;
        Ok(Preparation::Ready(allocation))
    }
    pub fn publish(&self, intent: &Intent, allocation: &Allocation) -> io::Result<()> {
        let prepared = self
            .prepared(intent)?
            .ok_or_else(|| invalid("no durable preparation to publish"))?;
        if &prepared.allocation != allocation {
            return Err(invalid("manifest differs from its preparation"));
        }
        self.write_once("manifest.json", &encode(&prepared)?)?;
        self.check_allocation(intent, allocation)?;
        Ok(())
    }
    fn launch_prepared(&self, intent: &Intent, allocation: &Allocation) -> io::Result<Prepared> {
        if self.manifest(intent)?.as_ref() != Some(allocation) {
            return Err(invalid("launch requires its published allocation manifest"));
        }
        self.prepared(intent)?
            .ok_or_else(|| invalid("launch has no durable preparation"))
    }
    /// Read the immutable owner without treating a missing receipt or dead
    /// supervisor as proof that the generation is safe to reuse or collect.
    pub fn launch_owner(
        &self,
        intent: &Intent,
        allocation: &Allocation,
    ) -> io::Result<Option<LaunchOwner>> {
        if self.registered_allocation(intent)?.as_ref() != Some(allocation) {
            return Err(invalid("launch owner has no matching published allocation"));
        }
        let prepared = Prepared {
            schema: 1,
            intent: intent.clone(),
            allocation: allocation.clone(),
        };
        let Some(bytes) = self.read("launch.json")? else {
            return Ok(None);
        };
        let launch: Launch = serde_json::from_slice(&bytes)
            .map_err(|_| invalid("corrupt launch ownership record"))?;
        if launch.schema != 2 || launch.prepared != prepared {
            return Err(invalid("conflicting launch ownership record"));
        }
        validate_owner(&launch.owner)?;
        Ok(Some(launch.owner))
    }
    /// Called while the identified child is waiting before exec. Errors can
    /// leave a durable receipt: they never authorize release or a retry launch.
    /// Keep this journal's exclusive lock through the admission callback.
    pub fn claim_launch(
        &self,
        intent: &Intent,
        allocation: &Allocation,
        owner: LaunchOwner,
    ) -> io::Result<LaunchClaim> {
        validate_owner(&owner)?;
        let prepared = self.launch_prepared(intent, allocation)?;
        if self.dir.path != intent.request.parent.join(MANAGED_JOURNAL)
            || intent.request.name != "checkout"
        {
            return Err(invalid(
                "launch requires the canonical managed registration layout",
            ));
        }
        let scope = managed_cwd(&allocation.path)?
            .ok_or_else(|| invalid("launch allocation is not externally registered"))?;
        if scope.checkout != allocation.path
            || scope.controller != allocation.controller_path
            || scope.generation != intent.request.generation
        {
            return Err(invalid("launch registration differs from its allocation"));
        }
        if let Some(existing) = self.launch_owner(intent, allocation)? {
            return Ok(LaunchClaim::Existing(existing));
        }
        let launch = Launch {
            schema: 2,
            prepared,
            owner,
        };
        self.write_once("launch.json", &encode(&launch)?)?;
        if self.launch_owner(intent, allocation)?.as_ref() != Some(&launch.owner) {
            return Err(invalid("published launch ownership changed"));
        }
        Ok(LaunchClaim::Granted)
    }
    pub fn manifest(&self, intent: &Intent) -> io::Result<Option<Allocation>> {
        self.check_intent(intent)?;
        let Some(bytes) = self.read("manifest.json")? else {
            return Ok(None);
        };
        let prepared = self
            .prepared(intent)?
            .ok_or_else(|| invalid("manifest has no durable preparation"))?;
        if bytes != encode(&prepared)? {
            return Err(invalid("corrupt or conflicting allocation manifest"));
        }
        Ok(Some(prepared.allocation))
    }
}
/// Observe ownership independently of the writer's exclusive lease. All opens
/// are no-create and read-only, records must be complete single-link objects,
/// and no fsync, staging cleanup, flock or mutable task-Git access occurs.
/// This is a diagnostic only: no result grants stop, adoption or relaunch.
pub fn observe_launch_owner(
    path: &Path,
    intent: &Intent,
    allocation: &Allocation,
) -> io::Result<Option<LaunchOwner>> {
    let dir = Dir::open(path)?;
    let lock = rf::openat(
        &dir.fd,
        "allocation.lock",
        OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
        Mode::empty(),
    )?;
    let observer = Journal {
        dir,
        lock,
        cleanup_staging: false,
    };
    observer.verify()?;
    observer.launch_owner(intent, allocation)
}

/// A refusal context, never permission to execute a local installation or
/// adopt a task. Mutable `.git` content is deliberately not inspected.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ManagedCwd {
    pub checkout: PathBuf,
    pub controller: PathBuf,
    pub generation: u32,
    pub run: String,
}

/// Read the controller-owned sibling registration before any repository-local
/// executable lookup. Copies with a different external parent/journal identity
/// are not registrations; damage to an anchored registration is uncertainty.
/// No lock, filesystem write or Git execution occurs here.
pub fn managed_cwd(cwd: &Path) -> io::Result<Option<ManagedCwd>> {
    let cwd = std::fs::canonicalize(cwd)?;
    for checkout in cwd.ancestors() {
        let Some(parent_path) = checkout.parent() else {
            continue;
        };
        let journal_path = parent_path.join(MANAGED_JOURNAL);
        let entry = match std::fs::symlink_metadata(&journal_path) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
            Err(error) => return Err(error),
            Ok(entry) => entry,
        };
        // An ordinary entry with this name is not authority. The *shape* of a
        // registration (self-owned real directories, as the writer creates
        // them) is decided from metadata; once the shape matches, a failure to
        // observe it is uncertainty, never absence (§7.2, R1).
        let me = rustix::process::getuid().as_raw();
        if !entry.file_type().is_dir()
            || entry.uid() != me
            || std::fs::symlink_metadata(parent_path)?.uid() != me
        {
            continue;
        }
        let (parent, journal) = match (Dir::open(parent_path), Dir::open(&journal_path)) {
            (Ok(parent), Ok(journal)) => (parent, journal),
            (Err(error), _) | (_, Err(error)) if error.kind() == io::ErrorKind::NotFound => {
                continue;
            }
            (Err(error), _) | (_, Err(error)) => return Err(error),
        };
        let parent_id = identity(&parent.fd)?;
        let journal_id = identity(&journal.fd)?;
        let mut anchored = false;
        for name in ["intent.json", "prepared.json", "manifest.json"] {
            if !registration_shaped(&journal, name)? {
                continue;
            }
            let bytes = read_registration(&journal, name)?;
            let intent = if name == "intent.json" {
                serde_json::from_slice::<Intent>(&bytes).ok()
            } else {
                serde_json::from_slice::<Prepared>(&bytes)
                    .ok()
                    .map(|p| p.intent)
            };
            anchored |= intent.is_some_and(|intent| {
                intent.parent == parent_id
                    || intent.journal == journal_id
                    || intent.request.parent == parent_path
            });
        }
        if !anchored {
            continue;
        }
        let manifest = read_registration(&journal, "manifest.json")?;
        let prepared: Prepared = serde_json::from_slice(&manifest)
            .map_err(|_| invalid("managed registration is corrupt"))?;
        if prepared.intent.parent != parent_id || prepared.intent.journal != journal_id {
            return Err(invalid("anchored managed registration identity changed"));
        }
        let request = &prepared.intent.request;
        let allocation = &prepared.allocation;
        if request.parent != parent_path {
            return Err(invalid("managed generation container moved"));
        }
        if prepared.schema != 1
            || prepared.intent.schema != 1
            || request.name != "checkout"
            || request.generation == 0
            || allocation.path != checkout
            || allocation.base != request.base
            || allocation.branch != request.branch
            || allocation.controller_path != request.common
            || allocation.controller_identity != prepared.intent.controller
        {
            return Err(invalid(
                "managed registration conflicts with its allocation",
            ));
        }
        oid(&request.base)?;
        task_ref(&request.branch)?;
        if read_registration(&journal, "prepared.json")? != encode(&prepared)?
            || read_registration(&journal, "intent.json")? != encode(&prepared.intent)?
        {
            return Err(invalid("managed registration has no matching preparation"));
        }
        let root = Dir::open(checkout)?;
        let controller = Dir::open(&allocation.controller_path)?;
        if identity(&root.fd)? != allocation.root_identity
            || identity(&controller.fd)? != allocation.controller_identity
            || allocation.controller_path.starts_with(checkout)
        {
            return Err(invalid("managed registration directory identity changed"));
        }
        root.verify()?;
        controller.verify()?;
        journal.verify()?;
        parent.verify()?;
        let run = allocation
            .branch
            .split('/')
            .nth(3)
            .ok_or_else(|| invalid("invalid managed task ref"))?;
        return Ok(Some(ManagedCwd {
            checkout: checkout.to_owned(),
            controller: allocation.controller_path.clone(),
            generation: request.generation,
            run: run.to_owned(),
        }));
    }
    Ok(None)
}
/// Whether `name` in a self-owned journal has the shape the writer produces
/// (a single-link, self-owned regular file within the record bound). Absence
/// and other shapes are `false`; any other observation failure is `Err`.
fn registration_shaped(dir: &Dir, name: &str) -> io::Result<bool> {
    let stat = match rf::statat(&dir.fd, name, AtFlags::SYMLINK_NOFOLLOW) {
        Ok(stat) => stat,
        Err(rustix::io::Errno::NOENT) => return Ok(false),
        Err(error) => return Err(error.into()),
    };
    Ok(
        rf::FileType::from_raw_mode(stat.st_mode) == rf::FileType::RegularFile
            && stat.st_uid == rustix::process::getuid().as_raw()
            && stat.st_nlink == 1
            && stat.st_size >= 0
            && stat.st_size as u64 <= MAX_RECORD,
    )
}

fn read_registration(dir: &Dir, name: &str) -> io::Result<Vec<u8>> {
    dir.verify()?;
    let fd = rf::openat(
        &dir.fd,
        name,
        OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
        Mode::empty(),
    )?;
    regular_owned(&fd)?;
    let before = rf::fstat(&fd)?;
    if before.st_nlink != 1 || before.st_size < 0 || before.st_size as u64 > MAX_RECORD {
        return Err(invalid("unsafe managed registration record"));
    }
    let mut file = File::from(fd);
    let mut bytes = Vec::new();
    Read::by_ref(&mut file)
        .take(MAX_RECORD + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_RECORD
        || !super::same_stat(&before, &rf::fstat(&file)?)
        || !super::same_stat(
            &before,
            &rf::statat(&dir.fd, name, AtFlags::SYMLINK_NOFOLLOW)?,
        )
    {
        return Err(invalid("managed registration changed during observation"));
    }
    dir.verify()?;
    Ok(bytes)
}

fn validate_owner(owner: &LaunchOwner) -> io::Result<()> {
    component(&owner.invocation)?;
    let epoch = owner
        .boot_epoch
        .strip_prefix("linux:")
        .or_else(|| owner.boot_epoch.strip_prefix("darwin:"))
        .ok_or_else(|| invalid("missing or unsupported launch boot epoch"))?;
    if epoch.len() != 32
        || epoch
            .bytes()
            .any(|b| !b.is_ascii_digit() && !(b'a'..=b'f').contains(&b))
        || epoch.bytes().all(|b| b == b'0')
    {
        return Err(invalid("invalid launch boot epoch"));
    }
    let valid = |p: Process| {
        p.pid > 0 && p.pid <= i32::MAX as u32 && p.pgid > 0 && p.pgid <= i32::MAX as u32
    };
    if owner.attempt == 0
        || !valid(owner.supervisor)
        || !valid(owner.child)
        || owner.child.pid != owner.child.pgid
        || owner.supervisor.pid == owner.child.pid
    {
        return Err(invalid("invalid exclusive launch ownership"));
    }
    Ok(())
}
fn regular_owned(fd: &impl std::os::fd::AsFd) -> io::Result<()> {
    let stat = rf::fstat(fd)?;
    if rf::FileType::from_raw_mode(stat.st_mode) != rf::FileType::RegularFile
        || stat.st_uid != rustix::process::getuid().as_raw()
    {
        return Err(invalid("unsafe allocation record or lock"));
    }
    Ok(())
}
fn encode(value: &impl Serialize) -> io::Result<Vec<u8>> {
    serde_json::to_vec(value).map_err(|_| invalid("allocation record cannot be encoded"))
}
