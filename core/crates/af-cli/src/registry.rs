use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::os::fd::OwnedFd;
use std::os::unix::fs::MetadataExt;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use af_core::record::{Payload, WsIdentity};
use af_install::fsutil::Root;
use rustix::fs::{AtFlags, Mode, OFlags, fsync, openat, renameat, unlinkat};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::Outcome;
use crate::control::{self, TimedLock};
pub(crate) use crate::kit::*;

pub const PROJECT_JSON: &str = "project.json";
const PROJECT_PENDING_JSON: &str = "project-pending.json";
const PROJECT_REBIND_JSON: &str = "project-rebind.json";
pub const GLOBAL_CONTROL_LEDGER: &str = "control.jsonl";
pub const GLOBAL_CONTROL_LOCK: &str = "control.lock";
static TMP_COUNTER: AtomicU64 = AtomicU64::new(0);

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct ProjectJson {
    pub schema: u64,
    pub id: String,
    pub state_root: PathBuf,
}

#[derive(Serialize, Deserialize)]
struct PendingProject {
    #[serde(flatten)]
    pin: ProjectJson,
    #[serde(default)]
    repository: Option<PendingIdentity>,
    #[serde(default)]
    root: Option<PendingIdentity>,
}

#[derive(Serialize, Deserialize, PartialEq, Eq)]
struct PendingIdentity {
    dev: u64,
    ino: u64,
    birth: Option<u64>,
}

impl From<fs::Metadata> for PendingIdentity {
    fn from(metadata: fs::Metadata) -> Self {
        Self {
            dev: metadata.dev(),
            ino: metadata.ino(),
            birth: metadata
                .created()
                .ok()
                .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
                .and_then(|age| u64::try_from(age.as_nanos()).ok()),
        }
    }
}

#[derive(Clone, Debug)]
pub struct RegisteredProject {
    pub id: String,
    pub path: PathBuf,
}

impl RegisteredProject {
    fn common_dir(&self) -> Result<PathBuf, (String, u8)> {
        let common = common_at(&self.path).map_err(|error| self.path_error(error))?;
        if project_id(&common).map_err(|e| (format!("project id: {e}"), 1))? != self.id {
            return Err(project_moved(self));
        }
        Ok(common)
    }

    pub(crate) fn path_error(&self, error: (String, u8)) -> (String, u8) {
        if public_registry_path(&self.path).is_some() {
            error
        } else {
            (self.withheld_path_error(), error.1)
        }
    }

    fn withheld_path_error(&self) -> String {
        format!("project {}: registration path withheld", self.id)
    }

    pub(crate) fn registration_for_display(
        &self,
        registration: Result<Option<PathBuf>, (String, u8)>,
    ) -> Result<Option<PathBuf>, (String, u8)> {
        if !matches!(registration, Ok(None)) && public_registry_path(&self.path).is_none() {
            return Err((self.withheld_path_error(), 2));
        }
        registration
    }

    pub(crate) fn registered_common(
        &self,
        state_root: &Path,
    ) -> Result<Option<PathBuf>, (String, u8)> {
        Ok(self
            .locate_registration(state_root, false)?
            .map(|reg| reg.common))
    }

    fn locate_registration(
        &self,
        state_root: &Path,
        recovery: bool,
    ) -> Result<Option<ResolvedRegistration>, (String, u8)> {
        let common = self.common_dir()?;
        let (pin, pin_present) = match read_project_pin(&common) {
            Ok(Some(pin)) => (pin, true),
            Ok(None) => match read_pending_pin(&common, None)? {
                Some(pin) => (pin, false),
                None if repo_leader(&common)? == self.path
                    && fs::symlink_metadata(common.join("agent-flow"))
                        .is_ok_and(|metadata| metadata.is_dir())
                    && fs::symlink_metadata(control::control_lock_path(&common))
                        .is_ok_and(|metadata| metadata.is_file())
                    && read_rebind_targets(&common)?.is_empty() =>
                {
                    return Ok(Some(ResolvedRegistration {
                        common,
                        replaces: Vec::new(),
                        pin_present: false,
                    }));
                }
                None => return Err(project_moved(self)),
            },
            Err(ProjectPinError::Invalid(_))
                if recovery
                    && repo_leader(&common)? == self.path
                    && read_rebind_targets(&common)?.is_empty() =>
            {
                return Ok(Some(ResolvedRegistration {
                    common,
                    replaces: Vec::new(),
                    pin_present: true,
                }));
            }
            Err(error) => return Err(error.into_cli()),
        };
        let targets = read_rebind_targets(&common)?;
        let rebound = if targets
            .iter()
            .any(|target| !same_state_root(&target.pin.state_root, &pin.state_root))
        {
            rebind_binding(&common, &pin, &targets, RepositoryMatch::Path)?
        } else {
            None
        };
        if rebound
            .as_ref()
            .is_some_and(|owner| !same_state_root(&owner.state_root, state_root))
        {
            return Ok(None);
        }
        if pin.id == self.id && same_state_root(&pin.state_root, state_root) {
            if !pin_present && repo_leader(&common)? != self.path {
                return Err(project_moved(self));
            }
            return Ok(Some(ResolvedRegistration {
                common,
                replaces: Vec::new(),
                pin_present,
            }));
        }
        if pin.id == self.id && self.has_registration_in(&pin.state_root)? {
            return Ok(None);
        }
        if targets.is_empty() && !active_projects(&pin.state_root)?.contains_key(&pin.id) {
            return Ok(Some(ResolvedRegistration {
                common,
                replaces: Vec::new(),
                pin_present: true,
            }));
        }
        let pins = targets.iter().map(|target| &target.pin);
        for target in pins.clone().rev().filter(|target| target.id == self.id) {
            if same_state_root(&target.state_root, state_root) {
                let replaces = std::iter::once(&pin)
                    .chain(pins.clone())
                    .filter(|older| {
                        older.id != self.id && same_state_root(&older.state_root, state_root)
                    })
                    .map(|older| older.id.clone())
                    .collect();
                return Ok(Some(ResolvedRegistration {
                    common,
                    replaces,
                    pin_present: true,
                }));
            }
            if rebound.is_none() && self.has_registration_in(&target.state_root)? {
                break;
            }
        }
        Ok(None)
    }

    fn has_registration_in(&self, state_root: &Path) -> Result<bool, (String, u8)> {
        Ok(active_projects(state_root)?
            .get(&self.id)
            .is_some_and(|project| project.path == self.path))
    }
}

struct ResolvedRegistration {
    common: PathBuf,
    replaces: Vec<String>,
    pin_present: bool,
}

type RegistrationResults = BTreeMap<String, Result<Option<PathBuf>, (String, u8)>>;

pub(crate) fn resolve_registrations(
    state_root: &Path,
    projects: &BTreeMap<String, RegisteredProject>,
) -> RegistrationResults {
    resolve_registrations_inner(state_root, projects, false)
}

pub(crate) fn resolve_registrations_for_reconcile(
    state_root: &Path,
) -> Result<RegistrationResults, (String, u8)> {
    let projects = active_projects(state_root)?;
    Ok(resolve_registrations_inner(state_root, &projects, true))
}

fn resolve_registrations_inner(
    state_root: &Path,
    projects: &BTreeMap<String, RegisteredProject>,
    recovery: bool,
) -> RegistrationResults {
    let mut replaced: Vec<String> = Vec::new();
    let mut resolved: Vec<_> = projects
        .iter()
        .map(|(id, project)| {
            let registration = project.locate_registration(state_root, recovery);
            if let Ok(Some(registration)) = &registration {
                replaced.extend(registration.replaces.iter().cloned());
            }
            (
                id.clone(),
                registration.map_err(|error| project.path_error(error)),
            )
        })
        .collect();
    resolved.retain(|(id, result)| {
        !replaced.contains(id)
            || matches!(
                result,
                Ok(Some(registration))
                    if registration.pin_present || !repo_is_idle(&registration.common)
            )
    });
    af_core::sort::btree_map(
        resolved
            .into_iter()
            .map(|(id, result)| (id, result.map(|reg| reg.map(|reg| reg.common)))),
    )
}

pub(crate) fn pin_registered(
    leader: &Path,
    repo_id: &str,
    pin: Option<&ProjectJson>,
) -> Result<bool, (String, u8)> {
    let state_root = match pin {
        Some(pin) if pin.id == repo_id => pin.state_root.clone(),
        Some(_) => return Ok(false),
        None => {
            let env = af_install::state_root::Env::from_process();
            af_install::state_root::state_root(&env)
                .map_err(|error| (format!("state root: {error}"), 78))?
        }
    };
    let projects = active_projects(&state_root)?;
    let Some(project) = projects.get(repo_id) else {
        return Ok(false);
    };
    if pin.is_none() {
        let registrations = resolve_registrations(&state_root, &projects);
        return match registrations.get(repo_id) {
            Some(Ok(Some(common))) => Ok(repo_leader(common)? == leader),
            Some(Err(error)) => Err(error.clone()),
            _ => Ok(false),
        };
    }
    Ok(canonical_or_original(&project.path) == canonical_or_original(leader))
}

pub fn project_id(common: &Path) -> io::Result<String> {
    let canonical = fs::canonicalize(common)?;
    Ok(project_id_for_canonical_path(&canonical))
}

fn project_id_for_canonical_path(common: &Path) -> String {
    let hash = af_core::ledger::sha256_hex(common.to_string_lossy().as_bytes());
    hash[..12].to_owned()
}

pub fn read_project_json(common: &Path) -> Result<Option<ProjectJson>, (String, u8)> {
    read_project_binding(common, None).map(|(pin, _)| pin)
}

pub fn project_state_root(common: &Path) -> Result<PathBuf, String> {
    match read_project_pin(common) {
        Ok(Some(pin)) => match effective_project_pin(common, &pin) {
            Ok(effective) => Ok(effective.state_root),
            Err(_) => Ok(pin.state_root),
        },
        Ok(None) => {
            if let Ok(Some(pin)) = read_pending_pin(common, None) {
                return Ok(pin.state_root);
            }
            af_install::state_root::state_root(&af_install::state_root::Env::from_process())
        }
        Err(ProjectPinError::Read(why)) => Err(why),
        Err(ProjectPinError::Invalid(_)) => {
            af_install::state_root::state_root(&af_install::state_root::Env::from_process())
        }
    }
}

fn read_project_binding(
    common: &Path,
    auto_root: Option<&Path>,
) -> Result<(Option<ProjectJson>, bool), (String, u8)> {
    let (pin, recorded) = read_recorded_binding(common, auto_root)?;
    let pin = match pin {
        Some(pin) if recorded => Some(effective_project_pin(common, &pin)?),
        pin => pin,
    };
    Ok((pin, recorded))
}

fn read_recorded_binding(
    common: &Path,
    auto_root: Option<&Path>,
) -> Result<(Option<ProjectJson>, bool), (String, u8)> {
    match read_project_pin(common).map_err(ProjectPinError::into_cli)? {
        Some(pin) => Ok((Some(pin), true)),
        None => Ok((read_pending_pin(common, auto_root)?, false)),
    }
}

fn effective_project_pin(common: &Path, source: &ProjectJson) -> Result<ProjectJson, (String, u8)> {
    let targets = read_rebind_targets(common)?;
    rebind_binding(common, source, &targets, RepositoryMatch::Path)?.ok_or_else(unverified_rebind)
}

fn rebind_binding(
    common: &Path,
    source: &ProjectJson,
    targets: &[PendingProject],
    repository: RepositoryMatch<'_>,
) -> Result<Option<ProjectJson>, (String, u8)> {
    if targets
        .iter()
        .all(|target| same_registration(&target.pin, source))
    {
        return Ok(Some(source.clone()));
    }
    let source_ledger = read_global_control_validated(&source.state_root)?;
    if source_ledger
        .as_ref()
        .is_some_and(|ledger| ledger.projects.contains_key(&source.id))
    {
        return Ok(Some(source.clone()));
    }
    if !source_ledger
        .as_ref()
        .is_some_and(|ledger| ledger.registration_retired(&source.id))
    {
        return Err(unverified_rebind());
    }
    sync_global_directory(&source.state_root)?;
    first_active_rebind_target(common, source, targets, repository)
}

fn first_active_rebind_target(
    common: &Path,
    source: &ProjectJson,
    targets: &[PendingProject],
    repository: RepositoryMatch<'_>,
) -> Result<Option<ProjectJson>, (String, u8)> {
    for target in targets
        .iter()
        .filter(|target| !same_registration(&target.pin, source))
    {
        match registration_evidence(
            common,
            &target.pin,
            target
                .repository
                .as_ref()
                .map_or(repository, RepositoryMatch::Identity),
            target.root.as_ref(),
            None,
            PROJECT_REBIND_JSON,
        )? {
            RegistrationEvidence::Active => return Ok(Some(target.pin.clone())),
            RegistrationEvidence::Retired => {}
            RegistrationEvidence::Unrecorded => return Err(unverified_rebind()),
        }
    }
    Ok(None)
}

fn unverified_rebind() -> (String, u8) {
    (
        format!(
            "{PROJECT_REBIND_JSON}: cannot verify the current registration — retry `af project add --rebind`"
        ),
        2,
    )
}

enum ProjectPinError {
    Read(String),
    Invalid(String),
}

