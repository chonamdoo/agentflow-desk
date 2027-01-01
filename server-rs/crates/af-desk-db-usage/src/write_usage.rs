use chrono::{DateTime, Utc};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use af_protocol::providers::ProviderId;

use af_desk_db_core::{DbError, DbHandle, normalize_provider_id, now_iso, with_write_tx};

const SAME_RESET_MS: i64 = 120_000;

pub use af_desk_db_core::UsageInitiatorKind;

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
    pub window_minutes: Option<i64>,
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
    status: String,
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

pub fn normalize_ledger_provider(raw: &str) -> String {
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

pub fn parse_rfc3339_millis(raw: &str) -> Option<i64> {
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
        "SELECT status, used_percent, used_percent_at, observed_at, resets_at
         FROM rate_limit_windows
         WHERE provider = ?1 AND account_id = ?2 AND auth_generation = ?3 AND window_id = ?4
         LIMIT 1",
        params![provider, account_id, auth_generation, window_id],
        |r| {
            Ok(StoredRateLimitWindow {
                status: r.get(0)?,
                used_percent: r.get(1)?,
                used_percent_at: r.get(2)?,
                observed_at: r.get(3)?,
                resets_at: r.get(4)?,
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
         WHERE session_id = ?1 AND provider = ?4 AND source != 'bot' AND source != 'utility' AND turn_id != ?2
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

pub fn record_turn_usage_on_conn(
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
enum ObservationSource<'a> {
    OfficialCli,
    RateLimitHeader,
    AccountMarker(&'a str),
    LegacyUnverified,
}

impl<'a> ObservationSource<'a> {
    const fn as_str(self) -> &'a str {
        match self {
            Self::OfficialCli => "official_cli",
            Self::RateLimitHeader => "rate_limit_header",
            Self::AccountMarker(label) => label,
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
    source: ObservationSource<'_>,
    account_source: &str,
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
    let window_minutes = input.window_minutes.filter(|&m| m > 0);
    let session_id = non_empty_trimmed(input.session_id.as_deref());
    let observation_source = if window_id == "account" {
        ObservationSource::AccountMarker(account_source)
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
    let resets_at = if status == "limited"
        && let Some(old) = prev.as_ref()
        && old.status.eq_ignore_ascii_case("limited")
        && let Some(stored) = old.resets_at.as_deref()
        && let Some(stored_ms) = parse_rfc3339_millis(stored)
        && stored_ms > obs_ms
    {
        match next_resets_at.as_deref() {
            Some(next) => match parse_rfc3339_millis(next) {
                Some(next_ms) if next_ms > stored_ms => Some(next.to_string()),
                Some(_) => Some(stored.to_string()),
                None => Some(stored.to_string()),
            },
            None => Some(stored.to_string()),
        }
    } else {
        match (
            prev.as_ref().and_then(|p| p.resets_at.as_deref()),
            next_resets_at.as_deref(),
        ) {
            (Some(stored), Some(next)) if same_reset(stored, next) => Some(stored.to_string()),
            _ => next_resets_at,
        }
    };
    conn.execute(
        "INSERT INTO rate_limit_windows (
            account_id, provider, auth_generation, window_id, status, used_percent, used_percent_at,
            resets_at, window_minutes, observed_at, session_id, observation_source
        ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)
        ON CONFLICT(provider, account_id, auth_generation, window_id) DO UPDATE SET
            status = excluded.status,
            used_percent = excluded.used_percent,
            used_percent_at = excluded.used_percent_at,
            resets_at = excluded.resets_at,
            window_minutes = COALESCE(excluded.window_minutes, rate_limit_windows.window_minutes),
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
            window_minutes,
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

fn mark_omitted_windows_stale(
    tx: &Connection,
    provider: &str,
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
             WHERE provider = ?1 AND account_id = ?2 AND auth_generation = ?3
               AND window_id != 'account' AND julianday(observed_at) <= julianday(?4)",
            params![provider, account_id, auth_generation, started],
        )?;
        return Ok(());
    }
    let placeholders = std::iter::repeat_n("?", reported.len())
        .collect::<Vec<_>>()
        .join(", ");
    let sql = format!(
        "UPDATE rate_limit_windows SET status = 'stale'
         WHERE provider = ? AND account_id = ? AND auth_generation = ?
           AND window_id != 'account' AND julianday(observed_at) <= julianday(?)
           AND window_id NOT IN ({placeholders})"
    );
    let mut args: Vec<rusqlite::types::Value> = Vec::with_capacity(4 + reported.len());
    args.push(provider.to_string().into());
    args.push(account_id.to_string().into());
    args.push(auth_generation.into());
    args.push(started.to_string().into());
    for wid in reported {
        args.push(wid.into());
    }
    tx.execute(&sql, rusqlite::params_from_iter(args))?;
    Ok(())
}

pub trait WriteUsageExt {
    fn session_usage_attribution(
        &self,
        session_id: &str,
    ) -> Result<Option<SessionUsageAttribution>, DbError>;
    #[cfg(any(test, feature = "test-support"))]
    fn record_turn_usage(&self, input: RecordTurnUsageInput) -> Result<(), DbError>;
    fn upsert_rate_limit_window_with_source(
        &self,
        input: RecordRateLimitWindowInput,
        account_source: &str,
    ) -> Result<(), DbError>;
    fn upsert_rate_limit_window_scoped_with_source(
        &self,
        scope: &RateLimitWriteScope,
        input: RecordRateLimitWindowInput,
        account_source: &str,
    ) -> Result<bool, DbError>;
    fn begin_quota_probe(&self, provider: &str, account: &str) -> Result<i64, DbError>;
    fn apply_quota_probe_with_source(
        &self,
        provider: &str,
        account: &str,
        generation: i64,
        started: &str,
        limits: Vec<RecordRateLimitWindowInput>,
        account_source: &str,
    ) -> Result<bool, DbError>;
    fn apply_quota_probe_scoped_with_source(
        &self,
        expected_provider: &str,
        scope: &RateLimitWriteScope,
        probe_generation: i64,
        started: &str,
        limits: Vec<RecordRateLimitWindowInput>,
        account_source: &str,
    ) -> Result<bool, DbError>;
    #[cfg(any(test, feature = "test-support"))]
    fn record_turn_usage_and_limits_with_source(
        &self,
        usage: Option<RecordTurnUsageInput>,
        codex_cumulative: Option<CodexCumulativeContext>,
        limits: Vec<RecordRateLimitWindowInput>,
        account_source: &str,
    ) -> Result<(), DbError>;
}

impl WriteUsageExt for DbHandle {
    fn session_usage_attribution(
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
    fn record_turn_usage(&self, input: RecordTurnUsageInput) -> Result<(), DbError> {
        self.with_conn(|conn| with_write_tx(conn, |tx| record_turn_usage_on_conn(tx, &input)))
    }

    fn upsert_rate_limit_window_with_source(
        &self,
        input: RecordRateLimitWindowInput,
        account_source: &str,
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
                    account_source,
                )
            })
        })
    }

    fn upsert_rate_limit_window_scoped_with_source(
        &self,
        scope: &RateLimitWriteScope,
        input: RecordRateLimitWindowInput,
        account_source: &str,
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
                    account_source,
                )?;
                Ok(true)
            })
        })
    }

    fn begin_quota_probe(&self, provider: &str, account: &str) -> Result<i64, DbError> {
        self.with_write_tx(|tx| {
            ensure_codex_quota_probes_table(tx)?;
            let auth_generation =
                resolve_legacy_auth_generation_on_conn(tx, provider, account)?.unwrap_or(0);
            Ok(tx.query_row(
                "INSERT INTO temp.codex_quota_probes (provider, account_id, auth_generation, generation)
                 VALUES (?1, ?2, ?3, 1)
                 ON CONFLICT(provider, account_id, auth_generation) DO UPDATE SET generation = generation + 1
                 RETURNING generation",
                params![provider, account, auth_generation],
                |row| row.get(0),
            )?)
        })
    }

    fn apply_quota_probe_with_source(
        &self,
        provider: &str,
        account: &str,
        generation: i64,
        started: &str,
        limits: Vec<RecordRateLimitWindowInput>,
        account_source: &str,
    ) -> Result<bool, DbError> {
        require_rfc3339(started, "started")?;
        for input in &limits {
            if let Some(raw) = non_empty_trimmed(input.observed_at.as_deref()) {
                require_rfc3339(&raw, "observed_at")?;
            }
        }
        self.with_write_tx(|tx| {
            let Some(auth_generation) =
                resolve_legacy_auth_generation_on_conn(tx, provider, account)?
            else {
                return Ok(false);
            };
            ensure_codex_quota_probes_table(tx)?;
            let current: bool = tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM temp.codex_quota_probes
                 WHERE provider = ?1 AND account_id = ?2 AND auth_generation = ?3 AND generation = ?4)",
                params![provider, account, auth_generation, generation],
                |row| row.get(0),
            )?;
            if !current {
                return Ok(false);
            }
            mark_omitted_windows_stale(tx, provider, account, auth_generation, started, &limits)?;
            for input in &limits {
                let newer: bool = tx.query_row(
                    "SELECT EXISTS(SELECT 1 FROM rate_limit_windows
                     WHERE provider = ?1 AND account_id = ?2 AND auth_generation = ?3
                       AND window_id = ?4 AND julianday(observed_at) > julianday(?5))",
                    params![provider, account, auth_generation, input.window_id, started],
                    |r| r.get(0),
                )?;
                if !newer {
                    upsert_rate_limit_window_on_conn(
                        tx,
                        input,
                        auth_generation,
                        ObservationSource::OfficialCli,
                        account_source,
                    )?;
                }
            }
            Ok(true)
        })
    }

    fn apply_quota_probe_scoped_with_source(
        &self,
        expected_provider: &str,
        scope: &RateLimitWriteScope,
        probe_generation: i64,
        started: &str,
        limits: Vec<RecordRateLimitWindowInput>,
        account_source: &str,
    ) -> Result<bool, DbError> {
        let normalized_scope = normalize_rate_limit_write_scope(scope)?;
        if normalized_scope.provider != expected_provider {
            return Err(DbError::InvalidInput {
                code: "rate_limit_scope_mismatch",
                message: format!(
                    "{expected_provider} quota probe scope requires provider '{expected_provider}'"
                ),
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
                 WHERE provider = ?1 AND account_id = ?2 AND auth_generation = ?3 AND generation = ?4)",
                params![
                    normalized_scope.provider,
                    normalized_scope.account_id,
                    normalized_scope.auth_generation,
                    probe_generation
                ],
                |row| row.get(0),
            )?;
            if !current {
                return Ok(false);
            }
            mark_omitted_windows_stale(
                tx,
                &normalized_scope.provider,
                &normalized_scope.account_id,
                normalized_scope.auth_generation,
                started,
                &normalized_limits,
            )?;
            for input in &normalized_limits {
                let newer: bool = tx.query_row(
                    "SELECT EXISTS(SELECT 1 FROM rate_limit_windows
                     WHERE provider = ?1 AND account_id = ?2 AND auth_generation = ?3
                       AND window_id = ?4 AND julianday(observed_at) > julianday(?5))",
                    params![
                        normalized_scope.provider,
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
                        account_source,
                    )?;
                }
            }
            Ok(true)
        })
    }

    #[cfg(any(test, feature = "test-support"))]
    fn record_turn_usage_and_limits_with_source(
        &self,
        usage: Option<RecordTurnUsageInput>,
        codex_cumulative: Option<CodexCumulativeContext>,
        limits: Vec<RecordRateLimitWindowInput>,
        account_source: &str,
    ) -> Result<(), DbError> {
        self.with_write_tx(|tx| {
            record_turn_usage_and_limits_with_source_on_conn(
                tx,
                usage,
                codex_cumulative,
                &limits,
                account_source,
            )
        })
    }
}

