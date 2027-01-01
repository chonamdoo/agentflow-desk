use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::ffi::OsString;
use std::fs;
use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, Condvar, Mutex, OnceLock, mpsc};
use std::thread;
use std::time::{Duration, Instant};

use af_desk_db::models::SessionRecord;
use af_redact::{SecretVerdict, inspect_text_for_persistence, redact_sensitive_text_untruncated};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::artifact_security::{
    PinnedDir, create_new_child_file_0600, ensure_child_dir_0700, file_dev_ino, is_eloop_error,
    is_forbidden_secret_filename, is_nlink_single, open_child_dir_nofollow,
    open_child_file_readonly_nofollow, open_pinned_dir_exact, stat_child_nofollow,
    unlink_child_verified,
};
use crate::git_env::git_std_command;
use crate::swarm_scope_core::parse_porcelain_v1_z_entries;

pub const CLASS_B_OFF_ENV: &str = "AFDESK_B_OFF";
pub const UNSHIP_TRIGGER: &str = "Remove the Class B setupFiles copy guard (copy_non_secret_setup_files, copy_non_secret_setup_files_with_flag, SetupCopyReport, RejectedSetupFile) and its call site in routes_batch3/derived_sessions.rs plus setupFiles in af-desk-db-base/src/project_config.rs once native worktree setup handles non-secret file seeding or 3-6 month measurements show negligible use. Keep Class A detect_project_worktree_conflicts and GET /api/projects/:id/worktree-conflicts permanently. Behavior after Class B removal must equal AFDESK_B_OFF=1: setup copy is a no-op returning disabled=true while conflict detection continues unchanged.";

pub const MAX_SESSIONS_SCANNED: usize = 100;
pub const MAX_MODIFIED_PATHS_PER_WORKTREE: usize = 2_000;
pub const MAX_CONFLICT_PAIRS: usize = 200;
pub const MAX_OVERLAPPING_PATHS_PER_PAIR: usize = 100;
pub const MAX_SETUP_FILES: usize = 32;
pub const MAX_SETUP_FILE_BYTES: u64 = 1024 * 1024;
pub const MAX_SETUP_TOTAL_BYTES: u64 = 4 * 1024 * 1024;

const DEFAULT_GIT_TIMEOUT: Duration = Duration::from_secs(5);
const PROJECT_SCAN_DEADLINE: Duration = Duration::from_secs(15);
const READER_JOIN_TIMEOUT: Duration = Duration::from_millis(500);
const PGID_KILL_GRACE: Duration = Duration::from_millis(50);
const MAX_GIT_STDOUT_BYTES: usize = 4 * 1024 * 1024;
const MAX_GIT_STDERR_BYTES: usize = 64 * 1024;
const MAX_DIGEST_FILE_BYTES: u64 = 1024 * 1024;
const MAX_TITLE_CHARS: usize = 160;
const MAX_PATH_CHARS: usize = 512;
const OS_METADATA_FILES: [&str; 3] = [".DS_Store", "Thumbs.db", "desktop.ini"];
const PROTECTED_SETUP_DIRS: [&str; 8] = [
    ".git",
    ".agent-flow",
    ".ssh",
    ".aws",
    ".gnupg",
    ".kube",
    ".docker",
    "node_modules",
];
const GIT_OVERRIDE_ENVS: [&str; 11] = [
    "GIT_DIR",
    "GIT_WORK_TREE",
    "GIT_INDEX_FILE",
    "GIT_OBJECT_DIRECTORY",
    "GIT_COMMON_DIR",
    "GIT_ALTERNATE_OBJECT_DIRECTORIES",
    "GIT_CONFIG_PARAMETERS",
    "GIT_CONFIG_COUNT",
    "GIT_CEILING_DIRECTORIES",
    "GIT_REPLACE_REF_BASE",
    "GIT_NAMESPACE",
];

type FileDigest = [u8; 32];

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorktreeConflictSession {
    pub id: String,
    pub title: String,
    pub provider: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub worktree_path: Option<String>,
    pub modified_count: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorktreeConflictPair {
    pub session_a: WorktreeConflictSession,
    pub session_b: WorktreeConflictSession,
    pub same_worktree: bool,
    pub overlapping_paths: Vec<String>,
    pub overlapping_count: usize,
    pub truncated: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UnmeasuredSession {
    pub session_id: String,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorktreeConflictsReport {
    pub project_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub base_ref: Option<String>,
    pub class_a: bool,
    pub active_session_count: usize,
    pub conflicts: Vec<WorktreeConflictPair>,
    pub unmeasured: Vec<UnmeasuredSession>,
    pub truncated: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RejectedSetupFile {
    pub path: String,
    pub reason: &'static str,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SetupCopyReport {
    pub disabled: bool,
    pub copied: Vec<String>,
    pub rejected: Vec<RejectedSetupFile>,
}

pub type EditedPaths = BTreeMap<String, BTreeSet<String>>;

struct WorktreeMeasurement {
    head_oid: Option<String>,
    uncommitted: BTreeSet<String>,
    digests: BTreeMap<String, Option<FileDigest>>,
    truncated: bool,
}

struct SessionWorktreeInfo<'a> {
    session: &'a SessionRecord,
    modified_count: usize,
}

struct GitCommandOutput {
    status: Option<i32>,
    stdout: Vec<u8>,
    stderr: Vec<u8>,
}

enum GitError {
    Timeout,
    Spawn,
    OutputTooLarge,
}

struct CachedReport {
    report: WorktreeConflictsReport,
    paths_by_session: BTreeMap<String, String>,
}

struct SingleFlightState {
    done: bool,
    result: Option<CachedReport>,
}

struct SingleFlightSlot {
    lock: Mutex<SingleFlightState>,
    cond: Condvar,
}

impl SingleFlightSlot {
    fn new() -> Self {
        Self {
            lock: Mutex::new(SingleFlightState {
                done: false,
                result: None,
            }),
            cond: Condvar::new(),
        }
    }

    fn finish(&self, result: Option<CachedReport>) {
        let mut state = self.lock.lock().unwrap_or_else(|e| e.into_inner());
        state.done = true;
        state.result = result;
        self.cond.notify_all();
    }

    fn wait_timeout(&self, timeout: Duration) -> Option<CachedReport> {
        let deadline = Instant::now() + timeout;
        let mut state = self.lock.lock().unwrap_or_else(|e| e.into_inner());
        while !state.done {
            let now = Instant::now();
            if now >= deadline {
                return None;
            }
            let (next, _) = self
                .cond
                .wait_timeout(state, deadline - now)
                .unwrap_or_else(|e| e.into_inner());
            state = next;
        }
        state.result.as_ref().map(|cached| CachedReport {
            report: cached.report.clone(),
            paths_by_session: cached.paths_by_session.clone(),
        })
    }
}

type ScanKey = (String, PathBuf);

fn active_project_scans() -> &'static Mutex<HashMap<ScanKey, Arc<SingleFlightSlot>>> {
    static MAP: OnceLock<Mutex<HashMap<ScanKey, Arc<SingleFlightSlot>>>> = OnceLock::new();
    MAP.get_or_init(|| Mutex::new(HashMap::new()))
}

struct FlightGuard {
    key: ScanKey,
    slot: Arc<SingleFlightSlot>,
    completed: bool,
}

impl FlightGuard {
    fn complete(&mut self, result: CachedReport) {
        self.completed = true;
        let mut map = active_project_scans()
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        map.remove(&self.key);
        drop(map);
        self.slot.finish(Some(result));
    }
}

impl Drop for FlightGuard {
    fn drop(&mut self) {
        if !self.completed {
            let mut map = active_project_scans()
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            map.remove(&self.key);
            drop(map);
            self.slot.finish(None);
        }
    }
}

fn apply_worktree_path_visibility(
    mut cached: CachedReport,
    include_worktree_paths: bool,
) -> WorktreeConflictsReport {
    if include_worktree_paths {
        for pair in &mut cached.report.conflicts {
            pair.session_a.worktree_path = cached.paths_by_session.get(&pair.session_a.id).cloned();
            pair.session_b.worktree_path = cached.paths_by_session.get(&pair.session_b.id).cloned();
        }
    } else {
        for pair in &mut cached.report.conflicts {
            pair.session_a.worktree_path = None;
            pair.session_b.worktree_path = None;
        }
    }
    cached.report
}

pub fn is_class_b_off_value(raw: Option<&str>) -> bool {
    raw.map(str::trim).is_some_and(|v| v == "1")
}

pub fn is_class_b_off() -> bool {
    is_class_b_off_value(std::env::var(CLASS_B_OFF_ENV).ok().as_deref())
}

fn is_active_session(session: &SessionRecord) -> bool {
    if session.archived_at.is_some() {
        return false;
    }
    !matches!(
        session.status.trim().to_ascii_lowercase().as_str(),
        "archived" | "deleted" | "purged"
    )
}

fn sanitize_redacted_display(raw: &str, max_chars: usize) -> String {
    let redacted = redact_sensitive_text_untruncated(raw);
    let cleaned: String = redacted
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let trimmed = cleaned.trim();
    if trimmed.chars().count() <= max_chars {
        trimmed.to_string()
    } else {
        trimmed.chars().take(max_chars).collect()
    }
}

fn sanitize_conflict_path(raw: &str) -> String {
    let normalized = raw.replace('\\', "/");
    let redacted = redact_sensitive_text_untruncated(&normalized);
    redacted
        .chars()
        .filter(|c| !c.is_control())
        .take(MAX_PATH_CHARS)
        .collect()
}

fn get_or_sanitize_conflict_path(cache: &mut HashMap<String, String>, raw: &str) -> String {
    if let Some(existing) = cache.get(raw) {
        return existing.clone();
    }
    let sanitized = sanitize_conflict_path(raw);
    cache.insert(raw.to_string(), sanitized.clone());
    sanitized
}

fn take_overlap_page(overlap: BTreeSet<String>) -> (usize, Vec<String>) {
    let count = overlap.len();
    let page = overlap
        .into_iter()
        .take(MAX_OVERLAPPING_PATHS_PER_PAIR)
        .collect();
    (count, page)
}

fn is_os_metadata_file(path: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or(path);
    OS_METADATA_FILES.contains(&name)
}

fn is_valid_oid(raw: &str) -> bool {
    (40..=64).contains(&raw.len()) && raw.bytes().all(|b| b.is_ascii_hexdigit())
}

fn read_bounded<R: Read>(mut reader: R, limit: usize) -> (Vec<u8>, bool) {
    let mut buf = Vec::new();
    let mut chunk = [0u8; 8192];
    let mut exceeded = false;
    loop {
        match reader.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => {
                let remaining = limit.saturating_sub(buf.len());
                if n > remaining {
                    buf.extend_from_slice(&chunk[..remaining]);
                    exceeded = true;
                    break;
                }
                buf.extend_from_slice(&chunk[..n]);
            }
            Err(_) => break,
        }
    }
    (buf, exceeded)
}

fn terminate_child_process_group(child: &mut std::process::Child) {
    #[cfg(unix)]
    {
        let pgid = child.id();
        if crate::process_group::is_safe_child_pgid(pgid) {
            let _ = crate::process_group::signal_process_group(pgid, "TERM");
            let grace_deadline = Instant::now() + PGID_KILL_GRACE;
            while Instant::now() < grace_deadline {
                let _ = child.try_wait();
                let remaining = grace_deadline.saturating_duration_since(Instant::now());
                thread::sleep(remaining.min(Duration::from_millis(5)));
            }
            let _ = crate::process_group::signal_process_group(pgid, "KILL");
        }
    }
    let _ = child.kill();
    let _ = child.wait();
}

fn run_sterile_git_raw(
    worktree: &Path,
    subcommand: &str,
    args: &[&str],
    deadline: Instant,
) -> Result<GitCommandOutput, GitError> {
    let remaining = deadline
        .saturating_duration_since(Instant::now())
        .min(DEFAULT_GIT_TIMEOUT);
    if remaining.is_zero() {
        return Err(GitError::Timeout);
    }
    let mut cmd = git_std_command();
    for env_key in GIT_OVERRIDE_ENVS {
        cmd.env_remove(env_key);
    }
    cmd.env("GIT_OPTIONAL_LOCKS", "0")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_NO_REPLACE_OBJECTS", "1")
        .arg("-C")
        .arg(worktree)
        .args([
            "-c",
            "core.fsmonitor=false",
            "-c",
            "core.hooksPath=/dev/null",
            "-c",
            "core.excludesFile=/dev/null",
            subcommand,
        ])
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }

    let mut child = cmd.spawn().map_err(|_| GitError::Spawn)?;
    let stdout_pipe = child.stdout.take();
    let stderr_pipe = child.stderr.take();

    let (stdout_tx, stdout_rx) = mpsc::sync_channel(1);
    let _ = thread::spawn(move || {
        let out = match stdout_pipe {
            Some(pipe) => read_bounded(pipe, MAX_GIT_STDOUT_BYTES),
            None => (Vec::new(), false),
        };
        let _ = stdout_tx.send(out);
    });
    let (stderr_tx, stderr_rx) = mpsc::sync_channel(1);
    let _ = thread::spawn(move || {
        let out = match stderr_pipe {
            Some(pipe) => read_bounded(pipe, MAX_GIT_STDERR_BYTES),
            None => (Vec::new(), false),
        };
        let _ = stderr_tx.send(out);
    });

    let cmd_deadline = Instant::now() + remaining;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => {
                if Instant::now() >= cmd_deadline {
                    terminate_child_process_group(&mut child);
                    return Err(GitError::Timeout);
                }
                thread::sleep(Duration::from_millis(5));
            }
            Err(_) => {
                terminate_child_process_group(&mut child);
                return Err(GitError::Spawn);
            }
        }
    };

    let (stdout, stdout_exceeded) = match stdout_rx.recv_timeout(READER_JOIN_TIMEOUT) {
        Ok(out) => out,
        Err(_) => {
            terminate_child_process_group(&mut child);
            return Err(GitError::Timeout);
        }
    };
    let (stderr, _) = match stderr_rx.recv_timeout(READER_JOIN_TIMEOUT) {
        Ok(out) => out,
        Err(_) => {
            terminate_child_process_group(&mut child);
            return Err(GitError::Timeout);
        }
    };
    if stdout_exceeded {
        return Err(GitError::OutputTooLarge);
    }
    Ok(GitCommandOutput {
        status: status.code(),
        stdout,
        stderr,
    })
}

