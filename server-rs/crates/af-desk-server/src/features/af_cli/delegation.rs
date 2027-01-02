use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use af_desk_db::af_delegations::{
    AF_ABORT_TIMEOUT_BASE_BACKOFF_MS, AF_ABORT_TIMEOUT_MAX_ATTEMPTS, AfAbortTimeoutRecord,
    PendingAbortSchedule, parse_pending_abort_schedule,
};
use af_desk_db::models::ProjectRecord;
use af_desk_db::write::{new_uuid, now_millis};
use af_desk_db::{
    AF_DELEGATION_STATUS_CANCELLED, AF_DELEGATION_STATUS_DONE_VERIFIED,
    AF_DELEGATION_STATUS_FAILED, AF_DELEGATION_STATUS_NEEDS_YOU, AF_DELEGATION_STATUS_PENDING,
    AF_DELEGATION_STATUS_RUNNING, AfDelegationApprovalConsume, AfDelegationCompletion,
    AfDelegationRecord, AfRunSeal, CreateAfDelegationInput, DbError, DeskDb,
    UpdateAfDelegationStatusInput, WorkflowAfCompletionEvidence, WorkflowAfDelegationInput,
    WorkflowDelegationAdvance, is_terminal_af_delegation_status,
};
use af_protocol::af_delegation_request_id;
use af_redact::redact_sensitive_text_untruncated;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tokio::sync::watch;

use crate::event_hub::{Batch4State, sync_db_events_and_notify};
use crate::features::af_cli::cli::{
    AfCallKind, AfInvokeOptions, AfInvokeResult, WorkerAutonomyPreset, build_af_op_argv,
    desk_host_id, invoke_af_with_options, resolve_af_executable_with_default_xdg,
    start_provider_from_argv, with_exec_args, with_host_arg,
};
use crate::features::af_cli::completion_receipt::AfRunReceipt;
use crate::features::af_cli::js_json::JsValue;
use crate::features::af_cli::tamper_verdict_gate::{self, GitDiffError, TamperOutcome};
use crate::features::af_cli::worker_autonomy::{
    preset_to_autonomy_level, worker_preset_for_autonomy,
};
use crate::features::read_api::registry::Registry;
use crate::http_primitives::run_db;
use crate::providers::SupportedProvider;

const DEFAULT_DELEGATION_POLL_MS: u64 = 2_000;
const MIN_DELEGATION_POLL_MS: u64 = 20;
const MAX_DELEGATION_POLL_MS: u64 = 30_000;
const DEFAULT_DELEGATION_MAX_WAIT_MS: u64 = 4 * 60 * 60 * 1_000;
const MAX_CONSECUTIVE_UNOBSERVABLE_POLLS: u32 = 5;
const RUN_DONE_EVENT_NAME: &str = "run.done";
const EVENTS_SCHEMA: &str = "af-events/1";
const RUN_DONE_TOTAL_BUDGET: Duration = Duration::from_secs(120);
const RUN_DONE_PAGE_LIMIT: usize = 256;
const RUN_DONE_READ_TIMEOUT: Duration = Duration::from_secs(30);
const SUMMARY_READ_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Debug, Clone)]
pub enum DelegationOrigin {
    Room {
        room_id: String,
        card_id: Option<String>,
        bot_id: String,
    },
    Bot {
        bot_id: String,
        conversation_id: Option<String>,
    },
    Workflow {
        bot_id: String,
        workflow_run_id: String,
        handoff_id: String,
    },
}

#[derive(Debug, Clone)]
pub struct WorkflowDelegationApproveRequest {
    pub workflow_run_id: String,
    pub handoff_id: String,
    pub generation: i64,
    pub bot_id: String,
    pub repo_id: String,
    pub task_summary: String,
    pub actor: String,
}

#[derive(Debug, Clone)]
pub struct AfDelegationParams {
    pub origin: DelegationOrigin,
    pub project: Option<ProjectRecord>,
    pub title: String,
    pub task: String,
    pub branch_name: String,
    pub provider: Option<String>,
    pub composition: Option<String>,
    pub model: Option<String>,
    pub effort: Option<String>,
    pub managed: bool,
    pub taint: bool,
    pub approval_binding: Option<AfDelegationApprovalBinding>,
    pub target_paths: Option<Vec<String>>,
}

fn resolve_public_project_id(db: &DeskDb, stored_id: &str) -> String {
    let mut id = stored_id.to_string();
    if let Ok(aliases) = Registry::aliases(db) {
        aliases.public_id(&mut id);
    }
    id
}

pub fn extract_delegation_target_paths(body: &Value) -> Result<Option<Vec<String>>, &'static str> {
    let raw = body
        .get("targetPaths")
        .or_else(|| body.get("paths"))
        .or_else(|| body.get("files"));
    if let Some(val) = raw {
        let Some(arr) = val.as_array() else {
            return Err("targetPaths must be an array of relative path strings");
        };
        let mut out = Vec::with_capacity(arr.len());
        for item in arr {
            let Some(s) = item.as_str().map(str::trim).filter(|s| !s.is_empty()) else {
                return Err("targetPaths entries must be non-empty strings");
            };
            out.push(s.to_string());
        }
        return Ok(if out.is_empty() { None } else { Some(out) });
    }
    if let Some(val) = body.get("targetPath") {
        let Some(s) = val.as_str().map(str::trim).filter(|s| !s.is_empty()) else {
            return Err("targetPath must be a non-empty string");
        };
        return Ok(Some(vec![s.to_string()]));
    }
    Ok(None)
}

pub fn check_project_allows_code_delegation(
    project: &ProjectRecord,
    target_paths: Option<&[String]>,
) -> Result<(), (http::StatusCode, &'static str, String)> {
    match project.project_mode {
        af_desk_db::models::ProjectMode::General => Err((
            http::StatusCode::BAD_REQUEST,
            "general_project_delegation_forbidden",
            "General projects do not allow coding delegation; use POST /api/bots/{botId}/document-drafts for document drafts.".to_string(),
        )),
        af_desk_db::models::ProjectMode::Mixed => {
            let globs = project
                .code_scope_globs
                .as_deref()
                .filter(|g| !g.is_empty())
                .ok_or_else(|| {
                    (
                        http::StatusCode::FORBIDDEN,
                        "outside_code_scope",
                        "Mixed project codeScopeGlobs is missing or invalid.".to_string(),
                    )
                })?;
            let paths = target_paths.filter(|p| !p.is_empty()).ok_or_else(|| {
                (
                    http::StatusCode::FORBIDDEN,
                    "scope_paths_required",
                    "Mixed project coding delegation requires explicit targetPaths inside codeScopeGlobs.".to_string(),
                )
            })?;
            for raw in paths {
                let (_, rel) = af_desk_db::models::resolve_real_project_relative_path(
                    Path::new(&project.path),
                    raw,
                )
                .map_err(|err| match err {
                    DbError::Forbidden { code, message } => {
                        (http::StatusCode::FORBIDDEN, code, message)
                    }
                    DbError::NotFound { code, message } => {
                        (http::StatusCode::NOT_FOUND, code, message)
                    }
                    DbError::InvalidInput { code, message } => {
                        (http::StatusCode::BAD_REQUEST, code, message)
                    }
                    other => (
                        http::StatusCode::BAD_REQUEST,
                        "outside_code_scope",
                        other.to_string(),
                    ),
                })?;
                if !af_desk_db::models::path_matches_any_code_scope_glob(&rel, globs) {
                    return Err((
                        http::StatusCode::FORBIDDEN,
                        "outside_code_scope",
                        format!(
                            "Delegation target '{rel}' is outside mixed project codeScopeGlobs."
                        ),
                    ));
                }
            }
            Err((
                http::StatusCode::FORBIDDEN,
                "mixed_scope_unenforceable",
                "af start does not yet support path-scope enforcement for mixed projects."
                    .to_string(),
            ))
        }
        af_desk_db::models::ProjectMode::Coding => Ok(()),
    }
}

#[derive(Debug, Clone)]
pub struct AfDelegationApprovalBinding {
    pub approval_id: String,
    pub actor: String,
    pub run_id: String,
    pub step_id: String,
    pub payload_sha256: String,
    pub policy_epoch: i64,
    pub allow_pending_improvement: bool,
    pub expected_head_sha: Option<String>,
}

#[derive(Debug, Clone)]
pub struct AfDelegationStartMetadata {
    pub af_run_id: String,
    pub branch: Option<String>,
    pub worktree: Option<String>,
}

#[derive(Debug, Clone)]
pub enum AfDelegationOutcome {
    Delegated {
        delegation_id: String,
        request_id: String,
        af_run_id: String,
        status: String,
        project_id: String,
        project_name: String,
        project_path: PathBuf,
        branch: Option<String>,
        worktree: Option<String>,
        tainted: bool,
        prefill: Value,
    },
    FallbackPrefill {
        fallback_reason_code: &'static str,
        reason: String,
        tainted: bool,
        prefill: Value,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PolledAfRunStatus {
    Running,
    NeedsYou,
    Done {
        branch: Option<String>,
        worktree: Option<String>,
        summary_sha: Option<String>,
    },
    Aborted {
        reason: Option<String>,
        branch: Option<String>,
        worktree: Option<String>,
    },
    Failed {
        reason: Option<String>,
        branch: Option<String>,
        worktree: Option<String>,
    },
}

fn delegation_poll_interval(realtime: &Batch4State) -> Duration {
    #[cfg(any(test, feature = "test-support"))]
    if let Some(interval) = realtime.delegation_poll_interval() {
        return interval;
    }
    #[cfg(not(any(test, feature = "test-support")))]
    let _ = realtime;
    let raw_ms = std::env::var("AFDESK_DELEGATION_POLL_MS")
        .ok()
        .and_then(|v| v.trim().parse::<u64>().ok())
        .unwrap_or(DEFAULT_DELEGATION_POLL_MS);
    Duration::from_millis(raw_ms.clamp(MIN_DELEGATION_POLL_MS, MAX_DELEGATION_POLL_MS))
}

fn delegation_max_wait() -> Duration {
    let raw_ms = std::env::var("AFDESK_DELEGATION_MAX_WAIT_MS")
        .ok()
        .and_then(|v| v.trim().parse::<u64>().ok())
        .unwrap_or(DEFAULT_DELEGATION_MAX_WAIT_MS);
    Duration::from_millis(raw_ms.max(1_000))
}

fn build_prefill_payload(params: &AfDelegationParams) -> Value {
    let mut prefill = json!({
        "projectId": params.project.as_ref().map(|p| p.id.as_str()),
        "projectName": params.project.as_ref().map(|p| p.name.as_str()),
        "projectPath": params.project.as_ref().map(|p| p.path.as_str()),
        "defaultBranch": params.project.as_ref().and_then(|p| p.default_branch.as_deref()),
        "branchName": params.branch_name,
        "task": params.task,
        "tainted": params.taint,
    });
    if let Some(map) = prefill.as_object_mut() {
        match &params.origin {
            DelegationOrigin::Room {
                room_id, card_id, ..
            } => {
                map.insert("sourceRoomId".to_string(), Value::String(room_id.clone()));
                if let Some(cid) = card_id {
                    map.insert("sourceCardId".to_string(), Value::String(cid.clone()));
                }
            }
            DelegationOrigin::Bot {
                bot_id,
                conversation_id,
            } => {
                map.insert("sourceBotId".to_string(), Value::String(bot_id.clone()));
                if let Some(cid) = conversation_id {
                    map.insert(
                        "sourceConversationId".to_string(),
                        Value::String(cid.clone()),
                    );
                }
            }
            DelegationOrigin::Workflow {
                bot_id,
                workflow_run_id,
                handoff_id,
            } => {
                map.insert("sourceBotId".to_string(), Value::String(bot_id.clone()));
                map.insert(
                    "sourceWorkflowRunId".to_string(),
                    Value::String(workflow_run_id.clone()),
                );
                map.insert(
                    "sourceHandoffId".to_string(),
                    Value::String(handoff_id.clone()),
                );
            }
        }
    }
    prefill
}

const DELEGATION_STEP_PREFIX: &str = "af_delegate_";

fn new_delegation_step_id() -> String {
    format!("{DELEGATION_STEP_PREFIX}{}", new_uuid())
}

fn delegation_run_id(origin: &DelegationOrigin, step_id: &str) -> String {
    match origin {
        DelegationOrigin::Room {
            room_id,
            card_id: Some(card_id),
            ..
        } => format!("room:{room_id}:{card_id}"),
        DelegationOrigin::Room {
            room_id,
            card_id: None,
            ..
        } => format!("room:{room_id}:{step_id}"),
        DelegationOrigin::Bot { bot_id, .. } => format!("bot:{bot_id}:{step_id}"),
        DelegationOrigin::Workflow {
            workflow_run_id, ..
        } => format!("wf:{workflow_run_id}:{step_id}"),
    }
}

fn delegation_core_origin(step_id: &str) -> String {
    format!("bot:{step_id}")
}

fn is_workflow_origin(rec: &AfDelegationRecord) -> bool {
    if rec.run_id.starts_with("wf:") {
        return true;
    }
    rec.receipt_json
        .as_ref()
        .and_then(|v| v.get("originKind"))
        .and_then(Value::as_str)
        == Some("workflow")
}

fn origin_receipt_fields(origin: &DelegationOrigin) -> Value {
    match origin {
        DelegationOrigin::Room {
            room_id,
            card_id,
            bot_id,
        } => json!({
            "originKind": "room",
            "originRoomId": room_id,
            "originCardId": card_id,
            "originBotId": bot_id,
            "originConversationId": Value::Null,
        }),
        DelegationOrigin::Bot {
            bot_id,
            conversation_id,
        } => json!({
            "originKind": "bot",
            "originRoomId": Value::Null,
            "originCardId": Value::Null,
            "originBotId": bot_id,
            "originConversationId": conversation_id,
        }),
        DelegationOrigin::Workflow {
            bot_id,
            workflow_run_id,
            handoff_id,
        } => json!({
            "originKind": "workflow",
            "originRoomId": Value::Null,
            "originCardId": Value::Null,
            "originBotId": bot_id,
            "originConversationId": Value::Null,
            "originWorkflowRunId": workflow_run_id,
            "originHandoffId": handoff_id,
        }),
    }
}

fn merge_origin_into_receipt(mut receipt: Value, origin: &DelegationOrigin) -> Value {
    if let (Some(dst), Some(src)) = (
        receipt.as_object_mut(),
        origin_receipt_fields(origin).as_object(),
    ) {
        for (k, v) in src {
            dst.insert(k.clone(), v.clone());
        }
    }
    receipt
}

pub use crate::git_env::is_real_git_repo;

pub fn non_empty_json_str<'a>(val: &'a Value, keys: &[&str]) -> Option<&'a str> {
    for key in keys {
        if let Some(s) = val
            .get(*key)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            return Some(s);
        }
    }
    None
}

pub fn parse_af_start_output(stdout: &str) -> Option<AfDelegationStartMetadata> {
    let mut af_run_id: Option<String> = None;
    let mut branch: Option<String> = None;
    let mut worktree: Option<String> = None;

    let mut inspect_obj = |val: &Value| {
        if let Some(run) =
            non_empty_json_str(val, &["run", "run_id", "runId", "af_run_id", "afRunId"])
        {
            af_run_id = Some(run.to_string());
        }
        if let Some(b) = non_empty_json_str(val, &["branch", "branchName", "branch_name"]) {
            branch = Some(b.to_string());
        }
        if let Some(wt) = non_empty_json_str(val, &["worktree", "worktreePath", "worktree_path"]) {
            worktree = Some(wt.to_string());
        }
    };

    let mut found_obj = false;
    for line in stdout.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Ok(val) = serde_json::from_str::<Value>(trimmed)
            && val.is_object()
        {
            inspect_obj(&val);
            found_obj = true;
        }
    }
    if !found_obj
        && let Ok(val) = serde_json::from_str::<Value>(stdout.trim())
        && val.is_object()
    {
        inspect_obj(&val);
    }

    af_run_id.map(|id| AfDelegationStartMetadata {
        af_run_id: id,
        branch,
        worktree,
    })
}

pub fn parse_af_status_board_for_run(
    stdout: &str,
    af_run_id: &str,
    request_id: &str,
    repo_id: &str,
) -> Option<PolledAfRunStatus> {
    let root = serde_json::from_str::<Value>(stdout.trim()).ok()?;
    if !root.is_object() {
        return None;
    }
    if root.pointer("/project/id").and_then(Value::as_str) != Some(repo_id) {
        return None;
    }

    if let Some(runs) = root.get("runs").and_then(Value::as_array) {
        let entry = runs
            .first()
            .filter(|r| r.get("run").and_then(Value::as_str) == Some(af_run_id));

        if let Some(run_obj) = entry {
            let desired = run_obj
                .get("desired")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let card_state = non_empty_json_str(run_obj, &["card_state", "cardState"])
                .map(str::to_ascii_uppercase)
                .unwrap_or_default();
            let waiting_on = non_empty_json_str(run_obj, &["waiting_on", "waitingOn"])
                .map(str::to_ascii_lowercase)
                .unwrap_or_default();
            let provider_block_exhausted =
                crate::features::af_cli::attach_plan::parse_provider_block(run_obj)
                    .is_some_and(|block| block.exhausted);
            let branch = non_empty_json_str(run_obj, &["branch", "branchName", "branch_name"])
                .map(ToString::to_string);
            let worktree =
                non_empty_json_str(run_obj, &["worktree", "worktreePath", "worktree_path"])
                    .map(ToString::to_string);
            let reason =
                non_empty_json_str(run_obj, &["reason", "cause", "error"]).map(ToString::to_string);

            if desired == "done" {
                return Some(PolledAfRunStatus::Done {
                    branch,
                    worktree,
                    summary_sha: None,
                });
            }
            if matches!(desired, "aborted" | "cancelled" | "canceled") {
                return Some(PolledAfRunStatus::Aborted {
                    reason,
                    branch,
                    worktree,
                });
            }
            if desired == "failed" || card_state == "FAILED" {
                return Some(PolledAfRunStatus::Failed {
                    reason,
                    branch,
                    worktree,
                });
            }
            if (!waiting_on.is_empty() && waiting_on != "none") || provider_block_exhausted {
                return Some(PolledAfRunStatus::NeedsYou);
            }
            return Some(PolledAfRunStatus::Running);
        }
    }

    if let Some(requests) = root.get("requests").and_then(Value::as_array)
        && let Some(req_obj) = requests.iter().find(|r| {
            non_empty_json_str(r, &["request_id", "requestId"]) == Some(request_id)
                || non_empty_json_str(r, &["run", "run_id", "runId"]) == Some(af_run_id)
        })
    {
        let state = non_empty_json_str(req_obj, &["state"])
            .map(str::to_ascii_lowercase)
            .unwrap_or_default();
        let cause =
            non_empty_json_str(req_obj, &["cause", "reason", "error"]).map(ToString::to_string);
        if matches!(state.as_str(), "failed" | "refused" | "error")
            || cause
                .as_deref()
                .is_some_and(|c| c.to_ascii_lowercase().starts_with("refused:"))
        {
            return Some(PolledAfRunStatus::Failed {
                reason: cause.or(Some(state)),
                branch: None,
                worktree: None,
            });
        }
        if matches!(state.as_str(), "cancelled" | "canceled" | "aborted") {
            return Some(PolledAfRunStatus::Aborted {
                reason: cause,
                branch: None,
                worktree: None,
            });
        }
        return Some(PolledAfRunStatus::Running);
    }

    None
}

fn is_head_commit_sha(value: &str) -> bool {
    value.len() == 40
        && value
            .bytes()
            .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

#[cfg(test)]
pub fn parse_af_summary_conditions(stdout: &str) -> Option<String> {
    parse_af_summary(stdout, None, None).map(|summary| summary.sha)
}

struct AfSummary {
    sha: String,
    scope_exec_output_json: String,
    base_oid: Option<String>,
}

fn parse_af_summary(
    stdout: &str,
    expected_repo_id: Option<&str>,
    expected_run_id: Option<&str>,
) -> Option<AfSummary> {
    let val = JsValue::parse_strict(stdout.trim())?;
    if let Some(repo_id) = expected_repo_id {
        if let Some(proj) = val.get("project") {
            let matches = proj
                .as_str()
                .or_else(|| proj.get("id").and_then(JsValue::as_str))
                == Some(repo_id);
            if !matches {
                return None;
            }
        }
        for key in ["project_id", "projectId"] {
            if let Some(pid) = val.get(key)
                && pid.as_str() != Some(repo_id)
            {
                return None;
            }
        }
    }
    if let Some(run_id) = expected_run_id {
        for key in ["run", "run_id", "runId", "afRunId"] {
            if let Some(rid) = val.get(key)
                && rid.as_str() != Some(run_id)
            {
                return None;
            }
        }
    }
    let summary = val.get("summary")?;
    let sha = summary.get("sha")?.as_str()?;
    if !is_head_commit_sha(sha) {
        return None;
    }
    let verify = summary.get("verify")?;
    if !verify.is_array() {
        return None;
    }
    let base_oid = summary
        .get("base_oid")
        .and_then(JsValue::as_str)
        .filter(|oid| is_head_commit_sha(oid))
        .map(ToString::to_string);
    Some(AfSummary {
        sha: sha.to_string(),
        scope_exec_output_json: verify.stringify(),
        base_oid,
    })
}

pub fn parse_board_run_id_for_request_or_origin(
    stdout: &str,
    repo_id: &str,
    request_id: &str,
    expected_origin: &str,
) -> Option<String> {
    let root = serde_json::from_str::<Value>(stdout.trim()).ok()?;
    if !root.is_object() {
        return None;
    }
    if root.pointer("/project/id").and_then(Value::as_str) != Some(repo_id) {
        return None;
    }
    let entry_matches = |obj: &Value| {
        let req_val = non_empty_json_str(obj, &["request_id", "requestId"]);
        let orig_val = non_empty_json_str(obj, &["origin"]);
        match (req_val, orig_val) {
            (Some(r), Some(o)) => r == request_id && o == expected_origin,
            (Some(r), None) => r == request_id,
            (None, Some(o)) => o == expected_origin,
            (None, None) => false,
        }
    };
    if let Some(runs) = root.get("runs").and_then(Value::as_array)
        && let Some(entry) = runs.iter().find(|r| entry_matches(r))
        && let Some(rid) = non_empty_json_str(entry, &["run", "run_id", "runId", "afRunId"])
    {
        return Some(rid.to_string());
    }
    if let Some(requests) = root.get("requests").and_then(Value::as_array)
        && let Some(entry) = requests.iter().find(|r| entry_matches(r))
        && let Some(rid) = non_empty_json_str(entry, &["run", "run_id", "runId", "afRunId"])
    {
        return Some(rid.to_string());
    }
    None
}

pub fn extract_run_done_line<'a>(stdout: &'a str, af_run_id: &str) -> Option<&'a str> {
    stdout
        .split('\n')
        .map(|line| line.strip_suffix('\r').unwrap_or(line))
        .find(|line| {
            let Ok(val) = serde_json::from_str::<Value>(line) else {
                return false;
            };
            val.get("schema").and_then(Value::as_str) == Some(EVENTS_SCHEMA)
                && val.get("name").and_then(Value::as_str) == Some(RUN_DONE_EVENT_NAME)
                && val
                    .pointer("/attributes/agent_flow.run_id")
                    .and_then(Value::as_str)
                    == Some(af_run_id)
        })
}

pub fn run_done_line_sha256(line: &str) -> String {
    format!("{:x}", Sha256::digest(line.as_bytes()))
}

fn parse_resume_after_seq(stderr: &str) -> Option<u64> {
    let mut tokens = stderr.split_whitespace();
    while let Some(token) = tokens.next() {
        if token == "--after-seq" {
            return tokens.next()?.parse().ok();
        }
    }
    None
}

enum DoneVerdict {
    Verified {
        summary_sha: String,
        run_done_line: String,
        run_done_event_sha256: String,
        scope_exec_output_json: String,
        base_oid: Option<String>,
    },
    Unmet(&'static str),
    Unobservable(&'static str),
    Interrupted,
}

enum RunDoneRead {
    Found(String),
    Absent,
    Unavailable,
    Interrupted,
}

struct RunStatusRead<'a> {
    db: &'a Arc<DeskDb>,
    data_dir: &'a Path,
    project_path: &'a Path,
    project_id: &'a str,
    af_run_id: &'a str,
    shutdown_rx: Option<&'a watch::Receiver<bool>>,
}

impl AfDelegationPollContext {
    fn status_read(&self) -> RunStatusRead<'_> {
        RunStatusRead {
            db: &self.db,
            data_dir: &self.data_dir,
            project_path: &self.project_path,
            project_id: &self.project_id,
            af_run_id: &self.af_run_id,
            shutdown_rx: self.shutdown_rx.as_ref(),
        }
    }
}

pub(crate) async fn run_done_event_digest(
    db: &Arc<DeskDb>,
    data_dir: &Path,
    project_path: &Path,
    project_id: &str,
    af_run_id: &str,
    budget: Duration,
) -> Option<String> {
    if [project_id, af_run_id].iter().any(|id| {
        id.is_empty()
            || id.starts_with('-')
            || id.chars().any(|c| c.is_control() || c.is_whitespace())
    }) {
        return None;
    }
    let source = RunStatusRead {
        db,
        data_dir,
        project_path,
        project_id,
        af_run_id,
        shutdown_rx: None,
    };
    match read_run_done_line(&source, EventReadBudget::Digest(budget), &mut None).await {
        RunDoneRead::Found(line) => Some(run_done_line_sha256(&line)),
        _ => None,
    }
}

async fn invoke_project_status(
    ctx: &RunStatusRead<'_>,
    tail: Vec<String>,
    timeout: Option<Duration>,
) -> Option<AfInvokeResult> {
    let mut argv = vec![
        "status".to_string(),
        "--project".to_string(),
        ctx.project_id.to_owned(),
    ];
    argv.extend(tail);
    let out = invoke_af_with_options(AfInvokeOptions {
        home_dir: ctx.data_dir,
        cwd: ctx.project_path,
        argv: &argv,
        kind: AfCallKind::Read,
        human: false,
        timeout_override: timeout,
        kill_grace_override: None,
        state_root_override: None,
        publish_credential: None,
    })
    .await
    .ok()?;
    (!out.timed_out).then_some(out)
}

