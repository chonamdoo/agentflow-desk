use chrono::{SecondsFormat, Utc};
use rusqlite::{Connection, OptionalExtension, Row, params};

use af_desk_db_core::{DbError, DbHandle, estop_epoch_on_conn, inspect_text_clean, with_write_tx};

use crate::direct_api_binding::direct_api_fixed_host;
use crate::write_usage::{RecordTurnUsageInput, UsageInitiatorKind, record_turn_usage_on_conn};

pub const MICRO_USD_PER_USD: i128 = 1_000_000;
pub const DIRECT_API_PRICING_UNAVAILABLE: &str = "direct_api_pricing_unavailable";
pub const DIRECT_API_BUDGET_UNAVAILABLE: &str = "direct_api_budget_unavailable";
pub const DIRECT_API_BUDGET_EXCEEDED: &str = "direct_api_budget_exceeded";
pub const DIRECT_API_CALL_CONFLICT: &str = "direct_api_call_conflict";
pub const DIRECT_API_SETTLEMENT_CONFLICT: &str = "direct_api_settlement_conflict";
pub const DIRECT_API_RELEASE_FORBIDDEN: &str = "direct_api_release_forbidden";
pub const DIRECT_API_INVALID_INPUT: &str = "direct_api_invalid_input";
pub const DIRECT_API_INVALID_BUDGET: &str = "invalid_direct_api_budget";
pub const DIRECT_API_BINDING_CHANGED: &str = "binding_changed";

const RESERVATION_SELECT_COLUMNS: &str = "\
    bot_id, turn_id, call_index, runtime, model, account_id, \
    binding_generation, key_generation, estop_epoch, rate_revision, \
    reserved_micro_usd, actual_micro_usd, status, release_reason, \
    input_tokens, cache_read_tokens, cache_write_tokens, output_tokens, reasoning_tokens, \
    created_at, updated_at";

const BUDGET_SELECT_COLUMNS: &str = "\
    bot_id, cap_micro_usd, active, budget_locked, revision, updated_at";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DirectApiCallId {
    pub bot_id: String,
    pub turn_id: String,
    pub call_index: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DirectApiCallStatus {
    Reserved,
    Settled,
    Released,
    UnknownOutcome,
}

impl DirectApiCallStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Reserved => "RESERVED",
            Self::Settled => "SETTLED",
            Self::Released => "RELEASED",
            Self::UnknownOutcome => "UNKNOWN_OUTCOME",
        }
    }

    fn parse(raw: &str) -> Result<Self, DbError> {
        match raw {
            "RESERVED" => Ok(Self::Reserved),
            "SETTLED" => Ok(Self::Settled),
            "RELEASED" => Ok(Self::Released),
            "UNKNOWN_OUTCOME" => Ok(Self::UnknownOutcome),
            other => Err(DbError::Conflict {
                code: DIRECT_API_CALL_CONFLICT,
                message: format!("Unknown direct API reservation status '{other}'"),
            }),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DirectApiReleaseReason {
    NeverAttempted,
}

impl DirectApiReleaseReason {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::NeverAttempted => "never_attempted",
        }
    }

    fn parse(raw: &str) -> Result<Self, DbError> {
        match raw {
            "never_attempted" => Ok(Self::NeverAttempted),
            other => Err(DbError::Conflict {
                code: DIRECT_API_RELEASE_FORBIDDEN,
                message: format!("Unknown direct API release reason '{other}'"),
            }),
        }
    }
}

