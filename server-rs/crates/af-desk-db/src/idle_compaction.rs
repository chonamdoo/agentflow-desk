use std::path::Path;

use af_protocol::usage::SessionIdleCompactionSummary;
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::{Value, json};

use crate::migrate::{DbError, DeskDb};
use crate::models::AF_SESSION_ID_PREFIX;
use crate::session_tool_approvals::{TOOL_APPROVAL_STATUS_APPROVED, TOOL_APPROVAL_STATUS_PENDING};
use crate::settings::{
    SessionAutoCompactOverride, parse_session_auto_compact_override, read_settings_json,
};
use crate::write_sessions::{read_session_compaction_counts_on_conn, turn_model_on_conn};
use crate::write_usage::{normalize_ledger_provider, parse_rfc3339_millis};

pub const IDLE_COMPACTION_REASON: &str = "desk_idle_cache_expired";
pub const IDLE_COMPACTION_OWNER: &str = "user";
pub const IDLE_COMPACTION_SOURCE: &str = "user_idle_setting";
pub const IDLE_COMPACTION_DEFAULT_MIN_USED_PERCENT: u8 = 50;
pub const IDLE_COMPACTION_MIN_USED_PERCENT_FLOOR: u8 = 40;
pub const IDLE_COMPACTION_MIN_USED_PERCENT_CEILING: u8 = 90;
pub const ONE_HOUR_CACHE_LIFETIME_MS: i64 = 3_600_000;

const SECTION_KEY: &str = "compaction";
const ENABLED_KEY: &str = "idleCompactEnabled";
const MIN_USED_PERCENT_KEY: &str = "idleCompactMinUsedPercent";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct IdleCompactionPolicy {
    pub min_used_percent: u8,
}

fn parse_enabled(raw: Option<&Value>) -> Option<bool> {
    match raw {
        None | Some(Value::Null) => Some(false),
        Some(value) => value.as_bool(),
    }
}

fn parse_min_used_percent(raw: Option<&Value>) -> Option<u8> {
    match raw {
        None | Some(Value::Null) => Some(IDLE_COMPACTION_DEFAULT_MIN_USED_PERCENT),
        Some(value) => value
            .as_i64()
            .and_then(|pct| u8::try_from(pct).ok())
            .filter(|pct| {
                (IDLE_COMPACTION_MIN_USED_PERCENT_FLOOR..=IDLE_COMPACTION_MIN_USED_PERCENT_CEILING)
                    .contains(pct)
            }),
    }
}

fn invalid_idle_setting(message: String) -> DbError {
    DbError::InvalidInput {
        code: "invalid_compaction_threshold",
        message,
    }
}

pub(crate) fn validate_idle_compaction_patch(patch: &Value) -> Result<(), DbError> {
    let Some(section) = patch.get(SECTION_KEY).and_then(Value::as_object) else {
        return Ok(());
    };
    if parse_enabled(section.get(ENABLED_KEY)).is_none() {
        return Err(invalid_idle_setting(format!(
            "{SECTION_KEY}.{ENABLED_KEY} must be a boolean or null"
        )));
    }
    if parse_min_used_percent(section.get(MIN_USED_PERCENT_KEY)).is_none() {
        return Err(invalid_idle_setting(format!(
            "{SECTION_KEY}.{MIN_USED_PERCENT_KEY} must be an integer between \
             {IDLE_COMPACTION_MIN_USED_PERCENT_FLOOR} and \
             {IDLE_COMPACTION_MIN_USED_PERCENT_CEILING} or null"
        )));
    }
    Ok(())
}

fn write_idle_fields(settings: &mut Value, enabled: bool, min_used_percent: u8) {
    let Some(root) = settings.as_object_mut() else {
        return;
    };
    let section = root
        .entry(SECTION_KEY.to_string())
        .or_insert_with(|| json!({}));
    if !section.is_object() {
        *section = json!({});
    }
    section[ENABLED_KEY] = json!(enabled);
    section[MIN_USED_PERCENT_KEY] = json!(min_used_percent);
}

