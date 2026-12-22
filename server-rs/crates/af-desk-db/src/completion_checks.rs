use std::path::Path;

use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::migrate::{DbError, DeskDb};
use crate::project_config::{CHECK_DEFAULT_TIMEOUT_SEC, ProjectCheckConfig};
use crate::settings::{is_provider_disabled, try_read_persisted_settings_json};
use crate::write::{
    append_event_on_conn, new_uuid, now_iso, persist_settings_on_conn, set_policy_flag_on_tx,
    sha256_lower_hex, with_write_tx,
};
use crate::write_bots::{estop_epoch_on_conn, is_estop_on_conn};
use crate::write_sessions::NEXT_ITEM_POSITION_SQL;

pub const COMPLETION_CHECK_MAX_RETURNS: i64 = 3;
pub const COMPLETION_CHECK_TURN_KIND: &str = "completion_check";
pub const COMPLETION_CHECK_ITEM_KIND: &str = "completion_check";
pub const COMPLETION_CHECK_USAGE_ORIGIN: &str = "completion_check";

pub const STATE_CHECK_PENDING: &str = "check_pending";
pub const STATE_CHECK_RUNNING: &str = "check_running";
pub const STATE_RETRY_QUEUED: &str = "retry_queued";
pub const STATE_RETRY_RUNNING: &str = "retry_running";
pub const STATE_REPORTED: &str = "reported";

pub const STATUS_PASSED: &str = "passed";
pub const STATUS_FAILED: &str = "failed";
pub const STATUS_NOT_RUN: &str = "not_run";

pub const REASON_LIMIT_REACHED: &str = "limit_reached";
pub const REASON_NO_PROGRESS: &str = "no_progress";
pub const REASON_RETRY_UNAVAILABLE: &str = "retry_unavailable";
pub const REASON_STOPPED: &str = "stopped";
pub const REASON_INTERRUPTED: &str = "interrupted";
pub const REASON_APPROVAL_REQUIRED: &str = "approval_required";
pub const REASON_REMOTE_HOST: &str = "remote_host";
pub const REASON_CHECK_ERROR: &str = "check_error";

pub const STOP_USER_MESSAGE: &str = "user_message";
pub const STOP_CANCEL: &str = "cancel";
pub const STOP_ESTOP: &str = "estop";
pub const STOP_PROJECT_PAUSED: &str = "project_paused";
pub const STOP_PROVIDER_DISABLED: &str = "provider_disabled";
pub const STOP_USAGE_LIMIT: &str = "usage_limit";
pub const STOP_APPROVAL_CHANGED: &str = "approval_changed";

const QUEUED_TURN_PROVENANCE_PREFIX: &str = "queued_turn_prov:";
const PENDING_META_FLAG_PREFIX: &str = "completion_check_meta:";