fn map_git_error(err: GitError) -> &'static str {
    match err {
        GitError::Timeout => "git_timeout",
        GitError::OutputTooLarge => "git_output_too_large",
        GitError::Spawn => "git_unavailable",
    }
}

fn run_sterile_git_ok(
    worktree: &Path,
    subcommand: &str,
    args: &[&str],
    deadline: Instant,
    failed_code: &'static str,
) -> Result<Vec<u8>, &'static str> {
    let out = run_sterile_git_raw(worktree, subcommand, args, deadline).map_err(map_git_error)?;
    if out.status == Some(0) {
        Ok(out.stdout)
    } else {
        Err(failed_code)
    }
}

fn has_symlink_git_entry(dir: &Path) -> bool {
    matches!(
        fs::symlink_metadata(dir.join(".git")),
        Ok(meta) if meta.file_type().is_symlink()
    )
}

fn resolve_worktree_identity(
    dir: &Path,
    deadline: Instant,
) -> Result<(PathBuf, PathBuf), &'static str> {
    let dir_meta = fs::symlink_metadata(dir).map_err(|_| "worktree_missing")?;
    if dir_meta.file_type().is_symlink() || !dir_meta.is_dir() {
        return Err("worktree_unsafe");
    }
    let top_raw = run_sterile_git_ok(
        dir,
        "rev-parse",
        &["--show-toplevel"],
        deadline,
        "not_git_worktree",
    )?;
    let top_str = String::from_utf8_lossy(&top_raw)
        .trim_end_matches(['\r', '\n'])
        .to_string();
    if top_str.is_empty() {
        return Err("not_git_worktree");
    }
    let canon_top = fs::canonicalize(Path::new(&top_str)).map_err(|_| "worktree_missing")?;
    if has_symlink_git_entry(&canon_top) {
        return Err("unsafe_git_entry");
    }

    let common_raw = run_sterile_git_ok(
        &canon_top,
        "rev-parse",
        &["--git-common-dir"],
        deadline,
        "git_common_dir_unavailable",
    )?;
    let common_str = String::from_utf8_lossy(&common_raw)
        .trim_end_matches(['\r', '\n'])
        .to_string();
    if common_str.is_empty() {
        return Err("git_common_dir_unavailable");
    }
    let common_path = Path::new(&common_str);
    let resolved_common = if common_path.is_absolute() {
        common_path.to_path_buf()
    } else {
        canon_top.join(common_path)
    };
    let canon_common =
        fs::canonicalize(resolved_common).map_err(|_| "git_common_dir_unavailable")?;
    Ok((canon_top, canon_common))
}

fn resolve_project_identity(
    project_root: &Path,
    deadline: Instant,
) -> Result<(PathBuf, PathBuf), &'static str> {
    let dir_meta = fs::symlink_metadata(project_root).map_err(|_| "project_not_git_repo")?;
    if dir_meta.file_type().is_symlink() || !dir_meta.is_dir() {
        return Err("project_not_git_repo");
    }
    let canon_dir = fs::canonicalize(project_root).map_err(|_| "project_not_git_repo")?;
    let (canon_top, canon_common) = resolve_worktree_identity(&canon_dir, deadline)?;
    if canon_top != canon_dir {
        return Err("project_not_git_repo_root");
    }
    Ok((canon_top, canon_common))
}

fn list_registered_worktrees(
    canon_project_root: &Path,
    deadline: Instant,
) -> Result<BTreeSet<PathBuf>, &'static str> {
    let out = run_sterile_git_ok(
        canon_project_root,
        "worktree",
        &["list", "--porcelain", "-z"],
        deadline,
        "git_worktree_list_failed",
    )?;
    let mut set = BTreeSet::new();
    set.insert(canon_project_root.to_path_buf());
    for token in out.split(|&b| b == 0) {
        if let Some(rest) = token.strip_prefix(b"worktree ") {
            let raw = String::from_utf8_lossy(rest);
            let path = Path::new(raw.as_ref());
            if let Ok(canon) = fs::canonicalize(path) {
                set.insert(canon);
            }
        }
    }
    Ok(set)
}

fn resolve_optional_oid(
    worktree: &Path,
    reference: &str,
    deadline: Instant,
) -> Result<Option<String>, &'static str> {
    let out = run_sterile_git_raw(
        worktree,
        "rev-parse",
        &["--verify", "--quiet", reference],
        deadline,
    )
    .map_err(map_git_error)?;
    match out.status {
        Some(0) => {
            let oid = String::from_utf8_lossy(&out.stdout).trim().to_string();
            if is_valid_oid(&oid) {
                Ok(Some(oid))
            } else {
                Err("git_head_failed")
            }
        }
        Some(1) if out.stderr.is_empty() => Ok(None),
        _ => Err("git_head_failed"),
    }
}

fn resolve_base_oid(
    project_root: &Path,
    default_branch: Option<&str>,
    deadline: Instant,
) -> Result<Option<String>, &'static str> {
    if let Some(branch) = default_branch.map(str::trim).filter(|b| !b.is_empty()) {
        if branch.starts_with('-') {
            return Err("invalid_base_branch");
        }
        if branch.starts_with("refs/") {
            return match resolve_optional_oid(project_root, branch, deadline)? {
                Some(oid) => Ok(Some(oid)),
                None => Err("base_branch_missing"),
            };
        }
        let local_ref = format!("refs/heads/{branch}");
        if let Some(oid) = resolve_optional_oid(project_root, &local_ref, deadline)? {
            return Ok(Some(oid));
        }
        let remote_ref = format!("refs/remotes/origin/{branch}");
        return match resolve_optional_oid(project_root, &remote_ref, deadline)? {
            Some(oid) => Ok(Some(oid)),
            None => Err("base_branch_missing"),
        };
    }
    resolve_optional_oid(project_root, "HEAD", deadline)
}

fn resolve_pair_merge_base(
    project_root: &Path,
    oid_a: &str,
    oid_b: &str,
    deadline: Instant,
) -> Result<Option<String>, &'static str> {
    if !is_valid_oid(oid_a) || !is_valid_oid(oid_b) {
        return Err("git_merge_base_failed");
    }
    let out = run_sterile_git_raw(project_root, "merge-base", &[oid_a, oid_b], deadline)
        .map_err(map_git_error)?;
    match out.status {
        Some(0) => {
            let oid = String::from_utf8_lossy(&out.stdout).trim().to_string();
            if is_valid_oid(&oid) {
                Ok(Some(oid))
            } else {
                Err("git_merge_base_failed")
            }
        }
        Some(1) if out.stderr.is_empty() => Ok(None),
        _ => Err("git_merge_base_failed"),
    }
}

fn diff_names_between(
    project_root: &Path,
    base_oid: &str,
    head_oid: &str,
    deadline: Instant,
) -> Result<(BTreeSet<String>, bool), &'static str> {
    if base_oid == head_oid {
        return Ok((BTreeSet::new(), false));
    }
    if !is_valid_oid(base_oid) || !is_valid_oid(head_oid) {
        return Err("git_diff_failed");
    }
    let range = format!("{base_oid}..{head_oid}");
    let out = run_sterile_git_ok(
        project_root,
        "diff",
        &["--name-only", "--no-renames", "-z", &range],
        deadline,
        "git_diff_failed",
    )?;
    let mut paths = BTreeSet::new();
    let mut truncated = false;
    for entry in out.split(|&b| b == 0) {
        if entry.is_empty() {
            continue;
        }
        let raw = String::from_utf8_lossy(entry);
        if let Some(norm) = normalize_modified_path(&raw) {
            insert_bounded(&mut paths, norm, &mut truncated);
        }
    }
    Ok((paths, truncated))
}

fn normalize_modified_path(raw: &str) -> Option<String> {
    let trimmed = raw.trim_start_matches("./").replace('\\', "/");
    if trimmed.is_empty() || is_os_metadata_file(&trimmed) {
        return None;
    }
    Some(trimmed)
}

fn insert_bounded(set: &mut BTreeSet<String>, path: String, truncated: &mut bool) {
    if set.contains(&path) {
        return;
    }
    if set.len() >= MAX_MODIFIED_PATHS_PER_WORKTREE {
        *truncated = true;
        return;
    }
    set.insert(path);
}

fn is_secret_path_for_digest(rel_path: &str) -> bool {
    let mut segs = Vec::new();
    for comp in Path::new(rel_path).components() {
        if let Component::Normal(seg) = comp {
            let Some(text) = seg.to_str() else {
                return true;
            };
            let lower_raw = text;
            if is_allowed_env_template(lower_raw) {
                segs.push(text.to_string());
                continue;
            }
            if is_forbidden_secret_filename(text) {
                return true;
            }
            let lower = strip_backup_suffixes(text);
            if PROTECTED_SETUP_DIRS.contains(&lower.as_str()) || matches_secret_pattern(&lower) {
                return true;
            }
            segs.push(text.to_string());
        }
    }
    is_forbidden_secret_rel_path(&segs)
}

fn hash_uncommitted_file(worktree: &Path, rel: &str, deadline: Instant) -> Option<FileDigest> {
    if Instant::now() >= deadline {
        return None;
    }
    if is_secret_path_for_digest(rel) {
        return None;
    }
    let rel_path = Path::new(rel);
    if rel_path.is_absolute() {
        return None;
    }
    for comp in rel_path.components() {
        if matches!(
            comp,
            Component::ParentDir | Component::RootDir | Component::Prefix(_)
        ) {
            return None;
        }
    }
    let pinned = open_pinned_dir_exact(worktree).ok()?;
    let mut segs = Vec::new();
    for comp in rel_path.components() {
        if let Component::Normal(seg) = comp {
            segs.push(seg.to_str()?);
        }
    }
    let (file_name, parent_segs) = segs.split_last()?;
    let mut current: Option<PinnedDir> = None;
    for seg in parent_segs {
        if Instant::now() >= deadline {
            return None;
        }
        let parent_ref = current.as_ref().unwrap_or(&pinned);
        let st = stat_child_nofollow(parent_ref, seg).ok()?;
        if st.is_symlink || !st.is_dir {
            return None;
        }
        current = Some(open_child_dir_nofollow(parent_ref, seg).ok()?);
    }
    let parent_ref = current.as_ref().unwrap_or(&pinned);
    let st = stat_child_nofollow(parent_ref, file_name).ok()?;
    if st.is_symlink || !st.is_file || st.len > MAX_DIGEST_FILE_BYTES {
        return None;
    }
    let mut file = open_child_file_readonly_nofollow(parent_ref, file_name).ok()?;
    let meta = file.metadata().ok()?;
    if meta.file_type().is_symlink()
        || !meta.file_type().is_file()
        || meta.len() > MAX_DIGEST_FILE_BYTES
        || file_dev_ino(&meta) != (st.dev, st.ino)
    {
        return None;
    }
    let mut hasher = Sha256::new();
    let mut total = 0u64;
    let mut buf = [0u8; 8192];
    loop {
        if Instant::now() >= deadline {
            return None;
        }
        let n = file.read(&mut buf).ok()?;
        if n == 0 {
            break;
        }
        total = total.saturating_add(n as u64);
        if total > MAX_DIGEST_FILE_BYTES {
            return None;
        }
        hasher.update(&buf[..n]);
    }
    Some(hasher.finalize().into())
}

