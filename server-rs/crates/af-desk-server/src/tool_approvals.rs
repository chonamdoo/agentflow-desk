use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use af_desk_db::write::new_uuid;
use af_desk_db::{
    ConsumeLiveSessionQuestionInput, ConsumeSessionToolApprovalInput, ConsumedLiveSessionQuestion,
    CreateLiveSessionQuestionInput, CreateSessionToolApprovalInput, DecideSessionToolApprovalInput,
    DeskDb, SessionToolApprovalRecord, TOOL_APPROVAL_DECISION_APPROVE, TOOL_APPROVAL_DECISION_DENY,
    TOOL_APPROVAL_STATUS_DENIED, TOOL_APPROVAL_STATUS_EXPIRED, TOOL_APPROVAL_STATUS_PENDING,
    ToolApprovalRiskLevel, compute_tool_action_hash,
};
use bytes::Bytes;
use chrono::{DateTime, Utc};
use http::{Method, StatusCode};
use http_body_util::Full;
use hyper::Response;
use serde_json::{Value, json};
use tokio::sync::{oneshot, watch};

use crate::auth::try_decode_uri_component;
use crate::event_hub::{Batch4State, sync_db_events_and_notify};
use crate::http_primitives::{
    RouteRequest, db_error_response_opts, parse_query_map, run_db, with_no_store,
};
use crate::notebook_cell::{TargetCell, read_target_cell};
use crate::providers::SupportedProvider;
use crate::routes_wave0::json_response_opts;
pub use crate::turn_control_wire::{
    CLAUDE_ASK_USER_QUESTION_TOOL, CLAUDE_SUPERVISED_ASK_TOOLS, ClaudeCanUseToolRequest,
    LiveToolApprovalInput, ToolApprovalOrigin, ToolApprovalVerdict, build_claude_control_response,
    parse_claude_can_use_tool_request,
};
use crate::workspace_isolation::LeaseLimitPause;

pub const DEFAULT_TOOL_APPROVAL_TTL_MS: u64 = 900_000;
pub const MIN_TOOL_APPROVAL_TTL_MS: u64 = 100;
pub const MAX_TOOL_APPROVAL_TTL_MS: u64 = 900_000;
pub const TOOL_APPROVAL_TTL_ENV_VAR: &str = "AFDESK_TOOL_APPROVAL_TTL_MS";
const EXPIRY_CHECK_INTERVAL: Duration = Duration::from_secs(1);
const PROVIDER_TIMEOUT_REASON: &str = "provider_timeout";
const TOOL_ENDED_REASON: &str = "tool_ended";
const DECIDED_BY_TIMEOUT: &str = "system:timeout";
const DECIDED_BY_STOP: &str = "system:stop";
const DECIDED_BY_PROVIDER: &str = "system:provider";

const MAX_REQUEST_TEXT_CHARS: usize = 1_000;

const MAX_USER_QUESTIONS: usize = 16;
const MAX_USER_QUESTION_OPTIONS: usize = 24;
const MAX_USER_QUESTION_ID_LEN: usize = 128;
const MAX_USER_QUESTION_HEADER_LEN: usize = 128;
const MAX_USER_QUESTION_TEXT_LEN: usize = 2_048;
const MAX_USER_QUESTION_OPTION_LABEL_LEN: usize = 256;
const MAX_USER_QUESTION_OPTION_DESC_LEN: usize = 1_024;
const MAX_USER_QUESTION_TITLE_CHARS: usize = 120;
const MAX_USER_QUESTION_BODY_CHARS: usize = 512;
pub const MAX_SECURITY_WARNING_CHARS: usize = 1_024;
pub const DEFAULT_SECURITY_WARNING_FALLBACK: &str = "Security warning reported by provider";

fn truncate_security_warning(mut text: String) -> String {
    if let Some((end, _)) = text.char_indices().nth(MAX_SECURITY_WARNING_CHARS) {
        text.truncate(end);
        text.pop();
        text.push('…');
    }
    text
}

fn strip_ansi_escapes(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut chars = raw.chars().peekable();
    let mut no_osc_terminator = false;
    while let Some(ch) = chars.next() {
        let osc = match ch {
            '\u{009b}' => false,
            '\u{009d}' => true,
            '\x1b' if chars.next_if_eq(&'[').is_some() => false,
            '\x1b' if chars.next_if_eq(&']').is_some() => true,
            '\x1b' => continue,
            _ => {
                out.push(ch);
                continue;
            }
        };
        if osc {
            if no_osc_terminator {
                continue;
            }
            let mut rest = chars.clone();
            loop {
                match rest.next() {
                    None => {
                        no_osc_terminator = true;
                        break;
                    }
                    Some('\x07' | '\u{009c}') => {
                        chars = rest;
                        break;
                    }
                    Some('\x1b') if rest.next_if_eq(&'\\').is_some() => {
                        chars = rest;
                        break;
                    }
                    _ => {}
                }
            }
        } else {
            let start = out.len();
            while let Some(c) = chars.next_if(|c| (' '..='?').contains(c)) {
                out.push(c);
            }
            if chars.next_if(|c| ('@'..='~').contains(c)).is_some() {
                out.truncate(start);
            }
        }
    }
    out
}

fn sanitize_security_warning(raw: &str) -> String {
    let spaced = raw.replace(['\n', '\r', '\t'], " ");
    let stripped = af_redact::strip_untrusted_control_and_bidi_chars(&spaced, false);
    let trimmed = stripped.trim();
    if trimmed.is_empty() {
        DEFAULT_SECURITY_WARNING_FALLBACK.to_string()
    } else {
        trimmed.to_string()
    }
}

pub fn parse_security_warning_value(value: &Value) -> Option<String> {
    match value {
        Value::Null | Value::Bool(false) => None,
        Value::Bool(true) | Value::Number(_) => Some(DEFAULT_SECURITY_WARNING_FALLBACK.to_string()),
        Value::String(s) => {
            if s.trim().is_empty() {
                Some(DEFAULT_SECURITY_WARNING_FALLBACK.to_string())
            } else {
                Some(s.clone())
            }
        }
        Value::Object(map) => ["message", "reason", "text"]
            .into_iter()
            .find_map(|key| {
                map.get(key)
                    .and_then(Value::as_str)
                    .filter(|s| !s.trim().is_empty())
                    .map(str::to_string)
            })
            .or_else(|| Some(DEFAULT_SECURITY_WARNING_FALLBACK.to_string())),
        Value::Array(items) => {
            let mut parts = Vec::new();
            let mut seen = HashSet::new();
            for item in items {
                if let Some(warning) = parse_security_warning_value(item)
                    && warning != DEFAULT_SECURITY_WARNING_FALLBACK
                    && seen.insert(warning.clone())
                {
                    parts.push(warning);
                }
            }
            if parts.is_empty() {
                Some(DEFAULT_SECURITY_WARNING_FALLBACK.to_string())
            } else {
                Some(parts.join("; "))
            }
        }
    }
}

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
    "notebook_path",
    "path",
    "paths",
    "absolute_path",
    "absolutepath",
    "target_file",
    "targetfile",
    "target_path",
    "old_path",
    "oldpath",
    "new_path",
    "newpath",
    "move_path",
    "movepath",
    "destination",
    "dest",
    "cwd",
    "directory",
    "directory_path",
    "directorypath",
    "dir",
    "uri",
];

const TRANSFER_INPUT_KEYS: &[&str] = &["source", "src", "target", "destination", "dest"];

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

#[derive(Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct LiveTarget {
    #[serde(skip_serializing_if = "Option::is_none")]
    project_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    execution_cwd: Option<String>,
    tool_kind: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    request_text: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    notice: Option<&'static str>,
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
    tool_name: String,
    tool_input: Value,
    target_cell: Option<TargetCell>,
}

#[derive(serde::Serialize)]
struct ListedApproval {
    #[serde(flatten)]
    record: SessionToolApprovalRecord,
    #[serde(flatten)]
    target: Option<LiveTarget>,
    #[serde(rename = "targetCell", skip_serializing_if = "Option::is_none")]
    target_cell: Option<TargetCell>,
}

struct QuestionWaiterRegistration<'a> {
    broker: &'a ToolApprovalBroker,
    session_id: String,
    request_id: String,
}

impl Drop for QuestionWaiterRegistration<'_> {
    fn drop(&mut self) {
        self.broker
            .remove_question_waiter(&self.session_id, &self.request_id);
    }
}

#[derive(Default)]
pub struct ToolApprovalBroker {
    waiters: Mutex<HashMap<String, ApprovalWaiter>>,
    question_waiters: Mutex<HashMap<(String, String), oneshot::Sender<()>>>,
    ttl_override_ms: Mutex<Option<u64>>,
}

impl ToolApprovalBroker {
    pub fn new() -> Self {
        Self::default()
    }