fn effective_idle_fields(settings: &Value) -> (bool, u8) {
    let section = settings.get(SECTION_KEY);
    let enabled = parse_enabled(section.and_then(|s| s.get(ENABLED_KEY)));
    let min_used_percent =
        parse_min_used_percent(section.and_then(|s| s.get(MIN_USED_PERCENT_KEY)));
    match (enabled, min_used_percent) {
        (Some(enabled), Some(pct)) => (enabled, pct),
        _ => (false, IDLE_COMPACTION_DEFAULT_MIN_USED_PERCENT),
    }
}

pub(crate) fn normalize_idle_compaction_fields(settings: &mut Value) {
    let (enabled, min_used_percent) = effective_idle_fields(settings);
    write_idle_fields(settings, enabled, min_used_percent);
}

pub(crate) fn settle_idle_compaction_fields(settings: &mut Value, patch: &Value) {
    if patch.get(SECTION_KEY).is_some() {
        normalize_idle_compaction_fields(settings);
    }
}

pub fn read_idle_compaction_policy_from_settings(settings: &Value) -> Option<IdleCompactionPolicy> {
    let (enabled, min_used_percent) = effective_idle_fields(settings);
    enabled.then_some(IdleCompactionPolicy { min_used_percent })
}

pub fn read_idle_compaction_policy(data_dir: Option<&Path>) -> Option<IdleCompactionPolicy> {
    read_idle_compaction_policy_from_settings(&read_settings_json(data_dir?))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IdleCompactionVerdict {
    Ready,
    ThresholdApplies,
    NoResumeSession,
    AccountChanged,
    AfBound,
    ProviderDelegated,
    TurnActive,
    ChildSessionActive,
    ApprovalPending,
    PriorTurnUnsettled,
    UsageUnknown,
    BelowMinUsage,
    CacheLifetimeUnknown,
    CacheAlive,
}

impl IdleCompactionVerdict {
    pub const fn would_trigger(self) -> Option<bool> {
        match self {
            Self::Ready => Some(true),
            Self::UsageUnknown | Self::CacheLifetimeUnknown => None,
            _ => Some(false),
        }
    }

    pub const fn blocked_reason(self) -> Option<&'static str> {
        match self {
            Self::Ready => None,
            Self::ThresholdApplies => Some("threshold_applies"),
            Self::NoResumeSession => Some("no_resume_session"),
            Self::AccountChanged => Some("account_changed"),
            Self::AfBound => Some("af_bound"),
            Self::ProviderDelegated => Some("provider_delegated"),
            Self::TurnActive => Some("turn_active"),
            Self::ChildSessionActive => Some("child_session_active"),
            Self::ApprovalPending => Some("approval_pending"),
            Self::PriorTurnUnsettled => Some("prior_turn_unsettled"),
            Self::UsageUnknown => Some("usage_unknown"),
            Self::BelowMinUsage => Some("below_min_usage"),
            Self::CacheLifetimeUnknown => Some("cache_lifetime_unknown"),
            Self::CacheAlive => Some("cache_alive"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct IdleCompactionQuery<'a> {
    pub session_id: &'a str,
    pub exclude_turn_id: Option<&'a str>,
    pub context_window_tokens: Option<i64>,
    pub now_ms: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct IdleCompactionStatus {
    pub verdict: IdleCompactionVerdict,
    pub min_used_percent: u8,
    pub min_used_tokens: Option<i64>,
    pub used_tokens: Option<i64>,
    pub cache_lifetime_ms: Option<i64>,
    pub idle_ms: Option<i64>,
}

impl IdleCompactionStatus {
    pub fn into_summary(
        self,
        threshold_tokens: Option<i64>,
        idle_compact_count: u64,
    ) -> SessionIdleCompactionSummary {
        let threshold_applies = threshold_tokens
            .filter(|&limit| limit > 0)
            .zip(self.used_tokens)
            .is_some_and(|(limit, used)| used >= limit);
        let verdict = if self.verdict == IdleCompactionVerdict::Ready && threshold_applies {
            IdleCompactionVerdict::ThresholdApplies
        } else {
            self.verdict
        };
        SessionIdleCompactionSummary {
            owner: IDLE_COMPACTION_OWNER.to_string(),
            source: IDLE_COMPACTION_SOURCE.to_string(),
            min_used_percent: self.min_used_percent,
            min_used_tokens: self.min_used_tokens,
            cache_lifetime_ms: self.cache_lifetime_ms,
            would_trigger: verdict.would_trigger(),
            blocked_reason: verdict.blocked_reason().map(ToString::to_string),
            idle_compact_count,
        }
    }
}

pub fn defer_idle_summary_to_account_change(
    idle: &mut SessionIdleCompactionSummary,
    account_changes: impl FnOnce() -> Result<bool, DbError>,
) -> Result<(), DbError> {
    let no_session = IdleCompactionVerdict::NoResumeSession.blocked_reason();
    if idle.blocked_reason.as_deref() == no_session || !account_changes()? {
        return Ok(());
    }
    let verdict = IdleCompactionVerdict::AccountChanged;
    idle.would_trigger = verdict.would_trigger();
    idle.blocked_reason = verdict.blocked_reason().map(ToString::to_string);
    Ok(())
}

struct SessionGate {
    provider: String,
    resume_token: Option<String>,
    start_meta: Option<String>,
    af_run: Option<String>,
}

struct PriorTurn {
    id: String,
    status: String,
    completed_at: Option<String>,
}

struct PriorUsage {
    provider: String,
    last_context_tokens: i64,
    cache_write_1h_tokens: i64,
    updated_at: Option<String>,
    ts: String,
}

fn is_blank(raw: Option<&str>) -> bool {
    raw.is_none_or(|v| v.trim().is_empty())
}

fn load_session_gate(conn: &Connection, session_id: &str) -> Result<Option<SessionGate>, DbError> {
    Ok(conn
        .query_row(
            "SELECT provider, resume_token, start_meta, af_run FROM sessions WHERE id = ?1 LIMIT 1",
            [session_id],
            |r| {
                Ok(SessionGate {
                    provider: r.get(0)?,
                    resume_token: r.get(1)?,
                    start_meta: r.get(2)?,
                    af_run: r.get(3)?,
                })
            },
        )
        .optional()?)
}

fn has_active_turn(
    conn: &Connection,
    session_id: &str,
    exclude_turn_id: Option<&str>,
) -> Result<bool, DbError> {
    Ok(conn.query_row(
        "SELECT EXISTS(
            SELECT 1 FROM turns
            WHERE session_id = ?1 AND (?2 IS NULL OR id != ?2)
              AND status IN ('running', 'starting', 'waiting')
        )",
        params![session_id, exclude_turn_id],
        |r| r.get(0),
    )?)
}

fn has_active_child_session(conn: &Connection, session_id: &str) -> Result<bool, DbError> {
    Ok(conn.query_row(
        "SELECT EXISTS(
            SELECT 1 FROM sessions child
            JOIN turns t ON t.session_id = child.id
            WHERE child.parent_session_id = ?1
              AND t.status IN ('queued', 'running', 'starting', 'waiting')
        )",
        [session_id],
        |r| r.get(0),
    )?)
}

fn has_pending_approval(conn: &Connection, session_id: &str, now_ms: i64) -> Result<bool, DbError> {
    let open_inbox: bool = conn.query_row(
        "SELECT EXISTS(
            SELECT 1 FROM inbox_items
            WHERE session_id = ?1 AND kind IN ('approval', 'question')
              AND (status = 'open'
                   OR (resolved_at IS NULL AND status NOT IN ('resolved', 'dismissed')))
        )",
        [session_id],
        |r| r.get(0),
    )?;
    if open_inbox {
        return Ok(true);
    }
    let mut stmt = conn.prepare(
        "SELECT expires_at FROM session_tool_approvals
         WHERE session_id = ?1 AND status IN (?2, ?3)",
    )?;
    let expiries = stmt.query_map(
        params![
            session_id,
            TOOL_APPROVAL_STATUS_PENDING,
            TOOL_APPROVAL_STATUS_APPROVED
        ],
        |r| r.get::<_, String>(0),
    )?;
    for expiry in expiries {
        if parse_rfc3339_millis(&expiry?).is_none_or(|ms| ms > now_ms) {
            return Ok(true);
        }
    }
    Ok(false)
}

fn load_prior_turn(
    conn: &Connection,
    session_id: &str,
    exclude_turn_id: Option<&str>,
) -> Result<Option<PriorTurn>, DbError> {
    Ok(conn
        .query_row(
            "SELECT id, status, completed_at FROM turns
             WHERE session_id = ?1 AND (?2 IS NULL OR id != ?2) AND status != 'queued'
             ORDER BY COALESCE(completed_at, started_at) DESC, started_at DESC, rowid DESC
             LIMIT 1",
            params![session_id, exclude_turn_id],
            |r| {
                Ok(PriorTurn {
                    id: r.get(0)?,
                    status: r.get(1)?,
                    completed_at: r.get(2)?,
                })
            },
        )
        .optional()?)
}

fn has_unfinished_items(
    conn: &Connection,
    session_id: &str,
    turn_id: &str,
) -> Result<bool, DbError> {
    Ok(conn.query_row(
        "SELECT EXISTS(
            SELECT 1 FROM items
            WHERE session_id = ?1 AND turn_id = ?2 AND status = 'in_progress'
        )",
        params![session_id, turn_id],
        |r| r.get(0),
    )?)
}