pub const SHORT_CONTEXT_MAX_INPUT_TOKENS: i64 = 272_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CacheWriteByTtl {
    pub ttl_30m: i64,
    pub ttl_12h: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DirectApiTokenUsage {
    pub input_tokens: i64,
    pub cache_read_tokens: i64,
    pub cache_write_tokens: i64,
    pub cache_write_tokens_by_ttl: Option<CacheWriteByTtl>,
    pub output_tokens: i64,
    pub reasoning_tokens: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DirectApiTokenRates {
    pub rate_revision: i64,
    pub input_micro_usd_per_m: i64,
    pub cache_read_micro_usd_per_m: i64,
    pub cache_write_micro_usd_per_m: i64,
    pub cache_write_micro_usd_per_m_by_ttl: Option<CacheWriteByTtl>,
    pub output_micro_usd_per_m: i64,
    pub reasoning_micro_usd_per_m: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DirectApiReservation {
    pub id: DirectApiCallId,
    pub runtime: String,
    pub model: String,
    pub account_id: String,
    pub binding_generation: i64,
    pub key_generation: i64,
    pub estop_epoch: i64,
    pub rate_revision: i64,
    pub reserved_micro_usd: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DirectApiSettlement {
    pub usage: DirectApiTokenUsage,
    pub rates: DirectApiTokenRates,
    pub thread_id: Option<String>,
    pub project_id: Option<String>,
    pub initiator_kind: UsageInitiatorKind,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DirectApiCallRecord {
    pub id: DirectApiCallId,
    pub runtime: String,
    pub model: String,
    pub account_id: String,
    pub binding_generation: i64,
    pub key_generation: i64,
    pub estop_epoch: i64,
    pub rate_revision: i64,
    pub reserved_micro_usd: i64,
    pub actual_micro_usd: Option<i64>,
    pub status: DirectApiCallStatus,
    pub release_reason: Option<DirectApiReleaseReason>,
    pub input_tokens: Option<i64>,
    pub cache_read_tokens: Option<i64>,
    pub cache_write_tokens: Option<i64>,
    pub output_tokens: Option<i64>,
    pub reasoning_tokens: Option<i64>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, PartialEq, Eq)]
pub struct DirectApiSendPermit {
    id: DirectApiCallId,
}

impl DirectApiSendPermit {
    pub fn call_id(&self) -> &DirectApiCallId {
        &self.id
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum DirectApiReserveOutcome {
    Fresh(DirectApiSendPermit),
    Existing(Box<DirectApiCallRecord>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DirectApiSettleOutcome {
    Settled(DirectApiCallRecord),
    OverrunLocked(DirectApiCallRecord),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DirectApiBudgetSnapshot {
    pub bot_id: String,
    pub cap_micro_usd: i64,
    pub active: bool,
    pub budget_locked: bool,
    pub revision: i64,
    pub reserved_micro_usd: i64,
    pub unknown_micro_usd: i64,
    pub settled_micro_usd: i64,
    pub remaining_micro_usd: i64,
    pub updated_at: String,
}

pub trait DirectApiCallLedger {
    fn compute_direct_api_charge_micro_usd(
        usage: &DirectApiTokenUsage,
        rates: &DirectApiTokenRates,
    ) -> Result<i64, DbError>;

    fn reserve_direct_api_call(
        &self,
        request: &DirectApiReservation,
    ) -> Result<DirectApiReserveOutcome, DbError>;

    fn settle_direct_api_call(
        &self,
        id: &DirectApiCallId,
        settlement: &DirectApiSettlement,
    ) -> Result<DirectApiSettleOutcome, DbError>;

    fn release_direct_api_call(
        &self,
        id: &DirectApiCallId,
        reason: DirectApiReleaseReason,
    ) -> Result<DirectApiCallRecord, DbError>;

    fn mark_direct_api_call_unknown(
        &self,
        id: &DirectApiCallId,
    ) -> Result<DirectApiCallRecord, DbError>;

    fn reconcile_direct_api_calls_on_boot(&self) -> Result<usize, DbError>;

    fn direct_api_call(&self, id: &DirectApiCallId)
    -> Result<Option<DirectApiCallRecord>, DbError>;

    fn direct_api_budget(&self, bot_id: &str) -> Result<DirectApiBudgetSnapshot, DbError>;

    fn set_direct_api_budget(
        &self,
        bot_id: &str,
        cap_micro_usd: i64,
        active: bool,
        expected_revision: i64,
    ) -> Result<DirectApiBudgetSnapshot, DbError>;
}

struct StoredBudgetRow {
    bot_id: String,
    cap_micro_usd: i64,
    active: bool,
    budget_locked: bool,
    revision: i64,
    updated_at: String,
}

struct BudgetTotals {
    reserved: i128,
    unknown: i128,
    settled: i128,
}

impl BudgetTotals {
    fn committed(&self) -> Result<i128, DbError> {
        self.reserved
            .checked_add(self.unknown)
            .and_then(|v| v.checked_add(self.settled))
            .ok_or_else(|| pricing_error("direct API budget commitment overflowed i128"))
    }
}

fn now_rfc3339() -> String {
    Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true)
}

fn invalid_input(message: impl Into<String>) -> DbError {
    DbError::InvalidInput {
        code: DIRECT_API_INVALID_INPUT,
        message: message.into(),
    }
}

fn pricing_error(message: impl Into<String>) -> DbError {
    DbError::InvalidInput {
        code: DIRECT_API_PRICING_UNAVAILABLE,
        message: message.into(),
    }
}

fn checked_token_term(tokens: i64, rate: i64, label: &str) -> Result<i128, DbError> {
    if tokens < 0 {
        return Err(pricing_error(format!(
            "{label} tokens must be non-negative"
        )));
    }
    if rate < 0 {
        return Err(pricing_error(format!("{label} rate must be non-negative")));
    }
    i128::from(tokens)
        .checked_mul(i128::from(rate))
        .ok_or_else(|| pricing_error(format!("{label} charge multiplication overflowed")))
}

fn compute_charge_micro_usd(
    usage: &DirectApiTokenUsage,
    rates: &DirectApiTokenRates,
) -> Result<i64, DbError> {
    if rates.rate_revision <= 0 {
        return Err(pricing_error("rate_revision must be positive"));
    }
    let mut numerator = match rates.cache_write_micro_usd_per_m_by_ttl {
        Some(prices) => {
            let counts = usage
                .cache_write_tokens_by_ttl
                .ok_or_else(|| pricing_error("missing cache write breakdown"))?;
            if prices.ttl_30m <= 0
                || prices.ttl_12h <= 0
                || counts.ttl_30m.checked_add(counts.ttl_12h) != Some(usage.cache_write_tokens)
                || usage
                    .input_tokens
                    .checked_add(usage.cache_read_tokens)
                    .and_then(|n| n.checked_add(usage.cache_write_tokens))
                    .is_none_or(|n| n > SHORT_CONTEXT_MAX_INPUT_TOKENS)
            {
                return Err(pricing_error(
                    "invalid cache write rates, breakdown or context length",
                ));
            }
            checked_token_term(counts.ttl_30m, prices.ttl_30m, "cache_write_30m")?
                .checked_add(checked_token_term(
                    counts.ttl_12h,
                    prices.ttl_12h,
                    "cache_write_12h",
                )?)
                .ok_or_else(|| pricing_error("direct API charge sum overflowed"))?
        }
        None => checked_token_term(
            usage.cache_write_tokens,
            rates.cache_write_micro_usd_per_m,
            "cache_write",
        )?,
    };
    let pairs = [
        (usage.input_tokens, rates.input_micro_usd_per_m, "input"),
        (
            usage.cache_read_tokens,
            rates.cache_read_micro_usd_per_m,
            "cache_read",
        ),
        (usage.output_tokens, rates.output_micro_usd_per_m, "output"),
        (
            usage.reasoning_tokens,
            rates.reasoning_micro_usd_per_m,
            "reasoning",
        ),
    ];
    for (tokens, rate, label) in pairs {
        let term = checked_token_term(tokens, rate, label)?;
        numerator = numerator
            .checked_add(term)
            .ok_or_else(|| pricing_error("direct API charge sum overflowed"))?;
    }
    let quotient = numerator / MICRO_USD_PER_USD;
    let remainder = numerator % MICRO_USD_PER_USD;
    let rounded = if remainder != 0 {
        quotient
            .checked_add(1)
            .ok_or_else(|| pricing_error("direct API charge rounding overflowed"))?
    } else {
        quotient
    };
    i64::try_from(rounded).map_err(|_| pricing_error("direct API charge overflowed i64 micro_usd"))
}

fn validate_non_empty_clean(raw: &str, field: &str) -> Result<String, DbError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(invalid_input(format!("{field} must be non-empty")));
    }
    inspect_text_clean(trimmed)?;
    Ok(trimmed.to_string())
}

fn validate_call_id(id: &DirectApiCallId) -> Result<(String, String, i64), DbError> {
    let bot_id = validate_non_empty_clean(&id.bot_id, "bot_id")?;
    let turn_id = validate_non_empty_clean(&id.turn_id, "turn_id")?;
    Ok((bot_id, turn_id, i64::from(id.call_index)))
}

fn invalid_budget(message: impl Into<String>) -> DbError {
    DbError::InvalidInput {
        code: DIRECT_API_INVALID_BUDGET,
        message: message.into(),
    }
}

fn validate_usage(usage: &DirectApiTokenUsage) -> Result<(), DbError> {
    let mut total: i64 = 0;
    for (val, label) in [
        (usage.input_tokens, "input_tokens"),
        (usage.cache_read_tokens, "cache_read_tokens"),
        (usage.cache_write_tokens, "cache_write_tokens"),
        (usage.output_tokens, "output_tokens"),
        (usage.reasoning_tokens, "reasoning_tokens"),
    ] {
        if val < 0 {
            return Err(pricing_error(format!("{label} must be non-negative")));
        }
        total = total
            .checked_add(val)
            .ok_or_else(|| pricing_error("direct API token count sum overflowed i64"))?;
    }
    Ok(())
}

fn validate_reservation(request: &DirectApiReservation) -> Result<DirectApiReservation, DbError> {
    let (bot_id, turn_id, _) = validate_call_id(&request.id)?;
    let runtime = validate_non_empty_clean(&request.runtime, "runtime")?;
    if direct_api_fixed_host(&runtime).is_none() {
        return Err(invalid_input(format!(
            "runtime '{runtime}' is not a canonical direct API runtime"
        )));
    }
    let model = validate_non_empty_clean(&request.model, "model")?;
    if model.eq_ignore_ascii_case("default") {
        return Err(invalid_input("model must be explicit and not 'default'"));
    }
    let account_id = validate_non_empty_clean(&request.account_id, "account_id")?;
    if account_id.len() > 63 {
        return Err(invalid_input("account_id must be at most 63 bytes"));
    }
    if request.binding_generation <= 0 {
        return Err(invalid_input("binding_generation must be positive"));
    }
    if request.key_generation <= 0 {
        return Err(invalid_input("key_generation must be positive"));
    }
    if request.estop_epoch < 0 {
        return Err(invalid_input("estop_epoch must be non-negative"));
    }
    if request.rate_revision <= 0 {
        return Err(pricing_error("rate_revision must be positive"));
    }
    if request.reserved_micro_usd <= 0 {
        return Err(pricing_error("reserved_micro_usd must be positive"));
    }
    Ok(DirectApiReservation {
        id: DirectApiCallId {
            bot_id,
            turn_id,
            call_index: request.id.call_index,
        },
        runtime,
        model,
        account_id,
        binding_generation: request.binding_generation,
        key_generation: request.key_generation,
        estop_epoch: request.estop_epoch,
        rate_revision: request.rate_revision,
        reserved_micro_usd: request.reserved_micro_usd,
    })
}

fn resolve_canonical_bot_id(conn: &Connection, bot_id_or_slug: &str) -> Result<String, DbError> {
    let found: Option<String> = conn
        .query_row(
            "SELECT bot_id FROM bots WHERE bot_id = ?1 OR slug = ?1 \
             ORDER BY bot_id = ?1 DESC LIMIT 1",
            [bot_id_or_slug],
            |r| r.get(0),
        )
        .optional()?;
    Ok(found.unwrap_or_else(|| bot_id_or_slug.to_string()))
}

fn resolve_existing_bot_id(conn: &Connection, bot_id_or_slug: &str) -> Result<String, DbError> {
    conn.query_row(
        "SELECT bot_id FROM bots WHERE bot_id = ?1 OR slug = ?1 \
         ORDER BY bot_id = ?1 DESC LIMIT 1",
        [bot_id_or_slug],
        |r| r.get(0),
    )
    .optional()?
    .ok_or_else(|| DbError::NotFound {
        code: "bot_not_found",
        message: format!("Bot {bot_id_or_slug} not found"),
    })
}

fn map_reservation_row(row: &Row<'_>) -> Result<DirectApiCallRecord, DbError> {
    let call_index_raw: i64 = row.get(2)?;
    let call_index = u32::try_from(call_index_raw).map_err(|_| DbError::Conflict {
        code: DIRECT_API_CALL_CONFLICT,
        message: format!("Invalid stored call_index {call_index_raw}"),
    })?;
    let status_raw: String = row.get(12)?;
    let release_raw: Option<String> = row.get(13)?;
    let status = DirectApiCallStatus::parse(&status_raw)?;
    let release_reason = release_raw
        .as_deref()
        .map(DirectApiReleaseReason::parse)
        .transpose()?;
    Ok(DirectApiCallRecord {
        id: DirectApiCallId {
            bot_id: row.get(0)?,
            turn_id: row.get(1)?,
            call_index,
        },
        runtime: row.get(3)?,
        model: row.get(4)?,
        account_id: row.get(5)?,
        binding_generation: row.get(6)?,
        key_generation: row.get(7)?,
        estop_epoch: row.get(8)?,
        rate_revision: row.get(9)?,
        reserved_micro_usd: row.get(10)?,
        actual_micro_usd: row.get(11)?,
        status,
        release_reason,
        input_tokens: row.get(14)?,
        cache_read_tokens: row.get(15)?,
        cache_write_tokens: row.get(16)?,
        output_tokens: row.get(17)?,
        reasoning_tokens: row.get(18)?,
        created_at: row.get(19)?,
        updated_at: row.get(20)?,
    })
}

fn load_call_on_conn(
    conn: &Connection,
    bot_id: &str,
    turn_id: &str,
    call_index: i64,
) -> Result<Option<DirectApiCallRecord>, DbError> {
    let sql = format!(
        "SELECT {RESERVATION_SELECT_COLUMNS} FROM direct_api_call_reservations \
         WHERE bot_id = ?1 AND turn_id = ?2 AND call_index = ?3 LIMIT 1"
    );
    let mut stmt = conn.prepare(&sql)?;
    let mut rows = stmt.query(params![bot_id, turn_id, call_index])?;
    match rows.next()? {
        Some(row) => Ok(Some(map_reservation_row(row)?)),
        None => Ok(None),
    }
}

fn load_budget_on_conn(
    conn: &Connection,
    bot_id: &str,
) -> Result<Option<StoredBudgetRow>, DbError> {
    let sql =
        format!("SELECT {BUDGET_SELECT_COLUMNS} FROM direct_api_budgets WHERE bot_id = ?1 LIMIT 1");
    conn.query_row(&sql, [bot_id], |row| {
        let active_raw: i64 = row.get(2)?;
        let locked_raw: i64 = row.get(3)?;
        Ok(StoredBudgetRow {
            bot_id: row.get(0)?,
            cap_micro_usd: row.get(1)?,
            active: active_raw != 0,
            budget_locked: locked_raw != 0,
            revision: row.get(4)?,
            updated_at: row.get(5)?,
        })
    })
    .optional()
    .map_err(Into::into)
}

fn load_budget_totals_on_conn(conn: &Connection, bot_id: &str) -> Result<BudgetTotals, DbError> {
    let mut stmt = conn.prepare(
        "SELECT status, reserved_micro_usd, actual_micro_usd \
         FROM direct_api_call_reservations \
         WHERE bot_id = ?1 AND status IN ('RESERVED', 'UNKNOWN_OUTCOME', 'SETTLED')",
    )?;
    let rows = stmt.query_map([bot_id], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, i64>(1)?,
            row.get::<_, Option<i64>>(2)?,
        ))
    })?;
    let mut reserved: i128 = 0;
    let mut unknown: i128 = 0;
    let mut settled: i128 = 0;
    for row in rows {
        let (status, reserved_val, actual_val) = row?;
        match status.as_str() {
            "RESERVED" => {
                reserved = reserved
                    .checked_add(i128::from(reserved_val))
                    .ok_or_else(|| pricing_error("reserved budget sum overflowed"))?;
            }
            "UNKNOWN_OUTCOME" => {
                unknown = unknown
                    .checked_add(i128::from(reserved_val))
                    .ok_or_else(|| pricing_error("unknown budget sum overflowed"))?;
            }
            "SETTLED" => {
                let actual = actual_val.ok_or_else(|| DbError::Conflict {
                    code: DIRECT_API_SETTLEMENT_CONFLICT,
                    message: "SETTLED row missing actual_micro_usd".to_string(),
                })?;
                settled = settled
                    .checked_add(i128::from(actual))
                    .ok_or_else(|| pricing_error("settled budget sum overflowed"))?;
            }
            _ => {}
        }
    }
    Ok(BudgetTotals {
        reserved,
        unknown,
        settled,
    })
}

fn build_budget_snapshot(
    budget: StoredBudgetRow,
    totals: BudgetTotals,
) -> Result<DirectApiBudgetSnapshot, DbError> {
    let committed = totals.committed()?;
    let remaining_i128 = i128::from(budget.cap_micro_usd)
        .saturating_sub(committed)
        .max(0);
    let reserved_micro_usd =
        i64::try_from(totals.reserved).map_err(|_| pricing_error("reserved sum overflowed i64"))?;
    let unknown_micro_usd =
        i64::try_from(totals.unknown).map_err(|_| pricing_error("unknown sum overflowed i64"))?;
    let settled_micro_usd =
        i64::try_from(totals.settled).map_err(|_| pricing_error("settled sum overflowed i64"))?;
    let remaining_micro_usd = i64::try_from(remaining_i128)
        .map_err(|_| pricing_error("remaining balance overflowed i64"))?;
    Ok(DirectApiBudgetSnapshot {
        bot_id: budget.bot_id,
        cap_micro_usd: budget.cap_micro_usd,
        active: budget.active,
        budget_locked: budget.budget_locked,
        revision: budget.revision,
        reserved_micro_usd,
        unknown_micro_usd,
        settled_micro_usd,
        remaining_micro_usd,
        updated_at: budget.updated_at,
    })
}

fn matches_turn_pin(existing: &DirectApiCallRecord, req: &DirectApiReservation) -> bool {
    existing.runtime == req.runtime
        && existing.model == req.model
        && existing.account_id == req.account_id
        && existing.binding_generation == req.binding_generation
        && existing.key_generation == req.key_generation
        && existing.estop_epoch == req.estop_epoch
        && existing.rate_revision == req.rate_revision
}

fn matches_immutable_reservation(
    existing: &DirectApiCallRecord,
    req: &DirectApiReservation,
) -> bool {
    matches_turn_pin(existing, req) && existing.reserved_micro_usd == req.reserved_micro_usd
}

fn matches_settlement(
    existing: &DirectApiCallRecord,
    actual_micro_usd: i64,
    usage: &DirectApiTokenUsage,
) -> bool {
    existing.actual_micro_usd == Some(actual_micro_usd)
        && existing.input_tokens == Some(usage.input_tokens)
        && existing.cache_read_tokens == Some(usage.cache_read_tokens)
        && existing.cache_write_tokens == Some(usage.cache_write_tokens)
        && existing.output_tokens == Some(usage.output_tokens)
        && existing.reasoning_tokens == Some(usage.reasoning_tokens)
}

impl DirectApiCallLedger for DbHandle {
    fn compute_direct_api_charge_micro_usd(
        usage: &DirectApiTokenUsage,
        rates: &DirectApiTokenRates,
    ) -> Result<i64, DbError> {
        compute_charge_micro_usd(usage, rates)
    }

    fn reserve_direct_api_call(
        &self,
        request: &DirectApiReservation,
    ) -> Result<DirectApiReserveOutcome, DbError> {
        let req = validate_reservation(request)?;
        let now = now_rfc3339();
        let call_index_i64 = i64::from(req.id.call_index);
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let bot_id = resolve_canonical_bot_id(tx, &req.id.bot_id)?;
                if let Some(existing) = load_call_on_conn(tx, &bot_id, &req.id.turn_id, call_index_i64)? {
                    if matches_immutable_reservation(&existing, &req) {
                        return Ok(DirectApiReserveOutcome::Existing(Box::new(existing)));
                    }
                    return Err(DbError::Conflict {
                        code: DIRECT_API_CALL_CONFLICT,
                        message: format!(
                            "Reservation conflict for ({bot_id}, {}, {})",
                            req.id.turn_id, req.id.call_index
                        ),
                    });
                }
                let budget = load_budget_on_conn(tx, &bot_id)?.ok_or_else(|| DbError::Conflict {
                    code: DIRECT_API_BUDGET_UNAVAILABLE,
                    message: format!("Direct API budget is not configured for bot {bot_id}"),
                })?;
                if !budget.active {
                    return Err(DbError::Conflict {
                        code: DIRECT_API_BUDGET_UNAVAILABLE,
                        message: format!("Direct API budget is inactive for bot {bot_id}"),
                    });
                }
                if budget.budget_locked {
                    return Err(DbError::Conflict {
                        code: DIRECT_API_BUDGET_UNAVAILABLE,
                        message: format!("Direct API budget is locked for bot {bot_id}"),
                    });
                }
                let current_estop_epoch = estop_epoch_on_conn(tx)?;
                if req.estop_epoch != current_estop_epoch {
                    return Err(DbError::Conflict {
                        code: DIRECT_API_BINDING_CHANGED,
                        message: format!(
                            "Request estop_epoch {} does not match current epoch {}",
                            req.estop_epoch, current_estop_epoch
                        ),
                    });
                }
                if req.id.call_index > 0 {
                    let prev = load_call_on_conn(tx, &bot_id, &req.id.turn_id, call_index_i64 - 1)?
                        .ok_or_else(|| DbError::Conflict {
                            code: DIRECT_API_CALL_CONFLICT,
                            message: format!(
                                "Previous call_index {} must be SETTLED before reserving {}",
                                req.id.call_index - 1,
                                req.id.call_index
                            ),
                        })?;
                    if prev.status != DirectApiCallStatus::Settled {
                        return Err(DbError::Conflict {
                            code: DIRECT_API_CALL_CONFLICT,
                            message: format!(
                                "Previous call_index {} must be SETTLED before reserving {}",
                                req.id.call_index - 1,
                                req.id.call_index
                            ),
                        });
                    }
                    if !matches_turn_pin(&prev, &req) {
                        return Err(DbError::Conflict {
                            code: DIRECT_API_BINDING_CHANGED,
                            message: format!(
                                "Turn-pinned attributes changed between call_index {} and {}",
                                req.id.call_index - 1,
                                req.id.call_index
                            ),
                        });
                    }
                }
                let totals = load_budget_totals_on_conn(tx, &bot_id)?;
                let next_total = totals
                    .committed()?
                    .checked_add(i128::from(req.reserved_micro_usd))
                    .ok_or_else(|| pricing_error("budget reservation sum overflowed i128"))?;
                if next_total > i128::from(budget.cap_micro_usd) {
                    return Err(DbError::Conflict {
                        code: DIRECT_API_BUDGET_EXCEEDED,
                        message: format!("Direct API budget exceeded for bot {bot_id}"),
                    });
                }
                tx.execute(
                    "INSERT INTO direct_api_call_reservations ( \
                        bot_id, turn_id, call_index, runtime, model, account_id, \
                        binding_generation, key_generation, estop_epoch, rate_revision, \
                        reserved_micro_usd, actual_micro_usd, status, release_reason, \
                        input_tokens, cache_read_tokens, cache_write_tokens, output_tokens, reasoning_tokens, \
                        created_at, updated_at \
                     ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, NULL, 'RESERVED', NULL, NULL, NULL, NULL, NULL, NULL, ?12, ?12)",
                    params![
                        bot_id,
                        req.id.turn_id,
                        call_index_i64,
                        req.runtime,
                        req.model,
                        req.account_id,
                        req.binding_generation,
                        req.key_generation,
                        req.estop_epoch,
                        req.rate_revision,
                        req.reserved_micro_usd,
                        now,
                    ],
                )?;
                Ok(DirectApiReserveOutcome::Fresh(DirectApiSendPermit {
                    id: DirectApiCallId {
                        bot_id,
                        turn_id: req.id.turn_id,
                        call_index: req.id.call_index,
                    },
                }))
            })
        })
    }

    fn settle_direct_api_call(
        &self,
        id: &DirectApiCallId,
        settlement: &DirectApiSettlement,
    ) -> Result<DirectApiSettleOutcome, DbError> {
        let (raw_bot_id, turn_id, call_index_i64) = validate_call_id(id)?;
        validate_usage(&settlement.usage)?;
        let actual_micro_usd = compute_charge_micro_usd(&settlement.usage, &settlement.rates)?;
        let now = now_rfc3339();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let bot_id = resolve_canonical_bot_id(tx, &raw_bot_id)?;
                let existing = load_call_on_conn(tx, &bot_id, &turn_id, call_index_i64)?
                    .ok_or_else(|| DbError::NotFound {
                        code: DIRECT_API_CALL_CONFLICT,
                        message: format!(
                            "Direct API reservation ({bot_id}, {turn_id}, {}) not found",
                            id.call_index
                        ),
                    })?;
                if settlement.rates.rate_revision != existing.rate_revision {
                    return Err(DbError::Conflict {
                        code: DIRECT_API_SETTLEMENT_CONFLICT,
                        message: format!(
                            "Settlement rate_revision {} does not match reserved {}",
                            settlement.rates.rate_revision, existing.rate_revision
                        ),
                    });
                }
                if existing.status == DirectApiCallStatus::Settled {
                    if matches_settlement(&existing, actual_micro_usd, &settlement.usage) {
                        return Ok(DirectApiSettleOutcome::Settled(existing));
                    }
                    return Err(DbError::Conflict {
                        code: DIRECT_API_SETTLEMENT_CONFLICT,
                        message: format!(
                            "Conflicting settlement for ({bot_id}, {turn_id}, {})",
                            id.call_index
                        ),
                    });
                }
                if existing.status != DirectApiCallStatus::Reserved {
                    return Err(DbError::Conflict {
                        code: DIRECT_API_SETTLEMENT_CONFLICT,
                        message: format!(
                            "Cannot settle call in status {}",
                            existing.status.as_str()
                        ),
                    });
                }
                if actual_micro_usd > existing.reserved_micro_usd {
                    let changed = tx.execute(
                        "UPDATE direct_api_call_reservations \
                         SET status = 'UNKNOWN_OUTCOME', actual_micro_usd = ?4, \
                             input_tokens = ?5, cache_read_tokens = ?6, cache_write_tokens = ?7, \
                             output_tokens = ?8, reasoning_tokens = ?9, updated_at = ?10 \
                         WHERE bot_id = ?1 AND turn_id = ?2 AND call_index = ?3 AND status = 'RESERVED'",
                        params![
                            bot_id,
                            turn_id,
                            call_index_i64,
                            actual_micro_usd,
                            settlement.usage.input_tokens,
                            settlement.usage.cache_read_tokens,
                            settlement.usage.cache_write_tokens,
                            settlement.usage.output_tokens,
                            settlement.usage.reasoning_tokens,
                            now,
                        ],
                    )?;
                    if changed != 1 {
                        return Err(DbError::Conflict {
                            code: DIRECT_API_SETTLEMENT_CONFLICT,
                            message: "Reservation changed state during overrun handling"
                                .to_string(),
                        });
                    }
                    tx.execute(
                        "UPDATE direct_api_budgets SET budget_locked = 1, updated_at = ?2 \
                         WHERE bot_id = ?1",
                        params![bot_id, now],
                    )?;
                    let updated = load_call_on_conn(tx, &bot_id, &turn_id, call_index_i64)?
                        .ok_or_else(|| DbError::NotFound {
                            code: DIRECT_API_CALL_CONFLICT,
                            message: "Updated reservation disappeared".to_string(),
                        })?;
                    return Ok(DirectApiSettleOutcome::OverrunLocked(updated));
                }
                let changed = tx.execute(
                    "UPDATE direct_api_call_reservations \
                     SET status = 'SETTLED', actual_micro_usd = ?4, \
                         input_tokens = ?5, cache_read_tokens = ?6, cache_write_tokens = ?7, \
                         output_tokens = ?8, reasoning_tokens = ?9, updated_at = ?10 \
                     WHERE bot_id = ?1 AND turn_id = ?2 AND call_index = ?3 \
                       AND status = 'RESERVED' AND reserved_micro_usd >= ?4",
                    params![
                        bot_id,
                        turn_id,
                        call_index_i64,
                        actual_micro_usd,
                        settlement.usage.input_tokens,
                        settlement.usage.cache_read_tokens,
                        settlement.usage.cache_write_tokens,
                        settlement.usage.output_tokens,
                        settlement.usage.reasoning_tokens,
                        now,
                    ],
                )?;
                if changed != 1 {
                    return Err(DbError::Conflict {
                        code: DIRECT_API_SETTLEMENT_CONFLICT,
                        message: "Reservation could not be settled from RESERVED state"
                            .to_string(),
                    });
                }
                let updated = load_call_on_conn(tx, &bot_id, &turn_id, call_index_i64)?
                    .ok_or_else(|| DbError::NotFound {
                        code: DIRECT_API_CALL_CONFLICT,
                        message: "Settled reservation disappeared".to_string(),
                    })?;
                let session_id = format!("bot:{bot_id}");
                let ledger_turn_id = format!("{turn_id}:direct:{}", id.call_index);
                let thread_id = settlement
                    .thread_id
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(ToString::to_string)
                    .unwrap_or_else(|| session_id.clone());
                let usage_input = RecordTurnUsageInput {
                    session_id,
                    turn_id: ledger_turn_id,
                    thread_id,
                    project_id: settlement.project_id.clone(),
                    provider: updated.runtime.clone(),
                    account_id: Some(updated.account_id.clone()),
                    model: updated.model.clone(),
                    role: "bot".to_string(),
                    source: "direct_api".to_string(),
                    automation_id: None,
                    input_tokens: settlement.usage.input_tokens,
                    output_tokens: settlement.usage.output_tokens,
                    cache_read_tokens: settlement.usage.cache_read_tokens,
                    cache_write_tokens: settlement.usage.cache_write_tokens,
                    reasoning_tokens: settlement.usage.reasoning_tokens,
                    reported_cost_usd: None,
                    ts: Some(now),
                    turn_kind: Some("normal".to_string()),
                    api_request_count: Some(1),
                    last_context_tokens: None,
                    cache_write_5m_tokens: None,
                    cache_write_1h_tokens: None,
                    idle_gap_ms: None,
                    prefix_sha256: None,
                    peak_context_tokens: None,
                    started_at: None,
                    usage_observed: true,
                    initiator_kind: settlement.initiator_kind,
                    ..Default::default()
                };
                record_turn_usage_on_conn(tx, &usage_input)?;
                Ok(DirectApiSettleOutcome::Settled(updated))
            })
        })
    }

    fn release_direct_api_call(
        &self,
        id: &DirectApiCallId,
        reason: DirectApiReleaseReason,
    ) -> Result<DirectApiCallRecord, DbError> {
        let (raw_bot_id, turn_id, call_index_i64) = validate_call_id(id)?;
        let now = now_rfc3339();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let bot_id = resolve_canonical_bot_id(tx, &raw_bot_id)?;
                let changed = tx.execute(
                    "UPDATE direct_api_call_reservations \
                     SET status = 'RELEASED', release_reason = ?4, updated_at = ?5 \
                     WHERE bot_id = ?1 AND turn_id = ?2 AND call_index = ?3 AND status = 'RESERVED'",
                    params![bot_id, turn_id, call_index_i64, reason.as_str(), now],
                )?;
                let existing = load_call_on_conn(tx, &bot_id, &turn_id, call_index_i64)?
                    .ok_or_else(|| DbError::NotFound {
                        code: DIRECT_API_CALL_CONFLICT,
                        message: format!(
                            "Direct API reservation ({bot_id}, {turn_id}, {}) not found",
                            id.call_index
                        ),
                    })?;
                if changed == 1 {
                    return Ok(existing);
                }
                if existing.status == DirectApiCallStatus::Released
                    && existing.release_reason == Some(reason)
                {
                    return Ok(existing);
                }
                Err(DbError::Conflict {
                    code: DIRECT_API_RELEASE_FORBIDDEN,
                    message: format!(
                        "Cannot release direct API call in status {}",
                        existing.status.as_str()
                    ),
                })
            })
        })
    }

    fn mark_direct_api_call_unknown(
        &self,
        id: &DirectApiCallId,
    ) -> Result<DirectApiCallRecord, DbError> {
        let (raw_bot_id, turn_id, call_index_i64) = validate_call_id(id)?;
        let now = now_rfc3339();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let bot_id = resolve_canonical_bot_id(tx, &raw_bot_id)?;
                let changed = tx.execute(
                    "UPDATE direct_api_call_reservations \
                     SET status = 'UNKNOWN_OUTCOME', updated_at = ?4 \
                     WHERE bot_id = ?1 AND turn_id = ?2 AND call_index = ?3 AND status = 'RESERVED'",
                    params![bot_id, turn_id, call_index_i64, now],
                )?;
                let existing = load_call_on_conn(tx, &bot_id, &turn_id, call_index_i64)?
                    .ok_or_else(|| DbError::NotFound {
                        code: DIRECT_API_CALL_CONFLICT,
                        message: format!(
                            "Direct API reservation ({bot_id}, {turn_id}, {}) not found",
                            id.call_index
                        ),
                    })?;
                if changed == 1 || existing.status == DirectApiCallStatus::UnknownOutcome {
                    return Ok(existing);
                }
                Err(DbError::Conflict {
                    code: DIRECT_API_CALL_CONFLICT,
                    message: format!(
                        "Cannot mark direct API call unknown from status {}",
                        existing.status.as_str()
                    ),
                })
            })
        })
    }

    fn reconcile_direct_api_calls_on_boot(&self) -> Result<usize, DbError> {
        let now = now_rfc3339();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let changed = tx.execute(
                    "UPDATE direct_api_call_reservations \
                     SET status = 'UNKNOWN_OUTCOME', updated_at = ?1 \
                     WHERE status = 'RESERVED'",
                    params![now],
                )?;
                Ok(changed)
            })
        })
    }

    fn direct_api_call(
        &self,
        id: &DirectApiCallId,
    ) -> Result<Option<DirectApiCallRecord>, DbError> {
        let (raw_bot_id, turn_id, call_index_i64) = validate_call_id(id)?;
        self.with_conn(|conn| {
            let bot_id = resolve_canonical_bot_id(conn, &raw_bot_id)?;
            load_call_on_conn(conn, &bot_id, &turn_id, call_index_i64)
        })
    }

    fn direct_api_budget(&self, bot_id: &str) -> Result<DirectApiBudgetSnapshot, DbError> {
        let raw_bot_id = validate_non_empty_clean(bot_id, "bot_id")?;
        self.with_conn(|conn| {
            let canonical_id = resolve_canonical_bot_id(conn, &raw_bot_id)?;
            let budget =
                load_budget_on_conn(conn, &canonical_id)?.ok_or_else(|| DbError::NotFound {
                    code: DIRECT_API_BUDGET_UNAVAILABLE,
                    message: format!("Direct API budget is not configured for bot {canonical_id}"),
                })?;
            let totals = load_budget_totals_on_conn(conn, &canonical_id)?;
            build_budget_snapshot(budget, totals)
        })
    }

    fn set_direct_api_budget(
        &self,
        bot_id: &str,
        cap_micro_usd: i64,
        active: bool,
        expected_revision: i64,
    ) -> Result<DirectApiBudgetSnapshot, DbError> {
        let raw_bot_id = validate_non_empty_clean(bot_id, "bot_id")?;
        if cap_micro_usd < 0 {
            return Err(invalid_budget("cap_micro_usd must be non-negative"));
        }
        if expected_revision < 0 {
            return Err(invalid_budget("expected_revision must be non-negative"));
        }
        let now = now_rfc3339();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let canonical_id = resolve_existing_bot_id(tx, &raw_bot_id)?;
                let existing = load_budget_on_conn(tx, &canonical_id)?;
                let totals = load_budget_totals_on_conn(tx, &canonical_id)?;
                let committed = totals.committed()?;
                if i128::from(cap_micro_usd) < committed {
                    return Err(DbError::Conflict {
                        code: DIRECT_API_BUDGET_EXCEEDED,
                        message: format!(
                            "cap_micro_usd {cap_micro_usd} is below committed total {committed}"
                        ),
                    });
                }
                let stored = match (existing, expected_revision) {
                    (None, 0) => {
                        tx.execute(
                            "INSERT INTO direct_api_budgets ( \
                                bot_id, cap_micro_usd, active, budget_locked, revision, updated_at \
                             ) VALUES (?1, ?2, ?3, 0, 1, ?4)",
                            params![canonical_id, cap_micro_usd, i64::from(active), now],
                        )?;
                        StoredBudgetRow {
                            bot_id: canonical_id,
                            cap_micro_usd,
                            active,
                            budget_locked: false,
                            revision: 1,
                            updated_at: now,
                        }
                    }
                    (Some(row), rev) if row.revision == rev => {
                        let next_rev =
                            row.revision
                                .checked_add(1)
                                .ok_or_else(|| DbError::Conflict {
                                    code: DIRECT_API_BUDGET_UNAVAILABLE,
                                    message: "Budget revision overflow".to_string(),
                                })?;
                        tx.execute(
                            "UPDATE direct_api_budgets \
                             SET cap_micro_usd = ?2, active = ?3, revision = ?4, updated_at = ?5 \
                             WHERE bot_id = ?1 AND revision = ?6",
                            params![
                                canonical_id,
                                cap_micro_usd,
                                i64::from(active),
                                next_rev,
                                now,
                                rev,
                            ],
                        )?;
                        StoredBudgetRow {
                            bot_id: canonical_id,
                            cap_micro_usd,
                            active,
                            budget_locked: row.budget_locked,
                            revision: next_rev,
                            updated_at: now,
                        }
                    }
                    _ => {
                        return Err(DbError::Conflict {
                            code: DIRECT_API_BUDGET_UNAVAILABLE,
                            message: "Direct API budget revision conflict".to_string(),
                        });
                    }
                };
                build_budget_snapshot(stored, totals)
            })
        })
    }
}
