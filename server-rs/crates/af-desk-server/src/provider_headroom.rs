use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::Path;

use af_desk_db::{
    DbError, DeskDb, RateLimitWindowRecord, is_provider_disabled, read_disabled_providers,
};
use af_protocol::{
    HeadroomEligibility, HeadroomReason, HeadroomState, NewTaskHeadroom, NewTaskHeadroomSelection,
    ProviderHeadroomCandidate, RateLimitObservationSource, UsageValidity, normalize_provider_key,
};
use chrono::{DateTime, TimeDelta, Utc};
use serde_json::Value;

pub use crate::provider_secrets_store::{AccountProbeSnapshot, read_probes_map_strict};
use crate::providers::{QuotaRefreshPolicy, SupportedProvider};
use crate::quota_summary::{
    WindowScopeMeta, parse_rfc3339_utc, summarize_windows_with_optional_meta, window_meta_lookup,
};

pub(crate) const DEFAULT_HEADROOM_FRESHNESS_SECS: i64 = 60;
pub const HEADROOM_SELECTION_CONFIRMED_KEY: &str = "headroomSelectionConfirmed";
pub(crate) const HEADROOM_SELECTION_CONFIRMED_SNAKE_KEY: &str = "headroom_selection_confirmed";

#[derive(Debug, Clone)]
pub(crate) struct HeadroomProviderPolicy {
    pub provider: String,
    pub disabled: bool,
    pub not_tracked: bool,
    pub freshness_secs: i64,
}

impl HeadroomProviderPolicy {
    pub(crate) fn from_registry(provider: &str, disabled_providers: &[String]) -> Self {
        let normalized = normalize_provider_key(provider);
        let not_tracked = SupportedProvider::from_id(&normalized)
            .ok()
            .is_some_and(|kind| {
                matches!(
                    kind.descriptor().quota_refresh,
                    QuotaRefreshPolicy::NotTracked | QuotaRefreshPolicy::LastTurnObserved
                )
            });
        Self {
            disabled: is_provider_disabled(&normalized, disabled_providers),
            not_tracked,
            freshness_secs: freshness_window_secs(&normalized),
            provider: normalized,
        }
    }
}

pub(crate) struct HeadroomEvalInput<'a> {
    pub policies: &'a [HeadroomProviderPolicy],
    pub accounts: &'a [Value],
    pub probes: &'a BTreeMap<String, AccountProbeSnapshot>,
    pub windows: &'a [RateLimitWindowRecord],
    pub window_meta: &'a HashMap<(String, String, String), WindowScopeMeta>,
    pub account_generations: &'a HashMap<String, (String, i64)>,
    pub project_default_accounts: &'a BTreeMap<String, String>,
    pub explicit_account_overrides: &'a BTreeMap<String, String>,
    pub now: DateTime<Utc>,
}

pub(crate) fn freshness_window_secs(provider: &str) -> i64 {
    SupportedProvider::from_id(&normalize_provider_key(provider))
        .map(|kind| kind.min_usage_fetch_interval_secs() as i64)
        .unwrap_or(DEFAULT_HEADROOM_FRESHNESS_SECS)
}

pub fn session_has_headroom_selection_confirmed(start_meta: Option<&Value>) -> bool {
    start_meta.and_then(Value::as_object).is_some_and(|meta| {
        meta.get(HEADROOM_SELECTION_CONFIRMED_KEY)
            .and_then(Value::as_bool)
            == Some(true)
            || meta
                .get(HEADROOM_SELECTION_CONFIRMED_SNAKE_KEY)
                .and_then(Value::as_bool)
                == Some(true)
    })
}

pub fn extract_headroom_selection_value(body: &Value) -> Option<&Value> {
    body.get("headroomSelection")
        .or_else(|| body.get("headroom_selection"))
        .filter(|v| !v.is_null())
}

pub fn parse_headroom_selection(raw: &Value) -> Result<NewTaskHeadroomSelection, DbError> {
    let selection: NewTaskHeadroomSelection =
        serde_json::from_value(raw.clone()).map_err(|err| DbError::InvalidInput {
            code: "invalid_headroom_selection",
            message: format!("Invalid headroomSelection: {err}"),
        })?;
    selection.validate().map_err(|err| DbError::InvalidInput {
        code: "invalid_headroom_selection",
        message: format!("Invalid headroomSelection: {err}"),
    })?;
    Ok(selection)
}

pub fn is_headroom_session_kind_supported(
    body: &Value,
    is_conflict_resolution: bool,
    is_everyday: bool,
    role: &str,
    is_blackbox: bool,
) -> bool {
    if is_conflict_resolution || is_blackbox {
        return false;
    }
    let has_non_null = |camel: &str, snake: &str| {
        body.get(camel)
            .or_else(|| body.get(snake))
            .is_some_and(|v| !v.is_null())
    };
    if has_non_null("replacesConflict", "replaces_conflict")
        || has_non_null("workKey", "work_key")
        || has_non_null("afRun", "af_run")
        || has_non_null("afTask", "af_task")
        || has_non_null("roomId", "room_id")
        || has_non_null("botId", "bot_id")
        || has_non_null("automationId", "automation_id")
        || has_non_null("forkedFrom", "forked_from")
    {
        return false;
    }
    if is_everyday {
        return true;
    }
    matches!(role.trim(), "worker" | "agent" | "pm")
}

pub(crate) fn unavailable_headroom(now: DateTime<Utc>) -> NewTaskHeadroom {
    NewTaskHeadroom {
        state: HeadroomState::Unavailable,
        evaluated_at: now.to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
        recommended_provider: None,
        candidates: Vec::new(),
    }
}

pub(crate) fn collect_provider_policies(
    data_dir: &Path,
    accounts: &[Value],
    project_default_accounts: &BTreeMap<String, String>,
    explicit_account_overrides: &BTreeMap<String, String>,
) -> Vec<HeadroomProviderPolicy> {
    let disabled = read_disabled_providers(data_dir);
    let mut ids = BTreeSet::new();
    for provider in SupportedProvider::ALL {
        ids.insert(normalize_provider_key(provider.id()));
    }
    for acc in accounts {
        if let Some(kind) = acc.get("providerKind").and_then(Value::as_str) {
            let norm = normalize_provider_key(kind);
            if !norm.is_empty() {
                ids.insert(norm);
            }
        }
    }
    for key in project_default_accounts.keys() {
        let norm = normalize_provider_key(key);
        if !norm.is_empty() {
            ids.insert(norm);
        }
    }
    for key in explicit_account_overrides.keys() {
        let norm = normalize_provider_key(key);
        if !norm.is_empty() {
            ids.insert(norm);
        }
    }
    ids.into_iter()
        .map(|id| HeadroomProviderPolicy::from_registry(&id, &disabled))
        .collect()
}