fn measure_worktree_state(
    canon_root: &Path,
    deadline: Instant,
) -> Result<WorktreeMeasurement, &'static str> {
    let mut uncommitted = BTreeSet::new();
    let mut truncated = false;

    let status_out = run_sterile_git_ok(
        canon_root,
        "status",
        &["--porcelain=v1", "-z", "-uall"],
        deadline,
        "git_status_failed",
    )?;
    let parsed = parse_porcelain_v1_z_entries(&status_out);
    for entry in parsed.entries {
        if let Some(norm) = normalize_modified_path(&entry.path) {
            insert_bounded(&mut uncommitted, norm, &mut truncated);
        }
        if let Some(orig) = entry.orig_path
            && let Some(norm) = normalize_modified_path(&orig)
        {
            insert_bounded(&mut uncommitted, norm, &mut truncated);
        }
    }

    let head_oid = resolve_optional_oid(canon_root, "HEAD", deadline)?;
    Ok(WorktreeMeasurement {
        head_oid,
        uncommitted,
        digests: BTreeMap::new(),
        truncated,
    })
}

fn get_or_compute_digest(
    canon_root: &Path,
    measurement: &mut WorktreeMeasurement,
    rel: &str,
    deadline: Instant,
) -> Option<FileDigest> {
    if Instant::now() >= deadline {
        return None;
    }
    if let Some(existing) = measurement.digests.get(rel) {
        return *existing;
    }
    let computed = hash_uncommitted_file(canon_root, rel, deadline);
    measurement.digests.insert(rel.to_string(), computed);
    computed
}

fn session_candidate_dir(session: &SessionRecord) -> Option<PathBuf> {
    if let Some(wt) = session
        .worktree_path
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return Some(PathBuf::from(wt));
    }
    let cwd = session.cwd.trim();
    if cwd.is_empty() || cwd == "." {
        return None;
    }
    Some(PathBuf::from(cwd))
}

fn build_session_summary(info: &SessionWorktreeInfo<'_>) -> WorktreeConflictSession {
    let branch = info
        .session
        .branch
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| sanitize_redacted_display(s, MAX_PATH_CHARS));
    WorktreeConflictSession {
        id: info.session.id.clone(),
        title: sanitize_redacted_display(
            info.session.title.as_deref().unwrap_or(""),
            MAX_TITLE_CHARS,
        ),
        provider: info.session.provider.clone(),
        branch,
        worktree_path: None,
        modified_count: info.modified_count,
    }
}

fn finalize_conflict_lists(
    mut separate: Vec<WorktreeConflictPair>,
    mut same: Vec<WorktreeConflictPair>,
    limit: usize,
) -> (Vec<WorktreeConflictPair>, bool) {
    separate.sort_by(|a, b| {
        a.session_a
            .id
            .cmp(&b.session_a.id)
            .then_with(|| a.session_b.id.cmp(&b.session_b.id))
    });
    same.sort_by(|a, b| {
        a.session_a
            .id
            .cmp(&b.session_a.id)
            .then_with(|| a.session_b.id.cmp(&b.session_b.id))
    });
    let total = separate.len().saturating_add(same.len());
    let overflow = total > limit;
    let mut out = Vec::with_capacity(total.min(limit));
    for pair in separate.into_iter().chain(same) {
        if out.len() >= limit {
            break;
        }
        out.push(pair);
    }
    (out, overflow)
}

fn record_unmeasured_once(
    map: &mut BTreeMap<String, String>,
    session_id: &str,
    reason: &'static str,
) {
    map.entry(session_id.to_string())
        .or_insert_with(|| reason.to_string());
}

fn paths_in_worktree(paths: &BTreeSet<String>, root: &Path) -> BTreeSet<String> {
    paths
        .iter()
        .filter_map(|path| {
            let path = Path::new(path);
            let (folder, real_folder) = path
                .ancestors()
                .skip(1)
                .find_map(|folder| Some((folder, folder.canonicalize().ok()?)))?;
            let real = real_folder.join(path.strip_prefix(folder).ok()?);
            Some(real.strip_prefix(root).ok()?.to_str()?.to_string())
        })
        .collect()
}

