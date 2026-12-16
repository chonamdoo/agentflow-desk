use std::collections::HashMap;
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use af_desk_db::write::new_uuid;
use af_desk_db::{
    ConsumeSessionToolApprovalInput, CreateSessionToolApprovalInput,
    DecideSessionToolApprovalInput, DeskDb, SessionToolApprovalRecord,
    TOOL_APPROVAL_DECISION_APPROVE, TOOL_APPROVAL_DECISION_DENY, TOOL_APPROVAL_STATUS_DENIED,
    TOOL_APPROVAL_STATUS_EXPIRED, TOOL_APPROVAL_STATUS_PENDING, ToolApprovalRiskLevel,
    compute_tool_action_hash,
};
use bytes::Bytes;
use chrono::{Duration as ChronoDuration, Utc};
use http::{Method, StatusCode};
use http_body_util::Full;
use hyper::Response;
use serde_json::{Value, json};
use tokio::sync::{oneshot, watch};

use crate::auth::try_decode_uri_component;
use crate::event_hub::{Batch4State, sync_db_events_and_notify};
use crate::routes_batch1::{db_error_response, parse_query_map, run_db};
use crate::routes_batch3::Batch3Context;
use crate::routes_wave0::json_response_opts;

pub const DEFAULT_TOOL_APPROVAL_TTL_MS: u64 = 120_000;
pub const MIN_TOOL_APPROVAL_TTL_MS: u64 = 100;
pub const MAX_TOOL_APPROVAL_TTL_MS: u64 = 600_000;
pub const TOOL_APPROVAL_TTL_ENV_VAR: &str = "AFDESK_TOOL_APPROVAL_TTL_MS";

pub const CLAUDE_SUPERVISED_ASK_TOOLS: &[&str] = &[
    "Bash",
    "Edit",
    "Write",
    "MultiEdit",
    "NotebookEdit",
    "WebFetch",
    "WebSearch",
    "Read",
    "Glob",
    "Grep",
    "Task",
    "Agent",
    "mcp__*",
];

const HARD_DENY_SENSITIVE_PATTERNS: &[&str] = &[
    "/.ssh/",
    "/.ssh",
    "~/.ssh",
    "/.aws/",
    "/.aws",
    "~/.aws",
    "/.gnupg/",
    "/.gnupg",
    "~/.gnupg",
    "/.kube/",
    "/.kube",
    "~/.kube",
    "/.docker/",
    "/.docker",
    "~/.docker",
    "/.netrc",
    "~/.netrc",
    "/.npmrc",
    "~/.npmrc",
    "/.pypirc",
    "~/.pypirc",
    "/.git-credentials",
    "~/.git-credentials",
    ".credentials.json",
    "/.claude.json",
    "~/.claude.json",
    "/etc/shadow",
    "/etc/passwd",
];

const BLOCKED_SYSTEM_ROOTS: &[&str] = &[
    "/etc",
    "/private/etc",
    "/var/root",
    "/private/var/root",
    "/root",
    "/proc",
    "/sys",
    "/dev",
];

const PATH_INPUT_KEYS: &[&str] = &[
    "file_path",
    "filepath",
    "path",
    "target_file",
    "target_path",
    "cwd",
    "directory",
    "dir",
    "uri",
];

const COMMAND_INPUT_KEYS: &[&str] = &["command", "cmd", "script", "shell_command"];

const CRITICAL_COMMAND_PATTERNS: &[&str] = &[
    "rm -rf",
    "rm -fr",
    "sudo ",
    "mkfs",
    "dd if=",
    "chmod 777",
    "chmod -r",
    "chown ",
    "git push --force",
    "git push -f",
    "git reset --hard",
    "| sh",
    "| bash",
    "|sh",
    "|bash",
    "eval ",
    "shutdown",
    "reboot",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ToolApprovalVerdict {
    Allow,
    Deny { message: String },
    DeniedByUser { message: String },
    Cancelled,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClaudeCanUseToolRequest {
    pub request_id: String,
    pub tool_name: String,
    pub tool_input: Value,
}

#[derive(Clone, Default, serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct LiveTarget {
    #[serde(skip_serializing_if = "Option::is_none")]
    project_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    execution_cwd: Option<String>,
}

struct WaiterRegistration<'a> {
    broker: &'a ToolApprovalBroker,
    id: &'a str,
}

impl Drop for WaiterRegistration<'_> {
    fn drop(&mut self) {
        self.broker.remove_waiter(self.id);
    }
}

struct ApprovalWaiter {
    tx: oneshot::Sender<()>,
    target: LiveTarget,
}

#[derive(serde::Serialize)]
struct ListedApproval {
    #[serde(flatten)]
    record: SessionToolApprovalRecord,
    #[serde(flatten)]
    target: LiveTarget,
}

#[derive(Default)]
pub struct ToolApprovalBroker {
    waiters: Mutex<HashMap<String, ApprovalWaiter>>,
    ttl_override_ms: Mutex<Option<u64>>,
}

impl ToolApprovalBroker {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn set_ttl_override(&self, ttl: Option<Duration>) {
        if let Ok(mut guard) = self.ttl_override_ms.lock() {
            *guard = ttl.map(|d| {
                d.as_millis()
                    .clamp(100, u128::from(MAX_TOOL_APPROVAL_TTL_MS)) as u64
            });
        }
    }

    pub fn effective_ttl(&self) -> Duration {
        if let Ok(guard) = self.ttl_override_ms.lock()
            && let Some(ms) = *guard
        {
            return Duration::from_millis(
                ms.clamp(MIN_TOOL_APPROVAL_TTL_MS, MAX_TOOL_APPROVAL_TTL_MS),
            );
        }
        if let Ok(raw) = std::env::var(TOOL_APPROVAL_TTL_ENV_VAR)
            && let Ok(parsed) = raw.trim().parse::<u64>()
        {
            return Duration::from_millis(
                parsed.clamp(MIN_TOOL_APPROVAL_TTL_MS, MAX_TOOL_APPROVAL_TTL_MS),
            );
        }
        Duration::from_millis(DEFAULT_TOOL_APPROVAL_TTL_MS)
    }