impl ProjectPinError {
    fn into_cli(self) -> (String, u8) {
        match self {
            Self::Read(message) | Self::Invalid(message) => (message, 2),
        }
    }
}

fn read_project_pin(common: &Path) -> Result<Option<ProjectJson>, ProjectPinError> {
    let file = common.join("agent-flow").join(PROJECT_JSON);
    let Some(bytes) = read_optional_file(&file)
        .map_err(|e| ProjectPinError::Read(format!("cannot read {}: {e}", file.display())))?
    else {
        return Ok(None);
    };
    let bytes: &[u8] = if crate::seams::fault_fail_quiet("project.pin_corrupt") {
        b"{corrupt".as_slice()
    } else if crate::seams::fault_fail_quiet("project.pin_unsupported") {
        br#"{"schema":99,"id":"0123456789ab","state_root":"/tmp"}"#
    } else {
        &bytes
    };
    let pj: ProjectJson = serde_json::from_slice(bytes)
        .map_err(|e| ProjectPinError::Invalid(format!("corrupt {}: {e}", file.display())))?;
    validate_pin(&pj, PROJECT_JSON).map_err(|(message, _)| ProjectPinError::Invalid(message))?;
    Ok(Some(pj))
}

fn validate_pin(pin: &ProjectJson, filename: &str) -> Result<(), (String, u8)> {
    if pin.schema != 1 {
        return Err((format!("unsupported {filename} schema {}", pin.schema), 2));
    }
    if !valid_project_id(&pin.id) || !absolute_path(&pin.state_root) {
        return Err((format!("invalid id or state_root in {filename}"), 2));
    }
    Ok(())
}

fn read_pending_pin(
    common: &Path,
    auto_root: Option<&Path>,
) -> Result<Option<ProjectJson>, (String, u8)> {
    let Some(pending) = read_pending_project(common)? else {
        return Ok(None);
    };
    let repository = pending
        .repository
        .as_ref()
        .map_or(RepositoryMatch::Path, RepositoryMatch::Identity);
    let evidence = registration_evidence(
        common,
        &pending.pin,
        repository,
        pending.root.as_ref(),
        auto_root,
        PROJECT_PENDING_JSON,
    )?;
    match evidence {
        RegistrationEvidence::Active => Ok(Some(pending.pin)),
        RegistrationEvidence::Retired => first_active_rebind_target(
            common,
            &pending.pin,
            &read_rebind_targets(common)?,
            repository,
        ),
        RegistrationEvidence::Unrecorded if read_rebind_targets(common)?.is_empty() => Ok(None),
        RegistrationEvidence::Unrecorded => Err(unverified_rebind()),
    }
}

fn read_pending_project(common: &Path) -> Result<Option<PendingProject>, (String, u8)> {
    let dir = match open_dir_fd(&common.join("agent-flow"), false) {
        Ok(dir) => dir,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err((format!("read {PROJECT_PENDING_JSON}: {error}"), 2)),
    };
    let fd = openat(
        &dir,
        PROJECT_PENDING_JSON,
        OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
        Mode::empty(),
    );
    let Some(bytes) = read_optional_fd(fd)
        .map_err(|error| (format!("read {PROJECT_PENDING_JSON}: {error}"), 2))?
    else {
        return Ok(None);
    };
    let pending: PendingProject = serde_json::from_slice(&bytes)
        .map_err(|_| (format!("corrupt {PROJECT_PENDING_JSON}"), 2))?;
    validate_pin(&pending.pin, PROJECT_PENDING_JSON)?;
    Ok(Some(pending))
}

#[derive(PartialEq, Eq)]
enum RegistrationEvidence {
    Unrecorded,
    Active,
    Retired,
}

#[derive(Clone, Copy)]
enum RepositoryMatch<'a> {
    Path,
    Identity(&'a PendingIdentity),
    ExplicitLegacyMove,
}

fn registration_evidence(
    common: &Path,
    pin: &ProjectJson,
    repository: RepositoryMatch<'_>,
    original_root: Option<&PendingIdentity>,
    auto_root: Option<&Path>,
    filename: &str,
) -> Result<RegistrationEvidence, (String, u8)> {
    let uncertain = |reason: &str| (format!("{filename}: {reason}"), 2);
    check_registry_path(&pin.state_root)?;
    let root = open_dir_fd(&pin.state_root, false)
        .map(File::from)
        .map_err(|error| uncertain(&format!("cannot open original state root: {error}")))?;
    if let Some(original) = original_root {
        let observed = root
            .metadata()
            .map(PendingIdentity::from)
            .map_err(|error| uncertain(&format!("read original state root identity: {error}")))?;
        if observed != *original {
            return Err(uncertain("original state root was replaced"));
        }
    }
    let ledger = read_global_control_in(&root).map_err(|(error, _)| {
        uncertain(&format!("cannot verify original registration: {error}"))
    })?;
    let Some(ledger) = ledger else {
        return Ok(RegistrationEvidence::Unrecorded);
    };
    let Some(project) = ledger.projects.get(&pin.id) else {
        if !ledger.registration_retired(&pin.id) {
            return Ok(RegistrationEvidence::Unrecorded);
        }
        fsync(&root)
            .map_err(|error| uncertain(&format!("cannot sync original state root: {error}")))?;
        return Ok(RegistrationEvidence::Retired);
    };

    let registered_common = project.path.join(".git");
    let same_repo = match repository {
        RepositoryMatch::Path => registered_common == common,
        RepositoryMatch::Identity(repo) => {
            let observed = fs::metadata(common)
                .map(PendingIdentity::from)
                .map_err(|error| uncertain(&format!("read repository identity: {error}")))?;
            observed == *repo
        }
        RepositoryMatch::ExplicitLegacyMove => {
            registered_common == common || original_root.is_some()
        }
    };
    if !same_repo || project_id_for_canonical_path(&registered_common) != pin.id {
        return Err(uncertain(
            "active registration does not match this repository",
        ));
    }
    if let Err(error) = fsync(&root) {
        let current_auto = auto_root
            .zip(original_root)
            .is_some_and(|(active, original)| {
                let active = canonical_or_original(active);
                active == pin.state_root
                    && state_root_identity(&active).is_ok_and(|identity| identity == *original)
            })
            && matches!(repository, RepositoryMatch::Identity(_))
            && ledger
                .changes
                .iter()
                .rev()
                .find(|change| change.id == pin.id)
                .is_some_and(|change| change.event == "project.added" && change.auto);
        if !current_auto {
            return Err(uncertain(&format!(
                "cannot sync original state root: {error}"
            )));
        }
    }
    Ok(RegistrationEvidence::Active)
}

fn write_pending_pin(common: &Path, pin: &ProjectJson) -> Result<(), (String, u8)> {
    check_registry_path(&pin.state_root)?;
    let repository =
        fs::metadata(common).map_err(|error| (format!("read repository identity: {error}"), 1))?;
    let pending = PendingProject {
        pin: pin.clone(),
        repository: Some(repository.into()),
        root: Some(state_root_identity(&pin.state_root)?),
    };
    write_registration_file(common, PROJECT_PENDING_JSON, &pending)
        .and_then(|()| fsync(open_dir_fd(common, false)?).map_err(io::Error::from))
        .map_err(|error| (format!("write {PROJECT_PENDING_JSON}: {error}"), 1))
}

fn state_root_identity(path: &Path) -> Result<PendingIdentity, (String, u8)> {
    open_dir_fd(path, false)
        .and_then(|fd| File::from(fd).metadata())
        .map(PendingIdentity::from)
        .map_err(|error| (format!("read state root identity: {error}"), 1))
}

fn read_rebind_targets(common: &Path) -> Result<Vec<PendingProject>, (String, u8)> {
    let path = common.join("agent-flow").join(PROJECT_REBIND_JSON);
    let Some(bytes) = read_optional_file(&path)
        .map_err(|e| (format!("cannot read {}: {e}", path.display()), 2))?
    else {
        return Ok(Vec::new());
    };
    let targets: Vec<PendingProject> = serde_json::from_slice(&bytes)
        .map_err(|e| (format!("corrupt {}: {e}", path.display()), 2))?;
    for target in &targets {
        validate_pin(&target.pin, PROJECT_REBIND_JSON)?;
    }
    Ok(targets)
}

fn write_registration_file(
    common: &Path,
    filename: &str,
    value: &impl Serialize,
) -> io::Result<()> {
    let dir_fd = open_dir_fd(&common.join("agent-flow"), false)?;
    let mut bytes = serde_json::to_vec_pretty(value).map_err(io::Error::other)?;
    bytes.push(b'\n');
    write_atomic(&dir_fd, filename, &bytes)
}

fn write_project_json(common: &Path, id: &str, state_root: &Path) -> io::Result<()> {
    crate::seams::fault_quiet("project.pin_write").map_err(|(msg, _)| io::Error::other(msg))?;
    let pin = ProjectJson {
        schema: 1,
        id: id.to_owned(),
        state_root: state_root.to_path_buf(),
    };
    write_registration_file(common, PROJECT_JSON, &pin)
}

fn remove_registration_file(common: &Path, filename: &str) -> io::Result<()> {
    let dir_fd = open_dir_fd(&common.join("agent-flow"), false)?;
    match unlinkat(&dir_fd, filename, AtFlags::empty()) {
        Ok(()) | Err(rustix::io::Errno::NOENT) => fsync(&dir_fd).map_err(io::Error::from),
        Err(e) => Err(e.into()),
    }
}

fn read_optional_file(path: &Path) -> io::Result<Option<Vec<u8>>> {
    read_optional_fd(rustix::fs::open(
        path,
        OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
        Mode::empty(),
    ))
}

fn read_optional_fd(fd: rustix::io::Result<OwnedFd>) -> io::Result<Option<Vec<u8>>> {
    let fd = match fd {
        Ok(fd) => fd,
        Err(rustix::io::Errno::NOENT) => return Ok(None),
        Err(e) => return Err(e.into()),
    };
    let st = rustix::fs::fstat(&fd)?;
    if rustix::fs::FileType::from_raw_mode(st.st_mode) != rustix::fs::FileType::RegularFile {
        return Err(io::Error::other("not a regular file"));
    }
    let mut file = File::from(fd);
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes)?;
    Ok(Some(bytes))
}

fn open_dir_fd(dir: &Path, create: bool) -> io::Result<OwnedFd> {
    if create {
        fs::create_dir_all(dir)?;
    }
    rustix::fs::open(
        dir,
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::empty(),
    )
    .map_err(io::Error::from)
}

fn sync_global_directory(state_root: &Path) -> Result<(), (String, u8)> {
    open_dir_fd(state_root, false)
        .and_then(|fd| fsync(fd).map_err(io::Error::from))
        .map_err(|e| (format!("sync global control ledger directory: {e}"), 1))
}