pub fn record_turn_usage_and_limits_with_source_on_conn(
    tx: &Connection,
    usage: Option<RecordTurnUsageInput>,
    codex_cumulative: Option<CodexCumulativeContext>,
    limits: &[RecordRateLimitWindowInput],
    account_source: &str,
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
            account_source,
        )?;
    }
    Ok(())
}

pub fn record_turn_usage_and_limits_scoped_with_source_on_conn(
    tx: &Connection,
    scope: &RateLimitWriteScope,
    usage: Option<RecordTurnUsageInput>,
    codex_cumulative: Option<CodexCumulativeContext>,
    limits: &[RecordRateLimitWindowInput],
    account_source: &str,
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
                account_source,
            )?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn setup_conn() -> Connection {
        let conn = Connection::open_in_memory().expect("open memory db");
        conn.execute_batch(
            "CREATE TABLE rate_limit_windows (
                account_id TEXT NOT NULL,
                provider TEXT NOT NULL,
                auth_generation INTEGER NOT NULL,
                window_id TEXT NOT NULL,
                status TEXT NOT NULL,
                used_percent REAL,
                used_percent_at TEXT,
                resets_at TEXT,
                window_minutes INTEGER,
                observed_at TEXT NOT NULL,
                session_id TEXT,
                observation_source TEXT NOT NULL,
                PRIMARY KEY (provider, account_id, auth_generation, window_id)
            )",
        )
        .expect("create schema");
        conn
    }

    fn read_window(conn: &Connection, window_id: &str) -> (String, Option<String>) {
        conn.query_row(
            "SELECT status, resets_at FROM rate_limit_windows
             WHERE provider = 'claude' AND account_id = 'acc-a' AND auth_generation = 1 AND window_id = ?1",
            [window_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .expect("read window")
    }

    #[test]
    fn upsert_rate_limit_longest_wins_never_shortens_active_block() {
        let conn = setup_conn();
        let longer = RecordRateLimitWindowInput {
            account_id: "acc-a".to_string(),
            provider: "claude".to_string(),
            window_id: "account".to_string(),
            status: "limited".to_string(),
            used_percent: Some(100.0),
            resets_at: Some("2026-12-27T18:00:00Z".to_string()),
            window_minutes: None,
            observed_at: Some("2026-12-27T12:00:00Z".to_string()),
            session_id: None,
        };
        upsert_rate_limit_window_on_conn(
            &conn,
            &longer,
            1,
            ObservationSource::OfficialCli,
            "official_cli",
        )
        .expect("insert longer");

        let shorter = RecordRateLimitWindowInput {
            resets_at: Some("2026-12-27T13:00:00Z".to_string()),
            observed_at: Some("2026-12-27T12:05:00Z".to_string()),
            ..longer.clone()
        };
        upsert_rate_limit_window_on_conn(
            &conn,
            &shorter,
            1,
            ObservationSource::OfficialCli,
            "official_cli",
        )
        .expect("upsert shorter");
        assert_eq!(
            read_window(&conn, "account"),
            (
                "limited".to_string(),
                Some("2026-12-27T18:00:00Z".to_string())
            )
        );

        let missing_reset = RecordRateLimitWindowInput {
            resets_at: None,
            observed_at: Some("2026-12-27T12:06:00Z".to_string()),
            ..longer.clone()
        };
        upsert_rate_limit_window_on_conn(
            &conn,
            &missing_reset,
            1,
            ObservationSource::OfficialCli,
            "official_cli",
        )
        .expect("upsert missing reset");
        assert_eq!(
            read_window(&conn, "account"),
            (
                "limited".to_string(),
                Some("2026-12-27T18:00:00Z".to_string())
            )
        );

        let extended_90s = RecordRateLimitWindowInput {
            resets_at: Some("2026-12-27T18:01:30Z".to_string()),
            observed_at: Some("2026-12-27T12:06:30Z".to_string()),
            ..longer.clone()
        };
        upsert_rate_limit_window_on_conn(
            &conn,
            &extended_90s,
            1,
            ObservationSource::OfficialCli,
            "official_cli",
        )
        .expect("upsert 90s extension");
        assert_eq!(
            read_window(&conn, "account"),
            (
                "limited".to_string(),
                Some("2026-12-27T18:01:30Z".to_string())
            )
        );

        let extended = RecordRateLimitWindowInput {
            resets_at: Some("2026-12-27T20:00:00Z".to_string()),
            observed_at: Some("2026-12-27T12:07:00Z".to_string()),
            ..longer.clone()
        };
        upsert_rate_limit_window_on_conn(
            &conn,
            &extended,
            1,
            ObservationSource::OfficialCli,
            "official_cli",
        )
        .expect("upsert extended");
        assert_eq!(
            read_window(&conn, "account"),
            (
                "limited".to_string(),
                Some("2026-12-27T20:00:00Z".to_string())
            )
        );

        let after_expiry = RecordRateLimitWindowInput {
            resets_at: Some("2026-12-27T22:00:00Z".to_string()),
            observed_at: Some("2026-12-27T20:05:00Z".to_string()),
            ..longer.clone()
        };
        upsert_rate_limit_window_on_conn(
            &conn,
            &after_expiry,
            1,
            ObservationSource::OfficialCli,
            "official_cli",
        )
        .expect("upsert after expiry");
        assert_eq!(
            read_window(&conn, "account"),
            (
                "limited".to_string(),
                Some("2026-12-27T22:00:00Z".to_string())
            )
        );

        let clear = RecordRateLimitWindowInput {
            status: "ok".to_string(),
            resets_at: None,
            observed_at: Some("2026-12-27T20:10:00Z".to_string()),
            ..longer
        };
        upsert_rate_limit_window_on_conn(
            &conn,
            &clear,
            1,
            ObservationSource::OfficialCli,
            "official_cli",
        )
        .expect("clear window");
        let count: i64 = conn
            .query_row("SELECT COUNT(*) FROM rate_limit_windows", [], |r| r.get(0))
            .expect("count");
        assert_eq!(count, 0);
    }

    #[test]
    fn upsert_rate_limit_longest_wins_for_non_account_window_clears_on_ok() {
        let conn = setup_conn();
        let longer = RecordRateLimitWindowInput {
            account_id: "acc-a".to_string(),
            provider: "claude".to_string(),
            window_id: "seven_day".to_string(),
            status: "limited".to_string(),
            used_percent: Some(100.0),
            resets_at: Some("2026-12-28T10:00:00Z".to_string()),
            window_minutes: None,
            observed_at: Some("2026-12-27T12:00:00Z".to_string()),
            session_id: None,
        };
        upsert_rate_limit_window_on_conn(
            &conn,
            &longer,
            1,
            ObservationSource::OfficialCli,
            "official_cli",
        )
        .expect("insert longer");
        let shorter = RecordRateLimitWindowInput {
            resets_at: Some("2026-12-27T15:00:00Z".to_string()),
            observed_at: Some("2026-12-27T12:10:00Z".to_string()),
            ..longer.clone()
        };
        upsert_rate_limit_window_on_conn(
            &conn,
            &shorter,
            1,
            ObservationSource::OfficialCli,
            "official_cli",
        )
        .expect("upsert shorter");
        assert_eq!(
            read_window(&conn, "seven_day"),
            (
                "limited".to_string(),
                Some("2026-12-28T10:00:00Z".to_string())
            )
        );
        let recovered = RecordRateLimitWindowInput {
            status: "ok".to_string(),
            used_percent: Some(10.0),
            resets_at: Some("2026-12-28T12:00:00Z".to_string()),
            observed_at: Some("2026-12-27T12:20:00Z".to_string()),
            ..longer
        };
        upsert_rate_limit_window_on_conn(
            &conn,
            &recovered,
            1,
            ObservationSource::OfficialCli,
            "official_cli",
        )
        .expect("upsert recovered");
        assert_eq!(
            read_window(&conn, "seven_day"),
            ("ok".to_string(), Some("2026-12-28T12:00:00Z".to_string()))
        );
    }
}