    pub fn notify_decided(&self, approval_id: &str) {
        if let Ok(mut guard) = self.waiters.lock()
            && let Some(waiter) = guard.remove(approval_id)
        {
            let _ = waiter.tx.send(());
        }
    }

    fn listed(&self, records: Vec<SessionToolApprovalRecord>) -> Vec<ListedApproval> {
        let waiters = self.waiters.lock().unwrap_or_else(|e| e.into_inner());
        records
            .into_iter()
            .map(|record| {
                let target = (record.status == TOOL_APPROVAL_STATUS_PENDING)
                    .then(|| waiters.get(&record.approval_id))
                    .flatten()
                    .map(|waiter| waiter.target.clone())
                    .unwrap_or_default();
                ListedApproval { record, target }
            })
            .collect()
    }

    fn register_waiter<'a>(
        &'a self,
        approval_id: &'a str,
        target: LiveTarget,
    ) -> (WaiterRegistration<'a>, oneshot::Receiver<()>) {
        let (tx, rx) = oneshot::channel();
        if let Ok(mut guard) = self.waiters.lock() {
            guard.insert(approval_id.to_string(), ApprovalWaiter { tx, target });
        }
        (
            WaiterRegistration {
                broker: self,
                id: approval_id,
            },
            rx,
        )
    }

    fn remove_waiter(&self, approval_id: &str) {
        if let Ok(mut guard) = self.waiters.lock() {
            guard.remove(approval_id);
        }
    }
}

#[derive(Clone)]
pub struct TurnToolApprovalContext {
    pub broker: Arc<ToolApprovalBroker>,
    pub db: Arc<DeskDb>,
    pub realtime: Arc<Batch4State>,
    pub session_id: String,
    pub turn_id: String,
    pub provider: String,
    pub public_project_id: Option<String>,
    pub cwd: Option<PathBuf>,
    pub execution_cwd: Option<PathBuf>,
}

pub async fn resolve_public_project_id(
    db: &Arc<DeskDb>,
    stored_project_id: Option<&str>,
) -> Option<String> {
    let stored = stored_project_id?.to_owned();
    run_db(db, move |db| {
        crate::features::read_api::registry::Registry::verified_public_id(db, &stored)
    })
    .await
    .ok()
    .flatten()
}

pub struct LiveToolApprovalInput<'a> {
    pub request_id: &'a str,
    pub tool_name: &'a str,
    pub acp_kind: Option<&'a str>,
    pub tool_input: &'a Value,
}

impl TurnToolApprovalContext {
    pub async fn request_approval(
        &self,
        input: LiveToolApprovalInput<'_>,
        cancel_rx: Option<watch::Receiver<bool>>,
    ) -> ToolApprovalVerdict {
        let request_id = input.request_id.trim();
        let tool_name = input.tool_name.trim();
        if request_id.is_empty() || tool_name.is_empty() {
            return ToolApprovalVerdict::Deny {
                message: "Tool approval request is missing request_id or tool_name".to_string(),
            };
        }
        if let Some(reason) = check_tool_hard_deny(tool_name, input.tool_input, self.cwd.as_deref())
        {
            return ToolApprovalVerdict::Deny { message: reason };
        }
        let risk_level = classify_tool_risk(tool_name, input.acp_kind, input.tool_input);
        let action_hash = compute_tool_action_hash(
            &self.session_id,
            &self.turn_id,
            &self.provider,
            request_id,
            tool_name,
            input.tool_input,
        );
        let ttl = self.broker.effective_ttl();
        let now = Utc::now();
        let created_at = now.to_rfc3339();
        let expires_at = (now
            + ChronoDuration::milliseconds(i64::try_from(ttl.as_millis()).unwrap_or(120_000)))
        .to_rfc3339();
        let approval_id = format!("tapp-{}", new_uuid());
        let (registration, waiter_rx) = self.broker.register_waiter(
            &approval_id,
            LiveTarget {
                project_id: self.public_project_id.clone(),
                execution_cwd: self
                    .execution_cwd
                    .as_deref()
                    .and_then(Path::to_str)
                    .filter(|cwd| !cwd.is_empty())
                    .map(str::to_owned),
            },
        );

        let (aid_c, sid_c, tid_c, prov_c, req_c, tname_c, tinput_c, hash_c, cat_c, eat_c) = (
            approval_id.clone(),
            self.session_id.clone(),
            self.turn_id.clone(),
            self.provider.clone(),
            request_id.to_string(),
            tool_name.to_string(),
            input.tool_input.clone(),
            action_hash.clone(),
            created_at.clone(),
            expires_at.clone(),
        );
        let (created, created_estop_epoch) = match run_db(&self.db, move |d| {
            d.create_session_tool_approval_unless_estopped(&CreateSessionToolApprovalInput {
                approval_id: &aid_c,
                session_id: &sid_c,
                turn_id: &tid_c,
                provider: &prov_c,
                request_id: &req_c,
                tool_name: &tname_c,
                tool_input: &tinput_c,
                risk_level,
                action_hash: &hash_c,
                created_at: &cat_c,
                expires_at: &eat_c,
            })
        })
        .await
        {
            Ok(pair) => pair,
            Err(af_desk_db::DbError::Forbidden {
                code: "estop_active",
                ..
            }) => {
                return ToolApprovalVerdict::Cancelled;
            }
            Err(_) => {
                return ToolApprovalVerdict::Deny {
                    message: "Failed to persist tool approval request".to_string(),
                };
            }
        };
        sync_db_events_and_notify(&self.db, &self.realtime).await;

        enum WaitOutcome {
            Signalled,
            TimedOut,
            Cancelled,
        }
        let wait_outcome = tokio::select! {
            biased;
            _ = wait_opt_cancel(cancel_rx) => WaitOutcome::Cancelled,
            _ = waiter_rx => WaitOutcome::Signalled,
            _ = tokio::time::sleep(ttl) => WaitOutcome::TimedOut,
        };
        drop(registration);

        match wait_outcome {
            WaitOutcome::Cancelled => {
                self.expire_and_notify(&created.approval_id, "turn_cancelled")
                    .await;
                return ToolApprovalVerdict::Cancelled;
            }
            WaitOutcome::TimedOut => {
                self.expire_and_notify(&created.approval_id, "expired")
                    .await;
                return ToolApprovalVerdict::Deny {
                    message: "Tool approval request expired without a response".to_string(),
                };
            }
            WaitOutcome::Signalled => {}
        }

        let (aid_k, sid_k, tid_k, prov_k, req_k, hash_k) = (
            created.approval_id.clone(),
            self.session_id.clone(),
            self.turn_id.clone(),
            self.provider.clone(),
            request_id.to_string(),
            action_hash,
        );
        let now_rfc = Utc::now().to_rfc3339();
        let sid_stop = self.session_id.clone();
        let estop_blocked = run_db(&self.db, move |d| {
            let af_bound = d
                .get_session(&sid_stop)
                .map(|s| s.is_af_bound())
                .unwrap_or(false);
            let (estop_now, _, epoch_now) = d.get_estop_state()?;
            Ok(!af_bound && (estop_now || epoch_now != created_estop_epoch))
        })
        .await
        .unwrap_or(true);
        if estop_blocked {
            self.expire_unconsumed_and_notify(&created.approval_id, "estop_active")
                .await;
            return ToolApprovalVerdict::Cancelled;
        }
        match run_db(&self.db, move |d| {
            d.consume_approved_session_tool_action(&ConsumeSessionToolApprovalInput {
                approval_id: &aid_k,
                session_id: &sid_k,
                turn_id: &tid_k,
                provider: &prov_k,
                request_id: &req_k,
                action_hash: &hash_k,
                now_rfc3339: &now_rfc,
            })
        })
        .await
        {
            Ok(true) => ToolApprovalVerdict::Allow,
            Ok(false) => self.lookup_denial(&created.approval_id).await,
            Err(_) => ToolApprovalVerdict::Deny {
                message: "Tool approval verification failed".to_string(),
            },
        }
    }

