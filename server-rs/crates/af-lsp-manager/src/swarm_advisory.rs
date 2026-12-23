use std::collections::{BTreeMap, BTreeSet};
use std::io::Read as _;
use std::path::Path;
use std::process::Stdio;
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use http::StatusCode;
use serde::{Deserialize, Serialize};

use super::install::LspLanguage;
use super::jsonrpc::ReadQueryKind;
use super::path_guard::{
    CanonicalWorktreeRoot, has_protected_pattern_segment, has_protected_segment,
};
use super::{LspError, LspManager, LspReadRequest};
use af_desk_base::swarm_scope_core::{
    DEFAULT_STERILE_GIT_TIMEOUT, ScopeGitError, detect_worktree_dirty_paths_with_timeout,
    find_protected_root_hit, glob_matches, list_tracked_files_at_oid_with_timeout,
    normalize_concrete_path, normalize_scope_pattern, overlaps_on_tracked_tree,
    resolve_fork_point_with_timeout, resolve_head_oid_with_timeout,
};

pub const SWARM_ADVISORY_SCHEMA: &str = "afdesk.lsp.swarm-advisory/1";
pub const UNSHIP_TRIGGER: &str = "Remove server-rs/crates/af-lsp-manager/src/swarm_advisory.rs and its POST /api/lsp/swarm-advisory route once Class A swarm scope engine provides cross-symbol conflict analysis natively or 3-6 month measurements show negligible review-conflict reduction. Behavior after removal must equal AFDESK_B_OFF=1 or AFDESK_LSP_OFF=1.";

