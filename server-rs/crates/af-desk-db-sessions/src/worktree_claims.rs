use std::collections::HashSet;
use std::fs::{self, Metadata};
use std::io::{self, ErrorKind};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{LazyLock, Mutex, MutexGuard, PoisonError};
use std::time::UNIX_EPOCH;

use rusqlite::{Connection, OptionalExtension, params};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::SessionsDb;
use crate::session_read::get_session_on_conn;
use af_desk_db_core::DbError;
use af_desk_db_core::ct_eq_hex_64;
use af_desk_db_core::models::{
    AF_SESSION_ID_PREFIX, SessionRecord, serialize_session_record_value,
};
use af_desk_db_core::{append_event_on_conn, now_iso, with_write_tx};

pub fn normalize_worktree_path_key(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let stripped = trimmed.trim_end_matches(['/', '\\']);
    if stripped.is_empty() {
        Some("/".to_string())
    } else {
        Some(stripped.to_string())
    }
}

fn normalize_lexical_path(raw: &str) -> Option<PathBuf> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let mut out = PathBuf::new();
    for comp in Path::new(trimmed).components() {
        match comp {
            std::path::Component::Prefix(p) => out.push(p.as_os_str()),
            std::path::Component::RootDir => out.push(comp.as_os_str()),
            std::path::Component::CurDir => {}
            std::path::Component::ParentDir => {
                if !out.pop() && !out.is_absolute() {
                    out.push(comp.as_os_str());
                }
            }
            std::path::Component::Normal(seg) => out.push(seg),
        }
    }
    (!out.as_os_str().is_empty()).then_some(out)
}

pub fn resolve_existing_prefix_canonical(path: &Path) -> Option<PathBuf> {
    if let Ok(canon) = std::fs::canonicalize(path) {
        return Some(canon);
    }
    let mut tail: Vec<std::ffi::OsString> = Vec::new();
    let mut cur = path;
    loop {
        if let Ok(canon) = std::fs::canonicalize(cur) {
            let mut out = canon;
            for seg in tail.into_iter().rev() {
                out.push(seg);
            }
            return Some(out);
        }
        let name = cur.file_name()?;
        tail.push(name.to_os_string());
        cur = cur.parent()?;
    }
}

pub fn project_path_covers_cwd(base: &str, candidate: &str) -> bool {
    let (Some(lex_base), Some(lex_candidate)) = (
        normalize_lexical_path(base),
        normalize_lexical_path(candidate),
    ) else {
        return false;
    };
    if lex_candidate == lex_base || lex_candidate.starts_with(&lex_base) {
        return true;
    }
    match (
        resolve_existing_prefix_canonical(&lex_base),
        resolve_existing_prefix_canonical(&lex_candidate),
    ) {
        (Some(canon_base), Some(canon_candidate)) => {
            canon_candidate == canon_base || canon_candidate.starts_with(&canon_base)
        }
        _ => false,
    }
}

pub fn worktree_paths_match(a: &str, b: &str) -> bool {
    let (Some(ka), Some(kb)) = (
        normalize_worktree_path_key(a),
        normalize_worktree_path_key(b),
    ) else {
        return false;
    };
    if ka == kb {
        return true;
    }
    match (std::fs::canonicalize(&ka), std::fs::canonicalize(&kb)) {
        (Ok(ca), Ok(cb)) => ca == cb,
        _ => false,
    }
}

pub fn has_parent_dir_component(path: &std::path::Path) -> bool {
    path.components()
        .any(|c| matches!(c, std::path::Component::ParentDir))
}

pub fn worktree_path_covers_cwd(worktree: &str, cwd: &str) -> bool {
    if worktree_paths_match(worktree, cwd) {
        return true;
    }
    let (Some(kwt), Some(kc)) = (
        normalize_worktree_path_key(worktree),
        normalize_worktree_path_key(cwd),
    ) else {
        return false;
    };
    let cwd_path = std::path::Path::new(&kc);
    if !has_parent_dir_component(cwd_path) && cwd_path.starts_with(std::path::Path::new(&kwt)) {
        return true;
    }
    match (std::fs::canonicalize(&kwt), std::fs::canonicalize(&kc)) {
        (Ok(canon_wt), Ok(canon_cwd)) => canon_cwd.starts_with(&canon_wt),
        _ => false,
    }
}

pub fn has_open_pull_request(raw: Option<&str>) -> bool {
    raw.and_then(|raw| serde_json::from_str::<Value>(raw).ok())
        .is_some_and(|pr| {
            pr.get("state")
                .or_else(|| pr.get("prState"))
                .and_then(Value::as_str)
                .unwrap_or("open")
                .eq_ignore_ascii_case("open")
        })
}

pub const IDENTITY_KEY_PREFIX: &str = "session_worktree_identity:";
pub const FINGERPRINT_PREFIX: &str = "v2|";
const OPEN_TURN_SQL: &str = "EXISTS(SELECT 1 FROM turns WHERE turns.session_id = sessions.id \
     AND LOWER(turns.status) IN ('running', 'starting', 'queued', 'waiting'))";
const SWEEP_CLEAR_OUT_OF_SCOPE_SQL: &str = "UPDATE sessions \
     SET worktree_retire_state = 'idle' \
     WHERE worktree_retire_state = 'pending' \
       AND (worktree_origin <> 'desk_created' \
         OR archived_at IS NULL \
         OR deleted_at IS NOT NULL \
         OR worktree_removed_at IS NOT NULL \
         OR project_id IS NULL \
         OR TRIM(COALESCE(project_id, '')) = '' \
         OR TRIM(COALESCE(worktree_path, '')) = '' \
         OR TRIM(COALESCE(af_run, '')) <> '' \
         OR id GLOB 'af:*')";
pub const SWEEP_PENDING_PROBE_SQL: &str = "SELECT 1 FROM sessions \
     WHERE worktree_origin = 'desk_created' \
       AND archived_at IS NOT NULL \
       AND deleted_at IS NULL \
       AND worktree_removed_at IS NULL \
       AND worktree_retire_state = 'pending' \
     LIMIT 1";
pub const SWEEP_ADMIT_SQL: &str = "UPDATE sessions AS s \
     SET worktree_retire_state = 'pending' \
     WHERE worktree_retire_state = 'idle' \
       AND worktree_origin = 'desk_created' \
       AND archived_at IS NOT NULL \
       AND deleted_at IS NULL \
       AND worktree_removed_at IS NULL \
       AND project_id IS NOT NULL \
       AND TRIM(COALESCE(project_id, '')) <> '' \
       AND TRIM(COALESCE(worktree_path, '')) <> '' \
       AND TRIM(COALESCE(af_run, '')) = '' \
       AND id NOT GLOB 'af:*' \
       AND updated_at <= ?1 \
       AND LOWER(status) NOT IN ('running', 'queued', 'starting', 'waiting') \
       AND NOT EXISTS ( \
           SELECT 1 FROM turns AS t \
           WHERE t.session_id = s.id \
             AND LOWER(t.status) IN ('running', 'queued', 'starting', 'waiting') \
       )";
