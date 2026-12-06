use chrono::{DateTime, Utc};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::migrate::{DbError, DeskDb};
use crate::settings::normalize_provider_id;
use crate::write::{now_iso, with_write_tx};

const SAME_RESET_MS: i64 = 120_000;

/// Canonical initiator classification for Desk provider turns and `usage_ledger` rows (`CONTRACTS.md` §26.7).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TurnInitiatorKind {
    #[default]
    Owner,
    OwnerRoutine,
    ChannelNonOwner,
    ExternalEvent,
    NonOwner,
}

impl TurnInitiatorKind {
    /// Returns the stable database representation for `usage_ledger.initiator_kind`.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Owner => "owner",
            Self::OwnerRoutine => "owner_routine",
            Self::ChannelNonOwner => "channel_non_owner",
            Self::ExternalEvent => "external_event",
            Self::NonOwner => "non_owner",
        }
    }

    /// Returns `true` only when the turn was initiated by the Desk installation owner or an owner-configured local routine.
    pub const fn is_owner(self) -> bool {
        matches!(self, Self::Owner | Self::OwnerRoutine)
    }

    /// Parses a serialized initiator string, failing closed to `NonOwner` for unknown values.
    pub fn parse_normalized(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "owner" | "user" | "human" | "desktop_owner" | "local_human" => Self::Owner,
            "owner_routine" | "routine" | "schedule" | "cron" => Self::OwnerRoutine,
            "channel_non_owner" | "guest" | "channel_guest" | "non_owner_channel" | "channel" => {
                Self::ChannelNonOwner
            }
            "external_event"
            | "external"
            | "webhook"
            | "github"
            | "unapproved_external"
            | "automation" => Self::ExternalEvent,
            _ => Self::NonOwner,
        }
    }

    /// Derives the initiator kind from a session's `startedBy` JSON payload and optional `automation_run_id`.
    pub fn from_session_started_by(started_by: &Value, automation_run_id: Option<&str>) -> Self {
        let has_automation_run = automation_run_id.is_some_and(|s| !s.trim().is_empty());
        match started_by {
            Value::Null => {
                if has_automation_run {
                    Self::ExternalEvent
                } else {
                    Self::Owner
                }
            }
            Value::String(s) => {
                let trimmed = s.trim();
                if trimmed.is_empty() {
                    if has_automation_run {
                        Self::ExternalEvent
                    } else {
                        Self::Owner
                    }
                } else {
                    Self::parse_normalized(trimmed)
                }
            }
            Value::Object(obj) => {
                let owner_approved = obj
                    .get("ownerApproved")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                let sender_is_owner = obj
                    .get("senderIsOwner")
                    .or_else(|| obj.get("isOwner"))
                    .and_then(Value::as_bool);
                let kind = obj
                    .get("kind")
                    .or_else(|| obj.get("type"))
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .unwrap_or_default();
                if kind.is_empty() {
                    if sender_is_owner == Some(false) {
                        return Self::ChannelNonOwner;
                    }
                    return if has_automation_run && !owner_approved {
                        Self::ExternalEvent
                    } else {
                        Self::Owner
                    };
                }
                let lower = kind.to_ascii_lowercase();
                match lower.as_str() {
                    "owner" | "user" | "human" | "desktop_owner" | "local_human" => {
                        if sender_is_owner == Some(false) {
                            Self::ChannelNonOwner
                        } else {
                            Self::Owner
                        }
                    }
                    "owner_routine" | "routine" | "schedule" | "cron" => Self::OwnerRoutine,
                    "channel" => {
                        if sender_is_owner == Some(true) {
                            Self::Owner
                        } else {
                            Self::ChannelNonOwner
                        }
                    }
                    "channel_non_owner" | "guest" | "channel_guest" | "non_owner_channel" => {
                        Self::ChannelNonOwner
                    }
                    "external_event"
                    | "external"
                    | "webhook"
                    | "github"
                    | "unapproved_external"
                    | "automation" => {
                        if owner_approved {
                            Self::Owner
                        } else {
                            Self::ExternalEvent
                        }
                    }
                    _ => Self::NonOwner,
                }
            }
            _ => Self::NonOwner,
        }
    }

    /// Derives the initiator kind from a raw serialized `sessions.started_by` database string.
    pub fn from_session_started_by_raw(raw: &str, automation_run_id: Option<&str>) -> Self {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return if automation_run_id.is_some_and(|s| !s.trim().is_empty()) {
                Self::ExternalEvent
            } else {
                Self::Owner
            };
        }
        if let Ok(val) = serde_json::from_str::<Value>(trimmed) {
            return Self::from_session_started_by(&val, automation_run_id);
        }
        Self::parse_normalized(trimmed)
    }

    /// Derives a fallback initiator kind from a usage `source` label when `initiator_kind` is omitted.
    pub fn from_source(source: &str, automation_id: Option<&str>) -> Self {
        if automation_id.is_some_and(|s| !s.trim().is_empty()) {
            return Self::ExternalEvent;
        }
        match source.trim().to_ascii_lowercase().as_str() {
            "" | "user" | "bot" | "room" | "factory" | "owner" => Self::Owner,
            "routine" | "owner_routine" | "schedule" | "cron" => Self::OwnerRoutine,
            "channel_non_owner" | "guest" | "channel" => Self::ChannelNonOwner,
            "automation" | "external" | "external_event" | "webhook" | "github" => {
                Self::ExternalEvent
            }
            _ => Self::NonOwner,
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct RecordTurnUsageInput {
    pub session_id: String,
    pub turn_id: String,
    pub thread_id: String,
    pub project_id: Option<String>,
    pub provider: String,
    pub account_id: Option<String>,
    pub model: String,
    pub role: String,
    pub source: String,
    pub automation_id: Option<String>,
    pub input_tokens: i64,
    pub output_tokens: i64,
    pub cache_read_tokens: i64,
    pub cache_write_tokens: i64,
    pub reasoning_tokens: i64,
    pub reported_cost_usd: Option<f64>,
    pub ts: Option<String>,
    pub turn_kind: Option<String>,
    pub api_request_count: Option<i64>,
    pub last_context_tokens: Option<i64>,
    pub cache_write_5m_tokens: Option<i64>,
    pub cache_write_1h_tokens: Option<i64>,
    pub idle_gap_ms: Option<i64>,
    pub prefix_sha256: Option<String>,
    pub peak_context_tokens: Option<i64>,
    pub started_at: Option<i64>,
    pub initiator_kind: Option<String>,
}

#[derive(Debug, Clone)]
pub struct RecordRateLimitWindowInput {
    pub account_id: String,
    pub provider: String,
    pub window_id: String,
    pub status: String,
    pub used_percent: Option<f64>,
    pub resets_at: Option<String>,
    pub observed_at: Option<String>,
    pub session_id: Option<String>,
}

#[derive(Debug, Clone)]
pub struct SessionUsageAttribution {
    pub project_id: Option<String>,
    pub provider: String,
    pub account_id: String,
    pub model: String,
    pub role: String,
    pub source: String,
    pub automation_id: Option<String>,
    pub initiator_kind: String,
}

struct StoredRateLimitWindow {
    used_percent: Option<f64>,
    used_percent_at: Option<String>,
    observed_at: String,
    resets_at: Option<String>,
}

fn non_empty_trimmed(raw: Option<&str>) -> Option<String> {
    raw.map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
}

fn normalize_ledger_provider(raw: &str) -> String {
    let lower = raw.trim().to_ascii_lowercase();
    let normalized = normalize_provider_id(&lower);
    if normalized.is_empty() {
        "unknown".to_string()
    } else {
        normalized.to_string()
    }
}

fn normalize_reported_cost(reported: Option<f64>, total_tokens: i64) -> Option<f64> {
    match reported {
        None => None,
        Some(cost) if !cost.is_finite() || cost < 0.0 => None,
        Some(cost) if cost == 0.0 && total_tokens > 0 => None,
        Some(cost) => Some(cost),
    }
}

fn parse_rfc3339_millis(raw: &str) -> Option<i64> {
    DateTime::parse_from_rfc3339(raw.trim())
        .ok()
        .map(|dt| dt.timestamp_millis())
}

fn same_reset(stored: &str, next: &str) -> bool {
    match (parse_rfc3339_millis(stored), parse_rfc3339_millis(next)) {
        (Some(a), Some(b)) => (a - b).abs() <= SAME_RESET_MS,
        _ => stored == next,
    }
}

fn load_stored_window(
    conn: &Connection,
    account_id: &str,
    window_id: &str,
) -> Result<Option<StoredRateLimitWindow>, DbError> {
    conn.query_row(
        "SELECT used_percent, used_percent_at, observed_at, resets_at
         FROM rate_limit_windows
         WHERE account_id = ?1 AND window_id = ?2
         LIMIT 1",
        params![account_id, window_id],
        |r| {
            Ok(StoredRateLimitWindow {
                used_percent: r.get(0)?,
                used_percent_at: r.get(1)?,
                observed_at: r.get(2)?,
                resets_at: r.get(3)?,
            })
        },
    )
    .optional()
    .map_err(DbError::from)
}

fn resolve_percent_fields(
    next: Option<f64>,
    prev: Option<&StoredRateLimitWindow>,
    observed_at: &str,
) -> (Option<f64>, Option<String>) {
    if let Some(pct) = next.filter(|v| v.is_finite()) {
        return (Some(pct.clamp(0.0, 100.0)), Some(observed_at.to_string()));
    }
    let Some(prev) = prev else {
        return (None, None);
    };
    let Some(prev_pct) = prev.used_percent else {
        return (None, None);
    };
    let still_active = match (
        prev.resets_at.as_deref().and_then(parse_rfc3339_millis),
        parse_rfc3339_millis(observed_at),
    ) {
        (Some(reset_ms), Some(obs_ms)) => reset_ms > obs_ms,
        _ => false,
    };
    if !still_active {
        return (None, None);
    }
    let at = prev
        .used_percent_at
        .clone()
        .unwrap_or_else(|| prev.observed_at.clone());
    (Some(prev_pct), Some(at))
}

fn extract_started_by_kind(raw: &str) -> String {
    let trimmed = raw.trim();
    if let Ok(val) = serde_json::from_str::<Value>(trimmed) {
        match val {
            Value::String(s) => {
                let kind = s.trim();
                if kind.is_empty() || kind.eq_ignore_ascii_case("human") {
                    return "user".to_string();
                }
                return kind.to_string();
            }
            Value::Object(obj) => {
                if let Some(kind) = obj
                    .get("kind")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    if kind.eq_ignore_ascii_case("human") {
                        return "user".to_string();
                    }
                    return kind.to_string();
                }
            }
            _ => {}
        }
    }
    if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("human") {
        "user".to_string()
    } else {
        trimmed.to_string()
    }
}

fn source_of_session(started_by_kind: &str, autonomy_mode: Option<&str>) -> String {
    let is_factory = matches!(
        autonomy_mode.map(str::trim),
        Some("software_factory" | "dark_factory")
    );
    if started_by_kind == "user" {
        "user".to_string()
    } else if is_factory {
        "factory".to_string()
    } else {
        started_by_kind.to_string()
    }
}

struct RawSessionAttributionRow {
    project_id: Option<String>,
    provider: String,
    account_id: Option<String>,
    model: Option<String>,
    role: String,
    started_by: String,
    automation_run_id: Option<String>,
}

#[derive(Debug, Clone)]
pub struct CodexCumulativeContext {
    pub codex_thread_id: String,
    pub is_resumed: bool,
    pub is_cumulative: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct CumulativeTokenCounts {
    input_tokens: i64,
    output_tokens: i64,
    cache_read_tokens: i64,
    cache_write_tokens: i64,
    reasoning_tokens: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct StoredCodexCumulativeState {
    prev: CumulativeTokenCounts,
    last_turn_id: String,
    last: CumulativeTokenCounts,
}

fn load_codex_cumulative_state(
    conn: &Connection,
    flag_key: &str,
) -> Result<Option<StoredCodexCumulativeState>, DbError> {
    let raw: Option<String> = conn
        .query_row(
            "SELECT value FROM desk_flags WHERE key = ?1 LIMIT 1",
            [flag_key],
            |r| r.get(0),
        )
        .optional()?;
    Ok(raw.and_then(|s| serde_json::from_str::<StoredCodexCumulativeState>(&s).ok()))
}

fn load_legacy_codex_prior_totals(
    conn: &Connection,
    session_id: &str,
    exclude_turn_id: &str,
    thread_id: &str,
) -> Result<CumulativeTokenCounts, DbError> {
    conn.query_row(
        "SELECT input_tokens,
                output_tokens,
                cache_read_tokens,
                cache_write_tokens,
                reasoning_tokens
         FROM usage_ledger
         WHERE session_id = ?1 AND provider = 'codex' AND source != 'bot' AND turn_id != ?2
         ORDER BY (thread_id = ?3) DESC, ts DESC, rowid DESC
         LIMIT 1",
        params![session_id, exclude_turn_id, thread_id.trim()],
        |r| {
            Ok(CumulativeTokenCounts {
                input_tokens: r.get::<_, i64>(0)?.max(0),
                output_tokens: r.get::<_, i64>(1)?.max(0),
                cache_read_tokens: r.get::<_, i64>(2)?.max(0),
                cache_write_tokens: r.get::<_, i64>(3)?.max(0),
                reasoning_tokens: r.get::<_, i64>(4)?.max(0),
            })
        },
    )
    .optional()
    .map(Option::unwrap_or_default)
    .map_err(DbError::from)
}

fn non_neg_delta(cur: i64, base: i64) -> i64 {
    cur.saturating_sub(base).max(0)
}

fn apply_codex_cumulative_delta(
    conn: &Connection,
    input: &mut RecordTurnUsageInput,
    ctx: &CodexCumulativeContext,
) -> Result<bool, DbError> {
    let tid = ctx.codex_thread_id.trim();
    if tid.is_empty() {
        let total = input.input_tokens.max(0)
            + input.output_tokens.max(0)
            + input.cache_read_tokens.max(0)
            + input.cache_write_tokens.max(0)
            + input.reasoning_tokens.max(0);
        return Ok(total > 0 || input.reported_cost_usd.is_some());
    }
    let session_id = input.session_id.trim();
    let turn_id = input.turn_id.trim();
    let flag_key = format!("codex_cum:{session_id}:{tid}");
    let cur = CumulativeTokenCounts {
        input_tokens: input.input_tokens.max(0),
        output_tokens: input.output_tokens.max(0),
        cache_read_tokens: input.cache_read_tokens.max(0),
        cache_write_tokens: input.cache_write_tokens.max(0),
        reasoning_tokens: input.reasoning_tokens.max(0),
    };
    let stored = load_codex_cumulative_state(conn, &flag_key)?;
    let mut baseline = if !ctx.is_resumed {
        if let Some(ref state) = stored
            && state.last_turn_id == turn_id
        {
            state.prev.clone()
        } else {
            CumulativeTokenCounts::default()
        }
    } else if let Some(ref state) = stored {
        if state.last_turn_id == turn_id {
            state.prev.clone()
        } else {
            state.last.clone()
        }
    } else {
        load_legacy_codex_prior_totals(conn, session_id, turn_id, &input.thread_id)?
    };
    let (delta_inp, delta_outp, delta_cr, delta_cw, delta_reas, next_last) = if ctx.is_cumulative {
        let cur_raw_in = cur.input_tokens + cur.cache_read_tokens;
        let base_raw_in = baseline.input_tokens + baseline.cache_read_tokens;
        if ctx.is_resumed
            && (cur_raw_in < base_raw_in || cur.output_tokens < baseline.output_tokens)
        {
            baseline = CumulativeTokenCounts::default();
        }
        let delta_raw_in = non_neg_delta(
            cur_raw_in,
            baseline.input_tokens + baseline.cache_read_tokens,
        );
        let delta_cr =
            non_neg_delta(cur.cache_read_tokens, baseline.cache_read_tokens).min(delta_raw_in);
        let delta_inp = delta_raw_in - delta_cr;
        let delta_outp = non_neg_delta(cur.output_tokens, baseline.output_tokens);
        let delta_cw = non_neg_delta(cur.cache_write_tokens, baseline.cache_write_tokens);
        let delta_reas = non_neg_delta(cur.reasoning_tokens, baseline.reasoning_tokens);
        let next_cache_read = baseline.cache_read_tokens.max(cur.cache_read_tokens);
        let next_input = cur_raw_in.saturating_sub(next_cache_read).max(0);
        let next_last = CumulativeTokenCounts {
            input_tokens: next_input,
            output_tokens: cur.output_tokens,
            cache_read_tokens: next_cache_read,
            cache_write_tokens: baseline.cache_write_tokens.max(cur.cache_write_tokens),
            reasoning_tokens: baseline.reasoning_tokens.max(cur.reasoning_tokens),
        };
        (
            delta_inp, delta_outp, delta_cr, delta_cw, delta_reas, next_last,
        )
    } else {
        let next_last = CumulativeTokenCounts {
            input_tokens: baseline.input_tokens + cur.input_tokens,
            output_tokens: baseline.output_tokens + cur.output_tokens,
            cache_read_tokens: baseline.cache_read_tokens + cur.cache_read_tokens,
            cache_write_tokens: baseline.cache_write_tokens + cur.cache_write_tokens,
            reasoning_tokens: baseline.reasoning_tokens + cur.reasoning_tokens,
        };
        (
            cur.input_tokens,
            cur.output_tokens,
            cur.cache_read_tokens,
            cur.cache_write_tokens,
            cur.reasoning_tokens,
            next_last,
        )
    };

    let next_state = StoredCodexCumulativeState {
        prev: baseline,
        last_turn_id: turn_id.to_string(),
        last: next_last,
    };
    let encoded = serde_json::to_string(&next_state)?;
    let updated_ms = Utc::now().timestamp_millis();
    conn.execute(
        "INSERT INTO desk_flags (key, value, updated_at) VALUES (?1, ?2, ?3)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
        params![flag_key, encoded, updated_ms],
    )?;

    input.input_tokens = delta_inp;
    input.output_tokens = delta_outp;
    input.cache_read_tokens = delta_cr;
    input.cache_write_tokens = delta_cw;
    input.reasoning_tokens = delta_reas;
    let delta_total = delta_inp + delta_outp + delta_cr + delta_cw + delta_reas;
    Ok(delta_total > 0 || input.reported_cost_usd.is_some())
}

fn resolve_turn_idle_gap_ms(
    conn: &Connection,
    session_id: &str,
    thread_id: &str,
    turn_id: &str,
    ts: &str,
    explicit: Option<i64>,
) -> Result<Option<i64>, DbError> {
    if let Some(ms) = explicit {
        return Ok(Some(ms.max(0)));
    }
    let existing: Option<Option<i64>> = conn
        .query_row(
            "SELECT idle_gap_ms FROM usage_ledger WHERE session_id = ?1 AND turn_id = ?2 LIMIT 1",
            params![session_id, turn_id],
            |r| r.get(0),
        )
        .optional()?;
    if let Some(Some(stored_gap)) = existing {
        return Ok(Some(stored_gap));
    }
    let Some(cur_ms) = parse_rfc3339_millis(ts) else {
        return Ok(None);
    };
    let prev_ts: Option<String> = conn
        .query_row(
            "SELECT COALESCE(updated_at, ts)
             FROM usage_ledger
             WHERE session_id = ?1 AND thread_id = ?2 AND turn_id != ?3
             ORDER BY ts DESC, updated_at DESC, rowid DESC
             LIMIT 1",
            params![session_id, thread_id, turn_id],
            |r| r.get(0),
        )
        .optional()?;
    let Some(prev_ms) = prev_ts.as_deref().and_then(parse_rfc3339_millis) else {
        return Ok(None);
    };
    if cur_ms < prev_ms {
        return Ok(None);
    }
    Ok(Some(cur_ms - prev_ms))
}

fn record_turn_usage_on_conn(
    conn: &Connection,
    input: &RecordTurnUsageInput,
) -> Result<(), DbError> {
    let session_id = input.session_id.trim();
    let turn_id = input.turn_id.trim();
    let thread_id = input.thread_id.trim();
    if session_id.is_empty() || turn_id.is_empty() || thread_id.is_empty() {
        return Err(DbError::InvalidInput {
            code: "invalid_usage_record",
            message: "session_id, turn_id, and thread_id are required".to_string(),
        });
    }
    let provider = normalize_ledger_provider(&input.provider);
    let account_id = non_empty_trimmed(input.account_id.as_deref())
        .unwrap_or_else(|| format!("default:{provider}"));
    let model = non_empty_trimmed(Some(&input.model)).unwrap_or_else(|| "default".to_string());
    let role = non_empty_trimmed(Some(&input.role)).unwrap_or_else(|| "agent".to_string());
    let source = non_empty_trimmed(Some(&input.source)).unwrap_or_else(|| "user".to_string());
    let project_id = non_empty_trimmed(input.project_id.as_deref());
    let automation_id = non_empty_trimmed(input.automation_id.as_deref());
    let input_tokens = input.input_tokens.max(0);
    let output_tokens = input.output_tokens.max(0);
    let cache_read_tokens = input.cache_read_tokens.max(0);
    let cache_write_tokens = input.cache_write_tokens.max(0);
    let reasoning_tokens = input.reasoning_tokens.max(0);
    let total_tokens =
        input_tokens + output_tokens + cache_read_tokens + cache_write_tokens + reasoning_tokens;
    let reported_cost_usd = normalize_reported_cost(input.reported_cost_usd, total_tokens);
    let ts = non_empty_trimmed(input.ts.as_deref()).unwrap_or_else(now_iso);
    let turn_kind =
        non_empty_trimmed(input.turn_kind.as_deref()).unwrap_or_else(|| "normal".to_string());
    let api_request_count = input.api_request_count.filter(|&c| c > 0).unwrap_or(1);
    let last_context_tokens = input.last_context_tokens.unwrap_or(0).max(0);
    let cache_write_1h_tokens = input.cache_write_1h_tokens.unwrap_or(0).max(0);
    let cache_write_5m_tokens = match input.cache_write_5m_tokens {
        Some(v) => v.max(0),
        None => {
            if cache_write_1h_tokens > 0 {
                cache_write_tokens.saturating_sub(cache_write_1h_tokens)
            } else if provider == "claude" {
                cache_write_tokens
            } else {
                0
            }
        }
    };
    let idle_gap_ms =
        resolve_turn_idle_gap_ms(conn, session_id, thread_id, turn_id, &ts, input.idle_gap_ms)?;
    let prefix_sha256 =
        non_empty_trimmed(input.prefix_sha256.as_deref()).map(|s| s.to_ascii_lowercase());
    let peak_context_tokens = input.peak_context_tokens.filter(|&v| v >= 0);
    let started_at = input.started_at.filter(|&ms| ms >= 0);
    let initiator_kind = non_empty_trimmed(input.initiator_kind.as_deref())
        .map(|raw| TurnInitiatorKind::parse_normalized(&raw))
        .unwrap_or_else(|| TurnInitiatorKind::from_source(&source, automation_id.as_deref()))
        .as_str();

    conn.execute(
        "INSERT INTO usage_ledger (
            session_id, turn_id, thread_id, project_id, provider, account_id,
            model, role, source, automation_id,
            input_tokens, output_tokens, cache_read_tokens, cache_write_tokens, reasoning_tokens,
            reported_cost_usd, ts, updated_at,
            turn_kind, api_request_count, last_context_tokens,
            cache_write_5m_tokens, cache_write_1h_tokens, idle_gap_ms,
            prefix_sha256, peak_context_tokens, started_at, initiator_kind
        ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?17, ?18, ?19, ?20, ?21, ?22, ?23, ?24, ?25, ?26, ?27)
        ON CONFLICT(session_id, turn_id) DO UPDATE SET
            thread_id = excluded.thread_id,
            project_id = excluded.project_id,
            provider = excluded.provider,
            account_id = excluded.account_id,
            model = excluded.model,
            role = excluded.role,
            source = excluded.source,
            automation_id = excluded.automation_id,
            input_tokens = excluded.input_tokens,
            output_tokens = excluded.output_tokens,
            cache_read_tokens = excluded.cache_read_tokens,
            cache_write_tokens = excluded.cache_write_tokens,
            reasoning_tokens = excluded.reasoning_tokens,
            reported_cost_usd = COALESCE(excluded.reported_cost_usd, usage_ledger.reported_cost_usd),
            updated_at = excluded.updated_at,
            turn_kind = excluded.turn_kind,
            api_request_count = excluded.api_request_count,
            last_context_tokens = excluded.last_context_tokens,
            cache_write_5m_tokens = excluded.cache_write_5m_tokens,
            cache_write_1h_tokens = excluded.cache_write_1h_tokens,
            idle_gap_ms = COALESCE(excluded.idle_gap_ms, usage_ledger.idle_gap_ms),
            prefix_sha256 = COALESCE(excluded.prefix_sha256, usage_ledger.prefix_sha256),
            peak_context_tokens = COALESCE(excluded.peak_context_tokens, usage_ledger.peak_context_tokens),
            started_at = COALESCE(excluded.started_at, usage_ledger.started_at),
            initiator_kind = CASE
                WHEN usage_ledger.initiator_kind NOT IN ('owner', 'owner_routine')
                     AND excluded.initiator_kind IN ('owner', 'owner_routine')
                THEN usage_ledger.initiator_kind
                ELSE excluded.initiator_kind
            END",
        params![
            session_id,
            turn_id,
            thread_id,
            project_id,
            provider,
            account_id,
            model,
            role,
            source,
            automation_id,
            input_tokens,
            output_tokens,
            cache_read_tokens,
            cache_write_tokens,
            reasoning_tokens,
            reported_cost_usd,
            ts,
            turn_kind,
            api_request_count,
            last_context_tokens,
            cache_write_5m_tokens,
            cache_write_1h_tokens,
            idle_gap_ms,
            prefix_sha256,
            peak_context_tokens,
            started_at,
            initiator_kind,
        ],
    )?;
    Ok(())
}

fn upsert_rate_limit_window_on_conn(
    conn: &Connection,
    input: &RecordRateLimitWindowInput,
) -> Result<(), DbError> {
    let provider = normalize_ledger_provider(&input.provider);
    let account_id =
        non_empty_trimmed(Some(&input.account_id)).unwrap_or_else(|| format!("default:{provider}"));
    let window_id =
        non_empty_trimmed(Some(&input.window_id)).ok_or_else(|| DbError::InvalidInput {
            code: "invalid_rate_limit_window",
            message: "window_id is required".to_string(),
        })?;
    let status = non_empty_trimmed(Some(&input.status)).unwrap_or_else(|| "ok".to_string());
    let observed_at = non_empty_trimmed(input.observed_at.as_deref()).unwrap_or_else(now_iso);
    let next_resets_at = non_empty_trimmed(input.resets_at.as_deref());
    let session_id = non_empty_trimmed(input.session_id.as_deref());

    if window_id == "account" && status == "ok" {
        conn.execute(
            "DELETE FROM rate_limit_windows WHERE account_id = ?1 AND window_id = 'account' AND provider = ?2",
            params![account_id, provider],
        )?;
        return Ok(());
    }
    let prev = load_stored_window(conn, &account_id, &window_id)?;
    let same_period = prev.as_ref().filter(|old| {
        old.resets_at
            .as_deref()
            .zip(next_resets_at.as_deref())
            .is_some_and(|(old, new)| same_reset(old, new))
    });
    let (used_percent, used_percent_at) =
        resolve_percent_fields(input.used_percent, same_period, &observed_at);
    let resets_at = match (
        prev.as_ref().and_then(|p| p.resets_at.as_deref()),
        next_resets_at.as_deref(),
    ) {
        (Some(stored), Some(next)) if same_reset(stored, next) => Some(stored.to_string()),
        _ => next_resets_at,
    };
    conn.execute(
        "INSERT INTO rate_limit_windows (
            account_id, provider, window_id, status, used_percent, used_percent_at,
            resets_at, observed_at, session_id
        ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
        ON CONFLICT(account_id, window_id) DO UPDATE SET
            provider = excluded.provider,
            status = excluded.status,
            used_percent = excluded.used_percent,
            used_percent_at = excluded.used_percent_at,
            resets_at = excluded.resets_at,
            observed_at = excluded.observed_at,
            session_id = COALESCE(excluded.session_id, rate_limit_windows.session_id)",
        params![
            account_id,
            provider,
            window_id,
            status,
            used_percent,
            used_percent_at,
            resets_at,
            observed_at,
            session_id,
        ],
    )?;
    Ok(())
}

impl DeskDb {
    pub fn session_usage_attribution(
        &self,
        session_id: &str,
    ) -> Result<Option<SessionUsageAttribution>, DbError> {
        self.with_conn(|conn| {
            let row: Option<RawSessionAttributionRow> = conn
                .query_row(
                    "SELECT project_id, provider, account_id, model, role, started_by, automation_run_id
                     FROM sessions WHERE id = ?1 LIMIT 1",
                    [session_id],
                    |r| {
                        Ok(RawSessionAttributionRow {
                            project_id: r.get(0)?,
                            provider: r.get(1)?,
                            account_id: r.get(2)?,
                            model: r.get(3)?,
                            role: r.get(4)?,
                            started_by: r.get(5)?,
                            automation_run_id: r.get(6)?,
                        })
                    },
                )
                .optional()?;
            let Some(RawSessionAttributionRow {
                project_id,
                provider: raw_provider,
                account_id: account_id_opt,
                model: model_opt,
                role,
                started_by: started_by_raw,
                automation_run_id,
            }) = row
            else {
                return Ok(None);
            };
            let provider = normalize_ledger_provider(&raw_provider);
            let account_id = non_empty_trimmed(account_id_opt.as_deref())
                .unwrap_or_else(|| format!("default:{provider}"));
            let model = non_empty_trimmed(model_opt.as_deref())
                .unwrap_or_else(|| "default".to_string());
            let autonomy_mode: Option<String> = if let Some(pid) = project_id.as_deref() {
                conn.query_row(
                    "SELECT autonomy_mode FROM projects WHERE id = ?1 LIMIT 1",
                    [pid],
                    |r| r.get(0),
                )
                .optional()?
            } else {
                None
            };
            let automation_id: Option<String> = if let Some(run_id) = automation_run_id.as_deref() {
                conn.query_row(
                    "SELECT automation_id FROM automation_runs WHERE id = ?1 LIMIT 1",
                    [run_id],
                    |r| r.get(0),
                )
                .optional()?
            } else {
                None
            };
            let started_by_kind = if automation_id.is_some() {
                "automation".to_string()
            } else {
                extract_started_by_kind(&started_by_raw)
            };
            let source = source_of_session(&started_by_kind, autonomy_mode.as_deref());
            let initiator_kind = TurnInitiatorKind::from_session_started_by_raw(
                &started_by_raw,
                automation_run_id.as_deref(),
            )
            .as_str()
            .to_string();
            Ok(Some(SessionUsageAttribution {
                project_id,
                provider,
                account_id,
                model,
                role: non_empty_trimmed(Some(&role)).unwrap_or_else(|| "agent".to_string()),
                source,
                automation_id,
                initiator_kind,
            }))
        })
    }

    pub fn record_turn_usage(&self, input: RecordTurnUsageInput) -> Result<(), DbError> {
        self.with_conn(|conn| with_write_tx(conn, |tx| record_turn_usage_on_conn(tx, &input)))
    }

    /// Counts `usage_ledger` rows for `provider` using subscription login where `initiator_kind` is non-owner.
    pub fn count_non_owner_subscription_usage_rows(&self, provider: &str) -> Result<i64, DbError> {
        let norm_provider = normalize_ledger_provider(provider);
        self.with_conn(|conn| {
            let count: i64 = conn.query_row(
                "SELECT COUNT(*)
                 FROM usage_ledger ul
                 LEFT JOIN provider_accounts pa
                   ON pa.id = ul.account_id
                 WHERE ul.provider = ?1
                   AND ul.initiator_kind NOT IN ('owner', 'owner_routine')
                   AND (pa.auth_mode IS NULL OR pa.auth_mode NOT IN ('api_key', 'local_none'))",
                [&norm_provider],
                |r| r.get(0),
            )?;
            Ok(count)
        })
    }

    pub fn upsert_rate_limit_window(
        &self,
        input: RecordRateLimitWindowInput,
    ) -> Result<(), DbError> {
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| upsert_rate_limit_window_on_conn(tx, &input))
        })
    }

    /// Reservations live on the shared connection: in-flight probes cannot survive a restart.
    pub fn begin_codex_quota_probe(&self, account: &str) -> Result<i64, DbError> {
        self.with_write_tx(|tx| {
            tx.execute_batch("CREATE TEMP TABLE IF NOT EXISTS codex_quota_probes (
                account_id TEXT PRIMARY KEY, generation INTEGER NOT NULL)")?;
            Ok(tx.query_row("INSERT INTO codex_quota_probes VALUES (?1, 1)
                ON CONFLICT(account_id) DO UPDATE SET generation = generation + 1 RETURNING generation",
                [account], |row| row.get(0))?)
        })
    }

    /// A manual account read is a complete snapshot of the ordinary meter, not a turn event.
    /// Keep prior windows as stale when the provider omits them or the read fails.
    pub fn apply_codex_quota_probe(
        &self,
        account: &str,
        generation: i64,
        started: &str,
        limits: Vec<RecordRateLimitWindowInput>,
    ) -> Result<bool, DbError> {
        self.with_write_tx(|tx| {
            let current: bool = tx.query_row("SELECT EXISTS(SELECT 1 FROM codex_quota_probes
                WHERE account_id = ?1 AND generation = ?2)", params![account, generation], |row| row.get(0))?;
            if !current {
                return Ok(false);
            }
            tx.execute("UPDATE rate_limit_windows SET status = 'stale' WHERE account_id = ?1 AND provider = 'codex'
                AND window_id != 'account' AND julianday(observed_at) <= julianday(?2)", params![account, started])?;
            for input in &limits {
                let newer: bool = tx.query_row("SELECT EXISTS(SELECT 1 FROM rate_limit_windows WHERE account_id = ?1
                    AND window_id = ?2 AND julianday(observed_at) > julianday(?3))", params![account, input.window_id, started], |r| r.get(0))?;
                if !newer {
                    upsert_rate_limit_window_on_conn(tx, input)?;
                }
            }
            Ok(true)
        })
    }

    pub fn record_turn_usage_and_limits(
        &self,
        usage: Option<RecordTurnUsageInput>,
        codex_cumulative: Option<CodexCumulativeContext>,
        limits: Vec<RecordRateLimitWindowInput>,
    ) -> Result<(), DbError> {
        self.with_write_tx(|tx| {
            record_turn_usage_and_limits_on_conn(tx, usage, codex_cumulative, &limits)
        })
    }
}