const MAX_ADVISORY_TASKS: usize = 16;
const MAX_TASK_ID_LEN: usize = 128;
const MAX_DECLARED_SCOPES_PER_TASK: usize = 64;
const MAX_MODIFIED_PATHS_PER_TASK: usize = 64;
const MAX_FILES_PER_TASK: usize = 8;
const MAX_SYMBOLS_PER_FILE: usize = 16;
const MAX_TOTAL_REFERENCE_QUERIES_PER_TASK: usize = 32;
const MAX_BASE_FILE_BYTES: usize = 512 * 1024;
const MIN_TIMEOUT_MS: u64 = 100;
const MAX_TIMEOUT_MS: u64 = 30_000;
const DEFAULT_TIMEOUT_MS: u64 = 5_000;

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SwarmTaskSnapshotInput {
    pub task_id: String,
    #[serde(default)]
    pub language: Option<LspLanguage>,
    pub worktree_root: String,
    pub base_oid: String,
    #[serde(default)]
    pub expected_head_oid: Option<String>,
    #[serde(default)]
    pub declared_scopes: Vec<String>,
    #[serde(default)]
    pub modified_paths: Vec<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SwarmAdvisoryRequest {
    #[serde(default)]
    pub expected_base_oid: Option<String>,
    pub tasks: Vec<SwarmTaskSnapshotInput>,
    #[serde(default)]
    pub timeout_ms: Option<u64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SwarmPairAdvisoryKind {
    SharedSymbolRef,
    ScopeOverlap,
    UnrelatedEdit,
    DivergedBase,
    PartialAnalysis,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AnalysisCompleteness {
    Complete,
    Partial,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SharedSymbolMatch {
    pub symbol_name: String,
    pub defined_in_task: String,
    pub defined_path: String,
    pub referenced_in_task: String,
    pub referenced_path: String,
    pub line: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SwarmPairAdvisory {
    pub task_a: String,
    pub task_b: String,
    pub kind: SwarmPairAdvisoryKind,
    pub overlapping_paths: Vec<String>,
    pub declared_overlaps: Vec<String>,
    pub shared_symbols: Vec<SharedSymbolMatch>,
    pub recheck_required: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stale_reason: Option<String>,
    pub partial_reasons: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SwarmConflictAdvisory {
    pub schema: String,
    pub advisory_only: bool,
    pub mutates_ledger: bool,
    pub auto_merge: bool,
    pub af_worker_attached: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub base_oid: Option<String>,
    pub recheck_required: bool,
    pub completeness: AnalysisCompleteness,
    pub partial_reasons: Vec<String>,
    pub pairs: Vec<SwarmPairAdvisory>,
}

#[derive(Debug, Clone)]
struct NormalizedTaskInput {
    task_id: String,
    language: Option<LspLanguage>,
    worktree_root: CanonicalWorktreeRoot,
    base_oid: String,
    expected_head_oid: Option<String>,
    declared_scopes: Vec<String>,
    modified_paths: BTreeSet<String>,
}

#[derive(Debug, Clone)]
struct InspectedTask {
    input: NormalizedTaskInput,
    effective_modified_paths: BTreeSet<String>,
    tracked_files: Vec<String>,
    base_file_texts: BTreeMap<String, String>,
    stale_reason: Option<String>,
    git_partial_reasons: Vec<String>,
}

#[derive(Debug, Clone)]
struct TaskSymbolReference {
    symbol_name: String,
    defined_path: String,
    referenced_path: String,
    line: u32,
}

#[derive(Debug, Clone, Default)]
struct TaskLspAnalysis {
    references: Vec<TaskSymbolReference>,
    partial_reasons: Vec<String>,
}

fn validate_oid_hex(raw: &str, field_name: &str) -> Result<String, LspError> {
    let trimmed = raw.trim();
    if !(4..=64).contains(&trimmed.len()) || !trimmed.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(LspError::new(
            StatusCode::BAD_REQUEST,
            "invalid_swarm_advisory_request",
            format!("{field_name} must be a 4..=64 ASCII hexadecimal git commit OID"),
        ));
    }
    Ok(trimmed.to_ascii_lowercase())
}

fn normalize_and_validate_request(
    req: SwarmAdvisoryRequest,
) -> Result<(Option<String>, u64, Vec<NormalizedTaskInput>), LspError> {
    if req.tasks.len() < 2 {
        return Err(LspError::new(
            StatusCode::BAD_REQUEST,
            "invalid_swarm_advisory_request",
            "Swarm advisory requires at least 2 task snapshots",
        ));
    }
    if req.tasks.len() > MAX_ADVISORY_TASKS {
        return Err(LspError::new(
            StatusCode::BAD_REQUEST,
            "invalid_swarm_advisory_request",
            format!("Swarm advisory accepts at most {MAX_ADVISORY_TASKS} task snapshots"),
        ));
    }
    let expected_base_oid = req
        .expected_base_oid
        .as_deref()
        .map(|raw| validate_oid_hex(raw, "expectedBaseOid"))
        .transpose()?;
    let timeout_ms = req
        .timeout_ms
        .unwrap_or(DEFAULT_TIMEOUT_MS)
        .clamp(MIN_TIMEOUT_MS, MAX_TIMEOUT_MS);

    let mut seen_ids = BTreeSet::new();
    let mut tasks = Vec::with_capacity(req.tasks.len());
    for raw in req.tasks {
        let task_id = raw.task_id.trim().to_string();
        if task_id.is_empty()
            || task_id.len() > MAX_TASK_ID_LEN
            || task_id.chars().any(char::is_control)
        {
            return Err(LspError::new(
                StatusCode::BAD_REQUEST,
                "invalid_swarm_advisory_request",
                "Each task snapshot requires a valid non-empty taskId",
            ));
        }
        if !seen_ids.insert(task_id.clone()) {
            return Err(LspError::new(
                StatusCode::BAD_REQUEST,
                "invalid_swarm_advisory_request",
                format!("Duplicate taskId `{task_id}` in swarm advisory request"),
            ));
        }

        let worktree_root = CanonicalWorktreeRoot::parse(&raw.worktree_root)?;
        let base_oid = validate_oid_hex(&raw.base_oid, "baseOid")?;
        let expected_head_oid = raw
            .expected_head_oid
            .as_deref()
            .map(|h| validate_oid_hex(h, "expectedHeadOid"))
            .transpose()?;

        if raw.declared_scopes.len() > MAX_DECLARED_SCOPES_PER_TASK {
            return Err(LspError::new(
                StatusCode::BAD_REQUEST,
                "invalid_swarm_advisory_request",
                format!(
                    "Task `{task_id}` exceeds maximum declaredScopes limit ({MAX_DECLARED_SCOPES_PER_TASK})"
                ),
            ));
        }
        if raw.modified_paths.len() > MAX_MODIFIED_PATHS_PER_TASK {
            return Err(LspError::new(
                StatusCode::BAD_REQUEST,
                "invalid_swarm_advisory_request",
                format!(
                    "Task `{task_id}` exceeds maximum modifiedPaths limit ({MAX_MODIFIED_PATHS_PER_TASK})"
                ),
            ));
        }

        let mut declared_scopes = Vec::with_capacity(raw.declared_scopes.len());
        for pat in &raw.declared_scopes {
            let normalized = normalize_scope_pattern(pat).map_err(|err| {
                LspError::new(
                    StatusCode::BAD_REQUEST,
                    "invalid_swarm_advisory_request",
                    format!("Invalid declaredScopes pattern for `{task_id}`: {err}"),
                )
            })?;
            if find_protected_root_hit(&normalized).is_some()
                || has_protected_pattern_segment(&normalized)
            {
                return Err(LspError::new(
                    StatusCode::FORBIDDEN,
                    "protected_path_blocked",
                    format!("Declared scope `{normalized}` touches a protected path"),
                ));
            }
            declared_scopes.push(normalized);
        }

        let mut modified_paths = BTreeSet::new();
        for p in &raw.modified_paths {
            let normalized = normalize_concrete_path(p).map_err(|err| {
                LspError::new(
                    StatusCode::BAD_REQUEST,
                    "invalid_swarm_advisory_request",
                    format!("Invalid modifiedPaths entry for `{task_id}`: {err}"),
                )
            })?;
            if find_protected_root_hit(&normalized).is_some()
                || has_protected_segment(Path::new(&normalized))
            {
                return Err(LspError::new(
                    StatusCode::FORBIDDEN,
                    "protected_path_blocked",
                    format!("Modified path `{normalized}` touches a protected path"),
                ));
            }
            if let Err(err) = worktree_root.resolve_document(&normalized)
                && err.code != "document_not_found"
            {
                return Err(err);
            }
            modified_paths.insert(normalized);
        }

        tasks.push(NormalizedTaskInput {
            task_id,
            language: raw.language,
            worktree_root,
            base_oid,
            expected_head_oid,
            declared_scopes,
            modified_paths,
        });
    }

    Ok((expected_base_oid, timeout_ms, tasks))
}

fn read_base_file_text_with_timeout(
    worktree: &Path,
    base_oid: &str,
    rel_path: &str,
    timeout: Duration,
) -> Result<String, &'static str> {
    let spec = format!("{base_oid}:{rel_path}");
    let mut cmd = af_desk_base::git_env::git_std_command();
    super::process::apply_safe_std_child_env(&mut cmd, None);
    cmd.env("GIT_OPTIONAL_LOCKS", "0")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env_remove("GIT_CONFIG_PARAMETERS")
        .env_remove("GIT_CONFIG_COUNT")
        .env_remove("GIT_CEILING_DIRECTORIES")
        .arg("-C")
        .arg(worktree)
        .args([
            "-c",
            "core.fsmonitor=false",
            "-c",
            "core.hooksPath=/dev/null",
            "-c",
            "core.excludesFile=/dev/null",
            "cat-file",
            "-p",
            &spec,
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());

    let mut child = cmd.spawn().map_err(|_| "git_cat_file_spawn_failed")?;
    let mut stdout_pipe = child.stdout.take();
    let reader = thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(ref mut pipe) = stdout_pipe {
            let _ = pipe
                .take((MAX_BASE_FILE_BYTES + 1) as u64)
                .read_to_end(&mut buf);
        }
        buf
    });

    let deadline = Instant::now() + timeout;
    let status = loop {
        match child.try_wait() {
            Ok(Some(st)) => break st,
            Ok(None) => {
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    let _ = reader.join();
                    return Err("git_cat_file_timeout");
                }
                thread::sleep(Duration::from_millis(5));
            }
            Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                let _ = reader.join();
                return Err("git_cat_file_wait_failed");
            }
        }
    };
    let bytes = reader.join().unwrap_or_default();
    if !status.success() {
        return Err("git_cat_file_failed");
    }
    if bytes.len() > MAX_BASE_FILE_BYTES {
        return Err("base_file_too_large");
    }
    String::from_utf8(bytes).map_err(|_| "base_file_non_utf8")
}

fn inspect_task_git_blocking(task: NormalizedTaskInput, deadline: Instant) -> InspectedTask {
    let root = task.worktree_root.path();
    let mut effective_modified_paths = task.modified_paths.clone();
    let mut tracked_files = Vec::new();
    let mut base_file_texts = BTreeMap::new();
    let mut stale_reason = None;
    let mut git_partial_reasons = Vec::new();
    let git_timeout = deadline
        .checked_duration_since(Instant::now())
        .unwrap_or(Duration::from_millis(1))
        .min(DEFAULT_STERILE_GIT_TIMEOUT);

    match resolve_head_oid_with_timeout(root, git_timeout) {
        Ok(live_head) => {
            if let Some(expected_head) = task.expected_head_oid.as_deref()
                && !live_head.to_ascii_lowercase().starts_with(expected_head)
            {
                stale_reason = Some(format!(
                    "task `{}` HEAD moved from {} to {}",
                    task.task_id, expected_head, live_head
                ));
            }

            if stale_reason.is_none() {
                match resolve_fork_point_with_timeout(root, &task.base_oid, git_timeout) {
                    Ok(fork_oid) => {
                        if !fork_oid.to_ascii_lowercase().starts_with(&task.base_oid) {
                            stale_reason = Some(format!(
                                "task `{}` HEAD diverged from base_oid {} (merge-base {})",
                                task.task_id, task.base_oid, fork_oid
                            ));
                        }
                    }
                    Err(ScopeGitError::Timeout { .. }) => {
                        git_partial_reasons
                            .push(format!("git_fork_point_timeout:{}", task.task_id));
                    }
                    Err(
                        ScopeGitError::CommandFailed { .. } | ScopeGitError::NotWorktreeRoot { .. },
                    ) => {
                        stale_reason = Some(format!(
                            "task `{}` base_oid {} is not resolvable in worktree",
                            task.task_id, task.base_oid
                        ));
                    }
                    Err(err) => {
                        git_partial_reasons
                            .push(format!("git_fork_point_unavailable:{}:{err}", task.task_id));
                    }
                }
            }

            match detect_worktree_dirty_paths_with_timeout(root, &task.base_oid, git_timeout) {
                Ok(dirty) => {
                    for path in dirty.without_harness_runtime_paths().all_paths {
                        effective_modified_paths.insert(path);
                    }
                }
                Err(ScopeGitError::Timeout { .. }) => {
                    git_partial_reasons.push(format!("git_inspection_timeout:{}", task.task_id));
                }
                Err(
                    ScopeGitError::CommandFailed { .. } | ScopeGitError::NotWorktreeRoot { .. },
                ) => {
                    if stale_reason.is_none() {
                        stale_reason = Some(format!(
                            "task `{}` base_oid {} is not resolvable in worktree",
                            task.task_id, task.base_oid
                        ));
                    }
                }
                Err(err) => {
                    git_partial_reasons
                        .push(format!("git_inspection_unavailable:{}:{err}", task.task_id));
                }
            }

            match list_tracked_files_at_oid_with_timeout(root, &task.base_oid, git_timeout) {
                Ok(files) => {
                    tracked_files = files;
                }
                Err(err) => {
                    git_partial_reasons.push(format!(
                        "git_tracked_files_unavailable:{}:{err}",
                        task.task_id
                    ));
                }
            }

            if stale_reason.is_none() && !tracked_files.is_empty() {
                let tracked_set: BTreeSet<&str> =
                    tracked_files.iter().map(String::as_str).collect();
                for rel_path in effective_modified_paths.iter().take(MAX_FILES_PER_TASK) {
                    if !tracked_set.contains(rel_path.as_str()) {
                        continue;
                    }
                    let Some(rem_ms) = remaining_budget_ms(deadline) else {
                        git_partial_reasons.push(format!(
                            "base_symbol_coverage_gap:{}:{}",
                            task.task_id, rel_path
                        ));
                        break;
                    };
                    let blob_timeout =
                        Duration::from_millis(rem_ms).min(DEFAULT_STERILE_GIT_TIMEOUT);
                    match read_base_file_text_with_timeout(
                        root,
                        &task.base_oid,
                        rel_path,
                        blob_timeout,
                    ) {
                        Ok(text) => {
                            base_file_texts.insert(rel_path.clone(), text);
                        }
                        Err(reason) => {
                            git_partial_reasons.push(format!(
                                "base_symbol_coverage_gap:{}:{}:{}",
                                task.task_id, reason, rel_path
                            ));
                        }
                    }
                }
            }
        }
        Err(ScopeGitError::Timeout { .. }) => {
            git_partial_reasons.push(format!("git_head_timeout:{}", task.task_id));
        }
        Err(ScopeGitError::CommandFailed { .. } | ScopeGitError::NotWorktreeRoot { .. }) => {
            stale_reason = Some(format!(
                "task `{}` worktree is not a valid git repository or HEAD is unresolvable",
                task.task_id
            ));
        }
        Err(err) => {
            git_partial_reasons.push(format!("git_head_unavailable:{}:{err}", task.task_id));
        }
    }

    InspectedTask {
        input: task,
        effective_modified_paths,
        tracked_files,
        base_file_texts,
        stale_reason,
        git_partial_reasons,
    }
}

fn infer_language_for_path(path: &str) -> Option<LspLanguage> {
    let ext = Path::new(path)
        .extension()
        .and_then(|e| e.to_str())?
        .to_ascii_lowercase();
    match ext.as_str() {
        "rs" => Some(LspLanguage::Rust),
        "ts" | "tsx" | "js" | "jsx" | "mts" | "cts" | "mjs" | "cjs" => {
            Some(LspLanguage::TypeScript)
        }
        "kt" | "kts" => Some(LspLanguage::Kotlin),
        "swift" => Some(LspLanguage::Swift),
        _ => None,
    }
}

fn path_matches_scope_ci(pattern: &str, path: &str) -> bool {
    glob_matches(pattern, path)
        || glob_matches(&pattern.to_ascii_lowercase(), &path.to_ascii_lowercase())
}

fn compute_path_and_scope_overlap(
    a: &InspectedTask,
    b: &InspectedTask,
) -> (Vec<String>, Vec<String>) {
    let mut overlapping_paths = BTreeSet::new();
    let mut declared_overlaps = BTreeSet::new();

    let mut b_mod_folded: BTreeMap<String, &String> = BTreeMap::new();
    for p in &b.effective_modified_paths {
        b_mod_folded.insert(p.to_ascii_lowercase(), p);
    }

    for pa in &a.effective_modified_paths {
        if b_mod_folded.contains_key(&pa.to_ascii_lowercase()) {
            overlapping_paths.insert(pa.clone());
        }
        for scope_b in &b.input.declared_scopes {
            if path_matches_scope_ci(scope_b, pa) {
                overlapping_paths.insert(pa.clone());
                declared_overlaps.insert(format!("{pa} <-> {scope_b}"));
            }
        }
    }

    for pb in &b.effective_modified_paths {
        for scope_a in &a.input.declared_scopes {
            if path_matches_scope_ci(scope_a, pb) {
                overlapping_paths.insert(pb.clone());
                declared_overlaps.insert(format!("{scope_a} <-> {pb}"));
            }
        }
    }

    let mut tracked = BTreeSet::new();
    tracked.extend(a.tracked_files.iter().cloned());
    tracked.extend(b.tracked_files.iter().cloned());
    let tracked_vec: Vec<String> = tracked.into_iter().collect();
    let tracked_folded: Vec<String> = tracked_vec.iter().map(|p| p.to_ascii_lowercase()).collect();

    for scope_a in &a.input.declared_scopes {
        let folded_a = scope_a.to_ascii_lowercase();
        for scope_b in &b.input.declared_scopes {
            let folded_b = scope_b.to_ascii_lowercase();
            if overlaps_on_tracked_tree(scope_a, scope_b, &tracked_vec)
                || overlaps_on_tracked_tree(&folded_a, &folded_b, &tracked_folded)
            {
                declared_overlaps.insert(format!("{scope_a} <-> {scope_b}"));
            }
        }
    }

    (
        overlapping_paths.into_iter().collect(),
        declared_overlaps.into_iter().collect(),
    )
}

fn task_owns_or_modified_path(task: &InspectedTask, rel_path: &str) -> bool {
    let folded = rel_path.to_ascii_lowercase();
    if task
        .effective_modified_paths
        .iter()
        .any(|p| p.eq_ignore_ascii_case(&folded))
    {
        return true;
    }
    task.input
        .declared_scopes
        .iter()
        .any(|pat| path_matches_scope_ci(pat, rel_path))
}

fn is_fatal_lsp_error(code: &str) -> bool {
    matches!(
        code,
        "estop_active"
            | "shutting_down"
            | "protected_path_blocked"
            | "symlink_escape_blocked"
            | "path_escape_blocked"
            | "path_traversal_blocked"
    )
}

fn remaining_budget_ms(deadline: Instant) -> Option<u64> {
    let rem = deadline.checked_duration_since(Instant::now())?;
    if rem.is_zero() {
        return None;
    }
    Some(rem.as_millis().max(1) as u64)
}

async fn analyze_task_symbols_with_lsp(
    manager: &Arc<LspManager>,
    task: &InspectedTask,
    deadline: Instant,
) -> Result<TaskLspAnalysis, LspError> {
    let mut analysis = TaskLspAnalysis::default();

    if manager.is_disabled() {
        analysis.partial_reasons.push("lsp_disabled".to_string());
        return Ok(analysis);
    }
    if manager.is_policy_disabled() {
        analysis
            .partial_reasons
            .push("lsp_policy_disabled".to_string());
        return Ok(analysis);
    }

    if task.effective_modified_paths.is_empty() {
        analysis
            .partial_reasons
            .push(format!("no_modified_files:{}", task.input.task_id));
        return Ok(analysis);
    }

    let all_files: Vec<&String> = task.effective_modified_paths.iter().collect();
    if all_files.len() > MAX_FILES_PER_TASK {
        analysis
            .partial_reasons
            .push(format!("analysis_truncated_files:{}", task.input.task_id));
    }

    let worktree_root_str = task.input.worktree_root.path().display().to_string();
    let mut total_ref_queries = 0usize;
    let mut inspected_any_file = false;

    for rel_path in all_files.into_iter().take(MAX_FILES_PER_TASK) {
        let Some(query_timeout_ms) = remaining_budget_ms(deadline) else {
            analysis
                .partial_reasons
                .push(format!("request_budget_exhausted:{}", task.input.task_id));
            break;
        };

        let caller_supplied = task.input.modified_paths.contains(rel_path);
        let canonical_doc = match task.input.worktree_root.resolve_document(rel_path) {
            Ok(doc) => doc,
            Err(err) if caller_supplied && is_fatal_lsp_error(err.code) => {
                return Err(err);
            }
            Err(err) => {
                analysis.partial_reasons.push(format!(
                    "skipped_modified_file:{}:{}:{}",
                    task.input.task_id, err.code, rel_path
                ));
                continue;
            }
        };

        let Some(language) = task
            .input
            .language
            .or_else(|| infer_language_for_path(rel_path))
        else {
            analysis.partial_reasons.push(format!(
                "unsupported_language:{}:{}",
                task.input.task_id, rel_path
            ));
            continue;
        };

        inspected_any_file = true;
        let doc_sym_req = LspReadRequest {
            language,
            worktree_root: worktree_root_str.clone(),
            operation: ReadQueryKind::DocumentSymbols,
            raw_method: None,
            path: Some(rel_path.clone()),
            line: None,
            character: None,
            include_declaration: None,
            query: None,
            buffer_text: None,
            timeout_ms: Some(query_timeout_ms),
        };

        let sym_reply = match manager.query(doc_sym_req).await {
            Ok(reply) => reply,
            Err(err) if is_fatal_lsp_error(err.code) => return Err(err),
            Err(err) => {
                analysis.partial_reasons.push(format!(
                    "lsp_query_failed:{}:{}:{}",
                    task.input.task_id, err.code, rel_path
                ));
                continue;
            }
        };

        if sym_reply.symbols.len() > MAX_SYMBOLS_PER_FILE {
            analysis
                .partial_reasons
                .push(format!("analysis_truncated_symbols:{}", task.input.task_id));
        }

        let mut current_symbol_names = BTreeSet::new();
        for sym in sym_reply.symbols.into_iter().take(MAX_SYMBOLS_PER_FILE) {
            current_symbol_names.insert(sym.name.clone());
            let Some(ref_timeout_ms) = remaining_budget_ms(deadline) else {
                analysis
                    .partial_reasons
                    .push(format!("request_budget_exhausted:{}", task.input.task_id));
                break;
            };
            if total_ref_queries >= MAX_TOTAL_REFERENCE_QUERIES_PER_TASK {
                analysis.partial_reasons.push(format!(
                    "analysis_truncated_references:{}",
                    task.input.task_id
                ));
                break;
            }
            total_ref_queries += 1;

            let ref_req = LspReadRequest {
                language,
                worktree_root: worktree_root_str.clone(),
                operation: ReadQueryKind::References,
                raw_method: None,
                path: Some(rel_path.clone()),
                line: Some(sym.range.start_line),
                character: Some(sym.range.start_character),
                include_declaration: Some(false),
                query: None,
                buffer_text: None,
                timeout_ms: Some(ref_timeout_ms),
            };

            match manager.query(ref_req).await {
                Ok(ref_reply) => {
                    for loc in ref_reply.locations {
                        if let Ok(norm_ref) = normalize_concrete_path(&loc.path) {
                            analysis.references.push(TaskSymbolReference {
                                symbol_name: sym.name.clone(),
                                defined_path: rel_path.clone(),
                                referenced_path: norm_ref,
                                line: loc.range.start_line,
                            });
                        }
                    }
                }
                Err(err) if is_fatal_lsp_error(err.code) => return Err(err),
                Err(err) => {
                    analysis.partial_reasons.push(format!(
                        "lsp_references_failed:{}:{}:{}",
                        task.input.task_id, err.code, sym.name
                    ));
                }
            }
        }

        if let Some(base_text) = task.base_file_texts.get(rel_path) {
            let current_text = std::fs::read_to_string(&canonical_doc).ok();
            if current_text.as_deref() != Some(base_text.as_str()) {
                let Some(base_sym_timeout_ms) = remaining_budget_ms(deadline) else {
                    analysis.partial_reasons.push(format!(
                        "base_symbol_coverage_gap:{}:budget:{}",
                        task.input.task_id, rel_path
                    ));
                    break;
                };
                let base_sym_req = LspReadRequest {
                    language,
                    worktree_root: worktree_root_str.clone(),
                    operation: ReadQueryKind::DocumentSymbols,
                    raw_method: None,
                    path: Some(rel_path.clone()),
                    line: None,
                    character: None,
                    include_declaration: None,
                    query: None,
                    buffer_text: Some(base_text.clone()),
                    timeout_ms: Some(base_sym_timeout_ms),
                };
                match manager.query(base_sym_req).await {
                    Ok(base_sym_reply) => {
                        let removed_or_renamed: Vec<_> = base_sym_reply
                            .symbols
                            .into_iter()
                            .filter(|s| !current_symbol_names.contains(&s.name))
                            .collect();
                        if removed_or_renamed.len() > MAX_SYMBOLS_PER_FILE {
                            analysis.partial_reasons.push(format!(
                                "base_symbol_coverage_gap:{}:truncated:{}",
                                task.input.task_id, rel_path
                            ));
                        }
                        for sym in removed_or_renamed.into_iter().take(MAX_SYMBOLS_PER_FILE) {
                            let Some(base_ref_timeout_ms) = remaining_budget_ms(deadline) else {
                                analysis.partial_reasons.push(format!(
                                    "base_symbol_coverage_gap:{}:budget:{}",
                                    task.input.task_id, sym.name
                                ));
                                break;
                            };
                            if total_ref_queries >= MAX_TOTAL_REFERENCE_QUERIES_PER_TASK {
                                analysis.partial_reasons.push(format!(
                                    "base_symbol_coverage_gap:{}:budget:{}",
                                    task.input.task_id, sym.name
                                ));
                                break;
                            }
                            total_ref_queries += 1;
                            let base_ref_req = LspReadRequest {
                                language,
                                worktree_root: worktree_root_str.clone(),
                                operation: ReadQueryKind::References,
                                raw_method: None,
                                path: Some(rel_path.clone()),
                                line: Some(sym.range.start_line),
                                character: Some(sym.range.start_character),
                                include_declaration: Some(false),
                                query: None,
                                buffer_text: Some(base_text.clone()),
                                timeout_ms: Some(base_ref_timeout_ms),
                            };
                            match manager.query(base_ref_req).await {
                                Ok(ref_reply) => {
                                    for loc in ref_reply.locations {
                                        if let Ok(norm_ref) = normalize_concrete_path(&loc.path) {
                                            analysis.references.push(TaskSymbolReference {
                                                symbol_name: sym.name.clone(),
                                                defined_path: rel_path.clone(),
                                                referenced_path: norm_ref,
                                                line: loc.range.start_line,
                                            });
                                        }
                                    }
                                }
                                Err(err) if is_fatal_lsp_error(err.code) => return Err(err),
                                Err(err) => {
                                    analysis.partial_reasons.push(format!(
                                        "base_symbol_coverage_gap:{}:{}:{}",
                                        task.input.task_id, err.code, sym.name
                                    ));
                                }
                            }
                        }
                    }
                    Err(err) if is_fatal_lsp_error(err.code) => return Err(err),
                    Err(err) => {
                        analysis.partial_reasons.push(format!(
                            "base_symbol_coverage_gap:{}:{}:{}",
                            task.input.task_id, err.code, rel_path
                        ));
                    }
                }
            }
        }
    }

    if !inspected_any_file && analysis.partial_reasons.is_empty() {
        analysis
            .partial_reasons
            .push(format!("no_analyzable_files:{}", task.input.task_id));
    }

    Ok(analysis)
}

pub async fn evaluate_swarm_advisory(
    manager: &Arc<LspManager>,
    req: SwarmAdvisoryRequest,
) -> Result<SwarmConflictAdvisory, LspError> {
    if manager.check_estop_active() {
        return Err(LspError::new(
            StatusCode::FORBIDDEN,
            "estop_active",
            "Emergency stop is active; swarm advisory is blocked",
        ));
    }

    let (expected_base_oid, timeout_ms, normalized_tasks) = normalize_and_validate_request(req)?;
    let deadline = Instant::now() + Duration::from_millis(timeout_ms);

    let mut inspected = Vec::with_capacity(normalized_tasks.len());
    for task in normalized_tasks {
        if remaining_budget_ms(deadline).is_none() {
            let task_id = task.task_id.clone();
            let effective_modified_paths = task.modified_paths.clone();
            inspected.push(InspectedTask {
                input: task,
                effective_modified_paths,
                tracked_files: Vec::new(),
                base_file_texts: BTreeMap::new(),
                stale_reason: None,
                git_partial_reasons: vec![format!("request_budget_exhausted:{task_id}")],
            });
            continue;
        }
        let res = tokio::task::spawn_blocking(move || inspect_task_git_blocking(task, deadline))
            .await
            .map_err(|err| {
                LspError::new(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "swarm_advisory_internal_error",
                    format!("Sterile git inspection task failed: {err}"),
                )
            })?;
        inspected.push(res);
    }

    struct PairPrelim {
        i: usize,
        j: usize,
        diverged_reason: Option<String>,
        overlapping_paths: Vec<String>,
        declared_overlaps: Vec<String>,
    }

    let mut prelims = Vec::new();
    let mut needs_lsp_task_indices = BTreeSet::new();

    for i in 0..inspected.len() {
        for j in (i + 1)..inspected.len() {
            let a = &inspected[i];
            let b = &inspected[j];

            let mut diverged_reason = None;
            if !a.input.base_oid.eq_ignore_ascii_case(&b.input.base_oid) {
                diverged_reason = Some(format!(
                    "base_oid mismatch: {} ({}) != {} ({})",
                    a.input.task_id, a.input.base_oid, b.input.task_id, b.input.base_oid
                ));
            } else if let Some(exp) = expected_base_oid.as_deref()
                && !a.input.base_oid.eq_ignore_ascii_case(exp)
            {
                diverged_reason = Some(format!(
                    "base_oid {} differs from expectedBaseOid {}",
                    a.input.base_oid, exp
                ));
            } else if let Some(reason) = a.stale_reason.as_ref() {
                diverged_reason = Some(reason.clone());
            } else if let Some(reason) = b.stale_reason.as_ref() {
                diverged_reason = Some(reason.clone());
            }

            let (overlapping_paths, declared_overlaps) = compute_path_and_scope_overlap(a, b);
            let has_overlap = !overlapping_paths.is_empty() || !declared_overlaps.is_empty();

            if diverged_reason.is_none() && !has_overlap {
                needs_lsp_task_indices.insert(i);
                needs_lsp_task_indices.insert(j);
            }

            prelims.push(PairPrelim {
                i,
                j,
                diverged_reason,
                overlapping_paths,
                declared_overlaps,
            });
        }
    }

    let mut lsp_analyses: BTreeMap<usize, TaskLspAnalysis> = BTreeMap::new();
    for idx in needs_lsp_task_indices {
        if manager.check_estop_active() {
            return Err(LspError::new(
                StatusCode::FORBIDDEN,
                "estop_active",
                "Emergency stop is active; swarm advisory is blocked",
            ));
        }
        let analysis = analyze_task_symbols_with_lsp(manager, &inspected[idx], deadline).await?;
        lsp_analyses.insert(idx, analysis);
    }

    let mut global_partial_reasons = BTreeSet::new();
    let mut any_recheck_required = false;
    let mut any_incomplete_pair = false;
    let mut pairs = Vec::with_capacity(prelims.len());

    for p in prelims {
        let a = &inspected[p.i];
        let b = &inspected[p.j];

        let mut pair_partials = BTreeSet::new();
        pair_partials.extend(a.git_partial_reasons.iter().cloned());
        pair_partials.extend(b.git_partial_reasons.iter().cloned());

        if let Some(reason) = p.diverged_reason {
            any_recheck_required = true;
            any_incomplete_pair = true;
            let partial_vec: Vec<String> = pair_partials.into_iter().collect();
            global_partial_reasons.extend(partial_vec.iter().cloned());
            pairs.push(SwarmPairAdvisory {
                task_a: a.input.task_id.clone(),
                task_b: b.input.task_id.clone(),
                kind: SwarmPairAdvisoryKind::DivergedBase,
                overlapping_paths: p.overlapping_paths,
                declared_overlaps: p.declared_overlaps,
                shared_symbols: Vec::new(),
                recheck_required: true,
                stale_reason: Some(reason),
                partial_reasons: partial_vec,
            });
            continue;
        }

        if !p.overlapping_paths.is_empty() || !p.declared_overlaps.is_empty() {
            let partial_vec: Vec<String> = pair_partials.into_iter().collect();
            global_partial_reasons.extend(partial_vec.iter().cloned());
            pairs.push(SwarmPairAdvisory {
                task_a: a.input.task_id.clone(),
                task_b: b.input.task_id.clone(),
                kind: SwarmPairAdvisoryKind::ScopeOverlap,
                overlapping_paths: p.overlapping_paths,
                declared_overlaps: p.declared_overlaps,
                shared_symbols: Vec::new(),
                recheck_required: false,
                stale_reason: None,
                partial_reasons: partial_vec,
            });
            continue;
        }

        let mut shared_set = BTreeSet::new();
        if let Some(an_a) = lsp_analyses.get(&p.i) {
            pair_partials.extend(an_a.partial_reasons.iter().cloned());
            for r in &an_a.references {
                if task_owns_or_modified_path(b, &r.referenced_path) {
                    shared_set.insert(SharedSymbolMatch {
                        symbol_name: r.symbol_name.clone(),
                        defined_in_task: a.input.task_id.clone(),
                        defined_path: r.defined_path.clone(),
                        referenced_in_task: b.input.task_id.clone(),
                        referenced_path: r.referenced_path.clone(),
                        line: r.line,
                    });
                }
            }
        }
        if let Some(an_b) = lsp_analyses.get(&p.j) {
            pair_partials.extend(an_b.partial_reasons.iter().cloned());
            for r in &an_b.references {
                if task_owns_or_modified_path(a, &r.referenced_path) {
                    shared_set.insert(SharedSymbolMatch {
                        symbol_name: r.symbol_name.clone(),
                        defined_in_task: b.input.task_id.clone(),
                        defined_path: r.defined_path.clone(),
                        referenced_in_task: a.input.task_id.clone(),
                        referenced_path: r.referenced_path.clone(),
                        line: r.line,
                    });
                }
            }
        }

        let shared_symbols: Vec<SharedSymbolMatch> = shared_set.into_iter().collect();
        let partial_vec: Vec<String> = pair_partials.into_iter().collect();
        global_partial_reasons.extend(partial_vec.iter().cloned());

        let kind = if !shared_symbols.is_empty() {
            SwarmPairAdvisoryKind::SharedSymbolRef
        } else if !partial_vec.is_empty() {
            any_incomplete_pair = true;
            SwarmPairAdvisoryKind::PartialAnalysis
        } else {
            SwarmPairAdvisoryKind::UnrelatedEdit
        };

        pairs.push(SwarmPairAdvisory {
            task_a: a.input.task_id.clone(),
            task_b: b.input.task_id.clone(),
            kind,
            overlapping_paths: Vec::new(),
            declared_overlaps: Vec::new(),
            shared_symbols,
            recheck_required: false,
            stale_reason: None,
            partial_reasons: partial_vec,
        });
    }

    let first_base = inspected.first().map(|t| t.input.base_oid.clone());
    let common_base_oid = first_base.filter(|first| {
        inspected
            .iter()
            .all(|t| t.input.base_oid.eq_ignore_ascii_case(first))
            && expected_base_oid
                .as_deref()
                .is_none_or(|exp| exp.eq_ignore_ascii_case(first))
    });

    let completeness =
        if global_partial_reasons.is_empty() && !any_recheck_required && !any_incomplete_pair {
            AnalysisCompleteness::Complete
        } else {
            AnalysisCompleteness::Partial
        };

    Ok(SwarmConflictAdvisory {
        schema: SWARM_ADVISORY_SCHEMA.to_string(),
        advisory_only: true,
        mutates_ledger: false,
        auto_merge: false,
        af_worker_attached: false,
        base_oid: common_base_oid,
        recheck_required: any_recheck_required,
        completeness,
        partial_reasons: global_partial_reasons.into_iter().collect(),
        pairs,
    })
}
