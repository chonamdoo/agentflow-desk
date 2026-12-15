use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use http::StatusCode;
use serde::{Deserialize, Serialize};

use super::install::LspLanguage;
use super::jsonrpc::ReadQueryKind;
use super::path_guard::CanonicalWorktreeRoot;
use super::{LspError, LspManager, LspReadRequest};
use crate::swarm_scope_core::{
    DEFAULT_STERILE_GIT_TIMEOUT, ScopeGitError, detect_worktree_dirty_paths_with_timeout,
    find_protected_root_hit, glob_matches, list_tracked_files_at_oid_with_timeout,
    normalize_concrete_path, normalize_scope_pattern, overlaps_on_tracked_tree,
    resolve_fork_point_with_timeout, resolve_head_oid_with_timeout,
};

pub const SWARM_ADVISORY_SCHEMA: &str = "afdesk.lsp.swarm-advisory/1";
pub const UNSHIP_TRIGGER: &str = "Remove server-rs/crates/af-desk-server/src/lsp_manager/swarm_advisory.rs and its POST /api/lsp/swarm-advisory route once Class A swarm scope engine provides cross-symbol conflict analysis natively or 3-6 month measurements show negligible review-conflict reduction. Behavior after removal must equal AFDESK_B_OFF=1 or AFDESK_LSP_OFF=1.";

const MAX_ADVISORY_TASKS: usize = 16;
const MAX_TASK_ID_LEN: usize = 128;
const MAX_FILES_PER_TASK: usize = 8;
const MAX_SYMBOLS_PER_FILE: usize = 16;
const MAX_TOTAL_REFERENCE_QUERIES_PER_TASK: usize = 32;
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

        let mut declared_scopes = Vec::with_capacity(raw.declared_scopes.len());
        for pat in &raw.declared_scopes {
            let normalized = normalize_scope_pattern(pat).map_err(|err| {
                LspError::new(
                    StatusCode::BAD_REQUEST,
                    "invalid_swarm_advisory_request",
                    format!("Invalid declaredScopes pattern for `{task_id}`: {err}"),
                )
            })?;
            if let Some(protected) = find_protected_root_hit(&normalized) {
                return Err(LspError::new(
                    StatusCode::FORBIDDEN,
                    "protected_path_blocked",
                    format!(
                        "Declared scope `{normalized}` touches protected directory `{protected}`"
                    ),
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
            if let Some(protected) = find_protected_root_hit(&normalized) {
                return Err(LspError::new(
                    StatusCode::FORBIDDEN,
                    "protected_path_blocked",
                    format!(
                        "Modified path `{normalized}` touches protected directory `{protected}`"
                    ),
                ));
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

fn inspect_task_git_blocking(task: NormalizedTaskInput, git_timeout: Duration) -> InspectedTask {
    let root = task.worktree_root.path();
    let mut effective_modified_paths = task.modified_paths.clone();
    let mut tracked_files = Vec::new();
    let mut stale_reason = None;
    let mut git_partial_reasons = Vec::new();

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
                    Err(ScopeGitError::CommandFailed { .. }) => {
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
                Err(ScopeGitError::CommandFailed { .. }) => {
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

            if let Ok(files) =
                list_tracked_files_at_oid_with_timeout(root, &task.base_oid, git_timeout)
            {
                tracked_files = files;
            }
        }
        Err(ScopeGitError::Timeout { .. }) => {
            git_partial_reasons.push(format!("git_head_timeout:{}", task.task_id));
        }
        Err(_) => {
            if task.expected_head_oid.is_some() {
                stale_reason = Some(format!(
                    "task `{}` expectedHeadOid cannot be verified in non-git worktree",
                    task.task_id
                ));
            }
        }
    }

    InspectedTask {
        input: task,
        effective_modified_paths,
        tracked_files,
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

async fn analyze_task_symbols_with_lsp(
    manager: &Arc<LspManager>,
    task: &InspectedTask,
    timeout_ms: u64,
) -> TaskLspAnalysis {
    let mut analysis = TaskLspAnalysis::default();

    if manager.is_disabled() {
        analysis.partial_reasons.push("lsp_disabled".to_string());
        return analysis;
    }
    if manager.is_policy_disabled() {
        analysis
            .partial_reasons
            .push("lsp_policy_disabled".to_string());
        return analysis;
    }

    if task.effective_modified_paths.is_empty() {
        analysis
            .partial_reasons
            .push(format!("no_modified_files:{}", task.input.task_id));
        return analysis;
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

        let abs_path = task.input.worktree_root.path().join(rel_path);
        if !abs_path.is_file() {
            analysis.partial_reasons.push(format!(
                "missing_modified_file:{}:{}",
                task.input.task_id, rel_path
            ));
            continue;
        }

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
            timeout_ms: Some(timeout_ms),
        };

        let sym_reply = match manager.query(doc_sym_req).await {
            Ok(reply) => reply,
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

        for sym in sym_reply.symbols.into_iter().take(MAX_SYMBOLS_PER_FILE) {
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
                timeout_ms: Some(timeout_ms),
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
                Err(err) => {
                    analysis.partial_reasons.push(format!(
                        "lsp_references_failed:{}:{}:{}",
                        task.input.task_id, err.code, sym.name
                    ));
                }
            }
        }
    }

    if !inspected_any_file && analysis.partial_reasons.is_empty() {
        analysis
            .partial_reasons
            .push(format!("no_analyzable_files:{}", task.input.task_id));
    }

    analysis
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
    let git_timeout = Duration::from_millis(timeout_ms).min(DEFAULT_STERILE_GIT_TIMEOUT);

    let mut inspected = Vec::with_capacity(normalized_tasks.len());
    for task in normalized_tasks {
        let res = tokio::task::spawn_blocking(move || inspect_task_git_blocking(task, git_timeout))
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
        let analysis = analyze_task_symbols_with_lsp(manager, &inspected[idx], timeout_ms).await;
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