pub const SWEEP_PENDING_PAGE_SQL: &str = "SELECT id, project_id, worktree_path, updated_at, pr \
     FROM sessions \
     WHERE worktree_origin = 'desk_created' \
       AND archived_at IS NOT NULL \
       AND deleted_at IS NULL \
       AND worktree_removed_at IS NULL \
       AND worktree_retire_state = 'pending' \
       AND project_id IS NOT NULL \
       AND TRIM(COALESCE(project_id, '')) <> '' \
       AND TRIM(COALESCE(worktree_path, '')) <> '' \
       AND TRIM(COALESCE(af_run, '')) = '' \
       AND id NOT GLOB 'af:*' \
     ORDER BY updated_at ASC, id ASC \
     LIMIT ?1";

static NEXT_TOKEN: AtomicU64 = AtomicU64::new(1);
static CLAIMED: LazyLock<Mutex<Vec<ClaimedPath>>> = LazyLock::new(Mutex::default);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorktreeOrigin {
    DeskCreated,
    External,
    Unknown,
}

impl WorktreeOrigin {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::DeskCreated => "desk_created",
            Self::External => "external",
            Self::Unknown => "unknown",
        }
    }

    pub fn from_db(value: &str) -> Self {
        match value {
            "desk_created" => Self::DeskCreated,
            "external" => Self::External,
            _ => Self::Unknown,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorktreeRetireState {
    Idle,
    Pending,
    Missing,
    Replaced,
}

impl WorktreeRetireState {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Idle => "idle",
            Self::Pending => "pending",
            Self::Missing => "missing",
            Self::Replaced => "replaced",
        }
    }

    pub fn from_db(value: &str) -> Self {
        match value {
            "pending" => Self::Pending,
            "missing" => Self::Missing,
            "replaced" => Self::Replaced,
            _ => Self::Idle,
        }
    }
}

#[derive(Debug, Clone)]
pub struct CreatedWorktree {
    pub session_id: String,
    pub project_id: String,
    pub path: String,
    pub fingerprint: String,
}

#[derive(Debug, Clone, Copy)]
pub enum RetirementIntent<'a> {
    Archive,
    Ttl {
        cutoff: &'a str,
    },
    Manual {
        project_id: &'a str,
        expected_fingerprint: &'a str,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingWorktreeRetirement {
    pub session_id: String,
    pub project_id: String,
    pub worktree_path: String,
    pub updated_at: String,
    pub has_open_pr: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum ClaimIntentKind {
    Archive,
    Ttl { cutoff: String },
    Manual,
}

struct ClaimedSessionRow {
    retire_state_raw: String,
    updated_at: String,
    pr: Option<String>,
}

type PendingRetirementRow = (
    Option<String>,
    Option<String>,
    Option<String>,
    String,
    bool,
    bool,
);

type RetirementCandidateRow = (
    Option<String>,
    Option<String>,
    String,
    String,
    bool,
    bool,
    String,
    Option<String>,
    String,
    Option<String>,
    bool,
);

struct ClaimedPath {
    token: u64,
    stored: String,
    canonical: String,
}

impl ClaimedPath {
    fn covers(&self, candidate: &str) -> bool {
        covers_path(&self.stored, candidate) || covers_path(&self.canonical, candidate)
    }
}

pub struct WorktreeRetirementClaim {
    token: u64,
    intent_kind: ClaimIntentKind,
    db_worktree_path: String,
    initial_retire_state: WorktreeRetireState,
    pub origin: WorktreeOrigin,
    pub session_id: String,
    pub project_id: String,
    pub worktree_path: String,
    pub verified_fingerprint: String,
    pub recorded_identity: Option<String>,
    pub peer_ids: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WorktreePublication {
    pub branches: Vec<String>,
    pub base_branch: Option<String>,
    pub pull_requests: Vec<(String, u64)>,
}

impl WorktreeRetirementClaim {
    fn requires_desk_created(&self) -> bool {
        matches!(
            self.intent_kind,
            ClaimIntentKind::Archive | ClaimIntentKind::Ttl { .. }
        )
    }
}

impl Drop for WorktreeRetirementClaim {
    fn drop(&mut self) {
        claimed_paths().retain(|claimed| claimed.token != self.token);
    }
}

fn claimed_paths() -> MutexGuard<'static, Vec<ClaimedPath>> {
    CLAIMED.lock().unwrap_or_else(PoisonError::into_inner)
}

fn covers_path(base: &str, candidate: &str) -> bool {
    Path::new(candidate.trim()).is_absolute() && project_path_covers_cwd(base, candidate)
}

fn paths_in_use(worktree: Option<String>, removed: bool, cwd: String) -> Vec<String> {
    let worktree = worktree.filter(|path| !path.trim().is_empty());
    match worktree {
        Some(path) if removed && worktree_path_covers_cwd(&path, &cwd) => Vec::new(),
        Some(path) if !removed => vec![path, cwd],
        _ => vec![cwd],
    }
}

fn is_absence(err: &io::Error) -> bool {
    matches!(err.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory)
}

pub fn directory_key(meta: &Metadata) -> Option<String> {
    let created = meta.created().ok()?.duration_since(UNIX_EPOCH).ok()?;
    Some(format!("{}:{}", meta.ino(), created.as_nanos()))
}

fn registration_identity(worktree: &Path) -> Option<String> {
    let git_entry = worktree.join(".git");
    if !fs::symlink_metadata(&git_entry).ok()?.is_file() {
        return None;
    }
    let link = fs::read_to_string(&git_entry).ok()?;
    let unregistered = || Some(format!("unregistered:{}", link.trim()));
    let Some(target) = link.trim().strip_prefix("gitdir:") else {
        return unregistered();
    };
    let admin = match fs::canonicalize(worktree.join(target.trim())) {
        Ok(admin) => admin,
        Err(err) if is_absence(&err) => return unregistered(),
        Err(_) => return None,
    };
    let registered = match fs::read_to_string(admin.join("gitdir")) {
        Ok(registered) => registered,
        Err(err) if is_absence(&err) => return unregistered(),
        Err(_) => return None,
    };
    let actual = fs::canonicalize(&git_entry).ok()?;
    match fs::canonicalize(admin.join(registered.trim())) {
        Ok(path) if path == actual => {}
        Ok(_) => return unregistered(),
        Err(err) if is_absence(&err) => return unregistered(),
        Err(_) => return None,
    }
    let meta = fs::metadata(&admin).ok()?;
    Some(format!(
        "{}:{}:{}",
        meta.dev(),
        directory_key(&meta)?,
        admin.display()
    ))
}

pub fn is_registered_fingerprint(fp: &str) -> bool {
    let Some(rest) = fp.strip_prefix(FINGERPRINT_PREFIX) else {
        return false;
    };
    let mut parts = rest.splitn(3, '|');
    let Some(dir_key) = parts.next() else {
        return false;
    };
    let Some(dev) = parts.next() else {
        return false;
    };
    let Some(registration) = parts.next() else {
        return false;
    };
    !dir_key.is_empty()
        && !dev.is_empty()
        && !registration.is_empty()
        && !registration.starts_with("unregistered:")
}

pub fn expected_worktree_fingerprint(
    session_id: &str,
    project_id: &str,
    worktree_path: &str,
    registered_fingerprint: &str,
) -> Option<String> {
    let normalized = normalize_worktree_path_key(worktree_path)?;
    let payload = json!([session_id, project_id, normalized, registered_fingerprint]);
    let bytes = serde_json::to_vec(&payload).ok()?;
    let digest = Sha256::digest(bytes);
    Some(digest.iter().map(|b| format!("{b:02x}")).collect())
}

pub fn worktree_fingerprint(path: &Path, meta: &Metadata) -> Option<String> {
    let directory = directory_key(meta)?;
    let registration = registration_identity(path)?;
    let current = fs::symlink_metadata(path).ok()?;
    (current.dev() == meta.dev()
        && current.ino() == meta.ino()
        && directory_key(&current).as_deref() == Some(directory.as_str()))
    .then(|| {
        format!(
            "{FINGERPRINT_PREFIX}{directory}|{}|{registration}",
            meta.dev()
        )
    })
}

pub fn holds_other_directory(path: &str, recorded: &str) -> bool {
    let Some(expected_dir) = recorded
        .strip_prefix(FINGERPRINT_PREFIX)
        .and_then(|rest| rest.split('|').next())
    else {
        return false;
    };
    fs::symlink_metadata(path).is_ok_and(|meta| {
        !meta.is_dir() || directory_key(&meta).is_some_and(|current| current != expected_dir)
    })
}

fn is_same_stored_path(stored: Option<&str>, target: &str) -> bool {
    stored.and_then(normalize_worktree_path_key).as_deref() == Some(target)
}

fn is_absent(path: &str) -> bool {
    fs::symlink_metadata(path).is_err_and(|err| is_absence(&err))
}

fn is_claimed_by_other(path: &str, holder_token: Option<u64>) -> bool {
    claimed_paths()
        .iter()
        .any(|claim| Some(claim.token) != holder_token && claim.covers(path))
}

fn is_active_status(status: &str) -> bool {
    matches!(
        status.trim().to_ascii_lowercase().as_str(),
        "running" | "queued" | "starting" | "waiting"
    )
}

fn origin_conflict_code(origin: WorktreeOrigin) -> &'static str {
    match origin {
        WorktreeOrigin::External => "external_origin",
        WorktreeOrigin::Unknown => "unknown_origin",
        WorktreeOrigin::DeskCreated => "worktree_binding_mismatch",
    }
}

