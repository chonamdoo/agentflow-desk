use chrono::{DateTime, Utc};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use af_protocol::providers::ProviderId;

use af_desk_db_core::team_budget::{
    CACHE_READ_DISCOUNT, claim_usage_of_turn_on_conn, team_key_for_usage_on_conn,
};
use af_desk_db_core::{DbError, DbHandle, normalize_provider_id, now_iso, with_write_tx};

const SAME_RESET_MS: i64 = 120_000;

pub use af_desk_db_core::UsageInitiatorKind;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum UsageStage {
    Running,
    Cut,
    Estimated,
    #[default]
    Confirmed,
}

impl UsageStage {
    const fn is_provisional(self) -> bool {
        !matches!(self, Self::Confirmed)
    }

    const fn is_turn_over(self) -> bool {
        matches!(self, Self::Estimated | Self::Confirmed)
    }

    pub const fn or_estimated(self) -> Self {
        match self {
            Self::Confirmed => Self::Estimated,
            other => other,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TokenCells {
    pub input_tokens: i64,
    pub output_tokens: i64,
    pub cache_read_tokens: i64,
    pub cache_write_tokens: i64,
    #[serde(default)]
    pub cache_write_1h_tokens: i64,
    pub reasoning_tokens: i64,
}

impl TokenCells {
    fn zip(self, other: Self, each: impl Fn(i64, i64) -> i64) -> Self {
        Self {
            input_tokens: each(self.input_tokens, other.input_tokens),
            output_tokens: each(self.output_tokens, other.output_tokens),
            cache_read_tokens: each(self.cache_read_tokens, other.cache_read_tokens),
            cache_write_tokens: each(self.cache_write_tokens, other.cache_write_tokens),
            cache_write_1h_tokens: each(self.cache_write_1h_tokens, other.cache_write_1h_tokens),
            reasoning_tokens: each(self.reasoning_tokens, other.reasoning_tokens),
        }
    }

    pub fn plus(self, other: Self) -> Self {
        self.zip(other, i64::saturating_add)
    }

    pub fn weighted(self) -> i64 {
        self.input_tokens
            .saturating_add(self.cache_write_tokens)
            .saturating_add(self.output_tokens)
            .saturating_add(self.cache_read_tokens / CACHE_READ_DISCOUNT)
    }

    pub fn max_each(self, other: Self) -> Self {
        self.zip(other, i64::max)
    }

    pub fn minus(self, earlier: Self) -> Self {
        self.zip(earlier, |now, then| now.saturating_sub(then).max(0))
    }

    fn non_negative(self) -> Self {
        self.max_each(Self::default())
    }

    pub fn context(self) -> i64 {
        self.input_tokens
            .saturating_add(self.cache_read_tokens)
            .saturating_add(self.cache_write_tokens)
    }

    pub fn total(self) -> i64 {
        self.context().saturating_add(self.output_tokens)
    }

    fn cached_input(self) -> i64 {
        self.input_tokens.saturating_add(self.cache_read_tokens)
    }

    fn reaches(self, earlier: Self) -> bool {
        self.cached_input() >= earlier.cached_input() && self.output_tokens >= earlier.output_tokens
    }

    fn grown_from(self, base: Self) -> Self {
        let input = self
            .cached_input()
            .saturating_sub(base.cached_input())
            .max(0);
        let cache_read = self
            .cache_read_tokens
            .saturating_sub(base.cache_read_tokens)
            .clamp(0, input);
        Self {
            input_tokens: input - cache_read,
            cache_read_tokens: cache_read,
            ..self.minus(base)
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ThreadOrigin {
    #[default]
    Started,
    Resumed,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ThreadTotal {
    pub thread_id: String,
    pub origin: ThreadOrigin,
    pub total: TokenCells,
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
    pub stage: UsageStage,
    pub team_threads: Vec<ThreadTotal>,
}

impl RecordTurnUsageInput {
    fn cells(&self) -> TokenCells {
        TokenCells {
            input_tokens: self.input_tokens,
            output_tokens: self.output_tokens,
            cache_read_tokens: self.cache_read_tokens,
            cache_write_tokens: self.cache_write_tokens,
            cache_write_1h_tokens: self.cache_write_1h_tokens.unwrap_or(0),
            reasoning_tokens: self.reasoning_tokens,
        }
        .non_negative()
    }

    fn set_cells(&mut self, cells: TokenCells) {
        self.input_tokens = cells.input_tokens;
        self.output_tokens = cells.output_tokens;
        self.cache_read_tokens = cells.cache_read_tokens;
        self.cache_write_tokens = cells.cache_write_tokens;
        self.reasoning_tokens = cells.reasoning_tokens;
    }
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
enum ThreadBaseline {
    #[default]
    Known,
    Missing,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct StoredCodexCumulativeState {
    prev: TokenCells,
    last_turn_id: String,
    last: TokenCells,
    #[serde(default)]
    last_model: Option<String>,
    #[serde(default)]
    confirmed: Option<TokenCells>,
    #[serde(default)]
    baseline: ThreadBaseline,
    #[serde(default)]
    missing_turn_id: Option<String>,
}

impl StoredCodexCumulativeState {
    fn baseline_in(&self, turn_id: &str) -> ThreadBaseline {
        if self.missing_turn_id.as_deref() == Some(turn_id) {
            ThreadBaseline::Missing
        } else {
            ThreadBaseline::Known
        }
    }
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

fn same_model(stored: Option<&str>, now: &str) -> bool {
    let named = |raw: &str| Some(raw.trim().to_ascii_lowercase()).filter(|name| !name.is_empty());
    stored.and_then(named) == named(now)
}

fn codex_thread_key_prefix(session_id: &str) -> String {
    format!("codex_cum:{}:", session_id.trim())
}

fn codex_thread_key(turn: &RecordTurnUsageInput, thread_id: &str) -> String {
    format!("{}{thread_id}", codex_thread_key_prefix(&turn.session_id))
}

fn keep_codex_thread(
    conn: &Connection,
    key: &str,
    state: &StoredCodexCumulativeState,
) -> Result<(), DbError> {
    conn.execute(
        "INSERT INTO desk_flags (key, value, updated_at) VALUES (?1, ?2, ?3)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
        params![
            key,
            serde_json::to_string(state)?,
            Utc::now().timestamp_millis()
        ],
    )?;
    Ok(())
}

struct ThreadShare {
    grown: TokenCells,
    this_turn: TokenCells,
    before: TokenCells,
    baseline: ThreadBaseline,
}

fn advance_codex_thread(
    conn: &Connection,
    turn: &RecordTurnUsageInput,
    thread: &ThreadTotal,
) -> Result<ThreadShare, DbError> {
    let turn_id = turn.turn_id.trim();
    let flag_key = codex_thread_key(turn, &thread.thread_id);
    let now = thread.total.non_negative();
    let stored = load_codex_cumulative_state(conn, &flag_key)?;
    let seen = stored.as_ref().map_or_else(TokenCells::default, |s| s.last);
    let confirmed = stored.as_ref().and_then(|s| s.confirmed).unwrap_or(seen);
    let earlier_in_turn = stored.as_ref().filter(|s| s.last_turn_id == turn_id);
    let counted_again = earlier_in_turn.is_none()
        && now == seen
        && now.total() > 0
        && stored
            .as_ref()
            .is_some_and(|s| !same_model(s.last_model.as_deref(), &turn.model));
    if now == seen && earlier_in_turn.is_none() && !turn.stage.is_turn_over() {
        return Ok(ThreadShare {
            grown: TokenCells::default(),
            this_turn: TokenCells::default(),
            before: seen,
            baseline: ThreadBaseline::Known,
        });
    }
    let (last, base, confirmed) = if now.reaches(seen) && !counted_again {
        (now, seen, confirmed)
    } else if earlier_in_turn.is_some() {
        (seen, seen, confirmed)
    } else if now.reaches(confirmed) && !counted_again {
        (now, confirmed, confirmed)
    } else {
        (now, TokenCells::default(), TokenCells::default())
    };
    let (baseline, missing_turn_id) = match (&stored, thread.origin) {
        (Some(kept), _) => (kept.baseline, kept.missing_turn_id.clone()),
        (None, ThreadOrigin::Resumed) => (ThreadBaseline::Missing, Some(turn_id.to_string())),
        (None, ThreadOrigin::Started) => (ThreadBaseline::Known, None),
    };
    let prev = earlier_in_turn.map_or(base, |earlier| earlier.prev);
    let next = StoredCodexCumulativeState {
        prev,
        last_turn_id: turn_id.to_string(),
        last,
        last_model: non_empty_trimmed(Some(&turn.model)),
        confirmed: Some(if turn.stage.is_turn_over() {
            last
        } else {
            confirmed
        }),
        baseline,
        missing_turn_id,
    };
    keep_codex_thread(conn, &flag_key, &next)?;
    Ok(ThreadShare {
        grown: last.grown_from(base),
        this_turn: last.grown_from(prev),
        before: prev,
        baseline: next.baseline_in(turn_id),
    })
}

fn move_codex_thread_past_share(
    conn: &Connection,
    turn: &RecordTurnUsageInput,
    ctx: &CodexCumulativeContext,
) -> Result<(), DbError> {
    let turn_id = turn.turn_id.trim();
    let key = codex_thread_key(turn, ctx.codex_thread_id.trim());
    let stored = load_codex_cumulative_state(conn, &key)?;
    if stored.is_none() && ctx.is_resumed {
        return Ok(());
    }
    let seen = stored.as_ref().map_or_else(TokenCells::default, |s| s.last);
    let confirmed = stored.as_ref().and_then(|s| s.confirmed).unwrap_or(seen);
    let earlier_in_turn = stored.as_ref().filter(|s| s.last_turn_id == turn_id);
    let prev = earlier_in_turn.map_or(seen, |earlier| earlier.prev);
    let last = prev.plus(turn.cells()).max_each(seen);
    let next = StoredCodexCumulativeState {
        prev,
        last_turn_id: turn_id.to_string(),
        last,
        last_model: non_empty_trimmed(Some(&turn.model)),
        confirmed: Some(if turn.stage.is_turn_over() {
            last
        } else {
            confirmed
        }),
        baseline: stored
            .as_ref()
            .map_or(ThreadBaseline::Known, |kept| kept.baseline),
        missing_turn_id: stored
            .as_ref()
            .and_then(|kept| kept.missing_turn_id.clone()),
    };
    keep_codex_thread(conn, &key, &next)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LedgerRow {
    Absent,
    Provisional(TokenCells),
    Confirmed(TokenCells),
}

impl LedgerRow {
    fn load(conn: &Connection, turn: &RecordTurnUsageInput) -> Result<Self, DbError> {
        let row = conn
            .query_row(
                "SELECT input_tokens, output_tokens, cache_read_tokens, cache_write_tokens,
                        cache_write_1h_tokens, reasoning_tokens, provisional
                 FROM usage_ledger WHERE session_id = ?1 AND turn_id = ?2",
                params![turn.session_id.trim(), turn.turn_id.trim()],
                |r| {
                    let cells = TokenCells {
                        input_tokens: r.get(0)?,
                        output_tokens: r.get(1)?,
                        cache_read_tokens: r.get(2)?,
                        cache_write_tokens: r.get(3)?,
                        cache_write_1h_tokens: r.get(4)?,
                        reasoning_tokens: r.get(5)?,
                    };
                    Ok(if r.get::<_, i64>(6)? == 0 {
                        Self::Confirmed(cells)
                    } else {
                        Self::Provisional(cells)
                    })
                },
            )
            .optional()?;
        Ok(row.unwrap_or(Self::Absent))
    }

    const fn cells(self) -> Option<TokenCells> {
        match self {
            Self::Absent => None,
            Self::Provisional(cells) | Self::Confirmed(cells) => Some(cells),
        }
    }

    fn larger_until_over(self, stage: UsageStage, now: TokenCells) -> TokenCells {
        match self {
            Self::Provisional(kept) if !stage.is_turn_over() && kept.total() > now.total() => kept,
            _ => now,
        }
    }
}

fn has_new_usage(input: &RecordTurnUsageInput, grown: TokenCells) -> bool {
    grown.total() > 0 || grown.reasoning_tokens > 0 || input.reported_cost_usd.is_some()
}

fn apply_codex_cumulative_delta(
    conn: &Connection,
    input: &mut RecordTurnUsageInput,
    ctx: &CodexCumulativeContext,
    row: LedgerRow,
) -> Result<bool, DbError> {
    let thread_id = ctx.codex_thread_id.trim();
    if thread_id.is_empty() || !ctx.is_cumulative {
        if !thread_id.is_empty() {
            move_codex_thread_past_share(conn, input, ctx)?;
        }
        let mut spent = input.cells();
        for thread in &input.team_threads {
            spent = spent.plus(advance_codex_thread(conn, input, thread)?.this_turn);
        }
        input.set_cells(row.larger_until_over(input.stage, spent));
        input.stage = input.stage.or_estimated();
        return Ok(has_new_usage(input, input.cells()) || input.usage_observed);
    }
    let lead = ThreadTotal {
        thread_id: thread_id.to_string(),
        origin: if ctx.is_resumed {
            ThreadOrigin::Resumed
        } else {
            ThreadOrigin::Started
        },
        total: input.cells(),
    };
    let lead = advance_codex_thread(conn, input, &lead)?;
    let mut grown = lead.grown;
    let mut baseline = lead.baseline;
    for thread in &input.team_threads {
        let share = advance_codex_thread(conn, input, thread)?;
        grown = grown.plus(share.grown);
        if share.baseline == ThreadBaseline::Missing {
            baseline = ThreadBaseline::Missing;
        }
    }
    if !input.team_threads.is_empty() && input.last_context_tokens.is_none() {
        input.last_context_tokens = Some(lead.this_turn.context());
    }
    if baseline == ThreadBaseline::Missing {
        input.stage = input.stage.or_estimated();
    }
    let starts_from_zero = !ctx.is_resumed || lead.before == TokenCells::default();
    let is_worth_a_row = has_new_usage(input, grown)
        || row != LedgerRow::Absent
        || (input.usage_observed && starts_from_zero);
    input.set_cells(row.cells().unwrap_or_default().plus(grown));
    Ok(is_worth_a_row)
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
    let team_key = team_key_for_usage_on_conn(conn, session_id, turn_id)?;

    conn.execute(
        "INSERT INTO usage_ledger (
            session_id, turn_id, thread_id, project_id, provider, account_id,
            model, role, source, automation_id,
            input_tokens, output_tokens, cache_read_tokens, cache_write_tokens, reasoning_tokens,
            reported_cost_usd, ts, updated_at,
            turn_kind, api_request_count, last_context_tokens,
            cache_write_5m_tokens, cache_write_1h_tokens, idle_gap_ms,
            prefix_sha256, peak_context_tokens, started_at, tokens_observed, initiator_kind,
            provisional, team_key
        ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?17, ?18, ?19, ?20, ?21, ?22, ?23, ?24, ?25, ?26, ?27, ?28, ?29, ?30)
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
            tokens_observed = excluded.tokens_observed,
            provisional = excluded.provisional,
            team_key = COALESCE(usage_ledger.team_key, excluded.team_key)",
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
            i64::from(input.stage.is_provisional()),
            team_key,
        ],
    )?;
    if let Some(key) = team_key {
        claim_usage_of_turn_on_conn(conn, session_id, turn_id, &key)?;
    }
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
    let Some(mut usage) = usage else {
        return Ok(());
    };
    let row = LedgerRow::load(tx, &usage)?;
    let is_confirmed = matches!(row, LedgerRow::Confirmed(_));
    if usage.stage == UsageStage::Running && is_confirmed {
        return Ok(());
    }
    let should_write = match &codex_cumulative {
        Some(ctx) => apply_codex_cumulative_delta(tx, &mut usage, ctx, row)?,
        None => {
            usage.set_cells(row.larger_until_over(usage.stage, usage.cells()));
            true
        }
    };
    if should_write {
        record_turn_usage_on_conn(tx, &usage)?;
    }
    Ok(())
}

pub fn usage_open_turn_key_prefix(session_id: Option<&str>) -> String {
    match session_id {
        Some(session_id) => format!("usage_open_turn:{session_id}:"),
        None => "usage_open_turn:".to_string(),
    }
}

pub fn usage_open_turn_key(session_id: &str, turn_id: &str) -> String {
    format!("{}{turn_id}", usage_open_turn_key_prefix(Some(session_id)))
}

pub fn move_running_usage_on_conn(
    tx: &Connection,
    session_id: &str,
    from_turn_id: &str,
    to_turn_id: &str,
) -> Result<(), DbError> {
    tx.execute(
        "UPDATE OR REPLACE usage_ledger SET turn_id = ?3
         WHERE session_id = ?1 AND turn_id = ?2 AND provisional = 1",
        params![session_id, from_turn_id, to_turn_id],
    )?;
    tx.execute(
        "UPDATE OR REPLACE desk_flags SET key = ?2 WHERE key = ?1",
        params![
            usage_open_turn_key(session_id, from_turn_id),
            usage_open_turn_key(session_id, to_turn_id)
        ],
    )?;
    for field in ["$.lastTurnId", "$.missingTurnId"] {
        tx.execute(
            "UPDATE desk_flags SET value = json_set(value, ?4, ?3)
             WHERE substr(key, 1, length(?1)) = ?1
               AND json_valid(value)
               AND json_extract(value, ?4) = ?2",
            params![
                codex_thread_key_prefix(session_id),
                from_turn_id,
                to_turn_id,
                field
            ],
        )?;
    }
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RecoveredUsage {
    AtLeast(TokenCells),
    Threads {
        totals: Vec<ThreadTotal>,
        turn: Option<TokenCells>,
    },
}

pub fn recover_cut_turn_usage_on_conn(
    tx: &Connection,
    mut turn: RecordTurnUsageInput,
    recovered: &RecoveredUsage,
) -> Result<(), DbError> {
    turn.stage = UsageStage::Cut;
    let row = LedgerRow::load(tx, &turn)?;
    if matches!(row, LedgerRow::Confirmed(_)) {
        return Ok(());
    }
    let counted = row.cells().unwrap_or_default();
    let cells = match recovered {
        RecoveredUsage::AtLeast(cells) => {
            if cells.total() > counted.total() {
                *cells
            } else {
                counted
            }
        }
        RecoveredUsage::Threads {
            totals,
            turn: whole,
        } => {
            let mut sum = counted;
            for thread in totals {
                sum = sum.plus(advance_codex_thread(tx, &turn, thread)?.grown);
            }
            whole.unwrap_or(sum)
        }
    };
    if cells.total() == 0 {
        return Ok(());
    }
    if row == LedgerRow::Absent {
        turn.set_cells(cells);
        turn.cache_write_1h_tokens = Some(cells.cache_write_1h_tokens);
        return record_turn_usage_on_conn(tx, &turn);
    }
    let team_key = team_key_for_usage_on_conn(tx, turn.session_id.trim(), turn.turn_id.trim())?;
    tx.execute(
        "UPDATE usage_ledger
         SET team_key = COALESCE(team_key, ?9), input_tokens = ?3, output_tokens = ?4, cache_read_tokens = ?5,
             cache_write_tokens = ?6, cache_write_1h_tokens = ?7,
             cache_write_5m_tokens = CASE WHEN cache_write_5m_tokens + cache_write_1h_tokens > 0
                                          THEN MAX(?6 - ?7, 0) ELSE 0 END,
             reasoning_tokens = ?8, tokens_observed = 1
         WHERE session_id = ?1 AND turn_id = ?2",
        params![
            turn.session_id.trim(),
            turn.turn_id.trim(),
            cells.input_tokens,
            cells.output_tokens,
            cells.cache_read_tokens,
            cells.cache_write_tokens,
            cells.cache_write_1h_tokens,
            cells.reasoning_tokens,
            team_key,
        ],
    )?;
    if let Some(key) = team_key {
        claim_usage_of_turn_on_conn(tx, turn.session_id.trim(), turn.turn_id.trim(), &key)?;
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