fn load_prior_usage(
    conn: &Connection,
    session_id: &str,
    turn_id: &str,
) -> Result<Option<PriorUsage>, DbError> {
    Ok(conn
        .query_row(
            "SELECT provider, COALESCE(last_context_tokens, 0),
                    COALESCE(cache_write_1h_tokens, 0), updated_at, ts
             FROM usage_ledger
             WHERE session_id = ?1 AND turn_id = ?2 AND COALESCE(tokens_observed, 1) != 0
             LIMIT 1",
            params![session_id, turn_id],
            |r| {
                Ok(PriorUsage {
                    provider: r.get(0)?,
                    last_context_tokens: r.get(1)?,
                    cache_write_1h_tokens: r.get(2)?,
                    updated_at: r.get(3)?,
                    ts: r.get(4)?,
                })
            },
        )
        .optional()?)
}

fn last_activity_ms(turn: &PriorTurn, usage: &PriorUsage) -> Option<i64> {
    let completed = parse_rfc3339_millis(turn.completed_at.as_deref()?)?;
    let recorded = parse_rfc3339_millis(&usage.ts)?;
    let updated = match usage.updated_at.as_deref() {
        Some(raw) => parse_rfc3339_millis(raw)?,
        None => recorded,
    };
    Some(completed.max(recorded).max(updated))
}

