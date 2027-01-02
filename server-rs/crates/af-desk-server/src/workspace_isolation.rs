use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex, OnceLock, Weak};
use std::time::Duration;

use sha2::{Digest, Sha256};
use tokio::sync::{Mutex as AsyncMutex, OwnedMutexGuard, oneshot, watch};

use crate::chat_attachments::SavedChatAttachment;

static WORKSPACE_WRITE_LOCKS: OnceLock<Mutex<HashMap<PathBuf, Weak<AsyncMutex<()>>>>> =
    OnceLock::new();
static PAUSED_LEASE_LIMITS: LazyLock<watch::Sender<Vec<PathBuf>>> =
    LazyLock::new(watch::Sender::default);

pub const DEFAULT_WORKSPACE_WRITE_LEASE_TIMEOUT: Duration = Duration::from_secs(120);
pub const WORKSPACE_WAIT_LABEL: &str = "작업 폴더 대기 중…";
pub const WORKSPACE_APPROVAL_WAIT_LABEL: &str = "앞 대화의 승인을 기다려요";
const MAX_STAGED_RO_ATTACHMENT_FILES: usize = 16;
const MAX_STAGED_RO_ATTACHMENT_BYTES: u64 = 32 * 1024 * 1024;
const MAX_GITDIR_FILE_BYTES: u64 = 8192;
const GITDIR_READ_LIMIT: u64 = 4096;

pub struct WorkspaceWriteLease {
    guard: OwnedMutexGuard<()>,
}

impl WorkspaceWriteLease {
    pub fn covers(&self, cwd: &Path) -> bool {
        Arc::ptr_eq(
            OwnedMutexGuard::mutex(&self.guard),
            &get_or_insert_workspace_lock(cwd),
        )
    }
}

pub struct LeaseLimitPause {
    key: PathBuf,
}

impl LeaseLimitPause {
    pub fn while_owner_asks_user(cwd: &Path) -> Self {
        let key = canonical_workspace_lease_key(cwd);
        PAUSED_LEASE_LIMITS.send_modify(|paused| paused.push(key.clone()));
        Self { key }
    }
}

impl Drop for LeaseLimitPause {
    fn drop(&mut self) {
        PAUSED_LEASE_LIMITS.send_modify(|paused| {
            if let Some(index) = paused.iter().position(|key| *key == self.key) {
                paused.swap_remove(index);
            }
        });
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorkspaceWaitState {
    Busy,
    WaitingApproval,
}

impl WorkspaceWaitState {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Busy => WORKSPACE_WAIT_LABEL,
            Self::WaitingApproval => WORKSPACE_APPROVAL_WAIT_LABEL,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WorkspaceWaitUpdate {
    pub state: WorkspaceWaitState,
    pub heartbeat: bool,
}

impl WorkspaceWaitUpdate {
    pub const fn label(self) -> &'static str {
        self.state.label()
    }
}

async fn lease_limit_reached(
    cwd: &Path,
    limit: Duration,
    heartbeat_interval: Option<Duration>,
    mut on_update: impl FnMut(WorkspaceWaitUpdate),
) {
    let key = canonical_workspace_lease_key(cwd);
    let mut paused = PAUSED_LEASE_LIMITS.subscribe();
    let mut left = limit;
    let mut last_state = None;
    let hb_dur = heartbeat_interval.filter(|d| !d.is_zero());
    loop {
        let is_paused = paused.borrow().contains(&key);
        let state = if is_paused {
            WorkspaceWaitState::WaitingApproval
        } else {
            WorkspaceWaitState::Busy
        };
        if last_state != Some(state) {
            last_state = Some(state);
            on_update(WorkspaceWaitUpdate {
                state,
                heartbeat: false,
            });
        }
        if is_paused {
            match hb_dur {
                Some(hb) => {
                    tokio::select! {
                        _ = paused.wait_for(|keys| !keys.contains(&key)) => {}
                        _ = tokio::time::sleep(hb) => {
                            on_update(WorkspaceWaitUpdate {
                                state: WorkspaceWaitState::WaitingApproval,
                                heartbeat: true,
                            });
                        }
                    }
                }
                None => {
                    let _ = paused.wait_for(|keys| !keys.contains(&key)).await;
                }
            }
            continue;
        }
        let resumed_at = tokio::time::Instant::now();
        let next_tick = hb_dur.map(|hb| hb.min(left)).unwrap_or(left);
        let is_hb = hb_dur.is_some_and(|hb| hb < left);
        tokio::select! {
            _ = paused.wait_for(|keys| keys.contains(&key)) => {
                left = left.saturating_sub(resumed_at.elapsed());
            }
            _ = tokio::time::sleep(next_tick) => {
                if is_hb {
                    left = left.saturating_sub(resumed_at.elapsed());
                    if left.is_zero() {
                        return;
                    }
                    on_update(WorkspaceWaitUpdate {
                        state: WorkspaceWaitState::Busy,
                        heartbeat: true,
                    });
                } else {
                    return;
                }
            }
        }
    }
}

pub enum LeaseAcquireOutcome {
    Acquired(WorkspaceWriteLease),
    Cancelled,
    TimedOut,
}

fn sanitize_workspace_segment(raw: &str, fallback: &str) -> String {
    let cleaned: String = raw
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .take(48)
        .collect();
    if cleaned.is_empty() {
        return fallback.to_string();
    }
    if cleaned == raw {
        return cleaned;
    }
    let digest = Sha256::digest(raw.as_bytes());
    let mut suffix = String::with_capacity(8);
    for b in &digest[..4] {
        use std::fmt::Write;
        let _ = write!(&mut suffix, "{b:02x}");
    }
    format!("{cleaned}-{suffix}")
}

#[cfg(unix)]
fn set_mode(path: &Path, mode: u32) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(path, fs::Permissions::from_mode(mode))
}

#[cfg(not(unix))]
fn set_mode(_path: &Path, _mode: u32) -> std::io::Result<()> {
    Ok(())
}

fn set_dir_mode_0700(path: &Path) -> std::io::Result<()> {
    set_mode(path, 0o700)
}

#[cfg(unix)]
fn current_euid() -> std::io::Result<u32> {
    use std::os::unix::fs::MetadataExt;
    static CACHED_EUID: OnceLock<u32> = OnceLock::new();
    if let Some(&uid) = CACHED_EUID.get() {
        return Ok(uid);
    }
    let detected = fs::metadata("/proc/self")
        .ok()
        .map(|meta| meta.uid())
        .or_else(|| {
            let mut cmd = std::process::Command::new("/usr/bin/id");
            crate::vault::scrub_std_command_env(&mut cmd);
            let out = cmd.arg("-u").output().ok()?;
            if !out.status.success() {
                return None;
            }
            String::from_utf8_lossy(&out.stdout)
                .trim()
                .parse::<u32>()
                .ok()
        });
    match detected {
        Some(uid) => {
            let _ = CACHED_EUID.set(uid);
            Ok(uid)
        }
        None => Err(std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            "Unable to determine current effective user id",
        )),
    }
}

fn verify_secure_dir_metadata(meta: &fs::Metadata) -> std::io::Result<()> {
    if meta.file_type().is_symlink() || !meta.file_type().is_dir() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            "Isolated workspace path is not a regular directory",
        ));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let expected_uid = current_euid()?;
        if meta.uid() != expected_uid {
            return Err(std::io::Error::new(
                std::io::ErrorKind::PermissionDenied,
                "Isolated workspace directory is not owned by the current user",
            ));
        }
        if (meta.mode() & 0o077) != 0 {
            return Err(std::io::Error::new(
                std::io::ErrorKind::PermissionDenied,
                "Isolated workspace directory permissions are too permissive",
            ));
        }
    }
    Ok(())
}

fn create_secure_dir_with_mode(path: &Path) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(path)
    }
    #[cfg(not(unix))]
    {
        fs::create_dir_all(path)
    }
}

fn create_secure_dir(path: &Path) -> std::io::Result<()> {
    match fs::symlink_metadata(path) {
        Ok(meta) => {
            verify_secure_dir_metadata(&meta)?;
            set_dir_mode_0700(path)?;
            Ok(())
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            match create_secure_dir_with_mode(path) {
                Ok(()) => {}
                Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(err) => return Err(err),
            }
            let meta = fs::symlink_metadata(path)?;
            verify_secure_dir_metadata(&meta)?;
            Ok(())
        }
        Err(err) => Err(err),
    }
}

pub fn sibling_workspace_root(data_dir: &Path) -> PathBuf {
    let resolved = fs::canonicalize(data_dir).unwrap_or_else(|_| data_dir.to_path_buf());
    let name = resolved
        .file_name()
        .and_then(|n| n.to_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("agentflow-desk");
    match resolved.parent().filter(|p| !p.as_os_str().is_empty()) {
        Some(parent) => parent.join(format!("{name}-workspaces")),
        None => std::env::temp_dir().join(format!("{name}-workspaces")),
    }
}

const WORKSPACE_CLAIM_SUFFIX: &str = "owner";
const MAX_WORKSPACE_CLAIM_BYTES: u64 = 4096;

fn isolated_workspace_paths(
    data_dir: &Path,
    kind: &str,
    scope_id: &str,
) -> (PathBuf, PathBuf, String) {
    let root = sibling_workspace_root(data_dir);
    let kind_dir = root.join(sanitize_workspace_segment(kind, "misc"));
    let segment = sanitize_workspace_segment(scope_id, "default");
    (root, kind_dir, segment)
}

fn workspace_claim_path(kind_dir: &Path, segment: &str) -> PathBuf {
    kind_dir.join(format!("{segment}.{WORKSPACE_CLAIM_SUFFIX}"))
}

fn disambiguated_workspace_segment(segment: &str, scope_id: &str) -> String {
    let digest = Sha256::digest(scope_id.as_bytes());
    let mut suffix = String::with_capacity(16);
    for b in &digest[..8] {
        use std::fmt::Write;
        let _ = write!(&mut suffix, "{b:02x}");
    }
    format!("{segment}.{suffix}")
}

fn read_workspace_claim(claim: &Path) -> std::io::Result<Option<String>> {
    let meta = match fs::symlink_metadata(claim) {
        Ok(meta) => meta,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(err) => return Err(err),
    };
    if !meta.file_type().is_file() || meta.len() > MAX_WORKSPACE_CLAIM_BYTES {
        return Err(std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            "Isolated workspace owner record is not a regular file",
        ));
    }
    let raw = fs::read(claim)?;
    String::from_utf8(raw).map(Some).map_err(|_| {
        std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            "Isolated workspace owner record is not valid UTF-8",
        )
    })
}

