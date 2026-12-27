use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};
use std::process::Stdio;
use std::thread;
use std::time::{Duration, Instant};

use af_desk_db::models::SessionRecord;
use af_redact::redact_sensitive_text_untruncated;
use serde::{Deserialize, Serialize};

use crate::artifact_security::{
    PinnedDir, create_new_child_file_0600, ensure_child_dir_0700, file_dev_ino, is_eloop_error,
    is_forbidden_secret_filename, is_nlink_single, open_child_dir_nofollow,
    open_child_file_readonly_nofollow, open_pinned_dir, stat_child_nofollow,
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
const MAX_GIT_STDOUT_BYTES: usize = 4 * 1024 * 1024;
const MAX_GIT_STDERR_BYTES: usize = 64 * 1024;
const MAX_TITLE_CHARS: usize = 160;
const MAX_PATH_CHARS: usize = 512;
const OS_METADATA_FILES: [&str; 3] = [".DS_Store", "Thumbs.db", "desktop.ini"];
const PROTECTED_SETUP_DIRS: [&str; 7] = [
    ".git",
    ".agent-flow",
    ".ssh",
    ".aws",
    ".gnupg",
    ".kube",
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

struct WorktreeMeasurement {
    paths: BTreeSet<String>,
    truncated: bool,
}

struct SessionWorktreeInfo<'a> {
    session: &'a SessionRecord,
    canon_root: PathBuf,
    measurement: &'a WorktreeMeasurement,
}

enum GitError {
    Failed,
    Timeout,
    Spawn,
    OutputTooLarge,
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
    let cleaned: String = redacted
        .chars()
        .filter(|c| !c.is_control())
        .take(MAX_PATH_CHARS)
        .collect();
    cleaned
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

fn run_sterile_git_bounded(
    worktree: &Path,
    subcommand: &str,
    args: &[&str],
    timeout: Duration,
) -> Result<Vec<u8>, GitError> {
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

    let mut child = cmd.spawn().map_err(|_| GitError::Spawn)?;
    let stdout_pipe = child.stdout.take();
    let stderr_pipe = child.stderr.take();

    let stdout_handle = thread::spawn(move || match stdout_pipe {
        Some(pipe) => read_bounded(pipe, MAX_GIT_STDOUT_BYTES),
        None => (Vec::new(), false),
    });
    let stderr_handle = thread::spawn(move || match stderr_pipe {
        Some(pipe) => read_bounded(pipe, MAX_GIT_STDERR_BYTES),
        None => (Vec::new(), false),
    });

    let deadline = Instant::now() + timeout;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => {
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    let _ = stdout_handle.join();
                    let _ = stderr_handle.join();
                    return Err(GitError::Timeout);
                }
                thread::sleep(Duration::from_millis(5));
            }
            Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                let _ = stdout_handle.join();
                let _ = stderr_handle.join();
                return Err(GitError::Spawn);
            }
        }
    };

    let (stdout, stdout_exceeded) = stdout_handle.join().unwrap_or_default();
    let _ = stderr_handle.join();
    if stdout_exceeded {
        return Err(GitError::OutputTooLarge);
    }
    if !status.success() {
        return Err(GitError::Failed);
    }
    Ok(stdout)
}

fn has_symlink_git_entry(dir: &Path) -> bool {
    matches!(
        fs::symlink_metadata(dir.join(".git")),
        Ok(meta) if meta.file_type().is_symlink()
    )
}

fn resolve_worktree_identity(dir: &Path) -> Result<(PathBuf, PathBuf), &'static str> {
    let dir_meta = fs::symlink_metadata(dir).map_err(|_| "worktree_missing")?;
    if dir_meta.file_type().is_symlink() || !dir_meta.is_dir() {
        return Err("worktree_unsafe");
    }
    let top_raw =
        run_sterile_git_bounded(dir, "rev-parse", &["--show-toplevel"], DEFAULT_GIT_TIMEOUT)
            .map_err(|err| match err {
                GitError::Timeout => "git_timeout",
                GitError::OutputTooLarge => "git_output_too_large",
                GitError::Spawn => "git_unavailable",
                GitError::Failed => "not_git_worktree",
            })?;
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

    let common_raw = run_sterile_git_bounded(
        &canon_top,
        "rev-parse",
        &["--git-common-dir"],
        DEFAULT_GIT_TIMEOUT,
    )
    .map_err(|_| "git_common_dir_unavailable")?;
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