pub(crate) fn evaluate_idle_compaction_on_conn(
    conn: &Connection,
    policy: IdleCompactionPolicy,
    query: IdleCompactionQuery<'_>,
) -> Result<IdleCompactionStatus, DbError> {
    let mut status = IdleCompactionStatus {
        verdict: IdleCompactionVerdict::NoResumeSession,
        min_used_percent: policy.min_used_percent,
        min_used_tokens: query
            .context_window_tokens
            .filter(|&window| window > 0)
            .map(|window| window * i64::from(policy.min_used_percent) / 100),
        used_tokens: None,
        cache_lifetime_ms: None,
        idle_ms: None,
    };
    let sid = query.session_id.trim();
    let Some(gate) = load_session_gate(conn, sid)? else {
        return Ok(status);
    };
    let prior_turn = load_prior_turn(conn, sid, query.exclude_turn_id)?;
    let prior_usage = match prior_turn.as_ref() {
        Some(turn) => load_prior_usage(conn, sid, &turn.id)?,
        None => None,
    };
    if let (Some(turn), Some(usage)) = (prior_turn.as_ref(), prior_usage.as_ref()) {
        status.used_tokens = Some(usage.last_context_tokens).filter(|&tokens| tokens > 0);
        status.cache_lifetime_ms = (usage.cache_write_1h_tokens > 0
            && normalize_ledger_provider(&gate.provider) == usage.provider)
            .then_some(ONE_HOUR_CACHE_LIFETIME_MS);
        status.idle_ms = last_activity_ms(turn, usage).map(|last| query.now_ms - last);
    }
    status.verdict = if is_blank(gate.resume_token.as_deref()) {
        IdleCompactionVerdict::NoResumeSession
    } else if !is_blank(gate.af_run.as_deref()) || sid.starts_with(AF_SESSION_ID_PREFIX) {
        IdleCompactionVerdict::AfBound
    } else if parse_session_auto_compact_override(gate.start_meta.as_deref())
        == SessionAutoCompactOverride::ProviderDelegated
    {
        IdleCompactionVerdict::ProviderDelegated
    } else if has_active_turn(conn, sid, query.exclude_turn_id)? {
        IdleCompactionVerdict::TurnActive
    } else if has_active_child_session(conn, sid)? {
        IdleCompactionVerdict::ChildSessionActive
    } else if has_pending_approval(conn, sid, query.now_ms)? {
        IdleCompactionVerdict::ApprovalPending
    } else if let Some(turn) = prior_turn.as_ref()
        && (turn.status != "completed" || has_unfinished_items(conn, sid, &turn.id)?)
    {
        IdleCompactionVerdict::PriorTurnUnsettled
    } else {
        judge_usage_and_lifetime(&status)
    };
    Ok(status)
}