fn workspace_claim_token(scope_id: &str) -> String {
    let digest = Sha256::digest(scope_id.as_bytes());
    let mut token = String::with_capacity(64);
    for b in &digest[..] {
        use std::fmt::Write;
        let _ = write!(&mut token, "{b:02x}");
    }
    token
}

fn segment_for_claim(segment: String, scope_id: &str, owner: Option<&str>) -> String {
    match owner {
        Some(owner) if owner != workspace_claim_token(scope_id) => {
            disambiguated_workspace_segment(&segment, scope_id)
        }
        Some(_) | None => segment,
    }
}

fn planned_claimed_segment(kind_dir: &Path, segment: String, scope_id: &str) -> String {
    let owner = read_workspace_claim(&workspace_claim_path(kind_dir, &segment))
        .ok()
        .flatten();
    segment_for_claim(segment, scope_id, owner.as_deref())
}

fn write_workspace_claim_file(path: &Path, scope_id: &str) -> std::io::Result<()> {
    use std::io::Write;
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(path)?;
    file.write_all(workspace_claim_token(scope_id).as_bytes())?;
    file.sync_all()
}

fn claim_workspace_segment(
    kind_dir: &Path,
    segment: String,
    scope_id: &str,
) -> std::io::Result<String> {
    let claim = workspace_claim_path(kind_dir, &segment);
    if let Some(owner) = read_workspace_claim(&claim)? {
        return Ok(segment_for_claim(segment, scope_id, Some(&owner)));
    }
    let staging = kind_dir.join(format!(
        "{segment}.{WORKSPACE_CLAIM_SUFFIX}-{}",
        af_desk_db::write::new_uuid()
    ));
    write_workspace_claim_file(&staging, scope_id)?;
    let linked = fs::hard_link(&staging, &claim);
    let _ = fs::remove_file(&staging);
    match linked {
        Ok(()) => Ok(segment),
        Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => {
            let owner = read_workspace_claim(&claim)?;
            Ok(segment_for_claim(segment, scope_id, owner.as_deref()))
        }
        Err(err) => Err(err),
    }
}

fn ensure_isolated_workspace_dir(
    data_dir: &Path,
    kind: &str,
    scope_id: &str,
) -> std::io::Result<PathBuf> {
    let (root, kind_dir, segment) = isolated_workspace_paths(data_dir, kind, scope_id);
    create_secure_dir(&root)?;
    create_secure_dir(&kind_dir)?;
    let target = kind_dir.join(claim_workspace_segment(&kind_dir, segment, scope_id)?);
    create_secure_dir(&target)?;
    let canon_root = fs::canonicalize(&root)?;
    let canon_target = fs::canonicalize(&target)?;
    if !canon_target.starts_with(&canon_root) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            "Isolated workspace escaped sibling root",
        ));
    }
    if let Ok(canon_data) = fs::canonicalize(data_dir)
        && (canon_target == canon_data || canon_target.starts_with(&canon_data))
    {
        return Err(std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            "Isolated workspace must remain outside data_dir",
        ));
    }
    Ok(canon_target)
}

pub fn ensure_bot_workspace_dir(data_dir: &Path, bot_id: &str) -> std::io::Result<PathBuf> {
    ensure_isolated_workspace_dir(data_dir, "bots", bot_id)
}

pub fn ensure_room_workspace_dir(data_dir: &Path, room_id: &str) -> std::io::Result<PathBuf> {
    ensure_isolated_workspace_dir(data_dir, "rooms", room_id)
}

fn planned_isolated_workspace_dir(data_dir: &Path, kind: &str, scope_id: &str) -> PathBuf {
    let (_, kind_dir, segment) = isolated_workspace_paths(data_dir, kind, scope_id);
    let segment = planned_claimed_segment(&kind_dir, segment, scope_id);
    kind_dir.join(segment)
}

pub fn planned_bot_workspace_dir(data_dir: &Path, bot_id: &str) -> PathBuf {
    planned_isolated_workspace_dir(data_dir, "bots", bot_id)
}

pub fn planned_room_workspace_dir(data_dir: &Path, room_id: Option<&str>) -> PathBuf {
    match room_id {
        Some(room_id) => planned_isolated_workspace_dir(data_dir, "rooms", room_id),
        None => isolated_workspace_paths(data_dir, "rooms", "").1,
    }
}

pub fn ensure_scratch_session_workspace_dir(
    data_dir: &Path,
    session_id: &str,
) -> std::io::Result<PathBuf> {
    ensure_isolated_workspace_dir(data_dir, "scratch", session_id)
}

pub fn ensure_leader_project_workspace_dir(
    data_dir: &Path,
    project_id: &str,
) -> std::io::Result<PathBuf> {
    ensure_isolated_workspace_dir(data_dir, "leaders", project_id)
}

pub fn ensure_isolated_mcp_tmp_dir() -> std::io::Result<PathBuf> {
    let dir = std::env::temp_dir().join("afdesk-mcp");
    create_secure_dir(&dir)?;
    fs::canonicalize(&dir)
}

fn has_git_worktree_marker(dir: &Path) -> bool {
    let marker = dir.join(".git");
    let Ok(meta) = fs::metadata(&marker) else {
        return false;
    };
    if meta.is_dir() {
        return marker.join("HEAD").is_file() || marker.join("objects").is_dir();
    }
    if meta.is_file() && meta.len() <= MAX_GITDIR_FILE_BYTES {
        let Ok(file) = fs::File::open(&marker) else {
            return false;
        };
        let mut buf = Vec::new();
        if std::io::Read::read_to_end(&mut std::io::Read::take(file, GITDIR_READ_LIMIT), &mut buf)
            .is_err()
        {
            return false;
        }
        let trimmed = buf.trim_ascii_start();
        let Some(rest) = trimmed.strip_prefix(b"gitdir:") else {
            return false;
        };
        return !rest.trim_ascii().is_empty();
    }
    false
}

pub fn canonical_workspace_lease_key(cwd: &Path) -> PathBuf {
    let canonical = fs::canonicalize(cwd).unwrap_or_else(|_| cwd.to_path_buf());
    for ancestor in canonical.ancestors() {
        if ancestor.as_os_str().is_empty() {
            continue;
        }
        if has_git_worktree_marker(ancestor) {
            return fs::canonicalize(ancestor).unwrap_or_else(|_| ancestor.to_path_buf());
        }
    }
    canonical
}