    pub async fn expire_all_pending_for_turn(&self, reason: &str) {
        let sid = self.session_id.clone();
        let tid = self.turn_id.clone();
        let reason_owned = reason.to_string();
        let now_rfc = Utc::now().to_rfc3339();
        let expired = run_db(&self.db, move |d| {
            let rows = d.expire_pending_session_tool_approvals_for_turn(
                &sid,
                &tid,
                &reason_owned,
                &now_rfc,
            )?;
            for rec in &rows {
                let payload = approval_resolved_event_payload(rec);
                d.append_event(Some(&sid), "session.tool_approval.resolved", &payload)?;
            }
            Ok(rows)
        })
        .await;
        if let Ok(rows) = expired {
            for rec in &rows {
                self.broker.remove_waiter(&rec.approval_id);
            }
            if !rows.is_empty() {
                sync_db_events_and_notify(&self.db, &self.realtime).await;
            }
        }
    }

    async fn expire_and_notify(&self, approval_id: &str, reason: &str) {
        let aid = approval_id.to_string();
        let reason_owned = reason.to_string();
        let sid = self.session_id.clone();
        let now_rfc = Utc::now().to_rfc3339();
        let expired = run_db(&self.db, move |d| {
            let rec = d.expire_session_tool_approval(&aid, &reason_owned, &now_rfc)?;
            if let Some(ref updated) = rec {
                let payload = approval_resolved_event_payload(updated);
                d.append_event(Some(&sid), "session.tool_approval.resolved", &payload)?;
            }
            Ok(rec.is_some())
        })
        .await;
        if matches!(expired, Ok(true)) {
            sync_db_events_and_notify(&self.db, &self.realtime).await;
        }
    }

    async fn expire_unconsumed_and_notify(&self, approval_id: &str, reason: &str) {
        let aid = approval_id.to_string();
        let reason_owned = reason.to_string();
        let sid = self.session_id.clone();
        let now_rfc = Utc::now().to_rfc3339();
        let expired = run_db(&self.db, move |d| {
            let rec = d.expire_unconsumed_session_tool_approval(&aid, &reason_owned, &now_rfc)?;
            if let Some(ref updated) = rec {
                let payload = approval_resolved_event_payload(updated);
                d.append_event(Some(&sid), "session.tool_approval.resolved", &payload)?;
            }
            Ok(rec.is_some())
        })
        .await;
        if matches!(expired, Ok(true)) {
            sync_db_events_and_notify(&self.db, &self.realtime).await;
        }
    }

    async fn lookup_denial(&self, approval_id: &str) -> ToolApprovalVerdict {
        let aid = approval_id.to_string();
        match run_db(&self.db, move |d| d.get_session_tool_approval(&aid)).await {
            Ok(Some(rec))
                if rec.status == TOOL_APPROVAL_STATUS_DENIED
                    && rec.decision.as_deref() == Some(TOOL_APPROVAL_DECISION_DENY)
                    && rec.session_id == self.session_id
                    && rec.turn_id == self.turn_id =>
            {
                ToolApprovalVerdict::DeniedByUser {
                    message: rec
                        .decision_reason
                        .filter(|r| !r.is_empty())
                        .unwrap_or_else(|| "Tool call denied by user".to_string()),
                }
            }
            Ok(Some(rec)) if rec.status == TOOL_APPROVAL_STATUS_EXPIRED => {
                ToolApprovalVerdict::Deny {
                    message: "Tool approval request expired".to_string(),
                }
            }
            _ => ToolApprovalVerdict::Deny {
                message: "Tool approval rejected or already consumed".to_string(),
            },
        }
    }
}