fn judge_usage_and_lifetime(status: &IdleCompactionStatus) -> IdleCompactionVerdict {
    let (Some(used), Some(minimum)) = (status.used_tokens, status.min_used_tokens) else {
        return IdleCompactionVerdict::UsageUnknown;
    };
    if used < minimum {
        return IdleCompactionVerdict::BelowMinUsage;
    }
    let (Some(lifetime), Some(idle)) = (status.cache_lifetime_ms, status.idle_ms) else {
        return IdleCompactionVerdict::CacheLifetimeUnknown;
    };
    if idle < lifetime {
        return IdleCompactionVerdict::CacheAlive;
    }
    IdleCompactionVerdict::Ready
}

fn has_usage_since_last_compaction(
    conn: &Connection,
    session_id: &str,
    exclude_turn_id: Option<&str>,
) -> Result<bool, DbError> {
    let compacted_at_ms: Option<i64> = conn
        .query_row(
            "SELECT CAST(updated_at AS INTEGER) FROM desk_flags WHERE key = ?1 LIMIT 1",
            [format!("session_compact_counts:{}", session_id.trim())],
            |r| r.get(0),
        )
        .optional()?;
    let measured_at: Option<String> = conn
        .query_row(
            "SELECT COALESCE(updated_at, ts) FROM usage_ledger
             WHERE session_id = ?1 AND (?2 IS NULL OR turn_id != ?2)
             ORDER BY updated_at DESC, ts DESC, rowid DESC
             LIMIT 1",
            params![session_id, exclude_turn_id],
            |r| r.get(0),
        )
        .optional()?;
    let measured_at_ms = measured_at.as_deref().and_then(parse_rfc3339_millis);
    Ok(compacted_at_ms
        .zip(measured_at_ms)
        .is_some_and(|(compacted, measured)| measured > compacted))
}

impl DeskDb {
    pub fn last_turn_chose_host_login(&self, session_id: &str) -> Result<bool, DbError> {
        self.with_conn(|conn| {
            let sid = session_id.trim();
            let Some(turn) = load_prior_turn(conn, sid, None)? else {
                return Ok(false);
            };
            Ok(turn_model_on_conn(conn, sid, &turn.id)?
                .is_some_and(|chosen| chosen.subscription_only && chosen.account_id.is_none()))
        })
    }

    pub fn evaluate_idle_compaction(
        &self,
        policy: IdleCompactionPolicy,
        query: IdleCompactionQuery<'_>,
    ) -> Result<IdleCompactionStatus, DbError> {
        self.with_conn(|conn| evaluate_idle_compaction_on_conn(conn, policy, query))
    }

    pub fn idle_compaction_explains_context_drop(
        &self,
        session_id: &str,
        exclude_turn_id: Option<&str>,
        previous_context_tokens: Option<i64>,
    ) -> Result<bool, DbError> {
        let Some(previous) = previous_context_tokens else {
            return Ok(false);
        };
        self.with_conn(|conn| {
            let counts = read_session_compaction_counts_on_conn(conn, session_id)?;
            if counts.last_reason.as_deref() != Some(IDLE_COMPACTION_REASON)
                || counts.last_context_tokens != Some(previous)
            {
                return Ok(false);
            }
            Ok(!has_usage_since_last_compaction(
                conn,
                session_id,
                exclude_turn_id,
            )?)
        })
    }
}
