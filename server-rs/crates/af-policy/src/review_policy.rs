use alloc::collections::BTreeSet;
use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec::Vec;
use core::fmt;
use serde::{Deserialize, Serialize};

use crate::normalize_provider_key;
pub use crate::review_entitlement::*;
pub use crate::review_quota::*;
pub use crate::review_round::*;

pub const AFDESK_REVIEW_CAPABILITY: &str = "afdesk/6";
pub const AFDESK_AGY_REVIEW_CAPABILITY: &str = "afdesk/8";
pub const AFDESK_PARALLEL_REVIEW_POLICY_CAPABILITY: &str = "afdesk/9";

pub const MIN_REVIEW_ROUNDS: u8 = 1;
pub const MAX_REVIEW_ROUNDS: u8 = 3;
pub const DEFAULT_REVIEW_ROUNDS: u8 = 3;

pub const LEGACY_DEFAULT_MAX_SLOTS: usize = 2;
pub const LEGACY_AGY_MAX_SLOTS: usize = 3;
pub const DEFAULT_ACCOUNT_ID: &str = "default";

const MAX_IDENTIFIER_LEN: usize = 128;
const MAX_SLOT_ID_LEN: usize = 64;
const MAX_EFFORT_LEN: usize = 32;

pub const fn default_review_max_rounds() -> u8 {
    DEFAULT_REVIEW_ROUNDS
}

pub const fn legacy_max_slot_cap(allow_agy_review: bool) -> usize {
    if allow_agy_review {
        LEGACY_AGY_MAX_SLOTS
    } else {
        LEGACY_DEFAULT_MAX_SLOTS
    }
}

pub fn effective_max_parallel(parallel: bool, slot_count: usize, runner_cap: usize) -> usize {
    if !parallel || slot_count <= 1 || runner_cap <= 1 {
        1
    } else {
        slot_count.min(runner_cap)
    }
}

pub fn is_valid_review_max_rounds(max_rounds: u8) -> bool {
    (MIN_REVIEW_ROUNDS..=MAX_REVIEW_ROUNDS).contains(&max_rounds)
}

pub fn validate_review_max_rounds(max_rounds: u8) -> Result<u8, ReviewPolicyError> {
    if is_valid_review_max_rounds(max_rounds) {
        Ok(max_rounds)
    } else {
        Err(ReviewPolicyError::new(
            ReviewPolicyErrorCode::InvalidMaxRounds,
            format!(
                "Field 'max_rounds' must be between {MIN_REVIEW_ROUNDS} and {MAX_REVIEW_ROUNDS}; got {max_rounds}"
            ),
        ))
    }
}

pub fn next_review_round_within(prior_rounds: usize, max_rounds: u8) -> Option<u8> {
    if !is_valid_review_max_rounds(max_rounds) {
        return None;
    }
    (prior_rounds < usize::from(max_rounds)).then(|| prior_rounds as u8 + 1)
}

pub fn next_review_round(prior_rounds: usize) -> Option<u8> {
    next_review_round_within(prior_rounds, DEFAULT_REVIEW_ROUNDS)
}

pub fn is_review_round_cap_reached(round: u8, max_rounds: u8) -> bool {
    if !is_valid_review_max_rounds(max_rounds) {
        return true;
    }
    round >= max_rounds
}

pub fn is_review_round_exceeded(round: u8, max_rounds: u8) -> bool {
    if !is_valid_review_max_rounds(max_rounds) {
        return true;
    }
    round > max_rounds
}

pub fn is_safe_review_slot_id(raw: &str) -> bool {
    let bytes = raw.as_bytes();
    !bytes.is_empty()
        && bytes.len() <= MAX_SLOT_ID_LEN
        && bytes[0].is_ascii_alphanumeric()
        && bytes
            .iter()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
}

pub fn is_safe_review_account_id(raw: &str) -> bool {
    let bytes = raw.as_bytes();
    !bytes.is_empty()
        && bytes.len() <= MAX_IDENTIFIER_LEN
        && bytes[0].is_ascii_alphanumeric()
        && !raw.contains("..")
        && bytes
            .iter()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'@'))
}

pub fn is_safe_review_revision(raw: &str) -> bool {
    let bytes = raw.as_bytes();
    !bytes.is_empty()
        && bytes.len() <= MAX_IDENTIFIER_LEN
        && bytes
            .iter()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b':' | b'/'))
}

pub fn is_safe_review_model_token(raw: &str) -> bool {
    !raw.is_empty()
        && raw.len() <= MAX_IDENTIFIER_LEN
        && raw
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'/'))
}