async fn wait_opt_cancel(rx: Option<watch::Receiver<bool>>) {
    match rx {
        Some(mut receiver) => {
            if *receiver.borrow() {
                return;
            }
            while receiver.changed().await.is_ok() {
                if *receiver.borrow() {
                    return;
                }
            }
            std::future::pending::<()>().await;
        }
        None => std::future::pending::<()>().await,
    }
}

pub fn approval_resolved_event_payload(rec: &SessionToolApprovalRecord) -> Value {
    json!({
        "approvalId": rec.approval_id,
        "sessionId": rec.session_id,
        "turnId": rec.turn_id,
        "provider": rec.provider,
        "requestId": rec.request_id,
        "toolName": rec.tool_name,
        "riskLevel": rec.risk_level,
        "mobileApprovable": rec.mobile_approvable,
        "actionHash": rec.action_hash,
        "status": rec.status,
        "decision": rec.decision,
        "reason": rec.decision_reason,
        "decidedBy": rec.decided_by,
        "decidedAt": rec.decided_at,
    })
}

fn contains_sensitive_pattern(raw: &str) -> bool {
    let lower = raw.to_ascii_lowercase();
    HARD_DENY_SENSITIVE_PATTERNS
        .iter()
        .any(|pat| lower.contains(pat))
}

fn path_has_parent_traversal(raw: &str) -> bool {
    Path::new(raw)
        .components()
        .any(|c| matches!(c, Component::ParentDir))
}

fn path_targets_blocked_system_root(raw: &str) -> bool {
    let lower = raw.trim().to_ascii_lowercase();
    BLOCKED_SYSTEM_ROOTS
        .iter()
        .any(|root| lower == *root || lower.starts_with(&format!("{root}/")))
}

const BLOCKED_PATH_COMPONENTS: &[&str] = &[
    ".ssh",
    ".aws",
    ".gnupg",
    ".kube",
    ".docker",
    ".netrc",
    ".npmrc",
    ".pypirc",
    ".git-credentials",
    ".credentials.json",
    ".claude.json",
];

fn path_has_blocked_component(raw: &str) -> bool {
    Path::new(raw).components().any(|c| match c {
        Component::Normal(seg) => seg.to_str().is_some_and(|s| {
            let ls = s.to_ascii_lowercase();
            BLOCKED_PATH_COMPONENTS.iter().any(|b| *b == ls)
        }),
        _ => false,
    })
}

fn resolve_via_existing_ancestor(path: &Path) -> Result<Option<PathBuf>, String> {
    let mut tail: Vec<std::ffi::OsString> = Vec::new();
    let mut cursor = path;
    let mut canon_ancestor: Option<PathBuf> = None;

    loop {
        match std::fs::symlink_metadata(cursor) {
            Ok(meta) => {
                if meta.file_type().is_symlink() {
                    match std::fs::canonicalize(cursor) {
                        Ok(canon) => {
                            canon_ancestor = Some(canon);
                            break;
                        }
                        Err(_) => {
                            return Err(
                                "Blocked dangling symlink resolution in tool input".to_string()
                            );
                        }
                    }
                }
                if let Ok(canon) = std::fs::canonicalize(cursor) {
                    canon_ancestor = Some(canon);
                }
                break;
            }
            Err(_) => {
                let Some(name) = cursor.file_name() else {
                    break;
                };
                tail.push(name.to_os_string());
                let Some(parent) = cursor.parent() else {
                    break;
                };
                if parent.as_os_str().is_empty() {
                    break;
                }
                cursor = parent;
            }
        }
    }

    Ok(canon_ancestor.map(|mut base| {
        for seg in tail.into_iter().rev() {
            base.push(seg);
        }
        base
    }))
}

fn check_resolved_path_hard_deny(raw: &str, cwd: Option<&Path>) -> Option<String> {
    let raw_path = Path::new(raw);
    let candidate = if raw_path.is_relative() {
        match cwd {
            Some(ws) => ws.join(raw_path),
            None => raw_path.to_path_buf(),
        }
    } else {
        raw_path.to_path_buf()
    };

    let resolved = match resolve_via_existing_ancestor(&candidate) {
        Ok(Some(path)) => path,
        Ok(None) => return None,
        Err(reason) => return Some(reason),
    };

    let resolved_str = resolved.to_string_lossy();
    if contains_sensitive_pattern(&resolved_str)
        || path_has_blocked_component(&resolved_str)
        || path_targets_blocked_system_root(&resolved_str)
    {
        return Some("Blocked symlink resolution to restricted path".to_string());
    }

    if let Some(ws) = cwd {
        let canon_ws = resolve_via_existing_ancestor(ws)
            .ok()
            .flatten()
            .unwrap_or_else(|| ws.to_path_buf());
        let lexically_in_ws = candidate.starts_with(ws) || candidate.starts_with(&canon_ws);
        if lexically_in_ws && !resolved.starts_with(&canon_ws) {
            return Some("Blocked symlink escape outside session workspace".to_string());
        }
    }
    None
}

