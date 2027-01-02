use std::path::Path;

use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::human_checks::is_code_confirmed_by_human_on_conn;
use crate::migrate::{DbError, DeskDb};
use crate::models::{SessionCheckUsageSummary, SessionRecord, serialize_session_record_value};
use crate::project_config::{CHECK_DEFAULT_TIMEOUT_SEC, ProjectCheckConfig};
use crate::read::{
    ModelPriceRate, TurnCostInput, UsageDateRange, UsageSample, add_usage, empty_totals,
    finalize_summary, get_session_on_conn, parse_ledger_ts_utc, resolve_turn_cost_details,
    uncached_ledger_input,
};
use crate::settings::is_provider_disabled;
use crate::write::{
    append_event_on_conn, new_uuid, now_iso, persist_guarded_settings_on_conn,
    set_policy_flag_on_tx, sha256_lower_hex, with_write_tx,
};
use crate::write_bots::{estop_epoch_on_conn, is_estop_on_conn};
use crate::write_sessions::{NEXT_ITEM_POSITION_SQL, record_delivered_input};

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
pub const STOP_POLICY_DENIED: &str = "policy_denied";
pub const STOP_APPROVAL_CHANGED: &str = "approval_changed";
pub const STOP_FEATURE_DISABLED: &str = "feature_disabled";

pub const BEHAVIOR_CONFIRMED: &str = "confirmed";
pub const BEHAVIOR_UNCONFIRMED: &str = "unconfirmed";

pub const DETAIL_ESTOP_ACTIVE: &str = "estop_active";
pub const DETAIL_UNATTENDED_WRITE_UNAVAILABLE: &str = "unattended_write_unavailable";
pub const DETAIL_AUTO_RETRY_OFF: &str = "auto_retry_off";
pub const DETAIL_QUEUED_TURN_MISSING: &str = "queued_turn_missing";
pub const DETAIL_CHECK_GROUP_UNVERIFIED: &str = "check_group_unverified";

const SESSION_CHECK_ROUNDS_INPUT_MAX: i64 = 10;
const QUEUED_TURN_PROVENANCE_PREFIX: &str = "queued_turn_prov:";
const PENDING_META_FLAG_PREFIX: &str = "completion_check_meta:";

const CHAIN_SELECT: &str = "SELECT id, project_id, session_id, origin_turn_id, state, \
    commands_hash, returned_count, last_return_code_fingerprint, last_return_failure_signature, \
    estop_epoch, origin_elevation_grant, origin_autonomy, stopped_by, stop_detail, \
    auto_turn_ids_json, status, reason, \
    check_pgid, check_boot_id, check_leader_lstart, check_restore_generation, \
    check_unverified_since, last_result_json, created_at, updated_at, reported_at \
    FROM completion_check_chains";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StoredCheckProcessIdentity {
    pub pgid: u32,
    pub boot_id: String,
    pub leader_lstart: String,
    pub restore_generation: String,
}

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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code_fingerprint: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code_state: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub code_outdated: bool,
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
    pub origin_elevation_grant: String,
    pub origin_autonomy: String,
    pub stopped_by: Option<String>,
    pub stop_detail: Option<String>,
    pub auto_turn_ids_json: String,
    pub status: Option<String>,
    pub reason: Option<String>,
    pub check_pgid: Option<i64>,
    pub check_boot_id: Option<String>,
    pub check_leader_lstart: Option<String>,
    pub check_restore_generation: Option<String>,
    pub check_unverified_since: Option<String>,
    pub last_result_json: Option<String>,
    pub created_at: String,
    pub updated_at: String,
    pub reported_at: Option<String>,
}

impl CompletionCheckChainRecord {
    pub fn stored_process_identity(&self) -> Option<StoredCheckProcessIdentity> {
        let pgid = u32::try_from(self.check_pgid?).ok().filter(|&v| v > 1)?;
        Some(StoredCheckProcessIdentity {
            pgid,
            boot_id: self.check_boot_id.clone()?,
            leader_lstart: self.check_leader_lstart.clone()?,
            restore_generation: self.check_restore_generation.clone()?,
        })
    }

    pub fn auto_turn_ids(&self) -> Vec<String> {
        serde_json::from_str::<Vec<String>>(&self.auto_turn_ids_json).unwrap_or_default()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CompletionCheckPendingMeta {
    pub code_fingerprint: Option<String>,
    pub origin_thread_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InterruptedCompletionCheck {
    pub chain_id: String,
    pub session_id: String,
    pub project_id: String,
    pub identity: Option<StoredCheckProcessIdentity>,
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
    pub origin_elevation_grant: &'a str,
    pub origin_autonomy: &'a str,
    pub initial_close: Option<(
        &'static str,
        &'static str,
        Option<&'static str>,
        Option<&'static str>,
    )>,
}

#[derive(Debug, Clone)]
pub struct EnqueueRetryTurnInput<'a> {
    pub chain_id: &'a str,
    pub expected_returned_count: i64,
    pub code_fingerprint: &'a str,
    pub stable_code_fingerprint: Option<&'a str>,
    pub failure_signature: &'a str,
    pub failures: &'a [CompletionCheckFailureSummary],
    pub prompt: &'a str,
    pub origin_thread_id: &'a str,
    pub origin_elevation_grant: &'a str,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EnqueueRetryTurnOutcome {
    Enqueued {
        auto_turn_id: String,
        dedup_key: String,
    },
    Stale,
}

#[derive(Debug, Clone, Copy)]
pub struct CompletionCheckClose<'a> {
    pub status: &'a str,
    pub reason: Option<&'a str>,
    pub stopped_by: Option<&'a str>,
    pub stop_detail: Option<&'a str>,
    pub failures: Option<&'a [CompletionCheckFailureSummary]>,
    pub code_fingerprint: Option<&'a str>,
    pub code_state: Option<&'a str>,
}

impl<'a> CompletionCheckClose<'a> {
    pub fn passed() -> Self {
        Self {
            status: STATUS_PASSED,
            reason: None,
            stopped_by: None,
            stop_detail: None,
            failures: Some(&[]),
            code_fingerprint: None,
            code_state: None,
        }
    }

    pub fn unfinished(chain: &CompletionCheckChainRecord, reason: &'a str) -> Self {
        Self {
            status: close_status_for_chain(chain.returned_count),
            reason: Some(reason),
            stopped_by: None,
            stop_detail: None,
            failures: None,
            code_fingerprint: None,
            code_state: None,
        }
    }

    pub fn stopped(
        chain: &CompletionCheckChainRecord,
        stopped_by: &'a str,
        stop_detail: &'a str,
    ) -> Self {
        Self {
            stopped_by: Some(stopped_by),
            stop_detail: Some(stop_detail),
            ..Self::unfinished(chain, REASON_STOPPED)
        }
    }

    pub fn failed(reason: &'a str, failures: &'a [CompletionCheckFailureSummary]) -> Self {
        Self {
            status: STATUS_FAILED,
            reason: Some(reason),
            stopped_by: None,
            stop_detail: None,
            failures: Some(failures),
            code_fingerprint: None,
            code_state: None,
        }
    }

    pub fn with_code_fingerprint(mut self, code_fingerprint: Option<&'a str>) -> Self {
        self.code_fingerprint = code_fingerprint;
        self
    }