pub fn is_safe_review_effort_token(raw: &str) -> bool {
    !raw.is_empty()
        && raw.len() <= MAX_EFFORT_LEN
        && raw
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReviewFloor {
    Single,
    #[default]
    CrossProvider,
}

impl ReviewFloor {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Single => "single",
            Self::CrossProvider => "cross_provider",
        }
    }

    pub fn parse(raw: &str) -> Result<Self, ReviewPolicyError> {
        match raw.trim() {
            "single" => Ok(Self::Single),
            "cross_provider" => Ok(Self::CrossProvider),
            _ => Err(ReviewPolicyError::new(
                ReviewPolicyErrorCode::InvalidFloor,
                "Field 'floor' must be 'single' or 'cross_provider'",
            )),
        }
    }

    pub const fn required_approvals(self, min_approvals: u8) -> u8 {
        match self {
            Self::Single => 1,
            Self::CrossProvider => {
                if min_approvals >= 2 {
                    min_approvals
                } else {
                    2
                }
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReviewPolicyErrorCode {
    InvalidRequest,
    EmptySlots,
    InvalidMaxRounds,
    InvalidSlotId,
    DuplicateSlotId,
    DuplicatePrimaryCandidate,
    DuplicateSlotCandidate,
    InvalidProvider,
    DuplicateProvider,
    InvalidAccountId,
    UnauthorizedAccount,
    InvalidModel,
    InvalidEffort,
    UnsupportedCombination,
    ProviderUnusable,
    InvalidMaxParallel,
    InvalidFloor,
    InvalidRevision,
    ReviewRevisionConflict,
    ReviewPolicyRequired,
    StackConflict,
    KitTooOld,
}

impl ReviewPolicyErrorCode {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::InvalidRequest => "invalid_request",
            Self::EmptySlots => "empty_slots",
            Self::InvalidMaxRounds => "invalid_max_rounds",
            Self::InvalidSlotId => "invalid_slot_id",
            Self::DuplicateSlotId => "duplicate_slot_id",
            Self::DuplicatePrimaryCandidate => "duplicate_primary_candidate",
            Self::DuplicateSlotCandidate => "duplicate_slot_candidate",
            Self::InvalidProvider => "invalid_provider",
            Self::DuplicateProvider => "duplicate_provider",
            Self::InvalidAccountId => "invalid_account_id",
            Self::UnauthorizedAccount => "unauthorized_account",
            Self::InvalidModel => "invalid_model",
            Self::InvalidEffort => "invalid_effort",
            Self::UnsupportedCombination => "unsupported_combination",
            Self::ProviderUnusable => "provider_unusable",
            Self::InvalidMaxParallel => "invalid_max_parallel",
            Self::InvalidFloor => "invalid_floor",
            Self::InvalidRevision => "invalid_revision",
            Self::ReviewRevisionConflict => "review_revision_conflict",
            Self::ReviewPolicyRequired => "review_policy_required",
            Self::StackConflict => "stack_conflict",
            Self::KitTooOld => "kit_too_old",
        }
    }

    pub const fn http_status(self) -> u16 {
        match self {
            Self::InvalidRequest
            | Self::EmptySlots
            | Self::InvalidMaxRounds
            | Self::InvalidSlotId
            | Self::DuplicateSlotId
            | Self::DuplicatePrimaryCandidate
            | Self::DuplicateSlotCandidate
            | Self::InvalidProvider
            | Self::DuplicateProvider
            | Self::InvalidAccountId
            | Self::InvalidModel
            | Self::InvalidMaxParallel
            | Self::InvalidFloor
            | Self::InvalidRevision => 400,
            Self::UnauthorizedAccount => 403,
            Self::ProviderUnusable
            | Self::ReviewRevisionConflict
            | Self::ReviewPolicyRequired
            | Self::StackConflict
            | Self::KitTooOld => 409,
            Self::InvalidEffort | Self::UnsupportedCombination => 422,
        }
    }

    pub const fn af_exit_code(self) -> i32 {
        match self {
            Self::KitTooOld => 78,
            _ => 2,
        }
    }

    pub fn from_code_str(raw: &str) -> Option<Self> {
        match raw.trim() {
            "invalid_request" => Some(Self::InvalidRequest),
            "empty_slots" => Some(Self::EmptySlots),
            "invalid_max_rounds" => Some(Self::InvalidMaxRounds),
            "invalid_slot_id" => Some(Self::InvalidSlotId),
            "duplicate_slot_id" => Some(Self::DuplicateSlotId),
            "duplicate_primary_candidate" => Some(Self::DuplicatePrimaryCandidate),
            "duplicate_slot_candidate" => Some(Self::DuplicateSlotCandidate),
            "invalid_provider" => Some(Self::InvalidProvider),
            "duplicate_provider" => Some(Self::DuplicateProvider),
            "invalid_account_id" => Some(Self::InvalidAccountId),
            "unauthorized_account" => Some(Self::UnauthorizedAccount),
            "invalid_model" => Some(Self::InvalidModel),
            "invalid_effort" => Some(Self::InvalidEffort),
            "unsupported_combination" => Some(Self::UnsupportedCombination),
            "provider_unusable" => Some(Self::ProviderUnusable),
            "invalid_max_parallel" => Some(Self::InvalidMaxParallel),
            "invalid_floor" => Some(Self::InvalidFloor),
            "invalid_revision" => Some(Self::InvalidRevision),
            "review_revision_conflict" => Some(Self::ReviewRevisionConflict),
            "review_policy_required" => Some(Self::ReviewPolicyRequired),
            "stack_conflict" => Some(Self::StackConflict),
            "kit_too_old" => Some(Self::KitTooOld),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReviewPolicyError {
    pub code: ReviewPolicyErrorCode,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub slot_id: Option<String>,
}

impl ReviewPolicyError {
    pub fn new(code: ReviewPolicyErrorCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            provider: None,
            reason: None,
            slot_id: None,
        }
    }

    pub fn with_slot_id(mut self, slot_id: impl Into<String>) -> Self {
        self.slot_id = Some(slot_id.into());
        self
    }

    pub fn provider_unusable(provider: impl Into<String>, reason: impl Into<String>) -> Self {
        let provider = provider.into();
        let reason = reason.into();
        let message = format!("Provider '{provider}' is not usable ({reason})");
        Self {
            code: ReviewPolicyErrorCode::ProviderUnusable,
            message,
            provider: Some(provider),
            reason: Some(reason),
            slot_id: None,
        }
    }
}

impl fmt::Display for ReviewPolicyError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.code.as_str(), self.message)
    }
}

