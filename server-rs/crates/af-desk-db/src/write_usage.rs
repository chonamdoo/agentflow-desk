use chrono::{DateTime, Utc};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use af_protocol::policy::ElevationGrant;
use af_protocol::providers::ProviderId;

use crate::migrate::{DbError, DeskDb};
use crate::settings::normalize_provider_id;
use crate::write::{now_iso, with_write_tx};

const SAME_RESET_MS: i64 = 120_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum UsageInitiatorKind {
    Owner,
    OwnerRoutine,
    Automation,
    Agent,
    NonOwner,
    #[default]
    Unknown,
}

impl UsageInitiatorKind {
    pub const ALL: [Self; 6] = [
        Self::Owner,
        Self::OwnerRoutine,
        Self::Automation,
        Self::Agent,
        Self::NonOwner,
        Self::Unknown,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Owner => "owner",
            Self::OwnerRoutine => "owner_routine",
            Self::Automation => "automation",
            Self::Agent => "agent",
            Self::NonOwner => "non_owner",
            Self::Unknown => "unknown",
        }
    }

    pub fn parse(raw: &str) -> Self {
        let trimmed = raw.trim();
        Self::ALL
            .into_iter()
            .find(|kind| kind.as_str() == trimmed)
            .unwrap_or(Self::Unknown)
    }

    pub const fn from_grant(grant: ElevationGrant) -> Self {
        match grant {
            ElevationGrant::Owner => Self::Owner,
            ElevationGrant::MobileStandard
            | ElevationGrant::BotOrSessionToken
            | ElevationGrant::RequestBody => Self::NonOwner,
            ElevationGrant::Absent => Self::Unknown,
        }
    }

    pub fn for_session_start(
        started_by: &Value,
        grant: Option<ElevationGrant>,
        automation_linked: bool,
    ) -> Self {
        if automation_linked {
            return Self::Automation;
        }
        match grant {
            Some(ElevationGrant::Absent) => return Self::Unknown,
            Some(
                ElevationGrant::MobileStandard
                | ElevationGrant::BotOrSessionToken
                | ElevationGrant::RequestBody,
            ) => return Self::NonOwner,
            Some(ElevationGrant::Owner) | None => {}
        }
        let normalized = crate::write_sessions::normalize_started_by_value(started_by);
        match normalized.get("kind").and_then(Value::as_str) {
            Some("orchestrator" | "pm" | "automation") => Self::Agent,
            Some("user") if grant == Some(ElevationGrant::Owner) => Self::Owner,
            _ => Self::Unknown,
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
    pub usage_observed: bool,
    pub initiator_kind: UsageInitiatorKind,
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

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RateLimitWriteScope {
    pub provider: String,
    pub account_id: String,
    pub auth_generation: i64,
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
    pub initiator_kind: UsageInitiatorKind,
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

pub(crate) fn normalize_ledger_provider(raw: &str) -> String {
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

pub(crate) fn parse_rfc3339_millis(raw: &str) -> Option<i64> {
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
    provider: &str,
    account_id: &str,
    auth_generation: i64,
    window_id: &str,
) -> Result<Option<StoredRateLimitWindow>, DbError> {
    conn.query_row(
        "SELECT used_percent, used_percent_at, observed_at, resets_at
         FROM rate_limit_windows
         WHERE provider = ?1 AND account_id = ?2 AND auth_generation = ?3 AND window_id = ?4
         LIMIT 1",
        params![provider, account_id, auth_generation, window_id],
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
    initiator_kind: String,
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
    #[serde(default)]
    last_model: Option<String>,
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
    provider: &str,
) -> Result<CumulativeTokenCounts, DbError> {
    conn.query_row(
        "SELECT input_tokens,
                output_tokens,
                cache_read_tokens,
                cache_write_tokens,
                reasoning_tokens
         FROM usage_ledger
         WHERE session_id = ?1 AND provider = ?4 AND source != 'bot' AND turn_id != ?2
         ORDER BY (thread_id = ?3) DESC, ts DESC, rowid DESC
         LIMIT 1",
        params![session_id, exclude_turn_id, thread_id.trim(), provider],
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
        return Ok(total > 0 || input.reported_cost_usd.is_some() || input.usage_observed);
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
        load_legacy_codex_prior_totals(
            conn,
            session_id,
            turn_id,
            &input.thread_id,
            &normalize_ledger_provider(&input.provider),
        )?
    };
    let (delta_inp, delta_outp, delta_cr, delta_cw, delta_reas, next_last) = if ctx.is_cumulative {
        let cur_raw_in = cur.input_tokens + cur.cache_read_tokens;
        let base_raw_in = baseline.input_tokens + baseline.cache_read_tokens;
        let cur_model = non_empty_trimmed(Some(&input.model));
        let model_changed = stored.as_ref().is_some_and(|s| {
            let prev = s
                .last_model
                .as_deref()
                .map(str::trim)
                .filter(|m| !m.is_empty())
                .map(str::to_ascii_lowercase);
            let next = cur_model
                .as_deref()
                .map(str::trim)
                .filter(|m| !m.is_empty())
                .map(str::to_ascii_lowercase);
            prev != next
        });
        if ctx.is_resumed
            && (cur_raw_in < base_raw_in
                || cur.output_tokens < baseline.output_tokens
                || (model_changed
                    && cur_raw_in == base_raw_in
                    && cur.output_tokens == baseline.output_tokens
                    && (cur_raw_in > 0 || cur.output_tokens > 0)))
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

    let base_total = baseline.input_tokens
        + baseline.output_tokens
        + baseline.cache_read_tokens
        + baseline.cache_write_tokens
        + baseline.reasoning_tokens;
    let next_state = StoredCodexCumulativeState {
        prev: baseline,
        last_turn_id: turn_id.to_string(),
        last: next_last,
        last_model: non_empty_trimmed(Some(&input.model)),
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
    Ok(delta_total > 0
        || input.reported_cost_usd.is_some()
        || (input.usage_observed && (!ctx.is_resumed || !ctx.is_cumulative || base_total == 0)))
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

pub(crate) fn record_turn_usage_on_conn(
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
    let total_tokens = input_tokens
        .checked_add(output_tokens)
        .and_then(|v| v.checked_add(cache_read_tokens))
        .and_then(|v| v.checked_add(cache_write_tokens))
        .and_then(|v| v.checked_add(reasoning_tokens))
        .ok_or_else(|| DbError::InvalidInput {
            code: "invalid_usage_record",
            message: "token count sum overflowed i64".to_string(),
        })?;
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
            } else if ProviderId::resolve(&provider)
                .is_some_and(|known| known.registration().unsplit_cache_writes_are_5m)
            {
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
    let tokens_observed = total_tokens > 0
        || last_context_tokens > 0
        || peak_context_tokens.is_some_and(|v| v > 0)
        || input.usage_observed;

    conn.execute(
        "INSERT INTO usage_ledger (
            session_id, turn_id, thread_id, project_id, provider, account_id,
            model, role, source, automation_id,
            input_tokens, output_tokens, cache_read_tokens, cache_write_tokens, reasoning_tokens,
            reported_cost_usd, ts, updated_at,
            turn_kind, api_request_count, last_context_tokens,
            cache_write_5m_tokens, cache_write_1h_tokens, idle_gap_ms,
            prefix_sha256, peak_context_tokens, started_at, tokens_observed, initiator_kind
        ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?17, ?18, ?19, ?20, ?21, ?22, ?23, ?24, ?25, ?26, ?27, ?28)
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
            tokens_observed = excluded.tokens_observed",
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
            i64::from(tokens_observed),
            input.initiator_kind.as_str(),
        ],
    )?;
    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ObservationSource {
    OfficialCli,
    RateLimitHeader,
    Synthetic,
    LegacyUnverified,
}

impl ObservationSource {
    const fn as_str(self) -> &'static str {
        match self {
            Self::OfficialCli => "official_cli",
            Self::RateLimitHeader => "rate_limit_header",
            Self::Synthetic => "synthetic",
            Self::LegacyUnverified => "legacy_unverified",
        }
    }
}

fn require_rfc3339(raw: &str, field: &str) -> Result<i64, DbError> {
    parse_rfc3339_millis(raw).ok_or_else(|| DbError::InvalidInput {
        code: "invalid_rate_limit_window",
        message: format!("{field} must be valid RFC 3339"),
    })
}

fn resolve_legacy_auth_generation_on_conn(
    conn: &Connection,
    provider: &str,
    account_id: &str,
) -> Result<Option<i64>, DbError> {
    let row: Option<(String, i64, Option<String>)> = conn
        .query_row(
            "SELECT provider_kind, auth_generation, archived_at
             FROM provider_accounts
             WHERE id = ?1
             LIMIT 1",
            [account_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?;
    let Some((stored_kind, stored_gen, archived_at)) = row else {
        return Ok((account_id == format!("default:{provider}")).then_some(0));
    };
    if archived_at.is_some() || normalize_ledger_provider(&stored_kind) != provider {
        return Ok(None);
    }
    Ok(Some(stored_gen.max(1)))
}

fn ensure_codex_quota_probes_table(conn: &Connection) -> Result<(), DbError> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS temp.codex_quota_probes (
            provider TEXT NOT NULL,
            account_id TEXT NOT NULL,
            auth_generation INTEGER NOT NULL,
            generation INTEGER NOT NULL,
            PRIMARY KEY (provider, account_id, auth_generation)
        )",
    )?;
    Ok(())
}

fn upsert_rate_limit_window_on_conn(
    conn: &Connection,
    input: &RecordRateLimitWindowInput,
    auth_generation: i64,
    source: ObservationSource,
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
    let observed_at = match non_empty_trimmed(input.observed_at.as_deref()) {
        Some(raw) => {
            require_rfc3339(&raw, "observed_at")?;
            raw
        }
        None => now_iso(),
    };
    let obs_ms = require_rfc3339(&observed_at, "observed_at")?;
    let next_resets_at = non_empty_trimmed(input.resets_at.as_deref());
    let session_id = non_empty_trimmed(input.session_id.as_deref());
    let observation_source = if window_id == "account" {
        ObservationSource::Synthetic
    } else {
        source
    };

    if window_id == "account" && status == "ok" {
        conn.execute(
            "DELETE FROM rate_limit_windows
             WHERE provider = ?1
               AND account_id = ?2
               AND auth_generation = ?3
               AND window_id = 'account'
               AND julianday(observed_at) < julianday(?4)",
            params![provider, account_id, auth_generation, observed_at],
        )?;
        return Ok(());
    }
    let prev = load_stored_window(conn, &provider, &account_id, auth_generation, &window_id)?;
    if let Some(prev_obs_ms) = prev
        .as_ref()
        .and_then(|old| parse_rfc3339_millis(&old.observed_at))
        && obs_ms <= prev_obs_ms
    {
        return Ok(());
    }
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
            account_id, provider, auth_generation, window_id, status, used_percent, used_percent_at,
            resets_at, observed_at, session_id, observation_source
        ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)
        ON CONFLICT(provider, account_id, auth_generation, window_id) DO UPDATE SET
            status = excluded.status,
            used_percent = excluded.used_percent,
            used_percent_at = excluded.used_percent_at,
            resets_at = excluded.resets_at,
            observed_at = excluded.observed_at,
            session_id = COALESCE(excluded.session_id, rate_limit_windows.session_id),
            observation_source = excluded.observation_source
        WHERE julianday(excluded.observed_at) > julianday(rate_limit_windows.observed_at)",
        params![
            account_id,
            provider,
            auth_generation,
            window_id,
            status,
            used_percent,
            used_percent_at,
            resets_at,
            observed_at,
            session_id,
            observation_source.as_str(),
        ],
    )?;
    Ok(())
}

fn normalize_rate_limit_write_scope(
    scope: &RateLimitWriteScope,
) -> Result<RateLimitWriteScope, DbError> {
    let raw_provider =
        non_empty_trimmed(Some(&scope.provider)).ok_or_else(|| DbError::InvalidInput {
            code: "invalid_rate_limit_scope",
            message: "provider is required".to_string(),
        })?;
    let provider = normalize_ledger_provider(&raw_provider);
    if provider == "unknown" {
        return Err(DbError::InvalidInput {
            code: "invalid_rate_limit_scope",
            message: "provider is required".to_string(),
        });
    }
    let account_id =
        non_empty_trimmed(Some(&scope.account_id)).ok_or_else(|| DbError::InvalidInput {
            code: "invalid_rate_limit_scope",
            message: "account_id is required".to_string(),
        })?;
    if scope.auth_generation < 0 {
        return Err(DbError::InvalidInput {
            code: "invalid_rate_limit_scope",
            message: "auth_generation must be non-negative".to_string(),
        });
    }
    Ok(RateLimitWriteScope {
        provider,
        account_id,
        auth_generation: scope.auth_generation,
    })
}

fn normalize_window_for_scope(
    input: &RecordRateLimitWindowInput,
    scope: &RateLimitWriteScope,
) -> Result<RecordRateLimitWindowInput, DbError> {
    let input_provider =
        non_empty_trimmed(Some(&input.provider)).ok_or_else(|| DbError::InvalidInput {
            code: "rate_limit_scope_mismatch",
            message: "window provider is required".to_string(),
        })?;
    if normalize_ledger_provider(&input_provider) != scope.provider {
        return Err(DbError::InvalidInput {
            code: "rate_limit_scope_mismatch",
            message: "window provider does not match scope provider".to_string(),
        });
    }
    let input_account_id =
        non_empty_trimmed(Some(&input.account_id)).ok_or_else(|| DbError::InvalidInput {
            code: "rate_limit_scope_mismatch",
            message: "window account_id is required".to_string(),
        })?;
    if input_account_id != scope.account_id {
        return Err(DbError::InvalidInput {
            code: "rate_limit_scope_mismatch",
            message: "window account_id does not match scope account_id".to_string(),
        });
    }
    let mut normalized = input.clone();
    normalized.provider = scope.provider.clone();
    normalized.account_id = scope.account_id.clone();
    Ok(normalized)
}

fn validate_rate_limit_write_scope_on_conn(
    conn: &Connection,
    scope: &RateLimitWriteScope,
) -> Result<bool, DbError> {
    use crate::multi_account::{
        ProviderAccountAuthState, check_provider_account_auth_generation_on_conn,
    };

    match check_provider_account_auth_generation_on_conn(
        conn,
        &scope.provider,
        &scope.account_id,
        scope.auth_generation,
    )? {
        ProviderAccountAuthState::Active => Ok(true),
        ProviderAccountAuthState::Missing => {
            let expected_host_alias = format!("default:{}", scope.provider);
            if scope.account_id == expected_host_alias {
                Ok(scope.auth_generation == 0)
            } else if scope.account_id.starts_with("default:") {
                Err(DbError::InvalidInput {
                    code: "rate_limit_scope_mismatch",
                    message: "host alias account_id does not match scope provider".to_string(),
                })
            } else {
                Ok(false)
            }
        }
        ProviderAccountAuthState::ProviderMismatch => Err(DbError::InvalidInput {
            code: "rate_limit_scope_mismatch",
            message: "scope provider does not match registered account provider".to_string(),
        }),
        ProviderAccountAuthState::GenerationMismatch | ProviderAccountAuthState::Archived => {
            Ok(false)
        }
    }
}

fn record_turn_usage_with_delta_on_conn(
    tx: &Connection,
    usage: Option<RecordTurnUsageInput>,
    codex_cumulative: Option<CodexCumulativeContext>,
) -> Result<(), DbError> {
    if let Some(mut usage_input) = usage {
        let should_write = if let Some(ref ctx) = codex_cumulative {
            apply_codex_cumulative_delta(tx, &mut usage_input, ctx)?
        } else {
            true
        };
        if should_write {
            record_turn_usage_on_conn(tx, &usage_input)?;
        }
    }
    Ok(())
}

fn mark_omitted_codex_windows_stale(
    tx: &Connection,
    account_id: &str,
    auth_generation: i64,
    started: &str,
    limits: &[RecordRateLimitWindowInput],
) -> Result<(), DbError> {
    let mut reported: Vec<String> = Vec::new();
    for input in limits {
        if let Some(wid) = non_empty_trimmed(Some(&input.window_id))
            && wid != "account"
            && !reported.contains(&wid)
        {
            reported.push(wid);
        }
    }
    if reported.is_empty() {
        tx.execute(
            "UPDATE rate_limit_windows SET status = 'stale'
             WHERE provider = 'codex' AND account_id = ?1 AND auth_generation = ?2
               AND window_id != 'account' AND julianday(observed_at) <= julianday(?3)",
            params![account_id, auth_generation, started],
        )?;
        return Ok(());
    }
    let placeholders = std::iter::repeat_n("?", reported.len())
        .collect::<Vec<_>>()
        .join(", ");
    let sql = format!(
        "UPDATE rate_limit_windows SET status = 'stale'
         WHERE provider = 'codex' AND account_id = ? AND auth_generation = ?
           AND window_id != 'account' AND julianday(observed_at) <= julianday(?)
           AND window_id NOT IN ({placeholders})"
    );
    let mut args: Vec<rusqlite::types::Value> = Vec::with_capacity(3 + reported.len());
    args.push(account_id.to_string().into());
    args.push(auth_generation.into());
    args.push(started.to_string().into());
    for wid in reported {
        args.push(wid.into());
    }
    tx.execute(&sql, rusqlite::params_from_iter(args))?;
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
                    "SELECT project_id, provider, account_id, model, role, started_by, automation_run_id, initiator_kind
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
                            initiator_kind: r.get(7)?,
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
                initiator_kind: stored_initiator_kind,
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
            let initiator_kind = UsageInitiatorKind::parse(&stored_initiator_kind);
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

    #[cfg(any(test, feature = "test-support"))]
    pub fn record_turn_usage(&self, input: RecordTurnUsageInput) -> Result<(), DbError> {
        self.with_conn(|conn| with_write_tx(conn, |tx| record_turn_usage_on_conn(tx, &input)))
    }

    pub fn upsert_rate_limit_window(
        &self,
        input: RecordRateLimitWindowInput,
    ) -> Result<(), DbError> {
        let provider = normalize_ledger_provider(&input.provider);
        let account_id = non_empty_trimmed(Some(&input.account_id))
            .unwrap_or_else(|| format!("default:{provider}"));
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let Some(auth_generation) =
                    resolve_legacy_auth_generation_on_conn(tx, &provider, &account_id)?
                else {
                    return Ok(());
                };
                upsert_rate_limit_window_on_conn(
                    tx,
                    &input,
                    auth_generation,
                    ObservationSource::LegacyUnverified,
                )
            })
        })
    }

    pub fn upsert_rate_limit_window_scoped(
        &self,
        scope: &RateLimitWriteScope,
        input: RecordRateLimitWindowInput,
    ) -> Result<bool, DbError> {
        let normalized_scope = normalize_rate_limit_write_scope(scope)?;
        let normalized_input = normalize_window_for_scope(&input, &normalized_scope)?;
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                if !validate_rate_limit_write_scope_on_conn(tx, &normalized_scope)? {
                    return Ok(false);
                }
                upsert_rate_limit_window_on_conn(
                    tx,
                    &normalized_input,
                    normalized_scope.auth_generation,
                    ObservationSource::RateLimitHeader,
                )?;
                Ok(true)
            })
        })
    }

    /// Reservations live on the shared connection: in-flight probes cannot survive a restart.
    pub fn begin_codex_quota_probe(&self, account: &str) -> Result<i64, DbError> {
        self.with_write_tx(|tx| {
            ensure_codex_quota_probes_table(tx)?;
            let auth_generation =
                resolve_legacy_auth_generation_on_conn(tx, "codex", account)?.unwrap_or(0);
            Ok(tx.query_row(
                "INSERT INTO temp.codex_quota_probes (provider, account_id, auth_generation, generation)
                 VALUES ('codex', ?1, ?2, 1)
                 ON CONFLICT(provider, account_id, auth_generation) DO UPDATE SET generation = generation + 1
                 RETURNING generation",
                params![account, auth_generation],
                |row| row.get(0),
            )?)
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
        require_rfc3339(started, "started")?;
        for input in &limits {
            if let Some(raw) = non_empty_trimmed(input.observed_at.as_deref()) {
                require_rfc3339(&raw, "observed_at")?;
            }
        }
        self.with_write_tx(|tx| {
            let Some(auth_generation) =
                resolve_legacy_auth_generation_on_conn(tx, "codex", account)?
            else {
                return Ok(false);
            };
            ensure_codex_quota_probes_table(tx)?;
            let current: bool = tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM temp.codex_quota_probes
                 WHERE provider = 'codex' AND account_id = ?1 AND auth_generation = ?2 AND generation = ?3)",
                params![account, auth_generation, generation],
                |row| row.get(0),
            )?;
            if !current {
                return Ok(false);
            }
            mark_omitted_codex_windows_stale(tx, account, auth_generation, started, &limits)?;
            for input in &limits {
                let newer: bool = tx.query_row(
                    "SELECT EXISTS(SELECT 1 FROM rate_limit_windows
                     WHERE provider = 'codex' AND account_id = ?1 AND auth_generation = ?2
                       AND window_id = ?3 AND julianday(observed_at) > julianday(?4))",
                    params![account, auth_generation, input.window_id, started],
                    |r| r.get(0),
                )?;
                if !newer {
                    upsert_rate_limit_window_on_conn(
                        tx,
                        input,
                        auth_generation,
                        ObservationSource::OfficialCli,
                    )?;
                }
            }
            Ok(true)
        })
    }

    pub fn apply_codex_quota_probe_scoped(
        &self,
        scope: &RateLimitWriteScope,
        probe_generation: i64,
        started: &str,
        limits: Vec<RecordRateLimitWindowInput>,
    ) -> Result<bool, DbError> {
        let normalized_scope = normalize_rate_limit_write_scope(scope)?;
        if normalized_scope.provider != "codex" {
            return Err(DbError::InvalidInput {
                code: "rate_limit_scope_mismatch",
                message: "codex quota probe scope requires provider 'codex'".to_string(),
            });
        }
        require_rfc3339(started, "started")?;
        let mut normalized_limits = Vec::with_capacity(limits.len());
        for input in &limits {
            let normalized_input = normalize_window_for_scope(input, &normalized_scope)?;
            if non_empty_trimmed(Some(&normalized_input.window_id)).is_none() {
                return Err(DbError::InvalidInput {
                    code: "invalid_rate_limit_window",
                    message: "window_id is required".to_string(),
                });
            }
            if let Some(raw) = non_empty_trimmed(normalized_input.observed_at.as_deref()) {
                require_rfc3339(&raw, "observed_at")?;
            }
            normalized_limits.push(normalized_input);
        }
        self.with_write_tx(|tx| {
            if !validate_rate_limit_write_scope_on_conn(tx, &normalized_scope)? {
                return Ok(false);
            }
            ensure_codex_quota_probes_table(tx)?;
            let current: bool = tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM temp.codex_quota_probes
                 WHERE provider = 'codex' AND account_id = ?1 AND auth_generation = ?2 AND generation = ?3)",
                params![
                    normalized_scope.account_id,
                    normalized_scope.auth_generation,
                    probe_generation
                ],
                |row| row.get(0),
            )?;
            if !current {
                return Ok(false);
            }
            mark_omitted_codex_windows_stale(
                tx,
                &normalized_scope.account_id,
                normalized_scope.auth_generation,
                started,
                &normalized_limits,
            )?;
            for input in &normalized_limits {
                let newer: bool = tx.query_row(
                    "SELECT EXISTS(SELECT 1 FROM rate_limit_windows
                     WHERE provider = 'codex' AND account_id = ?1 AND auth_generation = ?2
                       AND window_id = ?3 AND julianday(observed_at) > julianday(?4))",
                    params![
                        normalized_scope.account_id,
                        normalized_scope.auth_generation,
                        input.window_id,
                        started
                    ],
                    |r| r.get(0),
                )?;
                if !newer {
                    upsert_rate_limit_window_on_conn(
                        tx,
                        input,
                        normalized_scope.auth_generation,
                        ObservationSource::OfficialCli,
                    )?;
                }
            }
            Ok(true)
        })
    }

    #[cfg(any(test, feature = "test-support"))]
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
    record_turn_usage_with_delta_on_conn(tx, usage, codex_cumulative)?;
    for window in limits {
        let provider = normalize_ledger_provider(&window.provider);
        let account_id = non_empty_trimmed(Some(&window.account_id))
            .unwrap_or_else(|| format!("default:{provider}"));
        let Some(auth_generation) =
            resolve_legacy_auth_generation_on_conn(tx, &provider, &account_id)?
        else {
            continue;
        };
        upsert_rate_limit_window_on_conn(
            tx,
            window,
            auth_generation,
            ObservationSource::LegacyUnverified,
        )?;
    }
    Ok(())
}

