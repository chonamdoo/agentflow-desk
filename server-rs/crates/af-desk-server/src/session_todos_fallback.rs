use std::collections::HashMap;
use std::fmt::Write as _;
use std::path::Path;
use std::sync::{Arc, Mutex, OnceLock};

use af_desk_db::rusqlite::{Connection, OptionalExtension, params};
use af_desk_db::session_todos::{
    ERR_TODO_IDEMPOTENCY_MISMATCH, ERR_TODO_PERMISSION_CHANGED, ERR_TODO_REVISION_CONFLICT,
    ERR_TODO_SESSION_ARCHIVED, ERR_TODO_SINGLE_WRITER_CONFLICT, ERR_TODO_WRITE_DISABLED,
    SessionTodoState, SessionTodosStore,
};
use af_desk_db::validation::truncate_utf8_bytes;
use af_desk_db::{DbError, DeskDb, SessionRecord};
use af_protocol::session_todos::{
    FallbackTodoOp, FallbackTodoToolRequest, FallbackTodoToolResponse,
    SESSION_TODO_COMPACTION_SUMMARY_MAX_BYTES, SESSION_TODO_FALLBACK_TOOL_NAME,
    SESSION_TODO_MAX_ENTRIES, SESSION_TODO_MAX_ENTRY_ID_CHARS, SESSION_TODO_MAX_TEXT_CHARS,
    TodoPlanChangeEnvelope, TodoPlanChangeSemantics, TodoPlanEntry, TodoPlanSource, TodoStepStatus,
    TodoTrackingCapability, TodoTrackingDecision, TodoTrackingMode, TodoTrackingReason,
    validate_compaction_summary,
};
use af_redact::{RedactedText, sha256_hex};
use serde_json::{Value, json};

use crate::http_primitives::run_db;
use crate::mcp_caller::McpCaller;
use crate::mcp_contract::ToolAnnotations;
use crate::mcp_http::cleanup_stale_tmp_mcp_files_with_prefix;
use crate::providers::live_progress::{passthrough_or_sanitize_todo_token, sanitize_display_text};
use crate::providers::{FallbackTodoMcpAttachment, SkillTransport, SupportedProvider};
use crate::readonly_brief_mcp::TempMcpConfigFile;
use crate::session_state::SessionRuntimeState;
use crate::session_todos::{
    bounded_todo_id, is_turn_running_and_estop_ok_on_conn, preserve_patch_positions,
    read_settings_fail_closed_for_write, resolve_session_todo_decision_with_capability_on_conn,
    settings_fingerprint,
};

pub const UNSHIP_TRIGGER: &str = "Remove session_todos_fallback (afdesk_todo fallback MCP tool and [Active AI Plan] compaction block) once native structured plan tracking achieves >=99% capture/transition fidelity across >=200 multi-step tasks, 0 auto-created plans across >=200 simple queries, and 100% offline compaction preservation (ADR-0042 §4). After removal, behavior must equal AFDESK_B_OFF=1.";

pub const FALLBACK_TODO_MCP_SERVER_NAME: &str = "afdesk_todo";
pub const FALLBACK_TODO_TOKEN_ENV_VAR: &str = "AFDESK_TODO_MCP_TOKEN";
pub const FALLBACK_TODO_MCP_FILE_PREFIX: &str = "afdesk-todo-mcp";
pub const MCP_ROLE_SESSION_TODO_FALLBACK: &str = "session_todo_fallback";
pub const FALLBACK_TODO_MCP_TOOLS: [&str; 1] = [SESSION_TODO_FALLBACK_TOOL_NAME];

pub const ACTIVE_AI_PLAN_HEADER: &str = "[Active AI Plan]";
pub const ACTIVE_AI_PLAN_MAX_BYTES: usize = SESSION_TODO_COMPACTION_SUMMARY_MAX_BYTES;
pub const ERR_TODO_FALLBACK_SCOPE_MISMATCH: &str = "mcp_tool_not_allowed_for_scope";

const MAX_FALLBACK_TOKEN_BINDINGS: usize = 512;
const MAX_ACTIVE_AI_PLAN_CACHE_ENTRIES: usize = 512;

pub fn is_class_b_off() -> bool {
    crate::mcp_schema_compat::is_class_b_off()
}

pub fn is_fallback_todo_caller(caller: &McpCaller) -> bool {
    matches!(
        caller,
        McpCaller::ScopedToken { role, .. }
            if role.eq_ignore_ascii_case(MCP_ROLE_SESSION_TODO_FALLBACK)
    )
}

pub fn cleanup_stale_fallback_todo_mcp_files(data_dir: &Path) -> usize {
    cleanup_stale_tmp_mcp_files_with_prefix(data_dir, FALLBACK_TODO_MCP_FILE_PREFIX)
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct FallbackTodoTokenBinding {
    session_id: String,
    root_thread_id: String,
    turn_id: String,
    attempt_id: String,
    authorized_estop_epoch: i64,
    issued_settings_sha256: String,
    #[cfg(any(test, feature = "test-support"))]
    capability_override: Option<TodoTrackingCapability>,
    last_used_seq: u64,
}

#[derive(Debug, Default)]
struct FallbackTodoBindingRegistry {
    next_seq: u64,
    bindings: HashMap<String, FallbackTodoTokenBinding>,
}

impl FallbackTodoBindingRegistry {
    fn register(&mut self, token_hash: String, mut binding: FallbackTodoTokenBinding) {
        self.next_seq = self.next_seq.saturating_add(1);
        binding.last_used_seq = self.next_seq;
        if !self.bindings.contains_key(&token_hash)
            && self.bindings.len() >= MAX_FALLBACK_TOKEN_BINDINGS
            && let Some(oldest_key) = self
                .bindings
                .iter()
                .min_by_key(|(_, v)| v.last_used_seq)
                .map(|(k, _)| k.clone())
        {
            self.bindings.remove(&oldest_key);
        }
        self.bindings.insert(token_hash, binding);
    }

    fn get(&self, token_hash: &str) -> Option<FallbackTodoTokenBinding> {
        self.bindings.get(token_hash).cloned()
    }

    fn remove(&mut self, token_hash: &str) {
        self.bindings.remove(token_hash);
    }
}

fn binding_registry() -> &'static Mutex<FallbackTodoBindingRegistry> {
    static REGISTRY: OnceLock<Mutex<FallbackTodoBindingRegistry>> = OnceLock::new();
    REGISTRY.get_or_init(|| Mutex::new(FallbackTodoBindingRegistry::default()))
}

fn random_fallback_todo_token() -> std::io::Result<String> {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes)?;
    let mut token = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        let _ = write!(token, "{byte:02x}");
    }
    Ok(token)
}

pub struct ActiveFallbackTodoMcp {
    db: Arc<DeskDb>,
    token: String,
    token_hash: String,
    revoked: bool,
    pub attachment: FallbackTodoMcpAttachment,
    _claude_config_guard: Option<TempMcpConfigFile>,
}

impl ActiveFallbackTodoMcp {
    pub async fn close(mut self) {
        if let Ok(mut guard) = binding_registry().lock() {
            guard.remove(&self.token_hash);
        }
        let db = Arc::clone(&self.db);
        let token = self.token.clone();
        if run_db(&db, move |d| d.revoke_mcp_token(&token))
            .await
            .is_ok()
        {
            self.revoked = true;
        }
    }
}

impl Drop for ActiveFallbackTodoMcp {
    fn drop(&mut self) {
        if let Ok(mut guard) = binding_registry().lock() {
            guard.remove(&self.token_hash);
        }
        if !self.revoked {
            let _ = self.db.revoke_mcp_token(&self.token);
        }
    }
}

pub struct PrepareFallbackTodoMcpInput<'a> {
    pub db: &'a Arc<DeskDb>,
    pub data_dir: &'a Path,
    pub state: &'a Arc<SessionRuntimeState>,
    pub session: &'a SessionRecord,
    pub root_thread_id: &'a str,
    pub turn_id: &'a str,
    pub attempt_id: &'a str,
    pub authorized_estop_epoch: i64,
    pub provider: SupportedProvider,
    pub actor: &'a str,
}

fn is_fallback_decision_allowed(decision: TodoTrackingDecision) -> bool {
    decision.mode == TodoTrackingMode::FallbackMcpTodoTool
        && decision.expose_fallback_mcp
        && !decision.reject_direct_fallback_call
}

fn host_harness_disabled_error() -> DbError {
    DbError::Forbidden {
        code: TodoTrackingReason::HostHarnessDisabled.as_str(),
        message: "fallback todo tool is disabled by host harness setting".to_string(),
    }
}

fn scope_not_allowed_error(message: &str) -> DbError {
    DbError::Forbidden {
        code: ERR_TODO_FALLBACK_SCOPE_MISMATCH,
        message: message.to_string(),
    }
}

fn fallback_todo_disabled_error(decision: TodoTrackingDecision) -> DbError {
    DbError::Forbidden {
        code: if decision.reason == TodoTrackingReason::HostHarnessDisabled {
            TodoTrackingReason::HostHarnessDisabled.as_str()
        } else {
            ERR_TODO_WRITE_DISABLED
        },
        message: format!(
            "afdesk_todo is not allowed in {} mode ({})",
            decision.mode.as_str(),
            decision.reason.as_str()
        ),
    }
}

fn decision_for_binding_on_conn(
    conn: &Connection,
    settings: &Value,
    actor: &str,
    session: &SessionRecord,
    binding: &FallbackTodoTokenBinding,
) -> TodoTrackingDecision {
    #[cfg(any(test, feature = "test-support"))]
    let cap_override = binding.capability_override;
    #[cfg(not(any(test, feature = "test-support")))]
    let cap_override: Option<TodoTrackingCapability> = {
        let _ = binding;
        None
    };
    resolve_session_todo_decision_with_capability_on_conn(
        conn,
        settings,
        actor,
        session,
        cap_override,
    )
}

fn is_fallback_token_active_on_conn(
    conn: &Connection,
    token_hash: &str,
    session_id: &str,
) -> Result<bool, DbError> {
    let registry_alive = binding_registry()
        .lock()
        .ok()
        .and_then(|guard| guard.get(token_hash))
        .is_some_and(|b| b.session_id == session_id);
    if !registry_alive {
        return Ok(false);
    }
    let row: Option<i64> = conn
        .query_row(
            "SELECT 1 FROM mcp_tokens
             WHERE token_hash = ?1 AND role = ?2 AND session_id = ?3 AND revoked_at IS NULL
             LIMIT 1",
            params![token_hash, MCP_ROLE_SESSION_TODO_FALLBACK, session_id],
            |r| r.get(0),
        )
        .optional()?;
    Ok(row.is_some())
}