fn compute_project_worktree_conflicts_uncached(
    project_id: &str,
    project_root: &Path,
    default_branch: Option<&str>,
    sessions: &[SessionRecord],
    edited: &EditedPaths,
    deadline: Instant,
) -> CachedReport {
    let mut active: Vec<&SessionRecord> = sessions
        .iter()
        .filter(|session| is_active_session(session))
        .collect();
    active.sort_by(|a, b| a.id.cmp(&b.id));

    let active_session_count = active.len();
    let mut truncated = false;
    if active.len() > MAX_SESSIONS_SCANNED {
        active.truncate(MAX_SESSIONS_SCANNED);
        truncated = true;
    }

    let mut unmeasured_map = BTreeMap::new();
    let (canon_project_root, project_common_dir) =
        match resolve_project_identity(project_root, deadline) {
            Ok(pair) => pair,
            Err(reason) => {
                for session in active {
                    record_unmeasured_once(&mut unmeasured_map, &session.id, reason);
                }
                return CachedReport {
                    report: WorktreeConflictsReport {
                        project_id: project_id.to_string(),
                        base_ref: None,
                        class_a: true,
                        active_session_count,
                        conflicts: Vec::new(),
                        unmeasured: unmeasured_map
                            .into_iter()
                            .map(|(session_id, reason)| UnmeasuredSession { session_id, reason })
                            .collect(),
                        truncated,
                    },
                    paths_by_session: BTreeMap::new(),
                };
            }
        };

    let registered_worktrees = match list_registered_worktrees(&canon_project_root, deadline) {
        Ok(set) => set,
        Err(reason) => {
            for session in active {
                record_unmeasured_once(&mut unmeasured_map, &session.id, reason);
            }
            return CachedReport {
                report: WorktreeConflictsReport {
                    project_id: project_id.to_string(),
                    base_ref: None,
                    class_a: true,
                    active_session_count,
                    conflicts: Vec::new(),
                    unmeasured: unmeasured_map
                        .into_iter()
                        .map(|(session_id, reason)| UnmeasuredSession { session_id, reason })
                        .collect(),
                    truncated,
                },
                paths_by_session: BTreeMap::new(),
            };
        }
    };

    let base_oid = match resolve_base_oid(&canon_project_root, default_branch, deadline) {
        Ok(oid) => oid,
        Err(reason) => {
            for session in active {
                record_unmeasured_once(&mut unmeasured_map, &session.id, reason);
            }
            return CachedReport {
                report: WorktreeConflictsReport {
                    project_id: project_id.to_string(),
                    base_ref: None,
                    class_a: true,
                    active_session_count,
                    conflicts: Vec::new(),
                    unmeasured: unmeasured_map
                        .into_iter()
                        .map(|(session_id, reason)| UnmeasuredSession { session_id, reason })
                        .collect(),
                    truncated,
                },
                paths_by_session: BTreeMap::new(),
            };
        }
    };

    let mut cache: BTreeMap<PathBuf, Result<WorktreeMeasurement, &'static str>> = BTreeMap::new();
    let mut identities: HashMap<OsString, Result<(PathBuf, PathBuf), &'static str>> =
        HashMap::new();
    let mut sanitized_paths: HashMap<String, String> = HashMap::new();
    let mut resolved: Vec<(&SessionRecord, PathBuf)> = Vec::new();
    let mut paths_by_session = BTreeMap::new();
    let mut edited_here: HashMap<&str, BTreeSet<String>> = HashMap::new();

    for session in active {
        if Instant::now() >= deadline {
            truncated = true;
            record_unmeasured_once(&mut unmeasured_map, &session.id, "scan_timeout");
            continue;
        }
        let Some(candidate) = session_candidate_dir(session) else {
            record_unmeasured_once(&mut unmeasured_map, &session.id, "no_worktree_path");
            continue;
        };
        let identity = identities
            .entry(candidate.as_os_str().to_os_string())
            .or_insert_with(|| resolve_worktree_identity(&candidate, deadline))
            .clone();
        let (canon_top, common_dir) = match identity {
            Ok(pair) => pair,
            Err(reason) => {
                record_unmeasured_once(&mut unmeasured_map, &session.id, reason);
                continue;
            }
        };
        if common_dir != project_common_dir {
            record_unmeasured_once(&mut unmeasured_map, &session.id, "foreign_repository");
            continue;
        }
        if !registered_worktrees.contains(&canon_top) {
            record_unmeasured_once(&mut unmeasured_map, &session.id, "unregistered_worktree");
            continue;
        }
        cache
            .entry(canon_top.clone())
            .or_insert_with(|| measure_worktree_state(&canon_top, deadline));
        if let Some(Err(reason)) = cache.get(&canon_top) {
            record_unmeasured_once(&mut unmeasured_map, &session.id, reason);
            continue;
        }
        paths_by_session.insert(
            session.id.clone(),
            get_or_sanitize_conflict_path(&mut sanitized_paths, &canon_top.to_string_lossy()),
        );
        if let Some(paths) = edited.get(&session.id) {
            edited_here.insert(session.id.as_str(), paths_in_worktree(paths, &canon_top));
        }
        resolved.push((session, canon_top));
    }

    type DiffCacheEntry = Result<(BTreeSet<String>, bool), &'static str>;
    let mut own_by_head: BTreeMap<String, DiffCacheEntry> = BTreeMap::new();
    if let Some(base) = base_oid.as_deref() {
        let mut unique_heads = BTreeSet::new();
        for (_, root) in &resolved {
            if let Some(Ok(m)) = cache.get(root)
                && let Some(head) = m.head_oid.as_deref()
            {
                unique_heads.insert(head.to_string());
            }
        }
        for head in unique_heads {
            if Instant::now() >= deadline {
                truncated = true;
                own_by_head.insert(head, Err("scan_timeout"));
                continue;
            }
            let own_res = if head == base {
                Ok((BTreeSet::new(), false))
            } else {
                match resolve_pair_merge_base(&canon_project_root, base, &head, deadline) {
                    Ok(Some(mb)) => diff_names_between(&canon_project_root, &mb, &head, deadline),
                    Ok(None) => Err("no_common_ancestor"),
                    Err(reason) => Err(reason),
                }
            };
            own_by_head.insert(head, own_res);
        }
    }

    let mut mb_cache: BTreeMap<(String, String), Result<Option<String>, &'static str>> =
        BTreeMap::new();
    let mut diff_cache: BTreeMap<(String, String), DiffCacheEntry> = BTreeMap::new();
    let mut separate_conflicts = Vec::new();
    let mut same_conflicts = Vec::new();

    for i in 0..resolved.len() {
        let (sess_a, root_a) = &resolved[i];
        let (head_a, uncomm_a, trunc_ua) = match cache.get(root_a) {
            Some(Ok(m)) => (m.head_oid.clone(), m.uncommitted.clone(), m.truncated),
            _ => continue,
        };
        if trunc_ua {
            truncated = true;
        }
        let own_a = match head_a.as_deref().and_then(|h| own_by_head.get(h)) {
            Some(Ok((set, trunc))) => {
                if *trunc {
                    truncated = true;
                }
                set.clone()
            }
            Some(Err(reason)) => {
                record_unmeasured_once(&mut unmeasured_map, &sess_a.id, reason);
                continue;
            }
            None => BTreeSet::new(),
        };
        let mut combined_a = BTreeSet::new();
        for p in own_a.iter().chain(uncomm_a.iter()) {
            insert_bounded(&mut combined_a, p.clone(), &mut truncated);
        }

        for (sess_b, root_b) in resolved.iter().skip(i + 1) {
            if Instant::now() >= deadline {
                truncated = true;
                record_unmeasured_once(&mut unmeasured_map, &sess_a.id, "scan_timeout");
                record_unmeasured_once(&mut unmeasured_map, &sess_b.id, "scan_timeout");
                continue;
            }
            let same_worktree = root_a == root_b;
            let (mod_count_a, mod_count_b, overlap_page) = if same_worktree {
                let (Some(edited_a), Some(edited_b)) = (
                    edited_here.get(sess_a.id.as_str()),
                    edited_here.get(sess_b.id.as_str()),
                ) else {
                    continue;
                };
                let uncommitted = |path: &&String| uncomm_a.contains(*path);
                let shared = edited_a
                    .intersection(edited_b)
                    .filter(uncommitted)
                    .map(|path| get_or_sanitize_conflict_path(&mut sanitized_paths, path))
                    .collect();
                (
                    edited_a.iter().filter(uncommitted).count(),
                    edited_b.iter().filter(uncommitted).count(),
                    take_overlap_page(shared),
                )
            } else {
                let (head_b, uncomm_b, trunc_ub) = match cache.get(root_b) {
                    Some(Ok(m)) => (m.head_oid.clone(), m.uncommitted.clone(), m.truncated),
                    _ => continue,
                };
                if trunc_ub {
                    truncated = true;
                }
                let own_b = match head_b.as_deref().and_then(|h| own_by_head.get(h)) {
                    Some(Ok((set, trunc))) => {
                        if *trunc {
                            truncated = true;
                        }
                        set.clone()
                    }
                    Some(Err(reason)) => {
                        record_unmeasured_once(&mut unmeasured_map, &sess_b.id, reason);
                        continue;
                    }
                    None => BTreeSet::new(),
                };
                let mut combined_b = BTreeSet::new();
                for p in own_b.iter().chain(uncomm_b.iter()) {
                    insert_bounded(&mut combined_b, p.clone(), &mut truncated);
                }

                let mut candidate_paths = BTreeSet::new();
                for path in combined_a.intersection(&combined_b) {
                    insert_bounded(&mut candidate_paths, path.clone(), &mut truncated);
                }
                if candidate_paths.is_empty() {
                    continue;
                }

                let needs_committed_check = candidate_paths
                    .iter()
                    .any(|p| own_a.contains(p) || own_b.contains(p));
                let (eff_a, eff_b) = if !needs_committed_check {
                    (BTreeSet::new(), BTreeSet::new())
                } else {
                    match (head_a.as_deref(), head_b.as_deref()) {
                        (Some(ha), Some(hb)) if ha == hb => (BTreeSet::new(), BTreeSet::new()),
                        (Some(ha), Some(hb)) => {
                            let mb_key = if ha <= hb {
                                (ha.to_string(), hb.to_string())
                            } else {
                                (hb.to_string(), ha.to_string())
                            };
                            let mb_res = mb_cache
                                .entry(mb_key)
                                .or_insert_with(|| {
                                    resolve_pair_merge_base(&canon_project_root, ha, hb, deadline)
                                })
                                .clone();
                            match mb_res {
                                Ok(Some(mb)) => {
                                    let key_a = (mb.clone(), ha.to_string());
                                    let diff_a = diff_cache
                                        .entry(key_a)
                                        .or_insert_with(|| {
                                            diff_names_between(
                                                &canon_project_root,
                                                &mb,
                                                ha,
                                                deadline,
                                            )
                                        })
                                        .clone();
                                    let key_b = (mb.clone(), hb.to_string());
                                    let diff_b = diff_cache
                                        .entry(key_b)
                                        .or_insert_with(|| {
                                            diff_names_between(
                                                &canon_project_root,
                                                &mb,
                                                hb,
                                                deadline,
                                            )
                                        })
                                        .clone();
                                    match (diff_a, diff_b) {
                                        (Ok((set_a, trunc_a)), Ok((set_b, trunc_b))) => {
                                            if trunc_a || trunc_b {
                                                truncated = true;
                                            }
                                            let ea = own_a.intersection(&set_a).cloned().collect();
                                            let eb = own_b.intersection(&set_b).cloned().collect();
                                            (ea, eb)
                                        }
                                        (Err(reason), _) | (_, Err(reason)) => {
                                            record_unmeasured_once(
                                                &mut unmeasured_map,
                                                &sess_a.id,
                                                reason,
                                            );
                                            record_unmeasured_once(
                                                &mut unmeasured_map,
                                                &sess_b.id,
                                                reason,
                                            );
                                            continue;
                                        }
                                    }
                                }
                                Ok(None) => {
                                    record_unmeasured_once(
                                        &mut unmeasured_map,
                                        &sess_a.id,
                                        "no_common_ancestor",
                                    );
                                    record_unmeasured_once(
                                        &mut unmeasured_map,
                                        &sess_b.id,
                                        "no_common_ancestor",
                                    );
                                    continue;
                                }
                                Err(reason) => {
                                    record_unmeasured_once(&mut unmeasured_map, &sess_a.id, reason);
                                    record_unmeasured_once(&mut unmeasured_map, &sess_b.id, reason);
                                    continue;
                                }
                            }
                        }
                        _ => (own_a.clone(), own_b.clone()),
                    }
                };

                let mut raw_overlap = BTreeSet::new();
                for path in &candidate_paths {
                    let hit = (eff_a.contains(path) && eff_b.contains(path))
                        || (eff_a.contains(path) && uncomm_b.contains(path))
                        || (eff_b.contains(path) && uncomm_a.contains(path))
                        || (uncomm_a.contains(path) && uncomm_b.contains(path));
                    if hit {
                        raw_overlap.insert(path.clone());
                    }
                }

                let mut overlap = BTreeSet::new();
                for path in raw_overlap {
                    if Instant::now() >= deadline {
                        truncated = true;
                        record_unmeasured_once(&mut unmeasured_map, &sess_a.id, "scan_timeout");
                        record_unmeasured_once(&mut unmeasured_map, &sess_b.id, "scan_timeout");
                        break;
                    }
                    let digest_a = match cache.get_mut(root_a) {
                        Some(Ok(m)) => get_or_compute_digest(root_a, m, &path, deadline),
                        _ => None,
                    };
                    if Instant::now() >= deadline {
                        truncated = true;
                        record_unmeasured_once(&mut unmeasured_map, &sess_a.id, "scan_timeout");
                        record_unmeasured_once(&mut unmeasured_map, &sess_b.id, "scan_timeout");
                        break;
                    }
                    let digest_b = match cache.get_mut(root_b) {
                        Some(Ok(m)) => get_or_compute_digest(root_b, m, &path, deadline),
                        _ => None,
                    };
                    if Instant::now() >= deadline {
                        truncated = true;
                        record_unmeasured_once(&mut unmeasured_map, &sess_a.id, "scan_timeout");
                        record_unmeasured_once(&mut unmeasured_map, &sess_b.id, "scan_timeout");
                        break;
                    }
                    if let (Some(da), Some(db)) = (digest_a, digest_b)
                        && da == db
                    {
                        continue;
                    }
                    overlap.insert(get_or_sanitize_conflict_path(&mut sanitized_paths, &path));
                }

                (
                    combined_a.len(),
                    combined_b.len(),
                    take_overlap_page(overlap),
                )
            };

            let (overlapping_count, overlapping_paths) = overlap_page;
            if overlapping_count == 0 {
                continue;
            }
            let pair_truncated = overlapping_count > MAX_OVERLAPPING_PATHS_PER_PAIR;
            if pair_truncated {
                truncated = true;
            }
            let info_a = SessionWorktreeInfo {
                session: sess_a,
                modified_count: mod_count_a,
            };
            let info_b = SessionWorktreeInfo {
                session: sess_b,
                modified_count: mod_count_b,
            };
            let pair = WorktreeConflictPair {
                session_a: build_session_summary(&info_a),
                session_b: build_session_summary(&info_b),
                same_worktree,
                overlapping_paths,
                overlapping_count,
                truncated: pair_truncated,
            };
            if same_worktree {
                same_conflicts.push(pair);
            } else {
                separate_conflicts.push(pair);
            }
        }
    }

    let (conflicts, overflow) =
        finalize_conflict_lists(separate_conflicts, same_conflicts, MAX_CONFLICT_PAIRS);
    if overflow {
        truncated = true;
    }

    let unmeasured = unmeasured_map
        .into_iter()
        .map(|(session_id, reason)| UnmeasuredSession { session_id, reason })
        .collect();

    CachedReport {
        report: WorktreeConflictsReport {
            project_id: project_id.to_string(),
            base_ref: base_oid,
            class_a: true,
            active_session_count,
            conflicts,
            unmeasured,
            truncated,
        },
        paths_by_session,
    }
}

pub fn detect_project_worktree_conflicts(
    project_id: &str,
    project_root: &Path,
    default_branch: Option<&str>,
    sessions: &[SessionRecord],
    edited: &EditedPaths,
    include_worktree_paths: bool,
) -> WorktreeConflictsReport {
    let canon_root = fs::canonicalize(project_root).unwrap_or_else(|_| project_root.to_path_buf());
    let key = (project_id.to_string(), canon_root);
    let (slot, is_leader) = {
        let mut map = active_project_scans()
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if let Some(existing) = map.get(&key) {
            (Arc::clone(existing), false)
        } else {
            let created = Arc::new(SingleFlightSlot::new());
            map.insert(key.clone(), Arc::clone(&created));
            (created, true)
        }
    };

    if !is_leader {
        if let Some(cached) = slot.wait_timeout(PROJECT_SCAN_DEADLINE) {
            return apply_worktree_path_visibility(cached, include_worktree_paths);
        }
        let mut active_ids: Vec<String> = sessions
            .iter()
            .filter(|s| is_active_session(s))
            .map(|s| s.id.clone())
            .collect();
        active_ids.sort();
        return WorktreeConflictsReport {
            project_id: project_id.to_string(),
            base_ref: None,
            class_a: true,
            active_session_count: active_ids.len(),
            conflicts: Vec::new(),
            unmeasured: active_ids
                .into_iter()
                .map(|session_id| UnmeasuredSession {
                    session_id,
                    reason: "scan_timeout".to_string(),
                })
                .collect(),
            truncated: true,
        };
    }

    let mut guard = FlightGuard {
        key,
        slot,
        completed: false,
    };
    let deadline = Instant::now() + PROJECT_SCAN_DEADLINE;
    let cached = compute_project_worktree_conflicts_uncached(
        project_id,
        project_root,
        default_branch,
        sessions,
        edited,
        deadline,
    );
    let out = apply_worktree_path_visibility(
        CachedReport {
            report: cached.report.clone(),
            paths_by_session: cached.paths_by_session.clone(),
        },
        include_worktree_paths,
    );
    guard.complete(cached);
    out
}

fn strip_backup_suffixes(name: &str) -> String {
    let mut lower = name.to_ascii_lowercase();
    loop {
        if let Some(stripped) = lower.strip_suffix('~') {
            lower = stripped.to_string();
            continue;
        }
        let mut stripped_any = false;
        for suffix in [".bak", ".old", ".orig", ".tmp", ".backup", ".swp"] {
            if let Some(stripped) = lower.strip_suffix(suffix) {
                lower = stripped.to_string();
                stripped_any = true;
                break;
            }
        }
        if !stripped_any {
            break;
        }
    }
    lower
}

fn is_allowed_env_template(lower: &str) -> bool {
    matches!(lower, ".env.example" | ".env.sample" | ".env.template")
}

fn matches_secret_pattern(lower: &str) -> bool {
    if lower == ".env" || lower.starts_with(".env") || lower.ends_with(".env") {
        return true;
    }
    if lower.starts_with("id_rsa")
        || lower.starts_with("id_ed25519")
        || lower.starts_with("id_ecdsa")
        || lower.starts_with("id_dsa")
    {
        return true;
    }
    if lower.starts_with("secrets")
        || lower.starts_with("secret")
        || lower.starts_with("credentials")
    {
        return true;
    }
    if lower.contains(".tfvars") {
        return true;
    }
    matches!(lower, ".pgpass" | ".vault-token")
        || lower.starts_with(".envrc")
        || lower.starts_with(".npmrc")
        || lower.starts_with(".netrc")
        || lower.starts_with(".pypirc")
        || lower.starts_with(".git-credentials")
}