fn resolve_base_oid(project_root: &Path, default_branch: Option<&str>) -> Option<String> {
    if let Some(branch) = default_branch.map(str::trim).filter(|b| !b.is_empty())
        && !branch.starts_with('-')
    {
        let full_ref = if branch.starts_with("refs/") {
            branch.to_string()
        } else {
            format!("refs/heads/{branch}")
        };
        if let Ok(out) = run_sterile_git_bounded(
            project_root,
            "rev-parse",
            &["--verify", "--quiet", &full_ref],
            DEFAULT_GIT_TIMEOUT,
        ) {
            let oid = String::from_utf8_lossy(&out).trim().to_string();
            if is_valid_oid(&oid) {
                return Some(oid);
            }
        }
    }
    let out = run_sterile_git_bounded(
        project_root,
        "rev-parse",
        &["--verify", "--quiet", "HEAD"],
        DEFAULT_GIT_TIMEOUT,
    )
    .ok()?;
    let oid = String::from_utf8_lossy(&out).trim().to_string();
    is_valid_oid(&oid).then_some(oid)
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

fn measure_worktree_modified_paths(
    canon_root: &Path,
    base_oid: Option<&str>,
) -> Result<WorktreeMeasurement, &'static str> {
    let mut paths = BTreeSet::new();
    let mut truncated = false;

    let status_out = run_sterile_git_bounded(
        canon_root,
        "status",
        &["--porcelain=v1", "-z", "-uall"],
        DEFAULT_GIT_TIMEOUT,
    )
    .map_err(|err| match err {
        GitError::Timeout => "git_timeout",
        GitError::OutputTooLarge => "git_output_too_large",
        GitError::Spawn => "git_unavailable",
        GitError::Failed => "git_status_failed",
    })?;
    let parsed = parse_porcelain_v1_z_entries(&status_out);
    for entry in parsed.entries {
        if let Some(norm) = normalize_modified_path(&entry.path) {
            insert_bounded(&mut paths, norm, &mut truncated);
        }
        if let Some(orig) = entry.orig_path
            && let Some(norm) = normalize_modified_path(&orig)
        {
            insert_bounded(&mut paths, norm, &mut truncated);
        }
    }

    if let Some(base) = base_oid
        && is_valid_oid(base)
        && let Ok(head_out) = run_sterile_git_bounded(
            canon_root,
            "rev-parse",
            &["--verify", "--quiet", "HEAD"],
            DEFAULT_GIT_TIMEOUT,
        )
    {
        let head = String::from_utf8_lossy(&head_out).trim().to_string();
        if is_valid_oid(&head)
            && let Ok(mb_out) = run_sterile_git_bounded(
                canon_root,
                "merge-base",
                &[&head, base],
                DEFAULT_GIT_TIMEOUT,
            )
        {
            let mb = String::from_utf8_lossy(&mb_out).trim().to_string();
            if is_valid_oid(&mb) && mb != head {
                let range = format!("{mb}..{head}");
                if let Ok(diff_out) = run_sterile_git_bounded(
                    canon_root,
                    "diff",
                    &["--name-only", "--no-renames", "-z", &range],
                    DEFAULT_GIT_TIMEOUT,
                ) {
                    for entry in diff_out.split(|&b| b == 0) {
                        if entry.is_empty() {
                            continue;
                        }
                        let raw = String::from_utf8_lossy(entry);
                        if let Some(norm) = normalize_modified_path(&raw) {
                            insert_bounded(&mut paths, norm, &mut truncated);
                        }
                    }
                }
            }
        }
    }

    Ok(WorktreeMeasurement { paths, truncated })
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

fn build_session_summary(
    info: &SessionWorktreeInfo<'_>,
    include_worktree_paths: bool,
) -> WorktreeConflictSession {
    let branch = info
        .session
        .branch
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| sanitize_redacted_display(s, MAX_PATH_CHARS));
    let worktree_path =
        include_worktree_paths.then(|| sanitize_conflict_path(&info.canon_root.to_string_lossy()));
    WorktreeConflictSession {
        id: info.session.id.clone(),
        title: sanitize_redacted_display(
            info.session.title.as_deref().unwrap_or(""),
            MAX_TITLE_CHARS,
        ),
        provider: info.session.provider.clone(),
        branch,
        worktree_path,
        modified_count: info.measurement.paths.len(),
    }
}