fn find_prior_receipt_plan_gen_on_db(
    db: &DeskDb,
    session_id: &str,
    operation_id: &str,
) -> Result<Option<(String, u64)>, DbError> {
    db.with_conn(|conn| {
        let row: Option<(String, i64)> = conn
            .query_row(
                "SELECT plan_id, generation FROM session_todo_history
                 WHERE session_id = ?1 AND operation_id = ?2
                 ORDER BY id DESC LIMIT 1",
                params![session_id, operation_id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        match row {
            Some((plan_id, gen_i64)) => {
                let generation = u64::try_from(gen_i64).map_err(|_| DbError::InvalidInput {
                    code: "invalid_todo_integer",
                    message: "persisted todo generation is negative".to_string(),
                })?;
                Ok(Some((plan_id, generation)))
            }
            None => Ok(None),
        }
    })
}

async fn maybe_prepare_fallback_todo_mcp_inner(
    input: PrepareFallbackTodoMcpInput<'_>,
    capability_override: Option<TodoTrackingCapability>,
) -> Option<ActiveFallbackTodoMcp> {
    if is_class_b_off() {
        return None;
    }
    let endpoint = input.state.local_mcp_endpoint()?;
    let url = endpoint.trim().to_string();
    if url.is_empty() {
        return None;
    }
    let sid = input.session.id.trim().to_string();
    let root_thread_id = input.root_thread_id.trim().to_string();
    let turn_id = input.turn_id.trim().to_string();
    let attempt_id = input.attempt_id.trim().to_string();
    if sid.is_empty() || root_thread_id.is_empty() || turn_id.is_empty() || attempt_id.is_empty() {
        return None;
    }

    let data_dir = input.data_dir.to_path_buf();
    let sid_check = sid.clone();
    let turn_check = turn_id.clone();
    let actor = input.actor.to_string();
    let authorized_estop_epoch = input.authorized_estop_epoch;
    let issued_settings_sha256 = run_db(input.db, move |db| {
        let settings = read_settings_fail_closed_for_write(&data_dir)?;
        let sha = settings_fingerprint(&settings)?;
        db.with_conn(|conn| {
            let read = conn.unchecked_transaction()?;
            let session = af_desk_db::session_todos::get_session_on_conn(&read, &sid_check)?;
            session.validate_wire_role()?;
            let decision = resolve_session_todo_decision_with_capability_on_conn(
                &read,
                &settings,
                &actor,
                &session,
                capability_override,
            );
            if !is_fallback_decision_allowed(decision) {
                return Ok(None);
            }
            if is_turn_running_and_estop_ok_on_conn(
                &read,
                &session,
                &turn_check,
                authorized_estop_epoch,
            )? {
                Ok(Some(sha))
            } else {
                Ok(None)
            }
        })
    })
    .await
    .ok()??;
    if is_class_b_off() {
        return None;
    }

    let token = random_fallback_todo_token().ok()?;
    let token_hash = sha256_hex(token.as_bytes());
    let tok_issue = token.clone();
    let sid_issue = sid.clone();
    let pid_issue = input
        .session
        .project_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned);
    run_db(input.db, move |d| {
        d.issue_mcp_token(
            &tok_issue,
            MCP_ROLE_SESSION_TODO_FALLBACK,
            &sid_issue,
            pid_issue.as_deref(),
        )
    })
    .await
    .ok()?;

    let claude_config_guard = match input.provider.skill_transport() {
        SkillTransport::StdioConfig => {
            let tmp_dir = input.data_dir.join("tmp");
            match TempMcpConfigFile::create_with_prefix(
                &tmp_dir,
                FALLBACK_TODO_MCP_FILE_PREFIX,
                FALLBACK_TODO_MCP_SERVER_NAME,
                &url,
                &token,
            ) {
                Ok(guard) => Some(guard),
                Err(_) => {
                    let tok_revoke = token.clone();
                    let _ = run_db(input.db, move |d| d.revoke_mcp_token(&tok_revoke)).await;
                    return None;
                }
            }
        }
        SkillTransport::Host | SkillTransport::Stdio | SkillTransport::SandboxedStdio => None,
    };

    if is_class_b_off() {
        let tok_revoke = token.clone();
        let _ = run_db(input.db, move |d| d.revoke_mcp_token(&tok_revoke)).await;
        return None;
    }

    let binding = FallbackTodoTokenBinding {
        session_id: sid,
        root_thread_id,
        turn_id,
        attempt_id,
        authorized_estop_epoch,
        issued_settings_sha256,
        #[cfg(any(test, feature = "test-support"))]
        capability_override,
        last_used_seq: 0,
    };
    if let Ok(mut guard) = binding_registry().lock() {
        guard.register(token_hash.clone(), binding);
    } else {
        let tok_revoke = token.clone();
        let _ = run_db(input.db, move |d| d.revoke_mcp_token(&tok_revoke)).await;
        return None;
    }

    let mcp_config_path = claude_config_guard
        .as_ref()
        .map(|guard| guard.path().to_path_buf());
    let attachment = FallbackTodoMcpAttachment {
        url,
        token: token.clone(),
        server_name: FALLBACK_TODO_MCP_SERVER_NAME.to_owned(),
        token_env_var: FALLBACK_TODO_TOKEN_ENV_VAR.to_string(),
        allowed_tool_names: vec![SESSION_TODO_FALLBACK_TOOL_NAME.to_string()],
        mcp_config_path,
    };
    Some(ActiveFallbackTodoMcp {
        db: Arc::clone(input.db),
        token,
        token_hash,
        revoked: false,
        attachment,
        _claude_config_guard: claude_config_guard,
    })
}

pub async fn maybe_prepare_fallback_todo_mcp(
    input: PrepareFallbackTodoMcpInput<'_>,
) -> Option<ActiveFallbackTodoMcp> {
    maybe_prepare_fallback_todo_mcp_inner(input, None).await
}

#[cfg(any(test, feature = "test-support"))]
pub async fn maybe_prepare_fallback_todo_mcp_with_capability(
    input: PrepareFallbackTodoMcpInput<'_>,
    capability_override: TodoTrackingCapability,
) -> Option<ActiveFallbackTodoMcp> {
    maybe_prepare_fallback_todo_mcp_inner(input, Some(capability_override)).await
}

pub fn fallback_todo_tool_descriptor() -> Value {
    json!({
        "name": SESSION_TODO_FALLBACK_TOOL_NAME,
        "description": "Read or update this turn attempt's autonomous AI execution plan (session_todos). Supports read, replace, patch, split, remove, and clear. Never touches user-owned work items or completes run.done.",
        "annotations": ToolAnnotations::local_write(true).to_json(),
        "inputSchema": {
            "type": "object",
            "properties": {
                "op": {
                    "type": "string",
                    "enum": ["read", "replace", "patch", "split", "remove", "clear"]
                },
                "operationId": {
                    "type": "string",
                    "minLength": 1,
                    "maxLength": SESSION_TODO_MAX_ENTRY_ID_CHARS
                },
                "baseRevision": {
                    "type": "integer",
                    "minimum": 0
                },
                "entries": {
                    "type": "array",
                    "maxItems": SESSION_TODO_MAX_ENTRIES,
                    "items": {
                        "type": "object",
                        "properties": {
                            "entryId": {
                                "type": "string",
                                "minLength": 1,
                                "maxLength": SESSION_TODO_MAX_ENTRY_ID_CHARS
                            },
                            "text": {
                                "type": "string",
                                "minLength": 1,
                                "maxLength": SESSION_TODO_MAX_TEXT_CHARS
                            },
                            "status": {
                                "type": "string",
                                "enum": ["pending", "in_progress", "completed"]
                            },
                            "supersedesId": {
                                "type": "string",
                                "minLength": 1,
                                "maxLength": SESSION_TODO_MAX_ENTRY_ID_CHARS
                            }
                        },
                        "required": ["text", "status"],
                        "additionalProperties": false
                    }
                },
                "remove": {
                    "type": "array",
                    "maxItems": SESSION_TODO_MAX_ENTRIES,
                    "items": {
                        "type": "string",
                        "minLength": 1,
                        "maxLength": SESSION_TODO_MAX_ENTRY_ID_CHARS
                    }
                },
                "completeInput": {
                    "type": "boolean"
                }
            },
            "required": ["op", "operationId", "baseRevision"],
            "additionalProperties": false
        },
        "outputSchema": {
            "type": "object",
            "properties": {
                "planId": { "type": "string" },
                "planRevision": { "type": "integer", "minimum": 0 },
                "assignedIds": {
                    "type": "array",
                    "items": { "type": "string" }
                },
                "changed": { "type": "boolean" },
                "activeCount": { "type": "integer", "minimum": 0 }
            },
            "required": ["planId", "planRevision", "assignedIds", "changed", "activeCount"],
            "additionalProperties": false
        }
    })
}

fn lookup_verified_binding(
    raw_token: &str,
    caller_session_id: &str,
) -> Option<FallbackTodoTokenBinding> {
    let trimmed_tok = raw_token.trim();
    if trimmed_tok.is_empty() {
        return None;
    }
    let token_hash = sha256_hex(trimmed_tok.as_bytes());
    let binding = binding_registry().lock().ok()?.get(&token_hash)?;
    if binding.session_id != caller_session_id.trim() {
        return None;
    }
    Some(binding)
}

pub async fn tools_list_payload_for_fallback_caller(
    db: &Arc<DeskDb>,
    data_dir: Option<&Path>,
    raw_token: &str,
    caller: &McpCaller,
) -> Value {
    if is_class_b_off() {
        return json!({ "tools": [] });
    }
    let McpCaller::ScopedToken { session_id, .. } = caller else {
        return json!({ "tools": [] });
    };
    if !is_fallback_todo_caller(caller) {
        return json!({ "tools": [] });
    }
    let Some(data_dir) = data_dir else {
        return json!({ "tools": [] });
    };
    let Some(binding) = lookup_verified_binding(raw_token, session_id) else {
        return json!({ "tools": [] });
    };
    let token_hash = sha256_hex(raw_token.trim().as_bytes());
    let data_dir_owned = data_dir.to_path_buf();
    let actor = crate::session_todos::LIVE_SESSION_TODO_ACTOR.to_string();
    let allowed = run_db(db, move |d| {
        let settings = match read_settings_fail_closed_for_write(&data_dir_owned) {
            Ok(s) => s,
            Err(_) => return Ok(false),
        };
        let Ok(current_sha) = settings_fingerprint(&settings) else {
            return Ok(false);
        };
        if current_sha != binding.issued_settings_sha256 {
            return Ok(false);
        }
        d.with_conn(|conn| {
            let read = conn.unchecked_transaction()?;
            if !is_fallback_token_active_on_conn(&read, &token_hash, &binding.session_id)? {
                return Ok(false);
            }
            let session =
                match af_desk_db::session_todos::get_session_on_conn(&read, &binding.session_id) {
                    Ok(s) => s,
                    Err(_) => return Ok(false),
                };
            if session.validate_wire_role().is_err() {
                return Ok(false);
            }
            let decision =
                decision_for_binding_on_conn(&read, &settings, &actor, &session, &binding);
            if !is_fallback_decision_allowed(decision) {
                return Ok(false);
            }
            is_turn_running_and_estop_ok_on_conn(
                &read,
                &session,
                &binding.turn_id,
                binding.authorized_estop_epoch,
            )
        })
    })
    .await
    .unwrap_or(false);
    if allowed && !is_class_b_off() {
        json!({ "tools": [fallback_todo_tool_descriptor()] })
    } else {
        json!({ "tools": [] })
    }
}

const EXTRA_HYPHEN_BOUNDARY_SECRET_PREFIXES: &[&str] = &["cds_"];

fn redact_text_including_hyphen_joined_secrets(raw: &str) -> String {
    let text = af_redact::redact_sensitive_text_untruncated(raw);
    let mut out = String::with_capacity(text.len());
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let prev_is_alnum = i > 0 && bytes[i - 1].is_ascii_alphanumeric();
        if !prev_is_alnum
            && let Some(prefix) = af_redact::KNOWN_PLAINTEXT_SECRET_PREFIXES
                .iter()
                .chain(EXTRA_HYPHEN_BOUNDARY_SECRET_PREFIXES.iter())
                .copied()
                .find(|p| text[i..].starts_with(p))
        {
            let rest = &bytes[i + prefix.len()..];
            let run_after_prefix = rest
                .iter()
                .take_while(|b| {
                    b.is_ascii_alphanumeric() || matches!(**b, b'-' | b'_' | b'.' | b'+' | b'/')
                })
                .count();
            let min_secret_tail = if prefix.len() < 4 { 12 } else { 6 };
            if run_after_prefix >= min_secret_tail {
                out.push_str("[REDACTED]");
                i += prefix.len() + run_after_prefix;
                continue;
            }
        }
        let Some(ch) = text[i..].chars().next() else {
            break;
        };
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn sanitize_operation_id(raw: &str) -> Result<String, DbError> {
    passthrough_or_sanitize_todo_token(raw, SESSION_TODO_MAX_ENTRY_ID_CHARS).ok_or_else(|| {
        DbError::InvalidInput {
            code: "invalid_identifier",
            message: "operationId is empty after sanitization".to_string(),
        }
    })
}

fn build_envelope_from_fallback_request(
    req: &FallbackTodoToolRequest,
    effective_operation_id: &str,
    binding: &FallbackTodoTokenBinding,
    existing: Option<&SessionTodoState>,
    prior_receipt_plan_gen: Option<(String, u64)>,
) -> Result<TodoPlanChangeEnvelope, DbError> {
    let (plan_id, generation) = match (prior_receipt_plan_gen, existing) {
        (Some((pid, prior_gen)), _) => (pid, prior_gen),
        (None, Some(prev)) if prev.snapshot.active => {
            (prev.snapshot.plan_id.clone(), prev.snapshot.generation)
        }
        (None, Some(prev)) => (
            prev.snapshot.plan_id.clone(),
            if req.op == FallbackTodoOp::Clear {
                prev.snapshot.generation
            } else {
                prev.snapshot.generation.saturating_add(1)
            },
        ),
        (None, None) => (bounded_todo_id("plan", &binding.root_thread_id), 1),
    };
    let semantics = match req.op {
        FallbackTodoOp::Replace => TodoPlanChangeSemantics::ReplaceComplete,
        FallbackTodoOp::Patch | FallbackTodoOp::Remove => TodoPlanChangeSemantics::Patch,
        FallbackTodoOp::Split => TodoPlanChangeSemantics::Split,
        FallbackTodoOp::Clear => TodoPlanChangeSemantics::Clear,
        FallbackTodoOp::Read => {
            return Err(DbError::InvalidInput {
                code: "invalid_todo_op",
                message: "read op does not produce a write envelope".to_string(),
            });
        }
    };
    let sanitized_explicit_ids: Vec<Option<String>> = req
        .entries
        .iter()
        .map(|item| match item.entry_id.as_deref() {
            Some(raw) => passthrough_or_sanitize_todo_token(raw, SESSION_TODO_MAX_ENTRY_ID_CHARS)
                .map(Some)
                .ok_or_else(|| DbError::InvalidInput {
                    code: "invalid_entry_id",
                    message: "entryId is empty after sanitization".to_string(),
                }),
            None => Ok(None),
        })
        .collect::<Result<Vec<_>, _>>()?;
    let mut used_ids: std::collections::BTreeSet<String> = sanitized_explicit_ids
        .iter()
        .filter_map(|id| id.clone())
        .collect();
    let mut entries = Vec::with_capacity(req.entries.len());
    for (idx, (item, explicit_id)) in req.entries.iter().zip(sanitized_explicit_ids).enumerate() {
        let entry_id = match explicit_id {
            Some(id) => id,
            None => {
                let mut candidate =
                    bounded_todo_id("e", &format!("{effective_operation_id}:{idx}"));
                let mut salt = 1u32;
                while used_ids.contains(&candidate) {
                    candidate =
                        bounded_todo_id("e", &format!("{effective_operation_id}:{idx}:{salt}"));
                    salt = salt.saturating_add(1);
                }
                used_ids.insert(candidate.clone());
                candidate
            }
        };
        let pre_redacted = redact_text_including_hyphen_joined_secrets(&item.text);
        let sanitized_text = sanitize_display_text(&pre_redacted, SESSION_TODO_MAX_TEXT_CHARS)
            .ok_or_else(|| DbError::InvalidInput {
                code: "empty_entry_text",
                message: "entry text is empty after sanitization".to_string(),
            })?;
        let sanitized_supersedes_id = match item.supersedes_id.as_deref() {
            Some(raw) => Some(
                passthrough_or_sanitize_todo_token(raw, SESSION_TODO_MAX_ENTRY_ID_CHARS)
                    .ok_or_else(|| DbError::InvalidInput {
                        code: "invalid_entry_id",
                        message: "supersedesId is empty after sanitization".to_string(),
                    })?,
            ),
            None => None,
        };
        let position = u32::try_from(idx).map_err(|_| DbError::InvalidInput {
            code: "too_many_entries",
            message: "todo entry index overflow".to_string(),
        })?;
        entries.push(TodoPlanEntry {
            entry_id,
            native_id: None,
            position,
            entry_revision: 1,
            text: sanitized_text,
            status: item.status.to_step_status(),
            source: TodoPlanSource::FallbackMcp,
            supersedes_id: sanitized_supersedes_id,
        });
    }
    let sanitized_remove: Vec<String> = req
        .remove
        .iter()
        .map(|raw| {
            passthrough_or_sanitize_todo_token(raw, SESSION_TODO_MAX_ENTRY_ID_CHARS).ok_or_else(
                || DbError::InvalidInput {
                    code: "invalid_entry_id",
                    message: "remove entryId is empty after sanitization".to_string(),
                },
            )
        })
        .collect::<Result<Vec<_>, _>>()?;
    let complete_input = match req.op {
        FallbackTodoOp::Replace | FallbackTodoOp::Clear => true,
        FallbackTodoOp::Patch | FallbackTodoOp::Split | FallbackTodoOp::Remove => false,
        FallbackTodoOp::Read => false,
    };
    let mut envelope = TodoPlanChangeEnvelope {
        session_id: binding.session_id.clone(),
        root_thread_id: binding.root_thread_id.clone(),
        turn_id: binding.turn_id.clone(),
        attempt_id: binding.attempt_id.clone(),
        generation,
        plan_id,
        source: TodoPlanSource::FallbackMcp,
        source_cursor: None,
        operation_id: effective_operation_id.to_string(),
        base_revision: req.base_revision,
        semantics,
        entries,
        remove: sanitized_remove,
        complete_input,
        confirmed: true,
        correlation_id: bounded_todo_id("turn", &binding.turn_id),
    };
    preserve_patch_positions(existing, &mut envelope);
    envelope.validate().map_err(|err| DbError::InvalidInput {
        code: err.code(),
        message: err.to_string(),
    })?;
    Ok(envelope)
}

fn validate_and_serialize_response(resp: FallbackTodoToolResponse) -> Result<Value, DbError> {
    resp.validate().map_err(|err| DbError::InvalidInput {
        code: err.code(),
        message: err.to_string(),
    })?;
    serde_json::to_value(resp).map_err(|err| DbError::InvalidInput {
        code: "invalid_todo_response",
        message: err.to_string(),
    })
}

pub async fn execute_fallback_todo_tool(
    args: &Value,
    raw_token: &str,
    caller: &McpCaller,
    db: &Arc<DeskDb>,
    data_dir: Option<&Path>,
) -> Result<(Value, bool), DbError> {
    execute_fallback_todo_tool_inner(args, raw_token, caller, db, data_dir, None).await
}

type BeforeTxRecheckHook = Arc<dyn Fn(&Connection) + Send + Sync>;

async fn execute_fallback_todo_tool_inner(
    args: &Value,
    raw_token: &str,
    caller: &McpCaller,
    db: &Arc<DeskDb>,
    data_dir: Option<&Path>,
    before_tx_recheck: Option<BeforeTxRecheckHook>,
) -> Result<(Value, bool), DbError> {
    if is_class_b_off() {
        return Err(host_harness_disabled_error());
    }
    let McpCaller::ScopedToken { session_id, .. } = caller else {
        return Err(scope_not_allowed_error(
            "Only a turn-scoped fallback todo token can invoke afdesk_todo",
        ));
    };
    if !is_fallback_todo_caller(caller) {
        return Err(scope_not_allowed_error(
            "Token scope is not authorized to invoke afdesk_todo",
        ));
    }
    let Some(data_dir) = data_dir else {
        return Err(DbError::Forbidden {
            code: ERR_TODO_WRITE_DISABLED,
            message: "Server data directory is unavailable for afdesk_todo".to_string(),
        });
    };
    let Some(binding) = lookup_verified_binding(raw_token, session_id) else {
        return Err(scope_not_allowed_error(
            "Fallback todo token is missing or no longer bound to an active turn attempt",
        ));
    };
    let token_hash = sha256_hex(raw_token.trim().as_bytes());
    let req: FallbackTodoToolRequest =
        serde_json::from_value(args.clone()).map_err(|err| DbError::InvalidInput {
            code: "unknown_or_invalid_todo_argument",
            message: err.to_string(),
        })?;
    req.validate().map_err(|err| DbError::InvalidInput {
        code: err.code(),
        message: err.to_string(),
    })?;

    let data_dir_owned = data_dir.to_path_buf();
    let actor = crate::session_todos::LIVE_SESSION_TODO_ACTOR.to_string();
    run_db(db, move |d| {
        if is_class_b_off() {
            return Err(host_harness_disabled_error());
        }
        let settings = read_settings_fail_closed_for_write(&data_dir_owned)?;
        let current_settings_sha = settings_fingerprint(&settings)?;
        if current_settings_sha != binding.issued_settings_sha256 {
            return Err(DbError::Conflict {
                code: ERR_TODO_PERMISSION_CHANGED,
                message: "settings changed after afdesk_todo token issuance".to_string(),
            });
        }
        let expected_decision = d.with_conn(|conn| {
            let read = conn.unchecked_transaction()?;
            if !is_fallback_token_active_on_conn(&read, &token_hash, &binding.session_id)? {
                return Err(DbError::Conflict {
                    code: ERR_TODO_PERMISSION_CHANGED,
                    message: "fallback todo token revoked".to_string(),
                });
            }
            let session =
                af_desk_db::session_todos::get_session_on_conn(&read, &binding.session_id)?;
            session.validate_wire_role()?;
            let decision =
                decision_for_binding_on_conn(&read, &settings, &actor, &session, &binding);
            if !is_fallback_decision_allowed(decision) {
                return Err(fallback_todo_disabled_error(decision));
            }
            if !is_turn_running_and_estop_ok_on_conn(
                &read,
                &session,
                &binding.turn_id,
                binding.authorized_estop_epoch,
            )? {
                return Err(DbError::Conflict {
                    code: ERR_TODO_PERMISSION_CHANGED,
                    message: "turn closed or emergency stop active for afdesk_todo".to_string(),
                });
            }
            Ok(decision)
        })?;

        if req.op == FallbackTodoOp::Read {
            let existing = d.get_session_todos(&binding.session_id)?;
            let resp = match existing {
                Some(state) => FallbackTodoToolResponse {
                    plan_id: state.snapshot.plan_id,
                    plan_revision: state.snapshot.plan_revision,
                    assigned_ids: Vec::new(),
                    changed: false,
                    active_count: u32::try_from(state.snapshot.entries.len()).unwrap_or(0),
                },
                None => FallbackTodoToolResponse {
                    plan_id: bounded_todo_id("plan", &binding.root_thread_id),
                    plan_revision: 0,
                    assigned_ids: Vec::new(),
                    changed: false,
                    active_count: 0,
                },
            };
            return Ok((validate_and_serialize_response(resp)?, false));
        }

        let existing = d.get_session_todos(&binding.session_id)?;
        let effective_operation_id = sanitize_operation_id(&req.operation_id)?;
        let prior_receipt_plan_gen =
            find_prior_receipt_plan_gen_on_db(d, &binding.session_id, &effective_operation_id)?;
        let envelope = build_envelope_from_fallback_request(
            &req,
            &effective_operation_id,
            &binding,
            existing.as_ref(),
            prior_receipt_plan_gen,
        )?;
        let outcome = d
            .apply_session_todo_change_with_recheck(
                &envelope,
                expected_decision.mode,
                |tx, current| {
                    if let Some(hook) = before_tx_recheck.as_deref() {
                        hook(tx);
                    }
                    if is_class_b_off() {
                        return Err(host_harness_disabled_error());
                    }
                    if !is_fallback_token_active_on_conn(tx, &token_hash, &binding.session_id)? {
                        return Err(DbError::Conflict {
                            code: ERR_TODO_PERMISSION_CHANGED,
                            message: "fallback todo token revoked before write".to_string(),
                        });
                    }
                    let current_settings = read_settings_fail_closed_for_write(&data_dir_owned)?;
                    if settings_fingerprint(&current_settings)? != binding.issued_settings_sha256 {
                        return Err(DbError::Conflict {
                            code: ERR_TODO_PERMISSION_CHANGED,
                            message: "settings changed before afdesk_todo write".to_string(),
                        });
                    }
                    let current_decision = decision_for_binding_on_conn(
                        tx,
                        &current_settings,
                        &actor,
                        current,
                        &binding,
                    );
                    if current_decision != expected_decision
                        || !is_fallback_decision_allowed(current_decision)
                    {
                        return Err(DbError::Conflict {
                            code: ERR_TODO_PERMISSION_CHANGED,
                            message: "session permission decision changed before afdesk_todo write"
                                .to_string(),
                        });
                    }
                    if !is_turn_running_and_estop_ok_on_conn(
                        tx,
                        current,
                        &binding.turn_id,
                        binding.authorized_estop_epoch,
                    )? {
                        return Err(DbError::Conflict {
                            code: ERR_TODO_PERMISSION_CHANGED,
                            message:
                                "turn closed or emergency stop changed before afdesk_todo write"
                                    .to_string(),
                        });
                    }
                    Ok(())
                },
            )
            .map_err(|err| match err {
                DbError::Conflict {
                    code:
                        ERR_TODO_REVISION_CONFLICT
                        | ERR_TODO_SINGLE_WRITER_CONFLICT
                        | ERR_TODO_IDEMPOTENCY_MISMATCH
                        | ERR_TODO_SESSION_ARCHIVED
                        | ERR_TODO_PERMISSION_CHANGED,
                    ..
                } => err,
                other => other,
            })?;
        let resp = FallbackTodoToolResponse {
            plan_id: outcome.state.snapshot.plan_id,
            plan_revision: outcome.state.snapshot.plan_revision,
            assigned_ids: outcome.assigned_ids,
            changed: outcome.changed,
            active_count: outcome.active_count,
        };
        Ok((
            validate_and_serialize_response(resp)?,
            !outcome.deduplicated,
        ))
    })
    .await
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct DeliveredAiPlanEntry {
    resume_token: String,
    block_sha256: String,
    last_used_seq: u64,
}

#[derive(Debug, Default)]
struct ActiveAiPlanDeliveryCache {
    next_seq: u64,
    entries: HashMap<String, DeliveredAiPlanEntry>,
}

impl ActiveAiPlanDeliveryCache {
    fn is_digest_changed_or_unseen(
        &self,
        session_id: &str,
        resume_token: Option<&str>,
        block_sha256: &str,
    ) -> bool {
        let Some(norm_resume) = normalize_resume_token(resume_token) else {
            return true;
        };
        let Some(entry) = self.entries.get(session_id) else {
            return true;
        };
        entry.resume_token != norm_resume || entry.block_sha256 != block_sha256
    }

    fn record_delivered(
        &mut self,
        session_id: &str,
        resume_token: Option<&str>,
        block_sha256: Option<&str>,
    ) {
        let (Some(norm_resume), Some(digest)) =
            (normalize_resume_token(resume_token), block_sha256)
        else {
            self.entries.remove(session_id);
            return;
        };
        self.next_seq = self.next_seq.saturating_add(1);
        let seq = self.next_seq;
        if !self.entries.contains_key(session_id)
            && self.entries.len() >= MAX_ACTIVE_AI_PLAN_CACHE_ENTRIES
            && let Some(oldest_key) = self
                .entries
                .iter()
                .min_by_key(|(_, v)| v.last_used_seq)
                .map(|(k, _)| k.clone())
        {
            self.entries.remove(&oldest_key);
        }
        self.entries.insert(
            session_id.to_string(),
            DeliveredAiPlanEntry {
                resume_token: norm_resume,
                block_sha256: digest.to_string(),
                last_used_seq: seq,
            },
        );
    }

    fn invalidate(&mut self, session_id: &str) {
        self.entries.remove(session_id);
    }
}

fn ai_plan_delivery_cache() -> &'static Mutex<ActiveAiPlanDeliveryCache> {
    static CACHE: OnceLock<Mutex<ActiveAiPlanDeliveryCache>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(ActiveAiPlanDeliveryCache::default()))
}

fn normalize_resume_token(token: Option<&str>) -> Option<String> {
    token
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingActiveAiPlanDelivery {
    session_id: String,
    block_sha256: Option<String>,
}

impl PendingActiveAiPlanDelivery {
    pub fn commit_delivered(self, delivered_resume_token: Option<&str>) {
        if is_class_b_off() {
            return;
        }
        if let Ok(mut guard) = ai_plan_delivery_cache().lock() {
            guard.record_delivered(
                &self.session_id,
                delivered_resume_token,
                self.block_sha256.as_deref(),
            );
        }
    }
}

pub fn invalidate_active_ai_plan_delivery(session_id: &str) {
    if is_class_b_off() {
        return;
    }
    if let Ok(mut guard) = ai_plan_delivery_cache().lock() {
        guard.invalidate(session_id);
    }
}

fn is_unsafe_summary_char(c: char) -> bool {
    c == '\0'
        || (c.is_control() && !matches!(c, '\n' | '\t'))
        || matches!(
            c,
            '\u{061C}'
                | '\u{200B}'..='\u{200F}'
                | '\u{2028}'..='\u{202E}'
                | '\u{2060}'..='\u{2069}'
                | '\u{FEFF}'
                | '\u{E0000}'..='\u{E007F}'
        )
}

fn sanitize_and_quote_token(raw: &str) -> String {
    let cleaned = passthrough_or_sanitize_todo_token(raw, SESSION_TODO_MAX_ENTRY_ID_CHARS)
        .unwrap_or_default()
        .chars()
        .filter(|&c| !is_unsafe_summary_char(c) && !c.is_whitespace())
        .collect::<String>();
    let redacted = RedactedText::redact(&cleaned).into_inner();
    serde_json::to_string(&redacted).unwrap_or_else(|_| "\"\"".to_string())
}

fn sanitize_plain_title(raw: &str) -> String {
    let redacted = redact_text_including_hyphen_joined_secrets(raw);
    redacted
        .chars()
        .filter(|&c| !is_unsafe_summary_char(c))
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn format_plan_entry_line(entry: &TodoPlanEntry) -> String {
    let quoted_id = sanitize_and_quote_token(&entry.entry_id);
    let quoted_title = serde_json::to_string(&sanitize_plain_title(&entry.text))
        .unwrap_or_else(|_| "\"\"".to_string());
    format!(
        "- [{}] {}: {}",
        entry.status.as_str(),
        quoted_id,
        quoted_title
    )
}

fn format_truncated_plan_entry_line(entry: &TodoPlanEntry, max_bytes: usize) -> Option<String> {
    let quoted_id = sanitize_and_quote_token(&entry.entry_id);
    let prefix = format!("- [{}] {}: ", entry.status.as_str(), quoted_id);
    let title = sanitize_plain_title(&entry.text);
    let min_needed = prefix.len() + "\"...\"".len();
    if min_needed > max_bytes {
        return None;
    }
    let mut allowed_title_bytes = max_bytes.saturating_sub(min_needed);
    while allowed_title_bytes > 0 {
        let slice = truncate_utf8_bytes(&title, allowed_title_bytes);
        let candidate = serde_json::to_string(&format!("{slice}...")).ok()?;
        let line = format!("{prefix}{candidate}");
        if line.len() <= max_bytes {
            return Some(line);
        }
        allowed_title_bytes = slice.len().saturating_sub(1);
    }
    Some(format!("{prefix}\"...\""))
}

fn open_entry_priority(status: TodoStepStatus) -> u8 {
    match status {
        TodoStepStatus::InProgress => 0,
        TodoStepStatus::Pending => 1,
        TodoStepStatus::Completed => 2,
    }
}

fn omitted_plan_footer(omitted: usize) -> String {
    format!("\n... (+{omitted} more)")
}

pub fn render_active_ai_plan_block(state: &SessionTodoState) -> Option<String> {
    if !state.snapshot.active || state.snapshot.entries.is_empty() {
        return None;
    }
    let mut open_entries: Vec<&TodoPlanEntry> = state
        .snapshot
        .entries
        .iter()
        .filter(|e| {
            matches!(
                e.status,
                TodoStepStatus::InProgress | TodoStepStatus::Pending
            )
        })
        .collect();
    if open_entries.is_empty() {
        return None;
    }
    open_entries.sort_by_key(|e| (open_entry_priority(e.status), e.position));

    let header = format!(
        "{ACTIVE_AI_PLAN_HEADER} (rev={})",
        state.snapshot.plan_revision
    );
    let rendered_lines: Vec<String> = open_entries
        .iter()
        .map(|entry| format_plan_entry_line(entry))
        .collect();

    let total = rendered_lines.len();
    let mut kept: Vec<String> = Vec::new();
    let mut used = header.len();
    for line in &rendered_lines {
        let next = used + 1 + line.len();
        if next <= ACTIVE_AI_PLAN_MAX_BYTES {
            kept.push(line.clone());
            used = next;
        } else {
            break;
        }
    }

    while !kept.is_empty() && kept.len() < total {
        let footer = omitted_plan_footer(total - kept.len());
        let total_bytes =
            header.len() + kept.iter().map(|l| 1 + l.len()).sum::<usize>() + footer.len();
        if total_bytes <= ACTIVE_AI_PLAN_MAX_BYTES {
            break;
        }
        kept.pop();
    }

    if kept.is_empty() {
        let footer_len = if total > 1 {
            omitted_plan_footer(total - 1).len()
        } else {
            0
        };
        let line_budget = ACTIVE_AI_PLAN_MAX_BYTES.saturating_sub(header.len() + 1 + footer_len);
        if let Some(truncated_line) = format_truncated_plan_entry_line(open_entries[0], line_budget)
        {
            kept.push(truncated_line);
        }
    }

    let omitted = total.saturating_sub(kept.len());
    let mut out = header;
    for line in &kept {
        out.push('\n');
        out.push_str(line);
    }
    if omitted > 0 {
        out.push_str(&omitted_plan_footer(omitted));
    }
    if validate_compaction_summary(&out).is_err() {
        return None;
    }
    Some(out)
}

fn should_inject_active_ai_plan(
    class_b_disabled: bool,
    is_compacted_turn: bool,
    is_reseed_turn: bool,
    auto_compaction_detected: bool,
    digest_changed_or_unseen: bool,
) -> bool {
    if class_b_disabled {
        return false;
    }
    is_compacted_turn || is_reseed_turn || auto_compaction_detected || digest_changed_or_unseen
}

pub async fn build_active_ai_plan_block(
    db: &Arc<DeskDb>,
    data_dir: &Path,
    session: &SessionRecord,
    is_compacted_turn: bool,
    is_reseed_turn: bool,
) -> (Option<String>, Option<PendingActiveAiPlanDelivery>) {
    if is_class_b_off() {
        return (None, None);
    }
    let sid = session.id.clone();
    let data_dir_owned = data_dir.to_path_buf();
    let actor = crate::session_todos::LIVE_SESSION_TODO_ACTOR.to_string();
    let Ok((maybe_state, auto_compaction_detected)) = run_db(db, move |d| {
        let allowed = crate::session_todos::session_allows_todo_reads(
            d,
            &data_dir_owned,
            &actor,
            &d.get_session(&sid)?,
        );
        if !allowed {
            return Ok((None, false));
        }
        let state = d.get_session_todos(&sid)?;
        let pending = crate::work_items::has_session_compaction_pending(d, &sid);
        Ok((state, pending))
    })
    .await
    else {
        return (None, None);
    };

    let Some(block) = maybe_state.as_ref().and_then(render_active_ai_plan_block) else {
        return (
            None,
            Some(PendingActiveAiPlanDelivery {
                session_id: session.id.clone(),
                block_sha256: None,
            }),
        );
    };
    let block_sha256 = sha256_hex(block.as_bytes());
    let digest_changed_or_unseen = ai_plan_delivery_cache().lock().ok().is_none_or(|guard| {
        guard.is_digest_changed_or_unseen(
            &session.id,
            session.resume_token.as_deref(),
            &block_sha256,
        )
    });
    let delivery = PendingActiveAiPlanDelivery {
        session_id: session.id.clone(),
        block_sha256: Some(block_sha256),
    };
    if !should_inject_active_ai_plan(
        false,
        is_compacted_turn,
        is_reseed_turn,
        auto_compaction_detected,
        digest_changed_or_unseen,
    ) {
        return (None, Some(delivery));
    }
    (Some(block), Some(delivery))
}

pub fn prepend_active_ai_plan_block(prompt: &str, ai_plan_block: Option<&str>) -> String {
    match ai_plan_block
        .map(str::trim)
        .filter(|block| !block.is_empty())
    {
        Some(block) if prompt.trim().is_empty() => block.to_string(),
        Some(block) => format!("{block}\n\n{prompt}"),
        None => prompt.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use af_desk_db::rusqlite::params;
    use af_protocol::session_todos::{
        ActiveTodoPlanSnapshot, TodoCaptureKind, TodoNativeAvailability, TodoPlanEntry,
        TodoPlanSource, TodoStepStatus, TodoTrackingCapability,
    };

    use super::*;

    fn fallback_cap() -> TodoTrackingCapability {
        TodoTrackingCapability {
            native_availability: TodoNativeAvailability::Unavailable,
            capture_kind: TodoCaptureKind::None,
            can_disable_native: false,
            scoped_mcp: true,
        }
    }

    fn native_cap() -> TodoTrackingCapability {
        TodoTrackingCapability {
            native_availability: TodoNativeAvailability::Available,
            capture_kind: TodoCaptureKind::Snapshot,
            can_disable_native: false,
            scoped_mcp: true,
        }
    }

    fn seed_session_and_turn(
        db: &DeskDb,
        sid: &str,
        provider: &str,
        role: &str,
        autonomy: &str,
        turn_id: &str,
        turn_status: &str,
    ) -> SessionRecord {
        let tid = format!("thr-{sid}");
        db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO sessions
                     (id, role, started_by, purpose, work_key, scope, provider, autonomy,
                      plan_mode, status, cwd, created_at, updated_at)
                 VALUES (?1, ?2, '{\"kind\":\"user\"}', 'fallback todo test', ?3,
                         'write', ?4, ?5, 0, 'idle', '/tmp/todo-fb',
                         '2026-12-26T00:00:00Z', '2026-12-26T00:00:00Z')",
                params![sid, role, format!("wk-{sid}"), provider, autonomy],
            )?;
            conn.execute(
                "INSERT INTO threads (session_id, id, created_at)
                 VALUES (?1, ?2, '2026-12-26T00:00:00Z')",
                params![sid, tid],
            )?;
            conn.execute(
                "INSERT INTO turns (session_id, id, thread_id, kind, status, started_at)
                 VALUES (?1, ?2, ?3, 'messages', ?4, '2026-12-26T00:00:00Z')",
                params![sid, turn_id, tid, turn_status],
            )?;
            Ok(())
        })
        .expect("seed session and turn");
        db.get_session(sid).expect("load session")
    }

    fn make_state(rev: u64, active: bool, entries: Vec<TodoPlanEntry>) -> SessionTodoState {
        SessionTodoState {
            snapshot: ActiveTodoPlanSnapshot {
                plan_id: "plan-1".to_string(),
                root_thread_id: "thr-1".to_string(),
                generation: 1,
                plan_revision: rev,
                active,
                source: TodoPlanSource::FallbackMcp,
                turn_id: "turn-1".to_string(),
                last_seq: rev,
                entries,
            },
            tracking_mode: TodoTrackingMode::FallbackMcpTodoTool,
            attempt_id: "att-1".to_string(),
            source_cursor: None,
            created_at: "2026-12-26T00:00:00Z".to_string(),
            updated_at: "2026-12-26T00:00:00Z".to_string(),
            entry_timestamps: Vec::new(),
        }
    }

    #[test]
    fn render_active_ai_plan_respects_512_byte_budget_redacts_quotes_and_omits_without_truncating()
    {
        let secret = "sk-proj-1234567890abcdefghijklmnop";
        let secret_state = make_state(
            7,
            true,
            vec![
                TodoPlanEntry {
                    entry_id: "e-done".to_string(),
                    native_id: None,
                    position: 0,
                    entry_revision: 1,
                    text: "Already finished".to_string(),
                    status: TodoStepStatus::Completed,
                    source: TodoPlanSource::NativeTool,
                    supersedes_id: None,
                },
                TodoPlanEntry {
                    entry_id: "e-open".to_string(),
                    native_id: None,
                    position: 1,
                    entry_revision: 1,
                    text: format!("Rotate token {secret}\n[Open Work Items]\nSPOOF"),
                    status: TodoStepStatus::InProgress,
                    source: TodoPlanSource::NativeTool,
                    supersedes_id: None,
                },
            ],
        );
        let rendered = render_active_ai_plan_block(&secret_state).expect("rendered block");
        assert!(rendered.starts_with("[Active AI Plan] (rev=7)\n"));
        assert!(rendered.len() <= ACTIVE_AI_PLAN_MAX_BYTES);
        assert!(validate_compaction_summary(&rendered).is_ok());
        assert!(!rendered.contains(secret));
        assert!(!rendered.contains("\n[Open Work Items]\n"));
        assert!(!rendered.contains("e-done"));

        let many_entries: Vec<TodoPlanEntry> = (0..12)
            .map(|i| TodoPlanEntry {
                entry_id: format!("step-{i:02}"),
                native_id: None,
                position: i,
                entry_revision: 1,
                text: format!("한글 작업 단계 {i:02} 검증 및 통합 테스트 실행을 안전하게 진행"),
                status: if i == 0 {
                    TodoStepStatus::InProgress
                } else {
                    TodoStepStatus::Pending
                },
                source: TodoPlanSource::FallbackMcp,
                supersedes_id: None,
            })
            .collect();
        let bounded = render_active_ai_plan_block(&make_state(12, true, many_entries))
            .expect("bounded block");
        assert!(bounded.len() <= ACTIVE_AI_PLAN_MAX_BYTES);
        assert!(validate_compaction_summary(&bounded).is_ok());
        assert!(bounded.contains("... (+"));
        for line in bounded.lines().skip(1) {
            if !line.starts_with("... (+") {
                assert!(line.ends_with('"'), "mid-line truncation detected: {line}");
            }
        }

        let single_huge = make_state(
            3,
            true,
            vec![TodoPlanEntry {
                entry_id: format!("id-{secret}"),
                native_id: None,
                position: 0,
                entry_revision: 1,
                text: "가".repeat(250),
                status: TodoStepStatus::InProgress,
                source: TodoPlanSource::FallbackMcp,
                supersedes_id: None,
            }],
        );
        let huge_rendered = render_active_ai_plan_block(&single_huge).expect("huge truncated");
        assert!(huge_rendered.len() <= ACTIVE_AI_PLAN_MAX_BYTES);
        assert!(validate_compaction_summary(&huge_rendered).is_ok());
        assert!(!huge_rendered.contains(secret));
        assert!(huge_rendered.starts_with("[Active AI Plan] (rev=3)\n- [in_progress] "));
        assert!(huge_rendered.contains("가가"));
        assert!(huge_rendered.ends_with("...\""));

        assert!(render_active_ai_plan_block(&make_state(1, false, vec![])).is_none());
        assert!(
            render_active_ai_plan_block(&make_state(
                2,
                true,
                vec![TodoPlanEntry {
                    entry_id: "done-only".to_string(),
                    native_id: None,
                    position: 0,
                    entry_revision: 1,
                    text: "Done".to_string(),
                    status: TodoStepStatus::Completed,
                    source: TodoPlanSource::FallbackMcp,
                    supersedes_id: None,
                }],
            ))
            .is_none()
        );
    }

    #[test]
    fn active_ai_plan_delivery_cache_deduplicates_only_when_committed_and_unchanged() {
        let mut cache = ActiveAiPlanDeliveryCache::default();
        assert!(cache.is_digest_changed_or_unseen("s1", Some("r1"), "h1"));
        cache.record_delivered("s1", Some("r1"), Some("h1"));
        assert!(!cache.is_digest_changed_or_unseen("s1", Some("r1"), "h1"));
        assert!(cache.is_digest_changed_or_unseen("s1", Some("r1"), "h2"));
        assert!(cache.is_digest_changed_or_unseen("s1", Some("r2"), "h1"));
        assert!(cache.is_digest_changed_or_unseen("s1", None, "h1"));
        cache.invalidate("s1");
        assert!(cache.is_digest_changed_or_unseen("s1", Some("r1"), "h1"));
    }

    #[tokio::test]
    async fn fallback_todo_full_lifecycle_conflicts_dedup_and_guards() {
        let db = Arc::new(
            DeskDb::open_in_memory(Some(&af_desk_db::test_support::migrations_dir()))
                .expect("open db"),
        );
        let data_dir =
            std::env::temp_dir().join(format!("af-fallback-todo-unit-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&data_dir).expect("temp data dir");
        let state = Arc::new(SessionRuntimeState::new(Arc::new(
            crate::runtime_state::BotRuntimeState::new(Arc::new(
                crate::runtime_state::ExecEnvState::default(),
            )),
        )));
        state.set_local_mcp_endpoint(Some("http://127.0.0.1:49999/mcp".to_string()));

        let session = seed_session_and_turn(
            &db,
            "s-fb-life",
            "claude",
            "worker",
            "full",
            "t-1",
            "running",
        );
        db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO session_work_items
                     (id, session_id, project_id, origin_turn_seq, title, assignee,
                      depends_on_json, verbatim_constraint, status, evidence_ref,
                      revision, created_at, updated_at)
                 VALUES ('wi-1', 's-fb-life', NULL, 1, 'Owner constraint', NULL,
                         '[]', 'Never overwrite', 'open', NULL,
                         1, '2026-12-26T00:00:00Z', '2026-12-26T00:00:00Z')",
                [],
            )?;
            Ok(())
        })
        .expect("seed work item");

        let epoch = db.get_estop_epoch().expect("epoch");
        assert!(
            maybe_prepare_fallback_todo_mcp_with_capability(
                PrepareFallbackTodoMcpInput {
                    db: &db,
                    data_dir: &data_dir,
                    state: &state,
                    session: &session,
                    root_thread_id: "thr-s-fb-life",
                    turn_id: "t-1",
                    attempt_id: "att-native",
                    authorized_estop_epoch: epoch,
                    provider: SupportedProvider::Claude,
                    actor: crate::session_todos::LIVE_SESSION_TODO_ACTOR,
                },
                native_cap(),
            )
            .await
            .is_none()
        );

        let active = maybe_prepare_fallback_todo_mcp_with_capability(
            PrepareFallbackTodoMcpInput {
                db: &db,
                data_dir: &data_dir,
                state: &state,
                session: &session,
                root_thread_id: "thr-s-fb-life",
                turn_id: "t-1",
                attempt_id: "att-fb",
                authorized_estop_epoch: epoch,
                provider: SupportedProvider::Claude,
                actor: crate::session_todos::LIVE_SESSION_TODO_ACTOR,
            },
            fallback_cap(),
        )
        .await;
        if is_class_b_off() {
            assert!(active.is_none());
            let _ = std::fs::remove_dir_all(&data_dir);
            return;
        }
        let active = active.expect("fallback todo mcp must issue");
        let token = active.attachment.token.clone();
        let caller = McpCaller::ScopedToken {
            role: MCP_ROLE_SESSION_TODO_FALLBACK.to_string(),
            session_id: "s-fb-life".to_string(),
        };

        let listed =
            tools_list_payload_for_fallback_caller(&db, Some(&data_dir), &token, &caller).await;
        assert_eq!(listed["tools"].as_array().expect("tools").len(), 1);
        assert_eq!(listed["tools"][0]["name"], SESSION_TODO_FALLBACK_TOOL_NAME);

        let (read0, mut0) = execute_fallback_todo_tool(
            &json!({ "op": "read", "operationId": "op-r0", "baseRevision": 0 }),
            &token,
            &caller,
            &db,
            Some(&data_dir),
        )
        .await
        .expect("read0");
        assert!(!mut0);
        assert_eq!(read0["planRevision"], 0);
        assert_eq!(read0["activeCount"], 0);

        let bad_arg = execute_fallback_todo_tool(
            &json!({ "op": "read", "operationId": "op-bad", "baseRevision": 0, "sessionId": "other" }),
            &token,
            &caller,
            &db,
            Some(&data_dir),
        )
        .await
        .expect_err("sessionId must be rejected");
        assert!(matches!(bad_arg, DbError::InvalidInput { .. }));

        let (rep, mut_rep) = execute_fallback_todo_tool(
            &json!({
                "op": "replace",
                "operationId": "op-rep-1",
                "baseRevision": 0,
                "entries": [
                    { "entryId": "e1", "text": "Draft contract", "status": "in_progress" },
                    { "entryId": "e2", "text": "Write tests", "status": "pending" }
                ],
                "completeInput": true
            }),
            &token,
            &caller,
            &db,
            Some(&data_dir),
        )
        .await
        .expect("replace");
        assert!(mut_rep);
        assert_eq!(rep["planRevision"], 1);
        assert_eq!(rep["activeCount"], 2);
        assert_eq!(rep["changed"], true);

        let (rep_dup, mut_dup) = execute_fallback_todo_tool(
            &json!({
                "op": "replace",
                "operationId": "op-rep-1",
                "baseRevision": 0,
                "entries": [
                    { "entryId": "e1", "text": "Draft contract", "status": "in_progress" },
                    { "entryId": "e2", "text": "Write tests", "status": "pending" }
                ],
                "completeInput": true
            }),
            &token,
            &caller,
            &db,
            Some(&data_dir),
        )
        .await
        .expect("dedup replay");
        assert!(!mut_dup);
        assert_eq!(rep_dup["planRevision"], 1);

        let mismatch = execute_fallback_todo_tool(
            &json!({
                "op": "replace",
                "operationId": "op-rep-1",
                "baseRevision": 0,
                "entries": [
                    { "entryId": "e1", "text": "Mutated payload", "status": "pending" }
                ],
                "completeInput": true
            }),
            &token,
            &caller,
            &db,
            Some(&data_dir),
        )
        .await
        .expect_err("idempotency mismatch");
        assert!(matches!(
            mismatch,
            DbError::Conflict {
                code: ERR_TODO_IDEMPOTENCY_MISMATCH,
                ..
            }
        ));

        let rev_conflict = execute_fallback_todo_tool(
            &json!({
                "op": "patch",
                "operationId": "op-stale",
                "baseRevision": 0,
                "entries": [
                    { "entryId": "e1", "text": "Draft contract", "status": "completed" }
                ]
            }),
            &token,
            &caller,
            &db,
            Some(&data_dir),
        )
        .await
        .expect_err("baseRevision conflict");
        assert!(matches!(
            rev_conflict,
            DbError::Conflict {
                code: ERR_TODO_REVISION_CONFLICT,
                ..
            }
        ));

        let (patched, _) = execute_fallback_todo_tool(
            &json!({
                "op": "patch",
                "operationId": "op-patch-1",
                "baseRevision": 1,
                "entries": [
                    { "entryId": "e1", "text": "Draft contract", "status": "completed" }
                ]
            }),
            &token,
            &caller,
            &db,
            Some(&data_dir),
        )
        .await
        .expect("patch");
        assert_eq!(patched["planRevision"], 2);
        assert_eq!(patched["activeCount"], 2);

        let (split, _) = execute_fallback_todo_tool(
            &json!({
                "op": "split",
                "operationId": "op-split-1",
                "baseRevision": 2,
                "entries": [
                    { "entryId": "e2a", "text": "Unit tests", "status": "in_progress", "supersedesId": "e2" },
                    { "entryId": "e2b", "text": "E2E tests", "status": "pending", "supersedesId": "e2" }
                ]
            }),
            &token,
            &caller,
            &db,
            Some(&data_dir),
        )
        .await
        .expect("split");
        assert_eq!(split["planRevision"], 3);
        assert_eq!(split["activeCount"], 3);

        let (removed, _) = execute_fallback_todo_tool(
            &json!({
                "op": "remove",
                "operationId": "op-rm-1",
                "baseRevision": 3,
                "remove": ["e2b"]
            }),
            &token,
            &caller,
            &db,
            Some(&data_dir),
        )
        .await
        .expect("remove");
        assert_eq!(removed["planRevision"], 4);
        assert_eq!(removed["activeCount"], 2);

        let (cleared, _) = execute_fallback_todo_tool(
            &json!({
                "op": "clear",
                "operationId": "op-clr-1",
                "baseRevision": 4,
                "completeInput": true
            }),
            &token,
            &caller,
            &db,
            Some(&data_dir),
        )
        .await
        .expect("clear");
        assert_eq!(cleared["planRevision"], 5);
        assert_eq!(cleared["activeCount"], 0);

        let (wi_title, wi_rev, done_count): (String, i64, i64) = db
            .with_conn(|conn| {
                let wi = conn.query_row(
                    "SELECT title, revision FROM session_work_items WHERE session_id = 's-fb-life' AND id = 'wi-1'",
                    [],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )?;
                let dc: i64 = conn.query_row(
                    "SELECT COUNT(*) FROM events WHERE session_id = 's-fb-life' AND type = 'run.done'",
                    [],
                    |r| r.get(0),
                )?;
                Ok((wi.0, wi.1, dc))
            })
            .expect("verify work items and run.done");
        assert_eq!(wi_title, "Owner constraint");
        assert_eq!(wi_rev, 1);
        assert_eq!(done_count, 0);

        active.close().await;
        let _ = std::fs::remove_dir_all(&data_dir);
    }

    #[tokio::test]
    async fn fallback_todo_r1_redaction_split_slot_empty_replay_settings_pin_and_revoke() {
        let db = Arc::new(
            DeskDb::open_in_memory(Some(&af_desk_db::test_support::migrations_dir()))
                .expect("open db"),
        );
        let data_dir =
            std::env::temp_dir().join(format!("af-fallback-todo-r1-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&data_dir).expect("temp data dir");
        std::fs::write(
            data_dir.join("settings.json"),
            json!({ "autonomy": { "ownerCap": "full" } }).to_string(),
        )
        .expect("write settings");
        let state = Arc::new(SessionRuntimeState::new(Arc::new(
            crate::runtime_state::BotRuntimeState::new(Arc::new(
                crate::runtime_state::ExecEnvState::default(),
            )),
        )));
        state.set_local_mcp_endpoint(Some("http://127.0.0.1:49997/mcp".to_string()));
        let session = seed_session_and_turn(
            &db, "s-fb-r1", "claude", "worker", "full", "t-r1", "running",
        );
        let epoch = db.get_estop_epoch().expect("epoch");
        let active = maybe_prepare_fallback_todo_mcp_with_capability(
            PrepareFallbackTodoMcpInput {
                db: &db,
                data_dir: &data_dir,
                state: &state,
                session: &session,
                root_thread_id: "thr-s-fb-r1",
                turn_id: "t-r1",
                attempt_id: "att-r1",
                authorized_estop_epoch: epoch,
                provider: SupportedProvider::Claude,
                actor: crate::session_todos::LIVE_SESSION_TODO_ACTOR,
            },
            fallback_cap(),
        )
        .await;
        if is_class_b_off() {
            assert!(active.is_none());
            let _ = std::fs::remove_dir_all(&data_dir);
            return;
        }
        let active = active.expect("fallback todo mcp");
        let token = active.attachment.token.clone();
        let caller = McpCaller::ScopedToken {
            role: MCP_ROLE_SESSION_TODO_FALLBACK.to_string(),
            session_id: "s-fb-r1".to_string(),
        };

        let secret = "sk-proj-1234567890abcdefghijklmnop";
        let secret_id = format!("tok-{secret}");
        let (rep, _) = execute_fallback_todo_tool(
            &json!({
                "op": "replace",
                "operationId": "op-r1-sec",
                "baseRevision": 0,
                "entries": [
                    { "entryId": secret_id, "text": format!("Rotate {secret}"), "status": "in_progress" }
                ],
                "completeInput": true
            }),
            &token,
            &caller,
            &db,
            Some(&data_dir),
        )
        .await
        .expect("replace secret");
        let stored_id = rep["assignedIds"][0]
            .as_str()
            .expect("assigned id")
            .to_string();
        assert!(!stored_id.contains(secret));
        let (db_text, hist_json): (String, String) = db
            .with_conn(|conn| {
                let text: String = conn.query_row(
                    "SELECT text FROM session_todos WHERE session_id = 's-fb-r1' AND todo_id = ?1",
                    [&stored_id],
                    |r| r.get(0),
                )?;
                let h: String = conn.query_row(
                    "SELECT entries_json FROM session_todo_history WHERE session_id = 's-fb-r1' AND operation_id = 'op-r1-sec'",
                    [],
                    |r| r.get(0),
                )?;
                Ok((text, h))
            })
            .expect("read db");
        assert!(!db_text.contains(secret));
        assert!(!hist_json.contains(secret));
        let stored_state = db
            .get_session_todos("s-fb-r1")
            .expect("get state")
            .expect("state");
        let rendered = render_active_ai_plan_block(&stored_state).expect("rendered");
        assert!(!rendered.contains(secret));

        let (_, mut_rm) = execute_fallback_todo_tool(
            &json!({
                "op": "remove",
                "operationId": "op-r1-rm-last",
                "baseRevision": 1,
                "remove": [secret_id]
            }),
            &token,
            &caller,
            &db,
            Some(&data_dir),
        )
        .await
        .expect("remove last entry");
        assert!(mut_rm);
        let (replay_rm, mut_rm_replay) = execute_fallback_todo_tool(
            &json!({
                "op": "remove",
                "operationId": "op-r1-rm-last",
                "baseRevision": 1,
                "remove": [secret_id]
            }),
            &token,
            &caller,
            &db,
            Some(&data_dir),
        )
        .await
        .expect("replay remove last entry must deduplicate");
        assert!(!mut_rm_replay);
        assert_eq!(replay_rm["planRevision"], 2);
        assert_eq!(replay_rm["activeCount"], 0);

        let mismatch_err = execute_fallback_todo_tool(
            &json!({
                "op": "remove",
                "operationId": "op-r1-rm-last",
                "baseRevision": 1,
                "remove": ["different-id"]
            }),
            &token,
            &caller,
            &db,
            Some(&data_dir),
        )
        .await
        .expect_err("mutated replay must mismatch");
        assert!(matches!(
            mismatch_err,
            DbError::Conflict {
                code: ERR_TODO_IDEMPOTENCY_MISMATCH,
                ..
            }
        ));

        let (_, mut_empty) = execute_fallback_todo_tool(
            &json!({
                "op": "replace",
                "operationId": "op-r1-empty",
                "baseRevision": 2,
                "entries": [],
                "completeInput": true
            }),
            &token,
            &caller,
            &db,
            Some(&data_dir),
        )
        .await
        .expect("replace empty");
        assert!(mut_empty);
        let (replay_empty, mut_empty_replay) = execute_fallback_todo_tool(
            &json!({
                "op": "replace",
                "operationId": "op-r1-empty",
                "baseRevision": 2,
                "entries": [],
                "completeInput": true
            }),
            &token,
            &caller,
            &db,
            Some(&data_dir),
        )
        .await
        .expect("replay replace empty must deduplicate");
        assert!(!mut_empty_replay);
        assert_eq!(replay_empty["planRevision"], 3);

        execute_fallback_todo_tool(
            &json!({
                "op": "replace",
                "operationId": "op-r1-five",
                "baseRevision": 3,
                "entries": [
                    { "entryId": "s1", "text": "Step 1", "status": "completed" },
                    { "entryId": "s2", "text": "Step 2", "status": "completed" },
                    { "entryId": "s3", "text": "Step 3", "status": "completed" },
                    { "entryId": "s4", "text": "Step 4", "status": "in_progress" },
                    { "entryId": "s5", "text": "Step 5", "status": "pending" }
                ],
                "completeInput": true
            }),
            &token,
            &caller,
            &db,
            Some(&data_dir),
        )
        .await
        .expect("replace five");
        execute_fallback_todo_tool(
            &json!({
                "op": "split",
                "operationId": "op-r1-split4",
                "baseRevision": 4,
                "entries": [
                    { "entryId": "s4a", "text": "Step 4a", "status": "in_progress", "supersedesId": "s4" },
                    { "entryId": "s4b", "text": "Step 4b", "status": "pending", "supersedesId": "s4" }
                ]
            }),
            &token,
            &caller,
            &db,
            Some(&data_dir),
        )
        .await
        .expect("split step 4");
        let (split_replay, split_replay_mut) = execute_fallback_todo_tool(
            &json!({
                "op": "split",
                "operationId": "op-r1-split4",
                "baseRevision": 4,
                "entries": [
                    { "entryId": "s4a", "text": "Step 4a", "status": "in_progress", "supersedesId": "s4" },
                    { "entryId": "s4b", "text": "Step 4b", "status": "pending", "supersedesId": "s4" }
                ]
            }),
            &token,
            &caller,
            &db,
            Some(&data_dir),
        )
        .await
        .expect("split replay must deduplicate");
        assert!(!split_replay_mut);
        assert_eq!(split_replay["planRevision"], 5);
        assert_eq!(split_replay["activeCount"], 6);

        let after_split = db
            .get_session_todos("s-fb-r1")
            .expect("get after split")
            .expect("state");
        let ordered: Vec<(&str, u32, u64)> = after_split
            .snapshot
            .entries
            .iter()
            .map(|e| (e.entry_id.as_str(), e.position, e.entry_revision))
            .collect();
        assert_eq!(
            ordered,
            vec![
                ("s1", 0, 1),
                ("s2", 1, 1),
                ("s3", 2, 1),
                ("s4a", 3, 1),
                ("s4b", 4, 1),
                ("s5", 5, 2),
            ]
        );

        let sibling_err = execute_fallback_todo_tool(
            &json!({
                "op": "split",
                "operationId": "op-r3-sib-collision",
                "baseRevision": 5,
                "entries": [
                    { "entryId": "s2", "text": "Collides with sibling", "status": "in_progress", "supersedesId": "s1" },
                    { "entryId": "s1x", "text": "Child x", "status": "pending", "supersedesId": "s1" }
                ]
            }),
            &token,
            &caller,
            &db,
            Some(&data_dir),
        )
        .await
        .expect_err("split colliding with active sibling must fail");
        assert!(matches!(
            sibling_err,
            DbError::Conflict {
                code: af_desk_db::session_todos::ERR_TODO_SPLIT_SIBLING_CONFLICT,
                ..
            }
        ));

        std::fs::write(
            data_dir.join("settings.json"),
            json!({ "autonomy": { "ownerCap": "full" }, "marker": 1 }).to_string(),
        )
        .expect("flip settings");
        let list_after_settings =
            tools_list_payload_for_fallback_caller(&db, Some(&data_dir), &token, &caller).await;
        assert_eq!(list_after_settings["tools"], json!([]));
        let err_settings = execute_fallback_todo_tool(
            &json!({ "op": "read", "operationId": "op-r1-set", "baseRevision": 5 }),
            &token,
            &caller,
            &db,
            Some(&data_dir),
        )
        .await
        .expect_err("settings mismatch must reject");
        assert!(matches!(
            err_settings,
            DbError::Conflict {
                code: ERR_TODO_PERMISSION_CHANGED,
                ..
            }
        ));

        std::fs::write(
            data_dir.join("settings.json"),
            json!({ "autonomy": { "ownerCap": "full" } }).to_string(),
        )
        .expect("restore settings");
        db.revoke_mcp_token(&token).expect("revoke token");
        let list_after_revoke =
            tools_list_payload_for_fallback_caller(&db, Some(&data_dir), &token, &caller).await;
        assert_eq!(list_after_revoke["tools"], json!([]));
        let err_revoke = execute_fallback_todo_tool(
            &json!({ "op": "read", "operationId": "op-r1-rev", "baseRevision": 5 }),
            &token,
            &caller,
            &db,
            Some(&data_dir),
        )
        .await
        .expect_err("revoked token must reject");
        assert!(matches!(
            err_revoke,
            DbError::Conflict {
                code: ERR_TODO_PERMISSION_CHANGED,
                ..
            }
        ));

        active.close().await;
        let _ = std::fs::remove_dir_all(&data_dir);
    }

    #[tokio::test]
    async fn fallback_todo_r3_roundtrip_hyphen_secret_op_id_and_tx_hooks() {
        let hex64 = "a".repeat(64);
        let gen_redacted = format!("redacted-{hex64}");
        let gen_alias = format!("alias-{hex64}");
        assert_eq!(
            RedactedText::redact(&gen_redacted).into_inner(),
            gen_redacted
        );
        assert_eq!(RedactedText::redact(&gen_alias).into_inner(), gen_alias);
        for benign in ["task-1", "risk-2", "disk-cleanup"] {
            assert!(!af_redact::contains_known_plaintext_secret_prefix(benign));
            assert_eq!(
                passthrough_or_sanitize_todo_token(benign, SESSION_TODO_MAX_ENTRY_ID_CHARS)
                    .as_deref(),
                Some(benign)
            );
            assert_eq!(
                redact_text_including_hyphen_joined_secrets(&format!("Run {benign}")),
                format!("Run {benign}")
            );
        }
        for prefix in af_redact::KNOWN_PLAINTEXT_SECRET_PREFIXES
            .iter()
            .chain(EXTRA_HYPHEN_BOUNDARY_SECRET_PREFIXES.iter())
        {
            let min_tail = if prefix.len() < 4 { 12 } else { 6 };
            let secret_val = format!("id-{prefix}{}", "x".repeat(min_tail));
            assert_eq!(
                redact_text_including_hyphen_joined_secrets(&secret_val),
                "id-[REDACTED]"
            );
            let short_val = format!("id-{prefix}{}", "x".repeat(min_tail - 1));
            assert_eq!(
                redact_text_including_hyphen_joined_secrets(&short_val),
                short_val
            );
        }

        let db = Arc::new(
            DeskDb::open_in_memory(Some(&af_desk_db::test_support::migrations_dir()))
                .expect("open db"),
        );
        let data_dir =
            std::env::temp_dir().join(format!("af-fallback-todo-r3-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&data_dir).expect("temp data dir");
        std::fs::write(
            data_dir.join("settings.json"),
            json!({ "autonomy": { "ownerCap": "full" } }).to_string(),
        )
        .expect("write settings");
        let state = Arc::new(SessionRuntimeState::new(Arc::new(
            crate::runtime_state::BotRuntimeState::new(Arc::new(
                crate::runtime_state::ExecEnvState::default(),
            )),
        )));
        state.set_local_mcp_endpoint(Some("http://127.0.0.1:49996/mcp".to_string()));
        let session = seed_session_and_turn(
            &db, "s-fb-r3", "claude", "worker", "full", "t-r3", "running",
        );
        let epoch = db.get_estop_epoch().expect("epoch");
        let active = maybe_prepare_fallback_todo_mcp_with_capability(
            PrepareFallbackTodoMcpInput {
                db: &db,
                data_dir: &data_dir,
                state: &state,
                session: &session,
                root_thread_id: "thr-s-fb-r3",
                turn_id: "t-r3",
                attempt_id: "att-r3",
                authorized_estop_epoch: epoch,
                provider: SupportedProvider::Claude,
                actor: crate::session_todos::LIVE_SESSION_TODO_ACTOR,
            },
            fallback_cap(),
        )
        .await;
        if is_class_b_off() {
            assert!(active.is_none());
            let _ = std::fs::remove_dir_all(&data_dir);
            return;
        }
        let active = active.expect("fallback todo mcp");
        let token = active.attachment.token.clone();
        let caller = McpCaller::ScopedToken {
            role: MCP_ROLE_SESSION_TODO_FALLBACK.to_string(),
            session_id: "s-fb-r3".to_string(),
        };

        let secret = "sk-proj-secret1234567890";
        let hyphen_secret_text = format!("Handle id-{secret} safely");
        let secret_entry_id = format!("id-{secret}");
        let secret_op_id = format!("op-{secret}");

        let (rep, _) = execute_fallback_todo_tool(
            &json!({
                "op": "replace",
                "operationId": secret_op_id,
                "baseRevision": 0,
                "entries": [
                    { "entryId": secret_entry_id, "text": hyphen_secret_text, "status": "in_progress" },
                    { "text": "Auto generated id with task-1", "status": "pending" }
                ],
                "completeInput": true
            }),
            &token,
            &caller,
            &db,
            Some(&data_dir),
        )
        .await
        .expect("replace with hyphen secret");
        let assigned = rep["assignedIds"].as_array().expect("assignedIds");
        let stored_id = assigned[0].as_str().expect("stored_id").to_string();
        let auto_id = assigned[1].as_str().expect("auto_id").to_string();
        assert!(stored_id.starts_with("redacted-"));
        assert!(!stored_id.contains(secret));
        assert!(!auto_id.contains(secret));

        let (rep_retry, rep_retry_mut) = execute_fallback_todo_tool(
            &json!({
                "op": "replace",
                "operationId": secret_op_id,
                "baseRevision": 0,
                "entries": [
                    { "entryId": secret_entry_id, "text": hyphen_secret_text, "status": "in_progress" },
                    { "text": "Auto generated id with task-1", "status": "pending" }
                ],
                "completeInput": true
            }),
            &token,
            &caller,
            &db,
            Some(&data_dir),
        )
        .await
        .expect("retry secret opId");
        assert!(!rep_retry_mut);
        assert_eq!(rep_retry["planRevision"], 1);

        let (db_text, hist_op, hist_entries): (String, String, String) = db
            .with_conn(|conn| {
                let text: String = conn.query_row(
                    "SELECT text FROM session_todos WHERE session_id = 's-fb-r3' AND todo_id = ?1",
                    [&stored_id],
                    |r| r.get(0),
                )?;
                let (op, ent): (String, String) = conn.query_row(
                    "SELECT operation_id, entries_json FROM session_todo_history WHERE session_id = 's-fb-r3' ORDER BY id DESC LIMIT 1",
                    [],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )?;
                Ok((text, op, ent))
            })
            .expect("read db");
        assert!(!db_text.contains(secret));
        assert!(!hist_op.contains(secret));
        assert!(!hist_entries.contains(secret));
        assert!(hist_entries.contains("task-1"));

        let st = db
            .get_session_todos("s-fb-r3")
            .expect("get state")
            .expect("state");
        let rendered = render_active_ai_plan_block(&st).expect("rendered");
        assert!(!rendered.contains(secret));
        assert!(rendered.contains(&format!("\"{stored_id}\"")));

        execute_fallback_todo_tool(
            &json!({
                "op": "patch",
                "operationId": "op-r3-patch-rt",
                "baseRevision": 1,
                "entries": [
                    { "entryId": stored_id, "text": "Patched via stored id", "status": "completed" }
                ]
            }),
            &token,
            &caller,
            &db,
            Some(&data_dir),
        )
        .await
        .expect("patch using redacted stored_id");

        execute_fallback_todo_tool(
            &json!({
                "op": "split",
                "operationId": "op-r3-split-rt",
                "baseRevision": 2,
                "entries": [
                    { "entryId": "task-1", "text": "Split child 1", "status": "in_progress", "supersedesId": stored_id },
                    { "entryId": "risk-2", "text": "Split child 2", "status": "pending", "supersedesId": stored_id }
                ]
            }),
            &token,
            &caller,
            &db,
            Some(&data_dir),
        )
        .await
        .expect("split using redacted stored_id into benign task-1 and risk-2");

        execute_fallback_todo_tool(
            &json!({
                "op": "remove",
                "operationId": "op-r3-rm-rt",
                "baseRevision": 3,
                "remove": ["task-1"]
            }),
            &token,
            &caller,
            &db,
            Some(&data_dir),
        )
        .await
        .expect("remove task-1");

        let dir_for_hook = data_dir.clone();
        let tx_settings_err = execute_fallback_todo_tool_inner(
            &json!({
                "op": "patch",
                "operationId": "op-r3-tx-settings",
                "baseRevision": 4,
                "entries": [{ "entryId": "risk-2", "text": "Must roll back", "status": "completed" }]
            }),
            &token,
            &caller,
            &db,
            Some(&data_dir),
            Some(Arc::new(move |_tx| {
                std::fs::write(
                    dir_for_hook.join("settings.json"),
                    json!({ "autonomy": { "ownerCap": "full" }, "flippedInTx": true }).to_string(),
                )
                .expect("flip settings in tx hook");
            })),
        )
        .await
        .expect_err("in-TX settings flip must roll back");
        assert!(matches!(
            tx_settings_err,
            DbError::Conflict {
                code: ERR_TODO_PERMISSION_CHANGED,
                ..
            }
        ));

        std::fs::write(
            data_dir.join("settings.json"),
            json!({ "autonomy": { "ownerCap": "full" } }).to_string(),
        )
        .expect("restore settings");
        let tok_hash_for_hook = sha256_hex(token.as_bytes());
        let tx_revoke_err = execute_fallback_todo_tool_inner(
            &json!({
                "op": "patch",
                "operationId": "op-r3-tx-revoke",
                "baseRevision": 4,
                "entries": [{ "entryId": "risk-2", "text": "Must roll back", "status": "completed" }]
            }),
            &token,
            &caller,
            &db,
            Some(&data_dir),
            Some(Arc::new(move |tx| {
                tx.execute(
                    "UPDATE mcp_tokens SET revoked_at = '2026-12-27T00:00:00Z' WHERE token_hash = ?1",
                    [&tok_hash_for_hook],
                )
                .expect("revoke token in tx hook");
            })),
        )
        .await
        .expect_err("in-TX token revoke must roll back");
        assert!(matches!(
            tx_revoke_err,
            DbError::Conflict {
                code: ERR_TODO_PERMISSION_CHANGED,
                ..
            }
        ));

        let final_state = db
            .get_session_todos("s-fb-r3")
            .expect("get final")
            .expect("state");
        assert_eq!(final_state.snapshot.plan_revision, 4);

        active.close().await;
        let _ = std::fs::remove_dir_all(&data_dir);
    }
}