pub fn record_turn_usage_and_limits_scoped_on_conn(
    tx: &Connection,
    scope: &RateLimitWriteScope,
    usage: Option<RecordTurnUsageInput>,
    codex_cumulative: Option<CodexCumulativeContext>,
    limits: &[RecordRateLimitWindowInput],
) -> Result<(), DbError> {
    let normalized_scope = normalize_rate_limit_write_scope(scope)?;
    let mut normalized_limits = Vec::with_capacity(limits.len());
    for window in limits {
        normalized_limits.push(normalize_window_for_scope(window, &normalized_scope)?);
    }
    let apply_limits = if normalized_limits.is_empty() {
        false
    } else {
        validate_rate_limit_write_scope_on_conn(tx, &normalized_scope)?
    };
    record_turn_usage_with_delta_on_conn(tx, usage, codex_cumulative)?;
    if apply_limits {
        for window in &normalized_limits {
            upsert_rate_limit_window_on_conn(
                tx,
                window,
                normalized_scope.auth_generation,
                ObservationSource::RateLimitHeader,
            )?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use chrono::Duration;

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
        insert_test_provider_account(&db, id, "codex", 1, None);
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
    fn codex_resumed_cumulative_zero_delta_is_suppressed_even_when_usage_observed() {
        let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("db");
        let thread_ctx_initial = CodexCumulativeContext {
            codex_thread_id: "codex-zero-delta-th".to_string(),
            is_resumed: false,
            is_cumulative: true,
        };
        let thread_ctx_resumed = CodexCumulativeContext {
            codex_thread_id: "codex-zero-delta-th".to_string(),
            is_resumed: true,
            is_cumulative: true,
        };

        let mut turn1 = RecordTurnUsageInput {
            session_id: "s-zd".to_string(),
            turn_id: "t-zd-1".to_string(),
            thread_id: "th-zd".to_string(),
            provider: "codex".to_string(),
            model: "gpt-5.4".to_string(),
            role: "agent".to_string(),
            source: "user".to_string(),
            input_tokens: 1_200,
            output_tokens: 300,
            usage_observed: true,
            ts: Some("2026-11-30T04:00:00Z".to_string()),
            ..Default::default()
        };
        let persist_1 = db
            .with_conn(|conn| {
                super::apply_codex_cumulative_delta(conn, &mut turn1, &thread_ctx_initial)
            })
            .expect("turn 1");
        assert!(persist_1);
        assert_eq!(turn1.input_tokens, 1_200);
        assert_eq!(turn1.output_tokens, 300);

        let mut turn2_same = RecordTurnUsageInput {
            session_id: "s-zd".to_string(),
            turn_id: "t-zd-2".to_string(),
            thread_id: "th-zd".to_string(),
            provider: "codex".to_string(),
            model: "gpt-5.4".to_string(),
            role: "agent".to_string(),
            source: "user".to_string(),
            input_tokens: 1_200,
            output_tokens: 300,
            usage_observed: true,
            ts: Some("2026-11-30T04:01:00Z".to_string()),
            ..Default::default()
        };
        let persist_2 = db
            .with_conn(|conn| {
                super::apply_codex_cumulative_delta(conn, &mut turn2_same, &thread_ctx_resumed)
            })
            .expect("turn 2 same totals");
        assert!(!persist_2);
        assert_eq!(turn2_same.input_tokens, 0);
        assert_eq!(turn2_same.output_tokens, 0);

        let mut turn3_non_cumulative_zero = RecordTurnUsageInput {
            session_id: "s-zd-nc".to_string(),
            turn_id: "t-zd-nc-1".to_string(),
            thread_id: "th-zd-nc".to_string(),
            provider: "codex".to_string(),
            model: "gpt-5.4".to_string(),
            role: "agent".to_string(),
            source: "user".to_string(),
            input_tokens: 0,
            output_tokens: 0,
            usage_observed: true,
            ts: Some("2026-11-30T04:02:00Z".to_string()),
            ..Default::default()
        };
        let persist_3 = db
            .with_conn(|conn| {
                super::apply_codex_cumulative_delta(
                    conn,
                    &mut turn3_non_cumulative_zero,
                    &CodexCumulativeContext {
                        codex_thread_id: "codex-zero-delta-th".to_string(),
                        is_resumed: true,
                        is_cumulative: false,
                    },
                )
            })
            .expect("turn 3 non-cumulative observed zero");
        assert!(persist_3);
    }

    fn insert_test_provider_account(
        db: &DeskDb,
        id: &str,
        provider_kind: &str,
        auth_generation: i64,
        archived_at: Option<&str>,
    ) {
        let ts = "2026-12-22T00:00:00Z";
        db.with_write_tx(|tx| {
            tx.execute(
                "INSERT INTO provider_accounts (
                    id, provider_kind, label, auth_mode, profile_isolation, profile_dir,
                    vault_secret_ref, endpoint_url, enabled, priority, default_model,
                    default_effort, created_at, updated_at, archived_at,
                    default_display_number, display_alias, auth_generation
                ) VALUES (?1, ?2, ?1, 'subscription_cli', 'host_default', NULL, NULL, NULL, 1, 0, NULL, NULL, ?3, ?3, ?4, 1, NULL, ?5)",
                params![id, provider_kind, ts, archived_at, auth_generation],
            )?;
            Ok(())
        })
        .expect("insert provider account");
    }

    fn sample_window(
        provider: &str,
        account_id: &str,
        window_id: &str,
        used_percent: f64,
        observed_at: &str,
    ) -> RecordRateLimitWindowInput {
        RecordRateLimitWindowInput {
            account_id: account_id.to_string(),
            provider: provider.to_string(),
            window_id: window_id.to_string(),
            status: "ok".to_string(),
            used_percent: Some(used_percent),
            resets_at: Some("2026-12-29T00:00:00Z".to_string()),
            observed_at: Some(observed_at.to_string()),
            session_id: Some("s-scoped".to_string()),
        }
    }

    #[test]
    fn write_usage_scoped_isolates_distinct_accounts_same_provider() {
        let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("db");
        insert_test_provider_account(&db, "codex-a", "codex", 1, None);
        insert_test_provider_account(&db, "codex-b", "codex", 1, None);
        let scope_a = RateLimitWriteScope {
            provider: "codex".to_string(),
            account_id: "codex-a".to_string(),
            auth_generation: 1,
        };
        let scope_b = RateLimitWriteScope {
            provider: "codex".to_string(),
            account_id: "codex-b".to_string(),
            auth_generation: 1,
        };

        assert!(
            db.upsert_rate_limit_window_scoped(
                &scope_a,
                sample_window("codex", "codex-a", "weekly", 20.0, "2026-12-22T01:00:00Z"),
            )
            .expect("write A")
        );
        assert!(
            db.upsert_rate_limit_window_scoped(
                &scope_b,
                sample_window("codex", "codex-b", "weekly", 75.0, "2026-12-22T01:01:00Z"),
            )
            .expect("write B")
        );
        assert_eq!(
            db.bump_provider_account_auth_generation("codex-a")
                .expect("bump A"),
            2
        );
        assert!(
            !db.upsert_rate_limit_window_scoped(
                &scope_a,
                sample_window("codex", "codex-a", "weekly", 99.0, "2026-12-22T01:02:00Z"),
            )
            .expect("stale write A")
        );
        assert!(
            db.upsert_rate_limit_window_scoped(
                &scope_b,
                sample_window("codex", "codex-b", "weekly", 80.0, "2026-12-22T01:03:00Z"),
            )
            .expect("update B")
        );

        let limits = db.usage_limits().expect("limits");
        assert_eq!(limits.windows.len(), 1);
        assert_eq!(limits.windows[0].account_id, "codex-b");
        assert_eq!(limits.windows[0].used_percent, Some(80.0));
        let retired: (i64, Option<f64>, String) = db
            .with_conn(|conn| {
                conn.query_row(
                    "SELECT auth_generation, used_percent, retired_reason
                     FROM rate_limit_window_history
                     WHERE account_id = 'codex-a'",
                    [],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                )
                .map_err(Into::into)
            })
            .expect("retired window A");
        assert_eq!(
            retired,
            (1, Some(20.0), "auth_generation_changed".to_string())
        );
    }

    #[test]
    fn write_usage_scoped_rejects_stale_and_future_auth_generations() {
        let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("db");
        insert_test_provider_account(&db, "codex-gen", "codex", 1, None);
        let gen1 = RateLimitWriteScope {
            provider: "codex".to_string(),
            account_id: "codex-gen".to_string(),
            auth_generation: 1,
        };
        let gen2 = RateLimitWriteScope {
            provider: "codex".to_string(),
            account_id: "codex-gen".to_string(),
            auth_generation: 2,
        };
        let gen3 = RateLimitWriteScope {
            provider: "codex".to_string(),
            account_id: "codex-gen".to_string(),
            auth_generation: 3,
        };

        assert!(
            db.upsert_rate_limit_window_scoped(
                &gen1,
                sample_window("codex", "codex-gen", "5h", 15.0, "2026-12-22T01:00:00Z"),
            )
            .expect("gen 1 write")
        );
        assert_eq!(
            db.bump_provider_account_auth_generation("codex-gen")
                .expect("bump"),
            2
        );
        assert!(
            !db.upsert_rate_limit_window_scoped(
                &gen1,
                sample_window("codex", "codex-gen", "5h", 90.0, "2026-12-22T01:05:00Z"),
            )
            .expect("stale gen 1")
        );
        assert!(
            !db.upsert_rate_limit_window_scoped(
                &gen3,
                sample_window("codex", "codex-gen", "5h", 95.0, "2026-12-22T01:06:00Z"),
            )
            .expect("future gen 3")
        );
        assert!(
            db.upsert_rate_limit_window_scoped(
                &gen2,
                sample_window("codex", "codex-gen", "5h", 30.0, "2026-12-22T01:07:00Z"),
            )
            .expect("current gen 2")
        );

        let limits = db.usage_limits().expect("limits");
        assert_eq!(limits.windows.len(), 1);
        assert_eq!(limits.windows[0].used_percent, Some(30.0));
    }

    #[test]
    fn write_usage_scoped_rejects_provider_mismatch_and_invalid_scope() {
        let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("db");
        insert_test_provider_account(&db, "codex-only", "codex", 1, None);
        insert_test_provider_account(&db, "agy-acc", "agy", 1, None);

        let wrong_provider = RateLimitWriteScope {
            provider: "claude".to_string(),
            account_id: "codex-only".to_string(),
            auth_generation: 1,
        };
        let err = db
            .upsert_rate_limit_window_scoped(
                &wrong_provider,
                sample_window("claude", "codex-only", "5h", 10.0, "2026-12-22T01:00:00Z"),
            )
            .expect_err("wrong provider for registered account");
        assert!(matches!(
            err,
            DbError::InvalidInput {
                code: "rate_limit_scope_mismatch",
                ..
            }
        ));

        let codex_scope = RateLimitWriteScope {
            provider: "codex".to_string(),
            account_id: "codex-only".to_string(),
            auth_generation: 1,
        };
        let err = db
            .upsert_rate_limit_window_scoped(
                &codex_scope,
                sample_window("claude", "codex-only", "5h", 10.0, "2026-12-22T01:00:00Z"),
            )
            .expect_err("window provider disagrees with scope");
        assert!(matches!(
            err,
            DbError::InvalidInput {
                code: "rate_limit_scope_mismatch",
                ..
            }
        ));

        let err = db
            .upsert_rate_limit_window_scoped(
                &codex_scope,
                sample_window("codex", "other-acc", "5h", 10.0, "2026-12-22T01:00:00Z"),
            )
            .expect_err("window account disagrees with scope");
        assert!(matches!(
            err,
            DbError::InvalidInput {
                code: "rate_limit_scope_mismatch",
                ..
            }
        ));

        let bad_host = RateLimitWriteScope {
            provider: "claude".to_string(),
            account_id: "default:codex".to_string(),
            auth_generation: 0,
        };
        let err = db
            .upsert_rate_limit_window_scoped(
                &bad_host,
                sample_window(
                    "claude",
                    "default:codex",
                    "5h",
                    10.0,
                    "2026-12-22T01:00:00Z",
                ),
            )
            .expect_err("host alias disagrees with provider");
        assert!(matches!(
            err,
            DbError::InvalidInput {
                code: "rate_limit_scope_mismatch",
                ..
            }
        ));

        for invalid in [
            RateLimitWriteScope {
                provider: " ".to_string(),
                account_id: "codex-only".to_string(),
                auth_generation: 1,
            },
            RateLimitWriteScope {
                provider: "unknown".to_string(),
                account_id: "codex-only".to_string(),
                auth_generation: 1,
            },
            RateLimitWriteScope {
                provider: "codex".to_string(),
                account_id: "".to_string(),
                auth_generation: 1,
            },
            RateLimitWriteScope {
                provider: "codex".to_string(),
                account_id: "codex-only".to_string(),
                auth_generation: -1,
            },
        ] {
            let err = db
                .upsert_rate_limit_window_scoped(
                    &invalid,
                    sample_window("codex", "codex-only", "5h", 1.0, "2026-12-22T01:00:00Z"),
                )
                .expect_err("invalid scope rejected");
            assert!(matches!(
                err,
                DbError::InvalidInput {
                    code: "invalid_rate_limit_scope",
                    ..
                }
            ));
        }

        let alias_scope = RateLimitWriteScope {
            provider: "antigravity".to_string(),
            account_id: "agy-acc".to_string(),
            auth_generation: 1,
        };
        assert!(
            db.upsert_rate_limit_window_scoped(
                &alias_scope,
                sample_window("agy", "agy-acc", "weekly", 42.0, "2026-12-22T01:00:00Z"),
            )
            .expect("normalized antigravity matches agy")
        );
    }

    #[test]
    fn write_usage_scoped_rejects_deleted_and_archived_accounts_without_host_fallback() {
        let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("db");
        insert_test_provider_account(&db, "deleted-acc", "codex", 1, None);
        insert_test_provider_account(
            &db,
            "archived-acc",
            "codex",
            1,
            Some("2026-12-22T00:10:00Z"),
        );
        db.with_write_tx(|tx| {
            tx.execute("DELETE FROM provider_accounts WHERE id = 'deleted-acc'", [])?;
            Ok(())
        })
        .expect("delete account");

        assert!(
            !db.upsert_rate_limit_window_scoped(
                &RateLimitWriteScope {
                    provider: "codex".to_string(),
                    account_id: "deleted-acc".to_string(),
                    auth_generation: 1,
                },
                sample_window("codex", "deleted-acc", "5h", 12.0, "2026-12-22T01:00:00Z"),
            )
            .expect("deleted account ignored")
        );
        assert!(
            !db.upsert_rate_limit_window_scoped(
                &RateLimitWriteScope {
                    provider: "codex".to_string(),
                    account_id: "archived-acc".to_string(),
                    auth_generation: 1,
                },
                sample_window("codex", "archived-acc", "5h", 12.0, "2026-12-22T01:00:00Z"),
            )
            .expect("archived account ignored")
        );
        assert!(db.usage_limits().expect("limits").windows.is_empty());

        insert_test_provider_account(&db, "default:codex", "codex", 1, None);
        db.with_write_tx(|tx| {
            tx.execute(
                "DELETE FROM provider_accounts WHERE id = 'default:codex'",
                [],
            )?;
            Ok(())
        })
        .expect("delete registered default:codex");
        assert!(
            !db.upsert_rate_limit_window_scoped(
                &RateLimitWriteScope {
                    provider: "codex".to_string(),
                    account_id: "default:codex".to_string(),
                    auth_generation: 1,
                },
                sample_window("codex", "default:codex", "5h", 88.0, "2026-12-22T00:55:00Z"),
            )
            .expect("deleted registered default:codex gen 1 rejected")
        );
        assert!(db.usage_limits().expect("limits").windows.is_empty());

        let host_scope = RateLimitWriteScope {
            provider: "codex".to_string(),
            account_id: "default:codex".to_string(),
            auth_generation: 0,
        };
        assert!(
            db.upsert_rate_limit_window_scoped(
                &host_scope,
                sample_window("codex", "default:codex", "5h", 5.0, "2026-12-22T01:00:00Z"),
            )
            .expect("unregistered host alias allowed")
        );

        insert_test_provider_account(&db, "default:codex", "codex", 2, None);
        assert!(
            !db.upsert_rate_limit_window_scoped(
                &host_scope,
                sample_window("codex", "default:codex", "5h", 99.0, "2026-12-22T01:05:00Z"),
            )
            .expect("registered row overrides host alias")
        );
        let limits = db.usage_limits().expect("limits");
        assert!(
            limits.windows.is_empty(),
            "registered default:codex gen 2 must not surface unregistered host gen 0 row"
        );
        let host_stored: Option<f64> = db
            .with_conn(|conn| {
                conn.query_row(
                    "SELECT used_percent FROM rate_limit_windows
                     WHERE provider = 'codex' AND account_id = 'default:codex' AND auth_generation = 0 AND window_id = '5h'",
                    [],
                    |r| r.get(0),
                )
                .map_err(Into::into)
            })
            .expect("host row untouched");
        assert_eq!(host_stored, Some(5.0));
    }

    #[test]
    fn write_usage_scoped_codex_probe_checks_probe_and_auth_generations_independently() {
        let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("db");
        insert_test_provider_account(&db, "codex-probe", "codex", 1, None);
        let gen1 = RateLimitWriteScope {
            provider: "codex".to_string(),
            account_id: "codex-probe".to_string(),
            auth_generation: 1,
        };
        let gen2 = RateLimitWriteScope {
            provider: "codex".to_string(),
            account_id: "codex-probe".to_string(),
            auth_generation: 2,
        };

        assert!(
            !db.apply_codex_quota_probe_scoped(
                &gen1,
                1,
                "2026-12-22T01:00:00Z",
                vec![sample_window(
                    "codex",
                    "codex-probe",
                    "weekly",
                    10.0,
                    "2026-12-22T01:00:00Z",
                )],
            )
            .expect("missing probe table returns false")
        );

        let err = db
            .apply_codex_quota_probe_scoped(
                &RateLimitWriteScope {
                    provider: "claude".to_string(),
                    account_id: "codex-probe".to_string(),
                    auth_generation: 1,
                },
                1,
                "2026-12-22T01:00:00Z",
                vec![],
            )
            .expect_err("non-codex probe rejected");
        assert!(matches!(
            err,
            DbError::InvalidInput {
                code: "rate_limit_scope_mismatch",
                ..
            }
        ));

        let probe_1 = db.begin_codex_quota_probe("codex-probe").expect("probe 1");
        let probe_2 = db.begin_codex_quota_probe("codex-probe").expect("probe 2");
        assert!(
            db.apply_codex_quota_probe_scoped(
                &gen1,
                probe_2,
                "2026-12-22T01:01:00Z",
                vec![sample_window(
                    "codex",
                    "codex-probe",
                    "weekly",
                    25.0,
                    "2026-12-22T01:01:00Z",
                )],
            )
            .expect("probe 2 gen 1")
        );
        assert!(
            !db.apply_codex_quota_probe_scoped(
                &gen1,
                probe_1,
                "2026-12-22T01:02:00Z",
                vec![sample_window(
                    "codex",
                    "codex-probe",
                    "weekly",
                    99.0,
                    "2026-12-22T01:02:00Z",
                )],
            )
            .expect("stale probe 1 gen 1")
        );

        assert_eq!(
            db.bump_provider_account_auth_generation("codex-probe")
                .expect("bump"),
            2
        );
        let probe_3 = db.begin_codex_quota_probe("codex-probe").expect("probe 3");
        assert!(
            !db.apply_codex_quota_probe_scoped(
                &gen1,
                probe_3,
                "2026-12-22T01:05:00Z",
                vec![sample_window(
                    "codex",
                    "codex-probe",
                    "weekly",
                    88.0,
                    "2026-12-22T01:05:00Z",
                )],
            )
            .expect("fresh probe 3 stale auth gen 1")
        );
        let after_stale = db.usage_limits().expect("limits after stale auth gen");
        assert!(
            after_stale.windows.is_empty(),
            "gen 1 window must be retired from active list after bump to gen 2"
        );
        let retired_gen1: (i64, Option<f64>, String, String) = db
            .with_conn(|conn| {
                conn.query_row(
                    "SELECT auth_generation, used_percent, observation_source, retired_reason
                     FROM rate_limit_window_history
                     WHERE account_id = 'codex-probe' AND window_id = 'weekly'",
                    [],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
                )
                .map_err(Into::into)
            })
            .expect("retired gen 1 probe row");
        assert_eq!(
            retired_gen1,
            (
                1,
                Some(25.0),
                "official_cli".to_string(),
                "auth_generation_changed".to_string()
            )
        );

        assert!(
            db.apply_codex_quota_probe_scoped(
                &gen2,
                probe_3,
                "2026-12-22T01:06:00Z",
                vec![sample_window(
                    "codex",
                    "codex-probe",
                    "weekly",
                    40.0,
                    "2026-12-22T01:06:00Z",
                )],
            )
            .expect("fresh probe 3 current auth gen 2")
        );
        let after_ok = db.usage_limits().expect("limits after gen 2");
        assert_eq!(after_ok.windows[0].used_percent, Some(40.0));
    }

    #[test]
    fn write_usage_scoped_turn_usage_preserved_when_limit_scope_rejected() {
        let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("db");
        insert_test_provider_account(&db, "codex-turn", "codex", 1, None);
        assert_eq!(
            db.bump_provider_account_auth_generation("codex-turn")
                .expect("bump"),
            2
        );

        let stale_scope = RateLimitWriteScope {
            provider: "codex".to_string(),
            account_id: "codex-turn".to_string(),
            auth_generation: 1,
        };
        let current_scope = RateLimitWriteScope {
            provider: "codex".to_string(),
            account_id: "codex-turn".to_string(),
            auth_generation: 2,
        };

        db.with_write_tx(|tx| {
            record_turn_usage_and_limits_scoped_on_conn(
                tx,
                &stale_scope,
                Some(RecordTurnUsageInput {
                    session_id: "s-keep".to_string(),
                    turn_id: "t-1".to_string(),
                    thread_id: "th-keep".to_string(),
                    provider: "codex".to_string(),
                    account_id: Some("codex-turn".to_string()),
                    model: "gpt-5.4".to_string(),
                    role: "agent".to_string(),
                    source: "user".to_string(),
                    input_tokens: 500,
                    output_tokens: 200,
                    usage_observed: true,
                    ts: Some("2026-12-22T02:00:00Z".to_string()),
                    ..Default::default()
                }),
                None,
                &[sample_window(
                    "codex",
                    "codex-turn",
                    "5h",
                    99.0,
                    "2026-12-22T02:00:00Z",
                )],
            )
        })
        .expect("stale limit scope must still persist turn usage");

        let report = db
            .usage_report("2026-12-22", "2026-12-22", None)
            .expect("report");
        assert_eq!(report.totals.turns, 1);
        assert_eq!(report.totals.input_tokens, 500);
        assert_eq!(report.totals.output_tokens, 200);
        assert!(db.usage_limits().expect("limits").windows.is_empty());

        db.with_write_tx(|tx| {
            record_turn_usage_and_limits_scoped_on_conn(
                tx,
                &current_scope,
                Some(RecordTurnUsageInput {
                    session_id: "s-keep".to_string(),
                    turn_id: "t-2".to_string(),
                    thread_id: "th-keep".to_string(),
                    provider: "codex".to_string(),
                    account_id: Some("codex-turn".to_string()),
                    model: "gpt-5.4".to_string(),
                    role: "agent".to_string(),
                    source: "user".to_string(),
                    input_tokens: 300,
                    output_tokens: 100,
                    usage_observed: true,
                    ts: Some("2026-12-22T02:01:00Z".to_string()),
                    ..Default::default()
                }),
                None,
                &[sample_window(
                    "codex",
                    "codex-turn",
                    "5h",
                    35.0,
                    "2026-12-22T02:01:00Z",
                )],
            )
        })
        .expect("current scope persists both");

        let report_after = db
            .usage_report("2026-12-22", "2026-12-22", None)
            .expect("report after");
        assert_eq!(report_after.totals.turns, 2);
        assert_eq!(report_after.totals.input_tokens, 800);
        let limits = db.usage_limits().expect("limits");
        assert_eq!(limits.windows.len(), 1);
        assert_eq!(limits.windows[0].used_percent, Some(35.0));

        let mismatch_err = db
            .with_write_tx(|tx| {
                record_turn_usage_and_limits_scoped_on_conn(
                    tx,
                    &RateLimitWriteScope {
                        provider: "claude".to_string(),
                        account_id: "codex-turn".to_string(),
                        auth_generation: 2,
                    },
                    Some(RecordTurnUsageInput {
                        session_id: "s-keep".to_string(),
                        turn_id: "t-3".to_string(),
                        thread_id: "th-keep".to_string(),
                        provider: "codex".to_string(),
                        account_id: Some("codex-turn".to_string()),
                        model: "gpt-5.4".to_string(),
                        role: "agent".to_string(),
                        source: "user".to_string(),
                        input_tokens: 999,
                        output_tokens: 999,
                        usage_observed: true,
                        ts: Some("2026-12-22T02:02:00Z".to_string()),
                        ..Default::default()
                    }),
                    None,
                    &[sample_window(
                        "claude",
                        "codex-turn",
                        "5h",
                        50.0,
                        "2026-12-22T02:02:00Z",
                    )],
                )
            })
            .expect_err("provider mismatch fails before writing turn usage");
        assert!(matches!(
            mismatch_err,
            DbError::InvalidInput {
                code: "rate_limit_scope_mismatch",
                ..
            }
        ));
        let report_mismatch = db
            .usage_report("2026-12-22", "2026-12-22", None)
            .expect("report after mismatch");
        assert_eq!(report_mismatch.totals.turns, 2);
        assert_eq!(report_mismatch.totals.input_tokens, 800);
    }

    #[test]
    fn rate_limit_windows_enforce_monotonic_timestamps_and_epoch_reuse_guard() {
        let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("db");
        let created = db
            .create_provider_account(&serde_json::json!({
                "id": "codex-life",
                "providerKind": "codex",
                "label": "Life Codex",
                "authMode": "subscription_cli",
                "profileIsolation": "host_default",
                "enabled": true,
            }))
            .expect("create account");
        assert_eq!(created["authGeneration"], 1);

        let gen1 = RateLimitWriteScope {
            provider: "codex".to_string(),
            account_id: "codex-life".to_string(),
            auth_generation: 1,
        };
        let invalid_ts_err = db
            .upsert_rate_limit_window_scoped(
                &gen1,
                sample_window("codex", "codex-life", "weekly", 10.0, "not-a-timestamp"),
            )
            .expect_err("invalid observed_at rejected");
        assert!(matches!(
            invalid_ts_err,
            DbError::InvalidInput {
                code: "invalid_rate_limit_window",
                ..
            }
        ));

        assert!(
            db.upsert_rate_limit_window_scoped(
                &gen1,
                RecordRateLimitWindowInput {
                    account_id: "codex-life".to_string(),
                    provider: "codex".to_string(),
                    window_id: "weekly".to_string(),
                    status: "warning".to_string(),
                    used_percent: Some(40.0),
                    resets_at: Some("2026-12-28T00:00:00Z".to_string()),
                    observed_at: Some("2026-12-22T11:00:00Z".to_string()),
                    session_id: Some("s1".to_string()),
                },
            )
            .expect("initial 11:00 write")
        );
        assert!(
            db.upsert_rate_limit_window_scoped(
                &gen1,
                RecordRateLimitWindowInput {
                    account_id: "codex-life".to_string(),
                    provider: "codex".to_string(),
                    window_id: "weekly".to_string(),
                    status: "limited".to_string(),
                    used_percent: Some(90.0),
                    resets_at: Some("2026-12-28T00:00:00Z".to_string()),
                    observed_at: Some("2026-12-22T10:00:00Z".to_string()),
                    session_id: Some("s-old".to_string()),
                },
            )
            .expect("older 10:00 ignored")
        );
        assert!(
            db.upsert_rate_limit_window_scoped(
                &gen1,
                RecordRateLimitWindowInput {
                    account_id: "codex-life".to_string(),
                    provider: "codex".to_string(),
                    window_id: "weekly".to_string(),
                    status: "limited".to_string(),
                    used_percent: Some(95.0),
                    resets_at: Some("2026-12-28T00:00:00Z".to_string()),
                    observed_at: Some("2026-12-22T11:00:00Z".to_string()),
                    session_id: Some("s-tie".to_string()),
                },
            )
            .expect("same-timestamp 11:00 ignored")
        );
        let after_ooo = db.usage_limits().expect("limits after out-of-order");
        assert_eq!(after_ooo.windows.len(), 1);
        assert_eq!(after_ooo.windows[0].used_percent, Some(40.0));
        assert_eq!(after_ooo.windows[0].status, "warning");
        assert_eq!(after_ooo.windows[0].observed_at, "2026-12-22T11:00:00Z");

        assert!(
            db.upsert_rate_limit_window_scoped(
                &gen1,
                RecordRateLimitWindowInput {
                    account_id: "codex-life".to_string(),
                    provider: "codex".to_string(),
                    window_id: "weekly".to_string(),
                    status: "limited".to_string(),
                    used_percent: None,
                    resets_at: Some("2026-12-28T00:00:30Z".to_string()),
                    observed_at: Some("2026-12-22T11:05:00Z".to_string()),
                    session_id: Some("s1".to_string()),
                },
            )
            .expect("same-period status-only")
        );
        let same_period = db.usage_limits().expect("same period limits");
        assert_eq!(same_period.windows[0].used_percent, Some(40.0));
        assert_eq!(
            same_period.windows[0].used_percent_at.as_deref(),
            Some("2026-12-22T11:00:00Z")
        );

        assert!(
            db.upsert_rate_limit_window_scoped(
                &gen1,
                RecordRateLimitWindowInput {
                    account_id: "codex-life".to_string(),
                    provider: "codex".to_string(),
                    window_id: "weekly".to_string(),
                    status: "ok".to_string(),
                    used_percent: None,
                    resets_at: Some("2027-01-04T00:00:00Z".to_string()),
                    observed_at: Some("2026-12-22T11:10:00Z".to_string()),
                    session_id: Some("s1".to_string()),
                },
            )
            .expect("new reset period")
        );
        let new_period = db.usage_limits().expect("new period limits");
        assert_eq!(new_period.windows[0].used_percent, None);
        assert_eq!(new_period.windows[0].used_percent_at, None);

        assert!(
            db.upsert_rate_limit_window_scoped(
                &gen1,
                RecordRateLimitWindowInput {
                    account_id: "codex-life".to_string(),
                    provider: "codex".to_string(),
                    window_id: "account".to_string(),
                    status: "limited".to_string(),
                    used_percent: None,
                    resets_at: None,
                    observed_at: Some("2026-12-22T12:00:00Z".to_string()),
                    session_id: None,
                },
            )
            .expect("synthetic account limit")
        );
        assert!(
            db.upsert_rate_limit_window_scoped(
                &gen1,
                RecordRateLimitWindowInput {
                    account_id: "codex-life".to_string(),
                    provider: "codex".to_string(),
                    window_id: "account".to_string(),
                    status: "ok".to_string(),
                    used_percent: None,
                    resets_at: None,
                    observed_at: Some("2026-12-22T11:30:00Z".to_string()),
                    session_id: None,
                },
            )
            .expect("stale account ok ignored")
        );
        assert!(
            db.usage_limits()
                .expect("still limited")
                .windows
                .iter()
                .any(|w| w.window_id == "account" && w.status == "limited")
        );
        assert!(
            db.upsert_rate_limit_window_scoped(
                &gen1,
                RecordRateLimitWindowInput {
                    account_id: "codex-life".to_string(),
                    provider: "codex".to_string(),
                    window_id: "account".to_string(),
                    status: "ok".to_string(),
                    used_percent: None,
                    resets_at: None,
                    observed_at: Some("2026-12-22T12:01:00Z".to_string()),
                    session_id: None,
                },
            )
            .expect("newer account ok clears")
        );
        assert!(
            !db.usage_limits()
                .expect("cleared")
                .windows
                .iter()
                .any(|w| w.window_id == "account")
        );

        assert_eq!(
            db.bump_provider_account_auth_generation("codex-life")
                .expect("bump to 2"),
            2
        );
        let gen2 = RateLimitWriteScope {
            provider: "codex".to_string(),
            account_id: "codex-life".to_string(),
            auth_generation: 2,
        };
        assert!(
            db.upsert_rate_limit_window_scoped(
                &gen2,
                sample_window("codex", "codex-life", "5h", 22.0, "2026-12-22T12:05:00Z"),
            )
            .expect("gen 2 write")
        );
        let impact_before_delete = db
            .get_provider_account_impact("codex-life", false)
            .expect("impact");
        assert_eq!(impact_before_delete.preserved_records.usage_record_count, 2);

        db.delete_provider_account("codex-life")
            .expect("delete account");
        let recreated = db
            .create_provider_account(&serde_json::json!({
                "id": "codex-life",
                "providerKind": "codex",
                "label": "Life Codex Reborn",
                "authMode": "subscription_cli",
                "profileIsolation": "host_default",
                "enabled": true,
            }))
            .expect("recreate same id");
        assert_eq!(recreated["authGeneration"], 3);
        assert!(
            !db.upsert_rate_limit_window_scoped(
                &gen2,
                sample_window("codex", "codex-life", "5h", 99.0, "2026-12-22T13:00:00Z"),
            )
            .expect("old gen 2 write rejected after recreate")
        );
        let history_reasons: Vec<String> = db
            .with_conn(|conn| {
                let mut stmt = conn.prepare(
                    "SELECT retired_reason FROM rate_limit_window_history
                     WHERE account_id = 'codex-life' ORDER BY auth_generation ASC",
                )?;
                let rows = stmt
                    .query_map([], |r| r.get(0))?
                    .collect::<Result<Vec<_>, _>>()?;
                Ok(rows)
            })
            .expect("history reasons");
        assert_eq!(
            history_reasons,
            vec![
                "auth_generation_changed".to_string(),
                "account_deleted".to_string()
            ]
        );
    }

    #[test]
    fn codex_probe_stale_handling_does_not_cross_auth_generations() {
        let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("db");
        insert_test_provider_account(&db, "codex-iso", "codex", 1, None);
        let gen1 = RateLimitWriteScope {
            provider: "codex".to_string(),
            account_id: "codex-iso".to_string(),
            auth_generation: 1,
        };
        let gen2 = RateLimitWriteScope {
            provider: "codex".to_string(),
            account_id: "codex-iso".to_string(),
            auth_generation: 2,
        };
        let probe_g1 = db.begin_codex_quota_probe("codex-iso").expect("probe g1");
        assert!(
            db.apply_codex_quota_probe_scoped(
                &gen1,
                probe_g1,
                "2026-12-22T10:00:00Z",
                vec![sample_window(
                    "codex",
                    "codex-iso",
                    "weekly",
                    15.0,
                    "2026-12-22T10:00:00Z",
                )],
            )
            .expect("apply g1")
        );
        db.with_write_tx(|tx| {
            tx.execute(
                "UPDATE provider_accounts SET auth_generation = 2 WHERE id = 'codex-iso'",
                [],
            )?;
            Ok(())
        })
        .expect("advance gen without retiring for isolation check");
        let probe_g2 = db.begin_codex_quota_probe("codex-iso").expect("probe g2");
        assert!(
            db.apply_codex_quota_probe_scoped(&gen2, probe_g2, "2026-12-22T11:00:00Z", vec![],)
                .expect("empty probe g2 marks only g2 stale")
        );
        let gen1_status: String = db
            .with_conn(|conn| {
                conn.query_row(
                    "SELECT status FROM rate_limit_windows
                     WHERE provider = 'codex' AND account_id = 'codex-iso' AND auth_generation = 1 AND window_id = 'weekly'",
                    [],
                    |r| r.get(0),
                )
                .map_err(Into::into)
            })
            .expect("gen 1 status");
        assert_eq!(gen1_status, "ok");
        assert!(
            !db.apply_codex_quota_probe_scoped(&gen1, probe_g1, "2026-12-22T11:05:00Z", vec![],)
                .expect("gen 1 probe cannot apply under gen 2")
        );
    }

    #[test]
    fn codex_probe_strict_monotonic_excludes_reported_windows_from_stale_and_validates_observed_at()
    {
        let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("db");
        insert_test_provider_account(&db, "codex-eq", "codex", 1, None);
        let scope = RateLimitWriteScope {
            provider: "codex".to_string(),
            account_id: "codex-eq".to_string(),
            auth_generation: 1,
        };
        let ts = "2026-12-22T10:00:00Z";
        let older_ts = "2026-12-22T09:59:00Z";
        let newer_ts = "2026-12-22T10:05:00Z";
        let omit_ts = "2026-12-22T10:10:00Z";
        let probe_1 = db.begin_codex_quota_probe("codex-eq").expect("probe 1");
        assert!(
            db.apply_codex_quota_probe_scoped(
                &scope,
                probe_1,
                ts,
                vec![sample_window("codex", "codex-eq", "weekly", 20.0, ts)],
            )
            .expect("initial probe")
        );
        let probe_2 = db.begin_codex_quota_probe("codex-eq").expect("probe 2");
        assert!(
            db.apply_codex_quota_probe_scoped(
                &scope,
                probe_2,
                ts,
                vec![sample_window("codex", "codex-eq", "weekly", 35.0, ts)],
            )
            .expect("same-timestamp probe")
        );
        let after_eq = db.usage_limits().expect("limits after same-ts probe");
        assert_eq!(after_eq.windows.len(), 1);
        assert_eq!(after_eq.windows[0].status, "ok");
        assert_eq!(after_eq.windows[0].used_percent, Some(20.0));

        let probe_3 = db.begin_codex_quota_probe("codex-eq").expect("probe 3");
        let err = db
            .apply_codex_quota_probe_scoped(
                &scope,
                probe_3,
                ts,
                vec![sample_window("codex", "codex-eq", "weekly", 50.0, "bad-ts")],
            )
            .expect_err("invalid observed_at rejected before tx");
        assert!(matches!(
            err,
            DbError::InvalidInput {
                code: "invalid_rate_limit_window",
                ..
            }
        ));
        let after_invalid = db.usage_limits().expect("limits unchanged after bad ts");
        assert_eq!(after_invalid.windows[0].status, "ok");
        assert_eq!(after_invalid.windows[0].used_percent, Some(20.0));

        let probe_4 = db.begin_codex_quota_probe("codex-eq").expect("probe 4");
        assert!(
            db.apply_codex_quota_probe_scoped(
                &scope,
                probe_4,
                ts,
                vec![sample_window("codex", "codex-eq", "weekly", 90.0, older_ts)],
            )
            .expect("strictly older probe window ignored")
        );
        let after_older = db
            .usage_limits()
            .expect("limits after older reported window");
        assert_eq!(after_older.windows[0].status, "ok");
        assert_eq!(after_older.windows[0].used_percent, Some(20.0));

        let probe_5 = db.begin_codex_quota_probe("codex-eq").expect("probe 5");
        assert!(
            db.apply_codex_quota_probe_scoped(
                &scope,
                probe_5,
                newer_ts,
                vec![sample_window("codex", "codex-eq", "weekly", 35.0, newer_ts)],
            )
            .expect("strictly newer probe updates")
        );
        let after_newer = db.usage_limits().expect("limits after newer probe");
        assert_eq!(after_newer.windows[0].status, "ok");
        assert_eq!(after_newer.windows[0].used_percent, Some(35.0));

        let probe_6 = db.begin_codex_quota_probe("codex-eq").expect("probe 6");
        assert!(
            db.apply_codex_quota_probe_scoped(&scope, probe_6, omit_ts, vec![])
                .expect("omitted window marked stale")
        );
        let after_omit = db.usage_limits().expect("limits after omission");
        assert_eq!(after_omit.windows[0].status, "stale");
        assert_eq!(after_omit.windows[0].used_percent, Some(35.0));
    }

    #[test]
    fn legacy_missing_non_default_account_creates_zero_orphan_rows_and_host_alias_is_aligned() {
        let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("db");
        db.upsert_rate_limit_window(sample_window(
            "codex",
            "deleted-legacy-acc",
            "weekly",
            44.0,
            "2026-12-22T10:00:00Z",
        ))
        .expect("unknown legacy account ignored");
        db.upsert_rate_limit_window(sample_window(
            "codex",
            "host:codex",
            "weekly",
            45.0,
            "2026-12-22T10:00:00Z",
        ))
        .expect("host prefix alias ignored");
        let orphan_count: i64 = db
            .with_conn(|conn| {
                conn.query_row("SELECT COUNT(*) FROM rate_limit_windows", [], |r| r.get(0))
                    .map_err(Into::into)
            })
            .expect("count rows");
        assert_eq!(orphan_count, 0);

        db.with_write_tx(|tx| {
            tx.execute(
                "INSERT INTO rate_limit_windows (
                    account_id, provider, auth_generation, window_id, status,
                    used_percent, observed_at, observation_source
                ) VALUES ('host:codex', 'codex', 0, '5h', 'ok', 10.0, '2026-12-22T10:00:00Z', 'legacy_unverified')",
                [],
            )?;
            Ok(())
        })
        .expect("seed host:codex row");
        assert!(
            db.usage_limits()
                .expect("limits ignore host:codex")
                .windows
                .is_empty()
        );

        db.upsert_rate_limit_window(sample_window(
            "codex",
            "default:codex",
            "5h",
            12.0,
            "2026-12-22T10:01:00Z",
        ))
        .expect("default:codex allowed at gen 0");
        let limits = db.usage_limits().expect("limits include default:codex");
        assert_eq!(limits.windows.len(), 1);
        assert_eq!(limits.windows[0].account_id, "default:codex");
        assert_eq!(limits.windows[0].used_percent, Some(12.0));
    }

    #[test]
    fn cumulative_totals_are_counted_once_for_every_provider_that_sends_a_context() {
        let turn = |provider: &str, session_id: &str, turn_id: &str, input_tokens: i64| {
            RecordTurnUsageInput {
                session_id: session_id.to_string(),
                turn_id: turn_id.to_string(),
                thread_id: "thread-1".to_string(),
                provider: provider.to_string(),
                model: "alpha-large".to_string(),
                role: "agent".to_string(),
                source: "user".to_string(),
                input_tokens,
                ..Default::default()
            }
        };
        let context = |is_resumed| CodexCumulativeContext {
            codex_thread_id: "cumulative-thread".to_string(),
            is_resumed,
            is_cumulative: true,
        };
        let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("db");
        for provider in ProviderId::ALL.iter().map(|p| p.id()).chain(["newcli"]) {
            let stored = format!("stored-{provider}");
            for (turn_id, total, is_resumed) in [("t-1", 100, false), ("t-2", 160, true)] {
                db.record_turn_usage_and_limits(
                    Some(turn(provider, &stored, turn_id, total)),
                    Some(context(is_resumed)),
                    Vec::new(),
                )
                .expect("cumulative turn");
            }
            let earlier = format!("earlier-{provider}");
            db.record_turn_usage(turn(provider, &earlier, "t-1", 100))
                .expect("earlier turn");
            db.record_turn_usage_and_limits(
                Some(turn(provider, &earlier, "t-2", 160)),
                Some(context(true)),
                Vec::new(),
            )
            .expect("resumed turn");
            for session in [stored, earlier] {
                let summary = db.usage_session(&session).expect("summary");
                assert_eq!(summary.totals.input_tokens, 160, "{session}");
            }
        }
    }
}