    pub fn with_code_state(mut self, code_state: Option<&'a str>) -> Self {
        self.code_state = code_state;
        self
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TryStartCheckOutcome {
    Started(CompletionCheckChainRecord),
    Closed(CompletionCheckChainRecord),
    Busy,
    UnverifiedBlocked {
        blocker_chain_id: String,
        project_id: String,
        unverified_since: Option<String>,
    },
    Stale,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AutoTurnGate<'a> {
    Allow,
    Stop {
        stopped_by: &'a str,
        stop_detail: Option<&'a str>,
    },
    RetryUnavailable {
        stop_detail: &'a str,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AutoTurnEnd<'a> {
    Changed { code_fingerprint: &'a str },
    Unchanged,
    FingerprintUnavailable,
    NotCompleted,
}

impl<'a> AutoTurnEnd<'a> {
    fn close_reason(self) -> Option<&'static str> {
        match self {
            Self::Changed { .. } => None,
            Self::Unchanged => Some(REASON_NO_PROGRESS),
            Self::FingerprintUnavailable => Some(REASON_CHECK_ERROR),
            Self::NotCompleted => Some(REASON_INTERRUPTED),
        }
    }

    fn code_fingerprint(self) -> Option<&'a str> {
        match self {
            Self::Changed { code_fingerprint } => Some(code_fingerprint),
            Self::Unchanged | Self::FingerprintUnavailable | Self::NotCompleted => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TryStartAutoTurnOutcome {
    Started {
        chain: CompletionCheckChainRecord,
        turn_id: String,
        thread_id: String,
        prompt: String,
    },
    Closed(CompletionCheckChainRecord),
    Stale,
}

#[derive(Debug, Clone)]
pub struct QueuedAutoTurnRecovery {
    pub chain: CompletionCheckChainRecord,
    pub turn_id: String,
    pub thread_id: String,
    pub prompt: String,
}

#[derive(Debug, Clone)]
pub struct BootReconcileReport {
    pub current_restore_generation: String,
    pub orphan_chains: Vec<CompletionCheckChainRecord>,
    pub pending_chains: Vec<CompletionCheckChainRecord>,
    pub queued_recoveries: Vec<QueuedAutoTurnRecovery>,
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
        origin_elevation_grant: row.get(10)?,
        origin_autonomy: row.get(11)?,
        stopped_by: row.get(12)?,
        stop_detail: row.get(13)?,
        auto_turn_ids_json: row.get(14)?,
        status: row.get(15)?,
        reason: row.get(16)?,
        check_pgid: row.get(17)?,
        check_boot_id: row.get(18)?,
        check_leader_lstart: row.get(19)?,
        check_restore_generation: row.get(20)?,
        check_unverified_since: row.get(21)?,
        last_result_json: row.get(22)?,
        created_at: row.get(23)?,
        updated_at: row.get(24)?,
        reported_at: row.get(25)?,
    })
}

fn pending_meta_key(chain_id: &str) -> String {
    format!("{PENDING_META_FLAG_PREFIX}{chain_id}")
}

fn queued_provenance_key(session_id: &str, turn_id: &str) -> String {
    format!("{QUEUED_TURN_PROVENANCE_PREFIX}{session_id}:{turn_id}")
}

fn normalize_origin_grant(raw: &str) -> &'static str {
    match raw.trim() {
        "request_body" => "request_body",
        "mobile_standard" => "mobile_standard",
        "bot_or_session_token" => "bot_or_session_token",
        "owner" => "owner",
        _ => "absent",
    }
}

fn normalize_origin_autonomy(raw: &str) -> &'static str {
    match raw.trim() {
        "supervised" => "supervised",
        "auto" => "auto",
        "full" => "full",
        _ => "read_only",
    }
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
    let encoded = serde_json::to_string(&json!([source, items])).unwrap_or_default();
    sha256_lower_hex(encoded.as_bytes())
}

pub use af_desk_db_core::validate_completion_checks_setting;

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
    let stop_detail_val = if matches!(
        chain.reason.as_deref(),
        Some(REASON_STOPPED | REASON_RETRY_UNAVAILABLE | REASON_INTERRUPTED)
    ) || (chain.state != STATE_REPORTED
        && chain.stop_detail.as_deref() == Some(DETAIL_CHECK_GROUP_UNVERIFIED))
    {
        chain
            .stop_detail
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
        "stopDetail": stop_detail_val,
        "behaviorCheck": (chain.state == STATE_REPORTED).then_some(BEHAVIOR_UNCONFIRMED),
        "returnedCount": chain.returned_count,
        "maxReturns": COMPLETION_CHECK_MAX_RETURNS,
        "commandsHash": chain.commands_hash,
        "failures": last.failures,
        "autoTurnIds": chain.auto_turn_ids(),
        "updatedAt": chain.updated_at,
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SessionRetryChoice {
    pub until_pass: bool,
    pub max_returns: i64,
}

pub(crate) use af_desk_db_sessions::session_read::read_session_checks;

pub fn session_retry_choice(checks: Option<&Value>) -> SessionRetryChoice {
    let Some(checks) = checks.filter(|v| !v.is_null()) else {
        return SessionRetryChoice {
            until_pass: true,
            max_returns: COMPLETION_CHECK_MAX_RETURNS,
        };
    };
    SessionRetryChoice {
        until_pass: checks["untilPass"].as_bool().unwrap_or(false),
        max_returns: checks["maxRounds"]
            .as_i64()
            .unwrap_or(1)
            .clamp(1, COMPLETION_CHECK_MAX_RETURNS),
    }
}

pub fn can_session_run_checks(session: &SessionRecord) -> bool {
    !session.is_af_bound()
        && session.automation_run_id.is_none()
        && matches!(session.role.as_str(), "agent" | "worker")
        && !session.id.starts_with("bot:")
        && session
            .project_id
            .as_deref()
            .is_some_and(|p| !p.trim().is_empty())
        && !matches!(
            session.started_by.get("kind").and_then(Value::as_str),
            Some("automation" | "workflow" | "routine" | "bot" | "pm" | "orchestrator")
        )
}

fn session_checks_json(commands: &Value, choice: SessionRetryChoice) -> Value {
    json!({
        "commands": commands,
        "untilPass": choice.until_pass,
        "maxRounds": choice.max_returns,
    })
}

fn shown_commands(checks: Option<&Value>) -> Value {
    checks
        .map(|c| &c["commands"])
        .filter(|c| c.is_array())
        .cloned()
        .unwrap_or_else(|| json!([]))
}

fn invalid_session_checks(message: &str) -> DbError {
    DbError::InvalidInput {
        code: "invalid_session_checks",
        message: message.to_string(),
    }
}

fn apply_session_checks_input(
    stored: Option<&Value>,
    input: &Value,
) -> Result<Option<Value>, DbError> {
    let until_pass = input.get("untilChecksPass").filter(|v| !v.is_null());
    let rounds = input.get("checkRounds").filter(|v| !v.is_null());
    if until_pass.is_none() && rounds.is_none() {
        return Ok(None);
    }
    let mut choice = session_retry_choice(stored);
    if let Some(raw) = until_pass {
        choice.until_pass = raw
            .as_bool()
            .ok_or_else(|| invalid_session_checks("untilChecksPass must be true or false"))?;
    }
    if let Some(raw) = rounds {
        choice.max_returns = raw
            .as_i64()
            .filter(|n| (1..=SESSION_CHECK_ROUNDS_INPUT_MAX).contains(n))
            .ok_or_else(|| invalid_session_checks("checkRounds must be an integer from 1 to 10"))?
            .min(COMPLETION_CHECK_MAX_RETURNS);
    }
    Ok(Some(session_checks_json(&shown_commands(stored), choice)))
}

fn write_session_checks_on_conn(
    conn: &Connection,
    session_id: &str,
    checks: &Value,
) -> Result<(), DbError> {
    conn.execute(
        "UPDATE sessions SET checks = ?2 WHERE id = ?1",
        params![session_id, serde_json::to_string(checks)?],
    )?;
    Ok(())
}

pub(crate) fn store_session_checks_input_on_conn(
    conn: &Connection,
    session: SessionRecord,
    input: &Value,
) -> Result<SessionRecord, DbError> {
    if !can_session_run_checks(&session) {
        return Ok(session);
    }
    let Some(next) = apply_session_checks_input(session.checks.as_ref(), input)? else {
        return Ok(session);
    };
    write_session_checks_on_conn(conn, &session.id, &next)?;
    get_session_on_conn(conn, &session.id)
}

pub(crate) fn start_session_checks_on_conn(
    conn: &Connection,
    mut session: SessionRecord,
    input: &Value,
) -> Result<SessionRecord, DbError> {
    let source_checks = session
        .forked_from
        .as_ref()
        .and_then(|origin| origin["sessionId"].as_str())
        .filter(|_| can_session_run_checks(&session))
        .and_then(|id| get_session_on_conn(conn, id).ok())
        .filter(|source| source.project_id == session.project_id)
        .and_then(|source| source.checks);
    if let Some(checks) = source_checks {
        let inherited = session_checks_json(&json!([]), session_retry_choice(Some(&checks)));
        write_session_checks_on_conn(conn, &session.id, &inherited)?;
        session.checks = Some(inherited);
    }
    store_session_checks_input_on_conn(conn, session, input)
}

fn show_check_commands_on_conn(
    conn: &Connection,
    session: SessionRecord,
    commands: &Value,
) -> Result<SessionRecord, DbError> {
    let nothing_to_show = commands.as_array().is_none_or(Vec::is_empty);
    if !can_session_run_checks(&session)
        || shown_commands(session.checks.as_ref()) == *commands
        || (session.checks.is_none() && nothing_to_show)
    {
        return Ok(session);
    }
    let choice = session_retry_choice(session.checks.as_ref());
    write_session_checks_on_conn(conn, &session.id, &session_checks_json(commands, choice))?;
    record_session_updated_on_conn(conn, &session.id)?;
    get_session_on_conn(conn, &session.id)
}

fn check_turn_usage_on_conn(
    conn: &Connection,
    session_id: &str,
) -> Result<Vec<CheckTurnUsage>, DbError> {
    let mut stmt = conn.prepare(
        "WITH auto(turn_id, at) AS ( \
             SELECT id, started_at FROM turns \
             WHERE session_id = ?1 AND kind = ?2 AND status <> 'queued' \
             UNION \
             SELECT l.turn_id, l.ts FROM usage_ledger AS l \
             WHERE l.session_id = ?1 AND l.turn_kind = ?2 \
               AND NOT EXISTS (SELECT 1 FROM turns AS t \
                               WHERE t.session_id = ?1 AND t.id = l.turn_id AND t.kind = ?2) \
         ) \
         SELECT COALESCE(l.ts, auto.at), l.turn_id IS NOT NULL AND COALESCE(l.tokens_observed, 1) <> 0, \
                COALESCE(l.provider, ''), COALESCE(l.model, ''), \
                COALESCE(l.input_tokens, 0), COALESCE(l.output_tokens, 0), \
                COALESCE(l.cache_read_tokens, 0), COALESCE(l.cache_write_tokens, 0), \
                COALESCE(l.cache_write_5m_tokens, 0), COALESCE(l.cache_write_1h_tokens, 0), \
                COALESCE(l.reasoning_tokens, 0), l.reported_cost_usd \
         FROM auto LEFT JOIN usage_ledger AS l \
           ON l.session_id = ?1 AND l.turn_id = auto.turn_id",
    )?;
    let rows = stmt
        .query_map(params![session_id, COMPLETION_CHECK_TURN_KIND], |r| {
            Ok(CheckTurnUsage {
                at: r.get(0)?,
                observed: r.get(1)?,
                provider: r.get(2)?,
                model: r.get(3)?,
                input: r.get(4)?,
                output: r.get(5)?,
                cache_read: r.get(6)?,
                cache_write: r.get(7)?,
                cache_write_5m: r.get(8)?,
                cache_write_1h: r.get(9)?,
                reasoning: r.get(10)?,
                reported_cost_usd: r.get(11)?,
            })
        })?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(rows)
}

struct CheckTurnUsage {
    at: String,
    observed: bool,
    provider: String,
    model: String,
    input: i64,
    output: i64,
    cache_read: i64,
    cache_write: i64,
    cache_write_5m: i64,
    cache_write_1h: i64,
    reasoning: i64,
    reported_cost_usd: Option<f64>,
}

pub(crate) fn session_check_usage_on_conn(
    conn: &Connection,
    session_id: &str,
    range: &UsageDateRange,
    overrides: &[ModelPriceRate],
) -> Result<Option<SessionCheckUsageSummary>, DbError> {
    if !table_ready(conn)? {
        return Ok(None);
    }
    let mut totals = empty_totals();
    let mut unknown_turns = 0;
    for turn in check_turn_usage_on_conn(conn, session_id)? {
        let is_outside = parse_ledger_ts_utc(&turn.at).is_none_or(|at| !range.contains(at));
        if range.has_bounds() && is_outside {
            continue;
        }
        if !turn.observed {
            unknown_turns += 1;
            continue;
        }
        let input = uncached_ledger_input(&turn.provider, turn.input, turn.cache_write);
        let (cost, cost_source) = resolve_turn_cost_details(
            &TurnCostInput {
                provider: &turn.provider,
                model: &turn.model,
                input_tokens: input,
                output_tokens: turn.output,
                cache_read_tokens: turn.cache_read,
                cache_write_tokens: turn.cache_write,
                cache_write_5m_tokens: turn.cache_write_5m,
                cache_write_1h_tokens: turn.cache_write_1h,
                reasoning_tokens: turn.reasoning,
                reported_cost_usd: turn.reported_cost_usd,
            },
            overrides,
        );
        add_usage(
            &mut totals,
            &UsageSample {
                provider: &turn.provider,
                inp: input,
                outp: turn.output,
                cr: turn.cache_read,
                cw: turn.cache_write,
                reas: turn.reasoning,
                tokens_observed: turn.observed,
                cost,
                cost_source,
            },
        );
    }
    let known_turns = totals.turns;
    if known_turns + unknown_turns == 0 {
        return Ok(None);
    }
    finalize_summary(&mut totals, usize::from(known_turns > 0));
    let usage_status = match (known_turns, unknown_turns) {
        (0, _) => "unknown",
        (_, 0) => "observed",
        _ => "partial",
    };
    Ok(Some(SessionCheckUsageSummary {
        turns: known_turns + unknown_turns,
        unknown_turns,
        usage_status: usage_status.to_string(),
        totals: (known_turns > 0).then_some(totals),
    }))
}

pub(crate) fn table_ready(conn: &Connection) -> Result<bool, DbError> {
    let exists: Option<i64> = conn
        .query_row(
            "SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'completion_check_chains' LIMIT 1",
            [],
            |r| r.get(0),
        )
        .optional()?;
    Ok(exists.is_some())
}

fn read_post_restore_generation_on_conn(conn: &Connection) -> Result<String, DbError> {
    let val: Option<String> = conn
        .query_row(
            "SELECT value FROM desk_flags WHERE key = 'post_restore_generation' LIMIT 1",
            [],
            |r| r.get(0),
        )
        .optional()?;
    Ok(val.unwrap_or_default())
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

fn require_chain_on_conn(
    conn: &Connection,
    chain_id: &str,
) -> Result<CompletionCheckChainRecord, DbError> {
    load_chain_on_conn(conn, chain_id)?.ok_or_else(|| DbError::NotFound {
        code: "completion_check_not_found",
        message: format!("Completion check {chain_id} not found"),
    })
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

fn is_behavior_confirmed_on_conn(
    conn: &Connection,
    chain: &CompletionCheckChainRecord,
) -> Result<bool, DbError> {
    if chain.state != STATE_REPORTED {
        return Ok(false);
    }
    match parse_last_result(chain) {
        CompletionCheckLastResult {
            code_state: Some(code_state),
            code_outdated: false,
            ..
        } => is_code_confirmed_by_human_on_conn(conn, &chain.session_id, &code_state),
        _ => Ok(false),
    }
}

#[derive(Debug, Clone, Copy)]
pub(crate) enum CurrentCode<'a> {
    State(Option<&'a str>),
    Fingerprint(Option<&'a str>),
}

fn checked_chains_on_conn(
    conn: &Connection,
    session_id: &str,
) -> Result<Vec<CompletionCheckChainRecord>, DbError> {
    let mut stmt = conn.prepare(&format!(
        "{CHAIN_SELECT} WHERE session_id = ?1 AND state = 'reported' \
         AND CASE WHEN json_valid(last_result_json) \
             THEN json_extract(last_result_json, '$.codeState') END IS NOT NULL"
    ))?;
    Ok(stmt
        .query_map([session_id], row_to_chain)?
        .collect::<Result<_, _>>()?)
}

fn resend_changed_behavior_on_conn(
    conn: &Connection,
    chain: &CompletionCheckChainRecord,
    now: &str,
) -> Result<(), DbError> {
    let shown: Option<String> = conn
        .query_row(
            "SELECT json_extract(data, '$.behaviorCheck') FROM items WHERE session_id = ?1 AND id = ?2",
            params![chain.session_id, chain.id],
            |r| r.get(0),
        )
        .optional()?
        .flatten();
    let is_shown_confirmed = shown.as_deref() == Some(BEHAVIOR_CONFIRMED);
    if is_shown_confirmed != is_behavior_confirmed_on_conn(conn, chain)? {
        upsert_completion_check_item_on_conn(conn, chain, None, now)?;
    }
    Ok(())
}

pub(crate) fn refresh_behavior_on_conn(
    conn: &Connection,
    session_id: &str,
    now: &str,
) -> Result<(), DbError> {
    for chain in checked_chains_on_conn(conn, session_id)? {
        resend_changed_behavior_on_conn(conn, &chain, now)?;
    }
    Ok(())
}

pub(crate) fn track_current_code_on_conn(
    conn: &Connection,
    session_id: &str,
    current: CurrentCode<'_>,
    now: &str,
) -> Result<(), DbError> {
    for mut chain in checked_chains_on_conn(conn, session_id)? {
        let mut last = parse_last_result(&chain);
        let code_outdated = match current {
            CurrentCode::State(state) => last.code_state.as_deref() != state,
            CurrentCode::Fingerprint(fingerprint) => {
                last.code_outdated
                    || fingerprint.is_none()
                    || last.code_fingerprint.as_deref() != fingerprint
            }
        };
        if code_outdated != last.code_outdated {
            last.code_outdated = code_outdated;
            let last_json = serde_json::to_string(&last)?;
            conn.execute(
                "UPDATE completion_check_chains SET last_result_json = ?2 WHERE id = ?1",
                params![chain.id, last_json],
            )?;
            chain.last_result_json = Some(last_json);
        }
        resend_changed_behavior_on_conn(conn, &chain, now)?;
    }
    Ok(())
}

pub(crate) fn upsert_completion_check_item_on_conn(
    conn: &Connection,
    chain: &CompletionCheckChainRecord,
    thread_id_hint: Option<&str>,
    now: &str,
) -> Result<Value, DbError> {
    let mut item_json = build_completion_check_item_json(chain);
    let stored_checks: Option<Option<String>> = conn
        .query_row(
            "SELECT checks FROM sessions WHERE id = ?1",
            [&chain.session_id],
            |r| r.get(0),
        )
        .optional()?;
    let Some(stored_checks) = stored_checks else {
        return Ok(item_json);
    };
    let checks = read_session_checks(stored_checks);
    let max_returns = session_retry_choice(checks.as_ref()).max_returns;
    item_json["maxReturns"] = json!(max_returns.max(chain.returned_count));
    if is_behavior_confirmed_on_conn(conn, chain)? {
        item_json["behaviorCheck"] = json!(BEHAVIOR_CONFIRMED);
    }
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
    let ev_type = if chain.state == STATE_REPORTED {
        "item.completed"
    } else {
        "item.started"
    };
    append_event_on_conn(
        conn,
        Some(&chain.session_id),
        if chain.state == STATE_REPORTED {
            "agent.item.completed"
        } else {
            "agent.item.started"
        },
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

fn record_session_updated_on_conn(conn: &Connection, session_id: &str) -> Result<(), DbError> {
    let session = serialize_session_record_value(&get_session_on_conn(conn, session_id)?)?;
    append_event_on_conn(
        conn,
        Some(session_id),
        "session.updated",
        &json!({ "session": session }),
    )?;
    Ok(())
}

fn delete_waiting_auto_turn_on_conn(
    conn: &Connection,
    chain: &CompletionCheckChainRecord,
) -> Result<(), DbError> {
    if chain.state != STATE_RETRY_QUEUED {
        return Ok(());
    }
    let Some(turn_id) = chain.auto_turn_ids().pop() else {
        return Ok(());
    };
    let deleted = conn.execute(
        "DELETE FROM turns WHERE session_id = ?1 AND id = ?2 AND kind = ?3",
        params![chain.session_id, turn_id, COMPLETION_CHECK_TURN_KIND],
    )?;
    if deleted > 0 {
        let mut del_stmt = conn.prepare(
            "DELETE FROM items WHERE session_id = ?1 AND turn_id = ?2 RETURNING rowid, id",
        )?;
        let deleted_items = del_stmt
            .query_map(params![chain.session_id, turn_id], |r| {
                Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        drop(del_stmt);
        let has_bigram = af_desk_db_core::has_bigram_index_on_conn(conn)?;
        for (item_rowid, item_id) in deleted_items {
            conn.execute(
                "DELETE FROM item_search WHERE session_id = ?1 AND item_id = ?2",
                params![chain.session_id, item_id],
            )?;
            if has_bigram {
                af_desk_db_core::delete_bigram_row_on_conn(conn, item_rowid)?;
            }
        }
    }
    conn.execute(
        "DELETE FROM desk_flags WHERE key = ?1",
        [queued_provenance_key(&chain.session_id, &turn_id)],
    )?;
    let became_idle = conn.execute(
        "UPDATE sessions SET status = 'idle', updated_at = ?2 \
         WHERE id = ?1 AND status = 'queued' \
           AND NOT EXISTS (SELECT 1 FROM turns WHERE session_id = ?1 \
                           AND status IN ('running', 'starting', 'queued'))",
        params![chain.session_id, now_iso()],
    )?;
    if became_idle > 0 {
        record_session_updated_on_conn(conn, &chain.session_id)?;
    }
    Ok(())
}

fn load_queued_turn_payload_on_conn(
    conn: &Connection,
    session_id: &str,
    turn_id: &str,
) -> Result<Option<(String, String, Value)>, DbError> {
    let row: Option<(String, Option<String>)> = conn
        .query_row(
            "SELECT t.thread_id, \
             (SELECT i.data FROM items i \
              WHERE i.session_id = t.session_id AND i.turn_id = t.id AND i.kind = 'user_message' \
              ORDER BY i.position ASC, i.rowid ASC LIMIT 1) \
             FROM turns t \
             WHERE t.session_id = ?1 AND t.id = ?2 AND t.status = 'queued' AND t.kind = ?3 \
             LIMIT 1",
            params![session_id, turn_id, COMPLETION_CHECK_TURN_KIND],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    let Some((thread_id, raw_item)) = row else {
        return Ok(None);
    };
    let Some(user_item) = raw_item.and_then(|raw| serde_json::from_str::<Value>(&raw).ok()) else {
        return Ok(None);
    };
    let prompt = user_item["input"]["text"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    Ok(Some((thread_id, prompt, user_item)))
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
    stop_detail: Option<&str>,
    interrupt_retry_running: bool,
    now: &str,
) -> Result<Vec<InterruptedCompletionCheck>, DbError> {
    let mut interrupted = Vec::new();
    for chain in chains {
        if chain.state == STATE_REPORTED || chain.stopped_by.is_some() {
            continue;
        }
        let identity = chain.stored_process_identity();
        let closes_when_work_ends = chain.state == STATE_CHECK_RUNNING
            || (chain.state == STATE_RETRY_RUNNING && !interrupt_retry_running);
        if closes_when_work_ends {
            let updated = tx.execute(
                "UPDATE completion_check_chains \
                 SET stopped_by = ?2, stop_detail = ?3, updated_at = ?4 \
                 WHERE id = ?1 AND state = ?5 AND stopped_by IS NULL",
                params![chain.id, stopped_by, stop_detail, now, chain.state],
            )?;
            if updated > 0 {
                interrupted.push(InterruptedCompletionCheck {
                    chain_id: chain.id,
                    session_id: chain.session_id,
                    project_id: chain.project_id,
                    identity,
                });
            }
            continue;
        }
        let status = close_status_for_chain(chain.returned_count);
        let updated = tx.execute(
            "UPDATE completion_check_chains \
             SET state = 'reported', stopped_by = ?2, stop_detail = ?3, \
                 status = ?4, reason = 'stopped', updated_at = ?5, reported_at = ?5 \
             WHERE id = ?1 AND state = ?6 AND stopped_by IS NULL",
            params![chain.id, stopped_by, stop_detail, status, now, chain.state],
        )?;
        if updated > 0 {
            delete_waiting_auto_turn_on_conn(tx, &chain)?;
            clear_pending_meta_on_conn(tx, &chain.id)?;
            if let Some(fresh) = load_chain_on_conn(tx, &chain.id)? {
                let _ = upsert_completion_check_item_on_conn(tx, &fresh, None, now)?;
            }
            interrupted.push(InterruptedCompletionCheck {
                chain_id: chain.id,
                session_id: chain.session_id,
                project_id: chain.project_id,
                identity,
            });
        }
    }
    Ok(interrupted)
}

pub(crate) fn record_stop_for_session_on_conn(
    tx: &Connection,
    session_id: &str,
    stopped_by: &str,
    stop_detail: Option<&str>,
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
    record_stop_on_chains_on_conn(
        tx,
        chains,
        stopped_by,
        stop_detail,
        interrupt_retry_running,
        now,
    )
}

pub(crate) fn record_stop_for_project_on_conn(
    tx: &Connection,
    project_id: &str,
    stopped_by: &str,
    stop_detail: Option<&str>,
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
    record_stop_on_chains_on_conn(tx, chains, stopped_by, stop_detail, false, now)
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
    record_stop_on_chains_on_conn(tx, chains, STOP_ESTOP, Some(DETAIL_ESTOP_ACTIVE), true, now)
}

pub(crate) fn record_stop_for_providers_on_conn(
    tx: &Connection,
    newly_disabled: &[String],
    now: &str,
) -> Result<Vec<InterruptedCompletionCheck>, DbError> {
    if newly_disabled.is_empty() || !table_ready(tx)? {
        return Ok(Vec::new());
    }
    let sql = "SELECT c.id, c.project_id, c.session_id, c.origin_turn_id, c.state, \
        c.commands_hash, c.returned_count, c.last_return_code_fingerprint, c.last_return_failure_signature, \
        c.estop_epoch, c.origin_elevation_grant, c.origin_autonomy, c.stopped_by, c.stop_detail, \
        c.auto_turn_ids_json, c.status, c.reason, \
        c.check_pgid, c.check_boot_id, c.check_leader_lstart, c.check_restore_generation, \
        c.check_unverified_since, c.last_result_json, c.created_at, c.updated_at, c.reported_at, \
        s.provider \
        FROM completion_check_chains c \
        INNER JOIN sessions s ON s.id = c.session_id \
        WHERE c.state <> 'reported' AND c.stopped_by IS NULL";
    let mut stmt = tx.prepare(sql)?;
    let rows = stmt
        .query_map([], |r| Ok((row_to_chain(r)?, r.get::<_, String>(26)?)))?
        .collect::<Result<Vec<_>, _>>()?;
    drop(stmt);
    let matching: Vec<CompletionCheckChainRecord> = rows
        .into_iter()
        .filter(|(_, provider)| is_provider_disabled(provider, newly_disabled))
        .map(|(chain, _)| chain)
        .collect();
    record_stop_on_chains_on_conn(
        tx,
        matching,
        STOP_PROVIDER_DISABLED,
        Some(STOP_PROVIDER_DISABLED),
        false,
        now,
    )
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
    let kind: Option<Option<String>> = conn
        .query_row(
            "SELECT kind FROM turns WHERE session_id = ?1 AND id = ?2 LIMIT 1",
            params![session_id, turn_id],
            |r| r.get(0),
        )
        .optional()?;
    Ok(kind.flatten().as_deref() == Some(COMPLETION_CHECK_TURN_KIND))
}

impl DeskDb {
    pub fn read_post_restore_generation(&self) -> Result<String, DbError> {
        self.with_conn(read_post_restore_generation_on_conn)
    }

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
                let mut settings =
                    crate::write::try_read_persisted_settings_json_on_conn(tx, data_dir)?;
                let prev = read_project_completion_checks_setting(&settings, &pid);
                let next_setting = if enabled {
                    let hash =
                        hash_owned
                            .as_deref()
                            .filter(|s| !s.is_empty())
                            .ok_or_else(|| DbError::InvalidInput {
                                code: "invalid_completion_checks",
                                message: "approvedHash is required when enabled is true"
                                    .to_string(),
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
                if !settings["projects"].is_object() {
                    settings["projects"] = json!({});
                }
                if !settings["projects"][&pid].is_object() {
                    settings["projects"][&pid] = json!({});
                }
                settings["projects"][&pid]["completionChecks"] = json!({
                    "enabled": next_setting.enabled,
                    "approvedHash": next_setting.approved_hash,
                    "approvedAt": next_setting.approved_at,
                });
                persist_guarded_settings_on_conn(tx, data_dir, &mut settings, false)?;
                let interrupted =
                    if !next_setting.enabled || prev.approved_hash != next_setting.approved_hash {
                        record_stop_for_project_on_conn(
                            tx,
                            &pid,
                            STOP_APPROVAL_CHANGED,
                            Some(STOP_APPROVAL_CHANGED),
                            &now,
                        )?
                    } else {
                        Vec::new()
                    };
                Ok((next_setting, interrupted))
            })
        })
    }

    pub fn show_session_check_commands(
        &self,
        session_id: &str,
        commands: &Value,
    ) -> Result<SessionRecord, DbError> {
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                show_check_commands_on_conn(tx, get_session_on_conn(tx, session_id)?, commands)
            })
        })
    }

    pub fn show_project_check_commands(
        &self,
        project_id: Option<&str>,
        commands: &Value,
    ) -> Result<usize, DbError> {
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let ids = tx
                    .prepare(
                        "SELECT id FROM sessions \
                         WHERE (?1 IS NULL OR project_id = ?1) \
                           AND role IN ('agent', 'worker') \
                           AND (checks IS NOT NULL OR (archived_at IS NULL AND ?2 <> '[]'))",
                    )?
                    .query_map(params![project_id, commands.to_string()], |r| {
                        r.get::<_, String>(0)
                    })?
                    .collect::<Result<Vec<_>, _>>()?;
                let mut changed = 0;
                for id in ids {
                    let session = get_session_on_conn(tx, &id)?;
                    let before = session.checks.clone();
                    let after = show_check_commands_on_conn(tx, session, commands)?;
                    changed += usize::from(after.checks != before);
                }
                Ok(changed)
            })
        })
    }

    pub fn create_completion_check_chain(
        &self,
        input: CreateCompletionCheckChainInput<'_>,
    ) -> Result<Option<CompletionCheckChainRecord>, DbError> {
        let now = now_iso();
        let chain_id = format!("cc_{}", new_uuid().replace('-', ""));
        let grant = normalize_origin_grant(input.origin_elevation_grant);
        let autonomy = normalize_origin_autonomy(input.origin_autonomy);
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let estop_epoch = estop_epoch_on_conn(tx)?;
                let (state, status, reason, stopped_by, stop_detail, reported_at) =
                    match input.initial_close {
                        None => (STATE_CHECK_PENDING, None, None, None, None, None),
                        Some((st, rs, sb, sd)) => {
                            (STATE_REPORTED, Some(st), Some(rs), sb, sd, Some(now.as_str()))
                        }
                    };
                let last_result_json =
                    serde_json::to_string(&CompletionCheckLastResult::default())?;
                let inserted = tx.execute(
                    "INSERT OR IGNORE INTO completion_check_chains ( \
                     id, project_id, session_id, origin_turn_id, state, commands_hash, \
                     returned_count, last_return_code_fingerprint, last_return_failure_signature, \
                     estop_epoch, origin_elevation_grant, origin_autonomy, \
                     stopped_by, stop_detail, auto_turn_ids_json, status, reason, \
                     check_pgid, check_boot_id, check_leader_lstart, check_restore_generation, \
                     check_unverified_since, last_result_json, \
                     created_at, updated_at, reported_at \
                     ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, 0, NULL, NULL, ?7, ?8, ?9, ?10, ?11, '[]', ?12, ?13, NULL, NULL, NULL, NULL, NULL, ?14, ?15, ?15, ?16)",
                    params![
                        chain_id,
                        input.project_id,
                        input.session_id,
                        input.origin_turn_id,
                        state,
                        input.commands_hash,
                        estop_epoch,
                        grant,
                        autonomy,
                        stopped_by,
                        stop_detail,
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
                        origin_thread_id: input.origin_thread_id.to_string(),
                    };
                    set_policy_flag_on_tx(
                        tx,
                        &pending_meta_key(&chain_id),
                        &serde_json::to_string(&meta)?,
                        chrono::Utc::now().timestamp_millis(),
                    )?;
                }
                let chain =
                    load_chain_on_conn(tx, &chain_id)?.ok_or_else(|| DbError::NotFound {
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

    pub fn get_latest_completion_check_chain_for_session(
        &self,
        session_id: &str,
        turn_id: Option<&str>,
    ) -> Result<Option<CompletionCheckChainRecord>, DbError> {
        self.with_conn(|conn| {
            if !table_ready(conn)? {
                return Ok(None);
            }
            match turn_id {
                Some(turn_id) => {
                    let sql = format!(
                        "{CHAIN_SELECT} WHERE session_id = ?1 \
                         AND (origin_turn_id = ?2 OR (json_valid(auto_turn_ids_json) AND EXISTS \
                         (SELECT 1 FROM json_each(auto_turn_ids_json) WHERE value = ?2))) \
                         ORDER BY created_at DESC, rowid DESC LIMIT 1"
                    );
                    conn.query_row(&sql, params![session_id, turn_id], row_to_chain)
                        .optional()
                        .map_err(DbError::from)
                }
                None => {
                    let sql = format!(
                        "{CHAIN_SELECT} WHERE session_id = ?1 ORDER BY created_at DESC, rowid DESC LIMIT 1"
                    );
                    conn.query_row(&sql, [session_id], row_to_chain)
                        .optional()
                        .map_err(DbError::from)
                }
            }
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
                .find(|c| c.auto_turn_ids().iter().any(|id| id == turn_id)))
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

    pub fn try_start_completion_check(
        &self,
        chain_id: &str,
        blocker: Option<(&str, Option<&str>)>,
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
                let stop_pair: Option<(&str, Option<&str>)> = if let Some(ref sb) = chain.stopped_by
                {
                    Some((sb.as_str(), chain.stop_detail.as_deref()))
                } else {
                    let estop_now = is_estop_on_conn(tx).unwrap_or(true);
                    let epoch_now = estop_epoch_on_conn(tx).unwrap_or(-1);
                    if estop_now || epoch_now != chain.estop_epoch {
                        Some((STOP_ESTOP, Some(DETAIL_ESTOP_ACTIVE)))
                    } else {
                        blocker
                    }
                };
                if let Some((sb, sd)) = stop_pair {
                    let status = close_status_for_chain(chain.returned_count);
                    let updated = tx.execute(
                        "UPDATE completion_check_chains \
                         SET state = 'reported', stopped_by = COALESCE(stopped_by, ?2), \
                             stop_detail = CASE WHEN stopped_by IS NULL THEN ?3 ELSE stop_detail END, \
                             status = ?4, reason = 'stopped', \
                             updated_at = ?5, reported_at = ?5 \
                         WHERE id = ?1 AND state = 'check_pending'",
                        params![chain_id, sb, sd, status, now],
                    )?;
                    if updated == 0 {
                        return Ok(TryStartCheckOutcome::Stale);
                    }
                    clear_pending_meta_on_conn(tx, chain_id)?;
                    let fresh = require_chain_on_conn(tx, chain_id)?;
                    let _ = upsert_completion_check_item_on_conn(tx, &fresh, None, &now)?;
                    return Ok(TryStartCheckOutcome::Closed(fresh));
                }
                let unverified_blocker: Option<(String, Option<String>)> = tx
                    .query_row(
                        "SELECT id, check_unverified_since FROM completion_check_chains \
                         WHERE project_id = ?1 AND check_pgid IS NOT NULL \
                           AND state <> 'check_running' \
                         ORDER BY check_unverified_since ASC, created_at ASC LIMIT 1",
                        params![chain.project_id],
                        |r| Ok((r.get(0)?, r.get(1)?)),
                    )
                    .optional()?;
                if let Some((blocker_id, unverified_since)) = unverified_blocker {
                    if chain.stop_detail.as_deref() != Some(DETAIL_CHECK_GROUP_UNVERIFIED) {
                        tx.execute(
                            "UPDATE completion_check_chains \
                             SET stop_detail = ?2, updated_at = ?3 \
                             WHERE id = ?1 AND state = 'check_pending' AND stop_detail IS NULL",
                            params![chain_id, DETAIL_CHECK_GROUP_UNVERIFIED, now],
                        )?;
                        if let Some(fresh) = load_chain_on_conn(tx, chain_id)? {
                            let _ = upsert_completion_check_item_on_conn(tx, &fresh, None, &now)?;
                        }
                    }
                    return Ok(TryStartCheckOutcome::UnverifiedBlocked {
                        blocker_chain_id: blocker_id,
                        project_id: chain.project_id,
                        unverified_since,
                    });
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
                     SET state = 'check_running', stop_detail = CASE WHEN stop_detail = 'check_group_unverified' THEN NULL ELSE stop_detail END, updated_at = ?2 \
                     WHERE id = ?1 AND state = 'check_pending' AND stopped_by IS NULL",
                    params![chain_id, now],
                )?;
                if updated == 0 {
                    return Ok(TryStartCheckOutcome::Stale);
                }
                let fresh = require_chain_on_conn(tx, chain_id)?;
                let _ = upsert_completion_check_item_on_conn(tx, &fresh, None, &now)?;
                Ok(TryStartCheckOutcome::Started(fresh))
            })
        })
    }

    pub fn set_completion_check_identity(
        &self,
        chain_id: &str,
        identity: &StoredCheckProcessIdentity,
    ) -> Result<bool, DbError> {
        let now = now_iso();
        self.with_conn(|conn| {
            let updated = conn.execute(
                "UPDATE completion_check_chains \
                 SET check_pgid = ?2, check_boot_id = ?3, check_leader_lstart = ?4, \
                     check_restore_generation = ?5, check_unverified_since = NULL, \
                     updated_at = ?6 \
                 WHERE id = ?1 AND state = 'check_running' AND stopped_by IS NULL",
                params![
                    chain_id,
                    i64::from(identity.pgid),
                    identity.boot_id,
                    identity.leader_lstart,
                    identity.restore_generation,
                    now,
                ],
            )?;
            Ok(updated > 0)
        })
    }

    pub fn clear_completion_check_identity(&self, chain_id: &str) -> Result<bool, DbError> {
        let now = now_iso();
        self.with_conn(|conn| {
            let updated = conn.execute(
                "UPDATE completion_check_chains \
                 SET check_pgid = NULL, check_boot_id = NULL, check_leader_lstart = NULL, \
                     check_restore_generation = NULL, check_unverified_since = NULL, \
                     updated_at = ?2 \
                 WHERE id = ?1",
                params![chain_id, now],
            )?;
            Ok(updated > 0)
        })
    }

    pub fn reset_orphan_check_to_pending(
        &self,
        chain_id: &str,
    ) -> Result<Option<CompletionCheckChainRecord>, DbError> {
        let now = now_iso();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let updated = tx.execute(
                    "UPDATE completion_check_chains \
                     SET state = CASE WHEN state = 'check_running' THEN 'check_pending' ELSE state END, \
                         check_pgid = NULL, check_boot_id = NULL, check_leader_lstart = NULL, \
                         check_restore_generation = NULL, check_unverified_since = NULL, \
                         stop_detail = CASE WHEN state <> 'reported' AND stop_detail = 'check_group_unverified' THEN NULL ELSE stop_detail END, \
                         updated_at = ?2 \
                     WHERE id = ?1",
                    params![chain_id, now],
                )?;
                if updated == 0 {
                    return Ok(None);
                }
                let Some(fresh) = load_chain_on_conn(tx, chain_id)? else {
                    return Ok(None);
                };
                if fresh.state != STATE_REPORTED {
                    let _ = upsert_completion_check_item_on_conn(tx, &fresh, None, &now)?;
                }
                let project_id = fresh.project_id.clone();
                let still_blocked: Option<i64> = tx
                    .query_row(
                        "SELECT 1 FROM completion_check_chains \
                         WHERE project_id = ?1 AND check_pgid IS NOT NULL \
                           AND state <> 'check_running' LIMIT 1",
                        params![project_id],
                        |r| r.get(0),
                    )
                    .optional()?;
                if still_blocked.is_none() {
                    let sql = format!(
                        "{CHAIN_SELECT} WHERE project_id = ?1 AND state = 'check_pending' AND stop_detail = 'check_group_unverified'"
                    );
                    let mut stmt = tx.prepare(&sql)?;
                    let waiters: Vec<CompletionCheckChainRecord> = stmt
                        .query_map([&project_id], row_to_chain)?
                        .collect::<Result<Vec<_>, _>>()?;
                    drop(stmt);
                    for w in waiters {
                        tx.execute(
                            "UPDATE completion_check_chains SET stop_detail = NULL, updated_at = ?2 WHERE id = ?1",
                            params![w.id, now],
                        )?;
                        if let Some(wf) = load_chain_on_conn(tx, &w.id)? {
                            let _ = upsert_completion_check_item_on_conn(tx, &wf, None, &now)?;
                        }
                    }
                }
                Ok(Some(fresh))
            })
        })
    }