pub const GIT_ENTRY_NAME: &str = ".git";
pub const AGENT_FLOW_ENTRY_NAME: &str = ".agent-flow";
pub const BOT_PROTECTED_PATH_NAMES: [&str; 2] = [GIT_ENTRY_NAME, AGENT_FLOW_ENTRY_NAME];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BotCwdKind {
    Isolated,
    RepoTree,
    Unverified,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IsolatedWorkspaceScope {
    Bot(String),
    Room(String),
    ScratchSession(String),
    LeaderProject(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BotCwdProvenance {
    ProjectBound,
    Isolated {
        data_dir: PathBuf,
        scope: IsolatedWorkspaceScope,
    },
    Unknown,
}

impl BotCwdProvenance {
    pub fn isolated_bot(data_dir: &Path, bot_id: &str) -> Self {
        Self::Isolated {
            data_dir: data_dir.to_path_buf(),
            scope: IsolatedWorkspaceScope::Bot(bot_id.to_owned()),
        }
    }

    pub fn isolated_room(data_dir: &Path, room_id: &str) -> Self {
        Self::Isolated {
            data_dir: data_dir.to_path_buf(),
            scope: IsolatedWorkspaceScope::Room(room_id.to_owned()),
        }
    }

    pub fn isolated_scratch_session(data_dir: &Path, session_id: &str) -> Self {
        Self::Isolated {
            data_dir: data_dir.to_path_buf(),
            scope: IsolatedWorkspaceScope::ScratchSession(session_id.to_owned()),
        }
    }

    pub fn isolated_leader_project(data_dir: &Path, project_id: &str) -> Self {
        Self::Isolated {
            data_dir: data_dir.to_path_buf(),
            scope: IsolatedWorkspaceScope::LeaderProject(project_id.to_owned()),
        }
    }
}

pub fn narrow_bot_cwd_kind(cached: BotCwdKind, fresh: BotCwdKind) -> BotCwdKind {
    match (cached, fresh) {
        (BotCwdKind::RepoTree, _) | (_, BotCwdKind::RepoTree) => BotCwdKind::RepoTree,
        (BotCwdKind::Unverified, _) | (_, BotCwdKind::Unverified) => BotCwdKind::Unverified,
        (BotCwdKind::Isolated, BotCwdKind::Isolated) => BotCwdKind::Isolated,
    }
}

fn isolated_scope_parts(scope: &IsolatedWorkspaceScope) -> (&'static str, &str) {
    match scope {
        IsolatedWorkspaceScope::Bot(id) => ("bots", id.as_str()),
        IsolatedWorkspaceScope::Room(id) => ("rooms", id.as_str()),
        IsolatedWorkspaceScope::ScratchSession(id) => ("scratch", id.as_str()),
        IsolatedWorkspaceScope::LeaderProject(id) => ("leaders", id.as_str()),
    }
}

fn is_valid_claim_token(owner: &str) -> bool {
    owner.len() == 64
        && owner
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn strip_cur_dir_and_reject_parent(path: &Path) -> Option<PathBuf> {
    let mut out = PathBuf::new();
    let mut saw_normal = false;
    for comp in path.components() {
        match comp {
            std::path::Component::ParentDir => return None,
            std::path::Component::CurDir => {}
            std::path::Component::Normal(_) => {
                saw_normal = true;
                out.push(comp.as_os_str());
            }
            _ => out.push(comp.as_os_str()),
        }
    }
    saw_normal.then_some(out)
}

fn verify_isolated_dir_component(path: &Path, require_existing: bool) -> bool {
    match fs::symlink_metadata(path) {
        Ok(meta) => verify_secure_dir_metadata(&meta).is_ok(),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => !require_existing,
        Err(_) => false,
    }
}

fn verify_isolated_cwd_provenance(
    cwd: &Path,
    data_dir: &Path,
    scope: &IsolatedWorkspaceScope,
    require_existing_secure: bool,
) -> bool {
    let (kind, scope_id) = isolated_scope_parts(scope);
    if scope_id.trim().is_empty() {
        return false;
    }
    let Some(clean_cwd) = strip_cur_dir_and_reject_parent(cwd) else {
        return false;
    };
    let (Some(cwd_parent), Some(cwd_name)) = (clean_cwd.parent(), clean_cwd.file_name()) else {
        return false;
    };
    let (Some(cwd_grandparent), Some(cwd_parent_name)) =
        (cwd_parent.parent(), cwd_parent.file_name())
    else {
        return false;
    };
    let (root, kind_dir, raw_segment) = isolated_workspace_paths(data_dir, kind, scope_id);
    let claim_owner = match read_workspace_claim(&workspace_claim_path(&kind_dir, &raw_segment)) {
        Ok(owner) => owner,
        Err(_) => return false,
    };
    let segment = match (require_existing_secure, claim_owner.as_deref()) {
        (true, Some(owner)) if is_valid_claim_token(owner) => {
            segment_for_claim(raw_segment, scope_id, Some(owner))
        }
        (true, _) => return false,
        (false, Some(owner)) if !is_valid_claim_token(owner) => return false,
        (false, owner) => segment_for_claim(raw_segment, scope_id, owner),
    };
    let target = kind_dir.join(&segment);
    if !verify_isolated_dir_component(&root, require_existing_secure)
        || !verify_isolated_dir_component(&kind_dir, require_existing_secure)
        || !verify_isolated_dir_component(&target, require_existing_secure)
        || !verify_isolated_dir_component(cwd_grandparent, require_existing_secure)
        || !verify_isolated_dir_component(cwd_parent, require_existing_secure)
        || !verify_isolated_dir_component(&clean_cwd, require_existing_secure)
    {
        return false;
    }
    let Some(kind_name) = kind_dir.file_name() else {
        return false;
    };
    if cwd_parent_name != kind_name || cwd_name != std::ffi::OsStr::new(&segment) {
        return false;
    }
    let (canon_data, canon_root, canon_cwd) = if require_existing_secure {
        let (Ok(cd), Ok(cr), Ok(cc), Ok(ct)) = (
            fs::canonicalize(data_dir),
            fs::canonicalize(&root),
            fs::canonicalize(&clean_cwd),
            fs::canonicalize(&target),
        ) else {
            return false;
        };
        if ct != cc {
            return false;
        }
        (cd, cr, cc)
    } else {
        let (Ok(cd), Ok(cr), Ok(cc)) = (
            canonicalize_existing_prefix(data_dir),
            canonicalize_existing_prefix(&root),
            canonicalize_existing_prefix(&clean_cwd),
        ) else {
            return false;
        };
        (cd, cr, cc)
    };
    let expected_canon = canon_root.join(kind_name).join(&segment);
    (clean_cwd.starts_with(&root) || clean_cwd.starts_with(&canon_root))
        && canon_cwd == expected_canon
        && canon_cwd.starts_with(&canon_root)
        && canon_cwd != canon_data
        && !canon_cwd.starts_with(&canon_data)
}

enum EntryProbe {
    Absent,
    Present,
    Unreadable,
}

fn probe_entry(dir: &Path, name: &str) -> EntryProbe {
    match fs::symlink_metadata(dir.join(name)) {
        Ok(_) => EntryProbe::Present,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => EntryProbe::Absent,
        Err(_) => EntryProbe::Unreadable,
    }
}

fn classify_cwd_path(cwd: &Path) -> BotCwdKind {
    classify_cwd_path_with(cwd, probe_entry)
}

fn classify_cwd_path_with(cwd: &Path, probe: impl Fn(&Path, &str) -> EntryProbe) -> BotCwdKind {
    let mut kind = BotCwdKind::Isolated;
    match probe(cwd, AGENT_FLOW_ENTRY_NAME) {
        EntryProbe::Present => return BotCwdKind::RepoTree,
        EntryProbe::Unreadable => kind = BotCwdKind::Unverified,
        EntryProbe::Absent => {}
    }
    for ancestor in cwd.ancestors() {
        if ancestor.as_os_str().is_empty() {
            continue;
        }
        match probe(ancestor, GIT_ENTRY_NAME) {
            EntryProbe::Absent => {}
            EntryProbe::Unreadable => kind = BotCwdKind::Unverified,
            EntryProbe::Present if has_git_worktree_marker(ancestor) => {
                return BotCwdKind::RepoTree;
            }
            EntryProbe::Present => kind = BotCwdKind::Unverified,
        }
    }
    kind
}

fn canonicalize_existing_prefix(path: &Path) -> std::io::Result<PathBuf> {
    let mut tail: Vec<std::ffi::OsString> = Vec::new();
    let mut current = path;
    loop {
        match fs::canonicalize(current) {
            Ok(mut resolved) => {
                resolved.extend(tail.iter().rev());
                return Ok(resolved);
            }
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                let (Some(parent), Some(name)) = (current.parent(), current.file_name()) else {
                    return Err(err);
                };
                tail.push(name.to_os_string());
                current = parent;
            }
            Err(err) => return Err(err),
        }
    }
}

fn classify_cwd_markers(cwd: &Path) -> BotCwdKind {
    let literal = classify_cwd_path(cwd);
    if literal == BotCwdKind::RepoTree {
        return literal;
    }
    let Ok(canonical) = canonicalize_existing_prefix(cwd) else {
        return BotCwdKind::Unverified;
    };
    match classify_cwd_path(&canonical) {
        BotCwdKind::RepoTree => BotCwdKind::RepoTree,
        BotCwdKind::Isolated => literal,
        BotCwdKind::Unverified => BotCwdKind::Unverified,
    }
}

fn classify_with_provenance(
    cwd: &Path,
    provenance: &BotCwdProvenance,
    require_existing_secure: bool,
) -> BotCwdKind {
    let marker_kind = classify_cwd_markers(cwd);
    if marker_kind == BotCwdKind::RepoTree {
        return BotCwdKind::RepoTree;
    }
    if marker_kind == BotCwdKind::Unverified {
        return BotCwdKind::Unverified;
    }
    match provenance {
        BotCwdProvenance::ProjectBound | BotCwdProvenance::Unknown => BotCwdKind::Unverified,
        BotCwdProvenance::Isolated { data_dir, scope } => {
            if verify_isolated_cwd_provenance(cwd, data_dir, scope, require_existing_secure) {
                BotCwdKind::Isolated
            } else {
                BotCwdKind::Unverified
            }
        }
    }
}

pub fn classify_bot_cwd(cwd: &Path, provenance: &BotCwdProvenance) -> BotCwdKind {
    classify_with_provenance(cwd, provenance, false)
}

pub fn classify_executed_cwd(cwd: &Path, provenance: &BotCwdProvenance) -> BotCwdKind {
    if !cwd.is_dir() {
        return BotCwdKind::Unverified;
    }
    classify_with_provenance(cwd, provenance, true)
}

fn get_or_insert_workspace_lock(cwd: &Path) -> Arc<AsyncMutex<()>> {
    let key = canonical_workspace_lease_key(cwd);
    let map = WORKSPACE_WRITE_LOCKS.get_or_init(|| Mutex::new(HashMap::new()));
    let mut guard = map.lock().unwrap_or_else(|e| e.into_inner());
    guard.retain(|_, weak| weak.strong_count() > 0);
    if let Some(existing) = guard.get(&key).and_then(Weak::upgrade) {
        return existing;
    }
    let created = Arc::new(AsyncMutex::new(()));
    guard.insert(key, Arc::downgrade(&created));
    created
}

pub fn try_acquire_workspace_write_lease(cwd: &Path) -> Option<WorkspaceWriteLease> {
    let lock = get_or_insert_workspace_lock(cwd);
    lock.try_lock_owned()
        .ok()
        .map(|guard| WorkspaceWriteLease { guard })
}

#[cfg(any(test, feature = "test-support"))]
pub async fn acquire_workspace_write_lease(cwd: &Path) -> WorkspaceWriteLease {
    let lock = get_or_insert_workspace_lock(cwd);
    let guard = lock.lock_owned().await;
    WorkspaceWriteLease { guard }
}

pub async fn acquire_workspace_write_lease_cancellable<F>(
    cwd: &Path,
    cancel_rx: Option<&mut oneshot::Receiver<()>>,
    timeout: Duration,
    on_waiting: F,
) -> LeaseAcquireOutcome
where
    F: FnOnce(),
{
    let mut on_waiting = Some(on_waiting);
    acquire_workspace_write_lease_with_state(cwd, cancel_rx, timeout, None, |_| {
        if let Some(cb) = on_waiting.take() {
            cb();
        }
    })
    .await
}

pub async fn acquire_workspace_write_lease_with_state<F>(
    cwd: &Path,
    cancel_rx: Option<&mut oneshot::Receiver<()>>,
    timeout: Duration,
    heartbeat_interval: Option<Duration>,
    mut on_update: F,
) -> LeaseAcquireOutcome
where
    F: FnMut(WorkspaceWaitUpdate),
{
    let limit = lease_limit_reached(cwd, timeout, heartbeat_interval, &mut on_update);
    wait_for_lease_lock(cwd, cancel_rx, limit).await
}

pub async fn acquire_workspace_write_lease_for_request(
    cwd: &Path,
    cancel_rx: Option<&mut oneshot::Receiver<()>>,
    timeout: Duration,
) -> LeaseAcquireOutcome {
    wait_for_lease_lock(cwd, cancel_rx, tokio::time::sleep(timeout)).await
}

async fn wait_for_lease_lock(
    cwd: &Path,
    cancel_rx: Option<&mut oneshot::Receiver<()>>,
    limit: impl Future<Output = ()>,
) -> LeaseAcquireOutcome {
    let lock = get_or_insert_workspace_lock(cwd);
    if let Ok(guard) = lock.clone().try_lock_owned() {
        return LeaseAcquireOutcome::Acquired(WorkspaceWriteLease { guard });
    }
    let cancel_fut = async {
        match cancel_rx {
            Some(rx) => {
                let _ = rx.await;
            }
            None => std::future::pending::<()>().await,
        }
    };
    tokio::select! {
        biased;
        _ = cancel_fut => LeaseAcquireOutcome::Cancelled,
        guard = lock.lock_owned() => LeaseAcquireOutcome::Acquired(WorkspaceWriteLease { guard }),
        () = limit => LeaseAcquireOutcome::TimedOut,
    }
}

pub struct StagedReadOnlyAttachments {
    root_dir: PathBuf,
    attachments: Vec<SavedChatAttachment>,
    readable_dirs: Vec<PathBuf>,
}

struct StagedDirCleanupGuard {
    dir: Option<PathBuf>,
}

impl Drop for StagedDirCleanupGuard {
    fn drop(&mut self) {
        if let Some(dir) = self.dir.take() {
            let _ = set_mode(&dir, 0o700);
            let _ = fs::remove_dir_all(&dir);
        }
    }
}

impl StagedReadOnlyAttachments {
    pub fn stage_for_turn(
        attachments: &[SavedChatAttachment],
        extra_readable_dirs: &[PathBuf],
    ) -> std::io::Result<Option<Self>> {
        if attachments.is_empty() && extra_readable_dirs.is_empty() {
            return Ok(None);
        }
        let raw_root =
            std::env::temp_dir().join(format!("afdesk-turn-att-{}", af_desk_db::write::new_uuid()));
        create_secure_dir(&raw_root)?;
        let root_dir = fs::canonicalize(&raw_root).unwrap_or(raw_root);
        let mut cleanup_guard = StagedDirCleanupGuard {
            dir: Some(root_dir.clone()),
        };
        let mut staged_attachments = Vec::with_capacity(attachments.len());
        let mut seen_sources: HashSet<PathBuf> = HashSet::new();
        let mut total_bytes = 0u64;
        let mut copied_count = 0usize;

        let make_dest_name = |src: &Path, idx: usize| -> String {
            let base = src
                .file_name()
                .and_then(|n| n.to_str())
                .filter(|s| !s.is_empty() && !s.contains('/') && !s.contains('\\'))
                .unwrap_or("attachment");
            format!("{idx:02}_{base}")
        };

        for att in attachments {
            let meta = match fs::symlink_metadata(&att.path) {
                Ok(meta) => meta,
                Err(err) => {
                    if let Some(num) = att.image_number {
                        return Err(std::io::Error::new(
                            err.kind(),
                            format!("numbered image attachment #{num} unavailable: {err}"),
                        ));
                    }
                    continue;
                }
            };
            if meta.file_type().is_symlink() || !meta.file_type().is_file() {
                if let Some(num) = att.image_number {
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::InvalidData,
                        format!("numbered image attachment #{num} is not a regular file"),
                    ));
                }
                continue;
            }
            let canon_src = match fs::canonicalize(&att.path) {
                Ok(path) => path,
                Err(err) => {
                    if let Some(num) = att.image_number {
                        return Err(std::io::Error::new(
                            err.kind(),
                            format!(
                                "numbered image attachment #{num} could not be resolved: {err}"
                            ),
                        ));
                    }
                    continue;
                }
            };
            let dest_name = make_dest_name(&canon_src, copied_count);
            let dest_path = root_dir.join(dest_name);
            fs::copy(&canon_src, &dest_path)?;
            set_mode(&dest_path, 0o400)?;
            seen_sources.insert(canon_src);
            total_bytes = total_bytes.saturating_add(meta.len());
            copied_count += 1;
            let mut cloned = att.clone();
            cloned.path = dest_path;
            staged_attachments.push(cloned);
        }

        let mut extra_candidates: Vec<(std::time::SystemTime, String, PathBuf, u64)> = Vec::new();
        for dir in extra_readable_dirs {
            let Ok(dir_meta) = fs::symlink_metadata(dir) else {
                continue;
            };
            if dir_meta.file_type().is_symlink() || !dir_meta.file_type().is_dir() {
                continue;
            }
            let Ok(entries) = fs::read_dir(dir) else {
                continue;
            };
            for entry in entries.flatten() {
                let src_path = entry.path();
                let Ok(meta) = fs::symlink_metadata(&src_path) else {
                    continue;
                };
                if meta.file_type().is_symlink() || !meta.file_type().is_file() {
                    continue;
                }
                let Ok(canon_src) = fs::canonicalize(&src_path) else {
                    continue;
                };
                if !seen_sources.insert(canon_src.clone()) {
                    continue;
                }
                let modified = meta.modified().unwrap_or(std::time::UNIX_EPOCH);
                let file_name = canon_src
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or_default()
                    .to_string();
                extra_candidates.push((modified, file_name, canon_src, meta.len()));
            }
        }
        extra_candidates.sort_by(|a, b| {
            b.0.cmp(&a.0)
                .then_with(|| a.1.cmp(&b.1))
                .then_with(|| a.2.cmp(&b.2))
        });

        for (_, _, canon_src, file_len) in extra_candidates {
            if copied_count >= MAX_STAGED_RO_ATTACHMENT_FILES
                || total_bytes >= MAX_STAGED_RO_ATTACHMENT_BYTES
            {
                break;
            }
            if total_bytes.saturating_add(file_len) > MAX_STAGED_RO_ATTACHMENT_BYTES {
                continue;
            }
            let dest_name = make_dest_name(&canon_src, copied_count);
            let dest_path = root_dir.join(dest_name);
            if fs::copy(&canon_src, &dest_path).is_ok() {
                let _ = set_mode(&dest_path, 0o400);
                total_bytes = total_bytes.saturating_add(file_len);
                copied_count += 1;
            }
        }

        if copied_count == 0 {
            return Ok(None);
        }
        set_mode(&root_dir, 0o500)?;
        cleanup_guard.dir = None;
        Ok(Some(Self {
            root_dir: root_dir.clone(),
            attachments: staged_attachments,
            readable_dirs: vec![root_dir],
        }))
    }

    pub fn root_dir(&self) -> &Path {
        &self.root_dir
    }

    pub fn attachments(&self) -> &[SavedChatAttachment] {
        &self.attachments
    }

    pub fn readable_dirs(&self) -> &[PathBuf] {
        &self.readable_dirs
    }
}

impl Drop for StagedReadOnlyAttachments {
    fn drop(&mut self) {
        let _ = set_mode(&self.root_dir, 0o700);
        let _ = fs::remove_dir_all(&self.root_dir);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sibling_workspaces_stay_outside_data_dir_with_0700_permissions() {
        let base =
            std::env::temp_dir().join(format!("af-ws-iso-{}", af_desk_db::write::new_uuid()));
        let data_dir = base.join("data");
        fs::create_dir_all(&data_dir).expect("data dir");

        let bot_dir = ensure_bot_workspace_dir(&data_dir, "bot-1").expect("bot dir");
        let room_dir = ensure_room_workspace_dir(&data_dir, "room-1").expect("room dir");
        let scratch_dir =
            ensure_scratch_session_workspace_dir(&data_dir, "sess-1").expect("scratch dir");
        let leader_dir =
            ensure_leader_project_workspace_dir(&data_dir, "proj-1").expect("leader dir");
        let canon_data = fs::canonicalize(&data_dir).expect("canon data");

        for dir in [&bot_dir, &room_dir, &scratch_dir, &leader_dir] {
            assert!(dir.is_dir());
            assert!(!dir.starts_with(&canon_data));
            assert_ne!(dir, &canon_data);
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let mode = fs::metadata(dir).expect("meta").permissions().mode() & 0o777;
                assert_eq!(mode, 0o700);
            }
        }
        assert!(bot_dir.ends_with("bots/bot-1"));
        assert!(room_dir.ends_with("rooms/room-1"));
        assert!(scratch_dir.ends_with("scratch/sess-1"));
        assert!(leader_dir.ends_with("leaders/proj-1"));

        let mcp_tmp = ensure_isolated_mcp_tmp_dir().expect("mcp tmp");
        assert!(!mcp_tmp.starts_with(&canon_data));

        let _ = fs::remove_dir_all(&base);
    }

    fn claim_fixture(tag: &str) -> (PathBuf, PathBuf) {
        let base = std::env::temp_dir().join(format!(
            "af-ws-claim-{tag}-{}",
            af_desk_db::write::new_uuid()
        ));
        let data_dir = base.join("data");
        fs::create_dir_all(&data_dir).expect("data dir");
        (base, data_dir)
    }

    #[test]
    fn colliding_scope_ids_get_distinct_workspaces_and_keep_each_others_files() {
        let (base, data_dir) = claim_fixture("collide");
        let spoof = sanitize_workspace_segment("bot one", "default");
        let pairs = [
            ("Bot-Twin", "bot-twin"),
            ("bot one", spoof.as_str()),
            ("!!!", "???"),
            ("default", "@@@"),
        ];
        for (first, second) in pairs {
            let first_dir = ensure_bot_workspace_dir(&data_dir, first).expect("first dir");
            fs::write(first_dir.join("same.txt"), first).expect("first write");
            let second_dir = ensure_bot_workspace_dir(&data_dir, second).expect("second dir");
            assert_ne!(
                fs::canonicalize(&first_dir).expect("canon first"),
                fs::canonicalize(&second_dir).expect("canon second"),
                "{first} and {second} must not share a workspace"
            );
            assert!(!second_dir.join("same.txt").exists());
            fs::write(second_dir.join("same.txt"), second).expect("second write");
            assert_eq!(
                fs::read_to_string(first_dir.join("same.txt")).expect("first read"),
                first
            );
            assert_eq!(
                ensure_bot_workspace_dir(&data_dir, first).expect("first again"),
                first_dir
            );
            assert_eq!(
                ensure_bot_workspace_dir(&data_dir, second).expect("second again"),
                second_dir
            );
            assert_eq!(
                fs::canonicalize(planned_bot_workspace_dir(&data_dir, first)).expect("plan"),
                first_dir
            );
            assert_eq!(
                fs::canonicalize(planned_bot_workspace_dir(&data_dir, second)).expect("plan"),
                second_dir
            );
            fs::remove_dir_all(&first_dir).expect("clean first");
            assert_eq!(
                fs::read_to_string(second_dir.join("same.txt")).expect("second survives"),
                second
            );
        }
        let room_a = ensure_room_workspace_dir(&data_dir, "Room-X").expect("room a");
        let room_b = ensure_room_workspace_dir(&data_dir, "room-x").expect("room b");
        assert_ne!(room_a, room_b);
        assert_eq!(
            fs::canonicalize(planned_room_workspace_dir(&data_dir, Some("room-x")))
                .expect("room plan"),
            room_b
        );
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn legacy_workspace_without_owner_record_is_kept_by_its_first_claimer() {
        let (base, data_dir) = claim_fixture("legacy");
        let legacy = sibling_workspace_root(&data_dir)
            .join("bots")
            .join("bot-legacy");
        create_secure_dir(&sibling_workspace_root(&data_dir)).expect("root");
        create_secure_dir(legacy.parent().expect("kind")).expect("kind");
        create_secure_dir(&legacy).expect("legacy");
        fs::write(legacy.join("uncommitted.txt"), "keep").expect("legacy file");
        assert_eq!(planned_bot_workspace_dir(&data_dir, "bot-legacy"), legacy);
        let dir = ensure_bot_workspace_dir(&data_dir, "bot-legacy").expect("claim");
        assert_eq!(dir, fs::canonicalize(&legacy).expect("canon legacy"));
        assert_eq!(
            fs::read_to_string(dir.join("uncommitted.txt")).expect("kept"),
            "keep"
        );
        let _ = fs::remove_dir_all(&base);
    }

    #[cfg(unix)]
    #[test]
    fn symlinked_owner_record_fails_closed() {
        let (base, data_dir) = claim_fixture("symlink");
        let kind_dir = sibling_workspace_root(&data_dir).join("bots");
        create_secure_dir(&sibling_workspace_root(&data_dir)).expect("root");
        create_secure_dir(&kind_dir).expect("kind");
        let decoy = base.join("decoy");
        fs::write(&decoy, "bot-sym").expect("decoy");
        std::os::unix::fs::symlink(&decoy, workspace_claim_path(&kind_dir, "bot-sym"))
            .expect("symlink");
        let err = ensure_bot_workspace_dir(&data_dir, "bot-sym").expect_err("fail closed");
        assert_eq!(err.kind(), std::io::ErrorKind::PermissionDenied);
        assert!(!kind_dir.join("bot-sym").exists());
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn concurrent_claims_for_colliding_ids_never_share_a_workspace() {
        let (base, data_dir) = claim_fixture("race");
        let spoof = sanitize_workspace_segment("race one", "default");
        let ids: Vec<String> = vec![
            "Race-Twin".into(),
            "race-twin".into(),
            "RACE-TWIN".into(),
            "race one".into(),
            spoof,
        ];
        let handles: Vec<_> = ids
            .iter()
            .cloned()
            .flat_map(|id| {
                let data_dir = data_dir.clone();
                (0..4).map(move |_| {
                    let data_dir = data_dir.clone();
                    let id = id.clone();
                    std::thread::spawn(move || {
                        let dir = ensure_bot_workspace_dir(&data_dir, &id).expect("claim");
                        (id, fs::canonicalize(dir).expect("canon"))
                    })
                })
            })
            .collect();
        let mut by_id: HashMap<String, HashSet<PathBuf>> = HashMap::new();
        for handle in handles {
            let (id, dir) = handle.join().expect("join");
            by_id.entry(id).or_default().insert(dir);
        }
        let mut seen = HashSet::new();
        for id in &ids {
            let dirs = by_id.get(id).expect("claimed");
            assert_eq!(dirs.len(), 1, "{id} must resolve to one stable workspace");
            let dir = dirs.iter().next().expect("dir").clone();
            assert!(seen.insert(dir.clone()), "{id} shares {}", dir.display());
            assert_eq!(
                fs::canonicalize(planned_bot_workspace_dir(&data_dir, id)).expect("plan"),
                dir
            );
        }
        let _ = fs::remove_dir_all(&base);
    }

    #[tokio::test]
    async fn colliding_ids_hold_independent_write_leases() {
        let (base, data_dir) = claim_fixture("lease");
        let a = ensure_bot_workspace_dir(&data_dir, "Lease-Twin").expect("a");
        let b = ensure_bot_workspace_dir(&data_dir, "lease-twin").expect("b");
        let _held = acquire_workspace_write_lease(&a).await;
        let other = tokio::time::timeout(
            std::time::Duration::from_secs(2),
            acquire_workspace_write_lease(&b),
        )
        .await;
        assert!(other.is_ok(), "a sibling bot workspace lease must not wait");
        let same = tokio::time::timeout(
            std::time::Duration::from_millis(50),
            acquire_workspace_write_lease(&a),
        )
        .await;
        assert!(same.is_err(), "the same workspace must stay serialized");
        let _ = fs::remove_dir_all(&base);
    }

    #[tokio::test(start_paused = true)]
    async fn workspace_write_lease_serializes_same_canonical_cwd() {
        let base =
            std::env::temp_dir().join(format!("af-ws-lease-{}", af_desk_db::write::new_uuid()));
        fs::create_dir_all(&base).expect("dir");
        let lease1 = acquire_workspace_write_lease(&base).await;
        let base_clone = base.clone();
        let acquired = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let acquired_c = Arc::clone(&acquired);
        let waiter = tokio::spawn(async move {
            let _lease2 = acquire_workspace_write_lease(&base_clone).await;
            acquired_c.store(true, std::sync::atomic::Ordering::SeqCst);
        });
        tokio::time::sleep(std::time::Duration::from_millis(30)).await;
        assert!(!acquired.load(std::sync::atomic::Ordering::SeqCst));
        drop(lease1);
        tokio::task::yield_now().await;
        waiter.await.expect("waiter");
        assert!(acquired.load(std::sync::atomic::Ordering::SeqCst));

        let lease_hold = acquire_workspace_write_lease(&base).await;
        let (cancel_tx, mut cancel_rx) = oneshot::channel::<()>();
        let waited_flag = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let waited_flag_c = Arc::clone(&waited_flag);
        let cancel_handle = tokio::spawn({
            let base_c = base.clone();
            async move {
                acquire_workspace_write_lease_cancellable(
                    &base_c,
                    Some(&mut cancel_rx),
                    Duration::from_secs(10),
                    || waited_flag_c.store(true, std::sync::atomic::Ordering::SeqCst),
                )
                .await
            }
        });
        tokio::time::sleep(Duration::from_millis(25)).await;
        assert!(waited_flag.load(std::sync::atomic::Ordering::SeqCst));
        let _ = cancel_tx.send(());
        assert!(matches!(
            cancel_handle.await.expect("cancel task"),
            LeaseAcquireOutcome::Cancelled
        ));

        let timeout_outcome = acquire_workspace_write_lease_cancellable(
            &base,
            None,
            Duration::from_millis(25),
            || {},
        )
        .await;
        assert!(matches!(timeout_outcome, LeaseAcquireOutcome::TimedOut));

        let states = Arc::new(Mutex::new(Vec::new()));
        let states_c = Arc::clone(&states);
        let pause = LeaseLimitPause::while_owner_asks_user(&base);
        let (state_cancel_tx, mut state_cancel_rx) = oneshot::channel::<()>();
        let state_handle = tokio::spawn({
            let base_c = base.clone();
            async move {
                acquire_workspace_write_lease_with_state(
                    &base_c,
                    Some(&mut state_cancel_rx),
                    Duration::from_millis(500),
                    Some(Duration::from_millis(35)),
                    |u| states_c.lock().expect("states").push(u),
                )
                .await
            }
        });
        tokio::time::sleep(Duration::from_millis(600)).await;
        {
            let recorded = states.lock().expect("states");
            assert_eq!(
                recorded[0],
                WorkspaceWaitUpdate {
                    state: WorkspaceWaitState::WaitingApproval,
                    heartbeat: false
                }
            );
            assert!(
                recorded
                    .iter()
                    .skip(1)
                    .any(|u| u.state == WorkspaceWaitState::WaitingApproval && u.heartbeat)
            );
        }
        assert!(!state_handle.is_finished());
        drop(pause);
        tokio::time::sleep(Duration::from_millis(20)).await;
        {
            let recorded = states.lock().expect("states");
            assert!(recorded.iter().any(|u| {
                *u == WorkspaceWaitUpdate {
                    state: WorkspaceWaitState::Busy,
                    heartbeat: false,
                }
            }));
        }
        let _ = state_cancel_tx.send(());
        assert!(matches!(
            state_handle.await.expect("state task"),
            LeaseAcquireOutcome::Cancelled
        ));
        drop(lease_hold);

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn staged_readonly_attachments_copies_outside_data_dir_with_0500_0400_and_cleans_on_drop() {
        let base =
            std::env::temp_dir().join(format!("af-stage-ro-{}", af_desk_db::write::new_uuid()));
        let data_dir = base.join("data");
        let att_dir = data_dir.join("chat-attachments/bots/b1/conv-b1");
        fs::create_dir_all(&att_dir).expect("att dir");
        let extra_dir2 = data_dir.join("chat-attachments/bots/b1/conv-b2");
        fs::create_dir_all(&extra_dir2).expect("extra dir 2");
        let png_path = att_dir.join("shot.png");
        let extra_path = att_dir.join("prior.txt");
        let colliding_extra = extra_dir2.join("prior.txt");
        fs::write(&png_path, b"\x89PNG\r\n\x1a\n1234").expect("write png");
        fs::write(&extra_path, b"prior context").expect("write prior");
        fs::write(&colliding_extra, b"prior context 2").expect("write colliding prior");

        let saved = SavedChatAttachment {
            id: "att-1".to_string(),
            name: "shot.png".to_string(),
            mime_type: "image/png".to_string(),
            size_bytes: 12,
            path: png_path.clone(),
            is_image: true,
            image_number: Some(1),
        };
        let staged = StagedReadOnlyAttachments::stage_for_turn(
            &[saved],
            &[att_dir.clone(), extra_dir2.clone()],
        )
        .expect("stage")
        .expect("some staged");
        let staged_dir = staged.readable_dirs()[0].clone();
        let staged_png = staged.attachments()[0].path.clone();
        let canon_data = fs::canonicalize(&data_dir).expect("canon data");
        assert!(!staged_dir.starts_with(&canon_data));
        assert!(staged_png.starts_with(&staged_dir));
        assert!(staged_dir.join("00_shot.png").exists());
        assert!(staged_dir.join("01_prior.txt").exists());
        assert!(staged_dir.join("02_prior.txt").exists());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let dir_mode = fs::metadata(&staged_dir)
                .expect("dir meta")
                .permissions()
                .mode()
                & 0o777;
            let file_mode = fs::metadata(&staged_png)
                .expect("file meta")
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(dir_mode, 0o500);
            assert_eq!(file_mode, 0o400);
        }
        drop(staged);
        assert!(!staged_dir.exists());
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn staged_readonly_attachments_prioritizes_newest_mtime_when_capped() {
        let base = std::env::temp_dir().join(format!(
            "afdesk-ws-mtime-test-{}",
            af_desk_db::write::new_uuid()
        ));
        let room_att_dir = base.join("room-att");
        fs::create_dir_all(&room_att_dir).expect("create room att dir");
        let epoch_base = std::time::UNIX_EPOCH + Duration::from_secs(1_700_000_000);
        for idx in 0..20u64 {
            let name = format!("file-{idx:02}.txt");
            let path = room_att_dir.join(&name);
            let file = fs::File::create(&path).expect("create file");
            fs::write(&path, format!("content-{idx}")).expect("write file");
            let mtime = epoch_base + Duration::from_secs(idx * 60);
            file.set_modified(mtime).expect("set mtime");
        }

        let staged = StagedReadOnlyAttachments::stage_for_turn(&[], &[room_att_dir])
            .expect("stage")
            .expect("some staged");
        let staged_dir = staged.readable_dirs()[0].clone();
        let names: Vec<String> = fs::read_dir(&staged_dir)
            .expect("read staged dir")
            .flatten()
            .filter_map(|e| e.file_name().into_string().ok())
            .collect();
        assert_eq!(names.len(), MAX_STAGED_RO_ATTACHMENT_FILES);
        for newest in 4..20u64 {
            let suffix = format!("_file-{newest:02}.txt");
            assert!(
                names.iter().any(|n| n.ends_with(&suffix)),
                "expected newest {suffix} in {names:?}"
            );
        }
        for oldest in 0..4u64 {
            let suffix = format!("_file-{oldest:02}.txt");
            assert!(
                !names.iter().any(|n| n.ends_with(&suffix)),
                "expected oldest {suffix} excluded from {names:?}"
            );
        }
        drop(staged);
        let _ = fs::remove_dir_all(&base);
    }

    #[cfg(unix)]
    #[test]
    fn create_secure_dir_rejects_group_or_world_accessible_existing_dir() {
        use std::os::unix::fs::PermissionsExt;

        let base = std::env::temp_dir().join(format!(
            "afdesk-ws-perm-test-{}",
            af_desk_db::write::new_uuid()
        ));
        fs::create_dir_all(&base).expect("create base");
        fs::set_permissions(&base, fs::Permissions::from_mode(0o755)).expect("chmod 755");
        let err = create_secure_dir(&base).expect_err("0755 dir must fail closed");
        assert_eq!(err.kind(), std::io::ErrorKind::PermissionDenied);

        fs::set_permissions(&base, fs::Permissions::from_mode(0o700)).expect("chmod 700");
        create_secure_dir(&base).expect("0700 owned dir must pass");

        let _ = fs::remove_dir_all(&base);
    }

    #[cfg(unix)]
    #[test]
    fn create_secure_dir_creates_nested_dirs_atomically_with_0700_under_concurrency() {
        use std::os::unix::fs::PermissionsExt;

        let base = std::env::temp_dir().join(format!(
            "afdesk-ws-atomic-0700-{}",
            af_desk_db::write::new_uuid()
        ));
        let nested_parent = base.join("parent");
        let nested_leaf = nested_parent.join("leaf");

        let mut handles = Vec::new();
        for _ in 0..8 {
            let target = nested_leaf.clone();
            handles.push(std::thread::spawn(move || create_secure_dir(&target)));
        }
        for handle in handles {
            handle
                .join()
                .expect("thread join")
                .expect("create_secure_dir");
        }

        for dir in [&base, &nested_parent, &nested_leaf] {
            let meta = fs::symlink_metadata(dir).expect("symlink_metadata");
            assert!(meta.file_type().is_dir());
            assert_eq!(meta.permissions().mode() & 0o777, 0o700);
        }

        let _ = fs::remove_dir_all(&base);
    }

    #[tokio::test]
    async fn workspace_write_lease_normalizes_git_root_and_separates_worktrees() {
        let base = std::env::temp_dir().join(format!(
            "afdesk-ws-git-root-{}",
            af_desk_db::write::new_uuid()
        ));
        let repo = base.join("repo");
        let repo_sub = repo.join("packages/sub");
        let wt1 = base.join("wt1");
        let wt1_sub = wt1.join("packages/sub");
        let wt2 = base.join("wt2");
        let plain = base.join("plain");
        let plain_sub = plain.join("sub");
        fs::create_dir_all(&repo_sub).expect("repo sub");
        fs::create_dir_all(&plain_sub).expect("plain sub");

        let run_git = |cwd: &Path, args: &[&str]| {
            let out = crate::git_env::git_std_command()
                .current_dir(cwd)
                .args(args)
                .output()
                .expect("run git");
            assert!(
                out.status.success(),
                "git {:?} failed: {}",
                args,
                String::from_utf8_lossy(&out.stderr)
            );
        };
        run_git(&repo, &["init"]);
        run_git(&repo, &["config", "user.email", "test@example.com"]);
        run_git(&repo, &["config", "user.name", "Test"]);
        fs::write(repo.join("README.md"), "root\n").expect("write root");
        fs::write(repo_sub.join("mod.txt"), "sub\n").expect("write sub");
        run_git(&repo, &["add", "."]);
        run_git(&repo, &["commit", "-m", "init"]);
        run_git(
            &repo,
            &["worktree", "add", "-b", "wt1", wt1.to_str().expect("wt1")],
        );
        run_git(
            &repo,
            &["worktree", "add", "-b", "wt2", wt2.to_str().expect("wt2")],
        );

        #[cfg(unix)]
        let link_sub = base.join("link-to-sub");
        #[cfg(unix)]
        std::os::unix::fs::symlink(&repo_sub, &link_sub).expect("symlink sub");

        let key_repo = canonical_workspace_lease_key(&repo);
        let key_repo_sub = canonical_workspace_lease_key(&repo_sub);
        let key_wt1 = canonical_workspace_lease_key(&wt1);
        let key_wt1_sub = canonical_workspace_lease_key(&wt1_sub);
        let key_wt2 = canonical_workspace_lease_key(&wt2);
        let key_plain = canonical_workspace_lease_key(&plain);
        let key_plain_sub = canonical_workspace_lease_key(&plain_sub);

        assert_eq!(key_repo, key_repo_sub);
        #[cfg(unix)]
        assert_eq!(key_repo, canonical_workspace_lease_key(&link_sub));
        assert_eq!(key_wt1, key_wt1_sub);
        assert_ne!(key_repo, key_wt1);
        assert_ne!(key_repo, key_wt2);
        assert_ne!(key_wt1, key_wt2);
        assert_ne!(key_plain, key_plain_sub);

        let repo_lease = acquire_workspace_write_lease(&repo).await;
        let wt1_outcome = acquire_workspace_write_lease_cancellable(
            &wt1_sub,
            None,
            Duration::from_millis(50),
            || {},
        )
        .await;
        assert!(matches!(wt1_outcome, LeaseAcquireOutcome::Acquired(_)));

        let sub_acquired = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let sub_acquired_c = Arc::clone(&sub_acquired);
        let repo_sub_c = repo_sub.clone();
        let sub_waiter = tokio::spawn(async move {
            let _lease = acquire_workspace_write_lease(&repo_sub_c).await;
            sub_acquired_c.store(true, std::sync::atomic::Ordering::SeqCst);
        });
        tokio::time::sleep(Duration::from_millis(40)).await;
        assert!(!sub_acquired.load(std::sync::atomic::Ordering::SeqCst));
        drop(repo_lease);
        sub_waiter.await.expect("sub waiter");
        assert!(sub_acquired.load(std::sync::atomic::Ordering::SeqCst));

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn canonical_workspace_lease_key_handles_git_marker_edge_cases() {
        let base = std::env::temp_dir().join(format!(
            "afdesk-ws-marker-edge-{}",
            af_desk_db::write::new_uuid()
        ));

        let empty_git_dir_repo = base.join("empty-git-dir");
        let empty_git_dir_sub = empty_git_dir_repo.join("sub");
        fs::create_dir_all(empty_git_dir_repo.join(".git")).expect("empty .git dir");
        fs::create_dir_all(&empty_git_dir_sub).expect("sub");
        assert_eq!(
            canonical_workspace_lease_key(&empty_git_dir_sub),
            fs::canonicalize(&empty_git_dir_sub).unwrap()
        );

        let non_gitdir_file_repo = base.join("non-gitdir-file");
        let non_gitdir_file_sub = non_gitdir_file_repo.join("sub");
        fs::create_dir_all(&non_gitdir_file_sub).expect("sub");
        fs::write(non_gitdir_file_repo.join(".git"), "not a gitdir pointer\n")
            .expect("non-gitdir .git file");
        assert_eq!(
            canonical_workspace_lease_key(&non_gitdir_file_sub),
            fs::canonicalize(&non_gitdir_file_sub).unwrap()
        );

        let empty_gitdir_target_repo = base.join("empty-gitdir-target");
        let empty_gitdir_target_sub = empty_gitdir_target_repo.join("sub");
        fs::create_dir_all(&empty_gitdir_target_sub).expect("sub");
        fs::write(empty_gitdir_target_repo.join(".git"), "gitdir:   \n")
            .expect("empty gitdir target");
        assert_eq!(
            canonical_workspace_lease_key(&empty_gitdir_target_sub),
            fs::canonicalize(&empty_gitdir_target_sub).unwrap()
        );

        let oversized_gitdir_repo = base.join("oversized-gitdir");
        let oversized_gitdir_sub = oversized_gitdir_repo.join("sub");
        fs::create_dir_all(&oversized_gitdir_sub).expect("sub");
        let mut oversized = b"gitdir: /tmp/target\n".to_vec();
        oversized.resize(9000, b'a');
        fs::write(oversized_gitdir_repo.join(".git"), oversized).expect("oversized .git");
        assert_eq!(
            canonical_workspace_lease_key(&oversized_gitdir_sub),
            fs::canonicalize(&oversized_gitdir_sub).unwrap()
        );

        let cwd_repo_root = canonical_workspace_lease_key(Path::new("."));
        assert!(has_git_worktree_marker(&cwd_repo_root));
        assert_eq!(
            canonical_workspace_lease_key(Path::new("missing/sub")),
            PathBuf::from("missing/sub")
        );

        let _ = fs::remove_dir_all(&base);
    }

    fn kind_fixture(name: &str) -> PathBuf {
        let base = std::env::temp_dir().join(format!(
            "af-cwd-kind-{name}-{}",
            af_desk_db::write::new_uuid()
        ));
        fs::create_dir_all(&base).expect("fixture root");
        fs::canonicalize(&base).expect("canonical fixture root")
    }

    #[test]
    fn classify_bot_cwd_marks_git_directories_and_gitdir_files_as_repo_tree() {
        let base = kind_fixture("repo");
        let unknown = BotCwdProvenance::Unknown;

        let git_dir_repo = base.join("git-dir");
        let git_dir_sub = git_dir_repo.join("src/deep");
        fs::create_dir_all(git_dir_repo.join(".git/objects")).expect(".git dir");
        fs::create_dir_all(&git_dir_sub).expect("sub");
        assert_eq!(
            classify_bot_cwd(&git_dir_repo, &unknown),
            BotCwdKind::RepoTree
        );
        assert_eq!(
            classify_bot_cwd(&git_dir_sub, &unknown),
            BotCwdKind::RepoTree
        );

        let head_only = base.join("head-only/sub");
        fs::create_dir_all(base.join("head-only/.git")).expect(".git dir");
        fs::write(base.join("head-only/.git/HEAD"), "ref: refs/heads/main\n").expect("HEAD");
        fs::create_dir_all(&head_only).expect("sub");
        assert_eq!(classify_bot_cwd(&head_only, &unknown), BotCwdKind::RepoTree);

        let gitdir_file_repo = base.join("gitdir-file");
        let gitdir_file_sub = gitdir_file_repo.join("sub");
        fs::create_dir_all(&gitdir_file_sub).expect("sub");
        fs::write(
            gitdir_file_repo.join(".git"),
            "gitdir: /elsewhere/worktrees/x\n",
        )
        .expect(".git file");
        assert_eq!(
            classify_bot_cwd(&gitdir_file_repo, &unknown),
            BotCwdKind::RepoTree
        );
        assert_eq!(
            classify_bot_cwd(&gitdir_file_sub, &unknown),
            BotCwdKind::RepoTree
        );

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn classify_bot_cwd_closes_on_git_named_entries_that_are_not_recognised_markers() {
        let base = kind_fixture("unverified");
        let unknown = BotCwdProvenance::Unknown;

        let empty_dir = base.join("empty-dir");
        fs::create_dir_all(empty_dir.join(".git")).expect("empty .git");
        assert_eq!(
            classify_bot_cwd(&empty_dir, &unknown),
            BotCwdKind::Unverified
        );

        let other_file = base.join("other-file");
        fs::create_dir_all(&other_file).expect("dir");
        fs::write(other_file.join(".git"), "not a gitdir pointer\n").expect("other .git file");
        assert_eq!(
            classify_bot_cwd(&other_file, &unknown),
            BotCwdKind::Unverified
        );

        let oversized = base.join("oversized");
        fs::create_dir_all(&oversized).expect("dir");
        let mut body = b"gitdir: /tmp/target\n".to_vec();
        body.resize(9000, b'a');
        fs::write(oversized.join(".git"), body).expect("oversized .git");
        assert_eq!(
            classify_bot_cwd(&oversized, &unknown),
            BotCwdKind::Unverified
        );

        let regular_file = base.join("regular-file");
        fs::write(&regular_file, "x").expect("regular file");
        assert_eq!(
            classify_bot_cwd(&regular_file, &unknown),
            BotCwdKind::Unverified,
            "a metadata error other than not-found must not read as isolated"
        );

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn classify_bot_cwd_checks_agent_flow_only_in_the_cwd_itself() {
        let base = kind_fixture("agent-flow");
        let unknown = BotCwdProvenance::Unknown;

        let managed = base.join("managed");
        fs::create_dir_all(managed.join(".agent-flow")).expect(".agent-flow");
        assert_eq!(classify_bot_cwd(&managed, &unknown), BotCwdKind::RepoTree);

        let child = managed.join("child");
        fs::create_dir_all(&child).expect("child");
        assert_eq!(classify_cwd_markers(&child), BotCwdKind::Isolated);
        assert_eq!(classify_bot_cwd(&child, &unknown), BotCwdKind::Unverified);

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn classify_bot_cwd_requires_assigned_isolated_provenance_and_blocks_project_bound_non_git() {
        let base = kind_fixture("provenance");
        let data_dir = base.join("data");
        fs::create_dir_all(&data_dir).expect("data dir");

        let plain_project = base.join("notes-project");
        let plain_sub = plain_project.join("drafts");
        fs::create_dir_all(&plain_sub).expect("plain project sub");
        assert_eq!(
            classify_cwd_markers(&plain_project),
            BotCwdKind::Isolated,
            "precondition failed: the temp dir sits inside a git work tree or carries .agent-flow; run with TMPDIR outside any repository"
        );

        assert_eq!(
            classify_bot_cwd(&plain_project, &BotCwdProvenance::ProjectBound),
            BotCwdKind::Unverified
        );
        assert_eq!(
            classify_bot_cwd(&plain_sub, &BotCwdProvenance::ProjectBound),
            BotCwdKind::Unverified
        );
        assert_eq!(
            classify_executed_cwd(&plain_project, &BotCwdProvenance::ProjectBound),
            BotCwdKind::Unverified
        );
        assert_eq!(
            classify_executed_cwd(&plain_sub, &BotCwdProvenance::ProjectBound),
            BotCwdKind::Unverified
        );
        assert_eq!(
            classify_bot_cwd(&plain_project, &BotCwdProvenance::Unknown),
            BotCwdKind::Unverified
        );

        let bot_planned = planned_bot_workspace_dir(&data_dir, "bot-1");
        let bot_prov = BotCwdProvenance::isolated_bot(&data_dir, "bot-1");
        assert_eq!(
            classify_bot_cwd(&bot_planned, &bot_prov),
            BotCwdKind::Isolated
        );
        assert_eq!(
            classify_executed_cwd(&bot_planned, &bot_prov),
            BotCwdKind::Unverified
        );

        let bot_real = ensure_bot_workspace_dir(&data_dir, "bot-1").expect("bot dir");
        assert_eq!(
            classify_executed_cwd(&bot_real, &bot_prov),
            BotCwdKind::Isolated
        );
        assert_eq!(
            classify_executed_cwd(
                &bot_real,
                &BotCwdProvenance::isolated_bot(&data_dir, "bot-2")
            ),
            BotCwdKind::Unverified
        );
        assert_eq!(
            classify_executed_cwd(&bot_real, &BotCwdProvenance::ProjectBound),
            BotCwdKind::Unverified
        );
        let bot_sub = bot_real.join("sub");
        fs::create_dir_all(&bot_sub).expect("bot sub");
        assert_eq!(
            classify_executed_cwd(&bot_sub, &bot_prov),
            BotCwdKind::Unverified
        );

        let room_real = ensure_room_workspace_dir(&data_dir, "room-1").expect("room dir");
        assert_eq!(
            classify_executed_cwd(
                &room_real,
                &BotCwdProvenance::isolated_room(&data_dir, "room-1")
            ),
            BotCwdKind::Isolated
        );
        assert_eq!(
            classify_executed_cwd(
                &room_real,
                &BotCwdProvenance::isolated_room(&data_dir, "room-2")
            ),
            BotCwdKind::Unverified
        );

        let scratch_real =
            ensure_scratch_session_workspace_dir(&data_dir, "sess-1").expect("scratch dir");
        assert_eq!(
            classify_executed_cwd(
                &scratch_real,
                &BotCwdProvenance::isolated_scratch_session(&data_dir, "sess-1")
            ),
            BotCwdKind::Isolated
        );

        assert_eq!(
            narrow_bot_cwd_kind(BotCwdKind::RepoTree, BotCwdKind::Isolated),
            BotCwdKind::RepoTree
        );
        assert_eq!(
            narrow_bot_cwd_kind(BotCwdKind::Unverified, BotCwdKind::Isolated),
            BotCwdKind::Unverified
        );
        assert_eq!(
            narrow_bot_cwd_kind(BotCwdKind::Isolated, BotCwdKind::Unverified),
            BotCwdKind::Unverified
        );

        let _ = fs::remove_dir_all(sibling_workspace_root(&data_dir));
        let _ = fs::remove_dir_all(&base);
    }

    #[cfg(unix)]
    #[test]
    fn classify_bot_cwd_follows_a_missing_leaf_under_a_symlinked_repository_subdirectory() {
        let base = kind_fixture("missing-leaf");
        let repo = base.join("repo");
        fs::create_dir_all(repo.join(".git/objects")).expect("repo");
        fs::create_dir_all(repo.join("sub")).expect("sub");
        let outside = base.join("outside");
        fs::create_dir_all(&outside).expect("outside");
        std::os::unix::fs::symlink(repo.join("sub"), outside.join("link")).expect("symlink");
        assert_eq!(
            classify_bot_cwd(
                &outside.join("link/not-created-yet"),
                &BotCwdProvenance::Unknown
            ),
            BotCwdKind::RepoTree
        );
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn classify_bot_cwd_closes_when_only_the_agent_flow_probe_errors() {
        let base = kind_fixture("agent-flow-probe-errors");
        let plain = base.join("plain");
        fs::create_dir_all(&plain).unwrap();
        let agent_flow_probe_errors = |dir: &Path, name: &str| match name {
            AGENT_FLOW_ENTRY_NAME => EntryProbe::Unreadable,
            _ => probe_entry(dir, name),
        };
        assert_eq!(
            classify_cwd_path_with(&plain, agent_flow_probe_errors),
            BotCwdKind::Unverified
        );
    }

    #[test]
    fn classify_bot_cwd_closes_when_only_an_ancestor_git_probe_errors() {
        let base = kind_fixture("probe-errors");
        let plain = base.join("plain");
        fs::create_dir_all(&plain).unwrap();
        let git_probe_errors = |dir: &Path, name: &str| match name {
            GIT_ENTRY_NAME => EntryProbe::Unreadable,
            _ => probe_entry(dir, name),
        };
        assert_eq!(
            classify_cwd_path_with(&plain, git_probe_errors),
            BotCwdKind::Unverified
        );
        assert_eq!(classify_cwd_path(&plain), BotCwdKind::Isolated);
    }

    #[test]
    fn classify_executed_cwd_closes_on_missing_or_non_directory_cwd() {
        let base = kind_fixture("executed");
        let data_dir = base.join("data");
        fs::create_dir_all(&data_dir).expect("data dir");
        let bot_dir = ensure_bot_workspace_dir(&data_dir, "bot-exec").expect("bot dir");
        let prov = BotCwdProvenance::isolated_bot(&data_dir, "bot-exec");
        assert_eq!(
            classify_bot_cwd(&bot_dir, &prov),
            BotCwdKind::Isolated,
            "precondition failed: the temp dir sits inside a git work tree or carries .agent-flow; run with TMPDIR outside any repository"
        );
        assert_eq!(classify_executed_cwd(&bot_dir, &prov), BotCwdKind::Isolated);
        fs::remove_dir_all(&bot_dir).expect("remove bot dir");
        assert_eq!(
            classify_executed_cwd(&bot_dir, &prov),
            BotCwdKind::Unverified
        );
        let file = base.join("file");
        fs::write(&file, "x").expect("file");
        assert_eq!(classify_executed_cwd(&file, &prov), BotCwdKind::Unverified);
        let _ = fs::remove_dir_all(sibling_workspace_root(&data_dir));
        let _ = fs::remove_dir_all(&base);
    }

    #[cfg(unix)]
    #[test]
    fn classify_bot_cwd_follows_symlinked_cwd_into_a_repository_and_rejects_symlink_swaps() {
        let base = kind_fixture("symlink");
        let data_dir = base.join("data");
        fs::create_dir_all(&data_dir).expect("data dir");

        let repo = base.join("repo");
        fs::create_dir_all(repo.join(".git/objects")).expect(".git");
        fs::create_dir_all(repo.join("src")).expect("src");
        let plain = base.join("plain");
        fs::create_dir_all(&plain).expect("plain");

        let into_repo = plain.join("link-to-repo-src");
        std::os::unix::fs::symlink(repo.join("src"), &into_repo).expect("link into repo");
        assert_eq!(
            classify_bot_cwd(&into_repo, &BotCwdProvenance::ProjectBound),
            BotCwdKind::RepoTree
        );

        let into_plain = repo.join("link-to-plain");
        std::os::unix::fs::symlink(&plain, &into_plain).expect("link out of repo");
        assert_eq!(
            classify_bot_cwd(&into_plain, &BotCwdProvenance::ProjectBound),
            BotCwdKind::RepoTree,
            "the literal path still sits inside the repository"
        );

        let plain_link = base.join("plain-link");
        std::os::unix::fs::symlink(&plain, &plain_link).expect("plain link");
        assert_eq!(
            classify_bot_cwd(&plain_link, &BotCwdProvenance::ProjectBound),
            BotCwdKind::Unverified
        );

        let bot_dir = ensure_bot_workspace_dir(&data_dir, "bot-swap").expect("bot dir");
        let bot_prov = BotCwdProvenance::isolated_bot(&data_dir, "bot-swap");
        let alias_to_bot = base.join("alias-to-bot");
        std::os::unix::fs::symlink(&bot_dir, &alias_to_bot).expect("alias to bot");
        assert_eq!(
            classify_bot_cwd(&alias_to_bot, &bot_prov),
            BotCwdKind::Unverified
        );
        assert_eq!(
            classify_executed_cwd(&alias_to_bot, &bot_prov),
            BotCwdKind::Unverified
        );

        fs::remove_dir_all(&bot_dir).expect("remove bot dir");
        std::os::unix::fs::symlink(&plain, &bot_dir).expect("swap bot dir to non-git project");
        assert_eq!(
            classify_bot_cwd(&bot_dir, &bot_prov),
            BotCwdKind::Unverified
        );
        assert_eq!(
            classify_executed_cwd(&bot_dir, &bot_prov),
            BotCwdKind::Unverified
        );

        let _ = fs::remove_dir_all(sibling_workspace_root(&data_dir));
        let _ = fs::remove_dir_all(&base);
    }

    #[cfg(unix)]
    #[test]
    fn classify_rejects_missing_owner_insecure_precheck_and_path_aliases() {
        use std::os::unix::fs::PermissionsExt;

        let base = kind_fixture("hardening");
        let data_dir = base.join("data");
        fs::create_dir_all(&data_dir).expect("data dir");

        let bot_dir = ensure_bot_workspace_dir(&data_dir, "bot-hard").expect("bot dir");
        let bot_prov = BotCwdProvenance::isolated_bot(&data_dir, "bot-hard");
        assert_eq!(classify_bot_cwd(&bot_dir, &bot_prov), BotCwdKind::Isolated);
        assert_eq!(
            classify_executed_cwd(&bot_dir, &bot_prov),
            BotCwdKind::Isolated
        );

        let kinds_dir = bot_dir.parent().expect("bots dir");
        let owner_file = kinds_dir.join("bot-hard.owner");
        let owner_bytes = fs::read(&owner_file).expect("read owner");
        fs::remove_file(&owner_file).expect("remove owner");
        assert_eq!(
            classify_executed_cwd(&bot_dir, &bot_prov),
            BotCwdKind::Unverified
        );
        fs::write(&owner_file, "corrupt").expect("corrupt owner");
        assert_eq!(
            classify_bot_cwd(&bot_dir, &bot_prov),
            BotCwdKind::Unverified
        );
        assert_eq!(
            classify_executed_cwd(&bot_dir, &bot_prov),
            BotCwdKind::Unverified
        );
        fs::write(&owner_file, &owner_bytes).expect("restore owner");
        fs::set_permissions(&owner_file, fs::Permissions::from_mode(0o600)).expect("chmod owner");
        assert_eq!(
            classify_executed_cwd(&bot_dir, &bot_prov),
            BotCwdKind::Isolated
        );

        fs::set_permissions(&bot_dir, fs::Permissions::from_mode(0o755)).expect("chmod 0755");
        assert_eq!(
            classify_bot_cwd(&bot_dir, &bot_prov),
            BotCwdKind::Unverified
        );
        assert_eq!(
            classify_executed_cwd(&bot_dir, &bot_prov),
            BotCwdKind::Unverified
        );
        fs::set_permissions(&bot_dir, fs::Permissions::from_mode(0o700)).expect("chmod 0700");

        let plain = base.join("plain");
        fs::create_dir_all(&plain).expect("plain");
        let bot_link_dir = ensure_bot_workspace_dir(&data_dir, "bot-link").expect("bot-link dir");
        let bot_link_prov = BotCwdProvenance::isolated_bot(&data_dir, "bot-link");
        fs::remove_dir_all(&bot_link_dir).expect("remove bot-link dir");
        std::os::unix::fs::symlink(&plain, &bot_link_dir).expect("symlink bot-link");
        let trailing_slash = PathBuf::from(format!("{}/", bot_link_dir.display()));
        let trailing_dot = bot_link_dir.join(".");
        assert_eq!(
            classify_bot_cwd(&trailing_slash, &bot_link_prov),
            BotCwdKind::Unverified
        );
        assert_eq!(
            classify_executed_cwd(&trailing_slash, &bot_link_prov),
            BotCwdKind::Unverified
        );
        assert_eq!(
            classify_bot_cwd(&trailing_dot, &bot_link_prov),
            BotCwdKind::Unverified
        );
        assert_eq!(
            classify_executed_cwd(&trailing_dot, &bot_link_prov),
            BotCwdKind::Unverified
        );

        let parent_alias = base.join("bots-alias");
        std::os::unix::fs::symlink(kinds_dir, &parent_alias).expect("symlink parent");
        let via_parent_alias = parent_alias.join("bot-hard");
        assert_eq!(
            classify_bot_cwd(&via_parent_alias, &bot_prov),
            BotCwdKind::Unverified
        );
        assert_eq!(
            classify_executed_cwd(&via_parent_alias, &bot_prov),
            BotCwdKind::Unverified
        );

        let root_dir = kinds_dir.parent().expect("root dir");
        let root_alias = base.join("root-alias");
        std::os::unix::fs::symlink(root_dir, &root_alias).expect("symlink root");
        let via_root_alias = root_alias.join("bots").join("bot-hard");
        assert_eq!(
            classify_bot_cwd(&via_root_alias, &bot_prov),
            BotCwdKind::Unverified
        );
        assert_eq!(
            classify_executed_cwd(&via_root_alias, &bot_prov),
            BotCwdKind::Unverified
        );

        let dotdot = kinds_dir.join("bot-link").join("..").join("bot-hard");
        assert_eq!(classify_bot_cwd(&dotdot, &bot_prov), BotCwdKind::Unverified);
        assert_eq!(
            classify_executed_cwd(&dotdot, &bot_prov),
            BotCwdKind::Unverified
        );

        let _ = fs::remove_dir_all(sibling_workspace_root(&data_dir));
        let _ = fs::remove_dir_all(&base);
    }

    #[cfg(unix)]
    #[test]
    fn verify_isolated_cwd_rejects_ancestor_symlink_alias_above_root() {
        use std::os::unix::fs::symlink;

        let base =
            std::env::temp_dir().join(format!("af-iso-anc-{}", af_desk_db::write::new_uuid()));
        let host = base.join("host");
        let data_dir = host.join("data");
        fs::create_dir_all(&data_dir).expect("create data_dir");
        let bot_dir = ensure_bot_workspace_dir(&data_dir, "bot-anc").expect("bot-anc dir");
        let bot_prov = BotCwdProvenance::isolated_bot(&data_dir, "bot-anc");
        assert_eq!(
            classify_executed_cwd(&bot_dir, &bot_prov),
            BotCwdKind::Isolated
        );

        let root_dir = sibling_workspace_root(&data_dir);
        let root_name = root_dir.file_name().expect("root name");
        let ancestor_alias = base.join("ancestor-alias");
        symlink(&host, &ancestor_alias).expect("symlink ancestor");
        let via_ancestor_alias = ancestor_alias.join(root_name).join("bots").join("bot-anc");
        assert_eq!(
            classify_bot_cwd(&via_ancestor_alias, &bot_prov),
            BotCwdKind::Unverified
        );
        assert_eq!(
            classify_executed_cwd(&via_ancestor_alias, &bot_prov),
            BotCwdKind::Unverified
        );

        let _ = fs::remove_dir_all(&root_dir);
        let _ = fs::remove_dir_all(&base);
    }
}