    #[cfg(any(test, feature = "test-support"))]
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

    pub fn notify_question_settled(&self, session_id: &str, request_id: &str) {
        if let Ok(mut guard) = self.question_waiters.lock()
            && let Some(tx) = guard.remove(&(session_id.to_string(), request_id.to_string()))
        {
            let _ = tx.send(());
        }
    }

    fn register_question_waiter<'a>(
        &'a self,
        session_id: &str,
        request_id: &str,
    ) -> Option<(QuestionWaiterRegistration<'a>, oneshot::Receiver<()>)> {
        let key = (session_id.to_string(), request_id.to_string());
        let (tx, rx) = oneshot::channel();
        let Ok(mut guard) = self.question_waiters.lock() else {
            return None;
        };
        if guard.contains_key(&key) {
            return None;
        }
        guard.insert(key, tx);
        Some((
            QuestionWaiterRegistration {
                broker: self,
                session_id: session_id.to_string(),
                request_id: request_id.to_string(),
            },
            rx,
        ))
    }

    fn remove_question_waiter(&self, session_id: &str, request_id: &str) {
        if let Ok(mut guard) = self.question_waiters.lock() {
            guard.remove(&(session_id.to_string(), request_id.to_string()));
        }
    }

    fn listed(
        &self,
        records: Vec<SessionToolApprovalRecord>,
        show_original: bool,
    ) -> Vec<ListedApproval> {
        let waiters = self.waiters.lock().unwrap_or_else(|e| e.into_inner());
        records
            .into_iter()
            .map(|mut record| {
                let waiter = (record.status == TOOL_APPROVAL_STATUS_PENDING)
                    .then(|| waiters.get(&record.approval_id))
                    .flatten();
                let mut target_cell = None;
                if show_original && let Some(waiter) = waiter {
                    record.tool_name.clone_from(&waiter.tool_name);
                    record.tool_input.clone_from(&waiter.tool_input);
                    target_cell.clone_from(&waiter.target_cell);
                }
                let target = waiter.map(|waiter| waiter.target.clone());
                ListedApproval {
                    record,
                    target,
                    target_cell,
                }
            })
            .collect()
    }

    fn register_waiter<'a>(
        &'a self,
        approval_id: &'a str,
        target: LiveTarget,
        tool_name: &str,
        tool_input: &Value,
        target_cell: Option<TargetCell>,
    ) -> (WaiterRegistration<'a>, oneshot::Receiver<()>) {
        let (tx, rx) = oneshot::channel();
        if let Ok(mut guard) = self.waiters.lock() {
            guard.insert(
                approval_id.to_string(),
                ApprovalWaiter {
                    tx,
                    target,
                    tool_name: tool_name.to_string(),
                    tool_input: tool_input.clone(),
                    target_cell,
                },
            );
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

pub type RecordRedactor = Arc<dyn Fn(&str, &Value) -> (String, Value) + Send + Sync>;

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
    pub shell_sandboxed: bool,
    pub redact_for_record: RecordRedactor,
    pub attempt: Arc<af_desk_db::session_tool_approvals::ApprovalAttempt>,
}

pub struct CliPatience {
    pub limit: Option<Duration>,
    pub gave_up: oneshot::Receiver<()>,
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

#[derive(Clone)]
enum Expiry {
    All,
    Question(String),
    Approval(String, Option<&'static str>),
}

fn transient_busy(err: &af_desk_db::DbError) -> bool {
    use af_desk_db::rusqlite::{Error, ErrorCode};
    matches!(err, af_desk_db::DbError::Sqlite(Error::SqliteFailure(inner, _))
        if matches!(inner.code, ErrorCode::DatabaseBusy | ErrorCode::DatabaseLocked))
}

fn reply_settled(tx: Option<oneshot::Sender<bool>>, result: Result<(), af_desk_db::DbError>) {
    if let Err(err) = &result {
        eprintln!("approval cleanup failed: {err}");
    }
    if let Some(tx) = tx {
        let _ = tx.send(result.is_ok());
    }
}

impl TurnToolApprovalContext {
    pub fn for_attempt(&self, redact_for_record: RecordRedactor) -> Self {
        Self {
            attempt: Arc::default(),
            redact_for_record,
            ..self.clone()
        }
    }

    pub async fn request_approval(
        &self,
        input: LiveToolApprovalInput<'_>,
        cancel_rx: Option<watch::Receiver<bool>>,
    ) -> ToolApprovalVerdict {
        self.request_approval_while_cli_waits(input, cancel_rx, None)
            .await
    }

    pub async fn request_approval_while_cli_waits(
        &self,
        input: LiveToolApprovalInput<'_>,
        cancel_rx: Option<watch::Receiver<bool>>,
        mut patience: Option<CliPatience>,
    ) -> ToolApprovalVerdict {
        if self.attempt.is_closed() || cancel_rx.as_ref().is_some_and(|stop| *stop.borrow()) {
            return ToolApprovalVerdict::Cancelled;
        }
        let request_id = input.request_id.trim();
        let tool_name = input.tool_name.trim();
        if request_id.is_empty() || tool_name.is_empty() {
            return ToolApprovalVerdict::Deny {
                message: "Tool approval request is missing request_id or tool_name".to_string(),
            };
        }
        if input.origin != ToolApprovalOrigin::VerifiedDeskMcp
            && let Some(reason) =
                check_tool_hard_deny(tool_name, input.tool_input, self.cwd.as_deref())
        {
            return ToolApprovalVerdict::Deny { message: reason };
        }
        if let Err(err) =
            af_desk_db::validation::validate_plan_tool(tool_name, input.acp_kind, input.tool_input)
        {
            return ToolApprovalVerdict::Deny {
                message: err.to_string(),
            };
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
        let shown_cell = self.current_target_cell(input.tool_input).await;
        let request_text = self.turn_request_text().await;
        let now = Utc::now();
        let card_ttl = self.broker.effective_ttl();
        let cli_limit = patience
            .as_ref()
            .and_then(|patience| patience.limit)
            .filter(|limit| *limit < card_ttl);
        let expires_at = now + cli_limit.unwrap_or(card_ttl);
        let timeout_reason = cli_limit.map_or("expired", |_| PROVIDER_TIMEOUT_REASON);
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
                tool_kind: approval_tool_kind(input.acp_kind),
                request_text,
                notice: (self.shell_sandboxed && input.acp_kind == Some("execute"))
                    .then(|| SupportedProvider::from_id(&self.provider).ok())
                    .flatten()
                    .and_then(SupportedProvider::supervised_shell_notice),
            },
            tool_name,
            input.tool_input,
            shown_cell.clone(),
        );

        let raw_warning = input.security_warning.map(|warning| {
            if warning.trim().is_empty() {
                DEFAULT_SECURITY_WARNING_FALLBACK.to_string()
            } else {
                warning.to_string()
            }
        });
        let (aid_c, sid_c, tid_c, prov_c, req_c, tname_c, tinput_c, hash_c, cat_c, eat_c, warn_c) = (
            approval_id.clone(),
            self.session_id.clone(),
            self.turn_id.clone(),
            self.provider.clone(),
            request_id.to_string(),
            tool_name.to_string(),
            input.tool_input.clone(),
            action_hash.clone(),
            now.to_rfc3339(),
            expires_at.to_rfc3339(),
            raw_warning,
        );
        if self.attempt.is_closed() {
            return ToolApprovalVerdict::Cancelled;
        }
        let redact_for_record = Arc::clone(&self.redact_for_record);
        let attempt = Arc::clone(&self.attempt);
        let stop = cancel_rx.clone();
        let (created, created_estop_epoch) = match run_db(&self.db, move |d| {
            let (recorded_name, recorded_input) = redact_for_record(&tname_c, &tinput_c);
            let recorded_warning = warn_c
                .as_deref()
                .map(|raw| redact_for_record(raw, &Value::Null).0)
                .map(|redacted| {
                    let plain = strip_ansi_escapes(&redacted).replace('\r', "\n");
                    af_redact::strip_untrusted_control_and_bidi_chars(&plain, true)
                })
                .map(|plain| redact_for_record(&plain, &Value::Null).0)
                .map(|redacted| sanitize_security_warning(&redacted))
                .map(|sanitized| redact_for_record(&sanitized, &Value::Null).0)
                .map(truncate_security_warning);
            d.create_session_tool_approval_unless_closed(
                &CreateSessionToolApprovalInput {
                    approval_id: &aid_c,
                    session_id: &sid_c,
                    turn_id: &tid_c,
                    provider: &prov_c,
                    request_id: &req_c,
                    tool_name: &recorded_name,
                    tool_input: &recorded_input,
                    risk_level,
                    security_warning: recorded_warning.as_deref(),
                    action_hash: &hash_c,
                    created_at: &cat_c,
                    expires_at: &eat_c,
                },
                || attempt.is_closed() || stop.as_ref().is_some_and(|rx| *rx.borrow()),
            )
        })
        .await
        {
            Ok(pair) => pair,
            Err(
                af_desk_db::DbError::Forbidden {
                    code: "estop_active",
                    ..
                }
                | af_desk_db::DbError::Conflict {
                    code: "session_archived" | "turn_not_active",
                    ..
                },
            ) => {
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
            CliGaveUp,
        }
        let lease_limit_pause = self.pause_lease_limit();
        let wait_outcome = tokio::select! {
            biased;
            _ = wait_opt_cancel(cancel_rx) => WaitOutcome::Cancelled,
            () = wait_cli_gave_up(patience.as_mut()) => WaitOutcome::CliGaveUp,
            _ = waiter_rx => WaitOutcome::Signalled,
            () = wait_until(expires_at) => WaitOutcome::TimedOut,
        };
        drop(lease_limit_pause);
        drop(registration);

        match wait_outcome {
            WaitOutcome::Cancelled => {
                self.expire_and_notify(&created.approval_id, "turn_cancelled")
                    .await;
                return ToolApprovalVerdict::Cancelled;
            }
            WaitOutcome::TimedOut => {
                self.expire_unconsumed_and_notify(
                    &created.approval_id,
                    timeout_reason,
                    DECIDED_BY_TIMEOUT,
                )
                .await;
                return ToolApprovalVerdict::Deny {
                    message: "Tool approval request expired without a response".to_string(),
                };
            }
            WaitOutcome::CliGaveUp => {
                return self
                    .close_after_cli_gave_up(&created.approval_id, cli_limit, expires_at)
                    .await;
            }
            WaitOutcome::Signalled => {}
        }

        if shown_cell != self.current_target_cell(input.tool_input).await {
            self.expire_unconsumed_and_notify(
                &created.approval_id,
                "target_changed",
                DECIDED_BY_STOP,
            )
            .await;
            return self.lookup_denial(&created.approval_id).await;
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
            self.expire_unconsumed_and_notify(
                &created.approval_id,
                "estop_active",
                DECIDED_BY_STOP,
            )
            .await;
            return ToolApprovalVerdict::Cancelled;
        }
        if patience.is_some_and(|mut patience| patience.gave_up.try_recv().is_ok()) {
            return self
                .close_after_cli_gave_up(&created.approval_id, cli_limit, expires_at)
                .await;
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
            Ok(false) => {
                self.expire_unconsumed_and_notify(
                    &created.approval_id,
                    timeout_reason,
                    DECIDED_BY_TIMEOUT,
                )
                .await;
                self.lookup_denial(&created.approval_id).await
            }
            Err(_) => ToolApprovalVerdict::Deny {
                message: "Tool approval verification failed".to_string(),
            },
        }
    }

    pub async fn request_user_question(
        &self,
        request_id: &str,
        tool_input: &Value,
        cancel_rx: Option<watch::Receiver<bool>>,
        limit: Option<Duration>,
    ) -> (Value, ToolApprovalVerdict) {
        if self.attempt.is_closed() || cancel_rx.as_ref().is_some_and(|stop| *stop.borrow()) {
            return (json!({}), ToolApprovalVerdict::Cancelled);
        }
        if !crate::providers::feature_flags::asks_interactive_questions(&self.provider) {
            return (
                json!({}),
                ToolApprovalVerdict::Deny {
                    message: format!(
                        "{} sessions cannot ask the user an interactive question",
                        self.provider
                    ),
                },
            );
        }
        let req_id = request_id.trim();
        if req_id.is_empty()
            || req_id != request_id
            || req_id.len() > 256
            || req_id.chars().any(char::is_control)
        {
            return (
                json!({}),
                ToolApprovalVerdict::Deny {
                    message: "User question request_id is invalid".to_string(),
                },
            );
        }
        let validated = match parse_claude_ask_user_question_input(tool_input) {
            Ok(v) => v,
            Err(msg) => {
                return (
                    json!({}),
                    ToolApprovalVerdict::Deny {
                        message: msg.to_string(),
                    },
                );
            }
        };
        let Some((registration, waiter_rx)) = self
            .broker
            .register_question_waiter(&self.session_id, req_id)
        else {
            return (
                json!({}),
                ToolApprovalVerdict::Deny {
                    message: "Duplicate user question request".to_string(),
                },
            );
        };
        let normalized_questions = validated.to_normalized_db_questions();
        let (title, body) = validated.inbox_title_and_body();
        let ttl = self.broker.effective_ttl();
        let expires_at = Utc::now() + limit.map_or(ttl, |budget| ttl.min(budget));

        let (sid_c, tid_c, req_c, title_c, body_c, questions_c) = (
            self.session_id.clone(),
            self.turn_id.clone(),
            req_id.to_string(),
            title,
            body,
            normalized_questions,
        );
        if self.attempt.is_closed() {
            return (json!({}), ToolApprovalVerdict::Cancelled);
        }
        let attempt = Arc::clone(&self.attempt);
        let stop = cancel_rx.clone();
        let (created, created_estop_epoch) = match run_db(&self.db, move |d| {
            d.create_live_session_user_question_unless_closed(
                &CreateLiveSessionQuestionInput {
                    session_id: &sid_c,
                    turn_id: &tid_c,
                    request_id: &req_c,
                    title: &title_c,
                    body: &body_c,
                    questions: &questions_c,
                    provider_asks_questions:
                        crate::providers::feature_flags::asks_interactive_questions,
                },
                || attempt.is_closed() || stop.as_ref().is_some_and(|rx| *rx.borrow()),
            )
        })
        .await
        {
            Ok(pair) => pair,
            Err(
                af_desk_db::DbError::Forbidden {
                    code: "estop_active",
                    ..
                }
                | af_desk_db::DbError::Conflict {
                    code: "turn_not_active" | "session_archived",
                    ..
                }
                | af_desk_db::DbError::NotFound {
                    code: "turn_not_found",
                    ..
                },
            ) => {
                return (json!({}), ToolApprovalVerdict::Cancelled);
            }
            Err(af_desk_db::DbError::Conflict {
                code: "duplicate_session_request",
                ..
            }) => {
                return (
                    json!({}),
                    ToolApprovalVerdict::Deny {
                        message: "Duplicate user question request".to_string(),
                    },
                );
            }
            Err(_) => {
                return (
                    json!({}),
                    ToolApprovalVerdict::Deny {
                        message: "Failed to persist user question request".to_string(),
                    },
                );
            }
        };
        sync_db_events_and_notify(&self.db, &self.realtime).await;

        enum WaitOutcome {
            Signalled,
            TimedOut,
            Cancelled,
        }
        let lease_limit_pause = self.pause_lease_limit();
        let wait_outcome = tokio::select! {
            biased;
            _ = wait_opt_cancel(cancel_rx) => WaitOutcome::Cancelled,
            res = waiter_rx => match res {
                Ok(()) => WaitOutcome::Signalled,
                Err(_) => WaitOutcome::Cancelled,
            },
            () = wait_until(expires_at) => WaitOutcome::TimedOut,
        };
        drop(lease_limit_pause);
        drop(registration);

        match wait_outcome {
            WaitOutcome::Cancelled => {
                self.expire_question_and_notify(req_id, "turn_cancelled")
                    .await;
                return (json!({}), ToolApprovalVerdict::Cancelled);
            }
            WaitOutcome::TimedOut => {
                let (settled, done) = oneshot::channel();
                self.clone()
                    .expire_owned(
                        Expiry::Question(req_id.to_owned()),
                        "expired".to_owned(),
                        Some(settled),
                    )
                    .await;
                if !done.await.unwrap_or(false) {
                    return (json!({}), ToolApprovalVerdict::Cancelled);
                }
            }
            WaitOutcome::Signalled => {}
        }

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
            self.expire_question_and_notify(req_id, "estop_active")
                .await;
            return (json!({}), ToolApprovalVerdict::Cancelled);
        }

        let (sid_k, tid_k, req_k, inb_k, item_k) = (
            self.session_id.clone(),
            self.turn_id.clone(),
            req_id.to_string(),
            created.inbox_id.clone(),
            created.item_id.clone(),
        );
        match run_db(&self.db, move |d| {
            d.consume_settled_live_session_question(&ConsumeLiveSessionQuestionInput {
                session_id: &sid_k,
                turn_id: &tid_k,
                request_id: &req_k,
                inbox_id: &inb_k,
                item_id: &item_k,
            })
        })
        .await
        {
            Ok(ConsumedLiveSessionQuestion::Answered(answers)) => {
                match validated.build_updated_input(&answers) {
                    Ok(updated_input) => (updated_input, ToolApprovalVerdict::Allow),
                    Err(msg) => (
                        json!({}),
                        ToolApprovalVerdict::Deny {
                            message: msg.to_string(),
                        },
                    ),
                }
            }
            Ok(ConsumedLiveSessionQuestion::Cancelled) => (
                json!({}),
                ToolApprovalVerdict::DeniedByUser {
                    message: "User cancelled the question".to_string(),
                },
            ),
            Ok(ConsumedLiveSessionQuestion::Expired(reason)) => {
                if matches!(
                    reason.as_deref(),
                    Some("turn_cancelled" | "estop_active" | "process_exited")
                ) {
                    (json!({}), ToolApprovalVerdict::Cancelled)
                } else {
                    (
                        json!({}),
                        ToolApprovalVerdict::Deny {
                            message: "User question request expired without a response".to_string(),
                        },
                    )
                }
            }
            Ok(ConsumedLiveSessionQuestion::Unavailable) | Err(_) => {
                self.expire_question_and_notify(req_id, "settlement_unavailable")
                    .await;
                (
                    json!({}),
                    ToolApprovalVerdict::Deny {
                        message: "User question could not be settled".to_string(),
                    },
                )
            }
        }
    }

    async fn turn_request_text(&self) -> Option<String> {
        let (session_id, turn_id) = (self.session_id.clone(), self.turn_id.clone());
        let text = run_db(&self.db, move |d| {
            d.turn_request_text(&session_id, &turn_id)
        })
        .await
        .ok()
        .flatten()?;
        let mut shown = truncate_chars(&text, MAX_REQUEST_TEXT_CHARS);
        if shown.len() < text.len() {
            shown.push('…');
        }
        Some(shown)
    }

    async fn current_target_cell(&self, tool_input: &Value) -> Option<TargetCell> {
        tool_input.get("notebook_path")?;
        let tool_input = tool_input.clone();
        let cwd = self.execution_cwd.clone();
        tokio::task::spawn_blocking(move || read_target_cell(&tool_input, cwd.as_deref()))
            .await
            .ok()
            .flatten()
    }

    fn pause_lease_limit(&self) -> Option<LeaseLimitPause> {
        self.cwd
            .as_deref()
            .map(LeaseLimitPause::while_owner_asks_user)
    }

    pub fn close_and_expire(
        self,
        reason: &'static str,
        settled: Option<oneshot::Sender<bool>>,
    ) -> tokio::task::JoinHandle<()> {
        self.attempt.mark_closed();
        tokio::spawn(async move {
            let mut delays = [100, 250, 500, 1000].into_iter();
            loop {
                let attempt = Arc::clone(&self.attempt);
                let sid = self.session_id.clone();
                let tid = self.turn_id.clone();
                match run_db(&self.db, move |db| attempt.close(db, &sid, &tid)).await {
                    Ok(()) => break,
                    Err(err) => {
                        if transient_busy(&err)
                            && let Some(ms) = delays.next()
                        {
                            tokio::time::sleep(Duration::from_millis(ms)).await;
                            continue;
                        }
                        return reply_settled(settled, Err(err));
                    }
                }
            }
            self.expire_owned(Expiry::All, reason.to_owned(), settled)
                .await;
        })
    }

    pub async fn expire_all_pending_for_turn(&self, reason: &str) {
        self.spawn_expiry(Expiry::All, reason).await;
    }

    async fn expire_question_and_notify(&self, request_id: &str, reason: &str) {
        self.spawn_expiry(Expiry::Question(request_id.to_owned()), reason)
            .await;
    }

    async fn expire_and_notify(&self, approval_id: &str, reason: &str) {
        self.spawn_expiry(Expiry::Approval(approval_id.to_owned(), None), reason)
            .await;
    }

    async fn spawn_expiry(&self, target: Expiry, reason: &str) {
        let ctx = self.clone();
        let _ = tokio::spawn(ctx.expire_owned(target, reason.to_owned(), None)).await;
    }

    async fn expire_owned(
        self,
        target: Expiry,
        reason: String,
        settled: Option<oneshot::Sender<bool>>,
    ) {
        let result = self.expire_once(&target, &reason).await;
        if result.as_ref().is_err_and(transient_busy) {
            tokio::spawn(async move {
                let mut result = result;
                for ms in [100, 250, 500, 1000, 2000] {
                    tokio::time::sleep(Duration::from_millis(ms)).await;
                    result = self.expire_once(&target, &reason).await;
                    if !result.as_ref().is_err_and(transient_busy) {
                        break;
                    }
                }
                reply_settled(settled, result);
            });
        } else {
            reply_settled(settled, result);
        }
    }

    async fn expire_once(&self, target: &Expiry, reason: &str) -> Result<(), af_desk_db::DbError> {
        let ctx = self.clone();
        let reason = reason.to_owned();
        let target = target.clone();
        let (approvals, questions) = run_db(&self.db, move |db| {
            let now = Utc::now().to_rfc3339();
            let approvals = match &target {
                Expiry::All if !ctx.attempt.has_pending_approvals() => Ok(Vec::new()),
                Expiry::All => db.expire_pending_session_tool_approvals_for_turn_matching(
                    &ctx.session_id,
                    &ctx.turn_id,
                    &reason,
                    &now,
                    |id| ctx.attempt.includes_approval(id),
                ),
                Expiry::Approval(id, by) => match by {
                    None => db.expire_session_tool_approval(id, &reason, &now),
                    Some(actor) => {
                        db.expire_unconsumed_session_tool_approval(id, &reason, actor, &now)
                    }
                }
                .map(|row| row.into_iter().collect()),
                Expiry::Question(_) => Ok(Vec::new()),
            };
            let approvals = match approvals {
                Err(err) if transient_busy(&err) => return Err(err),
                other => other,
            };
            let questions = match &target {
                Expiry::All if !ctx.attempt.has_pending_questions() => Ok(Vec::new()),
                Expiry::Approval(..) => Ok(Vec::new()),
                Expiry::All | Expiry::Question(_) => db.expire_live_session_questions_matching(
                    &ctx.session_id,
                    &ctx.turn_id,
                    if let Expiry::Question(id) = &target {
                        Some(id)
                    } else {
                        None
                    },
                    &reason,
                    |id| ctx.attempt.includes_question(id),
                ),
            };
            Ok((approvals, questions))
        })
        .await?;
        let mut changed = false;
        if let Ok(rows) = &approvals {
            for row in rows {
                self.broker.remove_waiter(&row.approval_id);
                changed = true;
            }
        }
        if let Ok(ids) = &questions {
            for id in ids {
                self.broker.remove_question_waiter(&self.session_id, id);
                changed = true;
            }
        }
        if changed {
            sync_db_events_and_notify(&self.db, &self.realtime).await;
        }
        questions?;
        approvals?;
        Ok(())
    }

    async fn close_after_cli_gave_up(
        &self,
        approval_id: &str,
        cli_limit: Option<Duration>,
        expires_at: DateTime<Utc>,
    ) -> ToolApprovalVerdict {
        let near_limit = cli_limit.is_some_and(|limit| Utc::now() + limit / 10 >= expires_at);
        let (reason, decided_by) = if near_limit {
            (PROVIDER_TIMEOUT_REASON, DECIDED_BY_TIMEOUT)
        } else {
            (TOOL_ENDED_REASON, DECIDED_BY_PROVIDER)
        };
        self.expire_unconsumed_and_notify(approval_id, reason, decided_by)
            .await;
        ToolApprovalVerdict::Deny {
            message: "The CLI stopped waiting for this approval".to_string(),
        }
    }

    async fn expire_unconsumed_and_notify(
        &self,
        approval_id: &str,
        reason: &str,
        decided_by: &'static str,
    ) {
        self.spawn_expiry(
            Expiry::Approval(approval_id.to_owned(), Some(decided_by)),
            reason,
        )
        .await;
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

async fn wait_until(deadline: DateTime<Utc>) {
    while let Ok(left) = (deadline - Utc::now()).to_std() {
        tokio::time::sleep(left.min(EXPIRY_CHECK_INTERVAL)).await;
    }
}

async fn wait_cli_gave_up(patience: Option<&mut CliPatience>) {
    if let Some(patience) = patience
        && (&mut patience.gave_up).await.is_ok()
    {
        return;
    }
    std::future::pending().await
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
    let mut payload = json!({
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
    });
    if let Some(warning) = rec.security_warning.as_deref() {
        payload["securityWarning"] = Value::String(warning.to_string());
    }
    payload
}

fn contains_sensitive_pattern(raw: &str) -> bool {
    let lower = raw.to_ascii_lowercase();
    HARD_DENY_SENSITIVE_PATTERNS
        .iter()
        .any(|pat| lower.contains(pat))
        || crate::providers::registered_descriptors().any(|descriptor| {
            let login_files = descriptor.login_store.map_or(&[][..], |spec| spec.files);
            descriptor
                .credential_files()
                .chain(login_files.iter().map(|file| (*file).to_string()))
                .any(|file| lower.contains(&file.to_ascii_lowercase()))
        })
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

fn check_resolved_path_hard_deny(
    raw: &str,
    cwd: Option<&Path>,
    move_target: bool,
) -> Option<String> {
    if move_target && cwd.is_none() {
        return Some("Cannot verify move destination without a workspace".to_string());
    }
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
        Ok(None) => return move_target.then(|| "Cannot verify move destination".to_string()),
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
        if move_target && !resolved.starts_with(&canon_ws) {
            return Some("Blocked move outside session workspace".to_string());
        }
        if lexically_in_ws && !resolved.starts_with(&canon_ws) {
            return Some("Blocked symlink escape outside session workspace".to_string());
        }
    }
    None
}

fn is_listed_key(keys: &[&str], key: &str) -> bool {
    keys.iter().any(|listed| key.eq_ignore_ascii_case(listed))
}

fn inspect_value_hard_deny(
    val: &Value,
    path_key: Option<&str>,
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
            if let Some(key) = path_key {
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
                if let Some(reason) = check_resolved_path_hard_deny(
                    s,
                    cwd,
                    is_listed_key(&["move_path", "movepath"], key),
                ) {
                    return Some(reason);
                }
            }
            None
        }
        Value::Array(items) => {
            for item in items {
                if let Some(reason) = inspect_value_hard_deny(item, path_key, cwd) {
                    return Some(reason);
                }
            }
            None
        }
        Value::Object(map) => {
            let is_transfer = map
                .keys()
                .filter(|k| is_listed_key(TRANSFER_INPUT_KEYS, k))
                .count()
                > 1;
            for (k, v) in map {
                let names_path = is_listed_key(PATH_INPUT_KEYS, k)
                    || (is_transfer && is_listed_key(TRANSFER_INPUT_KEYS, k));
                if let Some(reason) =
                    inspect_value_hard_deny(v, names_path.then_some(k.as_str()), cwd)
                {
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

fn approval_tool_kind(acp_kind: Option<&str>) -> &'static str {
    match acp_kind
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase()
        .as_str()
    {
        "edit" | "write" => "edit",
        "delete" => "delete",
        "move" => "move",
        "execute" | "shell" | "terminal" | "run_command" => "execute",
        "read" => "read",
        "search" => "search",
        "fetch" => "fetch",
        "think" => "think",
        _ => "other",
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

#[derive(Debug, Clone, PartialEq, Eq)]
struct ValidatedAskUserQuestionOption {
    id: String,
    label: String,
    description: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ValidatedAskUserQuestion {
    id: String,
    question: String,
    header: Option<String>,
    options: Vec<ValidatedAskUserQuestionOption>,
    multi_select: bool,
    allow_free_text: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ValidatedAskUserQuestionInput {
    questions: Vec<ValidatedAskUserQuestion>,
}

impl ValidatedAskUserQuestionInput {
    fn to_normalized_db_questions(&self) -> Vec<Value> {
        self.questions
            .iter()
            .map(|q| {
                let mut map = serde_json::Map::new();
                map.insert("id".to_string(), Value::String(q.id.clone()));
                map.insert("question".to_string(), Value::String(q.question.clone()));
                if let Some(ref hdr) = q.header {
                    map.insert("header".to_string(), Value::String(hdr.clone()));
                }
                let opts = q
                    .options
                    .iter()
                    .map(|opt| {
                        let mut o = serde_json::Map::new();
                        o.insert("id".to_string(), Value::String(opt.id.clone()));
                        o.insert("label".to_string(), Value::String(opt.label.clone()));
                        if let Some(ref desc) = opt.description {
                            o.insert("description".to_string(), Value::String(desc.clone()));
                        }
                        Value::Object(o)
                    })
                    .collect();
                map.insert("options".to_string(), Value::Array(opts));
                map.insert("multiSelect".to_string(), Value::Bool(q.multi_select));
                map.insert("allowFreeText".to_string(), Value::Bool(q.allow_free_text));
                Value::Object(map)
            })
            .collect()
    }

    fn to_provider_questions(&self) -> Vec<Value> {
        self.questions
            .iter()
            .map(|q| {
                let mut map = serde_json::Map::new();
                map.insert("question".to_string(), Value::String(q.question.clone()));
                if let Some(ref hdr) = q.header {
                    map.insert("header".to_string(), Value::String(hdr.clone()));
                }
                let opts = q
                    .options
                    .iter()
                    .map(|opt| {
                        let mut o = serde_json::Map::new();
                        o.insert("label".to_string(), Value::String(opt.label.clone()));
                        if let Some(ref desc) = opt.description {
                            o.insert("description".to_string(), Value::String(desc.clone()));
                        }
                        Value::Object(o)
                    })
                    .collect();
                map.insert("options".to_string(), Value::Array(opts));
                map.insert("multiSelect".to_string(), Value::Bool(q.multi_select));
                Value::Object(map)
            })
            .collect()
    }

    fn build_updated_input(
        &self,
        answers: &BTreeMap<String, Vec<String>>,
    ) -> Result<Value, &'static str> {
        if answers.len() != self.questions.len() {
            return Err("Settled answer keys do not match user question count");
        }
        let mut provider_answers = serde_json::Map::with_capacity(self.questions.len());
        for q in &self.questions {
            let Some(selected) = answers.get(&q.id) else {
                return Err("Settled answer is missing a required question");
            };
            if selected.is_empty() || (!q.multi_select && selected.len() != 1) {
                return Err("Settled answer count does not match question constraints");
            }
            let mut resolved_parts = Vec::with_capacity(selected.len());
            for val in selected {
                if let Some(opt) = q.options.iter().find(|o| o.id == *val) {
                    resolved_parts.push(opt.label.as_str());
                } else if q.allow_free_text {
                    resolved_parts.push(val.as_str());
                } else {
                    return Err("Settled answer does not match an allowed option");
                }
            }
            provider_answers.insert(q.question.clone(), Value::String(resolved_parts.join(", ")));
        }
        Ok(json!({
            "questions": self.to_provider_questions(),
            "answers": Value::Object(provider_answers),
        }))
    }

    fn inbox_title_and_body(&self) -> (String, String) {
        let first = &self.questions[0];
        let raw_title = first.header.as_deref().unwrap_or(first.question.as_str());
        let title = truncate_chars(raw_title, MAX_USER_QUESTION_TITLE_CHARS);
        let raw_body = if self.questions.len() == 1 {
            first.question.clone()
        } else {
            self.questions
                .iter()
                .map(|q| q.question.as_str())
                .collect::<Vec<_>>()
                .join("\n")
        };
        let body = truncate_chars(&raw_body, MAX_USER_QUESTION_BODY_CHARS);
        (title, body)
    }
}

fn truncate_chars(raw: &str, max_chars: usize) -> String {
    let mut out = String::new();
    for ch in raw.chars().take(max_chars) {
        out.push(ch);
    }
    out
}

fn validate_question_id_str(raw: &str) -> Result<String, &'static str> {
    if raw.is_empty()
        || raw != raw.trim()
        || raw.len() > MAX_USER_QUESTION_ID_LEN
        || raw.chars().any(char::is_control)
    {
        return Err("User question identifier is invalid");
    }
    Ok(raw.to_string())
}

pub(crate) fn valid_user_question_input(input: &Value) -> bool {
    parse_claude_ask_user_question_input(input).is_ok()
}

fn parse_claude_ask_user_question_input(
    input: &Value,
) -> Result<ValidatedAskUserQuestionInput, &'static str> {
    let Some(obj) = input.as_object() else {
        return Err("User question input must be an object");
    };
    for (k, v) in obj {
        match k.as_str() {
            "questions" => {}
            "answers" => {
                if !v.is_null() && !v.as_object().is_some_and(serde_json::Map::is_empty) {
                    return Err("User question input must not pre-populate answers");
                }
            }
            "metadata" => {
                if !v.is_null() && !v.is_object() {
                    return Err("User question metadata must be an object");
                }
            }
            _ => return Err("User question input contains unsupported fields"),
        }
    }
    let Some(raw_questions) = obj.get("questions").and_then(Value::as_array) else {
        return Err("User question input requires a questions array");
    };
    if raw_questions.is_empty() || raw_questions.len() > MAX_USER_QUESTIONS {
        return Err("User question input must contain between 1 and 16 questions");
    }

    let mut seen_ids = HashSet::with_capacity(raw_questions.len());
    let mut seen_questions = HashSet::with_capacity(raw_questions.len());
    let mut questions = Vec::with_capacity(raw_questions.len());

    for (q_idx, raw_q) in raw_questions.iter().enumerate() {
        let Some(q_obj) = raw_q.as_object() else {
            return Err("Each user question must be an object");
        };
        for key in q_obj.keys() {
            if !matches!(
                key.as_str(),
                "id" | "question" | "header" | "options" | "multiSelect" | "allowFreeText"
            ) {
                return Err("User question definition contains unsupported fields");
            }
        }
        let Some(q_text) = q_obj.get("question").and_then(Value::as_str) else {
            return Err("Each user question requires a question string");
        };
        let q_text_trimmed = q_text.trim();
        if q_text_trimmed.is_empty()
            || q_text.contains('\0')
            || q_text.len() > MAX_USER_QUESTION_TEXT_LEN
        {
            return Err("User question text is invalid or exceeds size limit");
        }
        if !seen_questions.insert(q_text.to_string()) {
            return Err("Duplicate user question text is not allowed");
        }

        let header = match q_obj.get("header") {
            None | Some(Value::Null) => None,
            Some(Value::String(s)) => {
                let trimmed = s.trim();
                if trimmed.is_empty() || s.contains('\0') || s.len() > MAX_USER_QUESTION_HEADER_LEN
                {
                    return Err("User question header is invalid or exceeds size limit");
                }
                Some(trimmed.to_string())
            }
            Some(_) => return Err("User question header must be a string"),
        };

        let q_id = match q_obj.get("id") {
            None | Some(Value::Null) => format!("q{q_idx}"),
            Some(Value::String(s)) => validate_question_id_str(s)?,
            Some(_) => return Err("User question id must be a string"),
        };
        if !seen_ids.insert(q_id.clone()) {
            return Err("Duplicate user question id is not allowed");
        }

        let multi_select = match q_obj.get("multiSelect") {
            None | Some(Value::Null) => false,
            Some(Value::Bool(b)) => *b,
            Some(_) => return Err("User question multiSelect must be a boolean"),
        };
        let allow_free_text = match q_obj.get("allowFreeText") {
            None | Some(Value::Null) => true,
            Some(Value::Bool(b)) => *b,
            Some(_) => return Err("User question allowFreeText must be a boolean"),
        };

        let mut options = Vec::new();
        match q_obj.get("options") {
            None | Some(Value::Null) => {}
            Some(Value::Array(raw_opts)) => {
                if raw_opts.len() > MAX_USER_QUESTION_OPTIONS {
                    return Err("User question exceeds maximum option count");
                }
                let mut seen_opt_ids = HashSet::with_capacity(raw_opts.len());
                let mut seen_opt_labels = HashSet::with_capacity(raw_opts.len());
                for (o_idx, raw_opt) in raw_opts.iter().enumerate() {
                    let Some(opt_obj) = raw_opt.as_object() else {
                        return Err("Each user question option must be an object");
                    };
                    for key in opt_obj.keys() {
                        if !matches!(key.as_str(), "id" | "label" | "description") {
                            return Err("User question option contains unsupported fields");
                        }
                    }
                    let Some(label) = opt_obj.get("label").and_then(Value::as_str) else {
                        return Err("Each user question option requires a label string");
                    };
                    let label_trimmed = label.trim();
                    if label_trimmed.is_empty()
                        || label.contains('\0')
                        || label.len() > MAX_USER_QUESTION_OPTION_LABEL_LEN
                    {
                        return Err("User question option label is invalid or exceeds size limit");
                    }
                    if !seen_opt_labels.insert(label.to_string()) {
                        return Err("Duplicate user question option label is not allowed");
                    }
                    let description = match opt_obj.get("description") {
                        None | Some(Value::Null) => None,
                        Some(Value::String(s)) => {
                            let trimmed = s.trim();
                            if trimmed.is_empty()
                                || s.contains('\0')
                                || s.len() > MAX_USER_QUESTION_OPTION_DESC_LEN
                            {
                                return Err(
                                    "User question option description is invalid or exceeds size limit",
                                );
                            }
                            Some(trimmed.to_string())
                        }
                        Some(_) => return Err("User question option description must be a string"),
                    };
                    let opt_id = match opt_obj.get("id") {
                        None | Some(Value::Null) => format!("{q_id}_o{o_idx}"),
                        Some(Value::String(s)) => validate_question_id_str(s)?,
                        Some(_) => return Err("User question option id must be a string"),
                    };
                    if !seen_opt_ids.insert(opt_id.clone()) {
                        return Err("Duplicate user question option id is not allowed");
                    }
                    options.push(ValidatedAskUserQuestionOption {
                        id: opt_id,
                        label: label.to_string(),
                        description,
                    });
                }
            }
            Some(_) => return Err("User question options must be an array"),
        }

        if options.is_empty() && !allow_free_text {
            return Err("User question must define options or enable allowFreeText");
        }

        questions.push(ValidatedAskUserQuestion {
            id: q_id,
            question: q_text.to_string(),
            header,
            options,
            multi_select,
            allow_free_text,
        });
    }

    Ok(ValidatedAskUserQuestionInput { questions })
}

pub fn is_desktop_owner_actor(actor: &str) -> bool {
    actor.starts_with("desktop_owner:") || actor.starts_with("ssh_attach:")
}

pub fn is_mobile_standard_actor(actor: &str) -> bool {
    actor == "mobile:standard"
}

fn is_deciding_actor(actor: &str) -> bool {
    is_desktop_owner_actor(actor) || is_mobile_standard_actor(actor)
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
    allowed: Option<&[String]>,
    show_original: bool,
) -> Result<Vec<ListedApproval>, af_desk_db::DbError> {
    let records = db.list_session_tool_approvals_in_projects(
        session,
        status,
        allowed,
        &Utc::now().to_rfc3339(),
    )?;
    Ok(broker.listed(records, show_original))
}

pub async fn handle_route(
    method: &Method,
    trimmed: &str,
    ctx: &RouteRequest<'_>,
    broker: &Arc<ToolApprovalBroker>,
    read_scope: &(dyn Fn() -> crate::recall_scope::RecallProjectScope + Sync),
) -> Option<Response<Full<Bytes>>> {
    if *method == Method::GET && trimmed == "/tool-approvals" {
        let scope = read_scope();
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
        let broker = Arc::clone(broker);
        let show_original = is_deciding_actor(ctx.actor);
        let res = run_db(ctx.db, move |d| {
            list_approvals(
                d,
                &broker,
                session_filter.as_deref(),
                status_filter.as_deref(),
                scope.allowed_in(d)?.as_deref(),
                show_original,
            )
        })
        .await;
        return Some(match res {
            Ok(list) => with_no_store(json_response_opts(
                StatusCode::OK,
                &json!({ "approvals": list, "items": list }),
                ctx.csp_host,
                ctx.skip_csp,
            )),
            Err(err) => db_error_response_opts(err, ctx.csp_host, ctx.skip_csp),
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
        return Some(handle_decision(None, &approval_id, ctx, broker).await);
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
            let broker = Arc::clone(broker);
            let show_original = is_deciding_actor(ctx.actor);
            let res = run_db(ctx.db, move |d| {
                list_approvals(
                    d,
                    &broker,
                    Some(&session_id),
                    status_filter.as_deref(),
                    None,
                    show_original,
                )
            })
            .await;
            return Some(match res {
                Ok(list) => with_no_store(json_response_opts(
                    StatusCode::OK,
                    &json!({ "approvals": list, "items": list }),
                    ctx.csp_host,
                    ctx.skip_csp,
                )),
                Err(err) => db_error_response_opts(err, ctx.csp_host, ctx.skip_csp),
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
            return Some(handle_decision(Some(&session_id), &approval_id, ctx, broker).await);
        }
    }

    None
}

async fn handle_decision(
    expected_session_id: Option<&str>,
    approval_id: &str,
    ctx: &RouteRequest<'_>,
    broker: &Arc<ToolApprovalBroker>,
) -> Response<Full<Bytes>> {
    if !is_deciding_actor(ctx.actor) {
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
        Err(err) => return db_error_response_opts(err, ctx.csp_host, ctx.skip_csp),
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
            Ok(crate::stop_guard::enforce_stop_policy(
                d, host_mode, false, false,
            ))
        })
        .await;
        if let Err(stop_err) = crate::stop_guard::enforce_stop_run_db_result(stop_check) {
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
    let sid_prior = existing.session_id.clone();
    let decided = match run_db(ctx.db, move |d| {
        d.reject_if_prior_pm_work_attempt_session(&sid_prior)?;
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
        Err(err) => return db_error_response_opts(err, ctx.csp_host, ctx.skip_csp),
    };

    sync_db_events_and_notify(ctx.db, ctx.realtime).await;
    broker.notify_decided(&decided.approval_id);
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
    fn hard_deny_blocks_every_provider_credential_file_only() {
        let mut denied = 0;
        for descriptor in crate::providers::registered_descriptors() {
            for file in descriptor.credential_files() {
                for input in [
                    json!({"file_path": format!("/home/dev/{file}")}),
                    json!({"command": format!("cat ~/{file}")}),
                ] {
                    assert!(
                        check_tool_hard_deny("Bash", &input, None).is_some(),
                        "{input}"
                    );
                }
                denied += 1;
            }
            for dir in descriptor.settings_dirs() {
                let input = json!({"command": format!("ls ~/{dir}/skills")});
                assert!(
                    check_tool_hard_deny("Bash", &input, None).is_none(),
                    "{input}"
                );
            }
        }
        assert_ne!(denied, 0);
        let isolated = json!({"command": "cat /data/agy-gated/account-1/review/oauth_creds.json"});
        assert!(check_tool_hard_deny("Bash", &isolated, None).is_some());
    }

    #[test]
    fn hard_deny_blocks_sensitive_paths_and_traversal_before_ask() {
        for key in ["move_path", "movePath"] {
            for (target, denied) in [
                ("/etc/cron.d/x", true),
                ("../outside", true),
                ("/tmp/elsewhere/x", true),
                ("src/lib.rs", false),
            ] {
                let input = json!({"changes":[{"kind":{"type":"update", (key):target}}]});
                assert_eq!(
                    check_tool_hard_deny("Edit", &input, Some(Path::new("/tmp/ws"))).is_some(),
                    denied,
                    "{input}"
                );
            }
        }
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
    async fn request_approval_cancels_with_zero_rows_when_turn_or_desk_is_already_stopped() {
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
            shell_sandboxed: true,
            redact_for_record: Arc::new(|name, input| (name.to_string(), input.clone())),
            attempt: Arc::default(),
        };
        let tool_input = json!({ "command": "echo hi" });
        let request = || LiveToolApprovalInput {
            request_id: "req-blocked-by-stop",
            tool_name: "Bash",
            acp_kind: None,
            tool_input: &tool_input,
            security_warning: None,
            origin: ToolApprovalOrigin::Standard,
        };
        let (_stop, stopped) = watch::channel(true);
        let after_stop = ctx.request_approval(request(), Some(stopped)).await;
        db.set_estop_with_expired_approvals(true)
            .expect("enable estop");
        let after_estop = ctx.request_approval(request(), None).await;
        for verdict in [after_stop, after_estop] {
            assert_eq!(verdict, ToolApprovalVerdict::Cancelled);
        }
        assert!(
            db.list_session_tool_approvals(Some(&sess.id), None, "2026-12-07T10:00:01Z")
                .expect("list approvals")
                .is_empty()
        );
    }

    #[test]
    fn ask_user_question_input_normalizes_ids_and_maps_provider_answers() {
        let raw = json!({
            "questions": [
                {
                    "header": "설정 변경",
                    "question": "기존 설정을 유지할까요?",
                    "options": [
                        { "label": "유지", "description": "현재 값 보존" },
                        { "label": "변경" }
                    ],
                    "multiSelect": false
                },
                {
                    "id": "notes",
                    "question": "추가 메모를 입력할까요?",
                    "options": [
                        { "id": "none", "label": "없음" }
                    ],
                    "allowFreeText": false
                }
            ]
        });
        let parsed = parse_claude_ask_user_question_input(&raw).expect("valid ask_user_question");
        let db_qs = parsed.to_normalized_db_questions();
        assert_eq!(db_qs.len(), 2);
        assert_eq!(db_qs[0]["id"], "q0");
        assert_eq!(db_qs[0]["options"][0]["id"], "q0_o0");
        assert_eq!(db_qs[0]["options"][1]["id"], "q0_o1");
        assert_eq!(db_qs[0]["allowFreeText"], true);
        assert!(db_qs[0].get("allowCustom").is_none());
        assert_eq!(db_qs[1]["id"], "notes");
        assert_eq!(db_qs[1]["options"][0]["id"], "none");
        assert_eq!(db_qs[1]["allowFreeText"], false);

        let mut answers = BTreeMap::new();
        answers.insert("q0".to_string(), vec!["포트만 8080".to_string()]);
        answers.insert("notes".to_string(), vec!["none".to_string()]);
        let updated = parsed.build_updated_input(&answers).expect("updatedInput");
        assert_eq!(updated["answers"]["기존 설정을 유지할까요?"], "포트만 8080");
        assert_eq!(updated["answers"]["추가 메모를 입력할까요?"], "없음");
        assert_eq!(updated["questions"][0]["options"][0]["label"], "유지");
        assert!(updated["questions"][0].get("id").is_none());

        let mut disallowed_custom = BTreeMap::new();
        disallowed_custom.insert("q0".to_string(), vec!["q0_o0".to_string()]);
        disallowed_custom.insert("notes".to_string(), vec!["임의 텍스트".to_string()]);
        assert!(parsed.build_updated_input(&disallowed_custom).is_err());

        assert!(
            parse_claude_ask_user_question_input(&json!({
                "questions": [
                    {
                        "question": "dup",
                        "options": [{ "label": "A" }],
                        "allowCustom": true
                    }
                ]
            }))
            .is_err()
        );
        assert!(
            parse_claude_ask_user_question_input(&json!({
                "questions": [
                    { "question": "same", "options": [{ "label": "A" }] },
                    { "question": "same", "options": [{ "label": "B" }] }
                ]
            }))
            .is_err()
        );
        assert!(
            parse_claude_ask_user_question_input(&json!({
                "questions": [
                    { "question": "empty opts", "options": [], "allowFreeText": false }
                ]
            }))
            .is_err()
        );
    }

    #[tokio::test]
    async fn request_user_question_waiter_drop_by_turn_expiry_attributes_cancelled_not_user_denied()
    {
        let db = Arc::new(
            DeskDb::open_in_memory(Some(&af_desk_db::test_support::migrations_dir()))
                .expect("open memory db"),
        );
        let (sess, _) = db
            .create_session(
                &json!({
                    "role": "agent",
                    "provider": "claude",
                    "title": "Expiry Attribution",
                    "cwd": "/tmp"
                }),
                af_desk_db::UsageInitiatorKind::Unknown,
            )
            .expect("create session");
        db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO threads (session_id, id, created_at) VALUES (?1, 'th-exp', '2026-12-07T00:00:00Z')",
                [&sess.id],
            )?;
            conn.execute(
                "INSERT INTO turns (session_id, id, thread_id, status, started_at) VALUES (?1, 'turn-exp', 'th-exp', 'running', '2026-12-07T00:00:00Z')",
                [&sess.id],
            )?;
            Ok(())
        })
        .expect("seed turn");

        let broker = Arc::new(ToolApprovalBroker::default());
        broker.set_ttl_override(Some(Duration::from_secs(10)));
        let realtime = Arc::new(Batch4State::default());
        let ctx = TurnToolApprovalContext {
            db: Arc::clone(&db),
            broker: Arc::clone(&broker),
            realtime,
            session_id: sess.id.clone(),
            turn_id: "turn-exp".to_string(),
            provider: "claude".to_string(),
            public_project_id: None,
            cwd: Some(std::env::temp_dir()),
            execution_cwd: None,
            shell_sandboxed: true,
            redact_for_record: Arc::new(|name, input| (name.to_string(), input.clone())),
            attempt: Arc::default(),
        };

        let ctx_bg = ctx.clone();
        let handle = tokio::spawn(async move {
            ctx_bg
                .request_user_question(
                    "req-exp-attr-1",
                    &json!({
                        "questions": [
                            {
                                "header": "설정 변경",
                                "question": "기존 설정을 유지할까요?",
                                "options": [
                                    { "label": "유지" },
                                    { "label": "변경" }
                                ],
                                "multiSelect": false
                            }
                        ]
                    }),
                    None,
                    None,
                )
                .await
        });

        let deadline = tokio::time::Instant::now() + Duration::from_secs(3);
        loop {
            let has_row: bool = db
                .with_conn(|conn| {
                    let count: i64 = conn.query_row(
                        "SELECT COUNT(*) FROM inbox_items WHERE session_id = ?1 AND request_id = 'req-exp-attr-1' AND status = 'open'",
                        [&sess.id],
                        |r| r.get(0),
                    )?;
                    Ok(count == 1)
                })
                .expect("check inbox row");
            if has_row {
                break;
            }
            assert!(tokio::time::Instant::now() < deadline);
            tokio::time::sleep(Duration::from_millis(10)).await;
        }

        ctx.expire_all_pending_for_turn("turn_cancelled").await;

        let (_, verdict) = handle.await.expect("join question task");
        assert_eq!(verdict, ToolApprovalVerdict::Cancelled);

        let resolution_raw: String = db
            .with_conn(|conn| {
                conn.query_row(
                    "SELECT resolution FROM inbox_items WHERE session_id = ?1 AND request_id = 'req-exp-attr-1'",
                    [&sess.id],
                    |r| r.get(0),
                )
                .map_err(Into::into)
            })
            .expect("read resolution");
        let resolution: Value = serde_json::from_str(&resolution_raw).expect("parse resolution");
        assert_eq!(resolution["kind"], "expired");
        assert_eq!(resolution["reason"], "turn_cancelled");
    }

    fn running_turn_ctx(cwd: &Path, ttl: Duration) -> TurnToolApprovalContext {
        let db = Arc::new(
            DeskDb::open_in_memory(Some(&af_desk_db::test_support::migrations_dir()))
                .expect("open memory db"),
        );
        let (sess, _) = db
            .create_session(
                &json!({ "role": "agent", "provider": "claude", "title": "Waiting", "cwd": "/tmp" }),
                af_desk_db::UsageInitiatorKind::Unknown,
            )
            .expect("create session");
        db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO threads (session_id, id, created_at) VALUES (?1, 'th-1', '2026-12-07T00:00:00Z')",
                [&sess.id],
            )?;
            conn.execute(
                "INSERT INTO turns (session_id, id, thread_id, status, started_at) VALUES (?1, 'turn-1', 'th-1', 'running', '2026-12-07T00:00:00Z')",
                [&sess.id],
            )?;
            Ok(())
        })
        .expect("seed turn");
        let broker = Arc::new(ToolApprovalBroker::default());
        broker.set_ttl_override(Some(ttl));
        TurnToolApprovalContext {
            db,
            broker,
            realtime: Arc::new(Batch4State::default()),
            session_id: sess.id,
            turn_id: "turn-1".to_string(),
            provider: "claude".to_string(),
            public_project_id: None,
            cwd: Some(cwd.to_path_buf()),
            execution_cwd: None,
            shell_sandboxed: true,
            redact_for_record: Arc::new(|name, input| (name.to_string(), input.clone())),
            attempt: Arc::default(),
        }
    }

    async fn ask_user(ctx: TurnToolApprovalContext, as_question: bool) -> ToolApprovalVerdict {
        if as_question {
            let input = json!({
                "questions": [{ "question": "유지할까요?", "options": [{ "label": "유지" }] }]
            });
            return ctx
                .request_user_question("req-q", &input, None, None)
                .await
                .1;
        }
        ctx.request_approval(
            LiveToolApprovalInput {
                request_id: "req-a",
                tool_name: "Bash",
                acp_kind: None,
                tool_input: &json!({ "command": "echo hi" }),
                security_warning: None,
                origin: ToolApprovalOrigin::Standard,
            },
            None,
        )
        .await
    }

    async fn wait_until_asked(ctx: &TurnToolApprovalContext) {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(3);
        loop {
            let asked: i64 = ctx
                .db
                .with_conn(|conn| {
                    conn.query_row(
                        "SELECT (SELECT COUNT(*) FROM session_tool_approvals WHERE status = 'pending') \
                         + (SELECT COUNT(*) FROM inbox_items WHERE request_id = 'req-q' AND status = 'open')",
                        [],
                        |r| r.get(0),
                    )
                    .map_err(Into::into)
                })
                .expect("count waiting cards");
            if asked == 1 {
                break;
            }
            assert!(tokio::time::Instant::now() < deadline, "card never opened");
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }

    #[tokio::test]
    async fn workspace_lease_limit_does_not_run_while_its_owner_waits_for_the_user() {
        use crate::workspace_isolation::{
            LeaseAcquireOutcome, acquire_workspace_write_lease,
            acquire_workspace_write_lease_cancellable,
        };
        const LIMIT: Duration = Duration::from_millis(100);
        let cwd = std::env::temp_dir().join(format!("af-lease-ask-{}", new_uuid()));
        std::fs::create_dir_all(&cwd).expect("workspace");
        let owner = acquire_workspace_write_lease(&cwd).await;
        for as_question in [false, true] {
            let ctx = running_turn_ctx(&cwd, Duration::from_secs(60));
            let asking = tokio::spawn(ask_user(ctx.clone(), as_question));
            wait_until_asked(&ctx).await;

            let (stop_tx, mut stop_rx) = oneshot::channel();
            let waiting =
                acquire_workspace_write_lease_cancellable(&cwd, Some(&mut stop_rx), LIMIT, || {});
            tokio::pin!(waiting);
            assert!(
                tokio::time::timeout(LIMIT * 4, &mut waiting).await.is_err(),
                "the limit ran while the owner waited, as_question={as_question}"
            );
            stop_tx.send(()).expect("stop the waiting turn");
            assert!(matches!(
                tokio::time::timeout(LIMIT, waiting).await,
                Ok(LeaseAcquireOutcome::Cancelled)
            ));

            let resumed = acquire_workspace_write_lease_cancellable(&cwd, None, LIMIT, || {});
            tokio::pin!(resumed);
            assert!(
                tokio::time::timeout(LIMIT * 2, &mut resumed).await.is_err(),
                "the limit ran before the answer, as_question={as_question}"
            );
            ctx.expire_all_pending_for_turn("turn_cancelled").await;
            asking.await.expect("asking turn");
            assert!(matches!(
                tokio::time::timeout(LIMIT * 4, resumed).await,
                Ok(LeaseAcquireOutcome::TimedOut)
            ));
        }
        drop(owner);
        let _ = std::fs::remove_dir_all(&cwd);
    }

    #[tokio::test]
    async fn waiting_cards_expire_by_wall_clock_after_the_machine_sleeps() {
        const TTL: Duration = Duration::from_secs(3);
        for as_question in [false, true] {
            let ctx = running_turn_ctx(&std::env::temp_dir(), TTL);
            let asking = tokio::spawn(ask_user(ctx.clone(), as_question));
            wait_until_asked(&ctx).await;

            tokio::time::pause();
            std::thread::sleep(TTL);
            tokio::time::resume();

            let verdict = tokio::time::timeout(TTL / 2, asking)
                .await
                .expect("the turn kept waiting after the card expired")
                .expect("asking turn");
            assert!(
                matches!(verdict, ToolApprovalVerdict::Deny { .. }),
                "{verdict:?}"
            );
        }
    }

    #[tokio::test]
    async fn an_answer_the_cli_never_got_is_stored_as_a_provider_timeout() {
        const LIMIT: Duration = Duration::from_secs(3);
        let mut waiting = Vec::new();
        for ending in ["deadline", "late signal", "cli gave up", "listed first"] {
            let ctx = running_turn_ctx(&std::env::temp_dir(), Duration::from_secs(60));
            let (gave_up_tx, gave_up) = oneshot::channel();
            let asking = tokio::spawn({
                let ctx = ctx.clone();
                async move {
                    ctx.request_approval_while_cli_waits(
                        LiveToolApprovalInput {
                            request_id: "req-a",
                            tool_name: "Bash",
                            acp_kind: None,
                            tool_input: &json!({ "command": "echo hi" }),
                            security_warning: None,
                            origin: ToolApprovalOrigin::Standard,
                        },
                        None,
                        Some(CliPatience {
                            limit: Some(LIMIT),
                            gave_up,
                        }),
                    )
                    .await
                }
            });
            wait_until_asked(&ctx).await;
            let card = ctx
                .db
                .list_session_tool_approvals(None, None, &Utc::now().to_rfc3339())
                .expect("list")
                .remove(0);
            if ending != "listed first" {
                ctx.db
                    .decide_session_tool_approval(&DecideSessionToolApprovalInput {
                        approval_id: &card.approval_id,
                        expected_session_id: None,
                        decision: "approve",
                        decision_reason: None,
                        decided_by: "user",
                        action_hash: &card.action_hash,
                        now_rfc3339: &Utc::now().to_rfc3339(),
                    })
                    .expect("approve in time");
            }
            waiting.push((ending, ctx, card.approval_id, gave_up_tx, asking));
        }
        std::thread::sleep(LIMIT);
        let mut settling = Vec::new();
        for (ending, ctx, approval_id, gave_up_tx, asking) in waiting {
            match ending {
                "late signal" => ctx.broker.notify_decided(&approval_id),
                "cli gave up" => {
                    ctx.broker.notify_decided(&approval_id);
                    gave_up_tx.send(()).expect("still waiting");
                }
                "listed first" => {
                    ctx.db
                        .list_session_tool_approvals(None, None, &Utc::now().to_rfc3339())
                        .expect("list after the deadline");
                }
                _ => {}
            }
            settling.push((ending, ctx, approval_id, asking));
        }
        for (ending, ctx, approval_id, asking) in settling {
            let verdict = asking.await.expect("asking turn");
            assert!(
                matches!(verdict, ToolApprovalVerdict::Deny { .. }),
                "{ending}: {verdict:?}"
            );
            let row = ctx
                .db
                .get_session_tool_approval(&approval_id)
                .expect("read")
                .expect("row");
            assert_eq!(
                (
                    row.status.as_str(),
                    row.decision_reason.as_deref(),
                    row.decided_by.as_deref()
                ),
                ("expired", Some("provider_timeout"), Some("system:timeout")),
                "{ending}"
            );
        }
    }
}