fn is_forbidden_secret_segment(segment: &str) -> bool {
    if !segment.is_ascii() {
        return true;
    }
    if is_allowed_env_template(segment) {
        return false;
    }
    let lower = strip_backup_suffixes(segment);
    if is_forbidden_secret_filename(segment) {
        return true;
    }
    matches_secret_pattern(&lower)
}

fn is_forbidden_secret_rel_path(segs: &[String]) -> bool {
    let lower: Vec<String> = segs.iter().map(|s| s.to_ascii_lowercase()).collect();
    if lower.len() >= 2 && lower[0] == ".config" && lower[1] == "gh" {
        return true;
    }
    if lower.len() >= 2 && lower[0] == ".cargo" && lower[1].starts_with("credentials") {
        return true;
    }
    false
}

fn parse_safe_setup_segments(raw: &str) -> Result<Vec<String>, &'static str> {
    if raw.is_empty() || raw != raw.trim() {
        return Err("invalid_path");
    }
    if raw.starts_with('/')
        || raw.starts_with('\\')
        || raw.contains('\\')
        || raw.chars().any(char::is_control)
    {
        return Err("invalid_path");
    }
    let path = Path::new(raw);
    if path.is_absolute() {
        return Err("invalid_path");
    }
    let mut segs = Vec::new();
    for comp in path.components() {
        match comp {
            Component::Normal(seg) => {
                let text = seg.to_str().ok_or("invalid_path")?;
                if text.is_empty() || matches!(text, "." | "..") || !text.is_ascii() {
                    return Err("invalid_path");
                }
                let lower = text.to_ascii_lowercase();
                if PROTECTED_SETUP_DIRS.contains(&lower.as_str()) {
                    return Err("protected_dir");
                }
                if is_forbidden_secret_segment(text) {
                    return Err("secret_path");
                }
                segs.push(text.to_string());
            }
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err("invalid_path");
            }
        }
    }
    if segs.is_empty() {
        return Err("invalid_path");
    }
    if is_forbidden_secret_rel_path(&segs) {
        return Err("secret_path");
    }
    Ok(segs)
}

fn check_setup_file_content(bytes: &[u8]) -> Result<(), &'static str> {
    let verdict = match std::str::from_utf8(bytes) {
        Ok(text) => inspect_text_for_persistence(text),
        Err(_) => {
            let lossy = String::from_utf8_lossy(bytes);
            inspect_text_for_persistence(&lossy)
        }
    };
    match verdict {
        SecretVerdict::Clean => Ok(()),
        SecretVerdict::Indeterminate { .. } => Err("content_unverifiable"),
        _ => Err("secret_content_detected"),
    }
}

fn read_source_setup_file_nofollow(
    source_root: &PinnedDir,
    segs: &[String],
    remaining_budget: u64,
) -> Result<Vec<u8>, &'static str> {
    let (file_name, parent_segs) = segs.split_last().ok_or("invalid_path")?;
    let mut current: Option<PinnedDir> = None;
    for seg in parent_segs {
        let parent_ref = current.as_ref().unwrap_or(source_root);
        let st = match stat_child_nofollow(parent_ref, seg) {
            Ok(st) => st,
            Err(err) if is_eloop_error(&err) => return Err("symlink_rejected"),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Err("missing"),
            Err(_) => return Err("io_error"),
        };
        if st.is_symlink {
            return Err("symlink_rejected");
        }
        if !st.is_dir {
            return Err("not_regular_file");
        }
        let next = match open_child_dir_nofollow(parent_ref, seg) {
            Ok(dir) => dir,
            Err(err) if is_eloop_error(&err) => return Err("symlink_rejected"),
            Err(_) => return Err("io_error"),
        };
        current = Some(next);
    }

    let parent_ref = current.as_ref().unwrap_or(source_root);
    let lstat = match stat_child_nofollow(parent_ref, file_name) {
        Ok(st) => st,
        Err(err) if is_eloop_error(&err) => return Err("symlink_rejected"),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Err("missing"),
        Err(_) => return Err("io_error"),
    };
    if lstat.is_symlink {
        return Err("symlink_rejected");
    }
    if !lstat.is_file {
        return Err("not_regular_file");
    }
    if lstat.nlink > 1 {
        return Err("hardlink_rejected");
    }
    if lstat.len > MAX_SETUP_FILE_BYTES {
        return Err("file_too_large");
    }
    if lstat.len > remaining_budget {
        return Err("total_size_exceeded");
    }

    let file = match open_child_file_readonly_nofollow(parent_ref, file_name) {
        Ok(file) => file,
        Err(err) if is_eloop_error(&err) => return Err("symlink_rejected"),
        Err(_) => return Err("io_error"),
    };
    let open_meta = file.metadata().map_err(|_| "io_error")?;
    if open_meta.file_type().is_symlink() {
        return Err("symlink_rejected");
    }
    if !open_meta.file_type().is_file() {
        return Err("not_regular_file");
    }
    if !is_nlink_single(&open_meta) {
        return Err("hardlink_rejected");
    }
    if file_dev_ino(&open_meta) != (lstat.dev, lstat.ino) {
        return Err("source_changed");
    }
    if open_meta.len() > MAX_SETUP_FILE_BYTES {
        return Err("file_too_large");
    }
    if open_meta.len() > remaining_budget {
        return Err("total_size_exceeded");
    }
    if !source_root.matches_live_path() {
        return Err("source_changed");
    }

    let read_cap = MAX_SETUP_FILE_BYTES.min(remaining_budget);
    let mut bytes = Vec::new();
    file.take(read_cap.saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(|_| "io_error")?;
    if (bytes.len() as u64) > MAX_SETUP_FILE_BYTES {
        return Err("file_too_large");
    }
    if (bytes.len() as u64) > remaining_budget {
        return Err("total_size_exceeded");
    }
    check_setup_file_content(&bytes)?;
    Ok(bytes)
}

fn write_dest_setup_file_nofollow(
    dest_root: &PinnedDir,
    segs: &[String],
    bytes: &[u8],
) -> Result<(), &'static str> {
    let (file_name, parent_segs) = segs.split_last().ok_or("invalid_path")?;
    let mut current: Option<PinnedDir> = None;
    for seg in parent_segs {
        let parent_ref = current.as_ref().unwrap_or(dest_root);
        let next = match stat_child_nofollow(parent_ref, seg) {
            Ok(st) if st.is_symlink => return Err("symlink_rejected"),
            Ok(st) if !st.is_dir => return Err("destination_unsafe"),
            Ok(_) => open_child_dir_nofollow(parent_ref, seg).map_err(|err| {
                if is_eloop_error(&err) {
                    "symlink_rejected"
                } else {
                    "io_error"
                }
            })?,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                ensure_child_dir_0700(parent_ref, seg).map_err(|err| {
                    if is_eloop_error(&err) {
                        "symlink_rejected"
                    } else {
                        "io_error"
                    }
                })?
            }
            Err(err) if is_eloop_error(&err) => return Err("symlink_rejected"),
            Err(_) => return Err("io_error"),
        };
        current = Some(next);
    }

    let parent_ref = current.as_ref().unwrap_or(dest_root);
    match stat_child_nofollow(parent_ref, file_name) {
        Ok(st) if st.is_symlink => return Err("symlink_rejected"),
        Ok(_) => return Err("destination_exists"),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
        Err(err) if is_eloop_error(&err) => return Err("symlink_rejected"),
        Err(_) => return Err("io_error"),
    }

    if !dest_root.matches_live_path() {
        return Err("destination_unsafe");
    }
    let mut out = create_new_child_file_0600(parent_ref, file_name).map_err(|err| {
        if is_eloop_error(&err) {
            "symlink_rejected"
        } else if err.kind() == std::io::ErrorKind::AlreadyExists {
            "destination_exists"
        } else {
            "io_error"
        }
    })?;
    let (created_dev, created_ino) = out.metadata().map(|m| file_dev_ino(&m)).unwrap_or((0, 0));
    if out.write_all(bytes).is_err() || out.sync_all().is_err() {
        drop(out);
        let _ = unlink_child_verified(parent_ref, file_name, created_dev, created_ino);
        return Err("io_error");
    }
    Ok(())
}

pub fn copy_non_secret_setup_files(
    source_root: &Path,
    dest_root: &Path,
    setup_files: &[String],
) -> SetupCopyReport {
    copy_non_secret_setup_files_with_flag(source_root, dest_root, setup_files, is_class_b_off())
}

fn reject_all(setup_files: &[String], reason: &'static str) -> SetupCopyReport {
    SetupCopyReport {
        disabled: false,
        copied: Vec::new(),
        rejected: setup_files
            .iter()
            .map(|raw| RejectedSetupFile {
                path: sanitize_conflict_path(raw),
                reason,
            })
            .collect(),
    }
}

