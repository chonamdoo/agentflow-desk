use std::collections::BTreeSet;
use std::fmt;

use serde::{Deserialize, Serialize};

use crate::policy::normalize_provider_key;

pub const BOT_COMPACTION_RECENT_MESSAGES: usize = 20;
pub const BOT_COMPACTION_THRESHOLD_PERCENT: u8 = 75;
pub const DEFAULT_BOT_CONTEXT_WINDOW_TOKENS: i64 = 200_000;
pub const BOT_COMPACTION_TOKEN_THRESHOLD: i64 = DEFAULT_BOT_CONTEXT_WINDOW_TOKENS * 3 / 4;

pub fn provider_supports_isolated_bot_resume(provider: &str) -> bool {
    crate::providers::ProviderId::resolve(provider)
        .is_some_and(|id| id.registration().supports_isolated_bot_resume)
}

pub fn bot_compaction_token_threshold_for_window(context_window_tokens: i64) -> i64 {
    if context_window_tokens <= 0 {
        return BOT_COMPACTION_TOKEN_THRESHOLD;
    }
    context_window_tokens - context_window_tokens / 4
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionCompactionPolicySummary {
    pub owner: String,
    pub source: String,
    pub inherited_from: Option<String>,
    pub threshold_percent: Option<u8>,
    pub threshold_tokens: Option<i64>,
    pub would_trigger: Option<bool>,
    #[serde(default)]
    pub recent_messages_window: Option<u32>,
    #[serde(default)]
    pub scope: Option<String>,
    #[serde(default)]
    pub conversation_id: Option<String>,
    pub auto_compact_count: u64,
    pub manual_compact_count: u64,
    pub total_compact_count: u64,
    #[serde(default)]
    pub desk_compact_count: u64,
    #[serde(default)]
    pub provider_compact_count: u64,
    #[serde(default)]
    pub count_status: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub idle: Option<SessionIdleCompactionSummary>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionIdleCompactionSummary {
    pub owner: String,
    pub source: String,
    pub min_used_percent: u8,
    pub min_used_tokens: Option<i64>,
    pub cache_lifetime_ms: Option<i64>,
    pub would_trigger: Option<bool>,
    pub blocked_reason: Option<String>,
    pub idle_compact_count: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionContextUsageSummary {
    pub model: Option<String>,
    pub usage_status: String,
    pub used_tokens: Option<i64>,
    pub remaining_tokens: Option<i64>,
    pub context_window_tokens: Option<i64>,
    pub used_percent: Option<f64>,
    pub compaction: SessionCompactionPolicySummary,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AfRunUsageRow {
    #[serde(default)]
    pub af_run: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub af_task: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_name: Option<String>,
    #[serde(default)]
    pub completed: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_state: Option<String>,
    #[serde(default)]
    pub input_tokens: i64,
    #[serde(default)]
    pub output_tokens: i64,
    #[serde(default)]
    pub cache_read_tokens: i64,
    #[serde(default)]
    pub cache_write_tokens: i64,
    #[serde(default)]
    pub reasoning_tokens: i64,
    #[serde(default)]
    pub total_tokens: i64,
    #[serde(default)]
    pub unknown_token_turns: i64,
    #[serde(default)]
    pub cost_usd: Option<f64>,
    #[serde(default)]
    pub known_cost_usd: f64,
    #[serde(default)]
    pub cost_status: String,
    #[serde(default)]
    pub estimated_cost_usd: f64,
    #[serde(default)]
    pub unpriced_turns: i64,
    #[serde(default)]
    pub turns: i64,
    #[serde(default)]
    pub sessions: i64,
    #[serde(default)]
    pub cache_hit_rate: Option<f64>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AfTaskUsageRow {
    #[serde(default)]
    pub af_run: String,
    #[serde(default)]
    pub af_task: String,
    #[serde(default)]
    pub af_runs: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_name: Option<String>,
    #[serde(default)]
    pub completed: bool,
    #[serde(default)]
    pub runs: i64,
    #[serde(default)]
    pub completed_runs: i64,
    #[serde(default)]
    pub input_tokens: i64,
    #[serde(default)]
    pub output_tokens: i64,
    #[serde(default)]
    pub cache_read_tokens: i64,
    #[serde(default)]
    pub cache_write_tokens: i64,
    #[serde(default)]
    pub reasoning_tokens: i64,
    #[serde(default)]
    pub total_tokens: i64,
    #[serde(default)]
    pub unknown_token_turns: i64,
    #[serde(default)]
    pub cost_usd: Option<f64>,
    #[serde(default)]
    pub known_cost_usd: f64,
    #[serde(default)]
    pub cost_status: String,
    #[serde(default)]
    pub estimated_cost_usd: f64,
    #[serde(default)]
    pub unpriced_turns: i64,
    #[serde(default)]
    pub turns: i64,
    #[serde(default)]
    pub sessions: i64,
    #[serde(default)]
    pub cache_hit_rate: Option<f64>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AfRunUsageSummary {
    #[serde(default)]
    pub total_runs: i64,
    #[serde(default)]
    pub completed_runs: i64,
    #[serde(default)]
    pub total_tasks: i64,
    #[serde(default)]
    pub completed_tasks: i64,
    #[serde(default)]
    pub total_tokens: i64,
    #[serde(default)]
    pub unknown_token_turns: i64,
    #[serde(default)]
    pub completed_run_tokens: i64,
    #[serde(default)]
    pub completed_task_tokens: i64,
    #[serde(default)]
    pub tokens_per_completed_run: Option<f64>,
    #[serde(default)]
    pub tokens_per_completed_task: Option<f64>,
    #[serde(default)]
    pub cost_usd: Option<f64>,
    #[serde(default)]
    pub known_cost_usd: f64,
    #[serde(default)]
    pub cost_status: String,
    #[serde(default)]
    pub estimated_cost_usd: f64,
    #[serde(default)]
    pub unpriced_turns: i64,
    #[serde(default)]
    pub turns: i64,
    #[serde(default)]
    pub sessions: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AfRunUsageBreakdown {
    #[serde(default)]
    pub runs: Vec<AfRunUsageRow>,
    #[serde(default)]
    pub tasks: Vec<AfTaskUsageRow>,
    #[serde(default)]
    pub summary: AfRunUsageSummary,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-gen", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum RateLimitWindowStatus {
    Ok,
    Warning,
    Limited,
    Restricted,
    Stale,
    Expired,
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-gen", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum RateLimitObservationSource {
    OfficialCli,
    RateLimitHeader,
    Synthetic,
    LegacyUnverified,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-gen", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum QuotaOrigin {
    Measured,
    Shared,
    Stale,
    Zero,
    Unknown,
}

impl QuotaOrigin {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Measured => "measured",
            Self::Shared => "shared",
            Self::Stale => "stale",
            Self::Zero => "zero",
            Self::Unknown => "unknown",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-gen", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum QuotaScope {
    Account,
    SharedHost,
    SharedAccountPool,
    Unknown,
}

impl QuotaScope {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Account => "account",
            Self::SharedHost => "shared_host",
            Self::SharedAccountPool => "shared_account_pool",
            Self::Unknown => "unknown",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-gen", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum UsageValidity {
    Fresh,
    Stale,
    Expired,
    Unavailable,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-gen", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum HeadroomEligibility {
    Eligible,
    Unknown,
    Blocked,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-gen", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum HeadroomReason {
    ProviderDisabled,
    NotSubscriptionCli,
    NotTracked,
    AccountSelectionRequired,
    AccountUnavailable,
    IdentityUnverified,
    LoginRequired,
    AuthGenerationMismatch,
    UnverifiedObservationSource,
    UsageUnavailable,
    UsageStale,
    UsageExpired,
    MissingResetTime,
    MissingMeasuredAt,
    Exhausted,
    ModelScopeUnknown,
    ManualOnly,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-gen", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum HeadroomState {
    Recommended,
    InsufficientData,
    Tie,
    Unavailable,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-gen", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum HeadroomQueryMode {
    NewTask,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-gen", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct NewTaskHeadroomQuery {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-gen", ts(optional))]
    pub headroom: Option<HeadroomQueryMode>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-gen", ts(optional))]
    pub project_id: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-gen", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct LimitingWindowSummary {
    pub limiting_window_id: Option<String>,
    pub limiting_remaining_percent: Option<f64>,
    pub limiting_resets_at: Option<String>,
    pub limiting_used_percent_at: Option<String>,
    pub earliest_resets_at: Option<String>,
    #[cfg_attr(feature = "ts-gen", ts(type = "number | null"))]
    pub auth_generation: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-gen", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct ProviderHeadroomCandidate {
    pub provider: String,
    pub eligibility: HeadroomEligibility,
    pub reason: Option<HeadroomReason>,
    pub limiting_window_id: Option<String>,
    pub limiting_remaining_percent: Option<f64>,
    pub limiting_resets_at: Option<String>,
    pub limiting_used_percent_at: Option<String>,
    pub earliest_resets_at: Option<String>,
    #[cfg_attr(feature = "ts-gen", ts(type = "number | null"))]
    pub auth_generation: Option<i64>,
    pub validity: UsageValidity,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-gen", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct NewTaskHeadroom {
    pub state: HeadroomState,
    pub evaluated_at: String,
    pub recommended_provider: Option<String>,
    pub candidates: Vec<ProviderHeadroomCandidate>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-gen", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct NewTaskHeadroomSelection {
    pub provider: String,
    pub limiting_window_id: String,
    pub limiting_used_percent_at: String,
    #[cfg_attr(feature = "ts-gen", ts(type = "number"))]
    pub auth_generation: i64,
    pub evaluated_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UsageHeadroomValidationError {
    EmptyField(&'static str),
    InvalidPercent(&'static str),
    InvalidTimestamp(&'static str),
    InvalidAuthGeneration(&'static str),
    MissingLimitingWindowId,
    UnexpectedLimitingFieldWithoutRemaining(&'static str),
    EligibleCandidateHasReason,
    IneligibleCandidateMissingReason,
    EligibleCandidateInvalidValidity,
    EligibleCandidateMissingField(&'static str),
    EligibleCandidateNotPositiveRemaining,
    DuplicateProvider(String),
    RecommendedRequiresAtLeastTwoEligible,
    RecommendedMissingProvider,
    RecommendedProviderNotEligible(String),
    RecommendedProviderNotHighest(String),
    RecommendedTopTied,
    TieRequiresTiedTopProviders,
    InsufficientDataHasEnoughEligible,
    UnexpectedRecommendedProvider,
}

impl UsageHeadroomValidationError {
    pub fn code(&self) -> &'static str {
        match self {
            Self::EmptyField(_) => "empty_field",
            Self::InvalidPercent(_) => "invalid_percent",
            Self::InvalidTimestamp(_) => "invalid_timestamp",
            Self::InvalidAuthGeneration(_) => "invalid_auth_generation",
            Self::MissingLimitingWindowId => "missing_limiting_window_id",
            Self::UnexpectedLimitingFieldWithoutRemaining(_) => {
                "unexpected_limiting_field_without_remaining"
            }
            Self::EligibleCandidateHasReason => "eligible_candidate_has_reason",
            Self::IneligibleCandidateMissingReason => "ineligible_candidate_missing_reason",
            Self::EligibleCandidateInvalidValidity => "eligible_candidate_invalid_validity",
            Self::EligibleCandidateMissingField(_) => "eligible_candidate_missing_field",
            Self::EligibleCandidateNotPositiveRemaining => {
                "eligible_candidate_not_positive_remaining"
            }
            Self::DuplicateProvider(_) => "duplicate_provider",
            Self::RecommendedRequiresAtLeastTwoEligible => {
                "recommended_requires_at_least_two_eligible"
            }
            Self::RecommendedMissingProvider => "recommended_missing_provider",
            Self::RecommendedProviderNotEligible(_) => "recommended_provider_not_eligible",
            Self::RecommendedProviderNotHighest(_) => "recommended_provider_not_highest",
            Self::RecommendedTopTied => "recommended_top_tied",
            Self::TieRequiresTiedTopProviders => "tie_requires_tied_top_providers",
            Self::InsufficientDataHasEnoughEligible => "insufficient_data_has_enough_eligible",
            Self::UnexpectedRecommendedProvider => "unexpected_recommended_provider",
        }
    }
}

impl fmt::Display for UsageHeadroomValidationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::EmptyField(field) => write!(f, "{field} must not be empty"),
            Self::InvalidPercent(field) => {
                write!(f, "{field} must be a finite number in 0..=100")
            }
            Self::InvalidTimestamp(field) => {
                write!(f, "{field} must be a valid RFC 3339 timestamp")
            }
            Self::InvalidAuthGeneration(field) => {
                write!(f, "{field} is out of valid range")
            }
            Self::MissingLimitingWindowId => {
                write!(
                    f,
                    "limitingWindowId is required when limitingRemainingPercent is present"
                )
            }
            Self::UnexpectedLimitingFieldWithoutRemaining(field) => {
                write!(
                    f,
                    "{field} must be null when limitingRemainingPercent is null"
                )
            }
            Self::EligibleCandidateHasReason => {
                write!(f, "eligible candidate must not carry an exclusion reason")
            }
            Self::IneligibleCandidateMissingReason => {
                write!(f, "non-eligible candidate must include a reason")
            }
            Self::EligibleCandidateInvalidValidity => {
                write!(f, "eligible candidate must have fresh validity")
            }
            Self::EligibleCandidateMissingField(field) => {
                write!(f, "eligible candidate requires {field}")
            }
            Self::EligibleCandidateNotPositiveRemaining => {
                write!(
                    f,
                    "eligible candidate must have limitingRemainingPercent > 0"
                )
            }
            Self::DuplicateProvider(provider) => {
                write!(f, "duplicate headroom candidate provider: {provider}")
            }
            Self::RecommendedRequiresAtLeastTwoEligible => {
                write!(
                    f,
                    "recommended headroom requires at least two eligible providers"
                )
            }
            Self::RecommendedMissingProvider => {
                write!(f, "recommended headroom requires recommendedProvider")
            }
            Self::RecommendedProviderNotEligible(provider) => {
                write!(
                    f,
                    "recommendedProvider is not an eligible candidate: {provider}"
                )
            }
            Self::RecommendedProviderNotHighest(provider) => {
                write!(
                    f,
                    "recommendedProvider does not have the highest limitingRemainingPercent: {provider}"
                )
            }
            Self::RecommendedTopTied => {
                write!(
                    f,
                    "recommended headroom requires a unique highest limitingRemainingPercent"
                )
            }
            Self::TieRequiresTiedTopProviders => {
                write!(
                    f,
                    "tie headroom requires at least two eligible providers tied at the highest limitingRemainingPercent"
                )
            }
            Self::InsufficientDataHasEnoughEligible => {
                write!(
                    f,
                    "insufficient_data headroom requires fewer than two eligible providers"
                )
            }
            Self::UnexpectedRecommendedProvider => {
                write!(
                    f,
                    "recommendedProvider must be null unless state is recommended"
                )
            }
        }
    }
}

impl std::error::Error for UsageHeadroomValidationError {}

fn is_leap_year(year: u32) -> bool {
    (year.is_multiple_of(4) && !year.is_multiple_of(100)) || year.is_multiple_of(400)
}

fn days_in_month(year: u32, month: u32) -> u32 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if is_leap_year(year) => 29,
        2 => 28,
        _ => 0,
    }
}

fn parse_ascii_digits(bytes: &[u8]) -> Option<u32> {
    if bytes.is_empty() || !bytes.iter().all(u8::is_ascii_digit) {
        return None;
    }
    let mut acc: u32 = 0;
    for &b in bytes {
        acc = acc.checked_mul(10)?.checked_add(u32::from(b - b'0'))?;
    }
    Some(acc)
}

fn is_valid_rfc3339_timestamp(value: &str) -> bool {
    let bytes = value.as_bytes();
    if bytes.len() < 20 {
        return false;
    }
    if bytes[4] != b'-'
        || bytes[7] != b'-'
        || (bytes[10] != b'T' && bytes[10] != b't')
        || bytes[13] != b':'
        || bytes[16] != b':'
    {
        return false;
    }
    let Some(year) = parse_ascii_digits(&bytes[0..4]) else {
        return false;
    };
    let Some(month) = parse_ascii_digits(&bytes[5..7]) else {
        return false;
    };
    let Some(day) = parse_ascii_digits(&bytes[8..10]) else {
        return false;
    };
    let Some(hour) = parse_ascii_digits(&bytes[11..13]) else {
        return false;
    };
    let Some(minute) = parse_ascii_digits(&bytes[14..16]) else {
        return false;
    };
    let Some(second) = parse_ascii_digits(&bytes[17..19]) else {
        return false;
    };
    if !(1..=12).contains(&month)
        || day < 1
        || day > days_in_month(year, month)
        || hour > 23
        || minute > 59
        || second > 59
    {
        return false;
    }

    let mut idx = 19;
    if idx < bytes.len() && bytes[idx] == b'.' {
        idx += 1;
        let frac_start = idx;
        while idx < bytes.len() && bytes[idx].is_ascii_digit() {
            idx += 1;
        }
        if idx == frac_start {
            return false;
        }
    }

    if idx >= bytes.len() {
        return false;
    }
    match bytes[idx] {
        b'Z' | b'z' => idx + 1 == bytes.len(),
        b'+' | b'-' => {
            if idx + 6 != bytes.len() || bytes[idx + 3] != b':' {
                return false;
            }
            let Some(tz_hour) = parse_ascii_digits(&bytes[idx + 1..idx + 3]) else {
                return false;
            };
            let Some(tz_minute) = parse_ascii_digits(&bytes[idx + 4..idx + 6]) else {
                return false;
            };
            tz_hour <= 23 && tz_minute <= 59
        }
        _ => false,
    }
}

fn validate_optional_timestamp(
    value: Option<&str>,
    field: &'static str,
) -> Result<(), UsageHeadroomValidationError> {
    if let Some(ts) = value
        && !is_valid_rfc3339_timestamp(ts)
    {
        return Err(UsageHeadroomValidationError::InvalidTimestamp(field));
    }
    Ok(())
}

fn validate_limiting_fields(
    limiting_window_id: Option<&str>,
    limiting_remaining_percent: Option<f64>,
    limiting_resets_at: Option<&str>,
    limiting_used_percent_at: Option<&str>,
) -> Result<(), UsageHeadroomValidationError> {
    if let Some(window_id) = limiting_window_id
        && window_id.trim().is_empty()
    {
        return Err(UsageHeadroomValidationError::EmptyField("limitingWindowId"));
    }
    validate_optional_timestamp(limiting_resets_at, "limitingResetsAt")?;
    validate_optional_timestamp(limiting_used_percent_at, "limitingUsedPercentAt")?;

    match limiting_remaining_percent {
        Some(percent) => {
            if !percent.is_finite() || !(0.0..=100.0).contains(&percent) {
                return Err(UsageHeadroomValidationError::InvalidPercent(
                    "limitingRemainingPercent",
                ));
            }
            if limiting_window_id.is_none() {
                return Err(UsageHeadroomValidationError::MissingLimitingWindowId);
            }
        }
        None => {
            if limiting_window_id.is_some() {
                return Err(
                    UsageHeadroomValidationError::UnexpectedLimitingFieldWithoutRemaining(
                        "limitingWindowId",
                    ),
                );
            }
            if limiting_resets_at.is_some() {
                return Err(
                    UsageHeadroomValidationError::UnexpectedLimitingFieldWithoutRemaining(
                        "limitingResetsAt",
                    ),
                );
            }
            if limiting_used_percent_at.is_some() {
                return Err(
                    UsageHeadroomValidationError::UnexpectedLimitingFieldWithoutRemaining(
                        "limitingUsedPercentAt",
                    ),
                );
            }
        }
    }
    Ok(())
}

impl LimitingWindowSummary {
    pub fn validate(&self) -> Result<(), UsageHeadroomValidationError> {
        validate_limiting_fields(
            self.limiting_window_id.as_deref(),
            self.limiting_remaining_percent,
            self.limiting_resets_at.as_deref(),
            self.limiting_used_percent_at.as_deref(),
        )?;
        validate_optional_timestamp(self.earliest_resets_at.as_deref(), "earliestResetsAt")?;
        if let Some(generation) = self.auth_generation
            && generation < 0
        {
            return Err(UsageHeadroomValidationError::InvalidAuthGeneration(
                "authGeneration",
            ));
        }
        Ok(())
    }
}

impl ProviderHeadroomCandidate {
    pub fn validate(&self) -> Result<(), UsageHeadroomValidationError> {
        if self.provider.trim().is_empty() {
            return Err(UsageHeadroomValidationError::EmptyField("provider"));
        }
        validate_limiting_fields(
            self.limiting_window_id.as_deref(),
            self.limiting_remaining_percent,
            self.limiting_resets_at.as_deref(),
            self.limiting_used_percent_at.as_deref(),
        )?;
        validate_optional_timestamp(self.earliest_resets_at.as_deref(), "earliestResetsAt")?;
        if let Some(generation) = self.auth_generation
            && generation < 0
        {
            return Err(UsageHeadroomValidationError::InvalidAuthGeneration(
                "authGeneration",
            ));
        }

        match self.eligibility {
            HeadroomEligibility::Eligible => {
                if self.reason.is_some() {
                    return Err(UsageHeadroomValidationError::EligibleCandidateHasReason);
                }
                if self.validity != UsageValidity::Fresh {
                    return Err(UsageHeadroomValidationError::EligibleCandidateInvalidValidity);
                }
                if self.limiting_window_id.is_none() {
                    return Err(UsageHeadroomValidationError::EligibleCandidateMissingField(
                        "limitingWindowId",
                    ));
                }
                let Some(remaining) = self.limiting_remaining_percent else {
                    return Err(UsageHeadroomValidationError::EligibleCandidateMissingField(
                        "limitingRemainingPercent",
                    ));
                };
                if remaining <= 0.0 {
                    return Err(
                        UsageHeadroomValidationError::EligibleCandidateNotPositiveRemaining,
                    );
                }
                if self.limiting_resets_at.is_none() {
                    return Err(UsageHeadroomValidationError::EligibleCandidateMissingField(
                        "limitingResetsAt",
                    ));
                }
                if self.limiting_used_percent_at.is_none() {
                    return Err(UsageHeadroomValidationError::EligibleCandidateMissingField(
                        "limitingUsedPercentAt",
                    ));
                }
                let Some(generation) = self.auth_generation else {
                    return Err(UsageHeadroomValidationError::EligibleCandidateMissingField(
                        "authGeneration",
                    ));
                };
                if generation < 1 {
                    return Err(UsageHeadroomValidationError::InvalidAuthGeneration(
                        "authGeneration",
                    ));
                }
            }
            HeadroomEligibility::Unknown | HeadroomEligibility::Blocked => {
                if self.reason.is_none() {
                    return Err(UsageHeadroomValidationError::IneligibleCandidateMissingReason);
                }
            }
        }
        Ok(())
    }
}

impl NewTaskHeadroom {
    pub fn validate(&self) -> Result<(), UsageHeadroomValidationError> {
        if !is_valid_rfc3339_timestamp(&self.evaluated_at) {
            return Err(UsageHeadroomValidationError::InvalidTimestamp(
                "evaluatedAt",
            ));
        }
        let mut seen_providers = BTreeSet::new();
        let mut eligible_providers = BTreeSet::new();
        let mut eligible_scores: Vec<(String, f64)> = Vec::new();
        for candidate in &self.candidates {
            candidate.validate()?;
            let normalized = normalize_provider_key(&candidate.provider);
            if !seen_providers.insert(normalized.clone()) {
                return Err(UsageHeadroomValidationError::DuplicateProvider(normalized));
            }
            if candidate.eligibility == HeadroomEligibility::Eligible
                && let Some(remaining) = candidate.limiting_remaining_percent
            {
                eligible_providers.insert(normalized.clone());
                eligible_scores.push((normalized, remaining));
            }
        }

        let max_remaining = eligible_scores
            .iter()
            .map(|(_, remaining)| *remaining)
            .fold(f64::NEG_INFINITY, f64::max);
        let top_providers: Vec<&str> = eligible_scores
            .iter()
            .filter(|(_, remaining)| *remaining == max_remaining)
            .map(|(provider, _)| provider.as_str())
            .collect();

        match self.state {
            HeadroomState::Recommended => {
                if eligible_providers.len() < 2 {
                    return Err(
                        UsageHeadroomValidationError::RecommendedRequiresAtLeastTwoEligible,
                    );
                }
                if top_providers.len() != 1 {
                    return Err(UsageHeadroomValidationError::RecommendedTopTied);
                }
                let Some(recommended) = self.recommended_provider.as_deref() else {
                    return Err(UsageHeadroomValidationError::RecommendedMissingProvider);
                };
                if recommended.trim().is_empty() {
                    return Err(UsageHeadroomValidationError::EmptyField(
                        "recommendedProvider",
                    ));
                }
                let normalized_recommended = normalize_provider_key(recommended);
                if !eligible_providers.contains(&normalized_recommended) {
                    return Err(
                        UsageHeadroomValidationError::RecommendedProviderNotEligible(
                            normalized_recommended,
                        ),
                    );
                }
                if top_providers[0] != normalized_recommended {
                    return Err(UsageHeadroomValidationError::RecommendedProviderNotHighest(
                        normalized_recommended,
                    ));
                }
            }
            HeadroomState::Tie => {
                if self.recommended_provider.is_some() {
                    return Err(UsageHeadroomValidationError::UnexpectedRecommendedProvider);
                }
                if eligible_providers.len() < 2 || top_providers.len() < 2 {
                    return Err(UsageHeadroomValidationError::TieRequiresTiedTopProviders);
                }
            }
            HeadroomState::InsufficientData => {
                if self.recommended_provider.is_some() {
                    return Err(UsageHeadroomValidationError::UnexpectedRecommendedProvider);
                }
                if eligible_providers.len() >= 2 {
                    return Err(UsageHeadroomValidationError::InsufficientDataHasEnoughEligible);
                }
            }
            HeadroomState::Unavailable => {
                if self.recommended_provider.is_some() {
                    return Err(UsageHeadroomValidationError::UnexpectedRecommendedProvider);
                }
            }
        }
        Ok(())
    }
}

impl NewTaskHeadroomSelection {
    pub fn validate(&self) -> Result<(), UsageHeadroomValidationError> {
        if self.provider.trim().is_empty() {
            return Err(UsageHeadroomValidationError::EmptyField("provider"));
        }
        if self.limiting_window_id.trim().is_empty() {
            return Err(UsageHeadroomValidationError::EmptyField("limitingWindowId"));
        }
        if !is_valid_rfc3339_timestamp(&self.limiting_used_percent_at) {
            return Err(UsageHeadroomValidationError::InvalidTimestamp(
                "limitingUsedPercentAt",
            ));
        }
        if self.auth_generation < 1 {
            return Err(UsageHeadroomValidationError::InvalidAuthGeneration(
                "authGeneration",
            ));
        }
        if !is_valid_rfc3339_timestamp(&self.evaluated_at) {
            return Err(UsageHeadroomValidationError::InvalidTimestamp(
                "evaluatedAt",
            ));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::provider_supports_isolated_bot_resume;
    use crate::providers::ProviderId;

    #[test]
    fn isolated_bot_resume_matches_registry_and_resolves_aliases() {
        for provider in ProviderId::ALL {
            let registration = provider.registration();
            assert_eq!(
                provider_supports_isolated_bot_resume(registration.id),
                registration.supports_isolated_bot_resume,
                "{}",
                registration.id
            );
            for alias in registration.aliases {
                assert_eq!(
                    provider_supports_isolated_bot_resume(alias),
                    registration.supports_isolated_bot_resume,
                    "{alias}"
                );
            }
        }
        assert!(provider_supports_isolated_bot_resume("antigravity"));
        assert!(provider_supports_isolated_bot_resume(" Antigravity "));
        assert!(!provider_supports_isolated_bot_resume("claude-code"));
        assert!(!provider_supports_isolated_bot_resume("acme"));
    }
}