pub fn parse_af_review_refusal_code(stderr: &str) -> Option<(ReviewPolicyErrorCode, String)> {
    for raw_line in stderr.lines() {
        let line = raw_line.trim();
        if line.is_empty() {
            continue;
        }
        let body = line.strip_prefix("af:").map(str::trim).unwrap_or(line);
        if let Some((code_part, rest)) = body.split_once(':')
            && let Some(code) = ReviewPolicyErrorCode::from_code_str(code_part)
        {
            let detail = rest.trim();
            let message = if detail.is_empty() {
                line.to_string()
            } else {
                detail.to_string()
            };
            return Some((code, message));
        }
        if let Some(code) = ReviewPolicyErrorCode::from_code_str(body) {
            return Some((code, line.to_string()));
        }
    }
    None
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReviewCandidate {
    pub provider: String,
    #[serde(alias = "accountId")]
    pub account_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort: Option<String>,
}

impl ReviewCandidate {
    pub fn canonical_key(&self) -> (String, String, Option<String>, Option<String>) {
        (
            normalize_provider_key(&self.provider),
            self.account_id.trim().to_string(),
            self.model
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string),
            self.effort
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_ascii_lowercase),
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReviewSlot {
    pub id: String,
    pub primary: ReviewCandidate,
    #[serde(default)]
    pub backups: Vec<ReviewCandidate>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReviewPolicy {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revision: Option<String>,
    #[serde(default)]
    pub parallel: bool,
    #[serde(default = "default_review_max_rounds", alias = "maxRounds")]
    pub max_rounds: u8,
    pub slots: Vec<ReviewSlot>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LegacyReviewSlot {
    pub provider: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LegacyReviewConfig {
    pub slots: Vec<LegacyReviewSlot>,
    #[serde(alias = "max_parallel")]
    pub max_parallel: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReviewModelSupport {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resolved_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub efforts: Option<Vec<String>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReviewProviderSupport {
    pub provider: String,
    pub usable: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unusable_reason: Option<String>,
    pub supports_effort: bool,
    #[serde(default)]
    pub allowed_accounts: Vec<String>,
    #[serde(default)]
    pub models: Vec<ReviewModelSupport>,
    #[serde(default)]
    pub enforce_model_catalog: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReviewSupportCatalog {
    pub providers: Vec<ReviewProviderSupport>,
    pub allow_agy_review: bool,
    pub runner_parallel_cap: usize,
}

impl ReviewSupportCatalog {
    pub fn find_provider(&self, provider: &str) -> Option<&ReviewProviderSupport> {
        let norm = normalize_provider_key(provider);
        self.providers
            .iter()
            .find(|entry| normalize_provider_key(&entry.provider) == norm)
    }

    pub fn usable_provider_count(&self) -> usize {
        self.providers
            .iter()
            .filter(|entry| {
                entry.usable
                    && (self.allow_agy_review || normalize_provider_key(&entry.provider) != "agy")
            })
            .count()
    }
}

fn parse_model_and_effort_tokens(
    model: Option<&str>,
    effort: Option<&str>,
    slot_id: Option<&str>,
) -> Result<(Option<String>, Option<String>), ReviewPolicyError> {
    let normalized_model = match model.map(str::trim).filter(|s| !s.is_empty()) {
        Some(m) => {
            if !is_safe_review_model_token(m) {
                let mut err = ReviewPolicyError::new(
                    ReviewPolicyErrorCode::InvalidModel,
                    format!("Invalid token '{m}'"),
                );
                if let Some(id) = slot_id {
                    err = err.with_slot_id(id);
                }
                return Err(err);
            }
            Some(m.to_string())
        }
        None => None,
    };

    let normalized_effort = match effort.map(str::trim).filter(|s| !s.is_empty()) {
        Some(e) => {
            if !is_safe_review_effort_token(e) {
                let mut err = ReviewPolicyError::new(
                    ReviewPolicyErrorCode::InvalidEffort,
                    format!("Invalid token '{e}'"),
                );
                if let Some(id) = slot_id {
                    err = err.with_slot_id(id);
                }
                return Err(err);
            }
            Some(e.to_string())
        }
        None => None,
    };

    Ok((normalized_model, normalized_effort))
}

fn validate_model_and_effort_support(
    support: &ReviewProviderSupport,
    provider: &str,
    normalized_model: Option<&str>,
    normalized_effort: Option<&str>,
    slot_id: Option<&str>,
) -> Result<(), ReviewPolicyError> {
    if normalized_effort.is_some() && !support.supports_effort {
        let mut err = ReviewPolicyError::new(
            ReviewPolicyErrorCode::InvalidEffort,
            format!("Provider '{provider}' does not support reasoning effort"),
        );
        if let Some(id) = slot_id {
            err = err.with_slot_id(id);
        }
        return Err(err);
    }

    if let Some(model_id) = normalized_model {
        let matched = support
            .models
            .iter()
            .find(|entry| entry.id == model_id || entry.resolved_id.as_deref() == Some(model_id));
        if support.enforce_model_catalog && matched.is_none() {
            let mut err = ReviewPolicyError::new(
                ReviewPolicyErrorCode::UnsupportedCombination,
                format!("Model '{model_id}' is not supported by provider '{provider}'"),
            );
            if let Some(id) = slot_id {
                err = err.with_slot_id(id);
            }
            return Err(err);
        }
        if let (Some(model_entry), Some(effort_val)) = (matched, normalized_effort)
            && let Some(efforts) = model_entry.efforts.as_deref()
        {
            let allowed =
                !efforts.is_empty() && efforts.iter().any(|e| e.eq_ignore_ascii_case(effort_val));
            if !allowed {
                let mut err = ReviewPolicyError::new(
                    ReviewPolicyErrorCode::InvalidEffort,
                    format!(
                        "Effort '{effort_val}' is not supported for '{provider}' model '{model_id}'"
                    ),
                );
                if let Some(id) = slot_id {
                    err = err.with_slot_id(id);
                }
                return Err(err);
            }
        }
    }

    Ok(())
}

fn validate_model_and_effort(
    support: &ReviewProviderSupport,
    provider: &str,
    model: Option<&str>,
    effort: Option<&str>,
    slot_id: Option<&str>,
) -> Result<(Option<String>, Option<String>), ReviewPolicyError> {
    let (normalized_model, normalized_effort) =
        parse_model_and_effort_tokens(model, effort, slot_id)?;
    validate_model_and_effort_support(
        support,
        provider,
        normalized_model.as_deref(),
        normalized_effort.as_deref(),
        slot_id,
    )?;
    Ok((normalized_model, normalized_effort))
}

pub(crate) fn validate_candidate(
    candidate: &ReviewCandidate,
    slot_id: &str,
    catalog: &ReviewSupportCatalog,
) -> Result<ReviewCandidate, ReviewPolicyError> {
    let provider = normalize_provider_key(&candidate.provider);
    if provider.is_empty() || (provider == "agy" && !catalog.allow_agy_review) {
        return Err(ReviewPolicyError::new(
            ReviewPolicyErrorCode::InvalidProvider,
            format!("Unsupported review provider: {}", candidate.provider),
        )
        .with_slot_id(slot_id));
    }
    let Some(support) = catalog.find_provider(&provider) else {
        return Err(ReviewPolicyError::new(
            ReviewPolicyErrorCode::InvalidProvider,
            format!("Unsupported review provider: {}", candidate.provider),
        )
        .with_slot_id(slot_id));
    };

    let account_id = candidate.account_id.trim();
    if !is_safe_review_account_id(account_id) {
        return Err(ReviewPolicyError::new(
            ReviewPolicyErrorCode::InvalidAccountId,
            format!("Invalid account_id '{account_id}'"),
        )
        .with_slot_id(slot_id));
    }

    let (model, effort) = parse_model_and_effort_tokens(
        candidate.model.as_deref(),
        candidate.effort.as_deref(),
        Some(slot_id),
    )?;

    let account_allowed = support
        .allowed_accounts
        .iter()
        .any(|allowed| allowed.trim() == account_id);
    if !support.allowed_accounts.is_empty() && !account_allowed {
        return Err(ReviewPolicyError::new(
            ReviewPolicyErrorCode::UnauthorizedAccount,
            format!("Account '{account_id}' is not authorized for provider '{provider}'"),
        )
        .with_slot_id(slot_id));
    }

    if !support.usable {
        let reason = support.unusable_reason.as_deref().unwrap_or("unknown");
        return Err(ReviewPolicyError::provider_unusable(provider, reason).with_slot_id(slot_id));
    }

    if !account_allowed {
        return Err(ReviewPolicyError::new(
            ReviewPolicyErrorCode::UnauthorizedAccount,
            format!("Account '{account_id}' is not authorized for provider '{provider}'"),
        )
        .with_slot_id(slot_id));
    }

    validate_model_and_effort_support(
        support,
        &provider,
        model.as_deref(),
        effort.as_deref(),
        Some(slot_id),
    )?;

    Ok(ReviewCandidate {
        provider,
        account_id: account_id.to_string(),
        model,
        effort,
    })
}

pub fn validate_review_policy(
    policy: &ReviewPolicy,
    catalog: &ReviewSupportCatalog,
) -> Result<ReviewPolicy, ReviewPolicyError> {
    let revision = match policy.revision.as_deref() {
        Some(raw) => {
            let trimmed = raw.trim();
            if !is_safe_review_revision(trimmed) {
                return Err(ReviewPolicyError::new(
                    ReviewPolicyErrorCode::InvalidRevision,
                    "Field 'revision' must be a valid non-empty revision token",
                ));
            }
            Some(trimmed.to_string())
        }
        None => None,
    };

    let max_rounds = validate_review_max_rounds(policy.max_rounds)?;
    if policy.slots.is_empty() {
        return Err(ReviewPolicyError::new(
            ReviewPolicyErrorCode::EmptySlots,
            "Field 'slots' must contain at least one review slot",
        ));
    }

    let mut seen_slot_ids = BTreeSet::new();
    let mut seen_primaries = BTreeSet::new();
    let mut normalized_slots = Vec::with_capacity(policy.slots.len());

    for slot in &policy.slots {
        let slot_id = slot.id.trim();
        if !is_safe_review_slot_id(slot_id) {
            return Err(ReviewPolicyError::new(
                ReviewPolicyErrorCode::InvalidSlotId,
                format!("Invalid review slot id '{}'", slot.id),
            ));
        }
        if !seen_slot_ids.insert(slot_id.to_string()) {
            return Err(ReviewPolicyError::new(
                ReviewPolicyErrorCode::DuplicateSlotId,
                format!("Duplicate review slot id '{slot_id}'"),
            )
            .with_slot_id(slot_id));
        }

        let primary = validate_candidate(&slot.primary, slot_id, catalog)?;
        let primary_key = primary.canonical_key();
        if !seen_primaries.insert(primary_key.clone()) {
            return Err(ReviewPolicyError::new(
                ReviewPolicyErrorCode::DuplicatePrimaryCandidate,
                format!(
                    "Duplicate primary reviewer candidate in slot '{slot_id}' ({}:{})",
                    primary.provider, primary.account_id
                ),
            )
            .with_slot_id(slot_id));
        }

        let mut seen_in_slot = BTreeSet::new();
        seen_in_slot.insert(primary_key);

        let mut backups = Vec::with_capacity(slot.backups.len());
        for backup in &slot.backups {
            let normalized_backup = validate_candidate(backup, slot_id, catalog)?;
            let backup_key = normalized_backup.canonical_key();
            if !seen_in_slot.insert(backup_key) {
                return Err(ReviewPolicyError::new(
                    ReviewPolicyErrorCode::DuplicateSlotCandidate,
                    format!(
                        "Repeated reviewer candidate in slot '{slot_id}' ({}:{})",
                        normalized_backup.provider, normalized_backup.account_id
                    ),
                )
                .with_slot_id(slot_id));
            }
            backups.push(normalized_backup);
        }

        normalized_slots.push(ReviewSlot {
            id: slot_id.to_string(),
            primary,
            backups,
        });
    }

    Ok(ReviewPolicy {
        revision,
        parallel: policy.parallel,
        max_rounds,
        slots: normalized_slots,
    })
}

pub fn validate_legacy_review_config(
    config: &LegacyReviewConfig,
    catalog: &ReviewSupportCatalog,
) -> Result<LegacyReviewConfig, ReviewPolicyError> {
    let max_cap = legacy_max_slot_cap(catalog.allow_agy_review);
    if config.slots.is_empty() || config.slots.len() > max_cap {
        return Err(ReviewPolicyError::new(
            ReviewPolicyErrorCode::InvalidRequest,
            format!("Field 'slots' must contain between 1 and {max_cap} entries"),
        ));
    }
    if config.max_parallel < 1 || config.max_parallel > config.slots.len() as u64 {
        return Err(ReviewPolicyError::new(
            ReviewPolicyErrorCode::InvalidMaxParallel,
            "Field 'maxParallel' must be between 1 and the number of configured slots",
        ));
    }

    let mut seen_providers = BTreeSet::new();
    let mut normalized_slots = Vec::with_capacity(config.slots.len());

    for slot in &config.slots {
        let provider = normalize_provider_key(&slot.provider);
        if provider.is_empty() || (provider == "agy" && !catalog.allow_agy_review) {
            return Err(ReviewPolicyError::new(
                ReviewPolicyErrorCode::InvalidProvider,
                format!("Unsupported review provider: {}", slot.provider),
            ));
        }
        let Some(support) = catalog.find_provider(&provider) else {
            return Err(ReviewPolicyError::new(
                ReviewPolicyErrorCode::InvalidProvider,
                format!("Unsupported review provider: {}", slot.provider),
            ));
        };
        if !seen_providers.insert(provider.clone()) {
            return Err(ReviewPolicyError::new(
                ReviewPolicyErrorCode::DuplicateProvider,
                format!("Duplicate review provider: {provider}"),
            ));
        }

        let (model, effort) = validate_model_and_effort(
            support,
            &provider,
            slot.model.as_deref(),
            slot.effort.as_deref(),
            None,
        )?;

        if !support.usable {
            let reason = support.unusable_reason.as_deref().unwrap_or("unknown");
            return Err(ReviewPolicyError::provider_unusable(provider, reason));
        }

        normalized_slots.push(LegacyReviewSlot {
            provider,
            model,
            effort,
        });
    }

    Ok(LegacyReviewConfig {
        slots: normalized_slots,
        max_parallel: config.max_parallel,
    })
}

pub fn count_distinct_primary_providers(slots: &[ReviewSlot]) -> usize {
    let mut seen = BTreeSet::new();
    for slot in slots {
        let norm = normalize_provider_key(&slot.primary.provider);
        if !norm.is_empty() {
            seen.insert(norm);
        }
    }
    seen.len()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SlotReviewOutcome {
    Pending,
    Running,
    Approve,
    RequestChanges,
    Failed,
    Unavailable,
    Invalidated,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub struct SlotQuorumReceipt {
    pub slot_id: String,
    pub provider: String,
    pub outcome: SlotReviewOutcome,
    pub current_head: bool,
    pub valid_entitlement: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReviewQuorumSummary {
    pub expected_slots: usize,
    pub completed_slots: usize,
    pub distinct_approved_providers: usize,
    pub required_approvals: u8,
    pub has_request_changes: bool,
    pub has_incomplete_or_invalid: bool,
    pub approved: bool,
}

pub fn evaluate_review_quorum(
    floor: ReviewFloor,
    min_approvals: u8,
    expected_slot_ids: &[&str],
    receipts: &[SlotQuorumReceipt],
) -> ReviewQuorumSummary {
    let required_approvals = floor.required_approvals(min_approvals);
    let mut expected_set = BTreeSet::new();
    let mut has_incomplete_or_invalid = expected_slot_ids.is_empty();
    for raw_id in expected_slot_ids {
        let id = raw_id.trim();
        if id.is_empty() || !expected_set.insert(id.to_string()) {
            has_incomplete_or_invalid = true;
        }
    }

    let expected_slots = expected_set.len();
    let mut seen_slots = BTreeSet::new();
    let mut approved_providers = BTreeSet::new();
    let mut completed_slots = 0usize;
    let mut has_request_changes = false;

    for receipt in receipts {
        let slot_id = receipt.slot_id.trim();
        if slot_id.is_empty()
            || !expected_set.contains(slot_id)
            || !seen_slots.insert(slot_id.to_string())
        {
            has_incomplete_or_invalid = true;
            continue;
        }
        if !receipt.current_head || !receipt.valid_entitlement {
            has_incomplete_or_invalid = true;
            continue;
        }
        match receipt.outcome {
            SlotReviewOutcome::Approve => {
                completed_slots += 1;
                let provider = normalize_provider_key(&receipt.provider);
                if provider.is_empty() {
                    has_incomplete_or_invalid = true;
                } else {
                    approved_providers.insert(provider);
                }
            }
            SlotReviewOutcome::RequestChanges => {
                completed_slots += 1;
                has_request_changes = true;
            }
            SlotReviewOutcome::Pending
            | SlotReviewOutcome::Running
            | SlotReviewOutcome::Failed
            | SlotReviewOutcome::Unavailable
            | SlotReviewOutcome::Invalidated => {
                has_incomplete_or_invalid = true;
            }
        }
    }

    if seen_slots != expected_set {
        has_incomplete_or_invalid = true;
    }

    let distinct_approved_providers = approved_providers.len();
    let approved = expected_slots > 0
        && seen_slots == expected_set
        && completed_slots == expected_slots
        && !has_request_changes
        && !has_incomplete_or_invalid
        && distinct_approved_providers >= usize::from(required_approvals);

    ReviewQuorumSummary {
        expected_slots,
        completed_slots,
        distinct_approved_providers,
        required_approvals,
        has_request_changes,
        has_incomplete_or_invalid,
        approved,
    }
}

pub fn evaluate_review_quorum_for_policy(
    floor: ReviewFloor,
    min_approvals: u8,
    policy: &ReviewPolicy,
    receipts: &[SlotQuorumReceipt],
) -> ReviewQuorumSummary {
    let slot_ids: Vec<&str> = policy.slots.iter().map(|slot| slot.id.as_str()).collect();
    evaluate_review_quorum(floor, min_approvals, &slot_ids, receipts)
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;

    fn sample_catalog() -> ReviewSupportCatalog {
        ReviewSupportCatalog {
            providers: vec![
                ReviewProviderSupport {
                    provider: "claude".to_string(),
                    usable: true,
                    unusable_reason: None,
                    supports_effort: true,
                    allowed_accounts: vec!["acc-c1".to_string(), "acc-c2".to_string()],
                    models: vec![ReviewModelSupport {
                        id: "claude-opus-5-5".to_string(),
                        resolved_id: None,
                        efforts: Some(vec![
                            "low".to_string(),
                            "medium".to_string(),
                            "high".to_string(),
                        ]),
                    }],
                    enforce_model_catalog: true,
                },
                ReviewProviderSupport {
                    provider: "codex".to_string(),
                    usable: true,
                    unusable_reason: None,
                    supports_effort: true,
                    allowed_accounts: vec!["acc-x1".to_string()],
                    models: vec![ReviewModelSupport {
                        id: "gpt-6-3-astra".to_string(),
                        resolved_id: None,
                        efforts: Some(vec!["medium".to_string(), "high".to_string()]),
                    }],
                    enforce_model_catalog: true,
                },
                ReviewProviderSupport {
                    provider: "agy".to_string(),
                    usable: true,
                    unusable_reason: None,
                    supports_effort: true,
                    allowed_accounts: vec!["acc-g1".to_string()],
                    models: vec![ReviewModelSupport {
                        id: "gemini-4-neon".to_string(),
                        resolved_id: None,
                        efforts: Some(vec!["high".to_string()]),
                    }],
                    enforce_model_catalog: true,
                },
            ],
            allow_agy_review: true,
            runner_parallel_cap: 3,
        }
    }

    #[test]
    fn round_cap_concurrency_reviewer_count_and_floor_are_independent() {
        assert_eq!(
            validate_review_max_rounds(0).unwrap_err().code,
            ReviewPolicyErrorCode::InvalidMaxRounds
        );
        assert_eq!(validate_review_max_rounds(1), Ok(1));
        assert_eq!(validate_review_max_rounds(2), Ok(2));
        assert_eq!(validate_review_max_rounds(3), Ok(3));
        assert_eq!(
            validate_review_max_rounds(4).unwrap_err().code,
            ReviewPolicyErrorCode::InvalidMaxRounds
        );

        assert_eq!(next_review_round_within(0, 1), Some(1));
        assert_eq!(next_review_round_within(1, 1), None);
        assert_eq!(next_review_round_within(1, 2), Some(2));
        assert_eq!(next_review_round_within(2, 2), None);
        assert_eq!(next_review_round_within(2, 3), Some(3));
        assert_eq!(next_review_round_within(3, 3), None);
        assert_eq!(next_review_round_within(0, 0), None);
        assert_eq!(next_review_round_within(0, 4), None);

        assert_eq!(effective_max_parallel(false, 3, 3), 1);
        assert_eq!(effective_max_parallel(true, 1, 3), 1);
        assert_eq!(effective_max_parallel(true, 3, 2), 2);
        assert_eq!(effective_max_parallel(true, 2, 4), 2);
        assert_eq!(effective_max_parallel(true, 0, 4), 1);

        assert_eq!(ReviewFloor::Single.required_approvals(2), 1);
        assert_eq!(ReviewFloor::CrossProvider.required_approvals(1), 2);
        assert_eq!(ReviewFloor::CrossProvider.required_approvals(2), 2);
        assert_eq!(ReviewFloor::CrossProvider.required_approvals(3), 3);
    }

    #[test]
    fn policy_validation_allows_same_provider_distinct_accounts_and_rejects_duplicates() {
        let catalog = sample_catalog();
        let valid = ReviewPolicy {
            revision: Some("rev-1".to_string()),
            parallel: true,
            max_rounds: 2,
            slots: vec![
                ReviewSlot {
                    id: "slot-a".to_string(),
                    primary: ReviewCandidate {
                        provider: "claude".to_string(),
                        account_id: "acc-c1".to_string(),
                        model: Some("claude-opus-5-5".to_string()),
                        effort: Some("high".to_string()),
                    },
                    backups: vec![ReviewCandidate {
                        provider: "codex".to_string(),
                        account_id: "acc-x1".to_string(),
                        model: Some("gpt-6-3-astra".to_string()),
                        effort: Some("high".to_string()),
                    }],
                },
                ReviewSlot {
                    id: "slot-b".to_string(),
                    primary: ReviewCandidate {
                        provider: "claude-code".to_string(),
                        account_id: "acc-c2".to_string(),
                        model: Some("claude-opus-5-5".to_string()),
                        effort: Some("high".to_string()),
                    },
                    backups: vec![],
                },
            ],
        };
        let normalized = validate_review_policy(&valid, &catalog).expect("valid policy");
        assert_eq!(normalized.slots[1].primary.provider, "claude");
        assert_eq!(count_distinct_primary_providers(&normalized.slots), 1);

        let mut dup_slot_id = valid.clone();
        dup_slot_id.slots[1].id = "slot-a".to_string();
        assert_eq!(
            validate_review_policy(&dup_slot_id, &catalog)
                .unwrap_err()
                .code,
            ReviewPolicyErrorCode::DuplicateSlotId
        );

        let mut dup_primary = valid.clone();
        dup_primary.slots[1].primary.account_id = "acc-c1".to_string();
        assert_eq!(
            validate_review_policy(&dup_primary, &catalog)
                .unwrap_err()
                .code,
            ReviewPolicyErrorCode::DuplicatePrimaryCandidate
        );

        let mut dup_in_slot = valid.clone();
        let repeated = dup_in_slot.slots[0].primary.clone();
        dup_in_slot.slots[0].backups.push(repeated);
        assert_eq!(
            validate_review_policy(&dup_in_slot, &catalog)
                .unwrap_err()
                .code,
            ReviewPolicyErrorCode::DuplicateSlotCandidate
        );

        let mut unauth_acct = valid.clone();
        unauth_acct.slots[0].primary.account_id = "acc-foreign".to_string();
        assert_eq!(
            validate_review_policy(&unauth_acct, &catalog)
                .unwrap_err()
                .code,
            ReviewPolicyErrorCode::UnauthorizedAccount
        );

        let mut unsupported_model = valid.clone();
        unsupported_model.slots[0].primary.model = Some("nonexistent-model".to_string());
        assert_eq!(
            validate_review_policy(&unsupported_model, &catalog)
                .unwrap_err()
                .code,
            ReviewPolicyErrorCode::UnsupportedCombination
        );

        let mut bad_effort = valid.clone();
        bad_effort.slots[0].backups[0].effort = Some("low".to_string());
        assert_eq!(
            validate_review_policy(&bad_effort, &catalog)
                .unwrap_err()
                .code,
            ReviewPolicyErrorCode::InvalidEffort
        );
    }

    #[test]
    fn quorum_never_double_counts_same_provider_or_accepts_incomplete_receipts() {
        let same_provider_two_accounts = vec![
            SlotQuorumReceipt {
                slot_id: "slot-a".to_string(),
                provider: "claude".to_string(),
                outcome: SlotReviewOutcome::Approve,
                current_head: true,
                valid_entitlement: true,
            },
            SlotQuorumReceipt {
                slot_id: "slot-b".to_string(),
                provider: "claude-code".to_string(),
                outcome: SlotReviewOutcome::Approve,
                current_head: true,
                valid_entitlement: true,
            },
        ];
        let cross = evaluate_review_quorum(
            ReviewFloor::CrossProvider,
            2,
            &["slot-a", "slot-b"],
            &same_provider_two_accounts,
        );
        assert_eq!(cross.distinct_approved_providers, 1);
        assert!(!cross.approved);

        let single = evaluate_review_quorum(
            ReviewFloor::Single,
            2,
            &["slot-a", "slot-b"],
            &same_provider_two_accounts,
        );
        assert!(single.approved);

        let mismatched_slot_set = vec![
            SlotQuorumReceipt {
                slot_id: "slot-a".to_string(),
                provider: "claude".to_string(),
                outcome: SlotReviewOutcome::Approve,
                current_head: true,
                valid_entitlement: true,
            },
            SlotQuorumReceipt {
                slot_id: "slot-c".to_string(),
                provider: "codex".to_string(),
                outcome: SlotReviewOutcome::Approve,
                current_head: true,
                valid_entitlement: true,
            },
        ];
        let mismatch_summary = evaluate_review_quorum(
            ReviewFloor::CrossProvider,
            2,
            &["slot-a", "slot-b"],
            &mismatched_slot_set,
        );
        assert!(!mismatch_summary.approved);
        assert!(mismatch_summary.has_incomplete_or_invalid);
        assert_eq!(mismatch_summary.completed_slots, 1);
        assert_eq!(mismatch_summary.distinct_approved_providers, 1);

        for bad_outcome in [
            SlotReviewOutcome::Pending,
            SlotReviewOutcome::Running,
            SlotReviewOutcome::Failed,
            SlotReviewOutcome::Unavailable,
            SlotReviewOutcome::Invalidated,
            SlotReviewOutcome::RequestChanges,
        ] {
            let receipts = vec![
                SlotQuorumReceipt {
                    slot_id: "slot-a".to_string(),
                    provider: "claude".to_string(),
                    outcome: SlotReviewOutcome::Approve,
                    current_head: true,
                    valid_entitlement: true,
                },
                SlotQuorumReceipt {
                    slot_id: "slot-b".to_string(),
                    provider: "codex".to_string(),
                    outcome: bad_outcome,
                    current_head: true,
                    valid_entitlement: true,
                },
            ];
            let summary =
                evaluate_review_quorum(ReviewFloor::Single, 2, &["slot-a", "slot-b"], &receipts);
            assert!(
                !summary.approved,
                "outcome {bad_outcome:?} must never approve"
            );
        }

        let stale_head = vec![
            SlotQuorumReceipt {
                slot_id: "slot-a".to_string(),
                provider: "claude".to_string(),
                outcome: SlotReviewOutcome::Approve,
                current_head: false,
                valid_entitlement: true,
            },
            SlotQuorumReceipt {
                slot_id: "slot-b".to_string(),
                provider: "codex".to_string(),
                outcome: SlotReviewOutcome::Approve,
                current_head: true,
                valid_entitlement: true,
            },
        ];
        assert!(
            !evaluate_review_quorum(ReviewFloor::Single, 2, &["slot-a", "slot-b"], &stale_head)
                .approved
        );

        let revoked = vec![
            SlotQuorumReceipt {
                slot_id: "slot-a".to_string(),
                provider: "claude".to_string(),
                outcome: SlotReviewOutcome::Approve,
                current_head: true,
                valid_entitlement: false,
            },
            SlotQuorumReceipt {
                slot_id: "slot-b".to_string(),
                provider: "codex".to_string(),
                outcome: SlotReviewOutcome::Approve,
                current_head: true,
                valid_entitlement: true,
            },
        ];
        assert!(
            !evaluate_review_quorum(ReviewFloor::Single, 2, &["slot-a", "slot-b"], &revoked)
                .approved
        );
    }

    #[test]
    fn af_refusal_stderr_parser_extracts_canonical_error_codes() {
        assert_eq!(
            parse_af_review_refusal_code(
                "af: review_revision_conflict: policy revision mismatch\n"
            ),
            Some((
                ReviewPolicyErrorCode::ReviewRevisionConflict,
                "policy revision mismatch".to_string(),
            ))
        );
        assert_eq!(
            parse_af_review_refusal_code("af: stack_conflict: stack a differs from stack b\n"),
            Some((
                ReviewPolicyErrorCode::StackConflict,
                "stack a differs from stack b".to_string(),
            ))
        );
        assert_eq!(
            parse_af_review_refusal_code("af: review_policy_required: use --policy-stdin\n"),
            Some((
                ReviewPolicyErrorCode::ReviewPolicyRequired,
                "use --policy-stdin".to_string(),
            ))
        );
    }
}