pub fn copy_non_secret_setup_files_with_flag(
    source_root: &Path,
    dest_root: &Path,
    setup_files: &[String],
    class_b_off: bool,
) -> SetupCopyReport {
    if class_b_off || setup_files.is_empty() {
        return SetupCopyReport {
            disabled: class_b_off,
            copied: Vec::new(),
            rejected: Vec::new(),
        };
    }

    #[cfg(not(unix))]
    {
        let _ = (source_root, dest_root);
        return reject_all(setup_files, "platform_unsupported");
    }

    #[cfg(unix)]
    {
        let src_pinned = match open_pinned_dir_exact(source_root) {
            Ok(dir) => dir,
            Err(err) if is_eloop_error(&err) => return reject_all(setup_files, "symlink_rejected"),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                return reject_all(setup_files, "missing");
            }
            Err(err) if err.kind() == std::io::ErrorKind::NotADirectory => {
                return reject_all(setup_files, "not_regular_file");
            }
            Err(_) => return reject_all(setup_files, "io_error"),
        };

        let dst_pinned = match open_pinned_dir_exact(dest_root) {
            Ok(dir) => dir,
            Err(err) if is_eloop_error(&err) => {
                return reject_all(setup_files, "destination_unsafe");
            }
            Err(_) => return reject_all(setup_files, "destination_unsafe"),
        };

        let mut copied = Vec::new();
        let mut rejected = Vec::new();
        let mut total_bytes = 0u64;
        let mut seen = BTreeSet::new();

        for (idx, raw) in setup_files.iter().enumerate() {
            let display_path = sanitize_conflict_path(raw);
            if idx >= MAX_SETUP_FILES {
                rejected.push(RejectedSetupFile {
                    path: display_path,
                    reason: "too_many_files",
                });
                continue;
            }
            let segs = match parse_safe_setup_segments(raw) {
                Ok(segs) => segs,
                Err(reason) => {
                    rejected.push(RejectedSetupFile {
                        path: display_path,
                        reason,
                    });
                    continue;
                }
            };
            let norm = segs.join("/");
            if !seen.insert(norm.clone()) {
                continue;
            }
            let remaining = MAX_SETUP_TOTAL_BYTES.saturating_sub(total_bytes);
            let bytes = match read_source_setup_file_nofollow(&src_pinned, &segs, remaining) {
                Ok(bytes) => bytes,
                Err(reason) => {
                    rejected.push(RejectedSetupFile {
                        path: sanitize_conflict_path(&norm),
                        reason,
                    });
                    continue;
                }
            };
            if let Err(reason) = write_dest_setup_file_nofollow(&dst_pinned, &segs, &bytes) {
                rejected.push(RejectedSetupFile {
                    path: sanitize_conflict_path(&norm),
                    reason,
                });
                continue;
            }
            total_bytes = total_bytes.saturating_add(bytes.len() as u64);
            copied.push(norm);
        }

        SetupCopyReport {
            disabled: false,
            copied,
            rejected,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::providers::SupportedProvider;

    const SHARED: &str = "src/shared.rs";

    fn git(dir: &Path, args: &[&str]) -> String {
        let out = git_std_command()
            .args(args)
            .current_dir(dir)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .output()
            .expect("run git");
        assert!(
            out.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    }

    struct RepoFixture {
        base: PathBuf,
    }

    impl RepoFixture {
        fn new() -> Self {
            let base = std::env::temp_dir().join(format!("af-d28c5-{}", uuid::Uuid::new_v4()));
            let repo = base.join("repo");
            fs::create_dir_all(repo.join("src")).expect("mkdir src");
            fs::write(repo.join(SHARED), "pub fn shared() {}\n").expect("write shared");
            fs::write(repo.join("src/a.rs"), "pub fn a() {}\n").expect("write a");
            fs::write(repo.join("src/b.rs"), "pub fn b() {}\n").expect("write b");
            git(&repo, &["init", "-q", "-b", "main"]);
            git(&repo, &["config", "user.name", "Test"]);
            git(&repo, &["config", "user.email", "test@example.com"]);
            git(&repo, &["add", "."]);
            git(&repo, &["commit", "-q", "-m", "init"]);
            Self { base }
        }

        fn repo(&self) -> PathBuf {
            self.base.join("repo")
        }

        fn add_worktree(&self, name: &str) -> PathBuf {
            let wt = self.base.join(name);
            let branch = format!("wt-{name}");
            git(
                &self.repo(),
                &[
                    "worktree",
                    "add",
                    "-q",
                    "-b",
                    &branch,
                    &wt.display().to_string(),
                    "main",
                ],
            );
            wt
        }

        fn add_worktree_from(&self, name: &str, start_ref: &str) -> PathBuf {
            let wt = self.base.join(name);
            let branch = format!("wt-{name}");
            git(
                &self.repo(),
                &[
                    "worktree",
                    "add",
                    "-q",
                    "-b",
                    &branch,
                    &wt.display().to_string(),
                    start_ref,
                ],
            );
            wt
        }

        fn edit(&self, wt: &Path, rel: &str, content: &str) {
            let path = wt.join(rel);
            fs::create_dir_all(path.parent().expect("parent")).expect("mkdir parent");
            fs::write(path, content).expect("write file");
        }
    }

    impl Drop for RepoFixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.base);
        }
    }

    fn make_session(
        id: &str,
        title: &str,
        provider: &str,
        workdir: &Path,
        status: &str,
        archived_at: Option<&str>,
    ) -> SessionRecord {
        SessionRecord {
            id: id.to_string(),
            project_id: Some("proj-1".to_string()),
            role: "agent".to_string(),
            parent_session_id: None,
            started_by: serde_json::json!({}),
            purpose: String::new(),
            work_key: String::new(),
            scope: serde_json::json!({}),
            progress: None,
            title: Some(title.to_string()),
            provider: provider.to_string(),
            account_id: None,
            model: None,
            effort: None,
            service_tier: None,
            autonomy: "normal".to_string(),
            effective_autonomy: None,
            plan_mode: false,
            checks: None,
            status: status.to_string(),
            cwd: workdir.display().to_string(),
            worktree_path: Some(workdir.display().to_string()),
            branch: Some(format!("br-{id}")),
            base_branch: Some("main".to_string()),
            issue: None,
            pr: None,
            resume_token: None,
            runner_id: None,
            automation_run_id: None,
            root_thread_id: None,
            created_at: "2026-12-27T00:00:00.000Z".to_string(),
            updated_at: "2026-12-27T00:00:00.000Z".to_string(),
            ended_at: None,
            archived_at: archived_at.map(ToString::to_string),
            pinned_at: None,
            worktree_removed_at: None,
            forked_from: None,
            af_run: None,
            af_task: None,
            af_attempt: None,
            result: None,
            start_error: None,
            mcp_servers: None,
            af_run_compat: None,
            af_scope: None,
            session_mode: None,
            lens: None,
            start_meta: None,
        }
    }

    fn recorded(session_ids: &[&str], folder: &Path, files: &[&str]) -> EditedPaths {
        let paths: BTreeSet<String> = files
            .iter()
            .map(|file| folder.join(file).to_string_lossy().into_owned())
            .collect();
        session_ids
            .iter()
            .map(|id| ((*id).to_string(), paths.clone()))
            .collect()
    }

    #[test]
    fn unship_trigger_documents_class_b_off_parity() {
        assert!(UNSHIP_TRIGGER.contains("AFDESK_B_OFF=1"));
        assert!(is_class_b_off_value(Some("1")));
        assert!(is_class_b_off_value(Some(" 1 ")));
        assert!(!is_class_b_off_value(Some("0")));
        assert!(!is_class_b_off_value(None));
    }

    #[test]
    fn detects_overlapping_committed_and_uncommitted_edits_for_every_provider() {
        let fx = RepoFixture::new();
        let wt_a = fx.add_worktree("a");
        let wt_b = fx.add_worktree("b");
        let wt_c = fx.add_worktree("c");
        fx.edit(&wt_a, SHARED, "pub fn shared() { let _ = 1; }\n");
        git(&wt_a, &["commit", "-q", "-am", "edit shared"]);
        fx.edit(&wt_b, SHARED, "pub fn shared() { let _ = 2; }\n");
        fx.edit(&wt_c, "src/b.rs", "pub fn b() { let _ = 1; }\n");

        let mut providers: Vec<&str> = SupportedProvider::ALL.iter().map(|p| p.id()).collect();
        providers.push("future-unknown-cli");

        for (idx, provider_a) in providers.iter().enumerate() {
            let provider_b = providers[(idx + 1) % providers.len()];
            let sessions = vec![
                make_session("s-a", "Task A", provider_a, &wt_a, "running", None),
                make_session("s-b", "Task B", provider_b, &wt_b, "idle", None),
                make_session("s-c", "Task C", provider_a, &wt_c, "running", None),
            ];
            let report = detect_project_worktree_conflicts(
                "proj-1",
                &fx.repo(),
                Some("main"),
                &sessions,
                &EditedPaths::new(),
                true,
            );
            assert!(report.class_a);
            assert_eq!(report.active_session_count, 3);
            assert_eq!(report.conflicts.len(), 1, "{provider_a} vs {provider_b}");
            let pair = &report.conflicts[0];
            assert_eq!(pair.session_a.id, "s-a");
            assert_eq!(pair.session_b.id, "s-b");
            assert!(!pair.same_worktree);
            assert_eq!(pair.overlapping_paths, vec![SHARED]);
            assert_eq!(pair.overlapping_count, 1);
            assert!(!pair.truncated);
            assert!(pair.session_a.worktree_path.is_some());
        }
    }

    #[test]
    fn derived_unmodified_fork_and_identical_uncommitted_files_do_not_conflict() {
        let fx = RepoFixture::new();
        let wt_a = fx.add_worktree("a");
        fx.edit(&wt_a, SHARED, "pub fn shared() { let _ = 10; }\n");
        git(&wt_a, &["commit", "-q", "-am", "wt-a edit"]);
        let wt_fork = fx.add_worktree_from("fork", "wt-a");

        let sessions = vec![
            make_session("s-a", "A", "codex", &wt_a, "running", None),
            make_session("s-fork", "Fork", "claude", &wt_fork, "idle", None),
        ];
        let fork_report = detect_project_worktree_conflicts(
            "proj-1",
            &fx.repo(),
            Some("main"),
            &sessions,
            &EditedPaths::new(),
            true,
        );
        assert!(fork_report.conflicts.is_empty(), "{fork_report:?}");

        fx.edit(&wt_a, "local.cfg", "same=1\n");
        fx.edit(&wt_fork, "local.cfg", "same=1\n");
        let same_report = detect_project_worktree_conflicts(
            "proj-1",
            &fx.repo(),
            Some("main"),
            &sessions,
            &EditedPaths::new(),
            true,
        );
        assert!(same_report.conflicts.is_empty(), "{same_report:?}");

        fx.edit(&wt_fork, "local.cfg", "diff=2\n");
        let diff_report = detect_project_worktree_conflicts(
            "proj-1",
            &fx.repo(),
            Some("main"),
            &sessions,
            &EditedPaths::new(),
            true,
        );
        assert_eq!(diff_report.conflicts.len(), 1);
        assert_eq!(
            diff_report.conflicts[0].overlapping_paths,
            vec!["local.cfg"]
        );
    }

    #[test]
    fn project_subdir_does_not_escape_to_parent_repo() {
        let fx = RepoFixture::new();
        let sub = fx.repo().join("src");
        let wt_a = fx.add_worktree("a");
        fx.edit(&wt_a, SHARED, "changed\n");
        let sessions = vec![make_session("s-a", "A", "codex", &wt_a, "running", None)];
        let report = detect_project_worktree_conflicts(
            "proj-sub",
            &sub,
            Some("main"),
            &sessions,
            &EditedPaths::new(),
            true,
        );
        assert!(report.conflicts.is_empty());
        assert_eq!(report.unmeasured.len(), 1);
        assert_eq!(report.unmeasured[0].reason, "project_not_git_repo_root");
    }

    #[test]
    fn unborn_repo_detects_uncommitted_overlap_without_errors() {
        let base = std::env::temp_dir().join(format!("af-d28c5-unborn-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&base).expect("mkdir");
        git(&base, &["init", "-q", "-b", "main"]);
        fs::write(base.join("draft.txt"), "hello\n").expect("write");
        let sessions = vec![
            make_session("s-1", "One", "codex", &base, "running", None),
            make_session("s-2", "Two", "claude", &base, "running", None),
        ];
        let report = detect_project_worktree_conflicts(
            "proj-u",
            &base,
            None,
            &sessions,
            &recorded(&["s-1", "s-2"], &base, &["draft.txt"]),
            true,
        );
        assert!(report.base_ref.is_none());
        assert!(report.unmeasured.is_empty());
        assert_eq!(report.conflicts.len(), 1);
        assert!(report.conflicts[0].same_worktree);
        assert_eq!(report.conflicts[0].overlapping_paths, vec!["draft.txt"]);
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn conflict_priority_prefers_separate_worktrees_and_sets_exact_truncated_flag() {
        let make_pair = |a: &str, b: &str, same_worktree: bool| WorktreeConflictPair {
            session_a: WorktreeConflictSession {
                id: a.to_string(),
                title: a.to_string(),
                provider: "codex".to_string(),
                branch: None,
                worktree_path: None,
                modified_count: 1,
            },
            session_b: WorktreeConflictSession {
                id: b.to_string(),
                title: b.to_string(),
                provider: "claude".to_string(),
                branch: None,
                worktree_path: None,
                modified_count: 1,
            },
            same_worktree,
            overlapping_paths: vec![SHARED.to_string()],
            overlapping_count: 1,
            truncated: false,
        };
        let sep = vec![make_pair("sep-a", "sep-b", false)];
        let same_exact = vec![make_pair("same-a", "same-b", true)];
        let (exact_list, exact_trunc) = finalize_conflict_lists(sep.clone(), same_exact, 2);
        assert!(!exact_trunc);
        assert_eq!(exact_list.len(), 2);
        assert!(!exact_list[0].same_worktree);
        assert!(exact_list[1].same_worktree);

        let same_over = vec![
            make_pair("same-1", "same-2", true),
            make_pair("same-3", "same-4", true),
        ];
        let (over_list, over_trunc) = finalize_conflict_lists(sep, same_over, 2);
        assert!(over_trunc);
        assert_eq!(over_list.len(), 2);
        assert_eq!(over_list[0].session_a.id, "sep-a");
        assert_eq!(over_list[1].session_a.id, "same-1");
    }

    #[test]
    fn non_overlapping_and_archived_or_deleted_sessions_produce_no_conflicts() {
        let fx = RepoFixture::new();
        let wt_a = fx.add_worktree("a");
        let wt_b = fx.add_worktree("b");
        let wt_arch = fx.add_worktree("arch");
        let wt_del = fx.add_worktree("del");
        fx.edit(&wt_a, "src/a.rs", "changed a\n");
        fx.edit(&wt_b, "src/b.rs", "changed b\n");
        fx.edit(&wt_arch, "src/a.rs", "archived change\n");
        fx.edit(&wt_del, "src/a.rs", "deleted change\n");

        let sessions = vec![
            make_session("s-a", "A", "codex", &wt_a, "running", None),
            make_session("s-b", "B", "claude", &wt_b, "running", None),
            make_session(
                "s-arch",
                "Arch",
                "codex",
                &wt_arch,
                "idle",
                Some("2026-12-27T01:00:00.000Z"),
            ),
            make_session("s-del", "Del", "codex", &wt_del, "deleted", None),
        ];
        let report = detect_project_worktree_conflicts(
            "proj-1",
            &fx.repo(),
            Some("main"),
            &sessions,
            &EditedPaths::new(),
            false,
        );
        assert_eq!(report.active_session_count, 2);
        assert!(report.conflicts.is_empty());
    }

    #[test]
    fn foreign_repo_session_is_unmeasured_and_restricted_view_omits_paths() {
        let fx = RepoFixture::new();
        let other_fx = RepoFixture::new();
        let wt_a = fx.add_worktree("a");
        let wt_b = fx.add_worktree("b");
        fx.edit(&wt_a, SHARED, "a\n");
        fx.edit(&wt_b, SHARED, "b\n");
        other_fx.edit(&other_fx.repo(), SHARED, "foreign\n");

        let secret_token = ["ghp", "_", &"a".repeat(30)].concat();
        let sessions = vec![
            make_session(
                "s-a",
                &format!("token {secret_token}"),
                "codex",
                &wt_a,
                "running",
                None,
            ),
            make_session("s-b", "Peer", "claude", &wt_b, "running", None),
            make_session(
                "s-foreign",
                "Foreign",
                "claude",
                &other_fx.repo(),
                "running",
                None,
            ),
        ];
        let report = detect_project_worktree_conflicts(
            "proj-1",
            &fx.repo(),
            Some("main"),
            &sessions,
            &EditedPaths::new(),
            false,
        );
        assert_eq!(report.conflicts.len(), 1);
        assert!(report.conflicts[0].session_a.worktree_path.is_none());
        assert!(report.conflicts[0].session_b.worktree_path.is_none());
        assert!(!report.conflicts[0].session_a.title.contains(&secret_token));
        assert_eq!(report.unmeasured.len(), 1);
        assert_eq!(report.unmeasured[0].session_id, "s-foreign");
        assert_eq!(report.unmeasured[0].reason, "foreign_repository");
    }

    #[test]
    fn same_worktree_dirty_sessions_report_same_worktree_flag() {
        let fx = RepoFixture::new();
        fs::create_dir(fx.repo().join("gone")).expect("mkdir gone");
        fx.edit(&fx.repo(), "gone/old.rs", "old\n");
        git(&fx.repo(), &["add", "."]);
        git(&fx.repo(), &["commit", "-q", "-m", "add gone"]);
        fs::remove_dir_all(fx.repo().join("gone")).expect("remove gone");
        fx.edit(&fx.repo(), SHARED, "dirty\n");
        let sessions = vec![
            make_session("s-1", "One", "codex", &fx.repo(), "running", None),
            make_session("s-2", "Two", "claude", &fx.repo(), "running", None),
            make_session("s-3", "Only reads", "grok", &fx.repo(), "running", None),
        ];
        let report = detect_project_worktree_conflicts(
            "proj-1",
            &fx.repo(),
            Some("main"),
            &sessions,
            &recorded(
                &["s-1", "s-2"],
                &fx.repo(),
                &[SHARED, "gone/old.rs", "src/a.rs"],
            ),
            true,
        );
        assert_eq!(report.conflicts.len(), 1);
        assert!(report.conflicts[0].same_worktree);
        assert_eq!(report.conflicts[0].session_a.id, "s-1");
        assert_eq!(report.conflicts[0].session_b.id, "s-2");
        assert_eq!(
            report.conflicts[0].overlapping_paths,
            vec!["gone/old.rs", SHARED]
        );
        assert_eq!(report.conflicts[0].session_a.modified_count, 2);
        assert_eq!(report.conflicts[0].session_b.modified_count, 2);
    }

    #[test]
    fn shared_folder_identity_is_resolved_once_per_scan_and_again_next_scan() {
        let fx = RepoFixture::new();
        let repo = fx.repo();
        fx.edit(&repo, ".gitattributes", "probe.txt filter=probe\n");
        fx.edit(&repo, "probe.txt", "one\n");
        git(&repo, &["add", "."]);
        git(&repo, &["commit", "-q", "-m", "probe"]);
        let probe = "if [ -d nested ]; then rmdir nested; fi; cat";
        git(&repo, &["config", "filter.probe.clean", probe]);
        let nested = repo.join("nested");
        fs::create_dir(&nested).expect("mkdir nested");
        fx.edit(&repo, "probe.txt", "two\n");
        let sessions = vec![
            make_session("s-1", "One", "codex", &nested, "running", None),
            make_session("s-2", "Two", "claude", &nested, "running", None),
            make_session("s-3", "Three", "agy", &nested, "running", None),
        ];
        let edited = recorded(&["s-1", "s-2", "s-3"], &repo, &["probe.txt"]);
        let scan = || {
            detect_project_worktree_conflicts(
                "proj-1",
                &repo,
                Some("main"),
                &sessions,
                &edited,
                true,
            )
        };

        let first = scan();
        assert!(!nested.exists());
        assert!(first.unmeasured.is_empty(), "{:?}", first.unmeasured);
        assert_eq!(first.conflicts.len(), 3);
        for pair in &first.conflicts {
            assert_eq!(pair.overlapping_paths, vec!["probe.txt"]);
            assert_eq!(pair.overlapping_count, 1);
        }

        let second = scan();
        let reasons: Vec<&str> = second
            .unmeasured
            .iter()
            .map(|entry| entry.reason.as_str())
            .collect();
        assert_eq!(reasons, vec!["worktree_missing"; 3]);
    }

    #[cfg(unix)]
    #[test]
    fn mixed_shared_and_separate_worktrees_keep_pairs_and_raw_symlink_check() {
        let fx = RepoFixture::new();
        let wt_a = fx.add_worktree("a");
        let wt_b = fx.add_worktree("b");
        fx.edit(&wt_a, SHARED, "a\n");
        fx.edit(&wt_a, "src/a.rs", "a\n");
        fx.edit(&wt_b, SHARED, "b\n");
        let link = fx.base.join("link");
        std::os::unix::fs::symlink(&wt_a, &link).expect("symlink");
        let sessions = vec![
            make_session("s-1", "One", "codex", &wt_a, "running", None),
            make_session("s-2", "Two", "claude", &wt_b, "running", None),
            make_session("s-3", "Three", "codex", &link.join(""), "running", None),
            make_session("s-4", "Four", "codex", &link, "running", None),
        ];
        let report = detect_project_worktree_conflicts(
            "proj-1",
            &fx.repo(),
            Some("main"),
            &sessions,
            &recorded(&["s-1", "s-3"], &wt_a, &[SHARED, "src/a.rs"]),
            true,
        );
        let pairs: Vec<(&str, &str, bool, usize)> = report
            .conflicts
            .iter()
            .map(|pair| {
                (
                    pair.session_a.id.as_str(),
                    pair.session_b.id.as_str(),
                    pair.same_worktree,
                    pair.overlapping_count,
                )
            })
            .collect();
        assert_eq!(
            pairs,
            vec![
                ("s-1", "s-2", false, 1),
                ("s-2", "s-3", false, 1),
                ("s-1", "s-3", true, 2),
            ]
        );
        assert_eq!(report.unmeasured.len(), 1);
        assert_eq!(report.unmeasured[0].session_id, "s-4");
        assert_eq!(report.unmeasured[0].reason, "worktree_unsafe");
    }

    #[test]
    fn setup_guard_blocks_secrets_unicode_content_symlinks_traversal_hardlinks_and_oversized() {
        let fx = RepoFixture::new();
        let src = fx.base.join("src_root");
        let dst = fx.base.join("dst_root");
        let outside = fx.base.join("outside.txt");
        let outside_dir = fx.base.join("outside_dir");
        fs::create_dir_all(src.join("upper")).expect("mkdir src upper");
        fs::create_dir_all(src.join("sub")).expect("mkdir src sub");
        fs::create_dir_all(src.join("config")).expect("mkdir src config");
        fs::create_dir_all(src.join("android")).expect("mkdir src android");
        fs::create_dir_all(src.join(".git")).expect("mkdir src .git");
        fs::create_dir_all(src.join(".docker")).expect("mkdir src .docker");
        fs::create_dir_all(src.join(".config/gh")).expect("mkdir src .config/gh");
        fs::create_dir_all(src.join(".cargo")).expect("mkdir src .cargo");
        fs::create_dir_all(src.join("node_modules")).expect("mkdir node_modules");
        fs::create_dir_all(&outside_dir).expect("mkdir outside_dir");
        fs::create_dir_all(&dst).expect("mkdir dst");
        fs::write(&outside, "outside").expect("write outside");
        fs::write(outside_dir.join("inner.txt"), "escaped").expect("write inner");

        let safe_files = [
            (".tool-versions", "rust 1.101.0\n"),
            (".nvmrc", "22\n"),
            ("config/tsconfig.local.json", "{}\n"),
            (".env.example", "FOO=bar\n"),
            (".env.sample", "BAR=baz\n"),
            (".env.template", "BAZ=qux\n"),
        ];
        for (rel, body) in safe_files {
            fs::write(src.join(rel), body).expect("write safe");
        }
        fs::write(dst.join("existing.txt"), "keep-me\n").expect("write existing");
        fs::write(src.join("existing.txt"), "overwrite-attempt\n").expect("write src existing");

        let secret_files = [
            ".env",
            "upper/.ENV.EXAMPLE",
            ".env.example.bak",
            ".env-private",
            ".env.dist",
            "app.env",
            "sub/.env.local",
            "id_rsa",
            "id_rsa.pub",
            "secrets.json",
            "secret.txt",
            "credentials.json",
            "config/secrets.yaml",
            ".config/gh/hosts.yml",
            ".cargo/credentials.toml",
            ".pgpass",
            ".vault-token",
            "prod.tfvars",
            "prod.tfvars.local",
            ".npmrc",
            ".netrc",
            "android/key.properties",
            "cert.pem",
            "priv.key",
            "app.p12",
            "app.pfx",
            "release.jks",
        ];
        for rel in secret_files {
            fs::write(src.join(rel), "SECRET=1\n").expect("write secret");
        }

        let token = ["ghp", "_", &"a".repeat(30)].concat();
        fs::write(src.join("notes.txt"), format!("leaked={token}\n")).expect("write leaky");
        fs::write(src.join("jsonc.json"), "{ invalid json\n").expect("write jsonc");
        fs::write(src.join(".git/config"), "[core]\n").expect("write git config");
        fs::write(src.join(".docker/config.json"), "{}\n").expect("write docker cfg");
        fs::write(src.join("node_modules/x"), "pkg\n").expect("write pkg");
        fs::write(
            src.join("big.txt"),
            vec![b'x'; (MAX_SETUP_FILE_BYTES + 1) as usize],
        )
        .expect("write big");
        fs::write(src.join("orig.txt"), "data").expect("write orig");
        fs::hard_link(src.join("orig.txt"), src.join("hard.txt")).expect("hardlink");
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(&outside, src.join("sym.txt")).expect("symlink");
            std::os::unix::fs::symlink(&outside_dir, src.join("symdir")).expect("symlink dir");
            std::os::unix::fs::symlink(&outside, dst.join("dssymb.txt")).expect("dst symlink");
            fs::write(src.join("dssymb.txt"), "safe").expect("write src dssymb");
        }

        let unicode_paths = ["ſecrets.json", "id_rſa", "priv.\u{212A}ey", ".ßh/x"];

        let mut batch_secrets: Vec<String> =
            safe_files.iter().map(|(p, _)| (*p).to_string()).collect();
        batch_secrets.extend(secret_files.iter().take(26).map(|p| (*p).to_string()));
        assert!(batch_secrets.len() <= MAX_SETUP_FILES);

        let mut batch_guards: Vec<String> = secret_files
            .iter()
            .skip(26)
            .map(|p| (*p).to_string())
            .collect();
        batch_guards.extend([
            "ſecrets.json".to_string(),
            "id_rſa".to_string(),
            "priv.\u{212A}ey".to_string(),
            ".ßh/x".to_string(),
            "existing.txt".to_string(),
            "notes.txt".to_string(),
            "jsonc.json".to_string(),
            "../outside.txt".to_string(),
            outside.display().to_string(),
            ".git/config".to_string(),
            ".docker/config.json".to_string(),
            "node_modules/x".to_string(),
            "big.txt".to_string(),
            "hard.txt".to_string(),
            "sym.txt".to_string(),
            "symdir/inner.txt".to_string(),
            "dssymb.txt".to_string(),
        ]);
        assert!(batch_guards.len() <= MAX_SETUP_FILES);

        let disabled = copy_non_secret_setup_files_with_flag(&src, &dst, &batch_secrets, true);
        assert!(disabled.disabled);
        assert!(disabled.copied.is_empty());
        assert!(!dst.join(".tool-versions").exists());

        #[cfg(not(unix))]
        {
            let non_unix = copy_non_secret_setup_files_with_flag(&src, &dst, &batch_secrets, false);
            assert!(non_unix.copied.is_empty());
            assert!(
                non_unix
                    .rejected
                    .iter()
                    .all(|r| r.reason == "platform_unsupported")
            );
        }

        #[cfg(unix)]
        {
            let report_secrets =
                copy_non_secret_setup_files_with_flag(&src, &dst, &batch_secrets, false);
            assert!(!report_secrets.disabled);
            assert_eq!(
                report_secrets.copied,
                vec![
                    ".tool-versions",
                    ".nvmrc",
                    "config/tsconfig.local.json",
                    ".env.example",
                    ".env.sample",
                    ".env.template",
                ],
                "rejected={:?}",
                report_secrets.rejected
            );
            let secret_reason_for = |target: &str| {
                report_secrets
                    .rejected
                    .iter()
                    .find(|r| r.path == target)
                    .map(|r| r.reason)
            };
            for rel in secret_files.iter().take(26) {
                assert_eq!(secret_reason_for(rel), Some("secret_path"), "{rel}");
                assert!(!dst.join(rel).exists(), "{rel} must not be copied");
            }

            let report_guards =
                copy_non_secret_setup_files_with_flag(&src, &dst, &batch_guards, false);
            assert!(
                report_guards.copied.is_empty(),
                "copied={:?}",
                report_guards.copied
            );
            assert_eq!(
                fs::read_to_string(dst.join("existing.txt")).expect("read existing"),
                "keep-me\n"
            );
            let reason_for = |target: &str| {
                report_guards
                    .rejected
                    .iter()
                    .find(|r| r.path == target)
                    .map(|r| r.reason)
            };
            for rel in secret_files.iter().skip(26) {
                assert_eq!(reason_for(rel), Some("secret_path"), "{rel}");
                assert!(!dst.join(rel).exists(), "{rel} must not be copied");
            }
            for rel in unicode_paths {
                assert_eq!(reason_for(rel), Some("invalid_path"), "{rel}");
            }
            assert_eq!(reason_for("existing.txt"), Some("destination_exists"));
            assert_eq!(reason_for("notes.txt"), Some("secret_content_detected"));
            assert_eq!(reason_for("jsonc.json"), Some("content_unverifiable"));
            assert_eq!(reason_for("../outside.txt"), Some("invalid_path"));
            assert_eq!(
                reason_for(&outside.display().to_string()),
                Some("invalid_path")
            );
            assert_eq!(reason_for(".git/config"), Some("protected_dir"));
            assert_eq!(reason_for(".docker/config.json"), Some("protected_dir"));
            assert_eq!(reason_for("node_modules/x"), Some("protected_dir"));
            assert_eq!(reason_for("big.txt"), Some("file_too_large"));
            assert_eq!(reason_for("hard.txt"), Some("hardlink_rejected"));
            assert_eq!(reason_for("sym.txt"), Some("symlink_rejected"));
            assert_eq!(reason_for("symdir/inner.txt"), Some("symlink_rejected"));
            assert_eq!(reason_for("dssymb.txt"), Some("symlink_rejected"));
        }
    }

    #[test]
    fn setup_guard_rejects_too_many_files() {
        let fx = RepoFixture::new();
        let src = fx.base.join("src_many");
        let dst = fx.base.join("dst_many");
        fs::create_dir_all(&src).expect("mkdir src");
        fs::create_dir_all(&dst).expect("mkdir dst");
        let mut requested = Vec::new();
        for i in 0..(MAX_SETUP_FILES + 2) {
            let name = format!("f{i}.txt");
            fs::write(src.join(&name), "ok").expect("write");
            requested.push(name);
        }
        let report = copy_non_secret_setup_files_with_flag(&src, &dst, &requested, false);
        #[cfg(unix)]
        {
            assert_eq!(report.copied.len(), MAX_SETUP_FILES);
            assert_eq!(report.rejected.len(), 2);
            assert!(report.rejected.iter().all(|r| r.reason == "too_many_files"));
        }
        #[cfg(not(unix))]
        {
            assert!(report.copied.is_empty());
            assert!(
                report
                    .rejected
                    .iter()
                    .all(|r| r.reason == "platform_unsupported")
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn main_advance_and_committed_identical_bytes_and_hangul_dedupe_behave_accurately() {
        let fx = RepoFixture::new();
        let wt_a = fx.add_worktree("a");
        let wt_b = fx.add_worktree("b");

        fx.edit(&fx.repo(), SHARED, "pub fn shared() { let _ = 99; }\n");
        git(&fx.repo(), &["commit", "-q", "-am", "main moves on"]);

        let sessions = vec![
            make_session("s-a", "A", "codex", &wt_a, "running", None),
            make_session("s-b", "B", "claude", &wt_b, "running", None),
        ];
        let after_main_move = detect_project_worktree_conflicts(
            "proj-m",
            &fx.repo(),
            Some("main"),
            &sessions,
            &EditedPaths::new(),
            true,
        );
        assert!(after_main_move.conflicts.is_empty(), "{after_main_move:?}");

        fx.edit(&wt_a, "src/a.rs", "pub fn a() { let _ = 7; }\n");
        git(&wt_a, &["commit", "-q", "-am", "a edit"]);
        fx.edit(&wt_b, "src/a.rs", "pub fn a() { let _ = 7; }\n");
        git(&wt_b, &["commit", "-q", "-am", "b same edit"]);
        let same_committed = detect_project_worktree_conflicts(
            "proj-m",
            &fx.repo(),
            Some("main"),
            &sessions,
            &EditedPaths::new(),
            true,
        );
        assert!(same_committed.conflicts.is_empty(), "{same_committed:?}");

        fx.edit(&wt_a, "설계문서.md", "same content\n");
        fx.edit(&wt_b, "설계문서.md", "same content\n");
        let same_hangul = detect_project_worktree_conflicts(
            "proj-m",
            &fx.repo(),
            Some("main"),
            &sessions,
            &EditedPaths::new(),
            true,
        );
        assert!(same_hangul.conflicts.is_empty(), "{same_hangul:?}");

        fx.edit(&wt_b, "설계문서.md", "different content\n");
        let diff_hangul = detect_project_worktree_conflicts(
            "proj-m",
            &fx.repo(),
            Some("main"),
            &sessions,
            &EditedPaths::new(),
            true,
        );
        assert_eq!(diff_hangul.conflicts.len(), 1);
        assert_eq!(
            diff_hangul.conflicts[0].overlapping_paths,
            vec!["설계문서.md"]
        );
    }

    #[test]
    fn derived_session_editing_parents_committed_file_does_not_conflict() {
        let fx = RepoFixture::new();
        let wt_a = fx.add_worktree("a");
        fx.edit(&wt_a, SHARED, "pub fn shared() { let _ = 1; }\n");
        git(&wt_a, &["commit", "-q", "-am", "a commits shared"]);
        let wt_f = fx.add_worktree_from("f", "wt-a");
        fx.edit(&wt_f, SHARED, "pub fn shared() { let _ = 2; }\n");

        let sessions = vec![
            make_session("s-a", "A", "codex", &wt_a, "idle", None),
            make_session("s-f", "F", "claude", &wt_f, "running", None),
        ];
        let report_same_head = detect_project_worktree_conflicts(
            "proj-df",
            &fx.repo(),
            Some("main"),
            &sessions,
            &EditedPaths::new(),
            true,
        );
        assert!(
            report_same_head.conflicts.is_empty(),
            "{report_same_head:?}"
        );

        fx.edit(&wt_f, "src/b.rs", "pub fn b() { let _ = 3; }\n");
        git(&wt_f, &["add", "src/b.rs"]);
        git(&wt_f, &["commit", "-q", "-m", "f commits unrelated"]);
        let report_child_ahead = detect_project_worktree_conflicts(
            "proj-df",
            &fx.repo(),
            Some("main"),
            &sessions,
            &EditedPaths::new(),
            true,
        );
        assert!(
            report_child_ahead.conflicts.is_empty(),
            "{report_child_ahead:?}"
        );
    }

    #[test]
    fn missing_configured_base_branch_is_reported_in_unmeasured() {
        let fx = RepoFixture::new();
        let wt_a = fx.add_worktree("a");
        let sessions = vec![make_session("s-a", "A", "codex", &wt_a, "running", None)];
        let report = detect_project_worktree_conflicts(
            "proj-base",
            &fx.repo(),
            Some("no-such-branch"),
            &sessions,
            &EditedPaths::new(),
            true,
        );
        assert!(report.base_ref.is_none());
        assert_eq!(report.unmeasured.len(), 1);
        assert_eq!(report.unmeasured[0].reason, "base_branch_missing");
    }

    #[test]
    fn single_flight_key_isolates_projects_and_mobile_waiter_omits_paths() {
        let fx = RepoFixture::new();
        let wt_a = fx.add_worktree("a");
        let wt_b = fx.add_worktree("b");
        fx.edit(&wt_a, SHARED, "a\n");
        fx.edit(&wt_b, SHARED, "b\n");
        let s_p1 = vec![
            make_session("p1-a", "P1 A", "codex", &wt_a, "running", None),
            make_session("p1-b", "P1 B", "claude", &wt_b, "running", None),
        ];
        let s_p2 = vec![
            make_session("p2-a", "P2 A", "codex", &wt_a, "running", None),
            make_session("p2-b", "P2 B", "claude", &wt_b, "running", None),
        ];
        let repo_p1 = fx.repo();
        let repo_p2 = fx.repo();
        let t1 = thread::spawn(move || {
            detect_project_worktree_conflicts(
                "proj-one",
                &repo_p1,
                Some("main"),
                &s_p1,
                &EditedPaths::new(),
                true,
            )
        });
        let t2 = thread::spawn(move || {
            detect_project_worktree_conflicts(
                "proj-two",
                &repo_p2,
                Some("main"),
                &s_p2,
                &EditedPaths::new(),
                false,
            )
        });
        let r1 = t1.join().expect("p1");
        let r2 = t2.join().expect("p2");
        assert_eq!(r1.project_id, "proj-one");
        assert_eq!(r1.conflicts[0].session_a.id, "p1-a");
        assert!(r1.conflicts[0].session_a.worktree_path.is_some());
        assert_eq!(r2.project_id, "proj-two");
        assert_eq!(r2.conflicts[0].session_a.id, "p2-a");
        assert!(r2.conflicts[0].session_a.worktree_path.is_none());

        let canon = fs::canonicalize(fx.repo()).expect("canon");
        let shared_key = ("proj-shared".to_string(), canon.clone());
        let slot = Arc::new(SingleFlightSlot::new());
        {
            let mut map = active_project_scans()
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            map.insert(shared_key.clone(), Arc::clone(&slot));
        }
        let repo_waiter = fx.repo();
        let waiter_sessions = vec![
            make_session("w-a", "W A", "codex", &wt_a, "running", None),
            make_session("w-b", "W B", "claude", &wt_b, "running", None),
        ];
        let waiter = thread::spawn(move || {
            detect_project_worktree_conflicts(
                "proj-shared",
                &repo_waiter,
                Some("main"),
                &waiter_sessions,
                &EditedPaths::new(),
                false,
            )
        });
        let leader_cached = compute_project_worktree_conflicts_uncached(
            "proj-shared",
            &fx.repo(),
            Some("main"),
            &[
                make_session("w-a", "W A", "codex", &wt_a, "running", None),
                make_session("w-b", "W B", "claude", &wt_b, "running", None),
            ],
            &EditedPaths::new(),
            Instant::now() + PROJECT_SCAN_DEADLINE,
        );
        let leader_report = apply_worktree_path_visibility(
            CachedReport {
                report: leader_cached.report.clone(),
                paths_by_session: leader_cached.paths_by_session.clone(),
            },
            true,
        );
        {
            let mut map = active_project_scans()
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            map.remove(&shared_key);
        }
        slot.finish(Some(leader_cached));
        let waiter_report = waiter.join().expect("waiter");
        assert!(leader_report.conflicts[0].session_a.worktree_path.is_some());
        assert!(waiter_report.conflicts[0].session_a.worktree_path.is_none());
        assert!(waiter_report.conflicts[0].session_b.worktree_path.is_none());
        assert_eq!(waiter_report.project_id, "proj-shared");
    }
}
