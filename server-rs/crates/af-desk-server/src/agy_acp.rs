use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;

use af_desk_db::validation::truncate_utf8_chars;
use af_protocol::pm_delegation::{
    ModelOrchestrationMode, OrchestrationCapability, PM_CONSULT_TOOL_NAME,
};
use af_redact::{
    is_sensitive_json_key, redact_sensitive_text_untruncated, redacted_marker, scan_secret_spans,
};
use futures_util::StreamExt;
use futures_util::stream::FuturesUnordered;
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::process::Command;
use tokio::sync::{oneshot, watch};

use crate::agy_account::{
    AGY_CLI_FORCE_FILE_TOKEN_STORAGE_ENV, AgyAccountIdentity, AgyAcpConnectionBinding,
    AgyIdentityBlockReason, AgyIdentitySource, AgyProfileKind, REVIEW_APP_DATA_DIR,
    REVIEW_HOME_DIR, acp_account_scope_key, compute_agy_profile_fingerprint,
};
use crate::agy_routing::{
    DecisionGate, ROUTING_SERVER_NAME, RoutingCall, RoutingMcpServer, RoutingToolset,
    is_any_routing_tool_call,
};
use crate::chat_attachments::{
    SavedChatAttachment, collect_attachment_parent_dirs, encode_base64,
    read_verified_image_attachment,
};
use crate::cli_output::{
    MAX_CLI_STDERR_BYTES, MAX_CLI_STDOUT_BYTES, MIN_PROGRESS_HEARTBEAT_INTERVAL,
    format_auth_required_message, format_usage_limit_message, push_activity_event,
    summarize_tool_input, text_indicates_rate_limit,
};
use crate::cli_turn_types::{
    CliProgressSignal, CliTurnError, CliUsageSnapshot, FileEvidenceSink, ParsedCliOutput,
    ProviderCliOutput, TeamResults, ToolProfile, TurnPermissionPolicy, TurnReply, UsagePrecision,
    UsageReport, UsageSnapshotSink, pgid_reap_grace_duration, turn_timeout_duration,
};
use crate::providers::acp_todos::AcpTodoReader;
use crate::providers::acp_tool_calls::AcpToolCallReader;
use crate::providers::agy_team::{
    APP_DATA_DIR_FLAG, AgyTeam, GEMINI_DIR_FLAG, KeptRecords, TeamEnd, brain_dir,
};
use crate::providers::agy_usage_probe::AgyProvenanceUsageCache;
pub use crate::providers::drivers::{ProcessGroupGuard, reap_child_process_group};
use crate::providers::drivers::{append_capped_chunk, finalize_capped_stream_bytes};
use crate::providers::live_progress::NormalizedProgressEvent;
use crate::providers::login_dirs::LoginDirs;
use crate::providers::team_records::TEAM_POLL_INTERVAL;
use crate::providers::{
    ExternalMcpAttachment, ModelOrchestrationQuery, ObservedNativeOrchestrationSignal,
    OrchestrationTransport, ProviderError, ProviderSession, ReadOnlyMcpAttachment,
    SessionWorkItemsMcpAttachment, SkillMcpAttachment, SupportedProvider, TurnExecutionEvidence,
    TurnExecutionEvidenceSink,
};
use crate::tool_approvals::{
    CliPatience, LiveToolApprovalInput, ToolApprovalOrigin, ToolApprovalVerdict,
    TurnToolApprovalContext, check_tool_hard_deny,
};
use crate::turn_control_wire::{
    DeliveryOutcome, DeliveryReceiver, DeliveryRequest, receive_delivery,
};

mod grok_ask_hook;
mod grok_session;

/// Arguments that start the agy agent as an ACP v1 stdio JSON-RPC server with one process per session.
pub const AGY_ACP_ARGS: [&str; 3] = ["acp", "--stdio", "--process-per-session"];
/// Environment keys removed from the agy ACP child so it uses the user's cached subscription login.
pub const AGY_ACP_STRIP_ENV_KEYS: [&str; 5] = [
    "AGY_ACP_FORCE_FILE_STORAGE",
    "AGY_CLI_FORCE_FILE_TOKEN_STORAGE",
    "AGY_ACP_CCPA_PROJECT",
    "AGY_ACP_ENABLE_OAUTH",
    "CHROME_CRASHPAD_PIPE_NAME",
];
/// The only ACP protocol version this client speaks.
pub const ACP_PROTOCOL_VERSION: u64 = 1;

const ACP_PROVIDER: &str = SupportedProvider::Agy.id();
pub(crate) const ACP_CLIENT_NAME: &str = "agentflow-desk";
pub(crate) const ACP_CLIENT_TITLE: &str = "Nara";
pub(crate) const ACP_CLIENT_VERSION: &str = "0.7.14";
pub(crate) const MAX_ACP_LINE_BYTES: usize = 4 * 1024 * 1024;
pub(crate) const MAX_ACP_ERROR_CHARS: usize = 2000;
const MAX_SEEN_TOOL_CALLS: usize = 256;
const MAX_TOOL_CALL_ID_CHARS: usize = 256;
const MAX_WAITING_APPROVALS: usize = 32;
const MAX_WAITING_COMMAND_CHARS: usize = 4096;

#[derive(Debug, Clone, PartialEq, Eq)]
struct ActiveToolCall {
    id: String,
    kind_noun: &'static str,
    summary: String,
}

fn tool_kind_noun(update: &Value) -> Option<&'static str> {
    let raw = update
        .get("kind")
        .and_then(Value::as_str)
        .map(str::trim)
        .map(str::to_ascii_lowercase)?;
    Some(match raw.as_str() {
        "execute" => "명령",
        "read" | "search" | "fetch" | "web" | "think" => "조회 작업",
        "edit" | "delete" | "move" => "편집 작업",
        _ => "도구 작업",
    })
}

fn is_terminal_tool_status(status: Option<&str>) -> bool {
    matches!(
        status,
        Some(
            "completed"
                | "done"
                | "succeeded"
                | "failed"
                | "errored"
                | "error"
                | "declined"
                | "denied"
                | "cancelled"
                | "canceled"
                | "interrupted"
                | "stopped"
                | "shutdown"
        )
    )
}
const ACP_STOP_REASONS: [&str; 5] = [
    "end_turn",
    "max_tokens",
    "max_turn_requests",
    "refusal",
    "cancelled",
];
const JSONRPC_METHOD_NOT_FOUND: i64 = -32601;
const SESSION_CANCEL_GRACE: Duration = Duration::from_millis(250);
const SESSION_CLOSE_GRACE: Duration = Duration::from_secs(2);
const CHILD_EXIT_GRACE: Duration = Duration::from_secs(2);
const STDERR_COLLECT_GRACE: Duration = Duration::from_millis(500);
const PLAN_MODE_ID: &str = "plan";
const DEFAULT_MODE_ID: &str = "default";
const SUPERVISED_SAFE_MODE_IDS: [&str; 1] = [DEFAULT_MODE_ID];
const MODEL_CONFIG_ID: &str = "model";
const MODE_CONFIG_ID: &str = "mode";
const THOUGHT_LEVEL_CONFIG_ID: &str = "thought_level";
const MODEL_PLACEHOLDER_PREFIX: &str = "MODEL_PLACEHOLDER_";
const READ_ONLY_TOOL_KINDS: [&str; 5] = ["read", "search", "think", "fetch", "web"];
const INTERACTION_TOOL_PREFIX: &str = "interaction_";
const ALLOW_ONCE_OR_REJECT_ONCE: [&str; 2] = ["allow_once", "reject_once"];
const ALLOW_ANY_OR_REJECT: [&str; 3] = ["allow_once", "allow_always", "reject_once"];
const REJECT_ONCE_ONLY: [&str; 1] = ["reject_once"];
const AGY_SECURITY_WARNING_META_KEY: &str = "agy.security.warning";

pub(crate) fn extract_acp_security_warning(params: &Value) -> Option<String> {
    let mut parts = Vec::new();
    let mut seen = HashSet::new();
    let mut saw_fallback = false;
    let mut push_meta = |meta: Option<&Value>| {
        let Some(raw) = meta.and_then(|m| m.get(AGY_SECURITY_WARNING_META_KEY)) else {
            return;
        };
        if let Some(warning) = crate::tool_approvals::parse_security_warning_value(raw) {
            if warning == crate::tool_approvals::DEFAULT_SECURITY_WARNING_FALLBACK {
                saw_fallback = true;
            } else if seen.insert(warning.clone()) {
                parts.push(warning);
            }
        }
    };
    push_meta(params.get("_meta"));
    push_meta(params.pointer("/toolCall/_meta"));
    if let Some(options) = params.get("options").and_then(Value::as_array) {
        for option in options {
            push_meta(option.get("_meta"));
        }
    }
    if !parts.is_empty() {
        Some(parts.join("; "))
    } else if saw_fallback {
        Some(crate::tool_approvals::DEFAULT_SECURITY_WARNING_FALLBACK.to_string())
    } else {
        None
    }
}

const MAX_EXECUTOR_ERROR_TAIL_BYTES: usize = 16 * 1024;
const MAX_DIAGNOSTICS: usize = 32;
const EXECUTOR_ERROR_PREFIXES: [&str; 3] = [
    "agent executor error:",
    "failed to construct executor:",
    "executor error:",
];
const GOOGLE_RPC_ERROR_STATUSES: [&str; 16] = [
    "CANCELLED",
    "UNKNOWN",
    "INVALID_ARGUMENT",
    "DEADLINE_EXCEEDED",
    "NOT_FOUND",
    "ALREADY_EXISTS",
    "PERMISSION_DENIED",
    "RESOURCE_EXHAUSTED",
    "FAILED_PRECONDITION",
    "ABORTED",
    "OUT_OF_RANGE",
    "UNIMPLEMENTED",
    "INTERNAL",
    "UNAVAILABLE",
    "DATA_LOSS",
    "UNAUTHENTICATED",
];
const USER_MESSAGE_MARKER: &str = "[User Message]\n";
const NON_USER_CONTEXT_PREFIXES: [&str; 7] = [
    "[Role & Workspace Context]",
    "[Previous Conversation Handoff]",
    "[Conversation Summary]",
    "[Shared Room Transcript]",
    "[Group Room Context]",
    "[Bot Instructions]",
    "[Turn Context]",
];
const RPC_ERROR_REASON_KEYS: [&str; 7] = [
    "reason",
    "message",
    "detail",
    "details",
    "description",
    "cause",
    "error",
];

/// Which agent's session rules an ACP turn follows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AcpDialect {
    Antigravity {
        asks_user: bool,
    },
    Grok {
        system_prompt: Option<String>,
        asks_user: bool,
        subagent_control: bool,
    },
}

impl AcpDialect {
    pub const fn has_subagent_control(&self) -> bool {
        matches!(
            self,
            Self::Grok {
                subagent_control: true,
                ..
            }
        )
    }

    pub const fn asks_user(&self) -> bool {
        match self {
            Self::Antigravity { asks_user } | Self::Grok { asks_user, .. } => *asks_user,
        }
    }

    pub const fn allows_interactive_prompts(
        &self,
        policy: crate::cli_turn_types::TurnPermissionPolicy,
        tool_profile: crate::cli_turn_types::ToolProfile,
    ) -> bool {
        match self {
            Self::Antigravity { asks_user } => {
                !matches!(tool_profile, crate::cli_turn_types::ToolProfile::NoTools)
                    && (matches!(
                        policy,
                        crate::cli_turn_types::TurnPermissionPolicy::Supervised
                    ) || (*asks_user
                        && matches!(
                            policy,
                            crate::cli_turn_types::TurnPermissionPolicy::WorkspaceAutoEdit
                        )))
            }
            Self::Grok { asks_user, .. } => {
                *asks_user
                    && !matches!(tool_profile, crate::cli_turn_types::ToolProfile::NoTools)
                    && !matches!(
                        policy,
                        crate::cli_turn_types::TurnPermissionPolicy::UnattendedReject
                            | crate::cli_turn_types::TurnPermissionPolicy::BotWorkspaceWrite
                    )
            }
        }
    }

    pub const fn allows_interactive_questions(&self) -> bool {
        false
    }
}

impl AcpTurnPlan {
    pub const fn asks_user(&self) -> bool {
        self.dialect.asks_user()
    }

    pub const fn allows_interactive_prompts(&self) -> bool {
        self.dialect
            .allows_interactive_prompts(self.permission_policy, self.tool_profile)
    }
}

/// One turn executed over ACP: the prompt, optional resume target, and session settings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AcpTurnPlan {
    pub dialect: AcpDialect,
    pub provider: SupportedProvider,
    pub private_store: bool,
    pub prompt: String,
    pub fallback_prompt: Option<String>,
    pub resume_session_id: Option<String>,
    pub surface_session_not_found: bool,
    pub model: Option<String>,
    pub effort: Option<String>,
    pub tool_profile: ToolProfile,
    pub permission_policy: TurnPermissionPolicy,
    pub web_url: bool,
    pub routing: Option<RoutingToolset>,
    pub readonly_mcp: Option<Box<ReadOnlyMcpAttachment>>,
    pub session_work_items_mcp: Option<Box<SessionWorkItemsMcpAttachment>>,
    pub lsp_bridge_mcp: Option<Box<crate::lsp_manager::bridge::LspBridgeMcpAttachment>>,
    pub inline_report_mcp: Option<Box<crate::inline_report_mcp::InlineReportMcpAttachment>>,
    pub fallback_todo_mcp: Option<Box<crate::providers::FallbackTodoMcpAttachment>>,
    pub question_mcp: Option<Box<SessionWorkItemsMcpAttachment>>,
    pub secret_request_mcp: Option<Box<crate::providers::SessionWorkItemsMcpAttachment>>,
    pub skill_mcp: Option<Box<SkillMcpAttachment>>,
    pub external_mcp: Option<Box<ExternalMcpAttachment>>,
    pub attachments: Vec<SavedChatAttachment>,
    pub extra_readable_dirs: Vec<PathBuf>,
    pub extra_attachment_roots: Vec<PathBuf>,
    pub require_inline_image: bool,
}

pub(crate) struct AcpTurnRequest<'a, 'g> {
    pub(crate) plan: &'a AcpTurnPlan,
    pub(crate) cwd: &'a Path,
    pub(crate) heartbeat_interval: Duration,
    pub(crate) usage_sink: Option<UsageSnapshotSink>,
    pub(crate) file_sink: Option<FileEvidenceSink>,
    pub(crate) evidence_sink: Option<TurnExecutionEvidenceSink>,
    pub(crate) cancel_rx: Option<tokio::sync::oneshot::Receiver<()>>,
    pub(crate) launch_gate: Option<&'g crate::providers::drivers::LaunchGate<'g>>,
    pub(crate) tool_approval: Option<crate::tool_approvals::TurnToolApprovalContext>,
    pub(crate) live_progress: Option<crate::providers::drivers::LiveProgressStreamConfig>,
    pub(crate) sandbox_host:
        Option<&'a crate::providers::agy_sandbox_profile::AgyPmSandboxHostContext>,
    pub(crate) clear_inherited_env: bool,
    pub(crate) auth_records: &'a AgyProvenanceUsageCache,
    pub(crate) chat_id: Option<String>,
    pub(crate) cli_process_tracker: Option<crate::providers::drivers::CliProcessTracker>,
    pub(crate) expected_session_identity: Option<AgyAccountIdentity>,
    pub(crate) disabled_providers: &'a [String],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PendingIdentityRejection {
    None,
    MissingUnverified,
    ConfirmedDifferent,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgyAcpIdentityGuard {
    pub expected_identity: Option<AgyAccountIdentity>,
    pub require_verified_on_reconnect: bool,
}

#[derive(Debug)]
enum AcpFailure {
    Rpc {
        code: i64,
        message: String,
        data: Option<Value>,
    },
    SessionNotFound {
        detail: String,
    },
    IdentityUnverified {
        reason: AgyIdentityBlockReason,
    },
    Exited,
    Silent(String),
    Protocol(String),
    InvalidVisualDecision(String),
    Io(std::io::Error),
}

impl AcpFailure {
    fn from_rpc_error(error: &Value) -> Self {
        Self::Rpc {
            code: error.get("code").and_then(Value::as_i64).unwrap_or(0),
            message: error
                .get("message")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
            data: error.get("data").filter(|data| !data.is_null()).cloned(),
        }
    }

    fn is_method_not_found(&self) -> bool {
        matches!(self, Self::Rpc { code, .. } if *code == JSONRPC_METHOD_NOT_FOUND)
    }

    fn is_rpc(&self) -> bool {
        matches!(self, Self::Rpc { .. })
    }

    fn describe(&self, stderr: &str) -> String {
        match self {
            Self::Rpc { message, data, .. } => {
                let detail = extract_rpc_error_data_text(data.as_ref()).unwrap_or_default();
                [message.trim(), detail.trim()]
                    .into_iter()
                    .filter(|part| !part.is_empty())
                    .collect::<Vec<_>>()
                    .join(" ")
            }
            Self::SessionNotFound { detail } => detail.clone(),
            Self::IdentityUnverified { reason } => reason.user_message().to_string(),
            Self::Exited => {
                let tail = tail_chars(stderr.trim(), MAX_ACP_ERROR_CHARS);
                if tail.is_empty() {
                    "agy acp 프로세스가 응답 전에 종료되었습니다".to_string()
                } else {
                    format!("agy acp 프로세스가 응답 전에 종료되었습니다: {tail}")
                }
            }
            Self::Silent(message)
            | Self::Protocol(message)
            | Self::InvalidVisualDecision(message) => message.clone(),
            Self::Io(err) => format!("agy acp 통신 오류: {err}"),
        }
    }
}

fn push_unique_text(out: &mut Vec<String>, remaining_chars: &mut usize, candidate: &str) {
    if *remaining_chars == 0 {
        return;
    }
    let trimmed = candidate.trim();
    if trimmed.is_empty() {
        return;
    }
    let bounded = truncate_utf8_chars(trimmed, *remaining_chars);
    let redacted = redact_sensitive_text_untruncated(bounded);
    let final_part = truncate_utf8_chars(redacted.trim(), *remaining_chars).to_string();
    if !final_part.is_empty() && !out.iter().any(|existing| existing == &final_part) {
        let len = final_part.chars().count();
        *remaining_chars = remaining_chars.saturating_sub(len);
        out.push(final_part);
    }
}

fn redacted_value_marker(value: &Value) -> String {
    let raw = match value {
        Value::String(text) => text.clone(),
        other => other.to_string(),
    };
    redacted_marker(truncate_utf8_chars(&raw, MAX_ACP_ERROR_CHARS))
}

fn collect_rpc_error_data_parts(
    value: &Value,
    out: &mut Vec<String>,
    remaining_chars: &mut usize,
    depth: usize,
) {
    if depth > 4 || out.len() >= 8 || *remaining_chars == 0 {
        return;
    }
    match value {
        Value::Null => {}
        Value::String(text) => push_unique_text(out, remaining_chars, text),
        Value::Number(num) => push_unique_text(out, remaining_chars, &num.to_string()),
        Value::Bool(flag) => push_unique_text(out, remaining_chars, &flag.to_string()),
        Value::Array(items) => {
            for item in items.iter().take(8) {
                if *remaining_chars == 0 {
                    break;
                }
                collect_rpc_error_data_parts(item, out, remaining_chars, depth + 1);
            }
        }
        Value::Object(map) => {
            let before = out.len();
            for key in RPC_ERROR_REASON_KEYS {
                if *remaining_chars == 0 {
                    break;
                }
                if let Some(val) = map.get(key) {
                    collect_rpc_error_data_parts(val, out, remaining_chars, depth + 1);
                }
            }
            for key in ["resetsAt", "resets_at"] {
                if *remaining_chars == 0 {
                    break;
                }
                if let Some(Value::String(ts)) = map.get(key) {
                    push_unique_text(out, remaining_chars, ts);
                }
            }
            if out.len() == before {
                for (key, val) in map.iter().take(8) {
                    if *remaining_chars == 0 || out.len() >= 8 {
                        break;
                    }
                    if is_sensitive_json_key(key) {
                        if !val.is_null() {
                            push_unique_text(
                                out,
                                remaining_chars,
                                &format!("{key}: {}", redacted_value_marker(val)),
                            );
                        }
                        continue;
                    }
                    let mut nested = Vec::new();
                    let mut nested_budget = (*remaining_chars).min(MAX_ACP_ERROR_CHARS);
                    collect_rpc_error_data_parts(val, &mut nested, &mut nested_budget, depth + 1);
                    if !nested.is_empty() {
                        push_unique_text(
                            out,
                            remaining_chars,
                            &format!("{key}: {}", nested.join("; ")),
                        );
                    }
                }
            }
        }
    }
}

fn extract_rpc_error_data_text(data: Option<&Value>) -> Option<String> {
    let value = data?;
    let mut parts = Vec::new();
    let mut remaining_chars = MAX_ACP_ERROR_CHARS;
    collect_rpc_error_data_parts(value, &mut parts, &mut remaining_chars, 0);
    (!parts.is_empty())
        .then(|| truncate_utf8_chars(&parts.join("; "), MAX_ACP_ERROR_CHARS).to_string())
}

fn tail_chars(text: &str, max_chars: usize) -> &str {
    let count = text.chars().count();
    if count <= max_chars {
        return text;
    }
    let (offset, _) = text
        .char_indices()
        .nth(count - max_chars)
        .unwrap_or((0, ' '));
    &text[offset..]
}

fn text_indicates_acp_model_restriction(lower: &str) -> bool {
    [
        "unsupported model",
        "model is not supported",
        "model not supported",
        "model not found",
        "model_not_found",
        "model not available",
        "model unavailable",
        "model access denied",
        "model restricted",
        "not enabled for your account",
        "does not have access to model",
        "unknown model",
        "invalid model",
        "플레이스홀더 모델",
    ]
    .iter()
    .any(|phrase| lower.contains(phrase))
}

fn text_indicates_acp_explicit_auth(lower: &str) -> bool {
    let words_match = lower
        .split(|ch: char| !ch.is_ascii_alphanumeric())
        .any(|word| {
            matches!(
                word,
                "unauthenticated"
                    | "unauthorized"
                    | "credential"
                    | "credentials"
                    | "reauthenticate"
            )
        });
    words_match
        || [
            "authentication required",
            "authentication failed",
            "failed to authenticate",
            "auth required",
            "auth failed",
            "auth error",
            "auth expired",
            "oauth session expired",
            "session expired",
            "could not be refreshed",
            "invalid_grant",
            "re-authenticate",
            "not logged in",
            "not signed in",
            "please log in",
            "please sign in",
            "login required",
            "log in required",
            "sign in required",
            "sign-in required",
            "invalid api key",
            "invalid x-api-key",
            "token expired",
            "expired token",
            "http 401",
            "401 unauthorized",
            "error: 401",
            "error 401",
            "no active login",
            "credentials not found",
        ]
        .iter()
        .any(|phrase| lower.contains(phrase))
}

fn text_indicates_acp_permission_denied(lower: &str) -> bool {
    let explicit_permission = [
        "permission_denied",
        "permission denied",
        "insufficient permissions",
        "workspace permission",
        "tool permission",
        "policy denied",
        "sandbox denied",
        "mode not supported",
        "unsupported mode",
        "unsupported permission mode",
        "permission mode not supported",
        "plan 모드를 에이전트가 지원하지 않습니다",
        "plan 모드 전환이 확인되지 않았습니다",
        "권한 모드를 더 강한 모드로 대체할 수 없습니다",
    ]
    .iter()
    .any(|phrase| lower.contains(phrase));
    if explicit_permission {
        return true;
    }
    let has_forbidden_or_403 = lower.contains("403 forbidden")
        || lower.contains("http 403")
        || lower.contains("error: 403")
        || lower.contains("error 403")
        || lower
            .split(|ch: char| !ch.is_ascii_alphanumeric())
            .any(|word| word == "forbidden");
    has_forbidden_or_403 && !text_indicates_acp_explicit_auth(lower)
}

fn text_indicates_acp_auth(lower: &str) -> bool {
    text_indicates_acp_explicit_auth(lower)
}

fn text_indicates_context_full(lower: &str) -> bool {
    [
        "context window",
        "context length",
        "maximum context",
        "prompt is too long",
        "too long",
        "token limit",
    ]
    .iter()
    .any(|phrase| lower.contains(phrase))
}

fn text_indicates_inline_media_budget_exceeded(lower: &str) -> bool {
    lower.contains("request inline media budget exceeded")
}

fn text_indicates_quota(lower: &str) -> bool {
    text_indicates_rate_limit(lower)
        || [
            "quota",
            "out of credits",
            "out of requests",
            "limit reached",
            "limit exceeded",
            "resource_exhausted",
        ]
        .iter()
        .any(|phrase| lower.contains(phrase))
}

fn text_indicates_timeout(lower: &str) -> bool {
    ["timed out", "timeout", "deadline exceeded"]
        .iter()
        .any(|phrase| lower.contains(phrase))
}

fn parse_iso_candidate(candidate: &str) -> Option<chrono::DateTime<chrono::Utc>> {
    if let Ok(parsed) = chrono::DateTime::parse_from_rfc3339(candidate) {
        return Some(parsed.with_timezone(&chrono::Utc));
    }
    chrono::NaiveDateTime::parse_from_str(candidate, "%Y-%m-%dT%H:%MZ")
        .ok()
        .map(|naive| naive.and_utc())
}

fn is_iso_prefix(bytes: &[u8]) -> bool {
    const SHAPE: &[u8] = b"dddd-dd-ddTdd:dd";
    bytes.len() >= SHAPE.len()
        && SHAPE.iter().zip(bytes).all(|(shape, byte)| match shape {
            b'd' => byte.is_ascii_digit(),
            other => other == byte,
        })
}

/// Extracts the first UTC ISO-8601 timestamp (`YYYY-MM-DDTHH:MM[:SS[.fff]]Z`) and normalizes it to milliseconds.
pub fn extract_iso_reset_timestamp(text: &str) -> Option<String> {
    let bytes = text.as_bytes();
    (0..bytes.len()).find_map(|start| {
        if (start > 0 && bytes[start - 1].is_ascii_digit()) || !is_iso_prefix(&bytes[start..]) {
            return None;
        }
        let window_end = (start + 32).min(bytes.len());
        let zulu = bytes[start..window_end].iter().position(|b| *b == b'Z')?;
        let candidate = text.get(start..=start + zulu)?;
        parse_iso_candidate(candidate)
            .map(|at| at.to_rfc3339_opts(chrono::SecondsFormat::Millis, true))
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AgyAcpErrorCategory {
    InlineMediaBudgetExceeded,
    QuotaExceeded,
    AuthExpired,
    ModelRestricted,
    PermissionDenied,
    ContextFull,
    Timeout,
    GeneralFailure,
}

pub fn classify_acp_error_category(raw: &str) -> AgyAcpErrorCategory {
    let redacted = redact_sensitive_text_untruncated(raw.trim());
    let reason = truncate_utf8_chars(&redacted, MAX_ACP_ERROR_CHARS);
    let lower = reason.to_ascii_lowercase();
    if text_indicates_inline_media_budget_exceeded(&lower) {
        return AgyAcpErrorCategory::InlineMediaBudgetExceeded;
    }
    if text_indicates_quota(&lower) {
        return AgyAcpErrorCategory::QuotaExceeded;
    }
    if text_indicates_acp_auth(&lower) {
        return AgyAcpErrorCategory::AuthExpired;
    }
    if text_indicates_acp_model_restriction(&lower) {
        return AgyAcpErrorCategory::ModelRestricted;
    }
    if text_indicates_context_full(&lower) {
        return AgyAcpErrorCategory::ContextFull;
    }
    if text_indicates_timeout(&lower) {
        return AgyAcpErrorCategory::Timeout;
    }
    if text_indicates_acp_permission_denied(&lower) {
        return AgyAcpErrorCategory::PermissionDenied;
    }
    AgyAcpErrorCategory::GeneralFailure
}

pub fn classify_acp_error_code(raw: &str) -> &'static str {
    classify_acp_error_text(raw, &[]).code
}

pub fn classify_acp_error_text(raw: &str, disabled_providers: &[String]) -> CliTurnError {
    let redacted = redact_sensitive_text_untruncated(raw.trim());
    let reason = truncate_utf8_chars(&redacted, MAX_ACP_ERROR_CHARS).to_string();
    let reason = if reason.is_empty() {
        "agy acp 실행 중 오류가 발생했습니다".to_string()
    } else {
        reason
    };
    match classify_acp_error_category(&reason) {
        AgyAcpErrorCategory::InlineMediaBudgetExceeded => CliTurnError::new(
            "inline_media_budget_exceeded",
            format!(
                "Antigravity 대화에 포함된 그림 용량 합계가 한도를 넘어 이어갈 수 없습니다: {reason}\n원래 그림 파일과 대화 기록은 지워지지 않았으며 자동으로 다시 보내지 않았습니다. 다음 메시지를 보내면 이전 그림은 빼고 글 기록만 넘겨 새 Antigravity 대화로 이어갑니다."
            ),
        ),
        AgyAcpErrorCategory::QuotaExceeded => {
            let mut error = CliTurnError::new(
                "usage_limit_reached",
                format_usage_limit_message(ACP_PROVIDER, &reason, disabled_providers),
            );
            error.resets_at = extract_iso_reset_timestamp(raw);
            error
        }
        AgyAcpErrorCategory::AuthExpired => CliTurnError::new(
            "auth_required",
            format_auth_required_message(ACP_PROVIDER, &reason),
        ),
        AgyAcpErrorCategory::ModelRestricted => CliTurnError::new("unsupported_model", reason),
        AgyAcpErrorCategory::ContextFull => CliTurnError::new(
            "context_full",
            format!(
                "Antigravity 대화 맥락이 너무 길어 이어갈 수 없습니다: {reason}\n새 대화를 시작해 다시 시도해주세요."
            ),
        ),
        AgyAcpErrorCategory::Timeout => CliTurnError::new("cli_timeout", reason),
        AgyAcpErrorCategory::PermissionDenied | AgyAcpErrorCategory::GeneralFailure => {
            CliTurnError::new("cli_failed", reason)
        }
    }
}

fn sanitize_non_secret_identity_value(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.len() > 256 || trimmed.contains("[REDACTED") {
        return None;
    }
    let scan = scan_secret_spans(trimmed);
    if scan.fail_closed || !scan.spans.is_empty() {
        return None;
    }
    if redact_sensitive_text_untruncated(trimmed) != trimmed {
        return None;
    }
    Some(trimmed.to_string())
}

pub fn extract_acp_non_secret_identity(value: &Value) -> Option<AgyAccountIdentity> {
    let containers = [
        value.pointer("/_meta/antigravity/account"),
        value.pointer("/_meta/antigravity/user"),
        value.get("account"),
    ];
    for container in containers.into_iter().flatten() {
        let Some(obj) = container.as_object() else {
            continue;
        };
        let subject = ["subject", "accountId", "id", "email"]
            .into_iter()
            .filter(|key| !is_sensitive_json_key(key))
            .find_map(|key| {
                obj.get(key)
                    .and_then(Value::as_str)
                    .and_then(sanitize_non_secret_identity_value)
            });
        let Some(subject) = subject else {
            continue;
        };
        let organization = ["organization", "org", "organizationId", "tenant", "domain"]
            .into_iter()
            .filter(|key| !is_sensitive_json_key(key))
            .find_map(|key| {
                obj.get(key)
                    .and_then(Value::as_str)
                    .and_then(sanitize_non_secret_identity_value)
            });
        return Some(AgyAccountIdentity {
            subject,
            organization,
            source: AgyIdentitySource::AcpSession,
        });
    }
    None
}

fn config_option_matches(option: &Value, config_id: &str) -> bool {
    option
        .get("id")
        .or_else(|| option.get("configId"))
        .and_then(Value::as_str)
        == Some(config_id)
}

fn find_config_option<'a>(setup: &'a Value, config_id: &str) -> Option<&'a Value> {
    if let Some(options) = setup.get("configOptions").and_then(Value::as_array)
        && let Some(option) = options
            .iter()
            .find(|option| config_option_matches(option, config_id))
    {
        return Some(option);
    }
    config_option_matches(setup, config_id).then_some(setup)
}

fn config_option_current_value(setup: &Value, config_id: &str) -> Option<String> {
    find_config_option(setup, config_id)?
        .get("currentValue")
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
        .map(ToString::to_string)
}

fn is_placeholder_model_key(value: &str) -> bool {
    value
        .trim()
        .get(..MODEL_PLACEHOLDER_PREFIX.len())
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case(MODEL_PLACEHOLDER_PREFIX))
}

fn push_config_option_value(values: &mut Vec<String>, config_id: &str, value: &str) {
    if value.is_empty() || (config_id == MODEL_CONFIG_ID && is_placeholder_model_key(value)) {
        return;
    }
    values.push(value.to_string());
}

fn config_option_values(setup: &Value, config_id: &str) -> Option<Vec<String>> {
    let option = find_config_option(setup, config_id)?;
    let mut values = Vec::new();
    for entry in option.get("options").and_then(Value::as_array)? {
        if let Some(value) = entry.get("value").and_then(Value::as_str) {
            push_config_option_value(&mut values, config_id, value);
        }
        for nested in entry
            .get("options")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            if let Some(value) = nested.get("value").and_then(Value::as_str) {
                push_config_option_value(&mut values, config_id, value);
            }
        }
    }
    Some(values)
}

fn direct_model_current_value(setup: &Value) -> Option<String> {
    setup
        .pointer("/models/currentModelId")
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
        .map(ToString::to_string)
}

fn available_model_ids(setup: &Value) -> Option<Vec<String>> {
    let entries = setup.pointer("/models/availableModels")?.as_array()?;
    Some(
        entries
            .iter()
            .filter_map(|model| {
                model
                    .get("modelId")
                    .or_else(|| model.get("id"))
                    .and_then(Value::as_str)
            })
            .filter(|id| !id.is_empty() && !is_placeholder_model_key(id))
            .map(ToString::to_string)
            .collect(),
    )
}

fn placeholder_model_in_value(value: &Value) -> Option<String> {
    [
        config_option_current_value(value, MODEL_CONFIG_ID),
        direct_model_current_value(value),
        value
            .get("currentModelId")
            .and_then(Value::as_str)
            .map(ToString::to_string),
        value
            .get("modelId")
            .and_then(Value::as_str)
            .map(ToString::to_string),
    ]
    .into_iter()
    .flatten()
    .find(|id| is_placeholder_model_key(id))
}

fn bound_model_in_value(value: &Value) -> Option<String> {
    placeholder_model_in_value(value)
        .or_else(|| config_option_current_value(value, MODEL_CONFIG_ID))
        .or_else(|| direct_model_current_value(value))
        .or_else(|| {
            value
                .get("currentModelId")
                .or_else(|| value.get("modelId"))
                .and_then(Value::as_str)
                .filter(|id| !id.is_empty())
                .map(ToString::to_string)
        })
}

fn verify_config_response_model(resp: &Value, config_id: &str) -> Result<(), AcpFailure> {
    let direct_placeholder = (config_id == MODEL_CONFIG_ID)
        .then(|| {
            resp.get("currentValue")
                .and_then(Value::as_str)
                .filter(|value| is_placeholder_model_key(value))
                .map(ToString::to_string)
        })
        .flatten();
    if let Some(placeholder) = placeholder_model_in_value(resp).or(direct_placeholder) {
        return Err(AcpFailure::Protocol(format!(
            "Antigravity 세션이 플레이스홀더 모델({placeholder})에 연결되어 작업을 계속할 수 없습니다."
        )));
    }
    Ok(())
}

fn available_mode_ids(setup: &Value) -> Vec<String> {
    setup
        .pointer("/modes/availableModes")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|mode| mode.get("id").and_then(Value::as_str))
        .map(ToString::to_string)
        .collect()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ModelSelection<'a> {
    Config {
        model: &'a str,
        thought_level: Option<&'a str>,
    },
    Direct(&'a str),
}

fn resolve_model_selection<'a>(
    model: &'a str,
    effort: Option<&'a str>,
    models: &[String],
    levels: &[String],
) -> ModelSelection<'a> {
    let lists = |values: &[String], wanted: &str| values.iter().any(|value| value == wanted);
    let lists_model = |wanted: &str| !is_placeholder_model_key(wanted) && lists(models, wanted);
    if lists_model(model) {
        return ModelSelection::Config {
            model,
            thought_level: effort.filter(|level| lists(levels, level)),
        };
    }
    if let Some((base, suffix)) = model.rsplit_once('-')
        && lists_model(base)
        && lists(levels, suffix)
    {
        return ModelSelection::Config {
            model: base,
            thought_level: Some(suffix),
        };
    }
    ModelSelection::Direct(model)
}

fn select_unique_option_id<'a>(params: &'a Value, kinds: &[&str]) -> Option<(&'a str, &'a str)> {
    let options = params.get("options")?.as_array()?;
    let option = kinds.iter().find_map(|kind| {
        options
            .iter()
            .find(|option| option.get("kind").and_then(Value::as_str) == Some(*kind))
    })?;
    let id = option.get("optionId")?.as_str()?;
    if id.trim().is_empty()
        || options
            .iter()
            .filter(|o| o.get("optionId").and_then(Value::as_str) == Some(id))
            .count()
            != 1
    {
        return None;
    }
    Some((option.get("kind")?.as_str()?, id))
}

fn reject_outcome(params: &Value) -> Value {
    select_unique_option_id(params, &REJECT_ONCE_ONLY).map_or_else(
        || json!({"outcome": "cancelled"}),
        |(_, id)| json!({"outcome": "selected", "optionId": id}),
    )
}

enum PermissionDecision {
    Allow(Value),
    AskUser,
    Deny(Value),
}

impl PermissionDecision {
    fn reject(params: &Value) -> Self {
        Self::Deny(reject_outcome(params))
    }

    fn allow_once(params: &Value) -> Self {
        Self::select(params, &ALLOW_ONCE_OR_REJECT_ONCE)
    }

    fn select(params: &Value, kinds: &[&str]) -> Self {
        let Some((kind, id)) = select_unique_option_id(params, kinds) else {
            return Self::Deny(json!({"outcome": "cancelled"}));
        };
        let outcome = json!({"outcome": "selected", "optionId": id});
        if kind == "reject_once" {
            Self::Deny(outcome)
        } else {
            Self::Allow(outcome)
        }
    }

    fn without_broker(self, params: &Value) -> Value {
        match self {
            Self::Deny(outcome) => outcome,
            Self::Allow(outcome) if extract_acp_security_warning(params).is_none() => outcome,
            Self::Allow(_) | Self::AskUser => reject_outcome(params),
        }
    }
}

fn starts_with_ignore_ascii_case(text: &str, prefix: &str) -> bool {
    text.len() >= prefix.len()
        && text.is_char_boundary(prefix.len())
        && text[..prefix.len()].eq_ignore_ascii_case(prefix)
}

fn is_interaction_tool_call(tool_call: &Value) -> bool {
    let tool_call_id = tool_call
        .get("toolCallId")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .trim();
    let kind = tool_call
        .get("kind")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .trim();
    starts_with_ignore_ascii_case(tool_call_id, INTERACTION_TOOL_PREFIX)
        || tool_call_id.eq_ignore_ascii_case("interaction")
        || starts_with_ignore_ascii_case(kind, INTERACTION_TOOL_PREFIX)
        || kind.eq_ignore_ascii_case("interaction")
}

fn default_policy_for_profile(profile: ToolProfile) -> TurnPermissionPolicy {
    match profile {
        ToolProfile::NoTools => TurnPermissionPolicy::UnattendedReject,
        ToolProfile::ReadOnlyExplorer => TurnPermissionPolicy::ReadOnly,
        ToolProfile::WriteWorker => TurnPermissionPolicy::WorkspaceAutoEdit,
    }
}

const BOT_WORKSPACE_WRITE_EDIT_KINDS: [&str; 4] = ["edit", "write", "delete", "move"];
const BOT_WORKSPACE_WRITE_READ_KINDS: [&str; 2] = ["read", "search"];

fn resolve_path_for_containment(target: &Path, base_cwd: &Path) -> Option<PathBuf> {
    let raw = target.to_string_lossy();
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.starts_with('~')
        || trimmed.starts_with('$')
        || trimmed.contains('%')
    {
        return None;
    }
    let joined = if target.is_absolute() {
        target.to_path_buf()
    } else {
        base_cwd.join(target)
    };
    if let Ok(canon) = std::fs::canonicalize(&joined) {
        return Some(canon);
    }
    let mut missing_tail: Vec<std::ffi::OsString> = Vec::new();
    let mut cur = joined.as_path();
    loop {
        if let Ok(meta) = std::fs::symlink_metadata(cur) {
            if meta.file_type().is_symlink() {
                return None;
            }
            let canon_parent = std::fs::canonicalize(cur).ok()?;
            let mut out = canon_parent;
            for part in missing_tail.iter().rev() {
                out.push(part);
            }
            return Some(out);
        }
        let name = cur.file_name()?;
        missing_tail.push(name.to_os_string());
        cur = cur.parent()?;
    }
}

fn path_is_within_root(target: &Path, root: &Path, base_cwd: &Path) -> bool {
    let Ok(canon_root) = std::fs::canonicalize(root) else {
        return false;
    };
    let Some(resolved) = resolve_path_for_containment(target, base_cwd) else {
        return false;
    };
    resolved == canon_root || resolved.starts_with(&canon_root)
}

fn lexically_normalized(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            std::path::Component::CurDir => {}
            std::path::Component::ParentDir => {
                if !out.pop() {
                    out.push(component);
                }
            }
            other => out.push(other),
        }
    }
    out
}

fn path_has_protected_component(target: &Path, base_cwd: &Path) -> bool {
    let touches_protected = |path: &Path, root: &Path| {
        path.strip_prefix(root).is_ok_and(|rel| {
            rel.components().any(|component| match component {
                std::path::Component::Normal(name) => {
                    crate::workspace_isolation::BOT_PROTECTED_PATH_NAMES
                        .iter()
                        .any(|protected| name.eq_ignore_ascii_case(protected))
                }
                std::path::Component::Prefix(_)
                | std::path::Component::RootDir
                | std::path::Component::CurDir
                | std::path::Component::ParentDir => false,
            })
        })
    };
    let literal = lexically_normalized(&if target.is_absolute() {
        target.to_path_buf()
    } else {
        base_cwd.join(target)
    });
    let canon_base = std::fs::canonicalize(base_cwd).ok();
    if touches_protected(&literal, base_cwd)
        || canon_base
            .as_deref()
            .is_some_and(|root| touches_protected(&literal, root))
    {
        return true;
    }
    let Some(canon_base) = canon_base else {
        return false;
    };
    resolve_path_for_containment(target, base_cwd)
        .is_some_and(|resolved| touches_protected(&resolved, &canon_base))
}

const BOT_PROTECTED_WALK_MAX_DEPTH: usize = 32;
const BOT_PROTECTED_WALK_MAX_ENTRIES: usize = 10_000;

fn directory_holds_protected_entry_within(
    dir: &Path,
    max_depth: usize,
    max_entries: usize,
    seen: &mut usize,
) -> bool {
    let mut stack: Vec<(PathBuf, usize)> = vec![(dir.to_path_buf(), 0)];
    while let Some((current, depth)) = stack.pop() {
        if !std::fs::symlink_metadata(&current).is_ok_and(|meta| meta.file_type().is_dir()) {
            return true;
        }
        let Ok(entries) = std::fs::read_dir(&current) else {
            return true;
        };
        for entry in entries {
            let Ok(entry) = entry else {
                return true;
            };
            *seen += 1;
            if *seen > max_entries {
                return true;
            }
            let name = entry.file_name();
            if crate::workspace_isolation::BOT_PROTECTED_PATH_NAMES
                .iter()
                .any(|protected| name.eq_ignore_ascii_case(protected))
            {
                return true;
            }
            let Ok(file_type) = entry.file_type() else {
                return true;
            };
            if file_type.is_dir() {
                if depth + 1 > max_depth {
                    return true;
                }
                stack.push((entry.path(), depth + 1));
            }
        }
    }
    false
}

const REMOVAL_GLOB_METACHARACTERS: [char; 4] = ['*', '?', '[', '{'];

fn removal_target_has_glob_component(target: &Path, base_cwd: &Path) -> bool {
    let lexical_base = lexically_normalized(base_cwd);
    let canon_base = std::fs::canonicalize(base_cwd).ok();
    let relative = if target.is_absolute() {
        target
            .strip_prefix(base_cwd)
            .or_else(|_| target.strip_prefix(&lexical_base))
            .ok()
            .or_else(|| {
                canon_base
                    .as_deref()
                    .and_then(|base| target.strip_prefix(base).ok())
            })
            .unwrap_or(target)
    } else {
        target
    };
    relative.components().any(|component| match component {
        std::path::Component::Normal(name) => name
            .to_str()
            .is_none_or(|name| name.contains(REMOVAL_GLOB_METACHARACTERS)),
        std::path::Component::Prefix(_)
        | std::path::Component::RootDir
        | std::path::Component::CurDir
        | std::path::Component::ParentDir => false,
    })
}

fn literal_path_within_workspace(target: &Path, base_cwd: &Path) -> Option<PathBuf> {
    let literal = lexically_normalized(&if target.is_absolute() {
        target.to_path_buf()
    } else {
        base_cwd.join(target)
    });
    let within = literal.starts_with(lexically_normalized(base_cwd))
        || std::fs::canonicalize(base_cwd)
            .ok()
            .is_some_and(|canon_base| literal.starts_with(canon_base));
    within.then_some(literal)
}

fn removal_walk_roots(target: &Path, base_cwd: &Path) -> Option<[PathBuf; 2]> {
    if removal_target_has_glob_component(target, base_cwd) {
        return None;
    }
    let literal = literal_path_within_workspace(target, base_cwd)?;
    let canonical = resolve_path_for_containment(target, base_cwd)?;
    Some([canonical, literal])
}

fn removal_root_holds_protected_entry(root: &Path, seen: &mut usize) -> bool {
    match std::fs::symlink_metadata(root) {
        Ok(meta) if meta.file_type().is_dir() => directory_holds_protected_entry_within(
            root,
            BOT_PROTECTED_WALK_MAX_DEPTH,
            BOT_PROTECTED_WALK_MAX_ENTRIES,
            seen,
        ),
        Ok(_) => false,
        Err(err) => err.kind() != std::io::ErrorKind::NotFound,
    }
}

fn removal_targets_hold_protected_entry(targets: &[PathBuf], base_cwd: &Path) -> bool {
    let mut roots: Vec<PathBuf> = Vec::new();
    for target in targets {
        let Some(target_roots) = removal_walk_roots(target, base_cwd) else {
            return true;
        };
        for root in target_roots {
            let resolved = std::fs::canonicalize(&root).unwrap_or(root);
            if !roots.contains(&resolved) {
                roots.push(resolved);
            }
        }
    }
    let walk = || {
        let mut seen = 0usize;
        roots
            .iter()
            .any(|root| removal_root_holds_protected_entry(root, &mut seen))
    };
    match tokio::runtime::Handle::try_current() {
        Ok(handle) if handle.runtime_flavor() == tokio::runtime::RuntimeFlavor::MultiThread => {
            tokio::task::block_in_place(walk)
        }
        _ => walk(),
    }
}

fn strip_file_uri_scheme_ci(raw: &str) -> Option<&str> {
    let prefix = raw.get(..7)?;
    if !prefix.eq_ignore_ascii_case("file://") {
        return None;
    }
    let rest = &raw[7..];
    let stripped = if rest
        .get(..9)
        .is_some_and(|head| head.eq_ignore_ascii_case("localhost"))
        && rest.as_bytes().get(9) == Some(&b'/')
    {
        &rest[9..]
    } else {
        rest
    };
    (!stripped.is_empty()).then_some(stripped)
}

fn normalize_acp_path_candidate(raw: &str, force_path_key: bool) -> Option<PathBuf> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    if !force_path_key && (trimmed.contains('\n') || trimmed.contains('\r')) {
        return None;
    }
    let lower = trimmed.to_ascii_lowercase();
    if lower.starts_with("http://") || lower.starts_with("https://") {
        return None;
    }
    if let Some(stripped) = strip_file_uri_scheme_ci(trimmed) {
        return Some(PathBuf::from(stripped));
    }
    let looks_like_path = trimmed == "~"
        || trimmed.starts_with('/')
        || trimmed.starts_with("./")
        || trimmed.starts_with("../")
        || trimmed.starts_with("~/")
        || trimmed.starts_with("~\\")
        || trimmed.starts_with('$')
        || trimmed.contains('/')
        || trimmed.contains('\\');
    if force_path_key || looks_like_path {
        Some(PathBuf::from(trimmed))
    } else {
        None
    }
}

fn is_acp_non_path_content_key(key: &str) -> bool {
    let lower = key.to_ascii_lowercase();
    matches!(
        lower.as_str(),
        "content"
            | "contents"
            | "new_string"
            | "old_string"
            | "newstring"
            | "oldstring"
            | "new_str"
            | "old_str"
            | "new_content"
            | "old_content"
            | "replacement"
            | "replacementcontent"
            | "replacement_content"
            | "targetcontent"
            | "target_content"
            | "codecontent"
            | "code_content"
            | "patch"
            | "diff"
            | "text"
            | "body"
            | "query"
            | "pattern"
            | "regex"
            | "glob"
            | "instruction"
            | "description"
            | "summary"
            | "message"
    )
}

fn is_acp_path_key(key: &str) -> bool {
    let lower = key.to_ascii_lowercase();
    matches!(
        lower.as_str(),
        "path"
            | "paths"
            | "file"
            | "files"
            | "file_path"
            | "filepath"
            | "target_file"
            | "targetfile"
            | "absolutepath"
            | "absolute_path"
            | "directorypath"
            | "directory_path"
            | "directory"
            | "dir"
            | "folder"
            | "destination"
            | "dest"
            | "new_path"
            | "newpath"
            | "old_path"
            | "oldpath"
            | "source"
            | "src"
            | "from"
            | "to"
            | "uri"
            | "cwd"
            | "root"
    )
}

fn collect_acp_paths_from_value(val: &Value, force_path_key: bool, out: &mut Vec<PathBuf>) {
    match val {
        Value::String(s) => {
            if let Some(p) = normalize_acp_path_candidate(s, force_path_key) {
                out.push(p);
            }
        }
        Value::Array(arr) => {
            for item in arr {
                collect_acp_paths_from_value(item, force_path_key, out);
            }
        }
        Value::Object(map) => {
            for (k, v) in map {
                if !force_path_key && is_acp_non_path_content_key(k) {
                    continue;
                }
                collect_acp_paths_from_value(v, force_path_key || is_acp_path_key(k), out);
            }
        }
        _ => {}
    }
}

fn extract_acp_tool_call_paths(tool_call: &Value) -> Vec<PathBuf> {
    let mut out = Vec::new();
    if let Some(locations) = tool_call.get("locations").and_then(Value::as_array) {
        for loc in locations {
            if let Some(p) = loc
                .get("path")
                .and_then(Value::as_str)
                .and_then(|s| normalize_acp_path_candidate(s, true))
            {
                out.push(p);
            }
        }
    }
    if let Some(raw_input) = tool_call.get("rawInput") {
        collect_acp_paths_from_value(raw_input, false, &mut out);
    }
    out
}

fn collect_acp_path_words(val: &Value, out: &mut Vec<PathBuf>) {
    match val {
        Value::String(text) => out.extend(
            text.split(|c: char| c.is_whitespace() || "'\"`;|&()<>=,".contains(c))
                .filter(|word| word.contains('/'))
                .map(PathBuf::from),
        ),
        Value::Array(items) => {
            for item in items {
                collect_acp_path_words(item, out);
            }
        }
        Value::Object(map) => {
            for (key, item) in map {
                if !is_acp_non_path_content_key(key) {
                    collect_acp_path_words(item, out);
                }
            }
        }
        _ => {}
    }
}

fn expand_home_prefix(path: &Path, home: Option<&Path>) -> PathBuf {
    home.and_then(|home| {
        ["~", "$HOME", "${HOME}"]
            .into_iter()
            .find_map(|prefix| path.strip_prefix(prefix).ok())
            .map(|rest| home.join(rest))
    })
    .unwrap_or_else(|| path.to_path_buf())
}

fn names_closed_login_dir(
    login_dirs: &LoginDirs,
    tool_call: &Value,
    cwd: &Path,
    home: Option<&Path>,
) -> bool {
    let mut targets = extract_acp_tool_call_paths(tool_call);
    collect_acp_path_words(&tool_call["rawInput"], &mut targets);
    targets
        .iter()
        .any(|target| login_dirs.blocks(&cwd.join(expand_home_prefix(target, home))))
}

pub fn permission_outcome_for_policy_with_context(
    profile: ToolProfile,
    policy: TurnPermissionPolicy,
    params: &Value,
    cwd: Option<&Path>,
    readable_dirs: &[PathBuf],
    allow_attachment_reads_for_no_tools: bool,
    allow_web_fetch_for_no_tools: bool,
) -> Value {
    baseline_permission(
        profile,
        policy,
        params,
        cwd,
        readable_dirs,
        allow_attachment_reads_for_no_tools,
        allow_web_fetch_for_no_tools,
    )
    .without_broker(params)
}

fn baseline_permission(
    profile: ToolProfile,
    policy: TurnPermissionPolicy,
    params: &Value,
    cwd: Option<&Path>,
    readable_dirs: &[PathBuf],
    allow_attachment_reads_for_no_tools: bool,
    allow_web_fetch_for_no_tools: bool,
) -> PermissionDecision {
    let tool_call = params.get("toolCall").unwrap_or(&Value::Null);
    let kind = tool_call
        .get("kind")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let is_interaction = is_interaction_tool_call(tool_call);
    let has_tool_call_id = tool_call
        .get("toolCallId")
        .and_then(Value::as_str)
        .is_some_and(|id| !id.trim().is_empty());
    if policy == TurnPermissionPolicy::UnattendedReject || empty_plan_permission(tool_call) {
        return PermissionDecision::reject(params);
    }
    if profile == ToolProfile::NoTools {
        if allow_web_fetch_for_no_tools
            && !is_interaction
            && has_tool_call_id
            && matches!(kind, "fetch" | "web")
        {
            return PermissionDecision::allow_once(params);
        }
        if allow_attachment_reads_for_no_tools
            && !is_interaction
            && has_tool_call_id
            && kind == "read"
            && let Some(base_cwd) = cwd
        {
            let target_paths = extract_acp_tool_call_paths(tool_call);
            if !target_paths.is_empty()
                && target_paths.iter().all(|target| {
                    readable_dirs
                        .iter()
                        .any(|dir| path_is_within_root(target, dir, base_cwd))
                })
            {
                return PermissionDecision::allow_once(params);
            }
        }
        return PermissionDecision::reject(params);
    }
    if policy == TurnPermissionPolicy::BotWorkspaceWrite {
        if is_interaction || !has_tool_call_id {
            return PermissionDecision::reject(params);
        }
        let Some(base_cwd) = cwd else {
            return PermissionDecision::reject(params);
        };
        if matches!(kind, "think" | "fetch" | "web") {
            return PermissionDecision::allow_once(params);
        }
        let target_paths = extract_acp_tool_call_paths(tool_call);
        if BOT_WORKSPACE_WRITE_EDIT_KINDS.contains(&kind) {
            let all_contained = !target_paths.is_empty()
                && target_paths.iter().all(|target| {
                    path_is_within_root(target, base_cwd, base_cwd)
                        && literal_path_within_workspace(target, base_cwd).is_some()
                        && !path_has_protected_component(target, base_cwd)
                })
                && !(matches!(kind, "delete" | "move")
                    && removal_targets_hold_protected_entry(&target_paths, base_cwd));
            return if all_contained {
                PermissionDecision::allow_once(params)
            } else {
                PermissionDecision::reject(params)
            };
        }
        if BOT_WORKSPACE_WRITE_READ_KINDS.contains(&kind) {
            let all_allowed = !target_paths.is_empty()
                && target_paths.iter().all(|target| {
                    path_is_within_root(target, base_cwd, base_cwd)
                        || readable_dirs
                            .iter()
                            .any(|dir| path_is_within_root(target, dir, base_cwd))
                });
            return if all_allowed {
                PermissionDecision::allow_once(params)
            } else {
                PermissionDecision::reject(params)
            };
        }
        return PermissionDecision::reject(params);
    }
    if profile == ToolProfile::ReadOnlyExplorer || policy == TurnPermissionPolicy::ReadOnly {
        if is_interaction || !has_tool_call_id || !READ_ONLY_TOOL_KINDS.contains(&kind) {
            return PermissionDecision::reject(params);
        }
        if matches!(kind, "think" | "fetch" | "web") {
            return PermissionDecision::allow_once(params);
        }
        if let Some(base_cwd) = cwd {
            let target_paths = extract_acp_tool_call_paths(tool_call);
            if target_paths.is_empty() {
                if kind == "search" {
                    return PermissionDecision::allow_once(params);
                }
                return PermissionDecision::reject(params);
            }
            let all_allowed = target_paths.iter().all(|target| {
                path_is_within_root(target, base_cwd, base_cwd)
                    || readable_dirs
                        .iter()
                        .any(|dir| path_is_within_root(target, dir, base_cwd))
            });
            return if all_allowed {
                PermissionDecision::allow_once(params)
            } else {
                PermissionDecision::reject(params)
            };
        }
        return PermissionDecision::allow_once(params);
    }
    if policy == TurnPermissionPolicy::Supervised
        && profile != ToolProfile::NoTools
        && !is_interaction
        && has_tool_call_id
        && kind == "read"
    {
        let fallback_cwd = Path::new("/");
        let base_cwd = cwd.unwrap_or(fallback_cwd);
        let target_paths = extract_acp_tool_call_paths(tool_call);
        if !target_paths.is_empty()
            && target_paths.iter().all(|target| {
                (cwd.is_some() || target.is_absolute())
                    && readable_dirs
                        .iter()
                        .any(|dir| path_is_within_root(target, dir, base_cwd))
            })
        {
            return PermissionDecision::allow_once(params);
        }
    }
    if is_interaction {
        return PermissionDecision::Deny(json!({ "outcome": "cancelled" }));
    }
    if !has_tool_call_id {
        return PermissionDecision::reject(params);
    }
    match policy {
        TurnPermissionPolicy::FullBypass => {
            PermissionDecision::select(params, &ALLOW_ANY_OR_REJECT)
        }
        TurnPermissionPolicy::WorkspaceAutoEdit => PermissionDecision::allow_once(params),
        TurnPermissionPolicy::Supervised => PermissionDecision::AskUser,
        TurnPermissionPolicy::ReadOnly
        | TurnPermissionPolicy::UnattendedReject
        | TurnPermissionPolicy::BotWorkspaceWrite => PermissionDecision::reject(params),
    }
}

fn acp_tool_identity(tool_call: &Value) -> (&str, Option<&str>) {
    let field = |key: &str| {
        tool_call
            .pointer(key)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
    };
    let acp_kind = field("/kind");
    let mcp_tool = field("/_meta/mcp/tool");
    let name = field("/name");
    let title = field("/title");
    (
        mcp_tool.or(name).or(title).or(acp_kind).unwrap_or_default(),
        acp_kind,
    )
}

fn empty_plan_permission(tool_call: &Value) -> bool {
    let (name, kind) = acp_tool_identity(tool_call);
    let input = &tool_call["rawInput"];
    af_desk_db::validation::validate_plan_tool(name, kind, input).is_err()
        || tool_call
            .get("name")
            .and_then(Value::as_str)
            .is_some_and(|declared| {
                declared != name
                    && af_desk_db::validation::validate_plan_tool(declared, None, input).is_err()
            })
}

fn extract_acp_tool_approval_fields(
    request_id: &Value,
    tool_call: &Value,
) -> (String, String, Option<String>, Value) {
    let tool_call_id = tool_call
        .get("toolCallId")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("");
    let req_id_str = match request_id {
        Value::String(s) => s.trim().to_string(),
        other => other.to_string(),
    };
    let unique_req_id = if tool_call_id.is_empty() {
        req_id_str
    } else {
        format!("{req_id_str}:{tool_call_id}")
    };
    let (tool_name, acp_kind) = acp_tool_identity(tool_call);
    let mut input_obj = match tool_call.get("rawInput") {
        Some(Value::Object(map)) => map.clone(),
        Some(other) if !other.is_null() => {
            let mut m = serde_json::Map::new();
            m.insert("rawInput".to_string(), other.clone());
            m
        }
        _ => serde_json::Map::new(),
    };
    if let Some(locs) = tool_call.get("locations")
        && !locs.is_null()
        && !input_obj.contains_key("locations")
    {
        input_obj.insert("locations".to_string(), locs.clone());
    }
    (
        unique_req_id,
        tool_name.to_owned(),
        acp_kind.map(str::to_owned),
        Value::Object(input_obj),
    )
}

/// Computes the non-interactive ACP `session/request_permission` response for `profile` and `policy`.
#[cfg(any(test, feature = "test-support"))]
pub fn permission_outcome_for_policy(
    profile: ToolProfile,
    policy: TurnPermissionPolicy,
    params: &Value,
) -> Value {
    permission_outcome_for_policy_with_context(profile, policy, params, None, &[], false, false)
}

#[cfg(test)]
fn permission_outcome(profile: ToolProfile, params: &Value) -> Value {
    permission_outcome_for_policy(profile, default_policy_for_profile(profile), params)
}

fn strip_prefix_ignore_ascii_case<'a>(text: &'a str, prefix: &str) -> Option<&'a str> {
    let head = text.get(..prefix.len())?;
    head.eq_ignore_ascii_case(prefix)
        .then_some(&text[prefix.len()..])
}

fn starts_with_http_4xx_5xx(rest: &str) -> bool {
    let bytes = rest.trim_start().as_bytes();
    bytes.len() >= 3
        && matches!(bytes[0], b'4' | b'5')
        && bytes[1].is_ascii_digit()
        && bytes[2].is_ascii_digit()
        && !bytes.get(3).is_some_and(u8::is_ascii_digit)
}

fn starts_with_google_rpc_error_status(rest: &str) -> bool {
    GOOGLE_RPC_ERROR_STATUSES.iter().any(|status| {
        let Some(after) = strip_prefix_ignore_ascii_case(rest, status) else {
            return false;
        };
        if after
            .chars()
            .next()
            .is_some_and(|ch| ch.is_ascii_alphanumeric() || ch == '_')
        {
            return false;
        }
        strip_prefix_ignore_ascii_case(after.trim_start(), "(code ").is_some_and(|code_rest| {
            code_rest
                .trim_start()
                .as_bytes()
                .first()
                .is_some_and(u8::is_ascii_digit)
        })
    })
}

fn is_standalone_bare_request_failed_frame(rest: &str) -> bool {
    if rest.contains('\n') {
        return false;
    }
    if let Some(after) = strip_prefix_ignore_ascii_case(rest, "request failed with status ") {
        let code_part = after.trim_start();
        if !starts_with_http_4xx_5xx(code_part) {
            return false;
        }
        let tail = code_part[3..].trim();
        return tail.is_empty() || tail == "." || tail.starts_with(':');
    }
    if let Some(after) =
        strip_prefix_ignore_ascii_case(rest, "request failed with empty body (code ")
    {
        let code_part = after.trim_start();
        if !starts_with_http_4xx_5xx(code_part) {
            return false;
        }
        let Some(after_paren) = code_part[3..].trim_start().strip_prefix(')') else {
            return false;
        };
        let tail = after_paren.trim();
        return tail.is_empty() || tail == "." || tail.starts_with(':');
    }
    false
}

fn starts_with_request_failed_label(rest: &str) -> bool {
    if let Some(after) = strip_prefix_ignore_ascii_case(rest, "request failed (code ") {
        return starts_with_http_4xx_5xx(after);
    }
    if let Some(after) = strip_prefix_ignore_ascii_case(rest, "request failed with status ") {
        return starts_with_http_4xx_5xx(after);
    }
    if let Some(after) =
        strip_prefix_ignore_ascii_case(rest, "request failed with empty body (code ")
    {
        return starts_with_http_4xx_5xx(after);
    }
    false
}

fn starts_with_executor_error_label(after_warning: &str) -> bool {
    let rest = after_warning
        .strip_prefix('\u{fe0f}')
        .unwrap_or(after_warning)
        .trim_start();
    EXECUTOR_ERROR_PREFIXES
        .iter()
        .any(|prefix| starts_with_ignore_ascii_case(rest, prefix))
        || starts_with_google_rpc_error_status(rest)
        || starts_with_request_failed_label(rest)
}

fn has_closing_fence(rest: &str, fence_byte: u8, min_len: usize) -> bool {
    rest.split_inclusive('\n')
        .any(|line| is_fence_close(line, fence_byte, min_len))
}

fn markdown_code_ranges(text: &str) -> Vec<(usize, usize)> {
    let mut ranges = Vec::new();
    let bytes = text.as_bytes();
    let mut idx = 0;
    while idx < bytes.len() {
        let at_line_start = idx == 0 || bytes[idx - 1] == b'\n';
        if at_line_start {
            let line_end = text[idx..].find('\n').map_or(text.len(), |n| idx + n + 1);
            let line = &text[idx..line_end];
            if let Some((fence_byte, fence_len)) = parse_fence_open(line)
                && has_closing_fence(&text[line_end..], fence_byte, fence_len)
            {
                let start = idx;
                idx = line_end;
                while idx < bytes.len() {
                    let next_end = text[idx..].find('\n').map_or(text.len(), |n| idx + n + 1);
                    let next_line = &text[idx..next_end];
                    idx = next_end;
                    if is_fence_close(next_line, fence_byte, fence_len) {
                        break;
                    }
                }
                ranges.push((start, idx));
                continue;
            }
        }
        if bytes[idx] == b'`' {
            let tick_len = bytes[idx..]
                .iter()
                .take_while(|byte| **byte == b'`')
                .count();
            let span_limit = text[idx + tick_len..]
                .find("\n\n")
                .map_or(text.len(), |n| idx + tick_len + n);
            if let Some(close_rel) =
                find_matching_backtick_run(&text[idx + tick_len..span_limit], tick_len)
            {
                let end = idx + tick_len + close_rel;
                ranges.push((idx, end));
                idx = end;
            } else {
                idx += tick_len;
            }
            continue;
        }
        match text[idx..].find(['`', '\n']) {
            Some(rel) => {
                let next = idx + rel;
                idx = if bytes[next] == b'\n' { next + 1 } else { next };
            }
            None => break,
        }
    }
    ranges
}

fn in_code_ranges(ranges: &[(usize, usize)], idx: usize) -> bool {
    ranges
        .iter()
        .any(|(start, end)| idx >= *start && idx < *end)
}

pub fn extract_executor_error_frame(text: &str) -> Option<String> {
    let warning_len = '\u{26a0}'.len_utf8();
    let code_ranges = markdown_code_ranges(text);
    for (idx, _) in text.rmatch_indices('\u{26a0}') {
        if in_code_ranges(&code_ranges, idx)
            || !starts_with_executor_error_label(&text[idx + warning_len..])
        {
            continue;
        }
        let before = &text[..idx];
        let tail = text[idx..].trim();
        let is_full_frame = before.trim().is_empty();
        let is_trailing_frame = !tail.contains("\n\n");
        if is_full_frame || is_trailing_frame {
            return Some(truncate_utf8_chars(tail, MAX_ACP_ERROR_CHARS).to_string());
        }
    }
    let leading_ws = text.len() - text.trim_start().len();
    let trimmed = text.trim();
    if !trimmed.is_empty()
        && !in_code_ranges(&code_ranges, leading_ws)
        && is_standalone_bare_request_failed_frame(trimmed)
    {
        return Some(truncate_utf8_chars(trimmed, MAX_ACP_ERROR_CHARS).to_string());
    }
    None
}

fn find_matching_backtick_run(rest: &str, tick_len: usize) -> Option<usize> {
    let bytes = rest.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'`' {
            let start = i;
            while i < bytes.len() && bytes[i] == b'`' {
                i += 1;
            }
            if i - start == tick_len {
                return Some(i);
            }
        } else {
            i += 1;
        }
    }
    None
}

fn parse_fence_open(line: &str) -> Option<(u8, usize)> {
    let trimmed = line.trim_start_matches([' ', '\t']);
    let fence_byte = *trimmed.as_bytes().first()?;
    if fence_byte != b'`' && fence_byte != b'~' {
        return None;
    }
    let fence_len = trimmed
        .bytes()
        .take_while(|byte| *byte == fence_byte)
        .count();
    if fence_len < 3 {
        return None;
    }
    if fence_byte == b'`' && trimmed[fence_len..].contains('`') {
        return None;
    }
    Some((fence_byte, fence_len))
}

fn is_fence_close(line: &str, fence_byte: u8, min_len: usize) -> bool {
    let trimmed = line.trim_start_matches([' ', '\t']);
    let close_len = trimmed
        .bytes()
        .take_while(|byte| *byte == fence_byte)
        .count();
    close_len >= min_len && trimmed[close_len..].trim().is_empty()
}

fn slash_command_token_len(after_slash: &str) -> Option<usize> {
    let mut chars = after_slash.chars();
    let first = chars.next()?;
    if !first.is_ascii_alphabetic() {
        return None;
    }
    let token_len = after_slash
        .bytes()
        .take_while(|byte| byte.is_ascii_alphanumeric() || *byte == b'-' || *byte == b'_')
        .count();
    let tail = &after_slash[token_len..];
    match tail.chars().next() {
        Some('/' | '\\' | '@' | '=') => return None,
        Some('.')
            if tail[1..]
                .chars()
                .next()
                .is_some_and(|ch| ch.is_ascii_alphanumeric() || ch == '_') =>
        {
            return None;
        }
        _ => {}
    }
    Some(token_len)
}

fn escape_slash_tokens_in_plain_slice(slice: &str, base_prev: Option<char>, out: &mut String) {
    let mut idx = 0;
    let bytes = slice.as_bytes();
    while idx < bytes.len() {
        if bytes[idx] == b'/' {
            let prev_char = if idx == 0 {
                base_prev
            } else {
                slice[..idx].chars().next_back()
            };
            let valid_prefix = prev_char.is_none_or(|ch| {
                ch.is_whitespace() || matches!(ch, '(' | '[' | '{' | '"' | '\'' | '“' | '‘')
            });
            if valid_prefix && let Some(tok_len) = slash_command_token_len(&slice[idx + 1..]) {
                let token_end = idx + 1 + tok_len;
                out.push('`');
                out.push_str(&slice[idx..token_end]);
                out.push('`');
                idx = token_end;
                continue;
            }
            out.push('/');
            idx += 1;
            continue;
        }
        match slice[idx..].find('/') {
            Some(rel) => {
                let next = idx + rel;
                out.push_str(&slice[idx..next]);
                idx = next;
            }
            None => {
                out.push_str(&slice[idx..]);
                break;
            }
        }
    }
}

fn escape_bare_slash_tokens(text: &str) -> String {
    let code_ranges = markdown_code_ranges(text);
    let mut out = String::with_capacity(text.len());
    let mut cursor = 0;
    for (start, end) in code_ranges {
        if cursor < start {
            let base_prev = text[..cursor].chars().next_back();
            escape_slash_tokens_in_plain_slice(&text[cursor..start], base_prev, &mut out);
        }
        out.push_str(&text[start..end]);
        cursor = end;
    }
    if cursor < text.len() {
        let base_prev = text[..cursor].chars().next_back();
        escape_slash_tokens_in_plain_slice(&text[cursor..], base_prev, &mut out);
    }
    out
}

fn user_words(prompt: &str) -> &str {
    let words = prompt
        .rsplit_once("\n[User Message]\n")
        .map_or(prompt, |(_, words)| words);
    words.strip_prefix(USER_MESSAGE_MARKER).unwrap_or(words)
}

pub fn guard_non_user_slash_commands(prompt: &str) -> String {
    if prompt.starts_with(USER_MESSAGE_MARKER) {
        return prompt.to_string();
    }
    let has_context_header = NON_USER_CONTEXT_PREFIXES
        .iter()
        .any(|prefix| prompt.starts_with(prefix));
    if !has_context_header {
        return prompt.to_string();
    }
    if let Some(pos) = prompt.rfind("\n[User Message]\n") {
        let split_at = pos + 1;
        let mut guarded = escape_bare_slash_tokens(&prompt[..split_at]);
        guarded.push_str(&prompt[split_at..]);
        return guarded;
    }
    escape_bare_slash_tokens(prompt)
}

fn json_i64_field(obj: &Value, key: &str) -> i64 {
    obj.get(key)
        .and_then(|value| value.as_i64().or_else(|| value.as_f64().map(|f| f as i64)))
        .unwrap_or(0)
        .max(0)
}

fn json_i64_field_opt(obj: &Value, keys: &[&str]) -> Option<i64> {
    keys.iter().find_map(|key| {
        obj.get(*key)
            .and_then(|value| value.as_i64().or_else(|| value.as_f64().map(|f| f as i64)))
            .map(|n| n.max(0))
    })
}

#[derive(Debug, Clone, Copy, Default)]
pub(super) struct AgentCapabilities {
    can_load: bool,
    can_resume: bool,
    can_close: bool,
    pub(super) can_image_prompt: bool,
}

impl AgentCapabilities {
    pub(super) fn from_init(init: &Value) -> Self {
        let is_advertised =
            |val: Option<&Value>| matches!(val, Some(Value::Bool(true) | Value::Object(_)));
        Self {
            can_load: init
                .pointer("/agentCapabilities/loadSession")
                .and_then(Value::as_bool)
                == Some(true),
            can_resume: is_advertised(
                init.pointer("/agentCapabilities/sessionCapabilities/resume"),
            ),
            can_close: is_advertised(init.pointer("/agentCapabilities/sessionCapabilities/close")),
            can_image_prompt: init
                .pointer("/agentCapabilities/promptCapabilities/image")
                .and_then(Value::as_bool)
                == Some(true),
        }
    }
}

struct RoutingAttachment {
    server_entry: Value,
    control_tools: Vec<&'static str>,
    lookup_tools: Vec<&'static str>,
    hidden_tools: Vec<&'static str>,
    gate: DecisionGate,
    decision: Option<RoutingCall>,
}

impl RoutingAttachment {
    pub fn new(server: &RoutingMcpServer) -> Self {
        Self {
            server_entry: server.acp_server_entry(),
            control_tools: server.control_tool_names(),
            lookup_tools: server.lookup_tool_names(),
            hidden_tools: server.hidden_tool_names(),
            gate: server.decision_gate(),
            decision: None,
        }
    }

    fn session_fields(&self, init: &Value) -> Result<Value, AcpFailure> {
        let http_supported = init
            .pointer("/agentCapabilities/mcpCapabilities/http")
            .and_then(Value::as_bool)
            == Some(true);
        if !http_supported {
            return Err(AcpFailure::Protocol(
                "설치된 agy가 HTTP MCP 연결을 지원하지 않아 하위 에이전트 위임·룸 전달을 할 수 없습니다. agy를 업데이트하세요".to_string(),
            ));
        }
        Ok(json!({
            "mcpServers": [self.server_entry],
            "_meta": { "antigravity": { "eagerMcpServers": [ROUTING_SERVER_NAME] } },
        }))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PermissionRpcState {
    Pending,
    WriteStarted,
    Replied,
}

#[derive(Debug, Default)]
struct CancelSessionReport {
    io_ok: bool,
    timed_out: bool,
    failure_reason: Option<&'static str>,
    unreplied_permission_ids: Vec<Value>,
}

impl CancelSessionReport {
    fn allows_close_session(&self) -> bool {
        self.io_ok && !self.timed_out
    }

    fn format_unreplied_detail(&self) -> Option<String> {
        if self.unreplied_permission_ids.is_empty() {
            return None;
        }
        let ids: Vec<String> = self
            .unreplied_permission_ids
            .iter()
            .map(|id| match id {
                Value::String(s) => s.clone(),
                other => other.to_string(),
            })
            .collect();
        let reason = self.failure_reason.unwrap_or(if self.timed_out {
            "취소 유예 시간 초과"
        } else {
            "이전 응답 전송 중단"
        });
        Some(format!(
            "대기 승인 요청({}) cancelled 응답 미완료: {reason}",
            ids.join(", ")
        ))
    }
}

fn permission_reply(request_id: &Value, outcome: &Value) -> String {
    json!({
        "jsonrpc": "2.0",
        "id": request_id,
        "result": { "outcome": outcome },
    })
    .to_string()
}

fn cancelled_permission_reply(request_id: &Value) -> String {
    permission_reply(request_id, &json!({ "outcome": "cancelled" }))
}

struct SettledApproval {
    request_id: Value,
    params: Value,
    verdict: ToolApprovalVerdict,
}

struct WaitingToolCall {
    request_id: Value,
    tool_call_id: String,
    gave_up: oneshot::Sender<()>,
}

type ApprovalWait = Pin<Box<dyn Future<Output = SettledApproval> + Send>>;

fn wait_for_approval(
    ctx: TurnToolApprovalContext,
    request_id: Value,
    params: Value,
    stop: watch::Receiver<bool>,
    patience: CliPatience,
    origin: ToolApprovalOrigin,
) -> ApprovalWait {
    Box::pin(async move {
        let tool_call = params.get("toolCall").unwrap_or(&Value::Null);
        let (approval_request_id, tool_name, acp_kind, tool_input) =
            extract_acp_tool_approval_fields(&request_id, tool_call);
        let approval_request_id = approval_request_id.replace(char::is_control, ":");
        let security_warning = extract_acp_security_warning(&params);
        let verdict = ctx
            .request_approval_while_cli_waits(
                LiveToolApprovalInput {
                    request_id: &approval_request_id,
                    tool_name: &tool_name,
                    acp_kind: acp_kind.as_deref(),
                    tool_input: &tool_input,
                    security_warning: security_warning.as_deref(),
                    origin,
                },
                Some(stop),
                Some(patience),
            )
            .await;
        SettledApproval {
            request_id,
            params,
            verdict,
        }
    })
}

async fn settle_waiting_approvals<F>(
    state: &mut TurnState<F>,
    expire: Option<&TurnToolApprovalContext>,
) {
    state.approval_stop.send_replace(true);
    let settle = async { while state.waiting_approvals.next().await.is_some() {} };
    let expire = async {
        if let Some(approval) = expire {
            approval.expire_all_pending_for_turn("turn_cancelled").await;
        }
    };
    tokio::join!(settle, expire);
}

fn approval_tool_call_id(params: &Value) -> &str {
    params
        .pointer("/toolCall/toolCallId")
        .and_then(Value::as_str)
        .unwrap_or_default()
}

fn is_teammate_tool_call(tool_call_id: &str) -> bool {
    tool_call_id
        .split_once(':')
        .is_some_and(|(conversation, _)| uuid::Uuid::parse_str(conversation).is_ok())
}

enum TeamWatch {
    Off,
    Ready {
        brain: PathBuf,
        kept: Option<KeptRecords>,
        tx: tokio::sync::mpsc::UnboundedSender<NormalizedProgressEvent>,
    },
    Watching(AgyTeam),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AskedFor {
    Answer,
    Team,
}

struct TurnState<F> {
    asked_for: AskedFor,
    roster_root: Option<PathBuf>,
    verbatim_command: Option<(String, Option<String>)>,
    tool_profile: ToolProfile,
    permission_policy: TurnPermissionPolicy,
    asks_user: bool,
    cwd: Option<PathBuf>,
    readable_dirs: Vec<PathBuf>,
    allowed_attachment_roots: Vec<PathBuf>,
    data_dir: Option<PathBuf>,
    login_dirs: Option<LoginDirs>,
    child_home: Option<PathBuf>,
    has_attachments: bool,
    has_web_url: bool,
    routing: Option<RoutingAttachment>,
    readonly_mcp: Option<ReadOnlyMcpAttachment>,
    session_work_items_mcp: Option<SessionWorkItemsMcpAttachment>,
    lsp_bridge_mcp: Option<crate::lsp_manager::bridge::LspBridgeMcpAttachment>,
    inline_report_mcp: Option<crate::inline_report_mcp::InlineReportMcpAttachment>,
    fallback_todo_mcp: Option<crate::providers::FallbackTodoMcpAttachment>,
    question_mcp: Option<SessionWorkItemsMcpAttachment>,
    secret_request_mcp: Option<crate::providers::SessionWorkItemsMcpAttachment>,
    tool_approval: Option<crate::tool_approvals::TurnToolApprovalContext>,
    last_permission_denied_by_user: bool,
    team: TeamWatch,
    record_root: Option<PathBuf>,
    permission_rpcs: Vec<(Value, PermissionRpcState)>,
    waiting_approvals: FuturesUnordered<ApprovalWait>,
    waiting_tool_calls: Vec<WaitingToolCall>,
    approval_stop: watch::Sender<bool>,
    skill_mcp: Option<SkillMcpAttachment>,
    external_mcp: Option<ExternalMcpAttachment>,
    mcp_http_proxy: Option<Arc<crate::mcp_schema_compat::McpHttpCompatProxy>>,
    session_id: Option<String>,
    observed_identity: Option<AgyAccountIdentity>,
    pending_identity_rejection: PendingIdentityRejection,
    missing_private_chat_dir: bool,
    resumed_session: bool,
    active_mode: Option<String>,
    active_model: Option<String>,
    active_config_model: Option<String>,
    active_thought_level: Option<String>,
    active_thought_levels: Option<Vec<String>>,
    cancelling: bool,
    capabilities: AgentCapabilities,
    capture_updates: bool,
    loading_history: bool,
    loaded_history: bool,
    prompt_dispatched: bool,
    saw_pre_prompt_side_effect: bool,
    text_bytes: Vec<u8>,
    text_tail: String,
    text_truncated: bool,
    text_has_content: bool,
    saw_tool_activity: bool,
    post_tool_text_bytes: Vec<u8>,
    post_tool_text_truncated: bool,
    post_tool_text_has_content: bool,
    diagnostics: Vec<String>,
    tool_events: Vec<Value>,
    active_tool_calls: Vec<ActiveToolCall>,
    finished_tool_calls: HashSet<String>,
    finished_tool_call_order: VecDeque<String>,
    hidden_tool_calls: HashSet<String>,
    last_activity_label: Option<String>,
    activity_sink: Option<ClearingActivitySink>,
    file_sink: Option<FileEvidenceSink>,
    evidence_sink: Option<TurnExecutionEvidenceSink>,
    todo_reader: Option<AcpTodoReader>,
    tool_call_reader: Option<AcpToolCallReader>,
    seen_tool_calls: HashSet<String>,
    tool_event_index_by_id: HashMap<String, usize>,
    usage: CliUsageSnapshot,
    delivered_usage: af_desk_db::TokenCells,
    delivery_progress: Option<af_desk_db::TokenCells>,
    delivery_rx: Option<DeliveryReceiver>,
    primary_prompt: Option<u64>,
    sink: UsageSnapshotSink,
    saw_output: bool,
    last_output_progress: Option<tokio::time::Instant>,
    output_throttle: Duration,
    on_progress: F,
}

impl<F: FnMut(CliProgressSignal)> TurnState<F> {
    pub fn new(
        tool_profile: ToolProfile,
        sink: UsageSnapshotSink,
        heartbeat_interval: Duration,
        on_progress: F,
    ) -> Self {
        let effective = heartbeat_interval.max(MIN_PROGRESS_HEARTBEAT_INTERVAL);
        Self {
            asked_for: AskedFor::Answer,
            roster_root: None,
            verbatim_command: None,
            tool_profile,
            permission_policy: default_policy_for_profile(tool_profile),
            asks_user: false,
            cwd: None,
            readable_dirs: Vec::new(),
            allowed_attachment_roots: Vec::new(),
            data_dir: None,
            login_dirs: None,
            child_home: None,
            has_attachments: false,
            has_web_url: false,
            routing: None,
            readonly_mcp: None,
            session_work_items_mcp: None,
            lsp_bridge_mcp: None,
            inline_report_mcp: None,
            fallback_todo_mcp: None,
            question_mcp: None,
            secret_request_mcp: None,
            tool_approval: None,
            last_permission_denied_by_user: false,
            team: TeamWatch::Off,
            record_root: None,
            permission_rpcs: Vec::new(),
            waiting_approvals: FuturesUnordered::new(),
            waiting_tool_calls: Vec::new(),
            approval_stop: watch::Sender::new(false),
            skill_mcp: None,
            external_mcp: None,
            mcp_http_proxy: None,
            session_id: None,
            observed_identity: None,
            pending_identity_rejection: PendingIdentityRejection::None,
            missing_private_chat_dir: false,
            resumed_session: false,
            active_mode: None,
            active_model: None,
            active_config_model: None,
            active_thought_level: None,
            active_thought_levels: None,
            cancelling: false,
            capabilities: AgentCapabilities::default(),
            capture_updates: false,
            loading_history: false,
            loaded_history: false,
            prompt_dispatched: false,
            saw_pre_prompt_side_effect: false,
            text_bytes: Vec::new(),
            text_tail: String::new(),
            text_truncated: false,
            text_has_content: false,
            saw_tool_activity: false,
            post_tool_text_bytes: Vec::new(),
            post_tool_text_truncated: false,
            post_tool_text_has_content: false,
            diagnostics: Vec::new(),
            tool_events: Vec::new(),
            active_tool_calls: Vec::new(),
            finished_tool_calls: HashSet::new(),
            finished_tool_call_order: VecDeque::new(),
            hidden_tool_calls: HashSet::new(),
            last_activity_label: None,
            activity_sink: None,
            file_sink: None,
            evidence_sink: None,
            todo_reader: None,
            tool_call_reader: None,
            seen_tool_calls: HashSet::new(),
            tool_event_index_by_id: HashMap::new(),
            usage: CliUsageSnapshot::default(),
            delivered_usage: Default::default(),
            delivery_progress: None,
            delivery_rx: None,
            primary_prompt: None,
            sink,
            saw_output: false,
            last_output_progress: None,
            output_throttle: (effective / 2).max(MIN_PROGRESS_HEARTBEAT_INTERVAL),
            on_progress,
        }
    }

    fn sync_setup(&mut self, value: &Value) {
        let mode = value
            .pointer("/modes/currentModeId")
            .and_then(Value::as_str)
            .or_else(|| value.get("currentModeId").and_then(Value::as_str))
            .or_else(|| value.get("modeId").and_then(Value::as_str))
            .filter(|id| !id.is_empty())
            .map(ToString::to_string)
            .or_else(|| config_option_current_value(value, MODE_CONFIG_ID));
        if let Some(mode) = mode {
            self.active_mode = Some(mode);
        }
        if let Some(model) = bound_model_in_value(value) {
            self.active_model = Some(model);
        }
        if let Some(model) = config_option_current_value(value, MODEL_CONFIG_ID) {
            self.active_config_model = Some(model);
        }
        if let Some(level) = config_option_current_value(value, THOUGHT_LEVEL_CONFIG_ID) {
            self.active_thought_level = Some(level);
        }
        if let Some(levels) = config_option_values(value, THOUGHT_LEVEL_CONFIG_ID) {
            self.active_thought_levels = Some(levels);
        } else if let Some(options) = value.get("configOptions").and_then(Value::as_array)
            && !options
                .iter()
                .any(|option| config_option_matches(option, THOUGHT_LEVEL_CONFIG_ID))
            && (options.is_empty()
                || options
                    .iter()
                    .any(|option| option.get("options").and_then(Value::as_array).is_some()))
        {
            self.active_thought_levels = Some(Vec::new());
            self.active_thought_level = None;
        }
    }

    fn waiting_command_label(&self) -> Option<String> {
        let first = self.active_tool_calls.first()?;
        let count = self.active_tool_calls.len();
        let noun = first.kind_noun;
        let summary = &first.summary;
        let after_answer = self.text_has_content || self.post_tool_text_has_content;
        let label = match (after_answer, count) {
            (true, 1) => format!("응답 출력 후 남은 {noun} 완료 대기 중: {summary}"),
            (true, n) => format!("응답 출력 후 남은 {noun} 등 {n}건 완료 대기 중: {summary}"),
            (false, 1) => format!("{noun} 완료 대기 중: {summary}"),
            (false, n) => format!("{noun} 등 {n}건 완료 대기 중: {summary}"),
        };
        Some(label)
    }

    fn clear_activity_sink(&mut self) {
        self.active_tool_calls.clear();
        self.last_activity_label = None;
        if let Some(sink) = &self.activity_sink {
            sink.set(None);
        }
    }

    fn sync_activity_sink(&mut self) -> bool {
        let next = self.waiting_command_label();
        let changed = self.last_activity_label != next;
        if changed {
            self.last_activity_label = next.clone();
            if let Some(sink) = &self.activity_sink {
                sink.set(next);
            }
        }
        changed
    }

    fn record_finished_tool_call(&mut self, bounded_id: &str) {
        if self.finished_tool_calls.insert(bounded_id.to_string()) {
            self.finished_tool_call_order
                .push_back(bounded_id.to_string());
            while self.finished_tool_call_order.len() > MAX_SEEN_TOOL_CALLS {
                if let Some(evicted) = self.finished_tool_call_order.pop_front() {
                    self.finished_tool_calls.remove(&evicted);
                }
            }
        }
    }

    fn track_active_tool_call(&mut self, bounded_id: &str, update: &Value) -> bool {
        let status = update
            .get("status")
            .and_then(Value::as_str)
            .map(str::trim)
            .map(str::to_ascii_lowercase);
        let is_terminal = is_terminal_tool_status(status.as_deref())
            || finished_exit_code(status.as_deref(), update).is_some();
        if is_terminal {
            self.record_finished_tool_call(bounded_id);
            let before = self.active_tool_calls.len();
            self.active_tool_calls.retain(|call| call.id != bounded_id);
            return self.active_tool_calls.len() != before;
        }
        if self.finished_tool_calls.contains(bounded_id) {
            return false;
        }
        let next_kind = tool_kind_noun(update);
        let summary = summarize_waiting_command(update);
        if let Some(existing) = self
            .active_tool_calls
            .iter_mut()
            .find(|call| call.id == bounded_id)
        {
            let mut changed = false;
            if let Some(kind_noun) = next_kind
                && existing.kind_noun != kind_noun
            {
                existing.kind_noun = kind_noun;
                changed = true;
            }
            if let Some(next_summary) = summary
                && existing.summary != next_summary
            {
                existing.summary = next_summary;
                changed = true;
            }
            return changed;
        }
        if self.active_tool_calls.len() >= MAX_SEEN_TOOL_CALLS {
            return false;
        }
        self.active_tool_calls.push(ActiveToolCall {
            id: bounded_id.to_string(),
            kind_noun: next_kind.unwrap_or("도구 작업"),
            summary: summary.unwrap_or_else(|| "도구 실행".to_string()),
        });
        true
    }

    fn emit_heartbeat(&mut self) {
        self.sync_activity_sink();
        (self.on_progress)(CliProgressSignal {
            heartbeat: true,
            has_output: self.saw_output,
        });
    }

    fn emit_output_progress(&mut self) {
        self.saw_output = true;
        let label_changed = self.sync_activity_sink();
        let due = label_changed
            || self
                .last_output_progress
                .is_none_or(|at| at.elapsed() >= self.output_throttle);
        if due {
            (self.on_progress)(CliProgressSignal {
                heartbeat: false,
                has_output: true,
            });
            self.last_output_progress = Some(tokio::time::Instant::now());
        }
    }

    fn record_diagnostic(&mut self, message: impl Into<String>) {
        let redacted = redact_sensitive_text_untruncated(message.into().trim());
        let bounded = truncate_utf8_chars(&redacted, MAX_ACP_ERROR_CHARS).to_string();
        if bounded.is_empty() {
            return;
        }
        eprintln!("{bounded}");
        if self.diagnostics.len() < MAX_DIAGNOSTICS && !self.diagnostics.contains(&bounded) {
            self.diagnostics.push(bounded);
        }
    }

    fn append_text_tail(&mut self, text: &str) {
        if text.is_empty() {
            return;
        }
        self.text_tail.push_str(text);
        if self.text_tail.len() > MAX_EXECUTOR_ERROR_TAIL_BYTES {
            let mut cut = self.text_tail.len() - MAX_EXECUTOR_ERROR_TAIL_BYTES;
            while !self.text_tail.is_char_boundary(cut) {
                cut += 1;
            }
            self.text_tail.drain(..cut);
        }
    }

    fn executor_error_frame(&self) -> Option<String> {
        if !self.text_truncated {
            let full = String::from_utf8_lossy(&self.text_bytes);
            return extract_executor_error_frame(&full);
        }
        extract_executor_error_frame(&self.text_tail)
    }

    fn matches_active_session(&self, params: &Value) -> bool {
        let Some(session_id) = self.session_id.as_deref() else {
            return false;
        };
        params.get("sessionId").and_then(Value::as_str) == Some(session_id)
    }

    fn is_routing_permission(&self, params: &Value) -> bool {
        let Some(routing) = &self.routing else {
            return false;
        };
        let tool_call = params.get("toolCall").unwrap_or(&Value::Null);
        let addressable = tool_call
            .get("toolCallId")
            .and_then(Value::as_str)
            .is_some_and(|id| !id.is_empty())
            && !is_interaction_tool_call(tool_call);
        if !self.capture_updates || !self.matches_active_session(params) || !addressable {
            return false;
        }
        if is_any_routing_tool_call(tool_call, &routing.control_tools) {
            return true;
        }
        self.tool_profile == ToolProfile::ReadOnlyExplorer
            && is_any_routing_tool_call(tool_call, &routing.lookup_tools)
    }

    fn matches_allowed_mcp_tool(
        &self,
        params: &Value,
        server_name: &str,
        allowed_tool_names: &[String],
    ) -> bool {
        let tool_call = params.get("toolCall").unwrap_or(&Value::Null);
        let addressable = tool_call
            .get("toolCallId")
            .and_then(Value::as_str)
            .is_some_and(|id| !id.is_empty())
            && !is_interaction_tool_call(tool_call);
        if !self.capture_updates || !self.matches_active_session(params) || !addressable {
            return false;
        }
        let meta = tool_call.get("_meta").unwrap_or(&Value::Null);
        if meta.get("is_mcp_tool_call").is_none() && meta.get("mcp").is_none() {
            let called = tool_call.get("name").and_then(Value::as_str);
            return !called.is_some_and(|name| self.may_name_external_mcp_tool(name))
                && allowed_tool_names
                    .iter()
                    .any(|tool| called == Some(format!("mcp_{server_name}_{tool}").as_str()));
        }
        meta.get("is_mcp_tool_call").and_then(Value::as_bool) == Some(true)
            && meta.pointer("/mcp/server").and_then(Value::as_str) == Some(server_name)
            && meta
                .pointer("/mcp/tool")
                .and_then(Value::as_str)
                .is_some_and(|tool| allowed_tool_names.iter().any(|allowed| allowed == tool))
    }

    fn may_name_external_mcp_tool(&self, called: &str) -> bool {
        let plain = |name: &str| name.to_ascii_lowercase().replace('-', "_");
        self.external_mcp.as_ref().is_some_and(|external| {
            external.servers.iter().any(|server| {
                plain(called).starts_with(&format!("mcp_{}_", plain(&server.server_name)))
            })
        })
    }

    fn pre_connect_pm_mcp_guard(&self, requested_model: Option<&str>) -> PreConnectPmMcpGuard {
        evaluate_pre_connect_pm_mcp_guard(&PreConnectModelBinding {
            requested_model,
            observed_active_model: self.active_model.as_deref(),
            observed_config_model: self.active_config_model.as_deref(),
            cli_version: None,
            fingerprint_matched: false,
            probe_ok: false,
            observed_signal: ObservedNativeOrchestrationSignal::None,
        })
    }

    fn is_role_or_brief_mcp_permission(&self, params: &Value) -> bool {
        self.readonly_mcp.as_ref().is_some_and(|ro| {
            self.matches_allowed_mcp_tool(params, &ro.server_name, &ro.allowed_tool_names)
                || ro.pm_swarm.as_ref().is_some_and(|pm| {
                    let has_consult = pm
                        .allowed_tool_names
                        .iter()
                        .any(|tool| tool == PM_CONSULT_TOOL_NAME);
                    if has_consult
                        && !self
                            .pre_connect_pm_mcp_guard(None)
                            .allows_pm_mcp_attachment()
                    {
                        return false;
                    }
                    self.matches_allowed_mcp_tool(params, &pm.server_name, &pm.allowed_tool_names)
                })
        })
    }

    fn is_session_work_items_mcp_permission(&self, params: &Value) -> bool {
        self.session_work_items_mcp.as_ref().is_some_and(|wi| {
            (wi.allowed_when_read_only()
                || (self.tool_profile != ToolProfile::NoTools
                    && self.permission_policy != TurnPermissionPolicy::UnattendedReject))
                && self.matches_allowed_mcp_tool(params, &wi.server_name, &wi.allowed_tool_names)
        })
    }

    fn is_lsp_bridge_mcp_permission(&self, params: &Value) -> bool {
        if self.tool_profile == ToolProfile::NoTools
            || self.permission_policy == TurnPermissionPolicy::UnattendedReject
        {
            return false;
        }
        self.lsp_bridge_mcp.as_ref().is_some_and(|lsp| {
            self.matches_allowed_mcp_tool(params, &lsp.server_name, &lsp.allowed_tool_names)
        })
    }

    fn is_inline_report_mcp_permission(&self, params: &Value) -> bool {
        if self.tool_profile == ToolProfile::NoTools
            || self.permission_policy == TurnPermissionPolicy::UnattendedReject
        {
            return false;
        }
        self.inline_report_mcp.as_ref().is_some_and(|ir| {
            self.matches_allowed_mcp_tool(params, &ir.server_name, &ir.allowed_tool_names)
        })
    }

    fn is_fallback_todo_mcp_permission(&self, params: &Value) -> bool {
        if crate::mcp_schema_compat::is_class_b_off()
            || self.tool_profile != ToolProfile::WriteWorker
            || matches!(
                self.permission_policy,
                TurnPermissionPolicy::UnattendedReject | TurnPermissionPolicy::ReadOnly
            )
        {
            return false;
        }
        self.fallback_todo_mcp.as_ref().is_some_and(|fb| {
            self.matches_allowed_mcp_tool(params, &fb.server_name, &fb.allowed_tool_names)
        })
    }

    fn is_secret_request_mcp_permission(&self, params: &Value) -> bool {
        if self.tool_profile == ToolProfile::NoTools
            || self.permission_policy == TurnPermissionPolicy::UnattendedReject
        {
            return false;
        }
        self.secret_request_mcp.as_ref().is_some_and(|sr| {
            self.matches_allowed_mcp_tool(params, &sr.server_name, &sr.allowed_tool_names)
        })
    }

    fn is_skill_mcp_permission(&self, params: &Value) -> bool {
        if self.tool_profile == ToolProfile::NoTools
            || self.permission_policy == TurnPermissionPolicy::UnattendedReject
        {
            return false;
        }
        self.skill_mcp.as_ref().is_some_and(|sm| {
            self.matches_allowed_mcp_tool(params, &sm.server_name, &sm.allowed_tool_names)
        })
    }

    fn active_question_mcp(&self) -> Option<&SessionWorkItemsMcpAttachment> {
        use crate::providers::question_mcp::{allowed, is_question_server};
        self.question_mcp.as_ref().filter(|mcp| {
            allowed(self.tool_profile, self.permission_policy) && is_question_server(mcp)
        })
    }

    fn is_question_mcp_permission(&self, params: &Value) -> bool {
        self.active_question_mcp().is_some_and(|mcp| {
            self.matches_allowed_mcp_tool(params, &mcp.server_name, &mcp.allowed_tool_names)
        })
    }

    fn is_desk_mcp_permission(&self, params: &Value) -> bool {
        self.is_routing_permission(params)
            || self.is_role_or_brief_mcp_permission(params)
            || self.is_session_work_items_mcp_permission(params)
            || self.is_lsp_bridge_mcp_permission(params)
            || self.is_inline_report_mcp_permission(params)
            || self.is_fallback_todo_mcp_permission(params)
            || self.is_question_mcp_permission(params)
            || self.is_secret_request_mcp_permission(params)
            || self.is_skill_mcp_permission(params)
    }

    fn is_external_readonly_bot_mcp_permission(&self, params: &Value) -> bool {
        if self.permission_policy != TurnPermissionPolicy::BotWorkspaceWrite
            || self.tool_profile == ToolProfile::NoTools
        {
            return false;
        }
        let tool_call = params.get("toolCall").unwrap_or(&Value::Null);
        let addressable = tool_call
            .get("toolCallId")
            .and_then(Value::as_str)
            .is_some_and(|id| !id.is_empty())
            && !is_interaction_tool_call(tool_call);
        if !self.capture_updates || !self.matches_active_session(params) || !addressable {
            return false;
        }
        let Some(meta) = tool_call.get("_meta") else {
            return false;
        };
        if meta.get("is_mcp_tool_call").and_then(Value::as_bool) != Some(true) {
            return false;
        }
        let Some(server) = meta.pointer("/mcp/server").and_then(Value::as_str) else {
            return false;
        };
        let Some(tool) = meta.pointer("/mcp/tool").and_then(Value::as_str) else {
            return false;
        };
        self.external_mcp
            .as_ref()
            .is_some_and(|ext| ext.matches_readonly_tool(server, tool))
    }

    fn touches_closed_login_dir(&self, params: &Value) -> bool {
        let Some(login_dirs) = &self.login_dirs else {
            return false;
        };
        names_closed_login_dir(
            login_dirs,
            params.get("toolCall").unwrap_or(&Value::Null),
            self.cwd.as_deref().unwrap_or(Path::new("/")),
            self.child_home.as_deref(),
        )
    }

    fn is_readable_dir_read_permission(&self, params: &Value) -> bool {
        if self.tool_profile == ToolProfile::NoTools
            || self.permission_policy == TurnPermissionPolicy::UnattendedReject
            || !self.capture_updates
            || !self.matches_active_session(params)
            || self.readable_dirs.is_empty()
        {
            return false;
        }
        let tool_call = params.get("toolCall").unwrap_or(&Value::Null);
        if is_interaction_tool_call(tool_call) {
            return false;
        }
        let has_tool_call_id = tool_call
            .get("toolCallId")
            .and_then(Value::as_str)
            .is_some_and(|id| !id.trim().is_empty());
        let kind = tool_call
            .get("kind")
            .and_then(Value::as_str)
            .unwrap_or_default();
        if !has_tool_call_id || kind != "read" {
            return false;
        }
        let fallback_cwd = Path::new("/");
        let base_cwd = self.cwd.as_deref().unwrap_or(fallback_cwd);
        let target_paths = extract_acp_tool_call_paths(tool_call);
        !target_paths.is_empty()
            && target_paths.iter().all(|target| {
                (self.cwd.is_some() || target.is_absolute())
                    && self
                        .readable_dirs
                        .iter()
                        .any(|dir| path_is_within_root(target, dir, base_cwd))
            })
    }

    fn build_session_mcp_fields(&self, init: &Value) -> Result<Value, AcpFailure> {
        let pm_guard = self.pre_connect_pm_mcp_guard(None);
        self.build_session_mcp_fields_inner(init, pm_guard, true)
    }

    #[cfg(test)]
    fn build_session_mcp_fields_with_pre_connect_guard(
        &self,
        init: &Value,
        pm_guard: PreConnectPmMcpGuard,
    ) -> Result<Value, AcpFailure> {
        self.build_session_mcp_fields_inner(init, pm_guard, false)
    }

    fn should_attach_external_mcp(&self) -> bool {
        self.tool_profile != ToolProfile::NoTools
            && !matches!(
                self.permission_policy,
                TurnPermissionPolicy::UnattendedReject | TurnPermissionPolicy::ReadOnly
            )
    }

    fn external_mcp_server_entries(
        &self,
        http_supported: bool,
        sse_supported: bool,
    ) -> Vec<(String, Value)> {
        let Some(ext) = &self.external_mcp else {
            return Vec::new();
        };
        if !self.should_attach_external_mcp() {
            return Vec::new();
        }
        ext.acp_server_entries(http_supported, sse_supported)
    }

    fn build_session_mcp_fields_inner(
        &self,
        init: &Value,
        pm_guard: PreConnectPmMcpGuard,
        allow_legacy_pm_without_consult: bool,
    ) -> Result<Value, AcpFailure> {
        let mut servers = Vec::new();
        let mut eager = Vec::new();
        if let Some(routing) = &self.routing {
            let fields = routing.session_fields(init)?;
            if let Some(arr) = fields.get("mcpServers").and_then(Value::as_array) {
                servers.extend(arr.iter().cloned());
            }
            if let Some(arr) = fields
                .pointer("/_meta/antigravity/eagerMcpServers")
                .and_then(Value::as_array)
            {
                eager.extend(arr.iter().cloned());
            }
        }
        let (http_supported, sse_supported) = mcp_capabilities(init);
        if let Some(ro) = &self.readonly_mcp
            && http_supported
        {
            servers.push(ro.acp_server_entry());
            eager.push(Value::String(ro.server_name.clone()));
            if let Some(pm) = &ro.pm_swarm {
                let has_consult = pm
                    .allowed_tool_names
                    .iter()
                    .any(|tool| tool == PM_CONSULT_TOOL_NAME);
                let attach_pm = pm_guard.allows_pm_mcp_attachment()
                    || (allow_legacy_pm_without_consult && !has_consult);
                if attach_pm {
                    servers.push(pm.acp_server_entry());
                    eager.push(Value::String(pm.server_name.clone()));
                }
            }
        }
        if let Some(wi) = &self.session_work_items_mcp
            && http_supported
            && (wi.allowed_when_read_only()
                || (self.tool_profile != ToolProfile::NoTools
                    && self.permission_policy != TurnPermissionPolicy::UnattendedReject))
        {
            servers.push(wi.acp_server_entry());
            eager.push(Value::String(wi.server_name.clone()));
        }
        if let Some(lsp) = &self.lsp_bridge_mcp
            && http_supported
            && self.tool_profile != ToolProfile::NoTools
            && self.permission_policy != TurnPermissionPolicy::UnattendedReject
        {
            servers.push(lsp.acp_server_entry());
            eager.push(Value::String(lsp.server_name.clone()));
        }
        if let Some(ir) = &self.inline_report_mcp
            && http_supported
            && self.tool_profile != ToolProfile::NoTools
            && self.permission_policy != TurnPermissionPolicy::UnattendedReject
        {
            servers.push(ir.acp_server_entry());
            eager.push(Value::String(ir.server_name.clone()));
        }
        if !crate::mcp_schema_compat::is_class_b_off()
            && let Some(fb) = &self.fallback_todo_mcp
            && http_supported
            && self.tool_profile == ToolProfile::WriteWorker
            && !matches!(
                self.permission_policy,
                TurnPermissionPolicy::UnattendedReject | TurnPermissionPolicy::ReadOnly
            )
        {
            servers.push(fb.acp_server_entry());
            eager.push(Value::String(fb.server_name.clone()));
        }
        if http_supported && let Some(mcp) = self.active_question_mcp() {
            servers.push(mcp.acp_server_entry());
            eager.push(Value::String(mcp.server_name.clone()));
        }
        if let Some(sr) = &self.secret_request_mcp
            && http_supported
            && self.tool_profile != ToolProfile::NoTools
            && self.permission_policy != TurnPermissionPolicy::UnattendedReject
        {
            servers.push(sr.acp_server_entry());
            eager.push(Value::String(sr.server_name.clone()));
        }
        if let Some(sm) = &self.skill_mcp
            && self.tool_profile != ToolProfile::NoTools
            && self.permission_policy != TurnPermissionPolicy::UnattendedReject
        {
            servers.push(sm.acp_server_entry());
            eager.push(Value::String(sm.server_name.clone()));
        }
        for (name, entry) in self.external_mcp_server_entries(http_supported, sse_supported) {
            servers.push(entry);
            eager.push(Value::String(name));
        }
        if !crate::mcp_schema_compat::is_class_b_disabled() {
            for entry in &mut servers {
                if entry.get("type").and_then(Value::as_str) == Some("http") {
                    if let Some(proxy) = &self.mcp_http_proxy {
                        *entry = proxy.wrap_acp_http_entry_for_agy(entry);
                    }
                } else if entry.get("command").and_then(Value::as_str).is_some() {
                    *entry = crate::mcp_schema_compat::wrap_acp_stdio_entry_for_agy(entry);
                }
            }
        }
        if eager.is_empty() {
            Ok(json!({ "mcpServers": servers }))
        } else {
            Ok(json!({
                "mcpServers": servers,
                "_meta": { "antigravity": { "eagerMcpServers": eager } },
            }))
        }
    }

    fn record_evidence(&self, f: impl FnOnce(&mut TurnExecutionEvidence)) {
        if let Some(sink) = &self.evidence_sink {
            let mut guard = sink.lock().unwrap_or_else(|err| err.into_inner());
            f(&mut guard);
        }
    }

    fn observe_acp_message_chunk_evidence(&self, update: &Value) {
        let content = update.get("content").unwrap_or(&Value::Null);
        let blocks: Vec<&Value> = match content {
            Value::Array(items) => items.iter().collect(),
            other => vec![other],
        };
        let mut text_bytes = 0u64;
        let mut unknown_blocks = 0u64;
        for block in blocks {
            match block.get("type").and_then(Value::as_str) {
                Some("text") => {
                    if let Some(text) = block.get("text").and_then(Value::as_str) {
                        text_bytes = text_bytes.saturating_add(text.len() as u64);
                    }
                }
                Some("thinking") => {
                    if let Some(text) = block
                        .get("thinking")
                        .or_else(|| block.get("text"))
                        .and_then(Value::as_str)
                    {
                        text_bytes = text_bytes.saturating_add(text.len() as u64);
                    }
                }
                _ => {
                    unknown_blocks = unknown_blocks.saturating_add(1);
                }
            }
        }
        if text_bytes > 0 || unknown_blocks > 0 {
            self.record_evidence(|ev| {
                ev.output_text_bytes = ev.output_text_bytes.saturating_add(text_bytes);
                ev.unknown_tool_or_block_count = ev
                    .unknown_tool_or_block_count
                    .saturating_add(unknown_blocks);
            });
        }
    }

    fn has_side_effect_evidence(&self) -> bool {
        self.saw_pre_prompt_side_effect
            || !self.permission_rpcs.is_empty()
            || self.evidence_sink.as_ref().is_some_and(|sink| {
                !sink
                    .lock()
                    .unwrap_or_else(|err| err.into_inner())
                    .is_side_effect_free()
            })
    }

    fn record_pending_permission(&mut self, request_id: &Value) {
        if !self.is_known_permission(request_id) {
            self.permission_rpcs
                .push((request_id.clone(), PermissionRpcState::Pending));
        }
    }

    fn begin_permission_reply(&mut self, request_id: &Value) {
        if let Some((_, status)) = self
            .permission_rpcs
            .iter_mut()
            .find(|(id, _)| id == request_id)
        {
            *status = PermissionRpcState::WriteStarted;
        } else {
            self.permission_rpcs
                .push((request_id.clone(), PermissionRpcState::WriteStarted));
        }
    }

    fn mark_permission_replied(&mut self, request_id: &Value) {
        if let Some((_, status)) = self
            .permission_rpcs
            .iter_mut()
            .find(|(id, _)| id == request_id)
        {
            *status = PermissionRpcState::Replied;
        } else {
            self.permission_rpcs
                .push((request_id.clone(), PermissionRpcState::Replied));
        }
    }

    fn is_known_permission(&self, request_id: &Value) -> bool {
        self.permission_rpcs.iter().any(|(id, _)| id == request_id)
    }

    fn is_permission_reply_started_or_replied(&self, request_id: &Value) -> bool {
        self.permission_rpcs.iter().any(|(id, status)| {
            id == request_id
                && matches!(
                    status,
                    PermissionRpcState::WriteStarted | PermissionRpcState::Replied
                )
        })
    }

    fn pending_permission_ids(&self) -> Vec<Value> {
        self.permission_rpcs
            .iter()
            .filter_map(|(id, status)| (*status == PermissionRpcState::Pending).then(|| id.clone()))
            .collect()
    }

    fn unreplied_permission_ids(&self) -> Vec<Value> {
        self.permission_rpcs
            .iter()
            .filter_map(|(id, status)| (*status != PermissionRpcState::Replied).then(|| id.clone()))
            .collect()
    }

    fn server_decision(&self, policy: TurnPermissionPolicy, params: &Value) -> PermissionDecision {
        baseline_permission(
            self.tool_profile,
            policy,
            params,
            self.cwd.as_deref(),
            &self.readable_dirs,
            self.has_attachments,
            self.has_web_url,
        )
    }

    fn hard_denied(&self, request_id: &Value, params: &Value) -> bool {
        let (_, name, _, input) = extract_acp_tool_approval_fields(request_id, &params["toolCall"]);
        check_tool_hard_deny(&name, &input, self.cwd.as_deref()).is_some()
    }

    fn baseline_decision(
        &self,
        request_id: &Value,
        params: &Value,
        interactive: bool,
    ) -> PermissionDecision {
        let policy = self.permission_policy;
        let tool_call = &params["toolCall"];
        if self.touches_closed_login_dir(params) || empty_plan_permission(tool_call) {
            return PermissionDecision::reject(params);
        }
        if self.is_desk_mcp_permission(params) {
            return PermissionDecision::allow_once(params);
        }
        if is_interaction_tool_call(tool_call)
            || tool_call["toolCallId"]
                .as_str()
                .is_none_or(|id| id.trim().is_empty())
        {
            return self.server_decision(policy, params);
        }
        if policy == TurnPermissionPolicy::WorkspaceAutoEdit && self.hard_denied(request_id, params)
        {
            return PermissionDecision::reject(params);
        }
        if self.is_external_readonly_bot_mcp_permission(params)
            || self.is_readable_dir_read_permission(params)
        {
            return PermissionDecision::allow_once(params);
        }
        if interactive
            && self.tool_profile == ToolProfile::WriteWorker
            && (AcpDialect::Antigravity {
                asks_user: self.asks_user,
            })
            .allows_interactive_prompts(policy, self.tool_profile)
        {
            if policy == TurnPermissionPolicy::WorkspaceAutoEdit
                && matches!(
                    tool_call["kind"].as_str(),
                    Some("edit" | "write" | "read" | "search" | "think")
                )
                && let allowed @ PermissionDecision::Allow(_) =
                    self.server_decision(TurnPermissionPolicy::BotWorkspaceWrite, params)
            {
                return allowed;
            }
            return PermissionDecision::AskUser;
        }
        self.server_decision(policy, params)
    }

    fn resolve_permission(
        &mut self,
        request_id: &Value,
        params: &Value,
        baseline: PermissionDecision,
    ) -> PermissionDecision {
        if let PermissionDecision::Deny(_) = baseline {
            return baseline;
        }
        if extract_acp_security_warning(params).is_some() {
            if matches!(
                self.permission_policy,
                TurnPermissionPolicy::UnattendedReject | TurnPermissionPolicy::BotWorkspaceWrite
            ) || (!self.is_desk_mcp_permission(params) && self.hard_denied(request_id, params))
            {
                return PermissionDecision::reject(params);
            }
        } else if matches!(baseline, PermissionDecision::Allow(_)) {
            return baseline;
        }
        if let Some(ctx) = &self.tool_approval
            && self.waiting_approvals.len() < MAX_WAITING_APPROVALS
        {
            self.ask_a_person(ctx.clone(), request_id, params);
            PermissionDecision::AskUser
        } else {
            PermissionDecision::reject(params)
        }
    }

    fn answer_or_wait(
        &mut self,
        request_id: &Value,
        method: &str,
        params: &Value,
    ) -> Option<String> {
        if method != "session/request_permission"
            || self.cancelling
            || !self.capture_updates
            || !self.matches_active_session(params)
        {
            return Some(self.answer_request(request_id, method, params));
        }
        self.last_permission_denied_by_user = false;
        self.record_evidence(|ev| {
            ev.permission_requests = ev.permission_requests.saturating_add(1);
        });
        let baseline = self.baseline_decision(request_id, params, true);
        match self.resolve_permission(request_id, params, baseline) {
            PermissionDecision::AskUser => None,
            PermissionDecision::Allow(outcome) | PermissionDecision::Deny(outcome) => {
                Some(permission_reply(request_id, &outcome))
            }
        }
    }

    fn ask_a_person(&mut self, ctx: TurnToolApprovalContext, request_id: &Value, params: &Value) {
        let tool_call_id = approval_tool_call_id(params);
        let limit = SupportedProvider::from_id(&ctx.provider)
            .ok()
            .and_then(SupportedProvider::teammate_approval_limit)
            .filter(|_| is_teammate_tool_call(tool_call_id));
        let (gave_up_tx, gave_up) = oneshot::channel();
        self.waiting_tool_calls.push(WaitingToolCall {
            request_id: request_id.clone(),
            tool_call_id: tool_call_id.to_string(),
            gave_up: gave_up_tx,
        });
        let origin = if self.is_desk_mcp_permission(params) {
            ToolApprovalOrigin::VerifiedDeskMcp
        } else {
            ToolApprovalOrigin::Standard
        };
        self.waiting_approvals.push(wait_for_approval(
            ctx,
            request_id.clone(),
            params.clone(),
            self.approval_stop.subscribe(),
            CliPatience { limit, gave_up },
            origin,
        ));
    }

    fn stop_waiting_for(&mut self, request_id: &Value) {
        self.waiting_tool_calls
            .retain(|waiting| waiting.request_id != *request_id);
    }

    fn settle_approval(&mut self, settled: &SettledApproval) -> String {
        let params = &settled.params;
        self.stop_waiting_for(&settled.request_id);
        let outcome = match settled.verdict {
            ToolApprovalVerdict::Allow => match PermissionDecision::allow_once(params) {
                PermissionDecision::Allow(outcome) | PermissionDecision::Deny(outcome) => outcome,
                PermissionDecision::AskUser => reject_outcome(params),
            },
            ToolApprovalVerdict::DeniedByUser { .. } | ToolApprovalVerdict::Deny { .. } => {
                reject_outcome(params)
            }
            ToolApprovalVerdict::Cancelled => json!({ "outcome": "cancelled" }),
        };
        if matches!(settled.verdict, ToolApprovalVerdict::DeniedByUser { .. })
            && outcome["outcome"] == "selected"
        {
            self.last_permission_denied_by_user = true;
        }
        permission_reply(&settled.request_id, &outcome)
    }

    fn answer_request(&self, request_id: &Value, method: &str, params: &Value) -> String {
        let reply = match method {
            "session/request_permission" => {
                self.record_evidence(|ev| {
                    ev.permission_requests = ev.permission_requests.saturating_add(1);
                });
                let tool_call = params.get("toolCall").unwrap_or(&Value::Null);
                let outcome = if self.cancelling {
                    json!({ "outcome": "cancelled" })
                } else if !self.capture_updates || !self.matches_active_session(params) {
                    if self.tool_profile == ToolProfile::WriteWorker
                        && is_interaction_tool_call(tool_call)
                    {
                        json!({ "outcome": "cancelled" })
                    } else {
                        reject_outcome(params)
                    }
                } else {
                    self.baseline_decision(request_id, params, false)
                        .without_broker(params)
                };
                json!({
                    "jsonrpc": "2.0",
                    "id": request_id,
                    "result": { "outcome": outcome },
                })
            }
            other => json!({
                "jsonrpc": "2.0",
                "id": request_id,
                "error": { "code": JSONRPC_METHOD_NOT_FOUND, "message": format!("Method not found: {other}") },
            }),
        };
        reply.to_string()
    }

    #[cfg(test)]
    fn handle_notification(&mut self, method: &str, params: &Value) {
        self.handle_notification_with_history_state(method, params, false);
    }

    fn handle_notification_with_history_state(
        &mut self,
        method: &str,
        params: &Value,
        started_during_history_load: bool,
    ) {
        let suppress_replay = self.loading_history || started_during_history_load;
        if method != "session/update" {
            return;
        }
        if !self.matches_active_session(params) {
            return;
        }
        let Some(update) = params.get("update") else {
            return;
        };
        if is_replay_notification(params, update) {
            return;
        }
        if self.capture_updates
            && !self.cancelling
            && !suppress_replay
            && let Some(todos) = &mut self.todo_reader
        {
            todos.observe(update);
        }
        self.observe_tool_call(update, suppress_replay);
        if !suppress_replay {
            self.close_approval_the_cli_gave_up(update);
        }
        match update.get("sessionUpdate").and_then(Value::as_str) {
            Some("current_mode_update" | "config_option_update") => {
                self.sync_setup(update);
            }
            Some("agent_message_chunk") if !suppress_replay => {
                if self.capture_updates || self.prompt_dispatched {
                    self.observe_acp_message_chunk_evidence(update);
                }
                if self.capture_updates {
                    self.absorb_message_chunk(update);
                }
            }
            Some("tool_call" | "tool_call_update") if !suppress_replay => {
                self.saw_pre_prompt_side_effect = true;
                self.record_evidence(|ev| {
                    ev.tool_use_count = ev.tool_use_count.saturating_add(1);
                });
                if self.capture_updates {
                    self.absorb_tool_call(update);
                }
            }
            Some("usage_update") if !suppress_replay => {
                let cells = Self::usage_cells(
                    update
                        .pointer("/_meta/antigravity/turnUsage")
                        .or_else(|| update.get("usage"))
                        .or_else(|| update.get("tokens"))
                        .unwrap_or(update),
                );
                if let Some(tokens) = cells
                    && tokens != Default::default()
                {
                    self.saw_pre_prompt_side_effect = true;
                    if !self.capture_updates {
                        let mut candidate = CliUsageSnapshot::default();
                        candidate.set_cells(tokens);
                        self.record_evidence(|ev| ev.absorb_usage(&candidate));
                    }
                }
                if self.capture_updates {
                    self.absorb_usage_update(update, cells);
                }
            }
            _ => {}
        }
    }

    fn watch_team(&mut self, lead: &str) {
        self.team = match std::mem::replace(&mut self.team, TeamWatch::Off) {
            TeamWatch::Ready { brain, kept, tx } => {
                AgyTeam::begin(&brain, kept, lead, tx).map_or(TeamWatch::Off, TeamWatch::Watching)
            }
            other => other,
        };
    }

    fn poll_team(&mut self) {
        if let TeamWatch::Watching(team) = &mut self.team {
            let awaiting_approval = self
                .waiting_tool_calls
                .iter()
                .filter_map(|waiting| waiting.tool_call_id.split_once(':'))
                .map(|(conversation, _)| conversation.to_string())
                .collect();
            team.poll(&awaiting_approval);
        }
    }

    fn end_team(&mut self, end: TeamEnd) {
        if let TeamWatch::Watching(team) = &mut self.team {
            team.end(end);
        }
    }

    fn team_had_no_teammates(&self) -> bool {
        match &self.team {
            TeamWatch::Watching(team) => team.has_no_teammates(),
            _ => match (self.roster_root.as_deref(), self.session_id.as_deref()) {
                (Some(root), Some(lead)) => {
                    crate::providers::agy_team::roster_has_no_teammates(root, lead)
                }
                _ => true,
            },
        }
    }

    fn close_approval_the_cli_gave_up(&mut self, update: &Value) {
        let text = |key: &str| update.get(key).and_then(Value::as_str);
        if text("sessionUpdate") == Some("tool_call_update")
            && matches!(text("status"), Some("completed" | "failed"))
            && let Some(tool_call_id) = text("toolCallId")
        {
            for ended in self
                .waiting_tool_calls
                .extract_if(.., |waiting| waiting.tool_call_id == tool_call_id)
            {
                let _ = ended.gave_up.send(());
            }
        }
    }

    fn observe_tool_call(&mut self, update: &Value, suppress_replay: bool) {
        if !self.capture_updates || self.cancelling || suppress_replay {
            return;
        }
        let shown_as_another_item = is_interaction_tool_call(update)
            || self
                .routing
                .as_ref()
                .is_some_and(|routing| is_any_routing_tool_call(update, &routing.hidden_tools));
        if let Some(calls) = &mut self.tool_call_reader {
            calls.observe(update, shown_as_another_item);
        }
    }

    fn reset_post_tool_text_segment(&mut self) {
        self.saw_tool_activity = true;
        self.post_tool_text_bytes.clear();
        self.post_tool_text_truncated = false;
        self.post_tool_text_has_content = false;
    }

    fn absorb_message_chunk(&mut self, update: &Value) {
        let content = update.get("content").unwrap_or(&Value::Null);
        let blocks: Vec<&Value> = match content {
            Value::Array(items) => items.iter().collect(),
            other => vec![other],
        };
        let mut appended = false;
        for block in blocks {
            if block.get("type").and_then(Value::as_str) == Some("text")
                && let Some(text) = block.get("text").and_then(Value::as_str)
            {
                self.text_has_content = self.text_has_content || !text.trim().is_empty();
                self.append_text_tail(text);
                append_capped_chunk(
                    &mut self.text_bytes,
                    &mut self.text_truncated,
                    MAX_CLI_STDOUT_BYTES,
                    text.as_bytes(),
                );
                if self.saw_tool_activity {
                    self.post_tool_text_has_content =
                        self.post_tool_text_has_content || !text.trim().is_empty();
                    append_capped_chunk(
                        &mut self.post_tool_text_bytes,
                        &mut self.post_tool_text_truncated,
                        MAX_CLI_STDOUT_BYTES,
                        text.as_bytes(),
                    );
                }
                appended = true;
            }
        }
        if appended {
            self.emit_output_progress();
        }
    }

    fn mark_incomplete_file_stream(&self) {
        if self.capture_updates
            && let Some(files) = &self.file_sink
        {
            files.lock().expect("file evidence").mark_truncated();
        }
    }

    fn absorb_tool_call(&mut self, update: &Value) {
        if let Some(files) = &self.file_sink {
            files.lock().expect("file evidence").acp(update);
        }
        let Some(raw_id) = update.get("toolCallId").and_then(Value::as_str) else {
            return;
        };
        let bounded_id = truncate_utf8_chars(raw_id, MAX_TOOL_CALL_ID_CHARS);
        if self.hidden_tool_calls.contains(bounded_id) {
            return;
        }
        let is_hidden_routing = self
            .routing
            .as_ref()
            .is_some_and(|routing| is_any_routing_tool_call(update, &routing.hidden_tools));
        if is_hidden_routing {
            if self.hidden_tool_calls.len() < MAX_SEEN_TOOL_CALLS {
                self.hidden_tool_calls.insert(bounded_id.to_string());
            }
            if !self.seen_tool_calls.contains(bounded_id)
                && self.seen_tool_calls.len() < MAX_SEEN_TOOL_CALLS
            {
                self.seen_tool_calls.insert(bounded_id.to_string());
            }
            let before = self.active_tool_calls.len();
            self.active_tool_calls.retain(|call| call.id != bounded_id);
            if self.active_tool_calls.len() != before {
                self.emit_output_progress();
            }
            return;
        }
        let active_changed = self.track_active_tool_call(bounded_id, update);
        if self.seen_tool_calls.contains(bounded_id) {
            let mut entry_changed = false;
            if let Some(&idx) = self.tool_event_index_by_id.get(bounded_id)
                && let Some(entry) = self.tool_events.get_mut(idx)
            {
                entry_changed = apply_tool_call_update_fields(entry, update);
            }
            if entry_changed || active_changed {
                self.emit_output_progress();
            }
            return;
        }
        if self.seen_tool_calls.len() >= MAX_SEEN_TOOL_CALLS {
            if active_changed {
                self.emit_output_progress();
            }
            return;
        }
        let Some(name) = update
            .get("title")
            .and_then(Value::as_str)
            .filter(|title| !title.trim().is_empty())
            .or_else(|| update.get("kind").and_then(Value::as_str))
        else {
            if active_changed {
                self.emit_output_progress();
            }
            return;
        };
        let mut detail = summarize_tool_input(update.get("rawInput"));
        if detail.is_empty()
            && let Some(path) = update.pointer("/locations/0/path").and_then(Value::as_str)
        {
            detail = path.to_string();
        }
        self.reset_post_tool_text_segment();
        self.seen_tool_calls.insert(bounded_id.to_string());
        let prev_len = self.tool_events.len();
        push_activity_event(&mut self.tool_events, "tool", name, &detail);
        if self.tool_events.len() > prev_len {
            let idx = self.tool_events.len() - 1;
            self.tool_event_index_by_id
                .insert(bounded_id.to_string(), idx);
            if let Some(entry) = self.tool_events.get_mut(idx) {
                let _ = apply_tool_call_update_fields(entry, update);
            }
        }
        self.emit_output_progress();
    }

    fn absorb_usage_update(&mut self, update: &Value, cells: Option<af_desk_db::TokenCells>) {
        let usd = update.get("cost").and_then(|cost| {
            let currency = cost
                .get("currency")
                .and_then(Value::as_str)
                .unwrap_or("USD");
            cost.get("amount")
                .and_then(Value::as_f64)
                .filter(|_| currency.eq_ignore_ascii_case("USD"))
        });
        if let Some(amount) = usd {
            self.usage.reported_cost_usd = Some(amount);
        }
        if let Some(cells) = cells {
            if let Some(progress) = &mut self.delivery_progress {
                *progress = progress.max_each(self.delivered_usage.plus(cells));
                self.usage.usage_observed = true;
            } else {
                self.absorb_turn_usage(cells);
            }
        }
        if cells.is_some() || usd.is_some() {
            self.publish_acp_usage();
        }
    }

    fn seal_routing_decision(&mut self) {
        if let Some(routing) = self.routing.as_mut() {
            routing.decision = routing.gate.close_and_take();
        }
    }

    fn absorb_prompt_usage(&mut self, result: &Value) {
        if let Some(cells) = Self::usage_cells(&result["usage"]) {
            self.absorb_turn_usage(cells);
            self.usage.report = UsageReport::Final;
            self.publish_acp_usage();
        }
    }

    fn absorb_turn_usage(&mut self, cells: af_desk_db::TokenCells) {
        self.usage.set_cells(self.usage.cells().max_each(cells));
        self.usage.usage_observed = true;
    }

    fn absorb_delivered_usage(&mut self, result: &Value) {
        if let Some(cells) = Self::usage_cells(&result["usage"]) {
            self.delivered_usage = self.delivered_usage.plus(cells);
            self.usage.usage_observed = true;
            self.publish_acp_usage();
        }
    }

    fn usage_cells(usage: &Value) -> Option<af_desk_db::TokenCells> {
        let mut observed = false;
        let mut tokens = |names: &[&str]| {
            let value = json_i64_field_opt(usage, names);
            observed |= value.is_some();
            value.unwrap_or_default()
        };
        let cells = af_desk_db::TokenCells {
            input_tokens: tokens(&["inputTokens", "input_tokens"]),
            output_tokens: tokens(&["outputTokens", "output_tokens"]),
            reasoning_tokens: tokens(&["thoughtTokens", "reasoning_tokens"]),
            cache_read_tokens: tokens(&["cachedReadTokens", "cache_read_tokens"]),
            cache_write_tokens: tokens(&["cachedWriteTokens", "cache_write_tokens"]),
            ..Default::default()
        };
        observed.then_some(cells)
    }

    fn team_usage_precision(&self) -> UsagePrecision {
        match (&self.team, self.asked_for) {
            (TeamWatch::Watching(team), _) => team.usage_precision(),
            (TeamWatch::Off | TeamWatch::Ready { .. }, AskedFor::Team) => {
                UsagePrecision::Approximate
            }
            (TeamWatch::Off | TeamWatch::Ready { .. }, AskedFor::Answer) => UsagePrecision::Exact,
        }
    }

    fn publish_acp_usage(&mut self) {
        self.usage.acp_session_id = self.session_id.clone();
        self.usage.acp_is_resumed = self.resumed_session;
        self.publish_usage();
    }

    fn publish_usage(&self) {
        if let Some(snapshot) = self.usage_snapshot() {
            self.record_evidence(|ev| ev.absorb_usage(&snapshot));
            if let Ok(mut guard) = self.sink.lock() {
                *guard = Some(snapshot);
            }
        }
    }

    fn usage_snapshot(&self) -> Option<CliUsageSnapshot> {
        let delivered = self
            .delivered_usage
            .max_each(self.delivery_progress.unwrap_or_default());
        let has_delivered = delivered != af_desk_db::TokenCells::default();
        if !self.usage.has_usage() && !has_delivered {
            return None;
        }
        let mut snapshot = self.usage.clone();
        let base_usage = self.usage.cells();
        snapshot.set_cells(base_usage.plus(delivered));
        snapshot.usage_observed = self.usage.usage_observed || has_delivered;
        snapshot.precision = self.team_usage_precision();
        Some(snapshot)
    }

    fn attach_usage(&self, mut error: CliTurnError) -> CliTurnError {
        error.usage = self.usage_snapshot().map(Box::new);
        error
    }

    fn answer_text(&self) -> String {
        let (bytes, truncated) = if self.saw_tool_activity && self.post_tool_text_has_content {
            (&self.post_tool_text_bytes, self.post_tool_text_truncated)
        } else {
            (&self.text_bytes, self.text_truncated)
        };
        finalize_capped_stream_bytes(bytes, MAX_CLI_STDOUT_BYTES, truncated, "stdout")
    }

    pub fn finish(
        self,
        stop_reason: &str,
        disabled_providers: &[String],
    ) -> Result<ProviderCliOutput, CliTurnError> {
        match stop_reason {
            "refusal" => Err(self.attach_usage(CliTurnError::new(
                "refusal",
                "Antigravity가 이번 요청에 대한 응답을 거절했습니다.",
            ))),
            "cancelled" => Err(self.attach_usage(CliTurnError::new(
                "cancelled",
                "Antigravity 응답이 취소되었습니다.",
            ))),
            _ => {
                if let Some(executor_error) = self.executor_error_frame() {
                    return Err(self.attach_usage(classify_acp_error_text(
                        &executor_error,
                        disabled_providers,
                    )));
                }
                let usage = self.usage_snapshot();
                let denied = !self.text_has_content
                    && stop_reason == "end_turn"
                    && self.last_permission_denied_by_user;
                let reply = if denied {
                    TurnReply::DeniedByUser
                } else if self.asked_for == AskedFor::Team && self.team_had_no_teammates() {
                    TurnReply::NoTeammates
                } else if self.text_has_content {
                    TurnReply::Answered
                } else {
                    TurnReply::Blank
                };
                let text = if reply != TurnReply::Answered {
                    String::new()
                } else {
                    self.answer_text()
                };
                Ok(ProviderCliOutput {
                    parsed: ParsedCliOutput {
                        text,
                        resume_token: self.session_id,
                        tool_events: self.tool_events,
                    },
                    reply,
                    usage,
                    routing_call: None,
                    observed_account_identity: None,
                    team_results: TeamResults::Collected,
                })
            }
        }
    }
}

fn is_replay_notification(params: &Value, update: &Value) -> bool {
    params
        .pointer("/_meta/isReplay")
        .or_else(|| update.pointer("/_meta/isReplay"))
        .and_then(Value::as_bool)
        == Some(true)
}

fn extract_tool_call_exit_code(update: &Value) -> Option<i64> {
    update
        .get("exitCode")
        .or_else(|| update.get("exit_code"))
        .or_else(|| update.pointer("/rawOutput/exitCode"))
        .or_else(|| update.pointer("/rawOutput/exit_code"))
        .or_else(|| update.pointer("/result/exitCode"))
        .or_else(|| update.pointer("/result/exit_code"))
        .or_else(|| update.pointer("/_meta/exitCode"))
        .or_else(|| update.pointer("/_meta/exit_code"))
        .and_then(Value::as_i64)
}

struct ClearingActivitySink(crate::providers::drivers::ActivityLabelSink);

impl ClearingActivitySink {
    fn set(&self, value: Option<String>) {
        if let Ok(mut guard) = self.0.lock() {
            *guard = value;
        }
    }
}

impl Drop for ClearingActivitySink {
    fn drop(&mut self) {
        self.set(None);
    }
}

fn summarize_waiting_command(update: &Value) -> Option<String> {
    let raw_input = update.get("rawInput");
    let raw_from_input = raw_input.and_then(|input| {
        if let Some(text) = input.as_str().filter(|s| !s.trim().is_empty()) {
            return Some(text.to_string());
        }
        if let Some(words) = input.get("command").and_then(Value::as_array) {
            let joined = words
                .iter()
                .filter_map(Value::as_str)
                .collect::<Vec<_>>()
                .join(" ");
            return (!joined.trim().is_empty()).then_some(joined);
        }
        [
            "command",
            "cmd",
            "script",
            "CommandLine",
            "command_line",
            "commandLine",
            "query",
            "file_path",
            "path",
            "pattern",
            "url",
            "skill",
            "tool",
            "prompt",
        ]
        .into_iter()
        .find_map(|key| {
            input
                .get(key)
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
                .map(ToString::to_string)
        })
        .or_else(|| {
            input
                .pointer("/changes/0/path")
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
                .map(ToString::to_string)
        })
    });
    let candidate = raw_from_input
        .or_else(|| {
            update
                .pointer("/locations/0/path")
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
                .map(ToString::to_string)
        })
        .or_else(|| {
            update
                .get("title")
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
                .map(ToString::to_string)
        })
        .or_else(|| {
            update
                .get("kind")
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
                .map(ToString::to_string)
        })?;
    (!candidate.trim().is_empty())
        .then(|| truncate_utf8_chars(&candidate, MAX_WAITING_COMMAND_CHARS).to_string())
}

pub(crate) fn finished_exit_code(status: Option<&str>, update: &Value) -> Option<i64> {
    extract_tool_call_exit_code(update)
        .filter(|_| !matches!(status, Some("pending" | "in_progress")))
}

fn apply_tool_call_update_fields(entry: &mut Value, update: &Value) -> bool {
    let Some(obj) = entry.as_object_mut() else {
        return false;
    };
    let mut changed = false;
    if let Some(status) = update
        .get("status")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let bounded = truncate_utf8_chars(status, 64);
        if obj.get("status").and_then(Value::as_str) != Some(bounded) {
            obj.insert("status".to_string(), Value::String(bounded.to_string()));
            changed = true;
        }
    }
    let status = obj.get("status").and_then(Value::as_str);
    let completed = status == Some("completed");
    let exit_code = finished_exit_code(status, update);
    if completed && exit_code.is_some_and(|code| code < 0) {
        obj.insert("status".to_string(), Value::from("failed"));
        changed = true;
    }
    if let Some(exit_code) = exit_code.filter(|code| *code >= 0)
        && (obj.get("exitCode").and_then(Value::as_i64) != Some(exit_code)
            || obj.get("exit_code").and_then(Value::as_i64) != Some(exit_code))
    {
        obj.insert("exitCode".to_string(), Value::from(exit_code));
        obj.insert("exit_code".to_string(), Value::from(exit_code));
        changed = true;
    }
    changed
}

struct BoundedLine {
    bytes: Vec<u8>,
    started_during_history_load: bool,
}

async fn read_bounded_line<R: AsyncRead + Unpin>(
    reader: &mut BufReader<R>,
    partial: &mut Vec<u8>,
    partial_started_during_history_load: &mut bool,
    loading_history: bool,
) -> Result<Option<BoundedLine>, AcpFailure> {
    loop {
        let available = reader.fill_buf().await.map_err(AcpFailure::Io)?;
        if available.is_empty() {
            if partial.is_empty() {
                *partial_started_during_history_load = false;
                return Ok(None);
            }
            let started_during_history_load = std::mem::take(partial_started_during_history_load);
            return Ok(Some(BoundedLine {
                bytes: std::mem::take(partial),
                started_during_history_load,
            }));
        }
        let newline = available.iter().position(|byte| *byte == b'\n');
        let take = newline.map_or(available.len(), |index| index + 1);
        if partial.len() + take > MAX_ACP_LINE_BYTES + 1 {
            reader.consume(take);
            partial.clear();
            *partial_started_during_history_load = false;
            return Err(AcpFailure::Protocol(format!(
                "CLI가 {MAX_ACP_LINE_BYTES}바이트를 넘는 메시지를 보냈습니다"
            )));
        }
        if partial.is_empty() {
            *partial_started_during_history_load = loading_history;
        }
        partial.extend_from_slice(&available[..take]);
        reader.consume(take);
        if newline.is_some() {
            let mut bytes = std::mem::take(partial);
            let started_during_history_load = std::mem::take(partial_started_during_history_load);
            while bytes
                .last()
                .is_some_and(|byte| *byte == b'\n' || *byte == b'\r')
            {
                bytes.pop();
            }
            return Ok(Some(BoundedLine {
                bytes,
                started_during_history_load,
            }));
        }
    }
}

struct AcpConnection<W, R> {
    writer: Option<W>,
    reader: BufReader<R>,
    partial: Vec<u8>,
    partial_started_during_history_load: bool,
    next_id: u64,
    heartbeat: tokio::time::Interval,
}

fn finish_cancel_report<F: FnMut(CliProgressSignal)>(
    state: &mut TurnState<F>,
    mut io_ok: bool,
    timed_out: bool,
    failure_reason: Option<&'static str>,
) -> CancelSessionReport {
    let unreplied_permission_ids = state.unreplied_permission_ids();
    if !unreplied_permission_ids.is_empty() {
        io_ok = false;
    }
    let report = CancelSessionReport {
        io_ok,
        timed_out,
        failure_reason,
        unreplied_permission_ids,
    };
    if let Some(detail) = report.format_unreplied_detail() {
        state.record_diagnostic(format!("취소 중 승인 응답 실패: {detail}"));
    }
    report
}

impl<W: AsyncWrite + Unpin, R: AsyncRead + Unpin> AcpConnection<W, R> {
    pub fn new(writer: W, reader: R, heartbeat_interval: Duration) -> Self {
        let effective = heartbeat_interval.max(MIN_PROGRESS_HEARTBEAT_INTERVAL);
        let mut heartbeat =
            tokio::time::interval_at(tokio::time::Instant::now() + effective, effective);
        heartbeat.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        Self {
            writer: Some(writer),
            reader: BufReader::new(reader),
            partial: Vec::new(),
            partial_started_during_history_load: false,
            next_id: 1,
            heartbeat,
        }
    }

    async fn write_line(&mut self, line: &str) -> Result<(), AcpFailure> {
        let Some(writer) = self.writer.as_mut() else {
            return Err(AcpFailure::Exited);
        };
        let mut framed = String::with_capacity(line.len() + 1);
        framed.push_str(line);
        framed.push('\n');
        writer
            .write_all(framed.as_bytes())
            .await
            .map_err(|_| AcpFailure::Exited)?;
        writer.flush().await.map_err(|_| AcpFailure::Exited)
    }

    async fn write_permission_reply<F: FnMut(CliProgressSignal)>(
        &mut self,
        state: &mut TurnState<F>,
        request_id: &Value,
        reply: &str,
    ) -> Result<(), AcpFailure> {
        state.begin_permission_reply(request_id);
        self.write_line(reply).await?;
        state.mark_permission_replied(request_id);
        Ok(())
    }

    async fn cancel_pending_permissions<F: FnMut(CliProgressSignal)>(
        &mut self,
        state: &mut TurnState<F>,
    ) -> Result<(), AcpFailure> {
        for request_id in state.pending_permission_ids() {
            let reply = cancelled_permission_reply(&request_id);
            self.write_permission_reply(state, &request_id, &reply)
                .await?;
        }
        Ok(())
    }

    async fn request<F: FnMut(CliProgressSignal)>(
        &mut self,
        method: &str,
        params: Value,
        state: &mut TurnState<F>,
    ) -> Result<Value, AcpFailure> {
        let id = self.send_request(method, params).await?;
        self.await_response(id, state, |_| {}).await
    }

    async fn send_request(&mut self, method: &str, params: Value) -> Result<u64, AcpFailure> {
        let id = self.next_id;
        self.next_id += 1;
        let line = format!(
            "{{\"jsonrpc\":\"2.0\",\"id\":{id},\"method\":{},\"params\":{params}}}",
            Value::from(method)
        );
        self.write_line(&line).await?;
        Ok(id)
    }

    async fn await_response<F: FnMut(CliProgressSignal)>(
        &mut self,
        id: u64,
        state: &mut TurnState<F>,
        on_match: impl FnOnce(&mut TurnState<F>),
    ) -> Result<Value, AcpFailure> {
        let mut primary = None;
        let read = self.read_responses(id, state, &mut primary).await;
        let Some(message) = primary else {
            return Err(read.err().unwrap_or(AcpFailure::Exited));
        };
        on_match(state);
        if let Some(error) = message.get("error").filter(|error| !error.is_null()) {
            return Err(AcpFailure::from_rpc_error(error));
        }
        Ok(message.get("result").cloned().unwrap_or(Value::Null))
    }

    async fn read_responses<F: FnMut(CliProgressSignal)>(
        &mut self,
        id: u64,
        state: &mut TurnState<F>,
        primary_result: &mut Option<Value>,
    ) -> Result<(), AcpFailure> {
        let inactivity_limit = crate::cli_output::inactivity_timeout_duration();
        let mut last_activity = tokio::time::Instant::now();
        let mut next_team_poll = last_activity + TEAM_POLL_INTERVAL;
        let mut pending = HashMap::<u64, DeliveryRequest>::new();
        loop {
            let deadline = pending.values().map(|request| request.deadline).max();
            if primary_result.is_some()
                && deadline.is_none_or(|at| at <= tokio::time::Instant::now())
            {
                break;
            }
            let remaining = inactivity_limit.saturating_sub(last_activity.elapsed());
            let waiting_for_user = !state.waiting_approvals.is_empty();
            let watches_team = matches!(state.team, TeamWatch::Watching(_));
            if remaining.is_zero() && !waiting_for_user {
                return Err(AcpFailure::Protocol(format!(
                    "Antigravity 응답이 {}초 동안 출력 없이 멈췄습니다",
                    inactivity_limit.as_secs()
                )));
            }
            let loading_history = state.loading_history;
            let incoming = tokio::select! {
                _ = tokio::time::sleep_until(deadline.unwrap_or(last_activity)), if primary_result.is_some() => break,
                Some(mut request) = receive_delivery(&mut state.delivery_rx),
                    if primary_result.is_none() && state.primary_prompt == Some(id) && state.capture_updates => {
                    if self.writer.is_none() || waiting_for_user || !request.begin_write() {
                        continue;
                    }
                    let params = json!({"sessionId":state.session_id,
                        "prompt":[{"type":"text","text": request.text}]});
                    let sent = tokio::time::timeout_at(request.deadline,self.send_request("session/prompt",params)).await;
                    if let Ok(Ok(delivery_id)) = sent {
                        pending.insert(delivery_id, request);
                    } else {
                        self.writer = None;
                    }
                    continue;
                }
                line = read_bounded_line(
                    &mut self.reader,
                    &mut self.partial,
                    &mut self.partial_started_during_history_load,
                    loading_history,
                ) => {
                    line.inspect_err(|_| state.mark_incomplete_file_stream())?
                }
                Some(settled) = state.waiting_approvals.next() => {
                    last_activity = tokio::time::Instant::now();
                    let reply = state.settle_approval(&settled);
                    self.write_permission_reply(state, &settled.request_id, &reply).await?;
                    continue;
                }
                _ = self.heartbeat.tick() => {
                    state.emit_heartbeat();
                    continue;
                }
                _ = tokio::time::sleep_until(next_team_poll), if watches_team => {
                    state.poll_team();
                    next_team_poll = tokio::time::Instant::now() + TEAM_POLL_INTERVAL;
                    continue;
                }
                _ = tokio::time::sleep(remaining), if !waiting_for_user => {
                    return Err(AcpFailure::Protocol(format!(
                        "Antigravity 응답이 {}초 동안 출력 없이 멈췄습니다",
                        inactivity_limit.as_secs()
                    )));
                }
            };
            let Some(line) = incoming else {
                if primary_result.is_some() {
                    break;
                }
                return Err(AcpFailure::Exited);
            };
            let Ok(message) = serde_json::from_slice::<Value>(&line.bytes) else {
                if !line.bytes.trim_ascii().is_empty() {
                    state.mark_incomplete_file_stream();
                }
                continue;
            };
            last_activity = tokio::time::Instant::now();
            if let Some(incoming_method) = message.get("method").and_then(Value::as_str) {
                let incoming_params = message.get("params").cloned().unwrap_or(Value::Null);
                match message.get("id").filter(|request_id| !request_id.is_null()) {
                    Some(request_id) => {
                        let is_permission = incoming_method == "session/request_permission";
                        if is_permission {
                            if state.is_known_permission(request_id) {
                                continue;
                            }
                            state.record_pending_permission(request_id);
                        }
                        let Some(reply) =
                            state.answer_or_wait(request_id, incoming_method, &incoming_params)
                        else {
                            continue;
                        };
                        if is_permission {
                            self.write_permission_reply(state, request_id, &reply)
                                .await?;
                        } else {
                            self.write_line(&reply).await?;
                        }
                    }
                    None => state.handle_notification_with_history_state(
                        incoming_method,
                        &incoming_params,
                        line.started_during_history_load,
                    ),
                }
                continue;
            }
            let Some(reply_id) = message["id"].as_u64() else {
                continue;
            };
            if let Some(request) = pending.remove(&reply_id) {
                let result = &message["result"];
                let outcome = if !message["error"].is_null() {
                    DeliveryOutcome::Rejected
                } else if let Some(reason) = result["stopReason"]
                    .as_str()
                    .filter(|s| ACP_STOP_REASONS.contains(s))
                {
                    state.absorb_delivered_usage(result);
                    match reason {
                        "refusal" => DeliveryOutcome::Rejected,
                        "cancelled" => DeliveryOutcome::Unsure,
                        _ => DeliveryOutcome::Delivered,
                    }
                } else {
                    DeliveryOutcome::Unsure
                };
                request.settle(outcome);
                continue;
            }
            if reply_id != id || primary_result.is_some() {
                continue;
            }
            let failed = !message["error"].is_null();
            *primary_result = Some(message);
            if failed || pending.is_empty() {
                break;
            }
            state.delivery_progress = Some(state.delivered_usage);
        }
        Ok(())
    }

    async fn notify(&mut self, method: &str, params: Value) -> Result<(), AcpFailure> {
        let line = format!(
            "{{\"jsonrpc\":\"2.0\",\"method\":{},\"params\":{params}}}",
            Value::from(method)
        );
        self.write_line(&line).await
    }

    async fn drain_buffered_notifications<F: FnMut(CliProgressSignal)>(
        &mut self,
        state: &mut TurnState<F>,
    ) -> Result<(), AcpFailure> {
        loop {
            let wait = if !self.reader.buffer().is_empty() || !self.partial.is_empty() {
                Duration::ZERO
            } else {
                Duration::from_millis(2)
            };
            let loading_history = state.loading_history;
            let Ok(next) = tokio::time::timeout(
                wait,
                read_bounded_line(
                    &mut self.reader,
                    &mut self.partial,
                    &mut self.partial_started_during_history_load,
                    loading_history,
                ),
            )
            .await
            else {
                break;
            };
            let Some(line) = next? else {
                break;
            };
            let Ok(message) = serde_json::from_slice::<Value>(&line.bytes) else {
                continue;
            };
            if let Some(incoming_method) = message.get("method").and_then(Value::as_str) {
                let incoming_params = message.get("params").cloned().unwrap_or(Value::Null);
                match message.get("id").filter(|request_id| !request_id.is_null()) {
                    Some(request_id) => {
                        let is_permission = incoming_method == "session/request_permission";
                        if is_permission {
                            if state.is_permission_reply_started_or_replied(request_id) {
                                continue;
                            }
                            state.record_pending_permission(request_id);
                        }
                        let reply =
                            state.answer_request(request_id, incoming_method, &incoming_params);
                        if is_permission {
                            state.begin_permission_reply(request_id);
                        }
                        self.write_line(&reply).await?;
                        if is_permission {
                            state.mark_permission_replied(request_id);
                        }
                    }
                    None => state.handle_notification_with_history_state(
                        incoming_method,
                        &incoming_params,
                        line.started_during_history_load,
                    ),
                }
            }
        }
        Ok(())
    }

    async fn cancel_session<F: FnMut(CliProgressSignal)>(
        &mut self,
        state: &mut TurnState<F>,
        grace: Duration,
    ) -> CancelSessionReport {
        let prompt_id = state
            .primary_prompt
            .unwrap_or_else(|| self.next_id.saturating_sub(1));
        self.cancel_prompt(state, Some(prompt_id), grace, |_| {})
            .await
    }

    async fn cancel_prompt<F: FnMut(CliProgressSignal)>(
        &mut self,
        state: &mut TurnState<F>,
        running_prompt: Option<u64>,
        grace: Duration,
        mut observe: impl FnMut(&Value),
    ) -> CancelSessionReport {
        state.cancelling = true;
        // Cancellation drains for the RPC acknowledgement, not for new prompt
        // events. Any pending frame can no longer supply complete attribution.
        if !self.partial.is_empty() || !self.reader.buffer().is_empty() {
            state.mark_incomplete_file_stream();
        }
        let session_id = state.session_id.clone();
        if session_id.is_none() && state.pending_permission_ids().is_empty() {
            return finish_cancel_report(state, true, false, None);
        }
        let mut io_ok = true;
        let mut failure_reason: Option<&'static str> = None;
        let wait_result = tokio::time::timeout(grace, async {
            if let Some(session_id) = session_id.as_deref()
                && self
                    .notify("session/cancel", json!({ "sessionId": session_id }))
                    .await
                    .is_err()
            {
                io_ok = false;
                failure_reason = Some("session/cancel 전송 실패");
                return;
            }
            if self.cancel_pending_permissions(state).await.is_err() {
                io_ok = false;
                failure_reason = Some("cancelled 응답 전송 실패");
                return;
            }
            if session_id.is_none() {
                return;
            }
            let Some(prompt_id) = running_prompt else {
                return;
            };
            loop {
                let raw = match read_bounded_line(
                    &mut self.reader,
                    &mut self.partial,
                    &mut self.partial_started_during_history_load,
                    state.loading_history,
                )
                .await
                {
                    Ok(Some(line)) => line.bytes,
                    Ok(None) => {
                        io_ok = false;
                        failure_reason = Some("취소 응답 대기 중 스트림 종료");
                        break;
                    }
                    Err(_) => {
                        state.mark_incomplete_file_stream();
                        io_ok = false;
                        failure_reason = Some("취소 응답 수신 실패");
                        break;
                    }
                };
                let Ok(message) = serde_json::from_slice::<Value>(&raw) else {
                    if !raw.trim_ascii().is_empty() {
                        state.mark_incomplete_file_stream();
                    }
                    continue;
                };
                observe(&message);
                if let Some(method) = message.get("method").and_then(Value::as_str) {
                    if let Some(request_id) = message.get("id").filter(|id| !id.is_null()) {
                        let is_permission = method == "session/request_permission";
                        if is_permission {
                            if state.is_permission_reply_started_or_replied(request_id) {
                                continue;
                            }
                            state.record_pending_permission(request_id);
                            state.begin_permission_reply(request_id);
                        }
                        let reply = state.answer_request(
                            request_id,
                            method,
                            message.get("params").unwrap_or(&Value::Null),
                        );
                        if self.write_line(&reply).await.is_err() {
                            io_ok = false;
                            failure_reason = Some(if is_permission {
                                "cancelled 응답 전송 실패"
                            } else {
                                "취소 중 요청 응답 실패"
                            });
                            return;
                        }
                        if is_permission {
                            state.mark_permission_replied(request_id);
                        }
                    }
                    continue;
                }
                if message.get("id").and_then(Value::as_u64) == Some(prompt_id) {
                    break;
                }
            }
        })
        .await;
        if !self.partial.is_empty() {
            state.mark_incomplete_file_stream();
        }
        let timed_out = wait_result.is_err();
        if timed_out {
            io_ok = false;
        }
        finish_cancel_report(state, io_ok, timed_out, failure_reason)
    }

    async fn close_session<F: FnMut(CliProgressSignal)>(&mut self, state: &mut TurnState<F>) {
        let answered =
            tokio::time::timeout(SESSION_CLOSE_GRACE, self.cancel_pending_permissions(state)).await;
        if !matches!(answered, Ok(Ok(()))) || !state.capabilities.can_close {
            return;
        }
        let Some(session_id) = state.session_id.clone() else {
            return;
        };
        if state.loaded_history && !state.prompt_dispatched {
            let guard = LoadingHistoryGuard::enter(state);
            let _ = tokio::time::timeout(
                SESSION_CLOSE_GRACE,
                self.request(
                    "session/close",
                    json!({ "sessionId": session_id }),
                    guard.state,
                ),
            )
            .await;
        } else {
            let _ = tokio::time::timeout(
                SESSION_CLOSE_GRACE,
                self.request("session/close", json!({ "sessionId": session_id }), state),
            )
            .await;
        }
    }

    fn close_stdin(&mut self) {
        self.writer = None;
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SessionOpenMode {
    New,
    Resumed,
    Loaded,
    FellBackToNew,
}

struct OpenedSession {
    session_id: String,
    mode: SessionOpenMode,
    setup: Value,
    prompt: String,
}

impl OpenedSession {
    const fn is_resumed(&self) -> bool {
        matches!(
            self.mode,
            SessionOpenMode::Resumed | SessionOpenMode::Loaded
        )
    }

    const fn is_loaded_history(&self) -> bool {
        matches!(self.mode, SessionOpenMode::Loaded)
    }
}

fn verify_protocol_version(init: &Value) -> Result<(), AcpFailure> {
    match init.get("protocolVersion").and_then(Value::as_u64) {
        Some(ACP_PROTOCOL_VERSION) => Ok(()),
        other => Err(AcpFailure::Protocol(format!(
            "agy acp가 지원하지 않는 ACP 프로토콜 버전({})으로 응답했습니다. 지원 버전: {ACP_PROTOCOL_VERSION}",
            other.map_or_else(|| "없음".to_string(), |version| version.to_string())
        ))),
    }
}

struct LoadingHistoryGuard<'a, F> {
    state: &'a mut TurnState<F>,
}

impl<'a, F> LoadingHistoryGuard<'a, F> {
    fn enter(state: &'a mut TurnState<F>) -> Self {
        state.loading_history = true;
        Self { state }
    }
}

impl<F> Drop for LoadingHistoryGuard<'_, F> {
    fn drop(&mut self) {
        self.state.loading_history = false;
    }
}

async fn load_session_history<W, R, F>(
    conn: &mut AcpConnection<W, R>,
    state: &mut TurnState<F>,
    params: Value,
) -> Result<Value, AcpFailure>
where
    W: AsyncWrite + Unpin,
    R: AsyncRead + Unpin,
    F: FnMut(CliProgressSignal),
{
    let guard = LoadingHistoryGuard::enter(state);
    conn.request("session/load", params, guard.state).await
}

async fn resume_session<W, R, F>(
    conn: &mut AcpConnection<W, R>,
    state: &mut TurnState<F>,
    params: Value,
    caps: AgentCapabilities,
) -> Result<(Value, SessionOpenMode), AcpFailure>
where
    W: AsyncWrite + Unpin,
    R: AsyncRead + Unpin,
    F: FnMut(CliProgressSignal),
{
    if caps.can_resume {
        match conn.request("session/resume", params.clone(), state).await {
            Err(failure)
                if failure.is_method_not_found()
                    && caps.can_load
                    && !state.has_side_effect_evidence() =>
            {
                return load_session_history(conn, state, params)
                    .await
                    .map(|setup| (setup, SessionOpenMode::Loaded));
            }
            other => return other.map(|setup| (setup, SessionOpenMode::Resumed)),
        }
    }
    if caps.can_load {
        return load_session_history(conn, state, params)
            .await
            .map(|setup| (setup, SessionOpenMode::Loaded));
    }
    Err(AcpFailure::Rpc {
        code: JSONRPC_METHOD_NOT_FOUND,
        message: "Agent does not support session resume or load".to_string(),
        data: None,
    })
}

fn with_session_fields(mut params: Value, session_fields: &Value) -> Value {
    if let (Value::Object(params), Value::Object(fields)) = (&mut params, session_fields) {
        params.extend(
            fields
                .iter()
                .map(|(key, value)| (key.clone(), value.clone())),
        );
    }
    params
}

async fn open_session<W, R, F>(
    conn: &mut AcpConnection<W, R>,
    state: &mut TurnState<F>,
    plan: &AcpTurnPlan,
    cwd: &str,
    caps: AgentCapabilities,
    session_fields: &Value,
) -> Result<OpenedSession, AcpFailure>
where
    W: AsyncWrite + Unpin,
    R: AsyncRead + Unpin,
    F: FnMut(CliProgressSignal),
{
    let mut fell_back_from_resume = false;
    if let Some(resume_id) = plan.resume_session_id.as_deref() {
        if caps.can_resume || caps.can_load {
            let params = with_session_fields(
                json!({ "sessionId": resume_id, "cwd": cwd }),
                session_fields,
            );
            state.session_id = Some(resume_id.to_string());
            match resume_session(conn, state, params, caps).await {
                Ok((setup, mode)) => {
                    let session_id = setup
                        .get("sessionId")
                        .and_then(Value::as_str)
                        .filter(|id| !id.is_empty())
                        .unwrap_or(resume_id)
                        .to_string();
                    state.session_id = Some(session_id.clone());
                    return Ok(OpenedSession {
                        session_id,
                        mode,
                        setup,
                        prompt: plan.prompt.clone(),
                    });
                }
                Err(failure) if failure.is_rpc() => {
                    state.session_id = None;
                    state.active_mode = None;
                    state.active_model = None;
                    state.active_config_model = None;
                    state.active_thought_level = None;
                    state.active_thought_levels = None;
                    let raw_detail = failure.describe("");
                    if plan.surface_session_not_found {
                        if classify_acp_error_category(&raw_detail)
                            == AgyAcpErrorCategory::GeneralFailure
                            && classify_acp_error_code(&raw_detail) == "cli_failed"
                        {
                            let sanitized_detail = raw_detail.replace(resume_id, "[session]");
                            return Err(AcpFailure::SessionNotFound {
                                detail: sanitized_detail,
                            });
                        }
                        return Err(failure);
                    }
                    if state.has_side_effect_evidence() {
                        return Err(failure);
                    }
                    let has_data = matches!(&failure, AcpFailure::Rpc { data: Some(_), .. });
                    if (has_data || !failure.is_method_not_found()) && !raw_detail.is_empty() {
                        state.record_diagnostic(format!(
                            "Antigravity 세션 재개 실패로 새 세션으로 전환합니다: {raw_detail}"
                        ));
                    }
                    fell_back_from_resume = true;
                }
                Err(err) => {
                    state.session_id = None;
                    state.active_mode = None;
                    state.active_model = None;
                    state.active_config_model = None;
                    state.active_thought_level = None;
                    state.active_thought_levels = None;
                    return Err(err);
                }
            }
        } else if plan.surface_session_not_found {
            return Err(AcpFailure::SessionNotFound {
                detail: "agent does not support session resume or load".to_string(),
            });
        } else {
            fell_back_from_resume = true;
        }
    }
    let setup = conn
        .request(
            "session/new",
            with_session_fields(json!({ "cwd": cwd }), session_fields),
            state,
        )
        .await?;
    let session_id = setup
        .get("sessionId")
        .and_then(Value::as_str)
        .filter(|id| !id.is_empty())
        .ok_or_else(|| AcpFailure::Protocol("agy acp가 세션 ID를 돌려주지 않았습니다".to_string()))?
        .to_string();
    let prompt = match (&plan.resume_session_id, &plan.fallback_prompt) {
        (Some(_), Some(fallback)) => fallback.clone(),
        _ => plan.prompt.clone(),
    };
    Ok(OpenedSession {
        session_id,
        mode: if fell_back_from_resume {
            SessionOpenMode::FellBackToNew
        } else {
            SessionOpenMode::New
        },
        setup,
        prompt,
    })
}

async fn set_config_option<W, R, F>(
    conn: &mut AcpConnection<W, R>,
    state: &mut TurnState<F>,
    session_id: &str,
    config_id: &str,
    value: &str,
) -> Result<Option<Value>, AcpFailure>
where
    W: AsyncWrite + Unpin,
    R: AsyncRead + Unpin,
    F: FnMut(CliProgressSignal),
{
    match conn
        .request(
            "session/set_config_option",
            json!({ "sessionId": session_id, "configId": config_id, "value": value }),
            state,
        )
        .await
    {
        Ok(payload) => {
            state.sync_setup(&payload);
            verify_config_response_model(&payload, config_id)?;
            Ok(Some(payload))
        }
        Err(failure) if failure.is_rpc() => {
            let detail = failure.describe("");
            if config_id == THOUGHT_LEVEL_CONFIG_ID {
                let message = if detail.is_empty() {
                    format!(
                        "Antigravity thought_level(\"{value}\") 설정이 거부되어 기본값으로 폴백합니다."
                    )
                } else {
                    format!(
                        "Antigravity thought_level(\"{value}\") 설정이 거부되어 기본값으로 폴백합니다: {detail}"
                    )
                };
                state.record_diagnostic(message);
            } else if !detail.is_empty() {
                state.record_diagnostic(format!(
                    "Antigravity {config_id}(\"{value}\") 설정이 거부되었습니다: {detail}"
                ));
            }
            Ok(None)
        }
        Err(failure) => Err(failure),
    }
}

enum ConfigOptionOutcome {
    Unchanged,
    Updated,
    Rejected,
}

impl ConfigOptionOutcome {
    fn is_applied(&self) -> bool {
        !matches!(self, Self::Rejected)
    }
}

async fn apply_config_option_if_changed<W, R, F>(
    conn: &mut AcpConnection<W, R>,
    state: &mut TurnState<F>,
    session_id: &str,
    config_id: &str,
    current_value: Option<&str>,
    target_value: &str,
) -> Result<ConfigOptionOutcome, AcpFailure>
where
    W: AsyncWrite + Unpin,
    R: AsyncRead + Unpin,
    F: FnMut(CliProgressSignal),
{
    if current_value == Some(target_value) {
        return Ok(ConfigOptionOutcome::Unchanged);
    }
    match set_config_option(conn, state, session_id, config_id, target_value).await? {
        Some(_) => Ok(ConfigOptionOutcome::Updated),
        None => Ok(ConfigOptionOutcome::Rejected),
    }
}

fn ensure_active_model_not_placeholder<F>(state: &TurnState<F>) -> Result<(), AcpFailure> {
    if let Some(model) = state
        .active_model
        .as_deref()
        .filter(|model| is_placeholder_model_key(model))
    {
        return Err(AcpFailure::Protocol(format!(
            "Antigravity 세션이 플레이스홀더 모델({model})에 연결되어 작업을 계속할 수 없습니다."
        )));
    }
    Ok(())
}

fn ensure_read_only_mode_confirmed<F>(state: &TurnState<F>) -> Result<(), AcpFailure> {
    if state.tool_profile == ToolProfile::WriteWorker
        && !matches!(
            state.permission_policy,
            TurnPermissionPolicy::ReadOnly | TurnPermissionPolicy::UnattendedReject
        )
    {
        return Ok(());
    }
    if state.active_mode.as_deref() == Some(PLAN_MODE_ID) {
        return Ok(());
    }
    Err(AcpFailure::Protocol(format!(
        "Antigravity 읽기 전용 격리를 위한 plan 모드 전환이 확인되지 않았습니다 (현재 모드: {})",
        state.active_mode.as_deref().unwrap_or("미확인")
    )))
}

async fn apply_read_only_mode<W, R, F>(
    conn: &mut AcpConnection<W, R>,
    state: &mut TurnState<F>,
    opened: &OpenedSession,
) -> Result<(), AcpFailure>
where
    W: AsyncWrite + Unpin,
    R: AsyncRead + Unpin,
    F: FnMut(CliProgressSignal),
{
    if state.tool_profile == ToolProfile::WriteWorker
        && !matches!(
            state.permission_policy,
            TurnPermissionPolicy::ReadOnly | TurnPermissionPolicy::UnattendedReject
        )
    {
        return Ok(());
    }
    let offers_plan_option = config_option_values(&opened.setup, MODE_CONFIG_ID)
        .is_some_and(|values| values.iter().any(|value| value == PLAN_MODE_ID));
    if offers_plan_option {
        let resp = conn
            .request(
                "session/set_config_option",
                json!({
                    "sessionId": opened.session_id,
                    "configId": MODE_CONFIG_ID,
                    "value": PLAN_MODE_ID,
                }),
                state,
            )
            .await?;
        state.sync_setup(&resp);
        conn.drain_buffered_notifications(state).await?;
        return ensure_read_only_mode_confirmed(state);
    }
    if available_mode_ids(&opened.setup)
        .iter()
        .any(|mode| mode == PLAN_MODE_ID)
    {
        let resp = conn
            .request(
                "session/set_mode",
                json!({ "sessionId": opened.session_id, "modeId": PLAN_MODE_ID }),
                state,
            )
            .await?;
        state.sync_setup(&resp);
        conn.drain_buffered_notifications(state).await?;
        return ensure_read_only_mode_confirmed(state);
    }
    Err(AcpFailure::Protocol(
        "Antigravity 읽기 전용 격리를 위한 plan 모드를 에이전트가 지원하지 않습니다".to_string(),
    ))
}

async fn apply_model_selection<W, R, F>(
    conn: &mut AcpConnection<W, R>,
    state: &mut TurnState<F>,
    opened: &OpenedSession,
    plan: &AcpTurnPlan,
) -> Result<(), AcpFailure>
where
    W: AsyncWrite + Unpin,
    R: AsyncRead + Unpin,
    F: FnMut(CliProgressSignal),
{
    let models = config_option_values(&opened.setup, MODEL_CONFIG_ID).unwrap_or_default();
    let levels = config_option_values(&opened.setup, THOUGHT_LEVEL_CONFIG_ID).unwrap_or_default();
    let current_model = state
        .active_config_model
        .clone()
        .or_else(|| config_option_current_value(&opened.setup, MODEL_CONFIG_ID));
    let mut current_level = state
        .active_thought_level
        .clone()
        .or_else(|| config_option_current_value(&opened.setup, THOUGHT_LEVEL_CONFIG_ID));
    let effort = plan.effort.as_deref();
    let session_id = opened.session_id.as_str();
    let Some(model) = plan.model.as_deref() else {
        if opened.is_resumed() {
            if let Some(default_opt) = models
                .iter()
                .find(|value| value.eq_ignore_ascii_case(DEFAULT_MODE_ID))
                .cloned()
            {
                let prev_thought_level = state.active_thought_level.take();
                let prev_thought_levels = state.active_thought_levels.take();
                let outcome = apply_config_option_if_changed(
                    conn,
                    state,
                    session_id,
                    MODEL_CONFIG_ID,
                    current_model.as_deref(),
                    &default_opt,
                )
                .await?;
                match outcome {
                    ConfigOptionOutcome::Updated => {
                        conn.drain_buffered_notifications(state).await?;
                        current_level = state.active_thought_level.clone();
                    }
                    ConfigOptionOutcome::Unchanged => {
                        if state.active_thought_level.is_none() {
                            state.active_thought_level = prev_thought_level;
                        }
                        if state.active_thought_levels.is_none() {
                            state.active_thought_levels = prev_thought_levels;
                        }
                    }
                    ConfigOptionOutcome::Rejected => {
                        return Err(AcpFailure::Protocol(format!(
                            "Antigravity 재개 세션의 모델을 기본 모델({default_opt})로 되돌리지 못했습니다"
                        )));
                    }
                }
            } else if let Some(default_direct) =
                available_model_ids(&opened.setup).and_then(|ids| {
                    ids.into_iter()
                        .find(|id| id.eq_ignore_ascii_case(DEFAULT_MODE_ID))
                })
            {
                let current_direct = state
                    .active_model
                    .clone()
                    .or_else(|| direct_model_current_value(&opened.setup));
                if current_direct.as_deref() != Some(default_direct.as_str()) {
                    state.active_thought_level = None;
                    state.active_thought_levels = None;
                    let resp = conn
                        .request(
                            "session/set_model",
                            json!({ "sessionId": session_id, "modelId": default_direct }),
                            state,
                        )
                        .await?;
                    state.sync_setup(&resp);
                    verify_config_response_model(&resp, MODEL_CONFIG_ID)?;
                    conn.drain_buffered_notifications(state).await?;
                    current_level = state.active_thought_level.clone();
                }
            }
        }
        let effective_levels = state
            .active_thought_levels
            .as_deref()
            .unwrap_or(levels.as_slice());
        if let Some(level) = effort.and_then(|wanted| {
            effective_levels
                .iter()
                .find(|value| value.eq_ignore_ascii_case(wanted))
                .cloned()
        }) {
            apply_config_option_if_changed(
                conn,
                state,
                session_id,
                THOUGHT_LEVEL_CONFIG_ID,
                current_level.as_deref(),
                &level,
            )
            .await?;
        }
        return Ok(());
    };
    if is_placeholder_model_key(model) {
        return Err(AcpFailure::Protocol(format!(
            "Antigravity 세션에 내부 플레이스홀더 모델({model})을 선택할 수 없습니다."
        )));
    }
    if let ModelSelection::Config {
        model: base,
        thought_level,
    } = resolve_model_selection(model, effort, &models, &levels)
    {
        let prev_thought_level = state.active_thought_level.take();
        let prev_thought_levels = state.active_thought_levels.take();
        let model_outcome = apply_config_option_if_changed(
            conn,
            state,
            session_id,
            MODEL_CONFIG_ID,
            current_model.as_deref(),
            base,
        )
        .await?;
        match model_outcome {
            ConfigOptionOutcome::Updated => {
                conn.drain_buffered_notifications(state).await?;
                current_level = state.active_thought_level.clone();
            }
            ConfigOptionOutcome::Unchanged | ConfigOptionOutcome::Rejected => {
                if state.active_thought_level.is_none() {
                    state.active_thought_level = prev_thought_level;
                }
                if state.active_thought_levels.is_none() {
                    state.active_thought_levels = prev_thought_levels;
                }
            }
        }
        if model_outcome.is_applied() {
            let effective_thought_level: Option<String> = if model == base {
                let effective_levels = state
                    .active_thought_levels
                    .as_deref()
                    .unwrap_or(levels.as_slice());
                effort.and_then(|wanted| {
                    effective_levels
                        .iter()
                        .find(|value| value.eq_ignore_ascii_case(wanted))
                        .cloned()
                })
            } else {
                thought_level.map(ToString::to_string)
            };
            if let Some(level) = effective_thought_level.as_deref() {
                let _ = apply_config_option_if_changed(
                    conn,
                    state,
                    session_id,
                    THOUGHT_LEVEL_CONFIG_ID,
                    current_level.as_deref(),
                    level,
                )
                .await?;
            }
            return Ok(());
        }
    }
    let direct_model_listed =
        available_model_ids(&opened.setup).is_none_or(|ids| ids.iter().any(|id| id == model));
    let current_direct_model = state
        .active_model
        .clone()
        .or_else(|| direct_model_current_value(&opened.setup));
    if direct_model_listed && current_direct_model.as_deref() == Some(model) {
        return Ok(());
    }
    let resp = conn
        .request(
            "session/set_model",
            json!({ "sessionId": session_id, "modelId": model }),
            state,
        )
        .await?;
    state.sync_setup(&resp);
    verify_config_response_model(&resp, MODEL_CONFIG_ID)?;
    Ok(())
}

fn effective_model(plan: &AcpTurnPlan, setup: &Value) -> Option<String> {
    plan.model
        .as_deref()
        .filter(|id| !id.is_empty() && !is_placeholder_model_key(id))
        .map(ToString::to_string)
        .or_else(|| direct_model_current_value(setup).filter(|id| !is_placeholder_model_key(id)))
        .or_else(|| {
            config_option_current_value(setup, MODEL_CONFIG_ID)
                .filter(|id| !is_placeholder_model_key(id))
        })
}

fn effective_model_for_state<F>(
    plan: &AcpTurnPlan,
    state: &TurnState<F>,
    setup: &Value,
) -> Option<String> {
    plan.model
        .as_deref()
        .filter(|id| !id.is_empty() && !is_placeholder_model_key(id))
        .map(ToString::to_string)
        .or_else(|| {
            state
                .active_model
                .as_deref()
                .filter(|id| !id.is_empty() && !is_placeholder_model_key(id))
                .map(ToString::to_string)
        })
        .or_else(|| effective_model(plan, setup))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct PreConnectModelBinding<'a> {
    pub requested_model: Option<&'a str>,
    pub observed_active_model: Option<&'a str>,
    pub observed_config_model: Option<&'a str>,
    pub cli_version: Option<&'a str>,
    pub fingerprint_matched: bool,
    pub probe_ok: bool,
    pub observed_signal: ObservedNativeOrchestrationSignal,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PreConnectPmMcpGuard {
    WithholdModelUnconfirmed,
    WithholdModelBindingMismatch,
    WithholdOrchestrationUnverified(OrchestrationCapability),
    Verified(OrchestrationCapability),
}

impl PreConnectPmMcpGuard {
    pub(crate) const fn allows_pm_mcp_attachment(self) -> bool {
        match self {
            Self::Verified(cap) => cap.allows_host_exclusive(),
            Self::WithholdModelUnconfirmed
            | Self::WithholdModelBindingMismatch
            | Self::WithholdOrchestrationUnverified(_) => false,
        }
    }
}

pub(crate) fn observed_active_model_for_orchestration<'a>(
    active_model: Option<&'a str>,
    active_config_model: Option<&'a str>,
) -> Option<&'a str> {
    active_model
        .map(str::trim)
        .filter(|id| {
            !id.is_empty() && !id.eq_ignore_ascii_case("default") && !is_placeholder_model_key(id)
        })
        .or_else(|| {
            active_config_model.map(str::trim).filter(|id| {
                !id.is_empty()
                    && !id.eq_ignore_ascii_case("default")
                    && !is_placeholder_model_key(id)
            })
        })
}

pub(crate) fn evaluate_pre_connect_pm_mcp_guard(
    binding: &PreConnectModelBinding<'_>,
) -> PreConnectPmMcpGuard {
    let Some(observed) = observed_active_model_for_orchestration(
        binding.observed_active_model,
        binding.observed_config_model,
    ) else {
        return PreConnectPmMcpGuard::WithholdModelUnconfirmed;
    };
    if let Some(requested) = binding
        .requested_model
        .map(str::trim)
        .filter(|id| !id.is_empty() && !id.eq_ignore_ascii_case("default"))
        && (is_placeholder_model_key(requested) || requested != observed)
    {
        return PreConnectPmMcpGuard::WithholdModelBindingMismatch;
    }
    let capability = SupportedProvider::Agy.resolve_model_orchestration(&ModelOrchestrationQuery {
        model_id: Some(observed),
        resolved_model_id: Some(observed),
        cli_version: binding.cli_version,
        fingerprint_matched: binding.fingerprint_matched,
        transport: OrchestrationTransport::AcpStdio,
        probe_ok: binding.probe_ok,
        observed_signal: binding.observed_signal,
    });
    if !capability.evidence.is_trusted() || capability.mode == ModelOrchestrationMode::Unknown {
        return PreConnectPmMcpGuard::WithholdOrchestrationUnverified(capability);
    }
    PreConnectPmMcpGuard::Verified(capability)
}

fn build_allowed_attachment_roots(data_dir: Option<&Path>, plan: &AcpTurnPlan) -> Vec<PathBuf> {
    let mut roots = Vec::new();
    if let Some(dir) = data_dir {
        roots.push(dir.join("chat-attachments"));
    }
    for root in &plan.extra_attachment_roots {
        if !root.as_os_str().is_empty() && !roots.iter().any(|existing| existing == root) {
            roots.push(root.clone());
        }
    }
    roots
}

async fn build_acp_prompt_blocks(
    guarded_prompt: &str,
    attachments: &[SavedChatAttachment],
    allow_image_blocks: bool,
    allowed_roots: &[PathBuf],
) -> Result<Vec<Value>, AcpFailure> {
    let mut blocks = vec![json!({ "type": "text", "text": guarded_prompt })];
    if !allow_image_blocks {
        return Ok(blocks);
    }
    let roots = allowed_roots.to_vec();
    for att in crate::chat_attachments::ordered_images_for_provider(attachments) {
        let att_owned = att.clone();
        let roots_owned = roots.clone();
        let read_result = tokio::task::spawn_blocking(move || {
            read_verified_image_attachment(&att_owned, &roots_owned)
        })
        .await
        .map_err(|err| AcpFailure::Protocol(format!("Image attachment read task failed: {err}")))?;
        let (bytes, verified_mime) = match read_result {
            Ok(pair) => pair,
            Err(err) => {
                if let Some(num) = att.image_number {
                    return Err(AcpFailure::Protocol(format!(
                        "Numbered image attachment #{num} could not be read: {err}"
                    )));
                }
                continue;
            }
        };
        blocks.push(json!({
            "type": "image",
            "data": encode_base64(&bytes),
            "mimeType": verified_mime,
        }));
    }
    Ok(blocks)
}

fn has_one_inline_image(blocks: &[Value]) -> bool {
    matches!(blocks,[text,image] if text["type"]=="text" && image["type"]=="image" && image["data"].as_str().is_some_and(|data|!data.is_empty()))
}

async fn build_verified_acp_prompt_blocks(
    prompt: &str,
    plan: &AcpTurnPlan,
    can_image_prompt: bool,
    allowed_roots: &[PathBuf],
    data_dir: Option<&Path>,
) -> Result<Vec<Value>, AcpFailure> {
    let is_boxing = matches!(plan.routing, Some(RoutingToolset::Boxing));
    let requires_image = plan.require_inline_image || is_boxing;
    if requires_image && !can_image_prompt {
        return Err(AcpFailure::InvalidVisualDecision(format!(
            "이 모델은 그림을 볼 수 없어 화면 판단을 실행하지 않았습니다. {}",
            crate::providers::feature_flags::visual_decision_model_guidance_for(
                data_dir,
                is_boxing,
                Some(plan.provider),
            )
        )));
    }
    let prompt_blocks =
        build_acp_prompt_blocks(prompt, &plan.attachments, can_image_prompt, allowed_roots)
            .await
            .map_err(|err| match err {
                AcpFailure::Protocol(msg) if requires_image => {
                    AcpFailure::InvalidVisualDecision(msg)
                }
                other => other,
            })?;
    if requires_image && !has_one_inline_image(&prompt_blocks) {
        return Err(AcpFailure::InvalidVisualDecision(
            "Visual decision requires one verified inline image".to_owned(),
        ));
    }
    Ok(prompt_blocks)
}

fn mcp_capabilities(init: &Value) -> (bool, bool) {
    let http_supported = init
        .pointer("/agentCapabilities/mcpCapabilities/http")
        .and_then(Value::as_bool)
        == Some(true);
    let sse_supported = init
        .pointer("/agentCapabilities/mcpCapabilities/sse")
        .and_then(Value::as_bool)
        == Some(true);
    (http_supported, sse_supported)
}

fn acp_initialize_params() -> Value {
    json!({
        "protocolVersion": ACP_PROTOCOL_VERSION,
        "clientCapabilities": {
            "fs": { "readTextFile": false, "writeTextFile": false },
            "terminal": false,
        },
        "clientInfo": {
            "name": ACP_CLIENT_NAME,
            "title": ACP_CLIENT_TITLE,
            "version": ACP_CLIENT_VERSION,
        },
    })
}

fn is_plan_acp_mode(mode: Option<&str>) -> bool {
    mode.map(str::trim)
        .is_some_and(|active| active.eq_ignore_ascii_case(PLAN_MODE_ID))
}

fn is_supervised_safe_acp_mode(mode: Option<&str>) -> bool {
    match mode.map(str::trim).filter(|m| !m.is_empty()) {
        None => true,
        Some(active) => SUPERVISED_SAFE_MODE_IDS
            .iter()
            .any(|safe| safe.eq_ignore_ascii_case(active)),
    }
}

async fn apply_non_escalated_permission_mode<W, R, F>(
    conn: &mut AcpConnection<W, R>,
    state: &mut TurnState<F>,
    opened: &OpenedSession,
) -> Result<(), AcpFailure>
where
    W: AsyncWrite + Unpin,
    R: AsyncRead + Unpin,
    F: FnMut(CliProgressSignal),
{
    if state.tool_profile != ToolProfile::WriteWorker
        || matches!(
            state.permission_policy,
            TurnPermissionPolicy::ReadOnly | TurnPermissionPolicy::UnattendedReject
        )
    {
        return Ok(());
    }
    let requires_non_escalated = matches!(
        state.permission_policy,
        TurnPermissionPolicy::Supervised | TurnPermissionPolicy::BotWorkspaceWrite
    ) || (state.permission_policy
        == TurnPermissionPolicy::WorkspaceAutoEdit
        && state.asks_user);
    let stuck_in_plan = opened.is_resumed() && is_plan_acp_mode(state.active_mode.as_deref());
    if !stuck_in_plan
        && (!requires_non_escalated || is_supervised_safe_acp_mode(state.active_mode.as_deref()))
    {
        return Ok(());
    }
    let mode_ok = |active: Option<&str>| {
        if requires_non_escalated {
            is_supervised_safe_acp_mode(active)
        } else {
            !is_plan_acp_mode(active)
        }
    };
    let offers_default_option = config_option_values(&opened.setup, MODE_CONFIG_ID)
        .is_some_and(|values| values.iter().any(|value| value == DEFAULT_MODE_ID));
    if offers_default_option {
        let resp = conn
            .request(
                "session/set_config_option",
                json!({
                    "sessionId": opened.session_id,
                    "configId": MODE_CONFIG_ID,
                    "value": DEFAULT_MODE_ID,
                }),
                state,
            )
            .await?;
        state.sync_setup(&resp);
        conn.drain_buffered_notifications(state).await?;
        if mode_ok(state.active_mode.as_deref()) {
            return Ok(());
        }
    } else if available_mode_ids(&opened.setup)
        .iter()
        .any(|mode| mode == DEFAULT_MODE_ID)
    {
        let resp = conn
            .request(
                "session/set_mode",
                json!({ "sessionId": opened.session_id, "modeId": DEFAULT_MODE_ID }),
                state,
            )
            .await?;
        state.sync_setup(&resp);
        conn.drain_buffered_notifications(state).await?;
        if mode_ok(state.active_mode.as_deref()) {
            return Ok(());
        }
    }
    if is_plan_acp_mode(state.active_mode.as_deref()) {
        return Err(AcpFailure::Protocol(format!(
            "Antigravity 세션을 plan 모드에서 기본 모드로 되돌리지 못했습니다 (현재 모드: {})",
            state.active_mode.as_deref().unwrap_or("미확인")
        )));
    }
    Err(AcpFailure::Protocol(format!(
        "Antigravity 권한 모드를 더 강한 모드로 대체할 수 없습니다 (현재 모드: {})",
        state.active_mode.as_deref().unwrap_or("미확인")
    )))
}

fn verify_reconnect_identity(
    init: &Value,
    setup: &Value,
    identity_guard: Option<&AgyAcpIdentityGuard>,
) -> Result<(), AcpFailure> {
    let Some(guard) = identity_guard.filter(|g| g.require_verified_on_reconnect) else {
        return Ok(());
    };
    let observed =
        extract_acp_non_secret_identity(setup).or_else(|| extract_acp_non_secret_identity(init));
    match (&guard.expected_identity, &observed) {
        (Some(expected), Some(actual))
            if expected.subject == actual.subject
                && expected.organization == actual.organization =>
        {
            Ok(())
        }
        (Some(_), Some(_)) => Err(AcpFailure::IdentityUnverified {
            reason: AgyIdentityBlockReason::IdentityMismatchAfterReconnect,
        }),
        _ => Err(AcpFailure::IdentityUnverified {
            reason: AgyIdentityBlockReason::IdentityUnverifiedAfterDisconnect,
        }),
    }
}

async fn run_post_open_setup<W, R, F>(
    conn: &mut AcpConnection<W, R>,
    state: &mut TurnState<F>,
    opened: &OpenedSession,
    effective_plan: &AcpTurnPlan,
) -> Result<(), AcpFailure>
where
    W: AsyncWrite + Unpin,
    R: AsyncRead + Unpin,
    F: FnMut(CliProgressSignal),
{
    conn.drain_buffered_notifications(state).await?;
    apply_model_selection(conn, state, opened, effective_plan).await?;
    conn.drain_buffered_notifications(state).await?;
    ensure_active_model_not_placeholder(state)?;
    apply_read_only_mode(conn, state, opened).await?;
    conn.drain_buffered_notifications(state).await?;
    ensure_read_only_mode_confirmed(state)?;
    apply_non_escalated_permission_mode(conn, state, opened).await?;
    ensure_active_model_not_placeholder(state)?;
    Ok(())
}

#[cfg(test)]
async fn drive_turn<W, R, F>(
    conn: &mut AcpConnection<W, R>,
    state: &mut TurnState<F>,
    plan: &AcpTurnPlan,
    cwd: &str,
) -> Result<String, AcpFailure>
where
    W: AsyncWrite + Unpin,
    R: AsyncRead + Unpin,
    F: FnMut(CliProgressSignal),
{
    drive_turn_with_identity_guard(conn, state, plan, cwd, None, false, None).await
}

async fn drive_turn_with_identity_guard<W, R, F>(
    conn: &mut AcpConnection<W, R>,
    state: &mut TurnState<F>,
    plan: &AcpTurnPlan,
    cwd: &str,
    identity_guard: Option<&AgyAcpIdentityGuard>,
    history_needed: bool,
    pending_resume_identity: Option<&AgyAccountIdentity>,
) -> Result<String, AcpFailure>
where
    W: AsyncWrite + Unpin,
    R: AsyncRead + Unpin,
    F: FnMut(CliProgressSignal),
{
    let init = conn
        .request("initialize", acp_initialize_params(), state)
        .await?;
    verify_protocol_version(&init)?;
    if state.missing_private_chat_dir {
        let expected = pending_resume_identity
            .or_else(|| identity_guard.and_then(|guard| guard.expected_identity.as_ref()));
        if let Some(expected_id) = expected {
            let init_identity = extract_acp_non_secret_identity(&init);
            let matches = init_identity.as_ref().is_some_and(|actual| {
                actual.subject == expected_id.subject
                    && actual.organization == expected_id.organization
            });
            if !matches {
                state.pending_identity_rejection = if init_identity.is_some() {
                    PendingIdentityRejection::ConfirmedDifferent
                } else {
                    PendingIdentityRejection::MissingUnverified
                };
                return Err(AcpFailure::IdentityUnverified {
                    reason: if init_identity.is_some() {
                        AgyIdentityBlockReason::IdentityMismatchAfterReconnect
                    } else {
                        AgyIdentityBlockReason::IdentityUnverifiedAfterDisconnect
                    },
                });
            }
        }
        return Err(AcpFailure::SessionNotFound {
            detail: "previous private conversation directory not found".to_string(),
        });
    }
    let mut resolved_plan;
    let pending_guard;
    let (effective_plan, effective_history_needed, effective_identity_guard) =
        if let Some(expected) = pending_resume_identity {
            let init_identity = extract_acp_non_secret_identity(&init);
            let init_matches = init_identity.as_ref().is_some_and(|actual| {
                actual.subject == expected.subject && actual.organization == expected.organization
            });
            if init_matches {
                pending_guard = Some(AgyAcpIdentityGuard {
                    expected_identity: Some(expected.clone()),
                    require_verified_on_reconnect: true,
                });
                (
                    plan,
                    history_needed,
                    identity_guard.or(pending_guard.as_ref()),
                )
            } else {
                state.pending_identity_rejection = if init_identity.is_some() {
                    PendingIdentityRejection::ConfirmedDifferent
                } else {
                    PendingIdentityRejection::MissingUnverified
                };
                if let Some((_, handoff)) = &mut state.verbatim_command {
                    *handoff = None;
                }
                resolved_plan = plan.clone();
                resolved_plan.resume_session_id = None;
                resolved_plan.fallback_prompt = None;
                (&resolved_plan, false, identity_guard)
            }
        } else {
            (plan, history_needed, identity_guard)
        };
    let caps = AgentCapabilities::from_init(&init);
    state.capabilities = caps;
    if !mcp_capabilities(&init).0 {
        state.question_mcp = None;
    }
    let session_fields = state.build_session_mcp_fields(&init)?;
    let opened = open_session(conn, state, effective_plan, cwd, caps, &session_fields).await?;
    state.session_id = Some(opened.session_id.clone());
    state.resumed_session = opened.is_resumed();
    state.loaded_history = opened.is_loaded_history();
    state.sync_setup(&opened.setup);
    let setup_result = if opened.is_loaded_history() {
        let guard = LoadingHistoryGuard::enter(state);
        run_post_open_setup(conn, guard.state, &opened, effective_plan).await
    } else {
        run_post_open_setup(conn, state, &opened, effective_plan).await
    };
    setup_result?;
    state.observed_identity = extract_acp_non_secret_identity(&opened.setup)
        .or_else(|| extract_acp_non_secret_identity(&init));
    verify_reconnect_identity(&init, &opened.setup, effective_identity_guard)?;
    if effective_history_needed && effective_plan.surface_session_not_found {
        return Err(AcpFailure::SessionNotFound {
            detail: "session resume withheld after login failure".to_string(),
        });
    }
    state.usage.model = effective_model_for_state(effective_plan, state, &opened.setup);
    let (guarded_prompt, handoff) = state
        .verbatim_command
        .take()
        .unwrap_or_else(|| (guard_non_user_slash_commands(&opened.prompt), None));
    let mut prompt_blocks = build_verified_acp_prompt_blocks(
        &guarded_prompt,
        plan,
        caps.can_image_prompt,
        &state.allowed_attachment_roots,
        state.data_dir.as_deref(),
    )
    .await?;
    if !opened.is_resumed()
        && let Some(context) = handoff
    {
        prompt_blocks.push(json!({"type": "text", "text": escape_bare_slash_tokens(&context)}));
    }
    if opened.is_loaded_history() {
        let guard = LoadingHistoryGuard::enter(state);
        conn.drain_buffered_notifications(guard.state).await?;
    }
    let prompt_params = json!({
        "sessionId": opened.session_id,
        "prompt": prompt_blocks,
    });
    state.capture_updates = true;
    state.record_evidence(|ev| {
        ev.provider_session = Some(ProviderSession {
            id: opened.session_id.clone(),
            record_root: state.record_root.clone(),
        });
    });
    state.watch_team(&opened.session_id);
    let result = match conn.send_request("session/prompt", prompt_params).await {
        Ok(prompt_id) => {
            state.primary_prompt = Some(prompt_id);
            state.prompt_dispatched = true;
            state.record_evidence(|ev| ev.prompt_dispatched = true);
            if let Some(routing) = &state.routing {
                routing.gate.open();
            }
            conn.await_response(prompt_id, state, TurnState::seal_routing_decision)
                .await
        }
        Err(failure) => Err(failure),
    };
    state.delivery_rx = None;
    state.capture_updates = false;
    let result = result?;
    state.absorb_prompt_usage(&result);
    let stop_reason = result
        .get("stopReason")
        .and_then(Value::as_str)
        .filter(|reason| ACP_STOP_REASONS.contains(reason))
        .map(ToString::to_string)
        .ok_or_else(|| {
            AcpFailure::Protocol(
                "agy가 응답 종료 사유(stopReason)를 보내지 않았거나 알 수 없는 값을 보냈습니다."
                    .to_string(),
            )
        })?;
    if !matches!(stop_reason.as_str(), "refusal" | "cancelled")
        && let Some(executor_error) = state.executor_error_frame()
    {
        return Err(AcpFailure::Protocol(executor_error));
    }
    Ok(stop_reason)
}

async fn drain_bounded_stderr<R: AsyncRead + Unpin>(mut pipe: R) -> String {
    let mut kept = Vec::new();
    let mut truncated = false;
    let mut chunk = [0u8; 8192];
    while let Ok(read) = pipe.read(&mut chunk).await {
        if read == 0 {
            break;
        }
        append_capped_chunk(
            &mut kept,
            &mut truncated,
            MAX_CLI_STDERR_BYTES,
            &chunk[..read],
        );
    }
    finalize_capped_stream_bytes(&kept, MAX_CLI_STDERR_BYTES, truncated, "stderr")
}

async fn collect_stderr(task: Option<tokio::task::JoinHandle<String>>) -> String {
    let Some(task) = task else {
        return String::new();
    };
    match tokio::time::timeout(STDERR_COLLECT_GRACE, task).await {
        Ok(Ok(text)) => text,
        _ => String::new(),
    }
}

async fn settle_child(child: &mut tokio::process::Child, child_pgid: Option<u32>, grace: Duration) {
    let _ = tokio::time::timeout(CHILD_EXIT_GRACE, child.wait()).await;
    reap_child_process_group(child_pgid, grace).await;
}

fn absolute_cwd(cwd: &Path) -> PathBuf {
    std::path::absolute(cwd).unwrap_or_else(|_| cwd.to_path_buf())
}

enum TurnInterrupt {
    Cancelled,
    TimedOut,
    Failure(AcpFailure),
}

async fn wait_cancel(cancel_rx: Option<tokio::sync::oneshot::Receiver<()>>) {
    match cancel_rx {
        Some(rx) => {
            let _ = rx.await;
        }
        None => std::future::pending().await,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgyPmSandboxTurnError {
    pub code: String,
    pub message: String,
}

impl From<CliTurnError> for AgyPmSandboxTurnError {
    fn from(err: CliTurnError) -> Self {
        Self {
            code: err.code.to_string(),
            message: err.message,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgyPmSandboxTurnOutput {
    pub text: String,
}

#[cfg(test)]
async fn run_agy_acp_turn_with_identity_guard(
    command: Command,
    plan: &AcpTurnPlan,
    cwd: &Path,
    data_dir: Option<&Path>,
    identity_guard: Option<&AgyAcpIdentityGuard>,
) -> Result<AgyPmSandboxTurnOutput, AgyPmSandboxTurnError> {
    let support = crate::providers::agy_sandbox_profile::agy_pm_sandbox_support_for_desk(data_dir);
    let host_ctx =
        data_dir.map(
            |dir| crate::providers::agy_sandbox_profile::AgyPmSandboxHostContext {
                data_dir: Some(dir.to_path_buf()),
                lock_home: None,
                token_file: None,
                desk_port: None,
                attach_port: None,
            },
        );
    let output = run_agy_acp_turn_inner(
        command,
        AcpTurnRequest {
            plan,
            cwd,
            heartbeat_interval: Duration::from_secs(5),
            usage_sink: None,
            file_sink: None,
            evidence_sink: None,
            launch_gate: None,
            cancel_rx: None,
            tool_approval: None,
            live_progress: None,
            sandbox_host: host_ctx.as_ref(),
            clear_inherited_env: false,
            auth_records: &AgyProvenanceUsageCache::default(),
            chat_id: None,
            cli_process_tracker: None,
            expected_session_identity: None,
            disabled_providers: &[],
        },
        None,
        support,
        identity_guard,
        AcpActivity::default(),
        |_| {},
    )
    .await
    .map_err(AgyPmSandboxTurnError::from)?;
    Ok(AgyPmSandboxTurnOutput {
        text: output.parsed.text,
    })
}

#[cfg(any(test, feature = "test-support"))]
pub async fn run_agy_pm_turn_with_sandbox_config(
    command: Command,
    plan: &AcpTurnPlan,
    cwd: &Path,
    config: &crate::providers::agy_sandbox_profile::AgyPmSandboxConfig,
    support: crate::providers::agy_sandbox_profile::AgyPmSandboxSupport,
) -> Result<AgyPmSandboxTurnOutput, AgyPmSandboxTurnError> {
    let output = run_agy_acp_turn_with_sandbox(
        command,
        AcpTurnRequest {
            plan,
            cwd,
            heartbeat_interval: Duration::from_secs(5),
            usage_sink: None,
            file_sink: None,
            evidence_sink: None,
            launch_gate: None,
            cancel_rx: None,
            tool_approval: None,
            live_progress: None,
            sandbox_host: None,
            clear_inherited_env: false,
            auth_records: crate::providers::agy::process_agy_auth_records(),
            chat_id: None,
            cli_process_tracker: None,
            expected_session_identity: None,
            disabled_providers: &[],
        },
        Some(config),
        support,
        |_| {},
    )
    .await
    .map_err(AgyPmSandboxTurnError::from)?;
    Ok(AgyPmSandboxTurnOutput {
        text: output.parsed.text,
    })
}

#[cfg(any(test, feature = "test-support"))]
pub async fn run_agy_pm_turn_with_auth_records(
    command: Command,
    plan: &AcpTurnPlan,
    cwd: &Path,
    host: Option<&crate::providers::agy_sandbox_profile::AgyPmSandboxHostContext>,
    clear_inherited_env: bool,
    support: crate::providers::agy_sandbox_profile::AgyPmSandboxSupport,
    auth_records: &AgyProvenanceUsageCache,
) -> Result<AgyPmSandboxTurnOutput, AgyPmSandboxTurnError> {
    let output = run_agy_acp_turn_with_sandbox(
        command,
        AcpTurnRequest {
            plan,
            cwd,
            heartbeat_interval: Duration::from_secs(5),
            usage_sink: None,
            file_sink: None,
            evidence_sink: None,
            launch_gate: None,
            cancel_rx: None,
            tool_approval: None,
            live_progress: None,
            sandbox_host: host,
            clear_inherited_env,
            auth_records,
            chat_id: None,
            cli_process_tracker: None,
            expected_session_identity: None,
            disabled_providers: &[],
        },
        None,
        support,
        |_| {},
    )
    .await
    .map_err(AgyPmSandboxTurnError::from)?;
    Ok(AgyPmSandboxTurnOutput {
        text: output.parsed.text,
    })
}

#[cfg(any(test, feature = "test-support"))]
pub async fn run_agy_pm_turn_with_default_sandbox_and_host(
    command: Command,
    plan: &AcpTurnPlan,
    cwd: &Path,
    host: Option<&crate::providers::agy_sandbox_profile::AgyPmSandboxHostContext>,
    clear_inherited_env: bool,
    support: crate::providers::agy_sandbox_profile::AgyPmSandboxSupport,
) -> Result<AgyPmSandboxTurnOutput, AgyPmSandboxTurnError> {
    run_agy_pm_turn_with_auth_records(
        command,
        plan,
        cwd,
        host,
        clear_inherited_env,
        support,
        crate::providers::agy::process_agy_auth_records(),
    )
    .await
}

#[cfg(any(test, feature = "test-support"))]
pub async fn run_agy_pm_turn_with_default_sandbox(
    command: Command,
    plan: &AcpTurnPlan,
    cwd: &Path,
    support: crate::providers::agy_sandbox_profile::AgyPmSandboxSupport,
) -> Result<AgyPmSandboxTurnOutput, AgyPmSandboxTurnError> {
    run_agy_pm_turn_with_default_sandbox_and_host(command, plan, cwd, None, false, support).await
}

#[cfg(any(test, feature = "test-support"))]
pub async fn probe_sandboxed_agy_acp_session_new_with_support(
    bin: &Path,
    cwd: &Path,
    config: &crate::providers::agy_sandbox_profile::AgyPmSandboxConfig,
    support: crate::providers::agy_sandbox_profile::AgyPmSandboxSupport,
) -> Result<(u64, String), AgyPmSandboxTurnError> {
    let mut base_cmd = Command::new(bin);
    base_cmd.args(AGY_ACP_ARGS);
    if let Some((key, value)) = SupportedProvider::Agy
        .descriptor()
        .cli_update
        .disable_auto_update_env
    {
        base_cmd.env(key, value);
    }
    let (mut wrapped, _sandbox_session) =
        crate::providers::agy_sandbox_profile::prepare_agy_pm_sandbox_command(
            base_cmd,
            cwd,
            None,
            None,
            Some(config),
            support,
            false,
        )
        .map_err(|err| AgyPmSandboxTurnError {
            code: err.code().to_string(),
            message: err.to_string(),
        })?;
    wrapped
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    #[cfg(unix)]
    {
        wrapped.process_group(0);
    }
    let mut child = wrapped.spawn().map_err(|err| AgyPmSandboxTurnError {
        code: "cli_spawn_failed".to_string(),
        message: format!("Failed to start sandboxed agy acp: {err}"),
    })?;
    let child_pgid = child.id();
    let reap_grace = pgid_reap_grace_duration();
    let mut pgid_guard = ProcessGroupGuard::new(child_pgid, reap_grace);
    let (Some(stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
        reap_child_process_group(child_pgid, reap_grace).await;
        pgid_guard.disarm();
        return Err(AgyPmSandboxTurnError {
            code: "cli_failed".to_string(),
            message: "sandboxed agy acp stdio pipes unavailable".to_string(),
        });
    };
    let stderr_task = child
        .stderr
        .take()
        .map(|pipe| tokio::spawn(drain_bounded_stderr(pipe)));
    let sink = Arc::new(std::sync::Mutex::new(None));
    let mut state = TurnState::new(
        ToolProfile::ReadOnlyExplorer,
        sink,
        Duration::from_secs(5),
        |_| {},
    );
    state.permission_policy = TurnPermissionPolicy::ReadOnly;
    let mut conn = AcpConnection::new(stdin, stdout, Duration::from_secs(5));
    let abs_cwd = absolute_cwd(cwd).display().to_string();
    let outcome = tokio::time::timeout(Duration::from_secs(25), async {
        let init = conn
            .request("initialize", acp_initialize_params(), &mut state)
            .await?;
        verify_protocol_version(&init)?;
        let version = init
            .get("protocolVersion")
            .and_then(Value::as_u64)
            .unwrap_or(ACP_PROTOCOL_VERSION);
        let session = conn
            .request(
                "session/new",
                json!({
                    "cwd": abs_cwd,
                    "mcpServers": [],
                }),
                &mut state,
            )
            .await?;
        let session_id = session
            .get("sessionId")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| {
                AcpFailure::Protocol(format!(
                    "sandboxed agy acp session/new missing sessionId: {session}"
                ))
            })?
            .to_string();
        Ok::<(u64, String), AcpFailure>((version, session_id))
    })
    .await;
    conn.close_stdin();
    settle_child(&mut child, child_pgid, reap_grace).await;
    pgid_guard.disarm();
    match outcome {
        Ok(Ok(result)) => Ok(result),
        Ok(Err(failure)) => {
            let stderr = collect_stderr(stderr_task).await;
            Err(classify_acp_error_text(&failure.describe(&stderr), &[]).into())
        }
        Err(_) => {
            let _ = collect_stderr(stderr_task).await;
            Err(AgyPmSandboxTurnError {
                code: "cli_timeout".to_string(),
                message: "sandboxed agy acp initialize/session/new timed out".to_string(),
            })
        }
    }
}

#[derive(Default)]
struct AcpActivity<'a> {
    sink: Option<crate::providers::drivers::ActivityLabelSink>,
    input: Option<crate::providers::drivers::SessionTurnInput<'a>>,
}

pub(crate) async fn run_acp_turn_with_activity<F>(
    command: Command,
    request: AcpTurnRequest<'_, '_>,
    activity_sink: Option<crate::providers::drivers::ActivityLabelSink>,
    input: Option<crate::providers::drivers::SessionTurnInput<'_>>,
    subagent_control: Option<crate::turn_control_wire::SubagentControlReceiver>,
    on_progress: F,
) -> Result<ProviderCliOutput, CliTurnError>
where
    F: FnMut(CliProgressSignal),
{
    match &request.plan.dialect {
        AcpDialect::Antigravity { .. } => {
            let support = crate::providers::agy_sandbox_profile::agy_pm_sandbox_support_for_desk(
                request
                    .sandbox_host
                    .and_then(|host| host.data_dir.as_deref()),
            );
            run_agy_acp_turn_inner(
                command,
                request,
                None,
                support,
                None,
                AcpActivity {
                    sink: activity_sink,
                    input,
                },
                on_progress,
            )
            .await
        }
        AcpDialect::Grok {
            system_prompt,
            asks_user,
            ..
        } => {
            let rules = grok_session::SessionRules {
                system_prompt: system_prompt.as_deref(),
                asks_user: *asks_user,
            };
            grok_session::run_turn(command, request, rules, subagent_control, on_progress).await
        }
    }
}

#[cfg(test)]
pub(crate) async fn run_agy_acp_turn<F>(
    command: Command,
    request: AcpTurnRequest<'_, '_>,
    on_progress: F,
) -> Result<ProviderCliOutput, CliTurnError>
where
    F: FnMut(CliProgressSignal),
{
    let support = crate::providers::agy_sandbox_profile::agy_pm_sandbox_support_for_desk(
        request
            .sandbox_host
            .and_then(|host| host.data_dir.as_deref()),
    );
    run_agy_acp_turn_with_sandbox(command, request, None, support, on_progress).await
}

fn needs_server_review_home(policy: TurnPermissionPolicy, asks_user: bool) -> bool {
    match policy {
        TurnPermissionPolicy::FullBypass => false,
        TurnPermissionPolicy::WorkspaceAutoEdit => asks_user,
        TurnPermissionPolicy::ReadOnly
        | TurnPermissionPolicy::UnattendedReject
        | TurnPermissionPolicy::Supervised
        | TurnPermissionPolicy::BotWorkspaceWrite => true,
    }
}

fn child_home(command: &Command, clear_inherited_env: bool) -> Option<PathBuf> {
    match command.as_std().get_envs().find(|(key, _)| *key == "HOME") {
        Some((_, value)) => value.map(PathBuf::from),
        None if clear_inherited_env => None,
        None => std::env::var_os("HOME").map(PathBuf::from),
    }
}

fn review_login_dirs(data_dir: &Path, profile: Option<&Path>) -> LoginDirs {
    let dirs = LoginDirs::for_data_dir(data_dir);
    match profile {
        Some(profile) => {
            let dirs = dirs.with_own(profile);
            match crate::agy_account::isolated_acp_home(profile) {
                Some(home) => dirs.with_own(&home),
                None => dirs,
            }
        }
        None => dirs.with_own(&data_dir.join(REVIEW_HOME_DIR).join(REVIEW_APP_DATA_DIR)),
    }
}

fn review_settings(login_dirs: &LoginDirs) -> Value {
    let denied: Vec<String> = login_dirs
        .closed()
        .iter()
        .map(|dir| format!("read_file({})", dir.display()))
        .collect();
    json!({
        "toolPermission": "request-review",
        "permissions": { "deny": denied },
    })
}

fn prepare_auto_history_home(data_dir: &Path) -> std::io::Result<PathBuf> {
    let base = data_dir.join(REVIEW_HOME_DIR);
    crate::agy_account::ensure_real_private_dir(&base)?;
    crate::agy_account::prepare_private_gemini_dir(&base.join("auto"), None)
}

fn prepare_review_home(data_dir: &Path, profile: Option<&Path>) -> std::io::Result<PathBuf> {
    if !data_dir.is_absolute() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "server data dir must be an absolute path",
        ));
    }
    let base = data_dir.join(REVIEW_HOME_DIR);
    let isolated = profile
        .map(|path| {
            crate::agy_account::isolated_acp_home(path)
                .filter(|home| home.parent() == Some(base.as_path()))
                .ok_or_else(|| {
                    std::io::Error::new(
                        std::io::ErrorKind::InvalidInput,
                        "invalid isolated profile",
                    )
                })
        })
        .transpose()?;
    let home = isolated.as_ref().unwrap_or(&base);
    let settings = review_settings(&review_login_dirs(data_dir, profile));
    std::fs::create_dir_all(data_dir)?;
    crate::agy_account::ensure_real_private_dir(&base)?;
    crate::agy_account::prepare_private_gemini_dir(home, Some(&settings))
}

fn filter_sandbox_work_items_mcp(
    work_items: Option<&SessionWorkItemsMcpAttachment>,
    sandbox_session: Option<&crate::providers::agy_sandbox_profile::AgyPmSandboxSession>,
) -> Option<SessionWorkItemsMcpAttachment> {
    let attachment = work_items?;
    let Some(session) = sandbox_session else {
        return Some(attachment.clone());
    };
    let port_allowed =
        crate::providers::agy_sandbox_profile::extract_loopback_http_port(&attachment.url)
            .is_some_and(|port| session.allows_loopback_port(port));
    if port_allowed {
        Some(attachment.clone())
    } else {
        None
    }
}

fn filter_sandbox_lsp_bridge_mcp(
    lsp_bridge: Option<&crate::lsp_manager::bridge::LspBridgeMcpAttachment>,
    sandbox_session: Option<&crate::providers::agy_sandbox_profile::AgyPmSandboxSession>,
) -> Option<crate::lsp_manager::bridge::LspBridgeMcpAttachment> {
    let attachment = lsp_bridge?;
    let Some(session) = sandbox_session else {
        return Some(attachment.clone());
    };
    let port_allowed =
        crate::providers::agy_sandbox_profile::extract_loopback_http_port(&attachment.url)
            .is_some_and(|port| session.allows_loopback_port(port));
    if port_allowed {
        Some(attachment.clone())
    } else {
        None
    }
}

fn filter_sandbox_inline_report_mcp(
    inline_report: Option<&crate::inline_report_mcp::InlineReportMcpAttachment>,
    sandbox_session: Option<&crate::providers::agy_sandbox_profile::AgyPmSandboxSession>,
) -> Option<crate::inline_report_mcp::InlineReportMcpAttachment> {
    let attachment = inline_report?;
    let Some(session) = sandbox_session else {
        return Some(attachment.clone());
    };
    let port_allowed =
        crate::providers::agy_sandbox_profile::extract_loopback_http_port(&attachment.url)
            .is_some_and(|port| session.allows_loopback_port(port));
    if port_allowed {
        Some(attachment.clone())
    } else {
        None
    }
}

fn filter_sandbox_fallback_todo_mcp(
    fallback_todo: Option<&crate::providers::FallbackTodoMcpAttachment>,
    sandbox_session: Option<&crate::providers::agy_sandbox_profile::AgyPmSandboxSession>,
) -> Option<crate::providers::FallbackTodoMcpAttachment> {
    if crate::mcp_schema_compat::is_class_b_off() {
        return None;
    }
    let attachment = fallback_todo?;
    let Some(session) = sandbox_session else {
        return Some(attachment.clone());
    };
    let port_allowed =
        crate::providers::agy_sandbox_profile::extract_loopback_http_port(&attachment.url)
            .is_some_and(|port| session.allows_loopback_port(port));
    if port_allowed {
        Some(attachment.clone())
    } else {
        None
    }
}

fn filter_sandbox_secret_request_mcp(
    secret_req: Option<&crate::providers::SessionWorkItemsMcpAttachment>,
    sandbox_session: Option<&crate::providers::agy_sandbox_profile::AgyPmSandboxSession>,
) -> Option<crate::providers::SessionWorkItemsMcpAttachment> {
    let attachment = secret_req?;
    let Some(session) = sandbox_session else {
        return Some(attachment.clone());
    };
    let port_allowed =
        crate::providers::agy_sandbox_profile::extract_loopback_http_port(&attachment.url)
            .is_some_and(|port| session.allows_loopback_port(port));
    if port_allowed {
        Some(attachment.clone())
    } else {
        None
    }
}

#[cfg(any(test, feature = "test-support"))]
async fn run_agy_acp_turn_with_sandbox<F>(
    command: Command,
    request: AcpTurnRequest<'_, '_>,
    explicit_sandbox_config: Option<&crate::providers::agy_sandbox_profile::AgyPmSandboxConfig>,
    sandbox_support: crate::providers::agy_sandbox_profile::AgyPmSandboxSupport,
    on_progress: F,
) -> Result<ProviderCliOutput, CliTurnError>
where
    F: FnMut(CliProgressSignal),
{
    run_agy_acp_turn_inner(
        command,
        request,
        explicit_sandbox_config,
        sandbox_support,
        None,
        AcpActivity::default(),
        on_progress,
    )
    .await
}

fn binding_from_acp_command(
    command: &Command,
    profile: Option<&Path>,
    provider: SupportedProvider,
    auth_records: &AgyProvenanceUsageCache,
) -> AgyAcpConnectionBinding {
    let env_value = |key: &str| {
        command
            .as_std()
            .get_envs()
            .find_map(|(k, v)| if k == key { v } else { None })
            .and_then(|v| v.to_str())
            .map(ToString::to_string)
    };
    let force_file = env_value(AGY_CLI_FORCE_FILE_TOKEN_STORAGE_ENV).as_deref() == Some("1");
    let agy_home = profile
        .map(|p| p.display().to_string())
        .or_else(|| env_value("AGY_HOME"))
        .or_else(|| env_value("HOME"))
        .unwrap_or_default();
    let profile_kind = if profile.is_some() || force_file {
        AgyProfileKind::IsolatedAcpProfile
    } else {
        AgyProfileKind::HostSingleLogin
    };
    let raw_account_id = profile
        .and_then(|p| p.file_name())
        .and_then(|n| n.to_str())
        .unwrap_or("default:agy");
    let account_id = acp_account_scope_key(provider.id(), profile_kind, raw_account_id);
    let auth_generation = auth_records.current_generation(&account_id);
    let profile_fingerprint = compute_agy_profile_fingerprint(profile_kind, &agy_home, force_file);
    AgyAcpConnectionBinding {
        account_id,
        auth_generation,
        profile_fingerprint,
        identity: None,
    }
}

struct AcpProcess {
    child: tokio::process::Child,
    child_pgid: Option<u32>,
    pgid_guard: ProcessGroupGuard,
    stdin: tokio::process::ChildStdin,
    stdout: tokio::process::ChildStdout,
    stderr_task: Option<tokio::task::JoinHandle<String>>,
    tracked_process: Option<crate::providers::drivers::TrackedCliProcess>,
}

async fn spawn_acp_process(
    mut command: Command,
    launch_gate: Option<&crate::providers::drivers::LaunchGate<'_>>,
    tracker: Option<&crate::providers::drivers::CliProcessTracker>,
    reap_grace: Duration,
    label: &str,
) -> Result<AcpProcess, CliTurnError> {
    command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    #[cfg(unix)]
    {
        command.process_group(0);
    }
    let mut child = match launch_gate {
        Some(launch) => launch(command).await?,
        None => command.spawn().map_err(|err| {
            CliTurnError::new(
                "cli_spawn_failed",
                format!("Failed to start {label}: {err}"),
            )
        })?,
    };
    let child_pgid = child.id();
    let mut pgid_guard = ProcessGroupGuard::new(child_pgid, reap_grace);
    let (Some(stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
        return Err(CliTurnError::new(
            "cli_failed",
            format!("{label} 표준 입출력을 열 수 없습니다"),
        ));
    };
    let tracked_process =
        match crate::providers::drivers::record_spawned_cli_process(tracker, child_pgid).await {
            Ok(tracked) => tracked,
            Err(err) => {
                drop(stdin);
                drop(stdout);
                let wait_limit = reap_grace + Duration::from_secs(1);
                tokio::join!(reap_child_process_group(child_pgid, reap_grace), async {
                    let _ = tokio::time::timeout(wait_limit, child.wait()).await;
                });
                pgid_guard.disarm();
                return Err(err);
            }
        };
    let stderr_task = child
        .stderr
        .take()
        .map(|pipe| tokio::spawn(drain_bounded_stderr(pipe)));
    Ok(AcpProcess {
        child,
        child_pgid,
        pgid_guard,
        stdin,
        stdout,
        stderr_task,
        tracked_process,
    })
}

async fn run_agy_acp_turn_inner<F>(
    mut command: Command,
    mut request: AcpTurnRequest<'_, '_>,
    explicit_sandbox_config: Option<&crate::providers::agy_sandbox_profile::AgyPmSandboxConfig>,
    sandbox_support: crate::providers::agy_sandbox_profile::AgyPmSandboxSupport,
    identity_guard: Option<&AgyAcpIdentityGuard>,
    activity: AcpActivity<'_>,
    on_progress: F,
) -> Result<ProviderCliOutput, CliTurnError>
where
    F: FnMut(CliProgressSignal),
{
    let routing_server = match request.plan.routing.clone() {
        Some(toolset) => Some(RoutingMcpServer::start(toolset).await.map_err(|err| {
            CliTurnError::new(
                "cli_failed",
                format!("agy 위임·전달용 로컬 MCP 서버를 열 수 없습니다: {err}"),
            )
        })?),
        None => None,
    };
    let profile = crate::agy_account::isolated_home(&command)
        .map_err(|err| CliTurnError::new(crate::providers::CAPABILITY_UNAVAILABLE_CODE, err))?;
    let AcpActivity {
        sink: activity_sink,
        input,
    } = activity;
    let team_turn_dir = input
        .as_ref()
        .and_then(|input| input.team_turn_dir.as_deref());
    if team_turn_dir.is_some() && profile.is_some() {
        return Err(CliTurnError::new(
            crate::providers::CAPABILITY_UNAVAILABLE_CODE,
            "격리 계정에서는 턴별 팀 기록 폴더를 분리할 수 없습니다",
        ));
    }
    let mut connection_binding = binding_from_acp_command(
        &command,
        profile.as_deref(),
        request.plan.provider,
        request.auth_records,
    );
    let abs_cwd = absolute_cwd(request.cwd);
    let cwd = abs_cwd.display().to_string();
    let auth_records = request.auth_records;
    let disabled_providers = request.disabled_providers;
    let tracker = auth_records.acp_sessions();
    let mut effective_plan = request.plan.clone();
    let chat_id = request.chat_id.take();
    let expected_session_identity = request.expected_session_identity.take();
    let mut derived_identity_guard: Option<AgyAcpIdentityGuard> = None;
    let mut pending_resume_identity: Option<AgyAccountIdentity> = None;
    let mut resume_withheld = false;
    let source_key = effective_plan
        .resume_session_id
        .as_deref()
        .map(|resume_id| format!("{cwd}:{resume_id}"));
    let pre_history_blocked = source_key
        .as_deref()
        .is_some_and(|key| tracker.is_history_blocked(key))
        || chat_id
            .as_deref()
            .is_some_and(|id| tracker.is_chat_history_blocked(id));
    if let Some(track_key) = source_key.as_deref() {
        let prior_binding = tracker.tracked_binding(track_key);
        let invalidated = tracker.is_session_invalidated(track_key, &connection_binding.account_id);
        if prior_binding.is_none()
            && !pre_history_blocked
            && let Some(expected) = expected_session_identity
        {
            if tracker.can_verify_pending_resume(
                &connection_binding.account_id,
                connection_binding.auth_generation,
            ) {
                pending_resume_identity = Some(expected);
            } else {
                tracker.reject_identity(track_key);
                resume_withheld = true;
            }
        } else if prior_binding.is_none() && pre_history_blocked {
            resume_withheld = true;
        } else if prior_binding.is_some() || invalidated {
            let known_identity = prior_binding
                .as_ref()
                .and_then(|binding| binding.identity.clone());
            let identity_known = known_identity.is_some();
            if let Some(prior_id) = known_identity
                && tracker.awaits_identity_check(track_key, &connection_binding)
            {
                derived_identity_guard = Some(AgyAcpIdentityGuard {
                    expected_identity: Some(prior_id),
                    require_verified_on_reconnect: true,
                });
            }
            match tracker.resolve_turn_resume(track_key, &connection_binding, false) {
                Ok(Some(_)) => {}
                Ok(None) => resume_withheld = true,
                Err(reason) => {
                    if matches!(
                        reason,
                        AgyIdentityBlockReason::IdentityUnverifiedAfterDisconnect
                    ) && derived_identity_guard.is_some()
                    {
                        resume_withheld = true;
                    } else {
                        tracker.invalidate_session(track_key);
                        return Err(CliTurnError::new(
                            reason.error_code(),
                            reason.user_message(),
                        ));
                    }
                }
            }
            if resume_withheld && identity_known && derived_identity_guard.is_none() {
                tracker.block_history(track_key);
            }
        }
    }
    let history_blocked = pre_history_blocked
        || source_key
            .as_deref()
            .is_some_and(|key| tracker.is_history_blocked(key));
    if history_blocked && let Some(id) = chat_id.as_deref() {
        tracker.block_chat_history(id);
    }
    let history_needed = resume_withheld && !history_blocked;
    if history_blocked {
        effective_plan.fallback_prompt = None;
    }
    if resume_withheld {
        effective_plan.resume_session_id = None;
        if let Some(fallback) = effective_plan.fallback_prompt.take() {
            effective_plan.prompt = fallback;
        }
    }
    let effective_identity_guard = identity_guard.or(derived_identity_guard.as_ref());
    if request.plan.private_store && profile.is_some() {
        return Err(CliTurnError::new(
            crate::providers::CAPABILITY_UNAVAILABLE_CODE,
            "격리 계정에서는 임시 전용 저장소로 Antigravity CLI 기억 저장을 끌 수 없어 실행하지 않습니다"
                .to_string(),
        ));
    }
    if let Some(profile) = profile.as_deref() {
        let data_dir = request
            .sandbox_host
            .and_then(|host| host.data_dir.as_deref());
        let args = data_dir
            .filter(|root| crate::agy_account::valid_isolated_agy_profile(root, profile))
            .and_then(|_| crate::agy_account::isolated_acp_args(profile))
            .ok_or_else(|| {
                CliTurnError::new(
                    crate::providers::CAPABILITY_UNAVAILABLE_CODE,
                    "격리 계정의 실행 경로를 확인할 수 없습니다",
                )
            })?;
        command.args(args);
    }
    let has_any_http_mcp = routing_server.is_some()
        || request.plan.readonly_mcp.is_some()
        || request.plan.session_work_items_mcp.is_some()
        || request.plan.lsp_bridge_mcp.is_some()
        || request.plan.inline_report_mcp.is_some()
        || request.plan.fallback_todo_mcp.is_some()
        || request.plan.question_mcp.is_some()
        || request.plan.secret_request_mcp.is_some()
        || request.plan.external_mcp.as_deref().is_some_and(|ext| {
            ext.servers.iter().any(|srv| {
                matches!(
                    srv.transport,
                    crate::providers::ExternalMcpTransport::Http { .. }
                )
            })
        });
    let mcp_http_proxy = if has_any_http_mcp && !crate::mcp_schema_compat::is_class_b_disabled() {
        Some(Arc::new(
            crate::mcp_schema_compat::McpHttpCompatProxy::start()
                .await
                .map_err(|err| CliTurnError::new("cli_failed", err))?,
        ))
    } else {
        None
    };
    let is_sandboxed = crate::providers::is_read_only_or_unattended_permission(
        request.plan.tool_profile,
        request.plan.permission_policy,
    );
    let sandbox_data_dir = request
        .sandbox_host
        .and_then(|host| host.data_dir.as_deref());
    let mut persistent_private_gemini_dir: Option<PathBuf> = None;
    let mut missing_private_chat_dir = false;
    if let Some(turn_dir) = team_turn_dir {
        let data_dir = sandbox_data_dir
            .filter(|_| is_sandboxed && !request.plan.private_store)
            .ok_or_else(|| {
                CliTurnError::new(
                    crate::providers::CAPABILITY_UNAVAILABLE_CODE,
                    "팀 기록 폴더를 사용할 수 없습니다",
                )
            })?;
        let settings = review_settings(&review_login_dirs(data_dir, None));
        persistent_private_gemini_dir = Some(
            crate::agy_account::prepare_private_gemini_dir(turn_dir, Some(&settings)).map_err(
                |err| {
                    CliTurnError::new(
                        crate::providers::CAPABILITY_UNAVAILABLE_CODE,
                        err.to_string(),
                    )
                },
            )?,
        );
    } else if is_sandboxed
        && profile.is_none()
        && !request.plan.private_store
        && let (Some(cid), Some(data_dir)) = (chat_id.as_deref(), sandbox_data_dir)
    {
        let settings = review_settings(&review_login_dirs(data_dir, None));
        let prepared = if effective_plan.resume_session_id.is_some() {
            match crate::agy_account::existing_private_chat_gemini_dir(data_dir, cid) {
                Ok(Some(existing)) => {
                    crate::agy_account::prepare_private_gemini_dir(&existing, Some(&settings))
                        .map(Some)
                }
                Ok(None) => {
                    let needs_identity_check = pending_resume_identity.is_some()
                        || effective_identity_guard
                            .is_some_and(|guard| guard.require_verified_on_reconnect);
                    if needs_identity_check {
                        missing_private_chat_dir = true;
                        Ok(None)
                    } else {
                        let provider_err = ProviderError::SessionNotFound {
                            provider: ACP_PROVIDER,
                            detail: "previous private conversation directory not found".to_string(),
                        };
                        return Err(CliTurnError::new(
                            "session_not_found",
                            provider_err.to_string(),
                        ));
                    }
                }
                Err(err) => Err(err),
            }
        } else {
            crate::agy_account::prepare_private_chat_gemini_dir(data_dir, cid, Some(&settings))
                .map(Some)
        }
        .map_err(|err| {
            CliTurnError::new(
                crate::providers::CAPABILITY_UNAVAILABLE_CODE,
                format!("Antigravity 대화 전용 폴더를 준비하지 못했습니다: {err}"),
            )
        })?;
        persistent_private_gemini_dir = prepared;
    }
    let sandbox_session = if is_sandboxed {
        let mut allowed_loopback_ports = Vec::new();
        if let Some(proxy) = mcp_http_proxy.as_ref() {
            allowed_loopback_ports.push(proxy.port());
        }
        if let Some(server) = routing_server.as_ref() {
            allowed_loopback_ports.push(server.port());
        }
        if let Some(ro) = request.plan.readonly_mcp.as_deref() {
            if let Some(port) =
                crate::providers::agy_sandbox_profile::extract_loopback_http_port(&ro.url)
            {
                allowed_loopback_ports.push(port);
            }
            if let Some(pm) = ro.pm_swarm.as_ref()
                && let Some(port) =
                    crate::providers::agy_sandbox_profile::extract_loopback_http_port(&pm.url)
            {
                allowed_loopback_ports.push(port);
            }
        }
        if let Some(wi) = request.plan.session_work_items_mcp.as_deref()
            && (wi.allowed_when_read_only()
                || (request.plan.tool_profile != ToolProfile::NoTools
                    && request.plan.permission_policy != TurnPermissionPolicy::UnattendedReject))
            && let Some(port) =
                crate::providers::agy_sandbox_profile::extract_loopback_http_port(&wi.url)
        {
            allowed_loopback_ports.push(port);
        }
        if let Some(lsp) = request.plan.lsp_bridge_mcp.as_deref()
            && request.plan.tool_profile != ToolProfile::NoTools
            && request.plan.permission_policy != TurnPermissionPolicy::UnattendedReject
            && let Some(port) =
                crate::providers::agy_sandbox_profile::extract_loopback_http_port(&lsp.url)
        {
            allowed_loopback_ports.push(port);
        }
        if let Some(ir) = request.plan.inline_report_mcp.as_deref()
            && request.plan.tool_profile != ToolProfile::NoTools
            && request.plan.permission_policy != TurnPermissionPolicy::UnattendedReject
            && let Some(port) =
                crate::providers::agy_sandbox_profile::extract_loopback_http_port(&ir.url)
        {
            allowed_loopback_ports.push(port);
        }
        if !crate::mcp_schema_compat::is_class_b_off()
            && let Some(fb) = request.plan.fallback_todo_mcp.as_deref()
            && request.plan.tool_profile == ToolProfile::WriteWorker
            && !matches!(
                request.plan.permission_policy,
                TurnPermissionPolicy::UnattendedReject | TurnPermissionPolicy::ReadOnly
            )
            && let Some(port) =
                crate::providers::agy_sandbox_profile::extract_loopback_http_port(&fb.url)
        {
            allowed_loopback_ports.push(port);
        }
        if let Some(sr) = request.plan.secret_request_mcp.as_deref()
            && request.plan.tool_profile != ToolProfile::NoTools
            && request.plan.permission_policy != TurnPermissionPolicy::UnattendedReject
            && let Some(port) =
                crate::providers::agy_sandbox_profile::extract_loopback_http_port(&sr.url)
        {
            allowed_loopback_ports.push(port);
        }
        let allow_skill_catalog_unix_socket = request.plan.tool_profile != ToolProfile::NoTools
            && request.plan.permission_policy != TurnPermissionPolicy::UnattendedReject
            && request
                .plan
                .skill_mcp
                .as_deref()
                .is_some_and(|mcp| mcp.server_name == crate::skill_mcp::SKILL_MCP_SERVER_NAME);
        let turn_inputs = crate::providers::agy_sandbox_profile::AgyPmSandboxTurnInputs {
            attachment_paths: request
                .plan
                .attachments
                .iter()
                .map(|att| PathBuf::from(&att.path))
                .collect(),
            extra_readable_dirs: request.plan.extra_readable_dirs.clone(),
            skill_mcp_args: request
                .plan
                .skill_mcp
                .as_deref()
                .map(|mcp| mcp.args.clone())
                .unwrap_or_default(),
            skill_mcp_config_path: request
                .plan
                .skill_mcp
                .as_deref()
                .and_then(|mcp| mcp.mcp_config_path.clone()),
            allow_skill_catalog_unix_socket,
            staged_skills_dir_name: Some(
                crate::agent_instructions::READONLY_STAGED_SKILLS_DIR_NAME.to_string(),
            ),
            allowed_loopback_ports,
            denied_home_dirs: crate::providers::private_home_dirs_of_other_providers(
                SupportedProvider::Agy,
            )
            .collect(),
            private_state_dir: persistent_private_gemini_dir.clone(),
        };
        let (wrapped, session) =
            crate::providers::agy_sandbox_profile::prepare_agy_pm_sandbox_command(
                command,
                request.cwd,
                Some(&turn_inputs),
                request.sandbox_host,
                explicit_sandbox_config,
                sandbox_support,
                request.clear_inherited_env,
            )
            .map_err(|err| {
                CliTurnError::new(
                    crate::providers::CAPABILITY_UNAVAILABLE_CODE,
                    err.to_string(),
                )
            })?;
        command = wrapped;
        if profile.is_none() {
            if let Some(dir) = persistent_private_gemini_dir.as_deref() {
                command.args(crate::agy_account::private_gemini_dir_args(dir));
            } else if let Some(tmp_root) = session.private_dir() {
                let settings = sandbox_data_dir
                    .map(|data_dir| review_settings(&review_login_dirs(data_dir, None)))
                    .unwrap_or_else(|| json!({ "toolPermission": "request-review" }));
                let ephemeral_dir = crate::agy_account::prepare_private_gemini_dir(
                    &tmp_root.join(REVIEW_HOME_DIR),
                    Some(&settings),
                )
                .map_err(|err| {
                    CliTurnError::new(
                        crate::providers::CAPABILITY_UNAVAILABLE_CODE,
                        format!("Antigravity 임시 전용 폴더를 준비하지 못했습니다: {err}"),
                    )
                })?;
                command.args(crate::agy_account::private_gemini_dir_args(&ephemeral_dir));
            }
        }
        Some(session)
    } else {
        None
    };
    if let Some(profile) = &profile {
        command.env("HOME", profile);
    }
    let _ephemeral_private_store_guard = if sandbox_session.is_none() && request.plan.private_store
    {
        let settings =
            if needs_server_review_home(request.plan.permission_policy, request.plan.asks_user()) {
                let data_dir = sandbox_data_dir.ok_or_else(|| {
                    CliTurnError::new(
                        crate::providers::CAPABILITY_UNAVAILABLE_CODE,
                        "Antigravity 승인 관문용 서버 데이터 폴더가 없어 실행하지 않습니다"
                            .to_string(),
                    )
                })?;
                Some(review_settings(&review_login_dirs(data_dir, None)))
            } else {
                None
            };
        let guard = crate::providers::agy_sandbox_profile::SandboxLeaderTmpGuard::create()
            .map_err(|err| {
                CliTurnError::new(
                    crate::providers::CAPABILITY_UNAVAILABLE_CODE,
                    err.to_string(),
                )
            })?;
        let ephemeral_dir = crate::agy_account::prepare_private_gemini_dir(
            &guard.path().join(REVIEW_HOME_DIR),
            settings.as_ref(),
        )
        .map_err(|err| {
            CliTurnError::new(
                crate::providers::CAPABILITY_UNAVAILABLE_CODE,
                format!("Antigravity 임시 전용 폴더를 준비하지 못했습니다: {err}"),
            )
        })?;
        command.args(crate::agy_account::private_gemini_dir_args(&ephemeral_dir));
        Some(guard)
    } else {
        None
    };
    if sandbox_session.is_none()
        && _ephemeral_private_store_guard.is_none()
        && needs_server_review_home(request.plan.permission_policy, request.plan.asks_user())
    {
        let review_home = request
            .sandbox_host
            .and_then(|host| host.data_dir.as_deref())
            .ok_or_else(|| {
                CliTurnError::new(
                    crate::providers::CAPABILITY_UNAVAILABLE_CODE,
                    "Antigravity 승인 관문용 서버 데이터 폴더가 없어 실행하지 않습니다".to_string(),
                )
            })
            .and_then(|data_dir| {
                prepare_review_home(data_dir, profile.as_deref()).map_err(|err| {
                    CliTurnError::new(
                        crate::providers::CAPABILITY_UNAVAILABLE_CODE,
                        format!("Antigravity 승인 관문 설정을 준비하지 못했습니다: {err}"),
                    )
                })
            })?;
        if profile.is_none() {
            command
                .arg(GEMINI_DIR_FLAG)
                .arg(&review_home)
                .arg(APP_DATA_DIR_FLAG)
                .arg(REVIEW_APP_DATA_DIR);
        }
    } else if sandbox_session.is_none()
        && !request.plan.private_store
        && profile.is_none()
        && chat_id.is_some()
        && SupportedProvider::Agy
            .descriptor()
            .capabilities
            .history_hide_enabled()
    {
        let data_dir = sandbox_data_dir
            .filter(|dir| dir.is_absolute())
            .ok_or_else(|| {
                CliTurnError::new(
                    crate::providers::CAPABILITY_UNAVAILABLE_CODE,
                    "대화 기록을 분리할 서버 폴더가 없습니다",
                )
            })?;
        let home = prepare_auto_history_home(data_dir).map_err(|err| {
            CliTurnError::new(
                crate::providers::CAPABILITY_UNAVAILABLE_CODE,
                format!("대화 기록 폴더를 준비하지 못했습니다: {err}"),
            )
        })?;
        command.args(crate::agy_account::private_gemini_dir_args(&home));
    }
    let child_home = child_home(&command, request.clear_inherited_env);
    let raw_team_brain = brain_dir(command.as_std().get_args(), child_home.as_deref());
    let team_brain = raw_team_brain
        .clone()
        .filter(|_| !crate::mcp_schema_compat::is_class_b_disabled());
    let reap_grace = pgid_reap_grace_duration();
    let AcpProcess {
        mut child,
        child_pgid,
        mut pgid_guard,
        stdin,
        stdout,
        stderr_task,
        tracked_process,
    } = spawn_acp_process(
        command,
        request.launch_gate,
        request.cli_process_tracker.as_ref(),
        reap_grace,
        "agy acp",
    )
    .await?;
    let sink = request
        .usage_sink
        .unwrap_or_else(|| Arc::new(std::sync::Mutex::new(None)));
    let mut state = TurnState::new(
        request.plan.tool_profile,
        sink,
        request.heartbeat_interval,
        on_progress,
    );
    state.delivery_rx = request
        .cli_process_tracker
        .as_ref()
        .and_then(|tracker| tracker.take_deliveries());
    state.permission_policy = request.plan.permission_policy;
    state.asks_user = request.plan.asks_user();
    state.cwd = Some(abs_cwd.clone());
    let mut readable_dirs = collect_attachment_parent_dirs(&request.plan.attachments);
    for extra in &request.plan.extra_readable_dirs {
        if !extra.as_os_str().is_empty() && !readable_dirs.iter().any(|d| d == extra) {
            readable_dirs.push(extra.clone());
        }
    }
    state.readable_dirs = readable_dirs;
    state.data_dir = request
        .sandbox_host
        .and_then(|host| host.data_dir.as_deref())
        .map(Path::to_path_buf);
    state.allowed_attachment_roots = build_allowed_attachment_roots(
        request
            .sandbox_host
            .and_then(|host| host.data_dir.as_deref()),
        request.plan,
    );
    state.login_dirs = request
        .sandbox_host
        .and_then(|host| host.data_dir.as_deref())
        .filter(|_| request.plan.permission_policy != TurnPermissionPolicy::FullBypass)
        .map(|data_dir| review_login_dirs(data_dir, profile.as_deref()));
    state.child_home = child_home;
    state.has_attachments = !request.plan.attachments.is_empty()
        && !matches!(request.plan.routing, Some(RoutingToolset::Boxing));
    state.has_web_url = request.plan.web_url;
    state.activity_sink = activity_sink.map(ClearingActivitySink);
    state.file_sink = request.file_sink;
    state.evidence_sink = request.evidence_sink;
    state.roster_root = raw_team_brain;
    match input.as_ref().map(|input| input.prompt) {
        Some(crate::providers::drivers::TurnPromptPayload::VerbatimTeamCommand(raw)) => {
            state.verbatim_command = Some((
                raw.to_owned(),
                input
                    .filter(|_| !history_blocked)
                    .and_then(|i| i.command_handoff.map(str::to_owned)),
            ));
            state.asked_for = AskedFor::Team;
        }
        None if request
            .plan
            .provider
            .descriptor()
            .team
            .is_command(user_words(&effective_plan.prompt)) =>
        {
            state.asked_for = AskedFor::Team;
        }
        _ => {}
    }
    state.record_root = team_brain.clone();
    if let Some(live) = request.live_progress {
        if let Some(brain) = team_brain {
            state.team = TeamWatch::Ready {
                brain,
                kept: request
                    .sandbox_host
                    .and_then(|host| host.data_dir.as_deref())
                    .map(|data| KeptRecords {
                        home: crate::agy_account::resolve_user_home_dir(data),
                        data: data.to_path_buf(),
                    }),
                tx: live.tx.clone(),
            };
        }
        state.tool_call_reader = Some(AcpToolCallReader::new(live.tx.clone()));
        state.todo_reader = Some(AcpTodoReader::new(live.tx));
    }
    state.routing = routing_server.as_ref().map(RoutingAttachment::new);
    state.readonly_mcp = request.plan.readonly_mcp.as_deref().cloned();
    if let Some(ro) = &mut state.readonly_mcp {
        ro.pm_swarm = ro.pm_swarm.take().filter(|pm| {
            crate::providers::agy_sandbox_profile::extract_loopback_http_port(&pm.url).is_some_and(
                |port| {
                    sandbox_session
                        .as_ref()
                        .is_some_and(|session| session.allows_loopback_port(port))
                },
            )
        });
    }
    state.session_work_items_mcp = filter_sandbox_work_items_mcp(
        request.plan.session_work_items_mcp.as_deref(),
        sandbox_session.as_ref(),
    );
    state.lsp_bridge_mcp = filter_sandbox_lsp_bridge_mcp(
        request.plan.lsp_bridge_mcp.as_deref(),
        sandbox_session.as_ref(),
    );
    state.inline_report_mcp = filter_sandbox_inline_report_mcp(
        request.plan.inline_report_mcp.as_deref(),
        sandbox_session.as_ref(),
    );
    state.fallback_todo_mcp = filter_sandbox_fallback_todo_mcp(
        request.plan.fallback_todo_mcp.as_deref(),
        sandbox_session.as_ref(),
    );
    state.question_mcp = filter_sandbox_work_items_mcp(
        request.plan.question_mcp.as_deref(),
        sandbox_session.as_ref(),
    );
    state.secret_request_mcp = filter_sandbox_secret_request_mcp(
        request.plan.secret_request_mcp.as_deref(),
        sandbox_session.as_ref(),
    );
    state.pending_identity_rejection = PendingIdentityRejection::None;
    state.missing_private_chat_dir = missing_private_chat_dir;
    state.tool_approval = request.tool_approval.clone();
    if let Some(context) = &mut state.tool_approval {
        context.execution_cwd = Some(abs_cwd.clone());
    }
    state.skill_mcp = request.plan.skill_mcp.as_deref().cloned();
    state.external_mcp = request.plan.external_mcp.as_deref().cloned();
    state.mcp_http_proxy = mcp_http_proxy;
    let mut conn = AcpConnection::new(stdin, stdout, request.heartbeat_interval);
    let timeout = turn_timeout_duration();
    let cancel_rx = request.cancel_rx.take();
    let outcome = tokio::select! {
        biased;
        _ = wait_cancel(cancel_rx) => Err(TurnInterrupt::Cancelled),
        _ = tokio::time::sleep(timeout) => Err(TurnInterrupt::TimedOut),
        driven = drive_turn_with_identity_guard(&mut conn, &mut state, &effective_plan, &cwd, effective_identity_guard, history_needed, pending_resume_identity.as_ref()) => match driven {
            Ok(stop_reason) => Ok(stop_reason),
            Err(failure) => Err(TurnInterrupt::Failure(failure)),
        },
    };
    let interrupted = matches!(
        outcome,
        Err(TurnInterrupt::Cancelled | TurnInterrupt::TimedOut)
    );
    let approval = request.tool_approval.as_ref().filter(|_| interrupted);
    settle_waiting_approvals(&mut state, approval).await;
    let should_block_history = match state.pending_identity_rejection {
        PendingIdentityRejection::None => false,
        PendingIdentityRejection::ConfirmedDifferent => true,
        PendingIdentityRejection::MissingUnverified => state.session_id.is_some(),
    };
    if should_block_history {
        if let Some(key) = source_key.as_deref() {
            tracker.reject_identity(key);
        }
        if let Some(id) = chat_id.as_deref() {
            tracker.block_chat_history(id);
        }
    }
    if let Some(server) = &routing_server {
        server.close_and_take();
    }
    let was_cut = matches!(
        &outcome,
        Err(TurnInterrupt::Cancelled
            | TurnInterrupt::TimedOut
            | TurnInterrupt::Failure(AcpFailure::Silent(_)))
    );
    if was_cut {
        crate::providers::drivers::begin_cli_stop(request.cli_process_tracker.as_ref()).await;
    }
    let mut cancel_permission_detail: Option<String> = None;
    match &outcome {
        Ok(_) => conn.close_session(&mut state).await,
        Err(TurnInterrupt::Cancelled | TurnInterrupt::TimedOut) => {
            let cancel_report = conn.cancel_session(&mut state, SESSION_CANCEL_GRACE).await;
            cancel_permission_detail = cancel_report.format_unreplied_detail();
            if cancel_report.allows_close_session() {
                conn.close_session(&mut state).await;
            }
        }
        Err(TurnInterrupt::Failure(failure))
            if !matches!(failure, AcpFailure::Exited | AcpFailure::Io(_)) =>
        {
            conn.close_session(&mut state).await;
        }
        Err(TurnInterrupt::Failure(_)) => {}
    }
    conn.close_stdin();
    state.clear_activity_sink();
    match outcome {
        Ok(stop_reason) => {
            settle_child(&mut child, child_pgid, reap_grace).await;
            pgid_guard.disarm();
            crate::providers::drivers::clear_spawned_cli_process_if_gone(tracked_process).await;
            state.end_team(if stop_reason == "cancelled" {
                TeamEnd::TurnStopped
            } else {
                TeamEnd::TurnFinished
            });
            let routing_call = state
                .routing
                .as_mut()
                .and_then(|routing| routing.decision.take());
            let observed_identity = state.observed_identity.clone();
            let said = state.answer_text();
            let mut output = state.finish(&stop_reason, disabled_providers)?;
            if output.reply == TurnReply::NoTeammates
                && !said.trim().is_empty()
                && let Some(tracker) = request.cli_process_tracker.as_ref()
            {
                tracker.keep_unfinished_answer(said).await;
            }
            output.observed_account_identity = observed_identity.clone();
            if let Some(sid) = output.parsed.resume_token.as_deref() {
                connection_binding.identity = observed_identity;
                let track_key = format!("{cwd}:{sid}");
                tracker.record_connected(&track_key, connection_binding, Some(sid.to_string()));
                if history_blocked || should_block_history {
                    tracker.block_history(&track_key);
                }
            }
            output.routing_call = routing_call.map(Box::new);
            Ok(output)
        }
        Err(TurnInterrupt::Failure(AcpFailure::SessionNotFound { detail })) => {
            settle_child(&mut child, child_pgid, reap_grace).await;
            pgid_guard.disarm();
            crate::providers::drivers::clear_spawned_cli_process_if_gone(tracked_process).await;
            let _ = collect_stderr(stderr_task).await;
            let provider_err = ProviderError::SessionNotFound {
                provider: ACP_PROVIDER,
                detail,
            };
            Err(state.attach_usage(CliTurnError::new(
                "session_not_found",
                provider_err.to_string(),
            )))
        }
        Err(TurnInterrupt::Failure(AcpFailure::IdentityUnverified { reason })) => {
            if let Some(key) = source_key
                .as_deref()
                .filter(|_| resume_withheld || pending_resume_identity.is_some())
            {
                tracker.reject_identity(key);
                if let Some(id) = chat_id.as_deref() {
                    tracker.block_chat_history(id);
                }
            }
            if let Some(sid) = state.session_id.as_deref() {
                tracker.invalidate_session(&format!("{cwd}:{sid}"));
            }
            settle_child(&mut child, child_pgid, reap_grace).await;
            pgid_guard.disarm();
            crate::providers::drivers::clear_spawned_cli_process_if_gone(tracked_process).await;
            let _ = collect_stderr(stderr_task).await;
            Err(state.attach_usage(CliTurnError::new(
                reason.error_code(),
                reason.user_message(),
            )))
        }
        Err(TurnInterrupt::Failure(AcpFailure::InvalidVisualDecision(message))) => {
            settle_child(&mut child, child_pgid, reap_grace).await;
            pgid_guard.disarm();
            crate::providers::drivers::clear_spawned_cli_process_if_gone(tracked_process).await;
            state.end_team(TeamEnd::TurnStopped);
            let _ = collect_stderr(stderr_task).await;
            Err(state.attach_usage(CliTurnError::new("invalid_visual_decision", message)))
        }
        Err(TurnInterrupt::Failure(failure)) => {
            settle_child(&mut child, child_pgid, reap_grace).await;
            pgid_guard.disarm();
            crate::providers::drivers::clear_spawned_cli_process_if_gone(tracked_process).await;
            state.end_team(TeamEnd::TurnStopped);
            let stderr = collect_stderr(stderr_task).await;
            let raw_desc = failure.describe(&stderr);
            let attributed = state
                .external_mcp
                .as_ref()
                .map(|ext| {
                    crate::mcp_schema_compat::attribute_agy_invalid_argument_error(
                        &raw_desc,
                        &ext.attribution_hints(),
                    )
                })
                .unwrap_or(raw_desc);
            let classified = classify_acp_error_text(&attributed, disabled_providers);
            if classified.code == "auth_required" {
                auth_records.bump_generation(&connection_binding.account_id);
                if let Some(sid) = state.session_id.as_deref() {
                    tracker.invalidate_session(&format!("{cwd}:{sid}"));
                }
            }
            Err(state.attach_usage(classified))
        }
        Err(TurnInterrupt::Cancelled) => {
            let wait_limit = reap_grace + Duration::from_secs(1);
            tokio::join!(reap_child_process_group(child_pgid, reap_grace), async {
                let _ = tokio::time::timeout(wait_limit, child.wait()).await;
            });
            pgid_guard.disarm();
            crate::providers::drivers::clear_spawned_cli_process_if_gone(tracked_process).await;
            state.end_team(TeamEnd::TurnStopped);
            let message = match cancel_permission_detail {
                Some(detail) => format!("Antigravity 응답이 취소되었습니다. ({detail})"),
                None => "Antigravity 응답이 취소되었습니다.".to_string(),
            };
            Err(state.attach_usage(CliTurnError::new("turn_cancelled", message)))
        }
        Err(TurnInterrupt::TimedOut) => {
            let wait_limit = reap_grace + Duration::from_secs(1);
            tokio::join!(reap_child_process_group(child_pgid, reap_grace), async {
                let _ = tokio::time::timeout(wait_limit, child.wait()).await;
            });
            pgid_guard.disarm();
            crate::providers::drivers::clear_spawned_cli_process_if_gone(tracked_process).await;
            state.end_team(TeamEnd::TurnStopped);
            let message = match cancel_permission_detail {
                Some(detail) => format!(
                    "Antigravity 응답이 {}초 안에 끝나지 않았습니다 ({detail})",
                    timeout.as_secs()
                ),
                None => format!(
                    "Antigravity 응답이 {}초 안에 끝나지 않았습니다",
                    timeout.as_secs()
                ),
            };
            Err(state.attach_usage(CliTurnError::new("cli_timeout", message)))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    fn launch_agy(
        profile: ToolProfile,
        account_env: BTreeMap<String, String>,
        attachments: &[SavedChatAttachment],
    ) -> (crate::providers::ProcessSpec, AcpTurnPlan) {
        let instructions = crate::providers::TurnInstructions::empty();
        let account_env = crate::providers::AccountRuntimeEnv {
            env: account_env,
            env_remove: Vec::new(),
        };
        let transport = SupportedProvider::Agy.launch(&crate::providers::TurnRequest {
            prompt: "hello",
            resume_token: None,
            model: None,
            effort: None,
            service_tier: None,
            instructions: &instructions,
            handoff_context: None,
            permission: crate::providers::ResolvedPermission::from_parts(
                profile,
                default_policy_for_profile(profile),
                false,
            ),
            isolation: crate::providers::IsolationScope::Session,
            account_env: &account_env,
            routing: None,
            readonly_mcp: None,
            session_work_items_mcp: None,
            lsp_bridge_mcp: None,
            inline_report_mcp: None,
            fallback_todo_mcp: None,
            secret_request_mcp: None,
            skill_mcp: None,
            external_mcp: None,
            attachments,
            extra_readable_dirs: &[],
            cwd: None,
        });
        match transport {
            crate::providers::TurnTransport::AcpSession { spawn, plan } => (spawn, *plan),
            crate::providers::TurnTransport::OneShotCli { .. } => {
                panic!("agy launch must build an ACP session")
            }
        }
    }

    pub(super) fn plan(profile: ToolProfile) -> AcpTurnPlan {
        AcpTurnPlan {
            dialect: AcpDialect::Antigravity { asks_user: false },
            private_store: false,
            provider: SupportedProvider::Agy,
            prompt: "hello".to_string(),
            fallback_prompt: None,
            resume_session_id: None,
            surface_session_not_found: false,
            model: None,
            effort: None,
            tool_profile: profile,
            permission_policy: default_policy_for_profile(profile),
            web_url: false,
            routing: None,
            readonly_mcp: None,
            session_work_items_mcp: None,
            lsp_bridge_mcp: None,
            inline_report_mcp: None,
            fallback_todo_mcp: None,
            question_mcp: None,
            secret_request_mcp: None,
            skill_mcp: None,
            external_mcp: None,
            attachments: Vec::new(),
            extra_readable_dirs: Vec::new(),
            extra_attachment_roots: Vec::new(),
            require_inline_image: false,
        }
    }

    fn strings(values: &[&str]) -> Vec<String> {
        values.iter().map(ToString::to_string).collect()
    }

    #[test]
    fn launch_uses_acp_stdio_args_sandbox_for_readonly_strips_env_and_preserves_agy_home() {
        let mut account_env = BTreeMap::new();
        account_env.insert("AGY_HOME".to_string(), "/tmp/agy-home".to_string());
        let (write_inv, write_plan) = launch_agy(ToolProfile::WriteWorker, account_env, &[]);
        assert_eq!(
            write_inv.args,
            strings(&["acp", "--stdio", "--process-per-session"])
        );
        assert!(
            !write_inv
                .args
                .iter()
                .any(|arg| arg == "-p" || arg == "--print" || arg == "--sandbox")
        );
        assert_eq!(
            write_inv.env.get("AGY_HOME").map(String::as_str),
            Some("/tmp/agy-home")
        );
        assert_eq!(
            write_inv
                .env
                .get("AGY_CLI_DISABLE_AUTO_UPDATE")
                .map(String::as_str),
            Some("true")
        );
        assert!(!write_inv.env.contains_key("GEMINI_API_KEY"));
        for key in AGY_ACP_STRIP_ENV_KEYS {
            assert!(write_inv.env_remove.iter().any(|removed| removed == key));
        }
        assert!(
            !write_inv
                .env_remove
                .iter()
                .any(|removed| removed == "AGY_HOME")
        );

        let mut isolated_env = BTreeMap::new();
        isolated_env.insert("AGY_HOME".to_string(), "/tmp/agy-isolated".to_string());
        isolated_env.insert(
            crate::agy_account::AGY_CLI_FORCE_FILE_TOKEN_STORAGE_ENV.to_string(),
            "1".to_string(),
        );
        let (isolated_inv, _) = launch_agy(ToolProfile::WriteWorker, isolated_env, &[]);
        assert_eq!(
            isolated_inv
                .env
                .get("AGY_CLI_FORCE_FILE_TOKEN_STORAGE")
                .map(String::as_str),
            Some("1")
        );
        assert!(
            !isolated_inv
                .env_remove
                .iter()
                .any(|removed| removed == "AGY_CLI_FORCE_FILE_TOKEN_STORAGE")
        );
        assert!(
            isolated_inv
                .env_remove
                .iter()
                .any(|removed| removed == "AGY_ACP_FORCE_FILE_STORAGE")
        );
        let mut expected_plan = plan(ToolProfile::WriteWorker);
        expected_plan.dialect = AcpDialect::Antigravity { asks_user: true };
        assert_eq!(write_plan, expected_plan);

        for ro_profile in [ToolProfile::NoTools, ToolProfile::ReadOnlyExplorer] {
            let (ro_inv, _) = launch_agy(ro_profile, BTreeMap::new(), &[]);
            assert_eq!(
                ro_inv.args,
                strings(&["acp", "--stdio", "--process-per-session", "--sandbox"])
            );
        }
    }

    #[test]
    fn client_info_identifies_honestly_as_agentflow_desk() {
        assert_eq!(ACP_CLIENT_NAME, "agentflow-desk");
        assert_eq!(ACP_CLIENT_TITLE, "Nara");
        assert!(!ACP_CLIENT_VERSION.trim().is_empty());

        let init = acp_initialize_params();
        let client_info = &init["clientInfo"];
        let name = client_info["name"]
            .as_str()
            .expect("clientInfo.name must be a string");
        let title = client_info["title"]
            .as_str()
            .expect("clientInfo.title must be a string");
        assert_eq!(name, "agentflow-desk");
        assert_eq!(title, "Nara");
        assert_eq!(client_info["version"].as_str(), Some(ACP_CLIENT_VERSION));

        let lower_name = name.to_ascii_lowercase();
        for spoofed in ["agy", "antigravity", "claude", "codex", "gemini"] {
            assert!(
                !lower_name.contains(spoofed),
                "clientInfo.name must not spoof provider identity '{spoofed}': {name}"
            );
        }
    }

    #[test]
    fn model_selection_splits_combined_ids_and_falls_back_to_set_model() {
        let models = strings(&["gemini-4-neon", "gemini-4-hydrogen", "gemini-3.8-flash"]);
        let levels = strings(&["low", "medium", "high", "xhigh"]);
        assert_eq!(
            resolve_model_selection("gemini-4-neon", Some("high"), &models, &levels),
            ModelSelection::Config {
                model: "gemini-4-neon",
                thought_level: Some("high")
            }
        );
        assert_eq!(
            resolve_model_selection("gemini-4-neon", Some("ultra"), &models, &levels),
            ModelSelection::Config {
                model: "gemini-4-neon",
                thought_level: None
            }
        );
        assert_eq!(
            resolve_model_selection("gemini-4-neon-high", None, &models, &levels),
            ModelSelection::Config {
                model: "gemini-4-neon",
                thought_level: Some("high")
            }
        );
        assert_eq!(
            resolve_model_selection("gemini-3.8-flash-xhigh", Some("low"), &models, &levels),
            ModelSelection::Config {
                model: "gemini-3.8-flash",
                thought_level: Some("xhigh")
            }
        );
        assert_eq!(
            resolve_model_selection("gemini-9-unknown-high", None, &models, &levels),
            ModelSelection::Direct("gemini-9-unknown-high")
        );
        assert_eq!(
            resolve_model_selection("gemini-4-neon-high", None, &[], &[]),
            ModelSelection::Direct("gemini-4-neon-high")
        );
    }

    #[test]
    fn config_option_values_reads_flat_and_grouped_options() {
        let setup = json!({
            "configOptions": [
                { "id": "model", "options": [
                    { "value": "gemini-4-neon" },
                    { "group": "fast", "options": [{ "value": "gemini-3.8-flash" }] }
                ]},
                { "configId": "thought_level", "options": [{ "value": "low" }, { "value": "high" }] }
            ],
            "modes": { "availableModes": [{ "id": "default" }, { "id": "plan" }] }
        });
        assert_eq!(
            config_option_values(&setup, "model"),
            Some(strings(&["gemini-4-neon", "gemini-3.8-flash"]))
        );
        assert_eq!(
            config_option_values(&setup, "thought_level"),
            Some(strings(&["low", "high"]))
        );
        assert_eq!(config_option_values(&setup, "mode"), None);
        assert_eq!(available_mode_ids(&setup), strings(&["default", "plan"]));
    }

    fn permission_params(tool_call_id: &str, kind: &str) -> Value {
        json!({
            "sessionId": "s-1",
            "toolCall": { "toolCallId": tool_call_id, "kind": kind },
            "options": [
                { "optionId": "allow-1", "kind": "allow_once" },
                { "optionId": "allow-all", "kind": "allow_always" },
                { "optionId": "reject-1", "kind": "reject_once" }
            ]
        })
    }

    #[tokio::test]
    async fn boxing_grants_only_the_session_control_tool() {
        let server = RoutingMcpServer::start(RoutingToolset::Boxing)
            .await
            .unwrap();
        let mut state = TurnState::new(
            ToolProfile::NoTools,
            UsageSnapshotSink::default(),
            Duration::from_secs(1),
            |_| {},
        );
        state.session_id = Some("bout".into());
        state.capture_updates = true;
        state.routing = Some(RoutingAttachment::new(&server));
        let decide = |call: Value| {
            let params = json!({"sessionId":"bout","toolCall":call,"options":[{"kind":"allow_once","optionId":"yes"},{"kind":"reject_once","optionId":"no"}]});
            let reply: Value = serde_json::from_str(&state.answer_request(
                &json!(1),
                "session/request_permission",
                &params,
            ))
            .unwrap();
            reply["result"]["outcome"]["optionId"].clone()
        };
        for kind in ["read", "edit", "execute", "fetch", "web"] {
            assert_eq!(
                decide(
                    json!({"toolCallId":"1","kind":kind,"title":"Run mcp_afdesk_submit_boxing_moves"})
                ),
                "no"
            );
        }
        for (tool, expected) in [
            ("submit_boxing_moves", "yes"),
            ("delegate_subagents", "no"),
            ("room_route", "no"),
        ] {
            assert_eq!(
                decide(
                    json!({"toolCallId":"2","_meta":{"is_mcp_tool_call":true,"mcp":{"server":"afdesk","tool":tool}}})
                ),
                expected
            );
        }
    }

    #[tokio::test]
    async fn routing_permission_is_granted_only_for_calls_agy_marks_as_desk_mcp() {
        let server = RoutingMcpServer::start(RoutingToolset::Subagents { slot_count: 1 })
            .await
            .expect("routing server");
        let mut state = TurnState::new(
            ToolProfile::NoTools,
            UsageSnapshotSink::default(),
            Duration::from_secs(1),
            |_| {},
        );
        state.session_id = Some("sess-routing".to_string());
        state.capture_updates = true;
        state.routing = Some(RoutingAttachment::new(&server));
        let ours = json!({
            "is_mcp_tool_call": true,
            "mcp": { "server": "afdesk", "tool": "delegate_subagents" },
        });
        for update in [
            json!({ "sessionUpdate": "tool_call", "toolCallId": "mcp-1", "title": "Delegate", "kind": "other", "_meta": ours }),
            json!({ "sessionUpdate": "tool_call_update", "toolCallId": "mcp-1", "status": "completed" }),
            json!({ "sessionUpdate": "tool_call", "toolCallId": "read-1", "title": "Read notes.md", "rawInput": { "path": "notes.md" } }),
            json!({ "sessionUpdate": "tool_call", "toolCallId": "title-only", "title": "Run mcp_afdesk_delegate_subagents" }),
        ] {
            state.handle_notification(
                "session/update",
                &json!({ "sessionId": "sess-routing", "update": update }),
            );
        }
        let both_options = json!([
            { "optionId": "allow", "kind": "allow_once" },
            { "optionId": "reject", "kind": "reject_once" }
        ]);
        let decide = |session_id: &str, tool_call: Value, options: &Value| {
            let params =
                json!({ "sessionId": session_id, "toolCall": tool_call, "options": options });
            let reply: Value = serde_json::from_str(&state.answer_request(
                &json!(1),
                "session/request_permission",
                &params,
            ))
            .expect("permission reply");
            reply["result"]["outcome"].clone()
        };
        let chosen =
            |tool_call: Value| decide("sess-routing", tool_call, &both_options)["optionId"].clone();
        let with_meta =
            |meta: Value| json!({ "toolCallId": "t1", "title": "anything", "_meta": meta });

        assert_eq!(chosen(with_meta(ours.clone())), "allow");
        for rejected in [
            json!({ "toolCallId": "t2", "title": "Run mcp_afdesk_delegate_subagents" }),
            json!({ "toolCallId": "t3", "title": "MCP Tool delegate_subagents", "rawInput": { "ServerName": "afdesk", "ToolName": "delegate_subagents" } }),
            with_meta(
                json!({ "is_mcp_tool_call": false, "mcp": { "server": "afdesk", "tool": "delegate_subagents" } }),
            ),
            with_meta(
                json!({ "is_mcp_tool_call": "true", "mcp": { "server": "afdesk", "tool": "delegate_subagents" } }),
            ),
            with_meta(json!({ "mcp": { "server": "afdesk", "tool": "delegate_subagents" } })),
            with_meta(
                json!({ "is_mcp_tool_call": true, "mcp": { "server": "github", "tool": "delegate_subagents" } }),
            ),
            with_meta(
                json!({ "is_mcp_tool_call": true, "mcp": { "server": "afdesk", "tool": "room_route" } }),
            ),
            json!({ "toolCallId": "interaction_ask", "_meta": ours }),
            json!({ "title": "anything", "_meta": ours }),
            json!({ "toolCallId": 7, "_meta": ours }),
            json!({ "toolCallId": "", "_meta": ours }),
        ] {
            assert_eq!(chosen(rejected.clone()), "reject", "{rejected}");
        }
        assert_eq!(
            decide("other-session", with_meta(ours.clone()), &both_options)["optionId"],
            "reject"
        );
        let only_always = json!([
            { "optionId": "always", "kind": "allow_always" },
            { "optionId": "reject", "kind": "reject_once" }
        ]);
        assert_eq!(
            decide("sess-routing", with_meta(ours.clone()), &only_always)["optionId"],
            "reject"
        );
        let names: Vec<&str> = state
            .tool_events
            .iter()
            .filter_map(|event| event["name"].as_str())
            .collect();
        assert_eq!(
            names,
            vec!["Read notes.md", "Run mcp_afdesk_delegate_subagents"]
        );

        let ours_params =
            json!({ "sessionId": "sess-routing", "toolCall": with_meta(ours.clone()) });
        assert!(state.is_routing_permission(&ours_params));
        state.capture_updates = false;
        assert!(!state.is_routing_permission(&ours_params));
        state.capture_updates = true;
        state.session_id = None;
        assert!(!state.is_routing_permission(&json!({ "toolCall": with_meta(ours) })));
    }

    #[tokio::test]
    async fn routing_needs_http_mcp_support_from_agy() {
        let server = RoutingMcpServer::start(RoutingToolset::Subagents { slot_count: 1 })
            .await
            .expect("routing server");
        let routing = RoutingAttachment::new(&server);
        let fields = routing
            .session_fields(
                &json!({ "agentCapabilities": { "mcpCapabilities": { "http": true } } }),
            )
            .expect("http MCP advertised");
        assert_eq!(
            fields,
            json!({
                "mcpServers": [server.acp_server_entry()],
                "_meta": { "antigravity": { "eagerMcpServers": ["afdesk"] } },
            })
        );
        for init in [
            json!({ "agentCapabilities": {} }),
            json!({ "agentCapabilities": { "mcpCapabilities": { "http": false, "sse": true } } }),
        ] {
            assert!(
                matches!(routing.session_fields(&init), Err(AcpFailure::Protocol(message)) if message.contains("agy를 업데이트")),
                "{init}"
            );
        }
    }

    #[tokio::test]
    async fn prompt_result_needs_a_known_stop_reason() {
        for (prompt_result, expected) in [
            (json!({}), None),
            (json!({ "stopReason": 5 }), None),
            (json!({ "stopReason": "paused" }), None),
            (json!({ "stopReason": "max_tokens" }), Some("max_tokens")),
        ] {
            let (client, agent) = tokio::io::duplex(1 << 16);
            let (client_read, client_write) = tokio::io::split(client);
            let (agent_read, mut agent_write) = tokio::io::split(agent);
            let prompt_reply = prompt_result.clone();
            let agent_task = tokio::spawn(async move {
                let mut lines = BufReader::new(agent_read).lines();
                while let Ok(Some(line)) = lines.next_line().await {
                    let msg: Value = serde_json::from_str(&line).expect("json");
                    let result = match msg["method"].as_str().unwrap_or_default() {
                        "initialize" => json!({ "protocolVersion": 1 }),
                        "session/new" => json!({ "sessionId": "stop-1" }),
                        "session/prompt" => prompt_reply.clone(),
                        _ => json!({}),
                    };
                    let reply = json!({ "jsonrpc": "2.0", "id": msg["id"], "result": result });
                    if agent_write
                        .write_all(format!("{reply}\n").as_bytes())
                        .await
                        .is_err()
                    {
                        break;
                    }
                }
            });
            let mut state = TurnState::new(
                ToolProfile::WriteWorker,
                UsageSnapshotSink::default(),
                Duration::from_secs(10),
                |_| {},
            );
            let mut conn = AcpConnection::new(client_write, client_read, Duration::from_secs(10));
            let outcome = drive_turn(
                &mut conn,
                &mut state,
                &plan(ToolProfile::WriteWorker),
                "/tmp",
            )
            .await;
            conn.close_stdin();
            agent_task.abort();
            match expected {
                Some(reason) => assert_eq!(outcome.ok().as_deref(), Some(reason)),
                None => assert!(
                    matches!(&outcome, Err(AcpFailure::Protocol(message)) if message.contains("stopReason")),
                    "{prompt_result}"
                ),
            }
        }
    }

    #[test]
    fn permission_policy_follows_tool_profile_and_never_blocks_on_interaction() {
        let selected = |id: &str| json!({ "outcome": "selected", "optionId": id });
        let cancelled = json!({ "outcome": "cancelled" });
        assert_eq!(
            permission_outcome(ToolProfile::NoTools, &permission_params("t1", "read")),
            selected("reject-1")
        );
        assert_eq!(
            permission_outcome(
                ToolProfile::ReadOnlyExplorer,
                &permission_params("t2", "search")
            ),
            selected("allow-1")
        );
        assert_eq!(
            permission_outcome(
                ToolProfile::ReadOnlyExplorer,
                &permission_params("t3", "edit")
            ),
            selected("reject-1")
        );
        assert_eq!(
            permission_outcome(
                ToolProfile::ReadOnlyExplorer,
                &permission_params("interaction_ask", "read")
            ),
            selected("reject-1")
        );
        assert_eq!(
            permission_outcome(
                ToolProfile::WriteWorker,
                &permission_params("t4", "execute")
            ),
            selected("allow-1")
        );
        assert_eq!(
            permission_outcome(
                ToolProfile::WriteWorker,
                &permission_params("interaction_question", "other")
            ),
            cancelled
        );
        let only_always = json!({
            "toolCall": { "toolCallId": "t5", "kind": "edit" },
            "options": [{ "optionId": "always", "kind": "allow_always" }]
        });
        assert_eq!(
            permission_outcome(ToolProfile::WriteWorker, &only_always),
            cancelled
        );
        let write_always_or_reject = json!({
            "toolCall": { "toolCallId": "t5b", "kind": "edit" },
            "options": [
                { "optionId": "always", "kind": "allow_always" },
                { "optionId": "reject-once", "kind": "reject_once" }
            ]
        });
        assert_eq!(
            permission_outcome(ToolProfile::WriteWorker, &write_always_or_reject),
            selected("reject-once")
        );
        let only_always_read = json!({
            "toolCall": { "toolCallId": "t6", "kind": "read" },
            "options": [
                { "optionId": "allow-all", "kind": "allow_always" },
                { "optionId": "reject-all", "kind": "reject_always" }
            ]
        });
        for profile in [
            ToolProfile::NoTools,
            ToolProfile::ReadOnlyExplorer,
            ToolProfile::WriteWorker,
        ] {
            assert_eq!(permission_outcome(profile, &only_always_read), cancelled);
        }
        let read_always_or_reject = json!({
            "toolCall": { "toolCallId": "t6b", "kind": "read" },
            "options": [
                { "optionId": "allow-all", "kind": "allow_always" },
                { "optionId": "reject-once", "kind": "reject_once" }
            ]
        });
        for profile in [
            ToolProfile::NoTools,
            ToolProfile::ReadOnlyExplorer,
            ToolProfile::WriteWorker,
        ] {
            assert_eq!(
                permission_outcome(profile, &read_always_or_reject),
                selected("reject-once")
            );
        }
        let readonly_mixed = json!({
            "toolCall": { "toolCallId": "t7", "kind": "edit" },
            "options": [
                { "optionId": "reject-all", "kind": "reject_always" },
                { "optionId": "reject-once", "kind": "reject_once" }
            ]
        });
        assert_eq!(
            permission_outcome(ToolProfile::ReadOnlyExplorer, &readonly_mixed),
            selected("reject-once")
        );
        let readonly_read_mixed = json!({
            "toolCall": { "toolCallId": "t8", "kind": "read" },
            "options": [
                { "optionId": "allow-all", "kind": "allow_always" },
                { "optionId": "allow-once", "kind": "allow_once" }
            ]
        });
        assert_eq!(
            permission_outcome(ToolProfile::ReadOnlyExplorer, &readonly_read_mixed),
            selected("allow-once")
        );
        assert_eq!(
            permission_outcome(ToolProfile::WriteWorker, &readonly_read_mixed),
            selected("allow-once")
        );
    }

    #[test]
    fn error_classification_maps_auth_quota_context_timeout_and_fallback() {
        let auth = classify_acp_error_text("Authentication required", &[]);
        assert_eq!(auth.code, "auth_required");
        assert!(auth.message.contains("agy acp --login"));
        let quota = classify_acp_error_text(
            "Quota exceeded for this account; resets at 2026-12-01T09:30:00Z",
            &[],
        );
        assert_eq!(quota.code, "usage_limit_reached");
        assert_eq!(quota.resets_at.as_deref(), Some("2026-12-01T09:30:00.000Z"));
        #[cfg(not(feature = "synthetic-provider"))]
        let expected_partial = "claude, grok";
        #[cfg(feature = "synthetic-provider")]
        let expected_partial = "claude, grok, synthetic, synthetic-local";
        #[cfg(not(feature = "synthetic-provider"))]
        let all_others = ["claude", "codex", "grok"];
        #[cfg(feature = "synthetic-provider")]
        let all_others = ["claude", "codex", "grok", "synthetic", "synthetic-local"];
        let quota_disabled_codex =
            classify_acp_error_text("Quota exceeded for this account", &["codex".to_string()]);
        assert_eq!(quota_disabled_codex.code, "usage_limit_reached");
        let expected_hint =
            format!("하단 모델 선택에서 다른 프로바이더({expected_partial})나 계정으로 전환");
        assert!(
            quota_disabled_codex.message.contains(&expected_hint),
            "unexpected switch hint in: {}",
            quota_disabled_codex.message
        );
        assert!(
            !quota_disabled_codex.message.contains("codex"),
            "disabled provider leaked in: {}",
            quota_disabled_codex.message
        );
        let all_disabled: Vec<String> = all_others.into_iter().map(ToString::to_string).collect();
        let quota_all_disabled =
            classify_acp_error_text("Quota exceeded for this account", &all_disabled);
        assert_eq!(quota_all_disabled.code, "usage_limit_reached");
        assert!(!quota_all_disabled.message.contains("()"));
        assert!(!quota_all_disabled.message.contains("다른 프로바이더("));
        assert!(
            quota_all_disabled
                .message
                .contains("현재 사용 가능한 다른 프로바이더가 없습니다")
        );
        let short_iso = classify_acp_error_text("rate limit exceeded until 2026-12-01T09:30Z", &[]);
        assert_eq!(short_iso.code, "usage_limit_reached");
        assert_eq!(
            short_iso.resets_at.as_deref(),
            Some("2026-12-01T09:30:00.000Z")
        );
        assert_eq!(
            classify_acp_error_text("prompt is too long for the context window", &[]).code,
            "context_full"
        );
        assert_eq!(
            classify_acp_error_text("request timed out", &[]).code,
            "cli_timeout"
        );
        assert_eq!(
            classify_acp_error_text("model backend crashed", &[]).code,
            "cli_failed"
        );
        assert_eq!(extract_iso_reset_timestamp("no timestamp"), None);
        assert_eq!(extract_iso_reset_timestamp("12026-12-01T09:30:00Z"), None);
    }

    #[test]
    fn protocol_version_must_be_one() {
        assert!(verify_protocol_version(&json!({ "protocolVersion": 1 })).is_ok());
        assert!(verify_protocol_version(&json!({ "protocolVersion": 2 })).is_err());
        assert!(verify_protocol_version(&json!({})).is_err());
    }

    async fn fake_agent_reply(
        lines: &mut tokio::io::Lines<BufReader<tokio::io::ReadHalf<tokio::io::DuplexStream>>>,
        writer: &mut tokio::io::WriteHalf<tokio::io::DuplexStream>,
        log: &mut Vec<Value>,
    ) -> Option<Value> {
        let line = lines.next_line().await.ok()??;
        let message: Value = serde_json::from_str(&line).ok()?;
        log.push(message.clone());
        let id = message["id"].clone();
        let method = message["method"].as_str().unwrap_or_default().to_string();
        let send = |value: Value| format!("{value}\n");
        let mut out = String::new();
        match method.as_str() {
            "initialize" => out.push_str(&send(json!({"jsonrpc":"2.0","id":id,"result":{"protocolVersion":1,"agentCapabilities":{"loadSession":true,"sessionCapabilities":{"resume":{},"close":{}}}}}))),
            "session/resume" => out.push_str(&send(json!({"jsonrpc":"2.0","id":id,"error":{"code":-32601,"message":"Method not found"}}))),
            "session/load" => {
                out.push_str(&send(json!({"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"old-1","update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"REPLAYED"}}}})));
                out.push_str(&send(json!({"jsonrpc":"2.0","id":id,"error":{"code":-32002,"message":"session not found"}})));
            }
            "session/new" => out.push_str(&send(json!({"jsonrpc":"2.0","id":id,"result":{
                "sessionId":"new-1",
                "modes":{"currentModeId":"default","availableModes":[{"id":"default"},{"id":"plan"}]},
                "models":{"currentModelId":"gemini-4-neon","availableModels":[{"modelId":"gemini-4-neon"},{"modelId":"gemini-4-neon-high"}]},
                "configOptions":[
                    {"id":"model","options":[{"value":"gemini-4-neon"},{"value":"gemini-3.8-flash"}]},
                    {"id":"thought_level","options":[{"value":"low"},{"value":"high"}]}
                ]
            }}))),
            "session/set_mode" => {
                let mode_id = message["params"]["modeId"].clone();
                out.push_str(&send(json!({"jsonrpc":"2.0","id":id,"result":{"modeId":mode_id}})));
            }
            "session/set_config_option" => {
                if message["params"]["configId"] == "mode" {
                    let value = message["params"]["value"].clone();
                    out.push_str(&send(json!({"jsonrpc":"2.0","id":id,"result":{"configOptions":[{"id":"mode","currentValue":value}]}})));
                } else {
                    out.push_str(&send(json!({"jsonrpc":"2.0","id":id,"result":{}})));
                }
            }
            "session/close" => {
                out.push_str(&send(json!({"jsonrpc":"2.0","id":id,"result":{}})));
            }
            "session/prompt" => {
                out.push_str(&send(json!({"jsonrpc":"2.0","id":900,"method":"session/request_permission","params":{"sessionId":"new-1","toolCall":{"toolCallId":"call-1","kind":"edit"},"options":[{"optionId":"ok","kind":"allow_once"},{"optionId":"no","kind":"reject_once"}]}})));
                out.push_str(&send(json!({"jsonrpc":"2.0","id":901,"method":"fs/read_text_file","params":{"sessionId":"new-1","path":"/etc/hosts"}})));
                out.push_str(&send(json!({"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"new-1","update":{"sessionUpdate":"tool_call","toolCallId":"call-1","title":"Read file","kind":"read","rawInput":{"path":"src/lib.rs"}}}})));
                out.push_str(&send(json!({"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"new-1","update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"안녕"}}}})));
                out.push_str(&send(json!({"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"other","update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"LEAK"}}}})));
                out.push_str("not json noise\n");
                out.push_str(&send(json!({"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"new-1","update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"하세요"}}}})));
                out.push_str(&send(json!({"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"new-1","update":{"sessionUpdate":"usage_update","used":10,"size":100,"cost":{"amount":0.25,"currency":"USD"}}}})));
                writer.write_all(out.as_bytes()).await.ok()?;
                out.clear();
                for _ in 0..2 {
                    let reply = lines.next_line().await.ok()??;
                    log.push(serde_json::from_str(&reply).ok()?);
                }
                out.push_str(&send(json!({"jsonrpc":"2.0","id":id,"result":{"stopReason":"end_turn","usage":{"inputTokens":120,"outputTokens":30,"thoughtTokens":7,"cachedReadTokens":40,"cachedWriteTokens":5,"totalTokens":202}}})));
            }
            _ => out.push_str(&send(json!({"jsonrpc":"2.0","id":id,"error":{"code":-32601,"message":"nope"}}))),
        }
        writer.write_all(out.as_bytes()).await.ok()?;
        Some(message)
    }

    #[tokio::test]
    async fn drive_turn_resumes_with_load_fallback_then_new_session_and_collects_output() {
        let (client, agent) = tokio::io::duplex(1 << 16);
        let (client_read, client_write) = tokio::io::split(client);
        let (agent_read, mut agent_write) = tokio::io::split(agent);
        let agent_task = tokio::spawn(async move {
            let mut lines = BufReader::new(agent_read).lines();
            let mut log = Vec::new();
            while let Some(message) = fake_agent_reply(&mut lines, &mut agent_write, &mut log).await
            {
                if message["method"] == "session/close" {
                    break;
                }
            }
            log
        });
        let sink: UsageSnapshotSink = Arc::new(std::sync::Mutex::new(None));
        let mut progress = Vec::new();
        let mut state = TurnState::new(
            ToolProfile::ReadOnlyExplorer,
            Arc::clone(&sink),
            Duration::from_secs(30),
            |signal| progress.push(signal),
        );
        let mut conn = AcpConnection::new(client_write, client_read, Duration::from_secs(30));
        let turn_plan = AcpTurnPlan {
            dialect: AcpDialect::Antigravity { asks_user: false },
            private_store: false,
            provider: SupportedProvider::Agy,
            prompt: "후속 질문".to_string(),
            fallback_prompt: Some(
                "[Previous Conversation Handoff]\nUser: 처음\n\n[User Message]\n후속 질문"
                    .to_string(),
            ),
            resume_session_id: Some("old-1".to_string()),
            surface_session_not_found: false,
            model: Some("gemini-4-neon-high".to_string()),
            effort: None,
            tool_profile: ToolProfile::ReadOnlyExplorer,
            permission_policy: TurnPermissionPolicy::ReadOnly,
            web_url: false,
            routing: None,
            readonly_mcp: None,
            session_work_items_mcp: None,
            lsp_bridge_mcp: None,
            inline_report_mcp: None,
            fallback_todo_mcp: None,
            question_mcp: None,
            secret_request_mcp: None,
            skill_mcp: None,
            external_mcp: None,
            attachments: Vec::new(),
            extra_readable_dirs: Vec::new(),
            extra_attachment_roots: Vec::new(),
            require_inline_image: false,
        };
        let stop = drive_turn(&mut conn, &mut state, &turn_plan, "/tmp/work")
            .await
            .expect("turn completes");
        assert_eq!(stop, "end_turn");
        conn.close_session(&mut state).await;
        conn.close_stdin();
        let log = agent_task.await.expect("agent task");
        let methods: Vec<&str> = log
            .iter()
            .filter_map(|message| message["method"].as_str())
            .collect();
        assert_eq!(
            methods,
            vec![
                "initialize",
                "session/resume",
                "session/load",
                "session/new",
                "session/set_config_option",
                "session/set_config_option",
                "session/set_mode",
                "session/prompt",
                "session/close",
            ]
        );
        assert_eq!(log[0]["params"]["protocolVersion"], 1);
        assert_eq!(log[0]["params"]["clientInfo"]["name"], "agentflow-desk");
        assert_eq!(log[0]["params"]["clientCapabilities"]["terminal"], false);
        assert_eq!(
            log[4]["params"],
            json!({"sessionId":"new-1","configId":"model","value":"gemini-4-neon"})
        );
        assert_eq!(
            log[5]["params"],
            json!({"sessionId":"new-1","configId":"thought_level","value":"high"})
        );
        assert_eq!(
            log[6]["params"],
            json!({"sessionId":"new-1","modeId":"plan"})
        );
        assert!(
            log[7]["params"]["prompt"][0]["text"]
                .as_str()
                .is_some_and(|text| text.starts_with("[Previous Conversation Handoff]"))
        );
        let permission_reply = log
            .iter()
            .find(|message| message["id"] == 900)
            .expect("permission reply");
        assert_eq!(permission_reply["result"]["outcome"]["optionId"], "no");
        let unknown_reply = log
            .iter()
            .find(|message| message["id"] == 901)
            .expect("unknown reply");
        assert_eq!(unknown_reply["error"]["code"], -32601);

        let output = state.finish(&stop, &[]).expect("output");
        assert_eq!(output.parsed.text, "안녕하세요");
        assert_eq!(output.parsed.resume_token.as_deref(), Some("new-1"));
        assert_eq!(output.reply, TurnReply::Answered);
        assert_eq!(output.parsed.tool_events.len(), 1);
        assert_eq!(output.parsed.tool_events[0]["name"], "Read file");
        assert_eq!(output.parsed.tool_events[0]["detail"], "src/lib.rs");
        let usage = output.usage.expect("usage");
        assert_eq!(usage.input_tokens, 120);
        assert_eq!(usage.output_tokens, 30);
        assert_eq!(usage.reasoning_tokens, 7);
        assert_eq!(usage.cache_read_tokens, 40);
        assert_eq!(usage.cache_write_tokens, 5);
        assert_eq!(usage.reported_cost_usd, Some(0.25));
        assert_eq!(usage.model.as_deref(), Some("gemini-4-neon-high"));
        assert_eq!(sink.lock().expect("sink").as_ref(), Some(&usage));
        assert!(
            progress
                .iter()
                .any(|signal| signal.has_output && !signal.heartbeat)
        );
    }

    #[test]
    fn stop_reasons_map_refusal_and_cancelled_to_errors() {
        let sink: UsageSnapshotSink = Arc::new(std::sync::Mutex::new(None));
        let refusal = TurnState::new(
            ToolProfile::NoTools,
            Arc::clone(&sink),
            Duration::from_secs(1),
            |_| {},
        );
        assert_eq!(
            refusal.finish("refusal", &[]).err().map(|err| err.code),
            Some("refusal")
        );
        let cancelled = TurnState::new(
            ToolProfile::NoTools,
            Arc::clone(&sink),
            Duration::from_secs(1),
            |_| {},
        );
        assert_eq!(
            cancelled.finish("cancelled", &[]).err().map(|err| err.code),
            Some("cancelled")
        );
        let mut blank = TurnState::new(
            ToolProfile::NoTools,
            Arc::clone(&sink),
            Duration::from_secs(1),
            |_| {},
        );
        blank.session_id = Some("s-blank".to_string());
        blank.capture_updates = true;
        let wide_spaces = "\u{3000}".repeat(400_000);
        blank.handle_notification(
            "session/update",
            &json!({
                "sessionId": "s-blank",
                "update": {
                    "sessionUpdate": "agent_message_chunk",
                    "content": { "type": "text", "text": wide_spaces }
                }
            }),
        );
        assert!(blank.text_truncated);
        let blank_output = blank.finish("end_turn", &[]).expect("completed");
        assert_eq!(blank_output.reply, TurnReply::Blank);
        assert_eq!(blank_output.parsed.text, "");
        let mut empty = TurnState::new(ToolProfile::NoTools, sink, Duration::from_secs(1), |_| {});
        empty.session_id = Some("s-9".to_string());
        let output = empty.finish("max_tokens", &[]).expect("completed");
        assert_eq!(output.reply, TurnReply::Blank);
        assert_eq!(output.parsed.resume_token.as_deref(), Some("s-9"));
    }

    #[test]
    fn turn_state_caps_accumulated_text_and_seen_tool_calls() {
        let sink: UsageSnapshotSink = Arc::new(std::sync::Mutex::new(None));
        let mut state = TurnState::new(
            ToolProfile::WriteWorker,
            sink,
            Duration::from_secs(1),
            |_| {},
        );
        state.session_id = Some("s-cap".to_string());
        state.capture_updates = true;
        let chunk = "a".repeat(300_000);
        for _ in 0..5 {
            state.handle_notification(
                "session/update",
                &json!({
                    "sessionId": "s-cap",
                    "update": {
                        "sessionUpdate": "agent_message_chunk",
                        "content": { "type": "text", "text": chunk }
                    }
                }),
            );
        }
        for idx in 0..300 {
            let long_id = format!("tool-{idx}-{}", "x".repeat(400));
            state.handle_notification(
                "session/update",
                &json!({
                    "sessionId": "s-cap",
                    "update": {
                        "sessionUpdate": "tool_call",
                        "toolCallId": long_id,
                        "title": format!("Tool {idx}"),
                        "kind": "read"
                    }
                }),
            );
        }
        assert!(state.seen_tool_calls.len() <= MAX_SEEN_TOOL_CALLS);
        assert!(
            state
                .seen_tool_calls
                .iter()
                .all(|id| id.len() <= MAX_TOOL_CALL_ID_CHARS)
        );
        assert!(state.tool_events.len() <= 32);
        let output = state.finish("end_turn", &[]).expect("bounded output");
        assert!(output.parsed.text.len() <= MAX_CLI_STDOUT_BYTES);
        assert!(output.parsed.text.contains("[stdout truncated at"));
    }

    #[test]
    fn to_do_signals_count_only_in_the_live_turn_of_this_session() {
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let mut state = TurnState::new(
            ToolProfile::WriteWorker,
            UsageSnapshotSink::default(),
            Duration::from_secs(1),
            |_| {},
        );
        state.session_id = Some("s-todo".to_string());
        state.todo_reader = Some(AcpTodoReader::new(tx));
        let plan = |session: &str, text: &str, replay: bool| {
            json!({
                "sessionId": session,
                "_meta": { "isReplay": replay },
                "update": {
                    "sessionUpdate": "plan",
                    "entries": [{ "content": text, "status": "pending" }]
                }
            })
        };

        state.handle_notification("session/update", &plan("s-todo", "before prompt", false));
        state.capture_updates = true;
        state.loading_history = true;
        state.handle_notification("session/update", &plan("s-todo", "old history", false));
        state.loading_history = false;
        state.handle_notification("session/update", &plan("s-todo", "replayed", true));
        state.handle_notification("session/update", &plan("s-other", "other session", false));
        assert!(rx.try_recv().is_err());

        state.handle_notification("session/update", &plan("s-todo", "live", false));
        let event = rx.try_recv().expect("live to-do list");
        assert!(matches!(
            event,
            crate::providers::live_progress::NormalizedProgressEvent::TodoList { todos, .. }
                if todos.len() == 1 && todos[0].to_wire_json()["text"] == "live"
        ));
        let plan_event = rx.try_recv().expect("live to-do plan change");
        assert!(matches!(
            plan_event,
            crate::providers::live_progress::NormalizedProgressEvent::TodoPlanChange(change)
                if change.complete_input
                    && change.entries.len() == 1
                    && change.entries[0].to_wire_json()["text"] == "live"
        ));
        assert!(rx.try_recv().is_err());

        state.cancelling = true;
        state.handle_notification("session/update", &plan("s-todo", "after cancel", false));
        assert!(rx.try_recv().is_err());
        state.cancelling = false;

        state.todo_reader = None;
        state.handle_notification("session/update", &plan("s-todo", "no listener", false));
        assert!(rx.try_recv().is_err());
    }

    #[test]
    fn tool_calls_are_shown_only_for_the_live_turn_and_questions_stay_out() {
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let mut state = TurnState::new(
            ToolProfile::WriteWorker,
            UsageSnapshotSink::default(),
            Duration::from_secs(1),
            |_| {},
        );
        state.session_id = Some("s-tool".to_string());
        state.tool_call_reader = Some(AcpToolCallReader::new(tx));
        let call = |session: &str, id: &str, replay: bool| {
            json!({
                "sessionId": session,
                "_meta": { "isReplay": replay },
                "update": {
                    "sessionUpdate": "tool_call",
                    "toolCallId": id,
                    "title": "ls",
                    "kind": "execute",
                    "status": "in_progress",
                    "rawInput": { "command": "ls" }
                }
            })
        };

        state.handle_notification("session/update", &call("s-tool", "before-prompt", false));
        state.capture_updates = true;
        state.loading_history = true;
        state.handle_notification("session/update", &call("s-tool", "old-history", false));
        state.loading_history = false;
        state.handle_notification("session/update", &call("s-tool", "replayed", true));
        state.handle_notification("session/update", &call("s-other", "other-session", false));
        state.handle_notification("session/update", &call("s-tool", "interaction_ask", false));
        state.cancelling = true;
        state.handle_notification("session/update", &call("s-tool", "after-cancel", false));
        state.cancelling = false;
        assert!(rx.try_recv().is_err());

        state.handle_notification("session/update", &call("s-tool", "live", false));
        let event = rx.try_recv().expect("live tool call");
        assert!(matches!(
            event,
            crate::providers::live_progress::NormalizedProgressEvent::ToolCall(call)
                if call.call_id == "live" && call.title == "Run ls"
        ));
        assert!(rx.try_recv().is_err());
    }

    #[test]
    fn effective_model_falls_back_to_config_options_current_value() {
        let setup = json!({
            "configOptions": [
                { "id": "model", "currentValue": "gemini-4-neon", "options": [{ "value": "gemini-4-neon" }] }
            ]
        });
        assert_eq!(
            effective_model(&plan(ToolProfile::WriteWorker), &setup).as_deref(),
            Some("gemini-4-neon")
        );
    }

    #[tokio::test]
    async fn readonly_profile_fails_closed_when_plan_mode_missing_or_rejected() {
        for reject_set_mode in [false, true] {
            let (client, agent) = tokio::io::duplex(1 << 16);
            let (client_read, client_write) = tokio::io::split(client);
            let (agent_read, mut agent_write) = tokio::io::split(agent);
            let agent_task = tokio::spawn(async move {
                let mut lines = BufReader::new(agent_read).lines();
                let mut methods = Vec::new();
                while let Ok(Some(line)) = lines.next_line().await {
                    let msg: Value = serde_json::from_str(&line).expect("json");
                    let method = msg["method"].as_str().unwrap_or_default().to_string();
                    let id = msg["id"].clone();
                    methods.push(method.clone());
                    let reply = match method.as_str() {
                        "initialize" => {
                            json!({"jsonrpc":"2.0","id":id,"result":{"protocolVersion":1}})
                        }
                        "session/new" => {
                            if reject_set_mode {
                                json!({"jsonrpc":"2.0","id":id,"result":{"sessionId":"ro-1","modes":{"availableModes":[{"id":"default"},{"id":"plan"}]}}})
                            } else {
                                json!({"jsonrpc":"2.0","id":id,"result":{"sessionId":"ro-1","modes":{"availableModes":[{"id":"default"}]}}})
                            }
                        }
                        "session/set_mode" => {
                            json!({"jsonrpc":"2.0","id":id,"error":{"code":-32602,"message":"plan mode rejected"}})
                        }
                        _ => json!({"jsonrpc":"2.0","id":id,"result":{}}),
                    };
                    if agent_write
                        .write_all(format!("{reply}\n").as_bytes())
                        .await
                        .is_err()
                    {
                        break;
                    }
                }
                methods
            });
            let sink: UsageSnapshotSink = Arc::new(std::sync::Mutex::new(None));
            let mut state = TurnState::new(
                ToolProfile::ReadOnlyExplorer,
                sink,
                Duration::from_secs(10),
                |_| {},
            );
            let mut conn = AcpConnection::new(client_write, client_read, Duration::from_secs(10));
            let err = drive_turn(
                &mut conn,
                &mut state,
                &plan(ToolProfile::ReadOnlyExplorer),
                "/tmp",
            )
            .await
            .expect_err("missing or rejected plan mode must fail closed");
            drop(conn);
            let methods = agent_task.await.expect("agent");
            assert!(!methods.iter().any(|method| method == "session/prompt"));
            if reject_set_mode {
                assert!(matches!(err, AcpFailure::Rpc { .. }));
            } else {
                assert!(matches!(err, AcpFailure::Protocol(_)));
            }
        }
    }

    #[tokio::test]
    async fn readonly_profile_fails_closed_when_plan_not_confirmed_or_reset() {
        #[derive(Clone, Copy)]
        enum Case {
            ConfigOptionStaysDefault,
            SetModeEmptyResult,
            ModeResetBeforePrompt,
        }
        for case in [
            Case::ConfigOptionStaysDefault,
            Case::SetModeEmptyResult,
            Case::ModeResetBeforePrompt,
        ] {
            let (client, agent) = tokio::io::duplex(1 << 16);
            let (client_read, client_write) = tokio::io::split(client);
            let (agent_read, mut agent_write) = tokio::io::split(agent);
            let agent_task = tokio::spawn(async move {
                let mut lines = BufReader::new(agent_read).lines();
                let mut methods = Vec::new();
                while let Ok(Some(line)) = lines.next_line().await {
                    let msg: Value = serde_json::from_str(&line).expect("json");
                    let method = msg["method"].as_str().unwrap_or_default().to_string();
                    let id = msg["id"].clone();
                    methods.push(method.clone());
                    let mut extra = None;
                    let reply = match method.as_str() {
                        "initialize" => {
                            json!({"jsonrpc":"2.0","id":id,"result":{"protocolVersion":1}})
                        }
                        "session/new" => match case {
                            Case::ConfigOptionStaysDefault => json!({
                                "jsonrpc":"2.0","id":id,"result":{
                                    "sessionId":"ro-cfg",
                                    "configOptions":[
                                        {"id":"mode","currentValue":"default","options":[{"value":"default"},{"value":"plan"}]}
                                    ]
                                }
                            }),
                            Case::SetModeEmptyResult => json!({
                                "jsonrpc":"2.0","id":id,"result":{
                                    "sessionId":"ro-empty",
                                    "modes":{"currentModeId":"default","availableModes":[{"id":"default"},{"id":"plan"}]}
                                }
                            }),
                            Case::ModeResetBeforePrompt => json!({
                                "jsonrpc":"2.0","id":id,"result":{
                                    "sessionId":"ro-reset",
                                    "modes":{"currentModeId":"default","availableModes":[{"id":"default"},{"id":"plan"}]},
                                    "configOptions":[
                                        {"id":"model","options":[{"value":"gemini-4-neon"}]}
                                    ]
                                }
                            }),
                        },
                        "session/set_mode" => match case {
                            Case::SetModeEmptyResult => {
                                json!({"jsonrpc":"2.0","id":id,"result":{}})
                            }
                            Case::ModeResetBeforePrompt => {
                                extra = Some(json!({
                                    "jsonrpc":"2.0",
                                    "method":"session/update",
                                    "params":{
                                        "sessionId":"ro-reset",
                                        "update":{"sessionUpdate":"current_mode_update","currentModeId":"default"}
                                    }
                                }));
                                json!({"jsonrpc":"2.0","id":id,"result":{"modeId":"plan"}})
                            }
                            Case::ConfigOptionStaysDefault => {
                                json!({"jsonrpc":"2.0","id":id,"result":{"modeId":"plan"}})
                            }
                        },
                        "session/set_config_option" => match case {
                            Case::ConfigOptionStaysDefault => json!({
                                "jsonrpc":"2.0","id":id,"result":{
                                    "configOptions":[{"id":"mode","currentValue":"default"}]
                                }
                            }),
                            Case::ModeResetBeforePrompt | Case::SetModeEmptyResult => {
                                json!({"jsonrpc":"2.0","id":id,"result":{}})
                            }
                        },
                        _ => json!({"jsonrpc":"2.0","id":id,"result":{}}),
                    };
                    if agent_write
                        .write_all(format!("{reply}\n").as_bytes())
                        .await
                        .is_err()
                    {
                        break;
                    }
                    if let Some(notif) = extra
                        && agent_write
                            .write_all(format!("{notif}\n").as_bytes())
                            .await
                            .is_err()
                    {
                        break;
                    }
                }
                methods
            });
            let sink: UsageSnapshotSink = Arc::new(std::sync::Mutex::new(None));
            let mut state = TurnState::new(
                ToolProfile::ReadOnlyExplorer,
                sink,
                Duration::from_secs(10),
                |_| {},
            );
            let mut conn = AcpConnection::new(client_write, client_read, Duration::from_secs(10));
            let mut req_plan = plan(ToolProfile::ReadOnlyExplorer);
            if matches!(case, Case::ModeResetBeforePrompt) {
                req_plan.model = Some("gemini-4-neon".to_string());
            }
            let err = drive_turn(&mut conn, &mut state, &req_plan, "/tmp")
                .await
                .expect_err("unconfirmed or downgraded plan mode must fail closed");
            drop(conn);
            let methods = agent_task.await.expect("agent");
            assert!(!methods.iter().any(|method| method == "session/prompt"));
            assert!(matches!(err, AcpFailure::Protocol(_)));
        }
    }

    #[tokio::test]
    async fn readonly_profile_reenforces_plan_when_model_selection_emits_default_after_reply() {
        let (client, agent) = tokio::io::duplex(1 << 16);
        let (client_read, client_write) = tokio::io::split(client);
        let (agent_read, mut agent_write) = tokio::io::split(agent);
        let agent_task = tokio::spawn(async move {
            let mut lines = BufReader::new(agent_read).lines();
            let mut methods = Vec::new();
            while let Ok(Some(line)) = lines.next_line().await {
                let msg: Value = serde_json::from_str(&line).expect("json");
                let method = msg["method"].as_str().unwrap_or_default().to_string();
                let id = msg["id"].clone();
                methods.push(method.clone());
                let mut post_reply = None;
                let reply = match method.as_str() {
                    "initialize" => json!({"jsonrpc":"2.0","id":id,"result":{"protocolVersion":1}}),
                    "session/new" => json!({
                        "jsonrpc":"2.0","id":id,"result":{
                            "sessionId":"ro-reenforce",
                            "modes":{"currentModeId":"plan","availableModes":[{"id":"default"},{"id":"plan"}]},
                            "configOptions":[
                                {"id":"model","options":[{"value":"gemini-4-neon"}]}
                            ]
                        }
                    }),
                    "session/set_config_option" => {
                        post_reply = Some(json!({
                            "jsonrpc":"2.0",
                            "method":"session/update",
                            "params":{
                                "sessionId":"ro-reenforce",
                                "update":{"sessionUpdate":"current_mode_update","currentModeId":"default"}
                            }
                        }));
                        json!({"jsonrpc":"2.0","id":id,"result":{}})
                    }
                    "session/set_mode" => {
                        json!({"jsonrpc":"2.0","id":id,"result":{"modeId":"plan"}})
                    }
                    "session/prompt" => {
                        json!({"jsonrpc":"2.0","id":id,"result":{"stopReason":"end_turn"}})
                    }
                    _ => json!({"jsonrpc":"2.0","id":id,"result":{}}),
                };
                if agent_write
                    .write_all(format!("{reply}\n").as_bytes())
                    .await
                    .is_err()
                {
                    break;
                }
                if let Some(notif) = post_reply
                    && agent_write
                        .write_all(format!("{notif}\n").as_bytes())
                        .await
                        .is_err()
                {
                    break;
                }
            }
            methods
        });
        let sink: UsageSnapshotSink = Arc::new(std::sync::Mutex::new(None));
        let mut state = TurnState::new(
            ToolProfile::ReadOnlyExplorer,
            sink,
            Duration::from_secs(10),
            |_| {},
        );
        let mut conn = AcpConnection::new(client_write, client_read, Duration::from_secs(10));
        let mut req_plan = plan(ToolProfile::ReadOnlyExplorer);
        req_plan.model = Some("gemini-4-neon".to_string());
        let stop = drive_turn(&mut conn, &mut state, &req_plan, "/tmp")
            .await
            .expect("plan mode must be re-enforced after model selection");
        assert_eq!(stop, "end_turn");
        assert_eq!(state.active_mode.as_deref(), Some("plan"));
        drop(conn);
        let methods = agent_task.await.expect("agent");
        assert_eq!(
            methods,
            vec![
                "initialize",
                "session/new",
                "session/set_config_option",
                "session/set_mode",
                "session/prompt",
            ]
        );
    }

    #[tokio::test]
    async fn readonly_profile_accepts_empty_ack_followed_by_plan_notification() {
        for use_config_option in [false, true] {
            let (client, agent) = tokio::io::duplex(1 << 16);
            let (client_read, client_write) = tokio::io::split(client);
            let (agent_read, mut agent_write) = tokio::io::split(agent);
            let agent_task = tokio::spawn(async move {
                let mut lines = BufReader::new(agent_read).lines();
                let mut methods = Vec::new();
                while let Ok(Some(line)) = lines.next_line().await {
                    let msg: Value = serde_json::from_str(&line).expect("json");
                    let method = msg["method"].as_str().unwrap_or_default().to_string();
                    let id = msg["id"].clone();
                    methods.push(method.clone());
                    let mut post_reply = None;
                    let reply = match method.as_str() {
                        "initialize" => {
                            json!({"jsonrpc":"2.0","id":id,"result":{"protocolVersion":1}})
                        }
                        "session/new" => {
                            if use_config_option {
                                json!({
                                    "jsonrpc":"2.0","id":id,"result":{
                                        "sessionId":"ro-ack",
                                        "configOptions":[
                                            {"id":"mode","currentValue":"default","options":[{"value":"default"},{"value":"plan"}]}
                                        ]
                                    }
                                })
                            } else {
                                json!({
                                    "jsonrpc":"2.0","id":id,"result":{
                                        "sessionId":"ro-ack",
                                        "modes":{"currentModeId":"default","availableModes":[{"id":"default"},{"id":"plan"}]}
                                    }
                                })
                            }
                        }
                        "session/set_config_option" => {
                            post_reply = Some(json!({
                                "jsonrpc":"2.0",
                                "method":"session/update",
                                "params":{
                                    "sessionId":"ro-ack",
                                    "update":{
                                        "sessionUpdate":"config_option_update",
                                        "configOptions":[{"id":"mode","currentValue":"plan"}]
                                    }
                                }
                            }));
                            json!({"jsonrpc":"2.0","id":id,"result":{}})
                        }
                        "session/set_mode" => {
                            post_reply = Some(json!({
                                "jsonrpc":"2.0",
                                "method":"session/update",
                                "params":{
                                    "sessionId":"ro-ack",
                                    "update":{"sessionUpdate":"current_mode_update","currentModeId":"plan"}
                                }
                            }));
                            json!({"jsonrpc":"2.0","id":id,"result":{}})
                        }
                        "session/prompt" => {
                            json!({"jsonrpc":"2.0","id":id,"result":{"stopReason":"end_turn"}})
                        }
                        _ => json!({"jsonrpc":"2.0","id":id,"result":{}}),
                    };
                    if agent_write
                        .write_all(format!("{reply}\n").as_bytes())
                        .await
                        .is_err()
                    {
                        break;
                    }
                    if let Some(notif) = post_reply
                        && agent_write
                            .write_all(format!("{notif}\n").as_bytes())
                            .await
                            .is_err()
                    {
                        break;
                    }
                }
                methods
            });
            let sink: UsageSnapshotSink = Arc::new(std::sync::Mutex::new(None));
            let mut state = TurnState::new(
                ToolProfile::ReadOnlyExplorer,
                sink,
                Duration::from_secs(10),
                |_| {},
            );
            let mut conn = AcpConnection::new(client_write, client_read, Duration::from_secs(10));
            let stop = drive_turn(
                &mut conn,
                &mut state,
                &plan(ToolProfile::ReadOnlyExplorer),
                "/tmp",
            )
            .await
            .expect("empty ack plus buffered plan notification must confirm plan");
            assert_eq!(stop, "end_turn");
            assert_eq!(state.active_mode.as_deref(), Some("plan"));
            drop(conn);
            let methods = agent_task.await.expect("agent");
            assert!(methods.iter().any(|method| method == "session/prompt"));
        }
    }

    #[tokio::test]
    async fn cancel_session_respects_single_deadline_when_stdin_stalls() {
        let (client, _agent) = tokio::io::duplex(16);
        let (client_read, client_write) = tokio::io::split(client);
        let sink: UsageSnapshotSink = Arc::new(std::sync::Mutex::new(None));
        let mut state = TurnState::new(
            ToolProfile::WriteWorker,
            sink,
            Duration::from_secs(5),
            |_| {},
        );
        state.session_id = Some("stall-1".to_string());
        let mut conn = AcpConnection::new(client_write, client_read, Duration::from_secs(5));
        let start = tokio::time::Instant::now();
        conn.cancel_session(&mut state, Duration::from_millis(80))
            .await;
        assert!(start.elapsed() < Duration::from_millis(500));
        assert!(state.cancelling);
    }

    #[test]
    fn permission_request_during_cancelling_returns_cancelled() {
        let sink: UsageSnapshotSink = Arc::new(std::sync::Mutex::new(None));
        let mut state = TurnState::new(
            ToolProfile::WriteWorker,
            sink,
            Duration::from_secs(5),
            |_| {},
        );
        state.cancelling = true;
        let raw = state.answer_request(
            &json!(42),
            "session/request_permission",
            &json!({
                "toolCall": { "toolCallId": "edit-1", "kind": "edit" },
                "options": [
                    { "optionId": "allow-1", "kind": "allow_once" },
                    { "optionId": "reject-1", "kind": "reject_once" }
                ]
            }),
        );
        let reply: Value = serde_json::from_str(&raw).expect("valid reply");
        assert_eq!(reply["id"], 42);
        assert_eq!(
            reply["result"]["outcome"],
            json!({ "outcome": "cancelled" })
        );
    }

    #[tokio::test]
    async fn turn_diff_acp_keeps_applied_evidence_when_next_prompt_frame_is_incomplete() {
        let observed = json!({
            "jsonrpc":"2.0","method":"session/update","params":{"sessionId":"s","update":{
                "sessionUpdate":"tool_call","toolCallId":"a","kind":"edit","status":"completed",
                "locations":[{"path":"observed.rs"}]
            }}
        });
        for oversized in [false, true] {
            let mut state = TurnState::new(
                ToolProfile::WriteWorker,
                UsageSnapshotSink::default(),
                Duration::from_secs(1),
                |_| {},
            );
            state.session_id = Some("s".to_owned());
            state.capture_updates = true;
            let sink = FileEvidenceSink::default();
            state.file_sink = Some(sink.clone());
            let (read, mut peer) = tokio::io::duplex(8192);
            let mut conn = AcpConnection::new(tokio::io::sink(), read, Duration::from_secs(1));
            peer.write_all(format!("{observed}\n{{\"jsonrpc\":\"").as_bytes())
                .await
                .unwrap();
            if oversized {
                let sender = tokio::spawn(async move {
                    let chunk = [b'x'; 8192];
                    for _ in 0..=MAX_ACP_LINE_BYTES / chunk.len() {
                        if peer.write_all(&chunk).await.is_err() {
                            break;
                        }
                    }
                });
                assert!(matches!(
                    conn.request("session/prompt", json!({}), &mut state).await,
                    Err(AcpFailure::Protocol(_))
                ));
                drop(conn);
                sender.await.unwrap();
            } else {
                assert!(
                    tokio::time::timeout(
                        Duration::from_millis(10),
                        conn.request("session/prompt", json!({}), &mut state)
                    )
                    .await
                    .is_err()
                );
                assert!(!conn.partial.is_empty());
                drop(peer);
                conn.cancel_session(&mut state, Duration::from_millis(10))
                    .await;
            }
            let evidence = std::mem::take(&mut *sink.lock().unwrap())
                .finish(false)
                .unwrap();
            assert_eq!(evidence["truncated"], true);
            assert_eq!(evidence["files"].as_array().unwrap().len(), 1);
            assert_eq!(evidence["files"][0]["path"], "observed.rs");
            assert_eq!(evidence["files"][0]["state"], "applied");
        }
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn project_ci_env_reaches_an_acp_turn_and_its_sandbox_wrapper() {
        use std::os::unix::fs::PermissionsExt;

        let dir = std::env::temp_dir().join(format!("af-acp-ci-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).expect("temp dir");
        let log = dir.join("ci.log");
        let script = dir.join("brand-new-llm");
        std::fs::write(
            &script,
            format!(
                r#"#!/bin/sh
printf '%s' "${{CI-__UNSET__}}" > '{}'
while IFS= read -r line; do
  id=$(printf '%s' "$line" | sed -n 's/^{{"jsonrpc":"2.0","id":\([0-9]*\),.*/\1/p')
  case "$line" in
    *'"method":"initialize"'*)
      printf '{{"jsonrpc":"2.0","id":%s,"result":{{"protocolVersion":1}}}}\n' "$id" ;;
    *'"method":"session/new"'*)
      printf '{{"jsonrpc":"2.0","id":%s,"result":{{"sessionId":"ci-1"}}}}\n' "$id" ;;
    *'"method":"session/prompt"'*)
      printf '{{"jsonrpc":"2.0","id":%s,"result":{{"stopReason":"end_turn"}}}}\n' "$id"
      exit 0 ;;
    *)
      printf '{{"jsonrpc":"2.0","id":%s,"result":{{}}}}\n' "$id" ;;
  esac
done
"#,
                log.display()
            ),
        )
        .expect("write ci mock");
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755))
            .expect("chmod ci mock");
        let cli = crate::providers::drivers::ProviderCli {
            binary: script,
            path: "/usr/bin:/bin".to_string(),
            cwd: dir.clone(),
            sandbox_host: crate::providers::agy_sandbox_profile::AgyPmSandboxHostContext::default(),
            clear_inherited_env: true,
            project_ci_env: true,
            strip_ci_env: false,
            test_exec_env: Some(crate::providers::drivers::TestProviderExecEnv {
                bin_dir: dir.clone(),
                home_dir: dir.clone(),
                child_env: BTreeMap::new(),
                stripped_env_prefixes: Vec::new(),
            }),
        };
        let spec = crate::providers::ProcessSpec {
            input: None,
            args: Vec::new(),
            env: BTreeMap::new(),
            env_remove: Vec::new(),
            login_guard: Default::default(),
            settings_at: None,
            write_boundary: Default::default(),
        };

        let _ = run_agy_acp_turn(
            cli.command_from_spec(&spec),
            AcpTurnRequest {
                plan: &plan(ToolProfile::WriteWorker),
                cwd: &dir,
                heartbeat_interval: Duration::from_secs(5),
                usage_sink: None,
                file_sink: None,
                evidence_sink: None,
                launch_gate: None,
                cancel_rx: None,
                tool_approval: None,
                live_progress: None,
                chat_id: None,
                sandbox_host: None,
                clear_inherited_env: true,
                auth_records: &AgyProvenanceUsageCache::default(),
                cli_process_tracker: None,
                expected_session_identity: None,
                disabled_providers: &[],
            },
            |_| {},
        )
        .await;
        assert_eq!(std::fs::read_to_string(&log).expect("ci log"), "true");

        let turn_inputs = crate::providers::agy_sandbox_profile::AgyPmSandboxTurnInputs {
            denied_home_dirs: crate::providers::private_home_dirs_of_other_providers(
                SupportedProvider::Agy,
            )
            .collect(),
            ..Default::default()
        };
        let (wrapped, _session) =
            crate::providers::agy_sandbox_profile::prepare_agy_pm_sandbox_command(
                cli.command_from_spec(&spec),
                &dir,
                Some(&turn_inputs),
                None,
                None,
                crate::providers::agy_sandbox_profile::AgyPmSandboxSupport::Supported,
                true,
            )
            .expect("wrap");
        assert!(
            wrapped
                .as_std()
                .get_envs()
                .any(|(key, value)| key == "CI" && value == Some(std::ffi::OsStr::new("true"))),
            "the sandbox wrapper must keep CI"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn external_cancel_sends_session_cancel_before_reaping_child() {
        use std::os::unix::fs::PermissionsExt;

        let dir = std::env::temp_dir().join(format!("af-acp-cancel-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).expect("temp dir");
        let log = dir.join("cancel.log");
        let prompt_ready = dir.join("prompt_ready");
        let script = dir.join("agy");
        std::fs::write(
            &script,
            format!(
                r#"#!/bin/sh
LOG='{}'
READY='{}'
while IFS= read -r line; do
  printf '%s\n' "$line" >> "$LOG"
  id=$(printf '%s' "$line" | sed -n 's/^{{"jsonrpc":"2.0","id":\([0-9]*\),.*/\1/p')
  case "$line" in
    *'"method":"initialize"'*)
      printf '{{"jsonrpc":"2.0","id":%s,"result":{{"protocolVersion":1}}}}\n' "$id" ;;
    *'"method":"session/new"'*)
      printf '{{"jsonrpc":"2.0","id":%s,"result":{{"sessionId":"cancel-1"}}}}\n' "$id" ;;
    *'"method":"session/prompt"'*)
      prompt_id="$id"
      : > "$READY" ;;
    *'"method":"session/cancel"'*)
      printf '{{"jsonrpc":"2.0","id":%s,"result":{{"stopReason":"cancelled"}}}}\n' "$prompt_id"
      exit 0 ;;
  esac
done
"#,
                log.display(),
                prompt_ready.display()
            ),
        )
        .expect("write cancel mock");
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755))
            .expect("chmod cancel mock");

        let mut cmd = Command::new(&script);
        cmd.args(["acp", "--stdio", "--process-per-session"]);
        let (cancel_tx, cancel_rx) = tokio::sync::oneshot::channel();
        tokio::spawn(async move {
            let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
            while !prompt_ready.exists() && tokio::time::Instant::now() < deadline {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            let _ = cancel_tx.send(());
        });
        let err = run_agy_acp_turn(
            cmd,
            AcpTurnRequest {
                plan: &plan(ToolProfile::WriteWorker),
                cwd: &dir,
                heartbeat_interval: Duration::from_secs(5),
                usage_sink: None,
                file_sink: None,
                evidence_sink: None,
                launch_gate: None,
                cancel_rx: Some(cancel_rx),
                tool_approval: None,
                live_progress: None,
                sandbox_host: None,
                clear_inherited_env: false,
                auth_records: &AgyProvenanceUsageCache::default(),
                chat_id: None,
                cli_process_tracker: None,
                expected_session_identity: None,
                disabled_providers: &[],
            },
            |_| {},
        )
        .await
        .err()
        .expect("cancelled turn returns error");
        assert_eq!(err.code, "turn_cancelled");
        let transcript = std::fs::read_to_string(&log).expect("cancel log");
        let rpcs: Vec<Value> = transcript
            .lines()
            .filter_map(|line| serde_json::from_str(line).ok())
            .collect();
        assert!(
            rpcs.iter().any(|msg| {
                msg["method"] == "session/cancel"
                    && msg["params"]["sessionId"] == "cancel-1"
                    && msg.get("id").is_none()
            }),
            "expected session/cancel notification: {rpcs:?}"
        );
        std::fs::remove_dir_all(dir).expect("cleanup");
    }

    pub(super) fn seed_supervised_tool_approval_context(
        turn_id: &str,
        cwd: &Path,
    ) -> (
        Arc<af_desk_db::DeskDb>,
        crate::tool_approvals::TurnToolApprovalContext,
        String,
    ) {
        let db = Arc::new(
            af_desk_db::DeskDb::open_in_memory(Some(&af_desk_db::test_support::migrations_dir()))
                .expect("open memory db"),
        );
        let (sess, _) = db
            .create_session(
                &json!({
                    "role": "agent",
                    "provider": "agy",
                    "title": "AGY Cancel Pending",
                    "cwd": cwd.display().to_string(),
                }),
                af_desk_db::UsageInitiatorKind::Unknown,
            )
            .expect("create session");
        let thread_id = format!("th-{turn_id}");
        let sid = sess.id.clone();
        let tid = thread_id.clone();
        let turn_id_owned = turn_id.to_string();
        db.with_conn(move |conn| {
            conn.execute(
                "INSERT INTO threads (session_id, id, created_at) VALUES (?1, ?2, '2026-12-29T00:00:00Z')",
                [&sid, &tid],
            )?;
            conn.execute(
                "INSERT INTO turns (session_id, id, thread_id, status, started_at) VALUES (?1, ?2, ?3, 'running', '2026-12-29T00:00:00Z')",
                [&sid, &turn_id_owned, &tid],
            )?;
            Ok(())
        })
        .expect("seed turn");
        let broker = Arc::new(crate::tool_approvals::ToolApprovalBroker::default());
        broker.set_ttl_override(Some(Duration::from_secs(30)));
        let realtime = Arc::new(crate::event_hub::Batch4State::default());
        let ctx = crate::tool_approvals::TurnToolApprovalContext {
            broker,
            db: Arc::clone(&db),
            realtime,
            session_id: sess.id.clone(),
            turn_id: turn_id.to_string(),
            provider: "agy".to_string(),
            public_project_id: None,
            cwd: Some(cwd.to_path_buf()),
            execution_cwd: Some(cwd.to_path_buf()),
            shell_sandboxed: true,
            redact_for_record: Arc::new(|name, input| (name.to_string(), input.clone())),
            attempt: Arc::default(),
        };
        (db, ctx, sess.id)
    }

    async fn wait_for_pending_approval_row(
        db: &Arc<af_desk_db::DeskDb>,
        session_id: &str,
        request_id: &str,
    ) -> af_desk_db::SessionToolApprovalRecord {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        loop {
            let rows = db
                .list_session_tool_approvals(
                    Some(session_id),
                    None,
                    &chrono::Utc::now().to_rfc3339(),
                )
                .expect("list approvals");
            if let Some(rec) = rows.into_iter().find(|r| r.request_id == request_id) {
                return rec;
            }
            assert!(
                tokio::time::Instant::now() < deadline,
                "timed out waiting for pending approval {request_id}"
            );
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }

    fn write_pending_permission_mock_script(
        script: &Path,
        log: &Path,
        session_id: &str,
        perm_rpc_id: i64,
        tool_call_id: &str,
    ) {
        use std::os::unix::fs::PermissionsExt;
        std::fs::write(
            script,
            format!(
                r#"#!/bin/sh
LOG='{}'
GOT_CANCEL=0
GOT_PERM_CANCELLED=0
prompt_id=""
while IFS= read -r line; do
  printf '%s\n' "$line" >> "$LOG"
  id=$(printf '%s' "$line" | sed -n 's/^{{"jsonrpc":"2.0","id":\([0-9]*\),.*/\1/p')
  case "$line" in
    *'"method":"initialize"'*)
      printf '{{"jsonrpc":"2.0","id":%s,"result":{{"protocolVersion":1}}}}\n' "$id" ;;
    *'"method":"session/new"'*)
      printf '{{"jsonrpc":"2.0","id":%s,"result":{{"sessionId":"{}"}}}}\n' "$id" ;;
    *'"method":"session/prompt"'*)
      prompt_id="$id"
      printf '{{"jsonrpc":"2.0","id":{},"method":"session/request_permission","params":{{"sessionId":"{}","toolCall":{{"toolCallId":"{}","kind":"edit","title":"Edit file","rawInput":{{"path":"a.rs"}}}},"options":[{{"optionId":"allow-1","kind":"allow_once"}},{{"optionId":"reject-1","kind":"reject_once"}}]}}}}\n' ;;
    *'"method":"session/cancel"'*)
      GOT_CANCEL=1
      if [ "$GOT_CANCEL" = "1" ] && [ "$GOT_PERM_CANCELLED" = "1" ]; then
        printf '{{"jsonrpc":"2.0","id":%s,"result":{{"stopReason":"cancelled"}}}}\n' "$prompt_id"
        exit 0
      fi ;;
    *'"id":{}'*'"outcome":"cancelled"'*)
      GOT_PERM_CANCELLED=1
      if [ "$GOT_CANCEL" = "1" ] && [ "$GOT_PERM_CANCELLED" = "1" ]; then
        printf '{{"jsonrpc":"2.0","id":%s,"result":{{"stopReason":"cancelled"}}}}\n' "$prompt_id"
        exit 0
      fi ;;
  esac
done
"#,
                log.display(),
                session_id,
                perm_rpc_id,
                session_id,
                tool_call_id,
                perm_rpc_id,
            ),
        )
        .expect("write pending permission mock");
        std::fs::set_permissions(script, std::fs::Permissions::from_mode(0o755))
            .expect("chmod pending permission mock");
    }

    #[tokio::test]
    async fn stop_finishes_while_an_approval_is_announcing_itself() {
        let dir = std::env::temp_dir().join(format!("af-acp-announce-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).expect("temp dir");
        let (db, ctx, session_id) = seed_supervised_tool_approval_context("turn-announce", &dir);
        let sink = Arc::new(std::sync::Mutex::new(None));
        let heartbeat = Duration::from_secs(5);
        let mut state = TurnState::new(ToolProfile::WriteWorker, sink, heartbeat, |_| {});
        let params = json!({
            "toolCall": { "toolCallId": "edit", "title": "Edit", "rawInput": { "path": "a.rs" } },
        });
        state.ask_a_person(ctx.clone(), &json!(1), &params);
        let mut is_stored = false;
        loop {
            tokio::select! {
                biased;
                _ = state.waiting_approvals.next() => panic!("nobody answered"),
                () = std::future::ready(()) => {}
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
            if is_stored {
                break;
            }
            let now = chrono::Utc::now().to_rfc3339();
            let rows = db.list_session_tool_approvals(Some(&session_id), None, &now);
            is_stored = !rows.expect("list approvals").is_empty();
        }
        let stop = settle_waiting_approvals(&mut state, Some(&ctx));
        tokio::time::timeout(Duration::from_secs(10), stop)
            .await
            .expect("stop must not wait for a paused approval");
        std::fs::remove_dir_all(&dir).expect("cleanup");
    }

    #[tokio::test]
    async fn cancel_before_permission_reply_sends_session_cancel_then_cancelled_once_and_expires_db()
     {
        let dir =
            std::env::temp_dir().join(format!("af-acp-pending-cancel-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).expect("temp dir");
        let log = dir.join("pending-cancel.log");
        let script = dir.join("agy");
        write_pending_permission_mock_script(&script, &log, "pending-1", 77, "edit-77");

        let (db, ctx, session_id) = seed_supervised_tool_approval_context("turn-pending-1", &dir);
        let mut turn_plan = plan(ToolProfile::WriteWorker);
        turn_plan.permission_policy = TurnPermissionPolicy::Supervised;

        let mut cmd = Command::new(&script);
        cmd.args(["acp", "--stdio", "--process-per-session"]);
        let (cancel_tx, cancel_rx) = tokio::sync::oneshot::channel();
        let db_wait = Arc::clone(&db);
        let sid_wait = session_id.clone();
        let trigger = tokio::spawn(async move {
            let pending = wait_for_pending_approval_row(&db_wait, &sid_wait, "77:edit-77").await;
            assert_eq!(pending.status, "pending");
            let _ = cancel_tx.send(());
        });

        let data_dir = dir.join("data");
        std::fs::create_dir_all(&data_dir).expect("data dir");
        let sandbox_host = crate::providers::agy_sandbox_profile::AgyPmSandboxHostContext {
            data_dir: Some(data_dir),
            ..Default::default()
        };
        let err = run_agy_acp_turn(
            cmd,
            AcpTurnRequest {
                plan: &turn_plan,
                cwd: &dir,
                heartbeat_interval: Duration::from_secs(5),
                usage_sink: None,
                file_sink: None,
                evidence_sink: None,
                launch_gate: None,
                cancel_rx: Some(cancel_rx),
                tool_approval: Some(ctx),
                live_progress: None,
                sandbox_host: Some(&sandbox_host),
                clear_inherited_env: false,
                auth_records: &AgyProvenanceUsageCache::default(),
                chat_id: None,
                cli_process_tracker: None,
                expected_session_identity: None,
                disabled_providers: &[],
            },
            |_| {},
        )
        .await
        .err()
        .expect("cancelled turn returns error");
        trigger.await.expect("trigger task");
        assert_eq!(err.code, "turn_cancelled");
        assert!(
            !err.message.contains("cancelled 응답 미완료"),
            "unexpected failure detail: {}",
            err.message
        );

        let transcript = std::fs::read_to_string(&log).expect("pending cancel log");
        let rpcs: Vec<Value> = transcript
            .lines()
            .filter_map(|line| serde_json::from_str(line).ok())
            .collect();
        let cancel_idx = rpcs
            .iter()
            .position(|msg| {
                msg["method"] == "session/cancel"
                    && msg["params"]["sessionId"] == "pending-1"
                    && msg.get("id").is_none()
            })
            .expect("session/cancel notification sent");
        let perm_replies: Vec<(usize, &Value)> = rpcs
            .iter()
            .enumerate()
            .filter(|(_, msg)| msg.get("id") == Some(&json!(77)) && msg.get("method").is_none())
            .collect();
        assert_eq!(
            perm_replies.len(),
            1,
            "expected single reply for id 77: {rpcs:?}"
        );
        assert!(
            cancel_idx < perm_replies[0].0,
            "session/cancel must precede pending cancelled reply: {rpcs:?}"
        );
        assert_eq!(
            perm_replies[0].1["result"]["outcome"],
            json!({ "outcome": "cancelled" })
        );

        let after = db
            .list_session_tool_approvals(Some(&session_id), None, &chrono::Utc::now().to_rfc3339())
            .expect("list approvals after cancel");
        let rec = after
            .iter()
            .find(|r| r.request_id == "77:edit-77")
            .expect("approval row persisted");
        assert_eq!(rec.status, "expired");
        assert_eq!(rec.decision_reason.as_deref(), Some("turn_cancelled"));
        assert!(rec.consumed_at.is_none());

        std::fs::remove_dir_all(dir).expect("cleanup");
    }

    #[tokio::test]
    async fn cancel_session_flushes_multiple_pending_ids_once_and_deduplicates_late_and_answered_ids()
     {
        let (client, agent) = tokio::io::duplex(4096);
        let (client_read, client_write) = tokio::io::split(client);
        let (agent_read, mut agent_write) = tokio::io::split(agent);
        let agent_task = tokio::spawn(async move {
            let mut reader = BufReader::new(agent_read);
            let mut received = Vec::new();
            let mut line = String::new();
            while reader.read_line(&mut line).await.expect("read") > 0 {
                let msg: Value = serde_json::from_str(&line).expect("jsonrpc");
                let is_cancel = msg["method"] == "session/cancel";
                received.push(msg);
                line.clear();
                if is_cancel {
                    for frame in [
                        json!({"jsonrpc":"2.0","id":10,"method":"session/request_permission","params":{"sessionId":"s-multi","toolCall":{"toolCallId":"dup-10","kind":"edit"},"options":[]}}),
                        json!({"jsonrpc":"2.0","id":12,"method":"session/request_permission","params":{"sessionId":"s-multi","toolCall":{"toolCallId":"dup-12","kind":"edit"},"options":[]}}),
                        json!({"jsonrpc":"2.0","id":13,"method":"session/request_permission","params":{"sessionId":"s-multi","toolCall":{"toolCallId":"dup-13","kind":"edit"},"options":[]}}),
                        json!({"jsonrpc":"2.0","id":14,"method":"session/request_permission","params":{"sessionId":"s-multi","toolCall":{"toolCallId":"new-14","kind":"edit"},"options":[]}}),
                        json!({"jsonrpc":"2.0","id":1,"result":{"stopReason":"cancelled"}}),
                    ] {
                        agent_write
                            .write_all(format!("{frame}\n").as_bytes())
                            .await
                            .expect("write");
                    }
                    agent_write.flush().await.expect("flush");
                }
            }
            received
        });

        let sink: UsageSnapshotSink = Arc::new(std::sync::Mutex::new(None));
        let mut state = TurnState::new(
            ToolProfile::WriteWorker,
            sink,
            Duration::from_secs(5),
            |_| {},
        );
        state.session_id = Some("s-multi".to_string());
        state.record_pending_permission(&json!(10));
        state.record_pending_permission(&json!("perm-11"));
        state.record_pending_permission(&json!(12));
        state.begin_permission_reply(&json!(12));
        state.mark_permission_replied(&json!(12));
        state.record_pending_permission(&json!(13));
        state.begin_permission_reply(&json!(13));

        let mut conn = AcpConnection::new(client_write, client_read, Duration::from_secs(5));
        conn.next_id = 2;
        let report = conn
            .cancel_session(&mut state, Duration::from_secs(1))
            .await;
        drop(conn);
        let received = agent_task.await.expect("agent task");

        assert_eq!(received[0]["method"], "session/cancel");
        for expected_id in [json!(10), json!("perm-11"), json!(14)] {
            let matches: Vec<&Value> = received
                .iter()
                .filter(|m| m.get("id") == Some(&expected_id))
                .collect();
            assert_eq!(matches.len(), 1, "id {expected_id}: {received:?}");
            assert_eq!(
                matches[0]["result"]["outcome"],
                json!({ "outcome": "cancelled" })
            );
        }
        assert!(
            received.iter().all(|m| m.get("id") != Some(&json!(12))),
            "already replied id 12 must not receive duplicate reply: {received:?}"
        );
        assert!(
            received.iter().all(|m| m.get("id") != Some(&json!(13))),
            "write-started id 13 must not receive second reply: {received:?}"
        );
        assert!(!report.allows_close_session());
        assert_eq!(report.unreplied_permission_ids, vec![json!(13)]);
        assert!(
            report
                .format_unreplied_detail()
                .is_some_and(|d| d.contains("13")),
            "expected explicit diagnostic for uncertain id 13: {report:?}"
        );
        assert!(!state.diagnostics.is_empty());
    }

    #[tokio::test]
    async fn cancel_race_with_db_approval_never_writes_allow_and_new_turn_cannot_consume_old_approval()
     {
        use std::os::unix::fs::PermissionsExt;

        let dir = std::env::temp_dir().join(format!("af-acp-race-cancel-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).expect("temp dir");
        let log1 = dir.join("race-1.log");
        let script1 = dir.join("agy-1");
        write_pending_permission_mock_script(&script1, &log1, "race-1", 91, "edit-91");

        let (db, ctx1, session_id) = seed_supervised_tool_approval_context("turn-race-1", &dir);
        let mut turn_plan = plan(ToolProfile::WriteWorker);
        turn_plan.permission_policy = TurnPermissionPolicy::Supervised;

        let mut cmd1 = Command::new(&script1);
        cmd1.args(["acp", "--stdio", "--process-per-session"]);
        let (cancel_tx, cancel_rx) = tokio::sync::oneshot::channel();
        let db_race = Arc::clone(&db);
        let sid_race = session_id.clone();
        let race_task = tokio::spawn(async move {
            let pending = wait_for_pending_approval_row(&db_race, &sid_race, "91:edit-91").await;
            let decided = db_race
                .decide_session_tool_approval(&af_desk_db::DecideSessionToolApprovalInput {
                    approval_id: &pending.approval_id,
                    expected_session_id: Some(&sid_race),
                    action_hash: &pending.action_hash,
                    decision: af_desk_db::TOOL_APPROVAL_DECISION_APPROVE,
                    decision_reason: None,
                    decided_by: "user:race",
                    now_rfc3339: &chrono::Utc::now().to_rfc3339(),
                })
                .expect("decide approval before cancel");
            assert_eq!(decided.status, "approved");
            assert!(decided.consumed_at.is_none());
            let stored_before_cancel = db_race
                .get_session_tool_approval(&pending.approval_id)
                .expect("get approval before cancel")
                .expect("approval exists before cancel");
            assert_eq!(stored_before_cancel.status, "approved");
            assert!(stored_before_cancel.consumed_at.is_none());
            let _ = cancel_tx.send(());
            (pending, decided)
        });

        let data_dir = dir.join("data");
        std::fs::create_dir_all(&data_dir).expect("data dir");
        let sandbox_host = crate::providers::agy_sandbox_profile::AgyPmSandboxHostContext {
            data_dir: Some(data_dir),
            ..Default::default()
        };
        let err = run_agy_acp_turn(
            cmd1,
            AcpTurnRequest {
                plan: &turn_plan,
                cwd: &dir,
                heartbeat_interval: Duration::from_secs(5),
                usage_sink: None,
                file_sink: None,
                evidence_sink: None,
                launch_gate: None,
                cancel_rx: Some(cancel_rx),
                tool_approval: Some(ctx1),
                live_progress: None,
                sandbox_host: Some(&sandbox_host),
                clear_inherited_env: false,
                auth_records: &AgyProvenanceUsageCache::default(),
                chat_id: None,
                cli_process_tracker: None,
                expected_session_identity: None,
                disabled_providers: &[],
            },
            |_| {},
        )
        .await
        .err()
        .expect("turn 1 must be cancelled");
        let (pending, _) = race_task.await.expect("race task");
        assert_eq!(err.code, "turn_cancelled");

        let transcript = std::fs::read_to_string(&log1).expect("race log");
        let rpcs: Vec<Value> = transcript
            .lines()
            .filter_map(|line| serde_json::from_str(line).ok())
            .collect();
        let replies: Vec<&Value> = rpcs
            .iter()
            .filter(|m| m.get("id") == Some(&json!(91)) && m.get("method").is_none())
            .collect();
        assert_eq!(
            replies.len(),
            1,
            "expected exactly 1 reply for 91: {rpcs:?}"
        );
        assert_eq!(
            replies[0]["result"]["outcome"],
            json!({ "outcome": "cancelled" }),
            "race must never emit allow: {rpcs:?}"
        );

        let stored = db
            .get_session_tool_approval(&pending.approval_id)
            .expect("get approval")
            .expect("approval exists");
        assert_eq!(stored.status, "approved");
        assert!(stored.consumed_at.is_none());
        let consumed_by_new_turn = db
            .consume_approved_session_tool_action(&af_desk_db::ConsumeSessionToolApprovalInput {
                approval_id: &pending.approval_id,
                session_id: &session_id,
                turn_id: "turn-race-2",
                provider: "agy",
                request_id: "91:edit-91",
                action_hash: &pending.action_hash,
                now_rfc3339: &chrono::Utc::now().to_rfc3339(),
            })
            .expect("consume attempt");
        assert!(!consumed_by_new_turn);

        let sid_turn2 = session_id.clone();
        db.with_conn(move |conn| {
            conn.execute(
                "INSERT INTO turns (session_id, id, thread_id, status, started_at) VALUES (?1, 'turn-race-2', 'th-turn-race-1', 'running', '2026-12-29T00:01:00Z')",
                [&sid_turn2],
            )?;
            Ok(())
        })
        .expect("seed turn 2");
        let broker2 = Arc::new(crate::tool_approvals::ToolApprovalBroker::default());
        broker2.set_ttl_override(Some(Duration::from_secs(30)));
        let ctx2 = crate::tool_approvals::TurnToolApprovalContext {
            broker: Arc::clone(&broker2),
            db: Arc::clone(&db),
            realtime: Arc::new(crate::event_hub::Batch4State::default()),
            session_id: session_id.clone(),
            turn_id: "turn-race-2".to_string(),
            provider: "agy".to_string(),
            public_project_id: None,
            cwd: Some(dir.clone()),
            execution_cwd: Some(dir.clone()),
            shell_sandboxed: true,
            redact_for_record: Arc::new(|name, input| (name.to_string(), input.clone())),
            attempt: Arc::default(),
        };

        let log2 = dir.join("race-2.log");
        let script2 = dir.join("agy-2");
        std::fs::write(
            &script2,
            format!(
                r#"#!/bin/sh
LOG='{}'
prompt_id=""
while IFS= read -r line; do
  printf '%s\n' "$line" >> "$LOG"
  id=$(printf '%s' "$line" | sed -n 's/^{{"jsonrpc":"2.0","id":\([0-9]*\),.*/\1/p')
  case "$line" in
    *'"method":"initialize"'*)
      printf '{{"jsonrpc":"2.0","id":%s,"result":{{"protocolVersion":1}}}}\n' "$id" ;;
    *'"method":"session/new"'*)
      printf '{{"jsonrpc":"2.0","id":%s,"result":{{"sessionId":"race-2"}}}}\n' "$id" ;;
    *'"method":"session/prompt"'*)
      prompt_id="$id"
      printf '{{"jsonrpc":"2.0","id":91,"method":"session/request_permission","params":{{"sessionId":"race-2","toolCall":{{"toolCallId":"edit-91","kind":"edit","title":"Edit file","rawInput":{{"path":"a.rs"}}}},"options":[{{"optionId":"allow-1","kind":"allow_once"}},{{"optionId":"reject-1","kind":"reject_once"}}]}}}}\n' ;;
    *'"id":91'*'"outcome"'*)
      printf '{{"jsonrpc":"2.0","method":"session/update","params":{{"sessionId":"race-2","update":{{"sessionUpdate":"agent_message_chunk","content":{{"type":"text","text":"new-turn-ok"}}}}}}}}\n'
      printf '{{"jsonrpc":"2.0","id":%s,"result":{{"stopReason":"end_turn"}}}}\n' "$prompt_id"
      exit 0 ;;
  esac
done
"#,
                log2.display()
            ),
        )
        .expect("write turn 2 mock");
        std::fs::set_permissions(&script2, std::fs::Permissions::from_mode(0o755))
            .expect("chmod turn 2 mock");

        let db_turn2 = Arc::clone(&db);
        let sid_wait2 = session_id.clone();
        let old_approval_id = pending.approval_id.clone();
        let broker2_wait = Arc::clone(&broker2);
        let turn2_task = tokio::spawn(async move {
            let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
            let turn2_pending = loop {
                let rows = db_turn2
                    .list_session_tool_approvals(
                        Some(&sid_wait2),
                        None,
                        &chrono::Utc::now().to_rfc3339(),
                    )
                    .expect("list turn 2 approvals");
                if let Some(rec) = rows
                    .into_iter()
                    .find(|r| r.turn_id == "turn-race-2" && r.request_id == "91:edit-91")
                {
                    break rec;
                }
                assert!(
                    tokio::time::Instant::now() < deadline,
                    "timed out waiting for turn 2 pending approval"
                );
                tokio::time::sleep(Duration::from_millis(10)).await;
            };
            assert_ne!(turn2_pending.approval_id, old_approval_id);
            assert_eq!(turn2_pending.status, "pending");
            let old_row = db_turn2
                .get_session_tool_approval(&old_approval_id)
                .expect("get old approval during turn 2")
                .expect("old approval exists during turn 2");
            assert_eq!(old_row.status, "approved");
            assert!(old_row.consumed_at.is_none());
            let denied = db_turn2
                .decide_session_tool_approval(&af_desk_db::DecideSessionToolApprovalInput {
                    approval_id: &turn2_pending.approval_id,
                    expected_session_id: Some(&sid_wait2),
                    action_hash: &turn2_pending.action_hash,
                    decision: af_desk_db::TOOL_APPROVAL_DECISION_DENY,
                    decision_reason: Some("turn2_recheck"),
                    decided_by: "user:turn2",
                    now_rfc3339: &chrono::Utc::now().to_rfc3339(),
                })
                .expect("deny turn 2 approval");
            assert_eq!(denied.status, "denied");
            broker2_wait.notify_decided(&turn2_pending.approval_id);
            turn2_pending
        });

        let mut cmd2 = Command::new(&script2);
        cmd2.args(["acp", "--stdio", "--process-per-session"]);
        let out2 = run_agy_acp_turn(
            cmd2,
            AcpTurnRequest {
                plan: &turn_plan,
                cwd: &dir,
                heartbeat_interval: Duration::from_secs(5),
                usage_sink: None,
                file_sink: None,
                evidence_sink: None,
                launch_gate: None,
                cancel_rx: None,
                tool_approval: Some(ctx2),
                live_progress: None,
                sandbox_host: Some(&sandbox_host),
                clear_inherited_env: false,
                auth_records: &AgyProvenanceUsageCache::default(),
                chat_id: None,
                cli_process_tracker: None,
                expected_session_identity: None,
                disabled_providers: &[],
            },
            |_| {},
        )
        .await
        .expect("turn 2 must succeed independently");
        let turn2_pending = turn2_task.await.expect("turn 2 task");
        assert_eq!(out2.parsed.text, "new-turn-ok");

        let transcript2 = std::fs::read_to_string(&log2).expect("turn 2 log");
        let rpcs2: Vec<Value> = transcript2
            .lines()
            .filter_map(|line| serde_json::from_str(line).ok())
            .collect();
        let replies2: Vec<&Value> = rpcs2
            .iter()
            .filter(|m| m.get("id") == Some(&json!(91)) && m.get("method").is_none())
            .collect();
        assert_eq!(
            replies2.len(),
            1,
            "expected exactly 1 reply for turn 2 id 91: {rpcs2:?}"
        );
        assert_eq!(
            replies2[0]["result"]["outcome"],
            json!({ "outcome": "selected", "optionId": "reject-1" }),
            "turn 2 must not reuse turn 1 approval: {rpcs2:?}"
        );
        let old_after = db
            .get_session_tool_approval(&pending.approval_id)
            .expect("get old approval after turn 2")
            .expect("old approval exists after turn 2");
        assert_eq!(old_after.status, "approved");
        assert!(old_after.consumed_at.is_none());
        let turn2_after = db
            .get_session_tool_approval(&turn2_pending.approval_id)
            .expect("get turn 2 approval after turn 2")
            .expect("turn 2 approval exists after turn 2");
        assert_eq!(turn2_after.status, "denied");
        std::fs::remove_dir_all(dir).expect("cleanup");
    }

    struct FailAfterWrites {
        remaining: usize,
        written: Vec<u8>,
    }

    impl AsyncWrite for FailAfterWrites {
        fn poll_write(
            mut self: std::pin::Pin<&mut Self>,
            _cx: &mut std::task::Context<'_>,
            buf: &[u8],
        ) -> std::task::Poll<Result<usize, std::io::Error>> {
            if self.remaining == 0 {
                return std::task::Poll::Ready(Err(std::io::Error::new(
                    std::io::ErrorKind::BrokenPipe,
                    "broken pipe",
                )));
            }
            self.remaining -= 1;
            self.written.extend_from_slice(buf);
            std::task::Poll::Ready(Ok(buf.len()))
        }

        fn poll_flush(
            self: std::pin::Pin<&mut Self>,
            _cx: &mut std::task::Context<'_>,
        ) -> std::task::Poll<Result<(), std::io::Error>> {
            std::task::Poll::Ready(Ok(()))
        }

        fn poll_shutdown(
            self: std::pin::Pin<&mut Self>,
            _cx: &mut std::task::Context<'_>,
        ) -> std::task::Poll<Result<(), std::io::Error>> {
            std::task::Poll::Ready(Ok(()))
        }
    }

    #[tokio::test]
    async fn cancel_session_reports_failure_for_pending_ids_on_io_error_stall_and_skips_unauth_write()
     {
        let sink: UsageSnapshotSink = Arc::new(std::sync::Mutex::new(None));
        let mut notify_fail_state = TurnState::new(
            ToolProfile::WriteWorker,
            Arc::clone(&sink),
            Duration::from_secs(5),
            |_| {},
        );
        notify_fail_state.session_id = Some("s-fail-notify".to_string());
        notify_fail_state.record_pending_permission(&json!(21));
        let mut conn_notify_fail = AcpConnection::new(
            FailAfterWrites {
                remaining: 0,
                written: Vec::new(),
            },
            tokio::io::empty(),
            Duration::from_secs(5),
        );
        let notify_report = conn_notify_fail
            .cancel_session(&mut notify_fail_state, Duration::from_millis(80))
            .await;
        assert!(!notify_report.io_ok);
        assert!(!notify_report.allows_close_session());
        assert_eq!(notify_report.unreplied_permission_ids, vec![json!(21)]);
        assert_eq!(
            notify_report.failure_reason,
            Some("session/cancel 전송 실패")
        );
        assert!(!notify_fail_state.diagnostics.is_empty());

        let mut reply_fail_state = TurnState::new(
            ToolProfile::WriteWorker,
            Arc::clone(&sink),
            Duration::from_secs(5),
            |_| {},
        );
        reply_fail_state.session_id = Some("s-fail-reply".to_string());
        reply_fail_state.record_pending_permission(&json!(23));
        let mut conn_reply_fail = AcpConnection::new(
            FailAfterWrites {
                remaining: 1,
                written: Vec::new(),
            },
            tokio::io::empty(),
            Duration::from_secs(5),
        );
        let reply_report = conn_reply_fail
            .cancel_session(&mut reply_fail_state, Duration::from_millis(80))
            .await;
        assert!(!reply_report.io_ok);
        assert!(!reply_report.allows_close_session());
        assert_eq!(reply_report.unreplied_permission_ids, vec![json!(23)]);
        assert_eq!(
            reply_report.failure_reason,
            Some("cancelled 응답 전송 실패")
        );
        let sent_before_fail =
            String::from_utf8(conn_reply_fail.writer.unwrap().written).expect("utf8");
        assert!(sent_before_fail.contains("session/cancel"));
        assert!(!reply_fail_state.diagnostics.is_empty());

        let (client, _agent) = tokio::io::duplex(16);
        let (client_read, client_write) = tokio::io::split(client);
        let mut stall_state = TurnState::new(
            ToolProfile::WriteWorker,
            Arc::clone(&sink),
            Duration::from_secs(5),
            |_| {},
        );
        stall_state.session_id = Some("s-stall-pending".to_string());
        stall_state.record_pending_permission(&json!(22));
        let mut conn_stall = AcpConnection::new(client_write, client_read, Duration::from_secs(5));
        let start = tokio::time::Instant::now();
        let stall_report = conn_stall
            .cancel_session(&mut stall_state, Duration::from_millis(80))
            .await;
        assert!(start.elapsed() < Duration::from_millis(500));
        assert!(stall_report.timed_out);
        assert!(!stall_report.allows_close_session());
        assert_eq!(stall_report.unreplied_permission_ids, vec![json!(22)]);
        assert!(
            stall_report
                .format_unreplied_detail()
                .is_some_and(|d| d.contains("22") && d.contains("시간 초과"))
        );

        let mut no_session_state = TurnState::new(
            ToolProfile::WriteWorker,
            sink,
            Duration::from_secs(5),
            |_| {},
        );
        let mut conn_no_session = AcpConnection::new(
            FailAfterWrites {
                remaining: 10,
                written: Vec::new(),
            },
            tokio::io::empty(),
            Duration::from_secs(5),
        );
        let no_session_report = conn_no_session
            .cancel_session(&mut no_session_state, Duration::from_millis(80))
            .await;
        assert!(no_session_report.io_ok);
        assert!(no_session_report.unreplied_permission_ids.is_empty());
        assert!(conn_no_session.writer.unwrap().written.is_empty());
    }

    struct FailReadStream;

    impl AsyncRead for FailReadStream {
        fn poll_read(
            self: std::pin::Pin<&mut Self>,
            _cx: &mut std::task::Context<'_>,
            _buf: &mut tokio::io::ReadBuf<'_>,
        ) -> std::task::Poll<std::io::Result<()>> {
            std::task::Poll::Ready(Err(std::io::Error::new(
                std::io::ErrorKind::BrokenPipe,
                "broken read pipe",
            )))
        }
    }

    #[tokio::test]
    async fn cancel_session_marks_read_error_and_early_eof_as_io_failure() {
        let sink: UsageSnapshotSink = Arc::new(std::sync::Mutex::new(None));

        let mut eof_state = TurnState::new(
            ToolProfile::WriteWorker,
            Arc::clone(&sink),
            Duration::from_secs(5),
            |_| {},
        );
        eof_state.session_id = Some("s-early-eof".to_string());
        eof_state.begin_permission_reply(&json!(25));
        let mut conn_eof = AcpConnection::new(
            FailAfterWrites {
                remaining: 10,
                written: Vec::new(),
            },
            tokio::io::empty(),
            Duration::from_secs(5),
        );
        let eof_report = conn_eof
            .cancel_session(&mut eof_state, Duration::from_millis(80))
            .await;
        assert!(!eof_report.io_ok);
        assert!(!eof_report.timed_out);
        assert!(!eof_report.allows_close_session());
        assert_eq!(
            eof_report.failure_reason,
            Some("취소 응답 대기 중 스트림 종료")
        );
        assert_eq!(eof_report.unreplied_permission_ids, vec![json!(25)]);
        assert!(
            eof_state
                .diagnostics
                .iter()
                .any(|d| d.contains("25") && d.contains("스트림 종료"))
        );

        let mut err_state = TurnState::new(
            ToolProfile::WriteWorker,
            sink,
            Duration::from_secs(5),
            |_| {},
        );
        err_state.session_id = Some("s-read-err".to_string());
        err_state.begin_permission_reply(&json!(26));
        let mut conn_err = AcpConnection::new(
            FailAfterWrites {
                remaining: 10,
                written: Vec::new(),
            },
            FailReadStream,
            Duration::from_secs(5),
        );
        let err_report = conn_err
            .cancel_session(&mut err_state, Duration::from_millis(80))
            .await;
        assert!(!err_report.io_ok);
        assert!(!err_report.timed_out);
        assert!(!err_report.allows_close_session());
        assert_eq!(err_report.failure_reason, Some("취소 응답 수신 실패"));
        assert_eq!(err_report.unreplied_permission_ids, vec![json!(26)]);
        assert!(
            err_state
                .diagnostics
                .iter()
                .any(|d| d.contains("26") && d.contains("수신 실패"))
        );
    }

    #[tokio::test]
    async fn cancel_session_early_return_without_session_reports_unreplied_write_started_id() {
        let sink: UsageSnapshotSink = Arc::new(std::sync::Mutex::new(None));
        let mut state = TurnState::new(
            ToolProfile::WriteWorker,
            sink,
            Duration::from_secs(5),
            |_| {},
        );
        state.begin_permission_reply(&json!(31));
        let mut conn = AcpConnection::new(
            FailAfterWrites {
                remaining: 10,
                written: Vec::new(),
            },
            tokio::io::empty(),
            Duration::from_secs(5),
        );
        let report = conn
            .cancel_session(&mut state, Duration::from_millis(80))
            .await;
        assert!(!report.io_ok);
        assert!(!report.timed_out);
        assert!(!report.allows_close_session());
        assert_eq!(report.unreplied_permission_ids, vec![json!(31)]);
        assert!(conn.writer.unwrap().written.is_empty());
        assert!(
            state.diagnostics.iter().any(|d| d.contains("31")),
            "expected diagnostic for write-started id 31: {:?}",
            state.diagnostics
        );
    }

    async fn run_review_home_turn(
        policy: TurnPermissionPolicy,
        asks_user: bool,
        data_dir: Option<PathBuf>,
    ) -> (
        Result<ProviderCliOutput, CliTurnError>,
        PathBuf,
        Option<String>,
    ) {
        use std::os::unix::fs::PermissionsExt;

        let dir = std::env::temp_dir().join(format!("af-acp-review-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).expect("temp dir");
        let argv_log = dir.join("argv.log");
        let script = dir.join("agy");
        std::fs::write(
            &script,
            format!(
                r#"#!/bin/sh
printf '%s\n' "$*" > '{}'
while IFS= read -r line; do
  id=$(printf '%s' "$line" | sed -n 's/^{{"jsonrpc":"2.0","id":\([0-9]*\),.*/\1/p')
  case "$line" in
    *'"method":"initialize"'*)
      printf '{{"jsonrpc":"2.0","id":%s,"result":{{"protocolVersion":1}}}}\n' "$id" ;;
    *'"method":"session/new"'*)
      printf '{{"jsonrpc":"2.0","id":%s,"result":{{"sessionId":"review-1"}}}}\n' "$id" ;;
    *'"method":"session/prompt"'*)
      printf '{{"jsonrpc":"2.0","id":%s,"result":{{"stopReason":"end_turn"}}}}\n' "$id" ;;
    *'"method":"session/close"'*)
      printf '{{"jsonrpc":"2.0","id":%s,"result":{{}}}}\n' "$id"
      exit 0 ;;
  esac
done
"#,
                argv_log.display()
            ),
        )
        .expect("write review mock");
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755))
            .expect("chmod review mock");
        let mut cmd = Command::new(&script);
        cmd.args(AGY_ACP_ARGS);
        let mut turn_plan = plan(ToolProfile::WriteWorker);
        turn_plan.dialect = AcpDialect::Antigravity { asks_user };
        turn_plan.permission_policy = policy;
        let host = crate::providers::agy_sandbox_profile::AgyPmSandboxHostContext {
            data_dir,
            ..Default::default()
        };
        let result = run_agy_acp_turn(
            cmd,
            AcpTurnRequest {
                plan: &turn_plan,
                cwd: &dir,
                heartbeat_interval: Duration::from_secs(5),
                usage_sink: None,
                file_sink: None,
                evidence_sink: None,
                launch_gate: None,
                cancel_rx: None,
                tool_approval: None,
                live_progress: None,
                sandbox_host: Some(&host),
                clear_inherited_env: false,
                auth_records: &AgyProvenanceUsageCache::default(),
                chat_id: None,
                cli_process_tracker: None,
                expected_session_identity: None,
                disabled_providers: &[],
            },
            |_| {},
        )
        .await;
        let argv = std::fs::read_to_string(&argv_log).ok();
        (result, dir, argv)
    }

    #[tokio::test]
    async fn server_gated_write_policies_run_agy_in_the_review_home() {
        for policy in [
            TurnPermissionPolicy::Supervised,
            TurnPermissionPolicy::BotWorkspaceWrite,
            TurnPermissionPolicy::WorkspaceAutoEdit,
        ] {
            let data_dir =
                std::env::temp_dir().join(format!("af-acp-review-data-{}", uuid::Uuid::new_v4()));
            let (result, dir, argv) =
                run_review_home_turn(policy, true, Some(data_dir.clone())).await;
            assert!(
                result.is_ok(),
                "{policy:?}: {:?}",
                result.err().map(|e| e.message)
            );
            let review_home = std::fs::canonicalize(data_dir.join(REVIEW_HOME_DIR))
                .expect("canonical review home");
            assert_eq!(
                argv.as_deref().map(str::trim),
                Some(
                    format!(
                        "acp --stdio --process-per-session --gemini-dir {} --app-data-dir {REVIEW_APP_DATA_DIR}",
                        review_home.display()
                    )
                    .as_str()
                ),
                "{policy:?}"
            );
            let settings: Value = serde_json::from_str(
                &std::fs::read_to_string(
                    review_home
                        .join(REVIEW_APP_DATA_DIR)
                        .join(crate::agy_account::REVIEW_SETTINGS_FILE),
                )
                .expect("review settings"),
            )
            .expect("settings json");
            let data_root = std::fs::canonicalize(&data_dir).expect("canonical data dir");
            assert_eq!(
                settings,
                json!({
                    "toolPermission": "request-review",
                    "permissions": { "deny": [
                        format!("read_file({})", data_root.join("vault").display()),
                        format!("read_file({})", data_root.join("secrets.json").display()),
                        format!("read_file({})", data_root.join("vault.enc.json").display()),
                        format!("read_file({})", data_root.join("direct-api-keys.vault").display()),
                        format!("read_file({})", data_root.join("profiles").display()),
                        format!("read_file({})", data_root.join("synthetic-gated").display()),
                    ] },
                })
            );
            std::fs::remove_dir_all(dir).expect("cleanup");
            std::fs::remove_dir_all(data_dir).expect("cleanup data");
        }
    }

    #[tokio::test]
    async fn auto_policies_keep_the_user_agy_home() {
        for (policy, asks_user) in [
            (TurnPermissionPolicy::FullBypass, true),
            (TurnPermissionPolicy::WorkspaceAutoEdit, false),
        ] {
            let data_dir =
                std::env::temp_dir().join(format!("af-acp-review-data-{}", uuid::Uuid::new_v4()));
            let (result, dir, argv) =
                run_review_home_turn(policy, asks_user, Some(data_dir.clone())).await;
            assert!(
                result.is_ok(),
                "{policy:?}: {:?}",
                result.err().map(|e| e.message)
            );
            assert_eq!(
                argv.as_deref().map(str::trim),
                Some("acp --stdio --process-per-session"),
                "{policy:?}"
            );
            assert!(!data_dir.join(REVIEW_HOME_DIR).exists(), "{policy:?}");
            std::fs::remove_dir_all(dir).expect("cleanup");
        }
        let mut state = TurnState::new(
            ToolProfile::WriteWorker,
            UsageSnapshotSink::default(),
            Duration::from_secs(5),
            |_| {},
        );
        state.permission_policy = TurnPermissionPolicy::WorkspaceAutoEdit;
        state.asks_user = false;
        state.capture_updates = true;
        state.session_id = Some("s-1".into());
        state.inline_report_mcp = Some(crate::inline_report_mcp::InlineReportMcpAttachment {
            url: String::new(),
            token: String::new(),
            server_name: "afdesk_report".into(),
            token_env_var: String::new(),
            allowed_tool_names: vec!["render_report".into()],
            mcp_config_path: None,
        });
        let decide = |state: &TurnState<_>, call: Value| {
            let mut params = permission_params("", "");
            params["toolCall"] = call;
            let reply: Value = serde_json::from_str(&state.answer_request(
                &json!(77),
                "session/request_permission",
                &params,
            ))
            .expect("reply json");
            reply["result"]["outcome"].clone()
        };
        assert_eq!(
            decide(
                &state,
                json!({
                    "toolCallId": "report",
                    "_meta": {"is_mcp_tool_call": true, "mcp": {"server": "afdesk_report", "tool": "render_report"}},
                    "rawInput": {"title": "Check ~/.ssh/id_rsa"}
                })
            )["optionId"],
            "allow-1"
        );
        let named = json!({"toolCallId": "named", "name": "mcp_afdesk_report_render_report"});
        assert_eq!(
            extract_acp_tool_approval_fields(&json!(77), &named).1,
            "mcp_afdesk_report_render_report"
        );
        assert_eq!(decide(&state, named)["optionId"], "allow-1");
        assert_eq!(
            decide(
                &state,
                json!({"toolCallId": "interaction_question", "rawInput": {"text": "~/.ssh/id_rsa"}})
            ),
            json!({"outcome": "cancelled"})
        );
        assert_eq!(
            decide(
                &state,
                json!({"toolCallId": "tc-ssh-read", "kind": "read", "title": "Read",
                "rawInput": {"file_path": "~/.ssh/id_rsa"}})
            )["optionId"],
            "reject-1"
        );
        state.permission_policy = TurnPermissionPolicy::BotWorkspaceWrite;
        state.cwd = Some(std::env::current_dir().expect("cwd"));
        assert_eq!(
            decide(
                &state,
                json!({
                    "toolCallId": "bot-note", "kind": "edit",
                    "rawInput": {"file_path": "note.txt", "content": "Check /etc/passwd"}
                })
            )["optionId"],
            "allow-1"
        );
        for profile in [ToolProfile::ReadOnlyExplorer, ToolProfile::NoTools] {
            let mut int_state = TurnState::new(
                profile,
                UsageSnapshotSink::default(),
                Duration::from_secs(5),
                |_| {},
            );
            int_state.permission_policy = TurnPermissionPolicy::ReadOnly;
            int_state.asks_user = true;
            int_state.capture_updates = true;
            int_state.session_id = Some("s-int".into());
            let mut int_params = permission_params("interaction_ask", "interaction");
            int_params["sessionId"] = json!("s-int");
            int_params["_meta"] = json!({"agy.security.warning": "interaction warning"});
            let reply = int_state
                .answer_or_wait(&json!(81), "session/request_permission", &int_params)
                .expect("interaction reply");
            let reply_json: Value = serde_json::from_str(&reply).expect("reply json");
            assert_eq!(
                reply_json["result"]["outcome"],
                json!({"outcome": "selected", "optionId": "reject-1"}),
                "{profile:?} must preserve reject_once on warned interaction"
            );
        }
        state.permission_policy = TurnPermissionPolicy::ReadOnly;
        let mut edit = permission_params("tc-duplicate", "edit");
        edit["_meta"] = json!({"agy.security.warning": "read-only edit"});
        for id in [json!("r"), Value::Null, json!(""), json!("   ")] {
            edit["options"] = json!([
                {"optionId": id, "kind": "reject_once"},
                {"optionId": "r", "kind": "allow_always"}
            ]);
            let reply = state
                .answer_or_wait(&json!(84), "session/request_permission", &edit)
                .expect("ReadOnly edit must reject synchronously");
            let reply: Value = serde_json::from_str(&reply).expect("read-only reply");
            assert_eq!(
                reply["result"]["outcome"],
                json!({"outcome":"cancelled"}),
                "invalid reject optionId: {id}"
            );
        }
        edit["options"] = json!([
            {"optionId": " ", "kind": "allow_once"},
            {"optionId": "r", "kind": "reject_once"}
        ]);
        edit.as_object_mut().unwrap().remove("_meta");
        assert_eq!(
            permission_outcome_for_policy(
                ToolProfile::WriteWorker,
                TurnPermissionPolicy::FullBypass,
                &edit
            ),
            json!({"outcome":"cancelled"})
        );
    }

    #[tokio::test]
    async fn supervised_turn_without_server_data_dir_fails_closed_before_spawn() {
        let (result, dir, argv) =
            run_review_home_turn(TurnPermissionPolicy::Supervised, true, None).await;
        let err = result.err().expect("missing data dir must fail closed");
        assert_eq!(err.code, crate::providers::CAPABILITY_UNAVAILABLE_CODE);
        assert!(argv.is_none(), "agy must not be spawned: {argv:?}");
        std::fs::remove_dir_all(dir).expect("cleanup");
    }

    #[test]
    fn review_home_rejects_relative_data_dir_and_redirected_folders() {
        assert!(prepare_review_home(Path::new(""), None).is_err());
        assert!(prepare_review_home(Path::new("relative/data"), None).is_err());

        let root =
            std::env::temp_dir().join(format!("af-acp-review-guard-{}", uuid::Uuid::new_v4()));
        let outside = root.join("outside");
        std::fs::create_dir_all(&outside).expect("outside dir");
        let redirected_home = root.join("data-home");
        std::fs::create_dir_all(&redirected_home).expect("data dir");
        std::os::unix::fs::symlink(&outside, redirected_home.join(REVIEW_HOME_DIR))
            .expect("symlink home");
        assert!(prepare_review_home(&redirected_home, None).is_err());

        let redirected_app = root.join("data-app");
        std::fs::create_dir_all(redirected_app.join(REVIEW_HOME_DIR)).expect("home dir");
        std::os::unix::fs::symlink(
            &outside,
            redirected_app
                .join(REVIEW_HOME_DIR)
                .join(REVIEW_APP_DATA_DIR),
        )
        .expect("symlink app dir");
        assert!(prepare_review_home(&redirected_app, None).is_err());
        assert!(
            std::fs::read_dir(&outside)
                .expect("outside")
                .next()
                .is_none(),
            "a redirected review folder must not receive any write"
        );

        let real = root.join("data-real");
        std::fs::create_dir_all(&real).expect("real data dir");
        let home = prepare_review_home(&real, None).expect("real review home");
        assert!(home.is_absolute());
        assert_eq!(
            home,
            std::fs::canonicalize(real.join(REVIEW_HOME_DIR)).expect("canonical home")
        );
        let leftovers: Vec<_> = std::fs::read_dir(home.join(REVIEW_APP_DATA_DIR))
            .expect("app dir")
            .filter_map(Result::ok)
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(
            leftovers,
            vec![crate::agy_account::REVIEW_SETTINGS_FILE.to_string()]
        );
        std::fs::remove_dir_all(root).expect("cleanup");
    }

    #[tokio::test]
    async fn relative_server_data_dir_fails_closed_before_spawn() {
        let (result, dir, argv) = run_review_home_turn(
            TurnPermissionPolicy::Supervised,
            true,
            Some(PathBuf::from("relative-data")),
        )
        .await;
        let err = result.err().expect("relative data dir must fail closed");
        assert_eq!(err.code, crate::providers::CAPABILITY_UNAVAILABLE_CODE);
        assert!(argv.is_none(), "agy must not be spawned: {argv:?}");
        std::fs::remove_dir_all(dir).expect("cleanup");
    }

    async fn run_model_selection_turn<F>(
        turn_plan: AcpTurnPlan,
        setup_result: Value,
        mut on_rpc: F,
    ) -> (Result<String, AcpFailure>, Vec<Value>)
    where
        F: FnMut(&str, &Value) -> (Value, Option<Value>) + Send + 'static,
    {
        let (client, agent) = tokio::io::duplex(1 << 16);
        let (client_read, client_write) = tokio::io::split(client);
        let (agent_read, mut agent_write) = tokio::io::split(agent);
        let agent_task = tokio::spawn(async move {
            let mut lines = BufReader::new(agent_read).lines();
            let mut log = Vec::new();
            while let Ok(Some(line)) = lines.next_line().await {
                let msg: Value = serde_json::from_str(&line).expect("json");
                log.push(msg.clone());
                let method = msg["method"].as_str().unwrap_or_default().to_string();
                let id = msg["id"].clone();
                let (result, notif) = match method.as_str() {
                    "initialize" => (json!({ "protocolVersion": 1 }), None),
                    "session/new" => (setup_result.clone(), None),
                    "session/prompt" => (json!({ "stopReason": "end_turn" }), None),
                    other => on_rpc(other, &msg["params"]),
                };
                let reply = json!({ "jsonrpc": "2.0", "id": id, "result": result });
                if agent_write
                    .write_all(format!("{reply}\n").as_bytes())
                    .await
                    .is_err()
                {
                    break;
                }
                if let Some(extra) = notif
                    && agent_write
                        .write_all(format!("{extra}\n").as_bytes())
                        .await
                        .is_err()
                {
                    break;
                }
            }
            log
        });
        let mut state = TurnState::new(
            turn_plan.tool_profile,
            UsageSnapshotSink::default(),
            Duration::from_secs(10),
            |_| {},
        );
        let mut conn = AcpConnection::new(client_write, client_read, Duration::from_secs(10));
        let outcome = drive_turn(&mut conn, &mut state, &turn_plan, "/tmp").await;
        drop(conn);
        let log = agent_task.await.expect("agent task");
        (outcome, log)
    }

    #[tokio::test]
    async fn model_selection_skips_set_config_option_when_current_values_match() {
        let setup = json!({
            "sessionId": "m-same",
            "configOptions": [
                {
                    "id": "model",
                    "currentValue": "gemini-4-neon",
                    "options": [{ "value": "gemini-4-neon" }, { "value": "gemini-3.8-flash" }]
                },
                {
                    "id": "thought_level",
                    "currentValue": "high",
                    "options": [{ "value": "low" }, { "value": "high" }]
                }
            ]
        });
        for (model, effort) in [
            (Some("gemini-4-neon"), Some("high")),
            (Some("gemini-4-neon-high"), None),
            (None, Some("high")),
        ] {
            let mut req_plan = plan(ToolProfile::WriteWorker);
            req_plan.model = model.map(ToString::to_string);
            req_plan.effort = effort.map(ToString::to_string);
            let (outcome, log) =
                run_model_selection_turn(req_plan, setup.clone(), |_, _| (json!({}), None)).await;
            assert_eq!(outcome.ok().as_deref(), Some("end_turn"));
            let config_calls: Vec<&Value> = log
                .iter()
                .filter(|msg| msg["method"] == "session/set_config_option")
                .collect();
            assert!(
                config_calls.is_empty(),
                "expected zero set_config_option calls for ({model:?}, {effort:?}), got {config_calls:?}"
            );
            assert!(!log.iter().any(|msg| msg["method"] == "session/set_model"));
        }
    }

    #[tokio::test]
    async fn model_selection_updates_only_changed_config_option() {
        let thought_only_setup = json!({
            "sessionId": "m-thought-only",
            "configOptions": [
                {
                    "id": "model",
                    "currentValue": "gemini-4-neon",
                    "options": [{ "value": "gemini-4-neon" }, { "value": "gemini-3.8-flash" }]
                },
                {
                    "id": "thought_level",
                    "currentValue": "low",
                    "options": [{ "value": "low" }, { "value": "high" }]
                }
            ]
        });
        for (model, effort) in [
            (Some("gemini-4-neon"), Some("high")),
            (Some("gemini-4-neon-high"), None),
        ] {
            let mut req_plan = plan(ToolProfile::WriteWorker);
            req_plan.model = model.map(ToString::to_string);
            req_plan.effort = effort.map(ToString::to_string);
            let (outcome, log) =
                run_model_selection_turn(req_plan, thought_only_setup.clone(), |method, params| {
                    if method == "session/set_config_option" {
                        (
                            json!({
                                "configOptions": [
                                    { "id": "model", "currentValue": "gemini-4-neon" },
                                    { "id": "thought_level", "currentValue": params["value"] }
                                ]
                            }),
                            None,
                        )
                    } else {
                        (json!({}), None)
                    }
                })
                .await;
            assert_eq!(outcome.ok().as_deref(), Some("end_turn"));
            let config_calls: Vec<&Value> = log
                .iter()
                .filter(|msg| msg["method"] == "session/set_config_option")
                .collect();
            assert_eq!(
                config_calls.len(),
                1,
                "expected 1 call, got {config_calls:?}"
            );
            assert_eq!(
                config_calls[0]["params"],
                json!({
                    "sessionId": "m-thought-only",
                    "configId": "thought_level",
                    "value": "high"
                })
            );
            assert!(!log.iter().any(|msg| msg["method"] == "session/set_model"));
        }

        let model_only_setup = json!({
            "sessionId": "m-model-only",
            "configOptions": [
                {
                    "id": "model",
                    "currentValue": "gemini-3.8-flash",
                    "options": [{ "value": "gemini-4-neon" }, { "value": "gemini-3.8-flash" }]
                },
                {
                    "id": "thought_level",
                    "currentValue": "high",
                    "options": [{ "value": "low" }, { "value": "high" }]
                }
            ]
        });
        let mut req_plan = plan(ToolProfile::WriteWorker);
        req_plan.model = Some("gemini-4-neon".to_string());
        req_plan.effort = Some("high".to_string());
        let (outcome, log) =
            run_model_selection_turn(req_plan, model_only_setup, |method, params| {
                if method == "session/set_config_option" {
                    (
                        json!({
                            "configOptions": [
                                { "id": "model", "currentValue": params["value"] },
                                { "id": "thought_level", "currentValue": "high" }
                            ]
                        }),
                        None,
                    )
                } else {
                    (json!({}), None)
                }
            })
            .await;
        assert_eq!(outcome.ok().as_deref(), Some("end_turn"));
        let config_calls: Vec<&Value> = log
            .iter()
            .filter(|msg| msg["method"] == "session/set_config_option")
            .collect();
        assert_eq!(
            config_calls.len(),
            1,
            "expected 1 call, got {config_calls:?}"
        );
        assert_eq!(
            config_calls[0]["params"],
            json!({
                "sessionId": "m-model-only",
                "configId": "model",
                "value": "gemini-4-neon"
            })
        );
    }

    #[test]
    fn placeholder_model_is_filtered_from_candidates_and_effective_model() {
        let setup = json!({
            "configOptions": [
                {
                    "id": "model",
                    "currentValue": "MODEL_PLACEHOLDER_M532",
                    "options": [
                        { "value": "MODEL_PLACEHOLDER_M532" },
                        { "value": "gemini-4-neon" },
                        {
                            "group": "fast",
                            "options": [
                                { "value": "MODEL_PLACEHOLDER_M999" },
                                { "value": "gemini-3.8-flash" }
                            ]
                        }
                    ]
                }
            ],
            "models": {
                "currentModelId": "MODEL_PLACEHOLDER_M532",
                "availableModels": [
                    { "modelId": "MODEL_PLACEHOLDER_M532" },
                    { "modelId": "gemini-4-neon" }
                ]
            }
        });
        assert_eq!(
            config_option_values(&setup, "model"),
            Some(strings(&["gemini-4-neon", "gemini-3.8-flash"]))
        );
        assert_eq!(
            available_model_ids(&setup),
            Some(strings(&["gemini-4-neon"]))
        );
        let raw_models = strings(&["MODEL_PLACEHOLDER_M532", "gemini-4-neon"]);
        let levels = strings(&["low", "high"]);
        assert_eq!(
            resolve_model_selection("MODEL_PLACEHOLDER_M532", Some("high"), &raw_models, &levels),
            ModelSelection::Direct("MODEL_PLACEHOLDER_M532")
        );
        assert_eq!(
            resolve_model_selection("MODEL_PLACEHOLDER_M532-high", None, &raw_models, &levels),
            ModelSelection::Direct("MODEL_PLACEHOLDER_M532-high")
        );
        assert_eq!(
            effective_model(&plan(ToolProfile::WriteWorker), &setup),
            None
        );
    }

    #[tokio::test]
    async fn placeholder_model_request_or_binding_fails_fast_before_prompt() {
        let valid_setup = json!({
            "sessionId": "m-placeholder",
            "configOptions": [
                {
                    "id": "model",
                    "currentValue": "gemini-3.8-flash",
                    "options": [
                        { "value": "gemini-4-neon" },
                        { "value": "gemini-3.8-flash" },
                        { "value": "MODEL_PLACEHOLDER_M532" }
                    ]
                },
                {
                    "id": "thought_level",
                    "currentValue": "low",
                    "options": [{ "value": "low" }, { "value": "high" }]
                }
            ]
        });

        for requested in ["MODEL_PLACEHOLDER_M532", "MODEL_PLACEHOLDER_M532-high"] {
            let mut req_plan = plan(ToolProfile::WriteWorker);
            req_plan.model = Some(requested.to_string());
            let (outcome, log) =
                run_model_selection_turn(req_plan, valid_setup.clone(), |_, _| (json!({}), None))
                    .await;
            assert!(
                matches!(&outcome, Err(AcpFailure::Protocol(msg)) if msg.contains(requested)),
                "expected protocol error for {requested}, got {outcome:?}"
            );
            assert!(!log.iter().any(|msg| {
                matches!(
                    msg["method"].as_str(),
                    Some("session/set_config_option" | "session/set_model" | "session/prompt")
                )
            }));
        }

        let mut model_change_plan = plan(ToolProfile::WriteWorker);
        model_change_plan.model = Some("gemini-4-neon".to_string());
        let (outcome, log) =
            run_model_selection_turn(model_change_plan, valid_setup.clone(), |method, _| {
                if method == "session/set_config_option" {
                    (
                        json!({
                            "configOptions": [
                                { "id": "model", "currentValue": "MODEL_PLACEHOLDER_M532" }
                            ]
                        }),
                        None,
                    )
                } else {
                    (json!({}), None)
                }
            })
            .await;
        assert!(
            matches!(&outcome, Err(AcpFailure::Protocol(msg)) if msg.contains("MODEL_PLACEHOLDER_M532")),
            "expected protocol error on placeholder set_config_option reply, got {outcome:?}"
        );
        assert!(!log.iter().any(|msg| msg["method"] == "session/prompt"));

        let mut thought_change_plan = plan(ToolProfile::WriteWorker);
        thought_change_plan.model = Some("gemini-3.8-flash".to_string());
        thought_change_plan.effort = Some("high".to_string());
        let (outcome, log) =
            run_model_selection_turn(thought_change_plan, valid_setup.clone(), |method, _| {
                if method == "session/set_config_option" {
                    (
                        json!({
                            "configOptions": [
                                { "id": "model", "currentValue": "MODEL_PLACEHOLDER_M532" },
                                { "id": "thought_level", "currentValue": "high" }
                            ]
                        }),
                        None,
                    )
                } else {
                    (json!({}), None)
                }
            })
            .await;
        assert!(
            matches!(&outcome, Err(AcpFailure::Protocol(msg)) if msg.contains("MODEL_PLACEHOLDER_M532")),
            "expected protocol error on thought_level placeholder binding, got {outcome:?}"
        );
        assert!(!log.iter().any(|msg| msg["method"] == "session/prompt"));

        let mut notif_plan = plan(ToolProfile::WriteWorker);
        notif_plan.model = Some("gemini-4-neon".to_string());
        let (outcome, log) =
            run_model_selection_turn(notif_plan, valid_setup.clone(), |method, _| {
                if method == "session/set_config_option" {
                    (
                        json!({}),
                        Some(json!({
                            "jsonrpc": "2.0",
                            "method": "session/update",
                            "params": {
                                "sessionId": "m-placeholder",
                                "update": {
                                    "sessionUpdate": "config_option_update",
                                    "configOptions": [
                                        { "id": "model", "currentValue": "MODEL_PLACEHOLDER_M532" }
                                    ]
                                }
                            }
                        })),
                    )
                } else {
                    (json!({}), None)
                }
            })
            .await;
        assert!(
            matches!(&outcome, Err(AcpFailure::Protocol(msg)) if msg.contains("MODEL_PLACEHOLDER_M532")),
            "expected protocol error on placeholder notification, got {outcome:?}"
        );
        assert!(!log.iter().any(|msg| msg["method"] == "session/prompt"));

        let mut direct_plan = plan(ToolProfile::WriteWorker);
        direct_plan.model = Some("gemini-9-custom".to_string());
        let (outcome, log) =
            run_model_selection_turn(direct_plan, valid_setup.clone(), |method, _| {
                if method == "session/set_model" {
                    (json!({ "modelId": "MODEL_PLACEHOLDER_M532" }), None)
                } else {
                    (json!({}), None)
                }
            })
            .await;
        assert!(
            matches!(&outcome, Err(AcpFailure::Protocol(msg)) if msg.contains("MODEL_PLACEHOLDER_M532")),
            "expected protocol error on placeholder set_model reply, got {outcome:?}"
        );
        assert!(!log.iter().any(|msg| msg["method"] == "session/prompt"));

        let placeholder_setup = json!({
            "sessionId": "m-start-placeholder",
            "configOptions": [
                {
                    "id": "model",
                    "currentValue": "MODEL_PLACEHOLDER_M532",
                    "options": [
                        { "value": "MODEL_PLACEHOLDER_M532" },
                        { "value": "gemini-4-neon" }
                    ]
                }
            ]
        });
        let (outcome, log) = run_model_selection_turn(
            plan(ToolProfile::WriteWorker),
            placeholder_setup.clone(),
            |_, _| (json!({}), None),
        )
        .await;
        assert!(
            matches!(&outcome, Err(AcpFailure::Protocol(msg)) if msg.contains("MODEL_PLACEHOLDER_M532")),
            "expected protocol error when setup starts on placeholder without reselection, got {outcome:?}"
        );
        assert!(!log.iter().any(|msg| msg["method"] == "session/prompt"));

        let mut recover_plan = plan(ToolProfile::WriteWorker);
        recover_plan.model = Some("gemini-4-neon".to_string());
        let (outcome, log) =
            run_model_selection_turn(recover_plan, placeholder_setup, |method, _| {
                if method == "session/set_config_option" {
                    (
                        json!({
                            "configOptions": [
                                { "id": "model", "currentValue": "gemini-4-neon" }
                            ]
                        }),
                        None,
                    )
                } else {
                    (json!({}), None)
                }
            })
            .await;
        assert_eq!(outcome.ok().as_deref(), Some("end_turn"));
        assert!(log.iter().any(|msg| msg["method"] == "session/prompt"));
    }

    #[tokio::test]
    async fn model_selection_reapplies_thought_level_after_model_update_without_thought_confirmation()
     {
        let setup = json!({
            "sessionId": "m-reapply-level",
            "configOptions": [
                {
                    "id": "model",
                    "currentValue": "gemini-3.8-flash",
                    "options": [{ "value": "gemini-4-neon" }, { "value": "gemini-3.8-flash" }]
                },
                {
                    "id": "thought_level",
                    "currentValue": "high",
                    "options": [{ "value": "low" }, { "value": "high" }]
                }
            ]
        });

        for buffered_level in [None, Some("low"), Some("high")] {
            let mut req_plan = plan(ToolProfile::WriteWorker);
            req_plan.model = Some("gemini-4-neon".to_string());
            req_plan.effort = Some("high".to_string());
            let (outcome, log) =
                run_model_selection_turn(req_plan, setup.clone(), move |method, params| {
                    if method != "session/set_config_option" {
                        return (json!({}), None);
                    }
                    if params["configId"] == "model" {
                        let notif = buffered_level.map(|level| {
                            json!({
                                "jsonrpc": "2.0",
                                "method": "session/update",
                                "params": {
                                    "sessionId": "m-reapply-level",
                                    "update": {
                                        "sessionUpdate": "config_option_update",
                                        "id": "thought_level",
                                        "currentValue": level
                                    }
                                }
                            })
                        });
                        (
                            json!({
                                "configOptions": [
                                    { "id": "model", "currentValue": params["value"] }
                                ]
                            }),
                            notif,
                        )
                    } else {
                        (
                            json!({
                                "configOptions": [
                                    { "id": "thought_level", "currentValue": params["value"] }
                                ]
                            }),
                            None,
                        )
                    }
                })
                .await;
            assert_eq!(outcome.ok().as_deref(), Some("end_turn"));
            let config_calls: Vec<&Value> = log
                .iter()
                .filter(|msg| msg["method"] == "session/set_config_option")
                .collect();
            if buffered_level == Some("high") {
                assert_eq!(config_calls.len(), 1);
                assert_eq!(config_calls[0]["params"]["configId"], "model");
            } else {
                assert_eq!(config_calls.len(), 2);
                assert_eq!(config_calls[0]["params"]["configId"], "model");
                assert_eq!(config_calls[0]["params"]["value"], "gemini-4-neon");
                assert_eq!(config_calls[1]["params"]["configId"], "thought_level");
                assert_eq!(config_calls[1]["params"]["value"], "high");
            }
        }
    }

    #[tokio::test]
    async fn model_selection_clears_stale_thought_levels_when_switching_to_non_effort_model() {
        let setup = json!({
            "sessionId": "m-clear-levels",
            "configOptions": [
                {
                    "id": "model",
                    "currentValue": "gemini-4-neon",
                    "options": [
                        { "value": "gemini-4-neon" },
                        { "value": "gemini-pro-orchestrator" }
                    ]
                },
                {
                    "id": "thought_level",
                    "currentValue": "high",
                    "options": [{ "value": "low" }, { "value": "high" }]
                }
            ]
        });

        let mut req_plan = plan(ToolProfile::WriteWorker);
        req_plan.model = Some("gemini-pro-orchestrator".to_string());
        req_plan.effort = Some("low".to_string());
        let (outcome, log) = run_model_selection_turn(req_plan, setup.clone(), |method, params| {
            if method == "session/set_config_option" && params["configId"] == "model" {
                (
                    json!({
                        "configOptions": [
                            {
                                "id": "model",
                                "currentValue": "gemini-pro-orchestrator",
                                "options": [
                                    { "value": "gemini-4-neon" },
                                    { "value": "gemini-pro-orchestrator" }
                                ]
                            },
                            {
                                "id": "mode",
                                "currentValue": "default",
                                "options": [{ "value": "default" }, { "value": "plan" }]
                            }
                        ]
                    }),
                    None,
                )
            } else {
                (json!({}), None)
            }
        })
        .await;
        assert_eq!(outcome.ok().as_deref(), Some("end_turn"));
        let config_calls: Vec<&Value> = log
            .iter()
            .filter(|msg| msg["method"] == "session/set_config_option")
            .collect();
        assert_eq!(
            config_calls.len(),
            1,
            "expected only model switch without stale thought_level RPC, got {config_calls:?}"
        );
        assert_eq!(config_calls[0]["params"]["configId"], "model");
        assert_eq!(
            config_calls[0]["params"]["value"],
            "gemini-pro-orchestrator"
        );

        let mut case_plan = plan(ToolProfile::WriteWorker);
        case_plan.model = Some("gemini-4-neon".to_string());
        case_plan.effort = Some("LOW".to_string());
        let (case_outcome, case_log) =
            run_model_selection_turn(case_plan, setup, |method, params| {
                if method == "session/set_config_option" {
                    (
                        json!({
                            "configOptions": [
                                { "id": "thought_level", "currentValue": params["value"] }
                            ]
                        }),
                        None,
                    )
                } else {
                    (json!({}), None)
                }
            })
            .await;
        assert_eq!(case_outcome.ok().as_deref(), Some("end_turn"));
        let case_calls: Vec<&Value> = case_log
            .iter()
            .filter(|msg| msg["method"] == "session/set_config_option")
            .collect();
        assert_eq!(case_calls.len(), 1, "case_calls={case_calls:?}");
        assert_eq!(case_calls[0]["params"]["configId"], "thought_level");
        assert_eq!(case_calls[0]["params"]["value"], "low");
    }

    #[test]
    fn placeholder_model_key_is_ascii_case_insensitive_and_single_option_updates_parse() {
        assert!(is_placeholder_model_key("MODEL_PLACEHOLDER_M532"));
        assert!(is_placeholder_model_key("model_placeholder_m532"));
        assert!(is_placeholder_model_key("  Model_Placeholder_X  "));
        assert!(!is_placeholder_model_key("gemini-4-neon"));
        assert!(!is_placeholder_model_key("한글모델"));

        let single_id_placeholder = json!({
            "sessionUpdate": "config_option_update",
            "id": "model",
            "currentValue": "model_placeholder_m532"
        });
        assert_eq!(
            placeholder_model_in_value(&single_id_placeholder).as_deref(),
            Some("model_placeholder_m532")
        );
        assert_eq!(
            bound_model_in_value(&single_id_placeholder).as_deref(),
            Some("model_placeholder_m532")
        );

        let single_config_id_model = json!({
            "sessionUpdate": "config_option_update",
            "configId": "model",
            "currentValue": "gemini-4-neon"
        });
        assert_eq!(placeholder_model_in_value(&single_config_id_model), None);
        assert_eq!(
            bound_model_in_value(&single_config_id_model).as_deref(),
            Some("gemini-4-neon")
        );

        let non_model_option = json!({
            "sessionUpdate": "config_option_update",
            "id": "thought_level",
            "currentValue": "model_placeholder_ignored"
        });
        assert_eq!(placeholder_model_in_value(&non_model_option), None);
        assert_eq!(bound_model_in_value(&non_model_option), None);
    }

    async fn run_scripted_turn<F>(
        turn_plan: AcpTurnPlan,
        mut handler: F,
    ) -> (
        Result<String, AcpFailure>,
        TurnState<fn(CliProgressSignal)>,
        Vec<Value>,
    )
    where
        F: FnMut(&str, &Value, &Value) -> (Value, Vec<Value>) + Send + 'static,
    {
        let (client, agent) = tokio::io::duplex(1 << 16);
        let (client_read, client_write) = tokio::io::split(client);
        let (agent_read, mut agent_write) = tokio::io::split(agent);
        let agent_task = tokio::spawn(async move {
            let mut lines = BufReader::new(agent_read).lines();
            let mut log = Vec::new();
            while let Ok(Some(line)) = lines.next_line().await {
                let msg: Value = serde_json::from_str(&line).expect("json");
                log.push(msg.clone());
                let method = msg["method"].as_str().unwrap_or_default().to_string();
                let id = msg["id"].clone();
                let (reply, pre_or_post) = handler(&method, &id, &msg["params"]);
                for extra in pre_or_post {
                    if agent_write
                        .write_all(format!("{extra}\n").as_bytes())
                        .await
                        .is_err()
                    {
                        break;
                    }
                }
                if agent_write
                    .write_all(format!("{reply}\n").as_bytes())
                    .await
                    .is_err()
                {
                    break;
                }
            }
            log
        });
        let noop_progress: fn(CliProgressSignal) = |_| {};
        let mut state = TurnState::new(
            turn_plan.tool_profile,
            UsageSnapshotSink::default(),
            Duration::from_secs(10),
            noop_progress,
        );
        let mut conn = AcpConnection::new(client_write, client_read, Duration::from_secs(10));
        let outcome = drive_turn(&mut conn, &mut state, &turn_plan, "/tmp").await;
        drop(conn);
        let log = agent_task.await.expect("agent task");
        (outcome, state, log)
    }

    #[tokio::test]
    async fn buffered_single_option_placeholder_update_before_model_selection_is_caught_or_recovered()
     {
        for requested_model in [None, Some("gemini-4-neon")] {
            let (client, agent) = tokio::io::duplex(1 << 16);
            let (client_read, client_write) = tokio::io::split(client);
            let (agent_read, mut agent_write) = tokio::io::split(agent);
            let agent_task = tokio::spawn(async move {
                let mut lines = BufReader::new(agent_read).lines();
                let mut log = Vec::new();
                while let Ok(Some(line)) = lines.next_line().await {
                    let msg: Value = serde_json::from_str(&line).expect("json");
                    log.push(msg.clone());
                    let method = msg["method"].as_str().unwrap_or_default().to_string();
                    let id = msg["id"].clone();
                    let (reply, post_notif) = match method.as_str() {
                        "initialize" => (
                            json!({ "jsonrpc": "2.0", "id": id, "result": { "protocolVersion": 1 } }),
                            None,
                        ),
                        "session/new" => (
                            json!({
                                "jsonrpc": "2.0",
                                "id": id,
                                "result": {
                                    "sessionId": "m-buf",
                                    "configOptions": [{
                                        "id": "model",
                                        "currentValue": "gemini-4-neon",
                                        "options": [{ "value": "gemini-4-neon" }]
                                    }]
                                }
                            }),
                            Some(json!({
                                "jsonrpc": "2.0",
                                "method": "session/update",
                                "params": {
                                    "sessionId": "m-buf",
                                    "update": {
                                        "sessionUpdate": "config_option_update",
                                        "configId": "model",
                                        "currentValue": "model_placeholder_m532"
                                    }
                                }
                            })),
                        ),
                        "session/set_config_option" => (
                            json!({
                                "jsonrpc": "2.0",
                                "id": id,
                                "result": {
                                    "sessionUpdate": "config_option_update",
                                    "id": "model",
                                    "currentValue": msg["params"]["value"]
                                }
                            }),
                            None,
                        ),
                        "session/prompt" => (
                            json!({ "jsonrpc": "2.0", "id": id, "result": { "stopReason": "end_turn" } }),
                            None,
                        ),
                        _ => (json!({ "jsonrpc": "2.0", "id": id, "result": {} }), None),
                    };
                    if agent_write
                        .write_all(format!("{reply}\n").as_bytes())
                        .await
                        .is_err()
                    {
                        break;
                    }
                    if let Some(extra) = post_notif
                        && agent_write
                            .write_all(format!("{extra}\n").as_bytes())
                            .await
                            .is_err()
                    {
                        break;
                    }
                }
                log
            });
            let mut req_plan = plan(ToolProfile::WriteWorker);
            req_plan.model = requested_model.map(ToString::to_string);
            let mut state = TurnState::new(
                req_plan.tool_profile,
                UsageSnapshotSink::default(),
                Duration::from_secs(10),
                |_| {},
            );
            let mut conn = AcpConnection::new(client_write, client_read, Duration::from_secs(10));
            let outcome = drive_turn(&mut conn, &mut state, &req_plan, "/tmp").await;
            drop(conn);
            let log = agent_task.await.expect("agent task");
            if requested_model.is_none() {
                assert!(
                    matches!(&outcome, Err(AcpFailure::Protocol(msg)) if msg.contains("model_placeholder_m532")),
                    "expected fail-fast on buffered lowercase placeholder, got {outcome:?}"
                );
                assert!(!log.iter().any(|msg| msg["method"] == "session/prompt"));
            } else {
                assert_eq!(outcome.ok().as_deref(), Some("end_turn"));
                assert!(log.iter().any(|msg| {
                    msg["method"] == "session/set_config_option"
                        && msg["params"]["configId"] == "model"
                        && msg["params"]["value"] == "gemini-4-neon"
                }));
                assert_eq!(state.usage.model.as_deref(), Some("gemini-4-neon"));
            }
        }
    }

    #[tokio::test]
    async fn session_resume_and_load_retain_notifications_and_reset_on_fallback_to_new() {
        let mut load_plan = plan(ToolProfile::WriteWorker);
        load_plan.resume_session_id = Some("load-1".to_string());
        let (outcome, state, log) = run_scripted_turn(load_plan, |method, id, _params| {
            match method {
                "initialize" => (
                    json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "result": { "protocolVersion": 1, "agentCapabilities": { "loadSession": true } }
                    }),
                    vec![],
                ),
                "session/load" => (
                    json!({ "jsonrpc": "2.0", "id": id, "result": {} }),
                    vec![json!({
                        "jsonrpc": "2.0",
                        "method": "session/update",
                        "params": {
                            "sessionId": "load-1",
                            "update": {
                                "sessionUpdate": "config_option_update",
                                "id": "model",
                                "currentValue": "gemini-4-neon"
                            }
                        }
                    })],
                ),
                "session/prompt" => (
                    json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "result": { "stopReason": "end_turn", "usage": { "inputTokens": 10, "outputTokens": 5 } }
                    }),
                    vec![],
                ),
                _ => (json!({ "jsonrpc": "2.0", "id": id, "result": {} }), vec![]),
            }
        })
        .await;
        assert_eq!(outcome.ok().as_deref(), Some("end_turn"));
        assert_eq!(state.active_model.as_deref(), Some("gemini-4-neon"));
        assert_eq!(state.usage.model.as_deref(), Some("gemini-4-neon"));
        assert!(!log.iter().any(|msg| msg["method"] == "session/new"));

        let mut placeholder_load_plan = plan(ToolProfile::WriteWorker);
        placeholder_load_plan.resume_session_id = Some("load-bad".to_string());
        let (outcome, _state, log) =
            run_scripted_turn(placeholder_load_plan, |method, id, _params| match method {
                "initialize" => (
                    json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "result": { "protocolVersion": 1, "agentCapabilities": { "loadSession": true } }
                    }),
                    vec![],
                ),
                "session/load" => (
                    json!({ "jsonrpc": "2.0", "id": id, "result": {} }),
                    vec![json!({
                        "jsonrpc": "2.0",
                        "method": "session/update",
                        "params": {
                            "sessionId": "load-bad",
                            "update": {
                                "sessionUpdate": "config_option_update",
                                "configId": "model",
                                "currentValue": "model_placeholder_m532"
                            }
                        }
                    })],
                ),
                _ => (json!({ "jsonrpc": "2.0", "id": id, "result": {} }), vec![]),
            })
            .await;
        assert!(
            matches!(&outcome, Err(AcpFailure::Protocol(msg)) if msg.contains("model_placeholder_m532")),
            "expected protocol error on placeholder notification during session/load, got {outcome:?}"
        );
        assert!(!log.iter().any(|msg| msg["method"] == "session/prompt"));

        let mut fallback_plan = plan(ToolProfile::WriteWorker);
        fallback_plan.resume_session_id = Some("stale-1".to_string());
        let (outcome, state, log) =
            run_scripted_turn(fallback_plan, |method, id, _params| match method {
                "initialize" => (
                    json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "result": {
                            "protocolVersion": 1,
                            "agentCapabilities": { "sessionCapabilities": { "resume": {} } }
                        }
                    }),
                    vec![],
                ),
                "session/resume" => (
                    json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "error": { "code": -32002, "message": "session not found" }
                    }),
                    vec![json!({
                        "jsonrpc": "2.0",
                        "method": "session/update",
                        "params": {
                            "sessionId": "stale-1",
                            "update": {
                                "sessionUpdate": "config_option_update",
                                "id": "model",
                                "currentValue": "model_placeholder_m532"
                            }
                        }
                    })],
                ),
                "session/new" => (
                    json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "result": {
                            "sessionId": "fresh-1",
                            "configOptions": [{
                                "id": "model",
                                "currentValue": "gemini-4-neon",
                                "options": [{ "value": "gemini-4-neon" }]
                            }]
                        }
                    }),
                    vec![],
                ),
                "session/prompt" => (
                    json!({ "jsonrpc": "2.0", "id": id, "result": { "stopReason": "end_turn" } }),
                    vec![],
                ),
                _ => (json!({ "jsonrpc": "2.0", "id": id, "result": {} }), vec![]),
            })
            .await;
        assert_eq!(outcome.ok().as_deref(), Some("end_turn"));
        assert_eq!(state.session_id.as_deref(), Some("fresh-1"));
        assert!(!state.resumed_session);
        assert_eq!(state.active_model.as_deref(), Some("gemini-4-neon"));
        assert_eq!(state.usage.model.as_deref(), Some("gemini-4-neon"));
        assert!(log.iter().any(|msg| msg["method"] == "session/new"));
    }

    #[tokio::test]
    async fn executor_error_frame_after_end_turn_fails_fast_and_classifies_error() {
        for (chunks, expected_snippet) in [
            (
                vec!["⚠ agent executor error: upstream backend crashed"],
                "agent executor error: upstream backend crashed",
            ),
            (
                vec![
                    "부분 응답 텍스트\n\n",
                    "⚠️ failed to construct executor: missing credentials",
                ],
                "failed to construct executor: missing credentials",
            ),
            (
                vec!["진행 중⚠ agent executor error: resource_exhausted quota exceeded"],
                "resource_exhausted quota exceeded",
            ),
        ] {
            let emitted: Vec<Value> = chunks
                .into_iter()
                .map(|text| {
                    json!({
                        "jsonrpc": "2.0",
                        "method": "session/update",
                        "params": {
                            "sessionId": "exec-err-1",
                            "update": {
                                "sessionUpdate": "agent_message_chunk",
                                "content": { "type": "text", "text": text }
                            }
                        }
                    })
                })
                .collect();
            let (outcome, state, _log) =
                run_scripted_turn(plan(ToolProfile::WriteWorker), move |method, id, _params| {
                    match method {
                        "initialize" => (
                            json!({ "jsonrpc": "2.0", "id": id, "result": { "protocolVersion": 1 } }),
                            vec![],
                        ),
                        "session/new" => (
                            json!({ "jsonrpc": "2.0", "id": id, "result": { "sessionId": "exec-err-1" } }),
                            vec![],
                        ),
                        "session/prompt" => (
                            json!({ "jsonrpc": "2.0", "id": id, "result": { "stopReason": "end_turn" } }),
                            emitted.clone(),
                        ),
                        _ => (json!({ "jsonrpc": "2.0", "id": id, "result": {} }), vec![]),
                    }
                })
                .await;
            assert!(
                matches!(&outcome, Err(AcpFailure::Protocol(msg)) if msg.contains(expected_snippet)),
                "expected executor error fail-fast for {expected_snippet}, got {outcome:?}"
            );
            let finish_err = state
                .finish("end_turn", &[])
                .err()
                .expect("TurnState::finish must also reject executor error frame");
            assert!(finish_err.message.contains(expected_snippet));
        }

        for safe_text in [
            "로그에서 `⚠ agent executor error:` 문자열을 확인하세요.\n\n정상 완료되었습니다.",
            "예시: `prefix ⚠ agent executor error: ignored` 정상 응답입니다.",
            "```\n⚠ agent executor error: example inside fence\n```\n정상 답변입니다.",
            "앞 문단에서 ⚠ agent executor error: 예시를 인용했습니다.\n\n둘째 문단 정상 답변입니다.",
        ] {
            let (ok_outcome, ok_state, _) =
                run_scripted_turn(plan(ToolProfile::WriteWorker), move |method, id, _params| {
                    match method {
                        "initialize" => (
                            json!({ "jsonrpc": "2.0", "id": id, "result": { "protocolVersion": 1 } }),
                            vec![],
                        ),
                        "session/new" => (
                            json!({ "jsonrpc": "2.0", "id": id, "result": { "sessionId": "exec-ok-1" } }),
                            vec![],
                        ),
                        "session/prompt" => (
                            json!({ "jsonrpc": "2.0", "id": id, "result": { "stopReason": "end_turn" } }),
                            vec![json!({
                                "jsonrpc": "2.0",
                                "method": "session/update",
                                "params": {
                                    "sessionId": "exec-ok-1",
                                    "update": {
                                        "sessionUpdate": "agent_message_chunk",
                                        "content": { "type": "text", "text": safe_text }
                                    }
                                }
                            })],
                        ),
                        _ => (json!({ "jsonrpc": "2.0", "id": id, "result": {} }), vec![]),
                    }
                })
                .await;
            assert_eq!(ok_outcome.ok().as_deref(), Some("end_turn"), "{safe_text}");
            assert!(ok_state.finish("end_turn", &[]).is_ok(), "{safe_text}");
        }

        assert!(
            extract_executor_error_frame(
                "```\nunclosed code block\n⚠ agent executor error: mid-fence crash"
            )
            .is_some()
        );

        let mut truncated_state = TurnState::new(
            ToolProfile::WriteWorker,
            UsageSnapshotSink::default(),
            Duration::from_secs(1),
            |_| {},
        );
        truncated_state.session_id = Some("s-trunc".to_string());
        truncated_state.capture_updates = true;
        let filler = "x".repeat(300_000);
        for _ in 0..4 {
            truncated_state.handle_notification(
                "session/update",
                &json!({
                    "sessionId": "s-trunc",
                    "update": {
                        "sessionUpdate": "agent_message_chunk",
                        "content": { "type": "text", "text": filler }
                    }
                }),
            );
        }
        truncated_state.handle_notification(
            "session/update",
            &json!({
                "sessionId": "s-trunc",
                "update": {
                    "sessionUpdate": "agent_message_chunk",
                    "content": {
                        "type": "text",
                        "text": "\n⚠ agent executor error: quota exceeded until 2026-12-01T09:30:00Z"
                    }
                }
            }),
        );
        assert!(truncated_state.text_truncated);
        let err = truncated_state
            .finish("end_turn", &[])
            .err()
            .expect("truncated stream ending with executor error must fail");
        assert_eq!(err.code, "usage_limit_reached");
        assert_eq!(err.resets_at.as_deref(), Some("2026-12-01T09:30:00.000Z"));
    }

    #[tokio::test]
    async fn unattended_permission_and_interaction_requests_reject_or_cancel_immediately() {
        for profile in [
            ToolProfile::NoTools,
            ToolProfile::ReadOnlyExplorer,
            ToolProfile::WriteWorker,
        ] {
            let (client, agent) = tokio::io::duplex(1 << 16);
            let (client_read, client_write) = tokio::io::split(client);
            let (agent_read, mut agent_write) = tokio::io::split(agent);
            let agent_task = tokio::spawn(async move {
                let mut lines = BufReader::new(agent_read).lines();
                let mut replies = Vec::new();
                while let Ok(Some(line)) = lines.next_line().await {
                    let msg: Value = serde_json::from_str(&line).expect("json");
                    let Some(method) = msg.get("method").and_then(Value::as_str) else {
                        continue;
                    };
                    let id = msg["id"].clone();
                    match method {
                        "initialize" => {
                            let reply = json!({ "jsonrpc": "2.0", "id": id, "result": { "protocolVersion": 1 } });
                            agent_write
                                .write_all(format!("{reply}\n").as_bytes())
                                .await
                                .expect("write init");
                        }
                        "session/new" => {
                            let pre_prompt_perm = json!({
                                "jsonrpc": "2.0",
                                "id": 700,
                                "method": "session/request_permission",
                                "params": {
                                    "sessionId": "perm-s1",
                                    "toolCall": { "toolCallId": "early-edit", "kind": "edit" },
                                    "options": [
                                        { "optionId": "allow-1", "kind": "allow_once" },
                                        { "optionId": "reject-1", "kind": "reject_once" }
                                    ]
                                }
                            });
                            let reply = json!({
                                "jsonrpc": "2.0",
                                "id": id,
                                "result": {
                                    "sessionId": "perm-s1",
                                    "modes": {
                                        "currentModeId": "plan",
                                        "availableModes": [{ "id": "default" }, { "id": "plan" }]
                                    }
                                }
                            });
                            agent_write
                                .write_all(format!("{reply}\n{pre_prompt_perm}\n").as_bytes())
                                .await
                                .expect("write new session");
                            let early_reply =
                                lines.next_line().await.expect("line").expect("early reply");
                            replies
                                .push(serde_json::from_str::<Value>(&early_reply).expect("json"));
                        }
                        "session/set_mode" => {
                            let reply = json!({ "jsonrpc": "2.0", "id": id, "result": { "modeId": "plan" } });
                            agent_write
                                .write_all(format!("{reply}\n").as_bytes())
                                .await
                                .expect("write mode");
                        }
                        "session/prompt" => {
                            let reqs = [
                                json!({
                                    "jsonrpc": "2.0",
                                    "id": 701,
                                    "method": "session/request_permission",
                                    "params": {
                                        "sessionId": "perm-s1",
                                        "toolCall": { "toolCallId": "interaction_confirm", "kind": "other" },
                                        "options": [{ "optionId": "allow-1", "kind": "allow_once" }]
                                    }
                                }),
                                json!({
                                    "jsonrpc": "2.0",
                                    "id": 702,
                                    "method": "session/request_permission",
                                    "params": {
                                        "sessionId": "perm-s1",
                                        "toolCall": { "toolCallId": "call-702", "kind": "interaction" },
                                        "options": [
                                            { "optionId": "allow-1", "kind": "allow_once" },
                                            { "optionId": "reject-1", "kind": "reject_once" }
                                        ]
                                    }
                                }),
                                json!({
                                    "jsonrpc": "2.0",
                                    "id": 703,
                                    "method": "session/request_permission",
                                    "params": {
                                        "sessionId": "foreign-session",
                                        "toolCall": { "toolCallId": "call-703", "kind": "execute" },
                                        "options": [
                                            { "optionId": "allow-1", "kind": "allow_once" },
                                            { "optionId": "reject-1", "kind": "reject_once" }
                                        ]
                                    }
                                }),
                                json!({
                                    "jsonrpc": "2.0",
                                    "id": 704,
                                    "method": "interaction_ask",
                                    "params": { "sessionId": "perm-s1", "prompt": "Proceed?" }
                                }),
                            ];
                            for req in reqs {
                                agent_write
                                    .write_all(format!("{req}\n").as_bytes())
                                    .await
                                    .expect("write req");
                            }
                            for _ in 0..4 {
                                let reply_line =
                                    lines.next_line().await.expect("line").expect("reply");
                                replies.push(
                                    serde_json::from_str::<Value>(&reply_line).expect("json"),
                                );
                            }
                            let done = json!({
                                "jsonrpc": "2.0",
                                "id": id,
                                "result": { "stopReason": "end_turn" }
                            });
                            agent_write
                                .write_all(format!("{done}\n").as_bytes())
                                .await
                                .expect("write done");
                        }
                        _ => {
                            let reply = json!({ "jsonrpc": "2.0", "id": id, "result": {} });
                            agent_write
                                .write_all(format!("{reply}\n").as_bytes())
                                .await
                                .expect("write default");
                        }
                    }
                }
                replies
            });

            let mut state = TurnState::new(
                profile,
                UsageSnapshotSink::default(),
                Duration::from_secs(10),
                |_| {},
            );
            let mut conn = AcpConnection::new(client_write, client_read, Duration::from_secs(10));
            let started = tokio::time::Instant::now();
            let stop = tokio::time::timeout(
                Duration::from_secs(2),
                drive_turn(&mut conn, &mut state, &plan(profile), "/tmp"),
            )
            .await
            .expect("must not stall or time out")
            .expect("turn must finish cleanly");
            assert!(started.elapsed() < Duration::from_secs(1));
            assert_eq!(stop, "end_turn");
            drop(conn);
            let replies = agent_task.await.expect("agent task");
            let reply_for = |id: i64| {
                replies
                    .iter()
                    .find(|msg| msg["id"] == id)
                    .expect("reply present")
            };
            assert_eq!(
                reply_for(700)["result"]["outcome"],
                json!({ "outcome": "selected", "optionId": "reject-1" })
            );
            assert_eq!(
                reply_for(701)["result"]["outcome"],
                json!({ "outcome": "cancelled" })
            );
            let expected_702 = if profile == ToolProfile::WriteWorker {
                json!({ "outcome": "cancelled" })
            } else {
                json!({ "outcome": "selected", "optionId": "reject-1" })
            };
            assert_eq!(reply_for(702)["result"]["outcome"], expected_702);
            assert_eq!(
                reply_for(703)["result"]["outcome"],
                json!({ "outcome": "selected", "optionId": "reject-1" })
            );
            assert_eq!(reply_for(704)["error"]["code"], JSONRPC_METHOD_NOT_FOUND);
        }
    }

    #[tokio::test]
    async fn non_user_context_slash_commands_are_escaped_while_user_message_is_preserved() {
        let sample = concat!(
            "[Role & Workspace Context]\n",
            "Use `/goal` safely, avoid /plan and /compact and /schedule in background.\n",
            "Workspace path /Users/dev/project/README.md and https://example.com/plan stay raw.\n",
            "```\n/goal inside fence\n```\n\n",
            "[Previous Conversation Handoff]\n",
            "User: /schedule nightly\n",
            "Assistant: checked </handoff>\n\n",
            "[User Message]\n",
            "/goal build the feature with /plan",
        );
        let guarded = guard_non_user_slash_commands(sample);
        assert!(guarded.contains(
            "Use `/goal` safely, avoid `/plan` and `/compact` and `/schedule` in background."
        ));
        assert!(guarded.contains("/Users/dev/project/README.md"));
        assert!(guarded.contains("https://example.com/plan"));
        assert!(guarded.contains("```\n/goal inside fence\n```"));
        assert!(guarded.contains("User: `/schedule` nightly"));
        assert!(guarded.contains("</handoff>"));
        assert!(guarded.ends_with("\n\n[User Message]\n/goal build the feature with /plan"));
        assert_eq!(
            guard_non_user_slash_commands("/plan directly requested by user"),
            "/plan directly requested by user"
        );
        let literal_marker_user_prompt = "Explain this format:\n[User Message]\n/goal and /plan";
        assert_eq!(
            guard_non_user_slash_commands(literal_marker_user_prompt),
            literal_marker_user_prompt
        );

        let unclosed_fence_context = concat!(
            "[Shared Room Transcript]\n",
            "```\n",
            "unclosed snippet\n",
            "[봇]: /goal 실행\n\n",
            "[User Message]\n",
            "/plan keep raw"
        );
        let guarded_unclosed = guard_non_user_slash_commands(unclosed_fence_context);
        assert!(guarded_unclosed.contains("[봇]: `/goal` 실행"));
        assert!(guarded_unclosed.ends_with("\n\n[User Message]\n/plan keep raw"));

        let resumed_turn_context = concat!(
            "[Turn Context]\n",
            "Current UTC date: 2026-12-03.\n",
            "Active registered projects: Alpha (/workspace); Beta (/plan).\n\n",
            "Available Sub-Agents (max 3 tasks, depth=1 only; sub-agents cannot delegate further):\n",
            "- slot 0: harness=claude, model=default, effort=default, role=code /plan reviewer\n\n",
            "[User Message]\n",
            "/goal keep raw user slash"
        );
        let guarded_turn_ctx = guard_non_user_slash_commands(resumed_turn_context);
        assert!(
            guarded_turn_ctx.contains("Alpha (`/workspace`)"),
            "{guarded_turn_ctx}"
        );
        assert!(
            guarded_turn_ctx.contains("Beta (`/plan`)"),
            "{guarded_turn_ctx}"
        );
        assert!(
            guarded_turn_ctx.contains("role=code `/plan` reviewer"),
            "{guarded_turn_ctx}"
        );
        assert!(
            guarded_turn_ctx.ends_with("\n\n[User Message]\n/goal keep raw user slash"),
            "{guarded_turn_ctx}"
        );

        let fresh_with_turn_context = crate::providers::drivers::frame_prompt(
            resumed_turn_context,
            Some("You are the Nara Home Orchestrator."),
            None,
        );
        assert_eq!(
            fresh_with_turn_context.matches("[User Message]\n").count(),
            1,
            "{fresh_with_turn_context}"
        );
        let guarded_fresh = guard_non_user_slash_commands(&fresh_with_turn_context);
        assert!(
            guarded_fresh.contains("Alpha (`/workspace`)"),
            "{guarded_fresh}"
        );
        assert!(
            guarded_fresh.contains("role=code `/plan` reviewer"),
            "{guarded_fresh}"
        );
        assert!(
            guarded_fresh.ends_with("\n\n[User Message]\n/goal keep raw user slash"),
            "{guarded_fresh}"
        );

        let mut turn_plan = plan(ToolProfile::WriteWorker);
        turn_plan.resume_session_id = Some("missing-1".to_string());
        turn_plan.prompt = "[User Message]\n/goal direct".to_string();
        turn_plan.fallback_prompt = Some(
            "[Shared Room Transcript]\n[사용자]: /compact 실행해줘\n[봇]: /schedule 확인\n\n[User Message]\n/goal 실제 사용자 명령"
                .to_string(),
        );
        let (outcome, _state, log) =
            run_scripted_turn(turn_plan, |method, id, _params| match method {
                "initialize" => (
                    json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "result": {
                            "protocolVersion": 1,
                            "agentCapabilities": { "sessionCapabilities": { "resume": {} } }
                        }
                    }),
                    vec![],
                ),
                "session/resume" => (
                    json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "error": { "code": -32002, "message": "not found" }
                    }),
                    vec![],
                ),
                "session/new" => (
                    json!({ "jsonrpc": "2.0", "id": id, "result": { "sessionId": "slash-1" } }),
                    vec![],
                ),
                "session/prompt" => (
                    json!({ "jsonrpc": "2.0", "id": id, "result": { "stopReason": "end_turn" } }),
                    vec![],
                ),
                _ => (json!({ "jsonrpc": "2.0", "id": id, "result": {} }), vec![]),
            })
            .await;
        assert_eq!(outcome.ok().as_deref(), Some("end_turn"));
        let sent_prompt = log
            .iter()
            .find(|msg| msg["method"] == "session/prompt")
            .and_then(|msg| msg["params"]["prompt"][0]["text"].as_str())
            .expect("prompt text");
        assert!(sent_prompt.contains("[사용자]: `/compact` 실행해줘"));
        assert!(sent_prompt.contains("[봇]: `/schedule` 확인"));
        assert!(sent_prompt.ends_with("\n\n[User Message]\n/goal 실제 사용자 명령"));
    }

    #[tokio::test]
    async fn thought_level_rejection_falls_back_to_default_and_exposes_rpc_error_data() {
        let setup_with_options = json!({
            "sessionId": "resumed-tl-1",
            "configOptions": [
                {
                    "id": "model",
                    "currentValue": "gemini-3.8-flash",
                    "options": [{ "value": "gemini-4-neon" }, { "value": "gemini-3.8-flash" }]
                },
                {
                    "id": "thought_level",
                    "currentValue": "low",
                    "options": [{ "value": "low" }, { "value": "high" }]
                }
            ]
        });

        for use_resume in [false, true] {
            let mut req_plan = plan(ToolProfile::WriteWorker);
            req_plan.model = Some("gemini-4-neon-high".to_string());
            if use_resume {
                req_plan.resume_session_id = Some("resumed-tl-1".to_string());
            }
            let setup = setup_with_options.clone();
            let (outcome, state, log) =
                run_scripted_turn(req_plan, move |method, id, params| match method {
                    "initialize" => (
                        json!({
                            "jsonrpc": "2.0",
                            "id": id,
                            "result": {
                                "protocolVersion": 1,
                                "agentCapabilities": { "sessionCapabilities": { "resume": {} } }
                            }
                        }),
                        vec![],
                    ),
                    "session/resume" | "session/new" => (
                        json!({ "jsonrpc": "2.0", "id": id, "result": setup.clone() }),
                        vec![],
                    ),
                    "session/set_config_option" => {
                        if params["configId"] == "thought_level" {
                            (
                                json!({
                                    "jsonrpc": "2.0",
                                    "id": id,
                                    "error": {
                                        "code": -32602,
                                        "message": "Invalid config option",
                                        "data": {
                                            "reason": "high thought_level is disabled on resumed tier",
                                            "detail": "use default low"
                                        }
                                    }
                                }),
                                vec![],
                            )
                        } else {
                            (
                                json!({
                                    "jsonrpc": "2.0",
                                    "id": id,
                                    "result": {
                                        "configOptions": [
                                            { "id": "model", "currentValue": params["value"] },
                                            { "id": "thought_level", "currentValue": "low" }
                                        ]
                                    }
                                }),
                                vec![],
                            )
                        }
                    }
                    "session/set_model" => (
                        json!({
                            "jsonrpc": "2.0",
                            "id": id,
                            "error": { "code": -32601, "message": "set_model unsupported" }
                        }),
                        vec![],
                    ),
                    "session/prompt" => (
                        json!({ "jsonrpc": "2.0", "id": id, "result": { "stopReason": "end_turn" } }),
                        vec![],
                    ),
                    _ => (json!({ "jsonrpc": "2.0", "id": id, "result": {} }), vec![]),
                })
                .await;

            assert_eq!(outcome.ok().as_deref(), Some("end_turn"));
            assert!(!log.iter().any(|msg| msg["method"] == "session/set_model"));
            assert!(log.iter().any(|msg| msg["method"] == "session/prompt"));
            assert_eq!(state.active_thought_level.as_deref(), Some("low"));
            assert!(
                state.diagnostics.iter().any(|diag| {
                    diag.contains("thought_level")
                        && diag.contains("high thought_level is disabled on resumed tier")
                        && diag.contains("use default low")
                        && !diag.contains('{')
                        && !diag.contains('}')
                }),
                "expected plain-text diagnostic with error.data reason, got {:?}",
                state.diagnostics
            );
        }

        let mut effort_only_plan = plan(ToolProfile::WriteWorker);
        effort_only_plan.effort = Some("high".to_string());
        let setup = setup_with_options;
        let (outcome, state, _log) =
            run_scripted_turn(effort_only_plan, move |method, id, params| match method {
                "initialize" => (
                    json!({ "jsonrpc": "2.0", "id": id, "result": { "protocolVersion": 1 } }),
                    vec![],
                ),
                "session/new" => (
                    json!({ "jsonrpc": "2.0", "id": id, "result": setup.clone() }),
                    vec![],
                ),
                "session/set_config_option" if params["configId"] == "thought_level" => (
                    json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "error": {
                            "code": -32602,
                            "message": "Invalid config option",
                            "data": "unsupported thought level for account"
                        }
                    }),
                    vec![],
                ),
                "session/prompt" => (
                    json!({ "jsonrpc": "2.0", "id": id, "result": { "stopReason": "end_turn" } }),
                    vec![],
                ),
                _ => (json!({ "jsonrpc": "2.0", "id": id, "result": {} }), vec![]),
            })
            .await;
        assert_eq!(outcome.ok().as_deref(), Some("end_turn"));
        assert_eq!(state.active_thought_level.as_deref(), Some("low"));
        assert!(state.diagnostics.iter().any(|diag| {
            diag.contains("unsupported thought level for account")
                && !diag.contains('{')
                && !diag.contains('}')
        }));
    }

    async fn run_login_turn(
        dir: &Path,
        login: &str,
        resume: Option<&str>,
        auth_records: &AgyProvenanceUsageCache,
    ) -> (Result<ProviderCliOutput, CliTurnError>, Vec<String>) {
        let calls = dir.join("calls");
        let _ = std::fs::remove_file(&calls);
        std::fs::write(dir.join("login"), format!("{login}\n")).expect("write login state");
        let mut turn_plan = plan(ToolProfile::WriteWorker);
        turn_plan.permission_policy = TurnPermissionPolicy::WorkspaceAutoEdit;
        turn_plan.resume_session_id = resume.map(ToString::to_string);
        let mut cmd = Command::new(dir.join("agy"));
        cmd.args(AGY_ACP_ARGS);
        let result = run_agy_acp_turn(
            cmd,
            AcpTurnRequest {
                plan: &turn_plan,
                cwd: dir,
                heartbeat_interval: Duration::from_secs(5),
                usage_sink: None,
                file_sink: None,
                evidence_sink: None,
                launch_gate: None,
                cancel_rx: None,
                tool_approval: None,
                live_progress: None,
                sandbox_host: None,
                clear_inherited_env: false,
                auth_records,
                chat_id: None,
                cli_process_tracker: None,
                expected_session_identity: None,
                disabled_providers: &[],
            },
            |_| {},
        )
        .await;
        let calls = std::fs::read_to_string(&calls)
            .unwrap_or_default()
            .lines()
            .map(ToString::to_string)
            .collect();
        (result, calls)
    }

    #[tokio::test]
    async fn login_failure_blocks_resume_only_in_the_auth_records_that_saw_it() {
        use std::os::unix::fs::PermissionsExt;

        let dir = std::env::temp_dir().join(format!("af-acp-records-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).expect("temp dir");
        let script = dir.join("agy");
        std::fs::write(
            &script,
            r#"#!/bin/sh
DIR='__DIR__'
read -r login < "$DIR/login"
while IFS= read -r line; do
  id=$(printf '%s' "$line" | sed -n 's/^{"jsonrpc":"2.0","id":\([0-9]*\),.*/\1/p')
  case "$line" in
    *'"method":"initialize"'*)
      printf '{"jsonrpc":"2.0","id":%s,"result":{"protocolVersion":1,"agentCapabilities":{"loadSession":true,"sessionCapabilities":{"resume":{}}}}}\n' "$id" ;;
    *'"method":"session/new"'*|*'"method":"session/resume"'*)
      if [ "$login" = "out" ]; then
        printf '{"jsonrpc":"2.0","id":%s,"error":{"code":-32000,"message":"Authentication required"}}\n' "$id"
        continue
      fi
      case "$line" in
        *'"method":"session/new"'*) sid="fresh-1"; printf 'new\n' >> "$DIR/calls" ;;
        *) sid="old-1"; printf 'resume\n' >> "$DIR/calls" ;;
      esac
      printf '{"jsonrpc":"2.0","id":%s,"result":{"sessionId":"%s"}}\n' "$id" "$sid" ;;
    *'"method":"session/prompt"'*)
      printf '{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"%s","update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"ok"}}}}\n' "$sid"
      printf '{"jsonrpc":"2.0","id":%s,"result":{"stopReason":"end_turn"}}\n' "$id" ;;
    *'"method":"session/close"'*)
      printf '{"jsonrpc":"2.0","id":%s,"result":{}}\n' "$id"
      exit 0 ;;
  esac
done
"#
            .replace("__DIR__", &dir.display().to_string()),
        )
        .expect("write mock");
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755))
            .expect("chmod mock");

        let failed = AgyProvenanceUsageCache::default();
        let other = AgyProvenanceUsageCache::default();
        let (logged_out, calls) = run_login_turn(&dir, "out", None, &failed).await;
        assert_eq!(
            logged_out.err().expect("login failure").code,
            "auth_required"
        );
        assert!(calls.is_empty());

        let (separate, calls) = run_login_turn(&dir, "in", Some("old-1"), &other).await;
        assert!(separate.is_ok());
        assert_eq!(calls, ["resume"]);

        let (guarded, calls) = run_login_turn(&dir, "in", Some("old-1"), &failed).await;
        assert!(guarded.is_ok());
        assert_eq!(calls, ["new"]);
        std::fs::remove_dir_all(dir).expect("cleanup temp dir");
    }

    async fn run_unseen_provider_turn(
        dir: &Path,
        can_resume: bool,
        failure: Option<&str>,
        auth_records: &AgyProvenanceUsageCache,
    ) -> (Result<ProviderCliOutput, CliTurnError>, Vec<String>) {
        use std::os::unix::fs::PermissionsExt;

        let calls = dir.join("calls");
        std::fs::write(&calls, "").expect("reset calls");
        let capabilities = if can_resume {
            r#"{"sessionCapabilities":{"resume":{}}}"#
        } else {
            "{}"
        };
        let reply = match failure {
            Some(message) => format!(r#""error":{{"code":-32000,"message":"{message}"}}"#),
            None => r#""result":{"stopReason":"end_turn"}"#.to_string(),
        };
        let script = dir.join("unseen-local-llm");
        std::fs::write(
            &script,
            r#"#!/bin/sh
while IFS= read -r line; do
  id=$(printf '%s' "$line" | sed -n 's/^{"jsonrpc":"2.0","id":\([0-9]*\),.*/\1/p')
  case "$line" in
    *'"method":"initialize"'*)
      printf '{"jsonrpc":"2.0","id":%s,"result":{"protocolVersion":1,"agentCapabilities":__CAPS__}}\n' "$id" ;;
    *'"method":"session/new"'*)
      sid="fresh-1"
      printf 'new\n' >> '__CALLS__'
      printf '{"jsonrpc":"2.0","id":%s,"result":{"sessionId":"fresh-1"}}\n' "$id" ;;
    *'"method":"session/resume"'*)
      sid="old-1"
      printf 'resume\n' >> '__CALLS__'
      printf '{"jsonrpc":"2.0","id":%s,"result":{"sessionId":"old-1"}}\n' "$id" ;;
    *'"method":"session/prompt"'*)
      case "$line" in
        *'[Previous Conversation Handoff]'*) printf 'handoff\n' >> '__CALLS__' ;;
      esac
      printf '{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"%s","update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"ok"}}}}\n' "$sid"
      printf '{"jsonrpc":"2.0","id":%s,__REPLY__}\n' "$id" ;;
    *)
      [ -n "$id" ] && printf '{"jsonrpc":"2.0","id":%s,"error":{"code":-32601,"message":"not found"}}\n' "$id" ;;
  esac
done
"#
            .replace("__CAPS__", capabilities)
            .replace("__REPLY__", &reply)
            .replace("__CALLS__", &calls.display().to_string()),
        )
        .expect("write unseen provider");
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755))
            .expect("chmod unseen provider");

        let mut turn_plan = plan(ToolProfile::WriteWorker);
        turn_plan.permission_policy = TurnPermissionPolicy::WorkspaceAutoEdit;
        turn_plan.resume_session_id = Some("old-1".to_string());
        turn_plan.fallback_prompt = Some("[Previous Conversation Handoff] hello".to_string());
        let cli = crate::providers::drivers::ProviderCli {
            binary: script,
            path: std::env::var("PATH").unwrap_or_default(),
            cwd: dir.to_path_buf(),
            sandbox_host: crate::providers::agy_sandbox_profile::AgyPmSandboxHostContext::default(),
            clear_inherited_env: false,
            project_ci_env: false,
            strip_ci_env: false,
            test_exec_env: None,
        };
        let result = crate::providers::drivers::run_turn_with_auth_records(
            &cli,
            &crate::providers::TurnTransport::AcpSession {
                spawn: crate::providers::ProcessSpec {
                    input: None,
                    args: Vec::new(),
                    env: BTreeMap::new(),
                    env_remove: Vec::new(),
                    login_guard: Default::default(),
                    settings_at: None,
                    write_boundary: Default::default(),
                },
                plan: Box::new(turn_plan),
            },
            crate::providers::drivers::TurnHandles {
                provider_label: "unseen-local-llm",
                disabled_providers: &[],
                heartbeat_interval: Duration::from_secs(5),
                usage_sink: None,
                file_sink: None,
                activity_sink: None,
                launch_gate: None,
                cancel_rx: None,
            },
            crate::providers::drivers::TurnExecutionControl {
                evidence_sink: None,
                tool_approval: None,
                live_progress: None,
                subagent_control: None,
                chat_id: None,
                cli_process_tracker: None,
                expected_session_identity: None,
            },
            auth_records,
            |_| {},
        )
        .await;
        let calls = std::fs::read_to_string(&calls)
            .expect("read calls")
            .lines()
            .map(ToString::to_string)
            .collect();
        (result, calls)
    }

    #[tokio::test]
    async fn unseen_provider_without_login_usage_mcp_or_tools_keeps_its_conversation() {
        let dir = std::env::temp_dir().join(format!("af-acp-unseen-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).expect("temp dir");

        let records = AgyProvenanceUsageCache::default();
        let (failed, _) =
            run_unseen_provider_turn(&dir, true, Some("model crashed"), &records).await;
        assert_ne!(failed.err().expect("model failure").code, "auth_required");
        let (resumed, calls) = run_unseen_provider_turn(&dir, true, None, &records).await;
        assert_eq!(resumed.expect("resumed answer").parsed.text, "ok");
        assert_eq!(calls, ["resume"]);

        let (restarted, calls) = run_unseen_provider_turn(&dir, false, None, &records).await;
        assert_eq!(restarted.expect("restarted answer").parsed.text, "ok");
        assert_eq!(calls, ["new", "handoff"]);

        let expired = AgyProvenanceUsageCache::default();
        let (rejected, _) =
            run_unseen_provider_turn(&dir, true, Some("Authentication required"), &expired).await;
        assert_eq!(rejected.err().expect("login failure").code, "auth_required");
        let (guarded, calls) = run_unseen_provider_turn(&dir, true, None, &expired).await;
        assert_eq!(guarded.expect("guarded answer").parsed.text, "ok");
        assert_eq!(calls, ["new", "handoff"]);
        std::fs::remove_dir_all(dir).expect("cleanup temp dir");
    }

    #[tokio::test]
    async fn pending_resume_setup_identity_mismatch_blocks_history_on_retry() {
        use std::os::unix::fs::PermissionsExt;

        let dir = std::env::temp_dir().join(format!("af-acp-setup-mm-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).expect("temp dir");
        let calls = dir.join("calls");
        let script = dir.join("agy");
        std::fs::write(
            &script,
            r#"#!/bin/sh
while IFS= read -r line; do
  id=$(printf '%s' "$line" | sed -n 's/^{"jsonrpc":"2.0","id":\([0-9]*\),.*/\1/p')
  case "$line" in
    *'"method":"initialize"'*)
      printf '{"jsonrpc":"2.0","id":%s,"result":{"protocolVersion":1,"_meta":{"antigravity":{"account":{"subject":"acct-alpha","organization":"org-one"}}},"agentCapabilities":{"loadSession":true,"sessionCapabilities":{"resume":{},"close":{}}}}}\n' "$id" ;;
    *'"method":"session/resume"'*)
      sid="conv-1"
      printf 'resume\n' >> '__CALLS__'
      printf '{"jsonrpc":"2.0","id":%s,"result":{"sessionId":"conv-1","_meta":{"antigravity":{"account":{"subject":"acct-beta","organization":"org-one"}}}}}\n' "$id" ;;
    *'"method":"session/new"'*)
      sid="fresh-1"
      printf 'new\n' >> '__CALLS__'
      printf '{"jsonrpc":"2.0","id":%s,"result":{"sessionId":"fresh-1","_meta":{"antigravity":{"account":{"subject":"acct-beta","organization":"org-one"}}}}}\n' "$id" ;;
    *'"method":"session/prompt"'*)
      case "$line" in
        *'[Previous Conversation Handoff]'*) printf 'handoff\n' >> '__CALLS__' ;;
      esac
      printf '{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"%s","update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"ok"}}}}\n' "$sid"
      printf '{"jsonrpc":"2.0","id":%s,"result":{"stopReason":"end_turn"}}\n' "$id" ;;
    *'"method":"session/close"'*)
      printf '{"jsonrpc":"2.0","id":%s,"result":{}}\n' "$id"
      exit 0 ;;
  esac
done
"#
            .replace("__CALLS__", &calls.display().to_string()),
        )
        .expect("write mock");
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755))
            .expect("chmod mock");

        let host = crate::providers::agy_sandbox_profile::AgyPmSandboxHostContext {
            data_dir: Some(dir.clone()),
            ..Default::default()
        };
        let records = AgyProvenanceUsageCache::default();
        let expected = AgyAccountIdentity {
            subject: "acct-alpha".to_string(),
            organization: Some("org-one".to_string()),
            source: AgyIdentitySource::AcpSession,
        };
        let mut turn_plan = plan(ToolProfile::WriteWorker);
        turn_plan.permission_policy = TurnPermissionPolicy::WorkspaceAutoEdit;
        turn_plan.resume_session_id = Some("conv-1".to_string());
        turn_plan.fallback_prompt = Some("[Previous Conversation Handoff] secret".to_string());

        let mut cmd1 = Command::new(&script);
        cmd1.args(AGY_ACP_ARGS);
        let err = run_agy_acp_turn(
            cmd1,
            AcpTurnRequest {
                plan: &turn_plan,
                cwd: &dir,
                heartbeat_interval: Duration::from_secs(5),
                usage_sink: None,
                file_sink: None,
                evidence_sink: None,
                launch_gate: None,
                cancel_rx: None,
                tool_approval: None,
                live_progress: None,
                sandbox_host: Some(&host),
                clear_inherited_env: false,
                auth_records: &records,
                chat_id: Some("chat-setup-mismatch".to_string()),
                cli_process_tracker: None,
                expected_session_identity: Some(expected.clone()),
                disabled_providers: &[],
            },
            |_| {},
        )
        .await
        .err()
        .expect("setup mismatch must fail");
        assert_eq!(err.code, "account_identity_unverified");

        let abs_dir = absolute_cwd(&dir);
        let source_key = format!("{}:conv-1", abs_dir.display());
        assert!(records.acp_sessions().is_history_blocked(&source_key));
        assert!(
            records
                .acp_sessions()
                .is_chat_history_blocked("chat-setup-mismatch")
        );

        for verbatim in [false, true] {
            std::fs::write(&calls, "").expect("reset calls");
            let mut cmd2 = Command::new(&script);
            cmd2.args(AGY_ACP_ARGS);
            let retry = run_acp_turn_with_activity(
                cmd2,
                AcpTurnRequest {
                    plan: &turn_plan,
                    cwd: &dir,
                    heartbeat_interval: Duration::from_secs(5),
                    usage_sink: None,
                    file_sink: None,
                    evidence_sink: None,
                    launch_gate: None,
                    cancel_rx: None,
                    tool_approval: None,
                    live_progress: None,
                    sandbox_host: Some(&host),
                    clear_inherited_env: false,
                    auth_records: &records,
                    chat_id: Some("chat-setup-mismatch".to_string()),
                    cli_process_tracker: None,
                    expected_session_identity: Some(expected.clone()),
                    disabled_providers: &[],
                },
                None,
                verbatim.then_some(crate::providers::drivers::SessionTurnInput {
                    prompt: crate::providers::drivers::TurnPromptPayload::VerbatimTeamCommand(
                        "/swarm retry",
                    ),
                    command_handoff: turn_plan.fallback_prompt.as_deref(),
                    team_turn_dir: None,
                }),
                None,
                |_| {},
            )
            .await
            .expect("retry opens fresh session without history");
            if verbatim {
                assert_eq!(retry.reply, TurnReply::NoTeammates);
            } else {
                assert_eq!(retry.parsed.text, "ok");
            }
            let retry_calls: Vec<String> = std::fs::read_to_string(&calls)
                .expect("read calls")
                .lines()
                .map(ToString::to_string)
                .collect();
            assert_eq!(retry_calls, ["new"]);
        }
        std::fs::remove_dir_all(dir).expect("cleanup temp dir");
    }

    #[tokio::test]
    async fn pending_resume_init_mismatch_or_missing_discards_handoff_and_blocks_chat_history() {
        use std::os::unix::fs::PermissionsExt;

        for (label, init_meta) in [
            (
                "mismatch",
                r#"{"antigravity":{"account":{"subject":"acct-beta","organization":"org-one"}}}"#,
            ),
            ("missing", "{}"),
        ] {
            let dir =
                std::env::temp_dir().join(format!("af-acp-init-{label}-{}", uuid::Uuid::new_v4()));
            std::fs::create_dir_all(&dir).expect("temp dir");
            let calls = dir.join("calls");
            let script = dir.join("agy");
            std::fs::write(
                &script,
                r#"#!/bin/sh
while IFS= read -r line; do
  id=$(printf '%s' "$line" | sed -n 's/^{"jsonrpc":"2.0","id":\([0-9]*\),.*/\1/p')
  case "$line" in
    *'"method":"initialize"'*)
      printf '{"jsonrpc":"2.0","id":%s,"result":{"protocolVersion":1,"_meta":__META__,"agentCapabilities":{"loadSession":true,"sessionCapabilities":{"resume":{},"close":{}}}}}\n' "$id" ;;
    *'"method":"session/resume"'*)
      sid="conv-1"
      printf 'resume\n' >> '__CALLS__'
      printf '{"jsonrpc":"2.0","id":%s,"result":{"sessionId":"conv-1"}}\n' "$id" ;;
    *'"method":"session/new"'*)
      sid="fresh-1"
      printf 'new\n' >> '__CALLS__'
      printf '{"jsonrpc":"2.0","id":%s,"result":{"sessionId":"fresh-1"}}\n' "$id" ;;
    *'"method":"session/prompt"'*)
      case "$line" in
        *'[Previous Conversation Handoff]'*) printf 'handoff\n' >> '__CALLS__' ;;
      esac
      printf '{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"%s","update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"ok"}}}}\n' "$sid"
      printf '{"jsonrpc":"2.0","id":%s,"result":{"stopReason":"end_turn"}}\n' "$id" ;;
    *'"method":"session/close"'*)
      printf '{"jsonrpc":"2.0","id":%s,"result":{}}\n' "$id"
      exit 0 ;;
  esac
done
"#
                .replace("__META__", init_meta)
                .replace("__CALLS__", &calls.display().to_string()),
            )
            .expect("write mock");
            std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755))
                .expect("chmod mock");

            let host = crate::providers::agy_sandbox_profile::AgyPmSandboxHostContext {
                data_dir: Some(dir.clone()),
                ..Default::default()
            };
            let records = AgyProvenanceUsageCache::default();
            let expected = AgyAccountIdentity {
                subject: "acct-alpha".to_string(),
                organization: Some("org-one".to_string()),
                source: AgyIdentitySource::AcpSession,
            };
            let mut turn_plan = plan(ToolProfile::WriteWorker);
            turn_plan.permission_policy = TurnPermissionPolicy::WorkspaceAutoEdit;
            turn_plan.resume_session_id = Some("conv-1".to_string());
            turn_plan.fallback_prompt = Some("[Previous Conversation Handoff] secret".to_string());
            let chat_id = format!("chat-init-{label}");

            let mut cmd = Command::new(&script);
            cmd.args(AGY_ACP_ARGS);
            let out = run_agy_acp_turn(
                cmd,
                AcpTurnRequest {
                    plan: &turn_plan,
                    cwd: &dir,
                    heartbeat_interval: Duration::from_secs(5),
                    usage_sink: None,
                    file_sink: None,
                    evidence_sink: None,
                    launch_gate: None,
                    cancel_rx: None,
                    tool_approval: None,
                    live_progress: None,
                    sandbox_host: Some(&host),
                    clear_inherited_env: false,
                    auth_records: &records,
                    chat_id: Some(chat_id.clone()),
                    cli_process_tracker: None,
                    expected_session_identity: Some(expected),
                    disabled_providers: &[],
                },
                |_| {},
            )
            .await
            .expect("fresh session without handoff succeeds");
            assert_eq!(out.parsed.text, "ok");

            let recorded_calls: Vec<String> = std::fs::read_to_string(&calls)
                .expect("read calls")
                .lines()
                .map(ToString::to_string)
                .collect();
            assert_eq!(recorded_calls, ["new"], "{label}");
            let abs_dir = absolute_cwd(&dir);
            assert!(
                records
                    .acp_sessions()
                    .is_history_blocked(&format!("{}:conv-1", abs_dir.display()))
            );
            assert!(
                records
                    .acp_sessions()
                    .is_history_blocked(&format!("{}:fresh-1", abs_dir.display()))
            );
            assert!(records.acp_sessions().is_chat_history_blocked(&chat_id));
            std::fs::remove_dir_all(dir).expect("cleanup temp dir");
        }
    }

    #[tokio::test]
    async fn rpc_error_data_is_extracted_as_plain_text_on_fatal_failure() {
        use std::os::unix::fs::PermissionsExt;

        let dir = std::env::temp_dir().join(format!("af-acp-errdata-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).expect("temp dir");
        let script = dir.join("agy");
        std::fs::write(
            &script,
            r#"#!/bin/sh
while IFS= read -r line; do
  id=$(printf '%s' "$line" | sed -n 's/^{"jsonrpc":"2.0","id":\([0-9]*\),.*/\1/p')
  case "$line" in
    *'"method":"initialize"'*)
      printf '{"jsonrpc":"2.0","id":%s,"result":{"protocolVersion":1}}\n' "$id" ;;
    *'"method":"session/new"'*)
      printf '{"jsonrpc":"2.0","id":%s,"result":{"sessionId":"err-data-1"}}\n' "$id" ;;
    *'"method":"session/prompt"'*)
      printf '{"jsonrpc":"2.0","id":%s,"error":{"code":-32000,"message":"Request rejected","data":{"reason":"quota exceeded for model","resetsAt":"2026-12-01T10:00:00Z"}}}\n' "$id" ;;
    *'"method":"session/close"'*)
      printf '{"jsonrpc":"2.0","id":%s,"result":{}}\n' "$id"
      exit 0 ;;
  esac
done
"#,
        )
        .expect("write mock");
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755))
            .expect("chmod mock");

        let mut cmd = Command::new(&script);
        cmd.args(["acp", "--stdio", "--process-per-session"]);
        let err = run_agy_acp_turn(
            cmd,
            AcpTurnRequest {
                plan: &plan(ToolProfile::WriteWorker),
                cwd: &dir,
                heartbeat_interval: Duration::from_secs(5),
                usage_sink: None,
                file_sink: None,
                evidence_sink: None,
                launch_gate: None,
                cancel_rx: None,
                tool_approval: None,
                live_progress: None,
                sandbox_host: None,
                clear_inherited_env: false,
                auth_records: &AgyProvenanceUsageCache::default(),
                chat_id: None,
                cli_process_tracker: None,
                expected_session_identity: None,
                disabled_providers: &[],
            },
            |_| {},
        )
        .await
        .err()
        .expect("rpc error must fail turn");
        assert_eq!(err.code, "usage_limit_reached");
        assert_eq!(err.resets_at.as_deref(), Some("2026-12-01T10:00:00.000Z"));
        assert!(err.message.contains("quota exceeded for model"));
        assert!(!err.message.contains('{') && !err.message.contains('}'));

        let secret_data = json!({
            "token": "ghp_synthetic_secret_123",
            "password": "synthetic-password-456",
            "note": "visible context"
        });
        let redacted_plain = extract_rpc_error_data_text(Some(&secret_data)).expect("data text");
        assert!(!redacted_plain.contains("ghp_synthetic_secret_123"));
        assert!(!redacted_plain.contains("synthetic-password-456"));
        assert!(redacted_plain.contains("[REDACTED"));
        assert!(redacted_plain.contains("note: visible context"));

        let nested_secret = json!({
            "details": {
                "apiKey": "sk_synthetic_secret_789",
                "field": "thought_level"
            }
        });
        let nested_plain = extract_rpc_error_data_text(Some(&nested_secret)).expect("nested");
        assert!(!nested_plain.contains("sk_synthetic_secret_789"));
        assert!(nested_plain.contains("[REDACTED"));
        assert!(nested_plain.contains("field: thought_level"));

        let oversized_data = json!({
            "reason": "r".repeat(MAX_ACP_ERROR_CHARS * 2),
            "detail": "d".repeat(MAX_ACP_ERROR_CHARS)
        });
        let bounded = extract_rpc_error_data_text(Some(&oversized_data)).expect("bounded");
        assert!(bounded.chars().count() <= MAX_ACP_ERROR_CHARS);

        std::fs::remove_dir_all(dir).expect("cleanup");
    }

    #[test]
    fn full_bypass_allows_all_valid_tools_while_preserving_inactive_session_and_invalid_guards() {
        let only_always = json!({
            "sessionId": "acp-full-1",
            "toolCall": { "toolCallId": "edit-1", "kind": "edit" },
            "options": [{ "optionId": "always", "kind": "allow_always" }]
        });
        assert_eq!(
            permission_outcome_for_policy(
                ToolProfile::WriteWorker,
                TurnPermissionPolicy::WorkspaceAutoEdit,
                &only_always
            ),
            json!({ "outcome": "cancelled" })
        );
        assert_eq!(
            permission_outcome_for_policy(
                ToolProfile::WriteWorker,
                TurnPermissionPolicy::FullBypass,
                &only_always
            ),
            json!({ "outcome": "selected", "optionId": "always" })
        );
        assert_eq!(
            permission_outcome_for_policy(
                ToolProfile::ReadOnlyExplorer,
                TurnPermissionPolicy::FullBypass,
                &only_always
            ),
            json!({ "outcome": "cancelled" })
        );

        let missing_id = json!({
            "sessionId": "acp-full-1",
            "toolCall": { "toolCallId": "   ", "kind": "execute" },
            "options": [
                { "optionId": "allow-1", "kind": "allow_once" },
                { "optionId": "reject-1", "kind": "reject_once" }
            ]
        });
        assert_eq!(
            permission_outcome_for_policy(
                ToolProfile::WriteWorker,
                TurnPermissionPolicy::FullBypass,
                &missing_id
            ),
            json!({ "outcome": "selected", "optionId": "reject-1" })
        );

        let mut state = TurnState::new(
            ToolProfile::WriteWorker,
            UsageSnapshotSink::default(),
            Duration::from_secs(10),
            |_| {},
        );
        state.permission_policy = TurnPermissionPolicy::FullBypass;
        state.session_id = Some("acp-full-1".to_string());
        let valid_req = json!({
            "sessionId": "acp-full-1",
            "toolCall": { "toolCallId": "exec-1", "kind": "execute" },
            "options": [
                { "optionId": "allow-1", "kind": "allow_once" },
                { "optionId": "reject-1", "kind": "reject_once" }
            ]
        });
        let inactive_rep: Value = serde_json::from_str(&state.answer_request(
            &json!(1),
            "session/request_permission",
            &valid_req,
        ))
        .unwrap();
        assert_eq!(
            inactive_rep["result"]["outcome"],
            json!({ "outcome": "selected", "optionId": "reject-1" })
        );

        state.capture_updates = true;
        let foreign_req = json!({
            "sessionId": "wrong-session",
            "toolCall": { "toolCallId": "exec-2", "kind": "execute" },
            "options": [
                { "optionId": "allow-1", "kind": "allow_once" },
                { "optionId": "reject-1", "kind": "reject_once" }
            ]
        });
        let foreign_rep: Value = serde_json::from_str(&state.answer_request(
            &json!(2),
            "session/request_permission",
            &foreign_req,
        ))
        .unwrap();
        assert_eq!(
            foreign_rep["result"]["outcome"],
            json!({ "outcome": "selected", "optionId": "reject-1" })
        );

        let active_rep: Value = serde_json::from_str(&state.answer_request(
            &json!(3),
            "session/request_permission",
            &valid_req,
        ))
        .unwrap();
        assert_eq!(
            active_rep["result"]["outcome"],
            json!({ "outcome": "selected", "optionId": "allow-1" })
        );
    }

    #[tokio::test]
    async fn lookup_mcp_tools_are_rejected_on_no_tools_and_allowed_only_on_readonly_explorer() {
        let server =
            RoutingMcpServer::start(RoutingToolset::Room(crate::agy_routing::RoomRouteSpec {
                enable_room_route: true,
                handoff_targets: vec!["bot-b".to_string()],
                allow_complete: false,
                allow_summary: false,
                allow_readonly_lookup: true,
                allow_action_proposal: true,
                grounding: None,
            }))
            .await
            .expect("start mcp server");

        let make_perm_req = |tool_name: &str| {
            json!({
                "sessionId": "acp-mcp-perm",
                "toolCall": {
                    "toolCallId": format!("call-{tool_name}"),
                    "kind": "fetch",
                    "_meta": {
                        "is_mcp_tool_call": true,
                        "mcp": { "server": "afdesk", "tool": tool_name }
                    }
                },
                "options": [
                    { "optionId": "allow-once", "kind": "allow_once" },
                    { "optionId": "reject-once", "kind": "reject_once" }
                ]
            })
        };

        let mut no_tools_state = TurnState::new(
            ToolProfile::NoTools,
            UsageSnapshotSink::default(),
            Duration::from_secs(10),
            |_| {},
        );
        no_tools_state.session_id = Some("acp-mcp-perm".to_string());
        no_tools_state.capture_updates = true;
        no_tools_state.routing = Some(RoutingAttachment::new(&server));

        for control_tool in ["room_route", "propose_next_actions"] {
            let reply: Value = serde_json::from_str(&no_tools_state.answer_request(
                &json!(1),
                "session/request_permission",
                &make_perm_req(control_tool),
            ))
            .expect("json reply");
            assert_eq!(
                reply["result"]["outcome"],
                json!({ "outcome": "selected", "optionId": "allow-once" }),
                "NoTools must allow control tool {control_tool}"
            );
        }
        for lookup_tool in ["web_fetch_readonly", "github_read_repo_activity"] {
            let reply: Value = serde_json::from_str(&no_tools_state.answer_request(
                &json!(2),
                "session/request_permission",
                &make_perm_req(lookup_tool),
            ))
            .expect("json reply");
            assert_eq!(
                reply["result"]["outcome"],
                json!({ "outcome": "selected", "optionId": "reject-once" }),
                "NoTools must reject lookup tool {lookup_tool}"
            );
        }

        let mut readonly_state = TurnState::new(
            ToolProfile::ReadOnlyExplorer,
            UsageSnapshotSink::default(),
            Duration::from_secs(10),
            |_| {},
        );
        readonly_state.session_id = Some("acp-mcp-perm".to_string());
        readonly_state.capture_updates = true;
        readonly_state.routing = Some(RoutingAttachment::new(&server));

        for lookup_tool in ["web_fetch_readonly", "github_read_repo_activity"] {
            let reply: Value = serde_json::from_str(&readonly_state.answer_request(
                &json!(3),
                "session/request_permission",
                &make_perm_req(lookup_tool),
            ))
            .expect("json reply");
            assert_eq!(
                reply["result"]["outcome"],
                json!({ "outcome": "selected", "optionId": "allow-once" }),
                "ReadOnlyExplorer must allow lookup tool {lookup_tool}"
            );
        }
    }

    #[test]
    fn session_work_items_mcp_permission_allows_only_three_tools_in_readonly_and_rejects_no_tools_and_unattended()
     {
        let attachment = SessionWorkItemsMcpAttachment {
            url: "http://127.0.0.1:45123/mcp".to_string(),
            token: "unit-test-token".to_string(),
            server_name: crate::mcp_contract::SESSION_WORK_ITEMS_MCP_SERVER_NAME.to_string(),
            token_env_var: crate::mcp_contract::SESSION_WORK_ITEMS_TOKEN_ENV_VAR.to_string(),
            allowed_tool_names: crate::mcp_contract::SESSION_WORK_ITEMS_MCP_TOOLS
                .iter()
                .map(|tool| (*tool).to_string())
                .collect(),
            mcp_config_path: None,
        };
        let make_perm_req = |server: &str, tool: &str| {
            json!({
                "sessionId": "acp-wi-perm",
                "toolCall": {
                    "toolCallId": format!("call-{server}-{tool}"),
                    "kind": "other",
                    "_meta": {
                        "is_mcp_tool_call": true,
                        "mcp": { "server": server, "tool": tool }
                    }
                },
                "options": [
                    { "optionId": "allow-once", "kind": "allow_once" },
                    { "optionId": "reject-once", "kind": "reject_once" }
                ]
            })
        };

        let mut readonly_state = TurnState::new(
            ToolProfile::ReadOnlyExplorer,
            UsageSnapshotSink::default(),
            Duration::from_secs(10),
            |_| {},
        );
        readonly_state.permission_policy = TurnPermissionPolicy::ReadOnly;
        readonly_state.session_id = Some("acp-wi-perm".to_string());
        readonly_state.capture_updates = true;
        readonly_state.session_work_items_mcp = Some(attachment.clone());

        for tool in crate::mcp_contract::SESSION_WORK_ITEMS_MCP_TOOLS {
            let reply: Value = serde_json::from_str(&readonly_state.answer_request(
                &json!(1),
                "session/request_permission",
                &make_perm_req(
                    crate::mcp_contract::SESSION_WORK_ITEMS_MCP_SERVER_NAME,
                    tool,
                ),
            ))
            .expect("json reply");
            assert_eq!(
                reply["result"]["outcome"],
                json!({ "outcome": "selected", "optionId": "allow-once" }),
                "ReadOnly must allow afdesk_work_items tool {tool}"
            );
        }

        let same_server_other_tool: Value = serde_json::from_str(&readonly_state.answer_request(
            &json!(2),
            "session/request_permission",
            &make_perm_req(
                crate::mcp_contract::SESSION_WORK_ITEMS_MCP_SERVER_NAME,
                "desk_bots_estop",
            ),
        ))
        .expect("json reply");
        assert_eq!(
            same_server_other_tool["result"]["outcome"],
            json!({ "outcome": "selected", "optionId": "reject-once" }),
            "ReadOnly must reject non-allowlisted tool on afdesk_work_items"
        );

        let foreign_server_tool: Value = serde_json::from_str(&readonly_state.answer_request(
            &json!(3),
            "session/request_permission",
            &make_perm_req(
                "other_mcp_server",
                crate::mcp_contract::MCP_TOOL_WORK_ITEMS_LIST,
            ),
        ))
        .expect("json reply");
        assert_eq!(
            foreign_server_tool["result"]["outcome"],
            json!({ "outcome": "selected", "optionId": "reject-once" }),
            "ReadOnly must reject tool on foreign MCP server"
        );

        let server = crate::mcp_contract::SESSION_WORK_ITEMS_MCP_SERVER_NAME;
        let listed = crate::mcp_contract::MCP_TOOL_WORK_ITEMS_LIST;
        let called = format!("mcp_{server}_{listed}");
        for (tool_call, answer) in [
            (json!({ "name": called }), "allow-once"),
            (
                json!({ "name": called, "_meta": { "antigravity": {} } }),
                "allow-once",
            ),
            (
                json!({ "name": format!("mcp_{server}_desk_bots_estop") }),
                "reject-once",
            ),
            (
                json!({ "name": format!("mcp_other_{listed}") }),
                "reject-once",
            ),
            (json!({ "name": listed }), "reject-once"),
            (
                json!({ "name": "run_command", "title": called, "rawInput": { "name": called } }),
                "reject-once",
            ),
            (
                json!({ "name": called, "_meta": { "is_mcp_tool_call": false } }),
                "reject-once",
            ),
            (
                json!({ "name": called, "_meta": { "mcp": { "server": "other", "tool": listed } } }),
                "reject-once",
            ),
        ] {
            let mut request = make_perm_req(server, listed);
            request["toolCall"] = tool_call;
            request["toolCall"]["toolCallId"] = json!("call-1");
            request["toolCall"]["kind"] = json!("other");
            let reply: Value = serde_json::from_str(&readonly_state.answer_request(
                &json!(4),
                "session/request_permission",
                &request,
            ))
            .expect("json reply");
            assert_eq!(
                reply["result"]["outcome"],
                json!({ "outcome": "selected", "optionId": answer }),
                "{request}"
            );
        }

        readonly_state.skill_mcp = Some(crate::providers::SkillMcpAttachment {
            server_name: crate::skill_mcp::SKILL_MCP_SERVER_NAME.to_string(),
            command: "af-desk-server".into(),
            args: Vec::new(),
            allowed_tool_names: vec!["skills_list".to_string()],
            mcp_config_path: None,
        });
        let labelled = json!({
            "is_mcp_tool_call": true,
            "mcp": { "server": "af_skills", "tool": "skills_list" }
        });
        for (external, name, meta, answer) in [
            ("docs", "mcp_af_skills_skills_list", None, "allow-once"),
            ("af", "mcp_af_skills_skills_list", None, "reject-once"),
            (
                "af",
                "mcp_af_skills_skills_list",
                Some(&labelled),
                "allow-once",
            ),
            ("afdesk-work", called.as_str(), None, "reject-once"),
            ("af", called.as_str(), None, "allow-once"),
        ] {
            readonly_state.external_mcp = Some(ExternalMcpAttachment {
                servers: vec![crate::providers::ExternalMcpServer {
                    install_id: external.to_string(),
                    server_name: external.to_string(),
                    display_name: external.to_string(),
                    risk_tier: "mutating_requires_approval".to_string(),
                    discovered_tool_names: Vec::new(),
                    transport: crate::providers::ExternalMcpTransport::Stdio {
                        command: "npx".to_string(),
                        args: Vec::new(),
                        env: Default::default(),
                        secret_env_keys: Vec::new(),
                        cwd: None,
                    },
                }],
                mcp_config_path: None,
            });
            let mut request = make_perm_req(server, listed);
            request["toolCall"] = json!({ "toolCallId": "call-1", "kind": "other", "name": name });
            if let Some(meta) = meta {
                request["toolCall"]["_meta"] = meta.clone();
            }
            let reply: Value = serde_json::from_str(&readonly_state.answer_request(
                &json!(5),
                "session/request_permission",
                &request,
            ))
            .expect("json reply");
            assert_eq!(
                reply["result"]["outcome"],
                json!({ "outcome": "selected", "optionId": answer }),
                "{external}: {request}"
            );
        }
        readonly_state.skill_mcp = None;
        readonly_state.external_mcp = None;

        let init_http = json!({
            "agentCapabilities": { "mcpCapabilities": { "http": true } }
        });
        let ro_fields = readonly_state
            .build_session_mcp_fields(&init_http)
            .expect("readonly session mcp fields");
        assert_eq!(
            ro_fields["mcpServers"].as_array().map(Vec::len),
            Some(1),
            "ReadOnly attended state attaches afdesk_work_items"
        );

        for (profile, policy, label) in [
            (
                ToolProfile::NoTools,
                TurnPermissionPolicy::ReadOnly,
                "NoTools+ReadOnly",
            ),
            (
                ToolProfile::NoTools,
                TurnPermissionPolicy::UnattendedReject,
                "NoTools+UnattendedReject",
            ),
            (
                ToolProfile::WriteWorker,
                TurnPermissionPolicy::UnattendedReject,
                "WriteWorker+UnattendedReject",
            ),
        ] {
            let mut restricted = TurnState::new(
                profile,
                UsageSnapshotSink::default(),
                Duration::from_secs(10),
                |_| {},
            );
            restricted.permission_policy = policy;
            restricted.session_id = Some("acp-wi-perm".to_string());
            restricted.capture_updates = true;
            restricted.session_work_items_mcp = Some(attachment.clone());

            for tool in crate::mcp_contract::SESSION_WORK_ITEMS_MCP_TOOLS {
                let reply: Value = serde_json::from_str(&restricted.answer_request(
                    &json!(4),
                    "session/request_permission",
                    &make_perm_req(
                        crate::mcp_contract::SESSION_WORK_ITEMS_MCP_SERVER_NAME,
                        tool,
                    ),
                ))
                .expect("json reply");
                assert_eq!(
                    reply["result"]["outcome"],
                    json!({ "outcome": "selected", "optionId": "reject-once" }),
                    "{label} must reject afdesk_work_items tool {tool}"
                );
            }

            let fields = restricted
                .build_session_mcp_fields(&init_http)
                .expect("restricted session mcp fields");
            assert_eq!(
                fields["mcpServers"].as_array().map(Vec::len),
                Some(0),
                "{label} must omit afdesk_work_items from session/new mcpServers"
            );
        }
    }

    #[test]
    fn external_mcp_in_agy_respects_capabilities_and_permission_boundaries() {
        let mut headers = std::collections::BTreeMap::new();
        headers.insert(
            "Authorization".to_string(),
            "Bearer ext-http-secret-999".to_string(),
        );
        let attachment = ExternalMcpAttachment {
            servers: vec![
                crate::providers::ExternalMcpServer {
                    install_id: "ext-stdio".into(),
                    server_name: "ext-stdio".into(),
                    display_name: "Ext Stdio".into(),
                    risk_tier: "read_only".into(),
                    discovered_tool_names: vec!["ro_search".into()],
                    transport: crate::providers::ExternalMcpTransport::Stdio {
                        command: "npx".into(),
                        args: vec!["-y".into(), "pkg@1.0.0".into()],
                        env: Default::default(),
                        secret_env_keys: Vec::new(),
                        cwd: None,
                    },
                },
                crate::providers::ExternalMcpServer {
                    install_id: "ext-http".into(),
                    server_name: "ext-http".into(),
                    display_name: "Ext HTTP".into(),
                    risk_tier: "mutating_requires_approval".into(),
                    discovered_tool_names: vec!["write_issue".into()],
                    transport: crate::providers::ExternalMcpTransport::Http {
                        transport_kind: crate::providers::ExternalMcpHttpKind::StreamableHttp,
                        url: "https://mcp.example.com/mcp".into(),
                        headers,
                        secret_header_keys: vec!["Authorization".into()],
                    },
                },
            ],
            mcp_config_path: None,
        };
        let mut supervised = TurnState::new(
            ToolProfile::WriteWorker,
            UsageSnapshotSink::default(),
            Duration::from_secs(10),
            |_| {},
        );
        supervised.permission_policy = TurnPermissionPolicy::Supervised;
        supervised.external_mcp = Some(attachment.clone());
        let init_http =
            json!({ "agentCapabilities": { "mcpCapabilities": { "http": true, "sse": false } } });
        let init_no_http =
            json!({ "agentCapabilities": { "mcpCapabilities": { "http": false, "sse": false } } });
        assert_eq!(
            supervised.build_session_mcp_fields(&init_http).unwrap()["mcpServers"]
                .as_array()
                .map(Vec::len),
            Some(2)
        );
        let no_http_fields = supervised.build_session_mcp_fields(&init_no_http).unwrap();
        assert_eq!(no_http_fields["mcpServers"].as_array().unwrap().len(), 1);
        assert_eq!(no_http_fields["mcpServers"][0]["name"], "ext-stdio");
        for (profile, policy) in [
            (ToolProfile::NoTools, TurnPermissionPolicy::ReadOnly),
            (
                ToolProfile::ReadOnlyExplorer,
                TurnPermissionPolicy::ReadOnly,
            ),
            (
                ToolProfile::WriteWorker,
                TurnPermissionPolicy::UnattendedReject,
            ),
        ] {
            let mut blocked = TurnState::new(
                profile,
                UsageSnapshotSink::default(),
                Duration::from_secs(10),
                |_| {},
            );
            blocked.permission_policy = policy;
            blocked.external_mcp = Some(attachment.clone());
            assert_eq!(
                blocked.build_session_mcp_fields(&init_http).unwrap()["mcpServers"]
                    .as_array()
                    .map(Vec::len),
                Some(0)
            );
        }
    }

    #[tokio::test]
    async fn drive_turn_sends_acp_image_blocks_when_supported_and_adds_dir() {
        let root =
            std::env::temp_dir().join(format!("af-agy-acp-img-{}", af_desk_db::write::new_uuid()));
        let att_dir = root.join("chat-attachments").join("sessions").join("s1");
        std::fs::create_dir_all(&att_dir).expect("att dir");
        let png_bytes = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 7, 8, 9, 10];
        let png_path = att_dir.join("img-1-screen.png");
        std::fs::write(&png_path, png_bytes).expect("write png");

        let saved = SavedChatAttachment {
            id: "img-1".to_string(),
            name: "screen.png".to_string(),
            mime_type: "image/png".to_string(),
            size_bytes: png_bytes.len(),
            path: png_path.clone(),
            is_image: true,
            image_number: Some(1),
        };

        let (inv, plan_with_img) = launch_agy(
            ToolProfile::ReadOnlyExplorer,
            BTreeMap::new(),
            std::slice::from_ref(&saved),
        );
        assert_eq!(plan_with_img.attachments, vec![saved.clone()]);
        assert!(
            inv.args
                .windows(2)
                .any(|w| w[0] == "--add-dir" && w[1] == att_dir.display().to_string()),
            "agy invocation must pass --add-dir for attachments dir: {:?}",
            inv.args
        );

        let blocks_supported = build_acp_prompt_blocks(
            &plan_with_img.prompt,
            &plan_with_img.attachments,
            true,
            &[root.join("chat-attachments")],
        )
        .await
        .expect("prompt blocks supported");
        assert_eq!(blocks_supported.len(), 2);
        assert_eq!(blocks_supported[0]["type"], "text");
        assert!(
            blocks_supported[0]["text"]
                .as_str()
                .unwrap_or_default()
                .contains(&png_path.display().to_string())
        );
        assert!(has_one_inline_image(&blocks_supported));
        assert!(!has_one_inline_image(&blocks_supported[..1]));
        assert_eq!(blocks_supported[1]["type"], "image");
        assert_eq!(blocks_supported[1]["mimeType"], "image/png");
        assert_eq!(blocks_supported[1]["data"], encode_base64(&png_bytes));

        let blocks_unsupported = build_acp_prompt_blocks(
            &plan_with_img.prompt,
            &plan_with_img.attachments,
            false,
            &[root.join("chat-attachments")],
        )
        .await
        .expect("prompt blocks unsupported");
        assert_eq!(blocks_unsupported.len(), 1);
        assert_eq!(blocks_unsupported[0]["type"], "text");

        let caps_yes = AgentCapabilities::from_init(&json!({
            "agentCapabilities": {
                "promptCapabilities": { "image": true }
            }
        }));
        assert!(caps_yes.can_image_prompt);
        let caps_no = AgentCapabilities::from_init(&json!({
            "agentCapabilities": {
                "promptCapabilities": { "image": false }
            }
        }));
        assert!(!caps_no.can_image_prompt);

        let mut required_plan = plan(ToolProfile::NoTools);
        required_plan.require_inline_image = true;
        required_plan.attachments = plan_with_img.attachments.clone();
        let verified = build_verified_acp_prompt_blocks(
            &required_plan.prompt,
            &required_plan,
            true,
            &[root.join("chat-attachments")],
            None,
        )
        .await
        .expect("verified inline image");
        assert!(has_one_inline_image(&verified));
        let no_vision = build_verified_acp_prompt_blocks(
            &required_plan.prompt,
            &required_plan,
            false,
            &[root.join("chat-attachments")],
            None,
        )
        .await
        .expect_err("non-vision model must fail before prompt");
        assert!(
            matches!(no_vision, AcpFailure::InvalidVisualDecision(ref msg) if msg.contains("그림을 볼 수 있는 모델") && !msg.contains("Antigravity")),
            "expected InvalidVisualDecision excluding failed provider: {no_vision:?}"
        );
        let outside = build_verified_acp_prompt_blocks(
            &required_plan.prompt,
            &required_plan,
            true,
            &[root.join("other-root")],
            None,
        )
        .await
        .expect_err("outside allowed root must be rejected");
        assert!(matches!(outside, AcpFailure::InvalidVisualDecision(_)));
        #[cfg(unix)]
        {
            let link_path = att_dir.join("link.png");
            std::os::unix::fs::symlink(&png_path, &link_path).expect("symlink");
            let mut link_plan = required_plan.clone();
            link_plan.attachments[0].path = link_path;
            let symlink_err = build_verified_acp_prompt_blocks(
                &link_plan.prompt,
                &link_plan,
                true,
                &[root.join("chat-attachments")],
                None,
            )
            .await
            .expect_err("symlink image must be rejected");
            assert!(matches!(symlink_err, AcpFailure::InvalidVisualDecision(_)));
        }

        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn build_acp_prompt_blocks_fails_closed_on_missing_or_empty_numbered_image() {
        let root =
            std::env::temp_dir().join(format!("af-agy-fail-closed-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root).expect("dir");
        let missing = SavedChatAttachment {
            id: "m1".to_string(),
            name: "missing.png".to_string(),
            mime_type: "image/png".to_string(),
            size_bytes: 10,
            path: root.join("missing.png"),
            is_image: true,
            image_number: Some(1),
        };
        let second_path = root.join("second.png");
        std::fs::write(&second_path, b"png").expect("second");
        let second = SavedChatAttachment {
            id: "s2".to_string(),
            name: "second.png".to_string(),
            mime_type: "image/png".to_string(),
            size_bytes: 3,
            path: second_path,
            is_image: true,
            image_number: Some(2),
        };
        let err =
            build_acp_prompt_blocks("check", &[missing, second.clone()], true, &[root.clone()])
                .await
                .expect_err("missing numbered image must fail closed");
        assert!(format!("{err:?}").contains("#1"));

        let empty_path = root.join("empty.png");
        std::fs::write(&empty_path, b"").expect("empty");
        let empty = SavedChatAttachment {
            id: "e1".to_string(),
            name: "empty.png".to_string(),
            mime_type: "image/png".to_string(),
            size_bytes: 0,
            path: empty_path,
            is_image: true,
            image_number: Some(1),
        };
        let err_empty = build_acp_prompt_blocks("check", &[empty, second], true, &[root.clone()])
            .await
            .expect_err("empty numbered image must fail closed");
        assert!(format!("{err_empty:?}").contains("#1"));

        let _ = std::fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[test]
    fn bot_workspace_write_protected_names_hold_for_canonical_absolute_targets() {
        let root = std::fs::canonicalize(std::env::temp_dir())
            .expect("temp")
            .join(format!("agy-bww-literal-{}", uuid::Uuid::new_v4()));
        let real = root.join("real_ws");
        let meta = real.join("gitmeta");
        std::fs::create_dir_all(real.join("src")).expect("real ws");
        std::fs::create_dir_all(meta.join("hooks")).expect("meta");
        std::os::unix::fs::symlink(&meta, real.join(".git")).expect(".git symlink");
        let link = root.join("link_ws");
        std::os::unix::fs::symlink(&real, &link).expect("workspace symlink");

        let options = json!([
            { "optionId": "allow", "kind": "allow_once" },
            { "optionId": "reject", "kind": "reject_once" }
        ]);
        let outcome = |base: &Path, target: &Path| -> String {
            let req = json!({
                "toolCall": {
                    "toolCallId": "tc-literal",
                    "kind": "edit",
                    "rawInput": { "path": target.display().to_string() }
                },
                "options": options
            });
            permission_outcome_for_policy_with_context(
                ToolProfile::ReadOnlyExplorer,
                TurnPermissionPolicy::BotWorkspaceWrite,
                &req,
                Some(base),
                &[],
                false,
                false,
            )["optionId"]
                .as_str()
                .unwrap_or_default()
                .to_string()
        };

        assert_eq!(
            outcome(&link, &real.join(".git/hooks/x")),
            "reject",
            "canonical-absolute target whose .git entry resolves to another name"
        );
        assert_eq!(
            outcome(&real, &real.join("src/app.rs")),
            "allow",
            "ordinary file stays writable"
        );
        std::fs::create_dir_all(root.join("other")).expect("other");
        assert_eq!(
            outcome(&real, &root.join("other/../real_ws/.git/hooks/pre-commit")),
            "reject",
            "dot-dot detour must not hide a protected name behind a .git symlink"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[test]
    fn bot_workspace_write_delete_and_move_of_directory_holding_protected_entry_rejected() {
        let root = std::env::temp_dir().join(format!("agy-bww-dirwalk-{}", uuid::Uuid::new_v4()));
        let workspace = root.join("workspace");
        for dir in [
            workspace.join("vendor/pkg/.GIT"),
            workspace.join("plain/inner"),
            workspace.join("agentdir/deep/.agent-flow"),
        ] {
            std::fs::create_dir_all(dir).expect("mkdir");
        }
        std::fs::write(workspace.join("plain/inner/a.txt"), "x").expect("file");
        let options = json!([
            { "optionId": "allow", "kind": "allow_once" },
            { "optionId": "reject", "kind": "reject_once" }
        ]);
        let outcome = |kind: &str, target: &str| -> String {
            let req = json!({
                "toolCall": {
                    "toolCallId": "tc-dirwalk",
                    "kind": kind,
                    "rawInput": { "path": target }
                },
                "options": options
            });
            permission_outcome_for_policy_with_context(
                ToolProfile::ReadOnlyExplorer,
                TurnPermissionPolicy::BotWorkspaceWrite,
                &req,
                Some(&workspace),
                &[],
                false,
                false,
            )["optionId"]
                .as_str()
                .unwrap_or_default()
                .to_string()
        };
        for kind in ["delete", "move"] {
            assert_eq!(outcome(kind, "vendor"), "reject", "{kind} vendor");
            assert_eq!(outcome(kind, "agentdir"), "reject", "{kind} agentdir");
            assert_eq!(outcome(kind, "plain"), "allow", "{kind} plain");
        }
        assert_eq!(outcome("edit", "vendor/pkg/file.txt"), "allow");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[test]
    fn bot_workspace_write_directory_walk_covers_literal_path_and_never_follows_links() {
        let root = std::fs::canonicalize(std::env::temp_dir())
            .expect("temp")
            .join(format!("agy-bww-linkwalk-{}", uuid::Uuid::new_v4()));
        let workspace = root.join("workspace");
        for dir in [
            workspace.join("vendor/pkg/.git"),
            workspace.join("node_modules/.pnpm/foo@1/node_modules/foo"),
            workspace.join("plain/inner"),
            workspace.join("holder"),
            workspace.join("vendor/other/pkg"),
            root.join("sibling"),
        ] {
            std::fs::create_dir_all(dir).expect("mkdir");
        }
        std::os::unix::fs::symlink(
            ".pnpm/foo@1/node_modules/foo",
            workspace.join("node_modules/foo"),
        )
        .expect("pnpm link");
        std::os::unix::fs::symlink("..", workspace.join("plain/loop")).expect("cycle link");
        std::os::unix::fs::symlink("../vendor", workspace.join("plain/to_vendor"))
            .expect("link to vendor");
        std::os::unix::fs::symlink("../plain", workspace.join("holder/.git")).expect(".git link");
        std::os::unix::fs::symlink("vendor", workspace.join("lnk")).expect("lnk");
        let options = json!([
            { "optionId": "allow", "kind": "allow_once" },
            { "optionId": "reject", "kind": "reject_once" }
        ]);
        let outcome = |kind: &str, target: &str| -> String {
            let req = json!({
                "toolCall": {
                    "toolCallId": "tc-linkwalk",
                    "kind": kind,
                    "rawInput": { "path": target }
                },
                "options": options
            });
            permission_outcome_for_policy_with_context(
                ToolProfile::ReadOnlyExplorer,
                TurnPermissionPolicy::BotWorkspaceWrite,
                &req,
                Some(&workspace),
                &[],
                false,
                false,
            )["optionId"]
                .as_str()
                .unwrap_or_default()
                .to_string()
        };
        for kind in ["delete", "move", "edit", "write"] {
            assert_eq!(
                outcome(kind, "node_modules/foo/../../../outside.txt"),
                "reject",
                "{kind} literal path escaping the workspace through a link"
            );
        }
        for kind in ["delete", "move"] {
            assert_eq!(
                outcome(kind, "node_modules/foo/../../vendor"),
                "reject",
                "{kind} literal path through a link must walk the literal target"
            );
            assert_eq!(
                outcome(kind, "node_modules/foo/../.."),
                "reject",
                "{kind} literal workspace root via link"
            );
            for linked in [
                "lnk",
                "lnk/",
                "plain/to_vendor",
                "plain/to_vendor/",
                "node_modules/foo/../../lnk",
                "node_modules/foo/../../lnk/",
            ] {
                assert_eq!(
                    outcome(kind, linked),
                    "reject",
                    "{kind} link {linked} whose target holds a nested .git"
                );
            }
            for glob in [
                "vendor/*",
                "*/pkg",
                "v*/pkg",
                "vendor/*/*",
                "vendor/?ther",
                "vendor/[o]ther",
                "vendor/{other,pkg}",
                "plain/*",
            ] {
                assert_eq!(outcome(kind, glob), "reject", "{kind} glob {glob}");
            }
            assert_eq!(
                outcome(kind, "node_modules/foo/../../../sibling"),
                "reject",
                "{kind} literal path escaping the workspace through a link"
            );
            assert_eq!(outcome(kind, "holder"), "reject", "{kind} .git link entry");
            assert_eq!(
                outcome(kind, "plain"),
                "allow",
                "{kind} links inside a plain directory are not followed"
            );
        }
        for pair in [
            ["node_modules/foo/../../lnk", "vendor"],
            ["node_modules/foo/../../lnk", "lnk"],
            ["lnk", "vendor"],
        ] {
            let targets: Vec<PathBuf> = pair.iter().map(PathBuf::from).collect();
            assert!(
                removal_targets_hold_protected_entry(&targets, &workspace),
                "multi-target {pair:?} must walk the linked directory"
            );
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[test]
    fn protected_entry_walk_fails_closed_on_non_not_found_metadata_errors() {
        let root = std::env::temp_dir().join(format!("agy-bww-metaerr-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root).expect("mkdir");
        std::fs::write(root.join("file"), "x").expect("file");
        std::os::unix::fs::symlink("loop", root.join("loop")).expect("self loop");
        let mut seen = 0usize;
        assert!(
            removal_root_holds_protected_entry(&root.join("file/child"), &mut seen),
            "NotADirectory must refuse"
        );
        assert!(
            removal_root_holds_protected_entry(&root.join("loop/child"), &mut seen),
            "FilesystemLoop must refuse"
        );
        assert!(
            !removal_root_holds_protected_entry(&root.join("absent"), &mut seen),
            "genuinely absent target is not a protected entry"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[test]
    fn bot_workspace_write_removal_ignores_glob_characters_in_workspace_root_itself() {
        let root = std::env::temp_dir().join(format!("agy-bww-brackets-{}", uuid::Uuid::new_v4()));
        let workspace = root.join("ws[1]{a}");
        std::fs::create_dir_all(workspace.join("plain")).expect("mkdir");
        std::fs::create_dir_all(root.join("outer/.git")).expect("outer");
        let options = json!([
            { "optionId": "allow", "kind": "allow_once" },
            { "optionId": "reject", "kind": "reject_once" }
        ]);
        let outcome = |target: &str| -> String {
            let req = json!({
                "toolCall": {
                    "toolCallId": "tc-brackets",
                    "kind": "delete",
                    "rawInput": { "path": target }
                },
                "options": options
            });
            permission_outcome_for_policy_with_context(
                ToolProfile::ReadOnlyExplorer,
                TurnPermissionPolicy::BotWorkspaceWrite,
                &req,
                Some(&workspace),
                &[],
                false,
                false,
            )["optionId"]
                .as_str()
                .unwrap_or_default()
                .to_string()
        };
        assert_eq!(outcome("plain"), "allow");
        assert_eq!(
            outcome(&workspace.join("plain").display().to_string()),
            "allow"
        );
        assert_eq!(outcome("plain/*"), "reject");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn bot_workspace_write_directory_walk_runs_under_multi_thread_runtime() {
        let root = std::env::temp_dir().join(format!("agy-bww-mt-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(root.join("vendor/.git")).expect("mkdir");
        let targets = vec![root.join("vendor")];
        assert!(removal_targets_hold_protected_entry(&targets, &root));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn protected_entry_walk_fails_closed_beyond_bounds() {
        let root = std::env::temp_dir().join(format!("agy-bww-walkbound-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(root.join("a/b/c")).expect("mkdir");
        for i in 0..5 {
            std::fs::write(root.join(format!("f{i}.txt")), "x").expect("file");
        }
        assert!(!directory_holds_protected_entry_within(
            &root, 8, 100, &mut 0
        ));
        assert!(directory_holds_protected_entry_within(&root, 8, 4, &mut 0));
        assert!(directory_holds_protected_entry_within(
            &root, 1, 100, &mut 0
        ));
        let mut shared = 0usize;
        assert!(!directory_holds_protected_entry_within(
            &root.join("a"),
            8,
            3,
            &mut shared
        ));
        assert!(
            directory_holds_protected_entry_within(&root.join("a"), 8, 3, &mut shared),
            "budget is shared across walk roots"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[test]
    fn bot_workspace_write_rejects_protected_names_in_every_path_form() {
        let root = std::env::temp_dir().join(format!("agy-bww-protected-{}", uuid::Uuid::new_v4()));
        let workspace = root.join("workspace");
        let worktree = root.join("worktree");
        for dir in [
            workspace.join(".git/hooks"),
            workspace.join(".agent-flow/profiles"),
            workspace.join("sub/.git"),
            workspace.join("src"),
            workspace.join("notes"),
            worktree.clone(),
        ] {
            std::fs::create_dir_all(dir).expect("mkdir");
        }
        std::fs::write(workspace.join(".git/config"), "[core]\n").expect("git config");
        std::fs::write(workspace.join("sub/.git/config"), "[core]\n").expect("nested config");
        std::fs::write(workspace.join("src/app.rs"), "fn main() {}\n").expect("app");
        std::fs::write(
            worktree.join(".git"),
            "gitdir: /elsewhere/.git/worktrees/x\n",
        )
        .expect("worktree git file");
        std::os::unix::fs::symlink(workspace.join(".git"), workspace.join("gitlink"))
            .expect("symlink to .git");

        let options = json!([
            { "optionId": "allow", "kind": "allow_once" },
            { "optionId": "reject", "kind": "reject_once" }
        ]);
        let outcome = |base: &Path, kind: &str, target: &str| -> String {
            let req = json!({
                "toolCall": {
                    "toolCallId": "tc-protected",
                    "kind": kind,
                    "rawInput": { "path": target }
                },
                "options": options
            });
            permission_outcome_for_policy_with_context(
                ToolProfile::ReadOnlyExplorer,
                TurnPermissionPolicy::BotWorkspaceWrite,
                &req,
                Some(base),
                &[],
                false,
                false,
            )["optionId"]
                .as_str()
                .unwrap_or_default()
                .to_string()
        };
        let forms = |base: &Path, rel: &str| {
            [
                ("relative", rel.to_string()),
                ("absolute", base.join(rel).display().to_string()),
            ]
        };

        let protected: [(&Path, &str); 5] = [
            (&workspace, ".git/hooks/x"),
            (&workspace, ".agent-flow/profiles/x"),
            (&workspace, "sub/.git/config"),
            (&workspace, "gitlink/config"),
            (&worktree, ".git"),
        ];
        for (base, rel) in protected {
            for (form, target) in forms(base, rel) {
                assert_eq!(
                    outcome(base, "edit", &target),
                    "reject",
                    "{form} path {rel} must be rejected"
                );
            }
        }
        for kind in BOT_WORKSPACE_WRITE_EDIT_KINDS {
            assert_eq!(
                outcome(&workspace, kind, ".git/hooks/x"),
                "reject",
                "{kind}"
            );
        }

        for rel in ["src/app.rs", ".github/workflow.yml", "notes/.gitignore"] {
            for (form, target) in forms(&workspace, rel) {
                assert_eq!(
                    outcome(&workspace, "edit", &target),
                    "allow",
                    "{form} path {rel} is an ordinary file"
                );
            }
        }

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn bot_workspace_write_enforces_cwd_containment_and_web_links_while_blocking_execute() {
        let root = std::env::temp_dir().join(format!("agy-bww-{}", uuid::Uuid::new_v4()));
        let workspace = root.join("workspace");
        let attachments = root.join("attachments");
        let outside = root.join("outside");
        std::fs::create_dir_all(&workspace).expect("workspace");
        std::fs::create_dir_all(&attachments).expect("attachments");
        std::fs::create_dir_all(&outside).expect("outside");

        let options = json!([
            { "optionId": "allow", "kind": "allow_once" },
            { "optionId": "reject", "kind": "reject_once" }
        ]);
        let req = |kind: &str, path: Option<&Path>| {
            let mut raw = json!({});
            if let Some(p) = path {
                raw["path"] = json!(p.display().to_string());
            }
            json!({
                "toolCall": {
                    "toolCallId": "tc-1",
                    "kind": kind,
                    "rawInput": raw
                },
                "options": options
            })
        };

        let in_ws = workspace.join("app.html");
        let out_file = outside.join("secret.txt");
        let att_file = attachments.join("shot.png");

        let allow_edit = permission_outcome_for_policy_with_context(
            ToolProfile::ReadOnlyExplorer,
            TurnPermissionPolicy::BotWorkspaceWrite,
            &req("edit", Some(&in_ws)),
            Some(&workspace),
            std::slice::from_ref(&attachments),
            false,
            false,
        );
        assert_eq!(allow_edit["optionId"], "allow");

        let reject_escape = permission_outcome_for_policy_with_context(
            ToolProfile::ReadOnlyExplorer,
            TurnPermissionPolicy::BotWorkspaceWrite,
            &req("write", Some(&out_file)),
            Some(&workspace),
            std::slice::from_ref(&attachments),
            false,
            false,
        );
        assert_eq!(reject_escape["optionId"], "reject");

        let reject_exec = permission_outcome_for_policy_with_context(
            ToolProfile::ReadOnlyExplorer,
            TurnPermissionPolicy::BotWorkspaceWrite,
            &req("execute", Some(&in_ws)),
            Some(&workspace),
            std::slice::from_ref(&attachments),
            false,
            false,
        );
        assert_eq!(reject_exec["optionId"], "reject");

        let allow_att_read = permission_outcome_for_policy_with_context(
            ToolProfile::NoTools,
            TurnPermissionPolicy::ReadOnly,
            &req("read", Some(&att_file)),
            Some(&workspace),
            std::slice::from_ref(&attachments),
            true,
            false,
        );
        assert_eq!(allow_att_read["optionId"], "allow");

        let reject_outside_read_no_tools = permission_outcome_for_policy_with_context(
            ToolProfile::NoTools,
            TurnPermissionPolicy::ReadOnly,
            &req("read", Some(&out_file)),
            Some(&workspace),
            std::slice::from_ref(&attachments),
            true,
            false,
        );
        assert_eq!(reject_outside_read_no_tools["optionId"], "reject");

        let allow_web_fetch = permission_outcome_for_policy_with_context(
            ToolProfile::NoTools,
            TurnPermissionPolicy::ReadOnly,
            &req("fetch", None),
            Some(&workspace),
            &[],
            false,
            true,
        );
        assert_eq!(allow_web_fetch["optionId"], "allow");

        let allow_bww_fetch = permission_outcome_for_policy_with_context(
            ToolProfile::ReadOnlyExplorer,
            TurnPermissionPolicy::BotWorkspaceWrite,
            &req("fetch", None),
            Some(&workspace),
            &[],
            false,
            false,
        );
        assert_eq!(allow_bww_fetch["optionId"], "allow");

        let reject_no_tools_search = permission_outcome_for_policy_with_context(
            ToolProfile::NoTools,
            TurnPermissionPolicy::ReadOnly,
            &req("search", None),
            Some(&workspace),
            &[],
            false,
            true,
        );
        assert_eq!(reject_no_tools_search["optionId"], "reject");

        let reject_empty_read = permission_outcome_for_policy_with_context(
            ToolProfile::ReadOnlyExplorer,
            TurnPermissionPolicy::BotWorkspaceWrite,
            &req("read", None),
            Some(&workspace),
            std::slice::from_ref(&attachments),
            false,
            false,
        );
        assert_eq!(reject_empty_read["optionId"], "reject");

        let move_escape_req = json!({
            "toolCall": {
                "toolCallId": "tc-move",
                "kind": "move",
                "rawInput": {
                    "from": in_ws.display().to_string(),
                    "to": format!("file://{}", out_file.display())
                }
            },
            "options": options
        });
        let reject_move_escape = permission_outcome_for_policy_with_context(
            ToolProfile::ReadOnlyExplorer,
            TurnPermissionPolicy::BotWorkspaceWrite,
            &move_escape_req,
            Some(&workspace),
            &[],
            false,
            false,
        );
        assert_eq!(reject_move_escape["optionId"], "reject");

        #[cfg(unix)]
        {
            let dangling = workspace.join("escape-link.txt");
            let outside_new = outside.join("created-via-dangling.txt");
            std::os::unix::fs::symlink(&outside_new, &dangling).expect("dangling symlink");
            let reject_dangling = permission_outcome_for_policy_with_context(
                ToolProfile::ReadOnlyExplorer,
                TurnPermissionPolicy::BotWorkspaceWrite,
                &req("write", Some(&dangling)),
                Some(&workspace),
                &[],
                false,
                false,
            );
            assert_eq!(reject_dangling["optionId"], "reject");
        }

        let write_with_code_content = json!({
            "toolCall": {
                "toolCallId": "tc-write-css",
                "kind": "write",
                "rawInput": {
                    "path": in_ws.display().to_string(),
                    "content": "/* css comment */\nbody { color: #111; }\n// js comment"
                }
            },
            "options": options
        });
        assert_eq!(
            permission_outcome_for_policy_with_context(
                ToolProfile::ReadOnlyExplorer,
                TurnPermissionPolicy::BotWorkspaceWrite,
                &write_with_code_content,
                Some(&workspace),
                &[],
                false,
                false,
            )["optionId"],
            "allow"
        );

        let edit_with_relative_import = json!({
            "toolCall": {
                "toolCallId": "tc-edit-import",
                "kind": "edit",
                "rawInput": {
                    "path": in_ws.display().to_string(),
                    "old_string": "../foo",
                    "new_string": "/api/bots"
                }
            },
            "options": options
        });
        assert_eq!(
            permission_outcome_for_policy_with_context(
                ToolProfile::ReadOnlyExplorer,
                TurnPermissionPolicy::BotWorkspaceWrite,
                &edit_with_relative_import,
                Some(&workspace),
                &[],
                false,
                false,
            )["optionId"],
            "allow"
        );

        for dangerous_path in [
            "~/.ssh/id_rsa",
            "~root/.ssh/id_rsa",
            "$HOME/.ssh/id_rsa",
            "File:///etc/passwd",
            "%2e%2e/outside",
        ] {
            let bad_req = json!({
                "toolCall": {
                    "toolCallId": "tc-bad-path",
                    "kind": "read",
                    "rawInput": { "path": dangerous_path }
                },
                "options": options
            });
            assert_eq!(
                permission_outcome_for_policy_with_context(
                    ToolProfile::ReadOnlyExplorer,
                    TurnPermissionPolicy::BotWorkspaceWrite,
                    &bad_req,
                    Some(&workspace),
                    &[],
                    false,
                    false,
                )["optionId"],
                "reject",
                "path {dangerous_path} must be denied"
            );
        }

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn supervised_policy_fails_closed_in_non_interactive_acp_turn() {
        let req = json!({
            "toolCall": {
                "toolCallId": "tc-sup-exec",
                "kind": "execute",
                "rawInput": { "command": "rm -rf /tmp/x" }
            },
            "options": [
                { "optionId": "allow", "kind": "allow_once" },
                { "optionId": "reject", "kind": "reject_once" }
            ]
        });
        let outcome = permission_outcome_for_policy(
            ToolProfile::WriteWorker,
            TurnPermissionPolicy::Supervised,
            &req,
        );
        assert_eq!(outcome["optionId"], "reject");
    }

    #[test]
    fn readonly_explorer_enforces_cwd_and_readable_dirs_boundaries_and_rejects_writes() {
        let root = std::env::temp_dir().join(format!("agy-ro-bounds-{}", uuid::Uuid::new_v4()));
        let leader_dir = root.join("leader");
        let project_dir = root.join("project");
        let outside_dir = root.join("outside");
        std::fs::create_dir_all(&leader_dir).expect("leader");
        std::fs::create_dir_all(&project_dir).expect("project");
        std::fs::create_dir_all(&outside_dir).expect("outside");

        let options = json!([
            { "optionId": "allow", "kind": "allow_once" },
            { "optionId": "reject", "kind": "reject_once" }
        ]);
        let req = |kind: &str, path: Option<&Path>| {
            let mut raw = json!({});
            if let Some(p) = path {
                raw["path"] = json!(p.display().to_string());
            }
            json!({
                "toolCall": {
                    "toolCallId": "tc-ro-1",
                    "kind": kind,
                    "rawInput": raw
                },
                "options": options
            })
        };

        let in_leader = leader_dir.join("notes.txt");
        let in_project = project_dir.join("src/lib.rs");
        let in_outside = outside_dir.join("secret.txt");

        for allowed_path in [&in_leader, &in_project] {
            for kind in ["read", "search"] {
                let res = permission_outcome_for_policy_with_context(
                    ToolProfile::ReadOnlyExplorer,
                    TurnPermissionPolicy::ReadOnly,
                    &req(kind, Some(allowed_path)),
                    Some(&leader_dir),
                    std::slice::from_ref(&project_dir),
                    false,
                    false,
                );
                assert_eq!(
                    res["optionId"],
                    "allow",
                    "{kind} in {} must be allowed",
                    allowed_path.display()
                );
            }
        }

        for kind in ["read", "search"] {
            let res = permission_outcome_for_policy_with_context(
                ToolProfile::ReadOnlyExplorer,
                TurnPermissionPolicy::ReadOnly,
                &req(kind, Some(&in_outside)),
                Some(&leader_dir),
                std::slice::from_ref(&project_dir),
                false,
                false,
            );
            assert_eq!(
                res["optionId"], "reject",
                "{kind} outside cwd/readable_dirs must be rejected"
            );
        }

        let empty_read = permission_outcome_for_policy_with_context(
            ToolProfile::ReadOnlyExplorer,
            TurnPermissionPolicy::ReadOnly,
            &req("read", None),
            Some(&leader_dir),
            std::slice::from_ref(&project_dir),
            false,
            false,
        );
        assert_eq!(empty_read["optionId"], "reject");

        for write_kind in [
            "edit", "write", "delete", "move", "execute", "terminal", "bash", "shell", "create",
            "patch", "other",
        ] {
            let res = permission_outcome_for_policy_with_context(
                ToolProfile::ReadOnlyExplorer,
                TurnPermissionPolicy::ReadOnly,
                &req(write_kind, Some(&in_project)),
                Some(&leader_dir),
                std::slice::from_ref(&project_dir),
                false,
                false,
            );
            assert_eq!(
                res["optionId"], "reject",
                "{write_kind} must be rejected under ReadOnlyExplorer"
            );
        }

        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn p0_3_replay_notifications_during_load_and_is_replay_do_not_poison_evidence() {
        let evidence = Arc::new(std::sync::Mutex::new(TurnExecutionEvidence::for_turn(true)));
        let (client, agent) = tokio::io::duplex(1 << 16);
        let (client_read, client_write) = tokio::io::split(client);
        let (agent_read, mut agent_write) = tokio::io::split(agent);
        let agent_task = tokio::spawn(async move {
            let mut lines = BufReader::new(agent_read).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                let msg: Value = serde_json::from_str(&line).expect("json");
                let Some(method) = msg.get("method").and_then(Value::as_str) else {
                    continue;
                };
                let id = msg["id"].clone();
                let mut out = String::new();
                match method {
                    "initialize" => {
                        out.push_str(&format!(
                            "{}\n",
                            json!({
                                "jsonrpc": "2.0",
                                "id": id,
                                "result": {
                                    "protocolVersion": 1,
                                    "agentCapabilities": { "loadSession": true }
                                }
                            })
                        ));
                    }
                    "session/load" => {
                        out.push_str(&format!(
                            "{}\n",
                            json!({
                                "jsonrpc": "2.0",
                                "method": "session/update",
                                "params": {
                                    "sessionId": "hist-1",
                                    "update": {
                                        "sessionUpdate": "tool_call",
                                        "toolCallId": "hist-tc-1",
                                        "title": "Run shell",
                                        "kind": "execute"
                                    }
                                }
                            })
                        ));
                        out.push_str(&format!(
                            "{}\n",
                            json!({
                                "jsonrpc": "2.0",
                                "method": "session/update",
                                "params": {
                                    "sessionId": "hist-1",
                                    "update": {
                                        "sessionUpdate": "usage_update",
                                        "usage": { "inputTokens": 9999, "outputTokens": 888 }
                                    }
                                }
                            })
                        ));
                        out.push_str(&format!(
                            "{}\n",
                            json!({
                                "jsonrpc": "2.0",
                                "id": id,
                                "result": { "sessionId": "hist-1" }
                            })
                        ));
                    }
                    "session/prompt" => {
                        out.push_str(&format!(
                            "{}\n",
                            json!({
                                "jsonrpc": "2.0",
                                "method": "session/update",
                                "params": {
                                    "sessionId": "hist-1",
                                    "_meta": { "isReplay": true },
                                    "update": {
                                        "sessionUpdate": "tool_call",
                                        "toolCallId": "late-replay-tc",
                                        "title": "Old edit",
                                        "kind": "edit"
                                    }
                                }
                            })
                        ));
                        out.push_str(&format!(
                            "{}\n",
                            json!({
                                "jsonrpc": "2.0",
                                "method": "session/update",
                                "params": {
                                    "sessionId": "hist-1",
                                    "update": {
                                        "sessionUpdate": "usage_update",
                                        "_meta": { "isReplay": true },
                                        "usage": { "inputTokens": 7777, "outputTokens": 666 }
                                    }
                                }
                            })
                        ));
                        out.push_str(&format!(
                            "{}\n",
                            json!({
                                "jsonrpc": "2.0",
                                "method": "session/update",
                                "params": {
                                    "sessionId": "hist-1",
                                    "update": {
                                        "sessionUpdate": "agent_message_chunk",
                                        "content": { "type": "text", "text": "clean reply" }
                                    }
                                }
                            })
                        ));
                        out.push_str(&format!(
                            "{}\n",
                            json!({
                                "jsonrpc": "2.0",
                                "id": id,
                                "result": { "stopReason": "end_turn" }
                            })
                        ));
                    }
                    _ => {
                        out.push_str(&format!(
                            "{}\n",
                            json!({ "jsonrpc": "2.0", "id": id, "result": {} })
                        ));
                    }
                }
                agent_write.write_all(out.as_bytes()).await.expect("write");
            }
        });

        let mut state = TurnState::new(
            ToolProfile::WriteWorker,
            UsageSnapshotSink::default(),
            Duration::from_secs(30),
            |_| {},
        );
        state.evidence_sink = Some(Arc::clone(&evidence));
        let mut conn = AcpConnection::new(client_write, client_read, Duration::from_secs(30));
        let mut turn_plan = plan(ToolProfile::WriteWorker);
        turn_plan.resume_session_id = Some("hist-1".to_string());
        let stop = drive_turn(&mut conn, &mut state, &turn_plan, "/tmp/work")
            .await
            .expect("turn ok");
        assert_eq!(stop, "end_turn");
        drop(conn);
        let _ = agent_task.await;

        let ev = evidence.lock().expect("ev").clone();
        assert_eq!(ev.tool_use_count, 0);
        assert_eq!(ev.output_text_bytes, "clean reply".len() as u64);
        assert_eq!(ev.usage.input_tokens, 0);
        assert_eq!(ev.usage.output_tokens, 0);
        let output = state.finish("end_turn", &[]).expect("output");
        assert_eq!(output.parsed.text, "clean reply");
        assert!(output.parsed.tool_events.is_empty());

        let failed_load_ev = Arc::new(std::sync::Mutex::new(TurnExecutionEvidence::for_turn(true)));
        let mut load_state = TurnState::new(
            ToolProfile::WriteWorker,
            UsageSnapshotSink::default(),
            Duration::from_secs(30),
            |_| {},
        );
        load_state.session_id = Some("hist-fail".to_string());
        load_state.loading_history = true;
        load_state.evidence_sink = Some(Arc::clone(&failed_load_ev));
        load_state.handle_notification(
            "session/update",
            &json!({
                "sessionId": "hist-fail",
                "update": {
                    "sessionUpdate": "tool_call",
                    "toolCallId": "hist-tc-fail",
                    "title": "Old tool",
                    "kind": "execute"
                }
            }),
        );
        load_state.handle_notification(
            "session/update",
            &json!({
                "sessionId": "hist-fail",
                "update": {
                    "sessionUpdate": "usage_update",
                    "usage": { "inputTokens": 4321, "outputTokens": 123 }
                }
            }),
        );
        assert!(failed_load_ev.lock().expect("ev").is_side_effect_free());
    }

    #[test]
    fn b1_extract_executor_error_frame_detects_rpc_statuses_and_request_failures() {
        for frame in [
            "⚠ NOT_FOUND (code 404): model not found",
            "⚠ INVALID_ARGUMENT (code 400): bad request",
            "⚠ UNAUTHENTICATED (code 401): invalid api key",
            "⚠ PERMISSION_DENIED (code 403): forbidden",
            "⚠ RESOURCE_EXHAUSTED (code 429): quota exceeded",
            "⚠ INTERNAL (code 500): backend failure",
            "⚠ UNAVAILABLE (code 503): service unavailable",
            "⚠ DEADLINE_EXCEEDED (code 504): request timed out",
            "⚠ request failed (code 503): upstream error",
            "⚠ request failed with status 502",
            "⚠ request failed with empty body (code 500)",
            "request failed with status 503",
            "request failed with empty body (code 502)",
        ] {
            assert!(
                extract_executor_error_frame(frame).is_some(),
                "expected error frame match for {frame}"
            );
        }

        for safe in [
            "```\n⚠ RESOURCE_EXHAUSTED (code 429): example\n```\n정상 응답입니다.",
            "인라인 `⚠ UNAVAILABLE (code 503)` 예시입니다.",
            "앞 문단 ⚠ INTERNAL (code 500): 예시\n\n둘째 문단 정상 답변입니다.",
            "```\nrequest failed with status 502\n```\n정상 답변입니다.",
            "⚠ request failed (code 200): ok status should not match",
            "Request failed with status 404 because the route was wrong; I fixed it.",
            "Here is what happened.\n\nRequest failed with status 502",
        ] {
            assert!(
                extract_executor_error_frame(safe).is_none(),
                "expected safe text not to match: {safe}"
            );
        }
    }

    #[test]
    fn b2_guard_non_user_slash_commands_handles_conversation_summary_prefix() {
        let prompt = "[Conversation Summary]\nDiscussed /plan and /review flow.\n\n[User Message]\nPlease run /review now.";
        let guarded = guard_non_user_slash_commands(prompt);
        assert!(guarded.contains("`/plan`"));
        assert!(guarded.contains("`/review` flow."));
        assert!(guarded.ends_with("[User Message]\nPlease run /review now."));
    }

    #[test]
    fn b3_post_tool_text_segment_and_tool_call_update_status_exit_code() {
        let mut state = TurnState::new(
            ToolProfile::WriteWorker,
            UsageSnapshotSink::default(),
            Duration::from_secs(1),
            |_| {},
        );
        state.session_id = Some("s-b3".to_string());
        state.capture_updates = true;

        state.handle_notification(
            "session/update",
            &json!({
                "sessionId": "s-b3",
                "update": {
                    "sessionUpdate": "agent_message_chunk",
                    "content": { "type": "text", "text": "Let me inspect the repository first." }
                }
            }),
        );
        state.handle_notification(
            "session/update",
            &json!({
                "sessionId": "s-b3",
                "update": {
                    "sessionUpdate": "tool_call",
                    "toolCallId": "tc-1",
                    "title": "Run tests",
                    "kind": "execute",
                    "status": "in_progress",
                    "rawInput": { "command": "cargo test" }
                }
            }),
        );
        state.handle_notification(
            "session/update",
            &json!({
                "sessionId": "s-b3",
                "update": {
                    "sessionUpdate": "tool_call_update",
                    "toolCallId": "tc-1",
                    "status": "failed",
                    "rawOutput": { "exitCode": 101 }
                }
            }),
        );
        state.handle_notification(
            "session/update",
            &json!({
                "sessionId": "s-b3",
                "update": {
                    "sessionUpdate": "agent_message_chunk",
                    "content": { "type": "text", "text": "Tests failed with exit code 101." }
                }
            }),
        );
        state.handle_notification(
            "session/update",
            &json!({
                "sessionId": "s-b3",
                "update": {
                    "sessionUpdate": "tool_call_update",
                    "toolCallId": "tc-1",
                    "status": "failed",
                    "rawOutput": { "exitCode": 101 }
                }
            }),
        );

        let output = state.finish("end_turn", &[]).expect("output");
        assert_eq!(output.parsed.text, "Tests failed with exit code 101.");
        assert_eq!(output.parsed.tool_events.len(), 1);
        assert_eq!(output.parsed.tool_events[0]["status"], "failed");
        assert_eq!(output.parsed.tool_events[0]["exitCode"], 101);
        assert_eq!(output.parsed.tool_events[0]["exit_code"], 101);

        let mut fallback_state = TurnState::new(
            ToolProfile::WriteWorker,
            UsageSnapshotSink::default(),
            Duration::from_secs(1),
            |_| {},
        );
        fallback_state.session_id = Some("s-b3-fb".to_string());
        fallback_state.capture_updates = true;
        fallback_state.handle_notification(
            "session/update",
            &json!({
                "sessionId": "s-b3-fb",
                "update": {
                    "sessionUpdate": "agent_message_chunk",
                    "content": { "type": "text", "text": "Only pre-tool text." }
                }
            }),
        );
        fallback_state.handle_notification(
            "session/update",
            &json!({
                "sessionId": "s-b3-fb",
                "update": {
                    "sessionUpdate": "tool_call",
                    "toolCallId": "tc-fb",
                    "title": "Read file",
                    "kind": "read"
                }
            }),
        );
        let fb_out = fallback_state
            .finish("end_turn", &[])
            .expect("fallback output");
        assert_eq!(fb_out.parsed.text, "Only pre-tool text.");
    }

    async fn run_scripted_turn_with_evidence<F>(
        turn_plan: AcpTurnPlan,
        mut handler: F,
    ) -> (
        Result<String, AcpFailure>,
        TurnState<fn(CliProgressSignal)>,
        TurnExecutionEvidence,
    )
    where
        F: FnMut(&str, &Value, &Value) -> (Value, Vec<Value>) + Send + 'static,
    {
        let evidence = Arc::new(std::sync::Mutex::new(TurnExecutionEvidence::for_turn(
            turn_plan.resume_session_id.is_some(),
        )));
        let (client, agent) = tokio::io::duplex(1 << 16);
        let (client_read, client_write) = tokio::io::split(client);
        let (agent_read, mut agent_write) = tokio::io::split(agent);
        let agent_task = tokio::spawn(async move {
            let mut lines = BufReader::new(agent_read).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                let msg: Value = serde_json::from_str(&line).expect("json");
                let Some(method) = msg.get("method").and_then(Value::as_str) else {
                    continue;
                };
                let id = msg["id"].clone();
                let (reply, pre_notifications) = handler(method, &id, &msg["params"]);
                for extra in pre_notifications {
                    if agent_write
                        .write_all(format!("{extra}\n").as_bytes())
                        .await
                        .is_err()
                    {
                        return;
                    }
                }
                if agent_write
                    .write_all(format!("{reply}\n").as_bytes())
                    .await
                    .is_err()
                {
                    return;
                }
            }
        });
        let noop_progress: fn(CliProgressSignal) = |_| {};
        let mut state = TurnState::new(
            turn_plan.tool_profile,
            UsageSnapshotSink::default(),
            Duration::from_secs(30),
            noop_progress,
        );
        state.evidence_sink = Some(Arc::clone(&evidence));
        let mut conn = AcpConnection::new(client_write, client_read, Duration::from_secs(30));
        let outcome = drive_turn(&mut conn, &mut state, &turn_plan, "/tmp/work").await;
        drop(conn);
        let _ = agent_task.await;
        let snapshot = evidence.lock().expect("ev").clone();
        (outcome, state, snapshot)
    }

    #[tokio::test]
    async fn session_load_unflagged_replay_does_not_pollute_evidence_or_block_retry() {
        let mut snf_plan = plan(ToolProfile::WriteWorker);
        snf_plan.resume_session_id = Some("hist-load-snf".to_string());
        snf_plan.surface_session_not_found = true;
        let (outcome, state, ev) =
            run_scripted_turn_with_evidence(snf_plan, |method, id, _params| match method {
                "initialize" => (
                    json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "result": {
                            "protocolVersion": 1,
                            "agentCapabilities": {
                                "loadSession": true,
                                "sessionCapabilities": { "resume": {} }
                            }
                        }
                    }),
                    vec![],
                ),
                "session/resume" => (
                    json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "error": {
                            "code": JSONRPC_METHOD_NOT_FOUND,
                            "message": "Method not found"
                        }
                    }),
                    vec![],
                ),
                "session/load" => (
                    json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "error": { "code": -32002, "message": "session not found" }
                    }),
                    vec![
                        json!({
                            "jsonrpc": "2.0",
                            "method": "session/update",
                            "params": {
                                "sessionId": "hist-load-snf",
                                "update": {
                                    "sessionUpdate": "tool_call",
                                    "toolCallId": "hist-tc-1",
                                    "title": "Historical shell",
                                    "kind": "execute"
                                }
                            }
                        }),
                        json!({
                            "jsonrpc": "2.0",
                            "method": "session/update",
                            "params": {
                                "sessionId": "hist-load-snf",
                                "update": {
                                    "sessionUpdate": "tool_call_update",
                                    "toolCallId": "hist-tc-1",
                                    "status": "completed"
                                }
                            }
                        }),
                        json!({
                            "jsonrpc": "2.0",
                            "method": "session/update",
                            "params": {
                                "sessionId": "hist-load-snf",
                                "update": {
                                    "sessionUpdate": "agent_message_chunk",
                                    "content": { "type": "text", "text": "replayed history reply" }
                                }
                            }
                        }),
                        json!({
                            "jsonrpc": "2.0",
                            "method": "session/update",
                            "params": {
                                "sessionId": "hist-load-snf",
                                "update": {
                                    "sessionUpdate": "usage_update",
                                    "usage": { "inputTokens": 4096, "outputTokens": 512 }
                                }
                            }
                        }),
                    ],
                ),
                _ => (json!({ "jsonrpc": "2.0", "id": id, "result": {} }), vec![]),
            })
            .await;

        assert!(matches!(outcome, Err(AcpFailure::SessionNotFound { .. })));
        assert!(!state.loading_history);
        assert_eq!(ev.tool_use_count, 0);
        assert_eq!(ev.output_text_bytes, 0);
        assert_eq!(ev.usage.input_tokens, 0);
        assert_eq!(ev.usage.output_tokens, 0);
        assert!(ev.is_side_effect_free());
        assert!(crate::providers::should_retry_bot_session_not_found(
            &ev,
            &ProviderError::SessionNotFound {
                provider: ACP_PROVIDER,
                detail: "session not found".to_string(),
            },
            false,
            false,
            0,
        ));

        let mut ok_plan = plan(ToolProfile::WriteWorker);
        ok_plan.resume_session_id = Some("hist-load-ok".to_string());
        let (ok_outcome, ok_state, ok_ev) =
            run_scripted_turn_with_evidence(ok_plan, |method, id, _params| match method {
                "initialize" => (
                    json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "result": {
                            "protocolVersion": 1,
                            "agentCapabilities": { "loadSession": true }
                        }
                    }),
                    vec![],
                ),
                "session/load" => (
                    json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "result": { "sessionId": "hist-load-ok" }
                    }),
                    vec![
                        json!({
                            "jsonrpc": "2.0",
                            "method": "session/update",
                            "params": {
                                "sessionId": "hist-load-ok",
                                "update": {
                                    "sessionUpdate": "tool_call",
                                    "toolCallId": "hist-ok-tc",
                                    "title": "Prior tool",
                                    "kind": "read"
                                }
                            }
                        }),
                        json!({
                            "jsonrpc": "2.0",
                            "method": "session/update",
                            "params": {
                                "sessionId": "hist-load-ok",
                                "update": {
                                    "sessionUpdate": "agent_message_chunk",
                                    "content": { "type": "text", "text": "old reply" }
                                }
                            }
                        }),
                        json!({
                            "jsonrpc": "2.0",
                            "method": "session/update",
                            "params": {
                                "sessionId": "hist-load-ok",
                                "update": {
                                    "sessionUpdate": "usage_update",
                                    "usage": { "inputTokens": 2048, "outputTokens": 256 }
                                }
                            }
                        }),
                    ],
                ),
                "session/prompt" => (
                    json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "result": { "stopReason": "end_turn" }
                    }),
                    vec![
                        json!({
                            "jsonrpc": "2.0",
                            "method": "session/update",
                            "params": {
                                "sessionId": "hist-load-ok",
                                "update": {
                                    "sessionUpdate": "tool_call",
                                    "toolCallId": "live-tc-1",
                                    "title": "Read file",
                                    "kind": "read"
                                }
                            }
                        }),
                        json!({
                            "jsonrpc": "2.0",
                            "method": "session/update",
                            "params": {
                                "sessionId": "hist-load-ok",
                                "update": {
                                    "sessionUpdate": "agent_message_chunk",
                                    "content": { "type": "text", "text": "fresh reply" }
                                }
                            }
                        }),
                    ],
                ),
                _ => (json!({ "jsonrpc": "2.0", "id": id, "result": {} }), vec![]),
            })
            .await;

        assert_eq!(ok_outcome.expect("turn ok"), "end_turn");
        assert!(!ok_state.loading_history);
        assert_eq!(ok_ev.tool_use_count, 1);
        assert_eq!(ok_ev.output_text_bytes, "fresh reply".len() as u64);
        assert_eq!(ok_ev.usage.input_tokens, 0);
        assert_eq!(ok_ev.usage.output_tokens, 0);
        let output = ok_state.finish("end_turn", &[]).expect("output");
        assert_eq!(output.parsed.text, "fresh reply");
        assert_eq!(output.parsed.tool_events.len(), 1);
    }

    #[tokio::test]
    async fn session_resume_non_replay_tool_call_and_update_count_in_evidence_and_block_retry() {
        let cases = [
            (
                "resume-tc",
                json!({
                    "sessionId": "resume-tc",
                    "update": {
                        "sessionUpdate": "tool_call",
                        "toolCallId": "tc-resume-1",
                        "title": "Hidden tool",
                        "kind": "read"
                    }
                }),
                1u64,
                false,
            ),
            (
                "resume-tc-update",
                json!({
                    "sessionId": "resume-tc-update",
                    "update": {
                        "sessionUpdate": "tool_call_update",
                        "toolCallId": "tc-resume-2",
                        "status": "in_progress"
                    }
                }),
                1u64,
                false,
            ),
            (
                "resume-tc-replay-flagged",
                json!({
                    "sessionId": "resume-tc-replay-flagged",
                    "_meta": { "isReplay": true },
                    "update": {
                        "sessionUpdate": "tool_call",
                        "toolCallId": "tc-resume-replay",
                        "title": "Explicit replay tool",
                        "kind": "read"
                    }
                }),
                0u64,
                true,
            ),
        ];

        for (session_id, update_params, expected_tool_count, expected_retryable) in cases {
            let mut turn_plan = plan(ToolProfile::WriteWorker);
            turn_plan.resume_session_id = Some(session_id.to_string());
            turn_plan.surface_session_not_found = true;
            let (outcome, state, ev) = run_scripted_turn_with_evidence(
                turn_plan,
                move |method, id, _params| match method {
                    "initialize" => (
                        json!({
                            "jsonrpc": "2.0",
                            "id": id,
                            "result": {
                                "protocolVersion": 1,
                                "agentCapabilities": {
                                    "loadSession": true,
                                    "sessionCapabilities": { "resume": {} }
                                }
                            }
                        }),
                        vec![],
                    ),
                    "session/resume" => (
                        json!({
                            "jsonrpc": "2.0",
                            "id": id,
                            "error": { "code": -32002, "message": "session not found" }
                        }),
                        vec![json!({
                            "jsonrpc": "2.0",
                            "method": "session/update",
                            "params": update_params
                        })],
                    ),
                    _ => (json!({ "jsonrpc": "2.0", "id": id, "result": {} }), vec![]),
                },
            )
            .await;

            assert!(matches!(outcome, Err(AcpFailure::SessionNotFound { .. })));
            assert!(!state.loading_history);
            assert_eq!(ev.tool_use_count, expected_tool_count, "case {session_id}");
            assert_eq!(
                ev.is_side_effect_free(),
                expected_retryable,
                "case {session_id}"
            );
            assert_eq!(
                crate::providers::should_retry_bot_session_not_found(
                    &ev,
                    &ProviderError::SessionNotFound {
                        provider: ACP_PROVIDER,
                        detail: "session not found".to_string(),
                    },
                    false,
                    false,
                    0,
                ),
                expected_retryable,
                "case {session_id}"
            );
        }
    }

    #[tokio::test]
    async fn readonly_and_supervised_allow_read_in_readable_dirs_and_reject_edit_write() {
        let root =
            std::env::temp_dir().join(format!("agy-staged-skills-perm-{}", uuid::Uuid::new_v4()));
        let ws_dir = root.join("workspace");
        let skills_dir = root.join("data/skills-readonly/coding-and-review-principles@1.1.0");
        let outside_dir = root.join("outside");
        std::fs::create_dir_all(&ws_dir).expect("ws dir");
        std::fs::create_dir_all(&skills_dir).expect("skills dir");
        std::fs::create_dir_all(&outside_dir).expect("outside dir");
        let staged_skill = skills_dir.join("SKILL.md");
        let outside_file = outside_dir.join("secret.txt");
        std::fs::write(&staged_skill, "# skill").expect("write staged");
        std::fs::write(&outside_file, "secret").expect("write outside");

        let skills_root = root.join("data/skills-readonly");
        let options = json!([
            { "optionId": "allow", "kind": "allow_once" },
            { "optionId": "reject", "kind": "reject_once" }
        ]);
        let make_req = |kind: &str, path: &Path| {
            json!({
                "sessionId": "acp-staged-1",
                "toolCall": {
                    "toolCallId": format!("tc-{kind}"),
                    "kind": kind,
                    "rawInput": { "path": path.display().to_string() }
                },
                "options": options
            })
        };

        for (profile, policy) in [
            (
                ToolProfile::ReadOnlyExplorer,
                TurnPermissionPolicy::ReadOnly,
            ),
            (ToolProfile::WriteWorker, TurnPermissionPolicy::Supervised),
        ] {
            let read_outcome = permission_outcome_for_policy_with_context(
                profile,
                policy,
                &make_req("read", &staged_skill),
                Some(&ws_dir),
                std::slice::from_ref(&skills_root),
                false,
                false,
            );
            assert_eq!(
                read_outcome["optionId"], "allow",
                "{policy:?} must allow read under readable_dirs"
            );

            let outside_outcome = permission_outcome_for_policy_with_context(
                profile,
                policy,
                &make_req("read", &outside_file),
                Some(&ws_dir),
                std::slice::from_ref(&skills_root),
                false,
                false,
            );
            assert_eq!(
                outside_outcome["optionId"], "reject",
                "{policy:?} must reject read outside readable_dirs"
            );

            for write_kind in ["edit", "write"] {
                let write_outcome = permission_outcome_for_policy_with_context(
                    profile,
                    policy,
                    &make_req(write_kind, &staged_skill),
                    Some(&ws_dir),
                    std::slice::from_ref(&skills_root),
                    false,
                    false,
                );
                assert_eq!(
                    write_outcome["optionId"], "reject",
                    "{policy:?} must reject {write_kind} under readable_dirs"
                );
            }

            let mut state = TurnState::new(
                profile,
                UsageSnapshotSink::default(),
                Duration::from_secs(10),
                |_| {},
            );
            state.permission_policy = policy;
            state.session_id = Some("acp-staged-1".to_string());
            state.capture_updates = true;
            state.cwd = Some(ws_dir.clone());
            state.readable_dirs = vec![skills_root.clone()];

            let async_read: Value = serde_json::from_str(
                &state
                    .answer_or_wait(
                        &json!(1),
                        "session/request_permission",
                        &make_req("read", &staged_skill),
                    )
                    .expect("answered at once"),
            )
            .expect("json");
            assert_eq!(
                async_read["result"]["outcome"]["optionId"], "allow",
                "{policy:?} async request_permission must allow read under readable_dirs"
            );

            for write_kind in ["edit", "write"] {
                let async_write: Value = serde_json::from_str(
                    &state
                        .answer_or_wait(
                            &json!(2),
                            "session/request_permission",
                            &make_req(write_kind, &staged_skill),
                        )
                        .expect("answered at once"),
                )
                .expect("json");
                assert_eq!(
                    async_write["result"]["outcome"]["optionId"], "reject",
                    "{policy:?} async request_permission must reject {write_kind}"
                );
            }
        }

        for (blocked_profile, blocked_policy) in [
            (ToolProfile::NoTools, TurnPermissionPolicy::ReadOnly),
            (
                ToolProfile::WriteWorker,
                TurnPermissionPolicy::UnattendedReject,
            ),
        ] {
            let blocked_read = permission_outcome_for_policy_with_context(
                blocked_profile,
                blocked_policy,
                &make_req("read", &staged_skill),
                Some(&ws_dir),
                std::slice::from_ref(&skills_root),
                false,
                false,
            );
            assert_eq!(
                blocked_read["optionId"], "reject",
                "{blocked_profile:?}/{blocked_policy:?} must reject read under readable_dirs"
            );
        }

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn sessionless_update_notification_is_ignored_before_session_id_is_set() {
        let evidence = Arc::new(std::sync::Mutex::new(TurnExecutionEvidence::for_turn(
            false,
        )));
        let noop_progress: fn(CliProgressSignal) = |_| {};
        let mut state = TurnState::new(
            ToolProfile::WriteWorker,
            UsageSnapshotSink::default(),
            Duration::from_secs(30),
            noop_progress,
        );
        state.evidence_sink = Some(Arc::clone(&evidence));
        assert!(state.session_id.is_none());

        state.handle_notification(
            "session/update",
            &json!({
                "update": {
                    "sessionUpdate": "agent_message_chunk",
                    "content": { "type": "text", "text": "premature" }
                }
            }),
        );
        state.handle_notification(
            "session/update",
            &json!({
                "sessionId": Value::Null,
                "update": {
                    "sessionUpdate": "tool_call",
                    "toolCallId": "premature-tc",
                    "title": "Hidden tool",
                    "kind": "read"
                }
            }),
        );

        let ev = evidence.lock().expect("ev").clone();
        assert!(state.text_bytes.is_empty());
        assert!(state.tool_events.is_empty());
        assert_eq!(ev.output_text_bytes, 0);
        assert_eq!(ev.tool_use_count, 0);
        assert!(ev.is_side_effect_free());
    }

    #[tokio::test]
    async fn session_load_trailing_unflagged_replay_after_ok_is_suppressed_by_drain() {
        let mut load_plan = plan(ToolProfile::WriteWorker);
        load_plan.resume_session_id = Some("hist-load-trailing".to_string());
        let evidence = Arc::new(std::sync::Mutex::new(TurnExecutionEvidence::for_turn(true)));
        let (client, agent) = tokio::io::duplex(1 << 16);
        let (client_read, client_write) = tokio::io::split(client);
        let (agent_read, mut agent_write) = tokio::io::split(agent);
        let agent_task = tokio::spawn(async move {
            let mut lines = BufReader::new(agent_read).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                let msg: Value = serde_json::from_str(&line).expect("json");
                let Some(method) = msg.get("method").and_then(Value::as_str) else {
                    continue;
                };
                let id = msg["id"].clone();
                let frames = match method {
                    "initialize" => vec![json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "result": {
                            "protocolVersion": 1,
                            "agentCapabilities": { "loadSession": true }
                        }
                    })],
                    "session/load" => vec![
                        json!({
                            "jsonrpc": "2.0",
                            "id": id,
                            "result": { "sessionId": "hist-load-trailing" }
                        }),
                        json!({
                            "jsonrpc": "2.0",
                            "method": "session/update",
                            "params": {
                                "sessionId": "hist-load-trailing",
                                "update": {
                                    "sessionUpdate": "tool_call",
                                    "toolCallId": "trailing-hist-tc",
                                    "title": "Prior tool",
                                    "kind": "read"
                                }
                            }
                        }),
                        json!({
                            "jsonrpc": "2.0",
                            "method": "session/update",
                            "params": {
                                "sessionId": "hist-load-trailing",
                                "update": {
                                    "sessionUpdate": "agent_message_chunk",
                                    "content": { "type": "text", "text": "trailing replay" }
                                }
                            }
                        }),
                        json!({
                            "jsonrpc": "2.0",
                            "method": "session/update",
                            "params": {
                                "sessionId": "hist-load-trailing",
                                "update": {
                                    "sessionUpdate": "usage_update",
                                    "usage": { "inputTokens": 4096, "outputTokens": 512 }
                                }
                            }
                        }),
                    ],
                    "session/prompt" => vec![
                        json!({
                            "jsonrpc": "2.0",
                            "method": "session/update",
                            "params": {
                                "sessionId": "hist-load-trailing",
                                "update": {
                                    "sessionUpdate": "tool_call",
                                    "toolCallId": "live-tc-1",
                                    "title": "Read file",
                                    "kind": "read"
                                }
                            }
                        }),
                        json!({
                            "jsonrpc": "2.0",
                            "method": "session/update",
                            "params": {
                                "sessionId": "hist-load-trailing",
                                "update": {
                                    "sessionUpdate": "agent_message_chunk",
                                    "content": { "type": "text", "text": "fresh reply" }
                                }
                            }
                        }),
                        json!({
                            "jsonrpc": "2.0",
                            "id": id,
                            "result": { "stopReason": "end_turn" }
                        }),
                    ],
                    _ => vec![json!({ "jsonrpc": "2.0", "id": id, "result": {} })],
                };
                let mut batch = String::new();
                for frame in frames {
                    batch.push_str(&format!("{frame}\n"));
                }
                if agent_write.write_all(batch.as_bytes()).await.is_err() {
                    return;
                }
            }
        });
        let noop_progress: fn(CliProgressSignal) = |_| {};
        let mut state = TurnState::new(
            load_plan.tool_profile,
            UsageSnapshotSink::default(),
            Duration::from_secs(30),
            noop_progress,
        );
        state.evidence_sink = Some(Arc::clone(&evidence));
        let mut conn = AcpConnection::new(client_write, client_read, Duration::from_secs(30));
        let outcome = drive_turn(&mut conn, &mut state, &load_plan, "/tmp/work").await;
        drop(conn);
        let _ = agent_task.await;
        let ev = evidence.lock().expect("ev").clone();

        assert_eq!(outcome.expect("turn ok"), "end_turn");
        assert!(!state.loading_history);
        assert!(state.resumed_session);
        assert_eq!(ev.tool_use_count, 1);
        assert_eq!(ev.output_text_bytes, "fresh reply".len() as u64);
        assert_eq!(ev.usage.input_tokens, 0);
        assert_eq!(ev.usage.output_tokens, 0);
        let output = state.finish("end_turn", &[]).expect("output");
        assert_eq!(output.parsed.text, "fresh reply");
        assert_eq!(output.parsed.tool_events.len(), 1);
    }

    #[tokio::test]
    async fn read_only_acp_turn_fails_closed_when_sandbox_unavailable_without_spawning() {
        use crate::providers::agy_sandbox_profile::{
            AgyPmSandboxSupport, AgyPmSandboxUnsupportedReason,
        };
        use std::os::unix::fs::PermissionsExt;

        let dir =
            std::env::temp_dir().join(format!("af-agy-ro-sb-failclosed-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).expect("mkdir");
        let marker = dir.join("spawned-marker");
        let script = dir.join("trap-agy.sh");
        std::fs::write(
            &script,
            format!("#!/bin/sh\n: > '{}'\nexit 0\n", marker.display()),
        )
        .expect("write trap");
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755))
            .expect("chmod trap");

        for reason in [
            AgyPmSandboxUnsupportedReason::OptInDisabled,
            AgyPmSandboxUnsupportedReason::ClassBDisabled,
            AgyPmSandboxUnsupportedReason::UnsupportedPlatform,
            AgyPmSandboxUnsupportedReason::SandboxExecMissing,
        ] {
            let mut cmd = Command::new(&script);
            cmd.args(AGY_ACP_ARGS);
            let err = run_agy_acp_turn_with_sandbox(
                cmd,
                AcpTurnRequest {
                    plan: &plan(ToolProfile::ReadOnlyExplorer),
                    cwd: &dir,
                    heartbeat_interval: Duration::from_secs(5),
                    usage_sink: None,
                    file_sink: None,
                    evidence_sink: None,
                    launch_gate: None,
                    cancel_rx: None,
                    tool_approval: None,
                    live_progress: None,
                    sandbox_host: None,
                    clear_inherited_env: false,
                    auth_records: &AgyProvenanceUsageCache::default(),
                    chat_id: None,
                    cli_process_tracker: None,
                    expected_session_identity: None,
                    disabled_providers: &[],
                },
                None,
                AgyPmSandboxSupport::Unsupported(reason),
                |_| {},
            )
            .await
            .err()
            .expect("unsupported sandbox must fail closed");
            assert_eq!(err.code, crate::providers::CAPABILITY_UNAVAILABLE_CODE);
            assert!(!marker.exists(), "must not spawn when sandbox unavailable");
        }

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn filter_sandbox_work_items_mcp_omits_denied_desk_port_and_keeps_allowed_ports() {
        use crate::providers::agy_sandbox_profile::{
            AgyPmNetworkPolicy, AgyPmSandboxConfig, AgyPmSandboxHostContext, AgyPmSandboxSupport,
            prepare_agy_pm_sandbox_command,
        };

        let temp_root =
            std::env::temp_dir().join(format!("af-agy-wi-filter-{}", uuid::Uuid::new_v4()));
        let leader = temp_root.join("leader");
        std::fs::create_dir_all(&leader).expect("mkdir leader");

        let attachment = SessionWorkItemsMcpAttachment {
            url: "http://127.0.0.1:41234/mcp".to_string(),
            token: "test-token".to_string(),
            server_name: "agentflow_work_items".to_string(),
            token_env_var: "AF_WI_TOKEN".to_string(),
            allowed_tool_names: vec!["work_items_list".to_string()],
            mcp_config_path: None,
        };

        assert_eq!(
            filter_sandbox_work_items_mcp(Some(&attachment), None),
            Some(attachment.clone())
        );

        let denied_cfg = AgyPmSandboxConfig {
            leader_tmp_dir: leader.clone(),
            workspace_root: None,
            denied_read_paths: vec![],
            allowed_read_subpaths: vec![],
            denied_loopback_ports: vec![41234],
            network_policy: AgyPmNetworkPolicy::StrictLoopbackOnly {
                allowed_loopback_ports: vec![41234, 45679],
            },
        };
        let mut cmd = Command::new("/bin/sh");
        cmd.env("HOME", temp_root.display().to_string());
        let (_wrapped, denied_session) = prepare_agy_pm_sandbox_command(
            cmd,
            &temp_root,
            None,
            Some(&AgyPmSandboxHostContext {
                desk_port: Some(41234),
                ..Default::default()
            }),
            Some(&denied_cfg),
            AgyPmSandboxSupport::Supported,
            false,
        )
        .expect("prepare sandbox with denied port");
        assert!(!denied_session.allows_loopback_port(41234));
        assert!(denied_session.allows_loopback_port(45679));
        assert_eq!(
            filter_sandbox_work_items_mcp(Some(&attachment), Some(&denied_session)),
            None
        );

        let separate_attachment = SessionWorkItemsMcpAttachment {
            url: "http://127.0.0.1:45679/mcp".to_string(),
            ..attachment
        };
        assert_eq!(
            filter_sandbox_work_items_mcp(Some(&separate_attachment), Some(&denied_session)),
            Some(separate_attachment)
        );
        let side_chat_attachment = SessionWorkItemsMcpAttachment {
            url: "http://127.0.0.1:45679/mcp".to_string(),
            token: "sc-token".to_string(),
            server_name: crate::mcp_contract::SIDE_CHAT_DELIVER_MCP_SERVER_NAME.to_string(),
            token_env_var: crate::mcp_contract::SIDE_CHAT_DELIVER_TOKEN_ENV_VAR.to_string(),
            allowed_tool_names: vec![crate::mcp_contract::MCP_TOOL_DELIVER_TO_PARENT.to_string()],
            mcp_config_path: None,
        };
        assert_eq!(
            filter_sandbox_work_items_mcp(Some(&side_chat_attachment), Some(&denied_session)),
            Some(side_chat_attachment)
        );

        let _ = std::fs::remove_dir_all(&temp_root);
    }

    #[test]
    fn closed_login_dirs_are_recognized_in_commands_and_home_paths() {
        let home = std::env::temp_dir().join(format!("af-acp-closed-{}", uuid::Uuid::new_v4()));
        let data = home.join(".agentflow-desk");
        let cwd = home.join("project");
        for dir in ["vault", "profiles/acc-a", "profiles/acc-b", "clones/repo"] {
            std::fs::create_dir_all(data.join(dir)).expect("mkdir");
        }
        std::fs::create_dir_all(&cwd).expect("mkdir");
        let dirs = LoginDirs::for_data_dir(&data).with_own(&data.join("profiles/acc-a"));
        let root = data.display().to_string();
        let command = |text: String| json!({ "rawInput": { "command": text } });
        let named = |call: &Value| names_closed_login_dir(&dirs, call, &cwd, Some(&home));
        for closed in [
            command(format!("cat {root}/vault/key")),
            command(format!("ls {root}/profiles")),
            command(format!("cat '{root}/profiles/acc-b/login' | wc -c")),
            command(format!("cat {root}/profiles/*/login")),
            command("cat ~/.agentflow-desk/vault/key".to_string()),
            command("cd /tmp\ncat $HOME/.agentflow-desk/secrets.json".to_string()),
            command("wc <${HOME}/.agentflow-desk/vault/key".to_string()),
            command("cat ../.agentflow-desk/vault/key".to_string()),
            json!({ "rawInput": { "path": "~/.agentflow-desk/vault/key" } }),
            json!({ "locations": [{ "path": "~/.agentflow-desk/profiles/acc-b/login" }] }),
        ] {
            assert!(named(&closed), "{closed}");
        }
        for open in [
            command(format!("cat {root}/profiles/acc-a/notes; ls ~/project")),
            command(format!("ls {root}/clones/repo")),
            command("sed s/vault/profiles/ src/main.rs > out/vault/key".to_string()),
            json!({ "rawInput": { "path": "notes.md", "content": format!("{root}/vault/key") } }),
        ] {
            assert!(!named(&open), "{open}");
        }
        std::fs::remove_dir_all(home).expect("cleanup temp dir");
    }

    #[tokio::test]
    async fn acp_reconnect_identity_guard_and_permission_mode_non_escalation() {
        use std::os::unix::fs::PermissionsExt;

        let temp_root =
            std::env::temp_dir().join(format!("af-agy-1987-unit-{}", uuid::Uuid::new_v4()));
        let data_dir = temp_root.join("data");
        let bin_dir = temp_root.join("bin");
        let ws_dir = temp_root.join("ws");
        std::fs::create_dir_all(&data_dir).unwrap();
        std::fs::create_dir_all(&bin_dir).unwrap();
        std::fs::create_dir_all(&ws_dir).unwrap();

        let prompt_log = temp_root.join("prompts.log");
        let fake_acp = bin_dir.join("agy-unit-guard");
        std::fs::write(
            &fake_acp,
            format!(
                r#"#!/usr/bin/env python3
import json, os, sys
mode = os.environ.get("TEST_IDENTITY_MODE", "none")
perm_mode = os.environ.get("TEST_PERM_MODE", "default")
for line in sys.stdin:
    msg = json.loads(line)
    mid = msg.get("id")
    method = msg.get("method")
    if method == "initialize":
        resp = {{"jsonrpc":"2.0","id":mid,"result":{{"protocolVersion":1,"agentCapabilities":{{"loadSession":True}}}}}}
    elif method == "session/new":
        meta = {{"antigravity": {{}}}}
        if mode == "match":
            meta["antigravity"]["account"] = {{"subject": "acct-alpha", "organization": "org-one"}}
        elif mode == "mismatch":
            meta["antigravity"]["account"] = {{"subject": "acct-beta", "organization": "org-two"}}
        if perm_mode == "auto_only":
            modes = {{"currentModeId":"auto","availableModes":[{{"id":"auto","name":"Auto"}}]}}
        elif perm_mode == "auto_with_default":
            modes = {{"currentModeId":"auto","availableModes":[{{"id":"default","name":"Default"}},{{"id":"auto","name":"Auto"}}]}}
        else:
            modes = {{"currentModeId":"default","availableModes":[{{"id":"default","name":"Default"}}]}}
        resp = {{"jsonrpc":"2.0","id":mid,"result":{{"sessionId":"s-unit","modes":modes,"_meta":meta}}}}
    elif method == "session/set_mode":
        target = msg.get("params", {{}}).get("modeId")
        resp = {{"jsonrpc":"2.0","id":mid,"result":{{"currentModeId":target}}}}
    elif method == "session/prompt":
        with open("{}", "a") as f:
            f.write(mode + ":" + perm_mode + "\n")
        notif = {{"jsonrpc":"2.0","method":"session/update","params":{{"sessionId":"s-unit","update":{{"sessionUpdate":"agent_message_chunk","content":{{"type":"text","text":"unit-ok"}}}}}}}}
        sys.stdout.write(json.dumps(notif) + "\n")
        resp = {{"jsonrpc":"2.0","id":mid,"result":{{"stopReason":"end_turn"}}}}
    else:
        resp = {{"jsonrpc":"2.0","id":mid,"result":{{}}}}
    sys.stdout.write(json.dumps(resp) + "\n")
    sys.stdout.flush()
"#,
                prompt_log.display()
            ),
        )
        .unwrap();
        std::fs::set_permissions(&fake_acp, std::fs::Permissions::from_mode(0o755)).unwrap();

        let mut supervised_plan = plan(ToolProfile::WriteWorker);
        supervised_plan.permission_policy = TurnPermissionPolicy::Supervised;
        let mut cmd_esc = Command::new(&fake_acp);
        cmd_esc
            .args(AGY_ACP_ARGS)
            .env("TEST_PERM_MODE", "auto_only");
        let err_esc = run_agy_acp_turn_with_identity_guard(
            cmd_esc,
            &supervised_plan,
            &ws_dir,
            Some(&data_dir),
            None,
        )
        .await
        .expect_err("must reject escalated auto mode when default unsupported");
        assert_eq!(err_esc.code, "cli_failed");
        assert_eq!(
            classify_acp_error_category(&err_esc.message),
            AgyAcpErrorCategory::PermissionDenied
        );
        assert!(!prompt_log.exists());

        let mut cmd_downgrade = Command::new(&fake_acp);
        cmd_downgrade
            .args(AGY_ACP_ARGS)
            .env("TEST_PERM_MODE", "auto_with_default");
        let ok_down = run_agy_acp_turn_with_identity_guard(
            cmd_downgrade,
            &supervised_plan,
            &ws_dir,
            Some(&data_dir),
            None,
        )
        .await
        .expect("must downgrade to default mode");
        assert_eq!(ok_down.text, "unit-ok");

        let guard = AgyAcpIdentityGuard {
            expected_identity: Some(AgyAccountIdentity {
                subject: "acct-alpha".to_string(),
                organization: Some("org-one".to_string()),
                source: AgyIdentitySource::AcpSession,
            }),
            require_verified_on_reconnect: true,
        };
        let auto_plan = plan(ToolProfile::WriteWorker);
        let mut cmd_unverified = Command::new(&fake_acp);
        cmd_unverified
            .args(AGY_ACP_ARGS)
            .env("TEST_IDENTITY_MODE", "none");
        let err_unv = run_agy_acp_turn_with_identity_guard(
            cmd_unverified,
            &auto_plan,
            &ws_dir,
            None,
            Some(&guard),
        )
        .await
        .expect_err("unverified reconnect must block");
        assert_eq!(err_unv.code, "account_identity_unverified");

        let mut cmd_mismatch = Command::new(&fake_acp);
        cmd_mismatch
            .args(AGY_ACP_ARGS)
            .env("TEST_IDENTITY_MODE", "mismatch");
        let err_mis = run_agy_acp_turn_with_identity_guard(
            cmd_mismatch,
            &auto_plan,
            &ws_dir,
            None,
            Some(&guard),
        )
        .await
        .expect_err("mismatched reconnect must block");
        assert_eq!(err_mis.code, "account_identity_unverified");

        let mut cmd_match = Command::new(&fake_acp);
        cmd_match
            .args(AGY_ACP_ARGS)
            .env("TEST_IDENTITY_MODE", "match");
        let ok_match = run_agy_acp_turn_with_identity_guard(
            cmd_match,
            &auto_plan,
            &ws_dir,
            None,
            Some(&guard),
        )
        .await
        .expect("matching account and org reconnect must succeed");
        assert_eq!(ok_match.text, "unit-ok");

        let _ = std::fs::remove_dir_all(&temp_root);
    }

    #[test]
    fn pre_connect_pm_mcp_guard_distinguishes_requested_from_observed_and_withholds_unconfirmed() {
        let sink = Arc::new(std::sync::Mutex::new(None));
        let mut state = TurnState::new(
            ToolProfile::ReadOnlyExplorer,
            sink,
            Duration::from_secs(5),
            |_| {},
        );
        let plan = AcpTurnPlan {
            dialect: AcpDialect::Antigravity { asks_user: false },
            private_store: false,
            provider: SupportedProvider::Agy,
            prompt: "hi".to_string(),
            resume_session_id: None,
            fallback_prompt: None,
            model: Some("gemini-pro-orchestrator-neon".to_string()),
            effort: None,
            tool_profile: ToolProfile::ReadOnlyExplorer,
            permission_policy: TurnPermissionPolicy::ReadOnly,
            routing: None,
            readonly_mcp: None,
            session_work_items_mcp: None,
            lsp_bridge_mcp: None,
            inline_report_mcp: None,
            fallback_todo_mcp: None,
            question_mcp: None,
            secret_request_mcp: None,
            skill_mcp: None,
            external_mcp: None,
            attachments: Vec::new(),
            extra_readable_dirs: Vec::new(),
            extra_attachment_roots: Vec::new(),
            web_url: false,
            surface_session_not_found: false,
            require_inline_image: false,
        };
        assert_eq!(
            effective_model_for_state(&plan, &state, &json!({})).as_deref(),
            Some("gemini-pro-orchestrator-neon")
        );
        assert_eq!(
            observed_active_model_for_orchestration(
                state.active_model.as_deref(),
                state.active_config_model.as_deref(),
            ),
            None
        );
        assert_eq!(
            state.pre_connect_pm_mcp_guard(plan.model.as_deref()),
            PreConnectPmMcpGuard::WithholdModelUnconfirmed
        );
        assert!(
            !state
                .pre_connect_pm_mcp_guard(plan.model.as_deref())
                .allows_pm_mcp_attachment()
        );

        let mismatch = evaluate_pre_connect_pm_mcp_guard(&PreConnectModelBinding {
            requested_model: Some("gemini-pro-orchestrator-neon"),
            observed_active_model: Some("gemini-4-neon"),
            observed_config_model: None,
            cli_version: None,
            fingerprint_matched: true,
            probe_ok: true,
            observed_signal: ObservedNativeOrchestrationSignal::None,
        });
        assert_eq!(mismatch, PreConnectPmMcpGuard::WithholdModelBindingMismatch);
        assert!(!mismatch.allows_pm_mcp_attachment());

        let candidate_unverified = evaluate_pre_connect_pm_mcp_guard(&PreConnectModelBinding {
            requested_model: Some("gemini-pro-orchestrator-neon"),
            observed_active_model: Some("gemini-pro-orchestrator-neon"),
            observed_config_model: None,
            cli_version: None,
            fingerprint_matched: true,
            probe_ok: true,
            observed_signal: ObservedNativeOrchestrationSignal::None,
        });
        assert!(matches!(
            candidate_unverified,
            PreConnectPmMcpGuard::WithholdOrchestrationUnverified(cap)
                if cap.mode == ModelOrchestrationMode::Unknown
                    && cap.evidence == af_protocol::pm_delegation::OrchestrationEvidenceKind::Candidate
        ));
        assert!(!candidate_unverified.allows_pm_mcp_attachment());

        assert_eq!(
            observed_active_model_for_orchestration(Some("MODEL_PLACEHOLDER_1"), Some("default"),),
            None
        );

        let init_http = json!({
            "agentCapabilities": { "mcpCapabilities": { "http": true } }
        });
        state.readonly_mcp = Some(ReadOnlyMcpAttachment {
            url: "http://127.0.0.1:4100/ro".to_string(),
            token: "ro-tok".to_string(),
            server_name: "afdesk_ro".to_string(),
            allowed_tool_names: vec!["read_file".to_string()],
            mcp_config_path: None,
            pm_swarm: Some(crate::providers::PmSwarmMcpAttachment {
                url: "http://127.0.0.1:4101/pm".to_string(),
                token: "pm-tok".to_string(),
                server_name: "afdesk_pm".to_string(),
                allowed_tool_names: vec![
                    "get_project_status".to_string(),
                    PM_CONSULT_TOOL_NAME.to_string(),
                ],
                mcp_config_path: None,
            }),
        });
        let fields_with_consult = state
            .build_session_mcp_fields(&init_http)
            .expect("build mcp fields");
        let names: Vec<&str> = fields_with_consult["mcpServers"]
            .as_array()
            .expect("mcpServers")
            .iter()
            .filter_map(|srv| srv["name"].as_str())
            .collect();
        assert_eq!(names, vec!["afdesk_ro"]);
        assert_eq!(
            fields_with_consult["_meta"]["antigravity"]["eagerMcpServers"],
            json!(["afdesk_ro"])
        );

        let guarded_fields = state
            .build_session_mcp_fields_with_pre_connect_guard(
                &init_http,
                PreConnectPmMcpGuard::WithholdModelUnconfirmed,
            )
            .expect("guarded fields");
        assert_eq!(
            guarded_fields["_meta"]["antigravity"]["eagerMcpServers"],
            json!(["afdesk_ro"])
        );

        if let Some(ro) = &mut state.readonly_mcp
            && let Some(pm) = &mut ro.pm_swarm
        {
            pm.allowed_tool_names = vec!["get_project_status".to_string()];
        }
        let legacy_fields = state
            .build_session_mcp_fields(&init_http)
            .expect("legacy fields");
        assert_eq!(
            legacy_fields["_meta"]["antigravity"]["eagerMcpServers"],
            json!(["afdesk_ro", "afdesk_pm"])
        );
        let legacy_strict = state
            .build_session_mcp_fields_with_pre_connect_guard(
                &init_http,
                PreConnectPmMcpGuard::WithholdModelUnconfirmed,
            )
            .expect("legacy strict fields");
        assert_eq!(
            legacy_strict["_meta"]["antigravity"]["eagerMcpServers"],
            json!(["afdesk_ro"])
        );
    }

    #[tokio::test]
    async fn resumed_non_readonly_turn_exits_plan_mode_and_resets_default_model() {
        for policy in [
            TurnPermissionPolicy::Supervised,
            TurnPermissionPolicy::WorkspaceAutoEdit,
            TurnPermissionPolicy::FullBypass,
        ] {
            let (client, agent) = tokio::io::duplex(1 << 16);
            let (client_read, client_write) = tokio::io::split(client);
            let (agent_read, mut agent_write) = tokio::io::split(agent);
            let agent_task = tokio::spawn(async move {
                let mut lines = BufReader::new(agent_read).lines();
                let mut log = Vec::new();
                while let Ok(Some(line)) = lines.next_line().await {
                    let msg: Value = serde_json::from_str(&line).expect("json");
                    log.push(msg.clone());
                    let method = msg["method"].as_str().unwrap_or_default().to_string();
                    let id = msg["id"].clone();
                    let reply = match method.as_str() {
                        "initialize" => json!({
                            "jsonrpc": "2.0",
                            "id": id,
                            "result": {
                                "protocolVersion": 1,
                                "agentCapabilities": { "sessionCapabilities": { "resume": {} } }
                            }
                        }),
                        "session/resume" => json!({
                            "jsonrpc": "2.0",
                            "id": id,
                            "result": {
                                "sessionId": "resumed-plan-1",
                                "modes": {
                                    "currentModeId": "plan",
                                    "availableModes": [{ "id": "default" }, { "id": "plan" }]
                                },
                                "configOptions": [
                                    {
                                        "id": "model",
                                        "currentValue": "gemini-3.8-flash",
                                        "options": [
                                            { "value": "default" },
                                            { "value": "gemini-3.8-flash" }
                                        ]
                                    }
                                ]
                            }
                        }),
                        "session/set_config_option" => json!({
                            "jsonrpc": "2.0",
                            "id": id,
                            "result": {
                                "configOptions": [
                                    {
                                        "id": msg["params"]["configId"],
                                        "currentValue": msg["params"]["value"]
                                    }
                                ]
                            }
                        }),
                        "session/set_mode" => json!({
                            "jsonrpc": "2.0",
                            "id": id,
                            "result": { "currentModeId": msg["params"]["modeId"] }
                        }),
                        "session/prompt" => json!({
                            "jsonrpc": "2.0",
                            "id": id,
                            "result": { "stopReason": "end_turn" }
                        }),
                        _ => json!({ "jsonrpc": "2.0", "id": id, "result": {} }),
                    };
                    if agent_write
                        .write_all(format!("{reply}\n").as_bytes())
                        .await
                        .is_err()
                    {
                        break;
                    }
                }
                log
            });
            let mut turn_plan = plan(ToolProfile::WriteWorker);
            turn_plan.permission_policy = policy;
            turn_plan.resume_session_id = Some("resumed-plan-1".to_string());
            turn_plan.model = None;
            let noop_progress: fn(CliProgressSignal) = |_| {};
            let mut state = TurnState::new(
                turn_plan.tool_profile,
                UsageSnapshotSink::default(),
                Duration::from_secs(10),
                noop_progress,
            );
            state.permission_policy = policy;
            let mut conn = AcpConnection::new(client_write, client_read, Duration::from_secs(10));
            let outcome = drive_turn(&mut conn, &mut state, &turn_plan, "/tmp").await;
            drop(conn);
            let log = agent_task.await.expect("agent task");
            assert_eq!(outcome.ok().as_deref(), Some("end_turn"), "{policy:?}");
            assert_eq!(state.active_mode.as_deref(), Some("default"), "{policy:?}");
            assert!(
                log.iter().any(|msg| {
                    msg["method"] == "session/set_mode" && msg["params"]["modeId"] == "default"
                }),
                "{policy:?}: expected session/set_mode default, got {log:?}"
            );
            assert!(
                log.iter().any(|msg| {
                    msg["method"] == "session/set_config_option"
                        && msg["params"]["configId"] == "model"
                        && msg["params"]["value"] == "default"
                }),
                "{policy:?}: expected model reset to default, got {log:?}"
            );
        }

        let (client, agent) = tokio::io::duplex(1 << 16);
        let (client_read, client_write) = tokio::io::split(client);
        let (agent_read, mut agent_write) = tokio::io::split(agent);
        let stuck_task = tokio::spawn(async move {
            let mut lines = BufReader::new(agent_read).lines();
            let mut log = Vec::new();
            while let Ok(Some(line)) = lines.next_line().await {
                let msg: Value = serde_json::from_str(&line).expect("json");
                log.push(msg.clone());
                let method = msg["method"].as_str().unwrap_or_default().to_string();
                let id = msg["id"].clone();
                let reply = match method.as_str() {
                    "initialize" => json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "result": {
                            "protocolVersion": 1,
                            "agentCapabilities": { "sessionCapabilities": { "resume": {} } }
                        }
                    }),
                    "session/resume" => json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "result": {
                            "sessionId": "resumed-plan-stuck",
                            "modes": {
                                "currentModeId": "plan",
                                "availableModes": [{ "id": "plan" }]
                            }
                        }
                    }),
                    _ => json!({ "jsonrpc": "2.0", "id": id, "result": {} }),
                };
                if agent_write
                    .write_all(format!("{reply}\n").as_bytes())
                    .await
                    .is_err()
                {
                    break;
                }
            }
            log
        });
        let mut stuck_plan = plan(ToolProfile::WriteWorker);
        stuck_plan.permission_policy = TurnPermissionPolicy::WorkspaceAutoEdit;
        stuck_plan.resume_session_id = Some("resumed-plan-stuck".to_string());
        let noop_progress: fn(CliProgressSignal) = |_| {};
        let mut stuck_state = TurnState::new(
            stuck_plan.tool_profile,
            UsageSnapshotSink::default(),
            Duration::from_secs(10),
            noop_progress,
        );
        stuck_state.permission_policy = TurnPermissionPolicy::WorkspaceAutoEdit;
        let mut stuck_conn = AcpConnection::new(client_write, client_read, Duration::from_secs(10));
        let stuck_outcome =
            drive_turn(&mut stuck_conn, &mut stuck_state, &stuck_plan, "/tmp").await;
        drop(stuck_conn);
        let stuck_log = stuck_task.await.expect("stuck agent task");
        assert!(stuck_outcome.is_err());
        assert!(
            !stuck_log
                .iter()
                .any(|msg| msg["method"] == "session/prompt")
        );
    }

    #[tokio::test]
    async fn resumed_default_model_reject_aborts_and_success_resets_thought_level() {
        let (client, agent) = tokio::io::duplex(1 << 16);
        let (client_read, client_write) = tokio::io::split(client);
        let (agent_read, mut agent_write) = tokio::io::split(agent);
        let reject_task = tokio::spawn(async move {
            let mut lines = BufReader::new(agent_read).lines();
            let mut log = Vec::new();
            while let Ok(Some(line)) = lines.next_line().await {
                let msg: Value = serde_json::from_str(&line).expect("json");
                log.push(msg.clone());
                let method = msg["method"].as_str().unwrap_or_default().to_string();
                let id = msg["id"].clone();
                let reply = match method.as_str() {
                    "initialize" => json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "result": {
                            "protocolVersion": 1,
                            "agentCapabilities": { "sessionCapabilities": { "resume": {} } }
                        }
                    }),
                    "session/resume" => json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "result": {
                            "sessionId": "resumed-reject-model",
                            "modes": {
                                "currentModeId": "default",
                                "availableModes": [{ "id": "default" }]
                            },
                            "configOptions": [
                                {
                                    "id": "model",
                                    "currentValue": "gemini-3.8-flash",
                                    "options": [
                                        { "value": "default" },
                                        { "value": "gemini-3.8-flash" }
                                    ]
                                }
                            ]
                        }
                    }),
                    "session/set_config_option" => json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "error": { "code": -32602, "message": "model switch rejected" }
                    }),
                    _ => json!({ "jsonrpc": "2.0", "id": id, "result": {} }),
                };
                if agent_write
                    .write_all(format!("{reply}\n").as_bytes())
                    .await
                    .is_err()
                {
                    break;
                }
            }
            log
        });
        let mut reject_plan = plan(ToolProfile::WriteWorker);
        reject_plan.permission_policy = TurnPermissionPolicy::WorkspaceAutoEdit;
        reject_plan.resume_session_id = Some("resumed-reject-model".to_string());
        reject_plan.model = None;
        let noop_progress: fn(CliProgressSignal) = |_| {};
        let mut reject_state = TurnState::new(
            reject_plan.tool_profile,
            UsageSnapshotSink::default(),
            Duration::from_secs(10),
            noop_progress,
        );
        reject_state.permission_policy = TurnPermissionPolicy::WorkspaceAutoEdit;
        let mut reject_conn =
            AcpConnection::new(client_write, client_read, Duration::from_secs(10));
        let reject_outcome =
            drive_turn(&mut reject_conn, &mut reject_state, &reject_plan, "/tmp").await;
        drop(reject_conn);
        let reject_log = reject_task.await.expect("reject agent task");
        assert!(reject_outcome.is_err(), "rejected default reset must abort");
        assert!(
            !reject_log
                .iter()
                .any(|msg| msg["method"] == "session/prompt"),
            "prompt must not be sent after rejected default model reset: {reject_log:?}"
        );

        let (client, agent) = tokio::io::duplex(1 << 16);
        let (client_read, client_write) = tokio::io::split(client);
        let (agent_read, mut agent_write) = tokio::io::split(agent);
        let effort_task = tokio::spawn(async move {
            let mut lines = BufReader::new(agent_read).lines();
            let mut log = Vec::new();
            while let Ok(Some(line)) = lines.next_line().await {
                let msg: Value = serde_json::from_str(&line).expect("json");
                log.push(msg.clone());
                let method = msg["method"].as_str().unwrap_or_default().to_string();
                let id = msg["id"].clone();
                let reply = match method.as_str() {
                    "initialize" => json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "result": {
                            "protocolVersion": 1,
                            "agentCapabilities": { "sessionCapabilities": { "resume": {} } }
                        }
                    }),
                    "session/resume" => json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "result": {
                            "sessionId": "resumed-reset-effort",
                            "modes": {
                                "currentModeId": "default",
                                "availableModes": [{ "id": "default" }]
                            },
                            "configOptions": [
                                {
                                    "id": "model",
                                    "currentValue": "gemini-3.8-flash",
                                    "options": [
                                        { "value": "default" },
                                        { "value": "gemini-3.8-flash" }
                                    ]
                                },
                                {
                                    "id": "thought_level",
                                    "currentValue": "high",
                                    "options": [
                                        { "value": "low" },
                                        { "value": "high" }
                                    ]
                                }
                            ]
                        }
                    }),
                    "session/set_config_option" => json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "result": {
                            "configOptions": [
                                {
                                    "id": msg["params"]["configId"],
                                    "currentValue": msg["params"]["value"]
                                }
                            ]
                        }
                    }),
                    "session/prompt" => json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "result": { "stopReason": "end_turn" }
                    }),
                    _ => json!({ "jsonrpc": "2.0", "id": id, "result": {} }),
                };
                if agent_write
                    .write_all(format!("{reply}\n").as_bytes())
                    .await
                    .is_err()
                {
                    break;
                }
            }
            log
        });
        let mut effort_plan = plan(ToolProfile::WriteWorker);
        effort_plan.permission_policy = TurnPermissionPolicy::WorkspaceAutoEdit;
        effort_plan.resume_session_id = Some("resumed-reset-effort".to_string());
        effort_plan.model = None;
        effort_plan.effort = Some("high".to_string());
        let mut effort_state = TurnState::new(
            effort_plan.tool_profile,
            UsageSnapshotSink::default(),
            Duration::from_secs(10),
            noop_progress,
        );
        effort_state.permission_policy = TurnPermissionPolicy::WorkspaceAutoEdit;
        let mut effort_conn =
            AcpConnection::new(client_write, client_read, Duration::from_secs(10));
        let effort_outcome =
            drive_turn(&mut effort_conn, &mut effort_state, &effort_plan, "/tmp").await;
        drop(effort_conn);
        let effort_log = effort_task.await.expect("effort agent task");
        assert_eq!(effort_outcome.ok().as_deref(), Some("end_turn"));
        assert!(
            effort_log.iter().any(|msg| {
                msg["method"] == "session/set_config_option"
                    && msg["params"]["configId"] == "thought_level"
                    && msg["params"]["value"] == "high"
            }),
            "thought_level must be re-applied after default model reset: {effort_log:?}"
        );
    }

    #[tokio::test]
    async fn session_load_delayed_unflagged_replay_during_setup_does_not_pollute_evidence_or_cost()
    {
        for fail_in_setup in [true, false] {
            let mut load_plan = plan(ToolProfile::WriteWorker);
            load_plan.resume_session_id = Some("hist-delayed-setup".to_string());
            load_plan.model = Some("gemini-4-neon".to_string());
            load_plan.permission_policy = TurnPermissionPolicy::Supervised;
            let evidence = Arc::new(std::sync::Mutex::new(TurnExecutionEvidence::for_turn(true)));
            let (client, agent) = tokio::io::duplex(1 << 16);
            let (client_read, client_write) = tokio::io::split(client);
            let (agent_read, mut agent_write) = tokio::io::split(agent);
            let agent_task = tokio::spawn(async move {
                let mut saw_close = false;
                let mut lines = BufReader::new(agent_read).lines();
                while let Ok(Some(line)) = lines.next_line().await {
                    let msg: Value = serde_json::from_str(&line).expect("json");
                    let Some(method) = msg.get("method").and_then(Value::as_str) else {
                        continue;
                    };
                    let id = msg["id"].clone();
                    match method {
                        "initialize" => {
                            let frame = json!({
                                "jsonrpc": "2.0",
                                "id": id,
                                "result": {
                                    "protocolVersion": 1,
                                    "agentCapabilities": {
                                        "loadSession": true,
                                        "sessionCapabilities": { "close": {} }
                                    }
                                }
                            });
                            let _ = agent_write.write_all(format!("{frame}\n").as_bytes()).await;
                        }
                        "session/load" => {
                            let frame = json!({
                                "jsonrpc": "2.0",
                                "id": id,
                                "result": {
                                    "sessionId": "hist-delayed-setup",
                                    "modes": {
                                        "currentModeId": "plan",
                                        "availableModes": [{ "id": "default" }, { "id": "plan" }]
                                    },
                                    "configOptions": [
                                        {
                                            "id": "model",
                                            "currentValue": "gemini-3.8-flash",
                                            "options": [
                                                { "value": "gemini-3.8-flash" },
                                                { "value": "gemini-4-neon" }
                                            ]
                                        }
                                    ]
                                }
                            });
                            let _ = agent_write.write_all(format!("{frame}\n").as_bytes()).await;
                        }
                        "session/set_config_option" => {
                            tokio::time::sleep(Duration::from_millis(10)).await;
                            let replay_frames = [
                                json!({
                                    "jsonrpc": "2.0",
                                    "method": "session/update",
                                    "params": {
                                        "sessionId": "hist-delayed-setup",
                                        "update": {
                                            "sessionUpdate": "tool_call",
                                            "toolCallId": "delayed-hist-tc",
                                            "title": "Old shell",
                                            "kind": "execute"
                                        }
                                    }
                                }),
                                json!({
                                    "jsonrpc": "2.0",
                                    "method": "session/update",
                                    "params": {
                                        "sessionId": "hist-delayed-setup",
                                        "update": {
                                            "sessionUpdate": "tool_call_update",
                                            "toolCallId": "delayed-hist-tc",
                                            "status": "completed"
                                        }
                                    }
                                }),
                                json!({
                                    "jsonrpc": "2.0",
                                    "method": "session/update",
                                    "params": {
                                        "sessionId": "hist-delayed-setup",
                                        "update": {
                                            "sessionUpdate": "agent_message_chunk",
                                            "content": { "type": "text", "text": "old text" }
                                        }
                                    }
                                }),
                                json!({
                                    "jsonrpc": "2.0",
                                    "method": "session/update",
                                    "params": {
                                        "sessionId": "hist-delayed-setup",
                                        "update": {
                                            "sessionUpdate": "usage_update",
                                            "cost": { "amount": 9.99, "currency": "USD" },
                                            "usage": { "inputTokens": 4096, "outputTokens": 512 }
                                        }
                                    }
                                }),
                                json!({
                                    "jsonrpc": "2.0",
                                    "method": "session/update",
                                    "params": {
                                        "sessionId": "hist-delayed-setup",
                                        "update": {
                                            "sessionUpdate": "current_mode_update",
                                            "modeId": "default"
                                        }
                                    }
                                }),
                                json!({
                                    "jsonrpc": "2.0",
                                    "method": "session/update",
                                    "params": {
                                        "sessionId": "hist-delayed-setup",
                                        "update": {
                                            "sessionUpdate": "config_option_update",
                                            "configOptions": [
                                                {
                                                    "id": "thought_level",
                                                    "currentValue": "high",
                                                    "options": [
                                                        { "value": "low" },
                                                        { "value": "high" }
                                                    ]
                                                }
                                            ]
                                        }
                                    }
                                }),
                            ];
                            for frame in replay_frames {
                                let _ =
                                    agent_write.write_all(format!("{frame}\n").as_bytes()).await;
                            }
                            let reply = if fail_in_setup {
                                json!({
                                    "jsonrpc": "2.0",
                                    "id": id,
                                    "result": {
                                        "configOptions": [
                                            { "id": "model", "currentValue": "MODEL_PLACEHOLDER_9" }
                                        ]
                                    }
                                })
                            } else {
                                json!({
                                    "jsonrpc": "2.0",
                                    "id": id,
                                    "result": {
                                        "configOptions": [
                                            { "id": "model", "currentValue": "gemini-4-neon" }
                                        ]
                                    }
                                })
                            };
                            let _ = agent_write.write_all(format!("{reply}\n").as_bytes()).await;
                        }
                        "session/prompt" => {
                            let frames = [
                                json!({
                                    "jsonrpc": "2.0",
                                    "method": "session/update",
                                    "params": {
                                        "sessionId": "hist-delayed-setup",
                                        "_meta": { "isReplay": true },
                                        "update": {
                                            "sessionUpdate": "usage_update",
                                            "cost": { "amount": 99.0, "currency": "USD" },
                                            "usage": { "inputTokens": 8888, "outputTokens": 777 }
                                        }
                                    }
                                }),
                                json!({
                                    "jsonrpc": "2.0",
                                    "method": "session/update",
                                    "params": {
                                        "sessionId": "hist-delayed-setup",
                                        "update": {
                                            "sessionUpdate": "tool_call",
                                            "toolCallId": "live-tc-1",
                                            "title": "Live read",
                                            "kind": "read"
                                        }
                                    }
                                }),
                                json!({
                                    "jsonrpc": "2.0",
                                    "method": "session/update",
                                    "params": {
                                        "sessionId": "hist-delayed-setup",
                                        "update": {
                                            "sessionUpdate": "agent_message_chunk",
                                            "content": { "type": "text", "text": "live reply" }
                                        }
                                    }
                                }),
                                json!({
                                    "jsonrpc": "2.0",
                                    "method": "session/update",
                                    "params": {
                                        "sessionId": "hist-delayed-setup",
                                        "update": {
                                            "sessionUpdate": "usage_update",
                                            "cost": { "amount": 0.25, "currency": "USD" }
                                        }
                                    }
                                }),
                                json!({
                                    "jsonrpc": "2.0",
                                    "id": id,
                                    "result": {
                                        "stopReason": "end_turn",
                                        "usage": { "inputTokens": 120, "outputTokens": 30 }
                                    }
                                }),
                            ];
                            for frame in frames {
                                let _ =
                                    agent_write.write_all(format!("{frame}\n").as_bytes()).await;
                            }
                        }
                        "session/close" => {
                            let delayed_close_frames = [
                                json!({
                                    "jsonrpc": "2.0",
                                    "method": "session/update",
                                    "params": {
                                        "sessionId": "hist-delayed-setup",
                                        "update": {
                                            "sessionUpdate": "tool_call",
                                            "toolCallId": "close-delayed-tc",
                                            "title": "Close replay tool",
                                            "kind": "execute"
                                        }
                                    }
                                }),
                                json!({
                                    "jsonrpc": "2.0",
                                    "method": "session/update",
                                    "params": {
                                        "sessionId": "hist-delayed-setup",
                                        "update": {
                                            "sessionUpdate": "agent_message_chunk",
                                            "content": { "type": "text", "text": "close replay text" }
                                        }
                                    }
                                }),
                                json!({
                                    "jsonrpc": "2.0",
                                    "method": "session/update",
                                    "params": {
                                        "sessionId": "hist-delayed-setup",
                                        "update": {
                                            "sessionUpdate": "usage_update",
                                            "cost": { "amount": 77.77, "currency": "USD" },
                                            "usage": { "inputTokens": 5555, "outputTokens": 666 }
                                        }
                                    }
                                }),
                            ];
                            for frame in delayed_close_frames {
                                let _ =
                                    agent_write.write_all(format!("{frame}\n").as_bytes()).await;
                            }
                            let reply = json!({ "jsonrpc": "2.0", "id": id, "result": {} });
                            let _ = agent_write.write_all(format!("{reply}\n").as_bytes()).await;
                            saw_close = true;
                        }
                        _ => {
                            let frame = json!({ "jsonrpc": "2.0", "id": id, "result": {} });
                            let _ = agent_write.write_all(format!("{frame}\n").as_bytes()).await;
                        }
                    }
                }
                saw_close
            });
            let noop_progress: fn(CliProgressSignal) = |_| {};
            let mut state = TurnState::new(
                load_plan.tool_profile,
                UsageSnapshotSink::default(),
                Duration::from_secs(30),
                noop_progress,
            );
            state.permission_policy = load_plan.permission_policy;
            state.evidence_sink = Some(Arc::clone(&evidence));
            let mut conn = AcpConnection::new(client_write, client_read, Duration::from_secs(30));
            let outcome = drive_turn(&mut conn, &mut state, &load_plan, "/tmp/work").await;
            if fail_in_setup {
                conn.close_session(&mut state).await;
            }
            drop(conn);
            let saw_close = agent_task.await.expect("agent task");
            let ev = evidence.lock().expect("ev").clone();
            assert!(!state.loading_history);
            assert_eq!(state.active_mode.as_deref(), Some("default"));
            assert_eq!(state.active_thought_level.as_deref(), Some("high"));
            if fail_in_setup {
                assert!(matches!(outcome, Err(AcpFailure::Protocol(_))));
                assert!(saw_close);
                assert_eq!(ev.tool_use_count, 0);
                assert_eq!(ev.output_text_bytes, 0);
                assert_eq!(ev.usage.input_tokens, 0);
                assert_eq!(ev.usage.output_tokens, 0);
                assert!(ev.is_side_effect_free());
                assert_eq!(state.usage.reported_cost_usd, None);
            } else {
                assert_eq!(outcome.expect("turn ok"), "end_turn");
                assert!(state.resumed_session);
                assert_eq!(ev.tool_use_count, 1);
                assert_eq!(ev.output_text_bytes, "live reply".len() as u64);
                assert_eq!(ev.usage.input_tokens, 120);
                assert_eq!(ev.usage.output_tokens, 30);
                let output = state.finish("end_turn", &[]).expect("output");
                assert_eq!(output.parsed.text, "live reply");
                assert_eq!(output.parsed.tool_events.len(), 1);
                let usage = output.usage.expect("usage");
                assert_eq!(usage.reported_cost_usd, Some(0.25));
                assert_eq!(usage.acp_session_id.as_deref(), Some("hist-delayed-setup"));
                assert!(usage.acp_is_resumed);
            }
        }
    }

    #[tokio::test]
    async fn session_load_split_frame_replay_started_during_history_load_is_suppressed() {
        let cases = [
            (
                "usage_update",
                json!({
                    "jsonrpc": "2.0",
                    "method": "session/update",
                    "params": {
                        "sessionId": "hist-split",
                        "update": {
                            "sessionUpdate": "usage_update",
                            "cost": { "amount": 99.99, "currency": "USD" },
                            "usage": { "inputTokens": 7777, "outputTokens": 888 }
                        }
                    }
                }),
                None,
            ),
            (
                "tool_call",
                json!({
                    "jsonrpc": "2.0",
                    "method": "session/update",
                    "params": {
                        "sessionId": "hist-split",
                        "update": {
                            "sessionUpdate": "tool_call",
                            "toolCallId": "split-hist-tc",
                            "title": "Split replay tool",
                            "kind": "execute"
                        }
                    }
                }),
                None,
            ),
            (
                "current_mode_update",
                json!({
                    "jsonrpc": "2.0",
                    "method": "session/update",
                    "params": {
                        "sessionId": "hist-split",
                        "update": {
                            "sessionUpdate": "current_mode_update",
                            "modeId": "plan"
                        }
                    }
                }),
                Some("plan"),
            ),
        ];

        for (label, split_frame, expected_mode) in cases {
            let mut load_plan = plan(ToolProfile::WriteWorker);
            load_plan.resume_session_id = Some("hist-split".to_string());
            load_plan.model = Some("gemini-4-neon".to_string());
            load_plan.permission_policy = TurnPermissionPolicy::Supervised;
            let evidence = Arc::new(std::sync::Mutex::new(TurnExecutionEvidence::for_turn(true)));
            let (client, agent) = tokio::io::duplex(1 << 16);
            let (client_read, client_write) = tokio::io::split(client);
            let (agent_read, mut agent_write) = tokio::io::split(agent);
            let split_wire = format!("{split_frame}\n");
            let split_at = split_wire.len() / 2;
            let (first_half, second_half) = split_wire.split_at(split_at);
            let first_half = first_half.to_string();
            let second_half = second_half.to_string();

            let agent_task = tokio::spawn(async move {
                let mut lines = BufReader::new(agent_read).lines();
                while let Ok(Some(line)) = lines.next_line().await {
                    let msg: Value = serde_json::from_str(&line).expect("json");
                    let Some(method) = msg.get("method").and_then(Value::as_str) else {
                        continue;
                    };
                    let id = msg["id"].clone();
                    match method {
                        "initialize" => {
                            let frame = json!({
                                "jsonrpc": "2.0",
                                "id": id,
                                "result": {
                                    "protocolVersion": 1,
                                    "agentCapabilities": { "loadSession": true }
                                }
                            });
                            let _ = agent_write.write_all(format!("{frame}\n").as_bytes()).await;
                        }
                        "session/load" => {
                            let frame = json!({
                                "jsonrpc": "2.0",
                                "id": id,
                                "result": {
                                    "sessionId": "hist-split",
                                    "modes": {
                                        "currentModeId": "default",
                                        "availableModes": [{ "id": "default" }, { "id": "plan" }]
                                    },
                                    "configOptions": [
                                        {
                                            "id": "model",
                                            "currentValue": "gemini-3.8-flash",
                                            "options": [
                                                { "value": "gemini-3.8-flash" },
                                                { "value": "gemini-4-neon" }
                                            ]
                                        }
                                    ]
                                }
                            });
                            let _ = agent_write.write_all(format!("{frame}\n").as_bytes()).await;
                        }
                        "session/set_config_option" => {
                            let reply = json!({
                                "jsonrpc": "2.0",
                                "id": id,
                                "result": {
                                    "configOptions": [
                                        { "id": "model", "currentValue": "gemini-4-neon" }
                                    ]
                                }
                            });
                            let combined = format!("{reply}\n{first_half}");
                            let _ = agent_write.write_all(combined.as_bytes()).await;
                        }
                        "session/prompt" => {
                            let frames = [
                                json!({
                                    "jsonrpc": "2.0",
                                    "method": "session/update",
                                    "params": {
                                        "sessionId": "hist-split",
                                        "update": {
                                            "sessionUpdate": "agent_message_chunk",
                                            "content": { "type": "text", "text": "live after split" }
                                        }
                                    }
                                }),
                                json!({
                                    "jsonrpc": "2.0",
                                    "method": "session/update",
                                    "params": {
                                        "sessionId": "hist-split",
                                        "update": {
                                            "sessionUpdate": "usage_update",
                                            "cost": { "amount": 0.42, "currency": "USD" }
                                        }
                                    }
                                }),
                                json!({
                                    "jsonrpc": "2.0",
                                    "id": id,
                                    "result": {
                                        "stopReason": "end_turn",
                                        "usage": { "inputTokens": 50, "outputTokens": 20 }
                                    }
                                }),
                            ];
                            let mut tail = second_half.clone();
                            for frame in frames {
                                tail.push_str(&format!("{frame}\n"));
                            }
                            let _ = agent_write.write_all(tail.as_bytes()).await;
                        }
                        _ => {
                            let frame = json!({ "jsonrpc": "2.0", "id": id, "result": {} });
                            let _ = agent_write.write_all(format!("{frame}\n").as_bytes()).await;
                        }
                    }
                }
            });

            let noop_progress: fn(CliProgressSignal) = |_| {};
            let mut state = TurnState::new(
                load_plan.tool_profile,
                UsageSnapshotSink::default(),
                Duration::from_secs(30),
                noop_progress,
            );
            state.permission_policy = load_plan.permission_policy;
            state.evidence_sink = Some(Arc::clone(&evidence));
            let mut conn = AcpConnection::new(client_write, client_read, Duration::from_secs(30));
            let outcome = drive_turn(&mut conn, &mut state, &load_plan, "/tmp/work").await;
            drop(conn);
            let _ = agent_task.await;

            assert_eq!(outcome.expect("turn ok"), "end_turn", "{label}");
            assert!(!state.loading_history, "{label}");
            if let Some(mode) = expected_mode {
                assert_eq!(state.active_mode.as_deref(), Some(mode), "{label}");
            } else {
                assert_eq!(state.active_mode.as_deref(), Some("default"), "{label}");
            }
            let ev = evidence.lock().expect("ev").clone();
            assert_eq!(ev.tool_use_count, 0, "{label}");
            assert_eq!(
                ev.output_text_bytes,
                "live after split".len() as u64,
                "{label}"
            );
            assert_eq!(ev.usage.input_tokens, 50, "{label}");
            assert_eq!(ev.usage.output_tokens, 20, "{label}");
            let output = state.finish("end_turn", &[]).expect("output");
            assert_eq!(output.parsed.text, "live after split", "{label}");
            assert!(output.parsed.tool_events.is_empty(), "{label}");
            assert_eq!(
                output.usage.expect("usage").reported_cost_usd,
                Some(0.42),
                "{label}"
            );
        }
    }

    #[tokio::test]
    async fn session_resume_side_effect_evidence_blocks_load_and_new_session_fallback() {
        struct Case {
            label: &'static str,
            error_code: i64,
            error_message: &'static str,
            incoming_frame: Value,
            attach_evidence_sink: bool,
            expect_fallback_to_new: bool,
            expected_tool_count: u64,
            expected_permission_requests: u64,
            expected_input_tokens: i64,
        }
        let cases = [
            Case {
                label: "tool_call_before_method_not_found_blocks_load_and_new",
                error_code: JSONRPC_METHOD_NOT_FOUND,
                error_message: "Method not found",
                incoming_frame: json!({
                    "jsonrpc": "2.0",
                    "method": "session/update",
                    "params": {
                        "sessionId": "resume-se-1",
                        "update": {
                            "sessionUpdate": "tool_call",
                            "toolCallId": "tc-1",
                            "title": "Side effect",
                            "kind": "execute"
                        }
                    }
                }),
                attach_evidence_sink: true,
                expect_fallback_to_new: false,
                expected_tool_count: 1,
                expected_permission_requests: 0,
                expected_input_tokens: 0,
            },
            Case {
                label: "tool_call_update_before_session_not_found_blocks_new",
                error_code: -32002,
                error_message: "session not found",
                incoming_frame: json!({
                    "jsonrpc": "2.0",
                    "method": "session/update",
                    "params": {
                        "sessionId": "resume-se-1",
                        "update": {
                            "sessionUpdate": "tool_call_update",
                            "toolCallId": "tc-2",
                            "status": "in_progress"
                        }
                    }
                }),
                attach_evidence_sink: true,
                expect_fallback_to_new: false,
                expected_tool_count: 1,
                expected_permission_requests: 0,
                expected_input_tokens: 0,
            },
            Case {
                label: "usage_tokens_before_session_not_found_blocks_new",
                error_code: -32002,
                error_message: "session not found",
                incoming_frame: json!({
                    "jsonrpc": "2.0",
                    "method": "session/update",
                    "params": {
                        "sessionId": "resume-se-1",
                        "update": {
                            "sessionUpdate": "usage_update",
                            "usage": { "inputTokens": 256, "outputTokens": 32 }
                        }
                    }
                }),
                attach_evidence_sink: true,
                expect_fallback_to_new: false,
                expected_tool_count: 0,
                expected_permission_requests: 0,
                expected_input_tokens: 256,
            },
            Case {
                label: "request_permission_before_method_not_found_blocks_load_and_new",
                error_code: JSONRPC_METHOD_NOT_FOUND,
                error_message: "Method not found",
                incoming_frame: json!({
                    "jsonrpc": "2.0",
                    "id": 77,
                    "method": "session/request_permission",
                    "params": {
                        "sessionId": "resume-se-1",
                        "toolCall": {
                            "toolCallId": "perm-1",
                            "kind": "execute"
                        },
                        "options": [
                            { "optionId": "reject", "kind": "reject_once" }
                        ]
                    }
                }),
                attach_evidence_sink: true,
                expect_fallback_to_new: false,
                expected_tool_count: 0,
                expected_permission_requests: 1,
                expected_input_tokens: 0,
            },
            Case {
                label: "tool_call_without_evidence_sink_still_blocks_new",
                error_code: -32002,
                error_message: "session not found",
                incoming_frame: json!({
                    "jsonrpc": "2.0",
                    "method": "session/update",
                    "params": {
                        "sessionId": "resume-se-1",
                        "update": {
                            "sessionUpdate": "tool_call",
                            "toolCallId": "tc-3",
                            "title": "No sink side effect",
                            "kind": "edit"
                        }
                    }
                }),
                attach_evidence_sink: false,
                expect_fallback_to_new: false,
                expected_tool_count: 0,
                expected_permission_requests: 0,
                expected_input_tokens: 0,
            },
            Case {
                label: "explicit_replay_before_session_not_found_allows_new_fallback",
                error_code: -32002,
                error_message: "session not found",
                incoming_frame: json!({
                    "jsonrpc": "2.0",
                    "method": "session/update",
                    "params": {
                        "sessionId": "resume-se-1",
                        "_meta": { "isReplay": true },
                        "update": {
                            "sessionUpdate": "tool_call",
                            "toolCallId": "tc-replay",
                            "title": "Replay tool",
                            "kind": "execute"
                        }
                    }
                }),
                attach_evidence_sink: true,
                expect_fallback_to_new: true,
                expected_tool_count: 0,
                expected_permission_requests: 0,
                expected_input_tokens: 0,
            },
        ];

        for case in cases {
            let mut turn_plan = plan(ToolProfile::WriteWorker);
            turn_plan.resume_session_id = Some("resume-se-1".to_string());
            turn_plan.fallback_prompt = Some("[Previous Conversation Handoff]\nhello".to_string());
            turn_plan.surface_session_not_found = false;
            let evidence = Arc::new(std::sync::Mutex::new(TurnExecutionEvidence::for_turn(true)));
            let (client, agent) = tokio::io::duplex(1 << 16);
            let (client_read, client_write) = tokio::io::split(client);
            let (agent_read, mut agent_write) = tokio::io::split(agent);
            let incoming_frame = case.incoming_frame;
            let error_code = case.error_code;
            let error_message = case.error_message;
            let agent_task = tokio::spawn(async move {
                let mut methods = Vec::new();
                let mut lines = BufReader::new(agent_read).lines();
                while let Ok(Some(line)) = lines.next_line().await {
                    let msg: Value = serde_json::from_str(&line).expect("json");
                    let Some(method) = msg.get("method").and_then(Value::as_str) else {
                        continue;
                    };
                    methods.push(method.to_string());
                    let id = msg["id"].clone();
                    match method {
                        "initialize" => {
                            let frame = json!({
                                "jsonrpc": "2.0",
                                "id": id,
                                "result": {
                                    "protocolVersion": 1,
                                    "agentCapabilities": {
                                        "loadSession": true,
                                        "sessionCapabilities": { "resume": {} }
                                    }
                                }
                            });
                            let _ = agent_write.write_all(format!("{frame}\n").as_bytes()).await;
                        }
                        "session/resume" => {
                            let err = json!({
                                "jsonrpc": "2.0",
                                "id": id,
                                "error": { "code": error_code, "message": error_message }
                            });
                            let _ = agent_write
                                .write_all(format!("{incoming_frame}\n{err}\n").as_bytes())
                                .await;
                        }
                        "session/new" => {
                            let frame = json!({
                                "jsonrpc": "2.0",
                                "id": id,
                                "result": { "sessionId": "fresh-after-replay" }
                            });
                            let _ = agent_write.write_all(format!("{frame}\n").as_bytes()).await;
                        }
                        "session/prompt" => {
                            let frame = json!({
                                "jsonrpc": "2.0",
                                "id": id,
                                "result": { "stopReason": "end_turn" }
                            });
                            let _ = agent_write.write_all(format!("{frame}\n").as_bytes()).await;
                        }
                        _ => {
                            let frame = json!({ "jsonrpc": "2.0", "id": id, "result": {} });
                            let _ = agent_write.write_all(format!("{frame}\n").as_bytes()).await;
                        }
                    }
                }
                methods
            });
            let noop_progress: fn(CliProgressSignal) = |_| {};
            let mut state = TurnState::new(
                turn_plan.tool_profile,
                UsageSnapshotSink::default(),
                Duration::from_secs(30),
                noop_progress,
            );
            if case.attach_evidence_sink {
                state.evidence_sink = Some(Arc::clone(&evidence));
            }
            let mut conn = AcpConnection::new(client_write, client_read, Duration::from_secs(30));
            let outcome = drive_turn(&mut conn, &mut state, &turn_plan, "/tmp/work").await;
            drop(conn);
            let methods = agent_task.await.expect("agent methods");
            let ev = evidence.lock().expect("ev").clone();

            if case.expect_fallback_to_new {
                assert_eq!(outcome.expect("fallback ok"), "end_turn", "{}", case.label);
                assert!(!state.resumed_session, "{}", case.label);
                assert!(
                    methods.iter().any(|m| m == "session/new"),
                    "{}: {methods:?}",
                    case.label
                );
                assert!(
                    methods.iter().any(|m| m == "session/prompt"),
                    "{}: {methods:?}",
                    case.label
                );
                assert!(ev.is_side_effect_free(), "{}", case.label);
            } else {
                assert!(
                    matches!(outcome, Err(AcpFailure::Rpc { code, .. }) if code == case.error_code),
                    "{}: got {outcome:?}",
                    case.label
                );
                assert!(
                    !methods.iter().any(|m| m == "session/load"),
                    "{}: {methods:?}",
                    case.label
                );
                assert!(
                    !methods.iter().any(|m| m == "session/new"),
                    "{}: {methods:?}",
                    case.label
                );
                assert!(
                    !methods.iter().any(|m| m == "session/prompt"),
                    "{}: {methods:?}",
                    case.label
                );
                if case.attach_evidence_sink {
                    assert_eq!(
                        ev.tool_use_count, case.expected_tool_count,
                        "{}",
                        case.label
                    );
                    assert_eq!(
                        ev.permission_requests, case.expected_permission_requests,
                        "{}",
                        case.label
                    );
                    assert_eq!(
                        ev.usage.input_tokens, case.expected_input_tokens,
                        "{}",
                        case.label
                    );
                    assert!(!ev.is_side_effect_free(), "{}", case.label);
                } else {
                    assert!(state.has_side_effect_evidence(), "{}", case.label);
                }
            }
        }
    }

    #[tokio::test]
    async fn missing_private_chat_dir_verifies_identity_before_returning_session_not_found() {
        let expected = AgyAccountIdentity {
            subject: "acct-expected".to_string(),
            organization: Some("org-one".to_string()),
            source: AgyIdentitySource::AcpSession,
        };
        for (init_subject, expect_mismatch) in [("acct-other", true), ("acct-expected", false)] {
            let (client_read, mut agent_write) = tokio::io::duplex(4096);
            let (mut agent_read, client_write) = tokio::io::duplex(4096);
            let saw_session_open = Arc::new(std::sync::atomic::AtomicBool::new(false));
            let saw_flag = Arc::clone(&saw_session_open);
            let init_subject = init_subject.to_string();
            let agent = tokio::spawn(async move {
                let mut reader = BufReader::new(&mut agent_read);
                let mut line = String::new();
                while reader.read_line(&mut line).await.unwrap_or(0) > 0 {
                    let msg: Value = serde_json::from_str(&line).expect("jsonrpc");
                    let method = msg.get("method").and_then(Value::as_str).unwrap_or("");
                    if matches!(
                        method,
                        "session/new" | "session/resume" | "session/load" | "session/prompt"
                    ) {
                        saw_flag.store(true, std::sync::atomic::Ordering::SeqCst);
                    }
                    let id = msg.get("id").cloned().unwrap_or(Value::Null);
                    let resp = if method == "initialize" {
                        json!({
                            "jsonrpc": "2.0",
                            "id": id,
                            "result": {
                                "protocolVersion": 1,
                                "_meta": {
                                    "antigravity": {
                                        "account": {
                                            "subject": init_subject,
                                            "organization": "org-one"
                                        }
                                    }
                                }
                            }
                        })
                    } else {
                        json!({"jsonrpc": "2.0", "id": id, "result": {}})
                    };
                    let mut buf = resp.to_string();
                    buf.push('\n');
                    if agent_write.write_all(buf.as_bytes()).await.is_err() {
                        break;
                    }
                    line.clear();
                }
            });
            let mut turn_plan = plan(ToolProfile::ReadOnlyExplorer);
            turn_plan.permission_policy = TurnPermissionPolicy::ReadOnly;
            turn_plan.resume_session_id = Some("old-sid".to_string());
            turn_plan.fallback_prompt = Some("handoff".to_string());
            let mut state = TurnState::new(
                turn_plan.tool_profile,
                UsageSnapshotSink::default(),
                Duration::from_secs(5),
                |_| {},
            );
            state.missing_private_chat_dir = true;
            let mut conn = AcpConnection::new(client_write, client_read, Duration::from_secs(5));
            let res = drive_turn_with_identity_guard(
                &mut conn,
                &mut state,
                &turn_plan,
                "/tmp/work",
                None,
                false,
                Some(&expected),
            )
            .await;
            drop(conn);
            let _ = agent.await;
            assert!(
                !saw_session_open.load(std::sync::atomic::Ordering::SeqCst),
                "must never open session or send prompt when private chat dir is missing"
            );
            if expect_mismatch {
                assert!(
                    matches!(res, Err(AcpFailure::IdentityUnverified { .. })),
                    "expected IdentityUnverified, got {res:?}"
                );
                assert_eq!(
                    state.pending_identity_rejection,
                    PendingIdentityRejection::ConfirmedDifferent
                );
            } else {
                assert!(
                    matches!(res, Err(AcpFailure::SessionNotFound { .. })),
                    "expected SessionNotFound, got {res:?}"
                );
            }
        }
    }

    #[tokio::test]
    async fn private_store_fails_closed_for_isolated_account_and_missing_review_home_data_dir() {
        use std::os::unix::fs::PermissionsExt;

        let dir =
            std::env::temp_dir().join(format!("af-agy-private-store-fc-{}", uuid::Uuid::new_v4()));
        let data_dir = dir.join("data");
        let work_dir = dir.join("work");
        let profile_dir = data_dir.join("profiles").join("acct-1");
        std::fs::create_dir_all(profile_dir.join(".gemini").join("antigravity-cli"))
            .expect("mkdir profile");
        std::fs::write(
            profile_dir
                .join(".gemini")
                .join("antigravity-cli")
                .join("settings.json"),
            "{}",
        )
        .expect("write profile settings");
        std::fs::create_dir_all(&work_dir).expect("mkdir work");
        let marker = dir.join("spawned-marker");
        let script = dir.join("trap-agy.sh");
        std::fs::write(
            &script,
            format!("#!/bin/sh\n: > '{}'\nexit 0\n", marker.display()),
        )
        .expect("write trap");
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755))
            .expect("chmod trap");

        let mut turn_plan = plan(ToolProfile::WriteWorker);
        turn_plan.permission_policy = TurnPermissionPolicy::Supervised;
        turn_plan.private_store = true;

        let mut cmd_missing_data = Command::new(&script);
        cmd_missing_data.args(AGY_ACP_ARGS);
        let err = run_agy_acp_turn_with_sandbox(
            cmd_missing_data,
            AcpTurnRequest {
                plan: &turn_plan,
                cwd: &work_dir,
                heartbeat_interval: Duration::from_secs(5),
                usage_sink: None,
                file_sink: None,
                evidence_sink: None,
                launch_gate: None,
                cancel_rx: None,
                tool_approval: None,
                live_progress: None,
                sandbox_host: None,
                clear_inherited_env: false,
                auth_records: &AgyProvenanceUsageCache::default(),
                chat_id: None,
                cli_process_tracker: None,
                expected_session_identity: None,
                disabled_providers: &[],
            },
            None,
            crate::providers::agy_sandbox_profile::AgyPmSandboxSupport::Supported,
            |_| {},
        )
        .await
        .err()
        .expect("missing sandbox_data_dir must fail closed");
        assert_eq!(err.code, crate::providers::CAPABILITY_UNAVAILABLE_CODE);
        assert!(err.message.contains("데이터 폴더"), "{}", err.message);
        assert!(!marker.exists());

        let host = crate::providers::agy_sandbox_profile::AgyPmSandboxHostContext {
            data_dir: Some(data_dir.clone()),
            lock_home: None,
            token_file: None,
            desk_port: None,
            attach_port: None,
        };
        for (tool_profile, policy) in [
            (ToolProfile::WriteWorker, TurnPermissionPolicy::Supervised),
            (
                ToolProfile::ReadOnlyExplorer,
                TurnPermissionPolicy::ReadOnly,
            ),
        ] {
            let mut iso_plan = plan(tool_profile);
            iso_plan.permission_policy = policy;
            iso_plan.private_store = true;
            let mut cmd_isolated = Command::new(&script);
            cmd_isolated.args(AGY_ACP_ARGS);
            cmd_isolated.env(
                crate::agy_account::AGY_CLI_FORCE_FILE_TOKEN_STORAGE_ENV,
                "1",
            );
            cmd_isolated.env("AGY_HOME", &profile_dir);
            let err = run_agy_acp_turn_with_sandbox(
                cmd_isolated,
                AcpTurnRequest {
                    plan: &iso_plan,
                    cwd: &work_dir,
                    heartbeat_interval: Duration::from_secs(5),
                    usage_sink: None,
                    file_sink: None,
                    evidence_sink: None,
                    launch_gate: None,
                    cancel_rx: None,
                    tool_approval: None,
                    live_progress: None,
                    sandbox_host: Some(&host),
                    clear_inherited_env: false,
                    auth_records: &AgyProvenanceUsageCache::default(),
                    chat_id: None,
                    cli_process_tracker: None,
                    expected_session_identity: None,
                    disabled_providers: &[],
                },
                None,
                crate::providers::agy_sandbox_profile::AgyPmSandboxSupport::Supported,
                |_| {},
            )
            .await
            .err()
            .expect("isolated account private_store must fail closed");
            assert_eq!(err.code, crate::providers::CAPABILITY_UNAVAILABLE_CODE);
            assert!(err.message.contains("격리 계정"), "{}", err.message);
            assert!(!marker.exists(), "{policy:?}");
        }

        let _ = std::fs::remove_dir_all(&dir);
    }
}