async fn poll_interrupted(ctx: &RunStatusRead<'_>) -> bool {
    ctx.shutdown_rx.is_some_and(|rx| *rx.borrow())
        || run_db(ctx.db, |d| d.is_estop_active())
            .await
            .unwrap_or(true)
}

enum EventReadBudget {
    Poll(Duration),
    Digest(Duration),
}

async fn read_run_done_line(
    ctx: &RunStatusRead<'_>,
    budget: EventReadBudget,
    cursor: &mut Option<u64>,
) -> RunDoneRead {
    let started = Instant::now();
    let mut found_line: Option<String> = None;
    for _ in 0..RUN_DONE_PAGE_LIMIT {
        if poll_interrupted(ctx).await {
            return RunDoneRead::Interrupted;
        }
        let elapsed = started.elapsed();
        let timeout = match budget {
            EventReadBudget::Poll(limit) if elapsed < limit => RUN_DONE_READ_TIMEOUT,
            EventReadBudget::Digest(limit) if elapsed < limit => limit - elapsed,
            _ => return RunDoneRead::Unavailable,
        };
        let mut tail = vec![
            "--run".to_string(),
            ctx.af_run_id.to_owned(),
            "--watch".to_string(),
            "--events".to_string(),
        ];
        if let Some(seq) = *cursor {
            tail.push("--after-seq".to_string());
            tail.push(seq.to_string());
        }
        let Some(out) = invoke_project_status(ctx, tail, Some(timeout)).await else {
            return RunDoneRead::Unavailable;
        };
        if !matches!(out.code, Some(0 | 1)) {
            return RunDoneRead::Unavailable;
        }
        if let Some(line) = extract_run_done_line(&out.stdout, ctx.af_run_id) {
            if let Some(existing) = found_line.as_deref()
                && existing != line
            {
                return RunDoneRead::Unavailable;
            }
            found_line = Some(line.to_string());
        }
        if out.code == Some(0) {
            return match found_line {
                Some(line) => RunDoneRead::Found(line),
                None => RunDoneRead::Absent,
            };
        }
        match parse_resume_after_seq(&out.stderr) {
            Some(seq) if seq > cursor.unwrap_or(0) => *cursor = Some(seq),
            _ => return RunDoneRead::Unavailable,
        }
    }
    RunDoneRead::Unavailable
}

async fn verify_finished_run(
    ctx: &AfDelegationPollContext,
    budget: Duration,
    cursor: &mut Option<u64>,
) -> DoneVerdict {
    let source = ctx.status_read();
    if poll_interrupted(&source).await {
        return DoneVerdict::Interrupted;
    }
    let Some(summary_out) = invoke_project_status(
        &source,
        vec![
            "--run".to_string(),
            ctx.af_run_id.clone(),
            "--summary".to_string(),
        ],
        Some(SUMMARY_READ_TIMEOUT),
    )
    .await
    else {
        return DoneVerdict::Unobservable("af_status_unavailable");
    };
    if summary_out.code != Some(0) {
        return DoneVerdict::Unobservable("af_status_unavailable");
    }
    let Some(AfSummary {
        sha: summary_sha,
        scope_exec_output_json,
        base_oid,
    }) = parse_af_summary(
        &summary_out.stdout,
        Some(&ctx.project_id),
        Some(&ctx.af_run_id),
    )
    else {
        return DoneVerdict::Unmet("summary_conditions_unmet");
    };
    match read_run_done_line(&source, EventReadBudget::Poll(budget), cursor).await {
        RunDoneRead::Found(line) => DoneVerdict::Verified {
            summary_sha,
            run_done_event_sha256: run_done_line_sha256(&line),
            run_done_line: line,
            scope_exec_output_json,
            base_oid,
        },
        RunDoneRead::Absent => DoneVerdict::Unmet("run_done_event_missing"),
        RunDoneRead::Unavailable => DoneVerdict::Unobservable("af_status_unavailable"),
        RunDoneRead::Interrupted => DoneVerdict::Interrupted,
    }
}

pub fn format_korean_delegation_completion_summary(
    af_run_id: &str,
    project_name: &str,
    terminal_status: &PolledAfRunStatus,
) -> String {
    let (headline, branch, worktree, summary_sha, reason) = match terminal_status {
        PolledAfRunStatus::Done {
            branch,
            worktree,
            summary_sha,
            ..
        } => (
            "코딩 위임이 완료되었습니다 (`run.done` 확인, 시험 변조 검사 통과).",
            branch.as_deref(),
            worktree.as_deref(),
            summary_sha.as_deref(),
            None,
        ),
        PolledAfRunStatus::Aborted {
            reason,
            branch,
            worktree,
        } => (
            "코딩 위임이 중단되었습니다.",
            branch.as_deref(),
            worktree.as_deref(),
            None,
            reason.as_deref(),
        ),
        PolledAfRunStatus::Failed {
            reason,
            branch,
            worktree,
        } => (
            "코딩 위임이 실패했습니다.",
            branch.as_deref(),
            worktree.as_deref(),
            None,
            reason.as_deref(),
        ),
        PolledAfRunStatus::Running | PolledAfRunStatus::NeedsYou => {
            ("코딩 위임 상태가 갱신되었습니다.", None, None, None, None)
        }
    };

    let mut lines = vec![
        headline.to_string(),
        format!("- 실행 ID: `{af_run_id}`"),
        format!("- 프로젝트: {project_name}"),
    ];
    if let Some(b) = branch.map(str::trim).filter(|s| !s.is_empty()) {
        lines.push(format!("- 브랜치: `{b}`"));
    }
    if let Some(wt) = worktree.map(str::trim).filter(|s| !s.is_empty()) {
        lines.push(format!("- 워크트리: `{wt}`"));
    }
    if let Some(sha) = summary_sha.map(str::trim).filter(|s| !s.is_empty()) {
        let short_sha: String = sha.chars().take(12).collect();
        lines.push(format!("- 커밋: `{short_sha}`"));
    }
    if let Some(r) = reason.map(str::trim).filter(|s| !s.is_empty()) {
        lines.push(format!("- 사유: {}", redact_sensitive_text_untruncated(r)));
    }
    redact_sensitive_text_untruncated(&lines.join("\n"))
}

fn extract_af_refusal_detail(stdout: &str, stderr: &str) -> String {
    let parsed = serde_json::from_str::<Value>(stderr.trim())
        .or_else(|_| serde_json::from_str::<Value>(stdout.trim()))
        .ok();
    if let Some(val) = parsed
        && let Some(msg) = non_empty_json_str(&val, &["message", "refused", "error", "code"])
    {
        return redact_sensitive_text_untruncated(msg);
    }
    let err_trim = stderr.trim();
    if !err_trim.is_empty() {
        return redact_sensitive_text_untruncated(err_trim);
    }
    let out_trim = stdout.trim();
    if !out_trim.is_empty() {
        return redact_sensitive_text_untruncated(out_trim);
    }
    "af start 실행이 거절되었습니다.".to_string()
}

async fn resolve_delegation_autonomy_preset(
    db: &Arc<DeskDb>,
    origin: &DelegationOrigin,
    taint: bool,
) -> WorkerAutonomyPreset {
    if taint {
        return WorkerAutonomyPreset::Interactive;
    }
    let origin = origin.clone();
    let bot_level = run_db(db, move |d| {
        let auth_bot_id = match &origin {
            DelegationOrigin::Bot { bot_id, .. } | DelegationOrigin::Workflow { bot_id, .. } => {
                Some(bot_id.clone())
            }
            DelegationOrigin::Room {
                room_id,
                card_id,
                bot_id,
            } => {
                let Ok(room) = d.get_p4_room(room_id) else {
                    return Ok(None);
                };
                let members: Vec<String> = room
                    .get("members")
                    .and_then(Value::as_array)
                    .map(|arr| {
                        arr.iter()
                            .filter_map(Value::as_str)
                            .map(ToString::to_string)
                            .collect()
                    })
                    .unwrap_or_default();
                let candidate = if let Some(cid) = card_id.as_deref() {
                    let card_bot = d
                        .get_p4_room_owner_card(room_id, cid)
                        .ok()
                        .and_then(|card| {
                            card.get("botId")
                                .and_then(Value::as_str)
                                .map(str::trim)
                                .filter(|s| !s.is_empty())
                                .map(ToString::to_string)
                        });
                    card_bot
                        .or_else(|| {
                            room.get("coordinatorBotId")
                                .and_then(Value::as_str)
                                .map(str::trim)
                                .filter(|s| !s.is_empty())
                                .map(ToString::to_string)
                        })
                        .or_else(|| (members.len() == 1).then(|| members[0].clone()))
                } else {
                    Some(bot_id.clone())
                };
                candidate.filter(|bid| members.iter().any(|m| m == bid))
            }
        };
        let Some(bid) = auth_bot_id else {
            return Ok(None);
        };
        let Ok(bot) = d.get_bot(&bid) else {
            return Ok(None);
        };
        if bot.get("state").and_then(Value::as_str) != Some("active") {
            return Ok(None);
        }
        let level = bot
            .get("autonomyLevel")
            .and_then(Value::as_u64)
            .and_then(|v| u8::try_from(v).ok())
            .and_then(af_desk_db::bot_policy::AutonomyLevel::from_u8);
        Ok(level)
    })
    .await
    .ok()
    .flatten();
    match bot_level {
        Some(level) => WorkerAutonomyPreset::from_bot_autonomy_level(level),
        None => WorkerAutonomyPreset::Interactive,
    }
}

fn stop_block_cause(
    err: &crate::policy_shadow::StopEnforceError,
    estop_cause: &'static str,
) -> &'static str {
    use crate::policy_shadow::StopEnforceError;
    use af_protocol::policy::PolicyDenyReason;
    match err {
        StopEnforceError::Denied(PolicyDenyReason::EstopActive) => estop_cause,
        StopEnforceError::Denied(PolicyDenyReason::HostBootHold) => {
            "호스트가 부팅 보류(boot-hold) 상태라"
        }
        StopEnforceError::Denied(PolicyDenyReason::ScopePaused) => "실행 범위가 일시정지되어",
        StopEnforceError::Denied(PolicyDenyReason::ProjectPaused) => {
            "프로젝트 실행 범위가 일시정지되어"
        }
        StopEnforceError::Denied(PolicyDenyReason::ProviderDisabled) => "프로바이더가 꺼져 있어",
        StopEnforceError::Denied(PolicyDenyReason::CredentialForwardingForbidden) => {
            "다른 프로바이더의 계정이라"
        }
        StopEnforceError::Denied(PolicyDenyReason::CompletionSpoofingForbidden) => {
            "프로바이더 계약이 완료 위조를 막지 않아"
        }
        StopEnforceError::Denied(PolicyDenyReason::PermissionEscalationDenied) => {
            "다른 부모가 소유한 실행이라"
        }
        StopEnforceError::Denied(PolicyDenyReason::ProviderContractUnsupported) => {
            "프로바이더 계약이 이 실행을 지원하지 않아"
        }
        StopEnforceError::Denied(PolicyDenyReason::ModelNotAllowed) => "허용 목록에 없는 모델이라",
        StopEnforceError::Denied(PolicyDenyReason::AccountUnavailable) => {
            "사용할 수 있는 계정이 없어"
        }
        StopEnforceError::Denied(PolicyDenyReason::ReadOnlyUnavailable) => {
            "프로바이더가 읽기 전용 실행을 지원하지 않아"
        }
        StopEnforceError::Denied(PolicyDenyReason::OwnerAutonomyCapReadOnly) => {
            "소유자 권한 상한(settings.autonomy.ownerCap)이 read_only로 설정되어 있어"
        }
        StopEnforceError::Denied(PolicyDenyReason::ProtectedPath) => {
            "대상 폴더가 보호하는 폴더이거나 실제 위치를 확인할 수 없어"
        }
        StopEnforceError::TeamBudgetSpent => "팀이 정한 양을 모두 써서",
        StopEnforceError::StateUnavailable(db_err) => {
            crate::policy_shadow::log_stop_state_unavailable(db_err);
            "정지 상태를 확인하지 못해"
        }
    }
}

pub async fn start_af_delegation(
    db: &Arc<DeskDb>,
    realtime: &Arc<Batch4State>,
    data_dir: &Path,
    params: AfDelegationParams,
    shutdown_rx: Option<watch::Receiver<bool>>,
) -> AfDelegationOutcome {
    let prefill = build_prefill_payload(&params);

    let start_host_mode = realtime.current_host_mode();
    let start_project_id = params.project.as_ref().map(|p| p.id.clone());
    let start_stop_check = run_db(db, move |d| {
        let project_paused = start_project_id
            .as_deref()
            .is_some_and(|pid| crate::policy_shadow::is_project_scope_paused(d, pid));
        Ok(crate::policy_shadow::enforce_stop_policy(
            d,
            start_host_mode,
            false,
            project_paused,
        ))
    })
    .await;
    if let Err(stop_err) = crate::policy_shadow::enforce_stop_run_db_result(start_stop_check) {
        return AfDelegationOutcome::FallbackPrefill {
            fallback_reason_code: stop_err.code("estop_state_unavailable"),
            reason: format!(
                "{} 코딩 위임을 시작할 수 없습니다.",
                stop_block_cause(&stop_err, "긴급 중지(E-STOP)가 활성화되어")
            ),
            tainted: params.taint,
            prefill,
        };
    }

    let Some(project) = params.project.clone() else {
        return AfDelegationOutcome::FallbackPrefill {
            fallback_reason_code: "project_not_specified",
            reason: "대상 프로젝트가 지정되지 않아 코딩 세션 프리필로 전환합니다.".to_string(),
            tainted: params.taint,
            prefill,
        };
    };

    if let Err((_, code, msg)) =
        check_project_allows_code_delegation(&project, params.target_paths.as_deref())
    {
        return AfDelegationOutcome::FallbackPrefill {
            fallback_reason_code: code,
            reason: msg,
            tainted: params.taint,
            prefill,
        };
    }

    let project_path = PathBuf::from(&project.path);
    let path_for_git = project_path.clone();
    let is_git = tokio::task::spawn_blocking(move || is_real_git_repo(&path_for_git))
        .await
        .unwrap_or(false);
    if !is_git {
        return AfDelegationOutcome::FallbackPrefill {
            fallback_reason_code: "not_a_git_repo",
            reason: "선택한 프로젝트 경로가 Git 저장소가 아니어서 코딩 세션 프리필로 전환합니다."
                .to_string(),
            tainted: params.taint,
            prefill,
        };
    }

    if let Err(err) = resolve_af_executable_with_default_xdg(data_dir, None) {
        return AfDelegationOutcome::FallbackPrefill {
            fallback_reason_code: "af_unavailable",
            reason: format!(
                "af 코딩 코어 실행 파일을 찾을 수 없어 코딩 세션 프리필로 전환합니다 ({}).",
                err.code
            ),
            tainted: params.taint,
            prefill,
        };
    }

    let bot_id = match &params.origin {
        DelegationOrigin::Room { bot_id, .. }
        | DelegationOrigin::Bot { bot_id, .. }
        | DelegationOrigin::Workflow { bot_id, .. } => bot_id.clone(),
    };
    let (run_id, step_id) = match &params.approval_binding {
        Some(binding) => (binding.run_id.clone(), binding.step_id.clone()),
        None => {
            let step_id = new_delegation_step_id();
            (delegation_run_id(&params.origin, &step_id), step_id)
        }
    };
    let request_id = af_delegation_request_id(&run_id, &step_id);
    let origin_str = delegation_core_origin(&step_id);

    let stored_project_id = project.id.clone();
    let public_project_id = run_db(db, move |d| {
        Ok(resolve_public_project_id(d, &stored_project_id))
    })
    .await
    .unwrap_or_else(|_| project.id.clone());

    let mut start_body = json!({
        "project": public_project_id,
        "requestId": request_id,
        "origin": origin_str,
        "title": params.title,
        "task": params.task,
        "managed": params.managed,
    });
    if let Some(map) = start_body.as_object_mut() {
        if let Some(provider_raw) = params
            .provider
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            match SupportedProvider::from_id(provider_raw) {
                Ok(p) if p.descriptor().capabilities.af_coding_delegation => {
                    map.insert("provider".to_string(), Value::String(p.id().to_string()));
                }
                Ok(p) => {
                    return AfDelegationOutcome::FallbackPrefill {
                        fallback_reason_code: "unsupported_af_coding_provider",
                        reason: format!(
                            "프로바이더 '{}'는 `af` 코딩 위임을 지원하지 않아 코딩 세션 프리필로 전환합니다.",
                            p.id()
                        ),
                        tainted: params.taint,
                        prefill,
                    };
                }
                Err(_) => {
                    return AfDelegationOutcome::FallbackPrefill {
                        fallback_reason_code: "invalid_provider",
                        reason: format!(
                            "알 수 없는 프로바이더 '{provider_raw}'가 지정되어 코딩 세션 프리필로 전환합니다."
                        ),
                        tainted: params.taint,
                        prefill,
                    };
                }
            }
        }
        if let Some(comp) = params
            .composition
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            map.insert("composition".to_string(), Value::String(comp.to_string()));
        }
        if let Some(model) = params
            .model
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            map.insert("model".to_string(), Value::String(model.to_string()));
        }
        if let Some(effort) = params
            .effort
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            map.insert("effort".to_string(), Value::String(effort.to_string()));
        }
    }

    let argv = match build_af_op_argv("start", &start_body) {
        Ok(Some((argv, _))) => argv,
        Ok(None) => {
            return AfDelegationOutcome::FallbackPrefill {
                fallback_reason_code: "af_start_unsupported",
                reason: "af start 명령을 구성하지 못해 코딩 세션 프리필로 전환합니다.".to_string(),
                tainted: params.taint,
                prefill,
            };
        }
        Err((code, msg)) => {
            return AfDelegationOutcome::FallbackPrefill {
                fallback_reason_code: code,
                reason: msg,
                tainted: params.taint,
                prefill,
            };
        }
    };

    let pending_receipt = merge_origin_into_receipt(
        json!({
            "origin": origin_str,
            "projectId": public_project_id,
            "projectName": project.name,
            "tainted": params.taint,
        }),
        &params.origin,
    );
    let create_input = CreateAfDelegationInput {
        delegation_id: None,
        request_id: request_id.clone(),
        bot_id,
        run_id,
        step_id,
        repo_id: project.id.clone(),
        task: params.task.clone(),
        taint: params.taint,
        af_run_id: None,
        status: AF_DELEGATION_STATUS_PENDING.to_string(),
        receipt_json: Some(pending_receipt),
    };
    let submit_json = match params.target_paths.as_ref() {
        Some(paths) => json!({ "startBody": start_body, "targetPaths": paths }),
        None => json!({ "startBody": start_body }),
    };
    let approval = params
        .approval_binding
        .as_ref()
        .map(|binding| AfDelegationApprovalConsume {
            approval_id: binding.approval_id.clone(),
            actor: binding.actor.clone(),
            payload_sha256: binding.payload_sha256.clone(),
            policy_epoch: binding.policy_epoch,
            allow_pending_improvement: binding.allow_pending_improvement,
            expected_head_sha: binding.expected_head_sha.clone(),
        });
    let pending_record = match run_db(db, move |d| {
        d.submit_af_delegation(&create_input, &submit_json, approval.as_ref())
    })
    .await
    {
        Ok(rec) => rec,
        Err(err) => {
            let (fallback_reason_code, reason) = persist_failure_reason(&err);
            sync_db_events_and_notify(db, realtime).await;
            return AfDelegationOutcome::FallbackPrefill {
                fallback_reason_code,
                reason,
                tainted: params.taint,
                prefill,
            };
        }
    };
    sync_db_events_and_notify(db, realtime).await;

    submit_persisted_delegation(
        db,
        realtime,
        data_dir,
        PersistedSubmission {
            record: pending_record,
            project,
            origin: params.origin,
            taint: params.taint,
            argv,
            target_paths: params.target_paths,
        },
        prefill,
        shutdown_rx,
    )
    .await
}

fn persist_failure_reason(err: &DbError) -> (&'static str, String) {
    match err {
        DbError::Conflict { code, .. }
        | DbError::NotFound { code, .. }
        | DbError::Forbidden { code, .. }
        | DbError::InvalidInput { code, .. }
            if *code == "estop_active"
                || code.starts_with("approval_")
                || matches!(
                    *code,
                    "general_project_delegation_forbidden"
                        | "outside_code_scope"
                        | "scope_paths_required"
                        | "mixed_scope_unenforceable"
                        | "invalid_project_mode"
                        | "project_not_found"
                        | "path_escape"
                        | "project_path_unavailable"
                        | "invalid_request"
                        | "bot_not_active"
                        | "stale_report"
                        | "report_only"
                        | "improvement_requires_execute"
                ) =>
        {
            (
                code,
                format!("코딩 위임 승인 또는 기록을 확정하지 못했습니다: {err}"),
            )
        }
        _ => (
            "delegation_persist_failed",
            format!("코딩 위임 기록 저장에 실패했습니다: {err}"),
        ),
    }
}

pub fn workflow_step_executable(kind: &str, delegation_available: bool) -> bool {
    match kind {
        "delegate_af" => delegation_available,
        "ai" | "review" => true,
        _ => true,
    }
}

pub async fn approve_and_spawn_workflow_af_delegation(
    db: &Arc<DeskDb>,
    realtime: &Arc<Batch4State>,
    data_dir: &Path,
    req: WorkflowDelegationApproveRequest,
    shutdown_rx: Option<watch::Receiver<bool>>,
) -> Result<Value, DbError> {
    let mut storage_repo_id = req.repo_id.clone();
    let (project, public_project_id) = run_db(db, move |d| {
        let aliases = Registry::aliases(d)?;
        aliases.storage_id(&mut storage_repo_id);
        let project = d.get_project(&storage_repo_id)?;
        let mut public_id = project.id.clone();
        aliases.public_id(&mut public_id);
        Ok((project, public_id))
    })
    .await
    .map_err(|err| match err {
        DbError::NotFound { .. } => DbError::Conflict {
            code: "project_not_found",
            message: format!("Project {} not found for delegate_af", req.repo_id),
        },
        other => other,
    })?;
    let wf_host_mode = realtime.current_host_mode();
    let wf_bot_id = req.bot_id.clone();
    let wf_project_id = project.id.clone();
    run_db(db, move |d| {
        let bot_paused = crate::policy_shadow::is_bot_scope_paused(d, &wf_bot_id);
        let project_paused = crate::policy_shadow::is_project_scope_paused(d, &wf_project_id);
        crate::policy_shadow::enforce_stop_policy(d, wf_host_mode, bot_paused, project_paused)
            .map_err(crate::policy_shadow::stop_deny_db_error)
    })
    .await?;
    if let Err((status, code, msg)) = check_project_allows_code_delegation(&project, None) {
        return Err(match status {
            http::StatusCode::BAD_REQUEST => DbError::InvalidInput { code, message: msg },
            http::StatusCode::NOT_FOUND => DbError::NotFound { code, message: msg },
            _ => DbError::Forbidden { code, message: msg },
        });
    }
    let project_path = PathBuf::from(&project.path);
    let path_for_git = project_path.clone();
    let is_git = tokio::task::spawn_blocking(move || is_real_git_repo(&path_for_git))
        .await
        .unwrap_or(false);
    if !is_git {
        return Err(DbError::Conflict {
            code: "not_a_git_repo",
            message: "Selected project path is not a Git repository".to_string(),
        });
    }
    if let Err(err) = resolve_af_executable_with_default_xdg(data_dir, None) {
        return Err(DbError::Conflict {
            code: "af_unavailable",
            message: format!("af executable unavailable ({})", err.code),
        });
    }
    let origin = DelegationOrigin::Workflow {
        bot_id: req.bot_id.clone(),
        workflow_run_id: req.workflow_run_id.clone(),
        handoff_id: req.handoff_id.clone(),
    };
    let step_id = new_delegation_step_id();
    let run_id = delegation_run_id(&origin, &step_id);
    let request_id = af_delegation_request_id(&run_id, &step_id);
    let origin_str = delegation_core_origin(&step_id);
    let title = req
        .task_summary
        .lines()
        .next()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("workflow-delegate-af")
        .chars()
        .take(120)
        .collect::<String>();
    let start_body = json!({
        "project": public_project_id,
        "requestId": request_id,
        "origin": origin_str,
        "title": title,
        "task": req.task_summary,
        "managed": true,
    });
    let argv = match build_af_op_argv("start", &start_body) {
        Ok(Some((argv, _))) => argv,
        Ok(None) => {
            return Err(DbError::Conflict {
                code: "af_start_unsupported",
                message: "Could not construct af start command".to_string(),
            });
        }
        Err((code, msg)) => {
            return Err(DbError::InvalidInput { code, message: msg });
        }
    };
    let pending_receipt = merge_origin_into_receipt(
        json!({
            "origin": origin_str,
            "projectId": public_project_id,
            "projectName": project.name,
            "tainted": false,
        }),
        &origin,
    );
    let wf_run_id_for_steps = req.workflow_run_id.clone();
    let wf_host_mode_recheck = realtime.current_host_mode();
    let wf_bot_id_recheck = req.bot_id.clone();
    let wf_project_id_recheck = project.id.clone();
    let input = WorkflowAfDelegationInput {
        workflow_run_id: req.workflow_run_id,
        handoff_id: req.handoff_id,
        generation: req.generation,
        actor: req.actor,
        create: CreateAfDelegationInput {
            delegation_id: None,
            request_id,
            bot_id: req.bot_id,
            run_id,
            step_id,
            repo_id: project.id.clone(),
            task: req.task_summary,
            taint: false,
            af_run_id: None,
            status: AF_DELEGATION_STATUS_PENDING.to_string(),
            receipt_json: Some(pending_receipt),
        },
        submit_json: json!({ "startBody": start_body }),
    };
    let (started, snapshot) = run_db(db, move |d| {
        let bot_paused = crate::policy_shadow::is_bot_scope_paused(d, &wf_bot_id_recheck);
        let project_paused =
            crate::policy_shadow::is_project_scope_paused(d, &wf_project_id_recheck);
        crate::policy_shadow::enforce_stop_policy(
            d,
            wf_host_mode_recheck,
            bot_paused,
            project_paused,
        )
        .map_err(crate::policy_shadow::stop_deny_db_error)?;
        let started = d.approve_workflow_af_delegation(&input)?;
        let snapshot = d.list_workflow_steps(&wf_run_id_for_steps)?;
        Ok((started, snapshot))
    })
    .await?;
    sync_db_events_and_notify(db, realtime).await;

    let bg_db = Arc::clone(db);
    let bg_realtime = Arc::clone(realtime);
    let bg_data_dir = data_dir.to_path_buf();
    tokio::spawn(async move {
        let outcome = submit_persisted_delegation(
            &bg_db,
            &bg_realtime,
            &bg_data_dir,
            PersistedSubmission {
                record: started.delegation,
                project,
                origin,
                taint: false,
                argv,
                target_paths: None,
            },
            Value::Null,
            shutdown_rx,
        )
        .await;
        if let AfDelegationOutcome::FallbackPrefill {
            fallback_reason_code: "af_abort_mark_failed",
            reason,
            ..
        } = outcome
        {
            eprintln!("af delegation background abort mark failed: {reason}");
        }
    });
    Ok(snapshot)
}