fn conflict(code: &'static str, message: impl Into<String>) -> DbError {
    DbError::Conflict {
        code,
        message: message.into(),
    }
}

fn ensure_ttl_eligible(
    retire_state: WorktreeRetireState,
    updated_at: &str,
    pr: Option<&str>,
    cutoff: &str,
) -> Result<(), DbError> {
    if matches!(
        retire_state,
        WorktreeRetireState::Missing | WorktreeRetireState::Replaced
    ) {
        return Err(conflict(
            "worktree_identity_mismatch",
            "Worktree is excluded from TTL retirement",
        ));
    }
    if updated_at > cutoff || has_open_pull_request(pr) {
        return Err(conflict(
            "worktree_active_session",
            "Session is no longer eligible for TTL worktree retirement",
        ));
    }
    Ok(())
}

type ClaimedSessionColumns = (
    Option<String>,
    Option<String>,
    String,
    String,
    bool,
    bool,
    Option<String>,
    String,
    Option<String>,
);

fn claimed_session_row_on_conn(
    conn: &Connection,
    claim: &WorktreeRetirementClaim,
) -> Result<ClaimedSessionRow, DbError> {
    let still_claimed = claimed_paths()
        .iter()
        .any(|entry| entry.token == claim.token);
    if !still_claimed {
        return Err(conflict(
            "worktree_retiring",
            "Worktree retirement claim is no longer active",
        ));
    }
    let row: Option<ClaimedSessionColumns> = conn
        .query_row(
            "SELECT worktree_path, project_id, worktree_origin, worktree_retire_state, \
             worktree_removed_at IS NOT NULL, archived_at IS NOT NULL, af_run, updated_at, pr \
             FROM sessions WHERE id = ?1",
            [claim.session_id.as_str()],
            |row| {
                Ok((
                    row.get(0)?,
                    row.get(1)?,
                    row.get(2)?,
                    row.get(3)?,
                    row.get(4)?,
                    row.get(5)?,
                    row.get(6)?,
                    row.get(7)?,
                    row.get(8)?,
                ))
            },
        )
        .optional()?;
    let Some((
        current_path,
        current_project,
        origin_raw,
        retire_state_raw,
        removed,
        archived,
        af_run,
        updated_at,
        pr,
    )) = row
    else {
        return Err(DbError::NotFound {
            code: "session_not_found",
            message: "Session not found".to_string(),
        });
    };
    if af_run.as_deref().is_some_and(|v| !v.trim().is_empty())
        || claim.session_id.starts_with(AF_SESSION_ID_PREFIX)
    {
        return Err(conflict(
            "af_worktree_forbidden",
            "af-bound sessions are managed by af gc",
        ));
    }
    if removed {
        return Err(conflict(
            "worktree_removed",
            "Worktree has already been removed",
        ));
    }
    if !archived {
        return Err(conflict(
            "session_not_archived",
            "Session is no longer archived",
        ));
    }
    if current_project.as_deref() != Some(claim.project_id.as_str())
        || current_path.as_deref() != Some(claim.db_worktree_path.as_str())
    {
        return Err(conflict(
            "worktree_binding_mismatch",
            "Session binding changed before completion",
        ));
    }
    let origin = WorktreeOrigin::from_db(&origin_raw);
    if claim.requires_desk_created() && origin != WorktreeOrigin::DeskCreated {
        return Err(conflict(
            origin_conflict_code(origin),
            "Automatic worktree completion requires desk_created origin",
        ));
    }
    Ok(ClaimedSessionRow {
        retire_state_raw,
        updated_at,
        pr,
    })
}

