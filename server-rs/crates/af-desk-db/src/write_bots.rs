use std::collections::{BTreeMap, HashSet};
use std::path::Path;

use af_redact::{
    SecretVerdict, inspect_chat_markdown_for_persistence, inspect_json_for_persistence,
    inspect_text_for_persistence, redact_sensitive_text_untruncated, truncate_preview,
};
use af_skill_bundle::qa_summary::assert_safe_qa_request_id;
use chrono::{DateTime, SecondsFormat, Utc};
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::{Value, json};

use crate::bot_policy::{
    ActionAmount, ActionClass, ActionTarget, AutonomyLevel, BotCapability, BotConnection, BotGuard,
    BotState, CredentialGrant, DecisionEffect, GENERAL_APPROVAL_TTL_SEC, GuardMode,
    HIGH_RISK_APPROVAL_TTL_SEC, PolicySnapshot, RegisteredTool, ToolEnvelopeV1, ToolRoute, decide,
};
use crate::migrate::{DbError, DeskDb};
use crate::read::get_inbox_item_on_conn;
use crate::read_bots::{
    BotProviderPreference, BotSubagentConfig, BotSubagentSpec, OwnerOnlyReason,
    REWRITE_AND_EXECUTE, SINGLE_PASS, SUBAGENT_DEFAULT_MAX_CONCURRENCY, SUBAGENT_MAX_SLOTS,
    SUBAGENT_MODE_AUTO, SUBAGENT_MODE_MANUAL, SUBAGENT_MODE_OFF, StoredProviderPreference,
    bot_owner_only_reason_on_conn, bot_owner_only_reason_with_disabled_on_conn,
    bot_references_account_on_conn, bot_requires_owner_only_chat_on_conn,
    bot_uses_auto_or_failover_pool_on_conn, ensure_bot_exec_host_local_ready_on_conn,
    get_bot_on_conn, stored_provider_preference_on_conn, validate_bot_exec_host_assignment_on_conn,
};
use crate::settings::{is_known_provider_id, is_provider_disabled, normalize_provider_id};
use crate::skill_release::{SkillReleaseBinding, lookup_reserved_host_tool};
use crate::tool_schema::{builtin_tool_input_schema, validate_args};
use crate::types::{BotConversationResumeLease, BotMessagePhase, BotResumeRotation};
use crate::write::{
    append_event_on_conn, new_uuid, now_iso, now_millis, sha256_lower_hex, with_write_tx,
};

pub const GENESIS_EVENT_SHA256: &str =
    "0000000000000000000000000000000000000000000000000000000000000000";
pub const MAX_BOT_RUN_EVENT_PAYLOAD_BYTES: usize = 8192;
pub const MEMORY_TITLE_MAX_CHARS: usize = 120;
pub const MEMORY_BODY_MAX_BYTES: usize = 2048;
pub const MEMORY_MAX_PROPOSALS_PER_RUN: i64 = 10;
pub const MEMORY_MAX_ACTIVE_PER_BOT: i64 = 200;
pub const MEMORY_VERIFIED_TTL_MS: i64 = 90 * 86_400_000;
const ROUTINE_FAILURES_BEFORE_NOTICE: i64 = 3;

fn valid_hex(s: &str, expected_len: usize) -> bool {
    s.len() == expected_len && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn ensure_sha256(val: Option<&str>, seed: &str) -> String {
    match val {
        Some(s) if valid_hex(s, 64) => s.to_string(),
        _ => sha256_lower_hex(seed.as_bytes()),
    }
}

pub fn canonical_json_string(val: &Value) -> String {
    match val {
        Value::Object(map) => {
            let mut sorted = BTreeMap::new();
            for (k, v) in map {
                sorted.insert(k.as_str(), v);
            }
            let mut out = String::from("{");
            for (idx, (k, v)) in sorted.into_iter().enumerate() {
                if idx > 0 {
                    out.push(',');
                }
                let key_json = serde_json::to_string(k).unwrap_or_else(|_| "\"\"".to_string());
                out.push_str(&key_json);
                out.push(':');
                out.push_str(&canonical_json_string(v));
            }
            out.push('}');
            out
        }
        Value::Array(items) => {
            let mut out = String::from("[");
            for (idx, item) in items.iter().enumerate() {
                if idx > 0 {
                    out.push(',');
                }
                out.push_str(&canonical_json_string(item));
            }
            out.push(']');
            out
        }
        _ => serde_json::to_string(val).unwrap_or_else(|_| "null".to_string()),
    }
}

pub fn compute_bot_run_event_sha256(
    prev_sha256: &str,
    seq: i64,
    event_type: &str,
    payload_json: &str,
    at: i64,
) -> String {
    let canonical = serde_json::to_string(&json!([prev_sha256, seq, event_type, payload_json, at]))
        .unwrap_or_default();
    sha256_lower_hex(canonical.as_bytes())
}

fn check_secret_verdict(verdict: SecretVerdict) -> Result<(), DbError> {
    match verdict {
        SecretVerdict::Clean => Ok(()),
        SecretVerdict::Sensitive { reason } => Err(DbError::InvalidInput {
            code: "secret_detected",
            message: format!("Persistence rejected: {reason}"),
        }),
        SecretVerdict::Indeterminate { reason } => Err(DbError::InvalidInput {
            code: "secret_inspection_indeterminate",
            message: format!("Persistence inspection indeterminate: {reason}"),
        }),
    }
}

pub(crate) fn inspect_text_clean(text: &str) -> Result<(), DbError> {
    check_secret_verdict(inspect_text_for_persistence(text))
}

fn inspect_opt_text_clean(opt: Option<&str>) -> Result<(), DbError> {
    if let Some(s) = opt {
        inspect_text_clean(s)?;
    }
    Ok(())
}

fn inspect_json_str_clean(raw: &str) -> Result<(), DbError> {
    check_secret_verdict(inspect_json_for_persistence(raw))
}

fn inspect_json_value_clean(val: &Value) -> Result<(), DbError> {
    let raw = serde_json::to_string(val)?;
    inspect_json_str_clean(&raw)
}

fn is_canonical_bot_event_type(event_type: &str) -> bool {
    event_type.starts_with("bot.") || event_type.starts_with("deliverable.")
}

pub fn append_bot_run_event_on_conn(
    tx: &Connection,
    run_id: &str,
    event_type: &str,
    payload: &Value,
    at_override: Option<i64>,
) -> Result<(i64, String), DbError> {
    let clean_type = event_type.trim();
    if !is_canonical_bot_event_type(clean_type) {
        return Err(DbError::InvalidInput {
            code: "invalid_bot_event_type",
            message: format!(
                "Bot run event type must use bot.* or deliverable.* namespace: {clean_type}"
            ),
        });
    }
    let payload_str = serde_json::to_string(payload)?;
    if payload_str.len() > MAX_BOT_RUN_EVENT_PAYLOAD_BYTES {
        return Err(DbError::InvalidInput {
            code: "event_payload_too_large",
            message: format!("Event payload exceeds {MAX_BOT_RUN_EVENT_PAYLOAD_BYTES} bytes"),
        });
    }
    inspect_json_str_clean(&payload_str)?;
    let head: Option<(i64, String)> = tx
        .query_row(
            "SELECT seq, sha256 FROM bot_run_events WHERE run_id = ?1 ORDER BY seq DESC LIMIT 1",
            [run_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    let (seq, prev_sha256) = match head {
        Some((s, h)) => (s + 1, h),
        None => (1, GENESIS_EVENT_SHA256.to_string()),
    };
    let at = at_override.unwrap_or_else(now_millis);
    if at < 0 {
        return Err(DbError::InvalidInput {
            code: "invalid_event_timestamp",
            message: "Event timestamp must be non-negative".to_string(),
        });
    }
    let sha256 = compute_bot_run_event_sha256(&prev_sha256, seq, clean_type, &payload_str, at);
    tx.execute(
        "INSERT INTO bot_run_events (run_id, seq, type, payload_json, prev_sha256, sha256, at) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        params![
            run_id,
            seq,
            clean_type,
            payload_str,
            prev_sha256,
            sha256,
            at
        ],
    )?;
    tx.execute(
        "UPDATE bot_runs SET last_event_seq = ?2, last_event_sha256 = ?3, updated_at = ?4 WHERE run_id = ?1",
        params![run_id, seq, sha256, at],
    )?;
    Ok((seq, sha256))
}

struct ScheduleUpdatedEvent<'a> {
    action: &'a str,
    bot_id: Option<&'a str>,
    routine_id: Option<&'a str>,
    run_id: Option<&'a str>,
    paused: Option<bool>,
    estop: Option<bool>,
}

fn append_schedule_updated_on_conn(
    tx: &Connection,
    ev: &ScheduleUpdatedEvent<'_>,
) -> Result<i64, DbError> {
    append_event_on_conn(
        tx,
        None,
        "schedule.updated",
        &json!({
            "action": ev.action,
            "botId": ev.bot_id,
            "routineId": ev.routine_id,
            "runId": ev.run_id,
            "paused": ev.paused,
            "estop": ev.estop,
        }),
    )
}

pub(crate) fn estop_epoch_on_conn(conn: &Connection) -> Result<i64, DbError> {
    let raw: Option<String> = conn
        .query_row(
            "SELECT value FROM desk_flags WHERE key = 'estop_epoch' LIMIT 1",
            [],
            |r| r.get(0),
        )
        .optional()?;
    Ok(raw
        .as_deref()
        .and_then(|s| s.trim().parse::<i64>().ok())
        .unwrap_or(0))
}

pub fn is_estop_on_conn(conn: &Connection) -> Result<bool, DbError> {
    let val: Option<String> = conn
        .query_row(
            "SELECT value FROM desk_flags WHERE key = 'estop' LIMIT 1",
            [],
            |r| r.get(0),
        )
        .optional()?;
    Ok(matches!(
        val.as_deref(),
        Some("1") | Some("true") | Some("on")
    ))
}

fn ensure_not_estopped_on_conn(conn: &Connection) -> Result<(), DbError> {
    deny_when_estopped(is_estop_on_conn(conn)?)
}

fn ensure_estop_epoch_unchanged_on_conn(
    conn: &Connection,
    expected_estop_epoch: i64,
) -> Result<(), DbError> {
    ensure_not_estopped_on_conn(conn)?;
    deny_when_estopped(estop_epoch_on_conn(conn)? != expected_estop_epoch)
}

fn deny_when_estopped(estop: bool) -> Result<(), DbError> {
    if let Some(reason) = af_protocol::policy::stop_decision(&af_protocol::policy::StopInput {
        host_mode: af_protocol::HostMode::Normal,
        estop,
        scope_paused: false,
        project_paused: false,
    }) {
        return Err(DbError::Forbidden {
            code: reason.as_str(),
            message: "Desk emergency stop is active".to_string(),
        });
    }
    Ok(())
}

pub struct ConsumeBotApprovalInput<'a> {
    pub bot_id: &'a str,
    pub approval_id: &'a str,
    pub decision: &'a str,
    pub run_id: Option<&'a str>,
    pub step_id: Option<&'a str>,
    pub expected_payload_sha256: Option<&'a str>,
    pub expected_policy_epoch: Option<i64>,
    pub channel: Option<&'a str>,
    pub actor: &'a str,
}

pub struct CreateBotApprovalBoundInput<'a> {
    pub bot_id: &'a str,
    pub run_id: &'a str,
    pub action_id: &'a str,
    pub action_class: &'a str,
    pub reversible: bool,
    pub tainted: bool,
    pub payload_sha256: &'a str,
    pub ttl_sec: u64,
    pub channel: Option<&'a str>,
}

pub struct AppendMemoryNoteInput<'a> {
    pub bot_id: &'a str,
    pub note_id: &'a str,
    pub title: &'a str,
    pub body: &'a str,
    pub pinned: bool,
    pub priority: i64,
    pub expires_at: Option<i64>,
    pub scope_ref: Option<&'a str>,
}

pub struct ProposeMemoryNoteInput<'a> {
    pub bot_id: &'a str,
    pub note_id: Option<&'a str>,
    pub source_run_id: &'a str,
    pub title: &'a str,
    pub body: &'a str,
    pub source_taint: i64,
    pub source_ref: Option<&'a str>,
    pub scope_ref: Option<&'a str>,
}

pub struct UpdateMemoryNoteInput<'a> {
    pub bot_id: &'a str,
    pub note_id: &'a str,
    pub expected_rev: i64,
    pub title: &'a str,
    pub body: &'a str,
    pub pinned: bool,
    pub priority: i64,
    pub expires_at: Option<i64>,
    pub scope_ref: Option<&'a str>,
}

pub struct ApproveMemoryProposalInput<'a> {
    pub bot_id: &'a str,
    pub note_id: &'a str,
    pub expected_rev: i64,
    pub expected_body_sha256: &'a str,
    pub edited_title: Option<&'a str>,
    pub edited_body: Option<&'a str>,
    pub pinned: bool,
    pub priority: i64,
    pub scope_ref: Option<&'a str>,
}

pub struct RecordToolIntentInput<'a> {
    pub call_id: Option<&'a str>,
    pub bot_id: &'a str,
    pub turn_key: &'a str,
    pub slot: i64,
    pub step_id: Option<&'a str>,
    pub tool_name: &'a str,
    pub action_class: ActionClass,
    pub route: ToolRoute,
    pub schema_sha256: &'a str,
    pub payload_sha256: &'a str,
    pub policy_epoch: i64,
    pub binding_generation: i64,
}

pub struct RecordToolReceiptInput<'a> {
    pub call_id: Option<&'a str>,
    pub bot_id: &'a str,
    pub turn_key: Option<&'a str>,
    pub slot: Option<i64>,
    pub expected_payload_sha256: Option<&'a str>,
    pub outcome: &'a str,
    pub result_sha256: &'a str,
    pub result_ref: Option<&'a str>,
    pub external_effect_ref: Option<&'a str>,
}

pub struct ProposeBotToolInput<'a> {
    pub bot_id: &'a str,
    pub run_id: Option<&'a str>,
    pub step_id: Option<&'a str>,
    pub turn_key: &'a str,
    pub slot: i64,
    pub tool_name: &'a str,
    pub caller_action_class: Option<&'a str>,
    pub caller_reversible: Option<bool>,
    pub route: ToolRoute,
    pub target: ActionTarget,
    pub args: &'a Value,
    pub schema_sha256: Option<&'a str>,
    pub tool_manifest_sha256: Option<&'a str>,
    pub credential_id: Option<&'a str>,
    pub amount: Option<ActionAmount>,
    pub tainted: bool,
    pub in_room_handoff: Option<bool>,
    pub registered_tools: &'a [RegisteredTool],
    pub known_recipients: &'a [String],
    pub scoped_write_external_targets: &'a [String],
    pub allowed_repos: &'a [String],
    pub credential_grants: &'a [CredentialGrant],
    pub chain_authority_ceiling: Option<AutonomyLevel>,
    pub channel: Option<&'a str>,
    pub skill_binding: Option<&'a SkillReleaseBinding>,
}

pub struct HostChatTurnInput<'a> {
    pub bot_id: &'a str,
    pub conversation_id: &'a str,
    pub client_message_id: Option<&'a str>,
    pub title: Option<&'a str>,
    pub user_content: &'a str,
    pub assistant_content: &'a str,
    pub tool_events: &'a [Value],
}

pub struct PinBotSkillInput<'a> {
    pub bot_id: &'a str,
    pub skill_id: &'a str,
    pub git_commit: &'a str,
    pub tree_sha256: &'a str,
    pub name: &'a str,
    pub description: &'a str,
    pub triggers: &'a [String],
    pub allowed_tools: &'a [String],
    pub version: Option<&'a str>,
    pub manifest: &'a Value,
    pub instructions_bytes: i64,
    pub origin: &'a str,
}

fn validate_tool_args_against_schema(
    tool_name: &str,
    args: &Value,
    explicit_schema: Option<&Value>,
) -> Result<(), DbError> {
    if let Some(schema) = explicit_schema {
        return validate_args(args, schema).map_err(|err| DbError::InvalidInput {
            code: "invalid_args",
            message: err.to_string(),
        });
    }
    if let Some(schema) = builtin_tool_input_schema(tool_name) {
        return validate_args(args, &schema).map_err(|err| DbError::InvalidInput {
            code: "invalid_args",
            message: err.to_string(),
        });
    }
    if !args.is_object() {
        return Err(DbError::InvalidInput {
            code: "invalid_args",
            message: "$: expected type object".to_string(),
        });
    }
    Ok(())
}

fn is_side_effect_action_class(cls: ActionClass) -> bool {
    matches!(
        cls,
        ActionClass::WriteScoped
            | ActionClass::WriteExternal
            | ActionClass::Send
            | ActionClass::Financial
            | ActionClass::Destructive
            | ActionClass::BotContact
            | ActionClass::CredentialFill
            | ActionClass::AfDelegate
    )
}

fn validate_memory_id(raw: &str, field: &str) -> Result<String, DbError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || raw.bytes().any(|b| b < 0x20 || b == 0x7f) {
        return Err(DbError::InvalidInput {
            code: "invalid_memory_id",
            message: format!("Invalid {field}"),
        });
    }
    inspect_text_clean(raw)?;
    Ok(raw.to_string())
}

pub(crate) fn validate_memory_title(title: &str) -> Result<String, DbError> {
    if title.trim().is_empty() || title.bytes().any(|b| b < 0x20 || b == 0x7f) {
        return Err(DbError::InvalidInput {
            code: "invalid_memory_title",
            message: "Memory title must be non-empty without control characters".to_string(),
        });
    }
    if title.chars().count() > MEMORY_TITLE_MAX_CHARS {
        return Err(DbError::InvalidInput {
            code: "title_too_long",
            message: format!("Memory title exceeds {MEMORY_TITLE_MAX_CHARS} characters"),
        });
    }
    inspect_text_clean(title)?;
    Ok(title.to_string())
}

pub(crate) fn validate_memory_body(body: &str) -> Result<String, DbError> {
    if body.trim().is_empty() || body.contains('\0') {
        return Err(DbError::InvalidInput {
            code: "invalid_memory_body",
            message: "Memory body must be non-empty without NUL bytes".to_string(),
        });
    }
    if body.len() > MEMORY_BODY_MAX_BYTES {
        return Err(DbError::InvalidInput {
            code: "body_too_large",
            message: format!("Memory body exceeds {MEMORY_BODY_MAX_BYTES} UTF-8 bytes"),
        });
    }
    inspect_text_clean(body)?;
    Ok(body.to_string())
}

pub(crate) fn validate_opt_memory_ref(
    val: Option<&str>,
    field: &str,
) -> Result<Option<String>, DbError> {
    let Some(s) = val else {
        return Ok(None);
    };
    if s.trim().is_empty() || s.contains('\0') {
        return Err(DbError::InvalidInput {
            code: "invalid_memory_ref",
            message: format!("{field} must be non-empty without NUL bytes"),
        });
    }
    inspect_text_clean(s)?;
    Ok(Some(s.to_string()))
}

pub(crate) fn bump_memory_generation_on_conn(
    tx: &Connection,
    bot_id: &str,
    now: i64,
) -> Result<i64, DbError> {
    tx.execute(
        "UPDATE bots \
         SET memory_generation = MAX( \
             memory_generation, \
             COALESCE((SELECT min_generation FROM bot_memory_generation_floors WHERE bot_id = ?1), 0) \
         ) + 1, \
         updated_at = ?2 \
         WHERE bot_id = ?1",
        params![bot_id, now],
    )?;
    let next_gen: i64 = tx.query_row(
        "SELECT memory_generation FROM bots WHERE bot_id = ?1 LIMIT 1",
        [bot_id],
        |r| r.get(0),
    )?;
    tx.execute(
        "INSERT INTO bot_memory_generation_floors (bot_id, min_generation, updated_at) \
         VALUES (?1, ?2, ?3) \
         ON CONFLICT(bot_id) DO UPDATE SET \
         min_generation = MAX(bot_memory_generation_floors.min_generation, excluded.min_generation), \
         updated_at = MAX(bot_memory_generation_floors.updated_at, excluded.updated_at)",
        params![bot_id, next_gen, now],
    )?;
    Ok(next_gen)
}

pub(crate) fn is_bot_conversation_unavailable_on_conn(
    conn: &Connection,
    canonical_bot_id: &str,
    conversation_id: &str,
    has_history_purge: bool,
    has_bot_conversations: bool,
) -> Result<bool, DbError> {
    if has_history_purge {
        let purged: bool = conn.query_row(
            "SELECT EXISTS(
                 SELECT 1 FROM history_purge
                 WHERE kind = 'bot_conversation' AND owner_id = ?1
             )",
            [conversation_id],
            |r| r.get(0),
        )?;
        if purged {
            return Ok(true);
        }
    }
    if has_bot_conversations {
        let sql = if has_history_purge {
            "SELECT EXISTS(
                 SELECT 1 FROM bot_conversations
                 WHERE conversation_id = ?1
                   AND (archived_at IS NOT NULL OR bot_id != ?2)
             )"
        } else {
            "SELECT EXISTS(
                 SELECT 1 FROM bot_conversations
                 WHERE conversation_id = ?1 AND bot_id != ?2
             )"
        };
        let blocked: bool =
            conn.query_row(sql, params![conversation_id, canonical_bot_id], |r| {
                r.get(0)
            })?;
        if blocked {
            return Ok(true);
        }
    }
    Ok(false)
}

pub(crate) fn resolve_default_bot_conversation_id_on_conn(
    conn: &Connection,
    canonical_bot_id: &str,
) -> Result<String, DbError> {
    let base = format!("conv-{canonical_bot_id}");
    let has_history_purge = crate::write_sessions::table_exists_on_conn(conn, "history_purge")?;
    let has_bot_conversations =
        crate::write_sessions::table_exists_on_conn(conn, "bot_conversations")?;
    if !is_bot_conversation_unavailable_on_conn(
        conn,
        canonical_bot_id,
        &base,
        has_history_purge,
        has_bot_conversations,
    )? {
        return Ok(base);
    }

    let prefix = format!("{base}-");
    let prefix_hi = format!("{base}.");
    let mut unavailable = std::collections::HashSet::<String>::new();
    if has_history_purge {
        let mut stmt = conn.prepare(
            "SELECT owner_id FROM history_purge
             WHERE kind = 'bot_conversation' AND owner_id >= ?1 AND owner_id < ?2",
        )?;
        let rows = stmt
            .query_map(params![&prefix, &prefix_hi], |r| r.get::<_, String>(0))?
            .collect::<Result<Vec<_>, _>>()?;
        unavailable.extend(rows);
    }
    if has_bot_conversations {
        let sql = if has_history_purge {
            "SELECT conversation_id FROM bot_conversations
             WHERE conversation_id >= ?1 AND conversation_id < ?2
               AND (archived_at IS NOT NULL OR bot_id != ?3)"
        } else {
            "SELECT conversation_id FROM bot_conversations
             WHERE conversation_id >= ?1 AND conversation_id < ?2 AND bot_id != ?3"
        };
        let mut stmt = conn.prepare(sql)?;
        let rows = stmt
            .query_map(params![&prefix, &prefix_hi, canonical_bot_id], |r| {
                r.get::<_, String>(0)
            })?
            .collect::<Result<Vec<_>, _>>()?;
        unavailable.extend(rows);
    }

    let mut generation: u64 = 2;
    loop {
        let candidate = format!("{prefix}{generation}");
        if !unavailable.contains(&candidate) {
            return Ok(candidate);
        }
        generation = generation.saturating_add(1);
    }
}

pub(crate) fn upsert_bot_conversation_with_floor_on_conn(
    tx: &Connection,
    conversation_id: &str,
    bot_id: &str,
    title: Option<&str>,
    now: i64,
    enforce_bot_match: bool,
) -> Result<usize, DbError> {
    let existing_floor: Option<i64> = tx
        .query_row(
            "SELECT min_resume_epoch FROM bot_conversation_resume_floors \
             WHERE conversation_id = ?1 LIMIT 1",
            [conversation_id],
            |r| r.get(0),
        )
        .optional()?;
    let initial_epoch = existing_floor.map(|e| e + 1).unwrap_or(0);
    let sql = if enforce_bot_match {
        "INSERT INTO bot_conversations (conversation_id, bot_id, title, resume_epoch, created_at, updated_at) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?5) \
         ON CONFLICT(conversation_id) DO UPDATE SET updated_at = excluded.updated_at \
         WHERE bot_conversations.bot_id = excluded.bot_id"
    } else {
        "INSERT INTO bot_conversations (conversation_id, bot_id, title, resume_epoch, created_at, updated_at) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?5) \
         ON CONFLICT(conversation_id) DO UPDATE SET updated_at = excluded.updated_at"
    };
    let changed = tx.execute(
        sql,
        params![conversation_id, bot_id, title, initial_epoch, now],
    )?;
    if changed > 0 {
        let current_epoch: i64 = tx.query_row(
            "SELECT resume_epoch FROM bot_conversations WHERE conversation_id = ?1 LIMIT 1",
            [conversation_id],
            |r| r.get(0),
        )?;
        tx.execute(
            "INSERT INTO bot_conversation_resume_floors (conversation_id, min_resume_epoch, updated_at) \
             VALUES (?1, ?2, ?3) \
             ON CONFLICT(conversation_id) DO UPDATE SET \
             min_resume_epoch = MAX(bot_conversation_resume_floors.min_resume_epoch, excluded.min_resume_epoch), \
             updated_at = MAX(bot_conversation_resume_floors.updated_at, excluded.updated_at)",
            params![conversation_id, current_epoch, now],
        )?;
    }
    Ok(changed)
}

fn row_to_memory_note_json(r: &rusqlite::Row<'_>) -> rusqlite::Result<Value> {
    Ok(json!({
        "botId": r.get::<_, String>(0)?,
        "noteId": r.get::<_, String>(1)?,
        "rev": r.get::<_, i64>(2)?,
        "title": r.get::<_, String>(3)?,
        "body": r.get::<_, String>(4)?,
        "bodySha256": r.get::<_, String>(5)?,
        "provenance": r.get::<_, String>(6)?,
        "status": r.get::<_, String>(7)?,
        "sourceRunId": r.get::<_, Option<String>>(8)?,
        "sourceTaint": r.get::<_, i64>(9)?,
        "sourceRef": r.get::<_, Option<String>>(10)?,
        "scopeRef": r.get::<_, Option<String>>(11)?,
        "pinned": r.get::<_, i64>(12)? != 0,
        "priority": r.get::<_, i64>(13)?,
        "expiresAt": r.get::<_, Option<i64>>(14)?,
        "createdAt": r.get::<_, i64>(15)?,
        "updatedAt": r.get::<_, i64>(16)?,
        "expiryNoticeEmitted": r.get::<_, i64>(17)? != 0
    }))
}

fn fetch_memory_note_on_conn(
    conn: &Connection,
    bot_id: &str,
    note_id: &str,
) -> Result<Option<Value>, DbError> {
    Ok(conn
        .query_row(
            "SELECT bot_id, note_id, rev, title, body, body_sha256, provenance, status, \
             source_run_id, source_taint, source_ref, scope_ref, pinned, priority, expires_at, \
             created_at, updated_at, expiry_notice_emitted \
             FROM p4_bot_memory_notes WHERE bot_id = ?1 AND note_id = ?2 LIMIT 1",
            params![bot_id, note_id],
            row_to_memory_note_json,
        )
        .optional()?)
}

fn insert_tool_intent_on_conn(
    tx: &Connection,
    spec: &RecordToolIntentInput<'_>,
    now: i64,
) -> Result<String, DbError> {
    if spec.slot < 0 {
        return Err(DbError::InvalidInput {
            code: "invalid_tool_slot",
            message: "slot must be >= 0".to_string(),
        });
    }
    if spec.turn_key.trim().is_empty() || spec.tool_name.trim().is_empty() {
        return Err(DbError::InvalidInput {
            code: "invalid_tool_intent",
            message: "turnKey and toolName must be non-empty".to_string(),
        });
    }
    if !valid_hex(spec.schema_sha256, 64) || !valid_hex(spec.payload_sha256, 64) {
        return Err(DbError::InvalidInput {
            code: "invalid_tool_sha256",
            message: "schemaSha256 and payloadSha256 must be 64 lowercase hex characters"
                .to_string(),
        });
    }
    if spec.policy_epoch < 1 || spec.binding_generation < 1 {
        return Err(DbError::InvalidInput {
            code: "invalid_tool_generation",
            message: "policyEpoch and bindingGeneration must be >= 1".to_string(),
        });
    }
    if is_side_effect_action_class(spec.action_class) && spec.step_id.is_none() {
        return Err(DbError::InvalidInput {
            code: "side_effect_step_required",
            message: "Side-effect tool intent requires stepId".to_string(),
        });
    }
    struct ExistingIntent {
        call_id: String,
        tool_name: String,
        action_class: String,
        route: String,
        schema_sha256: String,
        payload_sha256: String,
        step_id: Option<String>,
    }
    let existing: Option<ExistingIntent> = tx
        .query_row(
            "SELECT call_id, tool_name, action_class, route, schema_sha256, payload_sha256, step_id \
             FROM bot_tool_intents WHERE bot_id = ?1 AND turn_key = ?2 AND slot = ?3 LIMIT 1",
            params![spec.bot_id, spec.turn_key, spec.slot],
            |r| {
                Ok(ExistingIntent {
                    call_id: r.get(0)?,
                    tool_name: r.get(1)?,
                    action_class: r.get(2)?,
                    route: r.get(3)?,
                    schema_sha256: r.get(4)?,
                    payload_sha256: r.get(5)?,
                    step_id: r.get(6)?,
                })
            },
        )
        .optional()?;
    if let Some(ex) = existing {
        if ex.tool_name == spec.tool_name
            && ex.action_class == spec.action_class.as_str()
            && ex.route == spec.route.as_str()
            && ex.schema_sha256 == spec.schema_sha256
            && ex.payload_sha256 == spec.payload_sha256
            && ex.step_id.as_deref() == spec.step_id
            && spec.call_id.is_none_or(|cid| cid == ex.call_id.as_str())
        {
            return Ok(ex.call_id);
        }
        return Err(DbError::Conflict {
            code: "tool_intent_conflict",
            message: format!(
                "Conflicting tool intent for ({}, {}, {})",
                spec.bot_id, spec.turn_key, spec.slot
            ),
        });
    }
    let call_id = spec
        .call_id
        .filter(|s| !s.trim().is_empty())
        .map(ToString::to_string)
        .unwrap_or_else(new_uuid);
    if let Some(dup_payload) = tx
        .query_row(
            "SELECT payload_sha256 FROM bot_tool_intents WHERE call_id = ?1 LIMIT 1",
            [&call_id],
            |r| r.get::<_, String>(0),
        )
        .optional()?
    {
        if dup_payload == spec.payload_sha256 {
            return Ok(call_id);
        }
        return Err(DbError::Conflict {
            code: "tool_intent_conflict",
            message: format!("Conflicting payload for callId {call_id}"),
        });
    }
    tx.execute(
        "INSERT INTO bot_tool_intents \
         (call_id, bot_id, turn_key, slot, step_id, tool_name, action_class, route, \
          schema_sha256, payload_sha256, policy_epoch, binding_generation, created_at) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
        params![
            call_id,
            spec.bot_id,
            spec.turn_key,
            spec.slot,
            spec.step_id,
            spec.tool_name,
            spec.action_class.as_str(),
            spec.route.as_str(),
            spec.schema_sha256,
            spec.payload_sha256,
            spec.policy_epoch,
            spec.binding_generation,
            now
        ],
    )?;
    Ok(call_id)
}

fn builtin_host_registered_tools() -> Vec<RegisteredTool> {
    vec![
        RegisteredTool {
            tool: "list_bots".to_string(),
            class: ActionClass::ReadLocal,
            reversible: true,
            route: Some(ToolRoute::Host),
            schema_sha256: None,
            connector_id: None,
            guard_key: None,
        },
        RegisteredTool {
            tool: "list_registered_projects".to_string(),
            class: ActionClass::ReadLocal,
            reversible: true,
            route: Some(ToolRoute::Host),
            schema_sha256: None,
            connector_id: None,
            guard_key: None,
        },
        RegisteredTool {
            tool: "inspect_project_status".to_string(),
            class: ActionClass::ReadLocal,
            reversible: true,
            route: Some(ToolRoute::Host),
            schema_sha256: None,
            connector_id: None,
            guard_key: None,
        },
        RegisteredTool {
            tool: "read_project_file".to_string(),
            class: ActionClass::ReadLocal,
            reversible: true,
            route: Some(ToolRoute::Host),
            schema_sha256: None,
            connector_id: None,
            guard_key: None,
        },
        RegisteredTool {
            tool: "dispatch_bot".to_string(),
            class: ActionClass::BotContact,
            reversible: false,
            route: Some(ToolRoute::Host),
            schema_sha256: None,
            connector_id: None,
            guard_key: None,
        },
        RegisteredTool {
            tool: "af_delegate".to_string(),
            class: ActionClass::AfDelegate,
            reversible: false,
            route: Some(ToolRoute::AfDelegate),
            schema_sha256: None,
            connector_id: None,
            guard_key: None,
        },
    ]
}

fn load_policy_snapshot_on_conn(
    conn: &Connection,
    bot_id: &str,
    input: &ProposeBotToolInput<'_>,
) -> Result<(PolicySnapshot, i64, i64), DbError> {
    let bot_row: Option<(String, i64, i64, i64)> = conn
        .query_row(
            "SELECT state, autonomy_level, policy_epoch, binding_generation \
             FROM bots WHERE bot_id = ?1 LIMIT 1",
            [bot_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .optional()?;
    let Some((state_str, autonomy_raw, policy_epoch, binding_generation)) = bot_row else {
        return Err(DbError::NotFound {
            code: "bot_not_found",
            message: format!("Bot {bot_id} not found"),
        });
    };
    let bot_state = match state_str.as_str() {
        "active" => BotState::Active,
        "paused" => BotState::Paused,
        "estopped" => BotState::Estopped,
        _ => BotState::Archived,
    };
    let autonomy_level =
        AutonomyLevel::from_u8(autonomy_raw.clamp(0, 3) as u8).unwrap_or(AutonomyLevel::L0);
    let estop = is_estop_on_conn(conn)?;

    let mut capabilities = Vec::new();
    {
        let mut stmt =
            conn.prepare("SELECT capability, scope_json FROM bot_capabilities WHERE bot_id = ?1")?;
        let rows = stmt.query_map([bot_id], |r| {
            Ok(BotCapability {
                bot_id: bot_id.to_string(),
                capability: r.get(0)?,
                scope_json: r.get(1)?,
            })
        })?;
        for r in rows {
            capabilities.push(r?);
        }
    }

    let mut connections = Vec::new();
    {
        let mut stmt = conn.prepare(
            "SELECT connector_id, tool_manifest_sha256, verified_read_only, vault_ref \
             FROM bot_connections WHERE bot_id = ?1",
        )?;
        let rows = stmt.query_map([bot_id], |r| {
            Ok(BotConnection {
                bot_id: bot_id.to_string(),
                connector_id: r.get(0)?,
                tool_manifest_sha256: r.get(1)?,
                verified_read_only: r.get::<_, i64>(2)? != 0,
                vault_ref: r.get(3)?,
            })
        })?;
        for r in rows {
            connections.push(r?);
        }
    }

    let mut guards = Vec::new();
    {
        let mut stmt = conn.prepare(
            "SELECT guard, mode, daily_cap, per_action_cap_minor, tz \
             FROM bot_guards WHERE bot_id = ?1",
        )?;
        let rows = stmt.query_map([bot_id], |r| {
            let mode_str: String = r.get(1)?;
            let mode = match mode_str.as_str() {
                "daily_allowance" => GuardMode::DailyAllowance,
                "deny" => GuardMode::Deny,
                _ => GuardMode::AskEveryTime,
            };
            let daily_cap = r
                .get::<_, Option<i64>>(2)?
                .and_then(|v| u64::try_from(v).ok());
            let per_action_cap_minor = r
                .get::<_, Option<i64>>(3)?
                .and_then(|v| u64::try_from(v).ok());
            Ok(BotGuard {
                bot_id: bot_id.to_string(),
                guard: r.get(0)?,
                mode,
                daily_cap,
                per_action_cap_minor,
                tz: r.get(4)?,
            })
        })?;
        for r in rows {
            guards.push(r?);
        }
    }

    let mut guard_remaining_by_key = BTreeMap::new();
    let day_key = chrono::Utc::now().format("%Y-%m-%d").to_string();
    for g in &guards {
        if g.mode != GuardMode::DailyAllowance {
            continue;
        }
        let Some(cap) = g.daily_cap else {
            continue;
        };
        let used: i64 = conn
            .query_row(
                "SELECT used FROM bot_guard_ledger WHERE bot_id = ?1 AND guard = ?2 AND day_key = ?3 LIMIT 1",
                params![bot_id, g.guard, day_key],
                |r| r.get(0),
            )
            .optional()?
            .unwrap_or(0);
        let remaining = cap.saturating_sub(used.max(0) as u64);
        guard_remaining_by_key.insert(g.guard.clone(), remaining);
    }

    let mut registered_map: BTreeMap<String, RegisteredTool> = BTreeMap::new();
    for t in builtin_host_registered_tools() {
        registered_map.insert(t.tool.clone(), t);
    }
    for t in input.registered_tools {
        registered_map.insert(t.tool.clone(), t.clone());
    }
    if let Some(reserved) = lookup_reserved_host_tool(input.tool_name) {
        registered_map.insert(
            reserved.tool.to_string(),
            RegisteredTool {
                tool: reserved.tool.to_string(),
                class: reserved.class,
                reversible: reserved.reversible,
                route: Some(ToolRoute::Host),
                schema_sha256: None,
                connector_id: None,
                guard_key: None,
            },
        );
    }

    let snapshot = PolicySnapshot {
        bot_id: bot_id.to_string(),
        bot_state,
        autonomy_level,
        policy_epoch: policy_epoch as u64,
        binding_generation: Some(binding_generation as u64),
        estop,
        chain_authority_ceiling: input.chain_authority_ceiling.unwrap_or(autonomy_level),
        capabilities,
        connections,
        guards,
        guard_remaining_by_key,
        known_recipients: input.known_recipients.to_vec(),
        scoped_write_external_targets: input.scoped_write_external_targets.to_vec(),
        allowed_repos: input.allowed_repos.to_vec(),
        credential_grants: input.credential_grants.to_vec(),
        registered_tools: registered_map.into_values().collect(),
    };
    Ok((snapshot, policy_epoch, binding_generation))
}

const BOOT_RECONCILE_FAILURE_CONTENT: &str = "실행 실패 · 서버 재시작으로 중단됨";

pub fn reconcile_open_bot_messages_on_conn(conn: &Connection) -> Result<usize, DbError> {
    let changed = conn.execute(
        "UPDATE bot_chat_messages
         SET content = CASE phase WHEN 'pending' THEN ?1 ELSE content END,
             phase = 'failed',
             reason_code = 'orphaned_on_boot',
             content_revision = content_revision + 1
         WHERE role = 'assistant'
           AND phase NOT IN ('done', 'failed')",
        [BOOT_RECONCILE_FAILURE_CONTENT],
    )?;
    Ok(changed)
}

struct UpdatedBotMessageMeta {
    bot_id: String,
    conversation_id: String,
    content_revision: i64,
    saved_phase: BotMessagePhase,
    status_code: Option<String>,
    reason_code: Option<String>,
}

fn update_bot_chat_message_on_conn(
    conn: &Connection,
    message_id: &str,
    content: &str,
    phase: BotMessagePhase,
    reason_code: Option<&str>,
    tool_events_json: Option<&str>,
) -> Result<UpdatedBotMessageMeta, DbError> {
    check_secret_verdict(inspect_chat_markdown_for_persistence(content))?;
    let conv_id: String = conn
        .query_row(
            "SELECT conversation_id FROM bot_chat_messages WHERE message_id = ?1 AND role = 'assistant'",
            [message_id],
            |r| r.get(0),
        )
        .optional()?
        .ok_or_else(|| DbError::NotFound {
            code: "bot_chat_message_not_found",
            message: "Assistant message not found".to_string(),
        })?;
    let purging: bool = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM history_purge WHERE kind = 'bot_conversation' AND owner_id = ?1)",
        [&conv_id],
        |r| r.get(0),
    )?;
    if purging {
        return Err(DbError::NotFound {
            code: "conversation_not_found",
            message: "Conversation is queued for purge".to_string(),
        });
    }
    let spilled_tools_json = match tool_events_json {
        Some(raw_tools) => {
            let final_json = if let Ok(mut parsed) = serde_json::from_str::<Vec<Value>>(raw_tools) {
                if crate::history_paging::spill_oversized_tool_events_on_conn(
                    conn,
                    "bot_chat_message",
                    message_id,
                    &mut parsed,
                )? {
                    serde_json::to_string(&parsed)?
                } else {
                    raw_tools.to_string()
                }
            } else {
                raw_tools.to_string()
            };
            inspect_json_str_clean(&final_json)?;
            Some(final_json)
        }
        None => None,
    };
    let target_rank = i64::from(phase.rank());
    let updated: Option<UpdatedBotMessageMeta> = conn
        .query_row(
            "UPDATE bot_chat_messages
             SET content = ?2,
                 tool_events_json = COALESCE(?3, tool_events_json),
                 phase = ?4,
                 reason_code = COALESCE(?5, reason_code),
                 content_revision = content_revision + 1
             WHERE message_id = ?1
               AND role = 'assistant'
               AND phase NOT IN ('done', 'failed')
               AND (CASE phase WHEN 'pending' THEN 0 WHEN 'pass1' THEN 1 ELSE 2 END) <= ?6
             RETURNING bot_id, conversation_id, content_revision, phase, status_code, reason_code",
            params![
                message_id,
                content,
                spilled_tools_json.as_deref(),
                phase.as_str(),
                reason_code,
                target_rank
            ],
            |row| {
                let saved_phase_raw: String = row.get(3)?;
                Ok(UpdatedBotMessageMeta {
                    bot_id: row.get(0)?,
                    conversation_id: row.get(1)?,
                    content_revision: row.get(2)?,
                    saved_phase: BotMessagePhase::parse(&saved_phase_raw).unwrap_or(phase),
                    status_code: row.get(4)?,
                    reason_code: row.get(5)?,
                })
            },
        )
        .optional()?;
    let Some(meta) = updated else {
        return Err(DbError::Conflict {
            code: "bot_message_phase_conflict",
            message: format!(
                "Cannot transition bot message {message_id} to phase {}",
                phase.as_str()
            ),
        });
    };
    Ok(meta)
}

fn invalid_subagent_config(message: impl Into<String>) -> DbError {
    DbError::InvalidInput {
        code: "invalid_subagent_config",
        message: message.into(),
    }
}

fn parse_optional_clean_field(
    obj: &serde_json::Map<String, Value>,
    key: &str,
    max_chars: usize,
    allow_newlines: bool,
) -> Result<Option<String>, DbError> {
    let Some(raw) = obj.get(key) else {
        return Ok(None);
    };
    match raw {
        Value::Null => Ok(None),
        Value::String(s) => {
            let trimmed = s.trim();
            if trimmed.is_empty() {
                return Ok(None);
            }
            if trimmed.contains('\0')
                || (!allow_newlines && trimmed.bytes().any(|b| b < 0x20 || b == 0x7f))
            {
                return Err(invalid_subagent_config(format!(
                    "subAgents[].{key} contains invalid control characters"
                )));
            }
            if trimmed.chars().count() > max_chars {
                return Err(invalid_subagent_config(format!(
                    "subAgents[].{key} exceeds {max_chars} characters"
                )));
            }
            inspect_text_clean(trimmed)?;
            Ok(Some(trimmed.to_string()))
        }
        _ => Err(invalid_subagent_config(format!(
            "subAgents[].{key} must be a string or null"
        ))),
    }
}

fn parse_subagent_spec(item: &Value) -> Result<BotSubagentSpec, DbError> {
    let obj = item
        .as_object()
        .ok_or_else(|| invalid_subagent_config("Each subAgents entry must be an object"))?;
    let raw_harness = obj
        .get("harness")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| invalid_subagent_config("subAgents[].harness is required"))?;
    inspect_text_clean(raw_harness)?;
    let lower_harness = raw_harness.to_ascii_lowercase();
    let harness = normalize_provider_id(&lower_harness).to_string();
    if !is_known_provider_id(&harness) {
        return Err(invalid_subagent_config(format!(
            "Unsupported subAgents[].harness: {raw_harness}"
        )));
    }
    let model = parse_optional_clean_field(obj, "model", 160, false)?;
    let account_id = parse_optional_clean_field(obj, "accountId", 160, false)?;
    let role = parse_optional_clean_field(obj, "role", 240, true)?;
    let effort = match parse_optional_clean_field(obj, "effort", 16, false)? {
        Some(raw) => {
            let norm = raw.to_ascii_lowercase();
            if !matches!(norm.as_str(), "low" | "medium" | "high" | "xhigh") {
                return Err(invalid_subagent_config(
                    "subAgents[].effort must be low, medium, high, or xhigh",
                ));
            }
            Some(norm)
        }
        None => None,
    };
    Ok(BotSubagentSpec {
        harness,
        model,
        account_id,
        role,
        effort,
    })
}

fn parse_bot_subagent_config_patch(
    input: &Value,
) -> Result<Option<Option<BotSubagentConfig>>, DbError> {
    let Some(raw) = input.get("subagentConfig") else {
        return Ok(None);
    };
    if raw.is_null() {
        return Ok(Some(None));
    }
    let obj = raw
        .as_object()
        .ok_or_else(|| invalid_subagent_config("subagentConfig must be an object or null"))?;
    let mode = match obj.get("mode") {
        None => SUBAGENT_MODE_OFF.to_string(),
        Some(Value::String(s)) => {
            let norm = s.trim().to_ascii_lowercase();
            if !matches!(
                norm.as_str(),
                SUBAGENT_MODE_OFF | SUBAGENT_MODE_AUTO | SUBAGENT_MODE_MANUAL
            ) {
                return Err(invalid_subagent_config(
                    "subagentConfig.mode must be off, auto, or manual",
                ));
            }
            norm
        }
        Some(_) => {
            return Err(invalid_subagent_config(
                "subagentConfig.mode must be a string",
            ));
        }
    };
    let max_concurrency = match obj.get("maxConcurrency") {
        None | Some(Value::Null) => SUBAGENT_DEFAULT_MAX_CONCURRENCY,
        Some(Value::Number(num)) => {
            let val = num.as_i64().ok_or_else(|| {
                invalid_subagent_config("subagentConfig.maxConcurrency must be an integer")
            })?;
            val.clamp(1, SUBAGENT_MAX_SLOTS as i64) as u8
        }
        Some(_) => {
            return Err(invalid_subagent_config(
                "subagentConfig.maxConcurrency must be an integer",
            ));
        }
    };
    let failover_on_limit = match obj.get("failoverOnLimit") {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(_) => {
            return Err(invalid_subagent_config(
                "subagentConfig.failoverOnLimit must be a boolean",
            ));
        }
    };
    let sub_agents = match obj.get("subAgents") {
        None | Some(Value::Null) => Vec::new(),
        Some(Value::Array(items)) => {
            if items.len() > SUBAGENT_MAX_SLOTS {
                return Err(invalid_subagent_config(format!(
                    "subagentConfig.subAgents supports at most {SUBAGENT_MAX_SLOTS} entries"
                )));
            }
            items
                .iter()
                .map(parse_subagent_spec)
                .collect::<Result<Vec<_>, _>>()?
        }
        Some(_) => {
            return Err(invalid_subagent_config(
                "subagentConfig.subAgents must be an array",
            ));
        }
    };
    let config = BotSubagentConfig {
        mode,
        max_concurrency,
        failover_on_limit,
        sub_agents,
    };
    inspect_json_value_clean(&serde_json::to_value(&config)?)?;
    Ok(Some(Some(config)))
}

fn should_force_bot_read_only_on_create(input: &Value) -> bool {
    if input
        .get("lockSafeTier")
        .or_else(|| input.get("lock_safe_tier"))
        .and_then(Value::as_bool)
        == Some(true)
    {
        return true;
    }
    if input.get("imported").and_then(Value::as_bool) == Some(true)
        || input.get("externalTemplate").and_then(Value::as_bool) == Some(true)
    {
        return true;
    }
    if input
        .get("origin")
        .or_else(|| input.get("source"))
        .and_then(Value::as_str)
        .map(str::trim)
        .is_some_and(|origin| {
            matches!(
                origin.to_ascii_lowercase().as_str(),
                "imported" | "import" | "plugin" | "marketplace" | "external"
            )
        })
    {
        return true;
    }
    false
}

struct BotChatSettingsPatch<'a> {
    instructions: Option<&'a str>,
    execution_mode: Option<&'a str>,
    tool_profile: Option<Option<&'a str>>,
    write_mode: Option<Option<&'a str>>,
    project_id: Option<Option<&'a str>>,
    harness: Option<Option<&'a str>>,
    model: Option<Option<&'a str>>,
    account_id: Option<Option<&'a str>>,
    subagent_config: Option<Option<BotSubagentConfig>>,
}

impl<'a> BotChatSettingsPatch<'a> {
    fn parse(input: &'a Value) -> Result<Self, DbError> {
        fn optional_text<'a>(
            input: &'a Value,
            key: &str,
        ) -> Result<Option<Option<&'a str>>, DbError> {
            match input.get(key) {
                None => Ok(None),
                Some(Value::Null) => Ok(Some(None)),
                Some(Value::String(text)) => Ok(Some(Some(text))),
                _ => Err(DbError::InvalidInput {
                    code: "invalid_bot_settings",
                    message: format!("{key} must be a string or null"),
                }),
            }
        }

        let instructions = optional_text(input, "instructionsMd")?.flatten();
        let execution_mode = optional_text(input, "executionMode")?.flatten();
        if execution_mode.is_some_and(|mode| !matches!(mode, SINGLE_PASS | REWRITE_AND_EXECUTE)) {
            return Err(DbError::InvalidInput {
                code: "invalid_execution_mode",
                message: "executionMode must be single_pass or rewrite_and_execute".to_string(),
            });
        }
        let tool_profile = match optional_text(input, "toolProfile")? {
            None => None,
            Some(None) => Some(None),
            Some(Some(raw)) => {
                let trimmed = raw.trim();
                if trimmed.is_empty() {
                    Some(None)
                } else if matches!(trimmed, "read_only_explorer" | "no_tools") {
                    Some(Some(trimmed))
                } else {
                    return Err(DbError::InvalidInput {
                        code: "invalid_bot_tool_profile",
                        message: "toolProfile must be read_only_explorer or no_tools".to_string(),
                    });
                }
            }
        };
        let write_mode = match optional_text(input, "writeMode")? {
            None => None,
            Some(None) => Some(None),
            Some(Some(raw)) => {
                let trimmed = raw.trim();
                if trimmed.is_empty() {
                    Some(None)
                } else if matches!(trimmed, "read_only" | "workspace_write") {
                    Some(Some(trimmed))
                } else {
                    return Err(DbError::InvalidInput {
                        code: "invalid_bot_write_mode",
                        message: "writeMode must be read_only or workspace_write".to_string(),
                    });
                }
            }
        };
        let project_id = match optional_text(input, "projectId")? {
            None => None,
            Some(None) => Some(None),
            Some(Some(raw)) => {
                let trimmed = raw.trim();
                if trimmed.is_empty() {
                    Some(None)
                } else {
                    Some(Some(trimmed))
                }
            }
        };
        let harness = optional_text(input, "agentHarness")?;
        let model = optional_text(input, "model")?;
        let raw_account_id = match input
            .get("providerAccountId")
            .or_else(|| input.get("accountId"))
        {
            None => None,
            Some(Value::Null) => Some(None),
            Some(Value::String(text)) => {
                let trimmed = text.trim();
                if trimmed.is_empty() {
                    Some(None)
                } else {
                    Some(Some(trimmed))
                }
            }
            Some(_) => {
                return Err(DbError::InvalidInput {
                    code: "invalid_bot_settings",
                    message: "accountId must be a string or null".to_string(),
                });
            }
        };
        for value in [
            instructions,
            tool_profile.flatten(),
            project_id.flatten(),
            harness.flatten(),
            model.flatten(),
            raw_account_id.flatten(),
        ] {
            inspect_opt_text_clean(value)?;
        }
        let subagent_config = parse_bot_subagent_config_patch(input)?;
        Ok(Self {
            instructions,
            execution_mode,
            tool_profile,
            write_mode,
            project_id,
            harness,
            model,
            account_id: raw_account_id,
            subagent_config,
        })
    }

    fn persist(&self, conn: &Connection, bot_id: &str, now: i64) -> Result<(), DbError> {
        let write_flag = |prefix: &str, value: &str| -> Result<(), DbError> {
            conn.execute(
                "INSERT INTO desk_flags (key, value, updated_at) VALUES (?1, ?2, ?3)
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
                params![format!("{prefix}:{bot_id}"), value, now],
            )?;
            Ok(())
        };
        let delete_flag = |prefix: &str| -> Result<(), DbError> {
            conn.execute(
                "DELETE FROM desk_flags WHERE key = ?1",
                [format!("{prefix}:{bot_id}")],
            )?;
            Ok(())
        };
        if let Some(instructions) = self.instructions {
            if instructions.trim().is_empty() {
                delete_flag("bot_soul")?;
            } else {
                write_flag("bot_soul", instructions)?;
            }
        }
        if let Some(mode) = self.execution_mode {
            write_flag("bot_exec_mode", mode)?;
        }
        if let Some(profile_patch) = self.tool_profile {
            match profile_patch {
                None => delete_flag("bot_tool_profile")?,
                Some(profile) => write_flag("bot_tool_profile", profile)?,
            }
        }
        if let Some(write_mode_patch) = self.write_mode {
            match write_mode_patch {
                None => delete_flag("bot_write_mode")?,
                Some(mode) => write_flag("bot_write_mode", mode)?,
            }
        }
        if let Some(project_patch) = self.project_id {
            match project_patch {
                None => delete_flag("bot_project_id")?,
                Some(pid) => {
                    let exists: Option<i64> = conn
                        .query_row(
                            "SELECT 1 FROM projects WHERE id = ?1 AND archived_at IS NULL LIMIT 1",
                            [pid],
                            |r| r.get(0),
                        )
                        .optional()?;
                    if exists.is_none() {
                        return Err(DbError::NotFound {
                            code: "project_not_found",
                            message: format!("Project {pid} not found"),
                        });
                    }
                    write_flag("bot_project_id", pid)?;
                }
            }
        }
        if let Some(subagent_patch) = &self.subagent_config {
            match subagent_patch {
                None => delete_flag("bot_subagent_config")?,
                Some(cfg) => write_flag("bot_subagent_config", &serde_json::to_string(cfg)?)?,
            }
        }
        if self.harness.is_none() && self.model.is_none() && self.account_id.is_none() {
            return Ok(());
        }
        let mut pref = match stored_provider_preference_on_conn(conn, bot_id)? {
            StoredProviderPreference::Valid(pref) => pref,
            StoredProviderPreference::Missing | StoredProviderPreference::Corrupt => {
                BotProviderPreference::default()
            }
        };
        if let Some(harness) = self.harness {
            pref.harness = harness.map(str::to_owned);
        }
        if let Some(model) = self.model {
            pref.model = model.map(str::to_owned);
        }
        if let Some(account_id) = self.account_id {
            if let Some(aid) = account_id {
                let provider_kind: Option<String> = conn
                    .query_row(
                        "SELECT provider_kind FROM provider_accounts \
                         WHERE id = ?1 AND archived_at IS NULL LIMIT 1",
                        [aid],
                        |r| r.get(0),
                    )
                    .optional()?;
                let Some(provider_kind) = provider_kind else {
                    return Err(DbError::NotFound {
                        code: "provider_account_not_found",
                        message: format!("Provider account {aid} not found"),
                    });
                };
                let kind_norm =
                    normalize_provider_id(&provider_kind.trim().to_ascii_lowercase()).to_string();
                if let Some(existing_harness) = pref
                    .harness
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    let existing_lower = existing_harness.to_ascii_lowercase();
                    let harness_norm = normalize_provider_id(&existing_lower);
                    if harness_norm != kind_norm {
                        return Err(DbError::InvalidInput {
                            code: "account_provider_mismatch",
                            message: format!(
                                "Provider account {aid} ({kind_norm}) does not match harness {existing_harness}"
                            ),
                        });
                    }
                } else {
                    pref.harness = Some(kind_norm);
                }
            }
            pref.account_id = account_id.map(str::to_owned);
        }
        if pref == BotProviderPreference::default() {
            delete_flag("bot_provider_pref")?;
            delete_flag("bot_pref")?;
        } else {
            write_flag("bot_provider_pref", &serde_json::to_string(&pref)?)?;
            delete_flag("bot_pref")?;
        }
        Ok(())
    }
}

fn parse_bot_approval_mode(input: &Value) -> Result<Option<i64>, DbError> {
    let Some(raw) = input
        .get("approvalMode")
        .or_else(|| input.get("approval_mode"))
    else {
        return Ok(None);
    };
    if raw.is_null() {
        return Ok(None);
    }
    let Some(text) = raw.as_str() else {
        return Err(DbError::InvalidInput {
            code: "invalid_approval_mode",
            message: "approvalMode must be a string".to_string(),
        });
    };
    match text.trim().to_ascii_lowercase().as_str() {
        "ask_every_time" | "ask" | "manual" | "always_ask" => Ok(Some(0)),
        "auto_review" | "draft_only" | "review" | "policy" => Ok(Some(1)),
        "do_not_ask" | "allow_listed" | "auto" | "preapproved" | "autonomous" => Ok(Some(2)),
        "ask_dangerous_only" | "ask_dangerous" | "delegated" => Ok(Some(3)),
        _ => Err(DbError::InvalidInput {
            code: "invalid_approval_mode",
            message: "Unsupported approvalMode".to_string(),
        }),
    }
}

fn parse_optional_clean_patch_text(
    input: &Value,
    keys: &[&str],
    code: &'static str,
    label: &str,
) -> Result<Option<Option<String>>, DbError> {
    let Some(raw) = keys.iter().find_map(|key| input.get(*key)) else {
        return Ok(None);
    };
    if raw.is_null() {
        return Ok(Some(None));
    }
    let Some(text) = raw.as_str() else {
        return Err(DbError::InvalidInput {
            code,
            message: format!("{label} must be a string or null"),
        });
    };
    inspect_text_clean(text)?;
    let trimmed = text.trim();
    if trimmed.is_empty() {
        Ok(Some(None))
    } else {
        Ok(Some(Some(trimmed.to_string())))
    }
}

fn owner_only_error(reason: OwnerOnlyReason, bot_id: String) -> DbError {
    DbError::ForbiddenForBot {
        code: reason.code(),
        message: format!("{} (botId: {bot_id})", reason.message()),
        bot_id,
    }
}

fn all_bindings_owner_only_error(reason: OwnerOnlyReason, bot_id: String) -> DbError {
    DbError::ForbiddenForBot {
        code: reason.code(),
        message: format!(
            "{} on all channel bindings (botId: {bot_id})",
            reason.message()
        ),
        bot_id,
    }
}

fn normalize_channel_binding_allowlist(
    bot_id: &str,
    owner_only: bool,
    requires_owner_only: Option<OwnerOnlyReason>,
    allowlist: &Value,
) -> Result<Value, DbError> {
    let mut obj = allowlist
        .as_object()
        .ok_or_else(|| DbError::InvalidInput {
            code: "invalid_allowlist",
            message: "allowlist must be a JSON object".to_string(),
        })?
        .clone();
    let allowlist_owner_only = match obj.get("ownerOnlyChat") {
        None | Some(Value::Null) => None,
        Some(Value::Bool(v)) => Some(*v),
        Some(_) => {
            return Err(DbError::InvalidInput {
                code: "invalid_allowlist",
                message: "allowlist.ownerOnlyChat must be a boolean".to_string(),
            });
        }
    };
    if let Some(reason) = requires_owner_only
        && (!owner_only || allowlist_owner_only == Some(false))
    {
        return Err(owner_only_error(reason, bot_id.to_string()));
    }
    if let Some(explicit) = allowlist_owner_only
        && explicit != owner_only
    {
        return Err(DbError::InvalidInput {
            code: "invalid_allowlist",
            message: "allowlist.ownerOnlyChat conflicts with ownerOnlyChat".to_string(),
        });
    }
    obj.insert("ownerOnlyChat".to_string(), Value::Bool(owner_only));
    Ok(Value::Object(obj))
}

fn ensure_bot_channel_bindings_allow_auth_on_conn(
    conn: &Connection,
    data_dir: Option<&Path>,
    bot_id: &str,
) -> Result<(), DbError> {
    match bot_channel_bindings_violation_on_conn(conn, data_dir, bot_id)? {
        Some((reason, canonical_id)) => Err(all_bindings_owner_only_error(reason, canonical_id)),
        None => Ok(()),
    }
}

pub(crate) struct ProviderBindingWrite<'a> {
    pub(crate) binding_id: &'a str,
    pub(crate) harness: &'a str,
    pub(crate) model: &'a str,
    pub(crate) auth_mode: &'a str,
    pub(crate) vault_ref: Option<&'a str>,
    pub(crate) endpoint: Option<&'a str>,
    pub(crate) adapter: Option<&'a str>,
    pub(crate) account_id: Option<&'a str>,
    pub(crate) account_key_present: bool,
    pub(crate) write_mode_actor: Option<&'a str>,
}

pub(crate) fn persist_provider_binding_on_tx(
    tx: &Connection,
    data_dir: Option<&Path>,
    input: &ProviderBindingWrite<'_>,
    now: i64,
) -> Result<Vec<String>, DbError> {
    struct PrevBinding {
        harness: String,
        model: String,
        auth_mode: String,
        vault_ref: Option<String>,
        endpoint: Option<String>,
        adapter: Option<String>,
        account_id: Option<String>,
    }
    let prev_row: Option<PrevBinding> = tx
        .query_row(
            "SELECT harness, model, auth_mode, vault_ref, endpoint, adapter, account_id \
             FROM provider_bindings WHERE binding_id = ?1 LIMIT 1",
            [input.binding_id],
            |r| {
                Ok(PrevBinding {
                    harness: r.get(0)?,
                    model: r.get(1)?,
                    auth_mode: r.get(2)?,
                    vault_ref: r.get(3)?,
                    endpoint: r.get(4)?,
                    adapter: r.get(5)?,
                    account_id: r.get(6)?,
                })
            },
        )
        .optional()?;
    let next_account_id = if input.account_key_present {
        input.account_id.map(ToString::to_string)
    } else {
        prev_row
            .as_ref()
            .filter(|old| old.harness == input.harness)
            .and_then(|old| old.account_id.clone())
    };
    let changed_existing = prev_row.as_ref().is_some_and(|old| {
        old.harness != input.harness
            || old.model != input.model
            || old.auth_mode != input.auth_mode
            || old.vault_ref.as_deref() != input.vault_ref
            || old.endpoint.as_deref() != input.endpoint
            || old.adapter.as_deref() != input.adapter
            || old.account_id != next_account_id
    });
    tx.execute(
        "INSERT INTO provider_bindings (binding_id, harness, model, auth_mode, vault_ref, endpoint, adapter, account_id) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8) \
         ON CONFLICT(binding_id) DO UPDATE SET \
         harness = excluded.harness, model = excluded.model, auth_mode = excluded.auth_mode, \
         vault_ref = excluded.vault_ref, endpoint = excluded.endpoint, adapter = excluded.adapter, \
         account_id = excluded.account_id",
        params![
            input.binding_id,
            input.harness,
            input.model,
            input.auth_mode,
            input.vault_ref,
            input.endpoint,
            input.adapter,
            next_account_id,
        ],
    )?;
    let mut bumped_bots = Vec::new();
    if prev_row.is_some() {
        let mut linked: BTreeMap<String, bool> = BTreeMap::new();
        {
            let mut stmt = tx.prepare(
                "SELECT bot_id, state = 'archived' FROM bots WHERE binding_id = ?1 \
                 UNION SELECT b.bot_id, b.state = 'archived' FROM bot_route_steps brs \
                 INNER JOIN bots b ON b.bot_id = brs.bot_id \
                 WHERE brs.binding_id = ?1",
            )?;
            let rows = stmt.query_map([input.binding_id], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, bool>(1)?))
            })?;
            for r in rows {
                let (linked_bot_id, archived) = r?;
                linked.insert(linked_bot_id, archived);
            }
        }
        let linked_ids: Vec<String> = linked.keys().cloned().collect();
        ensure_bots_channel_bindings_allow_auth_on_conn(tx, data_dir, &linked_ids)?;
        let sorted_ids: Vec<String> = linked
            .into_iter()
            .filter(|(_, archived)| changed_existing && !archived)
            .map(|(linked_bot_id, _)| linked_bot_id)
            .collect();
        for affected_bot_id in sorted_ids {
            tx.execute(
                "UPDATE bots SET binding_generation = binding_generation + 1, \
                 policy_epoch = policy_epoch + 1, updated_at = ?2 WHERE bot_id = ?1",
                params![affected_bot_id, now],
            )?;
            tx.execute(
                "UPDATE bot_approvals SET status = 'void' \
                 WHERE bot_id = ?1 AND status IN ('pending', 'approved')",
                [&affected_bot_id],
            )?;
            if let Some(actor) = input.write_mode_actor {
                crate::write::set_policy_flag_on_tx(
                    tx,
                    &format!("bot_write_mode_actor:{affected_bot_id}"),
                    actor,
                    now,
                )?;
            }
            append_event_on_conn(
                tx,
                None,
                "bot.binding.changed",
                &json!({
                    "botId": affected_bot_id,
                    "bindingId": input.binding_id,
                    "reason": "provider_binding_updated"
                }),
            )?;
            bumped_bots.push(affected_bot_id);
        }
    }
    Ok(bumped_bots)
}

fn ensure_bots_channel_bindings_allow_auth_on_conn(
    conn: &Connection,
    data_dir: Option<&Path>,
    bot_ids: &[String],
) -> Result<(), DbError> {
    let mut violation = None;
    for bot_id in bot_ids {
        if let Some((reason, canonical_id)) =
            bot_channel_bindings_violation_on_conn(conn, data_dir, bot_id)?
        {
            violation = strongest_owner_only_violation(violation, Some(reason), &canonical_id);
        }
    }
    match violation {
        Some((reason, bot_id)) => Err(all_bindings_owner_only_error(reason, bot_id)),
        None => Ok(()),
    }
}

fn strongest_owner_only_violation(
    current: Option<(OwnerOnlyReason, String)>,
    next: Option<OwnerOnlyReason>,
    bot_id: &str,
) -> Option<(OwnerOnlyReason, String)> {
    let Some(next_reason) = next else {
        return current;
    };
    match current {
        None => Some((next_reason, bot_id.to_string())),
        Some((OwnerOnlyReason::DirectApi, id)) => Some((OwnerOnlyReason::DirectApi, id)),
        Some((_, _)) if next_reason == OwnerOnlyReason::DirectApi => {
            Some((OwnerOnlyReason::DirectApi, bot_id.to_string()))
        }
        Some(existing) => Some(existing),
    }
}

fn bot_channel_bindings_violation_on_conn(
    conn: &Connection,
    data_dir: Option<&Path>,
    bot_id: &str,
) -> Result<Option<(OwnerOnlyReason, String)>, DbError> {
    let bot = get_bot_on_conn(conn, bot_id)?;
    let canonical_id = bot["botId"].as_str().unwrap_or(bot_id);
    let slug = bot["slug"].as_str().unwrap_or(canonical_id);
    let Some(reason) = bot_owner_only_reason_on_conn(conn, data_dir, canonical_id)? else {
        return Ok(None);
    };
    let mut stmt = conn.prepare(
        "SELECT owner_only_chat, allowlist_json FROM bot_channel_bindings \
         WHERE bot_id = ?1 OR bot_id = ?2",
    )?;
    let rows = stmt
        .query_map(params![canonical_id, slug], |r| {
            Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    for (owner_only_col, allow_raw) in rows {
        let allow_owner_only = serde_json::from_str::<Value>(&allow_raw)
            .ok()
            .and_then(|v| v.get("ownerOnlyChat").and_then(Value::as_bool));
        if owner_only_col == 0 || allow_owner_only == Some(false) {
            return Ok(Some((reason, canonical_id.to_string())));
        }
    }
    Ok(None)
}

fn collect_active_open_channel_binding_bots_on_conn(
    conn: &Connection,
) -> Result<Vec<(String, Option<String>)>, DbError> {
    let mut stmt = conn.prepare(
        "SELECT bot_id, owner_only_chat, allowlist_json FROM bot_channel_bindings \
         ORDER BY bot_id ASC, connector_id ASC",
    )?;
    let rows = stmt
        .query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, String>(2)?,
            ))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for (stored_bot_id, owner_only_col, allow_raw) in rows {
        let allow_owner_only = serde_json::from_str::<Value>(&allow_raw)
            .ok()
            .and_then(|v| v.get("ownerOnlyChat").and_then(Value::as_bool));
        if owner_only_col != 0 && allow_owner_only != Some(false) {
            continue;
        }
        let Ok(bot) = get_bot_on_conn(conn, &stored_bot_id) else {
            continue;
        };
        if bot.get("state").and_then(Value::as_str) == Some("archived") {
            continue;
        }
        let canonical_id = bot["botId"].as_str().unwrap_or(&stored_bot_id).to_string();
        if seen.insert(canonical_id.clone()) {
            let binding_id = bot["bindingId"].as_str().map(ToString::to_string);
            out.push((canonical_id, binding_id));
        }
    }
    Ok(out)
}

pub(crate) fn ensure_open_channel_bindings_for_account_change_on_conn(
    conn: &Connection,
    data_dir: Option<&Path>,
    account_id: &str,
    include_auto_pool: bool,
    account_is_direct_api: bool,
) -> Result<(), DbError> {
    let mut violation = None;
    for (canonical_id, binding_id) in collect_active_open_channel_binding_bots_on_conn(conn)? {
        let references_account =
            bot_references_account_on_conn(conn, &canonical_id, binding_id.as_deref(), account_id)?;
        let relevant = references_account
            || (include_auto_pool && bot_uses_auto_or_failover_pool_on_conn(conn, &canonical_id)?);
        if !relevant {
            continue;
        }
        if let Some(reason) = bot_owner_only_reason_on_conn(conn, data_dir, &canonical_id)? {
            let reason = if account_is_direct_api && references_account {
                OwnerOnlyReason::DirectApi
            } else {
                reason
            };
            violation = strongest_owner_only_violation(violation, Some(reason), &canonical_id);
        }
    }
    match violation {
        Some((reason, bot_id)) => Err(all_bindings_owner_only_error(reason, bot_id)),
        None => Ok(()),
    }
}

pub(crate) fn ensure_open_channel_bindings_allow_disabled_providers_on_conn(
    conn: &Connection,
    next_disabled: &[String],
    newly_disabled: &[String],
) -> Result<(), DbError> {
    if newly_disabled.is_empty() {
        return Ok(());
    }
    let mut violation = None;
    for (canonical_id, _) in collect_active_open_channel_binding_bots_on_conn(conn)? {
        let pref_uses_newly_disabled =
            match stored_provider_preference_on_conn(conn, &canonical_id)? {
                StoredProviderPreference::Corrupt => true,
                StoredProviderPreference::Missing => false,
                StoredProviderPreference::Valid(pref) => pref.harness.is_some_and(|harness| {
                    is_provider_disabled(&harness.trim().to_ascii_lowercase(), newly_disabled)
                }),
            };
        if !pref_uses_newly_disabled {
            continue;
        }
        violation = strongest_owner_only_violation(
            violation,
            bot_owner_only_reason_with_disabled_on_conn(conn, next_disabled, &canonical_id)?,
            &canonical_id,
        );
    }
    match violation {
        Some((reason, bot_id)) => Err(all_bindings_owner_only_error(reason, bot_id)),
        None => Ok(()),
    }
}

pub(crate) fn backfill_subscription_bot_channel_bindings_on_conn(
    conn: &Connection,
    data_dir: Option<&Path>,
) -> Result<(), DbError> {
    let table_exists: Option<i64> = conn
        .query_row(
            "SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'bot_channel_bindings' LIMIT 1",
            [],
            |r| r.get(0),
        )
        .optional()?;
    if table_exists.is_none() {
        return Ok(());
    }
    let mut stmt = conn.prepare(
        "SELECT bot_id, connector_id, owner_only_chat, allowlist_json FROM bot_channel_bindings",
    )?;
    let rows = stmt
        .query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, i64>(2)?,
                r.get::<_, String>(3)?,
            ))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    drop(stmt);

    let mut updates: Vec<(String, String, String)> = Vec::new();
    for (stored_bot_id, connector_id, owner_only_col, allow_raw) in rows {
        let parsed = serde_json::from_str::<Value>(&allow_raw).ok();
        let allow_already_true = parsed
            .as_ref()
            .and_then(Value::as_object)
            .and_then(|obj| obj.get("ownerOnlyChat"))
            .and_then(Value::as_bool)
            == Some(true);
        if owner_only_col == 1 && allow_already_true {
            continue;
        }
        let requires_owner_only =
            match bot_requires_owner_only_chat_on_conn(conn, data_dir, &stored_bot_id) {
                Ok(v) => v,
                Err(DbError::NotFound { .. }) => true,
                Err(err) => return Err(err),
            };
        if !requires_owner_only {
            continue;
        }
        let mut obj = parsed
            .and_then(|v| v.as_object().cloned())
            .unwrap_or_default();
        obj.insert("ownerOnlyChat".to_string(), Value::Bool(true));
        let next_allow_json = serde_json::to_string(&Value::Object(obj))?;
        updates.push((stored_bot_id, connector_id, next_allow_json));
    }
    if updates.is_empty() {
        return Ok(());
    }
    let now = now_millis();
    with_write_tx(conn, |tx| {
        for (stored_bot_id, connector_id, allow_json) in &updates {
            tx.execute(
                "UPDATE bot_channel_bindings \
                 SET owner_only_chat = 1, allowlist_json = ?3, updated_at = ?4 \
                 WHERE bot_id = ?1 AND connector_id = ?2",
                params![stored_bot_id, connector_id, allow_json, now],
            )?;
        }
        Ok(())
    })
}

pub(crate) fn create_bot_on_tx(
    tx: &Connection,
    input: &Value,
    actor: &str,
) -> Result<String, DbError> {
    let mut settings = BotChatSettingsPatch::parse(input)?;
    let lock_read_only = should_force_bot_read_only_on_create(input);
    if lock_read_only {
        settings.write_mode = Some(Some("read_only"));
    }
    settings.execution_mode = settings.execution_mode.or(Some(SINGLE_PASS));
    let bot_id = input
        .get("botId")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
        .unwrap_or_else(new_uuid);
    let requested_display_name = input
        .get("displayName")
        .or_else(|| input.get("name"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("Bot")
        .to_string();
    let requested_slug = input
        .get("slug")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
        .unwrap_or_else(|| format!("bot-{}", bot_id.chars().take(8).collect::<String>()));
    let kind = input
        .get("kind")
        .and_then(Value::as_str)
        .filter(|k| matches!(*k, "primary" | "specialist" | "ephemeral"))
        .unwrap_or("specialist")
        .to_string();
    let role = input
        .get("role")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .unwrap_or("assistant")
        .to_string();
    let requested_soul_sha = input.get("soulSha256").and_then(Value::as_str);
    let parsed_approval_level = parse_bot_approval_mode(input)?;
    let autonomy_level = input
        .get("autonomyLevel")
        .and_then(Value::as_i64)
        .or(parsed_approval_level)
        .unwrap_or(0)
        .clamp(0, 3);
    let avatar_seed = parse_optional_clean_patch_text(
        input,
        &["avatarSeed", "avatar_seed"],
        "invalid_avatar_seed",
        "avatarSeed",
    )?
    .flatten();
    let exec_host_id = parse_optional_clean_patch_text(
        input,
        &["execHostId", "exec_host_id"],
        "invalid_exec_host_id",
        "execHostId",
    )?
    .flatten();
    let exec_tier = input
        .get("execTier")
        .and_then(Value::as_i64)
        .filter(|v| *v == 1 || *v == 2)
        .unwrap_or(1);
    let binding_id = input
        .get("bindingId")
        .and_then(Value::as_str)
        .map(ToString::to_string);
    let parent_bot_id = input
        .get("parentBotId")
        .and_then(Value::as_str)
        .map(ToString::to_string);
    let expires_at = input.get("expiresAt").and_then(Value::as_i64);
    if kind == "ephemeral" && (parent_bot_id.is_none() || expires_at.is_none()) {
        return Err(DbError::InvalidInput {
            code: "invalid_bot",
            message: "Ephemeral bot requires parentBotId and expiresAt".to_string(),
        });
    }
    let now = now_millis();
    if let Some(ref host_id) = exec_host_id {
        validate_bot_exec_host_assignment_on_conn(tx, host_id)?;
    }
    let bot_exists: Option<i64> = tx
        .query_row(
            "SELECT 1 FROM bots WHERE bot_id = ?1 LIMIT 1",
            [&bot_id],
            |r| r.get(0),
        )
        .optional()?;
    if bot_exists.is_some() {
        return Err(DbError::Conflict {
            code: "bot_already_exists",
            message: format!("Bot {bot_id} already exists"),
        });
    }
    let display_name = unique_bot_display_name(tx, &requested_display_name)?;
    let slug = unique_bot_slug(tx, &requested_slug)?;
    let soul_sha = ensure_sha256(
        requested_soul_sha,
        &format!("{bot_id}:{display_name}:{role}"),
    );
    let existing_mem_floor: Option<i64> = tx
        .query_row(
            "SELECT min_generation FROM bot_memory_generation_floors \
             WHERE bot_id = ?1 LIMIT 1",
            [&bot_id],
            |r| r.get(0),
        )
        .optional()?;
    let initial_mem_gen = existing_mem_floor.map(|g| g + 1).unwrap_or(1);
    tx.execute(
        "INSERT INTO bots (bot_id, slug, display_name, kind, role, soul_sha256, \
         autonomy_level, exec_tier, binding_id, policy_epoch, memory_generation, state, parent_bot_id, \
         expires_at, created_at, updated_at, exec_host_id, origin_template_id, avatar_seed) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, 1, ?10, 'active', ?11, ?12, ?13, ?13, ?14, ?15, ?16)",
        params![
            bot_id,
            slug,
            display_name,
            kind,
            role,
            soul_sha,
            autonomy_level,
            exec_tier,
            binding_id,
            initial_mem_gen,
            parent_bot_id,
            expires_at,
            now,
            exec_host_id,
            input.get("originTemplateId").and_then(Value::as_str),
            avatar_seed
        ],
    )
    .map_err(|err| insert_bot_conflict(err, &bot_id, &slug))?;
    tx.execute(
        "INSERT INTO bot_memory_generation_floors (bot_id, min_generation, updated_at) \
         VALUES (?1, ?2, ?3) \
         ON CONFLICT(bot_id) DO UPDATE SET \
         min_generation = MAX(bot_memory_generation_floors.min_generation, excluded.min_generation), \
         updated_at = MAX(bot_memory_generation_floors.updated_at, excluded.updated_at)",
        params![bot_id, initial_mem_gen, now],
    )?;
    settings.persist(tx, &bot_id, now)?;
    crate::write::set_policy_flag_on_tx(
        tx,
        &format!("bot_write_mode_actor:{bot_id}"),
        actor.trim(),
        now,
    )?;
    if lock_read_only {
        tx.execute(
            "INSERT INTO desk_flags (key, value, updated_at) VALUES (?1, '1', ?2) \
             ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
            params![format!("bot_write_mode_locked:{bot_id}"), now],
        )?;
    }
    append_event_on_conn(
        tx,
        None,
        "bot.created",
        &json!({ "botId": bot_id, "slug": slug }),
    )?;
    Ok(bot_id)
}

pub(crate) fn create_bot_routine_on_tx(
    tx: &Connection,
    bid: &str,
    body: &Value,
) -> Result<String, DbError> {
    crate::validation::validate_schedule_payload_dates(body)?;
    if let Some(trig) = body.get("trigger") {
        crate::validation::validate_schedule_payload_dates(trig)?;
    }
    let paused = body.get("paused").and_then(Value::as_bool).unwrap_or(true);
    let raw_id = body
        .get("routineId")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
        .unwrap_or_else(new_uuid);
    let routine_id = if raw_id.starts_with(&format!("{bid}:")) {
        raw_id
    } else {
        format!("{bid}:{raw_id}")
    };
    let watch_id = format!("rt_{bid}_{routine_id}")
        .chars()
        .take(128)
        .collect::<String>();
    let mut meta = body.as_object().cloned().unwrap_or_default();
    meta.remove("routineId");
    meta.remove("paused");
    normalize_routine_meta_fields(&mut meta);
    let watermark_json = serde_json::to_string(&json!({ "routineMeta": Value::Object(meta) }))?;
    let pipeline_state = if paused { "paused" } else { "enabled" };
    let now = now_millis();
    if !paused {
        ensure_not_estopped_on_conn(tx)?;
    }
    let dup: Option<i64> = tx
        .query_row(
            "SELECT 1 FROM bot_watch_cursors WHERE bot_id = ?1 AND routine_id = ?2 LIMIT 1",
            params![bid, routine_id],
            |r| r.get(0),
        )
        .optional()?;
    if dup.is_some() {
        return Err(DbError::Conflict {
            code: "routine_exists",
            message: format!("Routine {routine_id} already exists"),
        });
    }
    tx.execute(
        "INSERT INTO bot_watch_cursors \
         (watch_id, bot_id, routine_id, baseline_recorded, change_seq, last_digest_sha256, \
          watermark_json, consecutive_errors, needs_you_card_id, watch_disabled, updated_at) \
         VALUES (?1, ?2, ?3, 0, 0, NULL, ?4, 0, NULL, ?5, ?6)",
        params![
            watch_id,
            bid,
            routine_id,
            watermark_json,
            i64::from(paused),
            now
        ],
    )?;
    tx.execute(
        "INSERT OR REPLACE INTO trigger_routine_state \
         (routine_id, bot_id, state) \
         VALUES (?1, ?2, ?3)",
        params![routine_id, bid, pipeline_state],
    )?;
    append_event_on_conn(
        tx,
        None,
        "bot.routine.created",
        &json!({ "botId": bid, "routineId": routine_id }),
    )?;
    append_schedule_updated_on_conn(
        tx,
        &ScheduleUpdatedEvent {
            action: "routine_created",
            bot_id: Some(bid),
            routine_id: Some(&routine_id),
            run_id: None,
            paused: Some(paused),
            estop: None,
        },
    )?;
    Ok(routine_id)
}

pub(crate) fn create_bot_approval_bound_on_tx(
    tx: &Connection,
    input: &CreateBotApprovalBoundInput<'_>,
    now: i64,
) -> Result<Value, DbError> {
    if input
        .channel
        .is_some_and(|ch| ch.eq_ignore_ascii_case("email"))
    {
        return Err(DbError::Forbidden {
            code: "email_approval_channel_forbidden",
            message: "Email approval channel is forbidden".to_string(),
        });
    }
    if lookup_reserved_host_tool(input.action_id).is_some() {
        return Err(DbError::Conflict {
            code: "reserved_tool_not_parkable",
            message: "Reserved host tools cannot be parked via approvals".to_string(),
        });
    }
    if !matches!(
        input.action_class,
        "read_local"
            | "read_remote_verified"
            | "read_remote"
            | "draft_local"
            | "write_scoped"
            | "write_external"
            | "send"
            | "financial"
            | "destructive"
            | "bot_contact"
            | "credential_fill"
            | "af_delegate"
            | "deliverable_signoff"
            | "resume_run"
    ) {
        return Err(DbError::InvalidInput {
            code: "invalid_action_class",
            message: format!("Invalid approval action class: {}", input.action_class),
        });
    }
    if !valid_hex(input.payload_sha256, 64) {
        return Err(DbError::InvalidInput {
            code: "invalid_payload_sha256",
            message: "payloadSha256 must be 64 lowercase hex characters".to_string(),
        });
    }
    let max_ttl = if matches!(input.action_class, "financial" | "destructive") {
        HIGH_RISK_APPROVAL_TTL_SEC
    } else {
        GENERAL_APPROVAL_TTL_SEC
    };
    if input.ttl_sec == 0 || input.ttl_sec > max_ttl {
        return Err(DbError::InvalidInput {
            code: "invalid_approval_ttl",
            message: format!(
                "Approval ttlSec ({}) must be in 1..={max_ttl} for {}",
                input.ttl_sec, input.action_class
            ),
        });
    }
    inspect_text_clean(input.action_id)?;
    inspect_opt_text_clean(input.channel)?;

    let bot = get_bot_on_conn(tx, input.bot_id)?;
    let bid = bot
        .get("botId")
        .and_then(Value::as_str)
        .unwrap_or(input.bot_id)
        .to_string();
    let bot_state = bot.get("state").and_then(Value::as_str).unwrap_or("active");
    if bot_state != "active" {
        return Err(DbError::Conflict {
            code: "bot_not_active",
            message: format!("Bot {bid} is not active (state={bot_state})"),
        });
    }
    let approval_id = new_uuid();
    let payload_sha = if bid != input.bot_id
        && input.payload_sha256
            == sha256_lower_hex(
                format!("{}:{}:{}", input.bot_id, input.run_id, input.action_id).as_bytes(),
            ) {
        sha256_lower_hex(format!("{bid}:{}:{}", input.run_id, input.action_id).as_bytes())
    } else {
        input.payload_sha256.to_string()
    };
    let expires_at = now + (input.ttl_sec as i64) * 1000;
    let rid = input.run_id;
    let act_id = input.action_id;
    let cls = input.action_class;
    let rev_i = i64::from(input.reversible);
    let tainted_i = i64::from(input.tainted);
    let ch = input.channel;

    ensure_not_estopped_on_conn(tx)?;
    let (live_state, policy_epoch): (String, i64) = tx
        .query_row(
            "SELECT state, policy_epoch FROM bots WHERE bot_id = ?1 LIMIT 1",
            [&bid],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?
        .ok_or_else(|| DbError::NotFound {
            code: "bot_not_found",
            message: format!("Bot {bid} not found"),
        })?;
    if live_state != "active" {
        return Err(DbError::Conflict {
            code: "bot_not_active",
            message: format!("Bot {bid} is not active (state={live_state})"),
        });
    }
    let run_owner: Option<String> = tx
        .query_row(
            "SELECT bot_id FROM bot_runs WHERE run_id = ?1 LIMIT 1",
            [rid],
            |r| r.get(0),
        )
        .optional()?;
    if let Some(owner) = run_owner
        && owner != bid
    {
        return Err(DbError::Conflict {
            code: "run_bot_mismatch",
            message: "Run does not belong to requested bot".to_string(),
        });
    }
    tx.execute(
        "INSERT INTO bot_approvals (approval_id, bot_id, run_id, action_id, action_class, \
         reversible, tainted, payload_sha256, policy_epoch, status, created_at, expires_at, channel) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, 'pending', ?10, ?11, ?12)",
        params![
            approval_id,
            bid,
            rid,
            act_id,
            cls,
            rev_i,
            tainted_i,
            payload_sha,
            policy_epoch,
            now,
            expires_at,
            ch
        ],
    )?;
    if cls != "resume_run" {
        let _ = tx.execute(
            "UPDATE bot_runs SET state = 'WAITING_APPROVAL', updated_at = ?2 WHERE run_id = ?1",
            params![rid, now],
        );
    }
    append_event_on_conn(
        tx,
        None,
        "bot.approval.created",
        &json!({ "approvalId": approval_id, "botId": bid, "runId": rid, "actionId": act_id }),
    )?;
    Ok(json!({
        "approvalId": approval_id,
        "botId": bid,
        "runId": rid,
        "actionId": act_id,
        "actionClass": cls,
        "reversible": input.reversible,
        "tainted": input.tainted,
        "payloadSha256": payload_sha,
        "policyEpoch": policy_epoch,
        "status": "pending",
        "expiresAt": expires_at
    }))
}

fn reject_unsigned_high_risk_approval_on_tx(
    tx: &Connection,
    bot_id: &str,
    approval_id: &str,
) -> Result<(), DbError> {
    let resolved_bid = get_bot_on_conn(tx, bot_id)
        .ok()
        .and_then(|b| b["botId"].as_str().map(ToString::to_string))
        .unwrap_or_else(|| bot_id.to_string());
    let high_risk: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM bot_approvals \
         WHERE approval_id = ?1 AND (?2 = '' OR bot_id = ?2) \
         AND action_class IN ('financial', 'destructive'))",
        params![approval_id, resolved_bid],
        |r| r.get(0),
    )?;
    if high_risk {
        return Err(DbError::Forbidden {
            code: "biometric_required",
            message: "Financial and destructive approvals require a verified biometric signature."
                .to_string(),
        });
    }
    Ok(())
}

pub(crate) fn approve_bot_approval_only_on_tx(
    tx: &Connection,
    bot_id: &str,
    approval_id: &str,
    actor: &str,
    now: i64,
) -> Result<Value, DbError> {
    let trimmed_actor = actor.trim();
    if trimmed_actor.is_empty() {
        return Err(DbError::InvalidInput {
            code: "invalid_actor",
            message: "actor must be non-empty".to_string(),
        });
    }
    inspect_text_clean(trimmed_actor)?;
    let aid = approval_id;
    let act_by = trimmed_actor;

    ensure_not_estopped_on_conn(tx)?;
    struct ApprovalRow {
        bot_id: String,
        run_id: String,
        action_id: String,
        action_class: String,
        payload_sha256: String,
        policy_epoch: i64,
        status: String,
        channel: Option<String>,
    }
    let existing: Option<ApprovalRow> = tx
        .query_row(
            "SELECT bot_id, run_id, action_id, action_class, payload_sha256, policy_epoch, status, channel \
             FROM bot_approvals WHERE approval_id = ?1 LIMIT 1",
            [aid],
            |r| {
                Ok(ApprovalRow {
                    bot_id: r.get(0)?,
                    run_id: r.get(1)?,
                    action_id: r.get(2)?,
                    action_class: r.get(3)?,
                    payload_sha256: r.get(4)?,
                    policy_epoch: r.get(5)?,
                    status: r.get(6)?,
                    channel: r.get(7)?,
                })
            },
        )
        .optional()?;
    let Some(row) = existing else {
        return Err(DbError::NotFound {
            code: "approval_not_found",
            message: format!("Approval {aid} not found"),
        });
    };
    if !bot_id.is_empty() {
        let resolved_bid = get_bot_on_conn(tx, bot_id)
            .ok()
            .and_then(|b| {
                b.get("botId")
                    .and_then(Value::as_str)
                    .map(ToString::to_string)
            })
            .unwrap_or_else(|| bot_id.to_string());
        if row.bot_id != resolved_bid {
            return Err(DbError::Conflict {
                code: "approval_bot_mismatch",
                message: "Approval does not belong to requested bot".to_string(),
            });
        }
    }
    if row
        .channel
        .as_deref()
        .is_some_and(|ch| ch.eq_ignore_ascii_case("email"))
    {
        return Err(DbError::Forbidden {
            code: "email_approval_channel_forbidden",
            message: "Approvals over email channel are forbidden".to_string(),
        });
    }
    let pending_tool: Option<String> = tx
        .query_row(
            "SELECT tool_name FROM bot_pending_actions WHERE approval_id = ?1 LIMIT 1",
            [aid],
            |r| r.get(0),
        )
        .optional()?;
    if pending_tool
        .as_deref()
        .and_then(lookup_reserved_host_tool)
        .or_else(|| lookup_reserved_host_tool(&row.action_id))
        .is_some()
    {
        return Err(DbError::Conflict {
            code: "reserved_tool_not_parkable",
            message: "Reserved host tools cannot be approved for parked execution".to_string(),
        });
    }
    let (live_state, live_epoch): (String, i64) = tx
        .query_row(
            "SELECT state, policy_epoch FROM bots WHERE bot_id = ?1 LIMIT 1",
            [&row.bot_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?
        .ok_or_else(|| DbError::NotFound {
            code: "bot_not_found",
            message: format!("Bot {} not found", row.bot_id),
        })?;
    if live_state != "active" {
        return Err(DbError::Conflict {
            code: "bot_not_active",
            message: format!("Bot {} is not active (state={live_state})", row.bot_id),
        });
    }
    if live_epoch != row.policy_epoch {
        return Err(DbError::Conflict {
            code: "approval_epoch_mismatch",
            message: format!(
                "Approval {aid} epoch {} does not match live bot epoch {live_epoch}",
                row.policy_epoch
            ),
        });
    }
    if aid.starts_with("pa_appr_") {
        return Err(DbError::Forbidden {
            code: "personal_action_approval_required",
            message:
                "Personal action approvals must be decided via /api/personal-connections/actions"
                    .to_string(),
        });
    }
    let changed = tx.execute(
        "UPDATE bot_approvals \
         SET status = 'approved', approved_at = ?1, approved_by = ?2 \
         WHERE approval_id = ?3 AND bot_id = ?4 AND policy_epoch = ?5 \
         AND status = 'pending' AND consumed_at IS NULL AND expires_at > ?1",
        params![now, act_by, aid, row.bot_id, live_epoch],
    )?;
    if changed != 1 {
        return Err(DbError::Conflict {
            code: "approval_not_pending_or_expired",
            message: format!("Approval {aid} cannot be approved (status={})", row.status),
        });
    }
    let seq = append_event_on_conn(
        tx,
        None,
        "bot.approval.approved",
        &json!({
            "approvalId": aid,
            "botId": row.bot_id,
            "runId": row.run_id,
            "actionId": row.action_id,
            "approvedBy": act_by
        }),
    )?;
    Ok(json!({
        "ok": true,
        "seq": seq,
        "approvalId": aid,
        "botId": row.bot_id,
        "runId": row.run_id,
        "actionId": row.action_id,
        "actionClass": row.action_class,
        "payloadSha256": row.payload_sha256,
        "policyEpoch": live_epoch,
        "status": "approved",
        "approvedAt": now,
        "approvedBy": act_by
    }))
}

impl DeskDb {
    /// Returns the current emergency-stop flag and its last update timestamp.
    pub fn get_estop(&self) -> Result<(bool, i64), DbError> {
        let (enabled, updated_at, _) = self.get_estop_state()?;
        Ok((enabled, updated_at))
    }

    /// Returns the strictly monotonic emergency-stop epoch counter.
    pub fn get_estop_epoch(&self) -> Result<i64, DbError> {
        self.with_conn(estop_epoch_on_conn)
    }

    /// Returns `(enabled, updated_at, estop_epoch)` consistently from `desk_flags`.
    pub fn get_estop_state(&self) -> Result<(bool, i64, i64), DbError> {
        self.with_conn(|conn| {
            let row: Option<(String, i64)> = conn
                .query_row(
                    "SELECT value, updated_at FROM desk_flags WHERE key = 'estop' LIMIT 1",
                    [],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()?;
            let epoch = estop_epoch_on_conn(conn)?;
            match row {
                Some((v, ts)) => Ok((matches!(v.as_str(), "1" | "true" | "on"), ts, epoch)),
                None => Ok((false, 0, epoch)),
            }
        })
    }

    pub fn set_estop_with_expired_approvals(
        &self,
        enabled: bool,
    ) -> Result<(Value, Vec<String>), DbError> {
        let now = now_millis();
        let now_rfc = chrono::Utc::now().to_rfc3339();
        let val = if enabled { "true" } else { "false" };
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let next_epoch = estop_epoch_on_conn(tx)? + 1;
                tx.execute(
                    "INSERT INTO desk_flags (key, value, updated_at) VALUES ('estop', ?1, ?2) \
                     ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
                    params![val, now],
                )?;
                tx.execute(
                    "INSERT INTO desk_flags (key, value, updated_at) VALUES ('estop_epoch', ?1, ?2) \
                     ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
                    params![next_epoch.to_string(), now],
                )?;
                let mut expired_tool_approval_ids = Vec::new();
                if enabled {
                    tx.execute(
                        "UPDATE bots SET state = 'estopped', updated_at = ?1 WHERE state = 'active'",
                        [now],
                    )?;
                    tx.execute(
                        "UPDATE bot_runs SET state = 'ESTOPPED', updated_at = ?1, finished_at = COALESCE(finished_at, ?1) \
                         WHERE state IN ('QUEUED','PRECHECK','RUNNING','WAITING_APPROVAL','WAITING_HUMAN_WALL','WAITING_DELEGATION')",
                        [now],
                    )?;
                    tx.execute(
                        "UPDATE bot_approvals SET status = 'void' WHERE status IN ('pending', 'approved')",
                        [],
                    )?;
                    tx.execute(
                        "UPDATE bot_pending_actions SET status = 'denied', updated_at = ?1 WHERE status = 'waiting'",
                        [now],
                    )?;
                    tx.execute(
                        "UPDATE outbound_send_approvals SET status = 'rejected' WHERE status = 'pending'",
                        [],
                    )?;
                    crate::personal_connections::actions::revoke_pending_personal_actions_on_estop_on_tx(
                        tx, now,
                    )?;
                    let expired_rows =
                        crate::session_tool_approvals::expire_pending_session_tool_approvals_on_conn(
                            tx,
                            true,
                            "estop_active",
                            &now_rfc,
                        )?;
                    for rec in &expired_rows {
                        let payload =
                            crate::session_tool_approvals::session_tool_approval_resolved_event_payload(
                                rec,
                            );
                        append_event_on_conn(
                            tx,
                            Some(&rec.session_id),
                            "session.tool_approval.resolved",
                            &payload,
                        )?;
                        expired_tool_approval_ids.push(rec.approval_id.clone());
                    }
                } else {
                    tx.execute(
                        "UPDATE bots SET state = 'active', updated_at = ?1 WHERE state = 'estopped'",
                        [now],
                    )?;
                }
                let seq = append_event_on_conn(
                    tx,
                    None,
                    "bots.estop.updated",
                    &json!({ "estop": enabled, "active": enabled, "estopEpoch": next_epoch }),
                )?;
                let _ = append_schedule_updated_on_conn(
                    tx,
                    &ScheduleUpdatedEvent {
                        action: "estop",
                        bot_id: None,
                        routine_id: None,
                        run_id: None,
                        paused: None,
                        estop: Some(enabled),
                    },
                )?;
                Ok((
                    json!({
                        "ok": true,
                        "estop": enabled,
                        "active": enabled,
                        "estopEpoch": next_epoch,
                        "updatedAt": now,
                        "seq": seq,
                    }),
                    expired_tool_approval_ids,
                ))
            })
        })
    }

    /// Toggles Desk emergency stop and monotonically increments `estop_epoch` within the same write transaction.
    pub fn set_estop(&self, enabled: bool) -> Result<Value, DbError> {
        self.set_estop_with_expired_approvals(enabled)
            .map(|(v, _)| v)
    }

    pub fn create_bot(&self, input: &Value) -> Result<Value, DbError> {
        self.create_bot_with_actor(input, "desktop_owner:local")
    }

    pub fn create_bot_with_actor(&self, input: &Value, actor: &str) -> Result<Value, DbError> {
        let bot_id =
            self.with_conn(|conn| with_write_tx(conn, |tx| create_bot_on_tx(tx, input, actor)))?;
        self.get_bot(&bot_id)
    }

    pub fn update_bot(&self, bot_id: &str, patch: &Value) -> Result<Value, DbError> {
        self.update_bot_with_actor(bot_id, patch, "desktop_owner:local", true)
    }

    pub fn update_bot_with_actor(
        &self,
        bot_id: &str,
        patch: &Value,
        actor: &str,
        is_owner: bool,
    ) -> Result<Value, DbError> {
        let settings = BotChatSettingsPatch::parse(patch)?;
        let parsed_approval_level = parse_bot_approval_mode(patch)?;
        let avatar_seed_patch = parse_optional_clean_patch_text(
            patch,
            &["avatarSeed", "avatar_seed"],
            "invalid_avatar_seed",
            "avatarSeed",
        )?;
        let exec_host_patch = parse_optional_clean_patch_text(
            patch,
            &["execHostId", "exec_host_id"],
            "invalid_exec_host_id",
            "execHostId",
        )?;
        let current = self.get_bot(bot_id)?;
        let bid = current
            .get("botId")
            .and_then(Value::as_str)
            .unwrap_or(bot_id)
            .to_string();
        let mut binding_switch: Option<(&str, i64)> = None;
        if let Some(new_binding) = patch
            .get("bindingId")
            .or_else(|| patch.get("binding_id"))
            .and_then(Value::as_str)
        {
            let expected_gen = patch
                .get("expectedBindingGeneration")
                .or_else(|| patch.get("expected_binding_generation"))
                .and_then(Value::as_i64)
                .ok_or_else(|| DbError::InvalidInput {
                    code: "expected_binding_generation_required",
                    message: "Switching binding requires expectedBindingGeneration".to_string(),
                })?;
            if patch.as_object().is_some_and(|m| {
                m.keys().all(|k| {
                    matches!(
                        k.as_str(),
                        "bindingId"
                            | "binding_id"
                            | "expectedBindingGeneration"
                            | "expected_binding_generation"
                    )
                })
            }) {
                return self.switch_bot_binding_as(
                    &bid,
                    new_binding,
                    expected_gen,
                    (!is_owner).then(|| actor.trim()),
                );
            }
            binding_switch = Some((
                validate_binding_switch_input(new_binding, expected_gen)?,
                expected_gen,
            ));
        }
        let refreshed = current;
        let display_name = patch
            .get("displayName")
            .and_then(Value::as_str)
            .map(ToString::to_string)
            .unwrap_or_else(|| {
                refreshed
                    .get("displayName")
                    .and_then(Value::as_str)
                    .unwrap_or("Bot")
                    .to_string()
            });
        let role = patch
            .get("role")
            .and_then(Value::as_str)
            .map(ToString::to_string)
            .unwrap_or_else(|| {
                refreshed
                    .get("role")
                    .and_then(Value::as_str)
                    .unwrap_or("assistant")
                    .to_string()
            });
        let state = patch
            .get("state")
            .and_then(Value::as_str)
            .filter(|s| matches!(*s, "active" | "paused" | "estopped" | "archived"))
            .unwrap_or_else(|| {
                refreshed
                    .get("state")
                    .and_then(Value::as_str)
                    .unwrap_or("active")
            })
            .to_string();
        let autonomy_level = patch
            .get("autonomyLevel")
            .and_then(Value::as_i64)
            .or(parsed_approval_level)
            .unwrap_or_else(|| {
                refreshed
                    .get("autonomyLevel")
                    .and_then(Value::as_i64)
                    .unwrap_or(0)
            })
            .clamp(0, 3);
        let avatar_seed = match avatar_seed_patch {
            Some(next) => next,
            None => refreshed
                .get("avatarSeed")
                .and_then(Value::as_str)
                .map(ToString::to_string),
        };
        let exec_host_id = match exec_host_patch.as_ref() {
            Some(next) => next.clone(),
            None => refreshed
                .get("execHostId")
                .and_then(Value::as_str)
                .map(ToString::to_string),
        };
        let now = now_millis();
        let wants_workspace_write = settings.write_mode == Some(Some("workspace_write"));
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                if let Some((target_binding, expected_gen)) = binding_switch {
                    switch_bot_binding_on_tx(tx, &bid, target_binding, expected_gen, now)?;
                }
                if state == "active" && is_estop_on_conn(tx)? {
                    return Err(DbError::Forbidden {
                        code: "estop_active",
                        message: "Desk emergency stop is active.".to_string(),
                    });
                }
                if exec_host_patch.is_some()
                    && let Some(ref host_id) = exec_host_id
                {
                    validate_bot_exec_host_assignment_on_conn(tx, host_id)?;
                }
                if wants_workspace_write {
                    let flag_locked: bool = tx
                        .query_row(
                            "SELECT value FROM desk_flags WHERE key = ?1 LIMIT 1",
                            [format!("bot_write_mode_locked:{bid}")],
                            |r| r.get::<_, String>(0),
                        )
                        .optional()?
                        .is_some_and(|v| v.trim() == "1");
                    if flag_locked || should_force_bot_read_only_on_create(patch) {
                        return Err(DbError::Forbidden {
                            code: "bot_write_mode_locked",
                            message: "Imported or safe-tier locked bots cannot enable workspace_write"
                                .to_string(),
                        });
                    }
                }
                tx.execute(
                    "UPDATE bots SET display_name = ?2, role = ?3, state = ?4, \
                     autonomy_level = ?5, avatar_seed = ?6, exec_host_id = ?7, \
                     policy_epoch = policy_epoch + 1, updated_at = ?8 \
                     WHERE bot_id = ?1",
                    params![
                        bid,
                        display_name,
                        role,
                        state,
                        autonomy_level,
                        avatar_seed,
                        exec_host_id,
                        now
                    ],
                )?;
                tx.execute(
                    "UPDATE bot_approvals SET status = 'void' WHERE bot_id = ?1 AND status IN ('pending', 'approved')",
                    [&bid],
                )?;
                if state != "active" {
                    tx.execute(
                        "UPDATE bot_pending_actions SET status = 'denied', updated_at = ?2 \
                         WHERE bot_id = ?1 AND status = 'waiting'",
                        params![bid, now],
                    )?;
                }
                settings.persist(tx, &bid, now)?;
                let touches_write_mode =
                    patch.get("writeMode").is_some() || patch.get("write_mode").is_some();
                let touches_exec_scope = touches_write_mode
                    || patch.get("projectId").is_some()
                    || patch.get("project_id").is_some()
                    || patch.get("instructions").is_some()
                    || patch.get("instructionsMd").is_some()
                    || patch.get("instructions_md").is_some()
                    || patch.get("toolProfile").is_some()
                    || patch.get("tool_profile").is_some()
                    || patch.get("bindingId").is_some()
                    || patch.get("binding_id").is_some();
                if (is_owner && touches_write_mode) || (!is_owner && touches_exec_scope) {
                    crate::write::set_policy_flag_on_tx(
                        tx,
                        &format!("bot_write_mode_actor:{bid}"),
                        actor.trim(),
                        now,
                    )?;
                }
                let reactivating = refreshed.get("state").and_then(Value::as_str) == Some("archived");
                if binding_switch.is_some()
                    || (state != "archived"
                        && (reactivating
                            || settings.subagent_config.is_some()
                            || settings.harness.is_some()
                            || settings.account_id.is_some()))
                {
                    ensure_bot_channel_bindings_allow_auth_on_conn(tx, self.data_dir(), &bid)?;
                }
                let action = if state == "archived" {
                    "archived"
                } else {
                    "updated"
                };
                append_event_on_conn(
                    tx,
                    None,
                    "bot.updated",
                    &json!({ "botId": bid, "state": state, "action": action }),
                )?;
                if state == "archived" {
                    append_schedule_updated_on_conn(
                        tx,
                        &ScheduleUpdatedEvent {
                            action: "bot_archived",
                            bot_id: Some(&bid),
                            routine_id: None,
                            run_id: None,
                            paused: None,
                            estop: None,
                        },
                    )?;
                }
                Ok(())
            })
        })?;
        self.get_bot(&bid)
    }

    pub fn archive_bot(&self, bot_id: &str) -> Result<Value, DbError> {
        self.update_bot(bot_id, &json!({ "state": "archived" }))
    }

    pub fn create_bot_run(
        &self,
        bot_id: &str,
        input: &Value,
        initiator_kind: crate::write_usage::UsageInitiatorKind,
    ) -> Result<Value, DbError> {
        let bot = self.get_bot(bot_id)?;
        let bid = bot
            .get("botId")
            .and_then(Value::as_str)
            .unwrap_or(bot_id)
            .to_string();
        let bot_state = bot.get("state").and_then(Value::as_str).unwrap_or("active");
        if bot_state == "archived" {
            return Err(DbError::Conflict {
                code: "bot_archived",
                message: format!("Bot {bid} is archived"),
            });
        }
        if let Some(reason) = af_protocol::policy::stop_decision(&af_protocol::policy::StopInput {
            host_mode: af_protocol::HostMode::Normal,
            estop: bot_state.eq_ignore_ascii_case("estopped"),
            scope_paused: bot_state.eq_ignore_ascii_case("paused"),
            project_paused: false,
        }) {
            return Err(match reason {
                af_protocol::policy::PolicyDenyReason::EstopActive => DbError::Forbidden {
                    code: reason.as_str(),
                    message: format!("Bot {bid} is estopped"),
                },
                _ => DbError::Conflict {
                    code: reason.as_str(),
                    message: format!("Bot {bid} is paused"),
                },
            });
        }
        let domain = input
            .get("domain")
            .and_then(Value::as_str)
            .filter(|d| {
                matches!(
                    *d,
                    "research"
                        | "browser_ops"
                        | "studio"
                        | "inbox"
                        | "calendar"
                        | "finance"
                        | "crm"
                        | "hardware"
                        | "custom"
                )
            })
            .unwrap_or("custom")
            .to_string();
        let run_id = input
            .get("runId")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string)
            .unwrap_or_else(new_uuid);
        let chain_id = new_uuid();
        let policy_epoch = bot.get("policyEpoch").and_then(Value::as_i64).unwrap_or(1);
        let token_budget = input
            .get("tokenBudget")
            .and_then(Value::as_i64)
            .filter(|v| *v > 0)
            .unwrap_or(100_000);
        let initial_state = input
            .get("state")
            .and_then(Value::as_str)
            .unwrap_or("RUNNING")
            .to_string();
        let prompt = input
            .get("prompt")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let routine_id = input
            .get("routineId")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);
        let explicit_overlap_policy = input.get("overlapPolicy").and_then(Value::as_str);
        let explicit_workflow_id = input
            .get("workflowId")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);
        let trigger_source = input
            .get("triggerSource")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);
        let explicit_deep_drill = input.get("deepDrill").and_then(Value::as_bool);
        let now = now_millis();
        let step_id = new_uuid();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                ensure_not_estopped_on_conn(tx)?;
                let tx_bot = get_bot_on_conn(tx, &bid)?;
                let tx_bot_state = tx_bot
                    .get("state")
                    .and_then(Value::as_str)
                    .unwrap_or("active");
                if tx_bot_state == "archived" {
                    return Err(DbError::Conflict {
                        code: "bot_archived",
                        message: format!("Bot {bid} is archived"),
                    });
                }
                if let Some(reason) =
                    af_protocol::policy::stop_decision(&af_protocol::policy::StopInput {
                        host_mode: af_protocol::HostMode::Normal,
                        estop: tx_bot_state.eq_ignore_ascii_case("estopped"),
                        scope_paused: tx_bot_state.eq_ignore_ascii_case("paused"),
                        project_paused: false,
                    })
                {
                    return Err(match reason {
                        af_protocol::policy::PolicyDenyReason::EstopActive => DbError::Forbidden {
                            code: reason.as_str(),
                            message: format!("Bot {bid} is estopped"),
                        },
                        _ => DbError::Conflict {
                            code: reason.as_str(),
                            message: format!("Bot {bid} is paused"),
                        },
                    });
                }
                ensure_bot_exec_host_local_ready_on_conn(tx, &bid)?;
                let mut effective_state = initial_state.clone();
                let mut resolved_routine_id = routine_id.clone();
                let mut resolved_workflow_id = explicit_workflow_id.clone();
                if let Some(ref rid) = routine_id {
                    let routine_row = load_routine_cursor_meta_on_conn(tx, &bid, rid)?;
                    let routine_meta = routine_row
                        .as_ref()
                        .and_then(|(_, wm, _, _)| wm.get("routineMeta"))
                        .cloned()
                        .unwrap_or_else(|| json!({}));
                    if let Some((canonical_rid, _, _, _)) = routine_row.as_ref() {
                        resolved_routine_id = Some(canonical_rid.clone());
                    }
                    let canonical_rid = resolved_routine_id.as_deref().unwrap_or(rid);
                    let overlap_policy = normalize_routine_overlap_policy(
                        explicit_overlap_policy
                            .or_else(|| routine_meta.get("overlapPolicy").and_then(Value::as_str)),
                    );
                    if resolved_workflow_id.is_none() {
                        resolved_workflow_id = routine_meta
                            .get("workflowId")
                            .or_else(|| routine_meta.get("workflow_id"))
                            .and_then(Value::as_str)
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .map(ToString::to_string);
                    }
                    let active_run: Option<String> = tx
                        .query_row(
                            "SELECT run_id FROM bot_runs \
                             WHERE bot_id = ?1 AND routine_id = ?2 \
                               AND finished_at IS NULL \
                               AND state IN ('RUNNING', 'WAITING_APPROVAL') \
                             LIMIT 1",
                            params![bid, canonical_rid],
                            |r| r.get(0),
                        )
                        .optional()?;
                    if active_run.is_some() {
                        match overlap_policy {
                            "queue" => {
                                let queued_count: i64 = tx.query_row(
                                    "SELECT COUNT(*) FROM bot_runs \
                                     WHERE bot_id = ?1 AND routine_id = ?2 \
                                       AND finished_at IS NULL AND state = 'QUEUED'",
                                    params![bid, canonical_rid],
                                    |r| r.get(0),
                                )?;
                                if queued_count >= 16 {
                                    return Err(DbError::Conflict {
                                        code: "routine_run_queue_full",
                                        message: format!(
                                            "Routine {canonical_rid} queue limit reached"
                                        ),
                                    });
                                }
                                effective_state = "QUEUED".to_string();
                            }
                            "run_anyway" => {}
                            _ => {
                                return Err(DbError::Conflict {
                                    code: "routine_run_active",
                                    message: format!(
                                        "Routine {canonical_rid} already has an active run"
                                    ),
                                });
                            }
                        }
                    }
                    if trigger_source.as_deref() == Some("first_chat")
                        && !mark_first_chat_triggered_on_conn(tx, &bid, canonical_rid, now)?
                    {
                        return Err(DbError::Conflict {
                            code: "first_chat_already_triggered",
                            message: format!(
                                "Routine {canonical_rid} first_chat already triggered"
                            ),
                        });
                    }
                }
                tx.execute(
                    "INSERT INTO bot_runs (run_id, bot_id, domain, chain_id, routine_id, root_principal, taint, \
                     authority_ceiling, policy_epoch, state, token_budget, created_at, updated_at) \
                     VALUES (?1, ?2, ?3, ?4, ?5, 'owner', 0, 1, ?6, ?7, ?8, ?9, ?9)",
                    params![
                        run_id,
                        bid,
                        domain,
                        chain_id,
                        resolved_routine_id,
                        policy_epoch,
                        effective_state,
                        token_budget,
                        now
                    ],
                )?;
                let step_state = if effective_state == "QUEUED" {
                    "planned"
                } else {
                    "gated"
                };
                tx.execute(
                    "INSERT INTO bot_run_steps (step_id, run_id, seq, kind, action_class, side_effect, state, started_at) \
                     VALUES (?1, ?2, 1, 'llm_turn', 'write_external', 1, ?3, ?4)",
                    params![step_id, run_id, step_state, now],
                )?;
                let mut wf_run_id: Option<String> = None;
                if let Some(ref wf_id) = resolved_workflow_id {
                    let generated_wf_run_id = new_uuid();
                    let wf_status = if effective_state == "QUEUED" {
                        "PENDING"
                    } else {
                        "RUNNING"
                    };
                    let wf_state = json!({
                        "botRunId": run_id,
                        "routineId": resolved_routine_id,
                        "workflowId": wf_id,
                    });
                    let wf_state_str = serde_json::to_string(&wf_state)?;
                    let wf_sha = sha256_lower_hex(wf_state_str.as_bytes());
                    tx.execute(
                        "INSERT INTO workflow_runs (workflow_run_id, workflow_id, definition_version, \
                         definition_sha256, bot_id, status, step_count, completed_steps, current_step_index, \
                         state_seq, state_json, state_sha256, taint, authority_ceiling, policy_epoch, created_at, updated_at) \
                         VALUES (?1, ?2, 1, ?3, ?4, ?5, 1, 0, 0, 1, ?6, ?3, 0, 1, ?7, ?8, ?8)",
                        params![
                            generated_wf_run_id,
                            wf_id,
                            wf_sha,
                            bid,
                            wf_status,
                            wf_state_str,
                            policy_epoch,
                            now
                        ],
                    )?;
                    append_event_on_conn(
                        tx,
                        None,
                        "workflow.run.created",
                        &json!({
                            "workflowRunId": generated_wf_run_id,
                            "botId": bid,
                            "workflowId": wf_id,
                            "botRunId": run_id,
                            "routineId": resolved_routine_id,
                            "status": wf_status
                        }),
                    )?;
                    wf_run_id = Some(generated_wf_run_id);
                }
                let event_payload = json!({
                    "runId": run_id,
                    "botId": bid,
                    "stepId": step_id,
                    "routineId": resolved_routine_id,
                    "workflowId": resolved_workflow_id,
                    "workflowRunId": wf_run_id,
                    "state": effective_state
                });
                append_bot_run_event_on_conn(
                    tx,
                    &run_id,
                    "bot.run.started",
                    &event_payload,
                    Some(now),
                )?;
                append_event_on_conn(tx, None, "bot.run.created", &event_payload)?;
                if resolved_routine_id.is_some() {
                    if effective_state == "QUEUED" {
                        let saved_input = json!({
                            "prompt": prompt,
                            "deepDrill": explicit_deep_drill,
                            "workflowId": resolved_workflow_id,
                            "triggerSource": trigger_source,
                            "initiatorKind": initiator_kind.as_str(),
                        });
                        if let Ok(encoded) = serde_json::to_string(&saved_input) {
                            tx.execute(
                                "INSERT INTO desk_flags (key, value, updated_at) VALUES (?1, ?2, ?3) \
                                 ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
                                params![format!("routine_run_input:{run_id}"), encoded, now],
                            )?;
                        }
                    }
                    let schedule_action = if effective_state == "QUEUED" {
                        "routine_run_queued"
                    } else {
                        "routine_run_started"
                    };
                    append_schedule_updated_on_conn(
                        tx,
                        &ScheduleUpdatedEvent {
                            action: schedule_action,
                            bot_id: Some(&bid),
                            routine_id: resolved_routine_id.as_deref(),
                            run_id: Some(&run_id),
                            paused: None,
                            estop: None,
                        },
                    )?;
                }
                Ok(json!({
                    "runId": run_id,
                    "botId": bid,
                    "routineId": resolved_routine_id,
                    "workflowId": resolved_workflow_id,
                    "workflowRunId": wf_run_id,
                    "stepId": step_id,
                    "domain": domain,
                    "state": effective_state,
                    "prompt": prompt,
                    "policyEpoch": policy_epoch,
                    "createdAt": now,
                    "updatedAt": now
                }))
            })
        })
    }

    /// Transitions an unfinished bot run to a terminal state (`DONE`, `FAILED`, `CANCELLED`, or `ESTOPPED`) and appends completion events.
    pub fn finish_bot_run(
        &self,
        run_id: &str,
        terminal_state: &str,
        error_summary: Option<&str>,
    ) -> Result<Value, DbError> {
        let target_state = normalize_terminal_bot_run_state(terminal_state)?;
        let sanitized_error = sanitize_bot_run_error(error_summary);
        let now = now_millis();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                struct BotRunFinishRow {
                    bot_id: String,
                    routine_id: Option<String>,
                    domain: String,
                    state: String,
                    policy_epoch: i64,
                    created_at: i64,
                    finished_at: Option<i64>,
                }
                let row: Option<BotRunFinishRow> = tx
                    .query_row(
                        "SELECT bot_id, routine_id, domain, state, policy_epoch, created_at, finished_at \
                         FROM bot_runs WHERE run_id = ?1 LIMIT 1",
                        [run_id],
                        |r| {
                            Ok(BotRunFinishRow {
                                bot_id: r.get(0)?,
                                routine_id: r.get(1)?,
                                domain: r.get(2)?,
                                state: r.get(3)?,
                                policy_epoch: r.get(4)?,
                                created_at: r.get(5)?,
                                finished_at: r.get(6)?,
                            })
                        },
                    )
                    .optional()?;
                let Some(row) = row else {
                    return Err(DbError::NotFound {
                        code: "bot_run_not_found",
                        message: format!("Bot run {run_id} not found"),
                    });
                };
                if row.finished_at.is_some() || is_terminal_bot_run_state(&row.state) {
                    return Ok(json!({
                        "runId": run_id,
                        "botId": row.bot_id,
                        "routineId": row.routine_id,
                        "domain": row.domain,
                        "state": row.state,
                        "policyEpoch": row.policy_epoch,
                        "createdAt": row.created_at,
                        "updatedAt": now,
                        "finishedAt": row.finished_at.unwrap_or(now),
                        "error": sanitized_error,
                        "alreadyTerminal": true
                    }));
                }
                tx.execute(
                    "UPDATE bot_runs SET state = ?2, updated_at = ?3, finished_at = ?3 \
                     WHERE run_id = ?1 AND finished_at IS NULL",
                    params![run_id, target_state, now],
                )?;
                let step_state = if target_state == "DONE" {
                    "succeeded"
                } else {
                    "failed"
                };
                tx.execute(
                    "UPDATE bot_run_steps SET state = ?2, ended_at = COALESCE(ended_at, ?3) \
                     WHERE run_id = ?1 AND ended_at IS NULL",
                    params![run_id, step_state, now],
                )?;
                let bot_event_type = match target_state {
                    "DONE" => "bot.run.completed",
                    "CANCELLED" => "bot.run.cancelled",
                    "ESTOPPED" => "bot.run.estopped",
                    _ => "bot.run.failed",
                };
                let event_payload = json!({
                    "runId": run_id,
                    "botId": row.bot_id,
                    "routineId": row.routine_id,
                    "state": target_state,
                    "finishedAt": now,
                    "error": sanitized_error,
                });
                append_bot_run_event_on_conn(
                    tx,
                    run_id,
                    bot_event_type,
                    &event_payload,
                    Some(now),
                )?;
                append_event_on_conn(tx, None, bot_event_type, &event_payload)?;
                finalize_linked_workflow_runs_on_conn(tx, &row.bot_id, run_id, target_state, now)?;
                if row.routine_id.is_some() {
                    let schedule_action = if target_state == "DONE" {
                        "routine_run_completed"
                    } else {
                        "routine_run_failed"
                    };
                    append_schedule_updated_on_conn(
                        tx,
                        &ScheduleUpdatedEvent {
                            action: schedule_action,
                            bot_id: Some(&row.bot_id),
                            routine_id: row.routine_id.as_deref(),
                            run_id: Some(run_id),
                            paused: None,
                            estop: None,
                        },
                    )?;
                }
                if target_state == "FAILED"
                    && let Some(routine_id) = row.routine_id.as_deref()
                {
                    notify_repeated_routine_failure_on_conn(
                        tx,
                        &row.bot_id,
                        routine_id,
                        sanitized_error.as_deref(),
                    )?;
                }
                Ok(json!({
                    "runId": run_id,
                    "botId": row.bot_id,
                    "routineId": row.routine_id,
                    "domain": row.domain,
                    "state": target_state,
                    "policyEpoch": row.policy_epoch,
                    "createdAt": row.created_at,
                    "updatedAt": now,
                    "finishedAt": now,
                    "error": sanitized_error
                }))
            })
        })
    }

    pub fn create_bot_approval(
        &self,
        bot_id: &str,
        run_id: &str,
        step_or_action_id: &str,
        action_class: &str,
        channel: Option<&str>,
    ) -> Result<Value, DbError> {
        let payload_sha =
            sha256_lower_hex(format!("{bot_id}:{run_id}:{step_or_action_id}").as_bytes());
        let cls = match action_class {
            "read_local"
            | "read_remote_verified"
            | "read_remote"
            | "draft_local"
            | "write_scoped"
            | "write_external"
            | "send"
            | "financial"
            | "destructive"
            | "bot_contact"
            | "credential_fill"
            | "af_delegate"
            | "deliverable_signoff"
            | "resume_run" => action_class,
            _ => "write_external",
        };
        let ttl_sec = if matches!(cls, "financial" | "destructive") {
            HIGH_RISK_APPROVAL_TTL_SEC
        } else {
            GENERAL_APPROVAL_TTL_SEC
        };
        self.create_bot_approval_bound(CreateBotApprovalBoundInput {
            bot_id,
            run_id,
            action_id: step_or_action_id,
            action_class: cls,
            reversible: false,
            tainted: true,
            payload_sha256: &payload_sha,
            ttl_sec,
            channel,
        })
    }

    pub fn create_bot_approval_bound(
        &self,
        input: CreateBotApprovalBoundInput<'_>,
    ) -> Result<Value, DbError> {
        let now = now_millis();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| create_bot_approval_bound_on_tx(tx, &input, now))
        })
    }

    pub fn consume_bot_approval_cas(
        &self,
        input: ConsumeBotApprovalInput<'_>,
    ) -> Result<Value, DbError> {
        self.consume_bot_approval_with_intent(input, None)
    }

    pub fn consume_bot_approval_cas_unsigned(
        &self,
        input: ConsumeBotApprovalInput<'_>,
    ) -> Result<Value, DbError> {
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                if input.decision != "deny" {
                    reject_unsigned_high_risk_approval_on_tx(tx, input.bot_id, input.approval_id)?;
                }
                Self::consume_bot_approval_on_tx(tx, &input, None, false)
            })?
        })
    }

    pub fn consume_bot_approval_with_intent(
        &self,
        input: ConsumeBotApprovalInput<'_>,
        intent_spec: Option<RecordToolIntentInput<'_>>,
    ) -> Result<Value, DbError> {
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                Self::consume_bot_approval_on_tx(tx, &input, intent_spec.as_ref(), false)
            })?
        })
    }

    pub(crate) fn consume_bot_approval_on_tx(
        tx: &Connection,
        input: &ConsumeBotApprovalInput<'_>,
        intent_spec: Option<&RecordToolIntentInput<'_>>,
        require_approved: bool,
    ) -> Result<Result<Value, DbError>, DbError> {
        if input
            .channel
            .is_some_and(|ch| ch.eq_ignore_ascii_case("email"))
        {
            return Err(DbError::Forbidden {
                code: "email_approval_channel_forbidden",
                message: "Approvals over email channel are forbidden".to_string(),
            });
        }
        let aid = input.approval_id.to_string();
        let bid_input = input.bot_id.to_string();
        let dec = input.decision.to_string();
        if !matches!(dec.as_str(), "approve" | "deny") {
            return Err(DbError::InvalidInput {
                code: "invalid_decision",
                message: "decision must be 'approve' or 'deny'".to_string(),
            });
        }
        let rid = input.run_id.map(ToString::to_string);
        let sid = input.step_id.map(ToString::to_string);
        let exp_sha = input.expected_payload_sha256.map(ToString::to_string);
        let exp_epoch = input.expected_policy_epoch;
        let act_by = input.actor.to_string();
        let now = now_millis();

        if require_approved
            && (rid.is_none() || sid.is_none() || exp_sha.is_none() || exp_epoch.is_none())
        {
            return Err(DbError::InvalidInput {
                code: "approval_binding_incomplete",
                message: "runId, stepId, payloadSha256 and policyEpoch are all required"
                    .to_string(),
            });
        }

        if let Some(spec) = intent_spec {
            inspect_text_clean(spec.turn_key)?;
            inspect_text_clean(spec.tool_name)?;
        }

        ensure_not_estopped_on_conn(tx)?;
        struct ExistingApproval {
            bot_id: String,
            run_id: String,
            action_id: String,
            action_class: String,
            payload_sha256: String,
            policy_epoch: i64,
            status: String,
            channel: Option<String>,
        }
        let existing: Option<ExistingApproval> = tx
            .query_row(
                "SELECT bot_id, run_id, action_id, action_class, payload_sha256, policy_epoch, status, channel \
                 FROM bot_approvals WHERE approval_id = ?1 LIMIT 1",
                [&aid],
                |r| {
                    Ok(ExistingApproval {
                        bot_id: r.get(0)?,
                        run_id: r.get(1)?,
                        action_id: r.get(2)?,
                        action_class: r.get(3)?,
                        payload_sha256: r.get(4)?,
                        policy_epoch: r.get(5)?,
                        status: r.get(6)?,
                        channel: r.get(7)?,
                    })
                },
            )
            .optional()?;
        let Some(ExistingApproval {
            bot_id: row_bot_id,
            run_id: row_run_id,
            action_id: row_action_id,
            action_class: row_action_class,
            payload_sha256: row_payload_sha,
            policy_epoch: row_policy_epoch,
            status: row_status,
            channel: row_channel,
        }) = existing
        else {
            return Err(DbError::NotFound {
                code: "approval_not_found",
                message: format!("Approval {aid} not found"),
            });
        };
        if !bid_input.is_empty() && row_bot_id != bid_input {
            return Err(DbError::Conflict {
                code: "approval_bot_mismatch",
                message: "Approval does not belong to requested bot".to_string(),
            });
        }
        let pending_tool: Option<String> = tx
            .query_row(
                "SELECT tool_name FROM bot_pending_actions WHERE approval_id = ?1 LIMIT 1",
                [&aid],
                |r| r.get(0),
            )
            .optional()?;
        let reserved_match = pending_tool
            .as_deref()
            .and_then(lookup_reserved_host_tool)
            .or_else(|| lookup_reserved_host_tool(&row_action_id));
        if reserved_match.is_some() {
            let _ = tx.execute(
                "UPDATE bot_approvals SET status = 'denied', approved_by = ?2 WHERE approval_id = ?1",
                params![aid, act_by],
            );
            let _ = tx.execute(
                "UPDATE bot_pending_actions SET status = 'denied', updated_at = ?2 WHERE approval_id = ?1",
                params![aid, now],
            );
            return Ok(Err(DbError::Conflict {
                code: "reserved_tool_not_parkable",
                message: "Reserved host tools cannot be parked or executed via approvals"
                    .to_string(),
            }));
        }
        if row_channel
            .as_deref()
            .is_some_and(|c| c.eq_ignore_ascii_case("email"))
        {
            return Err(DbError::Forbidden {
                code: "email_approval_channel_forbidden",
                message: "Approvals over email channel are forbidden".to_string(),
            });
        }
        let (bot_state, live_epoch, live_binding_gen): (String, i64, i64) = tx
            .query_row(
                "SELECT state, policy_epoch, binding_generation FROM bots WHERE bot_id = ?1 LIMIT 1",
                [&row_bot_id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()?
            .ok_or_else(|| DbError::NotFound {
                code: "bot_not_found",
                message: format!("Bot {row_bot_id} not found"),
            })?;
        if bot_state != "active" {
            return Err(DbError::Conflict {
                code: "bot_not_active",
                message: format!("Bot {row_bot_id} is not active (state={bot_state})"),
            });
        }

        if dec == "deny" {
            let changed = tx.execute(
                "UPDATE bot_approvals SET status = 'denied', approved_by = ?2 \
                 WHERE approval_id = ?1 AND status = 'pending' \
                 AND policy_epoch = ?3 \
                 AND (?4 IS NULL OR payload_sha256 = ?4) \
                 AND (?5 IS NULL OR policy_epoch = ?5)",
                params![aid, act_by, live_epoch, exp_sha, exp_epoch],
            )?;
            if changed != 1 {
                return Err(DbError::Conflict {
                    code: "approval_already_consumed",
                    message: format!(
                        "Approval {aid} already decided or mismatched (status={row_status})"
                    ),
                });
            }
            let _ = tx.execute(
                "UPDATE bot_runs SET state = 'CANCELLED', updated_at = ?2, finished_at = ?2 WHERE run_id = ?1",
                params![row_run_id, now],
            );
            let _ = tx.execute(
                "UPDATE bot_pending_actions SET status = 'denied', updated_at = ?2 WHERE approval_id = ?1 AND status = 'waiting'",
                params![aid, now],
            );
            append_event_on_conn(
                tx,
                None,
                "bot.approval.denied",
                &json!({ "approvalId": aid, "botId": row_bot_id, "runId": row_run_id }),
            )?;
            return Ok(Ok(json!({
                "ok": true,
                "approvalId": aid,
                "botId": row_bot_id,
                "runId": row_run_id,
                "actionId": row_action_id,
                "status": "denied"
            })));
        }

        if live_epoch != row_policy_epoch {
            return Err(DbError::Conflict {
                code: "approval_epoch_mismatch",
                message: format!(
                    "Approval {aid} epoch {row_policy_epoch} does not match live bot epoch {live_epoch}"
                ),
            });
        }

        let bound_run_id = rid.as_deref().unwrap_or(&row_run_id);
        let bound_action_id = sid.as_deref().unwrap_or(&row_action_id);
        let bound_sha = exp_sha.as_deref().unwrap_or(&row_payload_sha);
        let bound_epoch = exp_epoch.unwrap_or(live_epoch);

        if let Some(spec) = intent_spec {
            if spec.bot_id != row_bot_id {
                return Err(DbError::Conflict {
                    code: "tool_intent_bot_mismatch",
                    message: "Tool intent botId mismatches approval".to_string(),
                });
            }
            if spec.action_class.as_str() != row_action_class {
                return Err(DbError::Conflict {
                    code: "tool_intent_class_mismatch",
                    message: "Tool intent actionClass mismatches approval".to_string(),
                });
            }
            if spec.payload_sha256 != row_payload_sha {
                return Err(DbError::Conflict {
                    code: "tool_intent_payload_mismatch",
                    message: "Tool intent payloadSha256 mismatches approval".to_string(),
                });
            }
            if spec.policy_epoch != live_epoch || spec.binding_generation != live_binding_gen {
                return Err(DbError::Conflict {
                    code: "tool_intent_generation_mismatch",
                    message: "Tool intent epoch or bindingGeneration is stale".to_string(),
                });
            }
        }

        let pending_action = load_and_verify_pending_action_on_tx(
            tx,
            &aid,
            &row_action_class,
            &row_payload_sha,
            live_epoch,
        )?;
        if let Some((ref pending_tool_name, ref args_json)) = pending_action {
            let parsed_args: Value =
                serde_json::from_str(args_json).map_err(|err| DbError::InvalidInput {
                    code: "invalid_args",
                    message: format!("Pending action argsJson is invalid JSON: {err}"),
                })?;
            validate_tool_args_against_schema(pending_tool_name, &parsed_args, None)?;
        }

        let changed = tx.execute(
            "UPDATE bot_approvals \
             SET status = 'consumed', approved_at = COALESCE(approved_at, ?1), consumed_at = ?1, approved_by = ?2 \
             WHERE approval_id = ?3 AND bot_id = ?4 AND run_id = ?5 AND action_id = ?6 \
             AND action_class = ?7 AND payload_sha256 = ?8 AND policy_epoch = ?9 \
             AND (status = 'approved' OR (?10 = 0 AND status = 'pending')) \
                 AND consumed_at IS NULL AND expires_at > ?1",
            params![
                now,
                act_by,
                aid,
                row_bot_id,
                bound_run_id,
                bound_action_id,
                row_action_class,
                bound_sha,
                bound_epoch,
                i64::from(require_approved)
            ],
        )?;
        if changed != 1 {
            return Err(DbError::Conflict {
                code: "approval_already_consumed_or_mismatched",
                message: format!("Approval {aid} cannot be consumed (status={row_status})"),
            });
        }

        let recorded_call_id = if let Some(spec) = intent_spec {
            Some(insert_tool_intent_on_conn(tx, spec, now)?)
        } else if let Some(cls) = ActionClass::parse(&row_action_class) {
            let pending_tool: Option<String> = tx
                .query_row(
                    "SELECT tool_name FROM bot_pending_actions WHERE approval_id = ?1 LIMIT 1",
                    [&aid],
                    |r| r.get(0),
                )
                .optional()?;
            let matched_step_id: Option<String> = tx
                .query_row(
                    "SELECT step_id FROM bot_run_steps WHERE step_id = ?1 LIMIT 1",
                    [bound_action_id],
                    |r| r.get(0),
                )
                .optional()?
                .or_else(|| {
                    tx.query_row(
                        "SELECT step_id FROM bot_run_steps WHERE run_id = ?1 AND input_sha256 = ?2 ORDER BY seq DESC LIMIT 1",
                        params![bound_run_id, row_payload_sha],
                        |r| r.get(0),
                    )
                    .optional()
                    .ok()
                    .flatten()
                });
            if matched_step_id.is_some() || !is_side_effect_action_class(cls) {
                let tool_name = pending_tool.unwrap_or_else(|| row_action_id.clone());
                let schema_sha = sha256_lower_hex(tool_name.as_bytes());
                let turn_key = format!("apr:{aid}");
                let cid = insert_tool_intent_on_conn(
                    tx,
                    &RecordToolIntentInput {
                        call_id: None,
                        bot_id: &row_bot_id,
                        turn_key: &turn_key,
                        slot: 0,
                        step_id: matched_step_id.as_deref(),
                        tool_name: &tool_name,
                        action_class: cls,
                        route: ToolRoute::Host,
                        schema_sha256: &schema_sha,
                        payload_sha256: &row_payload_sha,
                        policy_epoch: live_epoch,
                        binding_generation: live_binding_gen,
                    },
                    now,
                )?;
                Some(cid)
            } else {
                None
            }
        } else {
            None
        };

        let _ = tx.execute(
            "UPDATE bot_pending_actions SET status = 'executed', updated_at = ?2 WHERE approval_id = ?1 AND status = 'waiting'",
            params![aid, now],
        );
        let _ = tx.execute(
            "UPDATE bot_runs SET state = 'RUNNING', updated_at = ?2 WHERE run_id = ?1 AND state = 'WAITING_APPROVAL'",
            params![row_run_id, now],
        );
        let seq = append_event_on_conn(
            tx,
            None,
            "bot.approval.consumed",
            &json!({
                "approvalId": aid,
                "botId": row_bot_id,
                "runId": row_run_id,
                "actionId": row_action_id,
                "callId": recorded_call_id
            }),
        )?;
        Ok(Ok(json!({
            "ok": true,
            "seq": seq,
            "approvalId": aid,
            "botId": row_bot_id,
            "runId": row_run_id,
            "actionId": row_action_id,
            "actionClass": row_action_class,
            "payloadSha256": row_payload_sha,
            "policyEpoch": live_epoch,
            "bindingGeneration": live_binding_gen,
            "callId": recorded_call_id,
            "status": "consumed",
            "consumedAt": now
        })))
    }

    pub fn approve_bot_approval_only(
        &self,
        bot_id: &str,
        approval_id: &str,
        actor: &str,
    ) -> Result<Value, DbError> {
        let now = now_millis();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                approve_bot_approval_only_on_tx(tx, bot_id, approval_id, actor, now)
            })
        })
    }

    pub fn approve_bot_approval_only_unsigned(
        &self,
        bot_id: &str,
        approval_id: &str,
        actor: &str,
    ) -> Result<Value, DbError> {
        let now = now_millis();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                reject_unsigned_high_risk_approval_on_tx(tx, bot_id, approval_id)?;
                approve_bot_approval_only_on_tx(tx, bot_id, approval_id, actor, now)
            })
        })
    }

    pub fn consume_approved_bot_approval_once(
        &self,
        bot_id: &str,
        approval_id: &str,
        expected_action_class: &str,
        expected_payload_sha256: &str,
        expected_policy_epoch: i64,
        actor: &str,
    ) -> Result<Value, DbError> {
        if !valid_hex(expected_payload_sha256, 64) {
            return Err(DbError::InvalidInput {
                code: "invalid_payload_sha256",
                message: "expectedPayloadSha256 must be 64 lowercase hex characters".to_string(),
            });
        }
        if expected_policy_epoch < 1 {
            return Err(DbError::InvalidInput {
                code: "invalid_policy_epoch",
                message: "expectedPolicyEpoch must be >= 1".to_string(),
            });
        }
        let trimmed_actor = actor.trim();
        if trimmed_actor.is_empty() {
            return Err(DbError::InvalidInput {
                code: "invalid_actor",
                message: "actor must be non-empty".to_string(),
            });
        }
        inspect_text_clean(trimmed_actor)?;

        let aid = approval_id.to_string();
        let bid_input = bot_id.to_string();
        let exp_sha = expected_payload_sha256.to_string();
        let act_by = trimmed_actor.to_string();
        let now = now_millis();

        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                ensure_not_estopped_on_conn(tx)?;
                if aid.starts_with("pa_appr_") {
                    return Err(DbError::Forbidden {
                        code: "personal_action_approval_required",
                        message:
                            "Personal action approvals must be decided via /api/personal-connections/actions"
                                .to_string(),
                    });
                }
                struct ApprovalRow {
                    bot_id: String,
                    run_id: String,
                    action_id: String,
                    action_class: String,
                    payload_sha256: String,
                    policy_epoch: i64,
                    status: String,
                    channel: Option<String>,
                    approved_by: Option<String>,
                }
                let existing: Option<ApprovalRow> = tx
                    .query_row(
                        "SELECT bot_id, run_id, action_id, action_class, payload_sha256, policy_epoch, status, channel, approved_by \
                         FROM bot_approvals WHERE approval_id = ?1 LIMIT 1",
                        [&aid],
                        |r| {
                            Ok(ApprovalRow {
                                bot_id: r.get(0)?,
                                run_id: r.get(1)?,
                                action_id: r.get(2)?,
                                action_class: r.get(3)?,
                                payload_sha256: r.get(4)?,
                                policy_epoch: r.get(5)?,
                                status: r.get(6)?,
                                channel: r.get(7)?,
                                approved_by: r.get(8)?,
                            })
                        },
                    )
                    .optional()?;
                let Some(row) = existing else {
                    return Err(DbError::NotFound {
                        code: "approval_not_found",
                        message: format!("Approval {aid} not found"),
                    });
                };
                if !bid_input.is_empty() {
                    let resolved_bid = get_bot_on_conn(tx, &bid_input)
                        .ok()
                        .and_then(|b| b.get("botId").and_then(Value::as_str).map(ToString::to_string))
                        .unwrap_or_else(|| bid_input.clone());
                    if row.bot_id != resolved_bid {
                        return Err(DbError::Conflict {
                            code: "approval_bot_mismatch",
                            message: "Approval does not belong to requested bot".to_string(),
                        });
                    }
                }
                if row
                    .channel
                    .as_deref()
                    .is_some_and(|ch| ch.eq_ignore_ascii_case("email"))
                {
                    return Err(DbError::Forbidden {
                        code: "email_approval_channel_forbidden",
                        message: "Approvals over email channel are forbidden".to_string(),
                    });
                }
                let pending_action = load_and_verify_pending_action_on_tx(
                    tx,
                    &aid,
                    &row.action_class,
                    &row.payload_sha256,
                    row.policy_epoch,
                )?;
                if pending_action
                    .as_ref()
                    .and_then(|(tool_name, _)| lookup_reserved_host_tool(tool_name))
                    .or_else(|| lookup_reserved_host_tool(&row.action_id))
                    .is_some()
                {
                    return Err(DbError::Conflict {
                        code: "reserved_tool_not_parkable",
                        message: "Reserved host tools cannot be consumed via parked approvals"
                            .to_string(),
                    });
                }
                if row.status == "pending" {
                    return Err(DbError::Conflict {
                        code: "approval_not_approved",
                        message: format!(
                            "Approval {aid} requires explicit human approval before execution"
                        ),
                    });
                }
                let (live_state, live_epoch): (String, i64) = tx
                    .query_row(
                        "SELECT state, policy_epoch FROM bots WHERE bot_id = ?1 LIMIT 1",
                        [&row.bot_id],
                        |r| Ok((r.get(0)?, r.get(1)?)),
                    )
                    .optional()?
                    .ok_or_else(|| DbError::NotFound {
                        code: "bot_not_found",
                        message: format!("Bot {} not found", row.bot_id),
                    })?;
                if live_state != "active" {
                    return Err(DbError::Conflict {
                        code: "bot_not_active",
                        message: format!("Bot {} is not active (state={live_state})", row.bot_id),
                    });
                }
                if live_epoch != row.policy_epoch || live_epoch != expected_policy_epoch {
                    return Err(DbError::Conflict {
                        code: "approval_epoch_mismatch",
                        message: format!(
                            "Approval {aid} epoch mismatch (row={}, expected={expected_policy_epoch}, live={live_epoch})",
                            row.policy_epoch
                        ),
                    });
                }
                if row.payload_sha256 != exp_sha {
                    return Err(DbError::Conflict {
                        code: "approval_payload_mismatch",
                        message: format!("Approval {aid} payloadSha256 mismatch"),
                    });
                }
                if row.action_class != expected_action_class {
                    return Err(DbError::Conflict {
                        code: "approval_action_class_mismatch",
                        message: format!(
                            "Approval {aid} actionClass '{}' does not cover '{expected_action_class}'",
                            row.action_class
                        ),
                    });
                }
                if let Some((ref pending_tool_name, ref args_json)) = pending_action {
                    let parsed_args: Value =
                        serde_json::from_str(args_json).map_err(|err| DbError::InvalidInput {
                            code: "invalid_args",
                            message: format!("Pending action argsJson is invalid JSON: {err}"),
                        })?;
                    validate_tool_args_against_schema(pending_tool_name, &parsed_args, None)?;
                }

                let changed = tx.execute(
                    "UPDATE bot_approvals \
                     SET status = 'consumed', consumed_at = ?1, approved_by = COALESCE(approved_by, ?2) \
                     WHERE approval_id = ?3 AND bot_id = ?4 AND payload_sha256 = ?5 AND policy_epoch = ?6 \
                     AND status = 'approved' AND approved_at IS NOT NULL AND consumed_at IS NULL AND expires_at > ?1",
                    params![now, act_by, aid, row.bot_id, exp_sha, live_epoch],
                )?;
                if changed != 1 {
                    return Err(DbError::Conflict {
                        code: "approval_not_approved_or_consumed",
                        message: format!(
                            "Approval {aid} cannot be consumed (status={})",
                            row.status
                        ),
                    });
                }
                let _ = tx.execute(
                    "UPDATE bot_pending_actions SET status = 'executed', updated_at = ?2 WHERE approval_id = ?1 AND status = 'waiting'",
                    params![aid, now],
                );
                let _ = tx.execute(
                    "UPDATE bot_runs SET state = 'RUNNING', updated_at = ?2 WHERE run_id = ?1 AND state = 'WAITING_APPROVAL'",
                    params![row.run_id, now],
                );
                let seq = append_event_on_conn(
                    tx,
                    None,
                    "bot.approval.consumed",
                    &json!({
                        "approvalId": aid,
                        "botId": row.bot_id,
                        "runId": row.run_id,
                        "actionId": row.action_id
                    }),
                )?;
                Ok(json!({
                    "ok": true,
                    "seq": seq,
                    "approvalId": aid,
                    "botId": row.bot_id,
                    "runId": row.run_id,
                    "actionId": row.action_id,
                    "actionClass": row.action_class,
                    "payloadSha256": row.payload_sha256,
                    "policyEpoch": live_epoch,
                    "status": "consumed",
                    "consumedAt": now,
                    "approvedBy": row.approved_by.unwrap_or(act_by)
                }))
            })
        })
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn upsert_bot_chat_turn(&self, bot_id: &str, body: &Value) -> Result<Value, DbError> {
        self.upsert_bot_chat_turn_with_initial_content(bot_id, body, None)
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn upsert_bot_chat_turn_with_initial_content(
        &self,
        bot_id: &str,
        body: &Value,
        initial_assistant_content: Option<&str>,
    ) -> Result<Value, DbError> {
        self.upsert_checked_bot_chat_turn(bot_id, body, initial_assistant_content, Ok(()))
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn upsert_checked_bot_chat_turn(
        &self,
        bot_id: &str,
        body: &Value,
        initial_assistant_content: Option<&str>,
        new_turn_admission: Result<(), DbError>,
    ) -> Result<Value, DbError> {
        self.upsert_checked_bot_chat_turn_with_hook(
            bot_id,
            body,
            initial_assistant_content,
            new_turn_admission,
            |_, _| Ok(()),
        )
    }

    pub fn resolve_default_bot_conversation_id(&self, bot_id: &str) -> Result<String, DbError> {
        let bot = self.get_bot(bot_id)?;
        let bid = bot
            .get("botId")
            .and_then(Value::as_str)
            .unwrap_or(bot_id)
            .to_string();
        self.with_conn(|conn| resolve_default_bot_conversation_id_on_conn(conn, &bid))
    }

    pub fn upsert_checked_bot_chat_turn_with_hook(
        &self,
        bot_id: &str,
        body: &Value,
        initial_assistant_content: Option<&str>,
        new_turn_admission: Result<(), DbError>,
        on_accept: impl FnOnce(&Connection, &str) -> Result<(), DbError>,
    ) -> Result<Value, DbError> {
        let bot = self.get_bot(bot_id)?;
        let bid = bot
            .get("botId")
            .and_then(Value::as_str)
            .unwrap_or(bot_id)
            .to_string();
        let explicit_conv_id = body
            .get("conversationId")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);
        let client_msg_id = body
            .get("clientMessageId")
            .and_then(Value::as_str)
            .map(ToString::to_string);
        let content = body
            .get("content")
            .or_else(|| body.get("message"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let initial_tool_events = body
            .get("toolEvents")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let initial_tool_events_json = (!initial_tool_events.is_empty())
            .then(|| serde_json::to_string(&initial_tool_events))
            .transpose()?;
        if let Some(tools_json) = initial_tool_events_json.as_deref() {
            inspect_json_str_clean(tools_json)?;
        }
        if let Some(cid) = explicit_conv_id.as_deref() {
            inspect_text_clean(cid)?;
        }
        inspect_opt_text_clean(client_msg_id.as_deref())?;
        inspect_text_clean(&content)?;
        inspect_opt_text_clean(body.get("title").and_then(Value::as_str))?;
        let now = now_millis();

        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                ensure_not_estopped_on_conn(tx)?;
                let conv_id = match explicit_conv_id.as_deref() {
                    Some(cid) => {
                        let conv_purging: bool = tx.query_row(
                            "SELECT EXISTS(SELECT 1 FROM history_purge WHERE kind = 'bot_conversation' AND owner_id = ?1)",
                            [cid],
                            |r| r.get(0),
                        )?;
                        if conv_purging {
                            return Err(DbError::NotFound {
                                code: "conversation_not_found",
                                message: format!("Conversation {cid} is queued for purge"),
                            });
                        }
                        cid.to_string()
                    }
                    None => {
                        let resolved = resolve_default_bot_conversation_id_on_conn(tx, &bid)?;
                        inspect_text_clean(&resolved)?;
                        resolved
                    }
                };
                if let Some(cmid) = client_msg_id.as_deref()
                    && let Some(dup_payload) =
                        load_duplicate_bot_chat_turn_on_conn(tx, &bid, cmid, true)?
                {
                    return Ok(dup_payload);
                }
                new_turn_admission?;
                let changed = upsert_bot_conversation_with_floor_on_conn(
                    tx,
                    &conv_id,
                    &bid,
                    body.get("title").and_then(Value::as_str),
                    now,
                    true,
                )?;
                if changed == 0 {
                    return Err(DbError::Conflict {
                        code: "bot_conversation_mismatch",
                        message: "Conversation belongs to a different bot".to_string(),
                    });
                }
                let next_seq: i64 = tx.query_row(
                    "SELECT COALESCE(MAX(seq), 0) + 1 FROM bot_chat_messages WHERE conversation_id = ?1",
                    [&conv_id],
                    |r| r.get(0),
                )?;
                let user_mid = new_uuid();
                let assistant_mid = new_uuid();
                tx.execute(
                    "INSERT INTO bot_chat_messages (message_id, conversation_id, bot_id, seq, role, content, client_message_id, phase, created_at) \
                     VALUES (?1, ?2, ?3, ?4, 'user', ?5, ?6, ?7, ?8)",
                    params![
                        user_mid,
                        conv_id,
                        bid,
                        next_seq,
                        content,
                        client_msg_id,
                        BotMessagePhase::Done.as_str(),
                        now
                    ],
                )?;
                let reply = initial_assistant_content.map_or_else(
                    || format!("Queued for bot {bid}: {content}"),
                    str::to_owned,
                );
                tx.execute(
                    "INSERT INTO bot_chat_messages (message_id, conversation_id, bot_id, seq, role, content, tool_events_json, phase, created_at) \
                     VALUES (?1, ?2, ?3, ?4, 'assistant', ?5, ?6, ?7, ?8)",
                    params![
                        assistant_mid,
                        conv_id,
                        bid,
                        next_seq + 1,
                        reply,
                        initial_tool_events_json,
                        BotMessagePhase::Pending.as_str(),
                        now
                    ],
                )?;
                append_event_on_conn(
                    tx,
                    None,
                    "bot.chat.message",
                    &json!({ "botId": bid, "conversationId": conv_id, "messageId": user_mid }),
                )?;
                if !client_msg_id
                    .as_deref()
                    .is_some_and(|s| s.starts_with("routine:"))
                {
                    observe_first_chat_on_conn(tx, &bid, now)?;
                }
                on_accept(tx, &conv_id)?;
                Ok(build_bot_chat_turn_payload(BotChatTurnPayloadSpec {
                    bot_id: &bid,
                    conversation_id: &conv_id,
                    duplicate: false,
                    user_message_id: &user_mid,
                    user_content: &content,
                    user_seq: next_seq,
                    user_client_message_id: client_msg_id.as_deref(),
                    user_created_at: now,
                    user_content_revision: 0,
                    assistant: Some(BotChatAssistantPayload {
                        message_id: &assistant_mid,
                        content: &reply,
                        seq: next_seq + 1,
                        created_at: now,
                        content_revision: 0,
                        phase: BotMessagePhase::Pending,
                    }),
                    tool_events: &initial_tool_events,
                }))
            })
        })
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn update_bot_chat_message_content(
        &self,
        message_id: &str,
        content: &str,
        phase: BotMessagePhase,
    ) -> Result<(), DbError> {
        self.with_conn(|conn| {
            update_bot_chat_message_on_conn(conn, message_id, content, phase, None, None)
                .map(|_| ())
        })
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn update_bot_chat_message_content_with_phase(
        &self,
        message_id: &str,
        content: &str,
        phase: BotMessagePhase,
    ) -> Result<(), DbError> {
        self.update_bot_chat_message_with_phase_reason_and_tool_events(
            message_id,
            content,
            phase,
            None,
            &[],
        )
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn update_bot_chat_message_content_with_phase_and_tool_events(
        &self,
        message_id: &str,
        content: &str,
        phase: BotMessagePhase,
        tool_events: &[Value],
    ) -> Result<(), DbError> {
        self.update_bot_chat_message_with_phase_reason_and_tool_events(
            message_id,
            content,
            phase,
            None,
            tool_events,
        )
    }

    pub fn update_bot_chat_message_with_phase_reason_and_tool_events(
        &self,
        message_id: &str,
        content: &str,
        phase: BotMessagePhase,
        reason_code: Option<&str>,
        tool_events: &[Value],
    ) -> Result<(), DbError> {
        let tool_events_json = (!tool_events.is_empty())
            .then(|| serde_json::to_string(tool_events))
            .transpose()?;
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                if phase != BotMessagePhase::Failed {
                    ensure_not_estopped_on_conn(tx)?;
                }
                let meta = update_bot_chat_message_on_conn(
                    tx,
                    message_id,
                    content,
                    phase,
                    reason_code,
                    tool_events_json.as_deref(),
                )?;
                let mut ev_payload = json!({
                    "botId": meta.bot_id,
                    "conversationId": meta.conversation_id,
                    "messageId": message_id,
                    "phase": meta.saved_phase.as_str(),
                    "isFinal": meta.saved_phase.is_final(),
                    "contentRevision": meta.content_revision,
                    "toolEvents": tool_events,
                });
                if (meta.saved_phase == BotMessagePhase::Failed
                    || meta.status_code.is_some()
                    || meta.reason_code.is_some())
                    && let Some(obj) = ev_payload.as_object_mut()
                {
                    obj.insert("statusCode".to_string(), json!(meta.status_code));
                    obj.insert("reasonCode".to_string(), json!(meta.reason_code));
                }
                append_event_on_conn(tx, None, "bot.chat.message", &ev_payload)?;
                Ok(())
            })
        })
    }

    pub fn consume_bot_conversation_resume_token(
        &self,
        bot_id: &str,
        conversation_id: &str,
    ) -> Result<BotConversationResumeLease, DbError> {
        let bid = bot_id.trim();
        let conv_id = conversation_id.trim();
        if bid.is_empty() || conv_id.is_empty() {
            return Err(DbError::InvalidInput {
                code: "invalid_conversation_id",
                message: "botId and conversationId are required".to_string(),
            });
        }
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                ensure_not_estopped_on_conn(tx)?;
                let purging: bool = tx.query_row(
                    "SELECT EXISTS(SELECT 1 FROM history_purge WHERE kind = 'bot_conversation' AND owner_id = ?1)",
                    [conv_id],
                    |r| r.get(0),
                )?;
                if purging {
                    return Err(DbError::NotFound {
                        code: "conversation_not_found",
                        message: format!("Conversation {conv_id} is queued for purge"),
                    });
                }
                let stored: Option<(Option<String>, Option<String>)> = tx
                    .query_row(
                        "SELECT resume_token, resume_binding_hash
                         FROM bot_conversations
                         WHERE bot_id = ?1 AND conversation_id = ?2
                         LIMIT 1",
                        params![bid, conv_id],
                        |row| Ok((row.get(0)?, row.get(1)?)),
                    )
                    .optional()?;
                let Some((raw_token, raw_hash)) = stored else {
                    return Err(DbError::NotFound {
                        code: "conversation_not_found",
                        message: format!("Conversation {conv_id} not found"),
                    });
                };
                let now = now_millis();
                let next_epoch: i64 = tx.query_row(
                    "UPDATE bot_conversations
                     SET resume_token = NULL,
                         resume_binding_hash = NULL,
                         resume_epoch = MAX(
                             resume_epoch,
                             COALESCE((SELECT min_resume_epoch FROM bot_conversation_resume_floors WHERE conversation_id = ?2), 0)
                         ) + 1
                     WHERE bot_id = ?1 AND conversation_id = ?2
                     RETURNING resume_epoch",
                    params![bid, conv_id],
                    |row| row.get(0),
                )?;
                tx.execute(
                    "INSERT INTO bot_conversation_resume_floors (conversation_id, min_resume_epoch, updated_at)
                     VALUES (?1, ?2, ?3)
                     ON CONFLICT(conversation_id) DO UPDATE SET
                     min_resume_epoch = MAX(bot_conversation_resume_floors.min_resume_epoch, excluded.min_resume_epoch),
                     updated_at = MAX(bot_conversation_resume_floors.updated_at, excluded.updated_at)",
                    params![conv_id, next_epoch, now],
                )?;
                Ok(BotConversationResumeLease {
                    resume_token: raw_token
                        .map(|s| s.trim().to_string())
                        .filter(|s| !s.is_empty()),
                    resume_binding_hash: raw_hash
                        .map(|s| s.trim().to_string())
                        .filter(|s| !s.is_empty()),
                    resume_epoch: next_epoch,
                })
            })
        })
    }

    pub fn complete_bot_chat_message_and_rotate_resume(
        &self,
        message_id: &str,
        content: &str,
        tool_events: &[Value],
        rotation: Option<BotResumeRotation<'_>>,
        expected_estop_epoch: i64,
    ) -> Result<bool, DbError> {
        let tool_events_json = (!tool_events.is_empty())
            .then(|| serde_json::to_string(tool_events))
            .transpose()?;
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                ensure_estop_epoch_unchanged_on_conn(tx, expected_estop_epoch)?;
                let meta = update_bot_chat_message_on_conn(
                    tx,
                    message_id,
                    content,
                    BotMessagePhase::Done,
                    None,
                    tool_events_json.as_deref(),
                )?;
                let (bot_id, conversation_id, content_revision, saved_phase) = (
                    meta.bot_id,
                    meta.conversation_id,
                    meta.content_revision,
                    meta.saved_phase,
                );
                let mut rotated = false;
                if let Some(rot) = rotation
                    && rot.conversation_id == conversation_id
                {
                    let token = rot.resume_token.trim();
                    let binding_hash = rot.resume_binding_hash.trim();
                    if !token.is_empty() && !binding_hash.is_empty() {
                        let changed = tx.execute(
                            "UPDATE bot_conversations
                             SET resume_token = ?3,
                                 resume_binding_hash = ?4
                             WHERE bot_id = ?1
                               AND conversation_id = ?2
                               AND resume_epoch = ?5",
                            params![
                                bot_id,
                                conversation_id,
                                token,
                                binding_hash,
                                rot.expected_epoch
                            ],
                        )?;
                        rotated = changed > 0;
                    }
                }
                append_event_on_conn(
                    tx,
                    None,
                    "bot.chat.message",
                    &json!({
                        "botId": bot_id,
                        "conversationId": conversation_id,
                        "messageId": message_id,
                        "phase": saved_phase.as_str(),
                        "isFinal": saved_phase.is_final(),
                        "contentRevision": content_revision,
                        "toolEvents": tool_events,
                    }),
                )?;
                Ok(rotated)
            })
        })
    }

    pub fn abandon_open_bot_message(
        &self,
        message_id: &str,
        fallback_content: &str,
    ) -> Result<bool, DbError> {
        check_secret_verdict(inspect_chat_markdown_for_persistence(fallback_content))?;
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let updated: Option<(String, String, i64)> = tx
                    .query_row(
                        "UPDATE bot_chat_messages
                         SET content = CASE phase WHEN 'pending' THEN ?2 ELSE content END,
                             phase = 'failed',
                             reason_code = COALESCE(reason_code, 'abandoned'),
                             content_revision = content_revision + 1
                         WHERE message_id = ?1
                           AND role = 'assistant'
                           AND phase NOT IN ('done', 'failed')
                         RETURNING bot_id, conversation_id, content_revision",
                        params![message_id, fallback_content],
                        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
                    )
                    .optional()?;
                let Some((bot_id, conversation_id, content_revision)) = updated else {
                    return Ok(false);
                };
                append_event_on_conn(
                    tx,
                    None,
                    "bot.chat.message",
                    &json!({
                        "botId": bot_id,
                        "conversationId": conversation_id,
                        "messageId": message_id,
                        "phase": BotMessagePhase::Failed.as_str(),
                        "isFinal": BotMessagePhase::Failed.is_final(),
                        "contentRevision": content_revision,
                        "toolEvents": [],
                    }),
                )?;
                Ok(true)
            })
        })
    }

    pub fn retract_pending_bot_chat_turn(
        &self,
        conversation_id: &str,
        user_seq: i64,
        assistant_message_id: &str,
    ) -> Result<bool, DbError> {
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let pending: Option<(String, i64)> = tx
                    .query_row(
                        "SELECT bot_id, seq FROM bot_chat_messages
                         WHERE message_id = ?1
                           AND conversation_id = ?2
                           AND role = 'assistant'
                           AND phase = 'pending'",
                        params![assistant_message_id, conversation_id],
                        |row| Ok((row.get(0)?, row.get(1)?)),
                    )
                    .optional()?;
                let Some((bot_id, assistant_seq)) = pending else {
                    return Ok(false);
                };
                if assistant_seq <= user_seq {
                    return Ok(false);
                }
                let user_message_id: Option<String> = tx
                    .query_row(
                        "SELECT message_id FROM bot_chat_messages
                         WHERE conversation_id = ?1
                           AND bot_id = ?2
                           AND seq = ?3
                           AND role = 'user'",
                        params![conversation_id, bot_id, user_seq],
                        |row| row.get(0),
                    )
                    .optional()?;
                tx.execute(
                    "DELETE FROM tool_output_blobs
                     WHERE owner_kind = 'bot_chat_message' AND owner_id = ?1",
                    [assistant_message_id],
                )?;
                let deleted_assistant = tx.execute(
                    "DELETE FROM bot_chat_messages
                     WHERE message_id = ?1
                       AND conversation_id = ?2
                       AND role = 'assistant'
                       AND phase = 'pending'",
                    params![assistant_message_id, conversation_id],
                )?;
                if deleted_assistant == 0 {
                    return Ok(false);
                }
                if let Some(uid) = user_message_id {
                    tx.execute(
                        "DELETE FROM tool_output_blobs
                         WHERE owner_kind = 'bot_chat_message' AND owner_id = ?1",
                        [&uid],
                    )?;
                    tx.execute(
                        "DELETE FROM bot_chat_messages
                         WHERE message_id = ?1
                           AND conversation_id = ?2
                           AND role = 'user'",
                        params![uid, conversation_id],
                    )?;
                }
                append_event_on_conn(
                    tx,
                    None,
                    "bot.chat.message",
                    &json!({
                        "botId": bot_id,
                        "conversationId": conversation_id,
                        "messageId": assistant_message_id,
                        "phase": BotMessagePhase::Pending.as_str(),
                        "isFinal": true,
                        "toolEvents": [],
                    }),
                )?;
                Ok(true)
            })
        })
    }

    pub fn reconcile_orphaned_bot_messages_on_boot(&self) -> Result<usize, DbError> {
        self.with_conn(|conn| with_write_tx(conn, reconcile_open_bot_messages_on_conn))
    }
}

const BOT_PAGE_CSP_HEADER: &str = "default-src 'none'; sandbox";
const MAX_BOT_PAGE_TITLE_CHARS: usize = 200;
const MAX_BOT_PAGE_SUBTITLE_CHARS: usize = 400;
const MAX_BOT_PAGE_SOURCE_BYTES: usize = 524_288;
const MAX_BOT_PAGE_DATA_SNAPSHOT_BYTES: usize = 1_048_576;
const MAX_BOT_PAGE_BLOCKS: usize = 32;
const MAX_BOT_PAGE_COLUMNS: usize = 24;
const MAX_BOT_PAGE_ROWS: usize = 5_000;
const MAX_BOT_PAGE_KPIS: usize = 16;

pub struct BotPageHashes {
    pub compiled_sha256: String,
    pub source_sha256: String,
    pub data_snapshot_sha256: String,
    pub assets_sha256: String,
    pub style_sha256: String,
}

pub fn legacy_bot_page_metadata_sha256(
    bot_id: &str,
    page_id: &str,
    title: &str,
    source_kind: &str,
) -> String {
    sha256_lower_hex(format!("{bot_id}:{page_id}:{title}:{source_kind}").as_bytes())
}

pub fn compute_bot_page_hashes_from_stored_bundle(
    raw_bytes: &[u8],
    bundle: &Value,
    subtitle: Option<&str>,
) -> BotPageHashes {
    let compiled_sha256 = sha256_lower_hex(raw_bytes);
    let source_canonical = canonical_json_string(&json!({
        "sourceKind": bundle.get("sourceKind").cloned().unwrap_or(Value::Null),
        "title": bundle.get("title").cloned().unwrap_or(Value::Null),
        "subtitle": subtitle,
        "content": bundle.get("content").cloned().unwrap_or(Value::Null),
        "blocks": bundle.get("blocks").cloned().unwrap_or_else(|| json!([])),
    }));
    let source_sha256 = sha256_lower_hex(source_canonical.as_bytes());
    let data_snapshot_canonical = match bundle.get("dataSnapshot").filter(|v| !v.is_null()) {
        Some(ds) => canonical_json_string(ds),
        None => canonical_json_string(&json!({
            "columns": [],
            "rows": [],
            "declaredKpis": []
        })),
    };
    let data_snapshot_sha256 = sha256_lower_hex(data_snapshot_canonical.as_bytes());
    let assets_sha256 = sha256_lower_hex(b"[]");
    let style_sha256 = sha256_lower_hex(format!("v1:{BOT_PAGE_CSP_HEADER}").as_bytes());
    BotPageHashes {
        compiled_sha256,
        source_sha256,
        data_snapshot_sha256,
        assets_sha256,
        style_sha256,
    }
}

pub fn validate_stored_bot_page_bundle_for_legacy_upgrade(
    bundle: &Value,
    expected_page_id: &str,
    expected_title: &str,
    expected_source_kind: &str,
) -> bool {
    let Some(obj) = bundle.as_object() else {
        return false;
    };
    for key in obj.keys() {
        if !matches!(
            key.as_str(),
            "pageId" | "title" | "sourceKind" | "cspHeader" | "blocks" | "content" | "dataSnapshot"
        ) {
            return false;
        }
    }
    if obj.get("pageId").and_then(Value::as_str) != Some(expected_page_id)
        || obj.get("title").and_then(Value::as_str) != Some(expected_title)
        || obj.get("sourceKind").and_then(Value::as_str) != Some(expected_source_kind)
        || obj.get("cspHeader").and_then(Value::as_str) != Some(BOT_PAGE_CSP_HEADER)
    {
        return false;
    }
    match obj.get("content") {
        None | Some(Value::Null) => {}
        Some(Value::String(s)) if s.len() <= MAX_BOT_PAGE_SOURCE_BYTES => {}
        _ => return false,
    }
    match obj.get("blocks") {
        None => {}
        Some(v) => {
            let Ok(blocks) = validate_bot_page_blocks(v, 0) else {
                return false;
            };
            if expected_source_kind == "html_subset" && !blocks.is_empty() {
                return false;
            }
        }
    }
    if let Some(ds) = obj.get("dataSnapshot").filter(|v| !v.is_null())
        && validate_bot_page_data_snapshot(ds).is_err()
    {
        return false;
    }
    true
}

pub struct PreparedBotPageUpsert {
    pub page_id: String,
    pub bot_id: String,
    pub title: String,
    pub source_kind: String,
    pub expires_at: Option<i64>,
    pub bundle_bytes: Vec<u8>,
    pub compiled_sha256: String,
    pub source_sha256: String,
    pub data_snapshot_sha256: String,
    pub assets_sha256: String,
    pub style_sha256: String,
    pub updated_at: i64,
}

fn is_valid_bot_page_safe_id(s: &str) -> bool {
    let bytes = s.as_bytes();
    if bytes.is_empty() || bytes.len() > 128 {
        return false;
    }
    if !bytes[0].is_ascii_alphanumeric() {
        return false;
    }
    bytes[1..]
        .iter()
        .all(|b| b.is_ascii_alphanumeric() || matches!(*b, b'.' | b'_' | b':' | b'-'))
}

fn invalid_bot_page_input(code: &'static str, message: impl Into<String>) -> DbError {
    DbError::InvalidInput {
        code,
        message: message.into(),
    }
}

fn validate_bot_page_blocks(raw: &Value, min_len: usize) -> Result<Vec<Value>, DbError> {
    let arr = raw
        .as_array()
        .ok_or_else(|| invalid_bot_page_input("invalid_page_payload", "blocks must be an array"))?;
    if arr.len() < min_len || arr.len() > MAX_BOT_PAGE_BLOCKS {
        return Err(invalid_bot_page_input(
            "invalid_page_payload",
            format!("blocks count must be between {min_len} and {MAX_BOT_PAGE_BLOCKS}"),
        ));
    }
    for item in arr {
        let obj = item.as_object().ok_or_else(|| {
            invalid_bot_page_input("invalid_page_payload", "each block must be a JSON object")
        })?;
        let kind = obj
            .get("kind")
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or("");
        if kind.is_empty() || kind.len() > 64 {
            return Err(invalid_bot_page_input(
                "invalid_page_payload",
                "each block must have a non-empty string kind",
            ));
        }
    }
    Ok(arr.clone())
}

fn validate_bot_page_data_snapshot(raw: &Value) -> Result<Value, DbError> {
    let obj = raw.as_object().ok_or_else(|| {
        invalid_bot_page_input("invalid_data_snapshot", "dataSnapshot must be an object")
    })?;
    for key in obj.keys() {
        if !matches!(
            key.as_str(),
            "dateColumn" | "columns" | "rows" | "declaredKpis"
        ) {
            return Err(invalid_bot_page_input(
                "invalid_data_snapshot",
                format!("unexpected dataSnapshot key: {key}"),
            ));
        }
    }
    let date_column = match obj.get("dateColumn") {
        None | Some(Value::Null) => None,
        Some(Value::String(s)) if !s.is_empty() && s.chars().count() <= 80 => Some(s.clone()),
        _ => {
            return Err(invalid_bot_page_input(
                "invalid_data_snapshot",
                "dateColumn must be a string of 1..=80 characters",
            ));
        }
    };
    let mut normalized_columns = Vec::new();
    if let Some(cols_val) = obj.get("columns") {
        let cols = cols_val.as_array().ok_or_else(|| {
            invalid_bot_page_input("invalid_data_snapshot", "columns must be an array")
        })?;
        if cols.len() > MAX_BOT_PAGE_COLUMNS {
            return Err(invalid_bot_page_input(
                "invalid_data_snapshot",
                format!("columns cannot exceed {MAX_BOT_PAGE_COLUMNS}"),
            ));
        }
        for col in cols {
            let cobj = col.as_object().ok_or_else(|| {
                invalid_bot_page_input("invalid_data_snapshot", "column must be an object")
            })?;
            let key = cobj
                .get("key")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty() && s.chars().count() <= 80)
                .ok_or_else(|| {
                    invalid_bot_page_input(
                        "invalid_data_snapshot",
                        "column.key must be a string of 1..=80 characters",
                    )
                })?;
            let label = cobj
                .get("label")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty() && s.chars().count() <= 120)
                .ok_or_else(|| {
                    invalid_bot_page_input(
                        "invalid_data_snapshot",
                        "column.label must be a string of 1..=120 characters",
                    )
                })?;
            let data_type = cobj
                .get("dataType")
                .and_then(Value::as_str)
                .filter(|s| matches!(*s, "string" | "number" | "date"))
                .ok_or_else(|| {
                    invalid_bot_page_input(
                        "invalid_data_snapshot",
                        "column.dataType must be string, number, or date",
                    )
                })?;
            let filterable = match cobj.get("filterable") {
                None => true,
                Some(Value::Bool(b)) => *b,
                _ => {
                    return Err(invalid_bot_page_input(
                        "invalid_data_snapshot",
                        "column.filterable must be a boolean",
                    ));
                }
            };
            let sortable = match cobj.get("sortable") {
                None => true,
                Some(Value::Bool(b)) => *b,
                _ => {
                    return Err(invalid_bot_page_input(
                        "invalid_data_snapshot",
                        "column.sortable must be a boolean",
                    ));
                }
            };
            normalized_columns.push(json!({
                "key": key,
                "label": label,
                "dataType": data_type,
                "filterable": filterable,
                "sortable": sortable
            }));
        }
    }
    let mut normalized_rows = Vec::new();
    if let Some(rows_val) = obj.get("rows") {
        let rows = rows_val.as_array().ok_or_else(|| {
            invalid_bot_page_input("invalid_data_snapshot", "rows must be an array")
        })?;
        if rows.len() > MAX_BOT_PAGE_ROWS {
            return Err(invalid_bot_page_input(
                "invalid_data_snapshot",
                format!("rows cannot exceed {MAX_BOT_PAGE_ROWS}"),
            ));
        }
        for row in rows {
            let robj = row.as_object().ok_or_else(|| {
                invalid_bot_page_input("invalid_data_snapshot", "each row must be an object")
            })?;
            for (rk, rv) in robj {
                if rk.is_empty() || rk.chars().count() > 80 {
                    return Err(invalid_bot_page_input(
                        "invalid_data_snapshot",
                        "row key must be 1..=80 characters",
                    ));
                }
                match rv {
                    Value::Null | Value::Bool(_) => {}
                    Value::Number(n) => {
                        if !n.as_f64().is_some_and(f64::is_finite) {
                            return Err(invalid_bot_page_input(
                                "invalid_data_snapshot",
                                "row numeric values must be finite",
                            ));
                        }
                    }
                    Value::String(s) if s.chars().count() <= 1_000 => {}
                    _ => {
                        return Err(invalid_bot_page_input(
                            "invalid_data_snapshot",
                            "row values must be string(<=1000), finite number, boolean, or null",
                        ));
                    }
                }
            }
            normalized_rows.push(row.clone());
        }
    }
    let mut normalized_kpis = Vec::new();
    if let Some(kpis_val) = obj.get("declaredKpis") {
        let kpis = kpis_val.as_array().ok_or_else(|| {
            invalid_bot_page_input("invalid_data_snapshot", "declaredKpis must be an array")
        })?;
        if kpis.len() > MAX_BOT_PAGE_KPIS {
            return Err(invalid_bot_page_input(
                "invalid_data_snapshot",
                format!("declaredKpis cannot exceed {MAX_BOT_PAGE_KPIS}"),
            ));
        }
        for kpi in kpis {
            let kobj = kpi.as_object().ok_or_else(|| {
                invalid_bot_page_input("invalid_data_snapshot", "declaredKpi must be an object")
            })?;
            let id = kobj
                .get("id")
                .and_then(Value::as_str)
                .filter(|s| is_valid_bot_page_safe_id(s))
                .ok_or_else(|| {
                    invalid_bot_page_input("invalid_data_snapshot", "declaredKpi.id is invalid")
                })?;
            let label = kobj
                .get("label")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty() && s.chars().count() <= 120)
                .ok_or_else(|| {
                    invalid_bot_page_input("invalid_data_snapshot", "declaredKpi.label is invalid")
                })?;
            let column = kobj
                .get("column")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty() && s.chars().count() <= 80)
                .ok_or_else(|| {
                    invalid_bot_page_input("invalid_data_snapshot", "declaredKpi.column is invalid")
                })?;
            let op = kobj
                .get("op")
                .and_then(Value::as_str)
                .filter(|s| matches!(*s, "sum" | "count" | "avg" | "min" | "max"))
                .ok_or_else(|| {
                    invalid_bot_page_input("invalid_data_snapshot", "declaredKpi.op is invalid")
                })?;
            let expected = kobj
                .get("expectedValue")
                .and_then(Value::as_f64)
                .filter(|n| n.is_finite())
                .ok_or_else(|| {
                    invalid_bot_page_input(
                        "invalid_data_snapshot",
                        "declaredKpi.expectedValue must be a finite number",
                    )
                })?;
            let tolerance = match kobj.get("tolerance") {
                None => 0.01_f64,
                Some(v) => v
                    .as_f64()
                    .filter(|n| n.is_finite() && *n >= 0.0)
                    .ok_or_else(|| {
                        invalid_bot_page_input(
                            "invalid_data_snapshot",
                            "declaredKpi.tolerance must be a non-negative finite number",
                        )
                    })?,
            };
            normalized_kpis.push(json!({
                "id": id,
                "label": label,
                "column": column,
                "op": op,
                "expectedValue": expected,
                "tolerance": tolerance
            }));
        }
    }
    let mut normalized = serde_json::Map::new();
    if let Some(dc) = date_column {
        normalized.insert("dateColumn".to_string(), Value::String(dc));
    }
    normalized.insert("columns".to_string(), Value::Array(normalized_columns));
    normalized.insert("rows".to_string(), Value::Array(normalized_rows));
    normalized.insert("declaredKpis".to_string(), Value::Array(normalized_kpis));
    let out = Value::Object(normalized);
    if serde_json::to_vec(&out)?.len() > MAX_BOT_PAGE_DATA_SNAPSHOT_BYTES {
        return Err(invalid_bot_page_input(
            "invalid_data_snapshot",
            "dataSnapshot exceeds maximum allowed byte size",
        ));
    }
    Ok(out)
}

fn check_existing_bot_page_update_guard(
    tx: &Connection,
    page_id: &str,
    bid: &str,
    source_kind: &str,
) -> Result<bool, DbError> {
    let existing: Option<(String, String, Option<i64>)> = tx
        .query_row(
            "SELECT bot_id, source_kind, revoked_at FROM bot_pages WHERE page_id = ?1 LIMIT 1",
            params![page_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?;
    let Some((owner_bot, existing_kind, revoked_at)) = existing else {
        return Ok(false);
    };
    if owner_bot != bid {
        return Err(DbError::Conflict {
            code: "page_id_owned_by_other_bot",
            message: "Page ID already belongs to another bot".to_string(),
        });
    }
    if revoked_at.is_some() {
        return Err(DbError::Conflict {
            code: "page_revoked",
            message: "Revoked page cannot be updated".to_string(),
        });
    }
    if existing_kind != source_kind {
        return Err(DbError::Conflict {
            code: "page_source_kind_mismatch",
            message: format!("Cannot change page sourceKind from {existing_kind} to {source_kind}"),
        });
    }
    Ok(true)
}

fn bot_page_updated_at_iso(ms: i64) -> String {
    DateTime::from_timestamp_millis(ms)
        .unwrap_or_else(Utc::now)
        .to_rfc3339_opts(SecondsFormat::Millis, true)
}

struct BotPageUpdatedEvent<'a> {
    page_id: &'a str,
    bot_id: &'a str,
    title: &'a str,
    visibility: &'a str,
    action: &'a str,
    bundle_sha256: &'a str,
    updated_at_ms: i64,
}

fn build_bot_page_updated_event_payload(event: &BotPageUpdatedEvent<'_>) -> Value {
    let mut obj = serde_json::Map::new();
    obj.insert(
        "pageId".to_string(),
        Value::String(event.page_id.to_string()),
    );
    obj.insert("botId".to_string(), Value::String(event.bot_id.to_string()));
    if !event.title.is_empty() && event.title.chars().count() <= MAX_BOT_PAGE_TITLE_CHARS {
        obj.insert("title".to_string(), Value::String(event.title.to_string()));
    }
    obj.insert(
        "visibility".to_string(),
        Value::String(event.visibility.to_string()),
    );
    obj.insert(
        "action".to_string(),
        Value::String(event.action.to_string()),
    );
    let sha_val = if valid_hex(event.bundle_sha256, 64) {
        Value::String(event.bundle_sha256.to_string())
    } else {
        Value::Null
    };
    obj.insert("bundleSha256".to_string(), sha_val);
    obj.insert(
        "updatedAt".to_string(),
        Value::String(bot_page_updated_at_iso(event.updated_at_ms)),
    );
    Value::Object(obj)
}

impl DeskDb {
    pub fn prepare_bot_page_upsert(
        &self,
        bot_id: &str,
        body: &Value,
    ) -> Result<PreparedBotPageUpsert, DbError> {
        let obj = body.as_object().ok_or_else(|| {
            invalid_bot_page_input(
                "invalid_page_payload",
                "page request body must be an object",
            )
        })?;
        let bot = self.get_bot(bot_id)?;
        let bid = bot
            .get("botId")
            .and_then(Value::as_str)
            .unwrap_or(bot_id)
            .to_string();
        let page_id = match obj.get("pageId") {
            None | Some(Value::Null) => new_uuid(),
            Some(Value::String(s)) if is_valid_bot_page_safe_id(s) => s.clone(),
            _ => {
                return Err(invalid_bot_page_input(
                    "invalid_page_id",
                    "pageId must match safe entity ID pattern",
                ));
            }
        };
        let source_kind = match obj.get("sourceKind") {
            None | Some(Value::Null) => "page_blocks_v1".to_string(),
            Some(Value::String(k)) if *k == "html_subset" || *k == "page_blocks_v1" => k.clone(),
            _ => {
                return Err(invalid_bot_page_input(
                    "invalid_source_kind",
                    "sourceKind must be html_subset or page_blocks_v1",
                ));
            }
        };
        let mut blocks_spec_title: Option<String> = None;
        let mut blocks_spec_subtitle: Option<String> = None;
        let mut blocks_from_spec: Option<Vec<Value>> = None;
        if let Some(spec_val) = obj.get("blocksSpec").filter(|v| !v.is_null()) {
            if source_kind != "page_blocks_v1" {
                return Err(invalid_bot_page_input(
                    "invalid_page_payload",
                    "blocksSpec is only allowed for page_blocks_v1",
                ));
            }
            let spec_obj = spec_val.as_object().ok_or_else(|| {
                invalid_bot_page_input("invalid_page_payload", "blocksSpec must be an object")
            })?;
            if spec_obj.get("schemaVersion").and_then(Value::as_str) != Some("page_blocks_v1") {
                return Err(invalid_bot_page_input(
                    "invalid_page_payload",
                    "blocksSpec.schemaVersion must be page_blocks_v1",
                ));
            }
            let stitle = spec_obj
                .get("title")
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty() && s.chars().count() <= MAX_BOT_PAGE_TITLE_CHARS)
                .ok_or_else(|| {
                    invalid_bot_page_input(
                        "invalid_page_title",
                        "blocksSpec.title must be 1..=200 characters",
                    )
                })?;
            blocks_spec_title = Some(stitle.to_string());
            if let Some(sub) = spec_obj.get("subtitle").filter(|v| !v.is_null()) {
                let s = sub
                    .as_str()
                    .filter(|s| s.chars().count() <= MAX_BOT_PAGE_SUBTITLE_CHARS)
                    .ok_or_else(|| {
                        invalid_bot_page_input(
                            "invalid_page_payload",
                            "blocksSpec.subtitle must be a string up to 400 characters",
                        )
                    })?;
                blocks_spec_subtitle = Some(s.to_string());
            }
            let spec_blocks_val = spec_obj.get("blocks").ok_or_else(|| {
                invalid_bot_page_input("invalid_page_payload", "blocksSpec.blocks is required")
            })?;
            blocks_from_spec = Some(validate_bot_page_blocks(spec_blocks_val, 1)?);
        }
        let title = match obj.get("title") {
            None | Some(Value::Null) => blocks_spec_title.unwrap_or_else(|| "Bot Page".to_string()),
            Some(Value::String(s))
                if !s.trim().is_empty() && s.chars().count() <= MAX_BOT_PAGE_TITLE_CHARS =>
            {
                s.clone()
            }
            _ => {
                return Err(invalid_bot_page_input(
                    "invalid_page_title",
                    "title must be a non-empty string up to 200 characters",
                ));
            }
        };
        let html_source = match obj.get("htmlSource") {
            None | Some(Value::Null) => None,
            Some(Value::String(s)) if s.len() <= MAX_BOT_PAGE_SOURCE_BYTES => Some(s.clone()),
            _ => {
                return Err(invalid_bot_page_input(
                    "invalid_page_payload",
                    "htmlSource must be a string up to 524288 bytes",
                ));
            }
        };
        if html_source.is_some() && source_kind != "html_subset" {
            return Err(invalid_bot_page_input(
                "invalid_page_payload",
                "htmlSource is only allowed for html_subset",
            ));
        }
        let raw_content = match obj.get("content") {
            None | Some(Value::Null) => None,
            Some(Value::String(s)) if s.len() <= MAX_BOT_PAGE_SOURCE_BYTES => Some(s.clone()),
            _ => {
                return Err(invalid_bot_page_input(
                    "invalid_page_payload",
                    "content must be null or a string up to 524288 bytes",
                ));
            }
        };
        let content = match (raw_content, html_source) {
            (Some(c), Some(h)) if c != h => {
                return Err(invalid_bot_page_input(
                    "invalid_page_payload",
                    "content and htmlSource must match when both are provided",
                ));
            }
            (Some(c), _) => Some(c),
            (None, Some(h)) => Some(h),
            (None, None) => None,
        };
        let raw_blocks = match obj.get("blocks") {
            None | Some(Value::Null) => None,
            Some(v) => Some(validate_bot_page_blocks(v, 0)?),
        };
        let blocks = if source_kind == "html_subset" {
            if raw_blocks.as_ref().is_some_and(|b| !b.is_empty()) {
                return Err(invalid_bot_page_input(
                    "invalid_page_payload",
                    "html_subset pages cannot contain non-empty blocks",
                ));
            }
            Vec::new()
        } else {
            match (raw_blocks, blocks_from_spec) {
                (Some(b), Some(sb)) if b != sb => {
                    return Err(invalid_bot_page_input(
                        "invalid_page_payload",
                        "blocks and blocksSpec.blocks must match when both are provided",
                    ));
                }
                (Some(b), _) => b,
                (None, Some(sb)) => sb,
                (None, None) => Vec::new(),
            }
        };
        let data_snapshot = match obj.get("dataSnapshot") {
            None | Some(Value::Null) => None,
            Some(v) => Some(validate_bot_page_data_snapshot(v)?),
        };
        let now = now_millis();
        let expires_at = match obj.get("expiresAt") {
            Some(Value::Number(n)) => {
                let ts = n.as_i64().ok_or_else(|| {
                    invalid_bot_page_input("invalid_page_expiry", "expiresAt must be an integer")
                })?;
                Some(ts)
            }
            Some(Value::Null) | None => match obj.get("ttlSeconds") {
                None | Some(Value::Null) => None,
                Some(Value::Number(n)) => {
                    let secs = n.as_i64().filter(|s| *s > 0).ok_or_else(|| {
                        invalid_bot_page_input(
                            "invalid_page_expiry",
                            "ttlSeconds must be a positive integer",
                        )
                    })?;
                    Some(now.saturating_add(secs.saturating_mul(1_000)))
                }
                Some(_) => {
                    return Err(invalid_bot_page_input(
                        "invalid_page_expiry",
                        "ttlSeconds must be a positive integer",
                    ));
                }
            },
            Some(_) => {
                return Err(invalid_bot_page_input(
                    "invalid_page_expiry",
                    "expiresAt must be an integer",
                ));
            }
        };
        self.with_conn(|conn| {
            let _ = check_existing_bot_page_update_guard(conn, &page_id, &bid, &source_kind)?;
            Ok(())
        })?;
        let mut bundle_map = serde_json::Map::new();
        bundle_map.insert("pageId".to_string(), Value::String(page_id.clone()));
        bundle_map.insert("title".to_string(), Value::String(title.clone()));
        bundle_map.insert("sourceKind".to_string(), Value::String(source_kind.clone()));
        bundle_map.insert(
            "cspHeader".to_string(),
            Value::String(BOT_PAGE_CSP_HEADER.to_string()),
        );
        bundle_map.insert("blocks".to_string(), Value::Array(blocks.clone()));
        bundle_map.insert(
            "content".to_string(),
            content.clone().map_or(Value::Null, Value::String),
        );
        if let Some(ref ds) = data_snapshot {
            bundle_map.insert("dataSnapshot".to_string(), ds.clone());
        }
        let bundle_value = Value::Object(bundle_map);
        let bundle_bytes = serde_json::to_vec_pretty(&bundle_value)?;
        let hashes = compute_bot_page_hashes_from_stored_bundle(
            &bundle_bytes,
            &bundle_value,
            blocks_spec_subtitle.as_deref(),
        );
        Ok(PreparedBotPageUpsert {
            page_id,
            bot_id: bid,
            title,
            source_kind,
            expires_at,
            bundle_bytes,
            compiled_sha256: hashes.compiled_sha256,
            source_sha256: hashes.source_sha256,
            data_snapshot_sha256: hashes.data_snapshot_sha256,
            assets_sha256: hashes.assets_sha256,
            style_sha256: hashes.style_sha256,
            updated_at: now,
        })
    }

    pub fn commit_bot_page_upsert_with_publish<F>(
        &self,
        prepared: &PreparedBotPageUpsert,
        publish: F,
    ) -> Result<Value, DbError>
    where
        F: FnOnce() -> Result<(), DbError>,
    {
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let existed = check_existing_bot_page_update_guard(
                    tx,
                    &prepared.page_id,
                    &prepared.bot_id,
                    &prepared.source_kind,
                )?;
                let action = if existed { "updated" } else { "created" };
                tx.execute(
                    "INSERT INTO bot_pages (page_id, bot_id, owner_id, title, source_kind, current_version, \
                     visibility, allowed_readers_json, bundle_path, compiled_sha256, source_sha256, \
                     data_snapshot_sha256, assets_sha256, style_sha256, compiler_version, expires_at, created_at, updated_at) \
                     VALUES (?1, ?2, 'local-human', ?3, ?4, 1, 'private', '[]', ?5, ?6, ?7, ?8, ?9, ?10, 'v1', ?11, ?12, ?12) \
                     ON CONFLICT(page_id) DO UPDATE SET title = excluded.title, \
                     compiled_sha256 = excluded.compiled_sha256, \
                     source_sha256 = excluded.source_sha256, \
                     data_snapshot_sha256 = excluded.data_snapshot_sha256, \
                     assets_sha256 = excluded.assets_sha256, \
                     style_sha256 = excluded.style_sha256, \
                     approved_version = NULL, share_approval_id = NULL, share_approval_digest = NULL, \
                     visibility = 'private', \
                     expires_at = COALESCE(excluded.expires_at, bot_pages.expires_at), \
                     current_version = current_version + 1, updated_at = excluded.updated_at",
                    params![
                        prepared.page_id,
                        prepared.bot_id,
                        prepared.title,
                        prepared.source_kind,
                        format!("pages/{}", prepared.page_id),
                        prepared.compiled_sha256,
                        prepared.source_sha256,
                        prepared.data_snapshot_sha256,
                        prepared.assets_sha256,
                        prepared.style_sha256,
                        prepared.expires_at,
                        prepared.updated_at
                    ],
                )?;
                let event_payload =
                    build_bot_page_updated_event_payload(&BotPageUpdatedEvent {
                        page_id: &prepared.page_id,
                        bot_id: &prepared.bot_id,
                        title: &prepared.title,
                        visibility: "private",
                        action,
                        bundle_sha256: &prepared.compiled_sha256,
                        updated_at_ms: prepared.updated_at,
                    });
                append_event_on_conn(tx, None, "bot.page_updated", &event_payload)?;
                publish()?;
                Ok(())
            })
        })?;
        self.get_bot_page(&prepared.bot_id, &prepared.page_id)
    }

    pub fn backfill_legacy_bot_page_hashes(
        &self,
        bot_id: &str,
        page_id: &str,
        expected_legacy_sha256: &str,
        hashes: &BotPageHashes,
    ) -> Result<Value, DbError> {
        let bot = self.get_bot(bot_id)?;
        let bid = bot
            .get("botId")
            .and_then(Value::as_str)
            .unwrap_or(bot_id)
            .to_string();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                tx.execute(
                    "UPDATE bot_pages \
                     SET compiled_sha256 = ?1, \
                         source_sha256 = ?2, \
                         data_snapshot_sha256 = ?3, \
                         assets_sha256 = ?4, \
                         style_sha256 = ?5 \
                     WHERE page_id = ?6 \
                       AND bot_id = ?7 \
                       AND compiler_version = 'v1' \
                       AND compiled_sha256 = ?8 \
                       AND source_sha256 = ?8 \
                       AND data_snapshot_sha256 = ?8 \
                       AND assets_sha256 = ?8 \
                       AND style_sha256 = ?8",
                    params![
                        hashes.compiled_sha256,
                        hashes.source_sha256,
                        hashes.data_snapshot_sha256,
                        hashes.assets_sha256,
                        hashes.style_sha256,
                        page_id,
                        bid,
                        expected_legacy_sha256
                    ],
                )?;
                Ok(())
            })
        })?;
        self.get_bot_page(&bid, page_id)
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn create_workflow_run(&self, bot_id: &str, body: &Value) -> Result<Value, DbError> {
        let _ = self.get_bot(bot_id)?;
        let wf_run_id = new_uuid();
        let wf_id = body
            .get("workflowId")
            .and_then(Value::as_str)
            .unwrap_or("default-workflow")
            .to_string();
        let state_json = body.get("state").cloned().unwrap_or_else(|| json!({}));
        let Some(state_map) = state_json.as_object() else {
            return Err(DbError::InvalidInput {
                code: "invalid_workflow_run",
                message: "Field `state` must be an object".into(),
            });
        };
        crate::bot_workflows::reject_reserved_bot_run_id_in_state(state_map, |msg| {
            DbError::InvalidInput {
                code: "invalid_workflow_run",
                message: msg.into(),
            }
        })?;
        let state_str = serde_json::to_string(&state_json)?;
        let sha = sha256_lower_hex(state_str.as_bytes());
        let step_count = body
            .get("stepCount")
            .and_then(Value::as_i64)
            .unwrap_or(1)
            .max(1);
        let now = now_millis();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                ensure_not_estopped_on_conn(tx)?;
                tx.execute(
                    "INSERT INTO workflow_runs (workflow_run_id, workflow_id, definition_version, \
                     definition_sha256, bot_id, status, step_count, completed_steps, current_step_index, \
                     state_seq, state_json, state_sha256, taint, authority_ceiling, policy_epoch, created_at, updated_at) \
                     VALUES (?1, ?2, 1, ?3, ?4, 'RUNNING', ?5, 0, 0, 1, ?6, ?3, 0, 1, 1, ?7, ?7)",
                    params![wf_run_id, wf_id, sha, bot_id, step_count, state_str, now],
                )?;
                append_event_on_conn(
                    tx,
                    None,
                    "workflow.run.created",
                    &json!({ "workflowRunId": wf_run_id, "botId": bot_id, "workflowId": wf_id }),
                )?;
                Ok(json!({
                    "workflowRunId": wf_run_id,
                    "workflowId": wf_id,
                    "botId": bot_id,
                    "status": "RUNNING",
                    "stepCount": step_count,
                    "createdAt": now
                }))
            })
        })
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn upsert_connector(&self, input: &Value) -> Result<Value, DbError> {
        let id = input
            .get("id")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string)
            .unwrap_or_else(new_uuid);
        let kind = input
            .get("kind")
            .and_then(Value::as_str)
            .filter(|k| {
                matches!(
                    *k,
                    "slack"
                        | "telegram"
                        | "discord"
                        | "whatsapp"
                        | "gmail"
                        | "imap_smtp"
                        | "x"
                        | "threads"
                        | "linkedin"
                )
            })
            .unwrap_or("slack")
            .to_string();
        let label = input
            .get("label")
            .and_then(Value::as_str)
            .unwrap_or(&kind)
            .to_string();
        let transport_mode = input
            .get("transportMode")
            .and_then(Value::as_str)
            .filter(|m| {
                matches!(
                    *m,
                    "socket" | "polling" | "webhook" | "oauth_polling" | "imap_smtp" | "oauth_rest"
                )
            })
            .unwrap_or("webhook")
            .to_string();
        let state = input
            .get("state")
            .and_then(Value::as_str)
            .filter(|s| {
                matches!(
                    *s,
                    "connected" | "reconnecting" | "paused" | "disconnected" | "error"
                )
            })
            .unwrap_or("disconnected")
            .to_string();
        let cfg = serde_json::to_string(input.get("config").unwrap_or(&json!({})))?;
        let allowlist = serde_json::to_string(input.get("allowlist").unwrap_or(&json!({})))?;
        let now = now_millis();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                tx.execute(
                    "INSERT INTO external_connectors (id, kind, label, transport_mode, state, \
                     config_json_nonsecret, cursor_json, allowlist_json, created_at, updated_at) \
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, '{}', ?7, ?8, ?8) \
                     ON CONFLICT(id) DO UPDATE SET label = excluded.label, state = excluded.state, \
                     config_json_nonsecret = excluded.config_json_nonsecret, allowlist_json = excluded.allowlist_json, updated_at = excluded.updated_at",
                    params![id, kind, label, transport_mode, state, cfg, allowlist, now],
                )?;
                append_event_on_conn(
                    tx,
                    None,
                    "connector.upserted",
                    &json!({ "id": id, "kind": kind, "state": state }),
                )?;
                Ok(json!({
                    "id": id,
                    "kind": kind,
                    "label": label,
                    "transportMode": transport_mode,
                    "state": state,
                    "updatedAt": now
                }))
            })
        })
    }

    pub fn list_connectors(&self) -> Result<Vec<Value>, DbError> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT id, kind, label, transport_mode, state, config_json_nonsecret, created_at, updated_at \
                 FROM external_connectors ORDER BY created_at DESC",
            )?;
            let rows = stmt
                .query_map([], |r| {
                    let cfg_raw: String = r.get(5)?;
                    Ok(json!({
                        "id": r.get::<_, String>(0)?,
                        "kind": r.get::<_, String>(1)?,
                        "label": r.get::<_, String>(2)?,
                        "transportMode": r.get::<_, String>(3)?,
                        "state": r.get::<_, String>(4)?,
                        "config": serde_json::from_str::<Value>(&cfg_raw).unwrap_or_else(|_| json!({})),
                        "createdAt": r.get::<_, i64>(6)?,
                        "updatedAt": r.get::<_, i64>(7)?
                    }))
                })?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(rows)
        })
    }

    pub fn delete_connector(&self, id: &str) -> Result<bool, DbError> {
        let cid = id.to_string();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                crate::personal_connections::verify_connector_owner(tx, &cid)?;
                let _ = tx.execute(
                    "DELETE FROM bot_channel_bindings WHERE connector_id = ?1",
                    [&cid],
                );
                let changed =
                    tx.execute("DELETE FROM external_connectors WHERE id = ?1", [&cid])?;
                if changed > 0 {
                    append_event_on_conn(tx, None, "connector.deleted", &json!({ "id": cid }))?;
                }
                Ok(changed > 0)
            })
        })
    }

    pub fn upsert_bot_channel_binding(
        &self,
        bot_id: &str,
        connector_id: &str,
        mode: &str,
        owner_only: bool,
        allowlist: &Value,
    ) -> Result<Value, DbError> {
        let checked_mode = match mode {
            "read_only" | "draft_only" | "owner_chat" | "send_with_approval" => mode,
            _ => "read_only",
        };
        let now = now_millis();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let bot = get_bot_on_conn(tx, bot_id)?;
                let canonical_bot_id = bot["botId"].as_str().unwrap_or(bot_id).to_string();
                let requires_owner_only =
                    bot_owner_only_reason_on_conn(tx, self.data_dir(), &canonical_bot_id)?;
                let normalized_allowlist = normalize_channel_binding_allowlist(
                    &canonical_bot_id,
                    owner_only,
                    requires_owner_only,
                    allowlist,
                )?;
                let allow_json = serde_json::to_string(&normalized_allowlist)?;
                tx.execute(
                    "INSERT INTO bot_channel_bindings (bot_id, connector_id, mode, owner_only_chat, allowlist_json, created_at, updated_at) \
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?6) \
                     ON CONFLICT(bot_id, connector_id) DO UPDATE SET mode = excluded.mode, \
                     owner_only_chat = excluded.owner_only_chat, allowlist_json = excluded.allowlist_json, updated_at = excluded.updated_at",
                    params![
                        canonical_bot_id,
                        connector_id,
                        checked_mode,
                        i64::from(owner_only),
                        allow_json,
                        now
                    ],
                )?;
                Ok(json!({
                    "botId": canonical_bot_id,
                    "connectorId": connector_id,
                    "mode": checked_mode,
                    "ownerOnlyChat": owner_only,
                    "allowlist": normalized_allowlist,
                    "updatedAt": now
                }))
            })
        })
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn upsert_provider_binding(
        &self,
        binding_id: &str,
        body: &Value,
    ) -> Result<Value, DbError> {
        self.upsert_provider_binding_as(binding_id, body, None)
    }

    pub fn upsert_provider_binding_as(
        &self,
        binding_id: &str,
        body: &Value,
        write_mode_actor: Option<&str>,
    ) -> Result<Value, DbError> {
        let bid = binding_id.trim();
        if bid.is_empty() {
            return Err(DbError::InvalidInput {
                code: "invalid_binding_id",
                message: "bindingId must be non-empty".to_string(),
            });
        }
        inspect_text_clean(bid)?;
        let harness = body
            .get("harness")
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or("codex")
            .to_string();
        if crate::bot_turn_context::is_direct_api_harness(&harness) {
            return Err(DbError::InvalidInput {
                code: "unsupported_harness",
                message: format!("Harness '{harness}' bindings cannot be stored yet"),
            });
        }
        if !matches!(
            harness.as_str(),
            "claude-code"
                | "codex"
                | "agy"
                | "gemini"
                | "grok"
                | "ollama"
                | "lmstudio"
                | "acp"
                | "openai-compat"
                | "http-media"
        ) {
            return Err(DbError::InvalidInput {
                code: "unsupported_harness",
                message: format!("Harness '{harness}' is not supported"),
            });
        }
        let model = body
            .get("model")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("gpt-5")
            .to_string();
        inspect_text_clean(&model)?;
        let auth_mode = body
            .get("authMode")
            .or_else(|| body.get("auth_mode"))
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or("host_cli_login")
            .to_string();
        if !matches!(auth_mode.as_str(), "host_cli_login" | "vault_ref" | "none") {
            return Err(DbError::InvalidInput {
                code: "invalid_auth_mode",
                message: format!("Invalid authMode '{auth_mode}'"),
            });
        }
        if matches!(harness.as_str(), "openai-compat" | "http-media")
            && auth_mode == "host_cli_login"
        {
            return Err(DbError::InvalidInput {
                code: "invalid_auth_mode",
                message: format!("Harness '{harness}' cannot use host_cli_login"),
            });
        }
        let vault_ref = body
            .get("vaultRef")
            .or_else(|| body.get("vault_ref"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);
        if auth_mode == "vault_ref" {
            let Some(vref) = vault_ref.as_deref() else {
                return Err(DbError::InvalidInput {
                    code: "invalid_vault_ref",
                    message: "authMode 'vault_ref' requires vaultRef".to_string(),
                });
            };
            if !vref.starts_with("vault:") || vref.len() <= 6 {
                return Err(DbError::InvalidInput {
                    code: "invalid_vault_ref",
                    message: "vaultRef must start with 'vault:'".to_string(),
                });
            }
        } else if vault_ref.is_some() {
            return Err(DbError::InvalidInput {
                code: "invalid_vault_ref",
                message: "vaultRef is only allowed when authMode is 'vault_ref'".to_string(),
            });
        }
        let endpoint = body
            .get("endpoint")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);
        if let Some(ref ep) = endpoint {
            if !matches!(
                harness.as_str(),
                "ollama" | "lmstudio" | "acp" | "openai-compat" | "http-media"
            ) {
                return Err(DbError::InvalidInput {
                    code: "endpoint_not_allowed",
                    message: format!("Harness '{harness}' does not accept endpoint"),
                });
            }
            if !(ep.starts_with("http://") || ep.starts_with("https://"))
                || ep.contains(['@', '?', '#'])
            {
                return Err(DbError::InvalidInput {
                    code: "invalid_endpoint",
                    message: "Endpoint must be http(s):// without userinfo, query, or fragment"
                        .to_string(),
                });
            }
            inspect_text_clean(ep)?;
        } else if matches!(harness.as_str(), "openai-compat" | "http-media") {
            return Err(DbError::InvalidInput {
                code: "endpoint_required",
                message: format!("Harness '{harness}' requires endpoint"),
            });
        }
        let adapter = body
            .get("adapter")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);
        if harness == "http-media" {
            let Some(ref ad) = adapter else {
                return Err(DbError::InvalidInput {
                    code: "adapter_required",
                    message: "Harness 'http-media' requires adapter".to_string(),
                });
            };
            let bytes = ad.as_bytes();
            let valid_slug = (1..=63).contains(&bytes.len())
                && (bytes[0].is_ascii_lowercase() || bytes[0].is_ascii_digit())
                && bytes
                    .iter()
                    .all(|&b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
            if !valid_slug {
                return Err(DbError::InvalidInput {
                    code: "invalid_adapter",
                    message: "Adapter must match ^[a-z0-9][a-z0-9-]{0,62}$".to_string(),
                });
            }
            inspect_text_clean(ad)?;
        } else if adapter.is_some() {
            return Err(DbError::InvalidInput {
                code: "adapter_not_allowed",
                message: "adapter is only allowed for harness 'http-media'".to_string(),
            });
        }
        let account_key_present = body
            .get("accountId")
            .or_else(|| body.get("account_id"))
            .is_some();
        let account_id = body
            .get("accountId")
            .or_else(|| body.get("account_id"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);
        inspect_opt_text_clean(account_id.as_deref())?;

        let now = now_millis();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                if let Some(ref aid) = account_id {
                    let exists: Option<i64> = tx
                        .query_row(
                            "SELECT 1 FROM provider_accounts WHERE id = ?1 LIMIT 1",
                            [aid],
                            |r| r.get(0),
                        )
                        .optional()?;
                    if exists.is_none() {
                        return Err(DbError::NotFound {
                            code: "provider_account_not_found",
                            message: format!("Provider account {aid} not found"),
                        });
                    }
                }
                let bumped_bots = persist_provider_binding_on_tx(
                    tx,
                    self.data_dir(),
                    &ProviderBindingWrite {
                        binding_id: bid,
                        harness: &harness,
                        model: &model,
                        auth_mode: &auth_mode,
                        vault_ref: vault_ref.as_deref(),
                        endpoint: endpoint.as_deref(),
                        adapter: adapter.as_deref(),
                        account_id: account_id.as_deref(),
                        account_key_present,
                        write_mode_actor,
                    },
                    now,
                )?;
                let final_account_id: Option<String> = tx
                    .query_row(
                        "SELECT account_id FROM provider_bindings WHERE binding_id = ?1 LIMIT 1",
                        [bid],
                        |r| r.get(0),
                    )
                    .optional()?
                    .flatten();
                Ok(json!({
                    "bindingId": bid,
                    "harness": harness,
                    "model": model,
                    "authMode": auth_mode,
                    "vaultRef": vault_ref,
                    "endpoint": endpoint,
                    "adapter": adapter,
                    "accountId": final_account_id,
                    "affectedBots": bumped_bots
                }))
            })
        })
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn switch_bot_binding(
        &self,
        bot_id: &str,
        new_binding_id: &str,
        expected_binding_generation: i64,
    ) -> Result<Value, DbError> {
        self.switch_bot_binding_as(bot_id, new_binding_id, expected_binding_generation, None)
    }

    pub fn switch_bot_binding_as(
        &self,
        bot_id: &str,
        new_binding_id: &str,
        expected_binding_generation: i64,
        write_mode_actor: Option<&str>,
    ) -> Result<Value, DbError> {
        let target_binding =
            validate_binding_switch_input(new_binding_id, expected_binding_generation)?;
        let bot = self.get_bot(bot_id)?;
        let bid = bot
            .get("botId")
            .and_then(Value::as_str)
            .unwrap_or(bot_id)
            .to_string();
        let now = now_millis();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                switch_bot_binding_on_tx(
                    tx,
                    &bid,
                    target_binding,
                    expected_binding_generation,
                    now,
                )?;
                ensure_bot_channel_bindings_allow_auth_on_conn(tx, self.data_dir(), &bid)?;
                if let Some(actor) = write_mode_actor {
                    crate::write::set_policy_flag_on_tx(
                        tx,
                        &format!("bot_write_mode_actor:{bid}"),
                        actor,
                        now,
                    )?;
                }
                Ok(())
            })
        })?;
        self.get_bot(&bid)
    }

    pub fn upsert_exec_host(&self, body: &Value) -> Result<Value, DbError> {
        let host_id = body
            .get("hostId")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string)
            .unwrap_or_else(new_uuid);
        let kind = body
            .get("kind")
            .and_then(Value::as_str)
            .filter(|k| matches!(*k, "local" | "ssh" | "remote_agentflow"))
            .unwrap_or("local")
            .to_string();
        let label = body
            .get("label")
            .and_then(Value::as_str)
            .unwrap_or("Local Host")
            .to_string();
        let now = now_millis();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                tx.execute(
                    "INSERT INTO bot_exec_hosts (host_id, kind, label, address, state, created_at, updated_at) \
                     VALUES (?1, ?2, ?3, ?4, 'ready', ?5, ?5) \
                     ON CONFLICT(host_id) DO UPDATE SET label = excluded.label, address = excluded.address, updated_at = excluded.updated_at",
                    params![host_id, kind, label, body.get("address").and_then(Value::as_str), now],
                )?;
                Ok(json!({ "hostId": host_id, "kind": kind, "label": label, "state": "ready" }))
            })
        })
    }

    pub fn revoke_bot_page(&self, bot_id: &str, page_id: &str) -> Result<Value, DbError> {
        let bot = self.get_bot(bot_id)?;
        let bid = bot
            .get("botId")
            .and_then(Value::as_str)
            .unwrap_or(bot_id)
            .to_string();
        let now = now_millis();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let existing: Option<(String, String)> = tx
                    .query_row(
                        "SELECT title, compiled_sha256 FROM bot_pages WHERE page_id = ?1 AND bot_id = ?2 LIMIT 1",
                        params![page_id, bid],
                        |r| Ok((r.get(0)?, r.get(1)?)),
                    )
                    .optional()?;
                let Some((title, compiled_sha256)) = existing else {
                    return Err(DbError::NotFound {
                        code: "page_not_found",
                        message: format!("Page {page_id} not found"),
                    });
                };
                tx.execute(
                    "UPDATE bot_pages \
                     SET visibility = 'private', approved_version = NULL, share_approval_id = NULL, \
                     share_approval_digest = NULL, revoked_at = COALESCE(revoked_at, ?1), updated_at = ?1 \
                     WHERE page_id = ?2 AND bot_id = ?3",
                    params![now, page_id, bid],
                )?;
                let event_payload =
                    build_bot_page_updated_event_payload(&BotPageUpdatedEvent {
                        page_id,
                        bot_id: &bid,
                        title: &title,
                        visibility: "private",
                        action: "revoked",
                        bundle_sha256: &compiled_sha256,
                        updated_at_ms: now,
                    });
                append_event_on_conn(tx, None, "bot.page_updated", &event_payload)?;
                Ok(())
            })
        })?;
        let page = self.get_bot_page(&bid, page_id)?;
        Ok(json!({ "ok": true, "revoked": true, "page": page }))
    }

    pub fn force_delete_bot_worktree(
        &self,
        bot_id: &str,
        worktree_id: &str,
    ) -> Result<Value, DbError> {
        let now = now_millis();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let row: Option<(String, String, String)> = tx
                    .query_row(
                        "SELECT slug, canonical_path, status FROM bot_worktrees \
                         WHERE worktree_id = ?1 AND bot_id = ?2 LIMIT 1",
                        params![worktree_id, bot_id],
                        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                    )
                    .optional()?;
                let Some((slug, canonical_path, status)) = row else {
                    return Err(DbError::NotFound {
                        code: "worktree_not_found",
                        message: format!("Worktree {worktree_id} not found"),
                    });
                };
                if status == "RELEASED" {
                    return Err(DbError::Conflict {
                        code: "worktree_already_retired",
                        message: format!("Worktree {worktree_id} is already retired"),
                    });
                }
                tx.execute(
                    "UPDATE bot_worktrees SET status = 'RELEASED', updated_at = ?2 \
                     WHERE worktree_id = ?1",
                    params![worktree_id, now],
                )?;
                tx.execute(
                    "INSERT OR IGNORE INTO retired_worktree_slugs \
                     (slug, canonical_path, retired_reason, retired_at) \
                     VALUES (?1, ?2, 'owner_force_delete', ?3)",
                    params![slug, canonical_path, now],
                )?;
                append_event_on_conn(
                    tx,
                    None,
                    "bot.worktree.force_deleted",
                    &json!({
                        "botId": bot_id,
                        "worktreeId": worktree_id,
                        "slug": slug
                    }),
                )?;
                Ok(json!({
                    "ok": true,
                    "retired": true,
                    "worktreeId": worktree_id,
                    "tombstone": {
                        "slug": slug,
                        "canonicalPath": canonical_path,
                        "retiredReason": "owner_force_delete",
                        "retiredAt": now
                    }
                }))
            })
        })
    }

    pub fn replace_bot_route_steps(
        &self,
        bot_id: &str,
        routine_key: &str,
        steps: &[Value],
    ) -> Result<Vec<Value>, DbError> {
        let bot = self.get_bot(bot_id)?;
        let bid = bot
            .get("botId")
            .and_then(Value::as_str)
            .unwrap_or(bot_id)
            .to_string();
        let mut normalized = Vec::with_capacity(steps.len());
        let mut seen_seqs = std::collections::HashSet::new();
        for (idx, step) in steps.iter().enumerate() {
            let step_key = step
                .get("stepKey")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| DbError::InvalidInput {
                    code: "invalid_route_steps",
                    message: "Each route step requires a non-empty stepKey".to_string(),
                })?
                .to_string();
            let slot = step
                .get("slot")
                .and_then(Value::as_str)
                .filter(|s| matches!(*s, "bot_turn" | "bot_draft" | "bot_polish" | "bot_media"))
                .ok_or_else(|| DbError::InvalidInput {
                    code: "invalid_route_steps",
                    message: "Invalid route step slot".to_string(),
                })?
                .to_string();
            let binding_id = step
                .get("bindingId")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| DbError::InvalidInput {
                    code: "invalid_route_steps",
                    message: "Each route step requires bindingId".to_string(),
                })?
                .to_string();
            let seq = step
                .get("seq")
                .and_then(Value::as_i64)
                .unwrap_or((idx + 1) as i64);
            if seq < 1 || !seen_seqs.insert(seq) {
                return Err(DbError::InvalidInput {
                    code: "invalid_route_steps",
                    message: "Route step seq must be positive and unique".to_string(),
                });
            }
            let required_caps = step
                .get("requiredCaps")
                .filter(|v| v.is_array())
                .cloned()
                .unwrap_or_else(|| json!([]));
            let params_val = step
                .get("params")
                .filter(|v| v.is_object())
                .cloned()
                .unwrap_or_else(|| json!({}));
            normalized.push((
                seq,
                step_key,
                slot,
                binding_id,
                serde_json::to_string(&required_caps)?,
                serde_json::to_string(&params_val)?,
            ));
        }

        let now = now_millis();
        let rkey = routine_key.to_string();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                for (_, _, _, binding_id, _, _) in &normalized {
                    let exists: Option<i64> = tx
                        .query_row(
                            "SELECT 1 FROM provider_bindings WHERE binding_id = ?1 LIMIT 1",
                            [binding_id],
                            |r| r.get(0),
                        )
                        .optional()?;
                    if exists.is_none() {
                        return Err(DbError::NotFound {
                            code: "binding_not_found",
                            message: format!("Provider binding {binding_id} not found"),
                        });
                    }
                }
                tx.execute(
                    "DELETE FROM bot_route_steps WHERE bot_id = ?1 AND routine_key = ?2",
                    params![bid, rkey],
                )?;
                for (seq, step_key, slot, binding_id, caps_json, params_json) in &normalized {
                    tx.execute(
                        "INSERT INTO bot_route_steps \
                         (bot_id, routine_key, seq, step_key, slot, binding_id, required_caps_json, params_json, created_at, updated_at) \
                         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?9)",
                        params![
                            bid,
                            rkey,
                            seq,
                            step_key,
                            slot,
                            binding_id,
                            caps_json,
                            params_json,
                            now
                        ],
                    )?;
                }
                ensure_bot_channel_bindings_allow_auth_on_conn(tx, self.data_dir(), &bid)?;
                append_event_on_conn(
                    tx,
                    None,
                    "bot.route_steps.updated",
                    &json!({ "botId": bid, "routineKey": rkey, "count": normalized.len() }),
                )?;
                Ok(())
            })
        })?;
        let all = self.list_bot_route_steps(&bid)?;
        Ok(all
            .into_iter()
            .filter(|s| s.get("routineKey").and_then(Value::as_str) == Some(routine_key))
            .collect())
    }

    pub fn cancel_workflow_run(&self, run_id: &str) -> Result<Value, DbError> {
        let now = now_millis();
        let rid = run_id.to_string();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let status: Option<String> = tx
                    .query_row(
                        "SELECT status FROM workflow_runs WHERE workflow_run_id = ?1 LIMIT 1",
                        [&rid],
                        |r| r.get(0),
                    )
                    .optional()?;
                if status.is_none() {
                    return Err(DbError::NotFound {
                        code: "workflow_run_not_found",
                        message: format!("Workflow run {rid} not found"),
                    });
                }
                tx.execute(
                    "UPDATE workflow_runs SET status = 'CANCELLED', updated_at = ?2 \
                     WHERE workflow_run_id = ?1 AND status NOT IN ('SUCCEEDED', 'FAILED', 'CANCELLED')",
                    params![rid, now],
                )?;
                tx.execute(
                    "UPDATE workflow_handoffs SET state = 'superseded', updated_at = ?2 \
                     WHERE workflow_run_id = ?1 AND state IN ('queued', 'dispatched')",
                    params![rid, now],
                )?;
                append_event_on_conn(
                    tx,
                    None,
                    "workflow.run.cancelled",
                    &json!({ "workflowRunId": rid }),
                )?;
                Ok(())
            })
        })?;
        let runs = self.list_workflow_runs(None)?;
        runs.into_iter()
            .find(|r| r.get("workflowRunId").and_then(Value::as_str) == Some(run_id))
            .ok_or_else(|| DbError::NotFound {
                code: "workflow_run_not_found",
                message: format!("Workflow run {run_id} not found"),
            })
    }

    pub fn upsert_bot_watch_cursor(&self, body: &Value) -> Result<Value, DbError> {
        let now = now_millis();
        if body.get("action").and_then(Value::as_str) == Some("set_disabled") {
            let watch_id = body
                .get("watchId")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| DbError::InvalidInput {
                    code: "invalid_watch_request",
                    message: "watchId is required".to_string(),
                })?
                .to_string();
            let disabled = body
                .get("disabled")
                .and_then(Value::as_bool)
                .ok_or_else(|| DbError::InvalidInput {
                    code: "invalid_watch_request",
                    message: "disabled boolean is required".to_string(),
                })?;
            self.with_conn(|conn| {
                with_write_tx(conn, |tx| {
                    ensure_not_estopped_on_conn(tx)?;
                    let changed = tx.execute(
                        "UPDATE bot_watch_cursors SET watch_disabled = ?2, updated_at = ?3 WHERE watch_id = ?1",
                        params![watch_id, i64::from(disabled), now],
                    )?;
                    if changed == 0 {
                        return Err(DbError::NotFound {
                            code: "watch_not_found",
                            message: format!("Watch cursor {watch_id} not found"),
                        });
                    }
                    Ok(())
                })
            })?;
            let list = self.list_bot_watch_cursors(None)?;
            let cursor = list
                .into_iter()
                .find(|w| w.get("watchId").and_then(Value::as_str) == Some(&watch_id))
                .unwrap_or(Value::Null);
            return Ok(json!({
                "watchId": watch_id,
                "watchDisabled": disabled,
                "updated": true,
                "cursor": cursor
            }));
        }

        let spec = body.get("spec").unwrap_or(body);
        let bot_id_raw = spec
            .get("botId")
            .or_else(|| body.get("botId"))
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| DbError::InvalidInput {
                code: "invalid_watch_request",
                message: "botId is required".to_string(),
            })?;
        let bot = self.get_bot(bot_id_raw)?;
        let bid = bot
            .get("botId")
            .and_then(Value::as_str)
            .unwrap_or(bot_id_raw)
            .to_string();
        let watch_id = spec
            .get("watchId")
            .or_else(|| body.get("watchId"))
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string)
            .unwrap_or_else(new_uuid);
        let routine_id = spec
            .get("routineId")
            .or_else(|| body.get("routineId"))
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .unwrap_or("default")
            .to_string();
        let baseline_recorded = body
            .get("baselineRecorded")
            .and_then(Value::as_bool)
            .unwrap_or(true);
        let change_seq = body.get("changeSeq").and_then(Value::as_i64).unwrap_or(0);
        let last_digest = body
            .get("lastDigestSha256")
            .and_then(Value::as_str)
            .map(ToString::to_string);
        let watermark = body
            .get("watermark")
            .cloned()
            .unwrap_or_else(|| spec.clone());
        let watermark_json = serde_json::to_string(&watermark)?;
        let consecutive_errors = body
            .get("consecutiveErrors")
            .and_then(Value::as_i64)
            .unwrap_or(0);
        let watch_disabled = body
            .get("watchDisabled")
            .and_then(Value::as_bool)
            .unwrap_or(false);

        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                ensure_not_estopped_on_conn(tx)?;
                tx.execute(
                    "INSERT INTO bot_watch_cursors \
                     (watch_id, bot_id, routine_id, baseline_recorded, change_seq, last_digest_sha256, \
                      watermark_json, consecutive_errors, needs_you_card_id, watch_disabled, updated_at) \
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, NULL, ?9, ?10) \
                     ON CONFLICT(watch_id) DO UPDATE SET \
                     routine_id = excluded.routine_id, baseline_recorded = excluded.baseline_recorded, \
                     change_seq = excluded.change_seq, last_digest_sha256 = excluded.last_digest_sha256, \
                     watermark_json = excluded.watermark_json, consecutive_errors = excluded.consecutive_errors, \
                     watch_disabled = excluded.watch_disabled, updated_at = excluded.updated_at",
                    params![
                        watch_id,
                        bid,
                        routine_id,
                        i64::from(baseline_recorded),
                        change_seq,
                        last_digest,
                        watermark_json,
                        consecutive_errors,
                        i64::from(watch_disabled),
                        now
                    ],
                )?;
                append_event_on_conn(
                    tx,
                    None,
                    "bot.watch.upserted",
                    &json!({ "watchId": watch_id, "botId": bid, "routineId": routine_id }),
                )?;
                Ok(())
            })
        })?;
        let list = self.list_bot_watch_cursors(Some(&bid))?;
        let cursor = list
            .into_iter()
            .find(|w| w.get("watchId").and_then(Value::as_str) == Some(&watch_id))
            .unwrap_or(Value::Null);
        Ok(json!({ "watchId": watch_id, "cursor": cursor }))
    }

    pub fn delete_bot_channel_binding(
        &self,
        bot_id: &str,
        connector_id: &str,
    ) -> Result<bool, DbError> {
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let changed = tx.execute(
                    "DELETE FROM bot_channel_bindings WHERE bot_id = ?1 AND connector_id = ?2",
                    params![bot_id, connector_id],
                )?;
                if changed > 0 {
                    append_event_on_conn(
                        tx,
                        None,
                        "bot.channel_binding.deleted",
                        &json!({ "botId": bot_id, "connectorId": connector_id }),
                    )?;
                }
                Ok(changed > 0)
            })
        })
    }

    pub fn create_bot_routine(&self, bot_id: &str, body: &Value) -> Result<Value, DbError> {
        let bot = self.get_bot(bot_id)?;
        let bid = bot
            .get("botId")
            .and_then(Value::as_str)
            .unwrap_or(bot_id)
            .to_string();
        if bot.get("state").and_then(Value::as_str) == Some("archived") {
            return Err(DbError::Conflict {
                code: "bot_archived",
                message: format!("Bot {bid} is archived"),
            });
        }
        let routine_id = self
            .with_conn(|conn| with_write_tx(conn, |tx| create_bot_routine_on_tx(tx, &bid, body)))?;

        let routines = self.list_bot_routines(&bid)?;
        routines
            .into_iter()
            .find(|r| r.get("routineId").and_then(Value::as_str) == Some(&routine_id))
            .ok_or_else(|| DbError::NotFound {
                code: "routine_not_found",
                message: format!("Routine {routine_id} not found"),
            })
    }

    pub fn accept_first_chat_onboarding_routine(
        &self,
        bot_id: &str,
        routine_slug: &str,
        title: &str,
        prompt_md: &str,
        cron: &str,
        schedule_mode: &str,
    ) -> Result<Value, DbError> {
        let bot = self.get_bot(bot_id)?;
        let bid = bot
            .get("botId")
            .and_then(Value::as_str)
            .unwrap_or(bot_id)
            .to_string();
        if bot.get("state").and_then(Value::as_str) == Some("archived") {
            return Err(DbError::Conflict {
                code: "bot_archived",
                message: format!("Bot {bid} is archived"),
            });
        }
        let bare_id = routine_slug.trim();
        if bare_id.is_empty() {
            return Err(DbError::InvalidInput {
                code: "invalid_routine_id",
                message: "routineId is required".to_string(),
            });
        }
        let scoped_id = if bare_id.starts_with(&format!("{bid}:")) {
            bare_id.to_string()
        } else {
            format!("{bid}:{bare_id}")
        };
        let watch_id = format!("rt_{bid}_{bare_id}")
            .chars()
            .take(128)
            .collect::<String>();
        let meta = json!({
            "catalogRoutineId": bare_id,
            "title": title,
            "promptMd": prompt_md,
            "triggerKind": "cron",
            "cron": cron,
            "scheduleMode": schedule_mode,
            "timeOfDay": "09:00",
            "daysOfWeek": ["mon", "tue", "wed", "thu", "fri"]
        });
        let watermark_json = serde_json::to_string(&json!({ "routineMeta": meta }))?;
        let now = now_millis();

        let (already_existed, resolved_title, resolved_cron, resolved_state) =
            self.with_conn(|conn| {
                with_write_tx(conn, |tx| {
                    if is_estop_on_conn(tx)? {
                        return Err(DbError::Conflict {
                            code: "E_ESTOP",
                            message: "Onboarding blocked while E-Stop is active".to_string(),
                        });
                    }
                    let existing: Option<(String, i64, Option<String>)> = tx
                        .query_row(
                            "SELECT c.watermark_json, c.watch_disabled, s.state \
                             FROM bot_watch_cursors c \
                             LEFT JOIN trigger_routine_state s ON s.routine_id = c.routine_id \
                             WHERE c.bot_id = ?1 AND c.routine_id IN (?2, ?3) LIMIT 1",
                            params![bid, scoped_id, bare_id],
                            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                        )
                        .optional()?;
                    if let Some((wm_raw, disabled, state_opt)) = existing {
                        let parsed = serde_json::from_str::<Value>(&wm_raw).unwrap_or(Value::Null);
                        let rm = parsed.get("routineMeta");
                        let existing_title = rm
                            .and_then(|m| m.get("title"))
                            .and_then(Value::as_str)
                            .unwrap_or(title)
                            .to_string();
                        let existing_cron = rm
                            .and_then(|m| m.get("cron"))
                            .and_then(Value::as_str)
                            .unwrap_or(cron)
                            .to_string();
                        let state = state_opt.unwrap_or_else(|| {
                            if disabled != 0 {
                                "paused".to_string()
                            } else {
                                "enabled".to_string()
                            }
                        });
                        return Ok((true, existing_title, existing_cron, state));
                    }
                    tx.execute(
                        "INSERT INTO bot_watch_cursors \
                         (watch_id, bot_id, routine_id, baseline_recorded, change_seq, last_digest_sha256, \
                          watermark_json, consecutive_errors, needs_you_card_id, watch_disabled, updated_at) \
                         VALUES (?1, ?2, ?3, 0, 0, NULL, ?4, 0, NULL, 1, ?5)",
                        params![watch_id, bid, scoped_id, watermark_json, now],
                    )?;
                    tx.execute(
                        "INSERT OR REPLACE INTO trigger_routine_state \
                         (routine_id, bot_id, state) \
                         VALUES (?1, ?2, 'paused')",
                        params![scoped_id, bid],
                    )?;
                    append_event_on_conn(
                        tx,
                        None,
                        "bot.routine.created",
                        &json!({ "botId": bid, "routineId": scoped_id }),
                    )?;
                    append_schedule_updated_on_conn(
                        tx,
                        &ScheduleUpdatedEvent {
                            action: "routine_created",
                            bot_id: Some(&bid),
                            routine_id: Some(&scoped_id),
                            run_id: None,
                            paused: Some(true),
                            estop: None,
                        },
                    )?;
                    Ok((
                        false,
                        title.to_string(),
                        cron.to_string(),
                        "paused".to_string(),
                    ))
                })
            })?;

        Ok(json!({
            "accepted": true,
            "botId": bid,
            "routineId": scoped_id,
            "paused": resolved_state == "paused",
            "state": resolved_state,
            "cron": resolved_cron,
            "title": resolved_title,
            "alreadyExisted": already_existed,
        }))
    }

    pub fn upsert_bot_mcp_connection(
        &self,
        bot_id: &str,
        connector_id: &str,
        tool_manifest_sha256: &str,
        verified_read_only: bool,
        vault_ref: &str,
    ) -> Result<Value, DbError> {
        let cid = connector_id.trim();
        if cid.is_empty()
            || cid.len() > 128
            || !cid
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
        {
            return Err(DbError::InvalidInput {
                code: "invalid_mcp_connector",
                message: "connectorId must be 1..=128 characters of [a-zA-Z0-9._-]".to_string(),
            });
        }
        if cid == "desk" {
            return Err(DbError::InvalidInput {
                code: "reserved_connector_id",
                message: "Connector id 'desk' is reserved for the local Desk MCP server"
                    .to_string(),
            });
        }
        let sha = tool_manifest_sha256.trim();
        if sha.len() != 64 || !sha.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) {
            return Err(DbError::InvalidInput {
                code: "invalid_mcp_connector",
                message: "toolManifestSha256 must be a 64-character lowercase hex string"
                    .to_string(),
            });
        }
        let vref = vault_ref.trim();
        if !vref.starts_with("vault:") || vref.len() <= "vault:".len() {
            return Err(DbError::InvalidInput {
                code: "invalid_mcp_connector",
                message: "vaultRef must start with 'vault:'".to_string(),
            });
        }

        let bot = self.get_bot(bot_id)?;
        let bid = bot
            .get("botId")
            .and_then(Value::as_str)
            .unwrap_or(bot_id)
            .to_string();
        if bot.get("state").and_then(Value::as_str) == Some("archived") {
            return Err(DbError::Conflict {
                code: "bot_archived",
                message: format!("Bot {bid} is archived"),
            });
        }

        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                if is_estop_on_conn(tx)? {
                    return Err(DbError::Conflict {
                        code: "E_ESTOP",
                        message: "MCP connector registration blocked while E-Stop is active"
                            .to_string(),
                    });
                }
                tx.execute(
                    "INSERT INTO bot_connections \
                     (bot_id, connector_id, tool_manifest_sha256, verified_read_only, vault_ref) \
                     VALUES (?1, ?2, ?3, ?4, ?5) \
                     ON CONFLICT(bot_id, connector_id) DO UPDATE SET \
                       tool_manifest_sha256 = excluded.tool_manifest_sha256, \
                       verified_read_only = excluded.verified_read_only, \
                       vault_ref = excluded.vault_ref",
                    params![bid, cid, sha, i64::from(verified_read_only), vref],
                )?;
                append_event_on_conn(
                    tx,
                    None,
                    "bot.mcp_connector.registered",
                    &json!({
                        "botId": bid,
                        "connectorId": cid,
                        "verifiedReadOnly": verified_read_only,
                    }),
                )?;
                Ok(())
            })
        })?;

        Ok(json!({
            "botId": bid,
            "connectorId": cid,
            "toolManifestSha256": sha,
            "verifiedReadOnly": verified_read_only,
            "vaultRef": vref,
        }))
    }

    pub fn patch_bot_routine(
        &self,
        bot_id: &str,
        routine_id: &str,
        patch: &Value,
    ) -> Result<Value, DbError> {
        crate::validation::validate_schedule_payload_dates(patch)?;
        if let Some(trig) = patch.get("trigger") {
            crate::validation::validate_schedule_payload_dates(trig)?;
        }
        let bot = self.get_bot(bot_id)?;
        let bid = bot
            .get("botId")
            .and_then(Value::as_str)
            .unwrap_or(bot_id)
            .to_string();
        let scoped_alt = if routine_id.starts_with(&format!("{bid}:")) {
            routine_id.to_string()
        } else {
            format!("{bid}:{routine_id}")
        };
        let now = now_millis();

        let resolved_id = self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let row: Option<(String, String, i64)> = tx
                    .query_row(
                        "SELECT routine_id, watermark_json, watch_disabled FROM bot_watch_cursors \
                         WHERE bot_id = ?1 AND routine_id IN (?2, ?3) LIMIT 1",
                        params![bid, routine_id, scoped_alt],
                        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                    )
                    .optional()?;
                let Some((resolved, wm_raw, cur_disabled)) = row else {
                    return Err(DbError::NotFound {
                        code: "routine_not_found",
                        message: format!("Routine {routine_id} not found"),
                    });
                };
                let new_disabled = patch
                    .get("paused")
                    .and_then(Value::as_bool)
                    .unwrap_or(cur_disabled != 0);
                if patch.get("paused").and_then(Value::as_bool) == Some(false) {
                    ensure_not_estopped_on_conn(tx)?;
                }
                let mut wm: Value =
                    serde_json::from_str(&wm_raw).unwrap_or_else(|_| json!({}));
                let mut meta = wm
                    .get("routineMeta")
                    .and_then(Value::as_object)
                    .cloned()
                    .unwrap_or_default();
                let prev_mode = meta
                    .get("scheduleMode")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .map(str::to_ascii_lowercase);
                let mut reset_first_chat_state = false;
                if let Some(patch_obj) = patch.as_object() {
                    for (k, v) in patch_obj {
                        if k == "paused" {
                            continue;
                        }
                        if v.is_null()
                            && matches!(
                                k.as_str(),
                                "title" | "promptMd" | "cron" | "scheduleMode" | "deepDrill" | "timezone"
                            )
                        {
                            continue;
                        }
                        if v.is_null() && matches!(k.as_str(), "quietHours" | "workflowId") {
                            meta.remove(k.as_str());
                            continue;
                        }
                        meta.insert(k.clone(), v.clone());
                    }
                    normalize_routine_meta_fields(&mut meta);
                    if let Some(dd) = patch_obj.get("deepDrill").and_then(Value::as_bool) {
                        if dd {
                            meta.insert(
                                "executionMode".to_string(),
                                json!("rewrite_and_execute"),
                            );
                        } else {
                            meta.remove("executionMode");
                        }
                    } else if let Some(mode) = patch_obj.get("executionMode").and_then(Value::as_str)
                    {
                        meta.insert(
                            "deepDrill".to_string(),
                            json!(mode.eq_ignore_ascii_case("rewrite_and_execute")),
                        );
                    }
                    if let Some(mode) = patch_obj.get("scheduleMode").and_then(Value::as_str) {
                        let norm_mode = mode.trim().to_ascii_lowercase();
                        if norm_mode == "first_chat" && prev_mode.as_deref() != Some("first_chat") {
                            reset_first_chat_state = true;
                        }
                        match norm_mode.as_str() {
                            "custom" => {
                                meta.remove("timeOfDay");
                                meta.remove("daysOfWeek");
                                meta.remove("dayOfMonth");
                            }
                            "daily" => {
                                meta.remove("daysOfWeek");
                                meta.remove("dayOfMonth");
                            }
                            "weekdays" => {
                                meta.remove("dayOfMonth");
                            }
                            "weekly" => {
                                meta.remove("dayOfMonth");
                            }
                            "monthly" => {
                                meta.remove("daysOfWeek");
                            }
                            _ => {}
                        }
                    }
                }
                if let Some(wm_obj) = wm.as_object_mut() {
                    wm_obj.insert("routineMeta".to_string(), Value::Object(meta));
                    if reset_first_chat_state {
                        wm_obj.remove("firstChatObservedAt");
                        wm_obj.remove("firstChatTriggeredAt");
                    }
                }
                let next_wm = serde_json::to_string(&wm)?;
                if reset_first_chat_state {
                    tx.execute(
                        "UPDATE bot_watch_cursors SET watermark_json = ?3, watch_disabled = ?4, baseline_recorded = 0, updated_at = ?5 \
                         WHERE bot_id = ?1 AND routine_id = ?2",
                        params![bid, resolved, next_wm, i64::from(new_disabled), now],
                    )?;
                } else {
                    tx.execute(
                        "UPDATE bot_watch_cursors SET watermark_json = ?3, watch_disabled = ?4, updated_at = ?5 \
                         WHERE bot_id = ?1 AND routine_id = ?2",
                        params![bid, resolved, next_wm, i64::from(new_disabled), now],
                    )?;
                }
                let next_state = if new_disabled { "paused" } else { "enabled" };
                tx.execute(
                    "INSERT OR REPLACE INTO trigger_routine_state \
                     (routine_id, bot_id, state) \
                     VALUES (?1, ?2, ?3)",
                    params![resolved, bid, next_state],
                )?;
                append_event_on_conn(
                    tx,
                    None,
                    "bot.routine.updated",
                    &json!({ "botId": bid, "routineId": resolved, "paused": new_disabled }),
                )?;
                append_schedule_updated_on_conn(
                    tx,
                    &ScheduleUpdatedEvent {
                        action: "routine_updated",
                        bot_id: Some(&bid),
                        routine_id: Some(&resolved),
                        run_id: None,
                        paused: Some(new_disabled),
                        estop: None,
                    },
                )?;
                Ok(resolved)
            })
        })?;

        let routines = self.list_bot_routines(&bid)?;
        routines
            .into_iter()
            .find(|r| r.get("routineId").and_then(Value::as_str) == Some(&resolved_id))
            .ok_or_else(|| DbError::NotFound {
                code: "routine_not_found",
                message: format!("Routine {routine_id} not found"),
            })
    }

    pub fn delete_bot_routine(&self, bot_id: &str, routine_id: &str) -> Result<Value, DbError> {
        let bot = self.get_bot(bot_id)?;
        let bid = bot
            .get("botId")
            .and_then(Value::as_str)
            .unwrap_or(bot_id)
            .to_string();
        let scoped_alt = if routine_id.starts_with(&format!("{bid}:")) {
            routine_id.to_string()
        } else {
            format!("{bid}:{routine_id}")
        };
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let resolved: Option<String> = tx
                    .query_row(
                        "SELECT routine_id FROM bot_watch_cursors \
                         WHERE bot_id = ?1 AND routine_id IN (?2, ?3) LIMIT 1",
                        params![bid, routine_id, scoped_alt],
                        |r| r.get(0),
                    )
                    .optional()?;
                let Some(resolved_id) = resolved else {
                    return Err(DbError::NotFound {
                        code: "routine_not_found",
                        message: format!("Routine {routine_id} not found"),
                    });
                };
                tx.execute(
                    "DELETE FROM bot_watch_cursors WHERE bot_id = ?1 AND routine_id = ?2",
                    params![bid, resolved_id],
                )?;
                tx.execute(
                    "DELETE FROM trigger_routine_state WHERE routine_id = ?1 AND (bot_id = ?2 OR bot_id IS NULL)",
                    params![resolved_id, bid],
                )?;
                append_event_on_conn(
                    tx,
                    None,
                    "bot.routine.deleted",
                    &json!({ "botId": bid, "routineId": resolved_id }),
                )?;
                append_schedule_updated_on_conn(
                    tx,
                    &ScheduleUpdatedEvent {
                        action: "routine_deleted",
                        bot_id: Some(&bid),
                        routine_id: Some(&resolved_id),
                        run_id: None,
                        paused: None,
                        estop: None,
                    },
                )?;
                Ok(json!({ "ok": true, "routineId": resolved_id }))
            })
        })
    }

    pub fn has_pending_first_chat_trigger(
        &self,
        bot_id: &str,
        routine_id: &str,
    ) -> Result<bool, DbError> {
        self.with_conn(|conn| {
            let Some((_, wm, watch_disabled, baseline_recorded)) =
                load_routine_cursor_meta_on_conn(conn, bot_id, routine_id)?
            else {
                return Ok(false);
            };
            if watch_disabled || baseline_recorded != 0 {
                return Ok(false);
            }
            if wm.get("firstChatTriggeredAt").is_some_and(|v| !v.is_null()) {
                return Ok(false);
            }
            if wm.get("firstChatObservedAt").is_some_and(|v| !v.is_null()) {
                return Ok(true);
            }
            let has_chat: bool = conn.query_row(
                "SELECT EXISTS(SELECT 1 FROM bot_chat_messages \
                 WHERE bot_id = ?1 AND role = 'user' \
                   AND (client_message_id IS NULL OR client_message_id NOT LIKE 'routine:%'))",
                params![bot_id],
                |r| r.get(0),
            )?;
            Ok(has_chat)
        })
    }

    pub fn get_bot_run_state(&self, run_id: &str) -> Result<Option<String>, DbError> {
        self.with_conn(|conn| {
            conn.query_row(
                "SELECT state FROM bot_runs WHERE run_id = ?1 LIMIT 1",
                [run_id],
                |r| r.get(0),
            )
            .optional()
            .map_err(DbError::from)
        })
    }

    pub fn get_first_chat_routine_status(
        &self,
        bot_id: &str,
        routine_id: &str,
    ) -> Result<(bool, bool), DbError> {
        let pending = self.has_pending_first_chat_trigger(bot_id, routine_id)?;
        let triggered = self.with_conn(|conn| {
            let Some((_, wm, _, baseline_recorded)) =
                load_routine_cursor_meta_on_conn(conn, bot_id, routine_id)?
            else {
                return Ok(false);
            };
            Ok(baseline_recorded != 0
                || wm.get("firstChatTriggeredAt").is_some_and(|v| !v.is_null()))
        })?;
        Ok((pending, triggered))
    }

    pub fn reconcile_orphaned_bot_routine_runs_on_boot(&self) -> Result<usize, DbError> {
        let now = now_millis();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let mut stmt = tx.prepare(
                    "SELECT run_id, bot_id, routine_id FROM bot_runs \
                     WHERE routine_id IS NOT NULL AND finished_at IS NULL \
                       AND state IN ('RUNNING', 'WAITING_APPROVAL')",
                )?;
                let orphaned: Vec<(String, String, String)> = stmt
                    .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
                    .collect::<Result<Vec<_>, _>>()?;
                drop(stmt);
                let mut count = 0usize;
                for (run_id, bot_id, routine_id) in orphaned {
                    let changed = tx.execute(
                        "UPDATE bot_runs SET state = 'FAILED', finished_at = ?2, updated_at = ?2 \
                         WHERE run_id = ?1 AND finished_at IS NULL",
                        params![run_id, now],
                    )?;
                    if changed > 0 {
                        count += 1;
                        tx.execute(
                            "UPDATE bot_approvals SET status = 'void' \
                             WHERE bot_id = ?1 AND run_id = ?2 AND status = 'pending'",
                            params![bot_id, run_id],
                        )?;
                        tx.execute(
                            "DELETE FROM desk_flags WHERE key = ?1",
                            params![format!("routine_run_input:{run_id}")],
                        )?;
                        if let Some((wf_run_id, _, wf_status, wf_seq)) =
                            resolve_trusted_linked_workflow_run_on_conn(
                                tx,
                                &bot_id,
                                &run_id,
                                &["RUNNING", "PENDING"],
                            )?
                        {
                            tx.execute(
                                "UPDATE workflow_runs SET status = 'FAILED', state_seq = state_seq + 1, updated_at = ?5 \
                                 WHERE workflow_run_id = ?1 AND bot_id = ?2 AND status = ?3 AND state_seq = ?4",
                                params![wf_run_id, bot_id, wf_status, wf_seq, now],
                            )?;
                        }
                        append_bot_run_event_on_conn(
                            tx,
                            &run_id,
                            "bot.run.failed",
                            &json!({
                                "runId": run_id,
                                "botId": bot_id,
                                "routineId": routine_id,
                                "reason": "interrupted_by_restart"
                            }),
                            Some(now),
                        )?;
                        append_schedule_updated_on_conn(
                            tx,
                            &ScheduleUpdatedEvent {
                                action: "routine_run_failed",
                                bot_id: Some(&bot_id),
                                routine_id: Some(&routine_id),
                                run_id: Some(&run_id),
                                paused: None,
                                estop: None,
                            },
                        )?;
                        notify_repeated_routine_failure_on_conn(
                            tx,
                            &bot_id,
                            &routine_id,
                            Some("서버가 다시 켜져서 실행이 끊겼어요."),
                        )?;
                    }
                }
                Ok(count)
            })
        })
    }

    pub fn try_promote_queued_bot_run(
        &self,
        bot_id: &str,
        routine_id: &str,
        run_id: &str,
    ) -> Result<bool, DbError> {
        let now = now_millis();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                ensure_not_estopped_on_conn(tx)?;
                let bot = get_bot_on_conn(tx, bot_id)?;
                let bot_state = bot.get("state").and_then(Value::as_str).unwrap_or("active");
                if bot_state != "active" {
                    return Ok(false);
                }
                let Some((canonical_rid, _, watch_disabled, _)) =
                    load_routine_cursor_meta_on_conn(tx, bot_id, routine_id)?
                else {
                    return Ok(false);
                };
                if watch_disabled || is_trigger_routine_paused_on_conn(tx, bot_id, &canonical_rid)?
                {
                    return Ok(false);
                }
                let active_exists: Option<String> = tx
                    .query_row(
                        "SELECT run_id FROM bot_runs \
                         WHERE bot_id = ?1 AND routine_id = ?2 \
                           AND finished_at IS NULL \
                           AND state IN ('RUNNING', 'WAITING_APPROVAL') \
                         LIMIT 1",
                        params![bot_id, canonical_rid],
                        |r| r.get(0),
                    )
                    .optional()?;
                if active_exists.is_some() {
                    return Ok(false);
                }
                let next_queued: Option<String> = tx
                    .query_row(
                        "SELECT run_id FROM bot_runs \
                         WHERE bot_id = ?1 AND routine_id = ?2 \
                           AND finished_at IS NULL AND state = 'QUEUED' \
                         ORDER BY created_at ASC, rowid ASC LIMIT 1",
                        params![bot_id, canonical_rid],
                        |r| r.get(0),
                    )
                    .optional()?;
                if next_queued.as_deref() != Some(run_id) {
                    return Ok(false);
                }
                let changed = promote_queued_run_on_conn(tx, bot_id, &canonical_rid, run_id, now)?;
                Ok(changed)
            })
        })
    }

    pub fn promote_ready_queued_routine_runs(&self) -> Result<Vec<Value>, DbError> {
        let now = now_millis();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                if ensure_not_estopped_on_conn(tx).is_err() {
                    return Ok(Vec::new());
                }
                let mut stmt = tx.prepare(
                    "SELECT r.run_id, r.bot_id, r.routine_id \
                     FROM bot_runs r \
                     INNER JOIN bots b ON b.bot_id = r.bot_id \
                     WHERE r.routine_id IS NOT NULL \
                       AND r.finished_at IS NULL \
                       AND r.state = 'QUEUED' \
                       AND b.state = 'active' \
                       AND NOT EXISTS ( \
                           SELECT 1 FROM bot_runs a \
                           WHERE a.bot_id = r.bot_id AND a.routine_id = r.routine_id \
                             AND a.finished_at IS NULL \
                             AND a.state IN ('RUNNING', 'WAITING_APPROVAL') \
                       ) \
                     ORDER BY r.created_at ASC, r.rowid ASC",
                )?;
                let candidates: Vec<(String, String, String)> = stmt
                    .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
                    .collect::<Result<Vec<_>, _>>()?;
                drop(stmt);
                let mut promoted = Vec::new();
                let mut seen_routines: HashSet<(String, String)> = HashSet::new();
                for (run_id, bot_id, routine_id) in candidates {
                    if !seen_routines.insert((bot_id.clone(), routine_id.clone())) {
                        continue;
                    }
                    let Some((canonical_rid, wm, watch_disabled, _)) =
                        load_routine_cursor_meta_on_conn(tx, &bot_id, &routine_id)?
                    else {
                        continue;
                    };
                    if watch_disabled
                        || is_trigger_routine_paused_on_conn(tx, &bot_id, &canonical_rid)?
                    {
                        continue;
                    }
                    if !promote_queued_run_on_conn(tx, &bot_id, &canonical_rid, &run_id, now)? {
                        continue;
                    }
                    let workflow_run_id = resolve_trusted_linked_workflow_run_on_conn(
                        tx,
                        &bot_id,
                        &run_id,
                        &["PENDING", "RUNNING"],
                    )?
                    .map(|(id, _, _, _)| id);
                    let meta = wm.get("routineMeta").cloned().unwrap_or_else(|| json!({}));
                    promoted.push(json!({
                        "runId": run_id,
                        "botId": bot_id,
                        "routineId": canonical_rid,
                        "workflowRunId": workflow_run_id,
                        "meta": meta,
                    }));
                }
                Ok(promoted)
            })
        })
    }

    pub fn list_ready_queued_routine_runs_excluding(
        &self,
        excluded_run_ids: &HashSet<String>,
    ) -> Result<Vec<Value>, DbError> {
        self.with_conn(|conn| {
            if ensure_not_estopped_on_conn(conn).is_err() {
                return Ok(Vec::new());
            }
            let mut stmt = conn.prepare(
                "SELECT r.run_id, r.bot_id, r.routine_id \
                 FROM bot_runs r \
                 INNER JOIN bots b ON b.bot_id = r.bot_id \
                 WHERE r.routine_id IS NOT NULL \
                   AND r.finished_at IS NULL \
                   AND r.state = 'QUEUED' \
                   AND b.state = 'active' \
                   AND NOT EXISTS ( \
                       SELECT 1 FROM bot_runs a \
                       WHERE a.bot_id = r.bot_id AND a.routine_id = r.routine_id \
                         AND a.finished_at IS NULL \
                         AND a.state IN ('RUNNING', 'WAITING_APPROVAL') \
                   ) \
                 ORDER BY r.created_at ASC, r.rowid ASC",
            )?;
            let candidates: Vec<(String, String, String)> = stmt
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
                .collect::<Result<Vec<_>, _>>()?;
            drop(stmt);
            let mut ready = Vec::new();
            let mut seen_routines: HashSet<(String, String)> = HashSet::new();
            for (run_id, bot_id, routine_id) in candidates {
                if excluded_run_ids.contains(&run_id) {
                    continue;
                }
                if !seen_routines.insert((bot_id.clone(), routine_id.clone())) {
                    continue;
                }
                let Some((canonical_rid, wm, watch_disabled, _)) =
                    load_routine_cursor_meta_on_conn(conn, &bot_id, &routine_id)?
                else {
                    continue;
                };
                if watch_disabled
                    || is_trigger_routine_paused_on_conn(conn, &bot_id, &canonical_rid)?
                {
                    continue;
                }
                let workflow_run_id = resolve_trusted_linked_workflow_run_on_conn(
                    conn,
                    &bot_id,
                    &run_id,
                    &["PENDING", "RUNNING"],
                )?
                .map(|(id, _, _, _)| id);
                let meta = wm.get("routineMeta").cloned().unwrap_or_else(|| json!({}));
                let raw_exec_mode =
                    crate::read_bots::bot_flag_on_conn(conn, "bot_exec_mode", &bot_id)?;
                let bot_exec_mode = crate::read_bots::bot_execution_mode(raw_exec_mode.as_deref());
                let fallback_deep_drill =
                    crate::read_bots::resolve_effective_routine_deep_drill(&meta, bot_exec_mode);
                let saved_input: Value = conn
                    .query_row(
                        "SELECT value FROM desk_flags WHERE key = ?1 LIMIT 1",
                        params![format!("routine_run_input:{run_id}")],
                        |r| r.get::<_, String>(0),
                    )
                    .optional()?
                    .and_then(|raw| serde_json::from_str::<Value>(&raw).ok())
                    .unwrap_or_else(|| json!({}));
                let queued_prompt = saved_input
                    .get("prompt")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(ToString::to_string);
                let deep_drill = saved_input
                    .get("deepDrill")
                    .and_then(Value::as_bool)
                    .unwrap_or(fallback_deep_drill);
                let queued_workflow_id = saved_input
                    .get("workflowId")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(ToString::to_string);
                let trigger_source = saved_input
                    .get("triggerSource")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(ToString::to_string);
                let initiator_kind = crate::write_usage::UsageInitiatorKind::parse(
                    saved_input
                        .get("initiatorKind")
                        .and_then(Value::as_str)
                        .unwrap_or_default(),
                );
                ready.push(json!({
                    "initiatorKind": initiator_kind.as_str(),
                    "runId": run_id,
                    "botId": bot_id,
                    "routineId": canonical_rid,
                    "workflowRunId": workflow_run_id,
                    "meta": meta,
                    "deepDrill": deep_drill,
                    "queuedPrompt": queued_prompt,
                    "queuedWorkflowId": queued_workflow_id,
                    "triggerSource": trigger_source,
                }));
            }
            Ok(ready)
        })
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn append_bot_run_event(
        &self,
        run_id: &str,
        event_type: &str,
        payload: &Value,
        at_override: Option<i64>,
    ) -> Result<Value, DbError> {
        let rid = run_id.trim().to_string();
        if rid.is_empty() {
            return Err(DbError::InvalidInput {
                code: "invalid_run_id",
                message: "runId must be non-empty".to_string(),
            });
        }
        let clean_type = event_type.trim().to_string();
        if !is_canonical_bot_event_type(&clean_type) {
            return Err(DbError::InvalidInput {
                code: "invalid_bot_event_type",
                message: format!(
                    "Bot run event type must use bot.* or deliverable.* namespace: {clean_type}"
                ),
            });
        }
        let payload_str = serde_json::to_string(payload)?;
        if payload_str.len() > MAX_BOT_RUN_EVENT_PAYLOAD_BYTES {
            return Err(DbError::InvalidInput {
                code: "event_payload_too_large",
                message: format!("Event payload exceeds {MAX_BOT_RUN_EVENT_PAYLOAD_BYTES} bytes"),
            });
        }
        inspect_json_str_clean(&payload_str)?;
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let exists: Option<i64> = tx
                    .query_row(
                        "SELECT 1 FROM bot_runs WHERE run_id = ?1 LIMIT 1",
                        [&rid],
                        |r| r.get(0),
                    )
                    .optional()?;
                if exists.is_none() {
                    return Err(DbError::NotFound {
                        code: "run_not_found",
                        message: format!("Bot run {rid} not found"),
                    });
                }
                let (seq, sha) =
                    append_bot_run_event_on_conn(tx, &rid, &clean_type, payload, at_override)?;
                Ok(json!({
                    "runId": rid,
                    "seq": seq,
                    "type": clean_type,
                    "sha256": sha
                }))
            })
        })
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn append_bot_memory_note(
        &self,
        input: AppendMemoryNoteInput<'_>,
    ) -> Result<Value, DbError> {
        self.append_bot_memory_note_with_source(input, None)
    }

    pub fn append_bot_memory_note_with_source(
        &self,
        input: AppendMemoryNoteInput<'_>,
        source_ref: Option<&str>,
    ) -> Result<Value, DbError> {
        let bid = validate_memory_id(input.bot_id, "botId")?;
        let nid = validate_memory_id(input.note_id, "noteId")?;
        let title = validate_memory_title(input.title)?;
        let body = validate_memory_body(input.body)?;
        let source_ref = validate_opt_memory_ref(source_ref, "sourceRef")?;
        let scope_ref = validate_opt_memory_ref(input.scope_ref, "scopeRef")?;
        if input.expires_at.is_some_and(|ts| ts < 0) {
            return Err(DbError::InvalidInput {
                code: "invalid_expires_at",
                message: "expiresAt must be non-negative".to_string(),
            });
        }
        let bot = self.get_bot(&bid)?;
        let resolved_bid = bot
            .get("botId")
            .and_then(Value::as_str)
            .unwrap_or(&bid)
            .to_string();
        let body_sha = sha256_lower_hex(body.as_bytes());
        let now = now_millis();

        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let tombstone_rev: Option<i64> = tx
                    .query_row(
                        "SELECT rev FROM bot_memory_tombstones WHERE bot_id = ?1 AND note_id = ?2 LIMIT 1",
                        params![resolved_bid, nid],
                        |r| r.get(0),
                    )
                    .optional()?;
                if let Some(trev) = tombstone_rev {
                    return Err(DbError::Conflict {
                        code: "note_forgotten",
                        message: format!(
                            "Memory note ({resolved_bid}, {nid}) was forgotten at rev {trev}"
                        ),
                    });
                }
                let exists: Option<i64> = tx
                    .query_row(
                        "SELECT rev FROM p4_bot_memory_notes WHERE bot_id = ?1 AND note_id = ?2 LIMIT 1",
                        params![resolved_bid, nid],
                        |r| r.get(0),
                    )
                    .optional()?;
                if let Some(cur_rev) = exists {
                    return Err(DbError::Conflict {
                        code: "note_already_exists",
                        message: format!(
                            "Memory note ({resolved_bid}, {nid}) already exists at rev {cur_rev}"
                        ),
                    });
                }
                let active_cnt: i64 = tx.query_row(
                    "SELECT COUNT(*) FROM p4_bot_memory_notes WHERE bot_id = ?1 AND status = 'active'",
                    [&resolved_bid],
                    |r| r.get(0),
                )?;
                if active_cnt >= MEMORY_MAX_ACTIVE_PER_BOT {
                    return Err(DbError::Conflict {
                        code: "active_limit_exceeded",
                        message: format!(
                            "Bot {resolved_bid} reached active note limit ({MEMORY_MAX_ACTIVE_PER_BOT})"
                        ),
                    });
                }
                tx.execute(
                    "INSERT INTO p4_bot_memory_notes \
                     (bot_id, note_id, rev, title, body, body_sha256, provenance, status, \
                      source_run_id, source_taint, source_ref, scope_ref, pinned, priority, \
                      expires_at, created_at, updated_at, expiry_notice_emitted) \
                     VALUES (?1, ?2, 1, ?3, ?4, ?5, 'owner', 'active', NULL, 0, ?6, ?7, ?8, ?9, ?10, ?11, ?11, 0)",
                    params![
                        resolved_bid,
                        nid,
                        title,
                        body,
                        body_sha,
                        source_ref,
                        scope_ref,
                        i64::from(input.pinned),
                        input.priority,
                        input.expires_at,
                        now
                    ],
                )?;
                let mem_gen = bump_memory_generation_on_conn(tx, &resolved_bid, now)?;
                append_event_on_conn(
                    tx,
                    None,
                    "bot.memory.changed",
                    &json!({
                        "botId": resolved_bid,
                        "noteId": nid,
                        "rev": 1,
                        "action": "append",
                        "memoryGeneration": mem_gen
                    }),
                )?;
                let note = fetch_memory_note_on_conn(tx, &resolved_bid, &nid)?
                    .ok_or_else(|| DbError::NotFound {
                        code: "note_not_found",
                        message: format!("Memory note {nid} not found"),
                    })?;
                Ok(json!({ "note": note, "memoryGeneration": mem_gen }))
            })
        })
    }

    pub fn propose_bot_memory_note(
        &self,
        input: ProposeMemoryNoteInput<'_>,
    ) -> Result<Value, DbError> {
        let bid = validate_memory_id(input.bot_id, "botId")?;
        let source_run_id = validate_memory_id(input.source_run_id, "sourceRunId")?;
        let title = validate_memory_title(input.title)?;
        let body = validate_memory_body(input.body)?;
        if input.source_taint != 0 && input.source_taint != 1 {
            return Err(DbError::InvalidInput {
                code: "invalid_source_taint",
                message: "sourceTaint must be 0 or 1".to_string(),
            });
        }
        let source_ref = validate_opt_memory_ref(input.source_ref, "sourceRef")?;
        if input.source_taint == 1 && source_ref.is_none() {
            return Err(DbError::InvalidInput {
                code: "source_ref_required",
                message: "Tainted memory proposal requires non-empty sourceRef".to_string(),
            });
        }
        let scope_ref = validate_opt_memory_ref(input.scope_ref, "scopeRef")?;
        let nid = match input.note_id {
            Some(s) => validate_memory_id(s, "noteId")?,
            None => new_uuid(),
        };

        let bot = self.get_bot(&bid)?;
        let resolved_bid = bot
            .get("botId")
            .and_then(Value::as_str)
            .unwrap_or(&bid)
            .to_string();
        let status = if input.source_taint == 1 {
            "quarantined"
        } else {
            "pending"
        };
        let body_sha = sha256_lower_hex(body.as_bytes());
        let now = now_millis();

        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let tombstone_rev: Option<i64> = tx
                    .query_row(
                        "SELECT rev FROM bot_memory_tombstones WHERE bot_id = ?1 AND note_id = ?2 LIMIT 1",
                        params![resolved_bid, nid],
                        |r| r.get(0),
                    )
                    .optional()?;
                if let Some(trev) = tombstone_rev {
                    return Err(DbError::Conflict {
                        code: "note_forgotten",
                        message: format!(
                            "Memory note ({resolved_bid}, {nid}) was forgotten at rev {trev}"
                        ),
                    });
                }
                let run_prop: Option<(String, i64)> = tx
                    .query_row(
                        "SELECT bot_id, proposal_count FROM p4_bot_memory_run_proposals WHERE source_run_id = ?1 LIMIT 1",
                        [&source_run_id],
                        |r| Ok((r.get(0)?, r.get(1)?)),
                    )
                    .optional()?;
                if let Some((prop_bot, cnt)) = run_prop {
                    if prop_bot != resolved_bid {
                        return Err(DbError::Conflict {
                            code: "bot_mismatch",
                            message: format!("Run {source_run_id} belongs to another bot"),
                        });
                    }
                    if cnt >= MEMORY_MAX_PROPOSALS_PER_RUN {
                        return Err(DbError::Conflict {
                            code: "proposal_limit_exceeded",
                            message: format!(
                                "Run {source_run_id} exceeded max {MEMORY_MAX_PROPOSALS_PER_RUN} proposals"
                            ),
                        });
                    }
                }
                let exists: Option<i64> = tx
                    .query_row(
                        "SELECT rev FROM p4_bot_memory_notes WHERE bot_id = ?1 AND note_id = ?2 LIMIT 1",
                        params![resolved_bid, nid],
                        |r| r.get(0),
                    )
                    .optional()?;
                if exists.is_some() {
                    return Err(DbError::Conflict {
                        code: "note_already_exists",
                        message: format!("Note ID already exists: {nid}"),
                    });
                }
                tx.execute(
                    "INSERT INTO p4_bot_memory_notes \
                     (bot_id, note_id, rev, title, body, body_sha256, provenance, status, \
                      source_run_id, source_taint, source_ref, scope_ref, pinned, priority, \
                      expires_at, created_at, updated_at, expiry_notice_emitted) \
                     VALUES (?1, ?2, 1, ?3, ?4, ?5, 'bot_proposed', ?6, ?7, ?8, ?9, ?10, 0, 0, NULL, ?11, ?11, 0)",
                    params![
                        resolved_bid,
                        nid,
                        title,
                        body,
                        body_sha,
                        status,
                        source_run_id,
                        input.source_taint,
                        source_ref,
                        scope_ref,
                        now
                    ],
                )?;
                tx.execute(
                    "INSERT INTO p4_bot_memory_run_proposals (source_run_id, bot_id, proposal_count) \
                     VALUES (?1, ?2, 1) \
                     ON CONFLICT(source_run_id) DO UPDATE SET proposal_count = proposal_count + 1",
                    params![source_run_id, resolved_bid],
                )?;
                append_event_on_conn(
                    tx,
                    None,
                    "bot.memory.changed",
                    &json!({
                        "botId": resolved_bid,
                        "noteId": nid,
                        "rev": 1,
                        "action": "propose",
                        "status": status
                    }),
                )?;
                let note = fetch_memory_note_on_conn(tx, &resolved_bid, &nid)?
                    .ok_or_else(|| DbError::NotFound {
                        code: "note_not_found",
                        message: format!("Memory note {nid} not found"),
                    })?;
                Ok(json!({ "note": note }))
            })
        })
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn update_bot_memory_note(
        &self,
        input: UpdateMemoryNoteInput<'_>,
    ) -> Result<Value, DbError> {
        self.update_bot_memory_note_with_source(input, None)
    }

    pub fn update_bot_memory_note_with_source(
        &self,
        input: UpdateMemoryNoteInput<'_>,
        source_ref: Option<&str>,
    ) -> Result<Value, DbError> {
        let bid = validate_memory_id(input.bot_id, "botId")?;
        let nid = validate_memory_id(input.note_id, "noteId")?;
        if input.expected_rev < 1 {
            return Err(DbError::InvalidInput {
                code: "invalid_expected_rev",
                message: "expectedRev must be >= 1".to_string(),
            });
        }
        let title = validate_memory_title(input.title)?;
        let body = validate_memory_body(input.body)?;
        let source_ref = validate_opt_memory_ref(source_ref, "sourceRef")?;
        let scope_ref = validate_opt_memory_ref(input.scope_ref, "scopeRef")?;
        if input.expires_at.is_some_and(|ts| ts < 0) {
            return Err(DbError::InvalidInput {
                code: "invalid_expires_at",
                message: "expiresAt must be non-negative".to_string(),
            });
        }
        let bot = self.get_bot(&bid)?;
        let resolved_bid = bot
            .get("botId")
            .and_then(Value::as_str)
            .unwrap_or(&bid)
            .to_string();
        let body_sha = sha256_lower_hex(body.as_bytes());
        let now = now_millis();

        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let tombstone_rev: Option<i64> = tx
                    .query_row(
                        "SELECT rev FROM bot_memory_tombstones WHERE bot_id = ?1 AND note_id = ?2 LIMIT 1",
                        params![resolved_bid, nid],
                        |r| r.get(0),
                    )
                    .optional()?;
                if let Some(trev) = tombstone_rev {
                    return Err(DbError::Conflict {
                        code: "note_forgotten",
                        message: format!(
                            "Memory note ({resolved_bid}, {nid}) was forgotten at rev {trev}"
                        ),
                    });
                }
                let existing: Option<(i64, String)> = tx
                    .query_row(
                        "SELECT rev, status FROM p4_bot_memory_notes WHERE bot_id = ?1 AND note_id = ?2 LIMIT 1",
                        params![resolved_bid, nid],
                        |r| Ok((r.get(0)?, r.get(1)?)),
                    )
                    .optional()?;
                let Some((cur_rev, cur_status)) = existing else {
                    return Err(DbError::NotFound {
                        code: "note_not_found",
                        message: format!("Memory note ({resolved_bid}, {nid}) not found"),
                    });
                };
                if cur_status == "pending" || cur_status == "quarantined" {
                    return Err(DbError::Conflict {
                        code: "invalid_note_status",
                        message: "Use approve to activate pending or quarantined proposals"
                            .to_string(),
                    });
                }
                if cur_status != "active" {
                    let active_cnt: i64 = tx.query_row(
                        "SELECT COUNT(*) FROM p4_bot_memory_notes WHERE bot_id = ?1 AND status = 'active'",
                        [&resolved_bid],
                        |r| r.get(0),
                    )?;
                    if active_cnt >= MEMORY_MAX_ACTIVE_PER_BOT {
                        return Err(DbError::Conflict {
                            code: "active_limit_exceeded",
                            message: format!(
                                "Bot {resolved_bid} reached active note limit ({MEMORY_MAX_ACTIVE_PER_BOT})"
                            ),
                        });
                    }
                }
                let changed = tx.execute(
                    "UPDATE p4_bot_memory_notes \
                     SET rev = rev + 1, title = ?4, body = ?5, body_sha256 = ?6, \
                     provenance = 'owner', status = 'active', source_run_id = NULL, \
                     source_taint = 0, source_ref = ?7, scope_ref = ?8, pinned = ?9, \
                     priority = ?10, expires_at = ?11, updated_at = ?12, expiry_notice_emitted = 0 \
                     WHERE bot_id = ?1 AND note_id = ?2 AND rev = ?3",
                    params![
                        resolved_bid,
                        nid,
                        input.expected_rev,
                        title,
                        body,
                        body_sha,
                        source_ref,
                        scope_ref,
                        i64::from(input.pinned),
                        input.priority,
                        input.expires_at,
                        now
                    ],
                )?;
                if changed != 1 {
                    return Err(DbError::Conflict {
                        code: "memory_revision_conflict",
                        message: format!(
                            "Expected rev {}, actual rev {cur_rev}",
                            input.expected_rev
                        ),
                    });
                }
                let mem_gen = bump_memory_generation_on_conn(tx, &resolved_bid, now)?;
                append_event_on_conn(
                    tx,
                    None,
                    "bot.memory.changed",
                    &json!({
                        "botId": resolved_bid,
                        "noteId": nid,
                        "rev": input.expected_rev + 1,
                        "action": "update",
                        "memoryGeneration": mem_gen
                    }),
                )?;
                let note = fetch_memory_note_on_conn(tx, &resolved_bid, &nid)?
                    .ok_or_else(|| DbError::NotFound {
                        code: "note_not_found",
                        message: format!("Memory note {nid} not found"),
                    })?;
                Ok(json!({ "note": note, "memoryGeneration": mem_gen }))
            })
        })
    }

    pub fn approve_bot_memory_proposal(
        &self,
        input: ApproveMemoryProposalInput<'_>,
    ) -> Result<Value, DbError> {
        let bid = validate_memory_id(input.bot_id, "botId")?;
        let nid = validate_memory_id(input.note_id, "noteId")?;
        if input.expected_rev < 1 {
            return Err(DbError::InvalidInput {
                code: "invalid_expected_rev",
                message: "expectedRev must be >= 1".to_string(),
            });
        }
        if !valid_hex(input.expected_body_sha256, 64) {
            return Err(DbError::InvalidInput {
                code: "invalid_body_sha256",
                message: "expectedBodySha256 must be 64 lowercase hex characters".to_string(),
            });
        }
        let edited_title = input.edited_title.map(validate_memory_title).transpose()?;
        let edited_body = input.edited_body.map(validate_memory_body).transpose()?;
        let scope_ref = validate_opt_memory_ref(input.scope_ref, "scopeRef")?;
        let bot = self.get_bot(&bid)?;
        let resolved_bid = bot
            .get("botId")
            .and_then(Value::as_str)
            .unwrap_or(&bid)
            .to_string();
        let now = now_millis();

        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let tombstone_rev: Option<i64> = tx
                    .query_row(
                        "SELECT rev FROM bot_memory_tombstones WHERE bot_id = ?1 AND note_id = ?2 LIMIT 1",
                        params![resolved_bid, nid],
                        |r| r.get(0),
                    )
                    .optional()?;
                if let Some(trev) = tombstone_rev {
                    return Err(DbError::Conflict {
                        code: "note_forgotten",
                        message: format!(
                            "Memory note ({resolved_bid}, {nid}) was forgotten at rev {trev}"
                        ),
                    });
                }
                let row: Option<(i64, String, String, String, String, Option<String>)> = tx
                    .query_row(
                        "SELECT rev, status, title, body, body_sha256, scope_ref \
                         FROM p4_bot_memory_notes WHERE bot_id = ?1 AND note_id = ?2 LIMIT 1",
                        params![resolved_bid, nid],
                        |r| {
                            Ok((
                                r.get(0)?,
                                r.get(1)?,
                                r.get(2)?,
                                r.get(3)?,
                                r.get(4)?,
                                r.get(5)?,
                            ))
                        },
                    )
                    .optional()?;
                let Some((cur_rev, cur_status, cur_title, cur_body, cur_sha, cur_scope)) = row
                else {
                    return Err(DbError::NotFound {
                        code: "note_not_found",
                        message: format!("Memory note ({resolved_bid}, {nid}) not found"),
                    });
                };
                if cur_rev != input.expected_rev {
                    return Err(DbError::Conflict {
                        code: "memory_revision_conflict",
                        message: format!(
                            "Expected rev {}, actual rev {cur_rev}",
                            input.expected_rev
                        ),
                    });
                }
                if cur_status != "pending" && cur_status != "quarantined" {
                    return Err(DbError::Conflict {
                        code: "invalid_note_status",
                        message: format!("Cannot approve note in status {cur_status}"),
                    });
                }
                if cur_sha != input.expected_body_sha256 {
                    return Err(DbError::Conflict {
                        code: "body_hash_mismatch",
                        message: "Approval body hash mismatch".to_string(),
                    });
                }
                let active_cnt: i64 = tx.query_row(
                    "SELECT COUNT(*) FROM p4_bot_memory_notes WHERE bot_id = ?1 AND status = 'active'",
                    [&resolved_bid],
                    |r| r.get(0),
                )?;
                if active_cnt >= MEMORY_MAX_ACTIVE_PER_BOT {
                    return Err(DbError::Conflict {
                        code: "active_limit_exceeded",
                        message: format!(
                            "Bot {resolved_bid} reached active note limit ({MEMORY_MAX_ACTIVE_PER_BOT})"
                        ),
                    });
                }
                let is_edited = edited_title.is_some() || edited_body.is_some();
                let next_title = edited_title.unwrap_or(cur_title);
                let next_body = edited_body.unwrap_or(cur_body);
                inspect_text_clean(&next_title)?;
                inspect_text_clean(&next_body)?;
                let next_sha = sha256_lower_hex(next_body.as_bytes());
                let next_provenance = if is_edited { "owner" } else { "verified" };
                let next_expires_at = if is_edited {
                    None
                } else {
                    Some(now + MEMORY_VERIFIED_TTL_MS)
                };
                let next_scope = scope_ref.or(cur_scope);
                let changed = tx.execute(
                    "UPDATE p4_bot_memory_notes \
                     SET rev = rev + 1, title = ?4, body = ?5, body_sha256 = ?6, \
                     provenance = ?7, status = 'active', scope_ref = ?8, pinned = ?9, \
                     priority = ?10, expires_at = ?11, updated_at = ?12, expiry_notice_emitted = 0 \
                     WHERE bot_id = ?1 AND note_id = ?2 AND rev = ?3",
                    params![
                        resolved_bid,
                        nid,
                        input.expected_rev,
                        next_title,
                        next_body,
                        next_sha,
                        next_provenance,
                        next_scope,
                        i64::from(input.pinned),
                        input.priority,
                        next_expires_at,
                        now
                    ],
                )?;
                if changed != 1 {
                    return Err(DbError::Conflict {
                        code: "memory_revision_conflict",
                        message: "Concurrent modification approving memory proposal".to_string(),
                    });
                }
                let mem_gen = bump_memory_generation_on_conn(tx, &resolved_bid, now)?;
                append_event_on_conn(
                    tx,
                    None,
                    "bot.memory.changed",
                    &json!({
                        "botId": resolved_bid,
                        "noteId": nid,
                        "rev": input.expected_rev + 1,
                        "action": "approve",
                        "provenance": next_provenance,
                        "memoryGeneration": mem_gen
                    }),
                )?;
                let note = fetch_memory_note_on_conn(tx, &resolved_bid, &nid)?
                    .ok_or_else(|| DbError::NotFound {
                        code: "note_not_found",
                        message: format!("Memory note {nid} not found"),
                    })?;
                Ok(json!({ "note": note, "memoryGeneration": mem_gen }))
            })
        })
    }

    pub fn forget_bot_memory_note(
        &self,
        bot_id: &str,
        note_id: &str,
        expected_rev: i64,
    ) -> Result<Value, DbError> {
        let bid = validate_memory_id(bot_id, "botId")?;
        let nid = validate_memory_id(note_id, "noteId")?;
        if expected_rev < 1 {
            return Err(DbError::InvalidInput {
                code: "invalid_expected_rev",
                message: "expectedRev must be >= 1".to_string(),
            });
        }
        let bot = self.get_bot(&bid)?;
        let resolved_bid = bot
            .get("botId")
            .and_then(Value::as_str)
            .unwrap_or(&bid)
            .to_string();
        let now = now_millis();

        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let tombstone_rev: Option<i64> = tx
                    .query_row(
                        "SELECT rev FROM bot_memory_tombstones WHERE bot_id = ?1 AND note_id = ?2 LIMIT 1",
                        params![resolved_bid, nid],
                        |r| r.get(0),
                    )
                    .optional()?;
                let cur_rev: Option<i64> = tx
                    .query_row(
                        "SELECT rev FROM p4_bot_memory_notes WHERE bot_id = ?1 AND note_id = ?2 LIMIT 1",
                        params![resolved_bid, nid],
                        |r| r.get(0),
                    )
                    .optional()?;
                let Some(actual_rev) = cur_rev else {
                    if let Some(trev) = tombstone_rev {
                        return Err(DbError::Conflict {
                            code: "note_forgotten",
                            message: format!(
                                "Memory note ({resolved_bid}, {nid}) already forgotten at rev {trev}"
                            ),
                        });
                    }
                    return Err(DbError::NotFound {
                        code: "note_not_found",
                        message: format!("Memory note ({resolved_bid}, {nid}) not found"),
                    });
                };
                if actual_rev != expected_rev {
                    return Err(DbError::Conflict {
                        code: "memory_revision_conflict",
                        message: format!("Expected rev {expected_rev}, actual rev {actual_rev}"),
                    });
                }
                let deleted = tx.execute(
                    "DELETE FROM p4_bot_memory_notes WHERE bot_id = ?1 AND note_id = ?2 AND rev = ?3",
                    params![resolved_bid, nid, expected_rev],
                )?;
                if deleted != 1 {
                    return Err(DbError::Conflict {
                        code: "memory_revision_conflict",
                        message: "Concurrent modification forgetting memory note".to_string(),
                    });
                }
                let next_tombstone_rev = tombstone_rev
                    .map(|tr| tr.max(expected_rev) + 1)
                    .unwrap_or(expected_rev + 1);
                tx.execute(
                    "INSERT INTO bot_memory_tombstones (bot_id, note_id, rev, forgotten_at) \
                     VALUES (?1, ?2, ?3, ?4) \
                     ON CONFLICT(bot_id, note_id) DO UPDATE SET \
                     rev = MAX(bot_memory_tombstones.rev, excluded.rev), \
                     forgotten_at = MAX(bot_memory_tombstones.forgotten_at, excluded.forgotten_at)",
                    params![resolved_bid, nid, next_tombstone_rev, now],
                )?;
                tx.execute(
                    "UPDATE bot_conversations \
                     SET resume_token = NULL, \
                         resume_binding_hash = NULL, \
                         resume_epoch = MAX( \
                             resume_epoch, \
                             COALESCE((SELECT min_resume_epoch FROM bot_conversation_resume_floors WHERE conversation_id = bot_conversations.conversation_id), 0) \
                         ) + 1, \
                         updated_at = ?2 \
                     WHERE bot_id = ?1",
                    params![resolved_bid, now],
                )?;
                tx.execute(
                    "INSERT INTO bot_conversation_resume_floors (conversation_id, min_resume_epoch, updated_at) \
                     SELECT conversation_id, resume_epoch, ?2 \
                     FROM bot_conversations \
                     WHERE bot_id = ?1 \
                     ON CONFLICT(conversation_id) DO UPDATE SET \
                     min_resume_epoch = MAX(bot_conversation_resume_floors.min_resume_epoch, excluded.min_resume_epoch), \
                     updated_at = MAX(bot_conversation_resume_floors.updated_at, excluded.updated_at)",
                    params![resolved_bid, now],
                )?;
                let mem_gen = bump_memory_generation_on_conn(tx, &resolved_bid, now)?;
                append_event_on_conn(
                    tx,
                    None,
                    "bot.memory.forgotten",
                    &json!({
                        "botId": resolved_bid,
                        "noteId": nid,
                        "rev": next_tombstone_rev,
                        "forgottenAt": now,
                        "memoryGeneration": mem_gen
                    }),
                )?;
                Ok(json!({
                    "ok": true,
                    "botId": resolved_bid,
                    "noteId": nid,
                    "tombstoneRev": next_tombstone_rev,
                    "forgottenAt": now,
                    "memoryGeneration": mem_gen
                }))
            })
        })
    }

    pub fn expire_bot_memory_notes(
        &self,
        bot_id: &str,
        now_override: Option<i64>,
    ) -> Result<Value, DbError> {
        let bid = validate_memory_id(bot_id, "botId")?;
        let bot = self.get_bot(&bid)?;
        let resolved_bid = bot
            .get("botId")
            .and_then(Value::as_str)
            .unwrap_or(&bid)
            .to_string();
        let now = now_override.unwrap_or_else(now_millis);
        if now < 0 {
            return Err(DbError::InvalidInput {
                code: "invalid_timestamp",
                message: "Timestamp must be non-negative".to_string(),
            });
        }
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let mut expired_ids = Vec::new();
                {
                    let mut stmt = tx.prepare(
                        "SELECT note_id FROM p4_bot_memory_notes \
                         WHERE bot_id = ?1 AND status = 'active' AND expires_at IS NOT NULL AND expires_at <= ?2 \
                         ORDER BY note_id ASC",
                    )?;
                    let rows = stmt.query_map(params![resolved_bid, now], |r| r.get::<_, String>(0))?;
                    for r in rows {
                        expired_ids.push(r?);
                    }
                }
                let changed = tx.execute(
                    "UPDATE p4_bot_memory_notes \
                     SET status = 'expired', rev = rev + 1, updated_at = ?2 \
                     WHERE bot_id = ?1 AND status = 'active' AND expires_at IS NOT NULL AND expires_at <= ?2",
                    params![resolved_bid, now],
                )?;
                let mem_gen = if changed > 0 {
                    let g = bump_memory_generation_on_conn(tx, &resolved_bid, now)?;
                    append_event_on_conn(
                        tx,
                        None,
                        "bot.memory.expired",
                        &json!({
                            "botId": resolved_bid,
                            "expiredNoteIds": expired_ids,
                            "memoryGeneration": g
                        }),
                    )?;
                    g
                } else {
                    tx.query_row(
                        "SELECT memory_generation FROM bots WHERE bot_id = ?1 LIMIT 1",
                        [&resolved_bid],
                        |r| r.get(0),
                    )?
                };
                Ok(json!({
                    "ok": true,
                    "botId": resolved_bid,
                    "expiredCount": changed,
                    "expiredNoteIds": expired_ids,
                    "memoryGeneration": mem_gen
                }))
            })
        })
    }

    pub fn evaluate_and_gate_bot_tool_action(
        &self,
        input: ProposeBotToolInput<'_>,
    ) -> Result<Value, DbError> {
        self.evaluate_and_gate_bot_tool_action_with_schema(input, None)
    }

    pub fn evaluate_and_gate_bot_tool_action_with_schema(
        &self,
        input: ProposeBotToolInput<'_>,
        input_schema: Option<&Value>,
    ) -> Result<Value, DbError> {
        if input
            .channel
            .is_some_and(|ch| ch.eq_ignore_ascii_case("email"))
        {
            return Err(DbError::Forbidden {
                code: "email_approval_channel_forbidden",
                message: "Email approval channel is forbidden".to_string(),
            });
        }
        inspect_text_clean(input.tool_name)?;
        inspect_text_clean(input.turn_key)?;
        inspect_text_clean(&input.target.value)?;
        inspect_json_value_clean(input.args)?;
        inspect_opt_text_clean(input.channel)?;
        if input.slot < 0 {
            return Err(DbError::InvalidInput {
                code: "invalid_tool_slot",
                message: "slot must be >= 0".to_string(),
            });
        }
        if let Some(cls) = input.caller_action_class
            && ActionClass::parse(cls).is_none()
        {
            return Err(DbError::InvalidInput {
                code: "invalid_action_class",
                message: format!("Unknown actionClass: {cls}"),
            });
        }

        if let Some(binding) = input.skill_binding
            && !binding.tool_policy.iter().any(|t| t == input.tool_name)
        {
            return Ok(json!({
                "effect": "deny",
                "reasonCode": "skill_tool_scope_denied",
                "actionClass": "destructive",
                "reversible": false
            }));
        }

        let reserved_tool = lookup_reserved_host_tool(input.tool_name);
        if let Some(reserved) = reserved_tool {
            let has_matching_binding = input
                .skill_binding
                .is_some_and(|b| b.release_id == reserved.requires_binding);
            if !has_matching_binding {
                return Ok(json!({
                    "effect": "deny",
                    "reasonCode": "tool_requires_skill_binding",
                    "actionClass": reserved.class.as_str(),
                    "reversible": reserved.reversible
                }));
            }
        }

        validate_tool_args_against_schema(input.tool_name, input.args, input_schema)?;

        if let Some(reserved) = reserved_tool
            && reserved.tool == "get_qa_request"
        {
            let Some(req_id) = input
                .args
                .as_object()
                .and_then(|obj| obj.get("requestId"))
                .and_then(Value::as_str)
            else {
                return Err(DbError::InvalidInput {
                    code: "invalid_args",
                    message: "$.requestId: missing required property".to_string(),
                });
            };
            if let Err(code) = assert_safe_qa_request_id(req_id) {
                return Err(DbError::InvalidInput {
                    code,
                    message: "Invalid QA request identifier".to_string(),
                });
            }
        }

        let bot = self.get_bot(input.bot_id)?;
        let bid = bot
            .get("botId")
            .and_then(Value::as_str)
            .unwrap_or(input.bot_id)
            .to_string();
        let now = now_millis();

        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let (snapshot, policy_epoch, binding_generation) =
                    load_policy_snapshot_on_conn(tx, &bid, &input)?;
                let registered_tool = snapshot
                    .registered_tools
                    .iter()
                    .find(|t| t.tool == input.tool_name);
                let host_class = reserved_tool
                    .map(|r| r.class)
                    .or_else(|| registered_tool.map(|t| t.class))
                    .unwrap_or(ActionClass::Destructive);
                let host_reversible = reserved_tool
                    .map(|r| r.reversible)
                    .unwrap_or_else(|| registered_tool.is_some_and(|t| t.reversible));
                let effective_route = if reserved_tool.is_some() {
                    ToolRoute::Host
                } else {
                    input.route
                };
                let schema_sha = input
                    .schema_sha256
                    .filter(|s| valid_hex(s, 64))
                    .map(ToString::to_string)
                    .or_else(|| registered_tool.and_then(|t| t.schema_sha256.clone()))
                    .unwrap_or_else(|| sha256_lower_hex(input.tool_name.as_bytes()));
                let initial_payload_sha = sha256_lower_hex(
                    canonical_json_string(&json!({
                        "tool": input.tool_name,
                        "actionClass": host_class.as_str(),
                        "target": input.target,
                        "args": input.args
                    }))
                    .as_bytes(),
                );
                let action_id = new_uuid();
                let run_id = input
                    .run_id
                    .filter(|s| !s.trim().is_empty())
                    .map(ToString::to_string)
                    .unwrap_or_else(new_uuid);
                let chain_id = new_uuid();
                let envelope = ToolEnvelopeV1 {
                    action_id: action_id.clone(),
                    bot_id: bid.clone(),
                    run_id: run_id.clone(),
                    chain_id: chain_id.clone(),
                    tool: input.tool_name.to_string(),
                    class: host_class,
                    route: effective_route,
                    reversible: Some(host_reversible),
                    target: input.target.clone(),
                    amount: input.amount,
                    payload_sha256: initial_payload_sha.clone(),
                    taint: input.tainted,
                    policy_epoch: policy_epoch as u64,
                    binding_generation: Some(binding_generation as u64),
                    schema_sha256: input.schema_sha256.map(ToString::to_string),
                    tool_manifest_sha256: input.tool_manifest_sha256.map(ToString::to_string),
                    credential_id: input.credential_id.map(ToString::to_string),
                    in_room_handoff: input.in_room_handoff,
                };
                let decision = decide(&envelope, &snapshot);
                let eff_class = decision.effective_class;
                let eff_reversible =
                    registered_tool.is_some_and(|t| t.reversible && t.class == eff_class);
                let payload_sha = sha256_lower_hex(
                    canonical_json_string(&json!({
                        "tool": input.tool_name,
                        "actionClass": eff_class.as_str(),
                        "target": input.target,
                        "args": input.args
                    }))
                    .as_bytes(),
                );

                let reserved_ask_every_time = reserved_tool.is_some_and(|r| !r.parkable)
                    && decision.effect == DecisionEffect::Allow
                    && snapshot.guards.iter().any(|g| {
                        (g.guard == input.tool_name || g.guard == eff_class.as_str())
                            && g.mode == GuardMode::AskEveryTime
                    });

                if reserved_ask_every_time {
                    return Ok(json!({
                        "effect": "deny",
                        "reasonCode": "qa_lookup_not_permitted",
                        "actionClass": eff_class.as_str(),
                        "reversible": eff_reversible,
                        "payloadSha256": payload_sha,
                        "policyEpoch": policy_epoch,
                        "bindingGeneration": binding_generation
                    }));
                }

                match decision.effect {
                    DecisionEffect::Deny => Ok(json!({
                        "effect": "deny",
                        "reasonCode": decision.reason_code,
                        "actionClass": eff_class.as_str(),
                        "reversible": eff_reversible,
                        "payloadSha256": payload_sha,
                        "policyEpoch": policy_epoch,
                        "bindingGeneration": binding_generation
                    })),
                    DecisionEffect::Allow => {
                        let step_id_opt = if is_side_effect_action_class(eff_class) {
                            Some(ensure_tool_step_on_conn(
                                tx,
                                EnsureToolStepSpec {
                                    bot_id: &bid,
                                    requested_run_id: input.run_id,
                                    requested_step_id: input.step_id,
                                    default_run_id: &run_id,
                                    chain_id: &chain_id,
                                    eff_class,
                                    policy_epoch,
                                    payload_sha: &payload_sha,
                                    now,
                                },
                            )?)
                        } else {
                            input.step_id.map(ToString::to_string)
                        };
                        let call_id = insert_tool_intent_on_conn(
                            tx,
                            &RecordToolIntentInput {
                                call_id: None,
                                bot_id: &bid,
                                turn_key: input.turn_key,
                                slot: input.slot,
                                step_id: step_id_opt.as_deref(),
                                tool_name: input.tool_name,
                                action_class: eff_class,
                                route: effective_route,
                                schema_sha256: &schema_sha,
                                payload_sha256: &payload_sha,
                                policy_epoch,
                                binding_generation,
                            },
                            now,
                        )?;
                        Ok(json!({
                            "effect": "allow",
                            "reasonCode": decision.reason_code,
                            "actionClass": eff_class.as_str(),
                            "reversible": eff_reversible,
                            "callId": call_id,
                            "stepId": step_id_opt,
                            "schemaSha256": schema_sha,
                            "payloadSha256": payload_sha,
                            "policyEpoch": policy_epoch,
                            "bindingGeneration": binding_generation
                        }))
                    }
                    DecisionEffect::Ask if reserved_tool.is_some_and(|r| !r.parkable) => {
                        Ok(json!({
                            "effect": "deny",
                            "reasonCode": "qa_lookup_not_permitted",
                            "actionClass": eff_class.as_str(),
                            "reversible": eff_reversible,
                            "payloadSha256": payload_sha,
                            "policyEpoch": policy_epoch,
                            "bindingGeneration": binding_generation
                        }))
                    }
                    DecisionEffect::Ask => {
                        ensure_not_estopped_on_conn(tx)?;
                        let payload_sha = if eff_class == ActionClass::AfDelegate {
                            let arg = |key: &str| {
                                input
                                    .args
                                    .get(key)
                                    .and_then(Value::as_str)
                                    .filter(|s| !s.trim().is_empty())
                            };
                            match (arg("repoId"), arg("task")) {
                                (Some(repo_id), Some(task)) => {
                                    crate::af_delegations::af_delegate_payload_sha256(repo_id, task)
                                }
                                _ => {
                                    return Err(DbError::InvalidInput {
                                        code: "invalid_args",
                                        message: "af_delegate approvals require args.repoId and args.task"
                                            .to_string(),
                                    });
                                }
                            }
                        } else {
                            payload_sha
                        };
                        let step_id = ensure_tool_step_on_conn(
                            tx,
                            EnsureToolStepSpec {
                                bot_id: &bid,
                                requested_run_id: input.run_id,
                                requested_step_id: input.step_id,
                                default_run_id: &run_id,
                                chain_id: &chain_id,
                                eff_class,
                                policy_epoch,
                                payload_sha: &payload_sha,
                                now,
                            },
                        )?;
                        let ttl_sec = decision
                            .approval_ttl_sec
                            .unwrap_or(GENERAL_APPROVAL_TTL_SEC);
                        let approval_id = new_uuid();
                        let expires_at = now + (ttl_sec as i64) * 1000;
                        tx.execute(
                            "INSERT INTO bot_approvals \
                             (approval_id, bot_id, run_id, action_id, action_class, reversible, tainted, \
                              payload_sha256, policy_epoch, status, created_at, expires_at, channel) \
                             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, 'pending', ?10, ?11, ?12)",
                            params![
                                approval_id,
                                bid,
                                run_id,
                                action_id,
                                eff_class.as_str(),
                                i64::from(eff_reversible),
                                i64::from(input.tainted),
                                payload_sha,
                                policy_epoch,
                                now,
                                expires_at,
                                input.channel
                            ],
                        )?;
                        let target_kind_str = serde_json::to_value(input.target.kind)?
                            .as_str()
                            .unwrap_or("path")
                            .to_string();
                        let args_json = serde_json::to_string(input.args)?;
                        tx.execute(
                            "INSERT INTO bot_pending_actions \
                             (action_id, approval_id, bot_id, run_id, conversation_id, tool_name, \
                              action_class, target_kind, target_value, args_json, payload_sha256, \
                              policy_epoch, status, created_at, updated_at) \
                             VALUES (?1, ?2, ?3, ?4, NULL, ?5, ?6, ?7, ?8, ?9, ?10, ?11, 'waiting', ?12, ?12)",
                            params![
                                action_id,
                                approval_id,
                                bid,
                                run_id,
                                input.tool_name,
                                eff_class.as_str(),
                                target_kind_str,
                                input.target.value,
                                args_json,
                                payload_sha,
                                policy_epoch,
                                now
                            ],
                        )?;
                        tx.execute(
                            "UPDATE bot_runs SET state = 'WAITING_APPROVAL', updated_at = ?2 WHERE run_id = ?1",
                            params![run_id, now],
                        )?;
                        append_event_on_conn(
                            tx,
                            None,
                            "bot.approval.created",
                            &json!({
                                "approvalId": approval_id,
                                "botId": bid,
                                "runId": run_id,
                                "actionId": action_id,
                                "actionClass": eff_class.as_str()
                            }),
                        )?;
                        Ok(json!({
                            "effect": "ask",
                            "reasonCode": decision.reason_code,
                            "actionClass": eff_class.as_str(),
                            "reversible": eff_reversible,
                            "approvalId": approval_id,
                            "runId": run_id,
                            "stepId": step_id,
                            "actionId": action_id,
                            "schemaSha256": schema_sha,
                            "payloadSha256": payload_sha,
                            "policyEpoch": policy_epoch,
                            "bindingGeneration": binding_generation,
                            "expiresAt": expires_at
                        }))
                    }
                }
            })
        })
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn record_bot_tool_intent(
        &self,
        input: RecordToolIntentInput<'_>,
    ) -> Result<Value, DbError> {
        inspect_text_clean(input.turn_key)?;
        inspect_text_clean(input.tool_name)?;
        let bot = self.get_bot(input.bot_id)?;
        let bid = bot
            .get("botId")
            .and_then(Value::as_str)
            .unwrap_or(input.bot_id)
            .to_string();
        let now = now_millis();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let spec = RecordToolIntentInput {
                    bot_id: &bid,
                    ..input
                };
                let call_id = insert_tool_intent_on_conn(tx, &spec, now)?;
                Ok(json!({
                    "callId": call_id,
                    "botId": bid,
                    "turnKey": spec.turn_key,
                    "slot": spec.slot,
                    "stepId": spec.step_id,
                    "toolName": spec.tool_name,
                    "actionClass": spec.action_class.as_str(),
                    "route": spec.route.as_str(),
                    "schemaSha256": spec.schema_sha256,
                    "payloadSha256": spec.payload_sha256,
                    "policyEpoch": spec.policy_epoch,
                    "bindingGeneration": spec.binding_generation
                }))
            })
        })
    }

    pub fn record_bot_tool_receipt(
        &self,
        input: RecordToolReceiptInput<'_>,
    ) -> Result<Value, DbError> {
        if !matches!(input.outcome, "succeeded" | "denied" | "failed") {
            return Err(DbError::InvalidInput {
                code: "invalid_receipt_outcome",
                message: format!("Invalid tool receipt outcome: {}", input.outcome),
            });
        }
        if !valid_hex(input.result_sha256, 64) {
            return Err(DbError::InvalidInput {
                code: "invalid_result_sha256",
                message: "resultSha256 must be 64 lowercase hex characters".to_string(),
            });
        }
        if let Some(exp) = input.expected_payload_sha256
            && !valid_hex(exp, 64)
        {
            return Err(DbError::InvalidInput {
                code: "invalid_payload_sha256",
                message: "expectedPayloadSha256 must be 64 lowercase hex characters".to_string(),
            });
        }
        inspect_opt_text_clean(input.result_ref)?;
        inspect_opt_text_clean(input.external_effect_ref)?;

        let bot = self.get_bot(input.bot_id)?;
        let bid = bot
            .get("botId")
            .and_then(Value::as_str)
            .unwrap_or(input.bot_id)
            .to_string();
        let now = now_millis();

        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let intent_row: Option<(String, String)> = if let Some(cid) = input.call_id {
                    tx.query_row(
                        "SELECT call_id, payload_sha256 FROM bot_tool_intents \
                         WHERE call_id = ?1 AND bot_id = ?2 LIMIT 1",
                        params![cid, bid],
                        |r| Ok((r.get(0)?, r.get(1)?)),
                    )
                    .optional()?
                } else if let (Some(tk), Some(sl)) = (input.turn_key, input.slot) {
                    tx.query_row(
                        "SELECT call_id, payload_sha256 FROM bot_tool_intents \
                         WHERE bot_id = ?1 AND turn_key = ?2 AND slot = ?3 LIMIT 1",
                        params![bid, tk, sl],
                        |r| Ok((r.get(0)?, r.get(1)?)),
                    )
                    .optional()?
                } else {
                    return Err(DbError::InvalidInput {
                        code: "missing_tool_intent_key",
                        message: "Provide callId or (turnKey, slot)".to_string(),
                    });
                };
                let Some((call_id, intent_payload_sha)) = intent_row else {
                    return Err(DbError::NotFound {
                        code: "tool_intent_not_found",
                        message: "Matching bot_tool_intents record not found".to_string(),
                    });
                };
                if let Some(exp) = input.expected_payload_sha256
                    && intent_payload_sha != exp
                {
                    return Err(DbError::Conflict {
                        code: "tool_intent_payload_conflict",
                        message: "Provided payloadSha256 conflicts with recorded intent"
                            .to_string(),
                    });
                }

                struct ExistingReceipt {
                    outcome: String,
                    result_sha256: String,
                    result_ref: Option<String>,
                    external_effect_ref: Option<String>,
                    recorded_at: i64,
                }
                let existing_receipt: Option<ExistingReceipt> = tx
                    .query_row(
                        "SELECT outcome, result_sha256, result_ref, external_effect_ref, recorded_at \
                         FROM bot_tool_receipts WHERE call_id = ?1 LIMIT 1",
                        [&call_id],
                        |r| {
                            Ok(ExistingReceipt {
                                outcome: r.get(0)?,
                                result_sha256: r.get(1)?,
                                result_ref: r.get(2)?,
                                external_effect_ref: r.get(3)?,
                                recorded_at: r.get(4)?,
                            })
                        },
                    )
                    .optional()?;
                if let Some(ExistingReceipt {
                    outcome: ex_out,
                    result_sha256: ex_sha,
                    result_ref: ex_ref,
                    external_effect_ref: ex_ext,
                    recorded_at: ex_at,
                }) = existing_receipt
                {
                    if ex_out == input.outcome
                        && ex_sha == input.result_sha256
                        && ex_ref.as_deref() == input.result_ref
                        && ex_ext.as_deref() == input.external_effect_ref
                    {
                        return Ok(json!({
                            "callId": call_id,
                            "botId": bid,
                            "outcome": ex_out,
                            "resultSha256": ex_sha,
                            "resultRef": ex_ref,
                            "externalEffectRef": ex_ext,
                            "recordedAt": ex_at,
                            "idempotent": true
                        }));
                    }
                    return Err(DbError::Conflict {
                        code: "tool_receipt_conflict",
                        message: format!(
                            "Tool receipt for callId {call_id} already recorded with different payload"
                        ),
                    });
                }

                tx.execute(
                    "INSERT INTO bot_tool_receipts \
                     (call_id, outcome, result_sha256, result_ref, external_effect_ref, recorded_at) \
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                    params![
                        call_id,
                        input.outcome,
                        input.result_sha256,
                        input.result_ref,
                        input.external_effect_ref,
                        now
                    ],
                )?;
                append_event_on_conn(
                    tx,
                    None,
                    "bot.tool.recorded",
                    &json!({
                        "callId": call_id,
                        "botId": bid,
                        "outcome": input.outcome,
                        "resultSha256": input.result_sha256
                    }),
                )?;
                Ok(json!({
                    "callId": call_id,
                    "botId": bid,
                    "outcome": input.outcome,
                    "resultSha256": input.result_sha256,
                    "resultRef": input.result_ref,
                    "externalEffectRef": input.external_effect_ref,
                    "recordedAt": now,
                    "idempotent": false
                }))
            })
        })
    }

    pub fn pin_bot_skill(&self, input: PinBotSkillInput<'_>) -> Result<Value, DbError> {
        let skill_id = input.skill_id.trim();
        if skill_id.is_empty() {
            return Err(DbError::InvalidInput {
                code: "invalid_skill_id",
                message: "skillId must be non-empty".to_string(),
            });
        }
        if !valid_hex(input.git_commit, 40) {
            return Err(DbError::InvalidInput {
                code: "invalid_git_commit",
                message: "gitCommit must be 40 lowercase hex characters".to_string(),
            });
        }
        if !valid_hex(input.tree_sha256, 64) {
            return Err(DbError::InvalidInput {
                code: "invalid_tree_sha256",
                message: "treeSha256 must be 64 lowercase hex characters".to_string(),
            });
        }
        if !matches!(input.origin, "owner" | "imported" | "plugin") {
            return Err(DbError::InvalidInput {
                code: "invalid_skill_origin",
                message: "origin must be owner, imported, or plugin".to_string(),
            });
        }
        if !(1..=32_768).contains(&input.instructions_bytes) {
            return Err(DbError::InvalidInput {
                code: "invalid_instructions_bytes",
                message: "instructionsBytes must be in 1..=32768".to_string(),
            });
        }
        inspect_text_clean(skill_id)?;
        inspect_text_clean(input.name)?;
        inspect_text_clean(input.description)?;
        for t in input.triggers {
            inspect_text_clean(t)?;
        }
        for tool in input.allowed_tools {
            inspect_text_clean(tool)?;
        }
        inspect_opt_text_clean(input.version)?;
        inspect_json_value_clean(input.manifest)?;

        let bot = self.get_bot(input.bot_id)?;
        let bid = bot
            .get("botId")
            .and_then(Value::as_str)
            .unwrap_or(input.bot_id)
            .to_string();
        let triggers_json = serde_json::to_string(input.triggers)?;
        let tools_json = serde_json::to_string(input.allowed_tools)?;
        let manifest_json = serde_json::to_string(input.manifest)?;
        let now = now_millis();

        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let existing_pin: Option<(String, String)> = tx
                    .query_row(
                        "SELECT git_commit, tree_sha256 FROM bot_skills WHERE bot_id = ?1 AND skill_id = ?2 LIMIT 1",
                        params![bid, skill_id],
                        |r| Ok((r.get(0)?, r.get(1)?)),
                    )
                    .optional()?;
                let existing_cat: Option<(String, String)> = tx
                    .query_row(
                        "SELECT git_commit, tree_sha256 FROM bot_skill_catalog WHERE bot_id = ?1 AND skill_id = ?2 LIMIT 1",
                        params![bid, skill_id],
                        |r| Ok((r.get(0)?, r.get(1)?)),
                    )
                    .optional()?;
                if let (Some((pc, pt)), Some((cc, ct))) = (&existing_pin, &existing_cat)
                    && (pc != cc || pt != ct)
                {
                    return Err(DbError::Conflict {
                        code: "skill_pin_conflict",
                        message: format!(
                            "Conflicting pins between bot_skills and bot_skill_catalog for ({bid}, {skill_id})"
                        ),
                    });
                }
                if existing_pin.is_none() && existing_cat.is_some() {
                    return Err(DbError::Conflict {
                        code: "skill_pin_conflict",
                        message: format!(
                            "Catalog entry exists without authoritative pin in bot_skills for ({bid}, {skill_id})"
                        ),
                    });
                }
                tx.execute(
                    "INSERT INTO bot_skills (bot_id, skill_id, git_commit, tree_sha256, pinned_by, pinned_at) \
                     VALUES (?1, ?2, ?3, ?4, 'owner', ?5) \
                     ON CONFLICT(bot_id, skill_id) DO UPDATE SET \
                     git_commit = excluded.git_commit, tree_sha256 = excluded.tree_sha256, \
                     pinned_by = 'owner', pinned_at = excluded.pinned_at",
                    params![bid, skill_id, input.git_commit, input.tree_sha256, now],
                )?;
                tx.execute(
                    "INSERT INTO bot_skill_catalog \
                     (bot_id, skill_id, git_commit, tree_sha256, name, description, triggers_json, \
                      allowed_tools_json, version, manifest_json, instructions_bytes, origin, pinned_by, pinned_at) \
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, 'owner', ?13) \
                     ON CONFLICT(bot_id, skill_id) DO UPDATE SET \
                     git_commit = excluded.git_commit, tree_sha256 = excluded.tree_sha256, \
                     name = excluded.name, description = excluded.description, \
                     triggers_json = excluded.triggers_json, allowed_tools_json = excluded.allowed_tools_json, \
                     version = excluded.version, manifest_json = excluded.manifest_json, \
                     instructions_bytes = excluded.instructions_bytes, origin = excluded.origin, \
                     pinned_by = 'owner', pinned_at = excluded.pinned_at",
                    params![
                        bid,
                        skill_id,
                        input.git_commit,
                        input.tree_sha256,
                        input.name,
                        input.description,
                        triggers_json,
                        tools_json,
                        input.version,
                        manifest_json,
                        input.instructions_bytes,
                        input.origin,
                        now
                    ],
                )?;
                tx.execute(
                    "UPDATE bots SET policy_epoch = policy_epoch + 1, updated_at = ?2 WHERE bot_id = ?1",
                    params![bid, now],
                )?;
                tx.execute(
                    "UPDATE bot_approvals SET status = 'void' WHERE bot_id = ?1 AND status IN ('pending', 'approved')",
                    [&bid],
                )?;
                append_event_on_conn(
                    tx,
                    None,
                    "bot.skill.pinned",
                    &json!({
                        "botId": bid,
                        "skillId": skill_id,
                        "gitCommit": input.git_commit,
                        "treeSha256": input.tree_sha256
                    }),
                )?;
                Ok(json!({
                    "botId": bid,
                    "skillId": skill_id,
                    "gitCommit": input.git_commit,
                    "treeSha256": input.tree_sha256,
                    "pinnedBy": "owner",
                    "pinnedAt": now
                }))
            })
        })
    }

    pub fn record_bot_skill_promotion_sources(
        &self,
        bot_id: &str,
        staging_id: &str,
        step_ids: &[&str],
    ) -> Result<Value, DbError> {
        let bot = self.get_bot(bot_id)?;
        let bid = bot
            .get("botId")
            .and_then(Value::as_str)
            .unwrap_or(bot_id)
            .to_string();
        if staging_id.trim().is_empty() {
            return Err(DbError::InvalidInput {
                code: "invalid_staging_id",
                message: "stagingId must be non-empty".to_string(),
            });
        }
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let staging_bot: Option<String> = tx
                    .query_row(
                        "SELECT bot_id FROM bot_skill_staging WHERE staging_id = ?1 LIMIT 1",
                        [staging_id],
                        |r| r.get(0),
                    )
                    .optional()?;
                let Some(owner_bot) = staging_bot else {
                    return Err(DbError::NotFound {
                        code: "staging_not_found",
                        message: format!("Skill staging {staging_id} not found"),
                    });
                };
                if owner_bot != bid {
                    return Err(DbError::Conflict {
                        code: "staging_bot_mismatch",
                        message: "Skill staging belongs to another bot".to_string(),
                    });
                }
                let mut inserted = 0usize;
                for step_id in step_ids {
                    let step_owner: Option<String> = tx
                        .query_row(
                            "SELECT r.bot_id FROM bot_run_steps s \
                             INNER JOIN bot_runs r ON r.run_id = s.run_id \
                             WHERE s.step_id = ?1 LIMIT 1",
                            [step_id],
                            |r| r.get(0),
                        )
                        .optional()?;
                    let Some(sbot) = step_owner else {
                        return Err(DbError::NotFound {
                            code: "step_not_found",
                            message: format!("Bot run step {step_id} not found"),
                        });
                    };
                    if sbot != bid {
                        return Err(DbError::Conflict {
                            code: "step_bot_mismatch",
                            message: format!("Step {step_id} belongs to another bot"),
                        });
                    }
                    let ch = tx.execute(
                        "INSERT OR IGNORE INTO bot_skill_promotion_sources (staging_id, step_id) VALUES (?1, ?2)",
                        params![staging_id, step_id],
                    )?;
                    inserted += ch;
                }
                let total: i64 = tx.query_row(
                    "SELECT COUNT(*) FROM bot_skill_promotion_sources WHERE staging_id = ?1",
                    [staging_id],
                    |r| r.get(0),
                )?;
                Ok(json!({
                    "stagingId": staging_id,
                    "botId": bid,
                    "insertedCount": inserted,
                    "totalSources": total
                }))
            })
        })
    }

    pub fn list_bot_capabilities(&self, bot_id: &str) -> Result<Vec<Value>, DbError> {
        let bot = self.get_bot(bot_id)?;
        let bid = bot
            .get("botId")
            .and_then(Value::as_str)
            .unwrap_or(bot_id)
            .to_string();
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT capability, scope_json FROM bot_capabilities WHERE bot_id = ?1 ORDER BY capability ASC",
            )?;
            let rows = stmt.query_map([&bid], |r| {
                let cap: String = r.get(0)?;
                let scope_raw: String = r.get(1)?;
                let scope: Value = serde_json::from_str(&scope_raw).unwrap_or(Value::Null);
                Ok(json!({
                    "botId": bid,
                    "capability": cap,
                    "scope": scope
                }))
            })?;
            let mut out = Vec::new();
            for r in rows {
                out.push(r?);
            }
            Ok(out)
        })
    }

    pub fn upsert_bot_capability(
        &self,
        bot_id: &str,
        capability: &str,
        scope: &Value,
    ) -> Result<Value, DbError> {
        let cap_trimmed = capability.trim();
        if cap_trimmed.is_empty() || cap_trimmed.len() > 128 {
            return Err(DbError::InvalidInput {
                code: "invalid_capability",
                message: "capability must be 1..=128 characters".to_string(),
            });
        }
        inspect_text_clean(cap_trimmed)?;
        if !scope.is_object() {
            return Err(DbError::InvalidInput {
                code: "invalid_capability_scope",
                message: "capability scope must be a JSON object".to_string(),
            });
        }
        inspect_json_value_clean(scope)?;
        let scope_json = serde_json::to_string(scope)?;
        let bot = self.get_bot(bot_id)?;
        let bid = bot
            .get("botId")
            .and_then(Value::as_str)
            .unwrap_or(bot_id)
            .to_string();
        let now = now_millis();

        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                tx.execute(
                    "INSERT INTO bot_capabilities (bot_id, capability, scope_json) \
                     VALUES (?1, ?2, ?3) \
                     ON CONFLICT(bot_id, capability) DO UPDATE SET scope_json = excluded.scope_json",
                    params![bid, cap_trimmed, scope_json],
                )?;
                tx.execute(
                    "UPDATE bots SET policy_epoch = policy_epoch + 1, updated_at = ?2 WHERE bot_id = ?1",
                    params![bid, now],
                )?;
                append_event_on_conn(
                    tx,
                    None,
                    "bot.capability.updated",
                    &json!({ "botId": bid, "capability": cap_trimmed }),
                )?;
                Ok(json!({
                    "botId": bid,
                    "capability": cap_trimmed,
                    "scope": scope
                }))
            })
        })
    }

    pub fn delete_bot_capability(&self, bot_id: &str, capability: &str) -> Result<Value, DbError> {
        let bot = self.get_bot(bot_id)?;
        let bid = bot
            .get("botId")
            .and_then(Value::as_str)
            .unwrap_or(bot_id)
            .to_string();
        let cap_trimmed = capability.trim().to_string();
        let now = now_millis();

        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let deleted = tx.execute(
                    "DELETE FROM bot_capabilities WHERE bot_id = ?1 AND capability = ?2",
                    params![bid, cap_trimmed],
                )?;
                if deleted > 0 {
                    tx.execute(
                        "UPDATE bots SET policy_epoch = policy_epoch + 1, updated_at = ?2 WHERE bot_id = ?1",
                        params![bid, now],
                    )?;
                    append_event_on_conn(
                        tx,
                        None,
                        "bot.capability.deleted",
                        &json!({ "botId": bid, "capability": cap_trimmed }),
                    )?;
                }
                Ok(json!({
                    "ok": true,
                    "botId": bid,
                    "capability": cap_trimmed,
                    "deleted": deleted > 0
                }))
            })
        })
    }

    pub fn lookup_bot_chat_turn_duplicate(
        &self,
        bot_id: &str,
        client_message_id: &str,
    ) -> Result<Option<Value>, DbError> {
        let bot = self.get_bot(bot_id)?;
        let bid = bot
            .get("botId")
            .and_then(Value::as_str)
            .unwrap_or(bot_id)
            .to_string();
        self.with_conn(|conn| {
            load_duplicate_bot_chat_turn_on_conn(conn, &bid, client_message_id, false)
        })
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn persist_host_controlled_chat_turn(
        &self,
        input: HostChatTurnInput<'_>,
    ) -> Result<Value, DbError> {
        self.persist_host_controlled_chat_turn_with_hook(input, |_, _| Ok(()))
    }

    pub fn persist_host_controlled_chat_turn_with_hook(
        &self,
        input: HostChatTurnInput<'_>,
        on_accept: impl FnOnce(&Connection, &str) -> Result<(), DbError>,
    ) -> Result<Value, DbError> {
        let bot = self.get_bot(input.bot_id)?;
        let bid = bot
            .get("botId")
            .and_then(Value::as_str)
            .unwrap_or(input.bot_id)
            .to_string();
        let conversation_id = input.conversation_id;
        let client_message_id = input.client_message_id;
        let title = input.title;
        let user_content = input.user_content;
        let assistant_content = input.assistant_content;
        let tool_events = input.tool_events;
        inspect_text_clean(conversation_id)?;
        inspect_opt_text_clean(client_message_id)?;
        inspect_text_clean(user_content)?;
        inspect_text_clean(assistant_content)?;
        inspect_opt_text_clean(title)?;
        let tool_events_json = serde_json::to_string(tool_events)?;
        inspect_text_clean(&tool_events_json)?;
        let now = now_millis();

        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                ensure_not_estopped_on_conn(tx)?;
                let conv_purging: bool = tx.query_row(
                    "SELECT EXISTS(SELECT 1 FROM history_purge WHERE kind = 'bot_conversation' AND owner_id = ?1)",
                    [conversation_id],
                    |r| r.get(0),
                )?;
                if conv_purging {
                    return Err(DbError::NotFound {
                        code: "conversation_not_found",
                        message: format!("Conversation {conversation_id} is queued for purge"),
                    });
                }
                if let Some(cmid) = client_message_id
                    && let Some(dup_payload) =
                        load_duplicate_bot_chat_turn_on_conn(tx, &bid, cmid, true)?
                {
                    return Ok(dup_payload);
                }
                let changed = upsert_bot_conversation_with_floor_on_conn(
                    tx,
                    conversation_id,
                    &bid,
                    title,
                    now,
                    true,
                )?;
                if changed == 0 {
                    return Err(DbError::Conflict {
                        code: "bot_conversation_mismatch",
                        message: "Conversation belongs to a different bot".to_string(),
                    });
                }
                let next_seq: i64 = tx.query_row(
                    "SELECT COALESCE(MAX(seq), 0) + 1 FROM bot_chat_messages WHERE conversation_id = ?1",
                    [conversation_id],
                    |r| r.get(0),
                )?;
                let user_mid = new_uuid();
                let assistant_mid = new_uuid();
                tx.execute(
                    "INSERT INTO bot_chat_messages (message_id, conversation_id, bot_id, seq, role, content, client_message_id, phase, created_at) \
                     VALUES (?1, ?2, ?3, ?4, 'user', ?5, ?6, ?7, ?8)",
                    params![
                        user_mid,
                        conversation_id,
                        bid,
                        next_seq,
                        user_content,
                        client_message_id,
                        BotMessagePhase::Done.as_str(),
                        now
                    ],
                )?;
                tx.execute(
                    "INSERT INTO bot_chat_messages (message_id, conversation_id, bot_id, seq, role, content, tool_events_json, phase, created_at) \
                     VALUES (?1, ?2, ?3, ?4, 'assistant', ?5, ?6, ?7, ?8)",
                    params![
                        assistant_mid,
                        conversation_id,
                        bid,
                        next_seq + 1,
                        assistant_content,
                        tool_events_json,
                        BotMessagePhase::Done.as_str(),
                        now
                    ],
                )?;
                append_event_on_conn(
                    tx,
                    None,
                    "bot.chat.message",
                    &json!({ "botId": bid, "conversationId": conversation_id, "messageId": user_mid }),
                )?;
                on_accept(tx, conversation_id)?;
                Ok(build_bot_chat_turn_payload(BotChatTurnPayloadSpec {
                    bot_id: &bid,
                    conversation_id,
                    duplicate: false,
                    user_message_id: &user_mid,
                    user_content,
                    user_seq: next_seq,
                    user_client_message_id: client_message_id,
                    user_created_at: now,
                    user_content_revision: 0,
                    assistant: Some(BotChatAssistantPayload {
                        message_id: &assistant_mid,
                        content: assistant_content,
                        seq: next_seq + 1,
                        created_at: now,
                        content_revision: 0,
                        phase: BotMessagePhase::Done,
                    }),
                    tool_events,
                }))
            })
        })
    }
}

struct BotChatAssistantPayload<'a> {
    message_id: &'a str,
    content: &'a str,
    seq: i64,
    created_at: i64,
    content_revision: i64,
    phase: BotMessagePhase,
}

struct BotChatTurnPayloadSpec<'a> {
    bot_id: &'a str,
    conversation_id: &'a str,
    duplicate: bool,
    user_message_id: &'a str,
    user_content: &'a str,
    user_seq: i64,
    user_client_message_id: Option<&'a str>,
    user_created_at: i64,
    user_content_revision: i64,
    assistant: Option<BotChatAssistantPayload<'a>>,
    tool_events: &'a [Value],
}

fn build_bot_chat_turn_payload(spec: BotChatTurnPayloadSpec<'_>) -> Value {
    let assistant_json = match spec.assistant {
        Some(assistant) => json!({
            "messageId": assistant.message_id,
            "conversationId": spec.conversation_id,
            "botId": spec.bot_id,
            "role": "assistant",
            "content": assistant.content,
            "seq": assistant.seq,
            "createdAt": assistant.created_at,
            "contentRevision": assistant.content_revision,
            "phase": assistant.phase.as_str(),
            "isFinal": assistant.phase.is_final(),
            "toolEvents": spec.tool_events
        }),
        None => Value::Null,
    };
    json!({
        "ok": true,
        "botId": spec.bot_id,
        "conversationId": spec.conversation_id,
        "duplicate": spec.duplicate,
        "userMessage": {
            "messageId": spec.user_message_id,
            "conversationId": spec.conversation_id,
            "botId": spec.bot_id,
            "role": "user",
            "content": spec.user_content,
            "seq": spec.user_seq,
            "clientMessageId": spec.user_client_message_id,
            "createdAt": spec.user_created_at,
            "contentRevision": spec.user_content_revision,
            "phase": BotMessagePhase::Done.as_str(),
            "isFinal": BotMessagePhase::Done.is_final()
        },
        "assistantMessage": assistant_json,
        "toolEvents": spec.tool_events,
        "pendingApprovals": []
    })
}

struct StoredDuplicateUserRow {
    message_id: String,
    conversation_id: String,
    seq: i64,
    content: String,
    created_at: i64,
    content_revision: i64,
}

struct StoredDuplicateAssistantRow {
    message_id: String,
    seq: i64,
    content: String,
    tool_events_json: Option<String>,
    phase: String,
    created_at: i64,
    content_revision: i64,
}

fn load_duplicate_bot_chat_turn_on_conn(
    conn: &Connection,
    bot_id: &str,
    client_message_id: &str,
    reject_purging: bool,
) -> Result<Option<Value>, DbError> {
    let dup: Option<StoredDuplicateUserRow> = conn
        .query_row(
            "SELECT message_id, conversation_id, seq, content, created_at, content_revision \
             FROM bot_chat_messages \
             WHERE bot_id = ?1 AND client_message_id = ?2 LIMIT 1",
            params![bot_id, client_message_id],
            |r| {
                Ok(StoredDuplicateUserRow {
                    message_id: r.get(0)?,
                    conversation_id: r.get(1)?,
                    seq: r.get(2)?,
                    content: r.get(3)?,
                    created_at: r.get(4)?,
                    content_revision: r.get(5)?,
                })
            },
        )
        .optional()?;
    let Some(user_row) = dup else {
        return Ok(None);
    };
    if reject_purging {
        let stored_purging: bool = conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM history_purge WHERE kind = 'bot_conversation' AND owner_id = ?1)",
            [&user_row.conversation_id],
            |r| r.get(0),
        )?;
        if stored_purging {
            return Err(DbError::NotFound {
                code: "conversation_not_found",
                message: format!(
                    "Conversation {} is queued for purge",
                    user_row.conversation_id
                ),
            });
        }
    }
    let stored_reply: Option<StoredDuplicateAssistantRow> = conn
        .query_row(
            "SELECT message_id, seq, content, tool_events_json, phase, created_at, content_revision \
             FROM bot_chat_messages \
             WHERE conversation_id = ?1 AND seq > ?2 AND role = 'assistant' \
             ORDER BY seq ASC LIMIT 1",
            params![user_row.conversation_id, user_row.seq],
            |r| {
                Ok(StoredDuplicateAssistantRow {
                    message_id: r.get(0)?,
                    seq: r.get(1)?,
                    content: r.get(2)?,
                    tool_events_json: r.get(3)?,
                    phase: r.get(4)?,
                    created_at: r.get(5)?,
                    content_revision: r.get(6)?,
                })
            },
        )
        .optional()?;
    let (assistant_owned, tool_events) = match stored_reply {
        Some(row) => {
            let evs = match row.tool_events_json.as_deref() {
                Some(raw) => serde_json::from_str::<Vec<Value>>(raw)?,
                None => Vec::new(),
            };
            let phase = BotMessagePhase::parse(&row.phase).ok_or_else(|| {
                DbError::Io(std::io::Error::new(
                    std::io::ErrorKind::InvalidData,
                    format!("corrupt stored bot message phase: {}", row.phase),
                ))
            })?;
            (
                Some((
                    row.message_id,
                    row.content,
                    row.seq,
                    row.created_at,
                    row.content_revision,
                    phase,
                )),
                evs,
            )
        }
        None => (None, Vec::new()),
    };
    let assistant = assistant_owned.as_ref().map(
        |(message_id, content, seq, created_at, content_revision, phase)| BotChatAssistantPayload {
            message_id,
            content,
            seq: *seq,
            created_at: *created_at,
            content_revision: *content_revision,
            phase: *phase,
        },
    );
    Ok(Some(build_bot_chat_turn_payload(BotChatTurnPayloadSpec {
        bot_id,
        conversation_id: &user_row.conversation_id,
        duplicate: true,
        user_message_id: &user_row.message_id,
        user_content: &user_row.content,
        user_seq: user_row.seq,
        user_client_message_id: Some(client_message_id),
        user_created_at: user_row.created_at,
        user_content_revision: user_row.content_revision,
        assistant,
        tool_events: &tool_events,
    })))
}

fn load_and_verify_pending_action_on_tx(
    tx: &rusqlite::Connection,
    approval_id: &str,
    expected_action_class: &str,
    expected_payload_sha256: &str,
    expected_policy_epoch: i64,
) -> Result<Option<(String, String)>, DbError> {
    let row: Option<(String, String, String, String, i64, String, i64, i64)> = tx
        .query_row(
            "SELECT tool_name, args_json, action_class, payload_sha256, policy_epoch, \
                    target_kind, created_at, updated_at \
             FROM bot_pending_actions WHERE approval_id = ?1 LIMIT 1",
            [approval_id],
            |r| {
                Ok((
                    r.get(0)?,
                    r.get(1)?,
                    r.get(2)?,
                    r.get(3)?,
                    r.get(4)?,
                    r.get(5)?,
                    r.get(6)?,
                    r.get(7)?,
                ))
            },
        )
        .optional()?;
    let Some((
        tool_name,
        args_json,
        action_class,
        payload_sha256,
        policy_epoch,
        target_kind,
        created_at,
        updated_at,
    )) = row
    else {
        return Ok(None);
    };
    if action_class != expected_action_class {
        return Err(DbError::Conflict {
            code: "pending_action_class_mismatch",
            message: format!("Pending action class mismatches approval {approval_id}"),
        });
    }
    if payload_sha256 != expected_payload_sha256 {
        return Err(DbError::Conflict {
            code: "pending_action_payload_mismatch",
            message: format!("Pending action payloadSha256 mismatches approval {approval_id}"),
        });
    }
    if policy_epoch != expected_policy_epoch {
        return Err(DbError::Conflict {
            code: "pending_action_epoch_mismatch",
            message: format!("Pending action policyEpoch mismatches approval {approval_id}"),
        });
    }
    if target_kind.trim().is_empty() {
        return Err(DbError::Conflict {
            code: "pending_action_invalid_target",
            message: format!("Pending action targetKind is empty for approval {approval_id}"),
        });
    }
    if created_at < 0 || updated_at < created_at {
        return Err(DbError::Conflict {
            code: "pending_action_invalid_timestamps",
            message: format!("Pending action timestamps are invalid for approval {approval_id}"),
        });
    }
    Ok(Some((tool_name, args_json)))
}

struct EnsureToolStepSpec<'a> {
    bot_id: &'a str,
    requested_run_id: Option<&'a str>,
    requested_step_id: Option<&'a str>,
    default_run_id: &'a str,
    chain_id: &'a str,
    eff_class: ActionClass,
    policy_epoch: i64,
    payload_sha: &'a str,
    now: i64,
}

fn ensure_tool_step_on_conn(
    tx: &Connection,
    spec: EnsureToolStepSpec<'_>,
) -> Result<String, DbError> {
    let run_id = spec
        .requested_run_id
        .filter(|s| !s.trim().is_empty())
        .unwrap_or(spec.default_run_id);
    let existing_run_bot: Option<String> = tx
        .query_row(
            "SELECT bot_id FROM bot_runs WHERE run_id = ?1 LIMIT 1",
            [run_id],
            |r| r.get(0),
        )
        .optional()?;
    match existing_run_bot {
        Some(owner) if owner != spec.bot_id => {
            return Err(DbError::Conflict {
                code: "run_bot_mismatch",
                message: "Run does not belong to requested bot".to_string(),
            });
        }
        None => {
            tx.execute(
                "INSERT INTO bot_runs \
                 (run_id, bot_id, domain, chain_id, root_principal, taint, authority_ceiling, \
                  policy_epoch, state, token_budget, created_at, updated_at) \
                 VALUES (?1, ?2, 'custom', ?3, 'owner', 0, 1, ?4, 'RUNNING', 100000, ?5, ?5)",
                params![
                    run_id,
                    spec.bot_id,
                    spec.chain_id,
                    spec.policy_epoch,
                    spec.now
                ],
            )?;
        }
        Some(_) => {}
    }
    let requested_sid = spec.requested_step_id.filter(|s| !s.trim().is_empty());
    if let Some(sid) = requested_sid {
        let existing_step_run: Option<String> = tx
            .query_row(
                "SELECT run_id FROM bot_run_steps WHERE step_id = ?1 LIMIT 1",
                [sid],
                |r| r.get(0),
            )
            .optional()?;
        if let Some(srun) = existing_step_run {
            if srun != run_id {
                return Err(DbError::Conflict {
                    code: "step_run_mismatch",
                    message: "Step does not belong to requested run".to_string(),
                });
            }
            return Ok(sid.to_string());
        }
    }
    let sid = requested_sid
        .map(ToString::to_string)
        .unwrap_or_else(new_uuid);
    let next_seq: i64 = tx.query_row(
        "SELECT COALESCE(MAX(seq), 0) + 1 FROM bot_run_steps WHERE run_id = ?1",
        [run_id],
        |r| r.get(0),
    )?;
    let kind = if spec.eff_class == ActionClass::AfDelegate {
        "af_delegate"
    } else {
        "tool"
    };
    tx.execute(
        "INSERT INTO bot_run_steps \
         (step_id, run_id, seq, kind, action_class, side_effect, state, input_sha256, started_at) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, 'gated', ?7, ?8)",
        params![
            sid,
            run_id,
            next_seq,
            kind,
            spec.eff_class.as_str(),
            i64::from(is_side_effect_action_class(spec.eff_class)),
            spec.payload_sha,
            spec.now
        ],
    )?;
    Ok(sid)
}

fn deduplicate_bot_label(
    requested: &str,
    existing_lower: &HashSet<String>,
    separator: &str,
) -> String {
    let base = requested.trim();
    if !existing_lower.contains(&base.to_lowercase()) {
        return base.to_string();
    }
    for number in 2usize.. {
        let candidate = format!("{base}{separator}{number}");
        if !existing_lower.contains(&candidate.to_lowercase()) {
            return candidate;
        }
    }
    unreachable!()
}

fn collect_existing_bot_column(conn: &Connection, sql: &str) -> Result<HashSet<String>, DbError> {
    let mut stmt = conn.prepare(sql)?;
    let rows = stmt.query_map([], |row| row.get::<_, String>(0))?;
    let mut existing = HashSet::new();
    for row in rows {
        let value = row?;
        let normalized = value.trim().to_lowercase();
        if !normalized.is_empty() {
            existing.insert(normalized);
        }
    }
    Ok(existing)
}

fn unique_bot_display_name(conn: &Connection, requested: &str) -> Result<String, DbError> {
    let existing = collect_existing_bot_column(
        conn,
        "SELECT display_name FROM bots WHERE state != 'archived'",
    )?;
    Ok(deduplicate_bot_label(requested, &existing, " "))
}

fn unique_bot_slug(conn: &Connection, requested: &str) -> Result<String, DbError> {
    let existing = collect_existing_bot_column(conn, "SELECT slug FROM bots")?;
    Ok(deduplicate_bot_label(requested, &existing, "-"))
}

fn insert_bot_conflict(err: rusqlite::Error, bot_id: &str, slug: &str) -> DbError {
    match err {
        rusqlite::Error::SqliteFailure(e, ref msg)
            if e.extended_code == rusqlite::ffi::SQLITE_CONSTRAINT_PRIMARYKEY
                || (e.extended_code == rusqlite::ffi::SQLITE_CONSTRAINT_UNIQUE
                    && msg.as_deref().is_some_and(|m| m.contains("bots.bot_id"))) =>
        {
            DbError::Conflict {
                code: "bot_already_exists",
                message: format!("Bot {bot_id} already exists"),
            }
        }
        rusqlite::Error::SqliteFailure(e, ref msg)
            if e.extended_code == rusqlite::ffi::SQLITE_CONSTRAINT_UNIQUE
                && msg.as_deref().is_some_and(|m| m.contains("bots.slug")) =>
        {
            DbError::Conflict {
                code: "bot_slug_already_exists",
                message: format!("Bot slug {slug} already exists"),
            }
        }
        rusqlite::Error::SqliteFailure(e, ref msg)
            if e.extended_code == rusqlite::ffi::SQLITE_CONSTRAINT_UNIQUE
                && msg
                    .as_deref()
                    .is_some_and(|m| m.contains("bots.kind") || m.contains("bots_one_primary")) =>
        {
            DbError::Conflict {
                code: "primary_bot_already_exists",
                message: "An active primary bot already exists".to_string(),
            }
        }
        rusqlite::Error::SqliteFailure(e, _)
            if e.extended_code == rusqlite::ffi::SQLITE_CONSTRAINT_UNIQUE =>
        {
            DbError::Conflict {
                code: "bot_conflict",
                message: "Bot conflicts with an existing bot".to_string(),
            }
        }
        other => other.into(),
    }
}

fn normalize_terminal_bot_run_state(raw: &str) -> Result<&'static str, DbError> {
    match raw.trim().to_ascii_uppercase().as_str() {
        "DONE" | "COMPLETED" => Ok("DONE"),
        "FAILED" | "ERROR" => Ok("FAILED"),
        "CANCELLED" => Ok("CANCELLED"),
        "ESTOPPED" => Ok("ESTOPPED"),
        other => Err(DbError::InvalidInput {
            code: "invalid_run_state",
            message: format!("Unsupported terminal bot run state: {other}"),
        }),
    }
}

fn is_terminal_bot_run_state(state: &str) -> bool {
    matches!(
        state,
        "DONE" | "FAILED" | "CANCELLED" | "ESTOPPED" | "QUIET_SKIP"
    )
}

fn sanitize_bot_run_error(raw: Option<&str>) -> Option<String> {
    let trimmed = raw.map(str::trim).filter(|s| !s.is_empty())?;
    let redacted = redact_sensitive_text_untruncated(trimmed);
    let preview = truncate_preview(&redacted, 400);
    if inspect_text_for_persistence(&preview) == SecretVerdict::Clean {
        Some(preview)
    } else {
        Some("Routine execution failed".to_string())
    }
}

fn notify_repeated_routine_failure_on_conn(
    conn: &Connection,
    bot_id: &str,
    routine_id: &str,
    error: Option<&str>,
) -> Result<(), DbError> {
    let Some((_, watermark, _, _)) = load_routine_cursor_meta_on_conn(conn, bot_id, routine_id)?
    else {
        return Ok(());
    };
    let (succeeded_at, succeeded_row): (i64, i64) = conn
        .query_row(
            "SELECT finished_at, rowid FROM bot_runs \
             WHERE bot_id = ?1 AND routine_id = ?2 AND state = 'DONE' AND finished_at IS NOT NULL \
             ORDER BY finished_at DESC, rowid DESC LIMIT 1",
            params![bot_id, routine_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?
        .unwrap_or((i64::MIN, i64::MIN));
    let streak: Option<(String, i64)> = conn
        .query_row(
            "SELECT run_id, COUNT(*) OVER () FROM bot_runs \
             WHERE bot_id = ?1 AND routine_id = ?2 AND state = 'FAILED' \
               AND finished_at IS NOT NULL AND (finished_at, rowid) > (?3, ?4) \
             ORDER BY finished_at, rowid LIMIT 1",
            params![bot_id, routine_id, succeeded_at, succeeded_row],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    let Some((first_failed_run, failures)) =
        streak.filter(|(_, failures)| *failures >= ROUTINE_FAILURES_BEFORE_NOTICE)
    else {
        return Ok(());
    };
    let routine_title = watermark
        .pointer("/routineMeta/title")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|title| !title.is_empty())
        .unwrap_or(routine_id);
    let bot = get_bot_on_conn(conn, bot_id)?;
    let bot_name = bot
        .get("displayName")
        .and_then(Value::as_str)
        .unwrap_or(bot_id);
    let inbox_id = format!("routine-failed:{first_failed_run}");
    let inserted = conn.execute(
        "INSERT INTO inbox_items (id, kind, status, priority, notify, title, body, attempts, created_at, updated_at) \
         VALUES (?1, 'run_failed', 'open', 'high', 'failure', ?2, ?3, ?4, ?5, ?5) \
         ON CONFLICT(id) DO NOTHING",
        params![
            inbox_id,
            format!("반복 작업이 {failures}번 연달아 실패했어요: {routine_title}"),
            format!(
                "봇: {bot_name}\n마지막 오류: {}\n한 번 성공하기 전에는 다시 알리지 않아요.",
                error.unwrap_or("오류 내용이 없어요.")
            ),
            failures,
            now_iso()
        ],
    )?;
    if inserted > 0 {
        let item = get_inbox_item_on_conn(conn, &inbox_id)?;
        append_event_on_conn(conn, None, "inbox.created", &json!({ "item": item }))?;
    }
    Ok(())
}

fn normalize_routine_overlap_policy(raw: Option<&str>) -> &'static str {
    match raw.map(str::trim).map(str::to_ascii_lowercase).as_deref() {
        Some("queue") => "queue",
        Some("run_anyway" | "allow") => "run_anyway",
        _ => "skip",
    }
}

fn normalize_routine_meta_fields(meta: &mut serde_json::Map<String, Value>) {
    if let Some(wf_val) = meta
        .get("workflowId")
        .cloned()
        .or_else(|| meta.get("workflow_id").cloned())
    {
        meta.remove("workflow_id");
        match wf_val {
            Value::String(s) => {
                let trimmed = s.trim();
                if trimmed.is_empty() {
                    meta.remove("workflowId");
                } else {
                    meta.insert("workflowId".to_string(), Value::String(trimmed.to_string()));
                }
            }
            Value::Null => {
                meta.remove("workflowId");
            }
            other => {
                meta.insert("workflowId".to_string(), other);
            }
        }
    }
}

fn load_routine_cursor_meta_on_conn(
    conn: &Connection,
    bot_id: &str,
    routine_id: &str,
) -> Result<Option<(String, Value, bool, i64)>, DbError> {
    let scoped_alt = if routine_id.starts_with(&format!("{bot_id}:")) {
        routine_id.to_string()
    } else {
        format!("{bot_id}:{routine_id}")
    };
    let row: Option<(String, String, i64, i64)> = conn
        .query_row(
            "SELECT routine_id, watermark_json, watch_disabled, baseline_recorded \
             FROM bot_watch_cursors \
             WHERE bot_id = ?1 AND routine_id IN (?2, ?3) LIMIT 1",
            params![bot_id, routine_id, scoped_alt],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .optional()?;
    Ok(row.map(|(rid, wm_raw, disabled, baseline)| {
        let wm = serde_json::from_str(&wm_raw).unwrap_or_else(|_| json!({}));
        (rid, wm, disabled != 0, baseline)
    }))
}

fn is_first_chat_routine_meta(meta: &Value) -> bool {
    let mode = meta
        .get("scheduleMode")
        .or_else(|| meta.get("schedule_mode"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or_else(|| {
            meta.get("triggerKind")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
        });
    mode.is_some_and(|m| m.eq_ignore_ascii_case("first_chat"))
}

fn observe_first_chat_on_conn(conn: &Connection, bot_id: &str, now_ms: i64) -> Result<(), DbError> {
    let mut stmt = conn.prepare(
        "SELECT routine_id, watermark_json FROM bot_watch_cursors \
         WHERE bot_id = ?1 AND watch_disabled = 0 AND baseline_recorded = 0",
    )?;
    let rows: Vec<(String, String)> = stmt
        .query_map([bot_id], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<Result<Vec<_>, _>>()?;
    drop(stmt);
    for (rid, wm_raw) in rows {
        let mut wm: Value = serde_json::from_str(&wm_raw).unwrap_or_else(|_| json!({}));
        let is_first_chat = wm
            .get("routineMeta")
            .is_some_and(is_first_chat_routine_meta);
        if !is_first_chat {
            continue;
        }
        if wm.get("firstChatTriggeredAt").is_some_and(|v| !v.is_null())
            || wm.get("firstChatObservedAt").is_some_and(|v| !v.is_null())
        {
            continue;
        }
        if let Some(obj) = wm.as_object_mut() {
            obj.insert("firstChatObservedAt".to_string(), json!(now_ms));
        }
        let next_wm = serde_json::to_string(&wm)?;
        conn.execute(
            "UPDATE bot_watch_cursors SET watermark_json = ?3, updated_at = ?4 \
             WHERE bot_id = ?1 AND routine_id = ?2",
            params![bot_id, rid, next_wm, now_ms],
        )?;
    }
    Ok(())
}

fn mark_first_chat_triggered_on_conn(
    conn: &Connection,
    bot_id: &str,
    routine_id: &str,
    triggered_at_ms: i64,
) -> Result<bool, DbError> {
    let Some((canonical_rid, mut wm, _, _)) =
        load_routine_cursor_meta_on_conn(conn, bot_id, routine_id)?
    else {
        return Ok(false);
    };
    if let Some(obj) = wm.as_object_mut() {
        obj.insert("firstChatTriggeredAt".to_string(), json!(triggered_at_ms));
    }
    let next_wm = serde_json::to_string(&wm)?;
    let changed = conn.execute(
        "UPDATE bot_watch_cursors SET baseline_recorded = 1, watermark_json = ?3, updated_at = ?4 \
         WHERE bot_id = ?1 AND routine_id = ?2 AND baseline_recorded = 0",
        params![bot_id, canonical_rid, next_wm, triggered_at_ms],
    )?;
    Ok(changed > 0)
}

fn resolve_trusted_linked_workflow_run_on_conn(
    conn: &Connection,
    bot_id: &str,
    bot_run_id: &str,
    allowed_statuses: &[&str],
) -> Result<Option<(String, String, String, i64)>, DbError> {
    let ev: Option<(String, String, String, i64)> = conn
        .query_row(
            "SELECT payload_json, prev_sha256, sha256, at \
             FROM bot_run_events \
             WHERE run_id = ?1 AND seq = 1 AND type = 'bot.run.started' \
             LIMIT 1",
            [bot_run_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .optional()?;
    let Some((payload_json, prev_sha256, sha256, at)) = ev else {
        return Ok(None);
    };
    if prev_sha256 != GENESIS_EVENT_SHA256 {
        return Ok(None);
    }
    let expected_ev_sha =
        compute_bot_run_event_sha256(&prev_sha256, 1, "bot.run.started", &payload_json, at);
    if expected_ev_sha != sha256 {
        return Ok(None);
    }
    let Ok(payload) = serde_json::from_str::<Value>(&payload_json) else {
        return Ok(None);
    };
    if payload.get("runId").and_then(Value::as_str) != Some(bot_run_id)
        || payload.get("botId").and_then(Value::as_str) != Some(bot_id)
    {
        return Ok(None);
    }
    let Some(wf_run_id) = payload
        .get("workflowRunId")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
    else {
        return Ok(None);
    };
    let Some(wf_id) = payload
        .get("workflowId")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
    else {
        return Ok(None);
    };
    let row: Option<(String, String, i64, i64, String, String)> = conn
        .query_row(
            "SELECT workflow_id, status, step_count, state_seq, state_json, state_sha256 \
             FROM workflow_runs \
             WHERE workflow_run_id = ?1 AND bot_id = ?2 \
             LIMIT 1",
            params![wf_run_id, bot_id],
            |r| {
                Ok((
                    r.get(0)?,
                    r.get(1)?,
                    r.get(2)?,
                    r.get(3)?,
                    r.get(4)?,
                    r.get(5)?,
                ))
            },
        )
        .optional()?;
    let Some((actual_wf_id, status, step_count, state_seq, state_json, state_sha256)) = row else {
        return Ok(None);
    };
    if actual_wf_id != wf_id || step_count != 1 {
        return Ok(None);
    }
    if !allowed_statuses.iter().any(|s| *s == status) {
        return Ok(None);
    }
    if sha256_lower_hex(state_json.as_bytes()) != state_sha256 {
        return Ok(None);
    }
    let Ok(state_map) = serde_json::from_str::<serde_json::Map<String, Value>>(&state_json) else {
        return Ok(None);
    };
    if state_map.get("botRunId").and_then(Value::as_str) != Some(bot_run_id)
        || state_map.get("workflowId").and_then(Value::as_str) != Some(wf_id)
    {
        return Ok(None);
    }
    let has_steps: bool = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM workflow_step_executions WHERE workflow_run_id = ?1)",
        [wf_run_id],
        |r| r.get(0),
    )?;
    if has_steps {
        return Ok(None);
    }
    let has_handoffs: bool = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM workflow_handoffs WHERE workflow_run_id = ?1)",
        [wf_run_id],
        |r| r.get(0),
    )?;
    if has_handoffs {
        return Ok(None);
    }
    Ok(Some((
        wf_run_id.to_string(),
        actual_wf_id,
        status,
        state_seq,
    )))
}

fn finalize_linked_workflow_runs_on_conn(
    conn: &Connection,
    bot_id: &str,
    bot_run_id: &str,
    target_state: &str,
    now_ms: i64,
) -> Result<(), DbError> {
    let Some((wf_run_id, wf_id, current_status, state_seq)) =
        resolve_trusted_linked_workflow_run_on_conn(
            conn,
            bot_id,
            bot_run_id,
            &["PENDING", "RUNNING"],
        )?
    else {
        return Ok(());
    };
    let (wf_status, wf_event) = match target_state {
        "DONE" => ("SUCCEEDED", "workflow.run.completed"),
        "CANCELLED" | "ESTOPPED" => ("CANCELLED", "workflow.run.cancelled"),
        _ => ("FAILED", "workflow.run.failed"),
    };
    let updated = if wf_status == "SUCCEEDED" {
        conn.execute(
            "UPDATE workflow_runs \
             SET status = 'SUCCEEDED', completed_steps = step_count, current_step_index = step_count, \
                 state_seq = state_seq + 1, updated_at = ?5 \
             WHERE workflow_run_id = ?1 AND bot_id = ?2 AND status = ?3 AND state_seq = ?4",
            params![wf_run_id, bot_id, current_status, state_seq, now_ms],
        )?
    } else {
        conn.execute(
            "UPDATE workflow_runs \
             SET status = ?5, state_seq = state_seq + 1, updated_at = ?6 \
             WHERE workflow_run_id = ?1 AND bot_id = ?2 AND status = ?3 AND state_seq = ?4",
            params![
                wf_run_id,
                bot_id,
                current_status,
                state_seq,
                wf_status,
                now_ms
            ],
        )?
    };
    if updated == 1 {
        append_event_on_conn(
            conn,
            None,
            wf_event,
            &json!({
                "workflowRunId": wf_run_id,
                "workflowId": wf_id,
                "botId": bot_id,
                "botRunId": bot_run_id,
                "status": wf_status
            }),
        )?;
    }
    Ok(())
}

fn is_trigger_routine_paused_on_conn(
    conn: &Connection,
    bot_id: &str,
    routine_id: &str,
) -> Result<bool, DbError> {
    let state: Option<String> = conn
        .query_row(
            "SELECT state FROM trigger_routine_state \
             WHERE routine_id = ?1 AND (bot_id = ?2 OR bot_id IS NULL) LIMIT 1",
            params![routine_id, bot_id],
            |r| r.get(0),
        )
        .optional()?;
    Ok(state
        .as_deref()
        .is_some_and(|s| s.eq_ignore_ascii_case("paused")))
}

fn promote_queued_run_on_conn(
    conn: &Connection,
    bot_id: &str,
    canonical_rid: &str,
    run_id: &str,
    now_ms: i64,
) -> Result<bool, DbError> {
    let changed = conn.execute(
        "UPDATE bot_runs SET state = 'RUNNING', updated_at = ?2 \
         WHERE run_id = ?1 AND state = 'QUEUED' AND finished_at IS NULL",
        params![run_id, now_ms],
    )?;
    if changed == 0 {
        return Ok(false);
    }
    conn.execute(
        "DELETE FROM desk_flags WHERE key = ?1",
        params![format!("routine_run_input:{run_id}")],
    )?;
    conn.execute(
        "UPDATE bot_run_steps SET state = 'gated', started_at = ?2 \
         WHERE run_id = ?1 AND state = 'planned'",
        params![run_id, now_ms],
    )?;
    if let Some((wf_run_id, _, wf_status, wf_seq)) =
        resolve_trusted_linked_workflow_run_on_conn(conn, bot_id, run_id, &["PENDING"])?
    {
        conn.execute(
            "UPDATE workflow_runs SET status = 'RUNNING', state_seq = state_seq + 1, updated_at = ?5 \
             WHERE workflow_run_id = ?1 AND bot_id = ?2 AND status = ?3 AND state_seq = ?4",
            params![wf_run_id, bot_id, wf_status, wf_seq, now_ms],
        )?;
    }
    append_schedule_updated_on_conn(
        conn,
        &ScheduleUpdatedEvent {
            action: "routine_run_started",
            bot_id: Some(bot_id),
            routine_id: Some(canonical_rid),
            run_id: Some(run_id),
            paused: None,
            estop: None,
        },
    )?;
    Ok(true)
}

fn validate_binding_switch_input(
    new_binding_id: &str,
    expected_binding_generation: i64,
) -> Result<&str, DbError> {
    let target_binding = new_binding_id.trim();
    if target_binding.is_empty() {
        return Err(DbError::InvalidInput {
            code: "invalid_binding_id",
            message: "bindingId must be non-empty".to_string(),
        });
    }
    if expected_binding_generation < 1 {
        return Err(DbError::InvalidInput {
            code: "invalid_binding_generation",
            message: "expectedBindingGeneration must be >= 1".to_string(),
        });
    }
    inspect_text_clean(target_binding)?;
    Ok(target_binding)
}

fn switch_bot_binding_on_tx(
    tx: &Connection,
    bid: &str,
    target_binding: &str,
    expected_binding_generation: i64,
    now: i64,
) -> Result<(), DbError> {
    let (state, current_gen): (String, i64) = tx
        .query_row(
            "SELECT state, binding_generation FROM bots WHERE bot_id = ?1 LIMIT 1",
            [bid],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?
        .ok_or_else(|| DbError::NotFound {
            code: "bot_not_found",
            message: format!("Bot {bid} not found"),
        })?;
    if state == "archived" {
        return Err(DbError::Conflict {
            code: "bot_archived",
            message: format!("Bot {bid} is archived"),
        });
    }
    let binding_exists: Option<i64> = tx
        .query_row(
            "SELECT 1 FROM provider_bindings WHERE binding_id = ?1 LIMIT 1",
            [target_binding],
            |r| r.get(0),
        )
        .optional()?;
    if binding_exists.is_none() {
        return Err(DbError::NotFound {
            code: "binding_not_found",
            message: format!("Provider binding {target_binding} not found"),
        });
    }
    let changed = tx.execute(
        "UPDATE bots \
         SET binding_id = ?2, binding_generation = binding_generation + 1, \
         policy_epoch = policy_epoch + 1, updated_at = ?3 \
         WHERE bot_id = ?1 AND state != 'archived' AND binding_generation = ?4",
        params![bid, target_binding, now, expected_binding_generation],
    )?;
    if changed != 1 {
        return Err(DbError::Conflict {
            code: "binding_generation_conflict",
            message: format!(
                "Expected bindingGeneration {expected_binding_generation}, actual {current_gen}"
            ),
        });
    }
    tx.execute(
        "UPDATE bot_approvals SET status = 'void' \
         WHERE bot_id = ?1 AND status IN ('pending', 'approved')",
        [bid],
    )?;
    append_event_on_conn(
        tx,
        None,
        "bot.binding.switched",
        &json!({
            "botId": bid,
            "bindingId": target_binding,
            "previousBindingGeneration": expected_binding_generation,
            "bindingGeneration": expected_binding_generation + 1
        }),
    )?;
    Ok(())
}

#[cfg(test)]
mod bot_name_dedup_tests {
    use std::fs;
    use std::path::PathBuf;

    use rusqlite::params;
    use serde_json::{Value, json};

    use crate::{BotMessagePhase, DeskDb};

    fn open_temp_db() -> (PathBuf, DeskDb) {
        let dir = std::env::temp_dir().join(format!("af-bot-dedup-{}", uuid::Uuid::new_v4()));
        let migrations = crate::test_support::migrations_dir();
        let db = DeskDb::open(&dir.join("desk.sqlite"), Some(&migrations)).expect("open test db");
        (dir, db)
    }

    #[test]
    fn create_bot_auto_numbers_duplicate_display_names_and_slugs() {
        let (dir, db) = open_temp_db();

        let first = db
            .create_bot(&json!({
                "displayName": "딥 드릴",
                "slug": "deep-drill",
                "executionMode": "rewrite_and_execute"
            }))
            .expect("create first bot");
        assert_eq!(first["displayName"], "딥 드릴");
        assert_eq!(first["slug"], "deep-drill");

        let second = db
            .create_bot(&json!({
                "displayName": "딥 드릴",
                "slug": "deep-drill",
                "executionMode": "rewrite_and_execute"
            }))
            .expect("create second bot");
        assert_eq!(second["displayName"], "딥 드릴 2");
        assert_eq!(second["slug"], "deep-drill-2");

        let third = db
            .create_bot(&json!({
                "displayName": "딥 드릴",
                "slug": "deep-drill",
                "executionMode": "rewrite_and_execute"
            }))
            .expect("create third bot");
        assert_eq!(third["displayName"], "딥 드릴 3");
        assert_eq!(third["slug"], "deep-drill-3");

        let second_id = second["botId"].as_str().expect("second bot id");
        db.with_conn(|conn| {
            conn.execute(
                "UPDATE bots SET state = 'archived' WHERE bot_id = ?1",
                [second_id],
            )?;
            Ok(())
        })
        .expect("archive second bot");

        let fourth = db
            .create_bot(&json!({
                "displayName": "딥 드릴",
                "slug": "deep-drill"
            }))
            .expect("reuse archived display name slot while keeping unique slug");
        assert_eq!(fourth["displayName"], "딥 드릴 2");
        assert_eq!(fourth["slug"], "deep-drill-4");

        let ci_first = db
            .create_bot(&json!({
                "displayName": "Deep Drill",
                "slug": "custom-drill"
            }))
            .expect("create ascii bot");
        assert_eq!(ci_first["displayName"], "Deep Drill");
        assert_eq!(ci_first["slug"], "custom-drill");

        let ci_second = db
            .create_bot(&json!({
                "displayName": "  deep drill  ",
                "slug": "CUSTOM-DRILL"
            }))
            .expect("case-insensitive duplicate");
        assert_eq!(ci_second["displayName"], "deep drill 2");
        assert_eq!(ci_second["slug"], "CUSTOM-DRILL-2");

        drop(db);
        fs::remove_dir_all(dir).expect("cleanup temp dir");
    }

    #[test]
    fn bot_chat_tool_events_and_duplicate_lookup_persist_across_db_reopen() {
        let (dir, db) = open_temp_db();
        let db_path = dir.join("desk.sqlite");
        let migrations = crate::test_support::migrations_dir();

        let bot = db
            .create_bot(&json!({
                "displayName": "자료 조사 봇",
                "slug": "research-tool-retain"
            }))
            .expect("create bot");
        let bot_id = bot["botId"].as_str().expect("botId").to_string();

        let turn = db
            .upsert_bot_chat_turn(
                &bot_id,
                &json!({
                    "conversationId": "conv-tools-1",
                    "clientMessageId": "cmid-1",
                    "content": "저장소를 검색해 주세요."
                }),
            )
            .expect("upsert chat turn");
        let assistant_mid = turn["assistantMessage"]["messageId"]
            .as_str()
            .expect("assistant message id")
            .to_string();

        let tool_events = vec![
            json!({
                "kind": "tool",
                "name": "WebSearch",
                "tool": "WebSearch",
                "status": "done",
                "detail": "Rust GPUI layout"
            }),
            json!({
                "kind": "skill",
                "name": "deep-drill",
                "detail": "Pass 1"
            }),
        ];
        db.update_bot_chat_message_content_with_phase_and_tool_events(
            &assistant_mid,
            "검색을 마쳤습니다.",
            BotMessagePhase::Pass2,
            &tool_events,
        )
        .expect("persist tool events");

        db.update_bot_chat_message_content_with_phase(
            &assistant_mid,
            "검색을 마쳤습니다. (최종)",
            BotMessagePhase::Done,
        )
        .expect("empty follow-up phase preserves existing tool events");

        let dup = db
            .upsert_bot_chat_turn(
                &bot_id,
                &json!({
                    "conversationId": "conv-tools-1",
                    "clientMessageId": "cmid-1",
                    "content": "저장소를 검색해 주세요."
                }),
            )
            .expect("duplicate lookup preserves toolEvents");
        assert_eq!(dup["duplicate"], true);
        assert_eq!(
            dup["assistantMessage"]["toolEvents"]
                .as_array()
                .map(Vec::len),
            Some(2)
        );
        assert_eq!(dup["toolEvents"].as_array().map(Vec::len), Some(2));

        drop(db);

        let reopened = DeskDb::open(&db_path, Some(&migrations)).expect("reopen db after restart");
        let messages = reopened
            .list_bot_chat_messages(&bot_id, Some("conv-tools-1"))
            .expect("list messages after reopen");
        assert_eq!(messages.len(), 2);
        let reloaded_events = messages[1]["toolEvents"]
            .as_array()
            .expect("reloaded toolEvents");
        assert_eq!(reloaded_events.len(), 2);
        assert_eq!(reloaded_events[0]["name"], "WebSearch");
        assert_eq!(reloaded_events[0]["detail"], "Rust GPUI layout");
        assert_eq!(reloaded_events[1]["kind"], "skill");
        assert_eq!(reloaded_events[1]["name"], "deep-drill");

        drop(reopened);
        fs::remove_dir_all(dir).expect("cleanup temp dir");
    }

    #[test]
    fn subagent_config_round_trips_normalizes_and_validates() {
        let (dir, db) = open_temp_db();

        let created = db
            .create_bot(&json!({
                "botId": "sub-bot",
                "slug": "sub-bot",
                "displayName": "Sub Bot",
                "subagentConfig": {
                    "mode": "manual",
                    "maxConcurrency": 9,
                    "failoverOnLimit": false,
                    "subAgents": [
                        {
                            "harness": "claude-code",
                            "model": "claude-sonnet-5-5",
                            "accountId": "acc-claude-1",
                            "role": "보조 조사·검증",
                            "effort": "HIGH"
                        },
                        {
                            "harness": "antigravity",
                            "model": "gemini-4-neon",
                            "accountId": null,
                            "role": "교차 검증",
                            "effort": "medium"
                        }
                    ]
                }
            }))
            .expect("create bot with subagentConfig");
        assert_eq!(created["subagentConfig"]["mode"], "manual");
        assert_eq!(created["subagentConfig"]["maxConcurrency"], 3);
        assert_eq!(created["subagentConfig"]["failoverOnLimit"], false);
        assert_eq!(
            created["subagentConfig"]["subAgents"][0]["harness"],
            "claude"
        );
        assert_eq!(created["subagentConfig"]["subAgents"][0]["effort"], "high");
        assert_eq!(created["subagentConfig"]["subAgents"][1]["harness"], "agy");

        let detail = db
            .get_bot_detail_payload("sub-bot")
            .expect("detail payload");
        assert_eq!(detail["subagentConfig"], created["subagentConfig"]);
        assert_eq!(detail["bot"]["subagentConfig"], created["subagentConfig"]);
        let listed = db.list_bots().expect("list bots");
        assert_eq!(listed[0]["subagentConfig"], created["subagentConfig"]);

        let updated_off = db
            .update_bot(
                "sub-bot",
                &json!({
                    "subagentConfig": {
                        "mode": "off",
                        "maxConcurrency": 0,
                        "failoverOnLimit": true,
                        "subAgents": []
                    }
                }),
            )
            .expect("update to off");
        assert_eq!(updated_off["subagentConfig"]["mode"], "off");
        assert_eq!(updated_off["subagentConfig"]["maxConcurrency"], 1);
        assert_eq!(updated_off["subagentConfig"]["failoverOnLimit"], true);

        let updated_auto = db
            .update_bot(
                "sub-bot",
                &json!({
                    "subagentConfig": {
                        "mode": "auto",
                        "subAgents": [
                            { "harness": "codex", "model": "gpt-6.2-sol", "role": "보조 분석" }
                        ]
                    }
                }),
            )
            .expect("update to auto");
        assert_eq!(updated_auto["subagentConfig"]["mode"], "auto");
        assert_eq!(updated_auto["subagentConfig"]["maxConcurrency"], 2);
        assert_eq!(updated_auto["subagentConfig"]["failoverOnLimit"], false);
        let parsed_cfg = db
            .get_bot_subagent_config("sub-bot")
            .expect("get subagent config")
            .expect("some config");
        assert_eq!(parsed_cfg.sub_agents.len(), 1);
        assert_eq!(parsed_cfg.sub_agents[0].harness, "codex");

        let cleared = db
            .update_bot("sub-bot", &json!({ "subagentConfig": null }))
            .expect("clear subagentConfig");
        assert!(cleared["subagentConfig"].is_null());
        assert!(
            db.get_bot_subagent_config("sub-bot")
                .expect("get cleared")
                .is_none()
        );

        for bad_payload in [
            json!({ "subagentConfig": { "mode": "swarm" } }),
            json!({ "subagentConfig": { "mode": "auto", "maxConcurrency": "two" } }),
            json!({ "subagentConfig": { "mode": "auto", "failoverOnLimit": "yes" } }),
            json!({ "subagentConfig": { "mode": "manual", "subAgents": [
                { "harness": "codex" }, { "harness": "claude" }, { "harness": "agy" }, { "harness": "cursor" }
            ] } }),
            json!({ "subagentConfig": { "mode": "manual", "subAgents": [
                { "harness": "opencode" }
            ] } }),
            json!({ "subagentConfig": { "mode": "manual", "subAgents": [
                { "harness": "unknown-provider" }
            ] } }),
            json!({ "subagentConfig": { "mode": "manual", "subAgents": [
                { "harness": "codex", "effort": "turbo" }
            ] } }),
            json!({ "subagentConfig": { "mode": "manual", "subAgents": [
                { "harness": "codex", "role": "sk-ant-api03-secret-token-value-1234567890" }
            ] } }),
        ] {
            let err = db
                .update_bot("sub-bot", &bad_payload)
                .expect_err("invalid subagentConfig must fail");
            assert!(
                matches!(
                    err,
                    crate::DbError::InvalidInput {
                        code: "invalid_subagent_config" | "secret_detected",
                        ..
                    }
                ),
                "unexpected error for {bad_payload}: {err:?}"
            );
        }

        drop(db);
        fs::remove_dir_all(dir).expect("cleanup temp dir");
    }

    #[test]
    fn bot_channel_binding_owner_only_enforced_for_subscription_and_downgrades() {
        let (dir, db) = open_temp_db();

        db.upsert_connector(&json!({
            "id": "conn-slack-unit",
            "kind": "slack",
            "label": "Slack Unit"
        }))
        .expect("create connector");

        db.create_provider_account(&json!({
            "id": "acc-sub-unit",
            "providerKind": "claude",
            "label": "Claude Sub",
            "authMode": "subscription_cli"
        }))
        .expect("create subscription account");
        db.create_provider_account(&json!({
            "id": "acc-api-unit",
            "providerKind": "codex",
            "label": "Codex API",
            "authMode": "api_key",
            "vaultSecretRef": "vault:codex_api"
        }))
        .expect("create api key account");
        db.create_provider_account(&json!({
            "id": "acc-api-claude-unit",
            "providerKind": "claude",
            "label": "Claude API",
            "authMode": "api_key",
            "vaultSecretRef": "vault:claude_api"
        }))
        .expect("create claude api key account");
        db.create_provider_account(&json!({
            "id": "acc-local-unit",
            "providerKind": "ollama",
            "label": "Ollama Local",
            "authMode": "local_none"
        }))
        .expect("create local account");

        db.upsert_provider_binding(
            "bind-host-unit",
            &json!({
                "harness": "agy",
                "model": "gemini-4-neon",
                "authMode": "host_cli_login"
            }),
        )
        .expect("host_cli_login binding");
        db.upsert_provider_binding(
            "bind-sub-acc-unit",
            &json!({
                "harness": "claude-code",
                "model": "claude-sonnet-5-5",
                "authMode": "vault_ref",
                "vaultRef": "vault:sub_placeholder",
                "accountId": "acc-sub-unit"
            }),
        )
        .expect("subscription_cli account binding");
        db.upsert_provider_binding(
            "bind-api-unit",
            &json!({
                "harness": "codex",
                "model": "gpt-6.2",
                "authMode": "vault_ref",
                "vaultRef": "vault:codex_api",
                "accountId": "acc-api-unit"
            }),
        )
        .expect("api_key binding");
        db.upsert_provider_binding(
            "bind-vault-only-unit",
            &json!({
                "harness": "codex",
                "model": "gpt-6.2",
                "authMode": "vault_ref",
                "vaultRef": "vault:codex_only"
            }),
        )
        .expect("vault_ref only binding");
        db.upsert_provider_binding(
            "bind-local-unit",
            &json!({
                "harness": "ollama",
                "model": "llama3",
                "authMode": "none",
                "endpoint": "http://127.0.0.1:11434",
                "accountId": "acc-local-unit"
            }),
        )
        .expect("local_none binding");

        for bot_input in [
            json!({
                "botId": "b-host",
                "slug": "b-host",
                "displayName": "b-host",
                "bindingId": "bind-host-unit",
                "agentHarness": "agy",
                "subagentConfig": { "mode": "off" }
            }),
            json!({
                "botId": "b-sub-acc",
                "slug": "b-sub-acc",
                "displayName": "b-sub-acc",
                "bindingId": "bind-sub-acc-unit",
                "agentHarness": "claude",
                "accountId": "acc-sub-unit",
                "subagentConfig": { "mode": "off" }
            }),
            json!({
                "botId": "b-binding-only-no-pref",
                "slug": "b-binding-only-no-pref",
                "displayName": "b-binding-only-no-pref",
                "bindingId": "bind-api-unit",
                "subagentConfig": { "mode": "off" }
            }),
            json!({
                "botId": "b-ollama-fallback",
                "slug": "b-ollama-fallback",
                "displayName": "b-ollama-fallback",
                "bindingId": "bind-local-unit",
                "agentHarness": "ollama",
                "accountId": "acc-local-unit",
                "subagentConfig": { "mode": "off" }
            }),
            json!({
                "botId": "b-auto-subagent-default",
                "slug": "b-auto-subagent-default",
                "displayName": "b-auto-subagent-default",
                "bindingId": "bind-api-unit",
                "agentHarness": "codex",
                "accountId": "acc-api-unit",
                "subagentConfig": {
                    "mode": "auto",
                    "failoverOnLimit": false,
                    "subAgents": []
                }
            }),
            json!({
                "botId": "b-manual-failover-sub",
                "slug": "b-manual-failover-sub",
                "displayName": "b-manual-failover-sub",
                "bindingId": "bind-api-unit",
                "agentHarness": "codex",
                "accountId": "acc-api-unit",
                "subagentConfig": {
                    "mode": "manual",
                    "failoverOnLimit": true,
                    "subAgents": []
                }
            }),
            json!({
                "botId": "b-route-sub",
                "slug": "b-route-sub",
                "displayName": "b-route-sub",
                "bindingId": "bind-api-unit",
                "agentHarness": "codex",
                "accountId": "acc-api-unit",
                "subagentConfig": { "mode": "off" }
            }),
            json!({
                "botId": "b-unbound",
                "slug": "b-unbound",
                "displayName": "b-unbound"
            }),
            json!({
                "botId": "b-api",
                "slug": "b-api",
                "displayName": "b-api",
                "bindingId": "bind-api-unit",
                "agentHarness": "codex",
                "accountId": "acc-api-unit",
                "subagentConfig": { "mode": "off" }
            }),
            json!({
                "botId": "b-api-manual",
                "slug": "b-api-manual",
                "displayName": "b-api-manual",
                "bindingId": "bind-vault-only-unit",
                "agentHarness": "codex",
                "accountId": "acc-api-unit",
                "subagentConfig": {
                    "mode": "manual",
                    "failoverOnLimit": false,
                    "subAgents": [
                        { "harness": "claude", "accountId": "acc-api-claude-unit" }
                    ]
                }
            }),
        ] {
            db.create_bot(&bot_input).expect("create bot");
        }

        db.replace_bot_route_steps(
            "b-route-sub",
            "default",
            &[json!({
                "seq": 1,
                "stepKey": "review",
                "slot": "bot_polish",
                "bindingId": "bind-sub-acc-unit"
            })],
        )
        .expect("add subscription route step");

        for sub_bot in [
            "b-host",
            "b-sub-acc",
            "b-binding-only-no-pref",
            "b-ollama-fallback",
            "b-auto-subagent-default",
            "b-manual-failover-sub",
            "b-route-sub",
            "b-unbound",
        ] {
            assert!(
                db.bot_requires_owner_only_chat(sub_bot)
                    .expect("check requires owner only"),
                "{sub_bot} must require ownerOnlyChat"
            );

            let err = db
                .upsert_bot_channel_binding(
                    sub_bot,
                    "conn-slack-unit",
                    "owner_chat",
                    false,
                    &json!({}),
                )
                .expect_err("subscription bot must reject ownerOnlyChat=false");
            assert!(
                matches!(
                    err,
                    crate::DbError::ForbiddenForBot {
                        code: "subscription_owner_only_required",
                        ..
                    }
                ),
                "unexpected error for {sub_bot}: {err:?}"
            );

            let err = db
                .upsert_bot_channel_binding(
                    sub_bot,
                    "conn-slack-unit",
                    "owner_chat",
                    true,
                    &json!({ "ownerOnlyChat": false }),
                )
                .expect_err("subscription bot must reject allowlist.ownerOnlyChat=false");
            assert!(matches!(
                err,
                crate::DbError::ForbiddenForBot {
                    code: "subscription_owner_only_required",
                    ..
                }
            ));

            let saved = db
                .upsert_bot_channel_binding(
                    sub_bot,
                    "conn-slack-unit",
                    "read_only",
                    true,
                    &json!({}),
                )
                .expect("subscription bot accepts ownerOnlyChat=true");
            assert_eq!(saved["ownerOnlyChat"], true);
            assert_eq!(saved["allowlist"]["ownerOnlyChat"], true);
        }

        for non_sub_bot in ["b-api", "b-api-manual"] {
            assert!(
                !db.bot_requires_owner_only_chat(non_sub_bot)
                    .expect("check non-subscription"),
                "{non_sub_bot} must not require ownerOnlyChat"
            );

            let saved_open = db
                .upsert_bot_channel_binding(
                    non_sub_bot,
                    "conn-slack-unit",
                    "owner_chat",
                    false,
                    &json!({}),
                )
                .expect("non-subscription bot accepts explicit ownerOnlyChat=false");
            assert_eq!(saved_open["ownerOnlyChat"], false);
            assert_eq!(saved_open["allowlist"]["ownerOnlyChat"], false);
        }

        let err = db
            .switch_bot_binding("b-api", "bind-host-unit", 1)
            .expect_err("switching open channel bot to subscription binding must fail");
        assert!(matches!(
            err,
            crate::DbError::ForbiddenForBot {
                code: "subscription_owner_only_required",
                ..
            }
        ));
        assert_eq!(
            db.get_bot("b-api").expect("bot")["bindingId"],
            "bind-api-unit"
        );

        let err = db
            .upsert_provider_binding(
                "bind-vault-only-unit",
                &json!({
                    "harness": "codex",
                    "model": "gpt-6.2",
                    "authMode": "host_cli_login"
                }),
            )
            .expect_err("mutating provider binding to host_cli_login for open bot must fail");
        assert!(matches!(
            err,
            crate::DbError::ForbiddenForBot {
                code: "subscription_owner_only_required",
                ..
            }
        ));
        assert!(
            !db.bot_requires_owner_only_chat("b-api-manual")
                .expect("rolled back")
        );

        let err = db
            .replace_bot_route_steps(
                "b-api",
                "default",
                &[json!({
                    "seq": 1,
                    "stepKey": "draft",
                    "slot": "bot_draft",
                    "bindingId": "bind-host-unit"
                })],
            )
            .expect_err("adding subscription route step to open bot must fail");
        assert!(matches!(
            err,
            crate::DbError::ForbiddenForBot {
                code: "subscription_owner_only_required",
                ..
            }
        ));

        let err = db
            .update_bot(
                "b-api",
                &json!({
                    "subagentConfig": {
                        "mode": "manual",
                        "failoverOnLimit": false,
                        "subAgents": [
                            { "harness": "claude", "accountId": "acc-sub-unit" }
                        ]
                    }
                }),
            )
            .expect_err("adding subscription subagent to open bot must fail");
        assert!(matches!(
            err,
            crate::DbError::ForbiddenForBot {
                code: "subscription_owner_only_required",
                ..
            }
        ));

        let err = db
            .update_bot("b-api", &json!({ "agentHarness": "agy" }))
            .expect_err("switching open bot harness preference to agy host CLI must fail");
        assert!(matches!(
            err,
            crate::DbError::ForbiddenForBot {
                code: "subscription_owner_only_required",
                ..
            }
        ));

        let err = db
            .update_bot("b-api", &json!({ "accountId": null }))
            .expect_err("clearing open bot accountId must fail");
        assert!(matches!(
            err,
            crate::DbError::ForbiddenForBot {
                code: "subscription_owner_only_required",
                ..
            }
        ));

        let err = db
            .update_provider_account("acc-api-unit", &json!({ "enabled": false }))
            .expect_err("disabling api_key account backing open channel bot must fail");
        assert!(matches!(
            err,
            crate::DbError::ForbiddenForBot {
                code: "subscription_owner_only_required",
                ..
            }
        ));
        assert_eq!(
            db.get_provider_account("acc-api-unit").expect("acc")["enabled"],
            true
        );

        let err = db
            .delete_provider_account("acc-api-claude-unit")
            .expect_err("deleting api_key subagent account backing open bot must fail");
        assert!(matches!(
            err,
            crate::DbError::ForbiddenForBot {
                code: "subscription_owner_only_required",
                ..
            }
        ));
        assert!(db.get_provider_account("acc-api-claude-unit").is_ok());

        db.create_bot(&json!({
            "botId": "bot-id-distinct",
            "slug": "bot-slug-distinct",
            "displayName": "Distinct Slug Bot",
            "agentHarness": "codex",
            "accountId": "acc-api-unit",
            "subagentConfig": { "mode": "off" }
        }))
        .expect("create distinct slug bot");
        db.with_conn(|conn| {
            conn.execute_batch("PRAGMA foreign_keys = OFF;")?;
            conn.execute(
                "INSERT INTO bot_channel_bindings \
                 (bot_id, connector_id, mode, owner_only_chat, allowlist_json, created_at, updated_at) \
                 VALUES ('bot-slug-distinct', 'conn-slack-unit', 'owner_chat', 0, '{\"ownerOnlyChat\":false}', 1, 1)",
                [],
            )?;
            conn.execute_batch("PRAGMA foreign_keys = ON;")?;
            Ok(())
        })
        .expect("seed legacy slug-keyed open binding");
        let err = db
            .update_bot("bot-id-distinct", &json!({ "accountId": null }))
            .expect_err("legacy slug-keyed open binding must block downgrade");
        assert!(matches!(
            err,
            crate::DbError::ForbiddenForBot {
                code: "subscription_owner_only_required",
                ..
            }
        ));
        db.with_conn(|conn| {
            conn.execute(
                "DELETE FROM bot_channel_bindings WHERE bot_id = 'bot-slug-distinct'",
                [],
            )?;
            Ok(())
        })
        .expect("cleanup legacy slug binding");

        let err = db
            .patch_settings_json(&dir, &json!({ "providers": { "disabled": ["codex"] } }))
            .expect_err("disabling primary provider of open channel bot must fail");
        assert!(matches!(
            err,
            crate::DbError::ForbiddenForBot {
                code: "subscription_owner_only_required",
                ..
            }
        ));
        let err = db
            .toggle_provider_disabled_for_actor(&dir, "codex", false, false)
            .expect_err("toggling off primary provider of open channel bot must fail");
        assert!(matches!(
            err,
            crate::DbError::ForbiddenForBot {
                code: "subscription_owner_only_required",
                ..
            }
        ));
        db.patch_settings_json(&dir, &json!({ "providers": { "disabled": ["agy"] } }))
            .expect("disabling unrelated provider must succeed");
        db.patch_settings_json(&dir, &json!({ "providers": { "disabled": [] } }))
            .expect("clear disabled providers");

        db.upsert_bot_channel_binding("b-api", "conn-slack-unit", "owner_chat", true, &json!({}))
            .expect("tighten channel binding to ownerOnlyChat=true");
        db.upsert_bot_channel_binding(
            "b-api-manual",
            "conn-slack-unit",
            "owner_chat",
            true,
            &json!({}),
        )
        .expect("tighten manual bot binding");
        db.patch_settings_json(&dir, &json!({ "providers": { "disabled": ["codex"] } }))
            .expect("disabling codex succeeds once open bindings are tightened");
        assert!(
            db.bot_requires_owner_only_chat("b-api")
                .expect("disabled primary harness falls back and requires owner-only")
        );
        db.patch_settings_json(&dir, &json!({ "providers": { "disabled": [] } }))
            .expect("re-enable codex provider");
        db.switch_bot_binding("b-api", "bind-host-unit", 1)
            .expect("switch succeeds once all channel bindings are ownerOnlyChat=true");
        assert!(
            db.bot_requires_owner_only_chat("b-api")
                .expect("now requires owner only")
        );

        db.update_provider_account("acc-sub-unit", &json!({ "enabled": false }))
            .expect("disable subscription account");
        db.update_bot(
            "b-auto-subagent-default",
            &json!({ "subagentConfig": { "mode": "auto" } }),
        )
        .expect("auto mode allowed when no enabled subscription accounts exist");
        db.upsert_bot_channel_binding(
            "b-auto-subagent-default",
            "conn-slack-unit",
            "owner_chat",
            false,
            &json!({}),
        )
        .expect("open channel binding allowed while no active subscription account exists");
        let err = db
            .create_provider_account(&json!({
                "id": "acc-sub-new",
                "providerKind": "codex",
                "label": "New Sub",
                "authMode": "subscription_cli"
            }))
            .expect_err(
                "creating enabled subscription account must fail while open auto bot exists",
            );
        assert!(matches!(
            err,
            crate::DbError::ForbiddenForBot {
                code: "subscription_owner_only_required",
                ..
            }
        ));
        assert!(db.get_provider_account("acc-sub-new").is_err());

        drop(db);
        fs::remove_dir_all(dir).expect("cleanup temp dir");
    }

    #[test]
    fn startup_backfill_and_scoped_account_guards_do_not_block_unrelated_mutations() {
        let dir = std::env::temp_dir().join(format!(
            "af-desk-db-backfill-{}-{}",
            std::process::id(),
            crate::write::now_millis()
        ));
        fs::create_dir_all(&dir).expect("create temp dir");
        let db_path = dir.join("test.sqlite");
        let migrations = crate::test_support::migrations_dir();

        {
            let db = DeskDb::open(&db_path, Some(&migrations)).expect("open initial db");
            db.upsert_connector(&json!({
                "id": "conn-backfill",
                "kind": "slack",
                "label": "Slack Backfill"
            }))
            .expect("create connector");
            db.create_provider_account(&json!({
                "id": "acc-api-keep",
                "providerKind": "codex",
                "label": "Keep API",
                "authMode": "api_key",
                "vaultSecretRef": "vault:keep_api"
            }))
            .expect("create api key account");
            db.create_provider_account(&json!({
                "id": "acc-sub-existing",
                "providerKind": "claude",
                "label": "Existing Sub",
                "authMode": "subscription_cli"
            }))
            .expect("create sub account");

            db.create_bot(&json!({
                "botId": "bot-legacy-sub",
                "slug": "bot-legacy-sub",
                "displayName": "Legacy Sub"
            }))
            .expect("create legacy sub bot");
            db.create_bot(&json!({
                "botId": "bot-legacy-slug-id",
                "slug": "bot-legacy-slug-name",
                "displayName": "Legacy Slug Sub"
            }))
            .expect("create legacy slug sub bot");
            db.create_bot(&json!({
                "botId": "bot-verified-api",
                "slug": "bot-verified-api",
                "displayName": "Verified API",
                "agentHarness": "codex",
                "accountId": "acc-api-keep",
                "subagentConfig": { "mode": "off" }
            }))
            .expect("create verified api bot");
            db.upsert_bot_channel_binding(
                "bot-verified-api",
                "conn-backfill",
                "owner_chat",
                false,
                &json!({}),
            )
            .expect("verified api bot open binding");

            db.with_conn(|conn| {
                conn.execute(
                    "INSERT INTO bot_channel_bindings \
                     (bot_id, connector_id, mode, owner_only_chat, allowlist_json, created_at, updated_at) \
                     VALUES ('bot-legacy-sub', 'conn-backfill', 'read_only', 0, '{\"allowlistedChannels\":[\"C1\"]}', 1, 1)",
                    [],
                )?;
                conn.execute(
                    "INSERT INTO bot_channel_bindings \
                     (bot_id, connector_id, mode, owner_only_chat, allowlist_json, created_at, updated_at) \
                     VALUES ('bot-legacy-slug-id', 'conn-backfill', 'owner_chat', 1, '{}', 1, 1)",
                    [],
                )?;
                Ok(())
            })
            .expect("seed legacy open rows");
        }

        let reopened = DeskDb::open(&db_path, Some(&migrations)).expect("reopen with backfill");
        let sub_bindings = reopened
            .list_bot_channel_bindings("bot-legacy-sub")
            .expect("list legacy sub bindings");
        assert_eq!(sub_bindings[0]["ownerOnlyChat"], true);
        assert_eq!(sub_bindings[0]["allowlist"]["ownerOnlyChat"], true);
        assert_eq!(
            sub_bindings[0]["allowlist"]["allowlistedChannels"],
            json!(["C1"])
        );

        let normalized_bindings = reopened
            .list_bot_channel_bindings("bot-legacy-slug-id")
            .expect("list normalized legacy bindings");
        assert_eq!(normalized_bindings[0]["ownerOnlyChat"], true);
        assert_eq!(normalized_bindings[0]["allowlist"]["ownerOnlyChat"], true);

        let api_bindings = reopened
            .list_bot_channel_bindings("bot-verified-api")
            .expect("list verified api bindings");
        assert_eq!(api_bindings[0]["ownerOnlyChat"], false);
        assert_eq!(api_bindings[0]["allowlist"]["ownerOnlyChat"], false);

        reopened
            .with_conn(|conn| {
                conn.execute_batch("PRAGMA foreign_keys = OFF;")?;
                conn.execute(
                    "INSERT INTO bot_channel_bindings \
                     (bot_id, connector_id, mode, owner_only_chat, allowlist_json, created_at, updated_at) \
                     VALUES ('bot-legacy-slug-name', 'conn-backfill', 'owner_chat', 0, '{\"ownerOnlyChat\":false}', 1, 1)",
                    [],
                )?;
                super::backfill_subscription_bot_channel_bindings_on_conn(conn, Some(&dir))?;
                let (owner_col, allow_raw): (i64, String) = conn.query_row(
                    "SELECT owner_only_chat, allowlist_json FROM bot_channel_bindings \
                     WHERE bot_id = 'bot-legacy-slug-name' AND connector_id = 'conn-backfill'",
                    [],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )?;
                assert_eq!(owner_col, 1);
                let parsed: serde_json::Value =
                    serde_json::from_str(&allow_raw).expect("parse allowlist");
                assert_eq!(parsed["ownerOnlyChat"], true);
                conn.execute(
                    "DELETE FROM bot_channel_bindings WHERE bot_id = 'bot-legacy-slug-name'",
                    [],
                )?;
                conn.execute_batch("PRAGMA foreign_keys = ON;")?;
                Ok(())
            })
            .expect("slug-keyed row backfill");

        reopened
            .create_bot(&json!({
                "botId": "bot-archived-open",
                "slug": "bot-archived-open",
                "displayName": "Archived Open"
            }))
            .expect("create archived candidate");
        reopened
            .archive_bot("bot-archived-open")
            .expect("archive bot");
        reopened
            .with_conn(|conn| {
                conn.execute(
                    "INSERT INTO bot_channel_bindings \
                     (bot_id, connector_id, mode, owner_only_chat, allowlist_json, created_at, updated_at) \
                     VALUES ('bot-archived-open', 'conn-backfill', 'owner_chat', 0, '{\"ownerOnlyChat\":false}', 1, 1)",
                    [],
                )?;
                Ok(())
            })
            .expect("seed archived open binding");

        let renamed = reopened
            .update_provider_account("acc-api-keep", &json!({ "label": "Renamed API" }))
            .expect("renaming account must not be blocked");
        assert_eq!(renamed["label"], "Renamed API");

        let renamed_sub = reopened
            .update_provider_account("acc-sub-existing", &json!({ "label": "Renamed Sub" }))
            .expect("renaming subscription account must not be blocked");
        assert_eq!(renamed_sub["label"], "Renamed Sub");

        let extra_api = reopened
            .create_provider_account(&json!({
                "id": "acc-api-extra",
                "providerKind": "claude",
                "label": "Extra API",
                "authMode": "api_key",
                "vaultSecretRef": "vault:extra_api"
            }))
            .expect("creating new api_key account must not be blocked");
        assert_eq!(extra_api["id"], "acc-api-extra");

        reopened
            .delete_provider_account("acc-api-extra")
            .expect("deleting unreferenced api_key account must not be blocked");

        let err = reopened
            .update_bot("bot-archived-open", &json!({ "state": "active" }))
            .expect_err("un-archiving subscription bot with open channel binding must fail");
        assert!(matches!(
            err,
            crate::DbError::ForbiddenForBot {
                code: "subscription_owner_only_required",
                ..
            }
        ));

        drop(reopened);
        fs::remove_dir_all(dir).expect("cleanup temp dir");
    }

    #[test]
    fn bot_write_mode_defaults_read_only_persists_workspace_write_and_rejects_invalid() {
        let (dir, db) = open_temp_db();
        let created = db
            .create_bot(&json!({
                "displayName": "Writer Bot",
                "role": "coder"
            }))
            .expect("create default bot");
        let bot_id = created["botId"].as_str().expect("botId");
        assert_eq!(created["writeMode"], "read_only");

        let updated = db
            .update_bot(bot_id, &json!({ "writeMode": "workspace_write" }))
            .expect("patch writeMode");
        assert_eq!(updated["writeMode"], "workspace_write");

        let detail = db.get_bot_detail_payload(bot_id).expect("detail");
        assert_eq!(detail["writeMode"], "workspace_write");

        let err = db
            .update_bot(bot_id, &json!({ "writeMode": "full_bypass" }))
            .expect_err("invalid writeMode must be rejected");
        assert!(matches!(
            err,
            crate::DbError::InvalidInput {
                code: "invalid_bot_write_mode",
                ..
            }
        ));

        let imported_bot = db
            .create_bot(&json!({
                "displayName": "Imported Bot",
                "role": "coder",
                "origin": "imported",
                "writeMode": "workspace_write"
            }))
            .expect("create imported bot");
        assert_eq!(imported_bot["writeMode"], "read_only");

        let first_party_preset_bot = db
            .create_bot(&json!({
                "displayName": "MVP App Builder",
                "role": "coder",
                "originTemplateId": "mvp-app-builder"
            }))
            .expect("create first-party preset bot");
        assert_eq!(first_party_preset_bot["writeMode"], "read_only");
        let first_party_id = first_party_preset_bot["botId"]
            .as_str()
            .expect("first-party id");
        let first_party_patched = db
            .update_bot(first_party_id, &json!({ "writeMode": "workspace_write" }))
            .expect("owner must be able to toggle first-party preset to workspace_write");
        assert_eq!(first_party_patched["writeMode"], "workspace_write");

        let trusted_tpl_bot = db
            .create_bot(&json!({
                "displayName": "UI Preset Bot",
                "role": "ui-designer",
                "originTemplateId": "ui-design",
                "writeMode": "workspace_write"
            }))
            .expect("create trusted preset bot");
        assert_eq!(trusted_tpl_bot["writeMode"], "workspace_write");

        let coding_lead_bot = db
            .create_bot(&json!({
                "displayName": "Coding Lead Bot",
                "role": "coder",
                "originTemplateId": "coding-lead",
                "writeMode": "workspace_write"
            }))
            .expect("create coding-lead preset bot");
        assert_eq!(coding_lead_bot["writeMode"], "workspace_write");

        for (label, payload) in [
            (
                "imported",
                json!({
                    "displayName": "Imported Flag Bot",
                    "role": "coder",
                    "imported": true,
                    "writeMode": "workspace_write"
                }),
            ),
            (
                "externalTemplate",
                json!({
                    "displayName": "External Template Bot",
                    "role": "coder",
                    "externalTemplate": true,
                    "writeMode": "workspace_write"
                }),
            ),
            (
                "lockSafeTier",
                json!({
                    "displayName": "Safe Tier Locked Bot",
                    "role": "coder",
                    "lockSafeTier": true,
                    "writeMode": "workspace_write"
                }),
            ),
        ] {
            let locked_bot = db.create_bot(&payload).expect(label);
            assert_eq!(
                locked_bot["writeMode"], "read_only",
                "{label} must default read_only"
            );
            let locked_id = locked_bot["botId"].as_str().expect("locked id");
            let locked_patch_err = db
                .update_bot(locked_id, &json!({ "writeMode": "workspace_write" }))
                .expect_err("locked bot must not elevate to workspace_write via PATCH");
            assert!(
                matches!(
                    locked_patch_err,
                    crate::DbError::Forbidden {
                        code: "bot_write_mode_locked",
                        ..
                    }
                ),
                "{label} PATCH must return bot_write_mode_locked"
            );
        }

        let imported_id = imported_bot["botId"].as_str().expect("imported id");
        let locked_patch_err = db
            .update_bot(imported_id, &json!({ "writeMode": "workspace_write" }))
            .expect_err("imported origin bot must not elevate to workspace_write via PATCH");
        assert!(matches!(
            locked_patch_err,
            crate::DbError::Forbidden {
                code: "bot_write_mode_locked",
                ..
            }
        ));

        drop(db);
        fs::remove_dir_all(dir).expect("cleanup temp dir");
    }

    #[test]
    fn retract_pending_bot_chat_turn_removes_pending_pair_and_preserves_non_pending_rows() {
        let dir = std::env::temp_dir().join(format!("retract-pending-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir).expect("temp dir");
        let migrations = crate::test_support::migrations_dir();
        let db = DeskDb::open(&dir.join("test.sqlite"), Some(&migrations)).expect("open db");

        let bot = db
            .create_bot(&json!({
                "displayName": "Retract Test Bot",
                "role": "assistant"
            }))
            .expect("create bot");
        let bot_id = bot["botId"].as_str().expect("botId").to_string();

        let pending_turn = db
            .upsert_bot_chat_turn_with_initial_content(
                &bot_id,
                &json!({ "conversationId": "conv-retract", "content": "pending prompt" }),
                Some("생각 중…"),
            )
            .expect("upsert pending turn");
        let user_seq = pending_turn["userMessage"]["seq"]
            .as_i64()
            .expect("user seq");
        let assistant_id = pending_turn["assistantMessage"]["messageId"]
            .as_str()
            .expect("assistant id")
            .to_string();

        let events_before = db.list_events_after(0, 500).expect("events before");
        assert!(
            db.retract_pending_bot_chat_turn("conv-retract", user_seq, &assistant_id)
                .expect("retract pending turn")
        );
        assert!(
            db.list_bot_chat_messages(&bot_id, Some("conv-retract"))
                .expect("list messages")
                .is_empty()
        );
        let events_after_retract = db.list_events_after(0, 500).expect("events after retract");
        assert_eq!(events_after_retract.len(), events_before.len() + 1);
        let retract_ev = events_after_retract.last().expect("retract event");
        assert_eq!(retract_ev.event_type, "bot.chat.message");
        assert_eq!(
            retract_ev.payload,
            json!({
                "botId": bot_id,
                "conversationId": "conv-retract",
                "messageId": assistant_id,
                "phase": "pending",
                "isFinal": true,
                "toolEvents": []
            })
        );
        assert!(
            !db.retract_pending_bot_chat_turn("conv-retract", user_seq, &assistant_id)
                .expect("retract second time is no-op")
        );
        assert_eq!(
            db.list_events_after(0, 500)
                .expect("events after noop")
                .len(),
            events_after_retract.len()
        );

        for phase in [
            BotMessagePhase::Pass1,
            BotMessagePhase::Pass2,
            BotMessagePhase::Done,
            BotMessagePhase::Failed,
        ] {
            let conv_id = format!("conv-{}", phase.as_str());
            let turn = db
                .upsert_bot_chat_turn_with_initial_content(
                    &bot_id,
                    &json!({ "conversationId": conv_id, "content": "keep me" }),
                    Some("working"),
                )
                .expect("upsert turn");
            let u_seq = turn["userMessage"]["seq"].as_i64().expect("user seq");
            let a_id = turn["assistantMessage"]["messageId"]
                .as_str()
                .expect("assistant id")
                .to_string();
            db.update_bot_chat_message_content_with_phase(&a_id, "committed content", phase)
                .expect("advance phase");

            let events_before_non_pending = db.list_events_after(0, 500).expect("events before");
            assert!(
                !db.retract_pending_bot_chat_turn(&conv_id, u_seq, &a_id)
                    .expect("non-pending retract must return false"),
                "phase {} must not be retracted",
                phase.as_str()
            );
            assert_eq!(
                db.list_events_after(0, 500)
                    .expect("events after non-pending")
                    .len(),
                events_before_non_pending.len(),
                "non-pending retract must emit zero events"
            );
            let msgs = db
                .list_bot_chat_messages(&bot_id, Some(&conv_id))
                .expect("list messages");
            assert_eq!(msgs.len(), 2, "phase {} must preserve pair", phase.as_str());
            assert_eq!(msgs[1]["phase"], phase.as_str());
            assert_eq!(msgs[1]["content"], "committed content");
        }

        drop(db);
        fs::remove_dir_all(dir).expect("cleanup temp dir");
    }

    fn routine_failure_bot(db: &DeskDb, name: &str, provider: &str) -> String {
        let bot = db
            .create_bot(&json!({
                "displayName": name,
                "role": "ops",
                "agentHarness": provider
            }))
            .expect("create bot");
        bot["botId"].as_str().expect("botId").to_string()
    }

    fn routine_failure_routine(db: &DeskDb, bot_id: &str, slug: &str, title: &str) -> String {
        db.create_bot_routine(
            bot_id,
            &json!({
                "routineId": slug,
                "title": title,
                "scheduleMode": "daily",
                "timeOfDay": "09:00",
                "paused": false
            }),
        )
        .expect("create routine");
        format!("{bot_id}:{slug}")
    }

    fn start_routine_run(db: &DeskDb, bot_id: &str, routine_id: &str) -> String {
        let run = db
            .create_bot_run(
                bot_id,
                &json!({ "domain": "custom", "routineId": routine_id }),
                crate::write_usage::UsageInitiatorKind::Unknown,
            )
            .expect("create run");
        assert_eq!(run["state"], "RUNNING");
        run["runId"].as_str().expect("runId").to_string()
    }

    fn end_routine_run(db: &DeskDb, bot_id: &str, routine_id: &str, state: &str) {
        let run_id = start_routine_run(db, bot_id, routine_id);
        db.finish_bot_run(&run_id, state, (state == "FAILED").then_some("boom"))
            .expect("finish run");
    }

    fn routine_failure_notices(db: &DeskDb) -> Vec<crate::models::InboxItemRecord> {
        db.list_inbox(None, None, 50)
            .expect("list inbox")
            .into_iter()
            .filter(|item| item.kind == "run_failed")
            .collect()
    }

    #[test]
    fn routine_failure_notice_comes_once_at_the_third_failure_in_a_row() {
        for provider in crate::settings::KNOWN_PROVIDER_IDS
            .iter()
            .copied()
            .chain(["local-llm"])
        {
            let (dir, db) = open_temp_db();
            let bot_id = routine_failure_bot(&db, "점검 봇", provider);
            let routine_id = routine_failure_routine(&db, &bot_id, "watch", "아침 점검");
            let fail = || end_routine_run(&db, &bot_id, &routine_id, "FAILED");

            fail();
            fail();
            assert!(routine_failure_notices(&db).is_empty(), "{provider}");
            let seq = db.head_seq().expect("seq");

            fail();
            let notices = routine_failure_notices(&db);
            assert_eq!(notices.len(), 1, "{provider}");
            let notice = &notices[0];
            assert_eq!(notice.status, "open");
            assert_eq!(notice.notify, "failure");
            assert_eq!(notice.attempts, 3);
            assert_eq!(notice.title, "반복 작업이 3번 연달아 실패했어요: 아침 점검");
            let body = notice.body.as_deref().unwrap_or_default();
            assert!(body.contains("점검 봇") && body.contains("boom"), "{body}");

            fail();
            db.mutate_inbox_items(std::slice::from_ref(&notice.id), "dismissed", None)
                .expect("dismiss notice");
            fail();
            let after = routine_failure_notices(&db);
            assert_eq!(after.len(), 1, "{provider}");
            assert_ne!(after[0].status, "open", "{provider}");
            let created: Vec<_> = db
                .list_events_after(seq, 500)
                .expect("events")
                .into_iter()
                .filter(|event| event.event_type == "inbox.created")
                .collect();
            assert_eq!(created.len(), 1, "{provider}");
            assert_eq!(created[0].payload["item"]["id"], json!(notice.id));

            drop(db);
            fs::remove_dir_all(dir).expect("cleanup temp dir");
        }
    }

    #[test]
    fn routine_failure_notice_counts_again_from_zero_after_a_success() {
        let (dir, db) = open_temp_db();
        let bot_id = routine_failure_bot(&db, "점검 봇", "local-llm");
        let routine_id = routine_failure_routine(&db, &bot_id, "watch", "아침 점검");
        let end = |states: &[&str]| {
            for state in states {
                end_routine_run(&db, &bot_id, &routine_id, state);
            }
            routine_failure_notices(&db).len()
        };

        assert_eq!(end(&["FAILED", "FAILED", "DONE", "FAILED", "FAILED"]), 0);
        assert_eq!(end(&["FAILED"]), 1);
        assert_eq!(end(&["DONE", "FAILED", "FAILED"]), 1);
        assert_eq!(end(&["FAILED"]), 2);
        assert_eq!(end(&["FAILED", "FAILED"]), 2);

        drop(db);
        fs::remove_dir_all(dir).expect("cleanup temp dir");
    }

    #[test]
    fn routine_failure_notice_ignores_cancelled_runs() {
        let (dir, db) = open_temp_db();
        let bot_id = routine_failure_bot(&db, "점검 봇", "local-llm");
        let routine_id = routine_failure_routine(&db, &bot_id, "watch", "아침 점검");
        for state in ["FAILED", "CANCELLED", "FAILED", "CANCELLED", "CANCELLED"] {
            end_routine_run(&db, &bot_id, &routine_id, state);
        }
        assert!(routine_failure_notices(&db).is_empty());
        end_routine_run(&db, &bot_id, &routine_id, "FAILED");
        assert_eq!(routine_failure_notices(&db).len(), 1);

        drop(db);
        fs::remove_dir_all(dir).expect("cleanup temp dir");
    }

    #[test]
    fn routine_failure_notice_never_mixes_routines_or_bots() {
        let (dir, db) = open_temp_db();
        let first = routine_failure_bot(&db, "첫째 봇", "local-llm");
        let second = routine_failure_bot(&db, "둘째 봇", "local-llm");
        let watch = routine_failure_routine(&db, &first, "watch", "아침 점검");
        let report = routine_failure_routine(&db, &first, "report", "저녁 보고");
        let other = routine_failure_routine(&db, &second, "watch", "다른 봇 점검");

        for _ in 0..2 {
            end_routine_run(&db, &first, &watch, "FAILED");
            end_routine_run(&db, &first, &report, "FAILED");
            end_routine_run(&db, &second, &other, "FAILED");
        }
        assert!(routine_failure_notices(&db).is_empty());

        end_routine_run(&db, &first, &report, "DONE");
        end_routine_run(&db, &second, &other, "DONE");
        end_routine_run(&db, &first, &watch, "FAILED");
        let notices = routine_failure_notices(&db);
        assert_eq!(notices.len(), 1);
        assert!(
            notices[0].title.ends_with("아침 점검"),
            "{}",
            notices[0].title
        );

        drop(db);
        fs::remove_dir_all(dir).expect("cleanup temp dir");
    }

    #[test]
    fn routine_failure_notice_keeps_the_count_after_a_restart() {
        let (dir, db) = open_temp_db();
        let bot_id = routine_failure_bot(&db, "점검 봇", "local-llm");
        let routine_id = routine_failure_routine(&db, &bot_id, "watch", "아침 점검");
        end_routine_run(&db, &bot_id, &routine_id, "FAILED");
        end_routine_run(&db, &bot_id, &routine_id, "FAILED");
        start_routine_run(&db, &bot_id, &routine_id);
        drop(db);

        let reopen = || {
            DeskDb::open(
                &dir.join("desk.sqlite"),
                Some(&crate::test_support::migrations_dir()),
            )
            .expect("reopen db")
        };
        let db = reopen();
        assert!(routine_failure_notices(&db).is_empty());
        assert_eq!(
            db.reconcile_orphaned_bot_routine_runs_on_boot()
                .expect("reconcile"),
            1
        );
        assert_eq!(routine_failure_notices(&db).len(), 1);
        drop(db);

        let db = reopen();
        end_routine_run(&db, &bot_id, &routine_id, "FAILED");
        assert_eq!(routine_failure_notices(&db).len(), 1);

        drop(db);
        fs::remove_dir_all(dir).expect("cleanup temp dir");
    }

    #[test]
    fn routine_failure_notice_is_skipped_for_a_deleted_routine_and_a_plain_run() {
        let (dir, db) = open_temp_db();
        let bot_id = routine_failure_bot(&db, "점검 봇", "local-llm");
        let routine_id = routine_failure_routine(&db, &bot_id, "watch", "아침 점검");
        end_routine_run(&db, &bot_id, &routine_id, "FAILED");
        end_routine_run(&db, &bot_id, &routine_id, "FAILED");
        let last = start_routine_run(&db, &bot_id, &routine_id);
        db.delete_bot_routine(&bot_id, &routine_id)
            .expect("delete routine");
        let finished = db
            .finish_bot_run(&last, "FAILED", Some("boom"))
            .expect("finish after delete");
        assert_eq!(finished["state"], "FAILED");

        for _ in 0..3 {
            let run = db
                .create_bot_run(
                    &bot_id,
                    &json!({ "domain": "custom" }),
                    crate::write_usage::UsageInitiatorKind::Unknown,
                )
                .expect("plain run");
            db.finish_bot_run(
                run["runId"].as_str().expect("runId"),
                "FAILED",
                Some("boom"),
            )
            .expect("finish plain run");
        }
        assert!(routine_failure_notices(&db).is_empty());

        drop(db);
        fs::remove_dir_all(dir).expect("cleanup temp dir");
    }

    #[test]
    fn routine_policies_overlap_workflow_and_first_chat_persist_and_enforce() {
        let (dir, db) = open_temp_db();
        let bot = db
            .create_bot(&json!({
                "displayName": "Routine Policy DB Bot",
                "role": "ops",
                "agentHarness": "codex"
            }))
            .expect("create bot");
        let bot_id = bot["botId"].as_str().expect("botId").to_string();

        db.create_bot_routine(
            &bot_id,
            &json!({
                "routineId": "rt-queue",
                "title": "Queue Routine",
                "scheduleMode": "daily",
                "timeOfDay": "09:00",
                "overlapPolicy": "queue",
                "workflowId": "  wf-daily-digest  ",
                "paused": false
            }),
        )
        .expect("create queue routine");
        db.create_bot_routine(
            &bot_id,
            &json!({
                "routineId": "rt-allow",
                "title": "Allow Routine",
                "scheduleMode": "daily",
                "timeOfDay": "09:00",
                "overlapPolicy": "run_anyway",
                "paused": false
            }),
        )
        .expect("create allow routine");
        db.create_bot_routine(
            &bot_id,
            &json!({
                "routineId": "rt-first-chat",
                "title": "First Chat Routine",
                "scheduleMode": "first_chat",
                "paused": false
            }),
        )
        .expect("create first_chat routine");

        let routines = db.list_bot_routines(&bot_id).expect("list routines");
        let q_rt = routines
            .iter()
            .find(|r| r["routineId"].as_str() == Some(&format!("{bot_id}:rt-queue")))
            .expect("queue routine");
        assert_eq!(q_rt["workflowId"], "wf-daily-digest");

        let q1 = db
            .create_bot_run(
                &bot_id,
                &json!({ "domain": "custom", "routineId": format!("{bot_id}:rt-queue"), "prompt": "p1" }),
                crate::write_usage::UsageInitiatorKind::Unknown,
            )
            .expect("create q1");
        assert_eq!(q1["state"], "RUNNING");
        assert_eq!(q1["workflowId"], "wf-daily-digest");
        let wf_run1 = q1["workflowRunId"].as_str().expect("wf_run1").to_string();

        let q2 = db
            .create_bot_run(
                &bot_id,
                &json!({ "domain": "custom", "routineId": format!("{bot_id}:rt-queue"), "prompt": "p2" }),
                crate::write_usage::UsageInitiatorKind::Unknown,
            )
            .expect("create q2");
        assert_eq!(q2["state"], "QUEUED");
        let q2_id = q2["runId"].as_str().expect("q2_id").to_string();
        let wf_run2 = q2["workflowRunId"].as_str().expect("wf_run2").to_string();

        assert!(
            !db.try_promote_queued_bot_run(&bot_id, &format!("{bot_id}:rt-queue"), &q2_id)
                .expect("cannot promote while q1 active")
        );

        db.finish_bot_run(q1["runId"].as_str().expect("q1_id"), "DONE", None)
            .expect("finish q1");
        let wf_runs = db.list_workflow_runs(Some(&bot_id)).expect("wf runs");
        assert_eq!(
            wf_runs
                .iter()
                .find(|w| w["workflowRunId"] == wf_run1)
                .map(|w| w["status"].as_str()),
            Some(Some("SUCCEEDED"))
        );
        assert_eq!(
            wf_runs
                .iter()
                .find(|w| w["workflowRunId"] == wf_run2)
                .map(|w| w["status"].as_str()),
            Some(Some("PENDING"))
        );

        assert!(
            db.try_promote_queued_bot_run(&bot_id, &format!("{bot_id}:rt-queue"), &q2_id)
                .expect("promote q2 after q1 DONE")
        );
        assert_eq!(
            db.get_bot_run_state(&q2_id).expect("q2 state").as_deref(),
            Some("RUNNING")
        );
        let wf_runs_after = db.list_workflow_runs(Some(&bot_id)).expect("wf runs after");
        assert_eq!(
            wf_runs_after
                .iter()
                .find(|w| w["workflowRunId"] == wf_run2)
                .map(|w| w["status"].as_str()),
            Some(Some("RUNNING"))
        );
        db.finish_bot_run(&q2_id, "FAILED", Some("err"))
            .expect("fail q2");
        let wf_runs_final = db.list_workflow_runs(Some(&bot_id)).expect("wf runs final");
        assert_eq!(
            wf_runs_final
                .iter()
                .find(|w| w["workflowRunId"] == wf_run2)
                .map(|w| w["status"].as_str()),
            Some(Some("FAILED"))
        );

        let a1 = db
            .create_bot_run(
                &bot_id,
                &json!({ "domain": "custom", "routineId": format!("{bot_id}:rt-allow") }),
                crate::write_usage::UsageInitiatorKind::Unknown,
            )
            .expect("allow run 1");
        let a2 = db
            .create_bot_run(
                &bot_id,
                &json!({ "domain": "custom", "routineId": format!("{bot_id}:rt-allow") }),
                crate::write_usage::UsageInitiatorKind::Unknown,
            )
            .expect("allow run 2 concurrent");
        assert_eq!(a1["state"], "RUNNING");
        assert_eq!(a2["state"], "RUNNING");

        let fc_rid = format!("{bot_id}:rt-first-chat");
        assert!(
            !db.has_pending_first_chat_trigger(&bot_id, &fc_rid)
                .expect("not pending before chat")
        );
        db.upsert_bot_chat_turn_with_initial_content(
            &bot_id,
            &json!({
                "conversationId": "conv-rt-ignore",
                "content": "routine ping",
                "clientMessageId": "routine:other:1"
            }),
            Some("working"),
        )
        .expect("routine turn");
        assert!(
            !db.has_pending_first_chat_trigger(&bot_id, &fc_rid)
                .expect("routine-origin chat must not trigger first_chat")
        );
        db.upsert_bot_chat_turn_with_initial_content(
            &bot_id,
            &json!({ "conversationId": "conv-user", "content": "hello bot" }),
            Some("working"),
        )
        .expect("user chat");
        assert!(
            db.has_pending_first_chat_trigger(&bot_id, &fc_rid)
                .expect("user chat arms first_chat")
        );
        let fc_run = db
            .create_bot_run(
                &bot_id,
                &json!({
                    "domain": "custom",
                    "routineId": fc_rid,
                    "triggerSource": "first_chat"
                }),
                crate::write_usage::UsageInitiatorKind::Unknown,
            )
            .expect("trigger first_chat run");
        assert!(
            !db.has_pending_first_chat_trigger(&bot_id, &fc_rid)
                .expect("first_chat must not fire twice")
        );
        db.finish_bot_run(fc_run["runId"].as_str().expect("fc runId"), "DONE", None)
            .expect("finish first_chat run");
        let dup_fc = db.create_bot_run(
            &bot_id,
            &json!({
                "domain": "custom",
                "routineId": fc_rid,
                "triggerSource": "first_chat"
            }),
            crate::write_usage::UsageInitiatorKind::Unknown,
        );
        assert!(matches!(
            dup_fc,
            Err(crate::DbError::Conflict {
                code: "first_chat_already_triggered",
                ..
            })
        ));

        db.patch_bot_routine(
            &bot_id,
            "rt-queue",
            &json!({ "workflowId": null, "quietHours": null }),
        )
        .expect("clear workflowId and quietHours");
        let patched = db.list_bot_routines(&bot_id).expect("list after patch");
        let q_patched = patched
            .iter()
            .find(|r| r["routineId"].as_str() == Some(&format!("{bot_id}:rt-queue")))
            .expect("patched queue routine");
        assert!(q_patched.get("workflowId").is_none());

        drop(db);
        fs::remove_dir_all(dir).expect("cleanup temp dir");
    }

    #[test]
    fn g13_g40_g42_g68_create_and_update_bot_persists_all_fields_and_enforces_exec_host() {
        let (dir, db) = open_temp_db();

        db.create_provider_account(&json!({
            "id": "acc-claude-g42",
            "providerKind": "claude",
            "label": "Claude G42",
            "authMode": "subscription_cli"
        }))
        .expect("create claude account");

        let missing_acct_err = db
            .create_bot(&json!({
                "slug": "bad-acct-bot",
                "displayName": "Bad Acct",
                "accountId": "missing-acct"
            }))
            .expect_err("missing account must fail");
        assert!(matches!(
            missing_acct_err,
            crate::DbError::NotFound {
                code: "provider_account_not_found",
                ..
            }
        ));

        let mismatch_err = db
            .create_bot(&json!({
                "slug": "mismatch-acct-bot",
                "displayName": "Mismatch",
                "agentHarness": "codex",
                "accountId": "acc-claude-g42"
            }))
            .expect_err("mismatched harness and account must fail");
        assert!(matches!(
            mismatch_err,
            crate::DbError::InvalidInput {
                code: "account_provider_mismatch",
                ..
            }
        ));

        let missing_host_err = db
            .create_bot(&json!({
                "slug": "missing-host-bot",
                "displayName": "Missing Host",
                "execHostId": "unregistered-host"
            }))
            .expect_err("unregistered execHostId must fail");
        assert!(matches!(
            missing_host_err,
            crate::DbError::InvalidInput {
                code: "host_unavailable",
                ..
            }
        ));

        let created = db
            .create_bot(&json!({
                "slug": "g-all-bot",
                "displayName": "All Fields Bot",
                "approvalMode": "auto_review",
                "avatarSeed": "preset:2",
                "execHostId": "local",
                "accountId": "acc-claude-g42"
            }))
            .expect("create bot with all fields");
        let bot_id = created["botId"].as_str().expect("botId").to_string();
        assert_eq!(created["autonomyLevel"], 1);
        assert_eq!(created["approvalMode"], "auto_review");
        assert_eq!(created["avatarSeed"], "preset:2");
        assert_eq!(created["execHostId"], "local");
        assert_eq!(created["providerPreference"]["harness"], "claude");
        assert_eq!(created["providerPreference"]["accountId"], "acc-claude-g42");
        assert_eq!(
            db.ensure_bot_exec_host_local_ready(&bot_id)
                .expect("local exec host ready"),
            "local"
        );

        let listed = db.list_bots().expect("list bots");
        let from_list = listed
            .iter()
            .find(|b| b["botId"].as_str() == Some(&bot_id))
            .expect("listed bot");
        assert_eq!(from_list["approvalMode"], "auto_review");
        assert_eq!(from_list["avatarSeed"], "preset:2");
        assert_eq!(from_list["execHostId"], "local");
        assert_eq!(
            from_list["providerPreference"]["accountId"],
            "acc-claude-g42"
        );

        let updated_avatar = db
            .update_bot(&bot_id, &json!({ "avatarSeed": "img:custom123.png" }))
            .expect("update avatarSeed");
        assert_eq!(updated_avatar["avatarSeed"], "img:custom123.png");
        assert_eq!(updated_avatar["approvalMode"], "auto_review");

        let updated_approval = db
            .update_bot(
                &bot_id,
                &json!({ "approvalMode": "ask_dangerous_only", "autonomyLevel": 3 }),
            )
            .expect("update approvalMode");
        assert_eq!(updated_approval["autonomyLevel"], 3);
        assert_eq!(updated_approval["approvalMode"], "ask_dangerous_only");
        assert_eq!(updated_approval["avatarSeed"], "img:custom123.png");

        let synced_autonomy = db
            .update_bot(&bot_id, &json!({ "autonomyLevel": 0 }))
            .expect("update autonomyLevel");
        assert_eq!(synced_autonomy["autonomyLevel"], 0);
        assert_eq!(synced_autonomy["approvalMode"], "ask_every_time");
        assert_eq!(synced_autonomy["avatarSeed"], "img:custom123.png");

        let invalid_approval = db
            .update_bot(&bot_id, &json!({ "approvalMode": "bogus_mode" }))
            .expect_err("invalid approvalMode must fail");
        assert!(matches!(
            invalid_approval,
            crate::DbError::InvalidInput {
                code: "invalid_approval_mode",
                ..
            }
        ));

        db.upsert_exec_host(&json!({
            "hostId": "ssh-box-1",
            "kind": "ssh",
            "label": "Remote SSH Box",
            "address": "10.0.0.5"
        }))
        .expect("register ssh host");
        let on_ssh = db
            .update_bot(&bot_id, &json!({ "execHostId": "ssh-box-1" }))
            .expect("assign ssh host");
        assert_eq!(on_ssh["execHostId"], "ssh-box-1");
        let ssh_rt_err = db
            .ensure_bot_exec_host_local_ready(&bot_id)
            .expect_err("remote ssh host must fail closed at runtime");
        assert!(matches!(
            ssh_rt_err,
            crate::DbError::InvalidInput {
                code: "host_unavailable",
                ..
            }
        ));
        let run_err = db
            .create_bot_run(
                &bot_id,
                &json!({ "domain": "custom", "prompt": "hi" }),
                crate::write_usage::UsageInitiatorKind::Unknown,
            )
            .expect_err("create_bot_run on remote ssh host must fail closed");
        assert!(matches!(
            run_err,
            crate::DbError::InvalidInput {
                code: "host_unavailable",
                ..
            }
        ));

        db.upsert_exec_host(&json!({
            "hostId": "local-box-2",
            "kind": "local",
            "label": "Local Alias"
        }))
        .expect("register local alias host");
        db.update_bot(
            &bot_id,
            &json!({ "execHostId": "local-box-2", "avatarSeed": null }),
        )
        .expect("switch to local alias and clear avatar");
        let reloaded = db.get_bot(&bot_id).expect("reload bot");
        assert_eq!(reloaded["execHostId"], "local-box-2");
        assert!(reloaded["avatarSeed"].is_null());
        assert_eq!(
            db.ensure_bot_exec_host_local_ready(&bot_id)
                .expect("local alias ready"),
            "local-box-2"
        );

        drop(db);
        fs::remove_dir_all(dir).expect("cleanup temp dir");
    }

    #[test]
    fn set_estop_rolls_back_atomically_on_injected_trigger_failure_and_expires_non_af_atomically_after_drop()
     {
        let db = DeskDb::open_in_memory(Some(&crate::test_support::migrations_dir()))
            .expect("open memory db");
        let bot = db
            .create_bot(&json!({ "displayName": "Atomic Estop Bot", "role": "ops" }))
            .expect("create bot");
        let bot_id = bot["botId"].as_str().expect("bot id").to_string();
        let run = db
            .create_bot_run(
                &bot_id,
                &json!({ "domain": "custom", "prompt": "atomic" }),
                crate::write_usage::UsageInitiatorKind::Unknown,
            )
            .expect("create run");
        let run_id = run["runId"].as_str().expect("run id").to_string();
        let approval = db
            .create_bot_approval(&bot_id, &run_id, "step-atomic", "write_external", None)
            .expect("create bot approval");
        let approval_id = approval["approvalId"]
            .as_str()
            .expect("approval id")
            .to_string();
        let payload_sha = approval["payloadSha256"]
            .as_str()
            .expect("payload sha")
            .to_string();
        let policy_epoch = approval["policyEpoch"].as_i64().expect("epoch");
        db.attach_pending_approval_meta(&crate::bot_approvals::AttachPendingApprovalMetaInput {
            approval_id: &approval_id,
            bot_id: &bot_id,
            run_id: &run_id,
            action_id: "step-atomic",
            action_class: "write_external",
            payload_sha256: &payload_sha,
            policy_epoch,
            tool_name: Some("write_external"),
            target: Some("ext-atomic"),
            question_options: &[],
            prompt: Some("approve atomic write"),
        })
        .expect("attach pending action");

        let conn_rec = db
            .upsert_connector(&json!({
                "id": "conn-atomic-estop",
                "kind": "slack",
                "label": "atomic-slack",
                "transportMode": "webhook"
            }))
            .expect("upsert connector");
        let conn_id = conn_rec["id"].as_str().expect("conn id").to_string();
        db.upsert_bot_channel_binding(&bot_id, &conn_id, "send_with_approval", true, &json!({}))
            .expect("bind bot channel");
        let (outbound_rec, _) = db
            .create_outbound_send_approval(&crate::connectors::CreateOutboundSendApprovalInput {
                bot_id: bot_id.clone(),
                run_id: run_id.clone(),
                action_id: Some("send-atomic-1".to_string()),
                action_class: "send".to_string(),
                preview: crate::connectors::OutboundSendPreviewData {
                    connector_id: conn_id,
                    kind: "slack".to_string(),
                    account_label: "atomic-slack".to_string(),
                    recipients_or_target: vec!["#ops".to_string()],
                    subject: None,
                    body_preview: "atomic rollback check".to_string(),
                    attachment_count: 0,
                    attachment_sha256s: Vec::new(),
                    thread_id: None,
                },
                ttl_ms: Some(300_000),
            })
            .expect("create outbound approval");

        let (normal_sess, _) = db
            .create_session(
                &json!({ "provider": "claude", "cwd": "/tmp" }),
                crate::write_usage::UsageInitiatorKind::Unknown,
            )
            .expect("create normal session");
        let (af_sess, _) = db
            .create_session(
                &json!({ "provider": "claude", "cwd": "/tmp" }),
                crate::write_usage::UsageInitiatorKind::Unknown,
            )
            .expect("create af session");
        db.with_write_tx(|tx| {
            tx.execute(
                "UPDATE sessions SET af_run = 'run-atomic-af-1' WHERE id = ?1",
                params![af_sess.id],
            )?;
            Ok(())
        })
        .expect("bind af_run");

        let now_utc = chrono::Utc::now();
        let created_at = now_utc.to_rfc3339();
        let expires_at = (now_utc + chrono::Duration::seconds(300)).to_rfc3339();
        let normal_hash = crate::compute_tool_action_hash(
            &normal_sess.id,
            "turn-n",
            "claude",
            "req-n",
            "Bash",
            &json!({ "command": "echo n" }),
        );
        let af_hash = crate::compute_tool_action_hash(
            &af_sess.id,
            "turn-a",
            "claude",
            "req-a",
            "Edit",
            &json!({ "file_path": "src/lib.rs" }),
        );
        db.create_session_tool_approval(&crate::CreateSessionToolApprovalInput {
            approval_id: "tapp-atomic-normal",
            session_id: &normal_sess.id,
            turn_id: "turn-n",
            provider: "claude",
            request_id: "req-n",
            tool_name: "Bash",
            tool_input: &json!({ "command": "echo n" }),
            risk_level: crate::ToolApprovalRiskLevel::High,
            action_hash: &normal_hash,
            created_at: &created_at,
            expires_at: &expires_at,
        })
        .expect("create normal tool approval");
        db.create_session_tool_approval(&crate::CreateSessionToolApprovalInput {
            approval_id: "tapp-atomic-af",
            session_id: &af_sess.id,
            turn_id: "turn-a",
            provider: "claude",
            request_id: "req-a",
            tool_name: "Edit",
            tool_input: &json!({ "file_path": "src/lib.rs" }),
            risk_level: crate::ToolApprovalRiskLevel::Medium,
            action_hash: &af_hash,
            created_at: &created_at,
            expires_at: &expires_at,
        })
        .expect("create af tool approval");

        let (estop_before, _, epoch_before) = db.get_estop_state().expect("estop before");
        assert!(!estop_before);

        db.with_write_tx(|tx| {
            tx.execute_batch(
                "CREATE TRIGGER fail_estop_outbound_update \
                 BEFORE UPDATE ON outbound_send_approvals \
                 BEGIN SELECT RAISE(ABORT, 'injected_estop_failure'); END;",
            )?;
            Ok(())
        })
        .expect("install abort trigger");

        let err = db
            .set_estop_with_expired_approvals(true)
            .expect_err("injected trigger failure must abort atomic estop tx");
        assert!(format!("{err}").contains("injected_estop_failure"));

        let (estop_after_fail, _, epoch_after_fail) =
            db.get_estop_state().expect("estop after rollback");
        assert!(!estop_after_fail);
        assert_eq!(epoch_after_fail, epoch_before);
        assert_eq!(
            db.get_bot(&bot_id)
                .expect("bot")
                .get("state")
                .and_then(Value::as_str),
            Some("active")
        );
        assert_eq!(
            db.get_session_tool_approval("tapp-atomic-normal")
                .expect("normal tapp")
                .expect("exists")
                .status,
            crate::TOOL_APPROVAL_STATUS_PENDING
        );
        assert_eq!(
            db.get_session_tool_approval("tapp-atomic-af")
                .expect("af tapp")
                .expect("exists")
                .status,
            crate::TOOL_APPROVAL_STATUS_PENDING
        );
        let (ba_st, bpa_st, osa_st): (String, String, String) = db
            .with_conn(|conn| {
                let ba: String = conn.query_row(
                    "SELECT status FROM bot_approvals WHERE approval_id = ?1",
                    [&approval_id],
                    |r| r.get(0),
                )?;
                let bpa: String = conn.query_row(
                    "SELECT status FROM bot_pending_actions WHERE approval_id = ?1",
                    [&approval_id],
                    |r| r.get(0),
                )?;
                let osa: String = conn.query_row(
                    "SELECT status FROM outbound_send_approvals WHERE approval_id = ?1",
                    [&outbound_rec.approval_id],
                    |r| r.get(0),
                )?;
                Ok((ba, bpa, osa))
            })
            .expect("query statuses after rollback");
        assert_eq!(ba_st, "pending");
        assert_eq!(bpa_st, "waiting");
        assert_eq!(osa_st, "pending");

        db.with_write_tx(|tx| {
            tx.execute_batch("DROP TRIGGER fail_estop_outbound_update;")?;
            Ok(())
        })
        .expect("drop abort trigger");

        let (res, expired_ids) = db
            .set_estop_with_expired_approvals(true)
            .expect("atomic estop commit succeeds after dropping trigger");
        assert_eq!(res["estop"], true);
        assert_eq!(res["estopEpoch"], epoch_before + 1);
        assert_eq!(expired_ids, vec!["tapp-atomic-normal".to_string()]);

        let (estop_after_ok, _, epoch_after_ok) = db.get_estop_state().expect("estop after commit");
        assert!(estop_after_ok);
        assert_eq!(epoch_after_ok, epoch_before + 1);
        assert_eq!(
            db.get_session_tool_approval("tapp-atomic-normal")
                .expect("normal tapp after")
                .expect("exists")
                .status,
            crate::TOOL_APPROVAL_STATUS_EXPIRED
        );
        assert_eq!(
            db.get_session_tool_approval("tapp-atomic-af")
                .expect("af tapp after")
                .expect("exists")
                .status,
            crate::TOOL_APPROVAL_STATUS_PENDING
        );
        let (ba_st2, bpa_st2, osa_st2): (String, String, String) = db
            .with_conn(|conn| {
                let ba: String = conn.query_row(
                    "SELECT status FROM bot_approvals WHERE approval_id = ?1",
                    [&approval_id],
                    |r| r.get(0),
                )?;
                let bpa: String = conn.query_row(
                    "SELECT status FROM bot_pending_actions WHERE approval_id = ?1",
                    [&approval_id],
                    |r| r.get(0),
                )?;
                let osa: String = conn.query_row(
                    "SELECT status FROM outbound_send_approvals WHERE approval_id = ?1",
                    [&outbound_rec.approval_id],
                    |r| r.get(0),
                )?;
                Ok((ba, bpa, osa))
            })
            .expect("query statuses after commit");
        assert_eq!(ba_st2, "void");
        assert_eq!(bpa_st2, "denied");
        assert_eq!(osa_st2, "rejected");
    }

    #[test]
    fn update_bot_pause_rolls_back_atomically_on_pending_action_trigger_failure() {
        let db = DeskDb::open_in_memory(Some(&crate::test_support::migrations_dir()))
            .expect("open memory db");
        let bot = db
            .create_bot(&json!({ "displayName": "Pause Rollback Bot", "role": "ops" }))
            .expect("create bot");
        let bot_id = bot["botId"].as_str().expect("bot id").to_string();
        let run = db
            .create_bot_run(
                &bot_id,
                &json!({ "domain": "custom", "prompt": "pause" }),
                crate::write_usage::UsageInitiatorKind::Unknown,
            )
            .expect("create run");
        let run_id = run["runId"].as_str().expect("run id").to_string();
        let approval = db
            .create_bot_approval(&bot_id, &run_id, "step-pause", "write_external", None)
            .expect("create approval");
        let approval_id = approval["approvalId"]
            .as_str()
            .expect("approval id")
            .to_string();
        let payload_sha = approval["payloadSha256"]
            .as_str()
            .expect("payload sha")
            .to_string();
        let policy_epoch = approval["policyEpoch"].as_i64().expect("epoch");
        db.attach_pending_approval_meta(&crate::bot_approvals::AttachPendingApprovalMetaInput {
            approval_id: &approval_id,
            bot_id: &bot_id,
            run_id: &run_id,
            action_id: "step-pause",
            action_class: "write_external",
            payload_sha256: &payload_sha,
            policy_epoch,
            tool_name: Some("write_external"),
            target: Some("ext-pause"),
            question_options: &[],
            prompt: Some("approve pause write"),
        })
        .expect("attach pending action");

        db.with_write_tx(|tx| {
            tx.execute_batch(
                "CREATE TRIGGER fail_pause_pending_action_update \
                 BEFORE UPDATE ON bot_pending_actions \
                 BEGIN SELECT RAISE(ABORT, 'injected_pause_failure'); END;",
            )?;
            Ok(())
        })
        .expect("install pause trigger");

        let err = db
            .update_bot(&bot_id, &json!({ "state": "paused" }))
            .expect_err("pause must fail and roll back when bot_pending_actions update fails");
        assert!(format!("{err}").contains("injected_pause_failure"));
        assert_eq!(
            db.get_bot(&bot_id)
                .expect("bot")
                .get("state")
                .and_then(Value::as_str),
            Some("active")
        );
        let ba_st: String = db
            .with_conn(|conn| {
                Ok(conn.query_row(
                    "SELECT status FROM bot_approvals WHERE approval_id = ?1",
                    [&approval_id],
                    |r| r.get(0),
                )?)
            })
            .expect("query bot_approvals");
        assert_eq!(ba_st, "pending");
    }

    #[test]
    fn duplicate_explicit_bot_id_returns_conflict_without_sqlite_leak() {
        let dir = std::env::temp_dir().join(format!("af-dup-bot-id-{}", super::new_uuid()));
        fs::create_dir_all(&dir).expect("create temp dir");
        let db = DeskDb::open(
            &dir.join("desk.db"),
            Some(&crate::test_support::migrations_dir()),
        )
        .expect("open db");

        let created = db
            .create_bot(&json!({
                "botId": "c09-dup-bot",
                "slug": "c09-dup-bot",
                "displayName": "C09 First"
            }))
            .expect("create initial bot");
        assert_eq!(created["botId"], "c09-dup-bot");

        let active_err = db
            .create_bot(&json!({
                "botId": "c09-dup-bot",
                "slug": "c09-dup-bot-other",
                "displayName": "C09 Second"
            }))
            .expect_err("duplicate active botId must return Conflict");
        match active_err {
            crate::DbError::Conflict { code, message } => {
                assert_eq!(code, "bot_already_exists");
                assert!(!message.contains("UNIQUE"));
                assert!(!message.contains("SQLite"));
            }
            other => panic!("expected Conflict, got {other:?}"),
        }
        assert_eq!(db.list_bots().expect("list bots").len(), 1);

        db.archive_bot("c09-dup-bot").expect("archive bot");
        let archived_err = db
            .create_bot(&json!({
                "botId": "c09-dup-bot",
                "slug": "c09-dup-bot-recreate",
                "displayName": "C09 Recreate"
            }))
            .expect_err("duplicate archived botId must return Conflict");
        assert!(matches!(
            archived_err,
            crate::DbError::Conflict {
                code: "bot_already_exists",
                ..
            }
        ));

        let auto_a = db
            .create_bot(&json!({ "slug": "auto-dup", "displayName": "Auto Dup" }))
            .expect("auto bot a");
        let auto_b = db
            .create_bot(&json!({ "slug": "auto-dup", "displayName": "Auto Dup" }))
            .expect("auto bot b");
        assert_ne!(auto_a["botId"], auto_b["botId"]);
        assert_eq!(auto_b["slug"], "auto-dup-2");

        let pk_mapped = super::insert_bot_conflict(
            rusqlite::Error::SqliteFailure(
                rusqlite::ffi::Error {
                    code: rusqlite::ErrorCode::ConstraintViolation,
                    extended_code: rusqlite::ffi::SQLITE_CONSTRAINT_PRIMARYKEY,
                },
                Some("UNIQUE constraint failed: bots.bot_id".to_string()),
            ),
            "bot-x",
            "slug-x",
        );
        assert!(matches!(
            pk_mapped,
            crate::DbError::Conflict {
                code: "bot_already_exists",
                ..
            }
        ));
        let slug_mapped = super::insert_bot_conflict(
            rusqlite::Error::SqliteFailure(
                rusqlite::ffi::Error {
                    code: rusqlite::ErrorCode::ConstraintViolation,
                    extended_code: rusqlite::ffi::SQLITE_CONSTRAINT_UNIQUE,
                },
                Some("UNIQUE constraint failed: bots.slug".to_string()),
            ),
            "bot-y",
            "slug-y",
        );
        assert!(matches!(
            slug_mapped,
            crate::DbError::Conflict {
                code: "bot_slug_already_exists",
                ..
            }
        ));

        db.create_bot(&json!({
            "botId": "c09-primary-1",
            "slug": "c09-primary-1",
            "displayName": "Primary One",
            "kind": "primary"
        }))
        .expect("create first active primary bot");
        let second_primary_err = db
            .create_bot(&json!({
                "botId": "c09-primary-2",
                "slug": "c09-primary-2",
                "displayName": "Primary Two",
                "kind": "primary"
            }))
            .expect_err("second active primary bot must return Conflict");
        match second_primary_err {
            crate::DbError::Conflict { code, message } => {
                assert_eq!(code, "primary_bot_already_exists");
                assert!(!message.contains("UNIQUE"));
                assert!(!message.contains("SQLite"));
                assert!(!message.contains("bots.kind"));
            }
            other => panic!("expected primary_bot_already_exists, got {other:?}"),
        }

        db.archive_bot("c09-primary-1")
            .expect("archive first primary bot");
        let replacement_primary = db
            .create_bot(&json!({
                "botId": "c09-primary-3",
                "slug": "c09-primary-3",
                "displayName": "Primary Replacement",
                "kind": "primary"
            }))
            .expect("recreating active primary bot after archiving prior primary must succeed");
        assert_eq!(replacement_primary["botId"], "c09-primary-3");
        assert_eq!(replacement_primary["kind"], "primary");

        let primary_mapped = super::insert_bot_conflict(
            rusqlite::Error::SqliteFailure(
                rusqlite::ffi::Error {
                    code: rusqlite::ErrorCode::ConstraintViolation,
                    extended_code: rusqlite::ffi::SQLITE_CONSTRAINT_UNIQUE,
                },
                Some("UNIQUE constraint failed: bots.kind".to_string()),
            ),
            "bot-p",
            "slug-p",
        );
        assert!(matches!(
            primary_mapped,
            crate::DbError::Conflict {
                code: "primary_bot_already_exists",
                ..
            }
        ));
        let generic_mapped = super::insert_bot_conflict(
            rusqlite::Error::SqliteFailure(
                rusqlite::ffi::Error {
                    code: rusqlite::ErrorCode::ConstraintViolation,
                    extended_code: rusqlite::ffi::SQLITE_CONSTRAINT_UNIQUE,
                },
                Some("UNIQUE constraint failed: bots.future_unique_col".to_string()),
            ),
            "bot-z",
            "slug-z",
        );
        assert!(matches!(
            generic_mapped,
            crate::DbError::Conflict {
                code: "bot_conflict",
                ..
            }
        ));

        drop(db);
        fs::remove_dir_all(dir).expect("cleanup temp dir");
    }

    #[test]
    fn bot_page_updated_event_emits_iso_utc_timestamp_on_create_update_and_revoke() {
        let dir = std::env::temp_dir().join(format!("af-page-iso-ev-{}", super::new_uuid()));
        fs::create_dir_all(&dir).expect("create temp dir");
        let db = DeskDb::open(
            &dir.join("desk.db"),
            Some(&crate::test_support::migrations_dir()),
        )
        .expect("open db");

        let bot = db
            .create_bot(&json!({
                "botId": "c13-iso-bot",
                "slug": "c13-iso-bot",
                "displayName": "C13 ISO Bot"
            }))
            .expect("create bot");
        let bot_id = bot["botId"].as_str().expect("botId").to_string();

        let assert_event_matches = |payload: &Value,
                                    expected_action: &str,
                                    expected_sha: &str,
                                    expected_updated_ms: i64| {
            let obj = payload.as_object().expect("event payload object");
            for key in obj.keys() {
                assert!(
                    matches!(
                        key.as_str(),
                        "pageId"
                            | "botId"
                            | "title"
                            | "visibility"
                            | "action"
                            | "bundleSha256"
                            | "updatedAt"
                    ),
                    "unexpected key {key} in {payload}"
                );
            }
            assert_eq!(obj["pageId"], "pg-c13-iso");
            assert_eq!(obj["botId"], bot_id);
            assert_eq!(obj["visibility"], "private");
            assert_eq!(obj["action"], expected_action);
            assert_eq!(obj["bundleSha256"], expected_sha);
            assert!(
                obj["updatedAt"].as_i64().is_none(),
                "updatedAt must not be an integer: {payload}"
            );
            let iso = obj["updatedAt"]
                .as_str()
                .expect("updatedAt must be an ISO-8601 string");
            assert!(iso.ends_with('Z'), "updatedAt must use UTC Z offset: {iso}");
            let parsed = chrono::DateTime::parse_from_rfc3339(iso)
                .unwrap_or_else(|err| panic!("invalid RFC3339 updatedAt ({iso}): {err}"));
            assert_eq!(parsed.timestamp_millis(), expected_updated_ms);
        };

        let seq_before_create = db.head_seq().expect("head before create");
        let prepared_v1 = db
            .prepare_bot_page_upsert(
                &bot_id,
                &json!({
                    "pageId": "pg-c13-iso",
                    "title": "ISO Test v1",
                    "sourceKind": "html_subset",
                    "htmlSource": "<section><p>v1</p></section>"
                }),
            )
            .expect("prepare v1");
        let page_v1 = db
            .commit_bot_page_upsert_with_publish(&prepared_v1, || Ok(()))
            .expect("commit v1");
        let create_events: Vec<_> = db
            .list_events_after(seq_before_create, 20)
            .expect("list create events")
            .into_iter()
            .filter(|ev| ev.event_type == "bot.page_updated")
            .collect();
        assert_eq!(create_events.len(), 1);
        assert_event_matches(
            &create_events[0].payload,
            "created",
            page_v1["compiledSha256"].as_str().expect("v1 sha"),
            page_v1["updatedAt"].as_i64().expect("v1 updatedAt"),
        );

        let seq_before_update = db.head_seq().expect("head before update");
        let prepared_v2 = db
            .prepare_bot_page_upsert(
                &bot_id,
                &json!({
                    "pageId": "pg-c13-iso",
                    "title": "ISO Test v2",
                    "sourceKind": "html_subset",
                    "htmlSource": "<section><p>v2</p></section>"
                }),
            )
            .expect("prepare v2");
        let page_v2 = db
            .commit_bot_page_upsert_with_publish(&prepared_v2, || Ok(()))
            .expect("commit v2");
        let update_events: Vec<_> = db
            .list_events_after(seq_before_update, 20)
            .expect("list update events")
            .into_iter()
            .filter(|ev| ev.event_type == "bot.page_updated")
            .collect();
        assert_eq!(update_events.len(), 1);
        assert_event_matches(
            &update_events[0].payload,
            "updated",
            page_v2["compiledSha256"].as_str().expect("v2 sha"),
            page_v2["updatedAt"].as_i64().expect("v2 updatedAt"),
        );

        let seq_before_revoke = db.head_seq().expect("head before revoke");
        let revoked = db
            .revoke_bot_page(&bot_id, "pg-c13-iso")
            .expect("revoke page");
        let revoke_events: Vec<_> = db
            .list_events_after(seq_before_revoke, 20)
            .expect("list revoke events")
            .into_iter()
            .filter(|ev| ev.event_type == "bot.page_updated")
            .collect();
        assert_eq!(revoke_events.len(), 1);
        assert_event_matches(
            &revoke_events[0].payload,
            "revoked",
            page_v2["compiledSha256"].as_str().expect("v2 sha"),
            revoked["page"]["updatedAt"]
                .as_i64()
                .expect("revoked updatedAt"),
        );

        drop(db);
        fs::remove_dir_all(dir).expect("cleanup temp dir");
    }

    #[test]
    fn bot_page_updated_event_sanitizes_legacy_fields_and_out_of_range_millis() {
        let epoch_iso = super::bot_page_updated_at_iso(0);
        assert_eq!(epoch_iso, "1970-01-01T00:00:00.000Z");

        let fallback_iso = super::bot_page_updated_at_iso(i64::MAX);
        assert!(fallback_iso.ends_with('Z'));
        chrono::DateTime::parse_from_rfc3339(&fallback_iso)
            .unwrap_or_else(|err| panic!("fallback must be valid RFC3339 ({fallback_iso}): {err}"));

        let oversized_title = "a".repeat(super::MAX_BOT_PAGE_TITLE_CHARS + 1);
        let sanitized = super::build_bot_page_updated_event_payload(&super::BotPageUpdatedEvent {
            page_id: "pg-legacy",
            bot_id: "bot-legacy",
            title: &oversized_title,
            visibility: "private",
            action: "revoked",
            bundle_sha256: "not-a-sha256",
            updated_at_ms: 1_765_888_708_123,
        });
        assert!(sanitized.get("title").is_none());
        assert_eq!(sanitized["bundleSha256"], Value::Null);
        assert_eq!(sanitized["updatedAt"], "2025-12-16T12:38:28.123Z");

        let dir = std::env::temp_dir().join(format!("af-page-legacy-rev-{}", super::new_uuid()));
        fs::create_dir_all(&dir).expect("create temp dir");
        let db = DeskDb::open(
            &dir.join("desk.db"),
            Some(&crate::test_support::migrations_dir()),
        )
        .expect("open db");
        let bot = db
            .create_bot(&json!({
                "botId": "c13-legacy-rev-bot",
                "slug": "c13-legacy-rev-bot",
                "displayName": "Legacy Rev Bot"
            }))
            .expect("create bot");
        let bot_id = bot["botId"].as_str().expect("botId").to_string();

        db.with_write_tx(|tx| {
            tx.execute(
                "INSERT INTO bot_pages (page_id, bot_id, owner_id, title, source_kind, current_version, \
                 visibility, allowed_readers_json, bundle_path, compiled_sha256, source_sha256, \
                 data_snapshot_sha256, assets_sha256, style_sha256, compiler_version, created_at, updated_at) \
                 VALUES ('pg-legacy-empty', ?1, 'local-human', '', 'html_subset', 1, 'private', '[]', \
                 'pages/pg-legacy-empty', 'bad-hash', 'bad-hash', 'bad-hash', 'bad-hash', 'bad-hash', 'v1', 1000, 1000)",
                params![bot_id],
            )?;
            Ok(())
        })
        .expect("seed legacy row");

        let seq_before = db.head_seq().expect("head before legacy revoke");
        let revoked = db
            .revoke_bot_page(&bot_id, "pg-legacy-empty")
            .expect("revoke legacy row");
        let events: Vec<_> = db
            .list_events_after(seq_before, 20)
            .expect("list legacy revoke events")
            .into_iter()
            .filter(|ev| ev.event_type == "bot.page_updated")
            .collect();
        assert_eq!(events.len(), 1);
        let payload = &events[0].payload;
        assert!(payload.get("title").is_none());
        assert_eq!(payload["bundleSha256"], Value::Null);
        assert_eq!(payload["action"], "revoked");
        let iso = payload["updatedAt"]
            .as_str()
            .expect("legacy revoke updatedAt must be ISO string");
        assert!(iso.ends_with('Z'));
        let parsed = chrono::DateTime::parse_from_rfc3339(iso).expect("valid RFC3339");
        assert_eq!(
            parsed.timestamp_millis(),
            revoked["page"]["updatedAt"]
                .as_i64()
                .expect("revoked page updatedAt")
        );

        drop(db);
        fs::remove_dir_all(dir).expect("cleanup temp dir");
    }
}