pub fn evaluate_new_task_headroom_from_db(
    db: &DeskDb,
    data_dir: &Path,
    project_id: Option<&str>,
    explicit_account_overrides: &BTreeMap<String, String>,
    now: DateTime<Utc>,
) -> Result<NewTaskHeadroom, DbError> {
    let project_defaults = match project_id.map(str::trim).filter(|s| !s.is_empty()) {
        Some(pid) => match db.get_project(pid) {
            Ok(proj) => proj
                .default_accounts
                .into_iter()
                .map(|(k, v)| (normalize_provider_key(&k), v))
                .collect(),
            Err(DbError::NotFound { .. }) => return Ok(unavailable_headroom(now)),
            Err(err) => return Err(err),
        },
        None => BTreeMap::new(),
    };
    let probes = match read_probes_map_strict(data_dir) {
        Ok(map) => map,
        Err(_) => return Ok(unavailable_headroom(now)),
    };
    let (limits, _) = db.usage_limits_with_accounts()?;
    let accounts = db.list_provider_accounts()?;
    let (window_meta, account_generations) =
        crate::quota_summary::load_active_window_meta_and_generations(db)?;
    let policies = collect_provider_policies(
        data_dir,
        &accounts,
        &project_defaults,
        explicit_account_overrides,
    );
    Ok(evaluate_new_task_headroom(&HeadroomEvalInput {
        policies: &policies,
        accounts: &accounts,
        probes: &probes,
        windows: &limits.windows,
        window_meta: &window_meta,
        account_generations: &account_generations,
        project_default_accounts: &project_defaults,
        explicit_account_overrides,
        now,
    }))
}

pub(crate) fn evaluate_new_task_headroom(input: &HeadroomEvalInput<'_>) -> NewTaskHeadroom {
    let mut seen = BTreeSet::new();
    let mut candidates = Vec::new();
    for policy in input.policies {
        let norm = normalize_provider_key(&policy.provider);
        if norm.is_empty() || !seen.insert(norm.clone()) {
            continue;
        }
        candidates.push(evaluate_provider_candidate(policy, &norm, input));
    }

    let mut eligible: Vec<(&str, f64)> = candidates
        .iter()
        .filter(|c| c.eligibility == HeadroomEligibility::Eligible)
        .filter_map(|c| {
            c.limiting_remaining_percent
                .map(|rem| (c.provider.as_str(), rem))
        })
        .collect();

    let (state, recommended_provider) = if eligible.len() < 2 {
        (HeadroomState::InsufficientData, None)
    } else {
        eligible.sort_by(|a, b| b.1.total_cmp(&a.1).then_with(|| a.0.cmp(b.0)));
        let top = eligible[0].1;
        let tied = eligible.iter().filter(|(_, rem)| *rem == top).count();
        if tied > 1 {
            (HeadroomState::Tie, None)
        } else {
            (HeadroomState::Recommended, Some(eligible[0].0.to_string()))
        }
    };

    NewTaskHeadroom {
        state,
        evaluated_at: input
            .now
            .to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
        recommended_provider,
        candidates,
    }
}

pub(crate) fn verify_headroom_selection_on_db(
    db: &DeskDb,
    data_dir: &Path,
    project_id: Option<&str>,
    requested_provider: &str,
    explicit_account_id: Option<&str>,
    selection: &NewTaskHeadroomSelection,
    now: DateTime<Utc>,
) -> Result<(), DbError> {
    let norm_requested = normalize_provider_key(requested_provider);
    let norm_selected = normalize_provider_key(&selection.provider);
    if norm_requested.is_empty() || norm_selected != norm_requested {
        return Err(DbError::InvalidInput {
            code: "invalid_headroom_selection",
            message: format!(
                "headroomSelection provider '{}' does not match requested provider '{}'",
                norm_selected, norm_requested
            ),
        });
    }
    let Some(evaluated_at) = parse_rfc3339_utc(&selection.evaluated_at) else {
        return Err(DbError::InvalidInput {
            code: "invalid_headroom_selection",
            message: "headroomSelection evaluatedAt must be a valid RFC 3339 timestamp".to_string(),
        });
    };
    let Some(selected_used_at) = parse_rfc3339_utc(&selection.limiting_used_percent_at) else {
        return Err(DbError::InvalidInput {
            code: "invalid_headroom_selection",
            message: "headroomSelection limitingUsedPercentAt must be a valid RFC 3339 timestamp"
                .to_string(),
        });
    };
    let max_age = TimeDelta::seconds(freshness_window_secs(&norm_selected));
    if evaluated_at > now || now.signed_duration_since(evaluated_at) > max_age {
        return Err(DbError::Conflict {
            code: "headroom_changed",
            message: "Headroom recommendation has expired; re-evaluate before starting".to_string(),
        });
    }

    let mut overrides = BTreeMap::new();
    if let Some(acc_id) = explicit_account_id.map(str::trim).filter(|s| !s.is_empty()) {
        overrides.insert(norm_selected.clone(), acc_id.to_string());
    }
    let current = evaluate_new_task_headroom_from_db(db, data_dir, project_id, &overrides, now)?;
    if current.state != HeadroomState::Recommended
        || current.recommended_provider.as_deref() != Some(norm_selected.as_str())
    {
        return Err(DbError::Conflict {
            code: "headroom_changed",
            message: "Headroom recommendation changed; re-evaluate before starting".to_string(),
        });
    }
    let Some(candidate) = current
        .candidates
        .iter()
        .find(|c| normalize_provider_key(&c.provider) == norm_selected)
    else {
        return Err(DbError::Conflict {
            code: "headroom_changed",
            message: "Recommended provider is no longer available".to_string(),
        });
    };
    let current_used_at = candidate
        .limiting_used_percent_at
        .as_deref()
        .and_then(parse_rfc3339_utc);
    let matches = candidate.eligibility == HeadroomEligibility::Eligible
        && candidate.limiting_window_id.as_deref() == Some(selection.limiting_window_id.as_str())
        && candidate.auth_generation == Some(selection.auth_generation)
        && current_used_at == Some(selected_used_at)
        && evaluated_at >= selected_used_at;
    if !matches {
        return Err(DbError::Conflict {
            code: "headroom_changed",
            message: "Headroom evidence changed; re-evaluate before starting".to_string(),
        });
    }
    Ok(())
}