fn inspect_value_hard_deny(
    val: &Value,
    key_hint: Option<&str>,
    cwd: Option<&Path>,
) -> Option<String> {
    match val {
        Value::String(s) => {
            if contains_sensitive_pattern(s) {
                return Some(
                    "Blocked access to sensitive credential or system configuration path"
                        .to_string(),
                );
            }
            let is_path_key = key_hint.is_some_and(|k| {
                let lk = k.to_ascii_lowercase();
                PATH_INPUT_KEYS.iter().any(|pk| *pk == lk)
            });
            if is_path_key {
                if path_has_parent_traversal(s) {
                    return Some("Blocked path traversal segment in tool input".to_string());
                }
                if path_has_blocked_component(s) {
                    return Some(
                        "Blocked access to sensitive credential or configuration path".to_string(),
                    );
                }
                if path_targets_blocked_system_root(s) {
                    return Some("Blocked access to restricted system directory".to_string());
                }
                if let Some(reason) = check_resolved_path_hard_deny(s, cwd) {
                    return Some(reason);
                }
            }
            None
        }
        Value::Array(items) => {
            for item in items {
                if let Some(reason) = inspect_value_hard_deny(item, key_hint, cwd) {
                    return Some(reason);
                }
            }
            None
        }
        Value::Object(map) => {
            for (k, v) in map {
                if let Some(reason) = inspect_value_hard_deny(v, Some(k.as_str()), cwd) {
                    return Some(reason);
                }
            }
            None
        }
        _ => None,
    }
}

pub fn check_tool_hard_deny(
    tool_name: &str,
    tool_input: &Value,
    cwd: Option<&Path>,
) -> Option<String> {
    if tool_name.trim().is_empty() {
        return Some("Empty tool name is forbidden".to_string());
    }
    inspect_value_hard_deny(tool_input, None, cwd)
}

fn has_critical_command_pattern(val: &Value, key_hint: Option<&str>) -> bool {
    match val {
        Value::String(s) => {
            let is_cmd = key_hint.is_some_and(|k| {
                let lk = k.to_ascii_lowercase();
                COMMAND_INPUT_KEYS.iter().any(|ck| *ck == lk)
            });
            if is_cmd {
                let lower = s.to_ascii_lowercase();
                return CRITICAL_COMMAND_PATTERNS
                    .iter()
                    .any(|pat| lower.contains(pat));
            }
            false
        }
        Value::Array(items) => items
            .iter()
            .any(|item| has_critical_command_pattern(item, key_hint)),
        Value::Object(map) => map
            .iter()
            .any(|(k, v)| has_critical_command_pattern(v, Some(k.as_str()))),
        _ => false,
    }
}

pub fn classify_tool_risk(
    tool_name: &str,
    acp_kind: Option<&str>,
    tool_input: &Value,
) -> ToolApprovalRiskLevel {
    if has_critical_command_pattern(tool_input, None) {
        return ToolApprovalRiskLevel::Critical;
    }
    let norm_name = tool_name.trim().to_ascii_lowercase();
    let norm_kind = acp_kind.map(|k| k.trim().to_ascii_lowercase());

    if matches!(
        norm_kind.as_deref(),
        Some("execute" | "shell" | "terminal" | "run_command")
    ) {
        return ToolApprovalRiskLevel::High;
    }
    match norm_name.as_str() {
        "read" | "glob" | "grep" | "ls" | "list" | "view" | "search" | "think" | "view_file"
        | "list_dir" | "find_by_name" => ToolApprovalRiskLevel::Low,
        "edit"
        | "write"
        | "multiedit"
        | "notebookedit"
        | "move"
        | "delete"
        | "webfetch"
        | "websearch"
        | "fetch"
        | "replace_file_content"
        | "write_to_file" => ToolApprovalRiskLevel::Medium,
        "bash" | "execute" | "shell" | "terminal" | "run_command" => ToolApprovalRiskLevel::High,
        _ => match norm_kind.as_deref() {
            Some("read" | "search" | "think") => ToolApprovalRiskLevel::Low,
            Some("edit" | "write" | "move" | "delete" | "fetch") => ToolApprovalRiskLevel::Medium,
            _ => ToolApprovalRiskLevel::High,
        },
    }
}

pub fn parse_claude_can_use_tool_request(val: &Value) -> Option<ClaudeCanUseToolRequest> {
    if val.get("type").and_then(Value::as_str) != Some("control_request") {
        return None;
    }
    let request_id = val
        .get("request_id")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())?
        .to_string();
    let request = val.get("request")?;
    if request.get("subtype").and_then(Value::as_str) != Some("can_use_tool") {
        return None;
    }
    let tool_name = request
        .get("tool_name")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("")
        .to_string();
    let tool_input = request.get("input").cloned().unwrap_or_else(|| json!({}));
    Some(ClaudeCanUseToolRequest {
        request_id,
        tool_name,
        tool_input,
    })
}

pub fn build_claude_control_response(
    request_id: &str,
    tool_input: &Value,
    verdict: &ToolApprovalVerdict,
) -> String {
    let inner = match verdict {
        ToolApprovalVerdict::Allow => json!({
            "behavior": "allow",
            "updatedInput": tool_input,
        }),
        ToolApprovalVerdict::Deny { message } | ToolApprovalVerdict::DeniedByUser { message } => {
            json!({
                "behavior": "deny",
                "message": message,
            })
        }
        ToolApprovalVerdict::Cancelled => json!({
            "behavior": "deny",
            "message": "Turn cancelled",
            "interrupt": true,
        }),
    };
    json!({
        "type": "control_response",
        "response": {
            "subtype": "success",
            "request_id": request_id,
            "response": inner,
        }
    })
    .to_string()
}

pub fn is_desktop_owner_actor(actor: &str) -> bool {
    actor.starts_with("desktop_owner:") || actor.starts_with("ssh_attach:")
}

pub fn is_mobile_standard_actor(actor: &str) -> bool {
    actor == "mobile:standard"
}