const CHAIN_SELECT: &str = "SELECT id, project_id, session_id, origin_turn_id, state, \
    commands_hash, returned_count, last_return_code_fingerprint, last_return_failure_signature, \
    estop_epoch, stopped_by, status, reason, check_pgid, last_result_json, \
    created_at, updated_at, reported_at \
    FROM completion_check_chains";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CompletionCheckFailureSummary {
    pub index: usize,
    pub command: String,
    pub exit_code: Option<i32>,
    pub timed_out: bool,
    pub log_tail_bytes: usize,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CompletionCheckLastResult {
    #[serde(default)]
    pub failures: Vec<CompletionCheckFailureSummary>,
    #[serde(default)]
    pub auto_turn_ids: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CompletionCheckChainRecord {
    pub id: String,
    pub project_id: String,
    pub session_id: String,
    pub origin_turn_id: String,
    pub state: String,
    pub commands_hash: String,
    pub returned_count: i64,
    pub last_return_code_fingerprint: Option<String>,
    pub last_return_failure_signature: Option<String>,
    pub estop_epoch: i64,
    pub stopped_by: Option<String>,
    pub status: Option<String>,
    pub reason: Option<String>,
    pub check_pgid: Option<i64>,
    pub last_result_json: Option<String>,
    pub created_at: String,
    pub updated_at: String,
    pub reported_at: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CompletionCheckPendingMeta {
    pub code_fingerprint: Option<String>,
    pub origin_grant: String,
    pub origin_thread_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InterruptedCompletionCheck {
    pub chain_id: String,
    pub session_id: String,
    pub project_id: String,
    pub check_pgid: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct CompletionCheckSetting {
    pub enabled: bool,
    pub approved_hash: Option<String>,
    pub approved_at: Option<String>,
}

#[derive(Debug, Clone)]
pub struct CreateCompletionCheckChainInput<'a> {
    pub project_id: &'a str,
    pub session_id: &'a str,
    pub origin_turn_id: &'a str,
    pub origin_thread_id: &'a str,
    pub commands_hash: &'a str,
    pub code_fingerprint: Option<&'a str>,
    pub origin_grant: &'a str,
    pub initial_close: Option<(&'static str, &'static str, Option<&'static str>)>,
}

#[derive(Debug, Clone)]
pub struct EnqueueRetryTurnInput<'a> {
    pub chain_id: &'a str,
    pub expected_returned_count: i64,
    pub code_fingerprint: &'a str,
    pub failure_signature: &'a str,
    pub failures: &'a [CompletionCheckFailureSummary],
    pub prompt: &'a str,
    pub origin_thread_id: &'a str,
    pub origin_grant: &'a str,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EnqueueRetryTurnOutcome {
    Enqueued {
        chain: CompletionCheckChainRecord,
        auto_turn_id: String,
        dedup_key: String,
    },
    Stale,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TryStartCheckOutcome {
    Started(CompletionCheckChainRecord),
    Closed(CompletionCheckChainRecord),
    Busy,
    Stale,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TryStartAutoTurnOutcome {
    Started(CompletionCheckChainRecord),
    Closed(CompletionCheckChainRecord),
    Stale,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CompletionCheckUsageSummary {
    pub origin: String,
    pub turns: i64,
    pub input_tokens: i64,
    pub output_tokens: i64,
    pub cache_read_tokens: i64,
    pub cache_write_tokens: i64,
    pub reasoning_tokens: i64,
    pub reported_cost_usd: f64,
}

#[derive(Debug, Clone)]
pub struct BootReconcileReport {
    pub orphan_pgids: Vec<u32>,
    pub pending_chains: Vec<CompletionCheckChainRecord>,
    pub interrupted_chains: Vec<CompletionCheckChainRecord>,
}

fn row_to_chain(row: &rusqlite::Row<'_>) -> rusqlite::Result<CompletionCheckChainRecord> {
    Ok(CompletionCheckChainRecord {
        id: row.get(0)?,
        project_id: row.get(1)?,
        session_id: row.get(2)?,
        origin_turn_id: row.get(3)?,
        state: row.get(4)?,
        commands_hash: row.get(5)?,
        returned_count: row.get(6)?,
        last_return_code_fingerprint: row.get(7)?,
        last_return_failure_signature: row.get(8)?,
        estop_epoch: row.get(9)?,
        stopped_by: row.get(10)?,
        status: row.get(11)?,
        reason: row.get(12)?,
        check_pgid: row.get(13)?,
        last_result_json: row.get(14)?,
        created_at: row.get(15)?,
        updated_at: row.get(16)?,
        reported_at: row.get(17)?,
    })
}

fn pending_meta_key(chain_id: &str) -> String {
    format!("{PENDING_META_FLAG_PREFIX}{chain_id}")
}

fn queued_provenance_key(session_id: &str, turn_id: &str) -> String {
    format!("{QUEUED_TURN_PROVENANCE_PREFIX}{session_id}:{turn_id}")
}

pub fn check_effective_timeout_sec(check: &ProjectCheckConfig) -> u64 {
    match check {
        ProjectCheckConfig::Command(_) => CHECK_DEFAULT_TIMEOUT_SEC,
        ProjectCheckConfig::Spec(spec) => spec.timeout_sec.unwrap_or(CHECK_DEFAULT_TIMEOUT_SEC),
    }
}

pub fn check_command_str(check: &ProjectCheckConfig) -> &str {
    match check {
        ProjectCheckConfig::Command(cmd) => cmd.as_str(),
        ProjectCheckConfig::Spec(spec) => spec.command.as_str(),
    }
}

pub fn compute_commands_hash(source: &str, checks: &[ProjectCheckConfig]) -> String {
    let items: Vec<Value> = checks
        .iter()
        .map(|check| json!([check_command_str(check), check_effective_timeout_sec(check)]))
        .collect();
    let payload = json!([source, items]);
    let encoded = serde_json::to_string(&payload).unwrap_or_default();
    sha256_lower_hex(encoded.as_bytes())
}

pub fn validate_completion_checks_setting(pid: &str, value: &Value) -> Result<(), DbError> {
    let Some(obj) = value.as_object() else {
        return Err(DbError::InvalidInput {
            code: "invalid_settings_patch",
            message: format!("projects.{pid}.completionChecks must be an object"),
        });
    };
    for key in obj.keys() {
        if !matches!(key.as_str(), "enabled" | "approvedHash" | "approvedAt") {
            return Err(DbError::InvalidInput {
                code: "invalid_settings_patch",
                message: format!("Unknown field projects.{pid}.completionChecks.{key}"),
            });
        }
    }
    let enabled = match obj.get("enabled") {
        Some(v) => v.as_bool().ok_or_else(|| DbError::InvalidInput {
            code: "invalid_settings_patch",
            message: format!("projects.{pid}.completionChecks.enabled must be a boolean"),
        })?,
        None => {
            return Err(DbError::InvalidInput {
                code: "invalid_settings_patch",
                message: format!("projects.{pid}.completionChecks.enabled is required"),
            });
        }
    };
    for key in ["approvedHash", "approvedAt"] {
        if let Some(v) = obj.get(key)
            && !v.is_null()
            && !v.is_string()
        {
            return Err(DbError::InvalidInput {
                code: "invalid_settings_patch",
                message: format!("projects.{pid}.completionChecks.{key} must be a string or null"),
            });
        }
    }
    if enabled
        && obj
            .get("approvedHash")
            .and_then(Value::as_str)
            .map(str::trim)
            .is_none_or(str::is_empty)
    {
        return Err(DbError::InvalidInput {
            code: "invalid_settings_patch",
            message: format!("projects.{pid}.completionChecks.approvedHash is required when enabled"),
        });
    }
    Ok(())
}

pub fn read_project_completion_checks_setting(
    settings: &Value,
    project_id: &str,
) -> CompletionCheckSetting {
    let Some(obj) = settings
        .get("projects")
        .and_then(|p| p.get(project_id))
        .and_then(|e| e.get("completionChecks"))
        .and_then(Value::as_object)
    else {
        return CompletionCheckSetting::default();
    };
    let enabled = obj.get("enabled").and_then(Value::as_bool).unwrap_or(false);
    let approved_hash = obj
        .get("approvedHash")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string);
    let approved_at = obj
        .get("approvedAt")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string);
    CompletionCheckSetting {
        enabled,
        approved_hash,
        approved_at,
    }
}

pub fn parse_last_result(chain: &CompletionCheckChainRecord) -> CompletionCheckLastResult {
    chain
        .last_result_json
        .as_deref()
        .and_then(|raw| serde_json::from_str(raw).ok())
        .unwrap_or_default()
}

pub fn serialize_last_result(result: &CompletionCheckLastResult) -> Result<String, DbError> {
    Ok(serde_json::to_string(result)?)
}

pub fn build_completion_check_item_json(chain: &CompletionCheckChainRecord) -> Value {
    let last = parse_last_result(chain);
    let status_val = if chain.state == STATE_REPORTED {
        chain
            .status
            .as_deref()
            .map_or(Value::Null, |s| Value::String(s.to_string()))
    } else {
        Value::Null
    };
    let stopped_by_val = if chain.reason.as_deref() == Some(REASON_STOPPED) {
        chain
            .stopped_by
            .as_deref()
            .map_or(Value::Null, |s| Value::String(s.to_string()))
    } else {
        Value::Null
    };
    json!({
        "id": chain.id,
        "kind": COMPLETION_CHECK_ITEM_KIND,
        "chainId": chain.id,
        "sessionId": chain.session_id,
        "projectId": chain.project_id,
        "originTurnId": chain.origin_turn_id,
        "state": chain.state,
        "status": status_val,
        "reason": chain.reason,
        "stoppedBy": stopped_by_val,
        "returnedCount": chain.returned_count,
        "maxReturns": COMPLETION_CHECK_MAX_RETURNS,
        "commandsHash": chain.commands_hash,
        "failures": last.failures,
        "autoTurnIds": last.auto_turn_ids,
        "updatedAt": chain.updated_at,
    })
}

fn table_ready(conn: &Connection) -> Result<bool, DbError> {
    let exists: Option<i64> = conn
        .query_row(
            "SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'completion_check_chains' LIMIT 1",
            [],
            |r| r.get(0),
        )
        .optional()?;
    Ok(exists.is_some())
}

fn load_chain_on_conn(
    conn: &Connection,
    chain_id: &str,
) -> Result<Option<CompletionCheckChainRecord>, DbError> {
    let sql = format!("{CHAIN_SELECT} WHERE id = ?1 LIMIT 1");
    conn.query_row(&sql, [chain_id], row_to_chain)
        .optional()
        .map_err(DbError::from)
}

fn resolve_origin_thread_id_on_conn(
    conn: &Connection,
    chain: &CompletionCheckChainRecord,
) -> Result<String, DbError> {
    let from_turn: Option<String> = conn
        .query_row(
            "SELECT thread_id FROM turns WHERE session_id = ?1 AND id = ?2 LIMIT 1",
            params![chain.session_id, chain.origin_turn_id],
            |r| r.get(0),
        )
        .optional()?;
    if let Some(tid) = from_turn {
        return Ok(tid);
    }
    let from_meta: Option<String> = conn
        .query_row(
            "SELECT value FROM desk_flags WHERE key = ?1 LIMIT 1",
            [pending_meta_key(&chain.id)],
            |r| r.get(0),
        )
        .optional()?;
    if let Some(raw) = from_meta
        && let Ok(meta) = serde_json::from_str::<CompletionCheckPendingMeta>(&raw)
        && !meta.origin_thread_id.trim().is_empty()
    {
        return Ok(meta.origin_thread_id);
    }
    Ok(chain.session_id.clone())
}

pub(crate) fn upsert_completion_check_item_on_conn(
    conn: &Connection,
    chain: &CompletionCheckChainRecord,
    thread_id_hint: Option<&str>,
    now: &str,
) -> Result<Value, DbError> {
    let item_json = build_completion_check_item_json(chain);
    let item_data = serde_json::to_string(&item_json)?;
    let item_status = if chain.state == STATE_REPORTED {
        "completed"
    } else {
        "running"
    };
    let thread_id = match thread_id_hint {
        Some(tid) if !tid.trim().is_empty() => tid.to_string(),
        _ => resolve_origin_thread_id_on_conn(conn, chain)?,
    };
    let existing: Option<i64> = conn
        .query_row(
            "SELECT position FROM items WHERE session_id = ?1 AND id = ?2 LIMIT 1",
            params![chain.session_id, chain.id],
            |r| r.get(0),
        )
        .optional()?;
    if existing.is_some() {
        conn.execute(
            "UPDATE items SET status = ?3, data = ?4, updated_at = ?5 \
             WHERE session_id = ?1 AND id = ?2",
            params![chain.session_id, chain.id, item_status, item_data, now],
        )?;
    } else {
        let next_pos: i64 =
            conn.query_row(NEXT_ITEM_POSITION_SQL, [&chain.session_id], |r| r.get(0))?;
        conn.execute(
            "INSERT INTO items (session_id, id, thread_id, turn_id, position, kind, status, data, created_at, updated_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?9)",
            params![
                chain.session_id,
                chain.id,
                thread_id,
                chain.origin_turn_id,
                next_pos,
                COMPLETION_CHECK_ITEM_KIND,
                item_status,
                item_data,
                now,
            ],
        )?;
    }
    let (ev_name, ev_type) = if chain.state == STATE_REPORTED {
        ("agent.item.completed", "item.completed")
    } else {
        ("agent.item.started", "item.started")
    };
    append_event_on_conn(
        conn,
        Some(&chain.session_id),
        ev_name,
        &json!({
            "type": ev_type,
            "sessionId": chain.session_id,
            "threadId": thread_id,
            "turnId": chain.origin_turn_id,
            "item": item_json,
        }),
    )?;
    Ok(item_json)
}

fn delete_queued_completion_check_turns_on_conn(
    conn: &Connection,
    session_id: &str,
) -> Result<(), DbError> {
    let mut stmt = conn.prepare(
        "SELECT id FROM turns WHERE session_id = ?1 AND status = 'queued' AND kind = ?2",
    )?;
    let ids: Vec<String> = stmt
        .query_map(params![session_id, COMPLETION_CHECK_TURN_KIND], |r| r.get(0))?
        .collect::<Result<Vec<_>, _>>()?;
    drop(stmt);
    for tid in ids {
        conn.execute(
            "DELETE FROM items WHERE session_id = ?1 AND turn_id = ?2",
            params![session_id, tid],
        )?;
        conn.execute(
            "DELETE FROM turns WHERE session_id = ?1 AND id = ?2 AND status = 'queued' AND kind = ?3",
            params![session_id, tid, COMPLETION_CHECK_TURN_KIND],
        )?;
        let key = queued_provenance_key(session_id, &tid);
        conn.execute("DELETE FROM desk_flags WHERE key = ?1", [key])?;
    }
    Ok(())
}

fn clear_pending_meta_on_conn(conn: &Connection, chain_id: &str) -> Result<(), DbError> {
    conn.execute(
        "DELETE FROM desk_flags WHERE key = ?1",
        [pending_meta_key(chain_id)],
    )?;
    Ok(())
}

fn close_status_for_chain(returned_count: i64) -> &'static str {
    if returned_count > 0 {
        STATUS_FAILED
    } else {
        STATUS_NOT_RUN
    }
}

fn record_stop_on_chains_on_conn(
    tx: &Connection,
    chains: Vec<CompletionCheckChainRecord>,
    stopped_by: &str,
    interrupt_retry_running: bool,
    now: &str,
) -> Result<Vec<InterruptedCompletionCheck>, DbError> {
    let mut interrupted = Vec::new();
    for chain in chains {
        if chain.state == STATE_REPORTED || chain.stopped_by.is_some() {
            continue;
        }
        if chain.state == STATE_RETRY_RUNNING && !interrupt_retry_running {
            let updated = tx.execute(
                "UPDATE completion_check_chains \
                 SET stopped_by = ?2, updated_at = ?3 \
                 WHERE id = ?1 AND state = 'retry_running' AND stopped_by IS NULL",
                params![chain.id, stopped_by, now],
            )?;
            if updated > 0
                && let Some(fresh) = load_chain_on_conn(tx, &chain.id)?
            {
                let _ = upsert_completion_check_item_on_conn(tx, &fresh, None, now)?;
            }
            continue;
        }
        let status = close_status_for_chain(chain.returned_count);
        let pgid = chain
            .check_pgid
            .and_then(|v| u32::try_from(v).ok())
            .filter(|&v| v > 0);
        let updated = tx.execute(
            "UPDATE completion_check_chains \
             SET state = 'reported', stopped_by = ?2, status = ?3, reason = 'stopped', \
                 check_pgid = NULL, updated_at = ?4, reported_at = ?4 \
             WHERE id = ?1 AND state <> 'reported' AND stopped_by IS NULL",
            params![chain.id, stopped_by, status, now],
        )?;
        if updated > 0 {
            if chain.state == STATE_RETRY_QUEUED {
                delete_queued_completion_check_turns_on_conn(tx, &chain.session_id)?;
            }
            clear_pending_meta_on_conn(tx, &chain.id)?;
            if let Some(fresh) = load_chain_on_conn(tx, &chain.id)? {
                let _ = upsert_completion_check_item_on_conn(tx, &fresh, None, now)?;
            }
            interrupted.push(InterruptedCompletionCheck {
                chain_id: chain.id,
                session_id: chain.session_id,
                project_id: chain.project_id,
                check_pgid: pgid,
            });
        }
    }
    Ok(interrupted)
}

pub(crate) fn record_stop_for_session_on_conn(
    tx: &Connection,
    session_id: &str,
    stopped_by: &str,
    interrupt_retry_running: bool,
    now: &str,
) -> Result<Vec<InterruptedCompletionCheck>, DbError> {
    if !table_ready(tx)? {
        return Ok(Vec::new());
    }
    let sql = format!(
        "{CHAIN_SELECT} WHERE session_id = ?1 AND state <> 'reported' AND stopped_by IS NULL"
    );
    let mut stmt = tx.prepare(&sql)?;
    let chains: Vec<CompletionCheckChainRecord> = stmt
        .query_map([session_id], row_to_chain)?
        .collect::<Result<Vec<_>, _>>()?;
    drop(stmt);
    record_stop_on_chains_on_conn(tx, chains, stopped_by, interrupt_retry_running, now)
}

pub(crate) fn record_stop_for_project_on_conn(
    tx: &Connection,
    project_id: &str,
    stopped_by: &str,
    now: &str,
) -> Result<Vec<InterruptedCompletionCheck>, DbError> {
    if !table_ready(tx)? {
        return Ok(Vec::new());
    }
    let sql = format!(
        "{CHAIN_SELECT} WHERE project_id = ?1 AND state <> 'reported' AND stopped_by IS NULL"
    );
    let mut stmt = tx.prepare(&sql)?;
    let chains: Vec<CompletionCheckChainRecord> = stmt
        .query_map([project_id], row_to_chain)?
        .collect::<Result<Vec<_>, _>>()?;
    drop(stmt);
    record_stop_on_chains_on_conn(tx, chains, stopped_by, false, now)
}

pub(crate) fn record_stop_for_estop_on_conn(
    tx: &Connection,
    now: &str,
) -> Result<Vec<InterruptedCompletionCheck>, DbError> {
    if !table_ready(tx)? {
        return Ok(Vec::new());
    }
    let sql = format!("{CHAIN_SELECT} WHERE state <> 'reported' AND stopped_by IS NULL");
    let mut stmt = tx.prepare(&sql)?;
    let chains: Vec<CompletionCheckChainRecord> = stmt
        .query_map([], row_to_chain)?
        .collect::<Result<Vec<_>, _>>()?;
    drop(stmt);
    record_stop_on_chains_on_conn(tx, chains, STOP_ESTOP, true, now)
}

pub(crate) fn record_stop_for_providers_on_conn(
    tx: &Connection,
    newly_disabled: &[String],
    now: &str,
) -> Result<Vec<InterruptedCompletionCheck>, DbError> {
    if newly_disabled.is_empty() || !table_ready(tx)? {
        return Ok(Vec::new());
    }
    let sql = format!(
        "SELECT c.id, c.project_id, c.session_id, c.origin_turn_id, c.state, \
         c.commands_hash, c.returned_count, c.last_return_code_fingerprint, c.last_return_failure_signature, \
         c.estop_epoch, c.stopped_by, c.status, c.reason, c.check_pgid, c.last_result_json, \
         c.created_at, c.updated_at, c.reported_at, s.provider \
         FROM completion_check_chains c \
         INNER JOIN sessions s ON s.id = c.session_id \
         WHERE c.state <> 'reported' AND c.stopped_by IS NULL"
    );
    let mut stmt = tx.prepare(&sql)?;
    let rows = stmt
        .query_map([], |r| Ok((row_to_chain(r)?, r.get::<_, String>(18)?)))?
        .collect::<Result<Vec<_>, _>>()?;
    drop(stmt);
    let matching: Vec<CompletionCheckChainRecord> = rows
        .into_iter()
        .filter(|(_, provider)| is_provider_disabled(provider, newly_disabled))
        .map(|(chain, _)| chain)
        .collect();
    record_stop_on_chains_on_conn(tx, matching, STOP_PROVIDER_DISABLED, false, now)
}

pub(crate) fn has_queued_user_turn_on_conn(
    conn: &Connection,
    session_id: &str,
) -> Result<bool, DbError> {
    let exists: Option<i64> = conn
        .query_row(
            "SELECT 1 FROM turns \
             WHERE session_id = ?1 AND status = 'queued' AND COALESCE(kind, '') <> ?2 \
             LIMIT 1",
            params![session_id, COMPLETION_CHECK_TURN_KIND],
            |r| r.get(0),
        )
        .optional()?;
    Ok(exists.is_some())
}

pub fn is_completion_check_turn_on_conn(
    conn: &Connection,
    session_id: &str,
    turn_id: &str,
) -> Result<bool, DbError> {
    let kind: Option<String> = conn
        .query_row(
            "SELECT kind FROM turns WHERE session_id = ?1 AND id = ?2 LIMIT 1",
            params![session_id, turn_id],
            |r| r.get(0),
        )
        .optional()?;
    Ok(kind.flatten().as_deref() == Some(COMPLETION_CHECK_TURN_KIND))
}

impl DeskDb {
    pub fn save_project_completion_checks(
        &self,
        data_dir: &Path,
        project_id: &str,
        enabled: bool,
        approved_hash: Option<&str>,
    ) -> Result<(CompletionCheckSetting, Vec<InterruptedCompletionCheck>), DbError> {
        let now = now_iso();
        let pid = project_id.to_string();
        let hash_owned = approved_hash.map(|s| s.trim().to_string());
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let mut settings = try_read_persisted_settings_json(data_dir)?;
                let prev = read_project_completion_checks_setting(&settings, &pid);
                let next_setting = if enabled {
                    let hash = hash_owned
                        .as_deref()
                        .filter(|s| !s.is_empty())
                        .ok_or_else(|| DbError::InvalidInput {
                            code: "invalid_completion_checks",
                            message: "approvedHash is required when enabled is true".to_string(),
                        })?;
                    CompletionCheckSetting {
                        enabled: true,
                        approved_hash: Some(hash.to_string()),
                        approved_at: Some(now.clone()),
                    }
                } else {
                    CompletionCheckSetting {
                        enabled: false,
                        approved_hash: None,
                        approved_at: None,
                    }
                };
                if !settings.is_object() {
                    settings = json!({});
                }
                let root = settings.as_object_mut().expect("settings root object");
                if !root.get("projects").is_some_and(Value::is_object) {
                    root.insert("projects".to_string(), Value::Object(Map::new()));
                }
                let projects = root
                    .get_mut("projects")
                    .and_then(Value::as_object_mut)
                    .expect("projects object");
                if !projects.get(&pid).is_some_and(Value::is_object) {
                    projects.insert(pid.clone(), Value::Object(Map::new()));
                }
                let entry = projects
                    .get_mut(&pid)
                    .and_then(Value::as_object_mut)
                    .expect("project entry object");
                entry.insert(
                    "completionChecks".to_string(),
                    json!({
                        "enabled": next_setting.enabled,
                        "approvedHash": next_setting.approved_hash,
                        "approvedAt": next_setting.approved_at,
                    }),
                );
                persist_settings_on_conn(tx, data_dir, &settings)?;
                let interrupted =
                    if !next_setting.enabled || prev.approved_hash != next_setting.approved_hash {
                        record_stop_for_project_on_conn(tx, &pid, STOP_APPROVAL_CHANGED, &now)?
                    } else {
                        Vec::new()
                    };
                Ok((next_setting, interrupted))
            })
        })
    }

    pub fn create_completion_check_chain(
        &self,
        input: CreateCompletionCheckChainInput<'_>,
    ) -> Result<Option<CompletionCheckChainRecord>, DbError> {
        let now = now_iso();
        let chain_id = format!("cc_{}", new_uuid().replace('-', ""));
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let estop_epoch = estop_epoch_on_conn(tx)?;
                let (state, status, reason, stopped_by, reported_at) = match input.initial_close {
                    None => (STATE_CHECK_PENDING, None, None, None, None),
                    Some((st, rs, sb)) => (STATE_REPORTED, Some(st), Some(rs), sb, Some(now.as_str())),
                };
                let last_result_json = serialize_last_result(&CompletionCheckLastResult::default())?;
                let inserted = tx.execute(
                    "INSERT OR IGNORE INTO completion_check_chains ( \
                     id, project_id, session_id, origin_turn_id, state, commands_hash, \
                     returned_count, last_return_code_fingerprint, last_return_failure_signature, \
                     estop_epoch, stopped_by, status, reason, check_pgid, last_result_json, \
                     created_at, updated_at, reported_at \
                     ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, 0, NULL, NULL, ?7, ?8, ?9, ?10, NULL, ?11, ?12, ?12, ?13)",
                    params![
                        chain_id,
                        input.project_id,
                        input.session_id,
                        input.origin_turn_id,
                        state,
                        input.commands_hash,
                        estop_epoch,
                        stopped_by,
                        status,
                        reason,
                        last_result_json,
                        now,
                        reported_at,
                    ],
                )?;
                if inserted == 0 {
                    return Ok(None);
                }
                if input.initial_close.is_none() {
                    let meta = CompletionCheckPendingMeta {
                        code_fingerprint: input.code_fingerprint.map(ToString::to_string),
                        origin_grant: input.origin_grant.to_string(),
                        origin_thread_id: input.origin_thread_id.to_string(),
                    };
                    set_policy_flag_on_tx(
                        tx,
                        &pending_meta_key(&chain_id),
                        &serde_json::to_string(&meta)?,
                        chrono::Utc::now().timestamp_millis(),
                    )?;
                }
                let chain = load_chain_on_conn(tx, &chain_id)?
                    .ok_or_else(|| DbError::NotFound {
                        code: "completion_check_not_found",
                        message: format!("Chain {chain_id} missing after insert"),
                    })?;
                let _ = upsert_completion_check_item_on_conn(
                    tx,
                    &chain,
                    Some(input.origin_thread_id),
                    &now,
                )?;
                Ok(Some(chain))
            })
        })
    }

    pub fn get_completion_check_chain(
        &self,
        chain_id: &str,
    ) -> Result<Option<CompletionCheckChainRecord>, DbError> {
        self.with_conn(|conn| load_chain_on_conn(conn, chain_id))
    }

    pub fn get_completion_check_pending_meta(
        &self,
        chain_id: &str,
    ) -> Result<Option<CompletionCheckPendingMeta>, DbError> {
        self.with_conn(|conn| {
            let raw: Option<String> = conn
                .query_row(
                    "SELECT value FROM desk_flags WHERE key = ?1 LIMIT 1",
                    [pending_meta_key(chain_id)],
                    |r| r.get(0),
                )
                .optional()?;
            Ok(raw.and_then(|s| serde_json::from_str(&s).ok()))
        })
    }

    pub fn get_open_completion_check_chain_for_session(
        &self,
        session_id: &str,
    ) -> Result<Option<CompletionCheckChainRecord>, DbError> {
        self.with_conn(|conn| {
            let sql = format!(
                "{CHAIN_SELECT} WHERE session_id = ?1 AND state <> 'reported' ORDER BY created_at DESC LIMIT 1"
            );
            conn.query_row(&sql, [session_id], row_to_chain)
                .optional()
                .map_err(DbError::from)
        })
    }

    pub fn get_open_completion_check_chain_for_auto_turn(
        &self,
        session_id: &str,
        turn_id: &str,
    ) -> Result<Option<CompletionCheckChainRecord>, DbError> {
        self.with_conn(|conn| {
            let sql = format!(
                "{CHAIN_SELECT} WHERE session_id = ?1 AND state IN ('retry_queued', 'retry_running') ORDER BY created_at DESC"
            );
            let mut stmt = conn.prepare(&sql)?;
            let chains: Vec<CompletionCheckChainRecord> = stmt
                .query_map([session_id], row_to_chain)?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(chains
                .into_iter()
                .find(|c| parse_last_result(c).auto_turn_ids.iter().any(|id| id == turn_id)))
        })
    }

    pub fn has_queued_user_turn(&self, session_id: &str) -> Result<bool, DbError> {
        self.with_conn(|conn| has_queued_user_turn_on_conn(conn, session_id))
    }

    pub fn is_completion_check_turn(
        &self,
        session_id: &str,
        turn_id: &str,
    ) -> Result<bool, DbError> {
        self.with_conn(|conn| is_completion_check_turn_on_conn(conn, session_id, turn_id))
    }

    pub fn list_pending_completion_check_chains(
        &self,
        project_id: &str,
    ) -> Result<Vec<CompletionCheckChainRecord>, DbError> {
        self.with_conn(|conn| {
            let sql = format!(
                "{CHAIN_SELECT} WHERE project_id = ?1 AND state = 'check_pending' ORDER BY created_at ASC"
            );
            let mut stmt = conn.prepare(&sql)?;
            stmt.query_map([project_id], row_to_chain)?
                .collect::<Result<Vec<_>, _>>()
                .map_err(DbError::from)
        })
    }

    pub fn list_open_completion_check_chains(&self) -> Result<Vec<CompletionCheckChainRecord>, DbError> {
        self.with_conn(|conn| {
            if !table_ready(conn)? {
                return Ok(Vec::new());
            }
            let sql = format!("{CHAIN_SELECT} WHERE state <> 'reported' ORDER BY created_at ASC");
            let mut stmt = conn.prepare(&sql)?;
            stmt.query_map([], row_to_chain)?
                .collect::<Result<Vec<_>, _>>()
                .map_err(DbError::from)
        })
    }

    pub fn try_start_completion_check(
        &self,
        chain_id: &str,
        blocker: Option<&str>,
    ) -> Result<TryStartCheckOutcome, DbError> {
        let now = now_iso();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let Some(chain) = load_chain_on_conn(tx, chain_id)? else {
                    return Ok(TryStartCheckOutcome::Stale);
                };
                if chain.state != STATE_CHECK_PENDING {
                    return Ok(TryStartCheckOutcome::Stale);
                }
                let stop_reason = chain.stopped_by.as_deref().or_else(|| {
                    let estop_now = is_estop_on_conn(tx).unwrap_or(true);
                    let epoch_now = estop_epoch_on_conn(tx).unwrap_or(-1);
                    if estop_now || epoch_now != chain.estop_epoch {
                        Some(STOP_ESTOP)
                    } else {
                        blocker
                    }
                });
                if let Some(sb) = stop_reason {
                    let status = close_status_for_chain(chain.returned_count);
                    let updated = tx.execute(
                        "UPDATE completion_check_chains \
                         SET state = 'reported', stopped_by = COALESCE(stopped_by, ?2), \
                             status = ?3, reason = 'stopped', check_pgid = NULL, \
                             updated_at = ?4, reported_at = ?4 \
                         WHERE id = ?1 AND state = 'check_pending'",
                        params![chain_id, sb, status, now],
                    )?;
                    if updated == 0 {
                        return Ok(TryStartCheckOutcome::Stale);
                    }
                    clear_pending_meta_on_conn(tx, chain_id)?;
                    let fresh = load_chain_on_conn(tx, chain_id)?.expect("closed chain");
                    let _ = upsert_completion_check_item_on_conn(tx, &fresh, None, &now)?;
                    return Ok(TryStartCheckOutcome::Closed(fresh));
                }
                let other_running: Option<i64> = tx
                    .query_row(
                        "SELECT 1 FROM completion_check_chains \
                         WHERE project_id = ?1 AND state = 'check_running' AND id <> ?2 LIMIT 1",
                        params![chain.project_id, chain_id],
                        |r| r.get(0),
                    )
                    .optional()?;
                if other_running.is_some() {
                    return Ok(TryStartCheckOutcome::Busy);
                }
                let updated = tx.execute(
                    "UPDATE completion_check_chains \
                     SET state = 'check_running', updated_at = ?2 \
                     WHERE id = ?1 AND state = 'check_pending' AND stopped_by IS NULL",
                    params![chain_id, now],
                )?;
                if updated == 0 {
                    return Ok(TryStartCheckOutcome::Stale);
                }
                let fresh = load_chain_on_conn(tx, chain_id)?.expect("running chain");
                let _ = upsert_completion_check_item_on_conn(tx, &fresh, None, &now)?;
                Ok(TryStartCheckOutcome::Started(fresh))
            })
        })
    }

    pub fn set_completion_check_pgid(
        &self,
        chain_id: &str,
        pgid: u32,
    ) -> Result<bool, DbError> {
        let now = now_iso();
        self.with_conn(|conn| {
            let updated = conn.execute(
                "UPDATE completion_check_chains \
                 SET check_pgid = ?2, updated_at = ?3 \
                 WHERE id = ?1 AND state = 'check_running'",
                params![chain_id, i64::from(pgid), now],
            )?;
            Ok(updated > 0)
        })
    }

    pub fn finish_completion_check_close(
        &self,
        chain_id: &str,
        expected_returned_count: i64,
        status: &str,
        reason: Option<&str>,
        stopped_by: Option<&str>,
        failures: Option<&[CompletionCheckFailureSummary]>,
    ) -> Result<Option<CompletionCheckChainRecord>, DbError> {
        let now = now_iso();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let Some(existing) = load_chain_on_conn(tx, chain_id)? else {
                    return Ok(None);
                };
                if existing.state != STATE_CHECK_RUNNING
                    || existing.returned_count != expected_returned_count
                {
                    return Ok(None);
                }
                let mut last = parse_last_result(&existing);
                if let Some(f) = failures {
                    last.failures = f.to_vec();
                }
                let last_json = serialize_last_result(&last)?;
                let updated = tx.execute(
                    "UPDATE completion_check_chains \
                     SET state = 'reported', status = ?3, reason = ?4, \
                         stopped_by = COALESCE(stopped_by, ?5), check_pgid = NULL, \
                         last_result_json = ?6, updated_at = ?7, reported_at = ?7 \
                     WHERE id = ?1 AND state = 'check_running' AND returned_count = ?2",
                    params![
                        chain_id,
                        expected_returned_count,
                        status,
                        reason,
                        stopped_by,
                        last_json,
                        now,
                    ],
                )?;
                if updated == 0 {
                    return Ok(None);
                }
                clear_pending_meta_on_conn(tx, chain_id)?;
                let fresh = load_chain_on_conn(tx, chain_id)?;
                if let Some(ref rec) = fresh {
                    let _ = upsert_completion_check_item_on_conn(tx, rec, None, &now)?;
                }
                Ok(fresh)
            })
        })
    }

    pub fn finish_completion_check_and_enqueue_retry(
        &self,
        input: EnqueueRetryTurnInput<'_>,
    ) -> Result<EnqueueRetryTurnOutcome, DbError> {
        let now = now_iso();
        let next_returned = input.expected_returned_count + 1;
        if next_returned > COMPLETION_CHECK_MAX_RETURNS {
            return Err(DbError::Conflict {
                code: "completion_check_limit_reached",
                message: "Completion check retry limit reached".to_string(),
            });
        }
        let dedup_key = format!("completion_check:{}:{next_returned}", input.chain_id);
        let auto_turn_id = new_uuid();
        let item_id = new_uuid();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let Some(existing) = load_chain_on_conn(tx, input.chain_id)? else {
                    return Ok(EnqueueRetryTurnOutcome::Stale);
                };
                if existing.state != STATE_CHECK_RUNNING
                    || existing.returned_count != input.expected_returned_count
                    || existing.stopped_by.is_some()
                {
                    return Ok(EnqueueRetryTurnOutcome::Stale);
                }
                let mut last = parse_last_result(&existing);
                last.failures = input.failures.to_vec();
                last.auto_turn_ids.push(auto_turn_id.clone());
                let last_json = serialize_last_result(&last)?;
                let updated = tx.execute(
                    "UPDATE completion_check_chains \
                     SET state = 'retry_queued', returned_count = ?3, \
                         last_return_code_fingerprint = ?4, \
                         last_return_failure_signature = ?5, \
                         check_pgid = NULL, last_result_json = ?6, updated_at = ?7 \
                     WHERE id = ?1 AND state = 'check_running' AND returned_count = ?2 \
                       AND stopped_by IS NULL",
                    params![
                        input.chain_id,
                        input.expected_returned_count,
                        next_returned,
                        input.code_fingerprint,
                        input.failure_signature,
                        last_json,
                        now,
                    ],
                )?;
                if updated == 0 {
                    return Ok(EnqueueRetryTurnOutcome::Stale);
                }
                tx.execute(
                    "INSERT OR IGNORE INTO threads (session_id, id, created_at) VALUES (?1, ?2, ?3)",
                    params![existing.session_id, input.origin_thread_id, now],
                )?;
                tx.execute(
                    "INSERT INTO turns (session_id, id, thread_id, status, started_at, kind) \
                     VALUES (?1, ?2, ?3, 'queued', ?4, ?5)",
                    params![
                        existing.session_id,
                        auto_turn_id,
                        input.origin_thread_id,
                        now,
                        COMPLETION_CHECK_TURN_KIND,
                    ],
                )?;
                let next_pos: i64 =
                    tx.query_row(NEXT_ITEM_POSITION_SQL, [&existing.session_id], |r| r.get(0))?;
                let user_item_json = json!({
                    "id": item_id,
                    "kind": "user_message",
                    "status": "completed",
                    "clientMessageId": dedup_key,
                    "input": {
                        "text": input.prompt,
                        "attachments": [],
                        "origin": COMPLETION_CHECK_USAGE_ORIGIN,
                    },
                });
                tx.execute(
                    "INSERT INTO items (session_id, id, thread_id, turn_id, position, kind, status, data, created_at, updated_at) \
                     VALUES (?1, ?2, ?3, ?4, ?5, 'user_message', 'completed', ?6, ?7, ?7)",
                    params![
                        existing.session_id,
                        item_id,
                        input.origin_thread_id,
                        auto_turn_id,
                        next_pos,
                        serde_json::to_string(&user_item_json)?,
                        now,
                    ],
                )?;
                let encoded_prov = format!("{}:0", input.origin_grant);
                set_policy_flag_on_tx(
                    tx,
                    &queued_provenance_key(&existing.session_id, &auto_turn_id),
                    &encoded_prov,
                    chrono::Utc::now().timestamp_millis(),
                )?;
                let fresh = load_chain_on_conn(tx, input.chain_id)?.expect("retry_queued chain");
                let _ = upsert_completion_check_item_on_conn(
                    tx,
                    &fresh,
                    Some(input.origin_thread_id),
                    &now,
                )?;
                Ok(EnqueueRetryTurnOutcome::Enqueued {
                    chain: fresh,
                    auto_turn_id,
                    dedup_key,
                })
            })
        })
    }

    pub fn try_start_completion_check_auto_turn(
        &self,
        chain_id: &str,
        auto_turn_id: &str,
        blocker: Option<&str>,
    ) -> Result<TryStartAutoTurnOutcome, DbError> {
        let now = now_iso();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let Some(chain) = load_chain_on_conn(tx, chain_id)? else {
                    return Ok(TryStartAutoTurnOutcome::Stale);
                };
                if chain.state != STATE_RETRY_QUEUED {
                    return Ok(TryStartAutoTurnOutcome::Stale);
                }
                let stop_reason = chain.stopped_by.as_deref().or_else(|| {
                    let estop_now = is_estop_on_conn(tx).unwrap_or(true);
                    let epoch_now = estop_epoch_on_conn(tx).unwrap_or(-1);
                    if estop_now || epoch_now != chain.estop_epoch {
                        Some(STOP_ESTOP)
                    } else {
                        blocker
                    }
                });
                if let Some(sb) = stop_reason {
                    let updated = tx.execute(
                        "UPDATE completion_check_chains \
                         SET state = 'reported', stopped_by = COALESCE(stopped_by, ?2), \
                             status = 'failed', reason = 'stopped', check_pgid = NULL, \
                             updated_at = ?3, reported_at = ?3 \
                         WHERE id = ?1 AND state = 'retry_queued'",
                        params![chain_id, sb, now],
                    )?;
                    if updated == 0 {
                        return Ok(TryStartAutoTurnOutcome::Stale);
                    }
                    delete_queued_completion_check_turns_on_conn(tx, &chain.session_id)?;
                    clear_pending_meta_on_conn(tx, chain_id)?;
                    let fresh = load_chain_on_conn(tx, chain_id)?.expect("closed chain");
                    let _ = upsert_completion_check_item_on_conn(tx, &fresh, None, &now)?;
                    return Ok(TryStartAutoTurnOutcome::Closed(fresh));
                }
                let updated = tx.execute(
                    "UPDATE completion_check_chains \
                     SET state = 'retry_running', updated_at = ?2 \
                     WHERE id = ?1 AND state = 'retry_queued' AND stopped_by IS NULL",
                    params![chain_id, now],
                )?;
                if updated == 0 {
                    return Ok(TryStartAutoTurnOutcome::Stale);
                }
                let _ = auto_turn_id;
                let fresh = load_chain_on_conn(tx, chain_id)?.expect("retry_running chain");
                let _ = upsert_completion_check_item_on_conn(tx, &fresh, None, &now)?;
                Ok(TryStartAutoTurnOutcome::Started(fresh))
            })
        })
    }

    pub fn finish_completion_check_auto_turn(
        &self,
        chain_id: &str,
        changed: bool,
        new_code_fingerprint: Option<&str>,
        origin_grant: &str,
        origin_thread_id: &str,
    ) -> Result<Option<CompletionCheckChainRecord>, DbError> {
        let now = now_iso();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let Some(chain) = load_chain_on_conn(tx, chain_id)? else {
                    return Ok(None);
                };
                if chain.state != STATE_RETRY_RUNNING {
                    return Ok(None);
                }
                let stop_reason = chain.stopped_by.as_deref().or_else(|| {
                    let estop_now = is_estop_on_conn(tx).unwrap_or(true);
                    let epoch_now = estop_epoch_on_conn(tx).unwrap_or(-1);
                    if estop_now || epoch_now != chain.estop_epoch {
                        Some(STOP_ESTOP)
                    } else {
                        None
                    }
                });
                if let Some(sb) = stop_reason {
                    tx.execute(
                        "UPDATE completion_check_chains \
                         SET state = 'reported', stopped_by = COALESCE(stopped_by, ?2), \
                             status = 'failed', reason = 'stopped', updated_at = ?3, reported_at = ?3 \
                         WHERE id = ?1 AND state = 'retry_running'",
                        params![chain_id, sb, now],
                    )?;
                    clear_pending_meta_on_conn(tx, chain_id)?;
                } else if !changed {
                    tx.execute(
                        "UPDATE completion_check_chains \
                         SET state = 'reported', status = 'failed', reason = 'no_progress', \
                             updated_at = ?2, reported_at = ?2 \
                         WHERE id = ?1 AND state = 'retry_running'",
                        params![chain_id, now],
                    )?;
                    clear_pending_meta_on_conn(tx, chain_id)?;
                } else {
                    tx.execute(
                        "UPDATE completion_check_chains \
                         SET state = 'check_pending', updated_at = ?2 \
                         WHERE id = ?1 AND state = 'retry_running' AND stopped_by IS NULL",
                        params![chain_id, now],
                    )?;
                    let meta = CompletionCheckPendingMeta {
                        code_fingerprint: new_code_fingerprint.map(ToString::to_string),
                        origin_grant: origin_grant.to_string(),
                        origin_thread_id: origin_thread_id.to_string(),
                    };
                    set_policy_flag_on_tx(
                        tx,
                        &pending_meta_key(chain_id),
                        &serde_json::to_string(&meta)?,
                        chrono::Utc::now().timestamp_millis(),
                    )?;
                }
                let fresh = load_chain_on_conn(tx, chain_id)?;
                if let Some(ref rec) = fresh {
                    let _ = upsert_completion_check_item_on_conn(tx, rec, Some(origin_thread_id), &now)?;
                }
                Ok(fresh)
            })
        })
    }

    pub fn reconcile_completion_checks_on_boot(&self) -> Result<BootReconcileReport, DbError> {
        let now = now_iso();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                if !table_ready(tx)? {
                    return Ok(BootReconcileReport {
                        orphan_pgids: Vec::new(),
                        pending_chains: Vec::new(),
                        interrupted_chains: Vec::new(),
                    });
                }
                let sql = format!("{CHAIN_SELECT} WHERE state <> 'reported' ORDER BY created_at ASC");
                let mut stmt = tx.prepare(&sql)?;
                let open: Vec<CompletionCheckChainRecord> = stmt
                    .query_map([], row_to_chain)?
                    .collect::<Result<Vec<_>, _>>()?;
                drop(stmt);

                let mut orphan_pgids = Vec::new();
                let mut pending_chains = Vec::new();
                let mut interrupted_chains = Vec::new();

                for chain in open {
                    if let Some(ref sb) = chain.stopped_by {
                        if let Some(pgid) = chain
                            .check_pgid
                            .and_then(|v| u32::try_from(v).ok())
                            .filter(|&v| v > 0)
                        {
                            orphan_pgids.push(pgid);
                        }
                        let status = close_status_for_chain(chain.returned_count);
                        tx.execute(
                            "UPDATE completion_check_chains \
                             SET state = 'reported', status = ?2, reason = 'stopped', \
                                 stopped_by = ?3, check_pgid = NULL, updated_at = ?4, reported_at = ?4 \
                             WHERE id = ?1 AND state <> 'reported'",
                            params![chain.id, status, sb, now],
                        )?;
                        if chain.state == STATE_RETRY_QUEUED {
                            delete_queued_completion_check_turns_on_conn(tx, &chain.session_id)?;
                        }
                        clear_pending_meta_on_conn(tx, &chain.id)?;
                        if let Some(fresh) = load_chain_on_conn(tx, &chain.id)? {
                            let _ = upsert_completion_check_item_on_conn(tx, &fresh, None, &now)?;
                            interrupted_chains.push(fresh);
                        }
                        continue;
                    }
                    match chain.state.as_str() {
                        STATE_CHECK_RUNNING => {
                            if let Some(pgid) = chain
                                .check_pgid
                                .and_then(|v| u32::try_from(v).ok())
                                .filter(|&v| v > 0)
                            {
                                orphan_pgids.push(pgid);
                            }
                            tx.execute(
                                "UPDATE completion_check_chains \
                                 SET state = 'check_pending', check_pgid = NULL, updated_at = ?2 \
                                 WHERE id = ?1 AND state = 'check_running'",
                                params![chain.id, now],
                            )?;
                            if let Some(fresh) = load_chain_on_conn(tx, &chain.id)? {
                                let _ = upsert_completion_check_item_on_conn(tx, &fresh, None, &now)?;
                                pending_chains.push(fresh);
                            }
                        }
                        STATE_CHECK_PENDING => {
                            pending_chains.push(chain);
                        }
                        STATE_RETRY_QUEUED => {}
                        STATE_RETRY_RUNNING => {
                            tx.execute(
                                "UPDATE completion_check_chains \
                                 SET state = 'reported', status = 'failed', reason = 'interrupted', \
                                     check_pgid = NULL, updated_at = ?2, reported_at = ?2 \
                                 WHERE id = ?1 AND state = 'retry_running'",
                                params![chain.id, now],
                            )?;
                            clear_pending_meta_on_conn(tx, &chain.id)?;
                            if let Some(fresh) = load_chain_on_conn(tx, &chain.id)? {
                                let _ = upsert_completion_check_item_on_conn(tx, &fresh, None, &now)?;
                                interrupted_chains.push(fresh);
                            }
                        }
                        _ => {}
                    }
                }
                Ok(BootReconcileReport {
                    orphan_pgids,
                    pending_chains,
                    interrupted_chains,
                })
            })
        })
    }

    pub fn record_completion_check_stop_for_project(
        &self,
        project_id: &str,
        stopped_by: &str,
    ) -> Result<Vec<InterruptedCompletionCheck>, DbError> {
        let now = now_iso();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                record_stop_for_project_on_conn(tx, project_id, stopped_by, &now)
            })
        })
    }

    pub fn completion_check_usage_summary(
        &self,
        session_id: &str,
    ) -> Result<CompletionCheckUsageSummary, DbError> {
        self.with_conn(|conn| {
            let row = conn.query_row(
                "SELECT COUNT(*), \
                 COALESCE(SUM(input_tokens), 0), \
                 COALESCE(SUM(output_tokens), 0), \
                 COALESCE(SUM(cache_read_tokens), 0), \
                 COALESCE(SUM(cache_write_tokens), 0), \
                 COALESCE(SUM(reasoning_tokens), 0), \
                 COALESCE(SUM(COALESCE(reported_cost_usd, 0.0)), 0.0) \
                 FROM usage_ledger WHERE session_id = ?1 AND turn_kind = ?2",
                params![session_id, COMPLETION_CHECK_USAGE_ORIGIN],
                |r| {
                    Ok(CompletionCheckUsageSummary {
                        origin: COMPLETION_CHECK_USAGE_ORIGIN.to_string(),
                        turns: r.get(0)?,
                        input_tokens: r.get(1)?,
                        output_tokens: r.get(2)?,
                        cache_read_tokens: r.get(3)?,
                        cache_write_tokens: r.get(4)?,
                        reasoning_tokens: r.get(5)?,
                        reported_cost_usd: r.get(6)?,
                    })
                },
            )?;
            Ok(row)
        })
    }
}