fn ensure_claim_finishable_on_conn(
    conn: &Connection,
    claim: &WorktreeRetirementClaim,
    row: &ClaimedSessionRow,
) -> Result<(), DbError> {
    let retire_state = WorktreeRetireState::from_db(&row.retire_state_raw);
    if retire_state != claim.initial_retire_state
        && matches!(
            retire_state,
            WorktreeRetireState::Missing | WorktreeRetireState::Replaced
        )
    {
        return Err(conflict(
            "worktree_binding_mismatch",
            "Worktree retirement state changed before completion",
        ));
    }
    let recorded = recorded_identity_on_conn(conn, &claim.session_id, &claim.worktree_path)?;
    if recorded.as_deref() != Some(claim.verified_fingerprint.as_str()) {
        return Err(conflict(
            "worktree_identity_mismatch",
            "Recorded worktree fingerprint changed before completion",
        ));
    }
    get_session_on_conn(conn, &claim.session_id)?.validate_wire_role()?;
    Ok(())
}

fn is_shared_worktree_on_conn(
    conn: &Connection,
    session_id: &str,
    workspace: &str,
) -> Result<bool, DbError> {
    let mut stmt = conn.prepare(
        "SELECT worktree_path, cwd FROM sessions \
         WHERE id != ?1 AND worktree_removed_at IS NULL",
    )?;
    let mut rows = stmt.query([session_id])?;
    while let Some(row) = rows.next()? {
        let wt: Option<String> = row.get(0)?;
        let cwd: String = row.get(1)?;
        if wt
            .iter()
            .chain([&cwd])
            .any(|path| worktree_paths_match(path, workspace) || covers_path(workspace, path))
        {
            return Ok(true);
        }
    }
    Ok(false)
}

pub fn ensure_paths_not_retiring(paths: &[&str]) -> Result<(), DbError> {
    let claimed = claimed_paths();
    if claimed
        .iter()
        .any(|claim| paths.iter().any(|path| claim.covers(path)))
    {
        return Err(DbError::Conflict {
            code: "worktree_retiring",
            message: "The worktree is being cleaned up; try again shortly".to_string(),
        });
    }
    Ok(())
}