    pub fn mark_completion_check_unverified(
        &self,
        chain_id: &str,
        observed_at_override: Option<&str>,
    ) -> Result<Option<CompletionCheckChainRecord>, DbError> {
        let now = now_iso();
        let observed = observed_at_override.unwrap_or(&now);
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let Some(existing) = load_chain_on_conn(tx, chain_id)? else {
                    return Ok(None);
                };
                let already_marked = existing.check_unverified_since.is_some()
                    && existing.state != STATE_CHECK_RUNNING;
                if existing.check_pgid.is_none() || already_marked {
                    return Ok(Some(existing));
                }
                let updated = tx.execute(
                    "UPDATE completion_check_chains \
                     SET state = CASE WHEN state = 'check_running' THEN 'check_pending' ELSE state END, \
                         check_unverified_since = COALESCE(check_unverified_since, ?2), \
                         stop_detail = CASE WHEN state = 'reported' THEN stop_detail ELSE COALESCE(stop_detail, ?3) END, \
                         updated_at = ?4 \
                     WHERE id = ?1 AND check_pgid IS NOT NULL",
                    params![chain_id, observed, DETAIL_CHECK_GROUP_UNVERIFIED, now],
                )?;
                if updated == 0 {
                    return Ok(None);
                }
                let Some(fresh) = load_chain_on_conn(tx, chain_id)? else {
                    return Ok(None);
                };
                if fresh.state != STATE_REPORTED {
                    let _ = upsert_completion_check_item_on_conn(tx, &fresh, None, &now)?;
                }
                Ok(Some(fresh))
            })
        })
    }

    pub fn expire_unverified_project_chains(
        &self,
        project_id: &str,
    ) -> Result<Vec<CompletionCheckChainRecord>, DbError> {
        let now = now_iso();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let sql = format!(
                    "{CHAIN_SELECT} WHERE project_id = ?1 AND state = 'check_pending' ORDER BY created_at ASC"
                );
                let mut stmt = tx.prepare(&sql)?;
                let pending: Vec<CompletionCheckChainRecord> = stmt
                    .query_map([project_id], row_to_chain)?
                    .collect::<Result<Vec<_>, _>>()?;
                drop(stmt);
                let mut closed = Vec::new();
                for chain in pending {
                    let status = close_status_for_chain(chain.returned_count);
                    let updated = tx.execute(
                        "UPDATE completion_check_chains \
                         SET state = 'reported', status = ?2, reason = 'interrupted', \
                             stop_detail = ?3, updated_at = ?4, reported_at = ?4 \
                         WHERE id = ?1 AND state = 'check_pending'",
                        params![chain.id, status, DETAIL_CHECK_GROUP_UNVERIFIED, now],
                    )?;
                    if updated > 0 {
                        clear_pending_meta_on_conn(tx, &chain.id)?;
                        if let Some(fresh) = load_chain_on_conn(tx, &chain.id)? {
                            let _ = upsert_completion_check_item_on_conn(tx, &fresh, None, &now)?;
                            closed.push(fresh);
                        }
                    }
                }
                Ok(closed)
            })
        })
    }

    pub fn close_completion_check_missing_reference(
        &self,
        chain_id: &str,
    ) -> Result<Option<CompletionCheckChainRecord>, DbError> {
        let now = now_iso();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let Some(chain) = load_chain_on_conn(tx, chain_id)? else {
                    return Ok(None);
                };
                let updated = tx.execute(
                    "UPDATE completion_check_chains \
                     SET state = 'reported', status = ?2, reason = ?3, stop_detail = NULL, \
                         updated_at = ?4, reported_at = ?4 \
                     WHERE id = ?1 AND state <> 'reported'",
                    params![
                        chain_id,
                        close_status_for_chain(chain.returned_count),
                        REASON_CHECK_ERROR,
                        now
                    ],
                )?;
                if updated == 0 {
                    return Ok(None);
                }
                delete_waiting_auto_turn_on_conn(tx, &chain)?;
                clear_pending_meta_on_conn(tx, chain_id)?;
                let fresh = load_chain_on_conn(tx, chain_id)?;
                if let Some(ref rec) = fresh {
                    let _ = upsert_completion_check_item_on_conn(tx, rec, None, &now)?;
                }
                Ok(fresh)
            })
        })
    }

    pub fn queued_completion_check_turn(
        &self,
        session_id: &str,
        turn_id: &str,
    ) -> Result<Option<(String, String)>, DbError> {
        self.with_conn(|conn| {
            Ok(load_queued_turn_payload_on_conn(conn, session_id, turn_id)?
                .map(|(thread_id, prompt, _)| (thread_id, prompt)))
        })
    }

    pub fn running_auto_turn_origin_autonomy(
        &self,
        session_id: &str,
    ) -> Result<Option<String>, DbError> {
        self.with_conn(|conn| {
            let scheduled = crate::session_schedules::running_schedule_autonomies_on_conn(conn)?;
            if let Some((_, approved)) = scheduled.into_iter().find(|(sid, _)| sid == session_id) {
                return Ok(Some(approved));
            }
            if !table_ready(conn)? {
                return Ok(None);
            }
            conn.query_row(
                "SELECT c.origin_autonomy FROM completion_check_chains c \
                 JOIN turns t ON t.session_id = c.session_id \
                 WHERE c.session_id = ?1 AND c.state = 'retry_running' \
                   AND t.status = 'running' AND t.kind = ?2 LIMIT 1",
                params![session_id, COMPLETION_CHECK_TURN_KIND],
                |r| r.get(0),
            )
            .optional()
            .map_err(DbError::from)
        })
    }

    pub fn finish_completion_check_close(
        &self,
        chain_id: &str,
        expected_returned_count: i64,
        close: CompletionCheckClose<'_>,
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
                let already_stopped = existing.stopped_by.is_some();
                let (status, reason) = if already_stopped {
                    (
                        close_status_for_chain(existing.returned_count),
                        Some(REASON_STOPPED),
                    )
                } else {
                    (close.status, close.reason)
                };
                let mut last = parse_last_result(&existing);
                if let Some(f) = close.failures.filter(|_| !already_stopped) {
                    last.failures = f.to_vec();
                }
                if !already_stopped {
                    last.code_fingerprint = close.code_fingerprint.map(ToString::to_string);
                    last.code_state = close.code_state.map(ToString::to_string);
                }
                let last_json = serde_json::to_string(&last)?;
                let updated = tx.execute(
                    "UPDATE completion_check_chains \
                     SET state = 'reported', status = ?3, reason = ?4, \
                         stopped_by = COALESCE(stopped_by, ?5), \
                         stop_detail = CASE WHEN stopped_by IS NULL THEN ?6 ELSE stop_detail END, \
                         check_pgid = NULL, check_boot_id = NULL, check_leader_lstart = NULL, \
                         check_restore_generation = NULL, check_unverified_since = NULL, \
                         last_result_json = ?7, updated_at = ?8, reported_at = ?8 \
                     WHERE id = ?1 AND state = 'check_running' AND returned_count = ?2",
                    params![
                        chain_id,
                        expected_returned_count,
                        status,
                        reason,
                        close.stopped_by,
                        close.stop_detail,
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
                    if last.code_state.is_some() {
                        let current = CurrentCode::State(last.code_state.as_deref());
                        track_current_code_on_conn(tx, &rec.session_id, current, &now)?;
                    }
                }
                Ok(fresh)
            })
        })
    }

    pub fn has_current_checked_code(&self, session_id: &str) -> Result<bool, DbError> {
        self.with_conn(|conn| {
            Ok(checked_chains_on_conn(conn, session_id)?
                .iter()
                .any(|chain| !parse_last_result(chain).code_outdated))
        })
    }

    pub fn lower_outdated_checked_code(
        &self,
        session_id: &str,
        code_fingerprint: Option<&str>,
    ) -> Result<(), DbError> {
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let current = CurrentCode::Fingerprint(code_fingerprint);
                track_current_code_on_conn(tx, session_id, current, &now_iso())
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
        let grant = normalize_origin_grant(input.origin_elevation_grant);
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
                let mut auto_ids = existing.auto_turn_ids();
                if auto_ids.len() >= COMPLETION_CHECK_MAX_RETURNS as usize {
                    return Err(DbError::Conflict {
                        code: "completion_check_limit_reached",
                        message: "Completion check auto turn list is full".to_string(),
                    });
                }
                auto_ids.push(auto_turn_id.clone());
                let auto_ids_json = serde_json::to_string(&auto_ids)?;
                let last_json = serde_json::to_string(&CompletionCheckLastResult {
                    failures: input.failures.to_vec(),
                    code_fingerprint: input.stable_code_fingerprint.map(ToString::to_string),
                    code_state: None,
                    code_outdated: false,
                })?;
                let updated = tx.execute(
                    "UPDATE completion_check_chains \
                     SET state = 'retry_queued', returned_count = ?3, \
                         last_return_code_fingerprint = ?4, \
                         last_return_failure_signature = ?5, \
                         auto_turn_ids_json = ?6, \
                         check_pgid = NULL, check_boot_id = NULL, check_leader_lstart = NULL, \
                         check_restore_generation = NULL, check_unverified_since = NULL, \
                         last_result_json = ?7, updated_at = ?8 \
                     WHERE id = ?1 AND state = 'check_running' AND returned_count = ?2 \
                       AND stopped_by IS NULL",
                    params![
                        input.chain_id,
                        input.expected_returned_count,
                        next_returned,
                        input.code_fingerprint,
                        input.failure_signature,
                        auto_ids_json,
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
                crate::write_sessions::sync_item_search_by_id_on_conn(
                    tx,
                    &existing.session_id,
                    &item_id,
                )?;
                set_policy_flag_on_tx(
                    tx,
                    &queued_provenance_key(&existing.session_id, &auto_turn_id),
                    &format!("{grant}:0"),
                    chrono::Utc::now().timestamp_millis(),
                )?;
                let fresh = require_chain_on_conn(tx, input.chain_id)?;
                let _ = upsert_completion_check_item_on_conn(
                    tx,
                    &fresh,
                    Some(input.origin_thread_id),
                    &now,
                )?;
                Ok(EnqueueRetryTurnOutcome::Enqueued {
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
        gate: AutoTurnGate<'_>,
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
                let stop_pair: Option<(&str, Option<&str>)> = if let Some(ref sb) = chain.stopped_by
                {
                    Some((sb.as_str(), chain.stop_detail.as_deref()))
                } else {
                    let estop_now = is_estop_on_conn(tx).unwrap_or(true);
                    let epoch_now = estop_epoch_on_conn(tx).unwrap_or(-1);
                    if estop_now || epoch_now != chain.estop_epoch {
                        Some((STOP_ESTOP, Some(DETAIL_ESTOP_ACTIVE)))
                    } else if let AutoTurnGate::Stop {
                        stopped_by,
                        stop_detail,
                    } = gate
                    {
                        Some((stopped_by, stop_detail))
                    } else {
                        None
                    }
                };
                if let Some((sb, sd)) = stop_pair {
                    let updated = tx.execute(
                        "UPDATE completion_check_chains \
                         SET state = 'reported', stopped_by = COALESCE(stopped_by, ?2), \
                             stop_detail = CASE WHEN stopped_by IS NULL THEN ?3 ELSE stop_detail END, \
                             status = 'failed', reason = 'stopped', \
                             updated_at = ?4, reported_at = ?4 \
                         WHERE id = ?1 AND state = 'retry_queued'",
                        params![chain_id, sb, sd, now],
                    )?;
                    if updated == 0 {
                        return Ok(TryStartAutoTurnOutcome::Stale);
                    }
                    delete_waiting_auto_turn_on_conn(tx, &chain)?;
                    clear_pending_meta_on_conn(tx, chain_id)?;
                    let fresh = require_chain_on_conn(tx, chain_id)?;
                    let _ = upsert_completion_check_item_on_conn(tx, &fresh, None, &now)?;
                    return Ok(TryStartAutoTurnOutcome::Closed(fresh));
                }
                if let AutoTurnGate::RetryUnavailable { stop_detail } = gate {
                    let updated = tx.execute(
                        "UPDATE completion_check_chains \
                         SET state = 'reported', status = 'failed', reason = 'retry_unavailable', \
                             stop_detail = ?2, updated_at = ?3, reported_at = ?3 \
                         WHERE id = ?1 AND state = 'retry_queued'",
                        params![chain_id, stop_detail, now],
                    )?;
                    if updated == 0 {
                        return Ok(TryStartAutoTurnOutcome::Stale);
                    }
                    delete_waiting_auto_turn_on_conn(tx, &chain)?;
                    clear_pending_meta_on_conn(tx, chain_id)?;
                    let fresh = require_chain_on_conn(tx, chain_id)?;
                    let _ = upsert_completion_check_item_on_conn(tx, &fresh, None, &now)?;
                    return Ok(TryStartAutoTurnOutcome::Closed(fresh));
                }
                let Some((thread_id, prompt, user_item)) =
                    load_queued_turn_payload_on_conn(tx, &chain.session_id, auto_turn_id)?
                else {
                    let updated = tx.execute(
                        "UPDATE completion_check_chains \
                         SET state = 'reported', status = 'failed', reason = 'interrupted', \
                             stop_detail = ?2, updated_at = ?3, reported_at = ?3 \
                         WHERE id = ?1 AND state = 'retry_queued'",
                        params![chain_id, DETAIL_QUEUED_TURN_MISSING, now],
                    )?;
                    if updated == 0 {
                        return Ok(TryStartAutoTurnOutcome::Stale);
                    }
                    delete_waiting_auto_turn_on_conn(tx, &chain)?;
                    clear_pending_meta_on_conn(tx, chain_id)?;
                    let fresh = require_chain_on_conn(tx, chain_id)?;
                    let _ = upsert_completion_check_item_on_conn(tx, &fresh, None, &now)?;
                    return Ok(TryStartAutoTurnOutcome::Closed(fresh));
                };
                crate::team_budget::refuse_spent_team_on_conn(tx, &chain.session_id)?;
                let chain_updated = tx.execute(
                    "UPDATE completion_check_chains \
                     SET state = 'retry_running', updated_at = ?2 \
                     WHERE id = ?1 AND state = 'retry_queued' AND stopped_by IS NULL",
                    params![chain_id, now],
                )?;
                if chain_updated == 0 {
                    return Ok(TryStartAutoTurnOutcome::Stale);
                }
                let turn_updated = tx.execute(
                    "UPDATE turns SET status = 'running', started_at = ?4 \
                     WHERE session_id = ?1 AND id = ?2 AND thread_id = ?3 AND status = 'queued' AND kind = ?5",
                    params![
                        chain.session_id,
                        auto_turn_id,
                        thread_id,
                        now,
                        COMPLETION_CHECK_TURN_KIND
                    ],
                )?;
                if turn_updated == 0 {
                    return Err(DbError::Conflict {
                        code: "queued_turn_missing",
                        message: format!("Queued completion check turn {auto_turn_id} missing"),
                    });
                }
                crate::team_budget::pin_started_turn_on_conn(tx, &chain.session_id, auto_turn_id)?;
                tx.execute(
                    "UPDATE sessions SET status = 'running', updated_at = ?2 WHERE id = ?1",
                    params![chain.session_id, now],
                )?;
                tx.execute(
                    "DELETE FROM desk_flags WHERE key = ?1",
                    [queued_provenance_key(&chain.session_id, auto_turn_id)],
                )?;
                let fresh = require_chain_on_conn(tx, chain_id)?;
                let _ = upsert_completion_check_item_on_conn(tx, &fresh, Some(&thread_id), &now)?;
                append_event_on_conn(
                    tx,
                    Some(&chain.session_id),
                    "agent.turn.started",
                    &json!({
                        "type": "turn.started",
                        "sessionId": chain.session_id,
                        "threadId": thread_id,
                        "turnId": auto_turn_id,
                        "turn": {
                            "id": auto_turn_id,
                            "sessionId": chain.session_id,
                            "threadId": thread_id,
                            "status": "running",
                            "startedAt": now,
                            "kind": COMPLETION_CHECK_TURN_KIND,
                        }
                    }),
                )?;
                record_delivered_input(
                    tx,
                    &chain.session_id,
                    &thread_id,
                    auto_turn_id,
                    &user_item,
                )?;
                record_session_updated_on_conn(tx, &chain.session_id)?;
                Ok(TryStartAutoTurnOutcome::Started {
                    chain: fresh,
                    turn_id: auto_turn_id.to_string(),
                    thread_id,
                    prompt,
                })
            })
        })
    }

    pub fn is_auto_turn_completed(
        &self,
        session_id: &str,
        auto_turn_id: &str,
    ) -> Result<bool, DbError> {
        self.with_conn(|conn| {
            Ok(conn.query_row(
                "SELECT EXISTS(SELECT 1 FROM turns \
                 WHERE session_id = ?1 AND id = ?2 AND kind = ?3 AND status = 'completed')",
                params![session_id, auto_turn_id, COMPLETION_CHECK_TURN_KIND],
                |r| r.get(0),
            )?)
        })
    }

    pub fn finish_completion_check_auto_turn(
        &self,
        chain_id: &str,
        end: AutoTurnEnd<'_>,
        external_stop: Option<(&str, Option<&str>)>,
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
                let stop_pair: Option<(&str, Option<&str>)> = if let Some(ref sb) = chain.stopped_by
                {
                    Some((sb.as_str(), chain.stop_detail.as_deref()))
                } else {
                    let estop_now = is_estop_on_conn(tx).unwrap_or(true);
                    let epoch_now = estop_epoch_on_conn(tx).unwrap_or(-1);
                    if estop_now || epoch_now != chain.estop_epoch {
                        Some((STOP_ESTOP, Some(DETAIL_ESTOP_ACTIVE)))
                    } else {
                        external_stop
                    }
                };
                if let Some((sb, sd)) = stop_pair {
                    tx.execute(
                        "UPDATE completion_check_chains \
                         SET state = 'reported', stopped_by = COALESCE(stopped_by, ?2), \
                             stop_detail = CASE WHEN stopped_by IS NULL THEN ?3 ELSE stop_detail END, \
                             status = 'failed', reason = 'stopped', updated_at = ?4, reported_at = ?4 \
                         WHERE id = ?1 AND state = 'retry_running'",
                        params![chain_id, sb, sd, now],
                    )?;
                    clear_pending_meta_on_conn(tx, chain_id)?;
                } else if let Some(reason) = end.close_reason() {
                    tx.execute(
                        "UPDATE completion_check_chains \
                         SET state = 'reported', status = 'failed', reason = ?2, \
                             updated_at = ?3, reported_at = ?3 \
                         WHERE id = ?1 AND state = 'retry_running'",
                        params![chain_id, reason, now],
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
                        code_fingerprint: end.code_fingerprint().map(ToString::to_string),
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
                    let _ = upsert_completion_check_item_on_conn(
                        tx,
                        rec,
                        Some(origin_thread_id),
                        &now,
                    )?;
                }
                Ok(fresh)
            })
        })
    }

    pub fn reconcile_completion_checks_on_boot(
        &self,
        feature_enabled: bool,
    ) -> Result<BootReconcileReport, DbError> {
        let now = now_iso();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let current_restore_generation = read_post_restore_generation_on_conn(tx)?;
                if !table_ready(tx)? {
                    return Ok(BootReconcileReport {
                        current_restore_generation,
                        orphan_chains: Vec::new(),
                        pending_chains: Vec::new(),
                        queued_recoveries: Vec::new(),
                        interrupted_chains: Vec::new(),
                    });
                }
                let sql = format!(
                    "{CHAIN_SELECT} WHERE state <> 'reported' OR check_pgid IS NOT NULL ORDER BY created_at ASC"
                );
                let mut stmt = tx.prepare(&sql)?;
                let open: Vec<CompletionCheckChainRecord> = stmt
                    .query_map([], row_to_chain)?
                    .collect::<Result<Vec<_>, _>>()?;
                drop(stmt);

                let mut orphan_chains = Vec::new();
                let mut pending_chains = Vec::new();
                let mut queued_recoveries = Vec::new();
                let mut interrupted_chains = Vec::new();

                for chain in open {
                    if chain.state == STATE_REPORTED {
                        if chain.check_pgid.is_some() {
                            orphan_chains.push(chain);
                        }
                        continue;
                    }
                    if !feature_enabled {
                        let has_pgid = chain.check_pgid.is_some();
                        let status = close_status_for_chain(chain.returned_count);
                        tx.execute(
                            "UPDATE completion_check_chains \
                             SET state = 'reported', status = ?2, reason = 'stopped', \
                                 stopped_by = COALESCE(stopped_by, ?3), \
                                 stop_detail = CASE WHEN stopped_by IS NULL THEN ?3 ELSE stop_detail END, \
                                 updated_at = ?4, reported_at = ?4 \
                             WHERE id = ?1 AND state <> 'reported'",
                            params![chain.id, status, STOP_FEATURE_DISABLED, now],
                        )?;
                        delete_waiting_auto_turn_on_conn(tx, &chain)?;
                        clear_pending_meta_on_conn(tx, &chain.id)?;
                        if let Some(fresh) = load_chain_on_conn(tx, &chain.id)? {
                            let _ = upsert_completion_check_item_on_conn(tx, &fresh, None, &now)?;
                            if has_pgid {
                                orphan_chains.push(fresh.clone());
                            }
                            interrupted_chains.push(fresh);
                        }
                        continue;
                    }
                    if let Some(ref sb) = chain.stopped_by
                        && chain.state != STATE_RETRY_RUNNING
                    {
                        let has_pgid = chain.check_pgid.is_some();
                        let status = close_status_for_chain(chain.returned_count);
                        tx.execute(
                            "UPDATE completion_check_chains \
                             SET state = 'reported', status = ?2, reason = 'stopped', \
                                 stopped_by = ?3, \
                                 updated_at = ?4, reported_at = ?4 \
                             WHERE id = ?1 AND state <> 'reported'",
                            params![chain.id, status, sb, now],
                        )?;
                        if chain.state == STATE_RETRY_QUEUED {
                            delete_waiting_auto_turn_on_conn(tx, &chain)?;
                        }
                        clear_pending_meta_on_conn(tx, &chain.id)?;
                        if let Some(fresh) = load_chain_on_conn(tx, &chain.id)? {
                            let _ = upsert_completion_check_item_on_conn(tx, &fresh, None, &now)?;
                            if has_pgid {
                                orphan_chains.push(fresh.clone());
                            }
                            interrupted_chains.push(fresh);
                        }
                        continue;
                    }
                    match chain.state.as_str() {
                        STATE_CHECK_RUNNING => {
                            if chain.check_pgid.is_some() {
                                orphan_chains.push(chain);
                            } else {
                                tx.execute(
                                    "UPDATE completion_check_chains \
                                     SET state = 'check_pending', \
                                         check_pgid = NULL, check_boot_id = NULL, check_leader_lstart = NULL, \
                                         check_restore_generation = NULL, check_unverified_since = NULL, \
                                         updated_at = ?2 \
                                     WHERE id = ?1 AND state = 'check_running'",
                                    params![chain.id, now],
                                )?;
                                if let Some(fresh) = load_chain_on_conn(tx, &chain.id)? {
                                    let _ = upsert_completion_check_item_on_conn(
                                        tx, &fresh, None, &now,
                                    )?;
                                    pending_chains.push(fresh);
                                }
                            }
                        }
                        STATE_CHECK_PENDING => {
                            if chain.check_pgid.is_some() {
                                orphan_chains.push(chain);
                            } else {
                                pending_chains.push(chain);
                            }
                        }
                        STATE_RETRY_QUEUED => {
                            let auto_tid = chain.auto_turn_ids().pop();
                            match auto_tid.and_then(|tid| {
                                load_queued_turn_payload_on_conn(tx, &chain.session_id, &tid)
                                    .ok()
                                    .flatten()
                                    .map(|(thread_id, prompt, _)| (tid, thread_id, prompt))
                            }) {
                                Some((turn_id, thread_id, prompt)) => {
                                    queued_recoveries.push(QueuedAutoTurnRecovery {
                                        chain,
                                        turn_id,
                                        thread_id,
                                        prompt,
                                    });
                                }
                                None => {
                                    tx.execute(
                                        "UPDATE completion_check_chains \
                                         SET state = 'reported', status = 'failed', reason = 'interrupted', \
                                             stop_detail = ?2, updated_at = ?3, reported_at = ?3 \
                                         WHERE id = ?1 AND state = 'retry_queued'",
                                        params![chain.id, DETAIL_QUEUED_TURN_MISSING, now],
                                    )?;
                                    delete_waiting_auto_turn_on_conn(tx, &chain)?;
                                    clear_pending_meta_on_conn(tx, &chain.id)?;
                                    if let Some(fresh) = load_chain_on_conn(tx, &chain.id)? {
                                        let _ = upsert_completion_check_item_on_conn(
                                            tx, &fresh, None, &now,
                                        )?;
                                        interrupted_chains.push(fresh);
                                    }
                                }
                            }
                        }
                        STATE_RETRY_RUNNING => {
                            tx.execute(
                                "UPDATE completion_check_chains \
                                 SET state = 'reported', status = 'failed', reason = 'interrupted', \
                                     stop_detail = NULL, \
                                     check_pgid = NULL, check_boot_id = NULL, check_leader_lstart = NULL, \
                                     check_restore_generation = NULL, check_unverified_since = NULL, \
                                     updated_at = ?2, reported_at = ?2 \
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
                    current_restore_generation,
                    orphan_chains,
                    pending_chains,
                    queued_recoveries,
                    interrupted_chains,
                })
            })
        })
    }
}