pub fn check_actor_can_decide(
    actor: &str,
    decision: &str,
    risk_level: ToolApprovalRiskLevel,
) -> Result<(), (&'static str, String)> {
    if is_desktop_owner_actor(actor) {
        return Ok(());
    }
    if is_mobile_standard_actor(actor) {
        if decision == TOOL_APPROVAL_DECISION_DENY {
            return Ok(());
        }
        if decision == TOOL_APPROVAL_DECISION_APPROVE && risk_level.is_mobile_approvable() {
            return Ok(());
        }
        return Err((
            "mobile_tool_risk_blocked",
            format!(
                "Mobile devices cannot approve '{}' risk tools; desktop owner approval is required",
                risk_level.as_str()
            ),
        ));
    }
    Err((
        "tool_approval_actor_forbidden",
        "This actor is not permitted to decide tool approvals".to_string(),
    ))
}

fn list_approvals(
    db: &DeskDb,
    broker: &ToolApprovalBroker,
    session: Option<&str>,
    status: Option<&str>,
) -> Result<Vec<ListedApproval>, af_desk_db::DbError> {
    Ok(broker.listed(db.list_session_tool_approvals(session, status, &Utc::now().to_rfc3339())?))
}

pub async fn handle_route(
    method: &Method,
    trimmed: &str,
    ctx: &Batch3Context<'_>,
) -> Option<Response<Full<Bytes>>> {
    let b1 = ctx.as_batch1();
    if *method == Method::GET && trimmed == "/tool-approvals" {
        let q = parse_query_map(ctx.raw_query);
        let session_filter = q
            .get("sessionId")
            .map(String::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);
        let status_filter = q
            .get("status")
            .map(String::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string)
            .or_else(|| Some(TOOL_APPROVAL_STATUS_PENDING.to_string()));
        let broker = Arc::clone(&ctx.state.tool_approvals);
        let res = run_db(ctx.db, move |d| {
            list_approvals(
                d,
                &broker,
                session_filter.as_deref(),
                status_filter.as_deref(),
            )
        })
        .await;
        return Some(match res {
            Ok(list) => json_response_opts(
                StatusCode::OK,
                &json!({ "approvals": list, "items": list }),
                ctx.csp_host,
                ctx.skip_csp,
            ),
            Err(err) => db_error_response(err, &b1),
        });
    }

    if *method == Method::POST
        && let Some(rest) = trimmed.strip_prefix("/tool-approvals/")
        && let Some(raw_aid) = rest.strip_suffix("/decision")
    {
        let approval_id = try_decode_uri_component(raw_aid);
        if approval_id.trim().is_empty() {
            return Some(ctx.err(
                StatusCode::BAD_REQUEST,
                "invalid_approval_id",
                "Invalid approval id",
            ));
        }
        return Some(handle_decision(None, &approval_id, ctx).await);
    }

    if let Some(rest) = trimmed.strip_prefix("/sessions/") {
        if *method == Method::GET
            && let Some(raw_sid) = rest.strip_suffix("/tool-approvals")
            && !raw_sid.contains('/')
        {
            let session_id = try_decode_uri_component(raw_sid);
            if session_id.trim().is_empty() {
                return Some(ctx.err(
                    StatusCode::BAD_REQUEST,
                    "invalid_session_id",
                    "Invalid session id",
                ));
            }
            let q = parse_query_map(ctx.raw_query);
            let status_filter = q
                .get("status")
                .map(String::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string);
            let broker = Arc::clone(&ctx.state.tool_approvals);
            let res = run_db(ctx.db, move |d| {
                list_approvals(d, &broker, Some(&session_id), status_filter.as_deref())
            })
            .await;
            return Some(match res {
                Ok(list) => json_response_opts(
                    StatusCode::OK,
                    &json!({ "approvals": list, "items": list }),
                    ctx.csp_host,
                    ctx.skip_csp,
                ),
                Err(err) => db_error_response(err, &b1),
            });
        }
        if *method == Method::POST
            && let Some((raw_sid, tail)) = rest.split_once("/tool-approvals/")
            && let Some(raw_aid) = tail.strip_suffix("/decision")
            && !raw_sid.contains('/')
            && !raw_aid.contains('/')
        {
            let session_id = try_decode_uri_component(raw_sid);
            let approval_id = try_decode_uri_component(raw_aid);
            if session_id.trim().is_empty() || approval_id.trim().is_empty() {
                return Some(ctx.err(
                    StatusCode::BAD_REQUEST,
                    "invalid_approval_id",
                    "Invalid session or approval id",
                ));
            }
            return Some(handle_decision(Some(&session_id), &approval_id, ctx).await);
        }
    }

    None
}