async fn fail_delegation(
    db: &Arc<DeskDb>,
    realtime: &Arc<Batch4State>,
    upd: UpdateAfDelegationStatusInput,
    outcome_code: &'static str,
    reason: String,
    taint: bool,
    prefill: Value,
) -> AfDelegationOutcome {
    let _ = run_db(db, move |d| d.update_af_delegation_status(&upd)).await;
    sync_db_events_and_notify(db, realtime).await;
    AfDelegationOutcome::FallbackPrefill {
        fallback_reason_code: outcome_code,
        reason,
        tainted: taint,
        prefill,
    }
}

async fn fail_uncertain_workflow_or_delegation(
    db: &Arc<DeskDb>,
    realtime: &Arc<Batch4State>,
    data_dir: &Path,
    origin: &DelegationOrigin,
    upd: UpdateAfDelegationStatusInput,
    outcome_code: &'static str,
    reason: String,
    taint: bool,
    prefill: Value,
    shutdown_rx: Option<watch::Receiver<bool>>,
) -> AfDelegationOutcome {
    let DelegationOrigin::Workflow {
        workflow_run_id, ..
    } = origin
    else {
        return fail_delegation(db, realtime, upd, outcome_code, reason, taint, prefill).await;
    };
    let is_needs_you = upd.status == AF_DELEGATION_STATUS_NEEDS_YOU;
    let res = run_db(db, move |d| d.update_af_delegation_status(&upd)).await;
    sync_db_events_and_notify(db, realtime).await;
    match res {
        Ok((rec, false))
            if rec.status == AF_DELEGATION_STATUS_CANCELLED
                && rec
                    .af_run_id
                    .as_deref()
                    .map(str::trim)
                    .is_none_or(str::is_empty)
                && matches!(
                    rec.receipt_json
                        .as_ref()
                        .and_then(|v| v.get("afAbort"))
                        .and_then(Value::as_str),
                    Some("pending" | "unknown")
                ) =>
        {
            lookup_and_abort_cancelled_workflow_delegation_with_shutdown(
                db,
                realtime,
                data_dir,
                rec,
                shutdown_rx,
            )
            .await;
        }
        Ok((mut rec, true)) if is_needs_you => {
            let wf_rid = workflow_run_id.clone();
            let wf_status = run_db(db, move |d| {
                Ok(d.list_workflow_steps(&wf_rid).ok().and_then(|v| {
                    v.pointer("/workflowRun/status")
                        .and_then(Value::as_str)
                        .map(ToString::to_string)
                }))
            })
            .await
            .ok()
            .flatten();
            if matches!(
                wf_status.as_deref(),
                Some("CANCELLED" | "FAILED" | "SUCCEEDED")
            ) {
                let abort_reason = if wf_status.as_deref() == Some("CANCELLED") {
                    "workflow_cancelled"
                } else {
                    "workflow_cancelled_after_terminal"
                };
                let mut receipt_obj = rec
                    .receipt_json
                    .as_ref()
                    .and_then(Value::as_object)
                    .cloned()
                    .unwrap_or_default();
                let keep_terminal_reason = receipt_obj.get("reason").and_then(Value::as_str)
                    == Some("workflow_cancelled_after_terminal");
                if !keep_terminal_reason {
                    receipt_obj.insert(
                        "reason".to_string(),
                        Value::String(abort_reason.to_string()),
                    );
                }
                rec.receipt_json = Some(Value::Object(receipt_obj));
                lookup_and_abort_cancelled_workflow_delegation_with_shutdown(
                    db,
                    realtime,
                    data_dir,
                    rec,
                    shutdown_rx,
                )
                .await;
            }
        }
        _ => {}
    }
    AfDelegationOutcome::FallbackPrefill {
        fallback_reason_code: outcome_code,
        reason,
        tainted: taint,
        prefill,
    }
}

struct PersistedSubmission {
    record: AfDelegationRecord,
    project: ProjectRecord,
    origin: DelegationOrigin,
    taint: bool,
    argv: Vec<String>,
    target_paths: Option<Vec<String>>,
}

async fn submit_persisted_delegation(
    db: &Arc<DeskDb>,
    realtime: &Arc<Batch4State>,
    data_dir: &Path,
    submission: PersistedSubmission,
    prefill: Value,
    shutdown_rx: Option<watch::Receiver<bool>>,
) -> AfDelegationOutcome {
    let PersistedSubmission {
        record: pending_record,
        project,
        origin,
        taint,
        argv,
        target_paths,
    } = submission;
    let project_path = PathBuf::from(&project.path);
    let request_id = pending_record.request_id.clone();
    let origin_str = delegation_core_origin(&pending_record.step_id);

    let initial_stored_project_id = project.id.clone();
    let initial_public_project_id = run_db(db, move |d| {
        Ok(resolve_public_project_id(d, &initial_stored_project_id))
    })
    .await
    .unwrap_or_else(|_| project.id.clone());

    let is_workflow = matches!(origin, DelegationOrigin::Workflow { .. });
    let fail_or_needs_you =
        |status: &str, reason_code: &'static str, detail: String| UpdateAfDelegationStatusInput {
            delegation_id: pending_record.delegation_id.clone(),
            status: status.to_string(),
            af_run_id: None,
            run_done_event_sha256: None,
            tamper_verdict_sha256: None,
            receipt_json: Some(merge_origin_into_receipt(
                json!({
                    "origin": origin_str,
                    "projectId": initial_public_project_id,
                    "projectName": project.name,
                    "tainted": taint,
                    "fallbackReasonCode": reason_code,
                    "reason": detail,
                }),
                &origin,
            )),
        };
    let fail_pending = |reason_code: &'static str, detail: String| {
        fail_or_needs_you(AF_DELEGATION_STATUS_FAILED, reason_code, detail)
    };
    let uncertain_status = if is_workflow {
        AF_DELEGATION_STATUS_NEEDS_YOU
    } else {
        AF_DELEGATION_STATUS_FAILED
    };

    let delegation_id_for_marker = pending_record.delegation_id.clone();
    let attempt = if is_workflow {
        match run_db(db, move |d| {
            d.claim_workflow_af_delegation_first_submit(&delegation_id_for_marker)
        })
        .await
        {
            Ok(state) => state,
            Err(DbError::Conflict {
                code:
                    code @ ("af_delegation_already_claimed"
                    | "workflow_delegation_not_active"
                    | "workflow_delegation_link_missing"),
                ..
            }) => {
                if code == "workflow_delegation_not_active" {
                    close_orphaned_workflow_delegation(
                        db,
                        realtime,
                        &pending_record.delegation_id,
                        pending_record.af_run_id.as_deref(),
                        AF_DELEGATION_STATUS_CANCELLED,
                        &origin,
                        "workflow_not_active",
                    )
                    .await;
                }
                return AfDelegationOutcome::FallbackPrefill {
                    fallback_reason_code: code,
                    reason:
                        "이미 제출 권한이 점유되었거나 활성 상태가 아니어서 af start를 부르지 않았습니다."
                            .to_string(),
                    tainted: taint,
                    prefill,
                };
            }
            Err(err) => {
                let reason = format!(
                    "af start 최초 제출 표지를 영속하지 못해 af start를 부르지 않았습니다: {err}"
                );
                let upd = fail_or_needs_you(
                    uncertain_status,
                    "delegation_persist_failed",
                    reason.clone(),
                );
                return fail_delegation(
                    db,
                    realtime,
                    upd,
                    "delegation_persist_failed",
                    reason,
                    taint,
                    prefill,
                )
                .await;
            }
        }
    } else {
        match run_db(db, move |d| {
            d.begin_af_delegation_start_attempt(&delegation_id_for_marker)
        })
        .await
        {
            Ok(state) => state,
            Err(DbError::Conflict {
                code: "af_delegation_not_pending",
                ..
            }) => {
                return AfDelegationOutcome::FallbackPrefill {
                    fallback_reason_code: "af_delegation_not_pending",
                    reason: "이미 제출이 진행되었거나 끝난 위임이라 af start를 부르지 않았습니다."
                        .to_string(),
                    tainted: taint,
                    prefill,
                };
            }
            Err(err) => {
                let reason = format!(
                    "af start 시도 표지를 영속하지 못해 af start를 부르지 않았습니다: {err}"
                );
                let upd = fail_pending("delegation_persist_failed", reason.clone());
                return fail_delegation(
                    db,
                    realtime,
                    upd,
                    "delegation_persist_failed",
                    reason,
                    taint,
                    prefill,
                )
                .await;
            }
        }
    };
    let not_called = |code: &'static str| {
        if attempt.start_attempted {
            "unknown"
        } else {
            code
        }
    };
    let not_called_reason = |code: &'static str, what: &str| {
        if code == "unknown" {
            format!(
                "앞선 시도가 af start를 이미 보냈을 수 있어 결과를 확정하지 못했습니다 ({what})."
            )
        } else {
            format!("{what} af start를 부르지 않았습니다.")
        }
    };

    let origin_bot_id = match &origin {
        DelegationOrigin::Room { bot_id, .. }
        | DelegationOrigin::Bot { bot_id, .. }
        | DelegationOrigin::Workflow { bot_id, .. } => bot_id.clone(),
    };
    let deleg_host_mode = realtime.current_host_mode();
    let deleg_data_dir = data_dir.to_path_buf();
    let deleg_project_path = project_path.clone();
    let deleg_explicit_provider =
        crate::policy_shadow::extract_explicit_flag_value(&argv, "--provider")
            .map(ToString::to_string);
    let deleg_explicit_model = crate::policy_shadow::extract_explicit_worker_model(&argv);
    let deleg_bot_id = origin_bot_id.clone();
    let deleg_project_id = project.id.clone();
    let recorded_epoch = attempt.estop_epoch;
    let deleg_stop_check = run_db(db, move |d| {
        crate::policy_shadow::seed_provider_policy_logged(d, &deleg_data_dir, "af_delegation");
        let (estop_on, _, epoch_now) = d.get_estop_state()?;
        let epoch_changed = recorded_epoch.is_some_and(|epoch| epoch != epoch_now);
        let bot_paused = crate::policy_shadow::is_bot_scope_paused(d, &deleg_bot_id);
        let project_paused = crate::policy_shadow::is_project_scope_paused(d, &deleg_project_id);
        Ok(crate::policy_shadow::enforce_af_start_policy_with_autonomy(
            af_protocol::policy::StopInput {
                host_mode: deleg_host_mode,
                estop: estop_on || epoch_changed,
                scope_paused: bot_paused,
                project_paused,
            },
            &deleg_data_dir,
            deleg_explicit_provider.as_deref(),
            deleg_explicit_model.as_deref(),
            Some(&deleg_project_path),
            crate::policy_shadow::AfStartAutonomy {
                requested: af_protocol::policy::AutonomyLevel::Supervised,
                attended: false,
            },
        )
        .map(|_| ()))
    })
    .await;
    if let Err(stop_err) = crate::policy_shadow::enforce_stop_run_db_result(deleg_stop_check) {
        let code = not_called(stop_err.code("estop_state_unavailable"));
        let reason_text = not_called_reason(
            code,
            stop_block_cause(&stop_err, "긴급 중지(E-STOP) 상태 또는 이력 때문에"),
        );
        let upd = fail_pending(code, reason_text.clone());
        return fail_delegation(db, realtime, upd, code, reason_text, taint, prefill).await;
    }

    let Some(host_id) = desk_host_id(data_dir, &project_path, None).await else {
        let code = not_called("host_id_unavailable");
        let reason = not_called_reason(code, "이 데스크톱의 호스트 id를 `af host id`로 얻지 못해");
        let upd = fail_pending(code, reason.clone());
        return fail_delegation(db, realtime, upd, code, reason, taint, prefill).await;
    };
    let provider = start_provider_from_argv(&argv);
    let requested_preset = resolve_delegation_autonomy_preset(db, &origin, taint).await;
    let deleg_host_mode = realtime.current_host_mode();
    let deleg_data_dir = data_dir.to_path_buf();
    let deleg_project_path = project_path.clone();
    let deleg_explicit_provider =
        crate::policy_shadow::extract_explicit_flag_value(&argv, "--provider")
            .map(ToString::to_string);
    let deleg_explicit_model = crate::policy_shadow::extract_explicit_worker_model(&argv);
    let deleg_bot_id = origin_bot_id.clone();
    let recorded_epoch = attempt.estop_epoch;
    let deleg_autonomy = crate::policy_shadow::AfStartAutonomy {
        requested: preset_to_autonomy_level(requested_preset),
        attended: false,
    };
    let deleg_req_id = crate::policy_shadow::extract_explicit_flag_value(&argv, "--request-id")
        .map(ToString::to_string);
    let deleg_project_id = project.id.clone();
    let deleg_stop_check = run_db(db, move |d| {
        crate::policy_shadow::seed_provider_policy_logged(d, &deleg_data_dir, "af_delegation");
        let (estop_on, _, epoch_now) = d.get_estop_state()?;
        let epoch_changed = recorded_epoch.is_some_and(|epoch| epoch != epoch_now);
        let bot_paused = crate::policy_shadow::is_bot_scope_paused(d, &deleg_bot_id);
        let project_paused = crate::policy_shadow::is_project_scope_paused(d, &deleg_project_id);
        let res = crate::policy_shadow::enforce_af_start_policy_with_autonomy(
            af_protocol::policy::StopInput {
                host_mode: deleg_host_mode,
                estop: estop_on || epoch_changed,
                scope_paused: bot_paused,
                project_paused,
            },
            &deleg_data_dir,
            deleg_explicit_provider.as_deref(),
            deleg_explicit_model.as_deref(),
            Some(&deleg_project_path),
            deleg_autonomy,
        );
        if let Ok(ref outcome) = res
            && let Some(ref req_id) = deleg_req_id
        {
            crate::policy_shadow::record_af_start_cause_db(d, req_id, outcome.interactive_cause);
        }
        Ok(res.map(|outcome| outcome.effective_autonomy))
    })
    .await;
    let effective_autonomy = match deleg_stop_check {
        Ok(Ok(level)) => level,
        Ok(Err(reason)) => {
            let stop_err = crate::policy_shadow::StopEnforceError::Denied(reason);
            let code = not_called(stop_err.code("estop_state_unavailable"));
            let reason_text = not_called_reason(
                code,
                stop_block_cause(&stop_err, "긴급 중지(E-STOP) 상태 또는 이력 때문에"),
            );
            let upd = fail_pending(code, reason_text.clone());
            return fail_delegation(db, realtime, upd, code, reason_text, taint, prefill).await;
        }
        Err(err) => {
            let stop_err = crate::policy_shadow::StopEnforceError::StateUnavailable(err);
            let code = not_called(stop_err.code("estop_state_unavailable"));
            let reason_text = not_called_reason(
                code,
                stop_block_cause(&stop_err, "긴급 중지(E-STOP) 상태 또는 이력 때문에"),
            );
            let upd = fail_pending(code, reason_text.clone());
            return fail_delegation(db, realtime, upd, code, reason_text, taint, prefill).await;
        }
    };
    let preset = worker_preset_for_autonomy(effective_autonomy);
    let argv = with_exec_args(with_host_arg(argv, &host_id), preset.exec_args(provider));

    let recheck_repo_id = project.id.clone();
    let recheck_project = run_db(db, move |d| {
        let current = d.get_project(&recheck_repo_id)?;
        let public_id = resolve_public_project_id(d, &current.id);
        Ok((current, public_id))
    })
    .await;
    let (project, public_project_id) = match recheck_project {
        Ok(pair) => pair,
        Err(DbError::NotFound { .. }) => {
            let code = not_called("project_not_found");
            let reason = not_called_reason(code, "프로젝트를 찾을 수 없어");
            let upd = fail_pending(code, reason.clone());
            return fail_delegation(db, realtime, upd, code, reason, taint, prefill).await;
        }
        Err(err) => {
            let code = not_called("delegation_persist_failed");
            let reason =
                not_called_reason(code, &format!("프로젝트 모드를 다시 확인하지 못해 ({err})"));
            let upd = fail_pending(code, reason.clone());
            return fail_delegation(db, realtime, upd, code, reason, taint, prefill).await;
        }
    };
    if let Err((_, mode_code, mode_msg)) =
        check_project_allows_code_delegation(&project, target_paths.as_deref())
    {
        let code = not_called(mode_code);
        let reason = not_called_reason(code, &mode_msg);
        let upd = fail_pending(code, reason.clone());
        return fail_delegation(db, realtime, upd, code, reason, taint, prefill).await;
    }
    let project_path = PathBuf::from(&project.path);

    let shadow_db = Arc::clone(db);
    let shadow_data_dir = data_dir.to_path_buf();
    let shadow_host_mode = realtime.current_host_mode();
    let shadow_cwd = project_path.clone();
    let shadow_explicit_provider =
        crate::policy_shadow::extract_explicit_flag_value(&argv, "--provider")
            .map(ToString::to_string);
    let shadow_explicit_model = crate::policy_shadow::extract_explicit_worker_model(&argv);
    let shadow_origin = format!("{origin:?}");
    let shadow_project_paused = project.kill_switch;
    crate::policy_shadow::spawn_shadow_task("af_start_delegation", move || {
        let _ = crate::policy_shadow::evaluate_af_start_site_shadow(
            crate::policy_shadow::AfStartShadowParams {
                db: &shadow_db,
                data_dir: &shadow_data_dir,
                host_mode: shadow_host_mode,
                site: "af_start_delegation",
                ctx: crate::policy_shadow::ShadowContext {
                    bot_id: None,
                    project_id: None,
                    reference_id: Some(shadow_origin),
                },
                scope_paused: false,
                project_paused: shadow_project_paused,
                explicit_provider: shadow_explicit_provider.as_deref(),
                explicit_model: shadow_explicit_model.as_deref(),
                write_target: Some(&shadow_cwd),
                autonomy: deleg_autonomy,
                actual: crate::policy_shadow::ActualExecution {
                    will_start: true,
                    deny_reason: None,
                    provider: shadow_explicit_provider.clone(),
                    model: shadow_explicit_model.clone(),
                    account: None,
                    autonomy: Some(effective_autonomy),
                    ask: None,
                },
            },
        );
    });

    let invoke_res = invoke_af_with_options(AfInvokeOptions {
        home_dir: data_dir,
        cwd: &project_path,
        argv: &argv,
        kind: AfCallKind::Write,
        human: false,
        timeout_override: None,
        kill_grace_override: None,
        state_root_override: None,
        publish_credential: None,
    })
    .await;

    let start_out = match invoke_res {
        Ok(out) if out.timed_out => {
            let reason = "af start 호출 시간이 초과되어 코딩 세션 프리필로 전환합니다.".to_string();
            let upd = fail_or_needs_you(
                uncertain_status,
                if is_workflow {
                    "af_start_timeout"
                } else {
                    "unknown"
                },
                reason.clone(),
            );
            return fail_uncertain_workflow_or_delegation(
                db,
                realtime,
                data_dir,
                &origin,
                upd,
                "af_start_timeout",
                reason,
                taint,
                prefill,
                shutdown_rx,
            )
            .await;
        }
        Ok(out) if out.code != Some(0) => {
            let detail = extract_af_refusal_detail(&out.stdout, &out.stderr);
            let reason = format!("af 코딩 위임이 거절되어 코딩 세션 프리필로 전환합니다: {detail}");
            let declined_code = not_called("af_start_declined");
            let upd = fail_pending(declined_code, detail);
            return fail_uncertain_workflow_or_delegation(
                db,
                realtime,
                data_dir,
                &origin,
                upd,
                declined_code,
                reason,
                taint,
                prefill,
                shutdown_rx,
            )
            .await;
        }
        Ok(out) => out,
        Err(err) => {
            let detail = redact_sensitive_text_untruncated(&err.message);
            let reason = format!("af 실행에 실패해 코딩 세션 프리필로 전환합니다: {detail}");
            let upd = fail_or_needs_you(uncertain_status, "unknown", detail);
            return fail_uncertain_workflow_or_delegation(
                db,
                realtime,
                data_dir,
                &origin,
                upd,
                err.code,
                reason,
                taint,
                prefill,
                shutdown_rx,
            )
            .await;
        }
    };

    let Some(start_meta) = parse_af_start_output(&start_out.stdout) else {
        let reason =
            "af start 응답에서 실행 ID를 확인할 수 없어 코딩 세션 프리필로 전환합니다.".to_string();
        let upd = fail_or_needs_you(
            uncertain_status,
            if is_workflow {
                "af_run_id_missing"
            } else {
                "unknown"
            },
            reason.clone(),
        );
        return fail_uncertain_workflow_or_delegation(
            db,
            realtime,
            data_dir,
            &origin,
            upd,
            "af_run_id_missing",
            reason,
            taint,
            prefill,
            shutdown_rx,
        )
        .await;
    };

    let running_receipt = merge_origin_into_receipt(
        json!({
            "afRunId": start_meta.af_run_id,
            "branch": start_meta.branch,
            "worktree": start_meta.worktree,
            "origin": origin_str,
            "projectId": public_project_id,
            "projectName": project.name,
            "tainted": taint,
        }),
        &origin,
    );
    let running_upd = UpdateAfDelegationStatusInput {
        delegation_id: pending_record.delegation_id.clone(),
        status: AF_DELEGATION_STATUS_RUNNING.to_string(),
        af_run_id: Some(start_meta.af_run_id.clone()),
        run_done_event_sha256: None,
        tamper_verdict_sha256: None,
        receipt_json: Some(running_receipt),
    };
    let (record, transitioned, late_cancelled, wf_status_after) = if is_workflow {
        let mut saved = None;
        for attempt_idx in 0..FINALIZE_DB_ATTEMPTS {
            let upd = running_upd.clone();
            match run_db(db, move |d| d.update_af_delegation_status(&upd)).await {
                Ok((rec, transitioned)) => {
                    saved = Some((rec, transitioned));
                    break;
                }
                Err(_) if attempt_idx + 1 < FINALIZE_DB_ATTEMPTS => {
                    tokio::time::sleep(Duration::from_millis(100 * u64::from(attempt_idx + 1)))
                        .await;
                }
                Err(_) => break,
            }
        }
        let Some((rec, transitioned)) = saved else {
            let reason = "af start 이후 실행 ID를 영속하지 못해 확인이 필요합니다.".to_string();
            let upd = fail_or_needs_you(
                AF_DELEGATION_STATUS_NEEDS_YOU,
                "af_run_id_persist_failed",
                reason.clone(),
            );
            return fail_uncertain_workflow_or_delegation(
                db,
                realtime,
                data_dir,
                &origin,
                upd,
                "af_run_id_persist_failed",
                reason,
                taint,
                prefill,
                shutdown_rx,
            )
            .await;
        };
        let wf_status_after = if let DelegationOrigin::Workflow {
            ref workflow_run_id,
            ..
        } = origin
        {
            let wf_rid = workflow_run_id.clone();
            run_db(db, move |d| {
                Ok(d.list_workflow_steps(&wf_rid).ok().and_then(|v| {
                    v.pointer("/workflowRun/status")
                        .and_then(Value::as_str)
                        .map(ToString::to_string)
                }))
            })
            .await
            .ok()
            .flatten()
        } else {
            None
        };
        let wf_terminal = matches!(
            wf_status_after.as_deref(),
            Some("CANCELLED" | "FAILED" | "SUCCEEDED")
        );
        let late_cancelled =
            (!transitioned && rec.status == AF_DELEGATION_STATUS_CANCELLED) || wf_terminal;
        (rec, transitioned, late_cancelled, wf_status_after)
    } else {
        match run_db(db, move |d| d.update_af_delegation_status(&running_upd)).await {
            Ok((rec, transitioned)) => {
                let late_cancelled = !transitioned && rec.status == AF_DELEGATION_STATUS_CANCELLED;
                (rec, transitioned, late_cancelled, None)
            }
            Err(_) => (pending_record, false, false, None),
        }
    };
    sync_db_events_and_notify(db, realtime).await;

    if late_cancelled {
        let cancel_reason = if !is_workflow {
            "delegation_cancelled"
        } else if matches!(wf_status_after.as_deref(), Some("SUCCEEDED" | "FAILED")) {
            "workflow_cancelled_after_terminal"
        } else {
            "workflow_cancelled"
        };
        let abort_res = if !transitioned && record.status == AF_DELEGATION_STATUS_CANCELLED {
            if is_workflow {
                bind_and_abort_cancelled_workflow_delegation(
                    db,
                    realtime,
                    data_dir,
                    &project_path,
                    &record.delegation_id,
                    &start_meta.af_run_id,
                    cancel_reason,
                    shutdown_rx,
                )
                .await
            } else {
                ensure_cancelled_abort_and_send(
                    db,
                    realtime,
                    data_dir,
                    &project_path,
                    &record.delegation_id,
                    &start_meta.af_run_id,
                    cancel_reason,
                    shutdown_rx,
                )
                .await
            }
        } else {
            abort_af_delegation_best_effort_with_shutdown(
                db,
                realtime,
                data_dir,
                &project_path,
                &record.delegation_id,
                &start_meta.af_run_id,
                cancel_reason,
                shutdown_rx,
            )
            .await
        };
        if let Err(err) = abort_res {
            return AfDelegationOutcome::FallbackPrefill {
                fallback_reason_code: "af_abort_mark_failed",
                reason: format!(
                    "취소 후 abort 대기 상태를 저장하지 못해 즉시 abort를 시도했습니다: {err}"
                ),
                tainted: taint,
                prefill,
            };
        }
        return AfDelegationOutcome::FallbackPrefill {
            fallback_reason_code: cancel_reason,
            reason: "af start 응답 전 취소가 확정되어 실행을 즉시 중단했습니다.".to_string(),
            tainted: taint,
            prefill,
        };
    }

    spawn_af_delegation_poller_with_delay(
        AfDelegationPollContext {
            db: Arc::clone(db),
            realtime: Arc::clone(realtime),
            data_dir: data_dir.to_path_buf(),
            project_id: public_project_id.clone(),
            project_name: project.name.clone(),
            project_path: project_path.clone(),
            delegation_id: record.delegation_id.clone(),
            request_id: request_id.clone(),
            af_run_id: start_meta.af_run_id.clone(),
            initial_status: record.status.clone(),
            initial_branch: start_meta.branch.clone(),
            initial_worktree: start_meta.worktree.clone(),
            origin,
            shutdown_rx,
        },
        Duration::ZERO,
    );

    AfDelegationOutcome::Delegated {
        delegation_id: record.delegation_id,
        request_id,
        af_run_id: start_meta.af_run_id,
        status: record.status,
        project_id: public_project_id,
        project_name: project.name,
        project_path,
        branch: start_meta.branch,
        worktree: start_meta.worktree,
        tainted: taint,
        prefill,
    }
}