fn write_atomic(dir_fd: &OwnedFd, filename: &str, bytes: &[u8]) -> io::Result<()> {
    let pid = std::process::id();
    let (tmp_name, tmp_fd) = loop {
        let n = TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let candidate = format!(".{filename}.tmp-{pid}-{n}");
        match openat(
            dir_fd,
            &candidate,
            OFlags::CREATE | OFlags::EXCL | OFlags::WRONLY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
            Mode::from_raw_mode(0o600),
        ) {
            Ok(fd) => break (candidate, fd),
            Err(rustix::io::Errno::EXIST) => continue,
            Err(errno) => return Err(errno.into()),
        }
    };
    let write_res = (|| -> io::Result<()> {
        let mut f = File::from(tmp_fd);
        f.write_all(bytes)?;
        f.sync_all()?;
        drop(f);
        renameat(dir_fd, &tmp_name, dir_fd, filename).map_err(io::Error::from)?;
        fsync(dir_fd).map_err(io::Error::from)?;
        Ok(())
    })();
    if write_res.is_err() {
        let _ = unlinkat(dir_fd, &tmp_name, AtFlags::empty());
    }
    write_res
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GlobalHoldSet {
    pub r#gen: u64,
    pub mode: String,
    pub by: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GlobalHoldState {
    pub active: Option<GlobalHoldSet>,
    pub drained_gen: Option<u64>,
    pub latest_gen: u64,
}

impl GlobalHoldState {
    pub fn is_held(&self) -> bool {
        self.active.is_some()
    }

    pub fn is_drained(&self) -> bool {
        self.active
            .as_ref()
            .is_some_and(|h| self.drained_gen == Some(h.r#gen))
    }

    pub fn to_board_json(&self) -> Value {
        match &self.active {
            Some(h) => json!({
                "gen": h.r#gen,
                "mode": h.mode,
                "scope": "global",
                "drained": self.is_drained(),
            }),
            None => Value::Null,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EffectiveHold {
    pub r#gen: u64,
    pub mode: String,
    pub scope: &'static str,
    pub drained: bool,
}

impl EffectiveHold {
    pub fn to_board_json(&self) -> Value {
        json!({
            "gen": self.r#gen,
            "mode": self.mode,
            "scope": self.scope,
            "drained": self.drained,
        })
    }
}

pub fn combine_holds(
    repo: Option<(&str, u64)>,
    global: Option<&GlobalHoldState>,
) -> Option<EffectiveHold> {
    combine_holds_with_repo_drained(repo.map(|(m, g)| (m, g, true)), global)
}

pub fn combine_holds_with_repo_drained(
    repo: Option<(&str, u64, bool)>,
    global: Option<&GlobalHoldState>,
) -> Option<EffectiveHold> {
    let global_active = global.and_then(|g| g.active.as_ref().map(|h| (h, g.is_drained())));
    match (repo, global_active) {
        (None, None) => None,
        (Some((mode, generation, drained)), None) => Some(EffectiveHold {
            r#gen: generation,
            mode: mode.to_owned(),
            scope: "repo",
            drained,
        }),
        (None, Some((gh, drained))) => Some(EffectiveHold {
            r#gen: gh.r#gen,
            mode: gh.mode.clone(),
            scope: "global",
            drained,
        }),
        (Some((rmode, rgen, rdrained)), Some((gh, gdrained))) => {
            if rmode == "cancel" && gh.mode != "cancel" {
                Some(EffectiveHold {
                    r#gen: rgen,
                    mode: "cancel".to_owned(),
                    scope: "repo",
                    drained: rdrained,
                })
            } else {
                Some(EffectiveHold {
                    r#gen: gh.r#gen,
                    mode: gh.mode.clone(),
                    scope: "global",
                    drained: gdrained,
                })
            }
        }
    }
}

pub struct GlobalLedgerValidation {
    pub projects: BTreeMap<String, RegisteredProject>,
    pub changes: Vec<RegistryChange>,
    pub hold: GlobalHoldState,
    pub last_seq: u64,
    last_hash: String,
    hashes: Vec<String>,
    bytes: Vec<u8>,
}

impl GlobalLedgerValidation {
    pub(crate) fn byte_len(&self) -> usize {
        self.bytes.len()
    }

    pub(crate) fn genesis_hash(&self) -> Option<&str> {
        self.hashes.first().map(String::as_str)
    }

    pub(crate) fn hash_at(&self, seq: u64) -> Option<&str> {
        let index = usize::try_from(seq.checked_sub(1)?).ok()?;
        self.hashes.get(index).map(String::as_str)
    }

    pub(crate) fn tail_hash(&self) -> &str {
        &self.last_hash
    }

    fn registration_retired(&self, id: &str) -> bool {
        let mut changes = self.changes.iter().rev().filter(|change| change.id == id);
        changes
            .next()
            .is_some_and(|change| change.event == "project.removed")
            && changes.any(|change| change.event == "project.added")
    }

    fn removed_project(&self, change: &RegistryChange) -> Option<RegisteredProject> {
        let path = change.path.as_ref().or_else(|| {
            self.changes
                .iter()
                .rev()
                .find(|prior| {
                    prior.seq < change.seq
                        && prior.id == change.id
                        && prior.event == "project.added"
                })
                .and_then(|prior| prior.path.as_ref())
        })?;
        Some(RegisteredProject {
            id: change.id.clone(),
            path: path.clone(),
        })
    }
}

pub struct RegistryChange {
    pub seq: u64,
    pub event: &'static str,
    pub id: String,
    pub path: Option<PathBuf>,
    auto: bool,
}

#[derive(Serialize, Deserialize)]
struct ProjectRemoved {
    id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    path: Option<String>,
    by: String,
}

fn valid_project_id(id: &str) -> bool {
    id.len() == 12
        && id
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn absolute_path(path: &Path) -> bool {
    path.is_absolute() && !path.as_os_str().as_encoded_bytes().contains(&0)
}

pub fn read_global_control_validated(
    state_root: &Path,
) -> Result<Option<GlobalLedgerValidation>, (String, u8)> {
    let path = state_root.join(GLOBAL_CONTROL_LEDGER);
    validate_optional_global_control(read_optional_file(&path))
}

fn read_global_control_in(root: &File) -> Result<Option<GlobalLedgerValidation>, (String, u8)> {
    validate_optional_global_control(read_optional_fd(openat(
        root,
        GLOBAL_CONTROL_LEDGER,
        OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
        Mode::empty(),
    )))
}

fn validate_optional_global_control(
    bytes: io::Result<Option<Vec<u8>>>,
) -> Result<Option<GlobalLedgerValidation>, (String, u8)> {
    let Some(bytes) = bytes.map_err(|e| (format!("global control ledger: {e}"), 1))? else {
        return Ok(None);
    };
    let bytes = if crate::seams::fault_fail_quiet("global_control.corrupt_on_read") {
        b"{corrupt".to_vec()
    } else {
        bytes
    };
    validate_global_control_bytes(bytes).map(Some)
}

fn validate_global_control_bytes(bytes: Vec<u8>) -> Result<GlobalLedgerValidation, (String, u8)> {
    if bytes.is_empty() {
        return Err(("global control ledger is empty".to_owned(), 1));
    }
    if !bytes.ends_with(b"\n") {
        return Err((
            "global control ledger is missing trailing newline".to_owned(),
            1,
        ));
    }
    let text = std::str::from_utf8(&bytes)
        .map_err(|e| (format!("non-UTF-8 global control ledger: {e}"), 1))?;
    let body = text.strip_suffix('\n').unwrap_or(text);
    let mut expected_prev =
        "0000000000000000000000000000000000000000000000000000000000000000".to_owned();
    let mut projects: BTreeMap<String, RegisteredProject> = BTreeMap::new();
    let mut changes = Vec::new();
    let mut hold = GlobalHoldState::default();
    let mut last_seq = 0;
    let mut last_hash = String::new();
    let mut hashes = Vec::new();

    for (idx, raw_line) in body.split('\n').enumerate() {
        let lineno = idx + 1;
        let expected_seq = lineno as u64;
        if raw_line.is_empty() {
            return Err((
                format!("global control ledger line {lineno}: empty line"),
                1,
            ));
        }
        let val: Value = serde_json::from_str(raw_line).map_err(|e| {
            (
                format!("global control ledger line {lineno}: invalid JSON: {e}"),
                1,
            )
        })?;
        let obj = val.as_object().ok_or_else(|| {
            (
                format!("global control ledger line {lineno}: expected JSON object"),
                1,
            )
        })?;
        let seq = obj.get("seq").and_then(Value::as_u64).ok_or_else(|| {
            (
                format!("global control ledger line {lineno}: missing seq"),
                1,
            )
        })?;
        if seq != expected_seq {
            return Err((
                format!(
                    "global control ledger line {lineno}: expected seq {expected_seq}, got {seq}"
                ),
                1,
            ));
        }
        if obj
            .get("ts")
            .and_then(Value::as_str)
            .and_then(af_host::time::parse_rfc3339)
            .is_none()
        {
            return Err((
                format!("global control ledger line {lineno}: missing or invalid ts"),
                1,
            ));
        }
        let prev_hash = obj
            .get("prev_hash")
            .and_then(Value::as_str)
            .ok_or_else(|| {
                (
                    format!("global control ledger line {lineno}: missing prev_hash"),
                    1,
                )
            })?;
        if prev_hash != expected_prev {
            return Err((
                format!("global control ledger line {lineno}: prev_hash mismatch"),
                1,
            ));
        }
        let hash = obj.get("hash").and_then(Value::as_str).ok_or_else(|| {
            (
                format!("global control ledger line {lineno}: missing hash"),
                1,
            )
        })?;
        let mut unsealed = obj.clone();
        unsealed.remove("hash");
        let computed =
            af_core::ledger::sha256_hex(&af_core::ledger::canonical(&Value::Object(unsealed)));
        if hash != computed {
            return Err((
                format!("global control ledger line {lineno}: hash mismatch"),
                1,
            ));
        }
        expected_prev = hash.to_owned();
        last_seq = seq;
        last_hash = hash.to_owned();
        hashes.push(last_hash.clone());

        let rec_type = obj.get("type").and_then(Value::as_str).ok_or_else(|| {
            (
                format!("global control ledger line {lineno}: missing type"),
                1,
            )
        })?;
        let payload = obj
            .get("payload")
            .and_then(Value::as_object)
            .ok_or_else(|| {
                (
                    format!("global control ledger line {lineno}: missing or invalid payload"),
                    1,
                )
            })?;

        if lineno == 1 && rec_type != "control.created" {
            return Err((
                "global control ledger line 1: first record must be control.created".to_owned(),
                1,
            ));
        }

        match rec_type {
            "control.created" => {
                if seq != 1 {
                    return Err((
                        format!("global control ledger line {lineno}: duplicate control.created"),
                        1,
                    ));
                }
                let schema = payload.get("schema").and_then(Value::as_u64).unwrap_or(0);
                if schema != 1 {
                    return Err((
                        format!("global control ledger line {lineno}: unsupported schema {schema}"),
                        1,
                    ));
                }
                let scope = payload.get("scope").and_then(Value::as_str).unwrap_or("");
                if scope != "global" {
                    return Err((
                        format!("global control ledger line {lineno}: unexpected scope {scope:?}"),
                        1,
                    ));
                }
            }
            "project.added" | "project.removed" => {
                let id = payload.get("id").and_then(Value::as_str).filter(|id| valid_project_id(id)).ok_or_else(|| {
                    (
                        format!("global control ledger line {lineno}: {rec_type} missing or invalid id"),
                        1,
                    )
                })?;
                let invalid_path = || {
                    (
                        format!(
                            "global control ledger line {lineno}: {rec_type} missing or invalid absolute path"
                        ),
                        1,
                    )
                };
                let _by = payload.get("by").and_then(Value::as_str).ok_or_else(|| {
                    (
                        format!("global control ledger line {lineno}: {rec_type} missing by"),
                        1,
                    )
                })?;
                if payload
                    .get("auto")
                    .is_some_and(|auto| auto.as_bool() != Some(true))
                {
                    return Err((
                        format!("global control ledger line {lineno}: {rec_type} invalid auto"),
                        1,
                    ));
                }
                let (event, path) = if rec_type == "project.added" {
                    let path = payload
                        .get("path")
                        .and_then(Value::as_str)
                        .map(PathBuf::from)
                        .filter(|path| absolute_path(path))
                        .ok_or_else(invalid_path)?;
                    projects.insert(
                        id.to_owned(),
                        RegisteredProject {
                            id: id.to_owned(),
                            path: path.clone(),
                        },
                    );
                    ("project.added", Some(path))
                } else {
                    let removed =
                        ProjectRemoved::deserialize(&obj["payload"]).map_err(|_| invalid_path())?;
                    let path = removed.path.map(PathBuf::from);
                    if path.as_deref().is_some_and(|path| !absolute_path(path))
                        || (path.is_none() && payload.contains_key("path"))
                    {
                        return Err(invalid_path());
                    }
                    projects.remove(id);
                    ("project.removed", path)
                };
                changes.push(RegistryChange {
                    seq,
                    event,
                    id: id.to_owned(),
                    path,
                    auto: payload.get("auto").and_then(Value::as_bool) == Some(true),
                });
            }
            "project.config" => {
                if !payload
                    .get("id")
                    .and_then(Value::as_str)
                    .is_some_and(valid_project_id)
                {
                    return Err((
                        format!(
                            "global control ledger line {lineno}: project.config missing or invalid id"
                        ),
                        1,
                    ));
                }
            }
            "hold.set" => {
                if payload.len() != 3 {
                    return Err((
                        format!("global control ledger line {lineno}: hold.set unexpected fields"),
                        1,
                    ));
                }
                let generation = payload
                    .get("gen")
                    .and_then(Value::as_u64)
                    .filter(|&g| g >= 1)
                    .ok_or_else(|| {
                        (
                            format!(
                                "global control ledger line {lineno}: hold.set missing or invalid gen"
                            ),
                            1,
                        )
                    })?;
                if generation <= hold.latest_gen {
                    return Err((
                        format!(
                            "global control ledger line {lineno}: hold.set non-monotonic gen {generation}"
                        ),
                        1,
                    ));
                }
                let mode = payload
                    .get("mode")
                    .and_then(Value::as_str)
                    .filter(|m| matches!(*m, "pause" | "cancel"))
                    .ok_or_else(|| {
                        (
                            format!(
                                "global control ledger line {lineno}: hold.set missing or invalid mode"
                            ),
                            1,
                        )
                    })?;
                let by = payload
                    .get("by")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| {
                        (
                            format!(
                                "global control ledger line {lineno}: hold.set missing or invalid by"
                            ),
                            1,
                        )
                    })?;
                hold.latest_gen = generation;
                hold.active = Some(GlobalHoldSet {
                    r#gen: generation,
                    mode: mode.to_owned(),
                    by: by.to_owned(),
                });
                hold.drained_gen = None;
            }
            "hold.drained" => {
                if payload.len() != 1 {
                    return Err((
                        format!(
                            "global control ledger line {lineno}: hold.drained unexpected fields"
                        ),
                        1,
                    ));
                }
                let generation = payload
                    .get("gen")
                    .and_then(Value::as_u64)
                    .filter(|&g| g >= 1)
                    .ok_or_else(|| {
                        (
                            format!(
                                "global control ledger line {lineno}: hold.drained missing or invalid gen"
                            ),
                            1,
                        )
                    })?;
                if hold.active.as_ref().is_some_and(|h| h.r#gen == generation) {
                    hold.drained_gen = Some(generation);
                }
            }
            "hold.cleared" => {
                if payload.len() != 1 {
                    return Err((
                        format!(
                            "global control ledger line {lineno}: hold.cleared unexpected fields"
                        ),
                        1,
                    ));
                }
                let generation = payload
                    .get("gen")
                    .and_then(Value::as_u64)
                    .filter(|&g| g >= 1)
                    .ok_or_else(|| {
                        (
                            format!(
                                "global control ledger line {lineno}: hold.cleared missing or invalid gen"
                            ),
                            1,
                        )
                    })?;
                if hold.active.as_ref().is_some_and(|h| h.r#gen == generation) {
                    hold.active = None;
                    hold.drained_gen = None;
                }
            }
            _ => {
                return Err((
                    format!(
                        "global control ledger line {lineno}: unsupported record type {rec_type:?}"
                    ),
                    1,
                ));
            }
        }
    }
    Ok(GlobalLedgerValidation {
        projects,
        changes,
        hold,
        last_seq,
        last_hash,
        hashes,
        bytes,
    })
}

pub fn read_global_hold(state_root: &Path) -> Result<GlobalHoldState, (String, u8)> {
    Ok(read_global_control_validated(state_root)?
        .map(|v| v.hold)
        .unwrap_or_default())
}

pub fn read_global_hold_for_repo(
    common: &Path,
) -> Result<Option<(PathBuf, GlobalHoldState)>, (String, u8)> {
    let pin = match read_project_pin(common) {
        Ok(Some(pin)) => pin,
        Ok(None) => return Ok(None),
        Err(err) => return Err(err.into_cli()),
    };
    let Some(validated) = read_global_control_validated(&pin.state_root)? else {
        return Ok(None);
    };
    if !validated.projects.contains_key(&pin.id) {
        return Ok(None);
    }
    Ok(Some((pin.state_root, validated.hold)))
}

pub fn append_global_record_under_lock(
    state_root: &Path,
    lock: &TimedLock,
    kind: &str,
    payload: Value,
) -> Result<(), (String, u8)> {
    lock.verify_lock_inode()
        .map_err(|e| (format!("global control.lock: {e}"), 1))?;
    append_global_record(state_root, kind, payload)?;
    sync_global_directory(state_root)
}

pub fn acquire_global_lock_until(
    state_root: &Path,
    verb: &str,
    deadline: std::time::Instant,
    policy: control::HolderKillPolicy,
) -> Result<TimedLock, (String, u8)> {
    let lock_path = state_root.join(GLOBAL_CONTROL_LOCK);
    TimedLock::acquire_until(&lock_path, verb, deadline, policy).map_err(|e| match e {
        control::LockError::Busy(why) => (format!("busy: {why}"), 3),
        control::LockError::Io(why) => (format!("cannot acquire global control.lock: {why}"), 1),
    })
}

pub fn read_global_control(
    state_root: &Path,
) -> Result<Option<BTreeMap<String, RegisteredProject>>, (String, u8)> {
    Ok(read_global_control_validated(state_root)?.map(|v| v.projects))
}

pub fn active_projects(
    state_root: &Path,
) -> Result<BTreeMap<String, RegisteredProject>, (String, u8)> {
    Ok(read_global_control(state_root)?.unwrap_or_default())
}

fn append_global_record(state_root: &Path, kind: &str, payload: Value) -> Result<(), (String, u8)> {
    if kind == "project.added" || (kind == "project.removed" && payload.get("path").is_some()) {
        let path = payload["path"]
            .as_str()
            .ok_or_else(|| ("invalid project registration path".to_owned(), 2))?;
        check_registry_path(Path::new(path))?;
    }
    let dir_fd = open_dir_fd(state_root, true).map_err(|e| (format!("state root dir: {e}"), 1))?;
    let validated = read_global_control_validated(state_root)?;
    let out = encode_global_append(validated, kind, payload);
    write_atomic(&dir_fd, GLOBAL_CONTROL_LEDGER, &out)
        .map_err(|e| (format!("global control ledger write: {e}"), 1))
}

fn encode_global_append(
    validated: Option<GlobalLedgerValidation>,
    kind: &str,
    payload: Value,
) -> Vec<u8> {
    let (mut out, next_seq, prev_hash) = match validated {
        Some(v) => (v.bytes, v.last_seq + 1, v.last_hash),
        None => {
            let ts = crate::seams::record_ts();
            let mut obj = serde_json::Map::new();
            obj.insert("seq".into(), json!(1));
            obj.insert("ts".into(), json!(ts));
            obj.insert("type".into(), json!("control.created"));
            obj.insert(
                "prev_hash".into(),
                json!("0000000000000000000000000000000000000000000000000000000000000000"),
            );
            obj.insert(
                "payload".into(),
                json!({
                    "schema": 1,
                    "scope": "global",
                }),
            );
            let unsealed = Value::Object(obj.clone());
            let hash = af_core::ledger::sha256_hex(&af_core::ledger::canonical(&unsealed));
            obj.insert("hash".into(), json!(hash));
            let mut genesis_line = af_core::ledger::canonical(&Value::Object(obj));
            genesis_line.push(b'\n');
            (genesis_line, 2, hash)
        }
    };

    let ts = crate::seams::record_ts();
    let mut obj = serde_json::Map::new();
    obj.insert("seq".into(), json!(next_seq));
    obj.insert("ts".into(), json!(ts));
    obj.insert("type".into(), json!(kind));
    obj.insert("prev_hash".into(), json!(prev_hash));
    obj.insert("payload".into(), payload);
    let unsealed = Value::Object(obj.clone());
    let hash = af_core::ledger::sha256_hex(&af_core::ledger::canonical(&unsealed));
    obj.insert("hash".into(), json!(hash));
    let mut rec_line = af_core::ledger::canonical(&Value::Object(obj));
    rec_line.push(b'\n');
    out.extend_from_slice(&rec_line);

    out
}

fn acquire_global_lock(state_root: &Path) -> Result<TimedLock, (String, u8)> {
    let lock_path = state_root.join(GLOBAL_CONTROL_LOCK);
    TimedLock::acquire(
        &lock_path,
        "registry",
        std::time::Duration::from_secs(60),
        control::HolderKillPolicy::AfterOwnerAge,
    )
    .map_err(|e| (format!("cannot acquire global control.lock: {e}"), 3))
}

pub(crate) fn acquire_repo_lock(common: &Path, verb: &str) -> Result<TimedLock, (String, u8)> {
    TimedLock::acquire(
        &control::control_lock_path(common),
        verb,
        std::time::Duration::from_secs(control::DEFAULT_LOCK_SECS),
        control::HolderKillPolicy::AfterOwnerAge,
    )
    .map_err(|e| match e {
        control::LockError::Busy(why) => {
            (format!("cannot acquire repository control.lock: {why}"), 3)
        }
        control::LockError::Io(why) => {
            (format!("cannot acquire repository control.lock: {why}"), 1)
        }
    })
}

fn canonical_or_original(path: &Path) -> PathBuf {
    fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

fn same_state_root(left: &Path, right: &Path) -> bool {
    canonical_or_original(left) == canonical_or_original(right)
}

fn state_root_mismatch(remembered: &Path, active: &Path) -> (String, u8) {
    (
        format!(
            "state_root_mismatch: registered state root ({}) differs from active state root ({}) — align the environment or run `af project add --rebind`",
            display_registry_path(remembered),
            display_registry_path(active)
        ),
        78,
    )
}

fn project_moved(project: &RegisteredProject) -> (String, u8) {
    (
        format!(
            "project_moved: project {} was registered at {} — run `af project add --rebind` to update",
            project.id,
            display_registry_path(&project.path)
        ),
        2,
    )
}

pub(crate) fn repo_leader(common: &Path) -> Result<PathBuf, (String, u8)> {
    af_install::target::leader_of(common).ok_or_else(|| {
        (
            format!("cannot resolve leader checkout for {}", common.display()),
            2,
        )
    })
}

fn registry_payload(id: &str, path: &Path, by: &str) -> Value {
    json!({"id": id, "path": path.display().to_string(), "by": by})
}

fn append_project_removed(
    state_root: &Path,
    project: &RegisteredProject,
    by: &str,
) -> Result<(), (String, u8)> {
    append_global_record(state_root, "project.removed", removal_payload(project, by)?)
}

fn removal_payload(project: &RegisteredProject, by: &str) -> Result<Value, (String, u8)> {
    let path = project.path.to_str().ok_or_else(invalid_utf8_path)?;
    Ok(json!(ProjectRemoved {
        id: project.id.clone(),
        path: (!af_core::secret::secret_shaped_path(path)).then(|| path.to_owned()),
        by: by.to_owned(),
    }))
}

fn invalid_utf8_path() -> (String, u8) {
    ("project registration requires a UTF-8 path".to_owned(), 2)
}

pub(crate) fn public_registry_path(path: &Path) -> Option<&str> {
    path.to_str()
        .filter(|text| !af_core::secret::secret_shaped_path(text))
}

pub(crate) fn public_diagnostic(detail: &str) -> &str {
    if af_core::secret::secret_shaped_path(detail) {
        "diagnostic details withheld"
    } else {
        detail
    }
}

fn check_registry_path(path: &Path) -> Result<(), (String, u8)> {
    let text = path.to_str().ok_or_else(invalid_utf8_path)?;
    if af_core::secret::secret_shaped_path(text) {
        return Err((
            "secret_shaped: project registration path was withheld".to_owned(),
            2,
        ));
    }
    Ok(())
}

pub(crate) fn display_registry_path(path: &Path) -> &str {
    public_registry_path(path).unwrap_or("path withheld")
}

pub(crate) fn kit_summary(common: &Path, leader: &Path, machine_digest: Option<&str>) -> Value {
    use af_install::kitjson::{Installed, Layout, read};

    let layout = Layout::new(leader, common);
    let missing = |error: &str| {
        json!({
            "version": null,
            "digest": null,
            "capabilities": [],
            "differs_from_machine": null,
            "error": error,
        })
    };
    match read(&layout) {
        Installed::Missing => missing("kit is not installed"),
        Installed::Damaged(error) => missing(public_diagnostic(&error)),
        Installed::Present(record) => {
            let verified = af_install::verified_kit_binary(&layout, &record);
            let binary_digest = record.binary_sha256();
            let mut kit = json!({
                "version": record.version(),
                "digest": binary_digest,
                "capabilities": record.capabilities(),
                "differs_from_machine": machine_digest
                    .filter(|_| verified.is_ok())
                    .map(|machine| machine != binary_digest),
            });
            if let Err(error) = verified {
                kit["error"] = json!(public_diagnostic(&error));
            }
            kit
        }
    }
}

struct ProjectAddPin {
    existing_pin: Option<ProjectJson>,
    has_pin: bool,
    targets: Vec<PendingProject>,
    current: Option<ProjectJson>,
}

fn validate_project_add_pin(
    common: &Path,
    id: &str,
    leader: &Path,
    sr: &Path,
    rebind: bool,
) -> Result<ProjectAddPin, (String, u8)> {
    let (existing_pin, has_pin) = read_recorded_binding(common, None)?;
    let targets = read_rebind_targets(common)?;
    let repository = if rebind {
        RepositoryMatch::ExplicitLegacyMove
    } else {
        RepositoryMatch::Path
    };
    let current = match &existing_pin {
        Some(pin) if has_pin => rebind_binding(common, pin, &targets, repository)?,
        _ => existing_pin.clone(),
    };
    if !rebind && existing_pin.is_some() {
        let current = current.as_ref().ok_or_else(unverified_rebind)?;
        if !same_state_root(&current.state_root, sr) {
            return Err(state_root_mismatch(&current.state_root, sr));
        }
        if current.id != id {
            return Err(moved_pin(current, leader));
        }
    }
    Ok(ProjectAddPin {
        existing_pin,
        has_pin,
        targets,
        current,
    })
}

fn ensure_project_add_kit(
    common: &Path,
    leader: &Path,
    id: &str,
    sr: &Path,
    rebind: bool,
) -> Result<Result<&'static str, Value>, (String, u8)> {
    let install_locks = acquire_install_locks(common, "project add")?;
    validate_project_add_pin(common, id, leader, sr, rebind)?;
    if !rebind
        && let Some(project) = active_projects(sr)?.get(id)
        && project.path != leader
    {
        return Err(project_moved(project));
    }
    let installed = read_start_kit(common, leader)?;
    let layout = af_install::kitjson::Layout::new(leader, common);
    let moved_kit = matches!(
        &installed,
        af_install::kitjson::Installed::Present(record) if record.moved_from(&layout).is_some()
    );
    let (kit_version, kit_caps, usable) = match &installed {
        af_install::kitjson::Installed::Present(record) => (
            Some(record.version()),
            record.capabilities(),
            kit_is_usable(common, record),
        ),
        _ => (None, Vec::new(), false),
    };
    if (usable && kit_caps.contains(&"afdesk/1") && kit_caps.contains(&"afdesk/2"))
        || (rebind && moved_kit)
    {
        drop(install_locks);
        return Ok(Ok(if moved_kit { "blocked" } else { "current" }));
    }
    let unfinished = unfinished_runs(common, leader)?;
    let result = if unfinished.is_empty() {
        auto_install_for_repo(leader, common, &installed, install_locks, !rebind)
    } else {
        drop(install_locks);
        Err((kit_upgrade_blocked(&unfinished), 78))
    };
    match result {
        Ok(action) => Ok(Ok(action)),
        Err((why, 78)) => {
            let _ = writeln!(io::stderr().lock(), "af: {why}");
            Ok(Err(json!({
                "project": {"id": id, "path": leader.display().to_string()},
                "added": false,
                "kit": {"action": "blocked", "version": kit_version, "capabilities": kit_caps},
            })))
        }
        Err(e) => Err(e),
    }
}

pub fn project_add(path_arg: Option<&str>, rebind: bool) -> Outcome {
    let cwd = std::env::current_dir().map_err(|e| (format!("working directory: {e}"), 2))?;
    let repo_dir = path_arg.map(|path| cwd.join(path)).unwrap_or(cwd);
    let common = af_git::common_dir(&repo_dir).map_err(|e| (format!("{e}"), 2))?;
    let id = project_id(&common).map_err(|e| (format!("project id: {e}"), 1))?;
    let leader = repo_leader(&common)?;
    check_registry_path(&leader)?;
    let env = af_install::state_root::Env::from_process();
    let sr =
        af_install::state_root::state_root(&env).map_err(|e| (format!("state root: {e}"), 78))?;
    af_install::state_root::check_repo_alias(&sr, &common).map_err(|e| (e, 78))?;

    let _relay_lock = acquire_start_relay_lock(&common)?;
    crate::reconcile::sweep_repo(&leader, &common);
    let kit_action = if crate::seams::disabled("kit_check") {
        None
    } else {
        match ensure_project_add_kit(&common, &leader, &id, &sr, rebind)? {
            Ok(action) => Some(action),
            Err(blocked) => return Ok((crate::line(&blocked), 78)),
        }
    };

    let _repo_lock = acquire_repo_lock(&common, "project-add")?;
    let repository = if rebind {
        RepositoryMatch::ExplicitLegacyMove
    } else {
        RepositoryMatch::Path
    };
    let ProjectAddPin {
        existing_pin,
        has_pin,
        mut targets,
        current,
    } = validate_project_add_pin(&common, &id, &leader, &sr, rebind)?;
    let target = ProjectJson {
        schema: 1,
        id: id.clone(),
        state_root: canonical_or_original(&sr),
    };
    let previous_pin = current
        .as_ref()
        .filter(|pin| !same_registration(pin, &target));
    let has_rebind = previous_pin.is_some() || !targets.is_empty();
    let previous_pins = || {
        existing_pin
            .iter()
            .chain(targets.iter().map(|target| &target.pin))
    };
    let roots = registration_roots(&sr, previous_pins());
    let _global_locks = roots
        .iter()
        .map(|root| acquire_global_lock(root))
        .collect::<Result<Vec<_>, _>>()?;
    let projects = active_projects(&sr)?;
    let added = match projects.get(&id) {
        None => true,
        Some(project) if project.path == leader => false,
        Some(project) if !rebind => return Err(project_moved(project)),
        Some(_) => true,
    };
    if has_rebind {
        let old_commons = previous_worktree_commons(&id, previous_pins())?;
        let mut recorded_targets = Vec::with_capacity(targets.len());
        for entry in targets {
            if registration_evidence(
                &common,
                &entry.pin,
                entry
                    .repository
                    .as_ref()
                    .map_or(repository, RepositoryMatch::Identity),
                entry.root.as_ref(),
                None,
                PROJECT_REBIND_JSON,
            )? != RegistrationEvidence::Unrecorded
            {
                recorded_targets.push(entry);
            }
        }
        targets = recorded_targets;
        repair_rebound_worktrees(&common, &old_commons)
            .map_err(|error| (format!("project rebind worktree: {error}"), 2))?;
        let anchor = if has_pin {
            existing_pin.clone()
        } else {
            read_pending_project(&common)?.map(|pending| pending.pin)
        };
        if let Some(previous) = previous_pin
            && anchor
                .as_ref()
                .is_some_and(|pin| same_registration(pin, &target))
        {
            write_project_json(&common, &previous.id, &previous.state_root)
                .map_err(|e| (format!("write project.json: {e}"), 1))?;
        }
        let already_current = previous_pin.is_none()
            && current.is_some()
            && targets
                .iter()
                .any(|entry| same_registration(&entry.pin, &target));
        if !already_current {
            targets.retain(|other| !same_registration(&target, &other.pin));
            let repository = fs::metadata(&common)
                .map_err(|error| (format!("read repository identity: {error}"), 1))?;
            targets.push(PendingProject {
                pin: target.clone(),
                root: Some(state_root_identity(&target.state_root)?),
                repository: Some(repository.into()),
            });
        }
        write_registration_file(&common, PROJECT_REBIND_JSON, &targets)
            .map_err(|e| (format!("write {PROJECT_REBIND_JSON}: {e}"), 1))?;
    }
    if !has_pin && existing_pin.is_none() {
        write_pending_pin(&common, &target)?;
    }
    let by = crate::principal::derive().kind();
    if added {
        append_global_record(&sr, "project.added", registry_payload(&id, &leader, by))?;
        crate::seams::fault("project.added")?;
    } else if has_rebind {
        sync_global_directory(&target.state_root)?;
    }
    for stale in existing_pin
        .iter()
        .chain(targets.iter().map(|target| &target.pin))
    {
        if same_registration(&target, stale)
            || previous_pin.is_some_and(|pin| same_registration(pin, stale))
        {
            continue;
        }
        remove_rebind_registration(&common, &id, stale, by)?;
    }
    if let Some(pin) = previous_pin
        && remove_rebind_registration(&common, &id, pin, by)?
    {
        crate::seams::fault("project.rebind.removed")?;
    }
    for root in &roots {
        sync_global_directory(root)?;
    }
    write_project_json(&common, &id, &sr).map_err(|e| (format!("write project.json: {e}"), 1))?;
    remove_registration_file(&common, PROJECT_PENDING_JSON)
        .map_err(|e| (format!("remove {PROJECT_PENDING_JSON}: {e}"), 1))?;
    if has_rebind {
        remove_registration_file(&common, PROJECT_REBIND_JSON)
            .map_err(|e| (format!("remove {PROJECT_REBIND_JSON}: {e}"), 1))?;
    }
    drop(_global_locks);
    drop(_repo_lock);

    let machine_digest = machine_sha(&control::self_sha256());
    let mut kit = kit_summary(&common, &leader, Some(machine_digest.as_str()));
    let ready = kit["error"].is_null()
        && kit["capabilities"]
            .as_array()
            .is_some_and(|caps| caps.iter().any(|cap| cap.as_str() == Some("afdesk/1")));
    let action = kit_action.unwrap_or(if ready { "current" } else { "blocked" });
    kit["action"] = json!(action);
    let resp = json!({
        "project": {
            "id": id,
            "path": leader.display().to_string(),
        },
        "added": added,
        "kit": kit
    });
    Ok((crate::line(&resp), 0))
}

fn previous_worktree_commons<'a>(
    id: &str,
    pins: impl IntoIterator<Item = &'a ProjectJson>,
) -> Result<BTreeSet<PathBuf>, (String, u8)> {
    let mut old_commons = BTreeSet::new();
    for pin in pins {
        if let Some(project) = active_projects(&pin.state_root)?.remove(&pin.id) {
            let old_common = project.path.join(".git");
            if pin.id != id && project_id_for_canonical_path(&old_common) == pin.id {
                old_commons.insert(old_common);
            }
        }
    }
    Ok(old_commons)
}

fn repair_rebound_worktrees(common: &Path, old_commons: &BTreeSet<PathBuf>) -> io::Result<()> {
    if old_commons.is_empty() {
        return Ok(());
    }
    let git = Root::open(common)?;
    for run in crate::runsel::directory_ids(common)? {
        let control::LedgerState::Valid(_, read) = control::run_ledger_state(common, &run) else {
            continue;
        };
        let records = &read.ledger.records;
        let Some((_, checkout, true, seq)) = crate::runsel::integration_ws(records) else {
            continue;
        };
        let Some(identity) = records.iter().find_map(|record| match &record.payload {
            Payload::WsAllocated(ws) if record.seq == seq => ws.identity.as_ref(),
            _ => None,
        }) else {
            continue;
        };
        repair_worktree_backlink(&git, old_commons, &checkout, identity)?;
    }
    Ok(())
}

fn repair_worktree_backlink(
    git: &Root,
    old_commons: &BTreeSet<PathBuf>,
    checkout: &Path,
    identity: &WsIdentity,
) -> io::Result<()> {
    let mut components = Path::new(&identity.entry).components();
    if !matches!(components.next(), Some(Component::Normal(name)) if name == identity.entry.as_str())
        || components.next().is_some()
        || !checkout.is_absolute()
    {
        return Ok(());
    }
    let ws = match Root::open(checkout) {
        Ok(ws) => ws,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error),
    };
    let dot_git = Path::new(".git");
    let Some(backlink) = ws.read(dot_git)? else {
        return Ok(());
    };
    let entry = Path::new("worktrees").join(&identity.entry);
    let old_entry = git_pointer(&backlink, "gitdir: ", checkout)?;
    if !old_commons.iter().any(|old| old.join(&entry) == old_entry) {
        return Ok(());
    }

    let entry_dir = git.path().join(&entry);
    let forward = required_git_pointer(git, &entry.join("gitdir"), &entry_dir)?;
    let linked_common = required_git_pointer(git, &entry.join("commondir"), &entry_dir)?;
    let forward_checkout = forward
        .parent()
        .filter(|_| forward.file_name() == Some(dot_git.as_os_str()))
        .ok_or_else(|| io::Error::other("invalid worktree gitdir pointer"))?;
    if !fs::symlink_metadata(forward_checkout)?.is_dir()
        || fs::canonicalize(forward_checkout)? != fs::canonicalize(checkout)?
        || fs::canonicalize(&linked_common)? != git.path()
        || !af_boundary::repo::entry_matches(
            &entry_dir,
            identity.dev,
            identity.ino,
            identity.btime_ns,
        )?
        || identity
            .btime_ns
            .is_some_and(|birth| af_boundary::repo::btime_ns(&entry_dir) != Some(birth))
    {
        return Err(io::Error::other("worktree registration identity mismatch"));
    }
    let new_entry = entry_dir
        .to_str()
        .filter(|path| !path.contains('\n'))
        .ok_or_else(|| io::Error::other("invalid worktree registration path"))?;
    let digest = af_core::ledger::sha256_hex(&backlink);
    ws.write_checked(
        dot_git,
        format!("gitdir: {new_entry}\n").as_bytes(),
        0o644,
        Some(Some(&digest)),
    )
}

fn required_git_pointer(git: &Root, file: &Path, base: &Path) -> io::Result<PathBuf> {
    let bytes = git
        .read(file)?
        .ok_or_else(|| io::Error::other("missing worktree registration pointer"))?;
    git_pointer(&bytes, "", base)
}

fn git_pointer(bytes: &[u8], prefix: &str, base: &Path) -> io::Result<PathBuf> {
    let text = std::str::from_utf8(bytes).map_err(io::Error::other)?;
    let target = text
        .strip_suffix('\n')
        .unwrap_or(text)
        .strip_prefix(prefix)
        .filter(|path| !path.is_empty() && !path.contains(['\n', '\0']))
        .ok_or_else(|| io::Error::other("invalid worktree registration pointer"))?;
    Ok(base.join(target))
}

fn registration_roots<'a>(
    state_root: &Path,
    pins: impl IntoIterator<Item = &'a ProjectJson>,
) -> BTreeSet<PathBuf> {
    af_core::sort::btree_set(
        pins.into_iter()
            .map(|pin| canonical_or_original(&pin.state_root))
            .chain(std::iter::once(canonical_or_original(state_root))),
    )
}

fn same_registration(left: &ProjectJson, right: &ProjectJson) -> bool {
    left.id == right.id && same_state_root(&left.state_root, &right.state_root)
}

fn remove_rebind_registration(
    common: &Path,
    current_id: &str,
    pin: &ProjectJson,
    by: &str,
) -> Result<bool, (String, u8)> {
    let Some(project) = active_projects(&pin.state_root)?.remove(&pin.id) else {
        return Ok(false);
    };
    if let Ok(other) = project.common_dir()
        && other != common
    {
        let reused_old_path = current_id != pin.id
            && other == project.path.join(".git")
            && repo_leader(&other).is_ok_and(|leader| leader == project.path);
        if !reused_old_path
            || !matches!(read_project_json(&other), Ok(None))
            || !read_rebind_targets(&other).is_ok_and(|targets| targets.is_empty())
            || !repo_is_idle(&other)
        {
            return Ok(false);
        }
    }
    append_project_removed(&pin.state_root, &project, by)?;
    Ok(true)
}

fn moved_pin(pin: &ProjectJson, leader: &Path) -> (String, u8) {
    (
        format!(
            "project_moved: project {} moved to {} — run `af project add --rebind` to update",
            pin.id,
            display_registry_path(leader)
        ),
        2,
    )
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum StartRegistration {
    #[default]
    Unpinned,
    Pinned,
    Registered,
}

pub(crate) fn auto_register(
    common: &Path,
    principal: crate::principal::Principal,
) -> Result<StartRegistration, (String, u8)> {
    if crate::seams::disabled("auto_register") {
        return Ok(StartRegistration::Unpinned);
    }
    let env = af_install::state_root::Env::from_process();
    let sr =
        af_install::state_root::state_root(&env).map_err(|e| (format!("state root: {e}"), 78))?;
    let id = project_id(common).map_err(|e| (format!("project id: {e}"), 1))?;
    let leader = repo_leader(common)?;

    let _repo_lock = acquire_repo_lock(common, "auto-register")?;
    let (existing_pin, has_pin) = read_project_binding(common, Some(&sr))?;
    if let Some(pin) = &existing_pin
        && pin.id != id
    {
        return Err(moved_pin(pin, &leader));
    }
    if let Some(pin) = &existing_pin
        && !same_state_root(&pin.state_root, &sr)
    {
        if crate::seams::disabled("state_root_pin") {
            return Ok(StartRegistration::Unpinned);
        }
        return Err(state_root_mismatch(&pin.state_root, &sr));
    }

    let warn_global = |(msg, _): (String, u8)| {
        eprintln!(
            "af: warning: cannot record project registration in global control ledger: {msg}"
        );
    };
    let global_warning = |error| {
        warn_global(error);
        Ok(if existing_pin.is_some() {
            StartRegistration::Pinned
        } else {
            StartRegistration::Unpinned
        })
    };
    if let Err(error) = check_registry_path(&leader) {
        return global_warning(error);
    }
    let _global_lock = match acquire_global_lock(&sr) {
        Ok(lock) => lock,
        Err(error) => return global_warning(error),
    };
    let projects = match active_projects(&sr) {
        Ok(projects) => projects,
        Err(error) => return global_warning(error),
    };
    let existing_project = projects.get(&id);
    if let Some(project) = existing_project
        && repo_leader_at(&project.path).ok().as_ref() != Some(&leader)
    {
        return Err(project_moved(project));
    }
    if !has_pin && existing_pin.is_none() {
        let pending = ProjectJson {
            schema: 1,
            id: id.clone(),
            state_root: canonical_or_original(&sr),
        };
        if let Err(error) = write_pending_pin(common, &pending) {
            return global_warning(error);
        }
    }
    if existing_project.is_none() {
        let mut payload = registry_payload(&id, &leader, principal.kind());
        payload["auto"] = json!(true);
        if let Err(error) = append_global_record(&sr, "project.added", payload) {
            if existing_pin.is_some() {
                return global_warning(error);
            }
            warn_global(error);
            return Ok(if read_pending_pin(common, Some(&sr))?.is_some() {
                StartRegistration::Registered
            } else {
                StartRegistration::Unpinned
            });
        }
        crate::seams::fault("project.added")?;
    }
    if !has_pin {
        if let Err(error) = sync_global_directory(&sr) {
            return global_warning(error);
        }
        if let Err(error) = write_project_json(common, &id, &sr) {
            eprintln!("af: warning: cannot write project.json for automatic registration: {error}");
        } else if let Err(error) = remove_registration_file(common, PROJECT_PENDING_JSON) {
            eprintln!("af: warning: cannot remove {PROJECT_PENDING_JSON}: {error}");
        }
    }
    Ok(StartRegistration::Registered)
}

pub(crate) fn auto_register_legacy(common: &Path, _leader: &Path) -> Result<(), (String, u8)> {
    auto_register(common, crate::principal::derive()).map(|_| ())
}

pub(crate) fn verify_start_registration(
    common: &Path,
    registration: StartRegistration,
) -> Result<(), (String, u8)> {
    if crate::seams::disabled("state_root_pin") {
        return Ok(());
    }
    let removed = || {
        (
            "project_registration_changed: project was removed during start — retry `af start`"
                .to_owned(),
            3,
        )
    };
    let env = af_install::state_root::Env::from_process();
    let sr =
        af_install::state_root::state_root(&env).map_err(|e| (format!("state root: {e}"), 78))?;
    let pin = match read_project_binding(common, Some(&sr)) {
        Ok((Some(pin), _)) => pin,
        Ok((None, _)) if registration == StartRegistration::Unpinned => return Ok(()),
        Ok((None, _)) => return Err(removed()),
        Err(error) => return Err(error),
    };
    if project_id(common).map_err(|e| (format!("project id: {e}"), 1))? != pin.id {
        return Err(moved_pin(&pin, &repo_leader(common)?));
    }
    if !same_state_root(&pin.state_root, &sr) {
        return Err(state_root_mismatch(&pin.state_root, &sr));
    }
    if registration == StartRegistration::Registered
        && active_projects(&sr).is_ok_and(|projects| !projects.contains_key(&pin.id))
    {
        return Err(removed());
    }
    Ok(())
}

fn check_repo_busy(common: &Path) -> Result<bool, (String, u8)> {
    let run_ids = crate::runsel::directory_ids(common).map_err(|e| (format!("{e}"), 1))?;
    for run_id in run_ids {
        if let control::LedgerState::Corrupt(why) = control::run_ledger_state(common, &run_id) {
            return Err((format!("run {run_id} ledger corrupt: {why}"), 1));
        }
        let desired = control::run_desired(common, &run_id);
        if desired != "aborted" && desired != "done" {
            return Ok(true);
        }
    }
    match control::read(common) {
        Ok(Some(ctl)) => {
            for req_id in &ctl.request_order {
                if let Some(req) = ctl.requests_by_id.get(req_id) {
                    match control::run_ledger_state(common, &req.run) {
                        control::LedgerState::Corrupt(why) => {
                            return Err((
                                format!("request {} run {} ledger corrupt: {why}", req_id, req.run),
                                1,
                            ));
                        }
                        control::LedgerState::Valid(_, _) => {}
                        control::LedgerState::Absent => {
                            let cancelled = ctl.cancelled_by_id.contains_key(req_id);
                            if !cancelled {
                                return Ok(true);
                            }
                        }
                    }
                }
            }
        }
        Ok(None) => {}
        Err(e) => return Err((format!("control.jsonl corrupt or unreadable: {e}"), 1)),
    }
    Ok(false)
}

fn repo_is_idle(common: &Path) -> bool {
    check_repo_busy(common).is_ok_and(|busy| !busy)
}

pub fn project_remove(target: &str) -> Outcome {
    let env = af_install::state_root::Env::from_process();
    let sr =
        af_install::state_root::state_root(&env).map_err(|e| (format!("state root: {e}"), 78))?;
    let target_canon = fs::canonicalize(target).ok();
    let not_found = || {
        (
            format!(
                "project_not_found: no project matching {:?}",
                display_registry_path(Path::new(target))
            ),
            2,
        )
    };
    let matches_path = |path: &Path| {
        path == Path::new(target)
            || target_canon.as_ref().is_some_and(|target| {
                fs::canonicalize(path).is_ok_and(|registered| &registered == target)
            })
    };
    let ledger = read_global_control_validated(&sr)?.ok_or_else(not_found)?;
    let observed = ledger
        .projects
        .values()
        .find(|p| p.id == target || matches_path(&p.path))
        .cloned()
        .or_else(|| {
            ledger
                .changes
                .iter()
                .rev()
                .find(|change| {
                    change.event == "project.removed"
                        && (change.id == target || change.path.as_deref().is_some_and(matches_path))
                })
                .and_then(|change| ledger.removed_project(change))
        })
        .ok_or_else(not_found)?;
    let common = observed.common_dir()?;
    let safe_error = |error| observed.path_error(error);
    let leader = repo_leader(&common).map_err(safe_error)?;
    crate::reconcile::sweep_repo_until(
        &leader,
        &common,
        None,
        std::time::Instant::now() + std::time::Duration::from_secs(2),
    );
    let _repo_lock = acquire_repo_lock(&common, "project-remove").map_err(safe_error)?;
    let (pin, _) = read_recorded_binding(&common, None).map_err(safe_error)?;
    let targets = read_rebind_targets(&common).map_err(safe_error)?;
    let roots = registration_roots(
        &sr,
        pin.iter().chain(targets.iter().map(|target| &target.pin)),
    );
    let _global_locks = roots
        .iter()
        .map(|root| acquire_global_lock(root))
        .collect::<Result<Vec<_>, _>>()?;
    let ledger = read_global_control_validated(&sr)?.ok_or_else(not_found)?;
    let active = ledger.projects.get(&observed.id);
    let proj = active
        .cloned()
        .or_else(|| {
            ledger
                .changes
                .iter()
                .rev()
                .find(|change| change.id == observed.id)
                .filter(|change| change.event == "project.removed")
                .and_then(|change| ledger.removed_project(change))
        })
        .ok_or_else(not_found)?;
    if proj.path != observed.path {
        return Err(project_moved(&proj));
    }
    if let Some(pin) = &pin
        && let Some(current) =
            rebind_binding(&common, pin, &targets, RepositoryMatch::Path).map_err(safe_error)?
        && !same_state_root(&current.state_root, &sr)
    {
        return Err(state_root_mismatch(&current.state_root, &sr));
    }
    if check_repo_busy(&common).map_err(safe_error)? {
        return Err((
            format!(
                "project_busy: project {} has unfinished runs or queued requests",
                proj.id
            ),
            2,
        ));
    }
    if !crate::board::pending_run_cleanups_ro(&leader, &common).is_empty()
        || !control::pending_request_cleanups(&common)
            .map_err(|e| safe_error((format!("control.jsonl corrupt or unreadable: {e}"), 1)))?
            .is_empty()
    {
        return Err((
            format!("project_busy: project {} has pending cleanup", proj.id),
            2,
        ));
    }
    let by = crate::principal::derive().kind();
    let owns_pin = pin
        .as_ref()
        .is_none_or(|pin| pin.id == proj.id && same_state_root(&pin.state_root, &sr));
    let owns_rebind =
        !targets.is_empty() && proj.registered_common(&sr).map_err(safe_error)?.is_some();
    if owns_pin || owns_rebind {
        for target in targets.iter().map(|target| &target.pin) {
            if target.id != proj.id || !same_state_root(&target.state_root, &sr) {
                remove_rebind_registration(&common, &proj.id, target, by)?;
            }
        }
    }
    if owns_rebind
        && !owns_pin
        && let Some(pin) = &pin
    {
        remove_rebind_registration(&common, &proj.id, pin, by)?;
    }
    if active.is_some() {
        append_project_removed(&sr, &proj, by)?;
        crate::seams::fault("project.removed")?;
    }
    if owns_pin || owns_rebind {
        sync_global_directory(&sr)?;
        remove_registration_file(&common, PROJECT_PENDING_JSON)
            .map_err(|e| (format!("remove {PROJECT_PENDING_JSON}: {e}"), 1))?;
        remove_registration_file(&common, PROJECT_JSON)
            .map_err(|e| (format!("remove project.json: {e}"), 1))?;
        if !targets.is_empty() {
            remove_registration_file(&common, PROJECT_REBIND_JSON)
                .map_err(|e| (format!("remove {PROJECT_REBIND_JSON}: {e}"), 1))?;
        }
    }

    let mut project = json!({"id": proj.id});
    if let Some(path) = public_registry_path(&proj.path) {
        project["path"] = json!(path);
    }
    let resp = json!({"project": project, "removed": true});
    Ok((crate::line(&resp), 0))
}

pub fn project_list() -> Outcome {
    let env = af_install::state_root::Env::from_process();
    let sr =
        af_install::state_root::state_root(&env).map_err(|e| (format!("state root: {e}"), 78))?;
    let projects = active_projects(&sr)?;

    let machine_digest = machine_sha(&control::self_sha256());
    let mut items = Vec::new();
    for (id, registration) in resolve_registrations(&sr, &projects) {
        let p = &projects[&id];
        let kit = match p.registration_for_display(registration) {
            Ok(Some(common)) => match repo_leader(&common) {
                Ok(leader) => kit_summary(&common, &leader, Some(machine_digest.as_str())),
                Err((error, _)) => json!({"error": error}),
            },
            Ok(None) => continue,
            Err((error, _)) => json!({"error": error}),
        };
        items.push(json!({
                "id": p.id,
                "path": display_registry_path(&p.path),
                "kit": kit,
                "max_live_runs": 2,
        }));
    }

    let resp = json!({ "projects": items });
    Ok((crate::line(&resp), 0))
}

pub(crate) fn is_pin_recovery_verb(verb: &str, args: &[String]) -> bool {
    matches!(
        verb,
        "abort" | "reconcile" | "pause" | "hold" | "status" | "doctor"
    ) || (verb == "cancel" && crate::has_cli_flag(args, "--task"))
}

pub fn check_state_root_pin(
    common: &Path,
    verb: &str,
    args: &[String],
) -> Result<Option<PathBuf>, (String, u8)> {
    if crate::seams::disabled("state_root_pin") {
        return Ok(None);
    }
    if af_install::active::replaced_runtime(&common.join("agent-flow")).is_some() {
        return Ok(None);
    }
    let is_scope_exec = verb == "scope" && args.get(1).is_some_and(|arg| arg == "exec");
    let recovery = is_pin_recovery_verb(verb, args);
    let env = af_install::state_root::Env::from_process();
    let active = af_install::state_root::state_root(&env);
    let auto_root = active.as_deref().ok().filter(|_| verb == "start");
    let pj = match read_project_binding(common, auto_root) {
        Ok((Some(pin), _)) => pin,
        Ok((None, _)) => return Ok(None),
        Err(_) if recovery => return Ok(None),
        Err(error) => return Err(error),
    };
    let is_allowed = recovery || verb == "work" || is_scope_exec;
    if !is_allowed {
        let current_id = project_id(common)
            .map_err(|e| (format!("project.json: cannot resolve project id: {e}"), 78))?;
        if pj.id != current_id {
            return Err((
                format!(
                    "project.json: repository moved (pinned id {} != {}); run `af project add --rebind`",
                    pj.id, current_id
                ),
                78,
            ));
        }
    }

    match active {
        Ok(active) if same_state_root(&pj.state_root, &active) => Ok(None),
        Ok(active) if is_allowed => {
            if recovery {
                let _ = writeln!(
                    io::stderr().lock(),
                    "af: warning: using registered state root {} instead of {}",
                    pj.state_root.display(),
                    active.display()
                );
            }
            Ok(Some(pj.state_root))
        }
        Err(error) if is_allowed => {
            if recovery {
                let _ = writeln!(
                    io::stderr().lock(),
                    "af: warning: using registered state root ({error})"
                );
            }
            Ok(Some(pj.state_root))
        }
        Ok(active) => Err(state_root_mismatch(&pj.state_root, &active)),
        Err(error) => Err((format!("state root: {error}"), 78)),
    }
}

fn common_at(path: &Path) -> Result<PathBuf, (String, u8)> {
    let path = if path.is_file() {
        path.parent().unwrap_or(path)
    } else {
        path
    };
    af_git::common_dir(path).map_err(|error| project_path_error(path, error))
}

fn project_path_error(path: &Path, error: impl std::fmt::Display) -> (String, u8) {
    if let Some(path) = public_registry_path(path) {
        (format!("project path {path:?}: {error}"), 2)
    } else {
        (
            "project path withheld: cannot resolve repository".to_owned(),
            2,
        )
    }
}

fn repo_leader_at(path: &Path) -> Result<PathBuf, (String, u8)> {
    repo_leader(&common_at(path)?)
}

fn project_working_directory(path: &Path) -> Result<PathBuf, (String, u8)> {
    let dir = if path.is_file() {
        path.parent().unwrap_or(path)
    } else {
        path
    };
    let dir = fs::canonicalize(dir).map_err(|error| project_path_error(path, error))?;
    common_at(&dir)?;
    Ok(dir)
}

pub fn resolve_project_target(target: &str, recovery: bool) -> Result<PathBuf, (String, u8)> {
    if target.is_empty() {
        return Err(("missing or empty project target".to_string(), 2));
    }
    let p = Path::new(target);
    let cwd = std::env::current_dir().map_err(|e| (format!("current dir: {e}"), 2))?;
    let abs_p = if p.is_absolute() {
        p.to_path_buf()
    } else {
        cwd.join(p)
    };
    let path_exists = abs_p.exists();
    if path_exists && !valid_project_id(target) {
        return project_working_directory(&abs_p);
    }
    if valid_project_id(target)
        && let Ok(common) = common_at(&cwd)
        && project_id(&common).is_ok_and(|id| id == target)
    {
        let current = match read_project_json(&common) {
            Ok(pin) => pin.is_some_and(|pin| pin.id == target),
            Err(_) if recovery => false,
            Err(error) => return Err(error),
        };
        if current {
            return repo_leader(&common);
        }
    }
    let env = af_install::state_root::Env::from_process();
    let (root, projects) = match af_install::state_root::state_root(&env)
        .map_err(|e| {
            (
                format!(
                    "cannot resolve state root to find project {}: {e}",
                    display_registry_path(p)
                ),
                2,
            )
        })
        .and_then(|sr| active_projects(&sr).map(|projects| (sr, projects)))
    {
        Ok(projects) => projects,
        Err(_) if path_exists => return project_working_directory(&abs_p),
        Err(error) => return Err(error),
    };
    let not_found = || {
        (
            format!(
                "project_not_found: no registered project matching {:?}",
                display_registry_path(p)
            ),
            2,
        )
    };
    let resolve = |proj: &RegisteredProject| {
        let registration = proj
            .locate_registration(&root, recovery)
            .map_err(|error| proj.path_error(error))?
            .ok_or_else(not_found)?;
        if registration.pin_present {
            return repo_leader(&registration.common);
        }
        let registration = resolve_registrations_inner(&root, &projects, recovery)
            .remove(&proj.id)
            .transpose()?
            .flatten()
            .ok_or_else(not_found)?;
        repo_leader(&registration)
    };
    if let Some(proj) = projects.get(target) {
        return resolve(proj);
    }
    if path_exists {
        return project_working_directory(&abs_p);
    }
    let matches: Vec<&RegisteredProject> = projects
        .values()
        .filter(|proj| proj.path == p || proj.path == abs_p || proj.id.starts_with(target))
        .collect();
    if matches.len() == 1 {
        return resolve(matches[0]);
    } else if matches.len() > 1 {
        return Err((
            format!("project_ambiguous: {target:?} matches multiple projects"),
            2,
        ));
    }
    Err(not_found())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retiring_a_legacy_secret_path_preserves_history_without_appending_it() {
        let sensitive = Path::new("/fixture/APP_TOKEN=synthetic-fixture-only");
        let id = "0123456789ab";
        let original =
            encode_global_append(None, "project.added", registry_payload(id, sensitive, "ci"));
        let ledger = validate_global_control_bytes(original.clone()).unwrap();
        let project = &ledger.projects[id];
        assert_eq!(project.path, sensitive);
        assert_eq!(public_registry_path(&project.path), None);
        let payload = removal_payload(project, "ci").unwrap();
        let full = encode_global_append(Some(ledger), "project.removed", payload);
        let appended: Value =
            serde_json::from_slice(full.strip_prefix(original.as_slice()).unwrap()).unwrap();
        assert_eq!(appended["seq"], 3);
        assert_eq!(appended["payload"], json!({"id": id, "by": "ci"}));
        let ledger = validate_global_control_bytes(full).unwrap();
        assert!(ledger.projects.is_empty());
        let removed = ledger.changes.last().unwrap();
        assert_eq!(removed.path, None);
        assert_eq!(ledger.removed_project(removed).unwrap().path, sensitive);
    }

    #[test]
    fn rebind_repairs_the_worktree_backlink_only_with_matching_identity() {
        use std::process::{Command, Stdio};
        use std::time::{Duration, Instant};

        let fixture = std::env::temp_dir().join(format!("af-rebind-git-{}", std::process::id()));
        fs::create_dir_all(&fixture).unwrap();
        let fixture = fs::canonicalize(fixture).unwrap();
        let leader = fixture.join("leader");
        let checkout = fixture.join("worktree");
        let moved = fixture.join("moved");
        let git = |cwd: &Path| {
            let mut git = Command::new("/usr/bin/git");
            git.current_dir(cwd)
                .env_clear()
                .env("HOME", &fixture)
                .env("GIT_CONFIG_NOSYSTEM", "1");
            git
        };
        let init = |root: &Path, message: &str| {
            fs::create_dir(root).unwrap();
            assert!(git(root).args(["init", "-q"]).status().unwrap().success());
            assert!(
                git(root)
                    .args([
                        "-c",
                        "user.name=fixture",
                        "-c",
                        "user.email=fixture@example.invalid",
                        "commit",
                        "-q",
                        "--allow-empty",
                        "-m",
                        message,
                    ])
                    .status()
                    .unwrap()
                    .success()
            );
        };
        init(&leader, "fixture");
        assert!(
            git(&leader)
                .args(["worktree", "add", "-q", "-b", "fixture"])
                .arg(&checkout)
                .status()
                .unwrap()
                .success()
        );

        let nested = checkout.join("nested");
        fs::create_dir(&nested).unwrap();
        assert_eq!(
            resolve_project_target(nested.to_str().unwrap(), false),
            Ok(nested)
        );
        let common = leader.join(".git");
        let registration = af_boundary::repo::registration(&common, &checkout).unwrap();
        let mut identity = WsIdentity {
            entry: registration.entry,
            dev: registration.dev,
            ino: registration.ino,
            btime_ns: registration.btime_ns,
        };
        let original = fs::read(checkout.join(".git")).unwrap();
        let mut holder = git(&checkout)
            .args(["update-index", "--index-info"])
            .stdin(Stdio::piped())
            .spawn()
            .unwrap();
        let lock = Path::new("worktrees")
            .join(&identity.entry)
            .join("index.lock");
        let deadline = Instant::now() + Duration::from_secs(3);
        while !common.join(&lock).is_file() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(common.join(&lock).is_file());

        fs::rename(&leader, &moved).unwrap();
        init(&leader, "replacement");
        let replacement = fixture.join("replacement").join(&identity.entry);
        fs::create_dir(replacement.parent().unwrap()).unwrap();
        assert!(
            git(&leader)
                .args(["worktree", "add", "-q", "-b", "replacement"])
                .arg(&replacement)
                .status()
                .unwrap()
                .success()
        );
        let replacement_link = fs::read(replacement.join(".git")).unwrap();
        let replacement_gitdir = common
            .join("worktrees")
            .join(&identity.entry)
            .join("gitdir");
        let replacement_forward = fs::read(&replacement_gitdir).unwrap();
        let after = moved.join(".git");
        let moved_git = Root::open(&after).unwrap();
        let old_commons = BTreeSet::from([common]);
        identity.ino ^= 1;
        assert!(
            repair_worktree_backlink(&moved_git, &old_commons, &checkout, &identity)
                .unwrap_err()
                .to_string()
                .contains("identity mismatch")
        );
        assert_eq!(fs::read(checkout.join(".git")).unwrap(), original);
        assert!(after.join(&lock).is_file());
        identity.ino ^= 1;
        repair_worktree_backlink(&moved_git, &old_commons, &checkout, &identity).unwrap();
        assert_eq!(af_git::common_dir(&checkout).unwrap(), after);
        assert_eq!(
            fs::read(replacement.join(".git")).unwrap(),
            replacement_link
        );
        assert_eq!(fs::read(replacement_gitdir).unwrap(), replacement_forward);
        assert_eq!(
            crate::reconcile::check_registered_index_lock_ro(&after, &checkout),
            Ok(true)
        );
        drop(holder.stdin.take());
        let _ = holder.wait().unwrap();
        fs::remove_dir_all(fixture).unwrap();
    }

    #[test]
    fn moved_project_resolves_each_root_after_the_previous_registration_retires() {
        let base = std::env::temp_dir().join(format!("af-registry-rebind-{}", std::process::id()));
        fs::create_dir_all(&base).unwrap();
        let base = base.canonicalize().unwrap();
        let old = base.join("old");
        let leader = base.join("repo");
        let common = leader.join(".git");
        let roots: Vec<_> = (0..3).map(|i| base.join(format!("state{i}"))).collect();
        for root in &roots {
            fs::create_dir_all(root).unwrap();
        }
        fs::create_dir_all(old.join(".git/objects")).unwrap();
        fs::create_dir_all(old.join(".git/agent-flow")).unwrap();
        fs::write(old.join(".git/HEAD"), "ref: refs/heads/main\n").unwrap();
        let old_id = project_id(&old.join(".git")).unwrap();
        write_project_json(&old.join(".git"), &old_id, &roots[0]).unwrap();
        append_global_record(
            &roots[0],
            "project.added",
            registry_payload(&old_id, &old, "ci"),
        )
        .unwrap();
        fs::rename(&old, &leader).unwrap();

        let id = project_id(&common).unwrap();
        let targets: Vec<_> = roots
            .iter()
            .map(|root| ProjectJson {
                schema: 1,
                id: id.clone(),
                state_root: root.clone(),
            })
            .collect();
        write_registration_file(&common, PROJECT_REBIND_JSON, &targets).unwrap();
        let payload = registry_payload(&id, &leader, "ci");
        append_global_record(&roots[0], "project.added", payload.clone()).unwrap();
        let projects = active_projects(&roots[0]).unwrap();
        let resolved = resolve_registrations(&roots[0], &projects);
        assert_eq!(resolved.len(), 1);
        assert_eq!(resolved[&id], Ok(Some(fs::canonicalize(&common).unwrap())));

        for root in &roots[1..] {
            append_global_record(root, "project.added", payload.clone()).unwrap();
        }
        assert_eq!(
            active_projects(&roots[0]).unwrap()[&id].registered_common(&roots[0]),
            Ok(Some(common.clone())),
        );
        for root in &roots[1..] {
            assert_eq!(
                active_projects(root).unwrap()[&id].registered_common(root),
                Ok(None)
            );
        }
        append_global_record(
            &roots[0],
            "project.removed",
            registry_payload(&old_id, &old, "ci"),
        )
        .unwrap();
        for (index, root) in roots.iter().enumerate() {
            assert_eq!(
                active_projects(root).unwrap()[&id].registered_common(root),
                Ok(Some(common.clone())),
            );
            for later in &roots[index + 1..] {
                assert_eq!(
                    active_projects(later).unwrap()[&id].registered_common(later),
                    Ok(None)
                );
            }
            if index + 1 < roots.len() {
                append_global_record(root, "project.removed", payload.clone()).unwrap();
            }
        }
        fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn damaged_project_pin_allows_local_recovery_and_refuses_start() {
        let base = std::env::temp_dir().join(format!("af-registry-pin-{}", std::process::id()));
        let runtime = base.join("agent-flow");
        fs::create_dir_all(&runtime).unwrap();
        let file = runtime.join(PROJECT_JSON);
        for bytes in [
            b"{corrupt".as_slice(),
            br#"{"schema":99,"id":"0123456789ab","state_root":"/tmp"}"#,
        ] {
            fs::write(&file, bytes).unwrap();
            for verb in ["abort", "reconcile", "pause", "hold", "status", "doctor"] {
                assert_eq!(check_state_root_pin(&base, verb, &[]), Ok(None), "{verb}");
            }
            assert!(check_state_root_pin(&base, "start", &[]).is_err());
        }
        fs::remove_file(&file).unwrap();
        fs::create_dir(&file).unwrap();
        assert!(write_project_json(&base, "0123456789ab", &base).is_err());
        assert!(verify_start_registration(&base, StartRegistration::Registered).is_err());
        assert!(verify_start_registration(&base, StartRegistration::Unpinned).is_err());
        fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn run_directory_damage_reaches_remove_and_doctor() {
        let root = std::env::temp_dir().join(format!("af-registry-runs-{}", std::process::id()));
        let common = root.join(".git");
        let runtime = common.join("agent-flow");
        fs::create_dir_all(&runtime).unwrap();
        assert!(!check_repo_busy(&common).unwrap());
        let empty = root.join("empty");
        fs::create_dir(&empty).unwrap();
        let runs = runtime.join("runs");
        for target in [&empty, &root.join("missing")] {
            std::os::unix::fs::symlink(target, &runs).unwrap();
            assert!(check_repo_busy(&common).unwrap_err().0.contains("runs"));
            let pending = crate::board::pending_run_cleanups_ro(&root, &common);
            assert_eq!(pending[0]["pending"], json!(["runs_dir"]));
            fs::remove_file(&runs).unwrap();
        }
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn kit_digest_comparison_requires_a_verified_executable() {
        use std::os::unix::fs::PermissionsExt;

        let root = std::env::temp_dir().join(format!("af-registry-kit-{}", std::process::id()));
        let common = root.join(".git");
        let layout = af_install::kitjson::Layout::new(&root, &common);
        let binary = layout.binary();
        fs::create_dir_all(binary.parent().unwrap()).unwrap();
        let bytes = b"installed kit fixture";
        let digest = af_core::ledger::sha256_hex(bytes);
        let record = json!({
            "schema": af_install::kitjson::SCHEMA,
            "generation": 1,
            "kit": {"version": "test", "target": "test", "artifact_digest": digest, "capabilities": ["afdesk/2"]},
            "root": {"leader": root, "common_dir": common},
            "binary": {"path": binary, "sha256": digest},
            "hooks": {},
            "managed_hooks": {},
            "host_registrations": {},
        });
        fs::write(layout.kit_json(), record.to_string()).unwrap();
        let summary = || kit_summary(&common, &root, Some(&digest));
        assert!(summary()["differs_from_machine"].is_null());
        assert!(summary()["error"].is_string());
        fs::write(&binary, bytes).unwrap();
        fs::set_permissions(&binary, fs::Permissions::from_mode(0o644)).unwrap();
        assert!(
            summary()["error"]
                .as_str()
                .unwrap()
                .contains("not executable")
        );
        fs::set_permissions(&binary, fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!(summary()["differs_from_machine"], false);
        assert_eq!(
            kit_summary(&common, &root, Some(&"0".repeat(64)))["differs_from_machine"],
            true,
        );
        fs::write(&binary, b"modified kit fixture").unwrap();
        assert!(
            summary()["error"]
                .as_str()
                .unwrap()
                .contains("recorded digest")
        );
        assert!(summary()["differs_from_machine"].is_null());
        fs::remove_dir_all(root).unwrap();
    }

    fn seal_record(mut record: Value) -> Value {
        let hash = af_core::ledger::sha256_hex(&af_core::ledger::canonical(&record));
        record["hash"] = json!(hash);
        record
    }

    fn registry_bytes(ts: Value, id: &str, path: &str, auto: Value) -> Vec<u8> {
        let genesis = seal_record(json!({
            "seq": 1,
            "ts": "2026-11-23T00:00:00Z",
            "type": "control.created",
            "prev_hash": "0".repeat(64),
            "payload": {"schema": 1, "scope": "global"}
        }));
        let added = seal_record(json!({
            "seq": 2,
            "ts": ts,
            "type": "project.added",
            "prev_hash": genesis["hash"],
            "payload": {"id": id, "path": path, "by": "human", "auto": auto}
        }));
        format!("{genesis}\n{added}\n").into_bytes()
    }

    #[test]
    fn global_control_checks_fields_even_when_hash_is_valid() {
        let ts = json!("2026-11-23T00:00:00Z");
        let id = "012345abcdef";
        let path = "/project";
        let valid =
            validate_global_control_bytes(registry_bytes(ts.clone(), id, path, json!(true)))
                .expect("valid registry");
        assert_eq!(valid.projects[id].path, Path::new(path));
        assert_eq!(valid.last_seq, 2);
        assert_eq!(valid.changes[0].seq, 2);
        for (bytes, field) in [
            (
                registry_bytes(json!(123), id, path, json!(true)),
                "invalid ts",
            ),
            (
                registry_bytes(json!("2026-02-30T00:00:00Z"), id, path, json!(true)),
                "invalid ts",
            ),
            (
                registry_bytes(ts.clone(), "012345abcdeg", path, json!(true)),
                "invalid id",
            ),
            (
                registry_bytes(ts.clone(), id, "relative", json!(true)),
                "invalid absolute path",
            ),
            (
                registry_bytes(ts.clone(), id, path, json!("true")),
                "invalid auto",
            ),
            (registry_bytes(ts, id, path, json!(false)), "invalid auto"),
        ] {
            let (message, code) = validate_global_control_bytes(bytes)
                .err()
                .expect("invalid registry");
            assert_eq!(code, 1);
            assert!(message.contains(field), "{message}");
        }
    }

    #[test]
    fn global_control_hold_records_validate_lifecycle_escalation_drain_and_clear() {
        let state_root = std::env::temp_dir().join(format!(
            "af-reg-global-hold-lifecycle-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&state_root);
        fs::create_dir_all(&state_root).unwrap();

        assert_eq!(
            read_global_hold(&state_root).unwrap(),
            GlobalHoldState::default()
        );

        let lock = acquire_global_lock_until(
            &state_root,
            "test-hold",
            std::time::Instant::now() + std::time::Duration::from_secs(5),
            control::HolderKillPolicy::Never,
        )
        .unwrap();
        append_global_record_under_lock(
            &state_root,
            &lock,
            "hold.set",
            json!({"gen": 1, "mode": "pause", "by": "human"}),
        )
        .unwrap();
        let st = read_global_hold(&state_root).unwrap();
        assert!(st.is_held());
        assert!(!st.is_drained());
        assert_eq!(st.latest_gen, 1);
        assert_eq!(
            st.to_board_json(),
            json!({"gen": 1, "mode": "pause", "scope": "global", "drained": false})
        );

        append_global_record_under_lock(&state_root, &lock, "hold.drained", json!({"gen": 1}))
            .unwrap();
        let st = read_global_hold(&state_root).unwrap();
        assert!(st.is_drained());

        append_global_record_under_lock(
            &state_root,
            &lock,
            "hold.set",
            json!({"gen": 2, "mode": "cancel", "by": "human"}),
        )
        .unwrap();
        let st = read_global_hold(&state_root).unwrap();
        assert!(!st.is_drained());
        assert_eq!(st.active.as_ref().unwrap().mode, "cancel");
        assert_eq!(st.active.as_ref().unwrap().r#gen, 2);

        append_global_record_under_lock(&state_root, &lock, "hold.drained", json!({"gen": 2}))
            .unwrap();
        assert!(read_global_hold(&state_root).unwrap().is_drained());

        append_global_record_under_lock(&state_root, &lock, "hold.cleared", json!({"gen": 2}))
            .unwrap();
        let st = read_global_hold(&state_root).unwrap();
        assert!(!st.is_held());
        assert!(!st.is_drained());
        assert_eq!(st.latest_gen, 2);
        assert_eq!(st.to_board_json(), Value::Null);

        drop(lock);
        fs::remove_dir_all(&state_root).unwrap();
    }

    #[test]
    fn global_control_hold_rejects_malformed_or_non_monotonic_records() {
        let genesis = seal_record(json!({
            "seq": 1,
            "ts": "2026-11-23T00:00:00Z",
            "type": "control.created",
            "prev_hash": "0".repeat(64),
            "payload": {"schema": 1, "scope": "global"}
        }));
        let mk = |kind: &str, payload: Value| -> Vec<u8> {
            let rec = seal_record(json!({
                "seq": 2,
                "ts": "2026-11-23T00:00:01Z",
                "type": kind,
                "prev_hash": genesis["hash"],
                "payload": payload,
            }));
            format!("{genesis}\n{rec}\n").into_bytes()
        };
        for (bytes, expected) in [
            (
                mk(
                    "hold.set",
                    json!({"gen": 0, "mode": "pause", "by": "human"}),
                ),
                "invalid gen",
            ),
            (
                mk(
                    "hold.set",
                    json!({"gen": 1, "mode": "bogus", "by": "human"}),
                ),
                "invalid mode",
            ),
            (
                mk("hold.set", json!({"gen": 1, "mode": "pause", "by": ""})),
                "invalid by",
            ),
            (mk("hold.drained", json!({"gen": 0})), "invalid gen"),
            (
                mk("hold.cleared", json!({"gen": 1, "extra": true})),
                "unexpected fields",
            ),
        ] {
            let (msg, code) = validate_global_control_bytes(bytes).err().unwrap();
            assert_eq!(code, 1);
            assert!(msg.contains(expected), "{msg}");
        }
        let set1 = seal_record(json!({
            "seq": 2,
            "ts": "2026-11-23T00:00:01Z",
            "type": "hold.set",
            "prev_hash": genesis["hash"],
            "payload": {"gen": 2, "mode": "pause", "by": "human"}
        }));
        let set_dup = seal_record(json!({
            "seq": 3,
            "ts": "2026-11-23T00:00:02Z",
            "type": "hold.set",
            "prev_hash": set1["hash"],
            "payload": {"gen": 2, "mode": "cancel", "by": "human"}
        }));
        let bytes = format!("{genesis}\n{set1}\n{set_dup}\n").into_bytes();
        let (msg, code) = validate_global_control_bytes(bytes).err().unwrap();
        assert_eq!(code, 1);
        assert!(msg.contains("non-monotonic"), "{msg}");
    }

    #[test]
    fn combine_holds_follows_contract_15_4_precedence() {
        let g_pause = GlobalHoldState {
            active: Some(GlobalHoldSet {
                r#gen: 3,
                mode: "pause".to_owned(),
                by: "human".to_owned(),
            }),
            drained_gen: Some(3),
            latest_gen: 3,
        };
        let g_cancel = GlobalHoldState {
            active: Some(GlobalHoldSet {
                r#gen: 4,
                mode: "cancel".to_owned(),
                by: "human".to_owned(),
            }),
            drained_gen: None,
            latest_gen: 4,
        };
        assert!(combine_holds(None, None).is_none());
        let repo_only = combine_holds(Some(("pause", 1)), None).unwrap();
        assert_eq!(
            (repo_only.mode.as_str(), repo_only.scope, repo_only.drained),
            ("pause", "repo", true)
        );
        let global_cancel_wins = combine_holds(Some(("pause", 1)), Some(&g_cancel)).unwrap();
        assert_eq!(
            (
                global_cancel_wins.mode.as_str(),
                global_cancel_wins.scope,
                global_cancel_wins.drained
            ),
            ("cancel", "global", false)
        );
        let repo_cancel_wins = combine_holds(Some(("cancel", 2)), Some(&g_pause)).unwrap();
        assert_eq!(
            (
                repo_cancel_wins.mode.as_str(),
                repo_cancel_wins.scope,
                repo_cancel_wins.drained
            ),
            ("cancel", "repo", true)
        );
    }

    #[test]
    fn read_global_hold_for_repo_ignores_unregistered_repos_and_sees_registered_ones() {
        let base = std::env::temp_dir().join(format!("af-reg-repo-ghold-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let state_root = base.join("state");
        let common = base.join("repo/.git");
        fs::create_dir_all(&state_root).unwrap();
        fs::create_dir_all(common.join("agent-flow")).unwrap();
        let leader = base.join("repo");

        assert!(read_global_hold_for_repo(&common).unwrap().is_none());

        let id = project_id(&common).unwrap();
        write_project_json(&common, &id, &state_root).unwrap();
        let lock = acquire_global_lock_until(
            &state_root,
            "test-hold",
            std::time::Instant::now() + std::time::Duration::from_secs(5),
            control::HolderKillPolicy::Never,
        )
        .unwrap();
        append_global_record_under_lock(
            &state_root,
            &lock,
            "hold.set",
            json!({"gen": 1, "mode": "pause", "by": "human"}),
        )
        .unwrap();
        assert!(read_global_hold_for_repo(&common).unwrap().is_none());

        let canon_leader = fs::canonicalize(&leader).unwrap();
        append_global_record_under_lock(
            &state_root,
            &lock,
            "project.added",
            json!({"id": id, "path": canon_leader, "by": "human"}),
        )
        .unwrap();
        let (_, st) = read_global_hold_for_repo(&common).unwrap().unwrap();
        assert_eq!(st.active.as_ref().unwrap().mode, "pause");

        append_global_record_under_lock(
            &state_root,
            &lock,
            "project.removed",
            json!({"id": id, "by": "human"}),
        )
        .unwrap();
        assert!(read_global_hold_for_repo(&common).unwrap().is_none());

        drop(lock);
        fs::remove_dir_all(&base).unwrap();
    }
}