/// Persists turn usage and rate-limit windows inside an existing SQLite write transaction.
pub fn record_turn_usage_and_limits_on_conn(
    tx: &Connection,
    usage: Option<RecordTurnUsageInput>,
    codex_cumulative: Option<CodexCumulativeContext>,
    limits: &[RecordRateLimitWindowInput],
) -> Result<(), DbError> {
    if let Some(mut usage_input) = usage {
        let should_write = if let Some(ref ctx) = codex_cumulative
            && normalize_ledger_provider(&usage_input.provider) == "codex"
        {
            apply_codex_cumulative_delta(tx, &mut usage_input, ctx)?
        } else {
            true
        };
        if should_write {
            record_turn_usage_on_conn(tx, &usage_input)?;
        }
    }
    for window in limits {
        upsert_rate_limit_window_on_conn(tx, window)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use chrono::Duration;
    use serde_json::json;

    use super::*;

    fn migrations_dir() -> PathBuf {
        crate::test_support::migrations_dir()
    }

    #[test]
    fn record_turn_usage_upserts_and_estimates_unreported_cost() {
        let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("db");
        db.record_turn_usage(RecordTurnUsageInput {
            session_id: "s-est".to_string(),
            turn_id: "t-1".to_string(),
            thread_id: "th-1".to_string(),
            project_id: None,
            provider: "codex".to_string(),
            account_id: None,
            model: "gpt-5.4".to_string(),
            role: "agent".to_string(),
            source: "user".to_string(),
            automation_id: None,
            input_tokens: 1_000,
            output_tokens: 500,
            cache_read_tokens: 0,
            cache_write_tokens: 0,
            reasoning_tokens: 0,
            reported_cost_usd: Some(0.0),
            ts: Some("2026-11-30T01:00:00Z".to_string()),
            ..Default::default()
        })
        .expect("insert turn usage");

        db.record_turn_usage(RecordTurnUsageInput {
            session_id: "s-est".to_string(),
            turn_id: "t-1".to_string(),
            thread_id: "th-1".to_string(),
            project_id: None,
            provider: "codex".to_string(),
            account_id: None,
            model: "gpt-5.4".to_string(),
            role: "agent".to_string(),
            source: "user".to_string(),
            automation_id: None,
            input_tokens: 2_000,
            output_tokens: 1_000,
            cache_read_tokens: 1_000,
            cache_write_tokens: 0,
            reasoning_tokens: 100,
            reported_cost_usd: Some(0.0),
            ts: Some("2026-11-30T02:00:00Z".to_string()),
            ..Default::default()
        })
        .expect("upsert turn usage");

        let report = db
            .usage_report("2026-11-30", "2026-11-30", None)
            .expect("report");
        assert_eq!(report.totals.turns, 1);
        assert_eq!(report.totals.input_tokens, 2_000);
        assert_eq!(report.totals.output_tokens, 1_000);
        assert_eq!(report.totals.reasoning_tokens, 100);
        assert_eq!(report.totals.total_tokens, 4_000);
        assert!((report.totals.cost_usd - 0.02025).abs() < 1e-9);

        let sess = db.usage_session("s-est").expect("session usage");
        assert_eq!(sess.turns, 1);
        assert_eq!(sess.totals.total_tokens, 4_000);
        assert!((sess.totals.cost_usd - 0.02025).abs() < 1e-9);
    }

    #[test]
    fn upsert_rate_limit_window_preserves_percent_while_reset_is_future() {
        let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("db");
        let base = Utc::now();
        let future_reset_a =
            (base + Duration::hours(3)).to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
        let future_reset_b = (base + Duration::hours(3) + Duration::seconds(60))
            .to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
        let future_reset_next =
            (base + Duration::hours(8)).to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
        let obs_1 = base.to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
        let obs_2 = (base + Duration::hours(1)).to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
        let obs_after =
            (base + Duration::hours(2)).to_rfc3339_opts(chrono::SecondsFormat::Secs, true);

        db.upsert_rate_limit_window(RecordRateLimitWindowInput {
            account_id: "default:claude".to_string(),
            provider: "claude".to_string(),
            window_id: "5h".to_string(),
            status: "warning".to_string(),
            used_percent: Some(67.5),
            resets_at: Some(future_reset_a.clone()),
            observed_at: Some(obs_1.clone()),
            session_id: Some("s1".to_string()),
        })
        .expect("initial window");

        db.upsert_rate_limit_window(RecordRateLimitWindowInput {
            account_id: "default:claude".to_string(),
            provider: "claude".to_string(),
            window_id: "5h".to_string(),
            status: "limited".to_string(),
            used_percent: None,
            resets_at: Some(future_reset_b),
            observed_at: Some(obs_2),
            session_id: Some("s1".to_string()),
        })
        .expect("status-only window");

        let limits = db.usage_limits().expect("limits");
        assert_eq!(limits.windows.len(), 1);
        assert_eq!(limits.windows[0].status, "limited");
        assert_eq!(limits.windows[0].used_percent, Some(67.5));
        assert_eq!(
            limits.windows[0].used_percent_at.as_deref(),
            Some(obs_1.as_str())
        );
        assert_eq!(
            limits.windows[0].resets_at.as_deref(),
            Some(future_reset_a.as_str())
        );

        db.upsert_rate_limit_window(RecordRateLimitWindowInput {
            account_id: "default:claude".to_string(),
            provider: "claude".to_string(),
            window_id: "5h".to_string(),
            status: "ok".to_string(),
            used_percent: None,
            resets_at: Some(future_reset_next),
            observed_at: Some(obs_after),
            session_id: Some("s1".to_string()),
        })
        .expect("expired window cleared");

        let limits_after = db.usage_limits().expect("limits after reset");
        assert_eq!(limits_after.windows[0].status, "ok");
        assert_eq!(limits_after.windows[0].used_percent, None);
    }

    #[test]
    fn older_quota_probe_cannot_resurrect_an_omitted_window() {
        let db = DeskDb::open_in_memory(Some(&migrations_dir())).unwrap();
        let id = "subscribed";
        let observed = "2026-12-01T00:00:00Z";
        let older = db.begin_codex_quota_probe(id).unwrap();
        let newer = db.begin_codex_quota_probe(id).unwrap();
        assert!(
            db.apply_codex_quota_probe(id, newer, observed, vec![])
                .unwrap()
        );
        let weekly = RecordRateLimitWindowInput {
            account_id: id.into(),
            provider: "codex".into(),
            window_id: "weekly".into(),
            status: "ok".into(),
            used_percent: Some(1.0),
            resets_at: None,
            observed_at: Some(observed.into()),
            session_id: None,
        };
        assert!(
            !db.apply_codex_quota_probe(id, older, observed, vec![weekly])
                .unwrap()
        );
        assert!(db.usage_limits().unwrap().windows.is_empty());
    }

    #[test]
    fn record_turn_usage_and_limits_is_atomic_and_subtracts_codex_resumed_cumulative_deltas() {
        let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("db");
        let err = db.record_turn_usage_and_limits(
            Some(RecordTurnUsageInput {
                session_id: "s-atomic".to_string(),
                turn_id: "t-fail".to_string(),
                thread_id: "th-1".to_string(),
                project_id: None,
                provider: "codex".to_string(),
                account_id: None,
                model: "gpt-5.4".to_string(),
                role: "agent".to_string(),
                source: "user".to_string(),
                automation_id: None,
                input_tokens: 100,
                output_tokens: 20,
                cache_read_tokens: 0,
                cache_write_tokens: 0,
                reasoning_tokens: 0,
                reported_cost_usd: None,
                ts: Some("2026-11-30T01:00:00Z".to_string()),
                ..Default::default()
            }),
            None,
            vec![RecordRateLimitWindowInput {
                account_id: "default:codex".to_string(),
                provider: "codex".to_string(),
                window_id: "   ".to_string(),
                status: "ok".to_string(),
                used_percent: Some(10.0),
                resets_at: None,
                observed_at: None,
                session_id: Some("s-atomic".to_string()),
            }],
        );
        assert!(err.is_err());
        assert_eq!(
            db.usage_session("s-atomic").expect("sess").turns,
            0,
            "failed rate-limit write must roll back usage_ledger write"
        );

        let ctx_turn1 = CodexCumulativeContext {
            codex_thread_id: "codex-th-1".to_string(),
            is_resumed: false,
            is_cumulative: true,
        };
        db.record_turn_usage_and_limits(
            Some(RecordTurnUsageInput {
                session_id: "s-cum".to_string(),
                turn_id: "t-1".to_string(),
                thread_id: "th-root".to_string(),
                project_id: None,
                provider: "codex".to_string(),
                account_id: None,
                model: "gpt-5.4".to_string(),
                role: "agent".to_string(),
                source: "user".to_string(),
                automation_id: None,
                input_tokens: 80,
                output_tokens: 20,
                cache_read_tokens: 20,
                cache_write_tokens: 0,
                reasoning_tokens: 5,
                reported_cost_usd: None,
                ts: Some("2026-11-30T01:00:00Z".to_string()),
                ..Default::default()
            }),
            Some(ctx_turn1),
            Vec::new(),
        )
        .expect("turn 1");

        let ctx_turn2 = CodexCumulativeContext {
            codex_thread_id: "codex-th-1".to_string(),
            is_resumed: true,
            is_cumulative: true,
        };
        for _ in 0..2 {
            db.record_turn_usage_and_limits(
                Some(RecordTurnUsageInput {
                    session_id: "s-cum".to_string(),
                    turn_id: "t-2".to_string(),
                    thread_id: "th-root".to_string(),
                    project_id: None,
                    provider: "codex".to_string(),
                    account_id: None,
                    model: "gpt-5.4".to_string(),
                    role: "agent".to_string(),
                    source: "user".to_string(),
                    automation_id: None,
                    input_tokens: 100,
                    output_tokens: 35,
                    cache_read_tokens: 35,
                    cache_write_tokens: 0,
                    reasoning_tokens: 15,
                    reported_cost_usd: None,
                    ts: Some("2026-11-30T01:05:00Z".to_string()),
                    ..Default::default()
                }),
                Some(ctx_turn2.clone()),
                Vec::new(),
            )
            .expect("turn 2");
        }

        let summary = db.usage_session("s-cum").expect("summary");
        assert_eq!(summary.turns, 2);
        assert_eq!(summary.totals.input_tokens, 100);
        assert_eq!(summary.totals.cache_read_tokens, 35);
        assert_eq!(summary.totals.output_tokens, 35);
        assert_eq!(summary.totals.reasoning_tokens, 15);
        assert_eq!(summary.totals.total_tokens, 170);
    }

    #[test]
    fn codex_interrupted_incremental_and_legacy_sessions_avoid_double_counting() {
        let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("db");

        db.record_turn_usage_and_limits(
            Some(RecordTurnUsageInput {
                session_id: "s-int".to_string(),
                turn_id: "t-1".to_string(),
                thread_id: "th-root".to_string(),
                project_id: None,
                provider: "codex".to_string(),
                account_id: None,
                model: "gpt-5.4".to_string(),
                role: "agent".to_string(),
                source: "user".to_string(),
                automation_id: None,
                input_tokens: 80,
                output_tokens: 20,
                cache_read_tokens: 0,
                cache_write_tokens: 0,
                reasoning_tokens: 0,
                reported_cost_usd: None,
                ts: Some("2026-11-30T01:00:00Z".to_string()),
                ..Default::default()
            }),
            Some(CodexCumulativeContext {
                codex_thread_id: "codex-int-1".to_string(),
                is_resumed: false,
                is_cumulative: true,
            }),
            Vec::new(),
        )
        .expect("t1");

        db.record_turn_usage_and_limits(
            Some(RecordTurnUsageInput {
                session_id: "s-int".to_string(),
                turn_id: "t-2".to_string(),
                thread_id: "th-root".to_string(),
                project_id: None,
                provider: "codex".to_string(),
                account_id: None,
                model: "gpt-5.4".to_string(),
                role: "agent".to_string(),
                source: "user".to_string(),
                automation_id: None,
                input_tokens: 30,
                output_tokens: 10,
                cache_read_tokens: 0,
                cache_write_tokens: 0,
                reasoning_tokens: 0,
                reported_cost_usd: None,
                ts: Some("2026-11-30T01:02:00Z".to_string()),
                ..Default::default()
            }),
            Some(CodexCumulativeContext {
                codex_thread_id: "codex-int-1".to_string(),
                is_resumed: true,
                is_cumulative: false,
            }),
            Vec::new(),
        )
        .expect("t2 interrupted incremental");

        db.record_turn_usage_and_limits(
            Some(RecordTurnUsageInput {
                session_id: "s-int".to_string(),
                turn_id: "t-3".to_string(),
                thread_id: "th-root".to_string(),
                project_id: None,
                provider: "codex".to_string(),
                account_id: None,
                model: "gpt-5.4".to_string(),
                role: "agent".to_string(),
                source: "user".to_string(),
                automation_id: None,
                input_tokens: 120,
                output_tokens: 40,
                cache_read_tokens: 0,
                cache_write_tokens: 0,
                reasoning_tokens: 0,
                reported_cost_usd: None,
                ts: Some("2026-11-30T01:04:00Z".to_string()),
                ..Default::default()
            }),
            Some(CodexCumulativeContext {
                codex_thread_id: "codex-int-1".to_string(),
                is_resumed: true,
                is_cumulative: true,
            }),
            Vec::new(),
        )
        .expect("t3 resumed cumulative");

        let int_summary = db.usage_session("s-int").expect("int summary");
        assert_eq!(int_summary.turns, 3);
        assert_eq!(int_summary.totals.total_tokens, 160);

        for (turn_id, inp, outp, ts) in [
            ("leg-1", 80, 20, "2026-11-30T00:01:00Z"),
            ("leg-2", 120, 30, "2026-11-30T00:02:00Z"),
        ] {
            db.record_turn_usage(RecordTurnUsageInput {
                session_id: "s-legacy".to_string(),
                turn_id: turn_id.to_string(),
                thread_id: "th-leg".to_string(),
                project_id: None,
                provider: "codex".to_string(),
                account_id: None,
                model: "gpt-5.4".to_string(),
                role: "agent".to_string(),
                source: "user".to_string(),
                automation_id: None,
                input_tokens: inp,
                output_tokens: outp,
                cache_read_tokens: 0,
                cache_write_tokens: 0,
                reasoning_tokens: 0,
                reported_cost_usd: None,
                ts: Some(ts.to_string()),
                ..Default::default()
            })
            .expect("insert legacy row");
        }

        db.record_turn_usage_and_limits(
            Some(RecordTurnUsageInput {
                session_id: "s-legacy".to_string(),
                turn_id: "leg-3".to_string(),
                thread_id: "th-leg".to_string(),
                project_id: None,
                provider: "codex".to_string(),
                account_id: None,
                model: "gpt-5.4".to_string(),
                role: "agent".to_string(),
                source: "user".to_string(),
                automation_id: None,
                input_tokens: 150,
                output_tokens: 50,
                cache_read_tokens: 0,
                cache_write_tokens: 0,
                reasoning_tokens: 0,
                reported_cost_usd: None,
                ts: Some("2026-11-30T00:03:00Z".to_string()),
                ..Default::default()
            }),
            Some(CodexCumulativeContext {
                codex_thread_id: "codex-leg-1".to_string(),
                is_resumed: true,
                is_cumulative: true,
            }),
            Vec::new(),
        )
        .expect("legacy resume turn");

        let leg_csv = db.usage_csv("2026-11-30", "2026-11-30", None).expect("csv");
        let leg3_row = leg_csv
            .lines()
            .find(|l| l.contains("leg-3"))
            .expect("leg-3 row");
        assert!(
            leg3_row.contains(",30,20,0,0,0,"),
            "expected delta 30+20=50 in {leg3_row}"
        );
    }

    #[test]
    fn codex_cumulative_omitted_reasoning_tokens_does_not_reset_baseline() {
        let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("db");

        db.record_turn_usage_and_limits(
            Some(RecordTurnUsageInput {
                session_id: "s-reas".to_string(),
                turn_id: "r-1".to_string(),
                thread_id: "th-reas".to_string(),
                project_id: None,
                provider: "codex".to_string(),
                account_id: None,
                model: "gpt-5.4".to_string(),
                role: "agent".to_string(),
                source: "user".to_string(),
                automation_id: None,
                input_tokens: 100,
                output_tokens: 20,
                cache_read_tokens: 0,
                cache_write_tokens: 0,
                reasoning_tokens: 15,
                reported_cost_usd: None,
                ts: Some("2026-11-30T02:00:00Z".to_string()),
                ..Default::default()
            }),
            Some(CodexCumulativeContext {
                codex_thread_id: "codex-reas-1".to_string(),
                is_resumed: false,
                is_cumulative: true,
            }),
            Vec::new(),
        )
        .expect("turn 1");

        db.record_turn_usage_and_limits(
            Some(RecordTurnUsageInput {
                session_id: "s-reas".to_string(),
                turn_id: "r-2".to_string(),
                thread_id: "th-reas".to_string(),
                project_id: None,
                provider: "codex".to_string(),
                account_id: None,
                model: "gpt-5.4".to_string(),
                role: "agent".to_string(),
                source: "user".to_string(),
                automation_id: None,
                input_tokens: 160,
                output_tokens: 45,
                cache_read_tokens: 0,
                cache_write_tokens: 0,
                reasoning_tokens: 0,
                reported_cost_usd: None,
                ts: Some("2026-11-30T02:01:00Z".to_string()),
                ..Default::default()
            }),
            Some(CodexCumulativeContext {
                codex_thread_id: "codex-reas-1".to_string(),
                is_resumed: true,
                is_cumulative: true,
            }),
            Vec::new(),
        )
        .expect("turn 2");

        let csv = db.usage_csv("2026-11-30", "2026-11-30", None).expect("csv");
        let r2_row = csv.lines().find(|l| l.contains("r-2")).expect("r-2 row");
        assert!(
            r2_row.contains(",60,25,0,0,0,"),
            "expected delta in=60, out=25, reasoning=0 in {r2_row}"
        );
        let summary = db.usage_session("s-reas").expect("summary");
        assert_eq!(summary.totals.input_tokens, 160);
        assert_eq!(summary.totals.output_tokens, 45);
        assert_eq!(summary.totals.reasoning_tokens, 15);
    }

    #[test]
    fn codex_cumulative_omitted_reasoning_does_not_clamp_delta_total_negative() {
        let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("db");

        let mut turn1 = RecordTurnUsageInput {
            session_id: "s-reas-small".to_string(),
            turn_id: "rs-1".to_string(),
            thread_id: "th-reas-small".to_string(),
            project_id: None,
            provider: "codex".to_string(),
            account_id: None,
            model: "gpt-5.4".to_string(),
            role: "agent".to_string(),
            source: "user".to_string(),
            automation_id: None,
            input_tokens: 100,
            output_tokens: 20,
            cache_read_tokens: 0,
            cache_write_tokens: 0,
            reasoning_tokens: 15,
            reported_cost_usd: None,
            ts: Some("2026-11-30T02:10:00Z".to_string()),
            ..Default::default()
        };
        let recorded1 = db
            .with_conn(|conn| {
                super::apply_codex_cumulative_delta(
                    conn,
                    &mut turn1,
                    &CodexCumulativeContext {
                        codex_thread_id: "codex-reas-small-1".to_string(),
                        is_resumed: false,
                        is_cumulative: true,
                    },
                )
            })
            .expect("apply turn 1");
        assert!(recorded1);
        db.record_turn_usage(turn1).expect("record turn 1");

        let mut turn2 = RecordTurnUsageInput {
            session_id: "s-reas-small".to_string(),
            turn_id: "rs-2".to_string(),
            thread_id: "th-reas-small".to_string(),
            project_id: None,
            provider: "codex".to_string(),
            account_id: None,
            model: "gpt-5.4".to_string(),
            role: "agent".to_string(),
            source: "user".to_string(),
            automation_id: None,
            input_tokens: 105,
            output_tokens: 21,
            cache_read_tokens: 0,
            cache_write_tokens: 0,
            reasoning_tokens: 0,
            reported_cost_usd: None,
            ts: Some("2026-11-30T02:11:00Z".to_string()),
            ..Default::default()
        };
        let recorded2 = db
            .with_conn(|conn| {
                super::apply_codex_cumulative_delta(
                    conn,
                    &mut turn2,
                    &CodexCumulativeContext {
                        codex_thread_id: "codex-reas-small-1".to_string(),
                        is_resumed: true,
                        is_cumulative: true,
                    },
                )
            })
            .expect("apply turn 2");
        assert!(
            recorded2,
            "resumed turn with small positive delta must not be dropped"
        );
        assert_eq!(turn2.input_tokens, 5);
        assert_eq!(turn2.output_tokens, 1);
        assert_eq!(turn2.reasoning_tokens, 0);
        db.record_turn_usage(turn2).expect("record turn 2");

        let csv = db.usage_csv("2026-11-30", "2026-11-30", None).expect("csv");
        let r2_row = csv.lines().find(|l| l.contains("rs-2")).expect("rs-2 row");
        assert!(
            r2_row.contains(",5,1,0,0,0,"),
            "expected delta in=5, out=1, reasoning=0 in {r2_row}"
        );
    }

    #[test]
    fn codex_cumulative_omitted_cache_read_does_not_spike_on_next_turn() {
        let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("db");

        let mut turn1 = RecordTurnUsageInput {
            session_id: "s-cr-omit".to_string(),
            turn_id: "cr-1".to_string(),
            thread_id: "th-cr-omit".to_string(),
            project_id: None,
            provider: "codex".to_string(),
            account_id: None,
            model: "gpt-5.4".to_string(),
            role: "agent".to_string(),
            source: "user".to_string(),
            automation_id: None,
            input_tokens: 60,
            output_tokens: 10,
            cache_read_tokens: 40,
            cache_write_tokens: 0,
            reasoning_tokens: 0,
            reported_cost_usd: None,
            ts: Some("2026-11-30T03:00:00Z".to_string()),
            ..Default::default()
        };
        let r1 = db
            .with_conn(|conn| {
                super::apply_codex_cumulative_delta(
                    conn,
                    &mut turn1,
                    &CodexCumulativeContext {
                        codex_thread_id: "codex-cr-omit-1".to_string(),
                        is_resumed: false,
                        is_cumulative: true,
                    },
                )
            })
            .expect("turn 1");
        assert!(r1);
        assert_eq!(turn1.input_tokens, 60);
        assert_eq!(turn1.cache_read_tokens, 40);

        let mut turn2 = RecordTurnUsageInput {
            session_id: "s-cr-omit".to_string(),
            turn_id: "cr-2".to_string(),
            thread_id: "th-cr-omit".to_string(),
            project_id: None,
            provider: "codex".to_string(),
            account_id: None,
            model: "gpt-5.4".to_string(),
            role: "agent".to_string(),
            source: "user".to_string(),
            automation_id: None,
            input_tokens: 100,
            output_tokens: 10,
            cache_read_tokens: 0,
            cache_write_tokens: 0,
            reasoning_tokens: 0,
            reported_cost_usd: None,
            ts: Some("2026-11-30T03:01:00Z".to_string()),
            ..Default::default()
        };
        let r2 = db
            .with_conn(|conn| {
                super::apply_codex_cumulative_delta(
                    conn,
                    &mut turn2,
                    &CodexCumulativeContext {
                        codex_thread_id: "codex-cr-omit-1".to_string(),
                        is_resumed: true,
                        is_cumulative: true,
                    },
                )
            })
            .expect("turn 2");
        assert!(!r2);
        assert_eq!(turn2.input_tokens, 0);
        assert_eq!(turn2.cache_read_tokens, 0);

        let mut turn3 = RecordTurnUsageInput {
            session_id: "s-cr-omit".to_string(),
            turn_id: "cr-3".to_string(),
            thread_id: "th-cr-omit".to_string(),
            project_id: None,
            provider: "codex".to_string(),
            account_id: None,
            model: "gpt-5.4".to_string(),
            role: "agent".to_string(),
            source: "user".to_string(),
            automation_id: None,
            input_tokens: 60,
            output_tokens: 10,
            cache_read_tokens: 40,
            cache_write_tokens: 0,
            reasoning_tokens: 0,
            reported_cost_usd: None,
            ts: Some("2026-11-30T03:02:00Z".to_string()),
            ..Default::default()
        };
        let r3 = db
            .with_conn(|conn| {
                super::apply_codex_cumulative_delta(
                    conn,
                    &mut turn3,
                    &CodexCumulativeContext {
                        codex_thread_id: "codex-cr-omit-1".to_string(),
                        is_resumed: true,
                        is_cumulative: true,
                    },
                )
            })
            .expect("turn 3");
        assert!(!r3);
        assert_eq!(turn3.input_tokens, 0);
        assert_eq!(turn3.cache_read_tokens, 0);

        let mut inc1 = RecordTurnUsageInput {
            session_id: "s-cr-inc".to_string(),
            turn_id: "cri-1".to_string(),
            thread_id: "th-cr-inc".to_string(),
            project_id: None,
            provider: "codex".to_string(),
            account_id: None,
            model: "gpt-5.4".to_string(),
            role: "agent".to_string(),
            source: "user".to_string(),
            automation_id: None,
            input_tokens: 60,
            output_tokens: 10,
            cache_read_tokens: 40,
            cache_write_tokens: 0,
            reasoning_tokens: 0,
            reported_cost_usd: None,
            ts: Some("2026-11-30T03:03:00Z".to_string()),
            ..Default::default()
        };
        assert!(
            db.with_conn(|conn| {
                super::apply_codex_cumulative_delta(
                    conn,
                    &mut inc1,
                    &CodexCumulativeContext {
                        codex_thread_id: "codex-cr-inc-1".to_string(),
                        is_resumed: false,
                        is_cumulative: true,
                    },
                )
            })
            .expect("inc 1")
        );

        let mut inc2 = RecordTurnUsageInput {
            session_id: "s-cr-inc".to_string(),
            turn_id: "cri-2".to_string(),
            thread_id: "th-cr-inc".to_string(),
            project_id: None,
            provider: "codex".to_string(),
            account_id: None,
            model: "gpt-5.4".to_string(),
            role: "agent".to_string(),
            source: "user".to_string(),
            automation_id: None,
            input_tokens: 160,
            output_tokens: 10,
            cache_read_tokens: 0,
            cache_write_tokens: 0,
            reasoning_tokens: 0,
            reported_cost_usd: None,
            ts: Some("2026-11-30T03:04:00Z".to_string()),
            ..Default::default()
        };
        assert!(
            db.with_conn(|conn| {
                super::apply_codex_cumulative_delta(
                    conn,
                    &mut inc2,
                    &CodexCumulativeContext {
                        codex_thread_id: "codex-cr-inc-1".to_string(),
                        is_resumed: true,
                        is_cumulative: true,
                    },
                )
            })
            .expect("inc 2")
        );
        assert_eq!(inc2.input_tokens, 60);
        assert_eq!(inc2.cache_read_tokens, 0);

        let mut inc3 = RecordTurnUsageInput {
            session_id: "s-cr-inc".to_string(),
            turn_id: "cri-3".to_string(),
            thread_id: "th-cr-inc".to_string(),
            project_id: None,
            provider: "codex".to_string(),
            account_id: None,
            model: "gpt-5.4".to_string(),
            role: "agent".to_string(),
            source: "user".to_string(),
            automation_id: None,
            input_tokens: 60,
            output_tokens: 10,
            cache_read_tokens: 100,
            cache_write_tokens: 0,
            reasoning_tokens: 0,
            reported_cost_usd: None,
            ts: Some("2026-11-30T03:05:00Z".to_string()),
            ..Default::default()
        };
        let r_inc3 = db
            .with_conn(|conn| {
                super::apply_codex_cumulative_delta(
                    conn,
                    &mut inc3,
                    &CodexCumulativeContext {
                        codex_thread_id: "codex-cr-inc-1".to_string(),
                        is_resumed: true,
                        is_cumulative: true,
                    },
                )
            })
            .expect("inc 3");
        assert!(!r_inc3);
        assert_eq!(inc3.input_tokens, 0);
        assert_eq!(inc3.cache_read_tokens, 0);
    }

    #[test]
    fn count_non_owner_subscription_usage_rows_and_upsert_preserve_non_owner_classification() {
        let dir = std::env::temp_dir().join(format!("af-usage-init-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).expect("mkdir");
        let db = DeskDb::open(
            &dir.join("agentflow.db"),
            Some(&crate::test_support::migrations_dir()),
        )
        .expect("open db");

        db.create_provider_account(&json!({
            "id": "acc-agy-sub",
            "providerKind": "agy",
            "label": "AGY Sub",
            "authMode": "subscription_cli"
        }))
        .expect("create agy sub account");
        db.create_provider_account(&json!({
            "id": "acc-codex-key",
            "providerKind": "codex",
            "label": "Codex Key",
            "authMode": "api_key",
            "vaultSecretRef": "vault:openai_api_key"
        }))
        .expect("create codex key account");

        assert_eq!(
            db.count_non_owner_subscription_usage_rows("agy")
                .expect("initial count"),
            0
        );

        db.record_turn_usage(RecordTurnUsageInput {
            session_id: "s-init".to_string(),
            turn_id: "t-owner".to_string(),
            thread_id: "th-init".to_string(),
            provider: "agy".to_string(),
            account_id: Some("acc-agy-sub".to_string()),
            model: "gemini-4-neon".to_string(),
            role: "agent".to_string(),
            source: "user".to_string(),
            input_tokens: 10,
            output_tokens: 5,
            initiator_kind: Some("owner".to_string()),
            ..Default::default()
        })
        .expect("record owner row");
        db.record_turn_usage(RecordTurnUsageInput {
            session_id: "s-init".to_string(),
            turn_id: "t-routine".to_string(),
            thread_id: "th-init".to_string(),
            provider: "agy".to_string(),
            account_id: Some("acc-agy-sub".to_string()),
            model: "gemini-4-neon".to_string(),
            role: "bot".to_string(),
            source: "routine".to_string(),
            input_tokens: 10,
            output_tokens: 5,
            initiator_kind: Some("owner_routine".to_string()),
            ..Default::default()
        })
        .expect("record routine row");
        assert_eq!(
            db.count_non_owner_subscription_usage_rows("agy")
                .expect("owner rows not counted"),
            0
        );

        db.record_turn_usage(RecordTurnUsageInput {
            session_id: "s-init".to_string(),
            turn_id: "t-sub-non-owner".to_string(),
            thread_id: "th-init".to_string(),
            provider: "agy".to_string(),
            account_id: Some("acc-agy-sub".to_string()),
            model: "gemini-4-neon".to_string(),
            role: "bot".to_string(),
            source: "bot".to_string(),
            input_tokens: 15,
            output_tokens: 5,
            initiator_kind: Some("channel_non_owner".to_string()),
            ..Default::default()
        })
        .expect("record non-owner sub row");
        assert_eq!(
            db.count_non_owner_subscription_usage_rows("agy")
                .expect("count explicit sub non-owner"),
            1
        );

        db.record_turn_usage(RecordTurnUsageInput {
            session_id: "s-init".to_string(),
            turn_id: "t-sub-non-owner".to_string(),
            thread_id: "th-init".to_string(),
            provider: "agy".to_string(),
            account_id: Some("acc-agy-sub".to_string()),
            model: "gemini-4-neon".to_string(),
            role: "bot".to_string(),
            source: "bot".to_string(),
            input_tokens: 20,
            output_tokens: 10,
            initiator_kind: Some("owner".to_string()),
            ..Default::default()
        })
        .expect("conflict upsert with owner fallback");
        assert_eq!(
            db.count_non_owner_subscription_usage_rows("agy")
                .expect("non-owner row must not downgrade to owner on upsert"),
            1
        );

        db.record_turn_usage(RecordTurnUsageInput {
            session_id: "s-init".to_string(),
            turn_id: "t-default-non-owner".to_string(),
            thread_id: "th-init".to_string(),
            provider: "agy".to_string(),
            account_id: None,
            model: "gemini-4-neon".to_string(),
            role: "agent".to_string(),
            source: "user".to_string(),
            input_tokens: 12,
            output_tokens: 3,
            initiator_kind: Some("external_event".to_string()),
            ..Default::default()
        })
        .expect("record default-account non-owner row");
        assert_eq!(
            db.count_non_owner_subscription_usage_rows("agy")
                .expect("count includes null/default account rows"),
            2
        );

        db.record_turn_usage(RecordTurnUsageInput {
            session_id: "s-init".to_string(),
            turn_id: "t-api-non-owner".to_string(),
            thread_id: "th-init".to_string(),
            provider: "codex".to_string(),
            account_id: Some("acc-codex-key".to_string()),
            model: "gpt-6.2".to_string(),
            role: "bot".to_string(),
            source: "bot".to_string(),
            input_tokens: 30,
            output_tokens: 10,
            initiator_kind: Some("channel_non_owner".to_string()),
            ..Default::default()
        })
        .expect("record api_key non-owner row");
        assert_eq!(
            db.count_non_owner_subscription_usage_rows("codex")
                .expect("api_key row excluded"),
            0
        );

        assert_eq!(
            super::TurnInitiatorKind::from_session_started_by(
                &json!({ "kind": "human" }),
                Some("auto-run-1"),
            ),
            super::TurnInitiatorKind::Owner
        );
        assert_eq!(
            super::TurnInitiatorKind::from_session_started_by(
                &json!({ "kind": "cron" }),
                Some("auto-run-1"),
            ),
            super::TurnInitiatorKind::OwnerRoutine
        );
        assert_eq!(
            super::TurnInitiatorKind::from_session_started_by(
                &json!({ "kind": "automation", "ownerApproved": true }),
                Some("auto-run-1"),
            ),
            super::TurnInitiatorKind::Owner
        );
        assert_eq!(
            super::TurnInitiatorKind::from_session_started_by(
                &json!({ "kind": "automation" }),
                Some("auto-run-1"),
            ),
            super::TurnInitiatorKind::ExternalEvent
        );
        assert_eq!(
            super::TurnInitiatorKind::from_session_started_by(&Value::Null, Some("auto-run-1")),
            super::TurnInitiatorKind::ExternalEvent
        );

        drop(db);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