async fn bind_and_abort_cancelled_workflow_delegation(
    db: &Arc<DeskDb>,
    realtime: &Arc<Batch4State>,
    data_dir: &Path,
    project_path: &Path,
    delegation_id: &str,
    af_run_id: &str,
    reason: &str,
    shutdown_rx: Option<watch::Receiver<bool>>,
) -> Result<(), DbError> {
    let mut attempt = 1;
    let bound = loop {
        let did = delegation_id.to_string();
        let af_rid = af_run_id.to_string();
        let reason_owned = reason.to_string();
        let res = run_db(db, move |d| {
            d.bind_cancelled_af_delegation_run_id_for_abort(&did, &af_rid, &reason_owned)
        })
        .await;
        if res.is_ok() || attempt >= FINALIZE_DB_ATTEMPTS {
            break res;
        }
        tokio::time::sleep(Duration::from_millis(100 * u64::from(attempt))).await;
        attempt += 1;
    };
    if matches!(bound, Ok(false)) {
        return Ok(());
    }
    send_af_abort_and_record_with_shutdown(
        db,
        realtime,
        data_dir,
        project_path,
        delegation_id,
        af_run_id,
        shutdown_rx,
    )
    .await;
    bound.map(|_| ())
}

async fn ensure_cancelled_abort_and_send(
    db: &Arc<DeskDb>,
    realtime: &Arc<Batch4State>,
    data_dir: &Path,
    project_path: &Path,
    delegation_id: &str,
    af_run_id: &str,
    reason: &str,
    shutdown_rx: Option<watch::Receiver<bool>>,
) -> Result<(), DbError> {
    let did = delegation_id.to_string();
    let af_rid = af_run_id.to_string();
    let reason_owned = reason.to_string();
    match run_db(db, move |d| {
        d.mark_cancelled_af_delegation_abort_pending(&did, &af_rid, &reason_owned)
    })
    .await
    {
        Ok(true) => {
            send_af_abort_and_record_with_shutdown(
                db,
                realtime,
                data_dir,
                project_path,
                delegation_id,
                af_run_id,
                shutdown_rx,
            )
            .await;
            Ok(())
        }
        Ok(false) => Ok(()),
        Err(err) => {
            send_af_abort_and_record_with_policy(
                db,
                realtime,
                data_dir,
                project_path,
                delegation_id,
                af_run_id,
                shutdown_rx,
                TimeoutNotPendingPolicy::RetryLocal { attempts: 1 },
            )
            .await;
            Err(err)
        }
    }
}

pub async fn abort_af_delegation_best_effort(
    db: &Arc<DeskDb>,
    realtime: &Arc<Batch4State>,
    data_dir: &Path,
    project_path: &Path,
    delegation_id: &str,
    af_run_id: &str,
    reason: &str,
) -> Result<(), DbError> {
    abort_af_delegation_best_effort_with_shutdown(
        db,
        realtime,
        data_dir,
        project_path,
        delegation_id,
        af_run_id,
        reason,
        None,
    )
    .await
}

pub async fn abort_af_delegation_best_effort_with_shutdown(
    db: &Arc<DeskDb>,
    realtime: &Arc<Batch4State>,
    data_dir: &Path,
    project_path: &Path,
    delegation_id: &str,
    af_run_id: &str,
    reason: &str,
    shutdown_rx: Option<watch::Receiver<bool>>,
) -> Result<(), DbError> {
    let did_lookup = delegation_id.to_string();
    let mut receipt_obj = run_db(db, move |d| d.get_af_delegation(&did_lookup))
        .await
        .ok()
        .and_then(|rec| rec.receipt_json)
        .and_then(|v| v.as_object().cloned())
        .unwrap_or_default();
    let effective_reason = if receipt_obj.get("reason").and_then(Value::as_str)
        == Some("workflow_cancelled_after_terminal")
    {
        "workflow_cancelled_after_terminal"
    } else {
        reason
    };
    receipt_obj.insert("afRunId".to_string(), Value::String(af_run_id.to_string()));
    receipt_obj.insert("verificationPending".to_string(), Value::Bool(false));
    receipt_obj.insert(
        "terminalStatus".to_string(),
        Value::String("cancelled".to_string()),
    );
    receipt_obj.insert(
        "reason".to_string(),
        Value::String(effective_reason.to_string()),
    );
    receipt_obj.insert("afAbort".to_string(), Value::String("pending".to_string()));
    receipt_obj.remove("afAbortReason");
    receipt_obj.remove("afAbortNextRetryAt");

    let upd = UpdateAfDelegationStatusInput {
        delegation_id: delegation_id.to_string(),
        status: AF_DELEGATION_STATUS_CANCELLED.to_string(),
        af_run_id: Some(af_run_id.to_string()),
        run_done_event_sha256: None,
        tamper_verdict_sha256: None,
        receipt_json: Some(Value::Object(receipt_obj)),
    };
    let transition = run_db(db, move |d| d.update_af_delegation_status(&upd)).await;
    sync_db_events_and_notify(db, realtime).await;
    let transition_err = match transition {
        Ok((rec, false)) => {
            if rec.status == AF_DELEGATION_STATUS_CANCELLED {
                return ensure_cancelled_abort_and_send(
                    db,
                    realtime,
                    data_dir,
                    project_path,
                    delegation_id,
                    af_run_id,
                    effective_reason,
                    shutdown_rx,
                )
                .await;
            }
            return Ok(());
        }
        Ok((_, true)) => None,
        Err(err) => Some(err),
    };
    send_af_abort_and_record_with_shutdown(
        db,
        realtime,
        data_dir,
        project_path,
        delegation_id,
        af_run_id,
        shutdown_rx,
    )
    .await;
    match transition_err {
        Some(err) => Err(err),
        None => Ok(()),
    }
}

const AF_ABORT_TIMEOUT_DEFAULT: Duration = Duration::from_secs(10);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AfAbortInvokeOutcome {
    Ok,
    Timeout,
    Failed(&'static str),
}

struct AbortRetrySlot {
    realtime: Arc<Batch4State>,
    delegation_id: String,
}

impl AbortRetrySlot {
    fn acquire(realtime: &Arc<Batch4State>, delegation_id: &str) -> Option<Self> {
        if realtime.try_begin_af_abort_retry(delegation_id) {
            Some(Self {
                realtime: Arc::clone(realtime),
                delegation_id: delegation_id.to_string(),
            })
        } else {
            None
        }
    }
}

impl Drop for AbortRetrySlot {
    fn drop(&mut self) {
        self.realtime.finish_af_abort_retry(&self.delegation_id);
    }
}

fn af_abort_timeout(realtime: &Batch4State) -> Duration {
    realtime
        .af_abort_timeout_override()
        .unwrap_or(AF_ABORT_TIMEOUT_DEFAULT)
}

fn af_abort_retry_base_backoff_ms(realtime: &Batch4State) -> i64 {
    realtime
        .af_abort_retry_backoff_override_ms()
        .unwrap_or(AF_ABORT_TIMEOUT_BASE_BACKOFF_MS)
}

async fn invoke_user_abort(
    data_dir: &Path,
    project_path: &Path,
    af_run_id: &str,
    timeout: Duration,
) -> AfAbortInvokeOutcome {
    let abort_argv = vec![
        "abort".to_string(),
        "--run".to_string(),
        af_run_id.to_string(),
        "--cause".to_string(),
        "user".to_string(),
    ];
    let abort_result = invoke_af_with_options(AfInvokeOptions {
        home_dir: data_dir,
        cwd: project_path,
        argv: &abort_argv,
        kind: AfCallKind::Write,
        human: false,
        timeout_override: Some(timeout),
        kill_grace_override: None,
        state_root_override: None,
        publish_credential: None,
    })
    .await;
    match abort_result {
        Ok(out) if out.timed_out => AfAbortInvokeOutcome::Timeout,
        Ok(out) if out.code != Some(0) => AfAbortInvokeOutcome::Failed("af_abort_failed"),
        Ok(_) => AfAbortInvokeOutcome::Ok,
        Err(_) => AfAbortInvokeOutcome::Failed("af_abort_unavailable"),
    }
}

fn spawn_af_abort_timeout_retry(
    db: Arc<DeskDb>,
    realtime: Arc<Batch4State>,
    data_dir: PathBuf,
    project_path: PathBuf,
    delegation_id: String,
    af_run_id: String,
    initial_next_retry_at: i64,
    mut shutdown_rx: Option<watch::Receiver<bool>>,
) {
    tokio::spawn(async move {
        let mut next_retry_at = initial_next_retry_at;
        loop {
            let wait_ms = next_retry_at.saturating_sub(now_millis());
            if wait_ms > 0
                && sleep_or_shutdown(Duration::from_millis(wait_ms as u64), &mut shutdown_rx).await
            {
                return;
            }
            let did_check = delegation_id.clone();
            let rec = match run_db(&db, move |d| d.get_af_delegation(&did_check)).await {
                Ok(rec) => rec,
                Err(_) => return,
            };
            if rec.status != AF_DELEGATION_STATUS_CANCELLED
                || rec
                    .receipt_json
                    .as_ref()
                    .and_then(|v| v.get("afAbort"))
                    .and_then(Value::as_str)
                    != Some("pending")
            {
                return;
            }
            match parse_pending_abort_schedule(
                rec.receipt_json.as_ref(),
                now_millis(),
                AF_ABORT_TIMEOUT_MAX_ATTEMPTS,
            ) {
                PendingAbortSchedule::Exhausted { .. } => {
                    let did_fail = delegation_id.clone();
                    let _ = run_db(&db, move |d| {
                        d.record_af_abort_outcome(&did_fail, "failed", Some("af_abort_timeout"))
                    })
                    .await;
                    sync_db_events_and_notify(&db, &realtime).await;
                    return;
                }
                PendingAbortSchedule::WaitUntil {
                    next_retry_at: updated_retry_at,
                    ..
                } => {
                    next_retry_at = updated_retry_at;
                }
                PendingAbortSchedule::ReadyNow { .. } => {
                    send_af_abort_and_record_with_shutdown(
                        &db,
                        &realtime,
                        &data_dir,
                        &project_path,
                        &delegation_id,
                        &af_run_id,
                        shutdown_rx,
                    )
                    .await;
                    return;
                }
            }
        }
    });
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TimeoutNotPendingPolicy {
    Stop,
    RetryLocal { attempts: u32 },
}

fn af_abort_backoff_ms(base_backoff_ms: i64, attempt: u32) -> i64 {
    let shift = attempt.saturating_sub(1).min(10);
    base_backoff_ms
        .max(0)
        .saturating_mul(1_i64 << shift)
        .min(af_desk_db::af_delegations::AF_ABORT_TIMEOUT_MAX_BACKOFF_MS)
}

fn spawn_af_abort_local_timeout_retry(
    db: Arc<DeskDb>,
    realtime: Arc<Batch4State>,
    data_dir: PathBuf,
    project_path: PathBuf,
    delegation_id: String,
    af_run_id: String,
    next_attempt: u32,
    backoff_ms: i64,
    mut shutdown_rx: Option<watch::Receiver<bool>>,
) {
    tokio::spawn(async move {
        if backoff_ms > 0
            && sleep_or_shutdown(Duration::from_millis(backoff_ms as u64), &mut shutdown_rx).await
        {
            return;
        }
        send_af_abort_and_record_with_policy(
            &db,
            &realtime,
            &data_dir,
            &project_path,
            &delegation_id,
            &af_run_id,
            shutdown_rx,
            TimeoutNotPendingPolicy::RetryLocal {
                attempts: next_attempt,
            },
        )
        .await;
    });
}

pub async fn send_af_abort_and_record_with_shutdown(
    db: &Arc<DeskDb>,
    realtime: &Arc<Batch4State>,
    data_dir: &Path,
    project_path: &Path,
    delegation_id: &str,
    af_run_id: &str,
    shutdown_rx: Option<watch::Receiver<bool>>,
) {
    send_af_abort_and_record_with_policy(
        db,
        realtime,
        data_dir,
        project_path,
        delegation_id,
        af_run_id,
        shutdown_rx,
        TimeoutNotPendingPolicy::Stop,
    )
    .await;
}

async fn send_af_abort_and_record_with_policy(
    db: &Arc<DeskDb>,
    realtime: &Arc<Batch4State>,
    data_dir: &Path,
    project_path: &Path,
    delegation_id: &str,
    af_run_id: &str,
    shutdown_rx: Option<watch::Receiver<bool>>,
    not_pending_policy: TimeoutNotPendingPolicy,
) {
    let Some(slot) = AbortRetrySlot::acquire(realtime, delegation_id) else {
        return;
    };
    let timeout = af_abort_timeout(realtime);
    let base_backoff_ms = af_abort_retry_base_backoff_ms(realtime);
    let abort_outcome = invoke_user_abort(data_dir, project_path, af_run_id, timeout).await;
    let did = delegation_id.to_string();
    match abort_outcome {
        AfAbortInvokeOutcome::Ok => {
            let _ = run_db(db, move |d| d.record_af_abort_outcome(&did, "ok", None)).await;
            sync_db_events_and_notify(db, realtime).await;
        }
        AfAbortInvokeOutcome::Failed(code) => {
            let _ = run_db(db, move |d| {
                d.record_af_abort_outcome(&did, "failed", Some(code))
            })
            .await;
            sync_db_events_and_notify(db, realtime).await;
        }
        AfAbortInvokeOutcome::Timeout => {
            let recorded = run_db(db, move |d| {
                d.record_af_abort_timeout(&did, AF_ABORT_TIMEOUT_MAX_ATTEMPTS, base_backoff_ms)
            })
            .await;
            sync_db_events_and_notify(db, realtime).await;
            drop(slot);
            match recorded {
                Ok(AfAbortTimeoutRecord::RetryPending { next_retry_at, .. }) => {
                    if shutdown_rx.as_ref().is_some_and(|rx| *rx.borrow()) {
                        return;
                    }
                    spawn_af_abort_timeout_retry(
                        Arc::clone(db),
                        Arc::clone(realtime),
                        data_dir.to_path_buf(),
                        project_path.to_path_buf(),
                        delegation_id.to_string(),
                        af_run_id.to_string(),
                        next_retry_at,
                        shutdown_rx,
                    );
                }
                Ok(AfAbortTimeoutRecord::ExhaustedFailed { .. }) => {}
                Ok(AfAbortTimeoutRecord::NotPending) | Err(_) => {
                    if let TimeoutNotPendingPolicy::RetryLocal { attempts } = not_pending_policy {
                        if attempts < AF_ABORT_TIMEOUT_MAX_ATTEMPTS {
                            if shutdown_rx.as_ref().is_some_and(|rx| *rx.borrow()) {
                                return;
                            }
                            let backoff_ms = af_abort_backoff_ms(base_backoff_ms, attempts);
                            spawn_af_abort_local_timeout_retry(
                                Arc::clone(db),
                                Arc::clone(realtime),
                                data_dir.to_path_buf(),
                                project_path.to_path_buf(),
                                delegation_id.to_string(),
                                af_run_id.to_string(),
                                attempts.saturating_add(1),
                                backoff_ms,
                                shutdown_rx,
                            );
                        } else {
                            let did_fail = delegation_id.to_string();
                            let _ = run_db(db, move |d| {
                                d.record_af_abort_outcome(
                                    &did_fail,
                                    "failed",
                                    Some("af_abort_timeout"),
                                )
                            })
                            .await;
                            sync_db_events_and_notify(db, realtime).await;
                        }
                    }
                }
            }
        }
    }
}

async fn retry_pending_abort_on_boot(
    db: Arc<DeskDb>,
    realtime: Arc<Batch4State>,
    data_dir: PathBuf,
    rec: AfDelegationRecord,
    shutdown_rx: Option<watch::Receiver<bool>>,
) {
    let did = rec.delegation_id.clone();
    let af_run_id = rec
        .af_run_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string);
    let repo_id = rec.repo_id.clone();
    let Some(af_run_id) = af_run_id else {
        if is_workflow_origin(&rec) {
            let did_state = did.clone();
            match run_db(&db, move |d| d.get_af_delegation_submit_state(&did_state)).await {
                Ok(state) if state.start_attempted => {
                    lookup_and_abort_cancelled_workflow_delegation_with_shutdown(
                        &db,
                        &realtime,
                        &data_dir,
                        rec,
                        shutdown_rx,
                    )
                    .await;
                    return;
                }
                Ok(_) | Err(DbError::NotFound { .. }) => {}
                Err(_) => return,
            }
        }
        let _ = run_db(&db, move |d| {
            d.record_af_abort_unknown_without_run_id(&did, "af_abort_target_unavailable")
        })
        .await;
        sync_db_events_and_notify(&db, &realtime).await;
        return;
    };
    let schedule = parse_pending_abort_schedule(
        rec.receipt_json.as_ref(),
        now_millis(),
        AF_ABORT_TIMEOUT_MAX_ATTEMPTS,
    );
    if matches!(schedule, PendingAbortSchedule::Exhausted { .. }) {
        let _ = run_db(&db, move |d| {
            d.record_af_abort_outcome(&did, "failed", Some("af_abort_timeout"))
        })
        .await;
        sync_db_events_and_notify(&db, &realtime).await;
        return;
    }
    let project = match run_db(&db, move |d| d.get_project(&repo_id)).await {
        Ok(project) => project,
        Err(DbError::NotFound { .. }) => {
            let _ = run_db(&db, move |d| {
                d.record_af_abort_outcome(&did, "unknown", Some("af_abort_target_unavailable"))
            })
            .await;
            sync_db_events_and_notify(&db, &realtime).await;
            return;
        }
        Err(_) => return,
    };
    let project_path = PathBuf::from(&project.path);
    if !project_path.is_dir() {
        let _ = run_db(&db, move |d| {
            d.record_af_abort_outcome(&did, "unknown", Some("project_path_unavailable"))
        })
        .await;
        sync_db_events_and_notify(&db, &realtime).await;
        return;
    }
    match schedule {
        PendingAbortSchedule::Exhausted { .. } => unreachable!(),
        PendingAbortSchedule::WaitUntil { next_retry_at, .. } => {
            spawn_af_abort_timeout_retry(
                db,
                realtime,
                data_dir,
                project_path,
                did,
                af_run_id,
                next_retry_at,
                shutdown_rx,
            );
        }
        PendingAbortSchedule::ReadyNow { .. } => {
            send_af_abort_and_record_with_shutdown(
                &db,
                &realtime,
                &data_dir,
                &project_path,
                &did,
                &af_run_id,
                shutdown_rx,
            )
            .await;
        }
    }
}

pub struct AfDelegationPollContext {
    pub db: Arc<DeskDb>,
    pub realtime: Arc<Batch4State>,
    pub data_dir: PathBuf,
    pub project_id: String,
    pub project_name: String,
    pub project_path: PathBuf,
    pub delegation_id: String,
    pub request_id: String,
    pub af_run_id: String,
    pub initial_status: String,
    pub initial_branch: Option<String>,
    pub initial_worktree: Option<String>,
    pub origin: DelegationOrigin,
    pub shutdown_rx: Option<watch::Receiver<bool>>,
}

fn reconstruct_delegation_origin(rec: &af_desk_db::AfDelegationRecord) -> DelegationOrigin {
    if let Some(receipt) = rec.receipt_json.as_ref() {
        let kind = receipt
            .get("originKind")
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or_default();
        if kind == "room"
            && let Some(room_id) = receipt
                .get("originRoomId")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
        {
            return DelegationOrigin::Room {
                room_id: room_id.to_string(),
                card_id: receipt
                    .get("originCardId")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(ToString::to_string),
                bot_id: rec.bot_id.clone(),
            };
        }
        if kind == "workflow"
            && let Some(wf_run_id) = receipt
                .get("originWorkflowRunId")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
            && let Some(handoff_id) = receipt
                .get("originHandoffId")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
        {
            return DelegationOrigin::Workflow {
                bot_id: receipt
                    .get("originBotId")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .unwrap_or(&rec.bot_id)
                    .to_string(),
                workflow_run_id: wf_run_id.to_string(),
                handoff_id: handoff_id.to_string(),
            };
        }
        if kind == "bot" {
            return DelegationOrigin::Bot {
                bot_id: receipt
                    .get("originBotId")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .unwrap_or(&rec.bot_id)
                    .to_string(),
                conversation_id: receipt
                    .get("originConversationId")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(ToString::to_string),
            };
        }
        if let Some(origin_str) = receipt.get("origin").and_then(Value::as_str) {
            if let Some(rest) = origin_str.strip_prefix("room:") {
                let mut parts = rest.split(":card:");
                let room_id = parts.next().unwrap_or_default().trim();
                let card_id = parts
                    .next()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(ToString::to_string);
                if !room_id.is_empty() {
                    return DelegationOrigin::Room {
                        room_id: room_id.to_string(),
                        card_id,
                        bot_id: rec.bot_id.clone(),
                    };
                }
            } else if let Some(rest) = origin_str.strip_prefix("bot:")
                && !rest.starts_with(DELEGATION_STEP_PREFIX)
            {
                let mut parts = rest.split(":conv:");
                let bot_id = parts.next().unwrap_or(&rec.bot_id).trim();
                let conv_id = parts
                    .next()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(ToString::to_string);
                return DelegationOrigin::Bot {
                    bot_id: if bot_id.is_empty() {
                        rec.bot_id.clone()
                    } else {
                        bot_id.to_string()
                    },
                    conversation_id: conv_id,
                };
            }
        }
    }
    if let Some(rest) = rec.run_id.strip_prefix("room:")
        && let Some((room_id, _)) = rest.split_once(':')
        && !room_id.trim().is_empty()
    {
        return DelegationOrigin::Room {
            room_id: room_id.trim().to_string(),
            card_id: None,
            bot_id: rec.bot_id.clone(),
        };
    }
    DelegationOrigin::Bot {
        bot_id: rec.bot_id.clone(),
        conversation_id: None,
    }
}

async fn mark_active_cancelled_abort_unknown(
    db: &Arc<DeskDb>,
    realtime: &Arc<Batch4State>,
    rec: &AfDelegationRecord,
    af_run_id: Option<&str>,
    workflow_reason: &str,
    abort_reason: &'static str,
) {
    let did = rec.delegation_id.clone();
    let mut receipt_obj = rec
        .receipt_json
        .as_ref()
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    let effective_reason = if receipt_obj.get("reason").and_then(Value::as_str)
        == Some("workflow_cancelled_after_terminal")
    {
        "workflow_cancelled_after_terminal"
    } else {
        workflow_reason
    };
    receipt_obj.insert("verificationPending".to_string(), Value::Bool(false));
    receipt_obj.insert(
        "terminalStatus".to_string(),
        Value::String("cancelled".to_string()),
    );
    receipt_obj.insert(
        "reason".to_string(),
        Value::String(effective_reason.to_string()),
    );
    if let Some(rid) = af_run_id {
        receipt_obj.insert("afRunId".to_string(), Value::String(rid.to_string()));
    }
    receipt_obj.insert("afAbort".to_string(), Value::String("unknown".to_string()));
    receipt_obj.insert(
        "afAbortReason".to_string(),
        Value::String(abort_reason.to_string()),
    );
    let upd = UpdateAfDelegationStatusInput {
        delegation_id: did.clone(),
        status: AF_DELEGATION_STATUS_CANCELLED.to_string(),
        af_run_id: af_run_id.map(ToString::to_string),
        run_done_event_sha256: None,
        tamper_verdict_sha256: None,
        receipt_json: Some(Value::Object(receipt_obj)),
    };
    let without_run_id = af_run_id.is_none();
    let res = run_db(db, move |d| {
        let (updated, transitioned) = d.update_af_delegation_status(&upd)?;
        if !transitioned && updated.status == AF_DELEGATION_STATUS_CANCELLED {
            if without_run_id {
                d.record_af_abort_unknown_without_run_id(&did, abort_reason)?;
            } else {
                d.record_af_abort_outcome(&did, "unknown", Some(abort_reason))?;
            }
        }
        Ok(())
    })
    .await;
    if let Err(err) = res {
        eprintln!(
            "failed to mark cancelled delegation abort unknown for {}: {err}",
            rec.delegation_id
        );
    }
    sync_db_events_and_notify(db, realtime).await;
}

pub async fn lookup_and_abort_cancelled_workflow_delegation_with_shutdown(
    db: &Arc<DeskDb>,
    realtime: &Arc<Batch4State>,
    data_dir: &Path,
    mut rec: AfDelegationRecord,
    shutdown_rx: Option<watch::Receiver<bool>>,
) {
    let existing_reason = rec
        .receipt_json
        .as_ref()
        .and_then(|v| v.get("reason"))
        .and_then(Value::as_str)
        .filter(|r| *r == "workflow_cancelled_after_terminal")
        .unwrap_or("workflow_cancelled")
        .to_string();
    if rec.status != AF_DELEGATION_STATUS_CANCELLED {
        let mut receipt_obj = rec
            .receipt_json
            .as_ref()
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        receipt_obj.insert("verificationPending".to_string(), Value::Bool(false));
        receipt_obj.insert(
            "terminalStatus".to_string(),
            Value::String("cancelled".to_string()),
        );
        receipt_obj.insert("reason".to_string(), Value::String(existing_reason.clone()));
        receipt_obj.insert("afAbort".to_string(), Value::String("pending".to_string()));
        receipt_obj.remove("afAbortReason");
        receipt_obj.remove("afAbortNextRetryAt");
        let upd = UpdateAfDelegationStatusInput {
            delegation_id: rec.delegation_id.clone(),
            status: AF_DELEGATION_STATUS_CANCELLED.to_string(),
            af_run_id: None,
            run_done_event_sha256: None,
            tamper_verdict_sha256: None,
            receipt_json: Some(Value::Object(receipt_obj)),
        };
        match run_db(db, move |d| d.update_af_delegation_status(&upd)).await {
            Ok((updated, _)) => {
                rec = updated;
            }
            Err(err) => {
                eprintln!(
                    "failed to mark active workflow delegation cancelled for lookup {}: {err}",
                    rec.delegation_id
                );
                return;
            }
        }
        sync_db_events_and_notify(db, realtime).await;
    }
    let repo_id = rec.repo_id.clone();
    let (project, public_project_id) = match run_db(db, move |d| {
        let p = d.get_project(&repo_id)?;
        let public_id = resolve_public_project_id(d, &p.id);
        Ok((p, public_id))
    })
    .await
    {
        Ok((p, public_id)) if Path::new(&p.path).is_dir() => (p, public_id),
        Ok(_) => {
            mark_active_cancelled_abort_unknown(
                db,
                realtime,
                &rec,
                None,
                &existing_reason,
                "project_path_unavailable",
            )
            .await;
            return;
        }
        Err(DbError::NotFound { .. }) => {
            mark_active_cancelled_abort_unknown(
                db,
                realtime,
                &rec,
                None,
                &existing_reason,
                "af_abort_target_unavailable",
            )
            .await;
            return;
        }
        Err(_) => return,
    };
    let project_path = PathBuf::from(&project.path);
    let argv = vec![
        "status".to_string(),
        "--project".to_string(),
        public_project_id.clone(),
        "--board".to_string(),
    ];
    let out = invoke_af_with_options(AfInvokeOptions {
        home_dir: data_dir,
        cwd: &project_path,
        argv: &argv,
        kind: AfCallKind::Read,
        human: false,
        timeout_override: Some(SUMMARY_READ_TIMEOUT),
        kill_grace_override: None,
        state_root_override: None,
        publish_credential: None,
    })
    .await;
    let origin_str = delegation_core_origin(&rec.step_id);
    let ok_out = out.ok().filter(|res| !res.timed_out && res.code == Some(0));
    let Some(res) = ok_out else {
        return;
    };
    let found_run_id = parse_board_run_id_for_request_or_origin(
        &res.stdout,
        &public_project_id,
        &rec.request_id,
        &origin_str,
    );
    let Some(af_run_id) = found_run_id else {
        let did = rec.delegation_id.clone();
        let _ = run_db(db, move |d| {
            d.record_af_abort_unknown_without_run_id(&did, "af_run_id_lookup_unresolved")
        })
        .await;
        sync_db_events_and_notify(db, realtime).await;
        return;
    };
    if let Err(err) = bind_and_abort_cancelled_workflow_delegation(
        db,
        realtime,
        data_dir,
        &project_path,
        &rec.delegation_id,
        &af_run_id,
        &existing_reason,
        shutdown_rx,
    )
    .await
    {
        eprintln!(
            "failed to bind af run id for cancelled workflow delegation={} run={af_run_id}: {err}",
            rec.delegation_id
        );
    }
}

async fn abort_cancelled_workflow_delegation_on_boot(
    db: Arc<DeskDb>,
    realtime: Arc<Batch4State>,
    data_dir: PathBuf,
    mut rec: AfDelegationRecord,
    shutdown_rx: Option<watch::Receiver<bool>>,
) {
    let did_wf = rec.delegation_id.clone();
    let wf_status = run_db(&db, move |d| {
        d.with_conn(|conn| {
            conn.query_row(
                "SELECT r.status FROM workflow_af_delegations AS l
                 JOIN workflow_runs AS r ON r.workflow_run_id = l.workflow_run_id
                 WHERE l.delegation_id = ?1 LIMIT 1",
                [did_wf.as_str()],
                |r| r.get::<_, String>(0),
            )
            .ok()
            .map(Ok)
            .transpose()
        })
    })
    .await
    .ok()
    .flatten();
    let abort_reason = match wf_status.as_deref() {
        Some("SUCCEEDED" | "FAILED") => "workflow_cancelled_after_terminal",
        _ => rec
            .receipt_json
            .as_ref()
            .and_then(|v| v.get("reason"))
            .and_then(Value::as_str)
            .filter(|r| *r == "workflow_cancelled_after_terminal")
            .unwrap_or("workflow_cancelled"),
    };
    let af_run_id = rec
        .af_run_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string);
    let Some(af_run_id) = af_run_id else {
        if abort_reason == "workflow_cancelled_after_terminal" {
            let mut receipt_obj = rec
                .receipt_json
                .as_ref()
                .and_then(Value::as_object)
                .cloned()
                .unwrap_or_default();
            receipt_obj.insert(
                "reason".to_string(),
                Value::String("workflow_cancelled_after_terminal".to_string()),
            );
            rec.receipt_json = Some(Value::Object(receipt_obj));
        }
        lookup_and_abort_cancelled_workflow_delegation_with_shutdown(
            &db,
            &realtime,
            &data_dir,
            rec,
            shutdown_rx,
        )
        .await;
        return;
    };
    let repo_id = rec.repo_id.clone();
    let project = match run_db(&db, move |d| d.get_project(&repo_id)).await {
        Ok(project) => project,
        Err(DbError::NotFound { .. }) => {
            mark_active_cancelled_abort_unknown(
                &db,
                &realtime,
                &rec,
                Some(&af_run_id),
                abort_reason,
                "af_abort_target_unavailable",
            )
            .await;
            return;
        }
        Err(_) => return,
    };
    let project_path = PathBuf::from(&project.path);
    if !project_path.is_dir() {
        mark_active_cancelled_abort_unknown(
            &db,
            &realtime,
            &rec,
            Some(&af_run_id),
            abort_reason,
            "project_path_unavailable",
        )
        .await;
        return;
    }
    if let Err(err) = abort_af_delegation_best_effort_with_shutdown(
        &db,
        &realtime,
        &data_dir,
        &project_path,
        &rec.delegation_id,
        &af_run_id,
        abort_reason,
        shutdown_rx,
    )
    .await
    {
        eprintln!(
            "failed to recover cancelled workflow abort for delegation={} run={af_run_id}: {err}",
            rec.delegation_id
        );
    }
}

