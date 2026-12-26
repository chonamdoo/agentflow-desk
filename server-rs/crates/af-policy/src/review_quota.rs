use alloc::collections::{BTreeMap, BTreeSet};
use alloc::string::{String, ToString};
use alloc::vec::Vec;
use serde::{Deserialize, Serialize};

use crate::normalize_provider_key;
use crate::review_policy::{
    DEFAULT_ACCOUNT_ID, ReviewCandidate, ReviewFloor, ReviewPolicyErrorCode, ReviewSlot,
    ReviewSupportCatalog, validate_candidate,
};

pub const DEFAULT_QUOTA_CACHE_MAX_AGE_MS: i64 = 15 * 60 * 1_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReviewQuotaWindowKind {
    FiveHour,
    Weekly,
    ModelScoped,
    AccountWide,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReviewQuotaWindowStatus {
    Available,
    Exhausted,
    Expired,
    Stale,
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReviewCandidateBillingMode {
    Subscription,
    PaidApi,
    Local,
    #[default]
    Unknown,
}

impl ReviewCandidateBillingMode {
    pub fn from_auth_mode(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "subscription_cli" | "subscription" | "host_cli_login" | "host_session"
            | "seeded_login" => Self::Subscription,
            "api_key" | "api" | "paid_api" | "metered" | "vault_ref" | "env" => Self::PaidApi,
            "local_none" | "local" => Self::Local,
            _ => Self::Unknown,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReviewCandidateAccessState {
    Active,
    EndingAtPeriodEnd,
    Revoked,
    #[default]
    Unknown,
}

impl ReviewCandidateAccessState {
    pub const fn is_valid_for_execution(self) -> bool {
        matches!(self, Self::Active | Self::EndingAtPeriodEnd)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReviewQuotaTelemetryState {
    #[default]
    Supported,
    Unsupported,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ReviewCandidateRuntimeSignal {
    #[default]
    Ok,
    RateLimited429 {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        retry_after_ms: Option<i64>,
    },
    TransientFailure,
    NoResponse,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReviewQuotaWindow {
    pub provider: String,
    pub account_id: String,
    pub window_id: String,
    pub kind: ReviewQuotaWindowKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model_scope: Option<String>,
    pub status: ReviewQuotaWindowStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resets_at_ms: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resets_at_raw: Option<String>,
    #[serde(default)]
    pub resets_at_invalid: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub observed_at_ms: Option<i64>,
    #[serde(default)]
    pub stale: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReviewCandidateProbe {
    pub provider: String,
    pub account_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default)]
    pub access: ReviewCandidateAccessState,
    #[serde(default)]
    pub billing_mode: ReviewCandidateBillingMode,
    #[serde(default)]
    pub telemetry: ReviewQuotaTelemetryState,
    #[serde(default)]
    pub signal: ReviewCandidateRuntimeSignal,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resolved_model: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReviewQuotaHoldReason {
    ResetRecheckRequired,
    MissingResetTime,
    StaleCache,
    RateLimited429,
    TransientFailure,
    NoResponse,
    UnknownAccess,
    UncertainModelScope,
    UnknownWindowStatus,
    CandidateNotInCatalog,
    DuplicateReviewerAccount,
    CrossProviderCollapse,
    AllCandidatesExhausted,
    NoEligibleBackup,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FallbackRefusalReason {
    ChangesVerdictCannotFallback,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CandidateAvailability {
    Available,
    BlockedConfirmedExhausted,
    BlockedEntitlementLost,
    Held(ReviewQuotaHoldReason),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BlockingQuotaWindow {
    pub window_id: String,
    pub kind: ReviewQuotaWindowKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model_scope: Option<String>,
    pub status: ReviewQuotaWindowStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resets_at_ms: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resets_at_raw: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub observed_at_ms: Option<i64>,
    pub reset_time_changed: bool,
    pub recheck_due_now: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CandidateQuotaEvaluation {
    pub candidate: ReviewCandidate,
    pub availability: CandidateAvailability,
    pub permits_fallback: bool,
    pub blocking_windows: Vec<BlockingQuotaWindow>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub earliest_recheck_at_ms: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub earliest_recheck_at_raw: Option<String>,
    pub recheck_due_now: bool,
    pub recheck_confirms_availability: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ReviewFallbackTrigger {
    Initial,
    ConfirmedExhausted,
    EntitlementLost,
    RequestChanges,
    RateLimited429 {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        retry_after_ms: Option<i64>,
    },
    TransientFailure,
    NoResponse,
    UnknownAccess,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RoundSlotAssignment {
    pub slot_id: String,
    pub provider: String,
    pub account_id: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BackupSkipReason {
    OriginalAccountReinvocation,
    FallbackCycleDetected,
    NotInSupportCatalog(ReviewPolicyErrorCode),
    UnauthorizedPaidSwitch,
    BillingModeMismatch,
    DuplicateReviewerAccount,
    CrossProviderCollapse,
    QuotaExhausted,
    EntitlementLost,
    Held(ReviewQuotaHoldReason),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SkippedBackupCandidate {
    pub backup_index: usize,
    pub candidate: ReviewCandidate,
    pub reason: BackupSkipReason,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub evaluation: Option<CandidateQuotaEvaluation>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RecheckEvidence {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub earliest_recheck_at_ms: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub earliest_recheck_at_raw: Option<String>,
    pub recheck_due_now: bool,
    pub recheck_confirms_availability: bool,
    pub blocking_windows: Vec<BlockingQuotaWindow>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum SlotReviewerDecision {
    UsePrimary {
        candidate: ReviewCandidate,
    },
    UseBackup {
        backup_index: usize,
        candidate: ReviewCandidate,
    },
    Hold {
        reason: ReviewQuotaHoldReason,
    },
    RefuseFallback {
        reason: FallbackRefusalReason,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SlotReviewerSelection {
    pub slot_id: String,
    pub decision: SlotReviewerDecision,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub selected_evaluation: Option<CandidateQuotaEvaluation>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub primary_evaluation: Option<CandidateQuotaEvaluation>,
    pub skipped_backups: Vec<SkippedBackupCandidate>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recheck_evidence: Option<RecheckEvidence>,
}

pub struct CandidateQuotaInput<'a> {
    pub candidate: &'a ReviewCandidate,
    pub probe: Option<&'a ReviewCandidateProbe>,
    pub windows: &'a [ReviewQuotaWindow],
    pub now_ms: i64,
    pub max_cache_age_ms: i64,
}

pub struct SlotReviewerSelectionInput<'a> {
    pub slot: &'a ReviewSlot,
    pub floor: ReviewFloor,
    pub min_approvals: u8,
    pub total_policy_slots: usize,
    pub catalog: &'a ReviewSupportCatalog,
    pub probes: &'a [ReviewCandidateProbe],
    pub windows: &'a [ReviewQuotaWindow],
    pub attempted_candidates: &'a [ReviewCandidate],
    pub other_slot_assignments: &'a [RoundSlotAssignment],
    pub trigger: ReviewFallbackTrigger,
    pub now_ms: i64,
    pub max_cache_age_ms: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ModelScopeMatch {
    Matched,
    NotMatched,
    Indeterminate,
}

#[derive(Debug, Clone)]
struct ReconciledWindow<'a> {
    window: &'a ReviewQuotaWindow,
    reset_time_changed: bool,
    conflicting_reset_time: bool,
    status_override: Option<ReviewQuotaWindowStatus>,
    stale_override: bool,
}

pub fn classify_quota_window_id(
    window_id: &str,
    explicit_model: Option<&str>,
) -> (ReviewQuotaWindowKind, Option<String>) {
    let trimmed_model = explicit_model
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string);
    if let Some(model) = trimmed_model {
        return (ReviewQuotaWindowKind::ModelScoped, Some(model));
    }

    let lower = window_id.trim().to_ascii_lowercase();
    match lower.as_str() {
        "5h" | "five_hour" | "5-hour" | "five-hour" | "short" => {
            (ReviewQuotaWindowKind::FiveHour, None)
        }
        "weekly" | "seven_day" | "7d" | "seven-day" | "week" => {
            (ReviewQuotaWindowKind::Weekly, None)
        }
        "account" | "account_wide" | "account-wide" => (ReviewQuotaWindowKind::AccountWide, None),
        _ => match crate::providers::window_model_scope(&lower) {
            Some(scope) => (ReviewQuotaWindowKind::ModelScoped, Some(scope.to_string())),
            None => (ReviewQuotaWindowKind::AccountWide, None),
        },
    }
}

pub fn parse_quota_window_status(raw: &str) -> ReviewQuotaWindowStatus {
    match raw.trim().to_ascii_lowercase().as_str() {
        "ok" | "available" | "allowed" | "warning" | "normal" => ReviewQuotaWindowStatus::Available,
        "limited" | "exhausted" | "rejected" | "restricted" | "quota_exceeded" => {
            ReviewQuotaWindowStatus::Exhausted
        }
        "expired" => ReviewQuotaWindowStatus::Expired,
        "stale" => ReviewQuotaWindowStatus::Stale,
        _ => ReviewQuotaWindowStatus::Unknown,
    }
}

pub fn canonical_account_key(provider: &str, account_id: &str) -> (String, String) {
    let norm_provider = normalize_provider_key(provider);
    let trimmed = account_id.trim();
    let default_prefixed_match = trimmed
        .strip_prefix("default:")
        .is_some_and(|rest| normalize_provider_key(rest) == norm_provider);
    let canonical_acct = if default_prefixed_match {
        DEFAULT_ACCOUNT_ID.to_string()
    } else {
        trimmed.to_string()
    };
    (norm_provider, canonical_acct)
}

fn window_account_matches(
    window: &ReviewQuotaWindow,
    cand_provider: &str,
    cand_account: &str,
) -> bool {
    canonical_account_key(&window.provider, &window.account_id)
        == canonical_account_key(cand_provider, cand_account)
}

fn model_token_matches_scope(model: &str, scope: &str) -> bool {
    let model_trimmed = model.trim();
    let scope_trimmed = scope.trim();
    if model_trimmed.is_empty() || scope_trimmed.is_empty() {
        return false;
    }
    if model_trimmed.eq_ignore_ascii_case(scope_trimmed) {
        return true;
    }
    let scope_lower = scope_trimmed.to_ascii_lowercase();
    if matches!(scope_lower.as_str(), "opus" | "sonnet" | "haiku") {
        return model_trimmed.to_ascii_lowercase().contains(&scope_lower);
    }
    false
}

fn push_unique_ascii_ci(out: &mut Vec<String>, token: &str) {
    let trimmed = token.trim();
    if trimmed.is_empty() {
        return;
    }
    if !out
        .iter()
        .any(|existing| existing.eq_ignore_ascii_case(trimmed))
    {
        out.push(trimmed.to_string());
    }
}

pub fn catalog_model_aliases(
    catalog: &ReviewSupportCatalog,
    provider: &str,
    model: &str,
) -> Vec<String> {
    let trimmed = model.trim();
    if trimmed.is_empty() {
        return Vec::new();
    }
    let mut aliases = Vec::new();
    push_unique_ascii_ci(&mut aliases, trimmed);
    if let Some(support) = catalog.find_provider(provider) {
        for entry in &support.models {
            let id_matches = entry.id.trim().eq_ignore_ascii_case(trimmed);
            let resolved_matches = entry
                .resolved_id
                .as_deref()
                .map(str::trim)
                .is_some_and(|r| r.eq_ignore_ascii_case(trimmed));
            if id_matches || resolved_matches {
                push_unique_ascii_ci(&mut aliases, &entry.id);
                if let Some(resolved) = entry.resolved_id.as_deref() {
                    push_unique_ascii_ci(&mut aliases, resolved);
                }
            }
        }
    }
    aliases
}

pub fn catalog_models_equivalent(
    catalog: &ReviewSupportCatalog,
    provider: &str,
    left: &str,
    right: &str,
) -> bool {
    let left_trimmed = left.trim();
    let right_trimmed = right.trim();
    if left_trimmed.is_empty() || right_trimmed.is_empty() {
        return false;
    }
    if left_trimmed.eq_ignore_ascii_case(right_trimmed) {
        return true;
    }
    let left_aliases = catalog_model_aliases(catalog, provider, left_trimmed);
    let right_aliases = catalog_model_aliases(catalog, provider, right_trimmed);
    left_aliases
        .iter()
        .any(|l| right_aliases.iter().any(|r| l.eq_ignore_ascii_case(r)))
}

fn catalog_canonical_model_key(
    catalog: Option<&ReviewSupportCatalog>,
    provider: &str,
    model: &str,
) -> String {
    let trimmed = model.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    if let Some(cat) = catalog
        && let Some(support) = cat.find_provider(provider)
        && let Some(entry) = support.models.iter().find(|entry| {
            entry.id.trim().eq_ignore_ascii_case(trimmed)
                || entry
                    .resolved_id
                    .as_deref()
                    .map(str::trim)
                    .is_some_and(|r| r.eq_ignore_ascii_case(trimmed))
        })
    {
        let canonical = entry
            .resolved_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| entry.id.trim());
        return canonical.to_ascii_lowercase();
    }
    trimmed.to_ascii_lowercase()
}

fn match_model_scope(
    scope: &str,
    provider: &str,
    candidate_model: Option<&str>,
    resolved_model: Option<&str>,
    catalog: Option<&ReviewSupportCatalog>,
) -> ModelScopeMatch {
    let scope_trimmed = scope.trim();
    if scope_trimmed.is_empty() {
        return ModelScopeMatch::Indeterminate;
    }
    let mut candidate_tokens = Vec::new();
    for raw in [candidate_model, resolved_model].into_iter().flatten() {
        if let Some(cat) = catalog {
            for alias in catalog_model_aliases(cat, provider, raw) {
                push_unique_ascii_ci(&mut candidate_tokens, &alias);
            }
        } else {
            push_unique_ascii_ci(&mut candidate_tokens, raw);
        }
    }
    if candidate_tokens.is_empty() {
        return ModelScopeMatch::Indeterminate;
    }
    let scope_tokens = if let Some(cat) = catalog {
        catalog_model_aliases(cat, provider, scope_trimmed)
    } else {
        alloc::vec![scope_trimmed.to_string()]
    };
    if candidate_tokens.iter().any(|cand_tok| {
        scope_tokens
            .iter()
            .any(|scope_tok| model_token_matches_scope(cand_tok, scope_tok))
    }) {
        ModelScopeMatch::Matched
    } else {
        ModelScopeMatch::NotMatched
    }
}

fn status_severity_rank(status: ReviewQuotaWindowStatus) -> u8 {
    match status {
        ReviewQuotaWindowStatus::Available => 0,
        ReviewQuotaWindowStatus::Stale => 1,
        ReviewQuotaWindowStatus::Expired => 2,
        ReviewQuotaWindowStatus::Unknown => 3,
        ReviewQuotaWindowStatus::Exhausted => 4,
    }
}

fn canonical_window_id_key(kind: ReviewQuotaWindowKind, window_id: &str) -> String {
    let lower = window_id.trim().to_ascii_lowercase();
    match kind {
        ReviewQuotaWindowKind::FiveHour => "5h".to_string(),
        ReviewQuotaWindowKind::Weekly => "weekly".to_string(),
        ReviewQuotaWindowKind::ModelScoped => {
            crate::providers::canonical_window_id(&lower).map_or(lower, ToString::to_string)
        }
        ReviewQuotaWindowKind::AccountWide => match lower.as_str() {
            "account" | "account_wide" | "account-wide" => "account".to_string(),
            _ => lower,
        },
    }
}

fn window_dedup_key(
    window: &ReviewQuotaWindow,
    catalog: Option<&ReviewSupportCatalog>,
) -> (String, String, ReviewQuotaWindowKind, String, String) {
    let (norm_provider, canonical_acct) =
        canonical_account_key(&window.provider, &window.account_id);
    let norm_window_id = canonical_window_id_key(window.kind, &window.window_id);
    let norm_scope = window
        .model_scope
        .as_deref()
        .map(|raw| catalog_canonical_model_key(catalog, &norm_provider, raw))
        .unwrap_or_default();
    (
        norm_provider,
        canonical_acct,
        window.kind,
        norm_window_id,
        norm_scope,
    )
}

fn reconcile_matching_windows<'a>(
    windows: &'a [ReviewQuotaWindow],
    cand_provider: &str,
    cand_account: &str,
    catalog: Option<&ReviewSupportCatalog>,
) -> Vec<ReconciledWindow<'a>> {
    let mut by_key: BTreeMap<
        (String, String, ReviewQuotaWindowKind, String, String),
        ReconciledWindow<'a>,
    > = BTreeMap::new();

    for window in windows {
        if !window_account_matches(window, cand_provider, cand_account) {
            continue;
        }
        let key = window_dedup_key(window, catalog);
        match by_key.get_mut(&key) {
            None => {
                by_key.insert(
                    key,
                    ReconciledWindow {
                        window,
                        reset_time_changed: false,
                        conflicting_reset_time: false,
                        status_override: None,
                        stale_override: window.stale,
                    },
                );
            }
            Some(existing) => {
                let prev_obs = existing.window.observed_at_ms;
                let new_obs = window.observed_at_ms;
                let resets_differ = existing.window.resets_at_ms != window.resets_at_ms
                    && (existing.window.resets_at_ms.is_some() || window.resets_at_ms.is_some());

                match (prev_obs, new_obs) {
                    (Some(old_t), Some(new_t)) if new_t > old_t => {
                        let changed = existing.reset_time_changed || resets_differ;
                        *existing = ReconciledWindow {
                            window,
                            reset_time_changed: changed,
                            conflicting_reset_time: false,
                            status_override: None,
                            stale_override: window.stale,
                        };
                    }
                    (Some(old_t), Some(new_t)) if new_t < old_t => {
                        if resets_differ {
                            existing.reset_time_changed = true;
                        }
                    }
                    (None, Some(_)) => {
                        let changed = existing.reset_time_changed || resets_differ;
                        *existing = ReconciledWindow {
                            window,
                            reset_time_changed: changed,
                            conflicting_reset_time: false,
                            status_override: None,
                            stale_override: window.stale,
                        };
                    }
                    (Some(_), None) => {
                        if resets_differ {
                            existing.reset_time_changed = true;
                        }
                    }
                    _ => {
                        if resets_differ {
                            existing.reset_time_changed = true;
                            existing.conflicting_reset_time = true;
                        }
                        existing.stale_override |= window.stale;
                        let cur_status = existing.status_override.unwrap_or(existing.window.status);
                        if status_severity_rank(window.status) > status_severity_rank(cur_status) {
                            existing.status_override = Some(window.status);
                            existing.window = window;
                        }
                    }
                }
            }
        }
    }

    by_key.into_values().collect()
}

fn find_candidate_probe<'a>(
    probes: &'a [ReviewCandidateProbe],
    candidate: &ReviewCandidate,
    catalog: &ReviewSupportCatalog,
) -> Option<&'a ReviewCandidateProbe> {
    let target_acct = canonical_account_key(&candidate.provider, &candidate.account_id);
    let cand_model = candidate
        .model
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());

    let mut alias_match: Option<&'a ReviewCandidateProbe> = None;
    let mut account_fallback: Option<&'a ReviewCandidateProbe> = None;
    for probe in probes {
        if canonical_account_key(&probe.provider, &probe.account_id) != target_acct {
            continue;
        }
        let probe_model = probe
            .model
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());
        match (cand_model, probe_model) {
            (Some(cm), Some(pm)) if cm.eq_ignore_ascii_case(pm) => return Some(probe),
            (Some(cm), Some(pm))
                if catalog_models_equivalent(catalog, &candidate.provider, cm, pm) =>
            {
                if alias_match.is_none() {
                    alias_match = Some(probe);
                }
            }
            (_, None) => {
                if account_fallback.is_none() {
                    account_fallback = Some(probe);
                }
            }
            _ => {}
        }
    }
    alias_match.or(account_fallback)
}

fn is_window_cache_stale(
    window: &ReviewQuotaWindow,
    stale_override: bool,
    now_ms: i64,
    max_cache_age_ms: i64,
) -> bool {
    if window.stale || stale_override || window.status == ReviewQuotaWindowStatus::Stale {
        return true;
    }
    if max_cache_age_ms < 0 {
        return true;
    }
    let Some(observed_ms) = window.observed_at_ms else {
        return true;
    };
    if observed_ms > now_ms {
        return true;
    }
    now_ms.saturating_sub(observed_ms) > max_cache_age_ms
}

fn merge_earliest_recheck(
    current: &mut Option<(i64, Option<String>)>,
    candidate_ms: Option<i64>,
    candidate_raw: Option<&str>,
) {
    let Some(ms) = candidate_ms else {
        return;
    };
    let should_replace = match current {
        None => true,
        Some((best_ms, _)) => ms < *best_ms,
    };
    if should_replace {
        *current = Some((ms, candidate_raw.map(ToString::to_string)));
    }
}

fn resolve_catalog_model_id(
    catalog: &ReviewSupportCatalog,
    candidate: &ReviewCandidate,
) -> Option<String> {
    let model_id = candidate
        .model
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())?;
    let support = catalog.find_provider(&candidate.provider)?;
    support
        .models
        .iter()
        .find(|entry| {
            entry.id.trim().eq_ignore_ascii_case(model_id)
                || entry
                    .resolved_id
                    .as_deref()
                    .map(str::trim)
                    .is_some_and(|r| r.eq_ignore_ascii_case(model_id))
        })
        .and_then(|entry| entry.resolved_id.clone())
}

fn hold_priority(reason: ReviewQuotaHoldReason) -> u8 {
    match reason {
        ReviewQuotaHoldReason::UnknownAccess => 1,
        ReviewQuotaHoldReason::NoResponse => 2,
        ReviewQuotaHoldReason::TransientFailure => 3,
        ReviewQuotaHoldReason::RateLimited429 => 4,
        ReviewQuotaHoldReason::MissingResetTime => 5,
        ReviewQuotaHoldReason::ResetRecheckRequired => 6,
        ReviewQuotaHoldReason::UncertainModelScope => 7,
        ReviewQuotaHoldReason::StaleCache => 8,
        ReviewQuotaHoldReason::UnknownWindowStatus => 9,
        ReviewQuotaHoldReason::CandidateNotInCatalog => 10,
        ReviewQuotaHoldReason::DuplicateReviewerAccount => 11,
        ReviewQuotaHoldReason::CrossProviderCollapse => 12,
        ReviewQuotaHoldReason::AllCandidatesExhausted => 13,
        ReviewQuotaHoldReason::NoEligibleBackup => 14,
    }
}

fn record_hold_reason(slot: &mut Option<ReviewQuotaHoldReason>, next: ReviewQuotaHoldReason) {
    match slot {
        None => *slot = Some(next),
        Some(existing) if hold_priority(next) < hold_priority(*existing) => {
            *slot = Some(next);
        }
        Some(_) => {}
    }
}

pub fn evaluate_candidate_quota(input: &CandidateQuotaInput<'_>) -> CandidateQuotaEvaluation {
    evaluate_candidate_quota_with_catalog(input, None)
}

fn evaluate_candidate_quota_with_catalog(
    input: &CandidateQuotaInput<'_>,
    catalog: Option<&ReviewSupportCatalog>,
) -> CandidateQuotaEvaluation {
    let normalized_candidate = ReviewCandidate {
        provider: normalize_provider_key(&input.candidate.provider),
        account_id: input.candidate.account_id.trim().to_string(),
        model: input
            .candidate
            .model
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string),
        effort: input
            .candidate
            .effort
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string),
    };

    let access = input
        .probe
        .map(|p| p.access)
        .unwrap_or(ReviewCandidateAccessState::Unknown);
    let telemetry = input
        .probe
        .map(|p| p.telemetry)
        .unwrap_or(ReviewQuotaTelemetryState::Supported);
    let signal = input
        .probe
        .map(|p| p.signal.clone())
        .unwrap_or(ReviewCandidateRuntimeSignal::Ok);
    let resolved_model = input.probe.and_then(|p| p.resolved_model.as_deref());

    let reconciled = reconcile_matching_windows(
        input.windows,
        &normalized_candidate.provider,
        &normalized_candidate.account_id,
        catalog,
    );

    let mut blocking_windows = Vec::new();
    let mut confirmed_exhausted = false;
    let mut active_recheck: Option<(i64, Option<String>)> = None;
    let mut due_recheck: Option<(i64, Option<String>)> = None;
    let mut recheck_due_now = false;
    let mut window_hold_reason: Option<ReviewQuotaHoldReason> = None;

    if telemetry == ReviewQuotaTelemetryState::Supported {
        for entry in reconciled {
            let w = entry.window;
            let eff_status = entry.status_override.unwrap_or(w.status);

            let scope_match = match w.kind {
                ReviewQuotaWindowKind::ModelScoped => match w
                    .model_scope
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    Some(scope) => match_model_scope(
                        scope,
                        &normalized_candidate.provider,
                        normalized_candidate.model.as_deref(),
                        resolved_model,
                        catalog,
                    ),
                    None => ModelScopeMatch::Indeterminate,
                },
                ReviewQuotaWindowKind::FiveHour
                | ReviewQuotaWindowKind::Weekly
                | ReviewQuotaWindowKind::AccountWide => ModelScopeMatch::Matched,
            };

            if scope_match == ModelScopeMatch::NotMatched {
                continue;
            }

            let cache_stale = is_window_cache_stale(
                w,
                entry.stale_override,
                input.now_ms,
                input.max_cache_age_ms,
            );

            if scope_match == ModelScopeMatch::Indeterminate {
                if eff_status != ReviewQuotaWindowStatus::Available || cache_stale {
                    recheck_due_now = true;
                    record_hold_reason(
                        &mut window_hold_reason,
                        ReviewQuotaHoldReason::UncertainModelScope,
                    );
                    blocking_windows.push(BlockingQuotaWindow {
                        window_id: w.window_id.clone(),
                        kind: w.kind,
                        model_scope: w.model_scope.clone(),
                        status: eff_status,
                        resets_at_ms: w.resets_at_ms,
                        resets_at_raw: w.resets_at_raw.clone(),
                        observed_at_ms: w.observed_at_ms,
                        reset_time_changed: entry.reset_time_changed,
                        recheck_due_now: true,
                    });
                }
                continue;
            }

            match eff_status {
                ReviewQuotaWindowStatus::Exhausted => {
                    if entry.conflicting_reset_time
                        || w.resets_at_invalid
                        || w.resets_at_ms.is_none()
                    {
                        recheck_due_now = true;
                        record_hold_reason(
                            &mut window_hold_reason,
                            ReviewQuotaHoldReason::MissingResetTime,
                        );
                        blocking_windows.push(BlockingQuotaWindow {
                            window_id: w.window_id.clone(),
                            kind: w.kind,
                            model_scope: w.model_scope.clone(),
                            status: eff_status,
                            resets_at_ms: w.resets_at_ms,
                            resets_at_raw: w.resets_at_raw.clone(),
                            observed_at_ms: w.observed_at_ms,
                            reset_time_changed: entry.reset_time_changed,
                            recheck_due_now: true,
                        });
                    } else if let Some(reset_ms) = w.resets_at_ms {
                        if reset_ms <= input.now_ms {
                            recheck_due_now = true;
                            merge_earliest_recheck(
                                &mut due_recheck,
                                Some(reset_ms),
                                w.resets_at_raw.as_deref(),
                            );
                            record_hold_reason(
                                &mut window_hold_reason,
                                ReviewQuotaHoldReason::ResetRecheckRequired,
                            );
                            blocking_windows.push(BlockingQuotaWindow {
                                window_id: w.window_id.clone(),
                                kind: w.kind,
                                model_scope: w.model_scope.clone(),
                                status: eff_status,
                                resets_at_ms: Some(reset_ms),
                                resets_at_raw: w.resets_at_raw.clone(),
                                observed_at_ms: w.observed_at_ms,
                                reset_time_changed: entry.reset_time_changed,
                                recheck_due_now: true,
                            });
                        } else if cache_stale {
                            recheck_due_now = true;
                            merge_earliest_recheck(
                                &mut due_recheck,
                                Some(reset_ms),
                                w.resets_at_raw.as_deref(),
                            );
                            record_hold_reason(
                                &mut window_hold_reason,
                                ReviewQuotaHoldReason::StaleCache,
                            );
                            blocking_windows.push(BlockingQuotaWindow {
                                window_id: w.window_id.clone(),
                                kind: w.kind,
                                model_scope: w.model_scope.clone(),
                                status: eff_status,
                                resets_at_ms: Some(reset_ms),
                                resets_at_raw: w.resets_at_raw.clone(),
                                observed_at_ms: w.observed_at_ms,
                                reset_time_changed: entry.reset_time_changed,
                                recheck_due_now: true,
                            });
                        } else {
                            confirmed_exhausted = true;
                            merge_earliest_recheck(
                                &mut active_recheck,
                                Some(reset_ms),
                                w.resets_at_raw.as_deref(),
                            );
                            blocking_windows.push(BlockingQuotaWindow {
                                window_id: w.window_id.clone(),
                                kind: w.kind,
                                model_scope: w.model_scope.clone(),
                                status: eff_status,
                                resets_at_ms: Some(reset_ms),
                                resets_at_raw: w.resets_at_raw.clone(),
                                observed_at_ms: w.observed_at_ms,
                                reset_time_changed: entry.reset_time_changed,
                                recheck_due_now: false,
                            });
                        }
                    }
                }
                ReviewQuotaWindowStatus::Expired => {
                    recheck_due_now = true;
                    merge_earliest_recheck(
                        &mut due_recheck,
                        w.resets_at_ms,
                        w.resets_at_raw.as_deref(),
                    );
                    record_hold_reason(
                        &mut window_hold_reason,
                        ReviewQuotaHoldReason::ResetRecheckRequired,
                    );
                    blocking_windows.push(BlockingQuotaWindow {
                        window_id: w.window_id.clone(),
                        kind: w.kind,
                        model_scope: w.model_scope.clone(),
                        status: eff_status,
                        resets_at_ms: w.resets_at_ms,
                        resets_at_raw: w.resets_at_raw.clone(),
                        observed_at_ms: w.observed_at_ms,
                        reset_time_changed: entry.reset_time_changed,
                        recheck_due_now: true,
                    });
                }
                ReviewQuotaWindowStatus::Stale => {
                    recheck_due_now = true;
                    merge_earliest_recheck(
                        &mut due_recheck,
                        w.resets_at_ms,
                        w.resets_at_raw.as_deref(),
                    );
                    record_hold_reason(&mut window_hold_reason, ReviewQuotaHoldReason::StaleCache);
                    blocking_windows.push(BlockingQuotaWindow {
                        window_id: w.window_id.clone(),
                        kind: w.kind,
                        model_scope: w.model_scope.clone(),
                        status: eff_status,
                        resets_at_ms: w.resets_at_ms,
                        resets_at_raw: w.resets_at_raw.clone(),
                        observed_at_ms: w.observed_at_ms,
                        reset_time_changed: entry.reset_time_changed,
                        recheck_due_now: true,
                    });
                }
                ReviewQuotaWindowStatus::Unknown => {
                    recheck_due_now = true;
                    record_hold_reason(
                        &mut window_hold_reason,
                        ReviewQuotaHoldReason::UnknownWindowStatus,
                    );
                    blocking_windows.push(BlockingQuotaWindow {
                        window_id: w.window_id.clone(),
                        kind: w.kind,
                        model_scope: w.model_scope.clone(),
                        status: eff_status,
                        resets_at_ms: w.resets_at_ms,
                        resets_at_raw: w.resets_at_raw.clone(),
                        observed_at_ms: w.observed_at_ms,
                        reset_time_changed: entry.reset_time_changed,
                        recheck_due_now: true,
                    });
                }
                ReviewQuotaWindowStatus::Available => {
                    if cache_stale {
                        recheck_due_now = true;
                        record_hold_reason(
                            &mut window_hold_reason,
                            ReviewQuotaHoldReason::StaleCache,
                        );
                        blocking_windows.push(BlockingQuotaWindow {
                            window_id: w.window_id.clone(),
                            kind: w.kind,
                            model_scope: w.model_scope.clone(),
                            status: eff_status,
                            resets_at_ms: w.resets_at_ms,
                            resets_at_raw: w.resets_at_raw.clone(),
                            observed_at_ms: w.observed_at_ms,
                            reset_time_changed: entry.reset_time_changed,
                            recheck_due_now: true,
                        });
                    }
                }
            }
        }
    }

    let chosen_recheck = active_recheck.or(due_recheck);

    if access == ReviewCandidateAccessState::Unknown {
        return CandidateQuotaEvaluation {
            candidate: normalized_candidate,
            availability: CandidateAvailability::Held(ReviewQuotaHoldReason::UnknownAccess),
            permits_fallback: false,
            blocking_windows,
            earliest_recheck_at_ms: chosen_recheck.as_ref().map(|(ms, _)| *ms),
            earliest_recheck_at_raw: chosen_recheck.and_then(|(_, raw)| raw),
            recheck_due_now: true,
            recheck_confirms_availability: false,
        };
    }

    if access == ReviewCandidateAccessState::Revoked {
        return CandidateQuotaEvaluation {
            candidate: normalized_candidate,
            availability: CandidateAvailability::BlockedEntitlementLost,
            permits_fallback: true,
            blocking_windows,
            earliest_recheck_at_ms: chosen_recheck.as_ref().map(|(ms, _)| *ms),
            earliest_recheck_at_raw: chosen_recheck.and_then(|(_, raw)| raw),
            recheck_due_now: false,
            recheck_confirms_availability: false,
        };
    }

    if confirmed_exhausted {
        return CandidateQuotaEvaluation {
            candidate: normalized_candidate,
            availability: CandidateAvailability::BlockedConfirmedExhausted,
            permits_fallback: true,
            blocking_windows,
            earliest_recheck_at_ms: chosen_recheck.as_ref().map(|(ms, _)| *ms),
            earliest_recheck_at_raw: chosen_recheck.and_then(|(_, raw)| raw),
            recheck_due_now: false,
            recheck_confirms_availability: false,
        };
    }

    match signal {
        ReviewCandidateRuntimeSignal::NoResponse => {
            return CandidateQuotaEvaluation {
                candidate: normalized_candidate,
                availability: CandidateAvailability::Held(ReviewQuotaHoldReason::NoResponse),
                permits_fallback: false,
                blocking_windows,
                earliest_recheck_at_ms: chosen_recheck.as_ref().map(|(ms, _)| *ms),
                earliest_recheck_at_raw: chosen_recheck.and_then(|(_, raw)| raw),
                recheck_due_now: true,
                recheck_confirms_availability: false,
            };
        }
        ReviewCandidateRuntimeSignal::TransientFailure => {
            return CandidateQuotaEvaluation {
                candidate: normalized_candidate,
                availability: CandidateAvailability::Held(ReviewQuotaHoldReason::TransientFailure),
                permits_fallback: false,
                blocking_windows,
                earliest_recheck_at_ms: chosen_recheck.as_ref().map(|(ms, _)| *ms),
                earliest_recheck_at_raw: chosen_recheck.and_then(|(_, raw)| raw),
                recheck_due_now: true,
                recheck_confirms_availability: false,
            };
        }
        ReviewCandidateRuntimeSignal::RateLimited429 { retry_after_ms } => {
            let mut merged = chosen_recheck;
            merge_earliest_recheck(&mut merged, retry_after_ms, None);
            let due_now = retry_after_ms.is_none_or(|ts| ts <= input.now_ms) || recheck_due_now;
            return CandidateQuotaEvaluation {
                candidate: normalized_candidate,
                availability: CandidateAvailability::Held(ReviewQuotaHoldReason::RateLimited429),
                permits_fallback: false,
                blocking_windows,
                earliest_recheck_at_ms: merged.as_ref().map(|(ms, _)| *ms),
                earliest_recheck_at_raw: merged.and_then(|(_, raw)| raw),
                recheck_due_now: due_now,
                recheck_confirms_availability: false,
            };
        }
        ReviewCandidateRuntimeSignal::Ok => {}
    }

    if let Some(reason) = window_hold_reason {
        return CandidateQuotaEvaluation {
            candidate: normalized_candidate,
            availability: CandidateAvailability::Held(reason),
            permits_fallback: false,
            blocking_windows,
            earliest_recheck_at_ms: chosen_recheck.as_ref().map(|(ms, _)| *ms),
            earliest_recheck_at_raw: chosen_recheck.and_then(|(_, raw)| raw),
            recheck_due_now,
            recheck_confirms_availability: false,
        };
    }

    CandidateQuotaEvaluation {
        candidate: normalized_candidate,
        availability: CandidateAvailability::Available,
        permits_fallback: false,
        blocking_windows,
        earliest_recheck_at_ms: None,
        earliest_recheck_at_raw: None,
        recheck_due_now: false,
        recheck_confirms_availability: false,
    }
}

fn evaluate_candidate_with_catalog(
    candidate: &ReviewCandidate,
    catalog: &ReviewSupportCatalog,
    probes: &[ReviewCandidateProbe],
    windows: &[ReviewQuotaWindow],
    now_ms: i64,
    max_cache_age_ms: i64,
) -> CandidateQuotaEvaluation {
    let base_probe = find_candidate_probe(probes, candidate, catalog);
    let catalog_resolved = resolve_catalog_model_id(catalog, candidate);
    let effective_probe = match (base_probe, catalog_resolved) {
        (Some(p), Some(resolved)) if p.resolved_model.is_none() => {
            let mut cloned = p.clone();
            cloned.resolved_model = Some(resolved);
            Some(cloned)
        }
        (Some(p), _) => Some(p.clone()),
        (None, _) => None,
    };
    evaluate_candidate_quota_with_catalog(
        &CandidateQuotaInput {
            candidate,
            probe: effective_probe.as_ref(),
            windows,
            now_ms,
            max_cache_age_ms,
        },
        Some(catalog),
    )
}

fn fold_recheck_evidence(evidence: &mut RecheckEvidence, eval: &CandidateQuotaEvaluation) {
    let mut best = evidence
        .earliest_recheck_at_ms
        .map(|ms| (ms, evidence.earliest_recheck_at_raw.clone()));
    merge_earliest_recheck(
        &mut best,
        eval.earliest_recheck_at_ms,
        eval.earliest_recheck_at_raw.as_deref(),
    );
    evidence.earliest_recheck_at_ms = best.as_ref().map(|(ms, _)| *ms);
    evidence.earliest_recheck_at_raw = best.and_then(|(_, raw)| raw);
    evidence.recheck_due_now |= eval.recheck_due_now;
    evidence.recheck_confirms_availability = false;
    evidence
        .blocking_windows
        .extend(eval.blocking_windows.iter().cloned());
}

fn would_collapse_cross_provider_floor(
    slot_id: &str,
    candidate_provider: &str,
    floor: ReviewFloor,
    min_approvals: u8,
    total_policy_slots: usize,
    other_slot_assignments: &[RoundSlotAssignment],
) -> bool {
    if floor != ReviewFloor::CrossProvider {
        return false;
    }
    let required = usize::from(floor.required_approvals(min_approvals));
    let mut other_slot_ids = BTreeSet::new();
    let mut providers = BTreeSet::new();
    let norm_slot = slot_id.trim();

    for assignment in other_slot_assignments {
        let assigned_slot = assignment.slot_id.trim();
        if assigned_slot.is_empty() || assigned_slot == norm_slot {
            continue;
        }
        other_slot_ids.insert(assigned_slot.to_string());
        let p = normalize_provider_key(&assignment.provider);
        if !p.is_empty() {
            providers.insert(p);
        }
    }

    let cand_provider = normalize_provider_key(candidate_provider);
    if !cand_provider.is_empty() {
        providers.insert(cand_provider);
    }

    let assigned_total = 1usize.saturating_add(other_slot_ids.len());
    let unassigned_slots = total_policy_slots.saturating_sub(assigned_total);
    let max_achievable_providers = providers.len().saturating_add(unassigned_slots);
    max_achievable_providers < required
}

fn is_account_used_by_other_slot(
    slot_id: &str,
    candidate_account: &(String, String),
    other_slot_assignments: &[RoundSlotAssignment],
) -> bool {
    let norm_slot = slot_id.trim();
    other_slot_assignments.iter().any(|assignment| {
        let assigned_slot = assignment.slot_id.trim();
        !assigned_slot.is_empty()
            && assigned_slot != norm_slot
            && canonical_account_key(&assignment.provider, &assignment.account_id)
                == *candidate_account
    })
}

pub fn select_slot_reviewer_candidate(
    input: &SlotReviewerSelectionInput<'_>,
) -> SlotReviewerSelection {
    let slot_id = input.slot.id.trim().to_string();
    let primary_account_key =
        canonical_account_key(&input.slot.primary.provider, &input.slot.primary.account_id);
    let primary_probe = find_candidate_probe(input.probes, &input.slot.primary, input.catalog);
    let primary_billing = primary_probe
        .map(|p| p.billing_mode)
        .unwrap_or(ReviewCandidateBillingMode::Unknown);
    let primary_eval = evaluate_candidate_with_catalog(
        &input.slot.primary,
        input.catalog,
        input.probes,
        input.windows,
        input.now_ms,
        input.max_cache_age_ms,
    );

    let mut evidence = RecheckEvidence {
        earliest_recheck_at_ms: None,
        earliest_recheck_at_raw: None,
        recheck_due_now: false,
        recheck_confirms_availability: false,
        blocking_windows: Vec::new(),
    };
    fold_recheck_evidence(&mut evidence, &primary_eval);

    match &input.trigger {
        ReviewFallbackTrigger::RequestChanges => {
            return SlotReviewerSelection {
                slot_id,
                decision: SlotReviewerDecision::RefuseFallback {
                    reason: FallbackRefusalReason::ChangesVerdictCannotFallback,
                },
                selected_evaluation: None,
                primary_evaluation: Some(primary_eval),
                skipped_backups: Vec::new(),
                recheck_evidence: None,
            };
        }
        ReviewFallbackTrigger::RateLimited429 { retry_after_ms } => {
            let mut best = evidence
                .earliest_recheck_at_ms
                .map(|ms| (ms, evidence.earliest_recheck_at_raw.clone()));
            merge_earliest_recheck(&mut best, *retry_after_ms, None);
            evidence.earliest_recheck_at_ms = best.as_ref().map(|(ms, _)| *ms);
            evidence.earliest_recheck_at_raw = best.and_then(|(_, raw)| raw);
            evidence.recheck_due_now |= retry_after_ms.is_none_or(|ts| ts <= input.now_ms);
            return SlotReviewerSelection {
                slot_id,
                decision: SlotReviewerDecision::Hold {
                    reason: ReviewQuotaHoldReason::RateLimited429,
                },
                selected_evaluation: None,
                primary_evaluation: Some(primary_eval),
                skipped_backups: Vec::new(),
                recheck_evidence: Some(evidence),
            };
        }
        ReviewFallbackTrigger::TransientFailure => {
            evidence.recheck_due_now = true;
            return SlotReviewerSelection {
                slot_id,
                decision: SlotReviewerDecision::Hold {
                    reason: ReviewQuotaHoldReason::TransientFailure,
                },
                selected_evaluation: None,
                primary_evaluation: Some(primary_eval),
                skipped_backups: Vec::new(),
                recheck_evidence: Some(evidence),
            };
        }
        ReviewFallbackTrigger::NoResponse => {
            evidence.recheck_due_now = true;
            return SlotReviewerSelection {
                slot_id,
                decision: SlotReviewerDecision::Hold {
                    reason: ReviewQuotaHoldReason::NoResponse,
                },
                selected_evaluation: None,
                primary_evaluation: Some(primary_eval),
                skipped_backups: Vec::new(),
                recheck_evidence: Some(evidence),
            };
        }
        ReviewFallbackTrigger::UnknownAccess => {
            evidence.recheck_due_now = true;
            return SlotReviewerSelection {
                slot_id,
                decision: SlotReviewerDecision::Hold {
                    reason: ReviewQuotaHoldReason::UnknownAccess,
                },
                selected_evaluation: None,
                primary_evaluation: Some(primary_eval),
                skipped_backups: Vec::new(),
                recheck_evidence: Some(evidence),
            };
        }
        ReviewFallbackTrigger::Initial => {
            let primary_already_attempted = input.attempted_candidates.iter().any(|attempted| {
                canonical_account_key(&attempted.provider, &attempted.account_id)
                    == primary_account_key
            });

            if !primary_already_attempted {
                match primary_eval.availability {
                    CandidateAvailability::Available => {
                        let validated_primary = match validate_candidate(
                            &input.slot.primary,
                            &slot_id,
                            input.catalog,
                        ) {
                            Ok(cand) => cand,
                            Err(_) => {
                                evidence.recheck_due_now = true;
                                return SlotReviewerSelection {
                                    slot_id,
                                    decision: SlotReviewerDecision::Hold {
                                        reason: ReviewQuotaHoldReason::CandidateNotInCatalog,
                                    },
                                    selected_evaluation: None,
                                    primary_evaluation: Some(primary_eval),
                                    skipped_backups: Vec::new(),
                                    recheck_evidence: Some(evidence),
                                };
                            }
                        };
                        if is_account_used_by_other_slot(
                            &slot_id,
                            &primary_account_key,
                            input.other_slot_assignments,
                        ) {
                            return SlotReviewerSelection {
                                slot_id,
                                decision: SlotReviewerDecision::Hold {
                                    reason: ReviewQuotaHoldReason::DuplicateReviewerAccount,
                                },
                                selected_evaluation: None,
                                primary_evaluation: Some(primary_eval),
                                skipped_backups: Vec::new(),
                                recheck_evidence: Some(evidence),
                            };
                        }
                        if would_collapse_cross_provider_floor(
                            &slot_id,
                            &validated_primary.provider,
                            input.floor,
                            input.min_approvals,
                            input.total_policy_slots,
                            input.other_slot_assignments,
                        ) {
                            return SlotReviewerSelection {
                                slot_id,
                                decision: SlotReviewerDecision::Hold {
                                    reason: ReviewQuotaHoldReason::CrossProviderCollapse,
                                },
                                selected_evaluation: None,
                                primary_evaluation: Some(primary_eval),
                                skipped_backups: Vec::new(),
                                recheck_evidence: Some(evidence),
                            };
                        }
                        return SlotReviewerSelection {
                            slot_id,
                            decision: SlotReviewerDecision::UsePrimary {
                                candidate: validated_primary,
                            },
                            selected_evaluation: Some(primary_eval.clone()),
                            primary_evaluation: Some(primary_eval),
                            skipped_backups: Vec::new(),
                            recheck_evidence: None,
                        };
                    }
                    CandidateAvailability::Held(reason) => {
                        return SlotReviewerSelection {
                            slot_id,
                            decision: SlotReviewerDecision::Hold { reason },
                            selected_evaluation: None,
                            primary_evaluation: Some(primary_eval),
                            skipped_backups: Vec::new(),
                            recheck_evidence: Some(evidence),
                        };
                    }
                    CandidateAvailability::BlockedConfirmedExhausted
                    | CandidateAvailability::BlockedEntitlementLost => {}
                }
            } else if !primary_eval.permits_fallback {
                let reason = match primary_eval.availability {
                    CandidateAvailability::Held(r) => r,
                    _ => ReviewQuotaHoldReason::NoEligibleBackup,
                };
                return SlotReviewerSelection {
                    slot_id,
                    decision: SlotReviewerDecision::Hold { reason },
                    selected_evaluation: None,
                    primary_evaluation: Some(primary_eval),
                    skipped_backups: Vec::new(),
                    recheck_evidence: Some(evidence),
                };
            }
        }
        ReviewFallbackTrigger::ConfirmedExhausted | ReviewFallbackTrigger::EntitlementLost => {}
    }

    let mut attempted_accounts: BTreeSet<(String, String)> = BTreeSet::new();
    attempted_accounts.insert(primary_account_key.clone());
    let mut saw_exhausted_or_revoked_backup = false;

    for attempted in input.attempted_candidates {
        let acct_key = canonical_account_key(&attempted.provider, &attempted.account_id);
        if attempted_accounts.insert(acct_key) {
            let attempted_eval = evaluate_candidate_with_catalog(
                attempted,
                input.catalog,
                input.probes,
                input.windows,
                input.now_ms,
                input.max_cache_age_ms,
            );
            if matches!(
                attempted_eval.availability,
                CandidateAvailability::BlockedConfirmedExhausted
                    | CandidateAvailability::BlockedEntitlementLost
            ) {
                saw_exhausted_or_revoked_backup = true;
            }
            fold_recheck_evidence(&mut evidence, &attempted_eval);
        }
    }

    let mut seen_backup_accounts = BTreeSet::new();
    let mut skipped_backups = Vec::new();

    for (backup_index, backup) in input.slot.backups.iter().enumerate() {
        let backup_account_key = canonical_account_key(&backup.provider, &backup.account_id);

        if backup_account_key == primary_account_key {
            skipped_backups.push(SkippedBackupCandidate {
                backup_index,
                candidate: backup.clone(),
                reason: BackupSkipReason::OriginalAccountReinvocation,
                evaluation: None,
            });
            continue;
        }

        if attempted_accounts.contains(&backup_account_key)
            || !seen_backup_accounts.insert(backup_account_key.clone())
        {
            skipped_backups.push(SkippedBackupCandidate {
                backup_index,
                candidate: backup.clone(),
                reason: BackupSkipReason::FallbackCycleDetected,
                evaluation: None,
            });
            continue;
        }

        let validated_backup = match validate_candidate(backup, &slot_id, input.catalog) {
            Ok(cand) => cand,
            Err(err) => {
                skipped_backups.push(SkippedBackupCandidate {
                    backup_index,
                    candidate: backup.clone(),
                    reason: BackupSkipReason::NotInSupportCatalog(err.code),
                    evaluation: None,
                });
                continue;
            }
        };

        let backup_probe = find_candidate_probe(input.probes, &validated_backup, input.catalog);
        let backup_billing = backup_probe
            .map(|p| p.billing_mode)
            .unwrap_or(ReviewCandidateBillingMode::Unknown);
        if backup_billing == ReviewCandidateBillingMode::PaidApi
            && primary_billing != ReviewCandidateBillingMode::PaidApi
        {
            skipped_backups.push(SkippedBackupCandidate {
                backup_index,
                candidate: validated_backup,
                reason: BackupSkipReason::UnauthorizedPaidSwitch,
                evaluation: None,
            });
            continue;
        }
        if backup_billing == ReviewCandidateBillingMode::Unknown
            || primary_billing == ReviewCandidateBillingMode::Unknown
            || backup_billing != primary_billing
        {
            skipped_backups.push(SkippedBackupCandidate {
                backup_index,
                candidate: validated_backup,
                reason: BackupSkipReason::BillingModeMismatch,
                evaluation: None,
            });
            continue;
        }

        if is_account_used_by_other_slot(
            &slot_id,
            &backup_account_key,
            input.other_slot_assignments,
        ) {
            skipped_backups.push(SkippedBackupCandidate {
                backup_index,
                candidate: validated_backup,
                reason: BackupSkipReason::DuplicateReviewerAccount,
                evaluation: None,
            });
            continue;
        }

        if would_collapse_cross_provider_floor(
            &slot_id,
            &validated_backup.provider,
            input.floor,
            input.min_approvals,
            input.total_policy_slots,
            input.other_slot_assignments,
        ) {
            skipped_backups.push(SkippedBackupCandidate {
                backup_index,
                candidate: validated_backup,
                reason: BackupSkipReason::CrossProviderCollapse,
                evaluation: None,
            });
            continue;
        }

        let backup_eval = evaluate_candidate_with_catalog(
            &validated_backup,
            input.catalog,
            input.probes,
            input.windows,
            input.now_ms,
            input.max_cache_age_ms,
        );

        match backup_eval.availability {
            CandidateAvailability::Available => {
                return SlotReviewerSelection {
                    slot_id,
                    decision: SlotReviewerDecision::UseBackup {
                        backup_index,
                        candidate: validated_backup,
                    },
                    selected_evaluation: Some(backup_eval),
                    primary_evaluation: Some(primary_eval),
                    skipped_backups,
                    recheck_evidence: None,
                };
            }
            CandidateAvailability::BlockedConfirmedExhausted => {
                saw_exhausted_or_revoked_backup = true;
                fold_recheck_evidence(&mut evidence, &backup_eval);
                skipped_backups.push(SkippedBackupCandidate {
                    backup_index,
                    candidate: validated_backup,
                    reason: BackupSkipReason::QuotaExhausted,
                    evaluation: Some(backup_eval),
                });
            }
            CandidateAvailability::BlockedEntitlementLost => {
                saw_exhausted_or_revoked_backup = true;
                fold_recheck_evidence(&mut evidence, &backup_eval);
                skipped_backups.push(SkippedBackupCandidate {
                    backup_index,
                    candidate: validated_backup,
                    reason: BackupSkipReason::EntitlementLost,
                    evaluation: Some(backup_eval),
                });
            }
            CandidateAvailability::Held(hold_reason) => {
                fold_recheck_evidence(&mut evidence, &backup_eval);
                skipped_backups.push(SkippedBackupCandidate {
                    backup_index,
                    candidate: validated_backup,
                    reason: BackupSkipReason::Held(hold_reason),
                    evaluation: Some(backup_eval),
                });
                return SlotReviewerSelection {
                    slot_id,
                    decision: SlotReviewerDecision::Hold {
                        reason: hold_reason,
                    },
                    selected_evaluation: None,
                    primary_evaluation: Some(primary_eval),
                    skipped_backups,
                    recheck_evidence: Some(evidence),
                };
            }
        }
    }

    let hold_reason = if input.slot.backups.is_empty() || saw_exhausted_or_revoked_backup {
        ReviewQuotaHoldReason::AllCandidatesExhausted
    } else {
        ReviewQuotaHoldReason::NoEligibleBackup
    };

    SlotReviewerSelection {
        slot_id,
        decision: SlotReviewerDecision::Hold {
            reason: hold_reason,
        },
        selected_evaluation: None,
        primary_evaluation: Some(primary_eval),
        skipped_backups,
        recheck_evidence: Some(evidence),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::review_policy::{ReviewModelSupport, ReviewProviderSupport};
    use alloc::vec;

    const T0: i64 = 1_765_000_000_000;
    const FIVE_H_MS: i64 = 5 * 3_600_000;
    const WEEK_MS: i64 = 7 * 86_400_000;

    fn sample_catalog() -> ReviewSupportCatalog {
        ReviewSupportCatalog {
            providers: vec![
                ReviewProviderSupport {
                    provider: "claude".to_string(),
                    usable: true,
                    unusable_reason: None,
                    supports_effort: true,
                    allowed_accounts: vec![
                        "acc-c1".to_string(),
                        "acc-c2".to_string(),
                        "acc-c-paid".to_string(),
                    ],
                    models: vec![
                        ReviewModelSupport {
                            id: "claude-opus-5-5".to_string(),
                            resolved_id: Some("claude-opus-5-5-202612".to_string()),
                            efforts: Some(vec!["medium".to_string(), "high".to_string()]),
                        },
                        ReviewModelSupport {
                            id: "claude-sonnet-4-6".to_string(),
                            resolved_id: None,
                            efforts: Some(vec!["medium".to_string(), "high".to_string()]),
                        },
                    ],
                    enforce_model_catalog: true,
                },
                ReviewProviderSupport {
                    provider: "codex".to_string(),
                    usable: true,
                    unusable_reason: None,
                    supports_effort: true,
                    allowed_accounts: vec![
                        "acc-x1".to_string(),
                        "acc-x2".to_string(),
                        "acc-x-paid".to_string(),
                    ],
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

    fn cand(provider: &str, account_id: &str, model: Option<&str>) -> ReviewCandidate {
        ReviewCandidate {
            provider: provider.to_string(),
            account_id: account_id.to_string(),
            model: model.map(ToString::to_string),
            effort: Some("high".to_string()),
        }
    }

    fn active_sub_probe(provider: &str, account_id: &str) -> ReviewCandidateProbe {
        ReviewCandidateProbe {
            provider: provider.to_string(),
            account_id: account_id.to_string(),
            model: None,
            access: ReviewCandidateAccessState::Active,
            billing_mode: ReviewCandidateBillingMode::Subscription,
            telemetry: ReviewQuotaTelemetryState::Supported,
            signal: ReviewCandidateRuntimeSignal::Ok,
            resolved_model: None,
        }
    }

    fn window(
        provider: &str,
        account_id: &str,
        window_id: &str,
        status: ReviewQuotaWindowStatus,
        resets_at_ms: Option<i64>,
        observed_at_ms: Option<i64>,
    ) -> ReviewQuotaWindow {
        let (kind, model_scope) = classify_quota_window_id(window_id, None);
        ReviewQuotaWindow {
            provider: provider.to_string(),
            account_id: account_id.to_string(),
            window_id: window_id.to_string(),
            kind,
            model_scope,
            status,
            resets_at_ms,
            resets_at_raw: None,
            resets_at_invalid: false,
            observed_at_ms,
            stale: false,
        }
    }

    #[test]
    fn scope_isolation_and_overlapping_five_hour_weekly_model_limits() {
        let opus_c1 = cand("claude", "acc-c1", Some("claude-opus-5-5"));
        let sonnet_c1 = cand("claude", "acc-c1", Some("claude-sonnet-4-6"));
        let opus_c2 = cand("claude", "acc-c2", Some("claude-opus-5-5"));
        let unknown_model_c1 = cand("claude", "acc-c1", None);
        let probe_c1 = active_sub_probe("claude", "acc-c1");
        let probe_c2 = active_sub_probe("claude", "acc-c2");

        let only_opus_limited = vec![
            window(
                "claude",
                "acc-c1",
                "5h",
                ReviewQuotaWindowStatus::Available,
                None,
                Some(T0 - 1_000),
            ),
            window(
                "claude",
                "acc-c1",
                "weekly-opus",
                ReviewQuotaWindowStatus::Exhausted,
                Some(T0 + WEEK_MS),
                Some(T0 - 1_000),
            ),
        ];

        let opus_eval = evaluate_candidate_quota(&CandidateQuotaInput {
            candidate: &opus_c1,
            probe: Some(&probe_c1),
            windows: &only_opus_limited,
            now_ms: T0,
            max_cache_age_ms: DEFAULT_QUOTA_CACHE_MAX_AGE_MS,
        });
        assert_eq!(
            opus_eval.availability,
            CandidateAvailability::BlockedConfirmedExhausted
        );
        assert!(opus_eval.permits_fallback);
        assert_eq!(opus_eval.earliest_recheck_at_ms, Some(T0 + WEEK_MS));
        assert!(!opus_eval.recheck_confirms_availability);

        let sonnet_eval = evaluate_candidate_quota(&CandidateQuotaInput {
            candidate: &sonnet_c1,
            probe: Some(&probe_c1),
            windows: &only_opus_limited,
            now_ms: T0,
            max_cache_age_ms: DEFAULT_QUOTA_CACHE_MAX_AGE_MS,
        });
        assert_eq!(sonnet_eval.availability, CandidateAvailability::Available);

        let c2_eval = evaluate_candidate_quota(&CandidateQuotaInput {
            candidate: &opus_c2,
            probe: Some(&probe_c2),
            windows: &only_opus_limited,
            now_ms: T0,
            max_cache_age_ms: DEFAULT_QUOTA_CACHE_MAX_AGE_MS,
        });
        assert_eq!(c2_eval.availability, CandidateAvailability::Available);

        let unknown_model_eval = evaluate_candidate_quota(&CandidateQuotaInput {
            candidate: &unknown_model_c1,
            probe: Some(&probe_c1),
            windows: &only_opus_limited,
            now_ms: T0,
            max_cache_age_ms: DEFAULT_QUOTA_CACHE_MAX_AGE_MS,
        });
        assert_eq!(
            unknown_model_eval.availability,
            CandidateAvailability::Held(ReviewQuotaHoldReason::UncertainModelScope)
        );
        assert!(!unknown_model_eval.permits_fallback);

        let overlapping = vec![
            window(
                "claude",
                "acc-c1",
                "5h",
                ReviewQuotaWindowStatus::Exhausted,
                Some(T0 + FIVE_H_MS),
                Some(T0 - 500),
            ),
            window(
                "claude",
                "acc-c1",
                "weekly",
                ReviewQuotaWindowStatus::Exhausted,
                Some(T0 + WEEK_MS),
                Some(T0 - 500),
            ),
            window(
                "claude",
                "acc-c1",
                "weekly-opus",
                ReviewQuotaWindowStatus::Exhausted,
                Some(T0 + 2 * FIVE_H_MS),
                Some(T0 - 500),
            ),
        ];

        let overlap_eval = evaluate_candidate_quota(&CandidateQuotaInput {
            candidate: &opus_c1,
            probe: Some(&probe_c1),
            windows: &overlapping,
            now_ms: T0,
            max_cache_age_ms: DEFAULT_QUOTA_CACHE_MAX_AGE_MS,
        });
        assert_eq!(
            overlap_eval.availability,
            CandidateAvailability::BlockedConfirmedExhausted
        );
        assert_eq!(overlap_eval.blocking_windows.len(), 3);
        assert_eq!(overlap_eval.earliest_recheck_at_ms, Some(T0 + FIVE_H_MS));
        assert!(!overlap_eval.recheck_confirms_availability);

        let after_5h_cleared = vec![
            window(
                "claude",
                "acc-c1",
                "5h",
                ReviewQuotaWindowStatus::Available,
                None,
                Some(T0 + FIVE_H_MS + 1),
            ),
            window(
                "claude",
                "acc-c1",
                "weekly",
                ReviewQuotaWindowStatus::Exhausted,
                Some(T0 + WEEK_MS),
                Some(T0 + FIVE_H_MS + 1),
            ),
        ];
        let still_weekly_blocked = evaluate_candidate_quota(&CandidateQuotaInput {
            candidate: &sonnet_c1,
            probe: Some(&probe_c1),
            windows: &after_5h_cleared,
            now_ms: T0 + FIVE_H_MS + 1,
            max_cache_age_ms: DEFAULT_QUOTA_CACHE_MAX_AGE_MS,
        });
        assert_eq!(
            still_weekly_blocked.availability,
            CandidateAvailability::BlockedConfirmedExhausted
        );
        assert_eq!(
            still_weekly_blocked.earliest_recheck_at_ms,
            Some(T0 + WEEK_MS)
        );
    }

    #[test]
    fn one_millisecond_reset_boundaries_never_treat_reset_as_availability_proof() {
        let target = cand("claude", "acc-c1", Some("claude-opus-5-5"));
        let probe = active_sub_probe("claude", "acc-c1");
        let reset_at = T0 + 10_000;
        let cached = vec![window(
            "claude",
            "acc-c1",
            "5h",
            ReviewQuotaWindowStatus::Exhausted,
            Some(reset_at),
            Some(reset_at - 1_000),
        )];

        let before_1ms = evaluate_candidate_quota(&CandidateQuotaInput {
            candidate: &target,
            probe: Some(&probe),
            windows: &cached,
            now_ms: reset_at - 1,
            max_cache_age_ms: DEFAULT_QUOTA_CACHE_MAX_AGE_MS,
        });
        assert_eq!(
            before_1ms.availability,
            CandidateAvailability::BlockedConfirmedExhausted
        );
        assert!(before_1ms.permits_fallback);
        assert!(!before_1ms.recheck_due_now);

        for now in [reset_at, reset_at + 1] {
            let at_or_after = evaluate_candidate_quota(&CandidateQuotaInput {
                candidate: &target,
                probe: Some(&probe),
                windows: &cached,
                now_ms: now,
                max_cache_age_ms: DEFAULT_QUOTA_CACHE_MAX_AGE_MS,
            });
            assert_eq!(
                at_or_after.availability,
                CandidateAvailability::Held(ReviewQuotaHoldReason::ResetRecheckRequired)
            );
            assert!(!at_or_after.permits_fallback);
            assert!(at_or_after.recheck_due_now);
            assert!(!at_or_after.recheck_confirms_availability);
        }

        let refreshed_ok = vec![
            cached[0].clone(),
            window(
                "claude",
                "acc-c1",
                "5h",
                ReviewQuotaWindowStatus::Available,
                None,
                Some(reset_at + 1),
            ),
        ];
        let confirmed_clear = evaluate_candidate_quota(&CandidateQuotaInput {
            candidate: &target,
            probe: Some(&probe),
            windows: &refreshed_ok,
            now_ms: reset_at + 1,
            max_cache_age_ms: DEFAULT_QUOTA_CACHE_MAX_AGE_MS,
        });
        assert_eq!(
            confirmed_clear.availability,
            CandidateAvailability::Available
        );
    }

    #[test]
    fn missing_changed_conflicting_reset_and_stale_cache_fail_closed() {
        let target = cand("claude", "acc-c1", Some("claude-opus-5-5"));
        let probe = active_sub_probe("claude", "acc-c1");

        let missing_reset = vec![window(
            "claude",
            "acc-c1",
            "5h",
            ReviewQuotaWindowStatus::Exhausted,
            None,
            Some(T0 - 1_000),
        )];
        let missing_eval = evaluate_candidate_quota(&CandidateQuotaInput {
            candidate: &target,
            probe: Some(&probe),
            windows: &missing_reset,
            now_ms: T0,
            max_cache_age_ms: DEFAULT_QUOTA_CACHE_MAX_AGE_MS,
        });
        assert_eq!(
            missing_eval.availability,
            CandidateAvailability::Held(ReviewQuotaHoldReason::MissingResetTime)
        );
        assert!(!missing_eval.permits_fallback);

        let moved_later = vec![
            window(
                "claude",
                "acc-c1",
                "5h",
                ReviewQuotaWindowStatus::Exhausted,
                Some(T0 + 5_000),
                Some(T0 + 1_000),
            ),
            window(
                "claude",
                "acc-c1",
                "5h",
                ReviewQuotaWindowStatus::Exhausted,
                Some(T0 + 9_000),
                Some(T0 + 4_000),
            ),
        ];
        let moved_eval = evaluate_candidate_quota(&CandidateQuotaInput {
            candidate: &target,
            probe: Some(&probe),
            windows: &moved_later,
            now_ms: T0 + 5_001,
            max_cache_age_ms: DEFAULT_QUOTA_CACHE_MAX_AGE_MS,
        });
        assert_eq!(
            moved_eval.availability,
            CandidateAvailability::BlockedConfirmedExhausted
        );
        assert_eq!(moved_eval.earliest_recheck_at_ms, Some(T0 + 9_000));
        assert!(moved_eval.blocking_windows[0].reset_time_changed);

        let conflicting_same_ts = vec![
            window(
                "claude",
                "acc-c1",
                "5h",
                ReviewQuotaWindowStatus::Exhausted,
                Some(T0 + 5_000),
                Some(T0 - 100),
            ),
            window(
                "claude",
                "acc-c1",
                "5h",
                ReviewQuotaWindowStatus::Exhausted,
                Some(T0 + 9_000),
                Some(T0 - 100),
            ),
        ];
        let conflict_eval = evaluate_candidate_quota(&CandidateQuotaInput {
            candidate: &target,
            probe: Some(&probe),
            windows: &conflicting_same_ts,
            now_ms: T0,
            max_cache_age_ms: DEFAULT_QUOTA_CACHE_MAX_AGE_MS,
        });
        assert_eq!(
            conflict_eval.availability,
            CandidateAvailability::Held(ReviewQuotaHoldReason::MissingResetTime)
        );

        let stale_ok = vec![window(
            "claude",
            "acc-c1",
            "5h",
            ReviewQuotaWindowStatus::Available,
            None,
            Some(T0 - DEFAULT_QUOTA_CACHE_MAX_AGE_MS - 1),
        )];
        let stale_ok_eval = evaluate_candidate_quota(&CandidateQuotaInput {
            candidate: &target,
            probe: Some(&probe),
            windows: &stale_ok,
            now_ms: T0,
            max_cache_age_ms: DEFAULT_QUOTA_CACHE_MAX_AGE_MS,
        });
        assert_eq!(
            stale_ok_eval.availability,
            CandidateAvailability::Held(ReviewQuotaHoldReason::StaleCache)
        );

        let mut expired_win = window(
            "claude",
            "acc-c1",
            "5h",
            ReviewQuotaWindowStatus::Expired,
            Some(T0 - 1),
            Some(T0 - 1_000),
        );
        expired_win.stale = true;
        let expired_eval = evaluate_candidate_quota(&CandidateQuotaInput {
            candidate: &target,
            probe: Some(&probe),
            windows: &[expired_win],
            now_ms: T0,
            max_cache_age_ms: DEFAULT_QUOTA_CACHE_MAX_AGE_MS,
        });
        assert_eq!(
            expired_eval.availability,
            CandidateAvailability::Held(ReviewQuotaHoldReason::ResetRecheckRequired)
        );
    }

    #[test]
    fn distinguishes_429_transient_no_response_unknown_access_and_unsupported_telemetry() {
        let catalog = sample_catalog();
        let slot = ReviewSlot {
            id: "slot-a".to_string(),
            primary: cand("claude", "acc-c1", Some("claude-opus-5-5")),
            backups: vec![cand("codex", "acc-x1", Some("gpt-6-3-astra"))],
        };

        for (signal, expected_reason) in [
            (
                ReviewCandidateRuntimeSignal::RateLimited429 {
                    retry_after_ms: Some(T0 + 30_000),
                },
                ReviewQuotaHoldReason::RateLimited429,
            ),
            (
                ReviewCandidateRuntimeSignal::TransientFailure,
                ReviewQuotaHoldReason::TransientFailure,
            ),
            (
                ReviewCandidateRuntimeSignal::NoResponse,
                ReviewQuotaHoldReason::NoResponse,
            ),
        ] {
            let mut primary_probe = active_sub_probe("claude", "acc-c1");
            primary_probe.signal = signal;
            let probes = vec![primary_probe, active_sub_probe("codex", "acc-x1")];
            let selection = select_slot_reviewer_candidate(&SlotReviewerSelectionInput {
                slot: &slot,
                floor: ReviewFloor::CrossProvider,
                min_approvals: 2,
                total_policy_slots: 2,
                catalog: &catalog,
                probes: &probes,
                windows: &[],
                attempted_candidates: &[],
                other_slot_assignments: &[],
                trigger: ReviewFallbackTrigger::Initial,
                now_ms: T0,
                max_cache_age_ms: DEFAULT_QUOTA_CACHE_MAX_AGE_MS,
            });
            assert_eq!(
                selection.decision,
                SlotReviewerDecision::Hold {
                    reason: expected_reason
                }
            );
            assert!(selection.skipped_backups.is_empty());
        }

        let mut unknown_access_probe = active_sub_probe("claude", "acc-c1");
        unknown_access_probe.access = ReviewCandidateAccessState::Unknown;
        let unknown_sel = select_slot_reviewer_candidate(&SlotReviewerSelectionInput {
            slot: &slot,
            floor: ReviewFloor::CrossProvider,
            min_approvals: 2,
            total_policy_slots: 2,
            catalog: &catalog,
            probes: &[unknown_access_probe, active_sub_probe("codex", "acc-x1")],
            windows: &[window(
                "claude",
                "acc-c1",
                "5h",
                ReviewQuotaWindowStatus::Exhausted,
                Some(T0 + FIVE_H_MS),
                Some(T0 - 1_000),
            )],
            attempted_candidates: &[],
            other_slot_assignments: &[],
            trigger: ReviewFallbackTrigger::Initial,
            now_ms: T0,
            max_cache_age_ms: DEFAULT_QUOTA_CACHE_MAX_AGE_MS,
        });
        assert_eq!(
            unknown_sel.decision,
            SlotReviewerDecision::Hold {
                reason: ReviewQuotaHoldReason::UnknownAccess
            }
        );

        let mut no_telemetry_probe = active_sub_probe("claude", "acc-c1");
        no_telemetry_probe.telemetry = ReviewQuotaTelemetryState::Unsupported;
        no_telemetry_probe.access = ReviewCandidateAccessState::EndingAtPeriodEnd;
        let no_tel_sel = select_slot_reviewer_candidate(&SlotReviewerSelectionInput {
            slot: &slot,
            floor: ReviewFloor::CrossProvider,
            min_approvals: 2,
            total_policy_slots: 2,
            catalog: &catalog,
            probes: &[no_telemetry_probe],
            windows: &[],
            attempted_candidates: &[],
            other_slot_assignments: &[],
            trigger: ReviewFallbackTrigger::Initial,
            now_ms: T0,
            max_cache_age_ms: DEFAULT_QUOTA_CACHE_MAX_AGE_MS,
        });
        assert!(matches!(
            no_tel_sel.decision,
            SlotReviewerDecision::UsePrimary { .. }
        ));
    }

    #[test]
    fn fallback_blocks_original_reinvocation_cycles_double_approval_and_paid_switch() {
        let catalog = sample_catalog();
        let slot = ReviewSlot {
            id: "slot-a".to_string(),
            primary: cand("claude", "acc-c1", Some("claude-opus-5-5")),
            backups: vec![
                cand("claude-code", "acc-c1", Some("claude-sonnet-4-6")),
                cand("claude", "acc-c2", Some("claude-opus-5-5")),
                cand("codex", "acc-x-paid", Some("gpt-6-3-astra")),
                cand("codex", "acc-x1", Some("gpt-6-3-astra")),
                cand("codex", "acc-x2", Some("gpt-6-3-astra")),
                cand("agy", "acc-g1", Some("gemini-4-neon")),
            ],
        };

        let mut paid_probe = active_sub_probe("codex", "acc-x-paid");
        paid_probe.billing_mode = ReviewCandidateBillingMode::PaidApi;

        let probes = vec![
            active_sub_probe("claude", "acc-c1"),
            active_sub_probe("claude", "acc-c2"),
            paid_probe,
            active_sub_probe("codex", "acc-x1"),
            active_sub_probe("codex", "acc-x2"),
            active_sub_probe("agy", "acc-g1"),
        ];
        let windows = vec![window(
            "claude",
            "acc-c1",
            "5h",
            ReviewQuotaWindowStatus::Exhausted,
            Some(T0 + FIVE_H_MS),
            Some(T0 - 1_000),
        )];
        let attempted = vec![
            cand("claude", "acc-c1", Some("claude-opus-5-5")),
            cand("claude", "acc-c2", Some("claude-opus-5-5")),
        ];
        let other_slots = vec![RoundSlotAssignment {
            slot_id: "slot-b".to_string(),
            provider: "codex".to_string(),
            account_id: "acc-x1".to_string(),
        }];

        let selection = select_slot_reviewer_candidate(&SlotReviewerSelectionInput {
            slot: &slot,
            floor: ReviewFloor::CrossProvider,
            min_approvals: 2,
            total_policy_slots: 2,
            catalog: &catalog,
            probes: &probes,
            windows: &windows,
            attempted_candidates: &attempted,
            other_slot_assignments: &other_slots,
            trigger: ReviewFallbackTrigger::ConfirmedExhausted,
            now_ms: T0,
            max_cache_age_ms: DEFAULT_QUOTA_CACHE_MAX_AGE_MS,
        });

        assert_eq!(
            selection.decision,
            SlotReviewerDecision::UseBackup {
                backup_index: 5,
                candidate: cand("agy", "acc-g1", Some("gemini-4-neon")),
            }
        );
        let skip_reasons: Vec<BackupSkipReason> =
            selection.skipped_backups.iter().map(|s| s.reason).collect();
        assert_eq!(
            skip_reasons,
            vec![
                BackupSkipReason::OriginalAccountReinvocation,
                BackupSkipReason::FallbackCycleDetected,
                BackupSkipReason::UnauthorizedPaidSwitch,
                BackupSkipReason::DuplicateReviewerAccount,
                BackupSkipReason::CrossProviderCollapse,
            ]
        );
    }

    #[test]
    fn holds_with_earliest_recheck_evidence_when_all_backups_exhausted_and_refuses_changes_fallback()
     {
        let catalog = sample_catalog();
        let slot = ReviewSlot {
            id: "slot-a".to_string(),
            primary: cand("claude", "acc-c1", Some("claude-opus-5-5")),
            backups: vec![
                cand("codex", "acc-x1", Some("gpt-6-3-astra")),
                cand("agy", "acc-g1", Some("gemini-4-neon")),
            ],
        };
        let probes = vec![
            active_sub_probe("claude", "acc-c1"),
            active_sub_probe("codex", "acc-x1"),
            active_sub_probe("agy", "acc-g1"),
        ];
        let windows = vec![
            window(
                "claude",
                "acc-c1",
                "weekly",
                ReviewQuotaWindowStatus::Exhausted,
                Some(T0 + WEEK_MS),
                Some(T0 - 1_000),
            ),
            window(
                "codex",
                "acc-x1",
                "5h",
                ReviewQuotaWindowStatus::Exhausted,
                Some(T0 + FIVE_H_MS),
                Some(T0 - 1_000),
            ),
            window(
                "agy",
                "acc-g1",
                "5h",
                ReviewQuotaWindowStatus::Exhausted,
                Some(T0 + 2 * FIVE_H_MS),
                Some(T0 - 1_000),
            ),
        ];

        let held = select_slot_reviewer_candidate(&SlotReviewerSelectionInput {
            slot: &slot,
            floor: ReviewFloor::CrossProvider,
            min_approvals: 2,
            total_policy_slots: 2,
            catalog: &catalog,
            probes: &probes,
            windows: &windows,
            attempted_candidates: &[],
            other_slot_assignments: &[],
            trigger: ReviewFallbackTrigger::Initial,
            now_ms: T0,
            max_cache_age_ms: DEFAULT_QUOTA_CACHE_MAX_AGE_MS,
        });
        assert_eq!(
            held.decision,
            SlotReviewerDecision::Hold {
                reason: ReviewQuotaHoldReason::AllCandidatesExhausted
            }
        );
        let evidence = held.recheck_evidence.expect("recheck evidence");
        assert_eq!(evidence.earliest_recheck_at_ms, Some(T0 + FIVE_H_MS));
        assert!(!evidence.recheck_confirms_availability);
        assert_eq!(evidence.blocking_windows.len(), 3);

        let refused_changes = select_slot_reviewer_candidate(&SlotReviewerSelectionInput {
            slot: &slot,
            floor: ReviewFloor::CrossProvider,
            min_approvals: 2,
            total_policy_slots: 2,
            catalog: &catalog,
            probes: &probes,
            windows: &[],
            attempted_candidates: &[],
            other_slot_assignments: &[],
            trigger: ReviewFallbackTrigger::RequestChanges,
            now_ms: T0,
            max_cache_age_ms: DEFAULT_QUOTA_CACHE_MAX_AGE_MS,
        });
        assert_eq!(
            refused_changes.decision,
            SlotReviewerDecision::RefuseFallback {
                reason: FallbackRefusalReason::ChangesVerdictCannotFallback
            }
        );
    }

    #[test]
    fn same_timestamp_stale_or_merge_is_symmetric_and_preserves_higher_severity() {
        let target = cand("claude", "acc-c1", Some("claude-opus-5-5"));
        let probe = active_sub_probe("claude", "acc-c1");
        let obs_ts = T0 - 1_000;
        let reset_ts = T0 + FIVE_H_MS;

        let exhausted_fresh = window(
            "claude",
            "acc-c1",
            "5h",
            ReviewQuotaWindowStatus::Exhausted,
            Some(reset_ts),
            Some(obs_ts),
        );
        let mut available_stale = window(
            "claude",
            "acc-c1",
            "5h",
            ReviewQuotaWindowStatus::Available,
            Some(reset_ts),
            Some(obs_ts),
        );
        available_stale.stale = true;

        let forward = evaluate_candidate_quota(&CandidateQuotaInput {
            candidate: &target,
            probe: Some(&probe),
            windows: &[exhausted_fresh.clone(), available_stale.clone()],
            now_ms: T0,
            max_cache_age_ms: DEFAULT_QUOTA_CACHE_MAX_AGE_MS,
        });
        let reverse = evaluate_candidate_quota(&CandidateQuotaInput {
            candidate: &target,
            probe: Some(&probe),
            windows: &[available_stale, exhausted_fresh],
            now_ms: T0,
            max_cache_age_ms: DEFAULT_QUOTA_CACHE_MAX_AGE_MS,
        });

        assert_eq!(forward, reverse);
        assert_eq!(
            forward.availability,
            CandidateAvailability::Held(ReviewQuotaHoldReason::StaleCache)
        );
        assert_eq!(forward.blocking_windows.len(), 1);
        assert_eq!(
            forward.blocking_windows[0].status,
            ReviewQuotaWindowStatus::Exhausted
        );
        assert_eq!(forward.blocking_windows[0].resets_at_ms, Some(reset_ts));
    }

    #[test]
    fn use_primary_blocks_cross_provider_collapse_in_two_slot_round() {
        let catalog = sample_catalog();
        let slot = ReviewSlot {
            id: "slot-a".to_string(),
            primary: cand("claude", "acc-c1", Some("claude-opus-5-5")),
            backups: vec![cand("agy", "acc-g1", Some("gemini-4-neon"))],
        };
        let probes = vec![
            active_sub_probe("claude", "acc-c1"),
            active_sub_probe("agy", "acc-g1"),
        ];
        let other_slot_same_provider = vec![RoundSlotAssignment {
            slot_id: "slot-b".to_string(),
            provider: "claude".to_string(),
            account_id: "acc-c2".to_string(),
        }];

        let cross = select_slot_reviewer_candidate(&SlotReviewerSelectionInput {
            slot: &slot,
            floor: ReviewFloor::CrossProvider,
            min_approvals: 2,
            total_policy_slots: 2,
            catalog: &catalog,
            probes: &probes,
            windows: &[],
            attempted_candidates: &[],
            other_slot_assignments: &other_slot_same_provider,
            trigger: ReviewFallbackTrigger::Initial,
            now_ms: T0,
            max_cache_age_ms: DEFAULT_QUOTA_CACHE_MAX_AGE_MS,
        });
        assert_eq!(
            cross.decision,
            SlotReviewerDecision::Hold {
                reason: ReviewQuotaHoldReason::CrossProviderCollapse
            }
        );

        let single = select_slot_reviewer_candidate(&SlotReviewerSelectionInput {
            slot: &slot,
            floor: ReviewFloor::Single,
            min_approvals: 1,
            total_policy_slots: 2,
            catalog: &catalog,
            probes: &probes,
            windows: &[],
            attempted_candidates: &[],
            other_slot_assignments: &other_slot_same_provider,
            trigger: ReviewFallbackTrigger::Initial,
            now_ms: T0,
            max_cache_age_ms: DEFAULT_QUOTA_CACHE_MAX_AGE_MS,
        });
        assert_eq!(
            single.decision,
            SlotReviewerDecision::UsePrimary {
                candidate: cand("claude", "acc-c1", Some("claude-opus-5-5"))
            }
        );
    }

    #[test]
    fn whitespace_model_scope_and_negative_max_cache_age_fail_closed() {
        let target = cand("claude", "acc-c1", Some("claude-opus-5-5"));
        let probe = active_sub_probe("claude", "acc-c1");

        let blank_scope_window = ReviewQuotaWindow {
            provider: "claude".to_string(),
            account_id: "acc-c1".to_string(),
            window_id: "model-blank".to_string(),
            kind: ReviewQuotaWindowKind::ModelScoped,
            model_scope: Some("   ".to_string()),
            status: ReviewQuotaWindowStatus::Exhausted,
            resets_at_ms: Some(T0 + FIVE_H_MS),
            resets_at_raw: None,
            resets_at_invalid: false,
            observed_at_ms: Some(T0 - 500),
            stale: false,
        };
        let blank_eval = evaluate_candidate_quota(&CandidateQuotaInput {
            candidate: &target,
            probe: Some(&probe),
            windows: &[blank_scope_window],
            now_ms: T0,
            max_cache_age_ms: DEFAULT_QUOTA_CACHE_MAX_AGE_MS,
        });
        assert_eq!(
            blank_eval.availability,
            CandidateAvailability::Held(ReviewQuotaHoldReason::UncertainModelScope)
        );
        assert!(!blank_eval.permits_fallback);

        let fresh_ok = window(
            "claude",
            "acc-c1",
            "5h",
            ReviewQuotaWindowStatus::Available,
            None,
            Some(T0),
        );
        let negative_age_eval = evaluate_candidate_quota(&CandidateQuotaInput {
            candidate: &target,
            probe: Some(&probe),
            windows: &[fresh_ok],
            now_ms: T0,
            max_cache_age_ms: -1,
        });
        assert_eq!(
            negative_age_eval.availability,
            CandidateAvailability::Held(ReviewQuotaHoldReason::StaleCache)
        );
        assert!(!negative_age_eval.permits_fallback);
    }

    #[test]
    fn backup_hold_signals_return_hold_immediately_without_advancing_to_later_backup() {
        let catalog = sample_catalog();
        let slot = ReviewSlot {
            id: "slot-a".to_string(),
            primary: cand("claude", "acc-c1", Some("claude-opus-5-5")),
            backups: vec![
                cand("codex", "acc-x1", Some("gpt-6-3-astra")),
                cand("agy", "acc-g1", Some("gemini-4-neon")),
            ],
        };
        let primary_exhausted = window(
            "claude",
            "acc-c1",
            "5h",
            ReviewQuotaWindowStatus::Exhausted,
            Some(T0 + FIVE_H_MS),
            Some(T0 - 1_000),
        );

        let signal_cases = [
            (
                ReviewCandidateRuntimeSignal::RateLimited429 {
                    retry_after_ms: Some(T0 + 30_000),
                },
                ReviewQuotaHoldReason::RateLimited429,
                Some(T0 + 30_000),
                false,
                1usize,
            ),
            (
                ReviewCandidateRuntimeSignal::TransientFailure,
                ReviewQuotaHoldReason::TransientFailure,
                Some(T0 + FIVE_H_MS),
                true,
                1usize,
            ),
            (
                ReviewCandidateRuntimeSignal::NoResponse,
                ReviewQuotaHoldReason::NoResponse,
                Some(T0 + FIVE_H_MS),
                true,
                1usize,
            ),
        ];

        for (signal, expected_reason, expected_recheck_ms, expected_due_now, expected_wins) in
            signal_cases
        {
            let mut backup0_probe = active_sub_probe("codex", "acc-x1");
            backup0_probe.signal = signal;
            let probes = vec![
                active_sub_probe("claude", "acc-c1"),
                backup0_probe,
                active_sub_probe("agy", "acc-g1"),
            ];
            let selection = select_slot_reviewer_candidate(&SlotReviewerSelectionInput {
                slot: &slot,
                floor: ReviewFloor::Single,
                min_approvals: 1,
                total_policy_slots: 1,
                catalog: &catalog,
                probes: &probes,
                windows: core::slice::from_ref(&primary_exhausted),
                attempted_candidates: &[],
                other_slot_assignments: &[],
                trigger: ReviewFallbackTrigger::Initial,
                now_ms: T0,
                max_cache_age_ms: DEFAULT_QUOTA_CACHE_MAX_AGE_MS,
            });
            assert_eq!(
                selection.decision,
                SlotReviewerDecision::Hold {
                    reason: expected_reason
                }
            );
            assert_eq!(selection.skipped_backups.len(), 1);
            assert_eq!(selection.skipped_backups[0].backup_index, 0);
            assert_eq!(
                selection.skipped_backups[0].reason,
                BackupSkipReason::Held(expected_reason)
            );
            let ev = selection.recheck_evidence.expect("recheck evidence");
            assert_eq!(ev.earliest_recheck_at_ms, expected_recheck_ms);
            assert_eq!(ev.recheck_due_now, expected_due_now);
            assert!(!ev.recheck_confirms_availability);
            assert_eq!(ev.blocking_windows.len(), expected_wins);
        }

        let backup_reset_due = window(
            "codex",
            "acc-x1",
            "5h",
            ReviewQuotaWindowStatus::Exhausted,
            Some(T0),
            Some(T0 - 1_000),
        );
        let mut backup_stale = window(
            "codex",
            "acc-x1",
            "5h",
            ReviewQuotaWindowStatus::Available,
            None,
            Some(T0 - 1_000),
        );
        backup_stale.stale = true;

        for (backup_win, expected_reason, expected_recheck_ms) in [
            (
                backup_reset_due,
                ReviewQuotaHoldReason::ResetRecheckRequired,
                Some(T0),
            ),
            (
                backup_stale,
                ReviewQuotaHoldReason::StaleCache,
                Some(T0 + FIVE_H_MS),
            ),
        ] {
            let probes = vec![
                active_sub_probe("claude", "acc-c1"),
                active_sub_probe("codex", "acc-x1"),
                active_sub_probe("agy", "acc-g1"),
            ];
            let selection = select_slot_reviewer_candidate(&SlotReviewerSelectionInput {
                slot: &slot,
                floor: ReviewFloor::Single,
                min_approvals: 1,
                total_policy_slots: 1,
                catalog: &catalog,
                probes: &probes,
                windows: &[primary_exhausted.clone(), backup_win],
                attempted_candidates: &[],
                other_slot_assignments: &[],
                trigger: ReviewFallbackTrigger::Initial,
                now_ms: T0,
                max_cache_age_ms: DEFAULT_QUOTA_CACHE_MAX_AGE_MS,
            });
            assert_eq!(
                selection.decision,
                SlotReviewerDecision::Hold {
                    reason: expected_reason
                }
            );
            assert_eq!(selection.skipped_backups.len(), 1);
            assert_eq!(
                selection.skipped_backups[0].reason,
                BackupSkipReason::Held(expected_reason)
            );
            let ev = selection.recheck_evidence.expect("recheck evidence");
            assert_eq!(ev.earliest_recheck_at_ms, expected_recheck_ms);
            assert!(ev.recheck_due_now);
            assert!(!ev.recheck_confirms_availability);
            assert_eq!(ev.blocking_windows.len(), 2);
        }
    }

    #[test]
    fn catalog_model_alias_equivalence_bidirectional_probes_and_contrasts() {
        let catalog = sample_catalog();

        let cand_by_id = ReviewCandidate {
            provider: "claude".to_string(),
            account_id: "acc-c1".to_string(),
            model: Some("claude-opus-5-5".to_string()),
            effort: Some("high".to_string()),
        };
        let cand_by_resolved = ReviewCandidate {
            provider: "claude".to_string(),
            account_id: "acc-c1".to_string(),
            model: Some("claude-opus-5-5-202612".to_string()),
            effort: Some("high".to_string()),
        };
        let backup = ReviewCandidate {
            provider: "codex".to_string(),
            account_id: "acc-x1".to_string(),
            model: Some("gpt-6-3-astra".to_string()),
            effort: Some("high".to_string()),
        };

        let exhausted_scoped_resolved = ReviewQuotaWindow {
            provider: "claude".to_string(),
            account_id: "acc-c1".to_string(),
            window_id: "model-opus".to_string(),
            kind: ReviewQuotaWindowKind::ModelScoped,
            model_scope: Some("claude-opus-5-5-202612".to_string()),
            status: ReviewQuotaWindowStatus::Exhausted,
            resets_at_ms: Some(T0 + FIVE_H_MS),
            resets_at_raw: None,
            resets_at_invalid: false,
            observed_at_ms: Some(T0 - 1_000),
            stale: false,
        };
        let exhausted_scoped_id = ReviewQuotaWindow {
            model_scope: Some("claude-opus-5-5".to_string()),
            ..exhausted_scoped_resolved.clone()
        };
        let exhausted_scoped_resolved_upper = ReviewQuotaWindow {
            model_scope: Some("CLAUDE-OPUS-5-5-202612".to_string()),
            ..exhausted_scoped_resolved.clone()
        };
        let exhausted_scoped_id_upper = ReviewQuotaWindow {
            model_scope: Some("CLAUDE-OPUS-5-5".to_string()),
            ..exhausted_scoped_resolved.clone()
        };
        let exhausted_other_model = ReviewQuotaWindow {
            window_id: "model-sonnet".to_string(),
            model_scope: Some("claude-sonnet-4-6".to_string()),
            ..exhausted_scoped_resolved.clone()
        };
        let exhausted_other_account = ReviewQuotaWindow {
            account_id: "acc-c2".to_string(),
            ..exhausted_scoped_id.clone()
        };

        assert!(catalog_models_equivalent(
            &catalog,
            "claude",
            "CLAUDE-OPUS-5-5",
            "claude-opus-5-5-202612"
        ));
        assert!(catalog_models_equivalent(
            &catalog,
            "claude",
            "CLAUDE-OPUS-5-5-202612",
            "claude-opus-5-5"
        ));
        assert!(!catalog_models_equivalent(
            &catalog,
            "claude",
            "claude-opus-5-5-202612",
            "claude-sonnet-4-6"
        ));

        let probes_base = vec![
            active_sub_probe("claude", "acc-c1"),
            active_sub_probe("codex", "acc-x1"),
        ];

        for (label, primary, win) in [
            (
                "forward_id_to_resolved",
                &cand_by_id,
                &exhausted_scoped_resolved,
            ),
            (
                "reverse_resolved_to_id",
                &cand_by_resolved,
                &exhausted_scoped_id,
            ),
            (
                "forward_id_to_resolved_case_insensitive",
                &cand_by_id,
                &exhausted_scoped_resolved_upper,
            ),
            (
                "reverse_resolved_to_id_case_insensitive",
                &cand_by_resolved,
                &exhausted_scoped_id_upper,
            ),
        ] {
            let slot = ReviewSlot {
                id: "slot-a".to_string(),
                primary: primary.clone(),
                backups: vec![backup.clone()],
            };
            let sel = select_slot_reviewer_candidate(&SlotReviewerSelectionInput {
                slot: &slot,
                floor: ReviewFloor::Single,
                min_approvals: 1,
                total_policy_slots: 1,
                catalog: &catalog,
                probes: &probes_base,
                windows: core::slice::from_ref(win),
                attempted_candidates: &[],
                other_slot_assignments: &[],
                trigger: ReviewFallbackTrigger::Initial,
                now_ms: T0,
                max_cache_age_ms: DEFAULT_QUOTA_CACHE_MAX_AGE_MS,
            });
            assert_eq!(
                sel.decision,
                SlotReviewerDecision::UseBackup {
                    backup_index: 0,
                    candidate: backup.clone(),
                },
                "{label} must honor exhausted alias scope and fail over"
            );
            assert_eq!(
                sel.primary_evaluation
                    .as_ref()
                    .expect("primary evaluation")
                    .availability,
                CandidateAvailability::BlockedConfirmedExhausted,
                "{label} primary must be BlockedConfirmedExhausted"
            );
        }

        let mut probe_with_preset_resolved = active_sub_probe("claude", "acc-c1");
        probe_with_preset_resolved.resolved_model = Some("claude-opus-5-5-202612".to_string());
        let eval_preset = evaluate_candidate_with_catalog(
            &cand_by_resolved,
            &catalog,
            core::slice::from_ref(&probe_with_preset_resolved),
            core::slice::from_ref(&exhausted_scoped_id),
            T0,
            DEFAULT_QUOTA_CACHE_MAX_AGE_MS,
        );
        assert_eq!(
            eval_preset.availability,
            CandidateAvailability::BlockedConfirmedExhausted
        );

        let cand_without_model = ReviewCandidate {
            provider: "claude".to_string(),
            account_id: "acc-c1".to_string(),
            model: None,
            effort: Some("high".to_string()),
        };
        let eval_preset_none_model = evaluate_candidate_with_catalog(
            &cand_without_model,
            &catalog,
            &[probe_with_preset_resolved],
            core::slice::from_ref(&exhausted_scoped_id),
            T0,
            DEFAULT_QUOTA_CACHE_MAX_AGE_MS,
        );
        assert_eq!(
            eval_preset_none_model.availability,
            CandidateAvailability::BlockedConfirmedExhausted
        );

        let mut probe_forward_alias = active_sub_probe("claude", "acc-c1");
        probe_forward_alias.model = Some("CLAUDE-OPUS-5-5-202612".to_string());
        probe_forward_alias.signal = ReviewCandidateRuntimeSignal::RateLimited429 {
            retry_after_ms: None,
        };
        let eval_probe_fwd = evaluate_candidate_with_catalog(
            &cand_by_id,
            &catalog,
            &[probe_forward_alias],
            &[],
            T0,
            DEFAULT_QUOTA_CACHE_MAX_AGE_MS,
        );
        assert_eq!(
            eval_probe_fwd.availability,
            CandidateAvailability::Held(ReviewQuotaHoldReason::RateLimited429)
        );

        let mut probe_reverse_alias = active_sub_probe("claude", "acc-c1");
        probe_reverse_alias.model = Some("CLAUDE-OPUS-5-5".to_string());
        probe_reverse_alias.signal = ReviewCandidateRuntimeSignal::RateLimited429 {
            retry_after_ms: None,
        };
        let eval_probe_rev = evaluate_candidate_with_catalog(
            &cand_by_resolved,
            &catalog,
            &[probe_reverse_alias],
            &[],
            T0,
            DEFAULT_QUOTA_CACHE_MAX_AGE_MS,
        );
        assert_eq!(
            eval_probe_rev.availability,
            CandidateAvailability::Held(ReviewQuotaHoldReason::RateLimited429)
        );

        let eval_other_model = evaluate_candidate_with_catalog(
            &cand_by_resolved,
            &catalog,
            &probes_base,
            &[exhausted_other_model],
            T0,
            DEFAULT_QUOTA_CACHE_MAX_AGE_MS,
        );
        assert_eq!(
            eval_other_model.availability,
            CandidateAvailability::Available
        );

        let eval_other_account = evaluate_candidate_with_catalog(
            &cand_by_resolved,
            &catalog,
            &probes_base,
            &[exhausted_other_account],
            T0,
            DEFAULT_QUOTA_CACHE_MAX_AGE_MS,
        );
        assert_eq!(
            eval_other_account.availability,
            CandidateAvailability::Available
        );
    }

    #[test]
    fn quota_window_classification_covers_every_registered_provider_and_unknown() {
        use crate::providers::{LimitScope, ProviderId};

        for provider in ProviderId::ALL {
            let registration = provider.registration();
            let (kind, scope) = classify_quota_window_id("weekly", None);
            assert_eq!(kind, ReviewQuotaWindowKind::Weekly, "{}", registration.id);
            assert_eq!(scope, None, "{}", registration.id);
            if let LimitScope::AccountAndModel(windows) = registration.limit_scope {
                for spec in windows {
                    for &window_id in spec.window_ids {
                        let (win_kind, win_scope) = classify_quota_window_id(window_id, None);
                        assert_eq!(
                            win_kind,
                            ReviewQuotaWindowKind::ModelScoped,
                            "{} {window_id}",
                            registration.id
                        );
                        assert_eq!(
                            win_scope.as_deref(),
                            Some(spec.model_scope),
                            "{} {window_id}",
                            registration.id
                        );
                    }
                }
            }
            let catalog = ReviewSupportCatalog {
                providers: vec![ReviewProviderSupport {
                    provider: registration.id.to_string(),
                    usable: true,
                    unusable_reason: None,
                    supports_effort: true,
                    allowed_accounts: vec!["acc-1".to_string()],
                    models: vec![ReviewModelSupport {
                        id: "model-a".to_string(),
                        resolved_id: None,
                        efforts: Some(vec!["high".to_string()]),
                    }],
                    enforce_model_catalog: true,
                }],
                allow_agy_review: true,
                runner_parallel_cap: 1,
            };
            let candidate = cand(registration.id, "acc-1", Some("model-a"));
            let probes = vec![active_sub_probe(registration.id, "acc-1")];
            let eval = evaluate_candidate_with_catalog(
                &candidate,
                &catalog,
                &probes,
                &[],
                T0,
                DEFAULT_QUOTA_CACHE_MAX_AGE_MS,
            );
            assert_eq!(
                eval.availability,
                CandidateAvailability::Available,
                "{}",
                registration.id
            );
        }
        let (unknown_kind, unknown_scope) = classify_quota_window_id("model:alpha", None);
        assert_eq!(unknown_kind, ReviewQuotaWindowKind::ModelScoped);
        assert_eq!(unknown_scope.as_deref(), Some("alpha"));
        let (plain_kind, plain_scope) = classify_quota_window_id("custom-window", None);
        assert_eq!(plain_kind, ReviewQuotaWindowKind::AccountWide);
        assert_eq!(plain_scope, None);
    }
}