pub fn ensure_session_worktree_available_on_conn(
    conn: &Connection,
    session_id: &str,
) -> Result<(), DbError> {
    if claimed_paths().is_empty() {
        return Ok(());
    }
    let Some(paths) = conn
        .query_row(
            "SELECT worktree_path, worktree_removed_at IS NOT NULL, cwd FROM sessions WHERE id = ?1",
            [session_id],
            |row| Ok(paths_in_use(row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .optional()?
    else {
        return Ok(());
    };
    let paths: Vec<&str> = paths.iter().map(String::as_str).collect();
    ensure_paths_not_retiring(&paths)
}

pub struct SessionWorktreeBinding<'a> {
    pub session_id: &'a str,
    pub project_id: Option<&'a str>,
    pub requested_worktree: Option<&'a str>,
    pub path: &'a str,
}

pub fn record_worktree_identity_on_conn(
    conn: &Connection,
    binding: &SessionWorktreeBinding<'_>,
    forked_from: Option<&str>,
    now: &str,
    created: Option<&CreatedWorktree>,
) -> Result<(WorktreeOrigin, Option<String>), DbError> {
    let &SessionWorktreeBinding {
        session_id,
        project_id,
        requested_worktree,
        path,
    } = binding;
    if let Some(proof) = created {
        if session_id.starts_with(AF_SESSION_ID_PREFIX) {
            return Err(conflict(
                "af_worktree_forbidden",
                "af-bound sessions are managed by af gc",
            ));
        }
        let Some(req_wt) = requested_worktree else {
            return Err(conflict(
                "worktree_binding_mismatch",
                "Nara-created worktree proof requires an explicit worktreePath",
            ));
        };
        let Some(key) = normalize_worktree_path_key(path) else {
            return Err(conflict(
                "worktree_binding_mismatch",
                "Nara-created worktree path is empty",
            ));
        };
        if proof.session_id != session_id
            || project_id != Some(proof.project_id.as_str())
            || !Path::new(&proof.path).is_absolute()
            || normalize_worktree_path_key(&proof.path).as_deref() != Some(key.as_str())
            || normalize_worktree_path_key(req_wt).as_deref() != Some(key.as_str())
        {
            return Err(conflict(
                "worktree_binding_mismatch",
                "Nara-created worktree proof does not match the session binding",
            ));
        }
        let proj_path: Option<String> = conn
            .query_row(
                "SELECT path FROM projects WHERE id = ?1 AND archived_at IS NULL",
                [proof.project_id.as_str()],
                |row| row.get(0),
            )
            .optional()?;
        let Some(proj_path) = proj_path else {
            return Err(conflict(
                "worktree_unapproved_repository",
                "Nara-created worktree project does not exist or is archived",
            ));
        };
        if worktree_paths_match(&proj_path, &key) || covers_path(&key, &proj_path) {
            return Err(conflict(
                "worktree_unapproved_repository",
                "Nara-created worktree cannot match or contain the project repository root",
            ));
        }
        if is_shared_worktree_on_conn(conn, session_id, &key)? {
            return Err(conflict(
                "worktree_binding_mismatch",
                "Nara-created worktree path is already referenced by another session",
            ));
        }
        let meta = fs::symlink_metadata(&key).map_err(|_| {
            conflict(
                "worktree_identity_mismatch",
                "Nara-created worktree path could not be verified",
            )
        })?;
        if !meta.is_dir() {
            return Err(conflict(
                "worktree_identity_mismatch",
                "Nara-created worktree path is not a directory",
            ));
        }
        let identity = worktree_fingerprint(Path::new(&key), &meta).ok_or_else(|| {
            conflict(
                "worktree_identity_unavailable",
                "Could not compute fingerprint for desk-created worktree",
            )
        })?;
        if !is_registered_fingerprint(&identity) {
            return Err(conflict(
                "worktree_unapproved_repository",
                "Nara-created worktree is not a registered linked git worktree",
            ));
        }
        if identity != proof.fingerprint {
            return Err(conflict(
                "worktree_identity_mismatch",
                "Nara-created worktree fingerprint does not match creation proof",
            ));
        }
        conn.execute(
            "INSERT INTO desk_flags (key, value, updated_at) VALUES (?1, ?2, ?3) \
             ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
            params![
                format!("{IDENTITY_KEY_PREFIX}{session_id}"),
                json!({ "path": key, "id": identity }).to_string(),
                now
            ],
        )?;
        return Ok((WorktreeOrigin::DeskCreated, Some(identity)));
    }
    let origin = if requested_worktree.is_some() {
        WorktreeOrigin::External
    } else {
        WorktreeOrigin::Unknown
    };
    let Some(key) = normalize_worktree_path_key(path) else {
        return Ok((origin, None));
    };
    let Some(identity) = fs::symlink_metadata(&key)
        .ok()
        .filter(Metadata::is_dir)
        .and_then(|meta| worktree_fingerprint(Path::new(&key), &meta))
    else {
        return Ok((origin, None));
    };
    if let Some(forked_from) = forked_from
        && !fork_may_record_identity_on_conn(conn, forked_from, &key, &identity)?
    {
        return Ok((origin, None));
    }
    conn.execute(
        "INSERT INTO desk_flags (key, value, updated_at) VALUES (?1, ?2, ?3) \
         ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
        params![
            format!("{IDENTITY_KEY_PREFIX}{session_id}"),
            json!({ "path": key, "id": identity }).to_string(),
            now
        ],
    )?;
    Ok((origin, Some(identity)))
}

fn fork_may_record_identity_on_conn(
    conn: &Connection,
    forked_from: &str,
    workspace: &str,
    identity: &str,
) -> Result<bool, DbError> {
    let origin = serde_json::from_str::<Value>(forked_from)?;
    let Some(source_id) = origin["sessionId"].as_str() else {
        return Ok(false);
    };
    let source: Option<(Option<String>, String)> = conn
        .query_row(
            "SELECT worktree_path, cwd FROM sessions WHERE id = ?1",
            [source_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?;
    let Some((worktree, cwd)) = source else {
        return Ok(false);
    };
    let shares_workspace = worktree
        .iter()
        .chain([&cwd])
        .any(|path| worktree_paths_match(path, workspace));
    Ok(!shares_workspace
        || recorded_identity_on_conn(conn, source_id, workspace)?.as_deref() == Some(identity))
}

pub fn recorded_identity_on_conn(
    conn: &Connection,
    session_id: &str,
    worktree_path: &str,
) -> Result<Option<String>, DbError> {
    let raw: Option<String> = conn
        .query_row(
            "SELECT value FROM desk_flags WHERE key = ?1",
            [format!("{IDENTITY_KEY_PREFIX}{session_id}")],
            |row| row.get(0),
        )
        .optional()?;
    Ok(raw
        .and_then(|raw| serde_json::from_str::<Value>(&raw).ok())
        .filter(|value| {
            value["path"].as_str() == normalize_worktree_path_key(worktree_path).as_deref()
        })
        .and_then(|value| value["id"].as_str().map(ToString::to_string))
        .filter(|id| id.starts_with(FINGERPRINT_PREFIX)))
}

pub fn worktree_was_replaced_on_conn(
    conn: &Connection,
    session: &SessionRecord,
) -> Result<bool, DbError> {
    let Some(path) = session
        .worktree_path
        .as_deref()
        .map(str::trim)
        .filter(|path| !path.is_empty() && session.worktree_removed_at.is_none())
    else {
        return Ok(false);
    };
    let Some(recorded) = recorded_identity_on_conn(conn, &session.id, path)? else {
        return Ok(false);
    };
    Ok(holds_other_directory(path, &recorded))
}

fn worktree_is_in_use_on_conn(
    conn: &Connection,
    session_id: &str,
    target: &ClaimedPath,
) -> Result<bool, DbError> {
    let mut stmt = conn.prepare(&format!(
        "SELECT worktree_path, worktree_removed_at IS NOT NULL, cwd FROM sessions \
         WHERE id != ?1 AND (archived_at IS NULL OR {OPEN_TURN_SQL})"
    ))?;
    let mut rows = stmt.query([session_id])?;
    let mut checked = HashSet::new();
    while let Some(row) = rows.next()? {
        for path in paths_in_use(row.get(0)?, row.get(1)?, row.get(2)?) {
            if !checked.contains(&path) {
                if target.covers(&path) {
                    return Ok(true);
                }
                checked.insert(path);
            }
        }
    }
    Ok(false)
}

fn inspect_identity_replacement(path: &str, recorded: &str) -> Option<bool> {
    let meta = match fs::symlink_metadata(path) {
        Ok(meta) => meta,
        Err(err) if is_absence(&err) => return Some(false),
        Err(_) => return None,
    };
    let dir_mismatch = recorded
        .strip_prefix(FINGERPRINT_PREFIX)
        .and_then(|rest| rest.split('|').next())
        .is_some_and(|expected_dir| {
            !meta.is_dir() || directory_key(&meta).is_some_and(|current| current != expected_dir)
        });
    if dir_mismatch {
        return Some(true);
    }
    let current_fp = worktree_fingerprint(Path::new(path), &meta)?;
    Some(current_fp != recorded)
}

impl SessionsDb<'_> {
    pub fn has_open_session_in_run_workspace(
        &self,
        run: &str,
        folder: &str,
    ) -> Result<bool, DbError> {
        let name = format!("int-{run}");
        let folder = Path::new(folder);
        let real_folder = resolve_existing_prefix_canonical(folder);
        let named = |path: &Path| {
            path.components()
                .any(|part| part.as_os_str() == name.as_str())
                || path.starts_with(folder)
                || real_folder
                    .as_deref()
                    .is_some_and(|folder| path.starts_with(folder))
        };
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(&format!(
                "SELECT worktree_path, worktree_removed_at IS NOT NULL, cwd FROM sessions \
                 WHERE archived_at IS NULL OR {OPEN_TURN_SQL}"
            ))?;
            let mut rows = stmt.query([])?;
            while let Some(row) = rows.next()? {
                for path in paths_in_use(row.get(0)?, row.get(1)?, row.get(2)?) {
                    let path = Path::new(path.trim());
                    if named(path)
                        || resolve_existing_prefix_canonical(path).is_some_and(|real| named(&real))
                    {
                        return Ok(true);
                    }
                }
            }
            Ok(false)
        })
    }

    pub fn ensure_session_worktree_available(&self, session_id: &str) -> Result<(), DbError> {
        self.with_conn(|conn| ensure_session_worktree_available_on_conn(conn, session_id))
    }

    pub fn get_session_worktree_origin(&self, session_id: &str) -> Result<WorktreeOrigin, DbError> {
        self.with_conn(|conn| {
            let raw: Option<String> = conn
                .query_row(
                    "SELECT worktree_origin FROM sessions WHERE id = ?1",
                    [session_id],
                    |row| row.get(0),
                )
                .optional()?;
            let raw = raw.ok_or_else(|| DbError::NotFound {
                code: "session_not_found",
                message: "Session not found".to_string(),
            })?;
            Ok(WorktreeOrigin::from_db(&raw))
        })
    }

    pub fn get_session_worktree_retire_state(
        &self,
        session_id: &str,
    ) -> Result<WorktreeRetireState, DbError> {
        self.with_conn(|conn| {
            let raw: Option<String> = conn
                .query_row(
                    "SELECT worktree_retire_state FROM sessions WHERE id = ?1",
                    [session_id],
                    |row| row.get(0),
                )
                .optional()?;
            let raw = raw.ok_or_else(|| DbError::NotFound {
                code: "session_not_found",
                message: "Session not found".to_string(),
            })?;
            Ok(WorktreeRetireState::from_db(&raw))
        })
    }

    pub fn get_session_worktree_identity(
        &self,
        session_id: &str,
        worktree_path: &str,
    ) -> Result<Option<String>, DbError> {
        self.with_conn(|conn| {
            Ok(recorded_identity_on_conn(conn, session_id, worktree_path)?
                .filter(|id| is_registered_fingerprint(id)))
        })
    }

    pub fn begin_worktree_retirement_sweep(&self, cutoff_iso: &str) -> Result<bool, DbError> {
        self.with_write_tx(|tx| {
            tx.execute(SWEEP_CLEAR_OUT_OF_SCOPE_SQL, [])?;
            let has_pending: Option<i64> = tx
                .query_row(SWEEP_PENDING_PROBE_SQL, [], |row| row.get(0))
                .optional()?;
            if has_pending.is_some() {
                return Ok(true);
            }
            let admitted = tx.execute(SWEEP_ADMIT_SQL, params![cutoff_iso])?;
            Ok(admitted > 0)
        })
    }

    pub fn list_pending_worktree_retirements(
        &self,
        limit: usize,
    ) -> Result<Vec<PendingWorktreeRetirement>, DbError> {
        let clamped = i64::try_from(limit.clamp(1, 200)).unwrap_or(200);
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(SWEEP_PENDING_PAGE_SQL)?;
            let rows = stmt
                .query_map(params![clamped], |row| {
                    let pr_raw: Option<String> = row.get(4)?;
                    Ok(PendingWorktreeRetirement {
                        session_id: row.get(0)?,
                        project_id: row.get::<_, String>(1)?,
                        worktree_path: row.get::<_, String>(2)?,
                        updated_at: row.get(3)?,
                        has_open_pr: has_open_pull_request(pr_raw.as_deref()),
                    })
                })?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(rows)
        })
    }

    pub fn complete_pending_worktree_retirement(
        &self,
        session_id: &str,
        project_id: &str,
        worktree_path: &str,
        outcome: WorktreeRetireState,
    ) -> Result<bool, DbError> {
        if outcome != WorktreeRetireState::Idle {
            return Err(DbError::InvalidInput {
                code: "invalid_worktree_retire_state",
                message: "Only idle may complete a pending inspection; use record_absent_worktree or record_replaced_worktree for terminal states".to_string(),
            });
        }
        self.with_write_tx(|tx| {
            let row: Option<PendingRetirementRow> = tx
                .query_row(
                    "SELECT project_id, worktree_path, af_run, worktree_origin, \
                     archived_at IS NOT NULL, worktree_removed_at IS NOT NULL \
                     FROM sessions \
                     WHERE id = ?1 AND worktree_retire_state = 'pending'",
                    [session_id],
                    |row| {
                        Ok((
                            row.get(0)?,
                            row.get(1)?,
                            row.get(2)?,
                            row.get(3)?,
                            row.get(4)?,
                            row.get(5)?,
                        ))
                    },
                )
                .optional()?;
            let Some((current_project, current_path, af_run, origin_raw, archived, removed)) = row
            else {
                return Ok(false);
            };
            let out_of_scope = WorktreeOrigin::from_db(&origin_raw) != WorktreeOrigin::DeskCreated
                || !archived
                || removed
                || current_project
                    .as_deref()
                    .is_none_or(|p| p.trim().is_empty())
                || current_path.as_deref().is_none_or(|p| p.trim().is_empty())
                || af_run.as_deref().is_some_and(|v| !v.trim().is_empty())
                || session_id.starts_with(AF_SESSION_ID_PREFIX);
            let target = normalize_worktree_path_key(worktree_path);
            let same_binding = target.as_deref().is_some_and(|t| {
                current_project.as_deref() == Some(project_id)
                    && is_same_stored_path(current_path.as_deref(), t)
            });
            if !out_of_scope && !same_binding {
                return Ok(false);
            }
            let updated = tx.execute(
                "UPDATE sessions \
                 SET worktree_retire_state = 'idle' \
                 WHERE id = ?1 AND worktree_retire_state = 'pending'",
                params![session_id],
            )?;
            Ok(updated == 1)
        })
    }

    pub fn claim_worktree_retirement_for(
        &self,
        session_id: &str,
        worktree_path: &str,
        intent: RetirementIntent<'_>,
        find_peers: impl FnOnce(&str, &str) -> Result<Vec<String>, DbError>,
    ) -> Result<WorktreeRetirementClaim, DbError> {
        let stored = normalize_worktree_path_key(worktree_path).ok_or_else(|| {
            conflict(
                "worktree_binding_mismatch",
                "Worktree path is empty or invalid",
            )
        })?;
        let canonical = resolve_existing_prefix_canonical(Path::new(&stored))
            .map_or_else(|| stored.clone(), |path| path.display().to_string());
        let intent_kind = match intent {
            RetirementIntent::Archive => ClaimIntentKind::Archive,
            RetirementIntent::Ttl { cutoff } => ClaimIntentKind::Ttl {
                cutoff: cutoff.to_string(),
            },
            RetirementIntent::Manual { .. } => ClaimIntentKind::Manual,
        };
        let target = ClaimedPath {
            token: NEXT_TOKEN.fetch_add(1, Ordering::Relaxed),
            stored,
            canonical,
        };
        let mut claim = self.with_write_tx(|tx| {
            let row: Option<RetirementCandidateRow> = tx
                .query_row(
                    &format!(
                        "SELECT worktree_path, project_id, worktree_origin, worktree_retire_state, \
                         worktree_removed_at IS NOT NULL, archived_at IS NOT NULL, \
                         updated_at, pr, status, af_run, {OPEN_TURN_SQL} \
                         FROM sessions WHERE id = ?1"
                    ),
                    [session_id],
                    |row| {
                        Ok((
                            row.get(0)?,
                            row.get(1)?,
                            row.get(2)?,
                            row.get(3)?,
                            row.get(4)?,
                            row.get(5)?,
                            row.get(6)?,
                            row.get(7)?,
                            row.get(8)?,
                            row.get(9)?,
                            row.get(10)?,
                        ))
                    },
                )
                .optional()?;
            let Some((
                current_path,
                project_id,
                origin_raw,
                retire_state_raw,
                removed,
                archived,
                updated_at,
                pr,
                status,
                af_run,
                has_open_turn,
            )) = row
            else {
                return Err(DbError::NotFound {
                    code: "session_not_found",
                    message: "Session not found".to_string(),
                });
            };
            if af_run.as_deref().is_some_and(|v| !v.trim().is_empty())
                || session_id.starts_with(AF_SESSION_ID_PREFIX)
            {
                return Err(conflict(
                    "af_worktree_forbidden",
                    "af-bound sessions are managed by af gc",
                ));
            }
            if removed {
                return Err(conflict(
                    "worktree_removed",
                    "Worktree has already been removed",
                ));
            }
            if !archived {
                return Err(conflict(
                    "session_not_archived",
                    "Session must be archived before retiring its worktree",
                ));
            }
            let db_worktree_path = current_path.ok_or_else(|| {
                conflict("worktree_binding_mismatch", "Session has no worktree path")
            })?;
            if !is_same_stored_path(Some(&db_worktree_path), &target.stored) {
                return Err(conflict(
                    "worktree_binding_mismatch",
                    "Worktree path does not match the session record",
                ));
            }
            let project_id = project_id.filter(|p| !p.trim().is_empty()).ok_or_else(|| {
                conflict(
                    "worktree_binding_mismatch",
                    "Session has no bound project for worktree retirement",
                )
            })?;
            let origin = WorktreeOrigin::from_db(&origin_raw);
            let retire_state = WorktreeRetireState::from_db(&retire_state_raw);
            match intent {
                RetirementIntent::Archive => {
                    if origin != WorktreeOrigin::DeskCreated {
                        return Err(conflict(
                            origin_conflict_code(origin),
                            "Automatic worktree retirement requires desk_created origin",
                        ));
                    }
                }
                RetirementIntent::Ttl { cutoff } => {
                    if origin != WorktreeOrigin::DeskCreated {
                        return Err(conflict(
                            origin_conflict_code(origin),
                            "TTL worktree retirement requires desk_created origin",
                        ));
                    }
                    ensure_ttl_eligible(retire_state, &updated_at, pr.as_deref(), cutoff)?;
                }
                RetirementIntent::Manual {
                    project_id: expected_project,
                    ..
                } => {
                    if project_id != expected_project {
                        return Err(conflict(
                            "worktree_binding_mismatch",
                            "Project ID does not match the session record",
                        ));
                    }
                }
            }
            if is_active_status(&status) || has_open_turn {
                return Err(conflict(
                    "worktree_active_session",
                    "Session or turn is still active",
                ));
            }
            if worktree_is_in_use_on_conn(tx, session_id, &target)? {
                return Err(conflict(
                    "worktree_active_session",
                    "Another active session uses this worktree path",
                ));
            }
            let meta = fs::symlink_metadata(&target.stored).map_err(|err| {
                if is_absence(&err) {
                    DbError::NotFound {
                        code: "worktree_missing",
                        message: "Registered worktree directory does not exist".to_string(),
                    }
                } else {
                    conflict(
                        "worktree_inspection_failed",
                        "Could not inspect the registered worktree directory",
                    )
                }
            })?;
            let recorded = recorded_identity_on_conn(tx, session_id, &target.stored)?
                .filter(|id| is_registered_fingerprint(id))
                .ok_or_else(|| {
                    conflict(
                        "worktree_identity_unavailable",
                        "No registered worktree fingerprint is stored for this session",
                    )
                })?;
            if let RetirementIntent::Manual {
                expected_fingerprint,
                ..
            } = intent
            {
                let computed = expected_worktree_fingerprint(
                    session_id,
                    &project_id,
                    &target.stored,
                    &recorded,
                )
                .ok_or_else(|| {
                    conflict(
                        "worktree_identity_unavailable",
                        "Could not compute expected worktree fingerprint",
                    )
                })?;
                if !ct_eq_hex_64(&computed, expected_fingerprint) {
                    return Err(conflict(
                        "worktree_identity_mismatch",
                        "Expected worktree confirmation fingerprint does not match",
                    ));
                }
            }
            if !meta.is_dir() {
                return Err(conflict(
                    "worktree_identity_mismatch",
                    "Registered worktree path is no longer a directory",
                ));
            }
            let current_fp =
                worktree_fingerprint(Path::new(&target.stored), &meta).ok_or_else(|| {
                    conflict(
                        "worktree_identity_unavailable",
                        "Could not compute current worktree fingerprint",
                    )
                })?;
            if current_fp != recorded {
                return Err(conflict(
                    "worktree_identity_mismatch",
                    "Current worktree identity does not match the recorded fingerprint",
                ));
            }
            let mut claimed = claimed_paths();
            if claimed.iter().any(|other| {
                other.covers(&target.canonical)
                    || other.covers(&target.stored)
                    || target.covers(&other.canonical)
                    || target.covers(&other.stored)
            }) {
                return Err(conflict(
                    "worktree_retiring",
                    "Another cleanup is already holding this worktree path",
                ));
            }
            let token = target.token;
            let worktree_path_out = target.stored.clone();
            claimed.push(target);
            Ok(WorktreeRetirementClaim {
                token,
                intent_kind,
                db_worktree_path,
                initial_retire_state: retire_state,
                origin,
                session_id: session_id.to_string(),
                project_id,
                worktree_path: worktree_path_out,
                verified_fingerprint: current_fp,
                recorded_identity: Some(recorded),
                peer_ids: Vec::new(),
            })
        })?;
        claim.peer_ids = find_peers(session_id, worktree_path)?;
        Ok(claim)
    }

    pub fn worktree_publication(
        &self,
        claim: &WorktreeRetirementClaim,
    ) -> Result<WorktreePublication, DbError> {
        self.with_conn(|conn| {
            let mut branch_of = conn.prepare("SELECT branch FROM sessions WHERE id = ?1")?;
            let mut pulls_of = conn.prepare(
                "SELECT repository, pr_number FROM session_pr_links WHERE session_id = ?1",
            )?;
            let mut publication = WorktreePublication {
                base_branch: conn
                    .query_row(
                        "SELECT base_branch FROM sessions WHERE id = ?1",
                        [&claim.session_id],
                        |row| row.get(0),
                    )
                    .optional()?
                    .flatten(),
                ..WorktreePublication::default()
            };
            for id in std::iter::once(&claim.session_id).chain(&claim.peer_ids) {
                let branch: Option<Option<String>> =
                    branch_of.query_row([id], |row| row.get(0)).optional()?;
                publication.branches.extend(branch.flatten());
                let pulls = pulls_of.query_map([id], |row| {
                    Ok((row.get(0)?, u64::from(row.get::<_, u32>(1)?)))
                })?;
                for pull in pulls {
                    publication.pull_requests.push(pull?);
                }
            }
            Ok(publication)
        })
    }

    pub fn claim_worktree_retirement(
        &self,
        session_id: &str,
        worktree_path: &str,
        stale_cutoff: Option<&str>,
        find_peers: impl FnOnce(&str, &str) -> Result<Vec<String>, DbError>,
    ) -> Result<Option<WorktreeRetirementClaim>, DbError> {
        let intent = match stale_cutoff {
            Some(cutoff) => RetirementIntent::Ttl { cutoff },
            None => RetirementIntent::Archive,
        };
        match self.claim_worktree_retirement_for(session_id, worktree_path, intent, find_peers) {
            Ok(claim) => Ok(Some(claim)),
            Err(DbError::Conflict { .. } | DbError::NotFound { .. }) => Ok(None),
            Err(err) => Err(err),
        }
    }

    pub fn recheck_worktree_retirement(
        &self,
        claim: &WorktreeRetirementClaim,
    ) -> Result<(), DbError> {
        let ClaimIntentKind::Ttl { cutoff } = &claim.intent_kind else {
            return Ok(());
        };
        self.with_conn(|conn| {
            let row = claimed_session_row_on_conn(conn, claim)?;
            ensure_ttl_eligible(
                WorktreeRetireState::from_db(&row.retire_state_raw),
                &row.updated_at,
                row.pr.as_deref(),
                cutoff,
            )?;
            ensure_claim_finishable_on_conn(conn, claim, &row)
        })
    }

    pub fn finish_worktree_retirement(
        &self,
        claim: &WorktreeRetirementClaim,
    ) -> Result<SessionRecord, DbError> {
        let now = now_iso();
        self.with_write_tx(|tx| {
            let row = claimed_session_row_on_conn(tx, claim)?;
            ensure_claim_finishable_on_conn(tx, claim, &row)?;
            let affected = tx.execute(
                "UPDATE sessions \
                 SET worktree_removed_at = ?2, \
                     updated_at = ?2, \
                     worktree_retire_state = 'idle' \
                 WHERE id = ?1 \
                   AND worktree_removed_at IS NULL \
                   AND archived_at IS NOT NULL \
                   AND project_id = ?3 \
                   AND worktree_path = ?4 \
                   AND worktree_retire_state = ?5 \
                   AND (?6 = 0 OR worktree_origin = 'desk_created')",
                params![
                    claim.session_id,
                    now,
                    claim.project_id,
                    claim.db_worktree_path,
                    row.retire_state_raw,
                    i64::from(claim.requires_desk_created())
                ],
            )?;
            if affected != 1 {
                return Err(conflict(
                    "worktree_removal_failed",
                    "Failed to record worktree removal completion",
                ));
            }
            let updated = get_session_on_conn(tx, &claim.session_id)?;
            let updated_val = serialize_session_record_value(&updated)?;
            append_event_on_conn(
                tx,
                Some(&claim.session_id),
                "session.updated",
                &json!({ "session": updated_val }),
            )?;
            Ok(updated)
        })
    }

    pub fn record_absent_worktree(
        &self,
        session_id: &str,
        worktree_path: &str,
    ) -> Result<Option<SessionRecord>, DbError> {
        let Some(target) = normalize_worktree_path_key(worktree_path) else {
            return Ok(None);
        };
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                if ensure_paths_not_retiring(&[&target]).is_err() || !is_absent(&target) {
                    return Ok(None);
                }
                let row: Option<(Option<String>, bool, String)> = tx
                    .query_row(
                        "SELECT worktree_path, worktree_removed_at IS NOT NULL, worktree_retire_state \
                         FROM sessions WHERE id = ?1",
                        [session_id],
                        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
                    )
                    .optional()?;
                let Some((stored_path, removed, retire_state)) = row else {
                    return Ok(None);
                };
                if removed
                    || !is_same_stored_path(stored_path.as_deref(), &target)
                    || !matches!(
                        WorktreeRetireState::from_db(&retire_state),
                        WorktreeRetireState::Idle | WorktreeRetireState::Pending
                    )
                {
                    return Ok(None);
                }
                let changed = tx.execute(
                    "UPDATE sessions SET worktree_retire_state = 'missing' \
                     WHERE id = ?1 \
                       AND worktree_removed_at IS NULL \
                       AND worktree_retire_state IN ('idle', 'pending')",
                    [session_id],
                )?;
                if changed == 0 {
                    return Ok(None);
                }
                Ok(Some(get_session_on_conn(tx, session_id)?))
            })
        })
    }

    pub fn record_replaced_worktree(
        &self,
        session_id: &str,
        worktree_path: &str,
        claim: Option<&WorktreeRetirementClaim>,
    ) -> Result<SessionRecord, DbError> {
        let holder_token = claim.map(|c| c.token);
        self.with_write_tx(|tx| {
            let current = get_session_on_conn(tx, session_id)?;
            if current.worktree_removed_at.is_some() {
                return Ok(current);
            }
            let Some(path) = normalize_worktree_path_key(worktree_path) else {
                return Ok(current);
            };
            if !is_same_stored_path(current.worktree_path.as_deref(), &path)
                || is_claimed_by_other(&path, holder_token)
            {
                return Ok(current);
            }
            let Some(recorded) = recorded_identity_on_conn(tx, session_id, &path)? else {
                return Ok(current);
            };
            if inspect_identity_replacement(&path, &recorded) != Some(true) {
                return Ok(current);
            }
            tx.execute(
                "UPDATE sessions SET worktree_retire_state = 'replaced' \
                 WHERE id = ?1 \
                   AND worktree_removed_at IS NULL \
                   AND worktree_retire_state IN ('idle', 'pending')",
                [session_id],
            )?;
            get_session_on_conn(tx, session_id)
        })
    }
}