async fn handle_decision(
    expected_session_id: Option<&str>,
    approval_id: &str,
    ctx: &Batch3Context<'_>,
) -> Response<Full<Bytes>> {
    let b1 = ctx.as_batch1();
    if !is_desktop_owner_actor(ctx.actor) && !is_mobile_standard_actor(ctx.actor) {
        return ctx.err(
            StatusCode::FORBIDDEN,
            "tool_approval_actor_forbidden",
            "This actor is not permitted to decide tool approvals",
        );
    }
    let body = match ctx.parse_json() {
        Ok(v) => v,
        Err(resp) => return *resp,
    };
    let Some(decision) = body
        .get("decision")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|d| *d == TOOL_APPROVAL_DECISION_APPROVE || *d == TOOL_APPROVAL_DECISION_DENY)
    else {
        return ctx.err(
            StatusCode::BAD_REQUEST,
            "invalid_decision",
            "decision must be 'approve' or 'deny'",
        );
    };
    let Some(action_hash) = body
        .get("actionHash")
        .or_else(|| body.get("action_hash"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|h| h.len() == 64 && h.bytes().all(|b| b.is_ascii_hexdigit()))
    else {
        return ctx.err(
            StatusCode::BAD_REQUEST,
            "invalid_action_hash",
            "actionHash must be a 64-character hex SHA-256 digest",
        );
    };
    let reason = body
        .get("reason")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string);

    let aid_lookup = approval_id.to_string();
    let existing = match run_db(ctx.db, move |d| d.get_session_tool_approval(&aid_lookup)).await {
        Ok(Some(rec)) => rec,
        Ok(None) => {
            return ctx.err(
                StatusCode::NOT_FOUND,
                "tool_approval_not_found",
                &format!("Tool approval {approval_id} not found"),
            );
        }
        Err(err) => return db_error_response(err, &b1),
    };
    if let Some(sid) = expected_session_id
        && existing.session_id != sid
    {
        return ctx.err(
            StatusCode::NOT_FOUND,
            "tool_approval_not_found",
            &format!("Tool approval {approval_id} not found for session"),
        );
    }
    if let Err((code, msg)) = check_actor_can_decide(ctx.actor, decision, existing.risk_level) {
        return ctx.err(StatusCode::FORBIDDEN, code, &msg);
    }

    if decision == TOOL_APPROVAL_DECISION_APPROVE {
        let host_mode = ctx.host_state.current_mode();
        let sid_stop = existing.session_id.clone();
        let stop_check = run_db(ctx.db, move |d| {
            let af_bound = d
                .get_session(&sid_stop)
                .map(|s| s.is_af_bound())
                .unwrap_or(false);
            if af_bound && host_mode == crate::config::HostMode::Normal {
                return Ok(Ok(()));
            }
            Ok(crate::policy_shadow::enforce_stop_policy(
                d, host_mode, false, false,
            ))
        })
        .await;
        if let Err(stop_err) = crate::policy_shadow::enforce_stop_run_db_result(stop_check) {
            return stop_err.http_response(ctx.csp_host, ctx.skip_csp);
        }
    }

    let (aid_u, sid_u, hash_u, dec_u, actor_u, now_rfc) = (
        approval_id.to_string(),
        expected_session_id.map(ToString::to_string),
        action_hash.to_string(),
        decision.to_string(),
        ctx.actor.to_string(),
        Utc::now().to_rfc3339(),
    );
    let decided = match run_db(ctx.db, move |d| {
        let updated = d.decide_session_tool_approval(&DecideSessionToolApprovalInput {
            approval_id: &aid_u,
            expected_session_id: sid_u.as_deref(),
            action_hash: &hash_u,
            decision: &dec_u,
            decision_reason: reason.as_deref(),
            decided_by: &actor_u,
            now_rfc3339: &now_rfc,
        })?;
        let payload = approval_resolved_event_payload(&updated);
        d.append_event(
            Some(&updated.session_id),
            "session.tool_approval.resolved",
            &payload,
        )?;
        Ok(updated)
    })
    .await
    {
        Ok(updated) => updated,
        Err(err) => return db_error_response(err, &b1),
    };

    sync_db_events_and_notify(ctx.db, ctx.realtime).await;
    ctx.state
        .tool_approvals
        .notify_decided(&decided.approval_id);
    json_response_opts(
        StatusCode::OK,
        &json!({ "approval": decided }),
        ctx.csp_host,
        ctx.skip_csp,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hard_deny_blocks_sensitive_paths_and_traversal_before_ask() {
        assert!(
            check_tool_hard_deny("Read", &json!({"file_path": "~/.ssh/id_rsa"}), None).is_some()
        );
        assert!(
            check_tool_hard_deny("Edit", &json!({"path": "/tmp/ws/../secret.txt"}), None).is_some()
        );
        assert!(
            check_tool_hard_deny(
                "Bash",
                &json!({"command": "cat ~/.claude/.credentials.json"}),
                None
            )
            .is_some()
        );
        assert!(check_tool_hard_deny("Read", &json!({"file_path": "/etc/passwd"}), None).is_some());
        assert!(
            check_tool_hard_deny(
                "Edit",
                &json!({"file_path": "/tmp/ws/src/lib.rs"}),
                Some(Path::new("/tmp/ws"))
            )
            .is_none()
        );
    }

    #[cfg(unix)]
    #[test]
    fn hard_deny_blocks_relative_symlink_and_symlinked_dir_nonexistent_leaf_escaping_cwd() {
        use std::os::unix::fs::symlink;

        let root = std::env::temp_dir().join(format!("af-g1-symlink-deny-{}", new_uuid()));
        let ws = root.join("workspace");
        let outside = root.join("outside");
        std::fs::create_dir_all(ws.join("src")).expect("mkdir ws/src");
        std::fs::create_dir_all(&outside).expect("mkdir outside");
        let outside_secret = outside.join("secret.txt");
        std::fs::write(&outside_secret, "outside").expect("write outside secret");

        symlink(&outside_secret, ws.join("evil_link")).expect("symlink relative file");
        symlink("/etc/passwd", ws.join("etc_link")).expect("symlink /etc/passwd");
        symlink(&outside, ws.join("link_dir")).expect("symlink outside dir");
        symlink("/etc", ws.join("etc_dir")).expect("symlink /etc dir");
        symlink(outside.join("does_not_exist"), ws.join("dangling_link"))
            .expect("symlink dangling");

        assert!(
            check_tool_hard_deny("Read", &json!({"file_path": "evil_link"}), Some(&ws)).is_some()
        );
        assert!(
            check_tool_hard_deny("Read", &json!({"file_path": "etc_link"}), Some(&ws)).is_some()
        );
        assert!(
            check_tool_hard_deny(
                "Write",
                &json!({"file_path": "link_dir/new_file.txt"}),
                Some(&ws)
            )
            .is_some()
        );
        assert!(
            check_tool_hard_deny(
                "Write",
                &json!({"file_path": "etc_dir/new_conf"}),
                Some(&ws)
            )
            .is_some()
        );
        assert!(
            check_tool_hard_deny("Write", &json!({"file_path": "dangling_link"}), Some(&ws))
                .is_some()
        );
        assert!(
            check_tool_hard_deny(
                "Write",
                &json!({"file_path": "src/brand_new_file.rs"}),
                Some(&ws)
            )
            .is_none()
        );

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn risk_classification_and_w11_mobile_filter_block_high_and_critical() {
        assert_eq!(
            classify_tool_risk("Read", None, &json!({"file_path": "a.rs"})),
            ToolApprovalRiskLevel::Low
        );
        assert_eq!(
            classify_tool_risk("Edit", None, &json!({"file_path": "a.rs"})),
            ToolApprovalRiskLevel::Medium
        );
        assert_eq!(
            classify_tool_risk("Bash", None, &json!({"command": "cargo test"})),
            ToolApprovalRiskLevel::High
        );
        assert_eq!(
            classify_tool_risk("Bash", None, &json!({"command": "rm -rf /tmp/x"})),
            ToolApprovalRiskLevel::Critical
        );
        assert_eq!(
            classify_tool_risk("unknown_mcp_tool", None, &json!({})),
            ToolApprovalRiskLevel::High
        );

        assert!(
            check_actor_can_decide("mobile:standard", "approve", ToolApprovalRiskLevel::Low)
                .is_ok()
        );
        assert!(
            check_actor_can_decide("mobile:standard", "approve", ToolApprovalRiskLevel::Medium)
                .is_ok()
        );
        assert_eq!(
            check_actor_can_decide("mobile:standard", "approve", ToolApprovalRiskLevel::High)
                .unwrap_err()
                .0,
            "mobile_tool_risk_blocked"
        );
        assert_eq!(
            check_actor_can_decide(
                "mobile:standard",
                "approve",
                ToolApprovalRiskLevel::Critical
            )
            .unwrap_err()
            .0,
            "mobile_tool_risk_blocked"
        );
        assert!(
            check_actor_can_decide("mobile:standard", "deny", ToolApprovalRiskLevel::Critical)
                .is_ok()
        );
        assert_eq!(
            check_actor_can_decide("mobile:readonly", "approve", ToolApprovalRiskLevel::Low)
                .unwrap_err()
                .0,
            "tool_approval_actor_forbidden"
        );
        assert!(
            check_actor_can_decide(
                "desktop_owner:local-human",
                "approve",
                ToolApprovalRiskLevel::Critical
            )
            .is_ok()
        );
    }

    #[test]
    fn claude_control_request_and_response_roundtrip() {
        let req = json!({
            "type": "control_request",
            "request_id": "req-42",
            "request": {
                "subtype": "can_use_tool",
                "tool_name": "Edit",
                "input": { "file_path": "/ws/a.rs" }
            }
        });
        let parsed = parse_claude_can_use_tool_request(&req).expect("parsed");
        assert_eq!(parsed.request_id, "req-42");
        assert_eq!(parsed.tool_name, "Edit");

        let allow_line = build_claude_control_response(
            &parsed.request_id,
            &parsed.tool_input,
            &ToolApprovalVerdict::Allow,
        );
        let allow_json: Value = serde_json::from_str(&allow_line).expect("allow json");
        assert_eq!(allow_json["type"], "control_response");
        assert_eq!(allow_json["response"]["request_id"], "req-42");
        assert_eq!(allow_json["response"]["response"]["behavior"], "allow");
        assert_eq!(
            allow_json["response"]["response"]["updatedInput"]["file_path"],
            "/ws/a.rs"
        );

        let deny_line = build_claude_control_response(
            &parsed.request_id,
            &parsed.tool_input,
            &ToolApprovalVerdict::Deny {
                message: "denied".to_string(),
            },
        );
        let deny_json: Value = serde_json::from_str(&deny_line).expect("deny json");
        assert_eq!(deny_json["response"]["response"]["behavior"], "deny");
        assert_eq!(deny_json["response"]["response"]["message"], "denied");
    }

    #[tokio::test]
    async fn request_approval_cancels_with_zero_rows_when_estop_active_for_non_af_session() {
        let db = Arc::new(
            DeskDb::open_in_memory(Some(&af_desk_db::test_support::migrations_dir()))
                .expect("open memory db"),
        );
        let (sess, _) = db
            .create_session(
                &json!({
                    "role": "agent",
                    "provider": "claude",
                    "title": "Non-AF",
                    "cwd": "/tmp"
                }),
                af_desk_db::UsageInitiatorKind::Unknown,
            )
            .expect("create session");
        db.set_estop_with_expired_approvals(true)
            .expect("enable estop");

        let broker = Arc::new(ToolApprovalBroker::default());
        let realtime = Arc::new(Batch4State::default());
        let ctx = TurnToolApprovalContext {
            db: Arc::clone(&db),
            broker: Arc::clone(&broker),
            realtime,
            session_id: sess.id.clone(),
            turn_id: "turn-1".to_string(),
            provider: "claude".to_string(),
            public_project_id: None,
            cwd: Some(std::env::temp_dir()),
            execution_cwd: None,
        };
        let verdict = ctx
            .request_approval(
                LiveToolApprovalInput {
                    request_id: "req-blocked-by-estop",
                    tool_name: "Bash",
                    acp_kind: None,
                    tool_input: &json!({ "command": "echo hi" }),
                },
                None,
            )
            .await;
        assert_eq!(verdict, ToolApprovalVerdict::Cancelled);
        assert!(
            db.list_session_tool_approvals(Some(&sess.id), None, "2026-12-07T10:00:01Z")
                .expect("list approvals")
                .is_empty()
        );
    }
}