pub struct AppliedHeadroomSelection {
    pub project_id: Option<String>,
    pub provider: String,
    pub explicit_account_id: Option<String>,
    pub selection: NewTaskHeadroomSelection,
}

impl AppliedHeadroomSelection {
    pub fn verify_on_db(
        &self,
        db: &DeskDb,
        data_dir: &Path,
        now: DateTime<Utc>,
    ) -> Result<(), DbError> {
        verify_headroom_selection_on_db(
            db,
            data_dir,
            self.project_id.as_deref(),
            &self.provider,
            self.explicit_account_id.as_deref(),
            &self.selection,
            now,
        )
    }
}

fn excluded_candidate(
    provider: &str,
    eligibility: HeadroomEligibility,
    reason: HeadroomReason,
    validity: UsageValidity,
    auth_generation: Option<i64>,
) -> ProviderHeadroomCandidate {
    ProviderHeadroomCandidate {
        provider: provider.to_string(),
        eligibility,
        reason: Some(reason),
        limiting_window_id: None,
        limiting_remaining_percent: None,
        limiting_resets_at: None,
        limiting_used_percent_at: None,
        earliest_resets_at: None,
        auth_generation,
        validity,
    }
}

fn account_matches_provider(account: &Value, norm_provider: &str) -> bool {
    account
        .get("providerKind")
        .and_then(Value::as_str)
        .is_some_and(|kind| normalize_provider_key(kind) == norm_provider)
}

fn account_is_active(account: &Value) -> bool {
    account.get("enabled").and_then(Value::as_bool) == Some(true)
        && account.get("archivedAt").is_none_or(Value::is_null)
}

fn account_is_subscription_cli(account: &Value) -> bool {
    account.get("authMode").and_then(Value::as_str) == Some("subscription_cli")
}

fn resolve_account_scope<'a>(
    norm_provider: &str,
    explicit_id: Option<&str>,
    project_default_id: Option<&str>,
    accounts: &'a [Value],
) -> Result<&'a Value, (HeadroomEligibility, HeadroomReason)> {
    let provider_accounts: Vec<&Value> = accounts
        .iter()
        .filter(|acc| account_matches_provider(acc, norm_provider))
        .collect();
    if let Some(target_id) = explicit_id.or(project_default_id) {
        let trimmed = target_id.trim();
        let Some(found) = provider_accounts
            .iter()
            .copied()
            .find(|acc| acc.get("id").and_then(Value::as_str) == Some(trimmed))
        else {
            return Err((
                HeadroomEligibility::Blocked,
                HeadroomReason::AccountUnavailable,
            ));
        };
        if !account_is_active(found) {
            return Err((
                HeadroomEligibility::Blocked,
                HeadroomReason::AccountUnavailable,
            ));
        }
        if !account_is_subscription_cli(found) {
            return Err((
                HeadroomEligibility::Blocked,
                HeadroomReason::NotSubscriptionCli,
            ));
        }
        return Ok(found);
    }

    let active: Vec<&Value> = provider_accounts
        .into_iter()
        .filter(|acc| account_is_active(acc))
        .collect();
    if active.len() >= 2 {
        return Err((
            HeadroomEligibility::Blocked,
            HeadroomReason::AccountSelectionRequired,
        ));
    }
    let Some(sole) = active.first().copied() else {
        return Err((
            HeadroomEligibility::Blocked,
            HeadroomReason::IdentityUnverified,
        ));
    };
    if !account_is_subscription_cli(sole) {
        return Err((
            HeadroomEligibility::Blocked,
            HeadroomReason::NotSubscriptionCli,
        ));
    }
    Ok(sole)
}

fn is_official_identity_source(raw: Option<&str>) -> bool {
    matches!(
        raw.map(str::trim),
        Some("cli_status" | "official_cli" | "acp_session" | "app_server")
    )
}

fn looks_like_non_secret_subject(raw: &str) -> bool {
    let trimmed = raw.trim();
    !trimmed.is_empty() && !af_redact::contains_known_plaintext_secret_prefix(trimmed)
}

pub(crate) fn verify_account_identity(
    probe: Option<&AccountProbeSnapshot>,
    db_auth_generation: i64,
    now: DateTime<Utc>,
) -> Result<(), HeadroomReason> {
    if db_auth_generation < 1 {
        return Err(HeadroomReason::AuthGenerationMismatch);
    }
    let Some(snap) = probe else {
        return Err(HeadroomReason::IdentityUnverified);
    };
    if matches!(
        snap.auth_state.as_str(),
        "needs_login" | "not_connected" | "missing_key"
    ) {
        return Err(HeadroomReason::LoginRequired);
    }
    if snap.verification_state.as_deref() == Some("needs_login") {
        return Err(HeadroomReason::LoginRequired);
    }
    if snap.verification_state.as_deref() != Some("verified") {
        return Err(HeadroomReason::IdentityUnverified);
    }
    if !matches!(snap.auth_state.as_str(), "ready" | "expiring") {
        return Err(HeadroomReason::IdentityUnverified);
    }
    if let Some(raw_expiry) = snap.login_expires_at.as_deref() {
        let Some(expiry) = parse_rfc3339_utc(raw_expiry) else {
            return Err(HeadroomReason::LoginRequired);
        };
        if expiry <= now {
            return Err(HeadroomReason::LoginRequired);
        }
    }
    if snap.isolation_status.as_deref() != Some("isolated_verified") {
        return Err(HeadroomReason::IdentityUnverified);
    }
    if !is_official_identity_source(snap.identity_source.as_deref()) {
        return Err(HeadroomReason::IdentityUnverified);
    }
    let Some(subject) = snap
        .identity_subject
        .as_deref()
        .map(str::trim)
        .filter(|s| looks_like_non_secret_subject(s))
    else {
        return Err(HeadroomReason::IdentityUnverified);
    };
    let Some(bound_subject) = snap
        .bound_subject
        .as_deref()
        .map(str::trim)
        .filter(|s| looks_like_non_secret_subject(s))
    else {
        return Err(HeadroomReason::IdentityUnverified);
    };
    if bound_subject != subject {
        return Err(HeadroomReason::IdentityUnverified);
    }
    if snap.bound_org.as_deref().map(str::trim) != snap.identity_org.as_deref().map(str::trim) {
        return Err(HeadroomReason::IdentityUnverified);
    }
    match snap.auth_generation {
        Some(probe_gen) if probe_gen == db_auth_generation => Ok(()),
        _ => Err(HeadroomReason::AuthGenerationMismatch),
    }
}