pub fn detect_project_worktree_conflicts(
    project_id: &str,
    project_root: &Path,
    default_branch: Option<&str>,
    sessions: &[SessionRecord],
    include_worktree_paths: bool,
) -> WorktreeConflictsReport {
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

    let mut unmeasured = Vec::new();
    let Ok((canon_project_root, project_common_dir)) = resolve_worktree_identity(project_root)
    else {
        return WorktreeConflictsReport {
            project_id: project_id.to_string(),
            base_ref: None,
            class_a: true,
            active_session_count,
            conflicts: Vec::new(),
            unmeasured: active
                .into_iter()
                .map(|session| UnmeasuredSession {
                    session_id: session.id.clone(),
                    reason: "project_not_git_repo".to_string(),
                })
                .collect(),
            truncated,
        };
    };

    let base_oid = resolve_base_oid(&canon_project_root, default_branch);
    let mut cache: BTreeMap<PathBuf, Result<WorktreeMeasurement, &'static str>> = BTreeMap::new();
    let mut resolved: Vec<(&SessionRecord, PathBuf)> = Vec::new();

    for session in active {
        let Some(candidate) = session_candidate_dir(session) else {
            unmeasured.push(UnmeasuredSession {
                session_id: session.id.clone(),
                reason: "no_worktree_path".to_string(),
            });
            continue;
        };
        let (canon_top, common_dir) = match resolve_worktree_identity(&candidate) {
            Ok(pair) => pair,
            Err(reason) => {
                unmeasured.push(UnmeasuredSession {
                    session_id: session.id.clone(),
                    reason: reason.to_string(),
                });
                continue;
            }
        };
        if common_dir != project_common_dir {
            unmeasured.push(UnmeasuredSession {
                session_id: session.id.clone(),
                reason: "foreign_repository".to_string(),
            });
            continue;
        }
        cache
            .entry(canon_top.clone())
            .or_insert_with(|| measure_worktree_modified_paths(&canon_top, base_oid.as_deref()));
        if let Some(Err(reason)) = cache.get(&canon_top) {
            unmeasured.push(UnmeasuredSession {
                session_id: session.id.clone(),
                reason: (*reason).to_string(),
            });
            continue;
        }
        resolved.push((session, canon_top));
    }

    let mut conflicts = Vec::new();
    for i in 0..resolved.len() {
        let (sess_a, root_a) = &resolved[i];
        let Some(Ok(meas_a)) = cache.get(root_a) else {
            continue;
        };
        if meas_a.truncated {
            truncated = true;
        }
        if meas_a.paths.is_empty() {
            continue;
        }
        for (sess_b, root_b) in resolved.iter().skip(i + 1) {
            let Some(Ok(meas_b)) = cache.get(root_b) else {
                continue;
            };
            if meas_b.paths.is_empty() {
                continue;
            }
            let mut overlap = BTreeSet::new();
            for path in meas_a.paths.intersection(&meas_b.paths) {
                overlap.insert(sanitize_conflict_path(path));
            }
            if overlap.is_empty() {
                continue;
            }
            if conflicts.len() >= MAX_CONFLICT_PAIRS {
                truncated = true;
                break;
            }
            let overlapping_count = overlap.len();
            let pair_truncated = overlapping_count > MAX_OVERLAPPING_PATHS_PER_PAIR;
            if pair_truncated {
                truncated = true;
            }
            let overlapping_paths: Vec<String> = overlap
                .into_iter()
                .take(MAX_OVERLAPPING_PATHS_PER_PAIR)
                .collect();
            let info_a = SessionWorktreeInfo {
                session: sess_a,
                canon_root: root_a.clone(),
                measurement: meas_a,
            };
            let info_b = SessionWorktreeInfo {
                session: sess_b,
                canon_root: root_b.clone(),
                measurement: meas_b,
            };
            conflicts.push(WorktreeConflictPair {
                session_a: build_session_summary(&info_a, include_worktree_paths),
                session_b: build_session_summary(&info_b, include_worktree_paths),
                same_worktree: root_a == root_b,
                overlapping_paths,
                overlapping_count,
                truncated: pair_truncated,
            });
        }
        if conflicts.len() >= MAX_CONFLICT_PAIRS {
            break;
        }
    }

    unmeasured.sort_by(|a, b| a.session_id.cmp(&b.session_id));

    WorktreeConflictsReport {
        project_id: project_id.to_string(),
        base_ref: base_oid,
        class_a: true,
        active_session_count,
        conflicts,
        unmeasured,
        truncated,
    }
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

fn is_forbidden_secret_segment(segment: &str) -> bool {
    if is_forbidden_secret_filename(segment) {
        return true;
    }
    let lower = strip_backup_suffixes(segment);
    if lower.starts_with("id_rsa")
        || lower.starts_with("id_ed25519")
        || lower.starts_with("id_ecdsa")
        || lower.starts_with("id_dsa")
    {
        return true;
    }
    if lower == "secrets"
        || lower.starts_with("secrets.")
        || lower.starts_with("secrets_")
        || lower.starts_with("secrets-")
    {
        return true;
    }
    matches!(
        lower.as_str(),
        ".envrc" | ".npmrc" | ".netrc" | ".pypirc" | ".git-credentials"
    ) || lower.starts_with(".envrc.")
        || lower.starts_with(".npmrc.")
        || lower.starts_with(".netrc.")
        || lower.starts_with(".pypirc.")
        || lower.starts_with(".git-credentials.")
}

pub fn is_forbidden_setup_secret_path(rel_path: &str) -> bool {
    for comp in Path::new(rel_path).components() {
        if let Component::Normal(seg) = comp {
            let Some(text) = seg.to_str() else {
                return true;
            };
            if is_forbidden_secret_segment(text) {
                return true;
            }
        }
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
                if text.is_empty() || matches!(text, "." | "..") {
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
    Ok(segs)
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
    out.write_all(bytes).map_err(|_| "io_error")?;
    out.sync_all().map_err(|_| "io_error")?;
    Ok(())
}

pub fn copy_non_secret_setup_files(
    source_root: &Path,
    dest_root: &Path,
    setup_files: &[String],
) -> SetupCopyReport {
    copy_non_secret_setup_files_with_flag(source_root, dest_root, setup_files, is_class_b_off())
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

    let mut copied = Vec::new();
    let mut rejected = Vec::new();

    let src_pinned = match fs::symlink_metadata(source_root) {
        Ok(meta) if meta.file_type().is_symlink() || !meta.is_dir() => {
            for raw in setup_files {
                rejected.push(RejectedSetupFile {
                    path: sanitize_conflict_path(raw),
                    reason: "symlink_rejected",
                });
            }
            return SetupCopyReport {
                disabled: false,
                copied,
                rejected,
            };
        }
        Ok(_) => match open_pinned_dir(source_root) {
            Ok(dir) => dir,
            Err(_) => {
                for raw in setup_files {
                    rejected.push(RejectedSetupFile {
                        path: sanitize_conflict_path(raw),
                        reason: "io_error",
                    });
                }
                return SetupCopyReport {
                    disabled: false,
                    copied,
                    rejected,
                };
            }
        },
        Err(_) => {
            for raw in setup_files {
                rejected.push(RejectedSetupFile {
                    path: sanitize_conflict_path(raw),
                    reason: "missing",
                });
            }
            return SetupCopyReport {
                disabled: false,
                copied,
                rejected,
            };
        }
    };

    let dst_pinned = match fs::symlink_metadata(dest_root) {
        Ok(meta) if meta.file_type().is_symlink() || !meta.is_dir() => {
            for raw in setup_files {
                rejected.push(RejectedSetupFile {
                    path: sanitize_conflict_path(raw),
                    reason: "destination_unsafe",
                });
            }
            return SetupCopyReport {
                disabled: false,
                copied,
                rejected,
            };
        }
        Ok(_) => match open_pinned_dir(dest_root) {
            Ok(dir) => dir,
            Err(_) => {
                for raw in setup_files {
                    rejected.push(RejectedSetupFile {
                        path: sanitize_conflict_path(raw),
                        reason: "destination_unsafe",
                    });
                }
                return SetupCopyReport {
                    disabled: false,
                    copied,
                    rejected,
                };
            }
        },
        Err(_) => {
            for raw in setup_files {
                rejected.push(RejectedSetupFile {
                    path: sanitize_conflict_path(raw),
                    reason: "destination_unsafe",
                });
            }
            return SetupCopyReport {
                disabled: false,
                copied,
                rejected,
            };
        }
    };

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
        let report =
            detect_project_worktree_conflicts("proj-1", &fx.repo(), Some("main"), &sessions, false);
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

        let secret_token = ["sk", "-", "ant", "-", "api03", "-", "abcdefghijklmnop"].concat();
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
        let report =
            detect_project_worktree_conflicts("proj-1", &fx.repo(), Some("main"), &sessions, false);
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
        fx.edit(&fx.repo(), SHARED, "dirty\n");
        let sessions = vec![
            make_session("s-1", "One", "codex", &fx.repo(), "running", None),
            make_session("s-2", "Two", "claude", &fx.repo(), "running", None),
        ];
        let report =
            detect_project_worktree_conflicts("proj-1", &fx.repo(), Some("main"), &sessions, true);
        assert_eq!(report.conflicts.len(), 1);
        assert!(report.conflicts[0].same_worktree);
        assert_eq!(report.conflicts[0].overlapping_paths, vec![SHARED]);
    }

    #[test]
    fn setup_guard_blocks_secrets_symlinks_traversal_hardlinks_and_oversized_files() {
        let fx = RepoFixture::new();
        let src = fx.base.join("src_root");
        let dst = fx.base.join("dst_root");
        let outside = fx.base.join("outside.txt");
        fs::create_dir_all(src.join("sub")).expect("mkdir src sub");
        fs::create_dir_all(src.join("config")).expect("mkdir src config");
        fs::create_dir_all(src.join("android")).expect("mkdir src android");
        fs::create_dir_all(src.join(".git")).expect("mkdir src .git");
        fs::create_dir_all(src.join("node_modules")).expect("mkdir node_modules");
        fs::create_dir_all(&dst).expect("mkdir dst");
        fs::write(&outside, "outside").expect("write outside");

        let safe_files = [
            (".tool-versions", "rust 1.101.0\n"),
            (".nvmrc", "22\n"),
            ("config/tsconfig.local.json", "{}\n"),
            (".env.example", "FOO=bar\n"),
        ];
        for (rel, body) in safe_files {
            fs::write(src.join(rel), body).expect("write safe");
        }

        let secret_files = [
            ".env",
            "sub/.env.local",
            "id_rsa",
            "id_rsa.pub",
            "secrets.json",
            "config/secrets.yaml",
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

        fs::write(src.join(".git/config"), "[core]\n").expect("write git config");
        fs::write(src.join("node_modules/x"), "pkg\n").expect("write pkg");
        fs::write(
            src.join("big.txt"),
            vec![b'x'; (MAX_SETUP_FILE_BYTES + 1) as usize],
        )
        .expect("write big");
        fs::write(src.join("orig.txt"), "data").expect("write orig");
        fs::hard_link(src.join("orig.txt"), src.join("hard.txt")).expect("hardlink");
        #[cfg(unix)]
        std::os::unix::fs::symlink(&outside, src.join("sym.txt")).expect("symlink");

        let mut requested: Vec<String> = safe_files.iter().map(|(p, _)| (*p).to_string()).collect();
        requested.extend(secret_files.iter().map(|p| (*p).to_string()));
        requested.extend([
            "../outside.txt".to_string(),
            outside.display().to_string(),
            ".git/config".to_string(),
            "node_modules/x".to_string(),
            "big.txt".to_string(),
            "hard.txt".to_string(),
            "sym.txt".to_string(),
        ]);

        let disabled = copy_non_secret_setup_files_with_flag(&src, &dst, &requested, true);
        assert!(disabled.disabled);
        assert!(disabled.copied.is_empty());
        assert!(!dst.join(".tool-versions").exists());

        let report = copy_non_secret_setup_files_with_flag(&src, &dst, &requested, false);
        assert!(!report.disabled);
        assert_eq!(
            report.copied,
            vec![
                ".tool-versions",
                ".nvmrc",
                "config/tsconfig.local.json",
                ".env.example",
            ]
        );

        let reason_for = |target: &str| {
            report
                .rejected
                .iter()
                .find(|r| r.path == target)
                .map(|r| r.reason)
        };
        for rel in secret_files {
            assert_eq!(reason_for(rel), Some("secret_path"), "{rel}");
            assert!(!dst.join(rel).exists(), "{rel} must not be copied");
        }
        assert_eq!(reason_for("../outside.txt"), Some("invalid_path"));
        assert_eq!(
            reason_for(&outside.display().to_string()),
            Some("invalid_path")
        );
        assert_eq!(reason_for(".git/config"), Some("protected_dir"));
        assert_eq!(reason_for("node_modules/x"), Some("protected_dir"));
        assert_eq!(reason_for("big.txt"), Some("file_too_large"));
        assert_eq!(reason_for("hard.txt"), Some("hardlink_rejected"));
        if cfg!(unix) {
            assert_eq!(reason_for("sym.txt"), Some("symlink_rejected"));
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
        assert_eq!(report.copied.len(), MAX_SETUP_FILES);
        assert_eq!(report.rejected.len(), 2);
        assert!(report.rejected.iter().all(|r| r.reason == "too_many_files"));
    }
}