pub fn resume_active_af_delegations_on_boot(
    db: Arc<DeskDb>,
    realtime: Arc<Batch4State>,
    data_dir: PathBuf,
    shutdown_rx: Option<watch::Receiver<bool>>,
) -> usize {
    let cancelled_wf = db
        .list_cancelled_workflow_af_delegations_needing_abort()
        .unwrap_or_default();
    let pending_aborts = db.list_af_delegations_pending_abort().unwrap_or_default();
    if !cancelled_wf.is_empty() || !pending_aborts.is_empty() {
        let abort_db = Arc::clone(&db);
        let abort_rt = Arc::clone(&realtime);
        let abort_dir = data_dir.clone();
        let abort_shutdown = shutdown_rx.clone();
        tokio::spawn(async move {
            let mut dispatched_abort_ids: HashSet<String> = HashSet::new();
            for rec in cancelled_wf {
                if abort_shutdown.as_ref().is_some_and(|rx| *rx.borrow()) {
                    return;
                }
                dispatched_abort_ids.insert(rec.delegation_id.clone());
                abort_cancelled_workflow_delegation_on_boot(
                    Arc::clone(&abort_db),
                    Arc::clone(&abort_rt),
                    abort_dir.clone(),
                    rec,
                    abort_shutdown.clone(),
                )
                .await;
            }
            for rec in pending_aborts {
                if abort_shutdown.as_ref().is_some_and(|rx| *rx.borrow()) {
                    return;
                }
                if dispatched_abort_ids.contains(&rec.delegation_id) {
                    continue;
                }
                retry_pending_abort_on_boot(
                    Arc::clone(&abort_db),
                    Arc::clone(&abort_rt),
                    abort_dir.clone(),
                    rec,
                    abort_shutdown.clone(),
                )
                .await;
            }
        });
    }
    let recoverable_wf = db
        .list_recoverable_workflow_af_delegations()
        .unwrap_or_default();
    let wf_ids: HashSet<String> = recoverable_wf
        .iter()
        .map(|r| r.delegation_id.clone())
        .collect();
    let active: Vec<AfDelegationRecord> = db
        .list_active_af_delegations_for_resume()
        .unwrap_or_default()
        .into_iter()
        .filter(|rec| !wf_ids.contains(&rec.delegation_id) && !is_workflow_origin(rec))
        .collect();

    let mut resumed = 0usize;
    for (idx, rec) in recoverable_wf.into_iter().enumerate() {
        let origin = reconstruct_delegation_origin(&rec);
        let af_run_id = rec
            .af_run_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);
        let Some(af_run_id) = af_run_id else {
            let submit_state = db.get_af_delegation_submit_state(&rec.delegation_id).ok();
            let attempted = submit_state.as_ref().is_some_and(|s| s.start_attempted);
            let start_body = submit_state
                .and_then(|s| s.submit_json)
                .and_then(|j| j.get("startBody").cloned());
            let db = Arc::clone(&db);
            let realtime = Arc::clone(&realtime);
            let data_dir = data_dir.clone();
            let shutdown_rx = shutdown_rx.clone();
            tokio::spawn(async move {
                let mut shutdown_rx = shutdown_rx;
                if wait_until_estop_clear(&db, &realtime, &mut shutdown_rx).await {
                    return;
                }
                if attempted {
                    lookup_and_bind_workflow_af_run_or_needs_you(
                        &db,
                        &realtime,
                        &data_dir,
                        rec,
                        origin,
                        shutdown_rx,
                    )
                    .await;
                } else if let Some(start_body) = start_body {
                    resubmit_pending_delegation(
                        &db,
                        &realtime,
                        &data_dir,
                        rec,
                        origin,
                        start_body,
                        shutdown_rx,
                    )
                    .await;
                } else {
                    mark_workflow_delegation_needs_you(
                        &db,
                        &realtime,
                        &rec,
                        &origin,
                        "interrupted_before_af_start_confirmed",
                    )
                    .await;
                }
            });
            resumed += 1;
            continue;
        };
        let project = match db.get_project(&rec.repo_id) {
            Ok(p) if Path::new(&p.path).is_dir() => p,
            _ => {
                let db = Arc::clone(&db);
                let realtime = Arc::clone(&realtime);
                let mut shutdown_rx = shutdown_rx.clone();
                tokio::spawn(async move {
                    if wait_until_estop_clear(&db, &realtime, &mut shutdown_rx).await {
                        return;
                    }
                    mark_workflow_delegation_needs_you(
                        &db,
                        &realtime,
                        &rec,
                        &origin,
                        "project_path_unavailable",
                    )
                    .await;
                });
                continue;
            }
        };
        let initial_branch = rec
            .receipt_json
            .as_ref()
            .and_then(|v| v.get("branch").and_then(Value::as_str))
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);
        let initial_worktree = rec
            .receipt_json
            .as_ref()
            .and_then(|v| v.get("worktree").and_then(Value::as_str))
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);
        let stagger = Duration::from_millis((idx as u64).saturating_mul(250));
        let public_project_id = resolve_public_project_id(&db, &project.id);
        spawn_af_delegation_poller_with_delay(
            AfDelegationPollContext {
                db: Arc::clone(&db),
                realtime: Arc::clone(&realtime),
                data_dir: data_dir.clone(),
                project_id: public_project_id,
                project_name: project.name,
                project_path: PathBuf::from(&project.path),
                delegation_id: rec.delegation_id,
                request_id: rec.request_id,
                af_run_id,
                initial_status: rec.status,
                initial_branch,
                initial_worktree,
                origin,
                shutdown_rx: shutdown_rx.clone(),
            },
            stagger,
        );
        resumed += 1;
    }

    if let Ok(awaiting_resume) = db.list_workflows_awaiting_verified_step_resume() {
        for (wf_run_id, expected_state_seq) in awaiting_resume {
            let db = Arc::clone(&db);
            let realtime = Arc::clone(&realtime);
            let mut shutdown_rx = shutdown_rx.clone();
            tokio::spawn(async move {
                if wait_until_estop_clear(&db, &realtime, &mut shutdown_rx).await {
                    return;
                }
                resume_workflow_after_verified_delegation_safe(
                    &db,
                    &realtime,
                    &wf_run_id,
                    expected_state_seq,
                )
                .await;
            });
            resumed += 1;
        }
    }

    for (idx, rec) in active.into_iter().enumerate() {
        let origin = reconstruct_delegation_origin(&rec);
        let af_run_id = rec
            .af_run_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);
        let Some(af_run_id) = af_run_id else {
            let resubmittable = db
                .get_af_delegation_submit_state(&rec.delegation_id)
                .ok()
                .and_then(|state| state.submit_json)
                .and_then(|json| json.get("startBody").cloned());
            let db = Arc::clone(&db);
            let realtime = Arc::clone(&realtime);
            let data_dir = data_dir.clone();
            let shutdown_rx = shutdown_rx.clone();
            tokio::spawn(async move {
                match resubmittable {
                    Some(start_body) => {
                        resubmit_pending_delegation(
                            &db,
                            &realtime,
                            &data_dir,
                            rec,
                            origin,
                            start_body,
                            shutdown_rx,
                        )
                        .await;
                    }
                    None => {
                        let mut shutdown_rx = shutdown_rx;
                        if wait_until_estop_clear(&db, &realtime, &mut shutdown_rx).await {
                            return;
                        }
                        fail_unconfirmed_delegation(
                            &db,
                            &rec,
                            &origin,
                            None,
                            "interrupted_before_af_start_confirmed",
                        )
                        .await;
                    }
                }
            });
            continue;
        };
        let project = match db.get_project(&rec.repo_id) {
            Ok(p) if Path::new(&p.path).is_dir() => p,
            _ => {
                let db = Arc::clone(&db);
                let realtime = Arc::clone(&realtime);
                let mut shutdown_rx = shutdown_rx.clone();
                tokio::spawn(async move {
                    if wait_until_estop_clear(&db, &realtime, &mut shutdown_rx).await {
                        return;
                    }
                    fail_unconfirmed_delegation(
                        &db,
                        &rec,
                        &origin,
                        Some(af_run_id),
                        "project_path_unavailable",
                    )
                    .await;
                });
                continue;
            }
        };
        let initial_branch = rec
            .receipt_json
            .as_ref()
            .and_then(|v| v.get("branch").and_then(Value::as_str))
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);
        let initial_worktree = rec
            .receipt_json
            .as_ref()
            .and_then(|v| v.get("worktree").and_then(Value::as_str))
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);
        let stagger = Duration::from_millis((idx as u64).saturating_mul(250));
        let public_project_id = resolve_public_project_id(&db, &project.id);
        spawn_af_delegation_poller_with_delay(
            AfDelegationPollContext {
                db: Arc::clone(&db),
                realtime: Arc::clone(&realtime),
                data_dir: data_dir.clone(),
                project_id: public_project_id,
                project_name: project.name,
                project_path: PathBuf::from(&project.path),
                delegation_id: rec.delegation_id,
                request_id: rec.request_id,
                af_run_id,
                initial_status: rec.status,
                initial_branch,
                initial_worktree,
                origin,
                shutdown_rx: shutdown_rx.clone(),
            },
            stagger,
        );
        resumed += 1;
    }
    resumed
}

async fn mark_workflow_delegation_needs_you(
    db: &Arc<DeskDb>,
    realtime: &Arc<Batch4State>,
    rec: &AfDelegationRecord,
    origin: &DelegationOrigin,
    reason: &'static str,
) {
    let upd = UpdateAfDelegationStatusInput {
        delegation_id: rec.delegation_id.clone(),
        status: AF_DELEGATION_STATUS_NEEDS_YOU.to_string(),
        af_run_id: rec.af_run_id.clone(),
        run_done_event_sha256: None,
        tamper_verdict_sha256: None,
        receipt_json: Some(merge_origin_into_receipt(
            json!({
                "reason": reason,
                "projectId": rec.repo_id,
                "verificationPending": false,
            }),
            origin,
        )),
    };
    let _ = run_db(db, move |d| d.update_af_delegation_status(&upd)).await;
    sync_db_events_and_notify(db, realtime).await;
}

async fn lookup_and_bind_workflow_af_run_or_needs_you(
    db: &Arc<DeskDb>,
    realtime: &Arc<Batch4State>,
    data_dir: &Path,
    rec: AfDelegationRecord,
    origin: DelegationOrigin,
    shutdown_rx: Option<watch::Receiver<bool>>,
) {
    let repo_id = rec.repo_id.clone();
    let (project, public_project_id) = match run_db(db, move |d| {
        let p = d.get_project(&repo_id)?;
        let public_id = resolve_public_project_id(d, &p.id);
        Ok((p, public_id))
    })
    .await
    {
        Ok((p, public_id)) if Path::new(&p.path).is_dir() => (p, public_id),
        _ => {
            mark_workflow_delegation_needs_you(
                db,
                realtime,
                &rec,
                &origin,
                "project_path_unavailable",
            )
            .await;
            return;
        }
    };
    let project_path = PathBuf::from(&project.path);
    let argv = vec![
        "status".to_string(),
        "--project".to_string(),
        public_project_id.clone(),
        "--board".to_string(),
    ];
    let out = invoke_af_with_options(AfInvokeOptions {
        home_dir: data_dir,
        cwd: &project_path,
        argv: &argv,
        kind: AfCallKind::Read,
        human: false,
        timeout_override: Some(SUMMARY_READ_TIMEOUT),
        kill_grace_override: None,
        state_root_override: None,
        publish_credential: None,
    })
    .await;
    let origin_str = delegation_core_origin(&rec.step_id);
    let found_run_id = out
        .ok()
        .filter(|res| !res.timed_out && res.code == Some(0))
        .and_then(|res| {
            parse_board_run_id_for_request_or_origin(
                &res.stdout,
                &public_project_id,
                &rec.request_id,
                &origin_str,
            )
        });
    let Some(af_run_id) = found_run_id else {
        mark_workflow_delegation_needs_you(
            db,
            realtime,
            &rec,
            &origin,
            "af_run_id_lookup_unresolved",
        )
        .await;
        return;
    };
    let running_upd = UpdateAfDelegationStatusInput {
        delegation_id: rec.delegation_id.clone(),
        status: AF_DELEGATION_STATUS_RUNNING.to_string(),
        af_run_id: Some(af_run_id.clone()),
        run_done_event_sha256: None,
        tamper_verdict_sha256: None,
        receipt_json: Some(merge_origin_into_receipt(
            json!({
                "afRunId": af_run_id,
                "origin": origin_str,
                "projectId": public_project_id,
                "projectName": project.name,
                "tainted": rec.taint != 0,
            }),
            &origin,
        )),
    };
    let (updated, transitioned) =
        match run_db(db, move |d| d.update_af_delegation_status(&running_upd)).await {
            Ok((record, transitioned)) => (record, transitioned),
            Err(_) => {
                mark_workflow_delegation_needs_you(
                    db,
                    realtime,
                    &rec,
                    &origin,
                    "af_run_id_persist_failed",
                )
                .await;
                return;
            }
        };
    sync_db_events_and_notify(db, realtime).await;
    if !transitioned && updated.status == AF_DELEGATION_STATUS_CANCELLED {
        if let Err(err) = bind_and_abort_cancelled_workflow_delegation(
            db,
            realtime,
            data_dir,
            &project_path,
            &updated.delegation_id,
            &af_run_id,
            "workflow_cancelled",
            shutdown_rx,
        )
        .await
        {
            eprintln!(
                "failed to bind af run id after boot lookup cancel race for delegation={}: {err}",
                updated.delegation_id
            );
        }
        return;
    }
    if transitioned
        && let DelegationOrigin::Workflow {
            ref workflow_run_id,
            ..
        } = origin
    {
        let wf_rid = workflow_run_id.clone();
        let wf_status_after = run_db(db, move |d| {
            Ok(d.list_workflow_steps(&wf_rid).ok().and_then(|v| {
                v.pointer("/workflowRun/status")
                    .and_then(Value::as_str)
                    .map(ToString::to_string)
            }))
        })
        .await
        .ok()
        .flatten();
        if matches!(
            wf_status_after.as_deref(),
            Some("CANCELLED" | "FAILED" | "SUCCEEDED")
        ) {
            let reason = if wf_status_after.as_deref() == Some("CANCELLED") {
                "workflow_cancelled"
            } else {
                "workflow_cancelled_after_terminal"
            };
            if let Err(err) = abort_af_delegation_best_effort_with_shutdown(
                db,
                realtime,
                data_dir,
                &project_path,
                &updated.delegation_id,
                &af_run_id,
                reason,
                shutdown_rx,
            )
            .await
            {
                eprintln!(
                    "failed to abort cancelled workflow after boot lookup bind for delegation={}: {err}",
                    updated.delegation_id
                );
            }
            return;
        }
    }
    spawn_af_delegation_poller_with_delay(
        AfDelegationPollContext {
            db: Arc::clone(db),
            realtime: Arc::clone(realtime),
            data_dir: data_dir.to_path_buf(),
            project_id: public_project_id,
            project_name: project.name,
            project_path,
            delegation_id: updated.delegation_id,
            request_id: updated.request_id,
            af_run_id,
            initial_status: updated.status,
            initial_branch: None,
            initial_worktree: None,
            origin,
            shutdown_rx,
        },
        Duration::ZERO,
    );
}

async fn close_orphaned_workflow_delegation(
    db: &Arc<DeskDb>,
    realtime: &Arc<Batch4State>,
    delegation_id: &str,
    af_run_id: Option<&str>,
    target_status: &str,
    origin: &DelegationOrigin,
    reason: &'static str,
) {
    let did_check = delegation_id.to_string();
    let should_close = if target_status == AF_DELEGATION_STATUS_CANCELLED {
        run_db(db, move |d| {
            d.with_conn(|conn| {
                let row: Option<(String, String, String, i64, i64, i64, i64)> = conn
                    .query_row(
                        "SELECT r.status, r.definition_sha256, l.definition_sha256, \
                                l.generation, \
                                COALESCE((SELECT MAX(h.generation) FROM workflow_handoffs AS h \
                                          WHERE h.workflow_run_id = l.workflow_run_id \
                                            AND h.step_index = l.step_index), 0), \
                                r.current_step_index, l.step_index \
                         FROM workflow_af_delegations AS l \
                         JOIN workflow_runs AS r ON r.workflow_run_id = l.workflow_run_id \
                         WHERE l.delegation_id = ?1 LIMIT 1",
                        [did_check.as_str()],
                        |r| {
                            Ok((
                                r.get(0)?,
                                r.get(1)?,
                                r.get(2)?,
                                r.get(3)?,
                                r.get(4)?,
                                r.get(5)?,
                                r.get(6)?,
                            ))
                        },
                    )
                    .ok();
                let Some((
                    run_status,
                    run_def_sha,
                    link_def_sha,
                    link_gen,
                    latest_gen,
                    cur_step_idx,
                    link_step_idx,
                )) = row
                else {
                    return Ok(false);
                };
                let is_terminal =
                    matches!(run_status.as_str(), "CANCELLED" | "FAILED" | "SUCCEEDED");
                let is_superseded = run_def_sha != link_def_sha
                    || link_gen < latest_gen
                    || cur_step_idx != link_step_idx;
                Ok(is_terminal || (run_status == "RUNNING" && is_superseded))
            })
        })
        .await
        .unwrap_or(false)
    } else {
        true
    };
    if !should_close {
        return;
    }
    let clean_af_run_id = af_run_id
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string);
    let did = delegation_id.to_string();
    let existing_receipt = run_db(db, move |d| d.get_af_delegation(&did))
        .await
        .ok()
        .and_then(|rec| rec.receipt_json)
        .and_then(|v| v.as_object().cloned())
        .unwrap_or_default();
    let mut receipt = Value::Object(existing_receipt);
    if let Some(map) = receipt.as_object_mut() {
        map.insert("verificationPending".to_string(), Value::Bool(false));
        let preserve_terminal_reason =
            map.get("reason").and_then(Value::as_str) == Some("workflow_cancelled_after_terminal");
        if !preserve_terminal_reason {
            map.insert("reason".to_string(), Value::String(reason.to_string()));
        }
        if target_status == AF_DELEGATION_STATUS_CANCELLED {
            map.insert(
                "terminalStatus".to_string(),
                Value::String("cancelled".to_string()),
            );
        }
        if let Some(ref rid) = clean_af_run_id {
            map.insert("afRunId".to_string(), Value::String(rid.clone()));
        }
    }
    let receipt = merge_origin_into_receipt(receipt, origin);
    let upd = UpdateAfDelegationStatusInput {
        delegation_id: delegation_id.to_string(),
        status: target_status.to_string(),
        af_run_id: clean_af_run_id,
        run_done_event_sha256: None,
        tamper_verdict_sha256: None,
        receipt_json: Some(receipt),
    };
    let _ = run_db(db, move |d| d.update_af_delegation_status(&upd)).await;
    sync_db_events_and_notify(db, realtime).await;
}

async fn mark_workflow_run_needs_you_on_resume_failure(
    db: &Arc<DeskDb>,
    realtime: &Arc<Batch4State>,
    workflow_run_id: &str,
    expected_state_seq: i64,
    reason: &'static str,
) {
    let wf_rid = workflow_run_id.to_string();
    let _ = run_db(db, move |d| {
        let now = af_desk_db::write::now_millis();
        d.with_write_tx(|conn| {
            let changed = conn.execute(
                "UPDATE workflow_runs \
                 SET status = 'NEEDS_YOU', state_seq = state_seq + 1, updated_at = ?3 \
                 WHERE workflow_run_id = ?1 AND status = 'RUNNING' AND state_seq = ?2",
                (wf_rid.as_str(), expected_state_seq, now),
            )?;
            if changed == 1 {
                af_desk_db::write::append_event_on_conn(
                    conn,
                    None,
                    "workflow.run.needs_you",
                    &json!({
                        "workflowRunId": wf_rid,
                        "reason": reason,
                    }),
                )?;
            }
            Ok(())
        })
    })
    .await;
    sync_db_events_and_notify(db, realtime).await;
}