fn is_model_scoped_window_id(provider: &str, window_id: &str) -> bool {
    af_protocol::providers::provider_window_model_scope(provider, window_id).is_some()
}

fn is_official_observation_source(source: RateLimitObservationSource) -> bool {
    matches!(
        source,
        RateLimitObservationSource::OfficialCli | RateLimitObservationSource::RateLimitHeader
    )
}

fn evaluate_provider_candidate(
    policy: &HeadroomProviderPolicy,
    norm_provider: &str,
    input: &HeadroomEvalInput<'_>,
) -> ProviderHeadroomCandidate {
    if policy.disabled {
        return excluded_candidate(
            norm_provider,
            HeadroomEligibility::Blocked,
            HeadroomReason::ProviderDisabled,
            UsageValidity::Unavailable,
            None,
        );
    }
    if policy.not_tracked {
        return excluded_candidate(
            norm_provider,
            HeadroomEligibility::Blocked,
            HeadroomReason::NotTracked,
            UsageValidity::Unavailable,
            None,
        );
    }

    let explicit_id = input
        .explicit_account_overrides
        .get(norm_provider)
        .map(String::as_str);
    let project_default_id = input
        .project_default_accounts
        .get(norm_provider)
        .map(String::as_str);
    let account = match resolve_account_scope(
        norm_provider,
        explicit_id,
        project_default_id,
        input.accounts,
    ) {
        Ok(acc) => acc,
        Err((eligibility, reason)) => {
            return excluded_candidate(
                norm_provider,
                eligibility,
                reason,
                UsageValidity::Unavailable,
                None,
            );
        }
    };

    let Some(account_id) = account
        .get("id")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
    else {
        return excluded_candidate(
            norm_provider,
            HeadroomEligibility::Blocked,
            HeadroomReason::AccountUnavailable,
            UsageValidity::Unavailable,
            None,
        );
    };
    let db_auth_generation = input
        .account_generations
        .get(account_id)
        .filter(|(p, _)| p == norm_provider)
        .map(|(_, g)| *g)
        .or_else(|| account.get("authGeneration").and_then(Value::as_i64))
        .unwrap_or(0);
    let probe = input.probes.get(account_id);
    if let Err(reason) = verify_account_identity(probe, db_auth_generation, input.now) {
        let reported_gen = (db_auth_generation >= 1).then_some(db_auth_generation);
        return excluded_candidate(
            norm_provider,
            HeadroomEligibility::Blocked,
            reason,
            UsageValidity::Unavailable,
            reported_gen,
        );
    }

    let account_windows: Vec<RateLimitWindowRecord> = input
        .windows
        .iter()
        .filter(|w| {
            normalize_provider_key(&w.provider) == norm_provider && w.account_id == account_id
        })
        .cloned()
        .collect();
    if account_windows.is_empty() {
        return excluded_candidate(
            norm_provider,
            HeadroomEligibility::Unknown,
            HeadroomReason::UsageUnavailable,
            UsageValidity::Unavailable,
            Some(db_auth_generation),
        );
    }

    let mut saw_wrong_gen = false;
    let mut saw_unverified_source = false;
    let mut saw_official_current_gen = false;
    let mut has_active_block = false;
    let mut has_model_scoped_active = false;
    for w in &account_windows {
        let Some(meta) = window_meta_lookup(input.window_meta, w) else {
            saw_unverified_source = true;
            continue;
        };
        if meta.auth_generation != db_auth_generation {
            saw_wrong_gen = true;
            continue;
        }
        if !is_official_observation_source(meta.observation_source) {
            saw_unverified_source = true;
            continue;
        }
        saw_official_current_gen = true;
        let reset_elapsed = w
            .resets_at
            .as_deref()
            .and_then(parse_rfc3339_utc)
            .is_some_and(|dt| dt <= input.now);
        let expired = w.status.eq_ignore_ascii_case("expired") || reset_elapsed;
        if !expired {
            if w.status.eq_ignore_ascii_case("limited")
                || w.status.eq_ignore_ascii_case("restricted")
            {
                has_active_block = true;
            }
            if is_model_scoped_window_id(norm_provider, &w.window_id) {
                has_model_scoped_active = true;
            }
        }
    }

    if !saw_official_current_gen {
        let reason = if saw_unverified_source {
            HeadroomReason::UnverifiedObservationSource
        } else if saw_wrong_gen {
            HeadroomReason::AuthGenerationMismatch
        } else {
            HeadroomReason::UsageUnavailable
        };
        return excluded_candidate(
            norm_provider,
            HeadroomEligibility::Unknown,
            reason,
            UsageValidity::Unavailable,
            Some(db_auth_generation),
        );
    }

    let summary = summarize_windows_with_optional_meta(
        &account_windows,
        Some(input.window_meta),
        input.now,
        Some(db_auth_generation),
        None,
    );

    if has_active_block || matches!(summary.status, "limited" | "restricted") {
        return excluded_candidate(
            norm_provider,
            HeadroomEligibility::Blocked,
            HeadroomReason::Exhausted,
            UsageValidity::Fresh,
            Some(db_auth_generation),
        );
    }

    match summary.validity {
        "expired" => {
            return excluded_candidate(
                norm_provider,
                HeadroomEligibility::Unknown,
                HeadroomReason::UsageExpired,
                UsageValidity::Expired,
                Some(db_auth_generation),
            );
        }
        "stale" => {
            return excluded_candidate(
                norm_provider,
                HeadroomEligibility::Unknown,
                HeadroomReason::UsageStale,
                UsageValidity::Stale,
                Some(db_auth_generation),
            );
        }
        "fresh" => {}
        _ => {
            return excluded_candidate(
                norm_provider,
                HeadroomEligibility::Unknown,
                HeadroomReason::UsageUnavailable,
                UsageValidity::Unavailable,
                Some(db_auth_generation),
            );
        }
    }

    if !matches!(
        summary.primary_data_source,
        Some("official_cli" | "rate_limit_header")
    ) {
        return excluded_candidate(
            norm_provider,
            HeadroomEligibility::Unknown,
            HeadroomReason::UnverifiedObservationSource,
            UsageValidity::Unavailable,
            Some(db_auth_generation),
        );
    }

    let Some(window_id) = summary.limiting.limiting_window_id.clone() else {
        return excluded_candidate(
            norm_provider,
            HeadroomEligibility::Unknown,
            HeadroomReason::UsageUnavailable,
            UsageValidity::Unavailable,
            Some(db_auth_generation),
        );
    };
    if is_model_scoped_window_id(norm_provider, &window_id) || has_model_scoped_active {
        return excluded_candidate(
            norm_provider,
            HeadroomEligibility::Unknown,
            HeadroomReason::ModelScopeUnknown,
            UsageValidity::Fresh,
            Some(db_auth_generation),
        );
    }

    let Some(remaining) = summary
        .limiting
        .limiting_remaining_percent
        .filter(|v| v.is_finite() && (0.0..=100.0).contains(v))
    else {
        return excluded_candidate(
            norm_provider,
            HeadroomEligibility::Unknown,
            HeadroomReason::UsageUnavailable,
            UsageValidity::Unavailable,
            Some(db_auth_generation),
        );
    };
    if remaining <= 0.0 {
        return excluded_candidate(
            norm_provider,
            HeadroomEligibility::Blocked,
            HeadroomReason::Exhausted,
            UsageValidity::Fresh,
            Some(db_auth_generation),
        );
    }

    let Some(used_percent_at_raw) = summary.limiting.limiting_used_percent_at.clone() else {
        return excluded_candidate(
            norm_provider,
            HeadroomEligibility::Unknown,
            HeadroomReason::MissingMeasuredAt,
            UsageValidity::Unavailable,
            Some(db_auth_generation),
        );
    };
    let Some(used_percent_at_dt) = parse_rfc3339_utc(&used_percent_at_raw) else {
        return excluded_candidate(
            norm_provider,
            HeadroomEligibility::Unknown,
            HeadroomReason::MissingMeasuredAt,
            UsageValidity::Unavailable,
            Some(db_auth_generation),
        );
    };
    let max_age = TimeDelta::seconds(policy.freshness_secs);
    if used_percent_at_dt > input.now
        || input.now.signed_duration_since(used_percent_at_dt) > max_age
    {
        return excluded_candidate(
            norm_provider,
            HeadroomEligibility::Unknown,
            HeadroomReason::UsageStale,
            UsageValidity::Stale,
            Some(db_auth_generation),
        );
    }

    let Some(resets_at_raw) = summary.limiting.limiting_resets_at.clone() else {
        return excluded_candidate(
            norm_provider,
            HeadroomEligibility::Unknown,
            HeadroomReason::MissingResetTime,
            UsageValidity::Unavailable,
            Some(db_auth_generation),
        );
    };
    let Some(resets_at_dt) = parse_rfc3339_utc(&resets_at_raw) else {
        return excluded_candidate(
            norm_provider,
            HeadroomEligibility::Unknown,
            HeadroomReason::MissingResetTime,
            UsageValidity::Unavailable,
            Some(db_auth_generation),
        );
    };
    if resets_at_dt <= input.now {
        return excluded_candidate(
            norm_provider,
            HeadroomEligibility::Unknown,
            HeadroomReason::UsageExpired,
            UsageValidity::Expired,
            Some(db_auth_generation),
        );
    }

    let winning_meta = account_windows
        .iter()
        .find(|w| w.window_id == window_id)
        .and_then(|w| window_meta_lookup(input.window_meta, w));
    if !winning_meta.is_some_and(|m| {
        m.auth_generation == db_auth_generation
            && is_official_observation_source(m.observation_source)
    }) {
        return excluded_candidate(
            norm_provider,
            HeadroomEligibility::Unknown,
            HeadroomReason::UnverifiedObservationSource,
            UsageValidity::Unavailable,
            Some(db_auth_generation),
        );
    }

    ProviderHeadroomCandidate {
        provider: norm_provider.to_string(),
        eligibility: HeadroomEligibility::Eligible,
        reason: None,
        limiting_window_id: Some(window_id),
        limiting_remaining_percent: Some(remaining),
        limiting_resets_at: Some(resets_at_raw),
        limiting_used_percent_at: Some(used_percent_at_raw),
        earliest_resets_at: summary.limiting.earliest_resets_at,
        auth_generation: Some(db_auth_generation),
        validity: UsageValidity::Fresh,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn now_ts() -> DateTime<Utc> {
        parse_rfc3339_utc("2026-12-22T10:00:00Z").expect("now")
    }

    fn mk_policy(provider: &str) -> HeadroomProviderPolicy {
        HeadroomProviderPolicy {
            provider: provider.to_string(),
            disabled: false,
            not_tracked: false,
            freshness_secs: freshness_window_secs(provider),
        }
    }

    fn mk_account(id: &str, provider: &str, auth_mode: &str, auth_gen: i64) -> Value {
        json!({
            "id": id,
            "providerKind": provider,
            "authMode": auth_mode,
            "enabled": true,
            "archivedAt": null,
            "authGeneration": auth_gen
        })
    }

    fn mk_verified_probe(subject: &str, auth_gen: i64) -> AccountProbeSnapshot {
        AccountProbeSnapshot {
            auth_state: "ready".to_string(),
            last_checked_at: "2026-12-22T09:59:30Z".to_string(),
            verification_state: Some("verified".to_string()),
            isolation_status: Some("isolated_verified".to_string()),
            identity_source: Some("cli_status".to_string()),
            identity_subject: Some(subject.to_string()),
            bound_subject: Some(subject.to_string()),
            auth_generation: Some(auth_gen),
            login_expires_at: Some("2026-12-23T10:00:00Z".to_string()),
            ..AccountProbeSnapshot::default()
        }
    }

    fn mk_window(
        provider: &str,
        account_id: &str,
        window_id: &str,
        status: &str,
        used_percent: Option<f64>,
        used_percent_at: Option<&str>,
        resets_at: Option<&str>,
    ) -> RateLimitWindowRecord {
        RateLimitWindowRecord {
            account_id: account_id.to_string(),
            account_label: None,
            provider: provider.to_string(),
            window_id: window_id.to_string(),
            label: window_id.to_string(),
            status: status.to_string(),
            used_percent,
            used_percent_at: used_percent_at.map(ToString::to_string),
            resets_at: resets_at.map(ToString::to_string),
            window_minutes: None,
            observed_at: "2026-12-22T09:59:50Z".to_string(),
            stale: false,
            session_id: None,
        }
    }

    fn insert_meta(
        map: &mut HashMap<(String, String, String), WindowScopeMeta>,
        provider: &str,
        account_id: &str,
        window_id: &str,
        auth_gen: i64,
        source: RateLimitObservationSource,
    ) {
        map.insert(
            (
                normalize_provider_key(provider),
                account_id.to_string(),
                window_id.to_string(),
            ),
            WindowScopeMeta {
                auth_generation: auth_gen,
                observation_source: source,
                observed_at: "2026-12-22T09:59:50Z".to_string(),
            },
        );
    }

    type TwoProviderFixture = (
        Vec<HeadroomProviderPolicy>,
        Vec<Value>,
        BTreeMap<String, AccountProbeSnapshot>,
        Vec<RateLimitWindowRecord>,
        HashMap<(String, String, String), WindowScopeMeta>,
        HashMap<String, (String, i64)>,
    );

    fn base_two_provider_fixture() -> TwoProviderFixture {
        let policies = vec![mk_policy("alpha"), mk_policy("beta")];
        let accounts = vec![
            mk_account("acc-a", "alpha", "subscription_cli", 2),
            mk_account("acc-b", "beta", "subscription_cli", 3),
        ];
        let mut probes = BTreeMap::new();
        probes.insert("acc-a".to_string(), mk_verified_probe("subj-a", 2));
        probes.insert("acc-b".to_string(), mk_verified_probe("subj-b", 3));
        let windows = vec![
            mk_window(
                "alpha",
                "acc-a",
                "weekly",
                "ok",
                Some(30.0),
                Some("2026-12-22T09:59:40Z"),
                Some("2026-12-22T18:00:00Z"),
            ),
            mk_window(
                "beta",
                "acc-b",
                "weekly",
                "ok",
                Some(70.0),
                Some("2026-12-22T09:59:45Z"),
                Some("2026-12-22T20:00:00Z"),
            ),
        ];
        let mut meta = HashMap::new();
        insert_meta(
            &mut meta,
            "alpha",
            "acc-a",
            "weekly",
            2,
            RateLimitObservationSource::OfficialCli,
        );
        insert_meta(
            &mut meta,
            "beta",
            "acc-b",
            "weekly",
            3,
            RateLimitObservationSource::RateLimitHeader,
        );
        let mut gens = HashMap::new();
        gens.insert("acc-a".to_string(), ("alpha".to_string(), 2));
        gens.insert("acc-b".to_string(), ("beta".to_string(), 3));
        (policies, accounts, probes, windows, meta, gens)
    }

    #[test]
    fn recommends_strict_winner_and_validates_contract() {
        let (policies, accounts, probes, windows, meta, gens) = base_two_provider_fixture();
        let res = evaluate_new_task_headroom(&HeadroomEvalInput {
            policies: &policies,
            accounts: &accounts,
            probes: &probes,
            windows: &windows,
            window_meta: &meta,
            account_generations: &gens,
            project_default_accounts: &BTreeMap::new(),
            explicit_account_overrides: &BTreeMap::new(),
            now: now_ts(),
        });
        assert!(res.validate().is_ok(), "{res:?}");
        assert_eq!(res.state, HeadroomState::Recommended);
        assert_eq!(res.recommended_provider.as_deref(), Some("alpha"));
        let alpha = res
            .candidates
            .iter()
            .find(|c| c.provider == "alpha")
            .unwrap();
        assert_eq!(alpha.limiting_remaining_percent, Some(70.0));
        assert_eq!(alpha.auth_generation, Some(2));
    }

    #[test]
    fn returns_tie_when_top_remaining_percents_equal() {
        let (policies, accounts, probes, mut windows, meta, gens) = base_two_provider_fixture();
        windows[1].used_percent = Some(30.0);
        let res = evaluate_new_task_headroom(&HeadroomEvalInput {
            policies: &policies,
            accounts: &accounts,
            probes: &probes,
            windows: &windows,
            window_meta: &meta,
            account_generations: &gens,
            project_default_accounts: &BTreeMap::new(),
            explicit_account_overrides: &BTreeMap::new(),
            now: now_ts(),
        });
        assert!(res.validate().is_ok(), "{res:?}");
        assert_eq!(res.state, HeadroomState::Tie);
        assert_eq!(res.recommended_provider, None);
    }

    #[test]
    fn excludes_ambiguous_multi_account_provider_and_uses_project_default_only() {
        let (policies, mut accounts, mut probes, mut windows, mut meta, mut gens) =
            base_two_provider_fixture();
        accounts.push(mk_account("acc-a2", "alpha", "subscription_cli", 1));
        probes.insert("acc-a2".to_string(), mk_verified_probe("subj-a2", 1));
        windows.push(mk_window(
            "alpha",
            "acc-a2",
            "weekly",
            "ok",
            Some(5.0),
            Some("2026-12-22T09:59:40Z"),
            Some("2026-12-22T18:00:00Z"),
        ));
        insert_meta(
            &mut meta,
            "alpha",
            "acc-a2",
            "weekly",
            1,
            RateLimitObservationSource::OfficialCli,
        );
        gens.insert("acc-a2".to_string(), ("alpha".to_string(), 1));

        let no_default = evaluate_new_task_headroom(&HeadroomEvalInput {
            policies: &policies,
            accounts: &accounts,
            probes: &probes,
            windows: &windows,
            window_meta: &meta,
            account_generations: &gens,
            project_default_accounts: &BTreeMap::new(),
            explicit_account_overrides: &BTreeMap::new(),
            now: now_ts(),
        });
        assert!(no_default.validate().is_ok(), "{no_default:?}");
        assert_eq!(no_default.state, HeadroomState::InsufficientData);
        let alpha = no_default
            .candidates
            .iter()
            .find(|c| c.provider == "alpha")
            .unwrap();
        assert_eq!(alpha.eligibility, HeadroomEligibility::Blocked);
        assert_eq!(alpha.reason, Some(HeadroomReason::AccountSelectionRequired));

        windows[0].used_percent = Some(90.0);
        let mut defaults = BTreeMap::new();
        defaults.insert("alpha".to_string(), "acc-a".to_string());
        let with_default = evaluate_new_task_headroom(&HeadroomEvalInput {
            policies: &policies,
            accounts: &accounts,
            probes: &probes,
            windows: &windows,
            window_meta: &meta,
            account_generations: &gens,
            project_default_accounts: &defaults,
            explicit_account_overrides: &BTreeMap::new(),
            now: now_ts(),
        });
        assert!(with_default.validate().is_ok(), "{with_default:?}");
        assert_eq!(with_default.state, HeadroomState::Recommended);
        assert_eq!(with_default.recommended_provider.as_deref(), Some("beta"));
    }

    #[test]
    fn deduplicates_antigravity_and_agy_as_single_provider_with_300s_freshness() {
        let policies = vec![mk_policy("antigravity"), mk_policy("agy")];
        let accounts = vec![mk_account("acc-agy", "antigravity", "subscription_cli", 1)];
        let mut probes = BTreeMap::new();
        probes.insert("acc-agy".to_string(), mk_verified_probe("subj-agy", 1));
        let windows = vec![mk_window(
            "antigravity",
            "acc-agy",
            "weekly",
            "ok",
            Some(25.0),
            Some("2026-12-22T09:56:00Z"),
            Some("2026-12-22T18:00:00Z"),
        )];
        let mut meta = HashMap::new();
        insert_meta(
            &mut meta,
            "agy",
            "acc-agy",
            "weekly",
            1,
            RateLimitObservationSource::OfficialCli,
        );
        let mut gens = HashMap::new();
        gens.insert("acc-agy".to_string(), ("agy".to_string(), 1));
        let res = evaluate_new_task_headroom(&HeadroomEvalInput {
            policies: &policies,
            accounts: &accounts,
            probes: &probes,
            windows: &windows,
            window_meta: &meta,
            account_generations: &gens,
            project_default_accounts: &BTreeMap::new(),
            explicit_account_overrides: &BTreeMap::new(),
            now: now_ts(),
        });
        assert!(res.validate().is_ok(), "{res:?}");
        assert_eq!(res.candidates.len(), 1);
        assert_eq!(res.candidates[0].provider, "agy");
        assert_eq!(res.candidates[0].eligibility, HeadroomEligibility::Eligible);
        assert_eq!(res.state, HeadroomState::InsufficientData);
        assert_eq!(res.recommended_provider, None);
    }

    #[test]
    fn rejects_synthetic_future_stale_exhausted_limited_and_unverified_identity() {
        let (policies, accounts, mut probes, mut windows, mut meta, gens) =
            base_two_provider_fixture();
        insert_meta(
            &mut meta,
            "alpha",
            "acc-a",
            "weekly",
            2,
            RateLimitObservationSource::Synthetic,
        );
        let synth = evaluate_new_task_headroom(&HeadroomEvalInput {
            policies: &policies,
            accounts: &accounts,
            probes: &probes,
            windows: &windows,
            window_meta: &meta,
            account_generations: &gens,
            project_default_accounts: &BTreeMap::new(),
            explicit_account_overrides: &BTreeMap::new(),
            now: now_ts(),
        });
        assert_eq!(synth.state, HeadroomState::InsufficientData);
        assert_eq!(
            synth.candidates[0].reason,
            Some(HeadroomReason::UnverifiedObservationSource)
        );

        insert_meta(
            &mut meta,
            "alpha",
            "acc-a",
            "weekly",
            2,
            RateLimitObservationSource::OfficialCli,
        );
        windows[0].used_percent_at = Some("2026-12-22T10:00:10Z".to_string());
        let future = evaluate_new_task_headroom(&HeadroomEvalInput {
            policies: &policies,
            accounts: &accounts,
            probes: &probes,
            windows: &windows,
            window_meta: &meta,
            account_generations: &gens,
            project_default_accounts: &BTreeMap::new(),
            explicit_account_overrides: &BTreeMap::new(),
            now: now_ts(),
        });
        assert_eq!(
            future.candidates[0].reason,
            Some(HeadroomReason::UsageStale)
        );

        windows[0].used_percent_at = Some("2026-12-22T09:58:00Z".to_string());
        let stale = evaluate_new_task_headroom(&HeadroomEvalInput {
            policies: &policies,
            accounts: &accounts,
            probes: &probes,
            windows: &windows,
            window_meta: &meta,
            account_generations: &gens,
            project_default_accounts: &BTreeMap::new(),
            explicit_account_overrides: &BTreeMap::new(),
            now: now_ts(),
        });
        assert_eq!(stale.candidates[0].reason, Some(HeadroomReason::UsageStale));

        windows[0].used_percent_at = Some("2026-12-22T09:59:40Z".to_string());
        windows[0].used_percent = Some(100.0);
        let exhausted = evaluate_new_task_headroom(&HeadroomEvalInput {
            policies: &policies,
            accounts: &accounts,
            probes: &probes,
            windows: &windows,
            window_meta: &meta,
            account_generations: &gens,
            project_default_accounts: &BTreeMap::new(),
            explicit_account_overrides: &BTreeMap::new(),
            now: now_ts(),
        });
        assert_eq!(
            exhausted.candidates[0].reason,
            Some(HeadroomReason::Exhausted)
        );

        windows[0].used_percent = Some(30.0);
        windows[0].status = "restricted".to_string();
        let restricted = evaluate_new_task_headroom(&HeadroomEvalInput {
            policies: &policies,
            accounts: &accounts,
            probes: &probes,
            windows: &windows,
            window_meta: &meta,
            account_generations: &gens,
            project_default_accounts: &BTreeMap::new(),
            explicit_account_overrides: &BTreeMap::new(),
            now: now_ts(),
        });
        assert_eq!(
            restricted.candidates[0].reason,
            Some(HeadroomReason::Exhausted)
        );

        windows[0].status = "ok".to_string();
        probes.get_mut("acc-a").unwrap().verification_state = None;
        let legacy_state = evaluate_new_task_headroom(&HeadroomEvalInput {
            policies: &policies,
            accounts: &accounts,
            probes: &probes,
            windows: &windows,
            window_meta: &meta,
            account_generations: &gens,
            project_default_accounts: &BTreeMap::new(),
            explicit_account_overrides: &BTreeMap::new(),
            now: now_ts(),
        });
        assert_eq!(
            legacy_state.candidates[0].reason,
            Some(HeadroomReason::IdentityUnverified)
        );

        probes.get_mut("acc-a").unwrap().verification_state = Some("verified".to_string());
        probes.get_mut("acc-a").unwrap().bound_subject = Some("other-subj".to_string());
        let mismatch = evaluate_new_task_headroom(&HeadroomEvalInput {
            policies: &policies,
            accounts: &accounts,
            probes: &probes,
            windows: &windows,
            window_meta: &meta,
            account_generations: &gens,
            project_default_accounts: &BTreeMap::new(),
            explicit_account_overrides: &BTreeMap::new(),
            now: now_ts(),
        });
        assert_eq!(
            mismatch.candidates[0].reason,
            Some(HeadroomReason::IdentityUnverified)
        );
    }

    #[test]
    fn excludes_not_tracked_and_mismatched_generation_and_model_scoped_windows() {
        let (mut policies, accounts, probes, mut windows, mut meta, gens) =
            base_two_provider_fixture();
        policies[0].not_tracked = true;
        let not_tracked = evaluate_new_task_headroom(&HeadroomEvalInput {
            policies: &policies,
            accounts: &accounts,
            probes: &probes,
            windows: &windows,
            window_meta: &meta,
            account_generations: &gens,
            project_default_accounts: &BTreeMap::new(),
            explicit_account_overrides: &BTreeMap::new(),
            now: now_ts(),
        });
        assert_eq!(
            not_tracked.candidates[0].reason,
            Some(HeadroomReason::NotTracked)
        );

        policies[0].not_tracked = false;
        insert_meta(
            &mut meta,
            "alpha",
            "acc-a",
            "weekly",
            1,
            RateLimitObservationSource::OfficialCli,
        );
        let gen_mismatch = evaluate_new_task_headroom(&HeadroomEvalInput {
            policies: &policies,
            accounts: &accounts,
            probes: &probes,
            windows: &windows,
            window_meta: &meta,
            account_generations: &gens,
            project_default_accounts: &BTreeMap::new(),
            explicit_account_overrides: &BTreeMap::new(),
            now: now_ts(),
        });
        assert_eq!(
            gen_mismatch.candidates[0].reason,
            Some(HeadroomReason::AuthGenerationMismatch)
        );

        windows[0].window_id = "model:opus".to_string();
        meta.remove(&(
            "alpha".to_string(),
            "acc-a".to_string(),
            "weekly".to_string(),
        ));
        insert_meta(
            &mut meta,
            "alpha",
            "acc-a",
            "model:opus",
            2,
            RateLimitObservationSource::OfficialCli,
        );
        let model_scoped = evaluate_new_task_headroom(&HeadroomEvalInput {
            policies: &policies,
            accounts: &accounts,
            probes: &probes,
            windows: &windows,
            window_meta: &meta,
            account_generations: &gens,
            project_default_accounts: &BTreeMap::new(),
            explicit_account_overrides: &BTreeMap::new(),
            now: now_ts(),
        });
        assert_eq!(
            model_scoped.candidates[0].reason,
            Some(HeadroomReason::ModelScopeUnknown)
        );
    }

    #[test]
    fn parses_headroom_selection_and_rejects_forbidden_fields_and_unsupported_kinds() {
        let valid = json!({
            "provider": "alpha",
            "limitingWindowId": "weekly",
            "limitingUsedPercentAt": "2026-12-22T09:59:40Z",
            "authGeneration": 2,
            "evaluatedAt": "2026-12-22T10:00:00Z"
        });
        assert!(parse_headroom_selection(&valid).is_ok());

        let forged = json!({
            "provider": "alpha",
            "limitingWindowId": "weekly",
            "limitingUsedPercentAt": "2026-12-22T09:59:40Z",
            "authGeneration": 2,
            "evaluatedAt": "2026-12-22T10:00:00Z",
            "headroomSelectionConfirmed": true
        });
        assert!(parse_headroom_selection(&forged).is_err());

        assert!(is_headroom_session_kind_supported(
            &json!({}),
            false,
            false,
            "agent",
            false
        ));
        assert!(is_headroom_session_kind_supported(
            &json!({}),
            false,
            true,
            "",
            false
        ));
        assert!(!is_headroom_session_kind_supported(
            &json!({}),
            true,
            false,
            "agent",
            false
        ));
        assert!(!is_headroom_session_kind_supported(
            &json!({}),
            false,
            false,
            "agent",
            true
        ));
        assert!(!is_headroom_session_kind_supported(
            &json!({ "workKey": "k1" }),
            false,
            false,
            "agent",
            false
        ));
        assert!(!is_headroom_session_kind_supported(
            &json!({ "botId": "b1" }),
            false,
            false,
            "agent",
            false
        ));
        assert!(!is_headroom_session_kind_supported(
            &json!({}),
            false,
            false,
            "orchestrator",
            false
        ));
        assert!(is_model_scoped_window_id("claude", "seven_day_opus"));
        assert!(is_model_scoped_window_id("claude", "SEVEN_DAY_SONNET"));
        assert!(is_model_scoped_window_id("claude", "seven_day_haiku"));
        assert!(is_model_scoped_window_id("claude", "weekly-opus"));
        assert!(is_model_scoped_window_id("newcli", "model:foo"));
        assert!(!is_model_scoped_window_id("claude", "weekly"));
        assert!(!is_model_scoped_window_id("codex", "seven_day_haiku"));
    }
}