async fn resume_workflow_after_verified_delegation_safe(
    db: &Arc<DeskDb>,
    realtime: &Arc<Batch4State>,
    workflow_run_id: &str,
    expected_state_seq: i64,
) {
    let wf_rid = workflow_run_id.to_string();
    let precheck = run_db(db, move |d| {
        let trace = d.list_workflow_steps(&wf_rid)?;
        let Some(run) = trace.get("workflowRun") else {
            return Ok(None);
        };
        if run.get("status").and_then(Value::as_str) != Some("RUNNING") {
            return Ok(None);
        }
        if run.get("stateSeq").and_then(Value::as_i64) != Some(expected_state_seq) {
            return Ok(None);
        }
        let Some(bot_id) = run.get("botId").and_then(Value::as_str) else {
            return Ok(Some("workflow_state_conflict"));
        };
        let Some(wf_id) = run.get("workflowId").and_then(Value::as_str) else {
            return Ok(Some("workflow_state_conflict"));
        };
        let pinned_sha = run.get("definitionSha256").and_then(Value::as_str);
        let pinned_ver = run.get("definitionVersion").and_then(Value::as_i64);
        let Some(cur_idx) = run
            .get("currentStepIndex")
            .and_then(Value::as_i64)
            .and_then(|v| usize::try_from(v).ok())
        else {
            return Ok(Some("workflow_state_conflict"));
        };
        let def = match d.get_bot_workflow_definition(bot_id, wf_id) {
            Ok(v) => v,
            Err(DbError::NotFound { .. }) => return Ok(Some("definition_changed")),
            Err(err) => return Err(err),
        };
        if pinned_sha
            .is_some_and(|sha| def.get("definitionSha256").and_then(Value::as_str) != Some(sha))
            || pinned_ver.is_some_and(|ver| def.get("version").and_then(Value::as_i64) != Some(ver))
        {
            return Ok(Some("definition_changed"));
        }
        let next_kind = def
            .pointer("/definition/steps")
            .and_then(Value::as_array)
            .and_then(|arr| arr.get(cur_idx))
            .and_then(|step| step.get("kind"))
            .and_then(Value::as_str);
        let Some(kind) = next_kind else {
            return Ok(Some("definition_changed"));
        };
        let delegation_available = matches!(
            crate::capability::capability_state(
                crate::capability::Capability::BotsWorkflowHandoffSteps,
                &crate::capability::ProbeCtx::default(),
            ),
            crate::capability::State::Available
        );
        if !workflow_step_executable(kind, delegation_available) {
            return Ok(Some("workflow_step_unavailable"));
        }
        Ok(None)
    })
    .await;
    match precheck {
        Ok(Some(reason)) => {
            mark_workflow_run_needs_you_on_resume_failure(
                db,
                realtime,
                workflow_run_id,
                expected_state_seq,
                reason,
            )
            .await;
            return;
        }
        Ok(None) => {}
        Err(err) => {
            mark_workflow_run_needs_you_on_resume_failure(
                db,
                realtime,
                workflow_run_id,
                expected_state_seq,
                resume_error_code(&err),
            )
            .await;
            return;
        }
    }
    let wf_rid = workflow_run_id.to_string();
    match run_db(db, move |d| {
        d.resume_workflow_after_verified_delegation(&wf_rid, expected_state_seq)
    })
    .await
    {
        Ok(_) => {
            sync_db_events_and_notify(db, realtime).await;
        }
        Err(DbError::Conflict {
            code: "workflow_state_conflict",
            ..
        }) => {
            sync_db_events_and_notify(db, realtime).await;
        }
        Err(err) => {
            mark_workflow_run_needs_you_on_resume_failure(
                db,
                realtime,
                workflow_run_id,
                expected_state_seq,
                resume_error_code(&err),
            )
            .await;
        }
    }
}

fn resume_error_code(err: &DbError) -> &'static str {
    match err {
        DbError::Conflict { code, .. }
        | DbError::Forbidden { code, .. }
        | DbError::NotFound { code, .. }
        | DbError::InvalidInput { code, .. } => code,
        _ => "workflow_resume_failed",
    }
}

async fn fail_unconfirmed_delegation(
    db: &Arc<DeskDb>,
    rec: &AfDelegationRecord,
    origin: &DelegationOrigin,
    af_run_id: Option<String>,
    reason: &'static str,
) {
    let upd = UpdateAfDelegationStatusInput {
        delegation_id: rec.delegation_id.clone(),
        status: AF_DELEGATION_STATUS_FAILED.to_string(),
        af_run_id,
        run_done_event_sha256: None,
        tamper_verdict_sha256: None,
        receipt_json: Some(merge_origin_into_receipt(
            json!({
                "terminalStatus": "failed",
                "reason": reason,
                "projectId": rec.repo_id,
            }),
            origin,
        )),
    };
    let _ = run_db(db, move |d| d.update_af_delegation_status(&upd)).await;
}

async fn wait_until_estop_clear(
    db: &Arc<DeskDb>,
    realtime: &Batch4State,
    shutdown_rx: &mut Option<watch::Receiver<bool>>,
) -> bool {
    loop {
        let active = run_db(db, |d| d.is_estop_active()).await.unwrap_or(true);
        if !active {
            return false;
        }
        if sleep_or_shutdown(delegation_poll_interval(realtime), shutdown_rx).await {
            return true;
        }
    }
}

async fn resubmit_pending_delegation(
    db: &Arc<DeskDb>,
    realtime: &Arc<Batch4State>,
    data_dir: &Path,
    rec: AfDelegationRecord,
    origin: DelegationOrigin,
    mut start_body: Value,
    shutdown_rx: Option<watch::Receiver<bool>>,
) {
    let mut shutdown_rx = shutdown_rx;
    if wait_until_estop_clear(db, realtime, &mut shutdown_rx).await {
        return;
    }
    let (attempted_before, target_paths) = {
        let id = rec.delegation_id.clone();
        run_db(db, move |d| d.get_af_delegation_submit_state(&id))
            .await
            .map(|state| {
                let paths = state
                    .submit_json
                    .as_ref()
                    .and_then(|v| v.get("targetPaths"))
                    .and_then(Value::as_array)
                    .map(|arr| {
                        arr.iter()
                            .filter_map(Value::as_str)
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .map(ToString::to_string)
                            .collect::<Vec<_>>()
                    })
                    .filter(|v| !v.is_empty());
                (state.start_attempted, paths)
            })
            .unwrap_or((true, None))
    };
    let early_failure = |code: &'static str| if attempted_before { "unknown" } else { code };
    let repo_id = rec.repo_id.clone();
    let project = match run_db(db, move |d| d.get_project(&repo_id)).await {
        Ok(p) if Path::new(&p.path).is_dir() => p,
        _ => {
            fail_unconfirmed_delegation(
                db,
                &rec,
                &origin,
                None,
                early_failure("project_path_unavailable"),
            )
            .await;
            return;
        }
    };
    if let Err((_, mode_code, _)) =
        check_project_allows_code_delegation(&project, target_paths.as_deref())
    {
        fail_unconfirmed_delegation(db, &rec, &origin, None, early_failure(mode_code)).await;
        return;
    }
    if let Some(map) = start_body.as_object_mut() {
        map.insert(
            "requestId".to_string(),
            Value::String(rec.request_id.clone()),
        );
    }
    let argv = match build_af_op_argv("start", &start_body) {
        Ok(Some((argv, _))) => argv,
        _ => {
            fail_unconfirmed_delegation(
                db,
                &rec,
                &origin,
                None,
                early_failure("af_start_unsupported"),
            )
            .await;
            return;
        }
    };
    let taint = rec.taint != 0;
    submit_persisted_delegation(
        db,
        realtime,
        data_dir,
        PersistedSubmission {
            record: rec,
            project,
            origin,
            taint,
            argv,
            target_paths,
        },
        Value::Null,
        shutdown_rx,
    )
    .await;
}

async fn sleep_or_shutdown(dur: Duration, shutdown_rx: &mut Option<watch::Receiver<bool>>) -> bool {
    let Some(rx) = shutdown_rx.as_mut() else {
        tokio::time::sleep(dur).await;
        return false;
    };
    if *rx.borrow() {
        return true;
    }
    tokio::select! {
        biased;
        changed = rx.changed() => {
            changed.is_err() || *rx.borrow()
        }
        _ = tokio::time::sleep(dur) => false,
    }
}

fn spawn_af_delegation_poller_with_delay(
    mut ctx: AfDelegationPollContext,
    initial_delay: Duration,
) {
    tokio::spawn(async move {
        if !initial_delay.is_zero() && sleep_or_shutdown(initial_delay, &mut ctx.shutdown_rx).await
        {
            return;
        }
        let poll_interval = delegation_poll_interval(&ctx.realtime);
        let max_wait = delegation_max_wait();
        poll_af_delegation_until_terminal(ctx, poll_interval, max_wait, RUN_DONE_TOTAL_BUDGET)
            .await;
    });
}

/// Polls an `af` delegation until the underlying `af` run reaches a terminal ledger state or server shutdown, pausing the active wait clock during `NeedsYou` and never falsely finalizing live runs as `FAILED`.
pub async fn poll_af_delegation_until_terminal(
    mut ctx: AfDelegationPollContext,
    poll_interval: Duration,
    max_wait: Duration,
    run_done_budget: Duration,
) {
    let mut run_done_cursor: Option<u64> = None;
    let mut active_wait_elapsed = Duration::ZERO;
    let mut last_clock_tick = Instant::now();
    let mut last_non_terminal = ctx.initial_status.clone();
    let mut wait_cap_recorded = false;
    let mut consecutive_unobservable: u32 = 0;
    let mut unobservable_since: Option<Instant> = None;
    let mut last_unobservable_reason: &'static str = "af_status_unavailable";
    let slow_poll_interval = poll_interval
        .saturating_mul(4)
        .min(Duration::from_millis(MAX_DELEGATION_POLL_MS));
    macro_rules! settle {
        ($outcome:expr, $poll:lifetime) => {
            match $outcome {
                FinalizeOutcome::Settled | FinalizeOutcome::Gone => return,
                FinalizeOutcome::Interrupted => continue $poll,
                FinalizeOutcome::Unrecorded => {
                    consecutive_unobservable = consecutive_unobservable.saturating_add(1);
                    unobservable_since.get_or_insert_with(Instant::now);
                    last_unobservable_reason = "delegation_persist_failed";
                }
            }
        };
        ($outcome:expr, $poll:lifetime, $label:lifetime) => {
            match $outcome {
                FinalizeOutcome::Settled | FinalizeOutcome::Gone => return,
                FinalizeOutcome::Interrupted => continue $poll,
                FinalizeOutcome::Unrecorded => {
                    consecutive_unobservable = consecutive_unobservable.saturating_add(1);
                    unobservable_since.get_or_insert_with(Instant::now);
                    last_unobservable_reason = "delegation_persist_failed";
                    break $label;
                }
            }
        };
    }
    'poll: loop {
        if ctx.shutdown_rx.as_ref().is_some_and(|rx| *rx.borrow()) {
            return;
        }
        let del_id = ctx.delegation_id.clone();
        if let Ok(current) = run_db(&ctx.db, move |d| d.get_af_delegation(&del_id)).await
            && is_terminal_af_delegation_status(&current.status)
        {
            return;
        }
        if let DelegationOrigin::Workflow {
            ref workflow_run_id,
            ..
        } = ctx.origin
        {
            let wf_rid = workflow_run_id.clone();
            let wf_status = run_db(&ctx.db, move |d| {
                Ok(d.list_workflow_steps(&wf_rid).ok().and_then(|v| {
                    v.pointer("/workflowRun/status")
                        .and_then(Value::as_str)
                        .map(ToString::to_string)
                }))
            })
            .await
            .ok()
            .flatten();
            if matches!(
                wf_status.as_deref(),
                Some("CANCELLED" | "FAILED" | "SUCCEEDED")
            ) {
                let reason = if wf_status.as_deref() == Some("CANCELLED") {
                    "workflow_cancelled"
                } else {
                    "workflow_cancelled_after_terminal"
                };
                if let Err(err) = abort_af_delegation_best_effort_with_shutdown(
                    &ctx.db,
                    &ctx.realtime,
                    &ctx.data_dir,
                    &ctx.project_path,
                    &ctx.delegation_id,
                    &ctx.af_run_id,
                    reason,
                    ctx.shutdown_rx.clone(),
                )
                .await
                {
                    eprintln!(
                        "failed to mark af abort pending during poll for delegation={}: {err}",
                        ctx.delegation_id
                    );
                }
                return;
            }
        }

        if run_db(&ctx.db, |d| d.is_estop_active())
            .await
            .unwrap_or(true)
        {
            if sleep_or_shutdown(poll_interval, &mut ctx.shutdown_rx).await {
                return;
            }
            last_clock_tick = Instant::now();
            unobservable_since = None;
            consecutive_unobservable = 0;
            continue;
        }

        let now = Instant::now();
        let tick_delta = now.saturating_duration_since(last_clock_tick);
        last_clock_tick = now;
        if last_non_terminal != AF_DELEGATION_STATUS_NEEDS_YOU {
            active_wait_elapsed = active_wait_elapsed.saturating_add(tick_delta);
        }

        let status_res = invoke_project_status(
            &ctx.status_read(),
            vec![
                "--board".to_string(),
                "--run".to_string(),
                ctx.af_run_id.clone(),
            ],
            None,
        )
        .await;

        let mut observed_live_status = false;
        if let Some(out) = status_res
            && out.code == Some(0)
        {
            if let Some(polled) = parse_af_status_board_for_run(
                &out.stdout,
                &ctx.af_run_id,
                &ctx.request_id,
                &ctx.project_id,
            ) {
                if matches!(
                    polled,
                    PolledAfRunStatus::Running | PolledAfRunStatus::NeedsYou
                ) {
                    consecutive_unobservable = 0;
                    unobservable_since = None;
                }
                match polled {
                    PolledAfRunStatus::Running => {
                        observed_live_status = true;
                        if last_non_terminal != AF_DELEGATION_STATUS_RUNNING {
                            last_non_terminal = AF_DELEGATION_STATUS_RUNNING.to_string();
                            last_clock_tick = Instant::now();
                            let upd = UpdateAfDelegationStatusInput {
                                delegation_id: ctx.delegation_id.clone(),
                                status: AF_DELEGATION_STATUS_RUNNING.to_string(),
                                af_run_id: Some(ctx.af_run_id.clone()),
                                run_done_event_sha256: None,
                                tamper_verdict_sha256: None,
                                receipt_json: None,
                            };
                            let _ =
                                run_db(&ctx.db, move |d| d.update_af_delegation_status(&upd)).await;
                            sync_db_events_and_notify(&ctx.db, &ctx.realtime).await;
                        }
                    }
                    PolledAfRunStatus::NeedsYou => {
                        observed_live_status = true;
                        active_wait_elapsed = Duration::ZERO;
                        last_clock_tick = Instant::now();
                        wait_cap_recorded = false;
                        if last_non_terminal != AF_DELEGATION_STATUS_NEEDS_YOU {
                            last_non_terminal = AF_DELEGATION_STATUS_NEEDS_YOU.to_string();
                            let upd = UpdateAfDelegationStatusInput {
                                delegation_id: ctx.delegation_id.clone(),
                                status: AF_DELEGATION_STATUS_NEEDS_YOU.to_string(),
                                af_run_id: Some(ctx.af_run_id.clone()),
                                run_done_event_sha256: None,
                                tamper_verdict_sha256: None,
                                receipt_json: None,
                            };
                            let _ =
                                run_db(&ctx.db, move |d| d.update_af_delegation_status(&upd)).await;
                            sync_db_events_and_notify(&ctx.db, &ctx.realtime).await;
                        }
                    }
                    PolledAfRunStatus::Done {
                        mut branch,
                        mut worktree,
                        ..
                    } => {
                        if branch.is_none() {
                            branch = ctx.initial_branch.clone();
                        }
                        if worktree.is_none() {
                            worktree = ctx.initial_worktree.clone();
                        }
                        if matches!(ctx.origin, DelegationOrigin::Workflow { .. }) {
                            let pending_receipt = merge_origin_into_receipt(
                                json!({
                                    "afRunId": ctx.af_run_id,
                                    "verificationPending": true,
                                    "projectId": ctx.project_id,
                                    "projectName": ctx.project_name,
                                    "branch": branch,
                                    "worktree": worktree,
                                }),
                                &ctx.origin,
                            );
                            let upd = UpdateAfDelegationStatusInput {
                                delegation_id: ctx.delegation_id.clone(),
                                status: last_non_terminal.clone(),
                                af_run_id: Some(ctx.af_run_id.clone()),
                                run_done_event_sha256: None,
                                tamper_verdict_sha256: None,
                                receipt_json: Some(pending_receipt),
                            };
                            let _ =
                                run_db(&ctx.db, move |d| d.update_af_delegation_status(&upd)).await;
                            sync_db_events_and_notify(&ctx.db, &ctx.realtime).await;
                        }
                        match verify_finished_run(&ctx, run_done_budget, &mut run_done_cursor).await
                        {
                            DoneVerdict::Verified {
                                summary_sha,
                                run_done_line,
                                run_done_event_sha256,
                                scope_exec_output_json,
                                base_oid,
                            } => 'verified: {
                                let tamper = evaluate_tamper_condition(
                                    &ctx,
                                    &summary_sha,
                                    base_oid.as_deref(),
                                )
                                .await;
                                let (verdict, base_commit, step_id) = match tamper {
                                    TamperCondition::Interrupted => continue 'poll,
                                    TamperCondition::Gone => return,
                                    TamperCondition::Retry(reason) => {
                                        consecutive_unobservable =
                                            consecutive_unobservable.saturating_add(1);
                                        unobservable_since.get_or_insert_with(Instant::now);
                                        last_unobservable_reason = reason;
                                        break 'verified;
                                    }
                                    TamperCondition::Failed {
                                        reason,
                                        verdict_sha256,
                                        violations,
                                    } => {
                                        let final_status = PolledAfRunStatus::Failed {
                                            reason: Some(reason.to_string()),
                                            branch: branch.clone(),
                                            worktree: worktree.clone(),
                                        };
                                        let receipt = merge_origin_into_receipt(
                                            json!({
                                                "afRunId": ctx.af_run_id,
                                                "terminalStatus": "failed",
                                                "runDoneVerified": true,
                                                "tamperPassed": false,
                                                "reason": reason,
                                                "violations": violations,
                                                "projectId": ctx.project_id,
                                                "projectName": ctx.project_name,
                                                "branch": branch,
                                                "worktree": worktree,
                                                "summarySha": summary_sha,
                                            }),
                                            &ctx.origin,
                                        );
                                        settle!(finalize_delegation(
                                            &ctx,
                                            AF_DELEGATION_STATUS_FAILED,
                                            Finalization {
                                                run_done_event_sha256: Some(run_done_event_sha256),
                                                tamper_verdict_sha256: verdict_sha256,
                                                seal: None,
                                                workflow_evidence: None,
                                            },
                                            receipt,
                                            &final_status,
                                        ).await, 'poll, 'verified);
                                    }
                                    TamperCondition::Passed {
                                        verdict,
                                        base_commit,
                                        step_id,
                                    } => (verdict, base_commit, step_id),
                                };
                                let tamper_verdict_sha256 = verdict.result_sha256().to_string();
                                let tamper_verdict_json = verdict.canonical_json();
                                let receipt_fields = match AfRunReceipt::build(
                                    &step_id,
                                    &ctx.af_run_id,
                                    &ctx.project_id,
                                    &summary_sha,
                                    &run_done_event_sha256,
                                    &tamper_verdict_sha256,
                                    &scope_exec_output_json,
                                ) {
                                    Ok(fields) => fields,
                                    Err(_) => {
                                        let final_status = PolledAfRunStatus::Failed {
                                            reason: Some("receipt_fields_invalid".to_string()),
                                            branch: branch.clone(),
                                            worktree: worktree.clone(),
                                        };
                                        let receipt = merge_origin_into_receipt(
                                            json!({
                                                "afRunId": ctx.af_run_id,
                                                "terminalStatus": "failed",
                                                "runDoneVerified": true,
                                                "reason": "receipt_fields_invalid",
                                                "projectId": ctx.project_id,
                                                "projectName": ctx.project_name,
                                            }),
                                            &ctx.origin,
                                        );
                                        settle!(finalize_delegation(
                                            &ctx,
                                            AF_DELEGATION_STATUS_FAILED,
                                            Finalization {
                                                run_done_event_sha256: Some(run_done_event_sha256),
                                                tamper_verdict_sha256: Some(tamper_verdict_sha256),
                                                seal: None,
                                                workflow_evidence: None,
                                            },
                                            receipt,
                                            &final_status,
                                        ).await, 'poll, 'verified);
                                    }
                                };
                                let final_status = PolledAfRunStatus::Done {
                                    branch: branch.clone(),
                                    worktree: worktree.clone(),
                                    summary_sha: Some(summary_sha.clone()),
                                };
                                let mut receipt = merge_origin_into_receipt(
                                    json!({
                                        "afRunId": ctx.af_run_id,
                                        "terminalStatus": "done",
                                        "runDoneVerified": true,
                                        "tamperPassed": true,
                                        "verificationPending": false,
                                        "projectId": ctx.project_id,
                                        "projectName": ctx.project_name,
                                        "branch": branch,
                                        "worktree": worktree,
                                        "summarySha": summary_sha,
                                        "baseCommit": base_commit,
                                    }),
                                    &ctx.origin,
                                );
                                if let (Some(target), Value::Object(fields)) = (
                                    receipt.as_object_mut(),
                                    receipt_fields.to_json(&ctx.delegation_id),
                                ) {
                                    target.extend(fields);
                                }
                                settle!(finalize_delegation(
                                    &ctx,
                                    AF_DELEGATION_STATUS_DONE_VERIFIED,
                                    Finalization {
                                        run_done_event_sha256: Some(run_done_event_sha256),
                                        tamper_verdict_sha256: Some(tamper_verdict_sha256),
                                        seal: Some(receipt_fields.to_seal()),
                                        workflow_evidence: Some((
                                            run_done_line,
                                            scope_exec_output_json,
                                            tamper_verdict_json,
                                        )),
                                    },
                                    receipt,
                                    &final_status,
                                ).await, 'poll, 'verified);
                            }
                            DoneVerdict::Unmet(reason) => {
                                let final_status = PolledAfRunStatus::Failed {
                                    reason: Some(reason.to_string()),
                                    branch: branch.clone(),
                                    worktree: worktree.clone(),
                                };
                                let receipt = merge_origin_into_receipt(
                                    json!({
                                        "afRunId": ctx.af_run_id,
                                        "terminalStatus": "failed",
                                        "runDoneVerified": false,
                                        "reason": reason,
                                        "projectId": ctx.project_id,
                                        "projectName": ctx.project_name,
                                        "branch": branch,
                                        "worktree": worktree,
                                    }),
                                    &ctx.origin,
                                );
                                settle!(finalize_delegation(
                                    &ctx,
                                    AF_DELEGATION_STATUS_FAILED,
                                    Finalization::default(),
                                    receipt,
                                    &final_status,
                                ).await, 'poll);
                            }
                            DoneVerdict::Unobservable(reason) => {
                                consecutive_unobservable =
                                    consecutive_unobservable.saturating_add(1);
                                unobservable_since.get_or_insert_with(Instant::now);
                                last_unobservable_reason = reason;
                            }
                            DoneVerdict::Interrupted => continue,
                        }
                    }
                    PolledAfRunStatus::Aborted {
                        reason,
                        branch,
                        worktree,
                    } => {
                        let resolved_branch = branch.or_else(|| ctx.initial_branch.clone());
                        let resolved_worktree = worktree.or_else(|| ctx.initial_worktree.clone());
                        let final_status = PolledAfRunStatus::Aborted {
                            reason: reason.clone(),
                            branch: resolved_branch.clone(),
                            worktree: resolved_worktree.clone(),
                        };
                        let receipt = merge_origin_into_receipt(
                            json!({
                                "afRunId": ctx.af_run_id,
                                "terminalStatus": "aborted",
                                "projectId": ctx.project_id,
                                "projectName": ctx.project_name,
                                "branch": resolved_branch,
                                "worktree": resolved_worktree,
                                "reason": reason,
                            }),
                            &ctx.origin,
                        );
                        settle!(finalize_delegation(
                            &ctx,
                            AF_DELEGATION_STATUS_CANCELLED,
                            Finalization::default(),
                            receipt,
                            &final_status,
                        ).await, 'poll);
                    }
                    PolledAfRunStatus::Failed {
                        reason,
                        branch,
                        worktree,
                    } => {
                        let resolved_branch = branch.or_else(|| ctx.initial_branch.clone());
                        let resolved_worktree = worktree.or_else(|| ctx.initial_worktree.clone());
                        let final_status = PolledAfRunStatus::Failed {
                            reason: reason.clone(),
                            branch: resolved_branch.clone(),
                            worktree: resolved_worktree.clone(),
                        };
                        let receipt = merge_origin_into_receipt(
                            json!({
                                "afRunId": ctx.af_run_id,
                                "terminalStatus": "failed",
                                "projectId": ctx.project_id,
                                "projectName": ctx.project_name,
                                "branch": resolved_branch,
                                "worktree": resolved_worktree,
                                "reason": reason,
                            }),
                            &ctx.origin,
                        );
                        settle!(finalize_delegation(
                            &ctx,
                            AF_DELEGATION_STATUS_FAILED,
                            Finalization::default(),
                            receipt,
                            &final_status,
                        ).await, 'poll);
                    }
                }
            } else {
                consecutive_unobservable = consecutive_unobservable.saturating_add(1);
                unobservable_since.get_or_insert_with(Instant::now);
                last_unobservable_reason = "af_run_missing";
            }
        } else {
            consecutive_unobservable = consecutive_unobservable.saturating_add(1);
            unobservable_since.get_or_insert_with(Instant::now);
            last_unobservable_reason = "af_status_unavailable";
        }

        if !observed_live_status
            && unobservable_since.is_some_and(|since| since.elapsed() >= max_wait)
            && consecutive_unobservable >= MAX_CONSECUTIVE_UNOBSERVABLE_POLLS
        {
            if matches!(ctx.origin, DelegationOrigin::Workflow { .. }) {
                if last_non_terminal != AF_DELEGATION_STATUS_NEEDS_YOU {
                    last_non_terminal = AF_DELEGATION_STATUS_NEEDS_YOU.to_string();
                    let receipt = merge_origin_into_receipt(
                        json!({
                            "afRunId": ctx.af_run_id,
                            "reason": last_unobservable_reason,
                            "verificationPending": false,
                            "projectId": ctx.project_id,
                            "projectName": ctx.project_name,
                            "branch": ctx.initial_branch,
                            "worktree": ctx.initial_worktree,
                        }),
                        &ctx.origin,
                    );
                    let upd = UpdateAfDelegationStatusInput {
                        delegation_id: ctx.delegation_id.clone(),
                        status: AF_DELEGATION_STATUS_NEEDS_YOU.to_string(),
                        af_run_id: Some(ctx.af_run_id.clone()),
                        run_done_event_sha256: None,
                        tamper_verdict_sha256: None,
                        receipt_json: Some(receipt),
                    };
                    let _ = run_db(&ctx.db, move |d| d.update_af_delegation_status(&upd)).await;
                    sync_db_events_and_notify(&ctx.db, &ctx.realtime).await;
                }
            } else {
                let final_status = PolledAfRunStatus::Failed {
                    reason: Some(last_unobservable_reason.to_string()),
                    branch: ctx.initial_branch.clone(),
                    worktree: ctx.initial_worktree.clone(),
                };
                let receipt = merge_origin_into_receipt(
                    json!({
                        "afRunId": ctx.af_run_id,
                        "terminalStatus": "failed",
                        "reason": last_unobservable_reason,
                        "projectId": ctx.project_id,
                        "projectName": ctx.project_name,
                        "branch": ctx.initial_branch,
                        "worktree": ctx.initial_worktree,
                    }),
                    &ctx.origin,
                );
                settle!(finalize_delegation(
                    &ctx,
                    AF_DELEGATION_STATUS_FAILED,
                    Finalization::default(),
                    receipt,
                    &final_status,
                ).await, 'poll);
            }
        }

        let next_sleep = if last_non_terminal != AF_DELEGATION_STATUS_NEEDS_YOU
            && active_wait_elapsed >= max_wait
        {
            if observed_live_status && !wait_cap_recorded {
                wait_cap_recorded = true;
                let receipt = merge_origin_into_receipt(
                    json!({
                        "afRunId": ctx.af_run_id,
                        "pollWaitExceeded": true,
                        "projectId": ctx.project_id,
                        "projectName": ctx.project_name,
                        "branch": ctx.initial_branch,
                        "worktree": ctx.initial_worktree,
                    }),
                    &ctx.origin,
                );
                let upd = UpdateAfDelegationStatusInput {
                    delegation_id: ctx.delegation_id.clone(),
                    status: last_non_terminal.clone(),
                    af_run_id: Some(ctx.af_run_id.clone()),
                    run_done_event_sha256: None,
                    tamper_verdict_sha256: None,
                    receipt_json: Some(receipt),
                };
                let _ = run_db(&ctx.db, move |d| d.update_af_delegation_status(&upd)).await;
                sync_db_events_and_notify(&ctx.db, &ctx.realtime).await;
            }
            slow_poll_interval
        } else {
            poll_interval
        };
        if sleep_or_shutdown(next_sleep, &mut ctx.shutdown_rx).await {
            return;
        }
    }
}

#[derive(Default)]
struct Finalization {
    run_done_event_sha256: Option<String>,
    tamper_verdict_sha256: Option<String>,
    seal: Option<AfRunSeal>,
    workflow_evidence: Option<(String, String, String)>,
}

enum TamperCondition {
    Passed {
        verdict: af_tamper_verdict::TamperVerdict,
        base_commit: String,
        step_id: String,
    },
    Failed {
        reason: &'static str,
        verdict_sha256: Option<String>,
        violations: Value,
    },
    Interrupted,
    Retry(&'static str),
    Gone,
}

async fn evaluate_tamper_condition(
    ctx: &AfDelegationPollContext,
    head_commit: &str,
    base_oid: Option<&str>,
) -> TamperCondition {
    let failed = |reason: &'static str| TamperCondition::Failed {
        reason,
        verdict_sha256: None,
        violations: Value::Null,
    };
    if poll_interrupted(&ctx.status_read()).await {
        return TamperCondition::Interrupted;
    }
    let did = ctx.delegation_id.clone();
    let record = match run_db(&ctx.db, move |d| d.get_af_delegation(&did)).await {
        Ok(record) => record,
        Err(DbError::NotFound { .. }) => return TamperCondition::Gone,
        Err(_) => return TamperCondition::Retry("delegation_persist_failed"),
    };
    let Some(base_commit) = base_oid.map(ToString::to_string) else {
        return failed("tamper_base_unavailable");
    };
    let diff = match tamper_verdict_gate::commit_diff(&ctx.project_path, &base_commit, head_commit)
        .await
    {
        Ok(diff) => diff,
        Err(GitDiffError::Transient) => return TamperCondition::Retry("tamper_diff_unavailable"),
        Err(GitDiffError::TooLarge) => return failed("tamper_diff_too_large"),
        Err(GitDiffError::Failed | GitDiffError::Malformed) => {
            return failed("tamper_diff_unavailable");
        }
    };
    match tamper_verdict_gate::evaluate_completion_tamper(&diff, &base_commit, head_commit) {
        TamperOutcome::Passed(verdict) => TamperCondition::Passed {
            verdict,
            base_commit,
            step_id: record.step_id,
        },
        TamperOutcome::Rejected {
            reason,
            verdict_sha256,
            violations,
        } => TamperCondition::Failed {
            reason,
            verdict_sha256,
            violations,
        },
    }
}

enum FinalizeOutcome {
    Settled,
    Interrupted,
    Unrecorded,
    Gone,
}

const FINALIZE_DB_ATTEMPTS: u32 = 3;

async fn finalize_delegation(
    ctx: &AfDelegationPollContext,
    db_status: &str,
    finalization: Finalization,
    receipt: Value,
    terminal_status: &PolledAfRunStatus,
) -> FinalizeOutcome {
    if poll_interrupted(&ctx.status_read()).await {
        return FinalizeOutcome::Interrupted;
    }
    let Finalization {
        run_done_event_sha256,
        tamper_verdict_sha256,
        seal,
        workflow_evidence,
    } = finalization;
    let completion = seal.map(|seal| AfDelegationCompletion {
        delegation_id: ctx.delegation_id.clone(),
        receipt_json: receipt.clone(),
        seal,
    });
    let upd = UpdateAfDelegationStatusInput {
        delegation_id: ctx.delegation_id.clone(),
        status: db_status.to_string(),
        af_run_id: Some(ctx.af_run_id.clone()),
        run_done_event_sha256,
        tamper_verdict_sha256,
        receipt_json: Some(receipt),
    };
    let is_workflow = matches!(ctx.origin, DelegationOrigin::Workflow { .. });
    let mut transitioned = None;
    let mut pending_workflow_resume: Option<(String, i64)> = None;
    for attempt in 0..FINALIZE_DB_ATTEMPTS {
        if attempt > 0 && poll_interrupted(&ctx.status_read()).await {
            return FinalizeOutcome::Interrupted;
        }
        if is_workflow
            && let Some(completion_val) = completion.clone()
            && let Some((run_done_line, summary_verify_json, tamper_verdict_json)) =
                workflow_evidence.clone()
        {
            let evidence = WorkflowAfCompletionEvidence {
                completion: completion_val,
                run_done_line,
                summary_verify_json,
                tamper_verdict_json,
            };
            match run_db(&ctx.db, move |d| {
                d.complete_workflow_af_delegation_verified(&evidence)
            })
            .await
            {
                Ok((_, advance)) => {
                    match advance {
                        WorkflowDelegationAdvance::Advanced {
                            workflow_run_id,
                            state_seq,
                        } => {
                            pending_workflow_resume = Some((workflow_run_id, state_seq));
                        }
                        WorkflowDelegationAdvance::Ignored => {
                            close_orphaned_workflow_delegation(
                                &ctx.db,
                                &ctx.realtime,
                                &ctx.delegation_id,
                                Some(&ctx.af_run_id),
                                AF_DELEGATION_STATUS_CANCELLED,
                                &ctx.origin,
                                "workflow_terminal_or_superseded",
                            )
                            .await;
                            return FinalizeOutcome::Settled;
                        }
                        WorkflowDelegationAdvance::NeedsYou => {
                            close_orphaned_workflow_delegation(
                                &ctx.db,
                                &ctx.realtime,
                                &ctx.delegation_id,
                                Some(&ctx.af_run_id),
                                AF_DELEGATION_STATUS_NEEDS_YOU,
                                &ctx.origin,
                                "definition_changed",
                            )
                            .await;
                            return FinalizeOutcome::Settled;
                        }
                        WorkflowDelegationAdvance::Unlinked
                        | WorkflowDelegationAdvance::Succeeded
                        | WorkflowDelegationAdvance::Failed => {}
                    }
                    transitioned = Some(true);
                    break;
                }
                Err(DbError::NotFound { .. }) => return FinalizeOutcome::Gone,
                Err(DbError::Conflict {
                    code: "workflow_needs_you",
                    ..
                }) => {
                    close_orphaned_workflow_delegation(
                        &ctx.db,
                        &ctx.realtime,
                        &ctx.delegation_id,
                        Some(&ctx.af_run_id),
                        AF_DELEGATION_STATUS_NEEDS_YOU,
                        &ctx.origin,
                        "workflow_needs_you",
                    )
                    .await;
                    return FinalizeOutcome::Settled;
                }
                Err(_) => {}
            }
        } else {
            let result = match completion.clone() {
                Some(completion) => {
                    run_db(&ctx.db, move |d| {
                        d.complete_af_delegation_verified(&completion)
                    })
                    .await
                }
                None => {
                    let upd = upd.clone();
                    run_db(&ctx.db, move |d| d.update_af_delegation_status(&upd)).await
                }
            };
            match result {
                Ok((_, changed)) => {
                    transitioned = Some(changed);
                    break;
                }
                Err(DbError::NotFound { .. }) => return FinalizeOutcome::Gone,
                Err(_) => {}
            }
        }
        if attempt + 1 < FINALIZE_DB_ATTEMPTS {
            tokio::time::sleep(Duration::from_millis(100 * u64::from(attempt + 1))).await;
        }
    }
    match transitioned {
        None => return FinalizeOutcome::Unrecorded,
        Some(false) => return FinalizeOutcome::Settled,
        Some(true) => {}
    }

    if !is_workflow {
        let summary_text =
            redact_sensitive_text_untruncated(&format_korean_delegation_completion_summary(
                &ctx.af_run_id,
                &ctx.project_name,
                terminal_status,
            ));
        match &ctx.origin {
            DelegationOrigin::Room { room_id, .. } => {
                let rid = room_id.clone();
                let text = summary_text.clone();
                let _ = run_db(&ctx.db, move |d| {
                    d.append_p4_room_notice_message(&rid, &text, Some("af-core"))
                })
                .await;
            }
            DelegationOrigin::Bot {
                bot_id,
                conversation_id,
            } => {
                let bid = bot_id.clone();
                let cid = conversation_id.clone();
                let text = summary_text.clone();
                let af_run = ctx.af_run_id.clone();
                let pid = ctx.project_id.clone();
                let _ = run_db(&ctx.db, move |d| {
                    d.append_bot_chat_notice_message(
                        &bid,
                        cid.as_deref(),
                        &text,
                        Some(&af_run),
                        Some(&pid),
                    )
                })
                .await;
            }
            DelegationOrigin::Workflow { .. } => {}
        }
    }
    sync_db_events_and_notify(&ctx.db, &ctx.realtime).await;
    if let Some((workflow_run_id, state_seq)) = pending_workflow_resume {
        resume_workflow_after_verified_delegation_safe(
            &ctx.db,
            &ctx.realtime,
            &workflow_run_id,
            state_seq,
        )
        .await;
    }
    FinalizeOutcome::Settled
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stop_block_cause_keeps_korean_estop_wording_and_hides_db_errors() {
        use crate::policy_shadow::StopEnforceError;
        use af_protocol::policy::PolicyDenyReason;
        let estop = StopEnforceError::Denied(PolicyDenyReason::EstopActive);
        assert_eq!(
            format!(
                "{} 코딩 위임을 시작할 수 없습니다.",
                stop_block_cause(&estop, "긴급 중지(E-STOP)가 활성화되어")
            ),
            "긴급 중지(E-STOP)가 활성화되어 코딩 위임을 시작할 수 없습니다."
        );
        assert_eq!(
            stop_block_cause(&estop, "긴급 중지(E-STOP) 상태 또는 이력 때문에"),
            "긴급 중지(E-STOP) 상태 또는 이력 때문에"
        );
        let boot = StopEnforceError::Denied(PolicyDenyReason::HostBootHold);
        assert_eq!(
            stop_block_cause(&boot, "긴급 중지(E-STOP)가 활성화되어"),
            "호스트가 부팅 보류(boot-hold) 상태라"
        );
        let unavailable = StopEnforceError::StateUnavailable(af_desk_db::DbError::Io(
            std::io::Error::other("sqlite error: disk I/O error at /private/agentflow.db"),
        ));
        let cause = stop_block_cause(&unavailable, "긴급 중지(E-STOP)가 활성화되어");
        assert_eq!(cause, "정지 상태를 확인하지 못해");
        assert!(!cause.contains("agentflow.db"));
    }

    fn matches_core_origin_grammar(origin: &str) -> bool {
        let Some((prefix, rest)) = origin.split_once(':') else {
            return false;
        };
        !prefix.is_empty()
            && prefix.bytes().all(|b| b.is_ascii_lowercase())
            && (1..=64).contains(&rest.len())
            && rest
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
    }

    #[test]
    fn delegation_origin_is_bot_step_id_in_core_grammar_and_unique_per_request() {
        let step = new_delegation_step_id();
        let origin = delegation_core_origin(&step);
        assert!(matches_core_origin_grammar(&origin), "{origin}");
        assert!(matches_core_origin_grammar(&format!("x:{step}")), "{step}");
        assert_eq!(origin.strip_prefix("bot:"), Some(step.as_str()));
        assert_ne!(origin, delegation_core_origin(&new_delegation_step_id()));
    }

    fn legacy_record(run_id: &str, origin: &str) -> af_desk_db::AfDelegationRecord {
        af_desk_db::AfDelegationRecord {
            delegation_id: "d1".to_string(),
            request_id: "r1".to_string(),
            bot_id: "bot-real".to_string(),
            run_id: run_id.to_string(),
            step_id: "s1".to_string(),
            repo_id: "p1".to_string(),
            task_sha256: String::new(),
            repeat_failed_task_key: String::new(),
            taint: 0,
            af_run_id: None,
            status: "RUNNING".to_string(),
            observed_at: None,
            run_done_event_sha256: None,
            tamper_verdict_sha256: None,
            receipt_json: Some(json!({ "origin": origin })),
        }
    }

    #[test]
    fn reconstruct_origin_treats_core_step_origin_as_step_not_bot() {
        let step_origin = delegation_core_origin(&new_delegation_step_id());
        match reconstruct_delegation_origin(&legacy_record("room:room-9:card-9", &step_origin)) {
            DelegationOrigin::Room { room_id, .. } => assert_eq!(room_id, "room-9"),
            other => panic!("expected room from run key, got {other:?}"),
        }
        match reconstruct_delegation_origin(&legacy_record("bot:bot-real:req", &step_origin)) {
            DelegationOrigin::Bot { bot_id, .. } => assert_eq!(bot_id, "bot-real"),
            other => panic!("expected record bot, got {other:?}"),
        }
        match reconstruct_delegation_origin(&legacy_record("bot:x:req", "bot:legacy-bot:conv:c1")) {
            DelegationOrigin::Bot {
                bot_id,
                conversation_id,
            } => {
                assert_eq!(bot_id, "legacy-bot");
                assert_eq!(conversation_id.as_deref(), Some("c1"));
            }
            other => panic!("expected legacy bot, got {other:?}"),
        }
    }

    #[test]
    fn parse_af_start_output_handles_ndjson_and_branch_worktree() {
        let out = concat!(
            "{\"requested\":\"req-1\",\"origin\":\"room:r1\",\"run\":\"af-run-77\"}\n",
            "{\"run\":\"af-run-77\",\"branch\":\"af/af-run-77\",\"worktree\":\"/tmp/wt-77\"}\n"
        );
        let parsed = parse_af_start_output(out).expect("parsed start output");
        assert_eq!(parsed.af_run_id, "af-run-77");
        assert_eq!(parsed.branch.as_deref(), Some("af/af-run-77"));
        assert_eq!(parsed.worktree.as_deref(), Some("/tmp/wt-77"));
    }

    #[test]
    fn parse_af_status_board_only_marks_done_when_desired_is_done() {
        let live_json = board_json(
            "repo-1",
            json!({
                "run": "af-run-1",
                "desired": "live",
                "card_state": "DONE",
                "waiting_on": "none"
            }),
        );
        assert_eq!(
            parse_af_status_board_for_run(&live_json, "af-run-1", "req-1", "repo-1"),
            Some(PolledAfRunStatus::Running)
        );

        let done_json = board_json(
            "repo-1",
            json!({
                "run": "af-run-1",
                "desired": "done",
                "branch": "af/af-run-1",
                "worktree": "/tmp/wt-1"
            }),
        );
        assert_eq!(
            parse_af_status_board_for_run(&done_json, "af-run-1", "req-1", "repo-1"),
            Some(PolledAfRunStatus::Done {
                branch: Some("af/af-run-1".to_string()),
                worktree: Some("/tmp/wt-1".to_string()),
                summary_sha: None,
            })
        );

        let refused_req_json = json!({
            "schema": "af-board/1",
            "project": { "id": "repo-1" },
            "runs": [],
            "requests": [{
                "request_id": "req-1",
                "run": "af-run-1",
                "state": "cancelled",
                "cause": "refused:dirty_leader"
            }]
        })
        .to_string();
        assert_eq!(
            parse_af_status_board_for_run(&refused_req_json, "af-run-1", "req-1", "repo-1"),
            Some(PolledAfRunStatus::Failed {
                reason: Some("refused:dirty_leader".to_string()),
                branch: None,
                worktree: None,
            })
        );

        let aborted_json = board_json(
            "repo-1",
            json!({
                "run": "af-run-1",
                "desired": "aborted",
                "reason": "user_abort"
            }),
        );
        assert_eq!(
            parse_af_status_board_for_run(&aborted_json, "af-run-1", "req-1", "repo-1"),
            Some(PolledAfRunStatus::Aborted {
                reason: Some("user_abort".to_string()),
                branch: None,
                worktree: None,
            })
        );
    }

    #[test]
    fn korean_completion_summary_includes_run_id_project_branch_and_worktree() {
        let msg = format_korean_delegation_completion_summary(
            "af-run-99",
            "demo-repo",
            &PolledAfRunStatus::Done {
                branch: Some("af/af-run-99".to_string()),
                worktree: Some("/tmp/wt-99".to_string()),
                summary_sha: Some("abcdef1234567890".to_string()),
            },
        );
        assert!(msg.contains("run.done"));
        assert!(msg.contains("af-run-99"));
        assert!(msg.contains("demo-repo"));
        assert!(msg.contains("af/af-run-99"));
        assert!(msg.contains("/tmp/wt-99"));
        assert!(msg.contains("abcdef123456"));
    }

    fn board_json(project_id: &str, run: Value) -> String {
        json!({
            "schema": "af-board/1",
            "project": { "id": project_id, "registered": true },
            "runs": [run]
        })
        .to_string()
    }

    #[test]
    fn board_status_is_only_trusted_for_the_requested_project() {
        let run = json!({ "run": "af-run-1", "desired": "done" });
        assert!(matches!(
            parse_af_status_board_for_run(
                &board_json("repo-1", run.clone()),
                "af-run-1",
                "req-1",
                "repo-1"
            ),
            Some(PolledAfRunStatus::Done { .. })
        ));
        assert_eq!(
            parse_af_status_board_for_run(
                &board_json("repo-2", run.clone()),
                "af-run-1",
                "req-1",
                "repo-1"
            ),
            None
        );
        let without_project = json!({ "schema": "af-board/1", "runs": [run] }).to_string();
        assert_eq!(
            parse_af_status_board_for_run(&without_project, "af-run-1", "req-1", "repo-1"),
            None
        );
    }

    #[test]
    fn board_status_requires_the_run_id_to_match() {
        let other = json!({ "run": "af-run-other", "desired": "done" });
        assert_eq!(
            parse_af_status_board_for_run(
                &board_json("repo-1", other),
                "af-run-1",
                "req-1",
                "repo-1"
            ),
            None
        );
        let anonymous = json!({ "desired": "done" });
        assert_eq!(
            parse_af_status_board_for_run(
                &board_json("repo-1", anonymous),
                "af-run-1",
                "req-1",
                "repo-1"
            ),
            None
        );
    }

    #[test]
    fn board_status_compares_run_and_desired_exactly_on_the_first_run() {
        let padded = json!({ "run": " af-run-1 ", "desired": "done" });
        assert_eq!(
            parse_af_status_board_for_run(
                &board_json("repo-1", padded),
                "af-run-1",
                "req-1",
                "repo-1"
            ),
            None
        );
        let upper = json!({ "run": "af-run-1", "desired": "DONE" });
        assert_eq!(
            parse_af_status_board_for_run(
                &board_json("repo-1", upper),
                "af-run-1",
                "req-1",
                "repo-1"
            ),
            Some(PolledAfRunStatus::Running)
        );
        let second = json!({
            "schema": "af-board/1",
            "project": { "id": "repo-1" },
            "runs": [
                { "run": "af-run-other", "desired": "live" },
                { "run": "af-run-1", "desired": "done" }
            ]
        })
        .to_string();
        assert_eq!(
            parse_af_status_board_for_run(&second, "af-run-1", "req-1", "repo-1"),
            None
        );
        let perm = json!({
            "run": "af-run-1",
            "desired": "live",
            "waiting_on": "none",
            "provider_block": {
                "category": "auth",
                "exhausted": true,
                "retry_at": null,
                "error_seq": 42
            }
        });
        assert_eq!(
            parse_af_status_board_for_run(
                &board_json("repo-1", perm),
                "af-run-1",
                "req-1",
                "repo-1"
            ),
            Some(PolledAfRunStatus::NeedsYou)
        );
        let temp = json!({
            "run": "af-run-1",
            "desired": "live",
            "waiting_on": "none",
            "provider_block": {
                "category": "rate_limit",
                "exhausted": false,
                "retry_at": 1234,
                "error_seq": 43
            }
        });
        assert_eq!(
            parse_af_status_board_for_run(
                &board_json("repo-1", temp),
                "af-run-1",
                "req-1",
                "repo-1"
            ),
            Some(PolledAfRunStatus::Running)
        );
    }

    #[test]
    fn summary_conditions_need_a_lowercase_head_sha_and_a_verify_array() {
        let sha = "0123456789abcdef0123456789abcdef01234567";
        let ok = json!({ "summary": { "sha": sha, "verify": [] } }).to_string();
        assert_eq!(parse_af_summary_conditions(&ok).as_deref(), Some(sha));
        let no_verify = json!({ "summary": { "sha": sha } }).to_string();
        assert_eq!(parse_af_summary_conditions(&no_verify), None);
        let verify_not_array = json!({ "summary": { "sha": sha, "verify": {} } }).to_string();
        assert_eq!(parse_af_summary_conditions(&verify_not_array), None);
        let no_sha = json!({ "summary": { "verify": [] } }).to_string();
        assert_eq!(parse_af_summary_conditions(&no_sha), None);
        let upper = json!({ "summary": { "sha": sha.to_uppercase(), "verify": [] } }).to_string();
        assert_eq!(parse_af_summary_conditions(&upper), None);
        let short = json!({ "summary": { "sha": "abc123", "verify": [] } }).to_string();
        assert_eq!(parse_af_summary_conditions(&short), None);
    }

    const REAL_RUN_ID: &str = "0192f3a4-5b6c-7000-8000-000000000001";
    const REAL_REVIEW_LINE: &str = r#"{"schema":"af-events/1","trace_id":"0192f3a45b6c70008000000000000001","span_id":"bf31c492df405b0c","parent_span_id":null,"name":"evidence.review","time":"2026-12-01T00:00:05Z","attributes":{"agent_flow.run_id":"0192f3a4-5b6c-7000-8000-000000000001","agent_flow.seq":5,"agent_flow.record.hash":"4cd9e3810f88b9cf3f0f314fba15efe94d906bf314fb19f71b68299a3d7bd5fb","agent_flow.actor.kind":"reviewer","agent_flow.span.kind":"run"}}"#;
    const UNSORTED_DONE_LINE: &str = r#"{"schema":"af-events/1","trace_id":"0192f3a45b6c70008000000000000001","span_id":"bf31c492df405b0c","parent_span_id":null,"name":"run.done","time":"2026-12-01T00:00:06Z","attributes":{"agent_flow.run_id":"0192f3a4-5b6c-7000-8000-000000000001","agent_flow.seq":6,"agent_flow.record.hash":"ad2898a21d861217333ec21ef4e8c074a281534d0f83ee3d8ff7e45ece0ae65b","agent_flow.actor.kind":"controller","agent_flow.span.kind":"run"}}"#;

    const SORTED_DONE_LINE: &str = r#"{"attributes":{"agent_flow.actor.kind":"controller","agent_flow.record.hash":"ad2898a21d861217333ec21ef4e8c074a281534d0f83ee3d8ff7e45ece0ae65b","agent_flow.run_id":"0192f3a4-5b6c-7000-8000-000000000001","agent_flow.seq":6,"agent_flow.span.kind":"run"},"name":"run.done","parent_span_id":null,"schema":"af-events/1","span_id":"bf31c492df405b0c","time":"2026-12-01T00:00:06Z","trace_id":"0192f3a45b6c70008000000000000001"}"#;

    #[test]
    fn run_done_line_with_keys_sorted_as_real_af_emits_them_is_found_and_hashed_raw() {
        let stdout = format!("{SORTED_DONE_LINE}\n");
        let line = extract_run_done_line(&stdout, REAL_RUN_ID).expect("sorted run.done line");
        assert_eq!(line, SORTED_DONE_LINE);
        assert_eq!(
            run_done_line_sha256(line),
            format!("{:x}", Sha256::digest(SORTED_DONE_LINE.as_bytes()))
        );
    }

    #[test]
    fn run_done_hash_covers_the_raw_line_not_a_reserialization() {
        let stdout = format!("{REAL_REVIEW_LINE}\n{UNSORTED_DONE_LINE}\n");
        let line = extract_run_done_line(&stdout, REAL_RUN_ID).expect("run.done line");
        assert_eq!(line, UNSORTED_DONE_LINE);
        let raw_hash = run_done_line_sha256(line);
        let reserialized =
            serde_json::to_string(&serde_json::from_str::<Value>(line).expect("parse run.done"))
                .expect("serialize run.done");
        assert_ne!(reserialized, UNSORTED_DONE_LINE);
        assert_ne!(raw_hash, run_done_line_sha256(&reserialized));
        let expected = format!("{:x}", Sha256::digest(UNSORTED_DONE_LINE.as_bytes()));
        assert_eq!(raw_hash, expected);
    }

    #[test]
    fn run_done_line_is_found_only_by_schema_name_and_run_id() {
        assert_eq!(extract_run_done_line("", REAL_RUN_ID), None);
        let ledger_shape = r#"{"type":"run.done","seq":9,"payload":{}}"#;
        let other_schema = UNSORTED_DONE_LINE.replace("af-events/1", "af-events/2");
        let other_run =
            UNSORTED_DONE_LINE.replace(REAL_RUN_ID, "0192f3a4-5b6c-7000-8000-000000000002");
        let stdout =
            format!("{REAL_REVIEW_LINE}\nnot json\n{ledger_shape}\n{other_schema}\n{other_run}\n");
        assert_eq!(extract_run_done_line(&stdout, REAL_RUN_ID), None);
    }

    #[test]
    fn run_done_line_hash_ignores_the_line_terminator_style() {
        let lf = format!("{REAL_REVIEW_LINE}\n{UNSORTED_DONE_LINE}\n");
        let crlf = format!("{REAL_REVIEW_LINE}\r\n{UNSORTED_DONE_LINE}\r\n");
        let from_lf = extract_run_done_line(&lf, REAL_RUN_ID).expect("lf line");
        let from_crlf = extract_run_done_line(&crlf, REAL_RUN_ID).expect("crlf line");
        assert_eq!(
            run_done_line_sha256(from_lf),
            run_done_line_sha256(from_crlf)
        );
    }

    #[test]
    fn watch_resume_cursor_is_read_from_stderr() {
        assert_eq!(
            parse_resume_after_seq(
                "status --watch: max events reached at seq 1000 — resume with --after-seq 1000\n"
            ),
            Some(1000)
        );
        assert_eq!(parse_resume_after_seq("boom"), None);
        assert_eq!(parse_resume_after_seq("--after-seq x"), None);
        assert_eq!(parse_resume_after_seq("resume --after-seq1000"), None);
        assert_eq!(parse_resume_after_seq("--after-seq 1000abc"), None);
        assert_eq!(parse_resume_after_seq("--after-seq1000 7"), None);
    }

    #[test]
    fn parse_af_summary_rejects_duplicate_nested_keys_and_identity_mismatch() {
        let sha = "0123456789abcdef0123456789abcdef01234567";
        let dup_nested =
            format!(r#"{{"summary":{{"sha":"{sha}","verify":[],"verify":{{"bad":true}}}}}}"#);
        assert!(parse_af_summary(&dup_nested, Some("repo-1"), Some("af-1")).is_none());
        let dup_top = format!(
            r#"{{"project":"repo-other","project":"repo-1","summary":{{"sha":"{sha}","verify":[]}}}}"#
        );
        assert!(parse_af_summary(&dup_top, Some("repo-1"), Some("af-1")).is_none());
        let wrong_project = json!({
            "project": "repo-other",
            "run": "af-1",
            "summary": { "sha": sha, "verify": [] }
        })
        .to_string();
        assert!(parse_af_summary(&wrong_project, Some("repo-1"), Some("af-1")).is_none());
        let wrong_run = json!({
            "project": "repo-1",
            "run": "af-other",
            "summary": { "sha": sha, "verify": [] }
        })
        .to_string();
        assert!(parse_af_summary(&wrong_run, Some("repo-1"), Some("af-1")).is_none());
        let matching = json!({
            "project": { "id": "repo-1" },
            "run": "af-1",
            "summary": { "sha": sha, "verify": [] }
        })
        .to_string();
        assert_eq!(
            parse_af_summary(&matching, Some("repo-1"), Some("af-1"))
                .map(|s| s.sha)
                .as_deref(),
            Some(sha)
        );
    }

    #[test]
    fn parse_board_run_id_matches_request_and_origin_strictly() {
        let board = json!({
            "schema": "af-board/1",
            "project": { "id": "repo-1" },
            "runs": [
                {
                    "run": "af-run-found",
                    "request_id": "req-1",
                    "origin": "bot:step-1"
                }
            ]
        })
        .to_string();
        assert_eq!(
            parse_board_run_id_for_request_or_origin(&board, "repo-1", "req-1", "bot:step-1")
                .as_deref(),
            Some("af-run-found")
        );
        assert_eq!(
            parse_board_run_id_for_request_or_origin(&board, "repo-other", "req-1", "bot:step-1"),
            None
        );
        assert_eq!(
            parse_board_run_id_for_request_or_origin(&board, "repo-1", "req-1", "bot:other"),
            None
        );
        assert_eq!(
            parse_board_run_id_for_request_or_origin(&board, "repo-1", "req-other", "bot:step-1"),
            None
        );
    }

    #[test]
    fn workflow_step_executable_keeps_ai_and_review_open_and_gates_delegate_af() {
        assert!(workflow_step_executable("ask_owner", false));
        assert!(workflow_step_executable("delegate_af", true));
        assert!(!workflow_step_executable("delegate_af", false));
        assert!(workflow_step_executable("ai", true));
        assert!(workflow_step_executable("review", true));
    }

    #[test]
    fn reconstruct_origin_restores_workflow_origin() {
        let mut rec = legacy_record("wf:wfr-1:af_delegate_1", "bot:af_delegate_1");
        rec.receipt_json = Some(json!({
            "originKind": "workflow",
            "originBotId": "bot-wf",
            "originWorkflowRunId": "wfr-1",
            "originHandoffId": "hoff-1",
            "origin": "bot:af_delegate_1"
        }));
        match reconstruct_delegation_origin(&rec) {
            DelegationOrigin::Workflow {
                bot_id,
                workflow_run_id,
                handoff_id,
            } => {
                assert_eq!(bot_id, "bot-wf");
                assert_eq!(workflow_run_id, "wfr-1");
                assert_eq!(handoff_id, "hoff-1");
            }
            other => panic!("expected workflow origin, got {other:?}"),
        }
    }

    struct TempDelegationDb {
        root: PathBuf,
        db: Arc<DeskDb>,
    }

    impl Drop for TempDelegationDb {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.root);
        }
    }

    impl TempDelegationDb {
        fn open(label: &str) -> Self {
            let root = std::env::temp_dir().join(format!("af-delegation-{label}-{}", new_uuid()));
            std::fs::create_dir_all(&root).expect("create temp delegation db dir");
            let db = Arc::new(
                DeskDb::open(
                    &root.join("agentflow.db"),
                    Some(&af_desk_db::test_support::migrations_dir()),
                )
                .expect("open delegation test db"),
            );
            Self { root, db }
        }
    }

    #[tokio::test]
    async fn resolve_delegation_autonomy_preset_room_card_none_picks_member_and_guards_boundaries()
    {
        let fx = TempDelegationDb::open("room-card-none");
        for (bot_id, slug, level) in [
            ("bot-low", "room-low", 1),
            ("bot-high", "room-high", 3),
            ("bot-archived", "room-archived", 3),
            ("bot-outsider", "room-outsider", 3),
        ] {
            fx.db
                .create_bot(&json!({
                    "botId": bot_id,
                    "slug": slug,
                    "displayName": slug,
                    "role": "coding",
                    "autonomyLevel": level
                }))
                .expect("create bot");
        }
        fx.db
            .create_or_upsert_p4_room(&json!({
                "roomId": "room-multi",
                "name": "Multi Autonomy Room",
                "mode": "coordinator",
                "coordinatorBotId": "bot-low",
                "members": ["bot-low", "bot-high", "bot-archived"],
                "autoRun": false
            }))
            .expect("create room");
        fx.db.archive_bot("bot-archived").expect("archive bot");

        let card_low = fx
            .db
            .create_p4_room_action_proposal_card(
                "room-multi",
                None,
                Some("bot-low"),
                &af_desk_db::rooms::RoomActionProposalInsert {
                    reason: "Low-autonomy proposal".to_string(),
                    prompt: Some("Implement fix".to_string()),
                    options_json: "[]".to_string(),
                    evidence_json: None,
                    expires_at: None,
                },
            )
            .expect("create card_low");
        let card_low_id = card_low["cardId"]
            .as_str()
            .expect("card_low id")
            .to_string();

        let card_no_author = fx
            .db
            .create_p4_room_action_proposal_card(
                "room-multi",
                None,
                None,
                &af_desk_db::rooms::RoomActionProposalInsert {
                    reason: "Coordinator fallback proposal".to_string(),
                    prompt: Some("Implement fix".to_string()),
                    options_json: "[]".to_string(),
                    evidence_json: None,
                    expires_at: None,
                },
            )
            .expect("create card_no_author");
        let card_no_author_id = card_no_author["cardId"]
            .as_str()
            .expect("card_no_author id")
            .to_string();

        let low_member = resolve_delegation_autonomy_preset(
            &fx.db,
            &DelegationOrigin::Room {
                room_id: "room-multi".to_string(),
                card_id: None,
                bot_id: "bot-low".to_string(),
            },
            false,
        )
        .await;
        assert_eq!(low_member, WorkerAutonomyPreset::Interactive);

        let high_member = resolve_delegation_autonomy_preset(
            &fx.db,
            &DelegationOrigin::Room {
                room_id: "room-multi".to_string(),
                card_id: None,
                bot_id: "bot-high".to_string(),
            },
            false,
        )
        .await;
        assert_eq!(high_member, WorkerAutonomyPreset::WorkspaceAuto);

        let outsider = resolve_delegation_autonomy_preset(
            &fx.db,
            &DelegationOrigin::Room {
                room_id: "room-multi".to_string(),
                card_id: None,
                bot_id: "bot-outsider".to_string(),
            },
            false,
        )
        .await;
        assert_eq!(outsider, WorkerAutonomyPreset::Interactive);

        let archived_member = resolve_delegation_autonomy_preset(
            &fx.db,
            &DelegationOrigin::Room {
                room_id: "room-multi".to_string(),
                card_id: None,
                bot_id: "bot-archived".to_string(),
            },
            false,
        )
        .await;
        assert_eq!(archived_member, WorkerAutonomyPreset::Interactive);

        let tainted_high = resolve_delegation_autonomy_preset(
            &fx.db,
            &DelegationOrigin::Room {
                room_id: "room-multi".to_string(),
                card_id: None,
                bot_id: "bot-high".to_string(),
            },
            true,
        )
        .await;
        assert_eq!(tainted_high, WorkerAutonomyPreset::Interactive);

        let card_low_with_high_req = resolve_delegation_autonomy_preset(
            &fx.db,
            &DelegationOrigin::Room {
                room_id: "room-multi".to_string(),
                card_id: Some(card_low_id),
                bot_id: "bot-high".to_string(),
            },
            false,
        )
        .await;
        assert_eq!(card_low_with_high_req, WorkerAutonomyPreset::Interactive);

        let card_coord_fallback = resolve_delegation_autonomy_preset(
            &fx.db,
            &DelegationOrigin::Room {
                room_id: "room-multi".to_string(),
                card_id: Some(card_no_author_id),
                bot_id: "bot-high".to_string(),
            },
            false,
        )
        .await;
        assert_eq!(card_coord_fallback, WorkerAutonomyPreset::Interactive);
    }

    fn resume_run_state(db: &DeskDb) -> (String, i64) {
        db.with_conn(|conn| {
            Ok(conn.query_row(
                "SELECT status, state_seq FROM workflow_runs WHERE workflow_run_id = 'wfr-resume'",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )?)
        })
        .expect("read workflow run")
    }

    #[tokio::test]
    async fn resume_failure_keeps_the_run_status_when_its_event_cannot_be_written() {
        let fx = TempDelegationDb::open("resume-event-failure");
        fx.db
            .create_bot(&json!({
                "botId": "bot-resume",
                "slug": "bot-resume",
                "displayName": "bot-resume",
                "role": "coding",
                "autonomyLevel": 1
            }))
            .expect("create bot");
        fx.db
            .with_conn(|conn| {
                conn.execute_batch(
                    "INSERT INTO workflow_runs (workflow_run_id, workflow_id, definition_sha256,
                         bot_id, status, step_count, state_seq, state_json, state_sha256,
                         created_at, updated_at)
                     VALUES ('wfr-resume', 'wf-resume', 'sha', 'bot-resume', 'RUNNING', 1, 1,
                         '{}', 'sha', 0, 0);
                     CREATE TRIGGER reject_needs_you_event BEFORE INSERT ON events
                     WHEN NEW.type = 'workflow.run.needs_you'
                     BEGIN SELECT RAISE(ABORT, 'reject needs_you event'); END;",
                )?;
                Ok(())
            })
            .expect("seed running workflow");
        let realtime = Arc::new(Batch4State::default());

        mark_workflow_run_needs_you_on_resume_failure(
            &fx.db,
            &realtime,
            "wfr-resume",
            1,
            "workflow_state_conflict",
        )
        .await;
        assert_eq!(resume_run_state(&fx.db), ("RUNNING".to_string(), 1));

        fx.db
            .with_conn(|conn| {
                conn.execute_batch("DROP TRIGGER reject_needs_you_event;")?;
                Ok(())
            })
            .expect("drop trigger");
        mark_workflow_run_needs_you_on_resume_failure(
            &fx.db,
            &realtime,
            "wfr-resume",
            1,
            "workflow_state_conflict",
        )
        .await;
        assert_eq!(resume_run_state(&fx.db), ("NEEDS_YOU".to_string(), 2));
    }

    #[tokio::test]
    async fn cancelled_race_marks_abort_pending_and_propagates_mark_db_error() {
        let fx = TempDelegationDb::open("cancel-race-mark-err");
        let repo = fx.root.join("repo");
        std::fs::create_dir_all(&repo).expect("repo dir");
        fx.db
            .create_bot(&json!({
                "botId": "bot-race",
                "slug": "bot-race",
                "displayName": "bot-race",
                "role": "coding",
                "autonomyLevel": 1
            }))
            .expect("create bot");
        let (project, _) = fx
            .db
            .create_project(&json!({
                "id": "proj-race",
                "name": "Race Proj",
                "path": repo.display().to_string()
            }))
            .expect("create project");
        let rec = fx
            .db
            .create_af_delegation(&CreateAfDelegationInput {
                delegation_id: Some("del-race-1".to_string()),
                request_id: "req-race-1".to_string(),
                bot_id: "bot-race".to_string(),
                run_id: "run-race-1".to_string(),
                step_id: "step-race-1".to_string(),
                repo_id: project.id.clone(),
                task: "race task 1".to_string(),
                taint: false,
                af_run_id: None,
                status: AF_DELEGATION_STATUS_PENDING.to_string(),
                receipt_json: None,
            })
            .expect("create delegation");
        fx.db
            .update_af_delegation_status(&UpdateAfDelegationStatusInput {
                delegation_id: rec.delegation_id.clone(),
                status: AF_DELEGATION_STATUS_CANCELLED.to_string(),
                af_run_id: None,
                run_done_event_sha256: None,
                tamper_verdict_sha256: None,
                receipt_json: Some(json!({ "terminalStatus": "cancelled" })),
            })
            .expect("cancel delegation before af_run_id");

        let realtime = Arc::new(Batch4State::default());
        abort_af_delegation_best_effort(
            &fx.db,
            &realtime,
            &fx.root,
            &repo,
            &rec.delegation_id,
            "af-run-late-race",
            "workflow_cancelled",
        )
        .await
        .expect("abort_af_delegation_best_effort succeeds on normal cancel race");
        let after_race = fx
            .db
            .get_af_delegation(&rec.delegation_id)
            .expect("get delegation after race");
        assert_eq!(after_race.status, AF_DELEGATION_STATUS_CANCELLED);
        assert_eq!(after_race.af_run_id.as_deref(), Some("af-run-late-race"));
        let race_abort = after_race
            .receipt_json
            .as_ref()
            .and_then(|v| v.get("afAbort"))
            .and_then(Value::as_str);
        assert!(
            matches!(race_abort, Some("ok" | "failed")),
            "expected af abort attempt to be recorded even when already CANCELLED: {after_race:?}"
        );

        let rec2 = fx
            .db
            .create_af_delegation(&CreateAfDelegationInput {
                delegation_id: Some("del-race-2".to_string()),
                request_id: "req-race-2".to_string(),
                bot_id: "bot-race".to_string(),
                run_id: "run-race-2".to_string(),
                step_id: "step-race-2".to_string(),
                repo_id: project.id.clone(),
                task: "race task 2".to_string(),
                taint: false,
                af_run_id: None,
                status: AF_DELEGATION_STATUS_PENDING.to_string(),
                receipt_json: None,
            })
            .expect("create delegation 2");
        fx.db
            .update_af_delegation_status(&UpdateAfDelegationStatusInput {
                delegation_id: rec2.delegation_id.clone(),
                status: AF_DELEGATION_STATUS_CANCELLED.to_string(),
                af_run_id: None,
                run_done_event_sha256: None,
                tamper_verdict_sha256: None,
                receipt_json: Some(json!({ "terminalStatus": "cancelled" })),
            })
            .expect("cancel delegation 2");
        fx.db
            .with_conn(|conn| {
                conn.execute_batch(
                    "CREATE TRIGGER reject_abort_pending BEFORE UPDATE ON af_delegations
                     WHEN NEW.delegation_id = 'del-race-2' AND NEW.af_run_id IS NOT NULL
                     BEGIN SELECT RAISE(ABORT, 'abort pending write failed'); END;",
                )?;
                Ok(())
            })
            .expect("install abort trigger");

        let err = abort_af_delegation_best_effort(
            &fx.db,
            &realtime,
            &fx.root,
            &repo,
            &rec2.delegation_id,
            "af-run-db-err",
            "workflow_cancelled",
        )
        .await
        .expect_err("DB error in mark_cancelled_af_delegation_abort_pending must propagate through abort_af_delegation_best_effort");
        assert!(
            err.to_string().contains("abort pending write failed"),
            "{err}"
        );
    }

    #[test]
    fn project_mode_delegation_scope_enforcement() {
        let dir = std::env::temp_dir().join(format!(
            "af-delegation-project-mode-{}",
            af_desk_db::write::new_uuid()
        ));
        let coding_dir = dir.join("coding");
        let general_dir = dir.join("general");
        let mixed_dir = dir.join("mixed");
        let outside_dir = dir.join("outside");
        std::fs::create_dir_all(&coding_dir).expect("mkdir coding");
        std::fs::create_dir_all(&general_dir).expect("mkdir general");
        std::fs::create_dir_all(mixed_dir.join("src")).expect("mkdir mixed src");
        std::fs::create_dir_all(mixed_dir.join("docs")).expect("mkdir mixed docs");
        std::fs::create_dir_all(&outside_dir).expect("mkdir outside");
        std::fs::write(mixed_dir.join("src/lib.rs"), "pub fn ok() {}\n").expect("write lib");
        std::fs::write(mixed_dir.join("docs/spec.md"), "spec\n").expect("write spec");
        #[cfg(unix)]
        std::os::unix::fs::symlink(&outside_dir, mixed_dir.join("src/escape")).expect("symlink");

        let db = DeskDb::open_in_memory(Some(&af_desk_db::test_support::migrations_dir()))
            .expect("open db");
        let (coding_proj, _) = db
            .create_project(&json!({
                "id": "proj-coding",
                "name": "Coding",
                "path": coding_dir,
                "projectMode": "coding"
            }))
            .expect("create coding");
        let (general_proj, _) = db
            .create_project(&json!({
                "id": "proj-general",
                "name": "General",
                "path": general_dir,
                "projectMode": "general"
            }))
            .expect("create general");
        let (mixed_proj, _) = db
            .create_project(&json!({
                "id": "proj-mixed",
                "name": "Mixed",
                "path": mixed_dir,
                "projectMode": "mixed",
                "codeScopeGlobs": ["src/**"]
            }))
            .expect("create mixed");

        assert!(check_project_allows_code_delegation(&coding_proj, None).is_ok());

        let (gen_st, gen_code, _) = check_project_allows_code_delegation(&general_proj, None)
            .expect_err("general project must reject code delegation");
        assert_eq!(gen_st, http::StatusCode::BAD_REQUEST);
        assert_eq!(gen_code, "general_project_delegation_forbidden");

        let (req_st, req_code, _) = check_project_allows_code_delegation(&mixed_proj, None)
            .expect_err("mixed without targetPaths must reject");
        assert_eq!(req_st, http::StatusCode::FORBIDDEN);
        assert_eq!(req_code, "scope_paths_required");

        let mut missing_globs = mixed_proj.clone();
        missing_globs.code_scope_globs = None;
        let (miss_st, miss_code, _) =
            check_project_allows_code_delegation(&missing_globs, Some(&["src/lib.rs".to_string()]))
                .expect_err("mixed without globs must reject");
        assert_eq!(miss_st, http::StatusCode::FORBIDDEN);
        assert_eq!(miss_code, "outside_code_scope");

        let (out_st, out_code, _) = check_project_allows_code_delegation(
            &mixed_proj,
            Some(&["src/lib.rs".to_string(), "docs/spec.md".to_string()]),
        )
        .expect_err("mixed with out-of-scope target must reject");
        assert_eq!(out_st, http::StatusCode::FORBIDDEN);
        assert_eq!(out_code, "outside_code_scope");

        #[cfg(unix)]
        {
            let (esc_st, esc_code, _) = check_project_allows_code_delegation(
                &mixed_proj,
                Some(&["src/escape/secret.rs".to_string()]),
            )
            .expect_err("mixed symlink escape must reject");
            assert_eq!(esc_st, http::StatusCode::FORBIDDEN);
            assert_eq!(esc_code, "path_escape");
        }

        let (in_st, in_code, _) =
            check_project_allows_code_delegation(&mixed_proj, Some(&["src/lib.rs".to_string()]))
                .expect_err("mixed in-scope must fail closed as unenforceable");
        assert_eq!(in_st, http::StatusCode::FORBIDDEN);
        assert_eq!(in_code, "mixed_scope_unenforceable");

        assert_eq!(
            extract_delegation_target_paths(&json!({ "targetPaths": [" src/lib.rs "] }))
                .expect("valid targetPaths"),
            Some(vec!["src/lib.rs".to_string()])
        );
        assert!(extract_delegation_target_paths(&json!({ "targetPaths": [""] })).is_err());
        assert!(extract_delegation_target_paths(&json!({ "targetPaths": "src/lib.rs" })).is_err());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn resubmit_pending_delegation_rechecks_project_mode_and_scope() {
        let dir = std::env::temp_dir().join(format!(
            "af-resubmit-mode-recheck-{}",
            af_desk_db::write::new_uuid()
        ));
        let repo_dir = dir.join("repo");
        std::fs::create_dir_all(repo_dir.join("src")).expect("mkdir src");
        std::fs::write(repo_dir.join("src/lib.rs"), "pub fn ok() {}\n").expect("write lib");

        let db = Arc::new(
            DeskDb::open_in_memory(Some(&af_desk_db::test_support::migrations_dir()))
                .expect("open db"),
        );
        db.create_project(&json!({
            "id": "proj-resubmit",
            "name": "Resubmit",
            "path": repo_dir,
            "projectMode": "coding"
        }))
        .expect("create coding project");
        let realtime = Arc::new(Batch4State::default());

        let cases = [
            (
                "general",
                json!({ "projectMode": "general" }),
                None,
                "general_project_delegation_forbidden",
            ),
            (
                "mixed_missing_paths",
                json!({ "projectMode": "mixed", "codeScopeGlobs": ["src/**"] }),
                None,
                "scope_paths_required",
            ),
            (
                "mixed_outside_scope",
                json!({ "projectMode": "mixed", "codeScopeGlobs": ["src/**"] }),
                Some(vec!["docs/spec.md".to_string()]),
                "outside_code_scope",
            ),
            (
                "mixed_in_scope",
                json!({ "projectMode": "mixed", "codeScopeGlobs": ["src/**"] }),
                Some(vec!["src/lib.rs".to_string()]),
                "mixed_scope_unenforceable",
            ),
        ];

        for (label, patch, target_paths, expected_code) in cases {
            db.update_project("proj-resubmit", &json!({ "projectMode": "coding" }))
                .expect("reset project to coding");
            let step_id = new_delegation_step_id();
            let origin = DelegationOrigin::Bot {
                bot_id: "bot-resubmit".to_string(),
                conversation_id: None,
            };
            let run_id = delegation_run_id(&origin, &step_id);
            let request_id = af_delegation_request_id(&run_id, &step_id);
            let start_body = json!({
                "project": "proj-resubmit",
                "requestId": request_id,
                "origin": delegation_core_origin(&step_id),
                "title": label,
                "task": "code task",
                "managed": false,
            });
            let submit_json = match target_paths.as_ref() {
                Some(paths) => json!({ "startBody": start_body, "targetPaths": paths }),
                None => json!({ "startBody": start_body }),
            };
            let rec = db
                .submit_af_delegation(
                    &CreateAfDelegationInput {
                        delegation_id: None,
                        request_id,
                        bot_id: "bot-resubmit".to_string(),
                        run_id,
                        step_id,
                        repo_id: "proj-resubmit".to_string(),
                        task: "code task".to_string(),
                        taint: false,
                        af_run_id: None,
                        status: AF_DELEGATION_STATUS_PENDING.to_string(),
                        receipt_json: None,
                    },
                    &submit_json,
                    None,
                )
                .expect("enqueue pending coding delegation");

            db.update_project("proj-resubmit", &patch)
                .expect("change project mode after enqueue");

            resubmit_pending_delegation(
                &db,
                &realtime,
                &dir,
                rec.clone(),
                origin,
                start_body,
                None,
            )
            .await;

            let updated = db
                .get_af_delegation(&rec.delegation_id)
                .expect("load updated delegation");
            assert_eq!(updated.status, AF_DELEGATION_STATUS_FAILED, "{label}");
            assert_eq!(
                updated
                    .receipt_json
                    .as_ref()
                    .and_then(|v| v.get("reason"))
                    .and_then(Value::as_str),
                Some(expected_code),
                "{label}: {:?}",
                updated.receipt_json
            );
        }

        let _ = std::fs::remove_dir_all(&dir);
    }
}
