use std::path::Path;

use af_desk_db::settings::{
    AccountFailoverSettingsData, normalize_provider_id, read_account_failover_settings_from_dir,
};
use af_desk_db::{
    DbError, DeskDb, RateLimitWindowRecord, RateLimitWriteScope, RecordRateLimitWindowInput,
    SessionRecord,
};
use af_protocol::providers::{provider_window_model_scope, window_covers_model};
use chrono::DateTime;
use serde::Serialize;
use serde_json::{Map, Value, json};

pub const CLASS_B_OFF_ENV: &str = "AFDESK_B_OFF";
pub const ACCOUNT_LIMIT_FALLBACK_TTL_MS: i64 = 15 * 60 * 1_000;
pub const FAILOVER_TOAST_TITLE: &str = "사용 한도로 백업 계정으로 자동 전환했습니다";
pub const MODEL_DOWNGRADE_TOAST_TITLE: &str = "모델 사용 한도로 하위 모델로 자동 전환했습니다";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RateLimitScope {
    AccountWide,
    PerModel { window_id: String },
}

impl RateLimitScope {
    pub fn as_telemetry_str(&self) -> &str {
        match self {
            Self::AccountWide => "account_wide",
            Self::PerModel { window_id } => window_id.as_str(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ModelDowngradeOutcome {
    Selected(String),
    AllFallbackModelsLimited {
        attempted_models: Vec<String>,
        earliest_resets_at: Option<String>,
    },
    OptInDisabled,
    ClassBDisabled,
    UnsupportedScope,
    SideEffectsPresent,
    NoFallbackModelsConfigured,
    NoEligibleFallbackModels,
}

pub struct ModelDowngradeRequest<'a> {
    pub provider: &'a str,
    pub settings: &'a AccountFailoverSettingsData,
    pub windows: &'a [RateLimitWindowRecord],
    pub account_id: Option<&'a str>,
    pub model_requested: Option<&'a str>,
    pub attempted_models: &'a [String],
    pub scope: &'a RateLimitScope,
    pub zero_side_effects: bool,
    pub now_ms: i64,
    pub class_b_disabled: bool,
}

pub struct ModelDowngradeEventInput<'a> {
    pub provider: &'a str,
    pub account_id: Option<&'a str>,
    pub account_label: Option<&'a str>,
    pub model_requested: Option<&'a str>,
    pub model_executed: &'a str,
    pub model_observed: Option<&'a str>,
    pub attempted_models: &'a [String],
    pub resets_at: Option<&'a str>,
    pub target_id: &'a str,
    pub project_id: Option<&'a str>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TurnLatencyBreakdown {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub queue_wait_ms: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub workspace_wait_ms: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub prompt_assembly_ms: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub spawn_ms: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub first_output_ms: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub execution_ms: Option<u64>,
    pub total_ms: u64,
}

pub struct TurnModelTelemetryInput<'a> {
    pub session_id: &'a str,
    pub turn_id: &'a str,
    pub thread_id: &'a str,
    pub project_id: Option<&'a str>,
    pub provider: &'a str,
    pub account_id: Option<&'a str>,
    pub status: &'a str,
    pub error_code: Option<&'a str>,
    pub model_requested: Option<&'a str>,
    pub model_executed: Option<&'a str>,
    pub model_observed: Option<&'a str>,
    pub downgraded: bool,
    pub limit_scope: Option<&'a RateLimitScope>,
    pub attempted_models: &'a [String],
    pub invocation_id: Option<&'a str>,
    pub parent_invocation_id: Option<&'a str>,
    pub latency: Option<&'a TurnLatencyBreakdown>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct FailoverEndpointMeta {
    pub provider: String,
    pub account_id: Option<String>,
    pub account_label: Option<String>,
    pub model: Option<String>,
}

pub struct FailoverEventInput<'a> {
    pub scope: &'a str,
    pub reason: &'a str,
    pub from: &'a FailoverEndpointMeta,
    pub to: Option<&'a FailoverEndpointMeta>,
    pub resets_at: Option<&'a str>,
    pub target_id: &'a str,
    pub project_id: Option<&'a str>,
}

pub struct BotFailoverGateQuery<'a> {
    pub settings: &'a AccountFailoverSettingsData,
    pub from_provider: &'a str,
    pub from_account_id: Option<&'a str>,
    pub effective_from_account_id: Option<&'a str>,
    pub candidate_provider: &'a str,
    pub candidate_account_id: Option<&'a str>,
    pub candidate_auth_mode: Option<&'a str>,
    pub attempted_account_ids: &'a [String],
    pub attempted_subscription_providers: &'a [String],
    pub class_b_disabled: bool,
}

fn non_empty(raw: Option<&str>) -> Option<&str> {
    raw.map(str::trim).filter(|s| !s.is_empty())
}

fn norm_provider(raw: &str) -> String {
    normalize_provider_id(&raw.to_ascii_lowercase()).to_string()
}

pub fn is_class_b_account_failover_disabled() -> bool {
    std::env::var(CLASS_B_OFF_ENV).is_ok_and(|v| v.trim() == "1")
}

pub fn is_window_unexpired_limited(window: &RateLimitWindowRecord, now_ms: i64) -> bool {
    if !window.status.eq_ignore_ascii_case("limited") || window.stale {
        return false;
    }
    if let Some(raw) = non_empty(window.resets_at.as_deref())
        && let Ok(dt) = DateTime::parse_from_rfc3339(raw)
    {
        return dt.timestamp_millis() > now_ms;
    }
    (window.window_id == "account"
        || provider_window_model_scope(&window.provider, &window.window_id).is_some())
        && DateTime::parse_from_rfc3339(window.observed_at.trim()).is_ok_and(|obs| {
            now_ms.saturating_sub(obs.timestamp_millis()) <= ACCOUNT_LIMIT_FALLBACK_TTL_MS
        })
}

pub fn is_account_rate_limited(
    windows: &[RateLimitWindowRecord],
    provider: &str,
    account_id: Option<&str>,
    now_ms: i64,
) -> bool {
    let norm = norm_provider(provider);
    let target = normalized_window_account_id(&norm, account_id);
    windows.iter().any(|w| {
        normalize_provider_id(&w.provider.to_ascii_lowercase()) == norm
            && w.account_id == target
            && is_window_unexpired_limited(w, now_ms)
    })
}

pub fn account_rate_limit_resets_at(
    windows: &[RateLimitWindowRecord],
    provider: &str,
    account_id: Option<&str>,
    now_ms: i64,
) -> Option<String> {
    let norm = norm_provider(provider);
    let target = normalized_window_account_id(&norm, account_id);
    let mut earliest: Option<String> = None;
    for w in windows {
        if normalize_provider_id(&w.provider.to_ascii_lowercase()) == norm
            && w.account_id == target
            && is_window_unexpired_limited(w, now_ms)
        {
            earliest = earliest_rfc3339(earliest.as_deref(), w.resets_at.as_deref());
        }
    }
    earliest
}

pub fn is_bot_failover_candidate_allowed(q: &BotFailoverGateQuery<'_>) -> bool {
    let _ = q;
    false
}

pub fn set_account_rate_limit(
    db: &DeskDb,
    provider: &str,
    account_id: Option<&str>,
    auth_generation: Option<i64>,
    resets_at: Option<&str>,
    limited: bool,
    session_id: Option<&str>,
) {
    set_scoped_rate_limit(
        db,
        provider,
        account_id,
        auth_generation,
        "account",
        limited.then_some(RateLimitHit {
            resets_at,
            session_id,
        }),
    );
}

pub fn record_account_rate_limit(
    db: &DeskDb,
    provider: &str,
    account_id: Option<&str>,
    auth_generation: Option<i64>,
    resets_at: Option<&str>,
    session_id: Option<&str>,
) {
    set_account_rate_limit(
        db,
        provider,
        account_id,
        auth_generation,
        resets_at,
        true,
        session_id,
    );
}

pub fn clear_account_rate_limit(
    db: &DeskDb,
    provider: &str,
    account_id: Option<&str>,
    auth_generation: Option<i64>,
) {
    set_account_rate_limit(db, provider, account_id, auth_generation, None, false, None);
}

pub fn is_account_wide_window_id(provider: &str, window_id: &str) -> bool {
    provider_window_model_scope(provider, window_id).is_none()
}

fn is_limited_window_status(status: &str) -> bool {
    let trimmed = status.trim();
    trimmed.eq_ignore_ascii_case("limited")
        || trimmed.eq_ignore_ascii_case("rejected")
        || trimmed.eq_ignore_ascii_case("restricted")
}

pub fn classify_usage_limit_scope(
    provider: &str,
    model_requested: Option<&str>,
    model_observed: Option<&str>,
    rate_limits: &[(&str, &str)],
) -> RateLimitScope {
    if rate_limits.iter().any(|(win_id, status)| {
        is_account_wide_window_id(provider, win_id) && is_limited_window_status(status)
    }) {
        return RateLimitScope::AccountWide;
    }
    let effective_model = non_empty(model_requested).or_else(|| non_empty(model_observed));
    let covering = effective_model.and_then(|model| {
        rate_limits.iter().find(|(win_id, status)| {
            window_covers_model(provider, win_id, model) && is_limited_window_status(status)
        })
    });
    match covering {
        Some((win_id, _)) => RateLimitScope::PerModel {
            window_id: win_id.trim().to_string(),
        },
        None => RateLimitScope::AccountWide,
    }
}

pub struct RateLimitHit<'a> {
    pub resets_at: Option<&'a str>,
    pub session_id: Option<&'a str>,
}

pub fn set_scoped_rate_limit(
    db: &DeskDb,
    provider: &str,
    account_id: Option<&str>,
    auth_generation: Option<i64>,
    window_id: &str,
    hit: Option<RateLimitHit<'_>>,
) {
    let Some(auth_gen) = auth_generation.filter(|g| *g >= 0) else {
        return;
    };
    let norm = norm_provider(provider);
    let trimmed_window = window_id.trim();
    let effective_window = if trimmed_window.is_empty() {
        "account"
    } else {
        trimmed_window
    };
    let resolved_account_id = normalized_window_account_id(&norm, account_id);
    let scope = RateLimitWriteScope {
        provider: norm.clone(),
        account_id: resolved_account_id.clone(),
        auth_generation: auth_gen,
    };
    let _ = db.upsert_rate_limit_window_scoped(
        &scope,
        RecordRateLimitWindowInput {
            account_id: resolved_account_id,
            provider: norm,
            window_id: effective_window.to_string(),
            status: if hit.is_some() { "limited" } else { "ok" }.to_string(),
            used_percent: hit.as_ref().map(|_| 100.0),
            resets_at: hit
                .as_ref()
                .and_then(|h| non_empty(h.resets_at))
                .map(str::to_string),
            observed_at: None,
            session_id: hit.and_then(|h| h.session_id).map(str::to_string),
        },
    );
}

pub fn record_model_rate_limit(
    db: &DeskDb,
    provider: &str,
    account_id: Option<&str>,
    auth_generation: Option<i64>,
    window_id: &str,
    resets_at: Option<&str>,
    session_id: Option<&str>,
) {
    set_scoped_rate_limit(
        db,
        provider,
        account_id,
        auth_generation,
        window_id,
        Some(RateLimitHit {
            resets_at,
            session_id,
        }),
    );
}

pub fn record_rate_limit_for_scope(
    db: &DeskDb,
    provider: &str,
    account_id: Option<&str>,
    auth_generation: Option<i64>,
    scope: &RateLimitScope,
    resets_at: Option<&str>,
    session_id: Option<&str>,
) {
    match scope {
        RateLimitScope::PerModel { window_id } => {
            record_model_rate_limit(
                db,
                provider,
                account_id,
                auth_generation,
                window_id,
                resets_at,
                session_id,
            );
        }
        RateLimitScope::AccountWide => {
            record_account_rate_limit(
                db,
                provider,
                account_id,
                auth_generation,
                resets_at,
                session_id,
            );
        }
    }
}

fn has_matching_limited_window<F>(
    windows: &[RateLimitWindowRecord],
    provider: &str,
    account_id: Option<&str>,
    now_ms: i64,
    pred: F,
) -> bool
where
    F: Fn(&RateLimitWindowRecord) -> bool,
{
    let norm = norm_provider(provider);
    let target = normalized_window_account_id(&norm, account_id);
    windows.iter().any(|w| {
        normalize_provider_id(&w.provider.to_ascii_lowercase()) == norm
            && w.account_id == target
            && pred(w)
            && is_window_unexpired_limited(w, now_ms)
    })
}

pub fn is_account_wide_rate_limited(
    windows: &[RateLimitWindowRecord],
    provider: &str,
    account_id: Option<&str>,
    now_ms: i64,
) -> bool {
    has_matching_limited_window(windows, provider, account_id, now_ms, |w| {
        is_account_wide_window_id(provider, &w.window_id)
    })
}

pub fn is_model_rate_limited(
    windows: &[RateLimitWindowRecord],
    provider: &str,
    account_id: Option<&str>,
    model: &str,
    now_ms: i64,
) -> bool {
    is_account_wide_rate_limited(windows, provider, account_id, now_ms)
        || has_matching_limited_window(windows, provider, account_id, now_ms, |w| {
            window_covers_model(provider, &w.window_id, model)
        })
}

fn active_model_limit_resets_at(
    windows: &[RateLimitWindowRecord],
    provider: &str,
    account_id: Option<&str>,
    blocks: impl Fn(&str) -> bool,
    now_ms: i64,
) -> Option<String> {
    active_limit_resets_at_filtered(windows, provider, account_id, now_ms, |w| {
        is_account_wide_window_id(provider, &w.window_id) || blocks(&w.window_id)
    })
}

pub fn select_next_fallback_model(req: &ModelDowngradeRequest<'_>) -> ModelDowngradeOutcome {
    let norm = norm_provider(req.provider);
    if !req.settings.is_auto_downgrade_model_enabled() {
        return ModelDowngradeOutcome::OptInDisabled;
    }
    let Some(policy) = req
        .settings
        .policy_for(&norm)
        .filter(|p| p.auto_downgrade_model_on_limit)
    else {
        return ModelDowngradeOutcome::OptInDisabled;
    };
    use ModelDowngradeOutcome::*;
    if req.class_b_disabled {
        return ClassBDisabled;
    }
    let RateLimitScope::PerModel {
        window_id: failed_window_id,
    } = req.scope
    else {
        return UnsupportedScope;
    };
    if !req.zero_side_effects {
        return SideEffectsPresent;
    }
    if policy.fallback_models.is_empty() {
        return NoFallbackModelsConfigured;
    }
    let mut attempted = req.attempted_models.to_vec();
    if let Some(req_m) = non_empty(req.model_requested)
        && !attempted.iter().any(|m| m.eq_ignore_ascii_case(req_m))
    {
        attempted.push(req_m.to_string());
    }
    let (mut saw_limited, mut earliest, mut fallback_text) = (false, None, None);
    for cand in policy
        .fallback_models
        .iter()
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
    {
        if non_empty(req.model_requested).is_some_and(|m| m.eq_ignore_ascii_case(cand))
            || attempted.iter().any(|m| m.eq_ignore_ascii_case(cand))
        {
            saw_limited = true;
            continue;
        }
        let shares_failed_window = window_covers_model(&norm, failed_window_id, cand);
        if shares_failed_window
            || is_model_rate_limited(req.windows, &norm, req.account_id, cand, req.now_ms)
        {
            saw_limited = true;
            attempted.push(cand.to_string());
            let own_window = !shares_failed_window
                && req
                    .windows
                    .iter()
                    .any(|w| window_covers_model(&norm, &w.window_id, cand));
            let r = active_model_limit_resets_at(
                req.windows,
                &norm,
                req.account_id,
                |window_id| {
                    if own_window {
                        window_covers_model(&norm, window_id, cand)
                    } else {
                        window_id == failed_window_id.as_str()
                    }
                },
                req.now_ms,
            );
            merge_earliest_reset(r, &mut earliest, &mut fallback_text);
            continue;
        }
        return Selected(cand.to_string());
    }
    if !saw_limited {
        return NoEligibleFallbackModels;
    }
    let r = active_model_limit_resets_at(
        req.windows,
        &norm,
        req.account_id,
        |window_id| window_id == failed_window_id.as_str(),
        req.now_ms,
    );
    merge_earliest_reset(r, &mut earliest, &mut fallback_text);
    AllFallbackModelsLimited {
        attempted_models: attempted,
        earliest_resets_at: earliest.map(|(_, s)| s).or(fallback_text),
    }
}

pub fn build_model_downgrade_event_payload(input: &ModelDowngradeEventInput<'_>) -> Value {
    let from_model = non_empty(input.model_requested);
    let reset = non_empty(input.resets_at)
        .map(|r| format!(" (기존 모델 초기화 예정: {r})"))
        .unwrap_or_default();
    let body = format!(
        "{}의 {} 모델이 사용 한도에 도달해 {} 모델로 이어서 실행합니다.{reset} 설정에서 모델 자동 강등을 끌 수 있습니다.",
        input.provider,
        from_model.unwrap_or("default"),
        input.model_executed
    );
    let from_ep = FailoverEndpointMeta {
        provider: input.provider.to_string(),
        account_id: input.account_id.map(str::to_string),
        account_label: input.account_label.map(str::to_string),
        model: from_model.map(str::to_string),
    };
    let to_ep = FailoverEndpointMeta {
        model: Some(input.model_executed.to_string()),
        ..from_ep.clone()
    };
    let ev = FailoverEventInput {
        scope: "session",
        reason: "model_usage_limit_reached",
        from: &from_ep,
        to: Some(&to_ep),
        resets_at: input.resets_at,
        target_id: input.target_id,
        project_id: input.project_id,
    };
    let mut payload = build_failover_event_payload(&ev);
    if let Some(obj) = payload.as_object_mut() {
        obj.insert("title".to_string(), json!(MODEL_DOWNGRADE_TOAST_TITLE));
        obj.insert("body".to_string(), json!(body));
    }
    attach_model_telemetry_to_failover_payload(
        &mut payload,
        from_model,
        Some(input.model_executed),
        input.model_observed,
        true,
        input.attempted_models,
    );
    payload
}

pub fn build_model_telemetry_payload(input: &TurnModelTelemetryInput<'_>) -> Value {
    let mut payload = json!({
        "scope": "session", "sessionId": input.session_id, "turnId": input.turn_id,
        "threadId": input.thread_id, "projectId": input.project_id, "provider": input.provider,
        "accountId": input.account_id, "status": input.status, "errorCode": input.error_code,
        "modelRequested": non_empty(input.model_requested),
        "modelExecuted": non_empty(input.model_executed),
        "modelObserved": non_empty(input.model_observed),
        "downgraded": input.downgraded,
        "limitScope": input.limit_scope.map(RateLimitScope::as_telemetry_str),
        "attemptedModels": input.attempted_models,
    });
    if let Some(obj) = payload.as_object_mut() {
        if let Some(invocation_id) = non_empty(input.invocation_id) {
            obj.insert("invocationId".to_string(), json!(invocation_id));
        }
        if let Some(parent_id) = non_empty(input.parent_invocation_id) {
            obj.insert("parentInvocationId".to_string(), json!(parent_id));
        }
        if let Some(latency) = input.latency {
            obj.insert("latency".to_string(), json!(latency));
        }
    }
    payload
}

pub fn extract_reset_hint(resets_at: Option<&str>, message: &str) -> Option<String> {
    non_empty(resets_at)
        .or_else(|| {
            message
                .split_once(" · resets ")
                .and_then(|(_, h)| non_empty(h.lines().next()))
        })
        .map(ToString::to_string)
}

pub fn earliest_rfc3339(a: Option<&str>, b: Option<&str>) -> Option<String> {
    let parse = |raw: Option<&str>| -> Option<(i64, String)> {
        let s = non_empty(raw)?;
        Some((
            DateTime::parse_from_rfc3339(s).ok()?.timestamp_millis(),
            s.to_string(),
        ))
    };
    match (parse(a), parse(b)) {
        (Some((ta, sa)), Some((tb, sb))) => Some(if ta <= tb { sa } else { sb }),
        (Some((_, s)), None) | (None, Some((_, s))) => Some(s),
        (None, None) => non_empty(a)
            .or_else(|| non_empty(b))
            .map(ToString::to_string),
    }
}

pub fn format_all_backups_limited_message(provider: &str, resets_at: Option<&str>) -> String {
    match non_empty(resets_at) {
        Some(reset) => format!(
            "{provider}에 설정한 백업 계정이 모두 사용 한도에 도달해 자동 전환을 멈췄습니다. 가장 이른 초기화 예정 시각은 {reset}입니다. 다른 프로바이더로 전환하거나 초기화 뒤 다시 시도해 주세요."
        ),
        None => format!(
            "{provider}에 설정한 백업 계정이 모두 사용 한도에 도달해 자동 전환을 멈췄습니다. 다른 프로바이더로 전환하거나 한도가 초기화된 뒤 다시 시도해 주세요."
        ),
    }
}

pub fn format_bot_same_provider_failover_summary(
    provider: &str,
    from_label: &str,
    to_label: &str,
) -> String {
    format!("{provider}({from_label}) 한도 도달로 {to_label} 계정으로 자동 전환")
}

pub fn build_failover_event_payload(input: &FailoverEventInput<'_>) -> Value {
    let from_name = endpoint_display_name(input.from);
    let (title, body) = match input.to {
        Some(to) => {
            let to_name = endpoint_display_name(to);
            let reset = non_empty(input.resets_at)
                .map(|r| format!(" (기존 계정 초기화 예정: {r})"))
                .unwrap_or_default();
            let to_target = if norm_provider(&input.from.provider) != norm_provider(&to.provider) {
                format!("{}의 {to_name} 계정으로", to.provider)
            } else {
                format!("{to_name} 계정으로")
            };
            (
                FAILOVER_TOAST_TITLE.to_string(),
                format!(
                    "{}의 {from_name} 계정이 사용 한도에 도달해 {to_target} 이어서 실행합니다.{reset} 설정에서 자동 전환을 끌 수 있습니다.",
                    input.from.provider
                ),
            )
        }
        None => (
            format!(
                "{} 백업 계정이 모두 사용 한도에 도달했습니다",
                input.from.provider
            ),
            format_all_backups_limited_message(&input.from.provider, input.resets_at),
        ),
    };
    let ep = |e: &FailoverEndpointMeta| {
        json!({
            "provider": e.provider, "accountId": e.account_id,
            "accountLabel": e.account_label, "model": e.model,
        })
    };
    json!({
        "scope": input.scope, "reason": input.reason,
        "from": ep(input.from), "to": input.to.map(ep),
        "resetsAt": input.resets_at, "targetId": input.target_id,
        "projectId": input.project_id, "title": title, "body": body,
    })
}

fn endpoint_display_name(endpoint: &FailoverEndpointMeta) -> &str {
    non_empty(endpoint.account_label.as_deref())
        .or_else(|| non_empty(endpoint.account_id.as_deref()))
        .unwrap_or(&endpoint.provider)
}

fn normalized_window_account_id(norm_provider: &str, account_id: Option<&str>) -> String {
    non_empty(account_id)
        .map(ToString::to_string)
        .unwrap_or_else(|| format!("default:{norm_provider}"))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BackupAccountCandidate {
    pub id: String,
    pub label: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BackupSelectionOutcome {
    Selected(BackupAccountCandidate),
    AllBackupsLimited {
        attempted_account_ids: Vec<String>,
        earliest_resets_at: Option<String>,
    },
    OptInDisabled,
    ClassBDisabled,
    NoBackupsConfigured,
    NoEligibleBackups,
}

pub struct BackupSelectionRequest<'a> {
    pub provider: &'a str,
    pub settings: &'a AccountFailoverSettingsData,
    pub accounts: &'a [Value],
    pub windows: &'a [RateLimitWindowRecord],
    pub current_account_id: Option<&'a str>,
    pub attempted_account_ids: &'a [String],
    pub now_ms: i64,
    pub class_b_disabled: bool,
}

pub struct SessionFailoverPlan {
    pub selection: BackupSelectionOutcome,
    pub current_label: Option<String>,
    pub recommended: Option<BackupAccountCandidate>,
}

pub struct ManualSwitchInput {
    pub account_id: Option<String>,
    pub auto_switch_on_limit: Option<bool>,
    pub backup_account_ids: Option<Value>,
    pub model: Option<Value>,
    pub effort: Option<Value>,
    pub retry_prompt_present: bool,
    pub expected_version: Option<i64>,
    pub start_new_session: Option<bool>,
    pub multi_account_available: bool,
    pub provider_update_in_progress: bool,
    pub target_verification_state: Option<String>,
    pub target_isolation_unsupported: bool,
    pub accept_accounts_without_login: bool,
    pub initiator_kind: af_desk_db::UsageInitiatorKind,
}

pub struct ManualSwitchOutcome {
    pub session: SessionRecord,
    pub switched_from_account_id: Option<String>,
    pub account_id: String,
    pub auto_switch_on_limit: bool,
    pub preserved_source_session_id: Option<String>,
}

#[derive(Debug)]
pub enum ManualSwitchError {
    Db(DbError),
    Blocked {
        block_reason: &'static str,
        message: String,
    },
}

impl From<DbError> for ManualSwitchError {
    fn from(value: DbError) -> Self {
        Self::Db(value)
    }
}

pub fn select_next_backup_account(req: &BackupSelectionRequest<'_>) -> BackupSelectionOutcome {
    let _ = req;
    BackupSelectionOutcome::OptInDisabled
}

pub fn recommend_manual_backup_account(
    req: &BackupSelectionRequest<'_>,
) -> Option<BackupAccountCandidate> {
    let _ = req;
    None
}

pub struct SessionFailoverPlanInput<'a> {
    pub data_dir: &'a Path,
    pub provider: &'a str,
    pub failed_account_id: Option<&'a str>,
    pub failed_account_auth_generation: Option<i64>,
    pub resets_at: Option<&'a str>,
    pub session_id: &'a str,
    pub attempted: &'a [String],
    pub scope: &'a RateLimitScope,
}

pub struct ModelDowngradePlanInput<'a> {
    pub data_dir: &'a Path,
    pub provider: &'a str,
    pub account_id: Option<&'a str>,
    pub model_requested: Option<&'a str>,
    pub attempted_models: &'a [String],
    pub scope: &'a RateLimitScope,
    pub zero_side_effects: bool,
}

pub struct ModelDowngradePlan {
    pub outcome: ModelDowngradeOutcome,
    pub account_label: Option<String>,
}

pub fn attach_model_telemetry_to_failover_payload(
    payload: &mut Value,
    model_requested: Option<&str>,
    model_executed: Option<&str>,
    model_observed: Option<&str>,
    downgraded: bool,
    attempted_models: &[String],
) {
    if let Some(obj) = payload.as_object_mut() {
        for (k, v) in [
            ("modelRequested", json!(non_empty(model_requested))),
            ("modelExecuted", json!(non_empty(model_executed))),
            ("modelObserved", json!(non_empty(model_observed))),
            ("downgraded", json!(downgraded)),
            ("attemptedModels", json!(attempted_models)),
        ] {
            obj.insert(k.to_string(), v);
        }
    }
}

pub fn plan_model_downgrade_on_db(
    db: &DeskDb,
    input: &ModelDowngradePlanInput<'_>,
) -> ModelDowngradePlan {
    let accounts = db.list_provider_accounts().unwrap_or_default();
    let windows = db.usage_limits().map(|r| r.windows).unwrap_or_default();
    let settings = read_account_failover_settings_from_dir(input.data_dir);
    let class_b_disabled = is_class_b_account_failover_disabled();
    let account_label = lookup_account_label(&accounts, input.account_id);
    let outcome = select_next_fallback_model(&ModelDowngradeRequest {
        provider: input.provider,
        settings: &settings,
        windows: &windows,
        account_id: input.account_id,
        model_requested: input.model_requested,
        attempted_models: input.attempted_models,
        scope: input.scope,
        zero_side_effects: input.zero_side_effects,
        now_ms: chrono::Utc::now().timestamp_millis(),
        class_b_disabled,
    });
    ModelDowngradePlan {
        outcome,
        account_label,
    }
}

pub fn plan_session_failover_on_db_with_scope(
    db: &DeskDb,
    input: &SessionFailoverPlanInput<'_>,
) -> SessionFailoverPlan {
    record_rate_limit_for_scope(
        db,
        input.provider,
        input.failed_account_id,
        input.failed_account_auth_generation,
        input.scope,
        input.resets_at,
        Some(input.session_id),
    );
    let accounts = db.list_provider_accounts().unwrap_or_default();
    let windows = db.usage_limits().map(|r| r.windows).unwrap_or_default();
    let settings = read_account_failover_settings_from_dir(input.data_dir);
    let class_b_disabled = is_class_b_account_failover_disabled();
    let current_label = lookup_account_label(&accounts, input.failed_account_id);
    let req = BackupSelectionRequest {
        provider: input.provider,
        settings: &settings,
        accounts: &accounts,
        windows: &windows,
        current_account_id: input.failed_account_id,
        attempted_account_ids: input.attempted,
        now_ms: chrono::Utc::now().timestamp_millis(),
        class_b_disabled,
    };
    let selection = select_next_backup_account(&req);
    let recommended = (!matches!(selection, BackupSelectionOutcome::AllBackupsLimited { .. }))
        .then(|| recommend_manual_backup_account(&req))
        .flatten();
    SessionFailoverPlan {
        selection,
        current_label,
        recommended,
    }
}

pub fn apply_manual_session_switch_on_db(
    db: &DeskDb,
    data_dir: &Path,
    session_id: &str,
    input: ManualSwitchInput,
) -> Result<ManualSwitchOutcome, ManualSwitchError> {
    let _ = data_dir;
    if input.auto_switch_on_limit == Some(true) {
        return Err(DbError::Conflict {
            code: "account_auto_switch_forbidden",
            message: "Automatic subscription account switching on limit is disabled by contract"
                .to_string(),
        }
        .into());
    }
    if let Some(ref raw_backups) = input.backup_account_ids {
        let Some(arr) = raw_backups.as_array() else {
            return Err(DbError::InvalidInput {
                code: "invalid_settings_patch",
                message: "backupAccountIds must be an array".to_string(),
            }
            .into());
        };
        if !arr.is_empty() {
            return Err(DbError::Conflict {
                code: "account_auto_switch_forbidden",
                message: "Automatic backup account rotation lists are disabled by contract"
                    .to_string(),
            }
            .into());
        }
    }
    if input.retry_prompt_present {
        return Err(DbError::Conflict {
            code: "account_switch_retry_transfer_forbidden",
            message: "Transferring previous prompt or retry state across accounts is forbidden"
                .to_string(),
        }
        .into());
    }
    let target_account_id = match input
        .account_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(id) => id.to_string(),
        None => {
            return Err(DbError::Conflict {
                code: "account_auto_switch_forbidden",
                message: "Explicit accountId is required; automatic backup candidate selection is disabled"
                    .to_string(),
            }
            .into());
        }
    };

    let current = db.get_session(session_id)?;
    if let Some(expected_ver) = input.expected_version {
        let actual_ver = db.get_session_account_version(session_id)?;
        if actual_ver != expected_ver {
            return Err(ManualSwitchError::Blocked {
                block_reason: "switch_conflict",
                message: format!(
                    "Session version mismatch: expected {expected_ver}, current {actual_ver}"
                ),
            });
        }
    }
    if db.has_active_session_turn(session_id)? {
        return Err(ManualSwitchError::Blocked {
            block_reason: "turn_running",
            message: "A turn is already active".to_string(),
        });
    }
    if db.has_pending_session_tool_approval(session_id)? {
        return Err(ManualSwitchError::Blocked {
            block_reason: "approval_pending",
            message: "Cannot switch account while a tool approval is pending".to_string(),
        });
    }
    if input.provider_update_in_progress {
        return Err(ManualSwitchError::Blocked {
            block_reason: "provider_update_in_progress",
            message: "Cannot switch account while a provider CLI update is in progress".to_string(),
        });
    }
    for (val, code, label) in [
        (&input.model, "invalid_model", "model"),
        (&input.effort, "invalid_effort", "effort"),
    ] {
        if val
            .as_ref()
            .is_some_and(|v| !matches!(v, Value::Null | Value::String(_)))
        {
            return Err(DbError::InvalidInput {
                code,
                message: format!("{label} must be a string or null"),
            }
            .into());
        }
    }

    let norm = norm_provider(current.provider.trim());
    let accounts = db.list_provider_accounts()?;
    let needs_login =
        find_eligible_subscription_account(&accounts, &norm, &target_account_id).is_some();
    let usable_without_login = input.accept_accounts_without_login
        && accounts.iter().any(|account| {
            account["id"].as_str() == Some(target_account_id.as_str())
                && account["authMode"].as_str() != Some("subscription_cli")
                && account["archivedAt"].is_null()
                && crate::account_selection::account_matches_enabled_provider(account, &norm)
        });
    if !needs_login && !usable_without_login {
        return Err(DbError::InvalidInput {
            code: "invalid_account_id",
            message: format!(
                "Account '{target_account_id}' is not an eligible active '{norm}' account"
            ),
        }
        .into());
    }

    if input.multi_account_available {
        if input.start_new_session == Some(false) {
            return Err(DbError::Conflict {
                code: "account_switch_new_session_required",
                message: "Manual account switch requires starting a new conversation".to_string(),
            }
            .into());
        }
        if needs_login && input.target_isolation_unsupported {
            return Err(DbError::Conflict {
                code: "account_multi_login_unsupported",
                message: "Multi-account login isolation is unsupported for this account"
                    .to_string(),
            }
            .into());
        }
        match input.target_verification_state.as_deref() {
            _ if !needs_login => {}
            Some("verified") => {}
            Some("needs_login") => {
                return Err(DbError::Conflict {
                    code: "account_login_required",
                    message: "Target account requires official CLI login before switching"
                        .to_string(),
                }
                .into());
            }
            Some("unsupported") => {
                return Err(DbError::Conflict {
                    code: "account_multi_login_unsupported",
                    message: "Multi-account login isolation is unsupported for this account"
                        .to_string(),
                }
                .into());
            }
            _ => {
                return Err(DbError::Conflict {
                    code: "account_identity_unverified",
                    message: "Target account identity must be verified before switching"
                        .to_string(),
                }
                .into());
            }
        }
    }

    let create_new_session = if input.multi_account_available {
        true
    } else {
        input.start_new_session == Some(true)
    };

    if create_new_session {
        let mut create_body = Map::from_iter([
            (
                "provider".to_string(),
                Value::String(current.provider.clone()),
            ),
            (
                "accountId".to_string(),
                Value::String(target_account_id.clone()),
            ),
            ("cwd".to_string(), Value::String(current.cwd.clone())),
        ]);
        if let Some(ref pid) = current.project_id {
            create_body.insert("projectId".to_string(), Value::String(pid.clone()));
        }
        if let Some(ref title) = current.title {
            create_body.insert("title".to_string(), Value::String(title.clone()));
        }
        match input.model {
            Some(Value::Null) => {}
            Some(Value::String(m)) => {
                create_body.insert("model".to_string(), Value::String(m));
            }
            _ => {}
        }
        match input.effort {
            Some(Value::Null) => {}
            Some(Value::String(e)) => {
                create_body.insert("effort".to_string(), Value::String(e));
            }
            _ => {}
        }
        let (new_session, _) =
            db.create_session(&Value::Object(create_body), input.initiator_kind)?;
        db.bump_session_account_version(session_id)?;
        Ok(ManualSwitchOutcome {
            session: new_session,
            switched_from_account_id: current.account_id,
            account_id: target_account_id,
            auto_switch_on_limit: false,
            preserved_source_session_id: Some(current.id),
        })
    } else {
        let mut patch = Map::from_iter([(
            "accountId".to_string(),
            Value::String(target_account_id.clone()),
        )]);
        if let Some(m) = input.model {
            patch.insert("model".to_string(), m);
        }
        if let Some(e) = input.effort {
            patch.insert("effort".to_string(), e);
        }
        let (session, _) = db.update_session(session_id, &Value::Object(patch))?;
        db.bump_session_account_version(session_id)?;
        Ok(ManualSwitchOutcome {
            session,
            switched_from_account_id: current.account_id,
            account_id: target_account_id,
            auto_switch_on_limit: false,
            preserved_source_session_id: None,
        })
    }
}

pub fn lookup_account_label(accounts: &[Value], account_id: Option<&str>) -> Option<String> {
    let target = non_empty(account_id)?;
    accounts.iter().find_map(|acc| {
        (acc.get("id").and_then(Value::as_str) == Some(target))
            .then(|| trimmed_str(acc, "label"))
            .flatten()
    })
}

fn active_limit_resets_at_filtered<F>(
    windows: &[RateLimitWindowRecord],
    provider: &str,
    account_id: Option<&str>,
    now_ms: i64,
    pred: F,
) -> Option<String>
where
    F: Fn(&RateLimitWindowRecord) -> bool,
{
    let norm = norm_provider(provider);
    let target = normalized_window_account_id(&norm, account_id);
    let (mut best, mut fallback) = (None, None);
    for w in windows {
        if norm_provider(&w.provider) == norm
            && w.account_id == target
            && pred(w)
            && is_window_unexpired_limited(w, now_ms)
        {
            merge_earliest_reset(
                non_empty(w.resets_at.as_deref()).map(str::to_string),
                &mut best,
                &mut fallback,
            );
        }
    }
    best.map(|(_, s)| s).or(fallback)
}

fn trimmed_str(obj: &Value, key: &str) -> Option<String> {
    non_empty(obj.get(key).and_then(Value::as_str)).map(ToString::to_string)
}

fn subscription_account_candidate(
    acc: &Value,
    norm_provider: &str,
) -> Option<BackupAccountCandidate> {
    if acc.get("enabled").and_then(Value::as_bool) != Some(true)
        || !acc.get("archivedAt").is_none_or(Value::is_null)
        || acc.get("authMode").and_then(Value::as_str) != Some("subscription_cli")
    {
        return None;
    }
    let kind = acc.get("providerKind").and_then(Value::as_str)?;
    if crate::account_failover::norm_provider(kind.trim()) != norm_provider {
        return None;
    }
    let id = trimmed_str(acc, "id")?;
    Some(BackupAccountCandidate {
        id,
        label: trimmed_str(acc, "label"),
    })
}

fn find_eligible_subscription_account(
    accounts: &[Value],
    norm_provider: &str,
    account_id: &str,
) -> Option<BackupAccountCandidate> {
    accounts.iter().find_map(|acc| {
        (acc.get("id").and_then(Value::as_str) == Some(account_id))
            .then(|| subscription_account_candidate(acc, norm_provider))
            .flatten()
    })
}

fn merge_earliest_reset(
    candidate: Option<String>,
    best_rfc3339: &mut Option<(i64, String)>,
    fallback_text: &mut Option<String>,
) {
    let Some(raw) = candidate else {
        return;
    };
    if let Ok(dt) = DateTime::parse_from_rfc3339(&raw) {
        let ts = dt.timestamp_millis();
        if best_rfc3339.as_ref().is_none_or(|(cur, _)| ts < *cur) {
            *best_rfc3339 = Some((ts, raw));
        }
    } else if fallback_text.is_none() {
        *fallback_text = Some(raw);
    }
}

#[cfg(test)]
mod tests {
    use af_desk_db::settings::ProviderAccountFailoverPolicy;

    use super::*;

    fn mk_window(
        provider: &str,
        account_id: &str,
        window_id: &str,
        status: &str,
        resets_at: Option<&str>,
        observed_at: &str,
        stale: bool,
    ) -> RateLimitWindowRecord {
        RateLimitWindowRecord {
            account_id: account_id.to_string(),
            account_label: None,
            provider: provider.to_string(),
            window_id: window_id.to_string(),
            label: window_id.to_string(),
            status: status.to_string(),
            used_percent: Some(100.0),
            used_percent_at: None,
            resets_at: resets_at.map(str::to_string),
            observed_at: observed_at.to_string(),
            stale,
            session_id: None,
        }
    }

    #[test]
    fn bot_failover_gate_enforces_opt_in_allowlist_class_b_and_cross_hop_history() {
        let settings_off = AccountFailoverSettingsData::default();
        let default_off = BotFailoverGateQuery {
            settings: &settings_off,
            from_provider: "claude",
            from_account_id: Some("acc-c1"),
            effective_from_account_id: Some("acc-c1"),
            candidate_provider: "claude",
            candidate_account_id: Some("acc-c2"),
            candidate_auth_mode: Some("subscription_cli"),
            attempted_account_ids: &[],
            attempted_subscription_providers: &[],
            class_b_disabled: false,
        };
        assert!(!is_bot_failover_candidate_allowed(&default_off));

        let cross_provider = BotFailoverGateQuery {
            candidate_provider: "codex",
            candidate_account_id: Some("acc-x1"),
            class_b_disabled: true,
            ..default_off
        };
        assert!(!is_bot_failover_candidate_allowed(&cross_provider));

        let attempted_providers = vec!["claude".to_string()];
        let cross_hop_bounce_off = BotFailoverGateQuery {
            from_provider: "codex",
            from_account_id: Some("acc-x1"),
            effective_from_account_id: Some("acc-x1"),
            candidate_provider: "claude",
            candidate_account_id: Some("acc-c2"),
            attempted_subscription_providers: &attempted_providers,
            ..default_off
        };
        assert!(!is_bot_failover_candidate_allowed(&cross_hop_bounce_off));

        let api_key_same_provider = BotFailoverGateQuery {
            candidate_auth_mode: Some("api_key"),
            ..default_off
        };
        assert!(!is_bot_failover_candidate_allowed(&api_key_same_provider));

        let settings_on = AccountFailoverSettingsData {
            claude: ProviderAccountFailoverPolicy {
                auto_switch_on_limit: true,
                backup_account_ids: vec!["acc-c3".to_string()],
                ..ProviderAccountFailoverPolicy::default()
            },
            ..AccountFailoverSettingsData::default()
        };
        let opted_in_unlisted = BotFailoverGateQuery {
            settings: &settings_on,
            ..default_off
        };
        assert!(!is_bot_failover_candidate_allowed(&opted_in_unlisted));

        let opted_in_listed = BotFailoverGateQuery {
            settings: &settings_on,
            candidate_account_id: Some("acc-c3"),
            ..default_off
        };
        assert!(!is_bot_failover_candidate_allowed(&opted_in_listed));

        let opted_in_class_b_off = BotFailoverGateQuery {
            class_b_disabled: true,
            ..opted_in_listed
        };
        assert!(!is_bot_failover_candidate_allowed(&opted_in_class_b_off));

        let implicit_same_account = BotFailoverGateQuery {
            from_account_id: None,
            effective_from_account_id: Some("acc-c3"),
            ..opted_in_listed
        };
        assert!(!is_bot_failover_candidate_allowed(&implicit_same_account));

        let already_attempted = vec!["acc-c3".to_string()];
        let re_attempted = BotFailoverGateQuery {
            attempted_account_ids: &already_attempted,
            ..opted_in_listed
        };
        assert!(!is_bot_failover_candidate_allowed(&re_attempted));

        let cross_hop_bounce_opted_in = BotFailoverGateQuery {
            settings: &settings_on,
            from_provider: "codex",
            from_account_id: Some("acc-x1"),
            effective_from_account_id: Some("acc-x1"),
            candidate_provider: "claude",
            candidate_account_id: Some("acc-c3"),
            attempted_subscription_providers: &attempted_providers,
            ..default_off
        };
        assert!(!is_bot_failover_candidate_allowed(
            &cross_hop_bounce_opted_in
        ));
    }

    #[test]
    fn window_unexpired_limited_handles_rfc3339_ttl_and_stale() {
        let now_ms = DateTime::parse_from_rfc3339("2026-12-06T12:00:00Z")
            .unwrap()
            .timestamp_millis();

        assert!(is_window_unexpired_limited(
            &mk_window(
                "claude",
                "acc-c1",
                "5h",
                "limited",
                Some("2026-12-06T12:30:00Z"),
                "2026-12-06T10:00:00Z",
                false,
            ),
            now_ms
        ));
        assert!(!is_window_unexpired_limited(
            &mk_window(
                "claude",
                "acc-c1",
                "account",
                "limited",
                Some("2026-12-06T11:59:59Z"),
                "2026-12-06T11:59:00Z",
                false,
            ),
            now_ms
        ));
        assert!(!is_window_unexpired_limited(
            &mk_window(
                "claude",
                "acc-c1",
                "5h",
                "limited",
                Some("2026-12-06T13:00:00Z"),
                "2026-12-06T11:55:00Z",
                true,
            ),
            now_ms
        ));
        assert!(!is_window_unexpired_limited(
            &mk_window(
                "claude",
                "acc-c1",
                "5h",
                "ok",
                Some("2026-12-06T13:00:00Z"),
                "2026-12-06T11:55:00Z",
                false,
            ),
            now_ms
        ));
        assert!(is_window_unexpired_limited(
            &mk_window(
                "claude",
                "acc-c1",
                "account",
                "limited",
                None,
                "2026-12-06T11:50:00Z",
                false,
            ),
            now_ms
        ));
        assert!(!is_window_unexpired_limited(
            &mk_window(
                "claude",
                "acc-c1",
                "account",
                "limited",
                None,
                "2026-12-06T11:44:59Z",
                false,
            ),
            now_ms
        ));
        assert!(!is_window_unexpired_limited(
            &mk_window(
                "claude",
                "acc-c1",
                "5h",
                "limited",
                None,
                "2026-12-06T11:59:00Z",
                false,
            ),
            now_ms
        ));
        for scoped_win in ["weekly-opus", "weekly-sonnet"] {
            assert!(is_window_unexpired_limited(
                &mk_window(
                    "claude",
                    "acc-c1",
                    scoped_win,
                    "limited",
                    None,
                    "2026-12-06T11:50:00Z",
                    false,
                ),
                now_ms
            ));
            assert!(is_window_unexpired_limited(
                &mk_window(
                    "claude",
                    "acc-c1",
                    scoped_win,
                    "limited",
                    Some("next Monday"),
                    "2026-12-06T11:50:00Z",
                    false,
                ),
                now_ms
            ));
            assert!(!is_window_unexpired_limited(
                &mk_window(
                    "claude",
                    "acc-c1",
                    scoped_win,
                    "limited",
                    None,
                    "2026-12-06T11:44:59Z",
                    false,
                ),
                now_ms
            ));
        }

        let windows = vec![
            mk_window(
                "claude",
                "acc-c1",
                "weekly",
                "limited",
                Some("2026-12-07T00:00:00Z"),
                "2026-12-06T11:55:00Z",
                false,
            ),
            mk_window(
                "claude",
                "acc-c1",
                "5h",
                "limited",
                Some("2026-12-06T13:00:00Z"),
                "2026-12-06T11:55:00Z",
                false,
            ),
        ];
        assert_eq!(
            account_rate_limit_resets_at(&windows, "claude", Some("acc-c1"), now_ms).as_deref(),
            Some("2026-12-06T13:00:00Z")
        );
    }

    #[test]
    fn earliest_rfc3339_compares_timestamps_and_falls_back_gracefully() {
        assert_eq!(
            earliest_rfc3339(Some("2026-12-06T14:00:00Z"), Some("2026-12-06T13:00:00Z")).as_deref(),
            Some("2026-12-06T13:00:00Z")
        );
        assert_eq!(
            earliest_rfc3339(
                Some("2026-12-06T21:00:00+09:00"),
                Some("2026-12-06T13:00:00Z")
            )
            .as_deref(),
            Some("2026-12-06T21:00:00+09:00")
        );
        assert_eq!(
            earliest_rfc3339(Some("invalid-ts"), Some("2026-12-06T13:00:00Z")).as_deref(),
            Some("2026-12-06T13:00:00Z")
        );
        assert_eq!(
            earliest_rfc3339(Some("3am"), Some("4am")).as_deref(),
            Some("3am")
        );
        assert_eq!(earliest_rfc3339(Some("  "), None), None);
    }

    #[test]
    fn build_failover_event_payload_formats_same_provider_cross_provider_and_exhausted_copy() {
        let from_claude = FailoverEndpointMeta {
            provider: "claude".to_string(),
            account_id: Some("acc-c1".to_string()),
            account_label: Some("claude-1".to_string()),
            model: Some("claude-sonnet-5-5".to_string()),
        };
        let to_claude = FailoverEndpointMeta {
            provider: "claude".to_string(),
            account_id: Some("acc-c2".to_string()),
            account_label: Some("claude-2".to_string()),
            model: Some("claude-sonnet-5-5".to_string()),
        };
        let to_codex = FailoverEndpointMeta {
            provider: "codex".to_string(),
            account_id: Some("acc-x1".to_string()),
            account_label: Some("codex-1".to_string()),
            model: Some("gpt-6.2".to_string()),
        };

        let same_payload = build_failover_event_payload(&FailoverEventInput {
            scope: "bot",
            reason: "usage_limit_reached",
            from: &from_claude,
            to: Some(&to_claude),
            resets_at: Some("2099-01-01T00:00:00Z"),
            target_id: "bot-1",
            project_id: None,
        });
        assert_eq!(same_payload["title"], FAILOVER_TOAST_TITLE);
        let same_body = same_payload["body"].as_str().unwrap();
        assert!(same_body.contains(
            "claude의 claude-1 계정이 사용 한도에 도달해 claude-2 계정으로 이어서 실행합니다."
        ));
        assert!(same_body.contains("2099-01-01T00:00:00Z"));
        assert!(!same_body.contains("claude의 claude-2"));

        let cross_payload = build_failover_event_payload(&FailoverEventInput {
            scope: "bot",
            reason: "usage_limit_reached",
            from: &from_claude,
            to: Some(&to_codex),
            resets_at: None,
            target_id: "bot-1",
            project_id: Some("proj-1"),
        });
        let cross_body = cross_payload["body"].as_str().unwrap();
        assert!(cross_body.contains("claude의 claude-1 계정이 사용 한도에 도달해 codex의 codex-1 계정으로 이어서 실행합니다."));
        assert_eq!(cross_payload["projectId"], "proj-1");

        let exhausted_payload = build_failover_event_payload(&FailoverEventInput {
            scope: "bot",
            reason: "all_exhausted",
            from: &from_claude,
            to: None,
            resets_at: Some("2099-01-01T00:00:00Z"),
            target_id: "bot-exhaust",
            project_id: None,
        });
        assert!(exhausted_payload["to"].is_null());
        assert_eq!(
            exhausted_payload["title"],
            "claude 백업 계정이 모두 사용 한도에 도달했습니다"
        );
        assert!(
            exhausted_payload["body"]
                .as_str()
                .unwrap()
                .contains("2099-01-01T00:00:00Z")
        );
    }

    #[test]
    fn select_next_and_recommend_manual_backup_respect_opt_in_limits_and_class_b() {
        let accounts = vec![
            json!({"id":"acc-c1","providerKind":"claude","label":"c1","enabled":true,"authMode":"subscription_cli"}),
            json!({"id":"acc-c2","providerKind":"claude","label":"c2","enabled":true,"authMode":"subscription_cli"}),
            json!({"id":"acc-c3","providerKind":"claude","label":"c3","enabled":true,"authMode":"subscription_cli"}),
            json!({"id":"acc-key","providerKind":"claude","label":"ckey","enabled":true,"authMode":"api_key"}),
        ];
        let now_ms = DateTime::parse_from_rfc3339("2026-12-06T12:00:00Z")
            .unwrap()
            .timestamp_millis();
        let windows = vec![mk_window(
            "claude",
            "acc-c2",
            "5h",
            "limited",
            Some("2026-12-06T13:00:00Z"),
            "2026-12-06T11:55:00Z",
            false,
        )];

        let off_settings = AccountFailoverSettingsData::default();
        let off_req = BackupSelectionRequest {
            provider: "claude",
            settings: &off_settings,
            accounts: &accounts,
            windows: &windows,
            current_account_id: Some("acc-c1"),
            attempted_account_ids: &[],
            now_ms,
            class_b_disabled: false,
        };
        assert_eq!(
            select_next_backup_account(&off_req),
            BackupSelectionOutcome::OptInDisabled
        );
        assert_eq!(recommend_manual_backup_account(&off_req), None);

        let on_settings = AccountFailoverSettingsData {
            claude: ProviderAccountFailoverPolicy {
                auto_switch_on_limit: true,
                backup_account_ids: vec!["acc-c2".to_string(), "acc-c3".to_string()],
                ..ProviderAccountFailoverPolicy::default()
            },
            ..AccountFailoverSettingsData::default()
        };
        let on_req = BackupSelectionRequest {
            settings: &on_settings,
            ..off_req
        };
        assert_eq!(
            select_next_backup_account(&on_req),
            BackupSelectionOutcome::OptInDisabled
        );

        let exhausted_req = BackupSelectionRequest {
            attempted_account_ids: &["acc-c1".to_string(), "acc-c3".to_string()],
            ..on_req
        };
        assert_eq!(
            select_next_backup_account(&exhausted_req),
            BackupSelectionOutcome::OptInDisabled
        );

        let class_b_off_req = BackupSelectionRequest {
            class_b_disabled: true,
            ..on_req
        };
        assert_eq!(
            select_next_backup_account(&class_b_off_req),
            BackupSelectionOutcome::OptInDisabled
        );
        assert_eq!(recommend_manual_backup_account(&class_b_off_req), None);
    }

    #[test]
    fn replay_manual_allowlist_and_untargeted_gate() {
        let dir = std::env::temp_dir().join(format!("af-fo-replay-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let db = DeskDb::open_in_memory(Some(&af_desk_db::test_support::migrations_dir())).unwrap();
        for (id, label, auth) in [
            ("acc-c1", "c1", "subscription_cli"),
            ("acc-c2", "c2", "subscription_cli"),
            ("acc-c3", "c3", "subscription_cli"),
            ("acc-key", "ckey", "api_key"),
        ] {
            db.create_provider_account(&json!({
                "id": id,
                "providerKind": "claude",
                "label": label,
                "enabled": true,
                "authMode": auth,
                "profileIsolation": if auth == "api_key" { "host_default" } else { "isolated_dir" },
                "profileDir": if auth == "api_key" { Value::Null } else { json!(format!("profiles/{id}")) },
                "vaultSecretRef": if auth == "api_key" { json!("vault:claude_api_key") } else { Value::Null }
            }))
            .unwrap();
        }
        let (session, _) = db
            .create_session(
                &json!({
                    "provider": "claude",
                    "accountId": "acc-c1",
                    "cwd": "/tmp/ws"
                }),
                af_desk_db::UsageInitiatorKind::Unknown,
            )
            .unwrap();

        let accounts = db.list_provider_accounts().unwrap();
        let now_ms = DateTime::parse_from_rfc3339("2026-12-06T12:00:00Z")
            .unwrap()
            .timestamp_millis();
        let windows = vec![
            mk_window(
                "claude",
                "acc-c1",
                "5h",
                "limited",
                Some("2026-12-06T12:15:00Z"),
                "2026-12-06T11:55:00Z",
                false,
            ),
            mk_window(
                "claude",
                "acc-c2",
                "5h",
                "limited",
                Some("2026-12-06T13:00:00Z"),
                "2026-12-06T11:55:00Z",
                false,
            ),
        ];
        let listed_off = AccountFailoverSettingsData {
            claude: ProviderAccountFailoverPolicy {
                auto_switch_on_limit: false,
                backup_account_ids: vec!["acc-c2".to_string()],
                ..ProviderAccountFailoverPolicy::default()
            },
            ..AccountFailoverSettingsData::default()
        };
        let rec = recommend_manual_backup_account(&BackupSelectionRequest {
            provider: "claude",
            settings: &listed_off,
            accounts: &accounts,
            windows: &windows,
            current_account_id: Some("acc-c1"),
            attempted_account_ids: &[],
            now_ms,
            class_b_disabled: false,
        });
        assert_eq!(rec, None);

        let listed_on = AccountFailoverSettingsData {
            claude: ProviderAccountFailoverPolicy {
                auto_switch_on_limit: true,
                backup_account_ids: vec!["acc-c2".to_string()],
                ..ProviderAccountFailoverPolicy::default()
            },
            ..AccountFailoverSettingsData::default()
        };
        assert_eq!(
            select_next_backup_account(&BackupSelectionRequest {
                provider: "claude",
                settings: &listed_on,
                accounts: &accounts,
                windows: &windows,
                current_account_id: Some("acc-c2"),
                attempted_account_ids: &["acc-c1".to_string()],
                now_ms,
                class_b_disabled: false,
            }),
            BackupSelectionOutcome::OptInDisabled
        );

        let base_manual = ManualSwitchInput {
            account_id: Some("acc-c2".to_string()),
            auto_switch_on_limit: None,
            backup_account_ids: None,
            model: None,
            effort: None,
            retry_prompt_present: false,
            expected_version: None,
            start_new_session: None,
            multi_account_available: false,
            provider_update_in_progress: false,
            target_verification_state: Some("verified".to_string()),
            target_isolation_unsupported: false,
            accept_accounts_without_login: false,
            initiator_kind: af_desk_db::UsageInitiatorKind::Owner,
        };
        assert!(matches!(
            apply_manual_session_switch_on_db(
                &db,
                &dir,
                &session.id,
                ManualSwitchInput {
                    account_id: None,
                    ..base_manual
                },
            ),
            Err(ManualSwitchError::Db(DbError::Conflict {
                code: "account_auto_switch_forbidden",
                ..
            }))
        ));
        assert!(matches!(
            apply_manual_session_switch_on_db(
                &db,
                &dir,
                &session.id,
                ManualSwitchInput {
                    account_id: Some("acc-c2".to_string()),
                    auto_switch_on_limit: Some(true),
                    backup_account_ids: None,
                    model: None,
                    effort: None,
                    retry_prompt_present: false,
                    expected_version: None,
                    start_new_session: None,
                    multi_account_available: false,
                    provider_update_in_progress: false,
                    target_verification_state: Some("verified".to_string()),
                    target_isolation_unsupported: false,
                    accept_accounts_without_login: false,
                    initiator_kind: af_desk_db::UsageInitiatorKind::Owner,
                },
            ),
            Err(ManualSwitchError::Db(DbError::Conflict {
                code: "account_auto_switch_forbidden",
                ..
            }))
        ));
        assert!(matches!(
            apply_manual_session_switch_on_db(
                &db,
                &dir,
                &session.id,
                ManualSwitchInput {
                    account_id: Some("acc-c2".to_string()),
                    auto_switch_on_limit: None,
                    backup_account_ids: Some(json!(["acc-c2"])),
                    model: None,
                    effort: None,
                    retry_prompt_present: false,
                    expected_version: None,
                    start_new_session: None,
                    multi_account_available: false,
                    provider_update_in_progress: false,
                    target_verification_state: Some("verified".to_string()),
                    target_isolation_unsupported: false,
                    accept_accounts_without_login: false,
                    initiator_kind: af_desk_db::UsageInitiatorKind::Owner,
                },
            ),
            Err(ManualSwitchError::Db(DbError::Conflict {
                code: "account_auto_switch_forbidden",
                ..
            }))
        ));
        assert!(matches!(
            apply_manual_session_switch_on_db(
                &db,
                &dir,
                &session.id,
                ManualSwitchInput {
                    account_id: Some("acc-c2".to_string()),
                    auto_switch_on_limit: None,
                    backup_account_ids: None,
                    model: None,
                    effort: None,
                    retry_prompt_present: true,
                    expected_version: None,
                    start_new_session: None,
                    multi_account_available: false,
                    provider_update_in_progress: false,
                    target_verification_state: Some("verified".to_string()),
                    target_isolation_unsupported: false,
                    accept_accounts_without_login: false,
                    initiator_kind: af_desk_db::UsageInitiatorKind::Owner,
                },
            ),
            Err(ManualSwitchError::Db(DbError::Conflict {
                code: "account_switch_retry_transfer_forbidden",
                ..
            }))
        ));
        let ok_explicit = apply_manual_session_switch_on_db(
            &db,
            &dir,
            &session.id,
            ManualSwitchInput {
                account_id: Some("acc-c2".to_string()),
                auto_switch_on_limit: Some(false),
                backup_account_ids: Some(json!([])),
                model: None,
                effort: None,
                retry_prompt_present: false,
                expected_version: None,
                start_new_session: None,
                multi_account_available: false,
                provider_update_in_progress: false,
                target_verification_state: Some("verified".to_string()),
                target_isolation_unsupported: false,
                accept_accounts_without_login: false,
                initiator_kind: af_desk_db::UsageInitiatorKind::Owner,
            },
        )
        .expect("explicit manual switch");
        assert_eq!(ok_explicit.account_id, "acc-c2");
        assert!(!ok_explicit.auto_switch_on_limit);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn classify_usage_limit_scope_is_fail_closed_for_unverified_and_account_wide_signals() {
        assert_eq!(
            classify_usage_limit_scope(
                "claude",
                Some("claude-opus-4-6"),
                None,
                &[("weekly-opus", "limited")],
            ),
            RateLimitScope::PerModel {
                window_id: "weekly-opus".to_string(),
            }
        );
        assert_eq!(
            classify_usage_limit_scope(
                "claude",
                Some("claude-sonnet-4-5"),
                None,
                &[("weekly-sonnet", "rejected")],
            ),
            RateLimitScope::PerModel {
                window_id: "weekly-sonnet".to_string(),
            }
        );
        assert_eq!(
            classify_usage_limit_scope(
                "claude",
                Some("claude-opus-4-6"),
                None,
                &[("weekly-opus", "limited"), ("5h", "limited")],
            ),
            RateLimitScope::AccountWide
        );
        assert_eq!(
            classify_usage_limit_scope(
                "claude",
                Some("claude-opus-4-6"),
                None,
                &[("weekly", "limited")],
            ),
            RateLimitScope::AccountWide
        );
        assert_eq!(
            classify_usage_limit_scope(
                "claude",
                Some("claude-haiku-4-5"),
                None,
                &[("weekly-opus", "limited")],
            ),
            RateLimitScope::AccountWide
        );
        assert_eq!(
            classify_usage_limit_scope(
                "codex",
                Some("gpt-5.4"),
                None,
                &[("weekly-opus", "limited")],
            ),
            RateLimitScope::AccountWide
        );
        assert_eq!(
            classify_usage_limit_scope(
                "agy",
                Some("claude-opus-5-5-high"),
                None,
                &[("3p-weekly", "limited")],
            ),
            RateLimitScope::AccountWide
        );
    }

    #[test]
    fn select_next_fallback_model_enforces_opt_in_scope_allowlist_side_effects_and_cooldowns() {
        let now_ms = DateTime::parse_from_rfc3339("2026-12-06T12:00:00Z")
            .unwrap()
            .timestamp_millis();
        let per_model = RateLimitScope::PerModel {
            window_id: "weekly-opus".to_string(),
        };
        let off_settings = AccountFailoverSettingsData::default();
        assert_eq!(
            select_next_fallback_model(&ModelDowngradeRequest {
                provider: "claude",
                settings: &off_settings,
                windows: &[],
                account_id: Some("acc-c1"),
                model_requested: Some("claude-opus-4-6"),
                attempted_models: &[],
                scope: &per_model,
                zero_side_effects: true,
                now_ms,
                class_b_disabled: false,
            }),
            ModelDowngradeOutcome::OptInDisabled
        );

        let on_settings = AccountFailoverSettingsData {
            claude: ProviderAccountFailoverPolicy {
                auto_switch_on_limit: false,
                backup_account_ids: Vec::new(),
                auto_downgrade_model_on_limit: true,
                fallback_models: vec![
                    "claude-opus-4-5".to_string(),
                    "claude-sonnet-4-5".to_string(),
                    "claude-haiku-4-5".to_string(),
                ],
            },
            ..AccountFailoverSettingsData::default()
        };
        let base = ModelDowngradeRequest {
            provider: "claude",
            settings: &on_settings,
            windows: &[],
            account_id: Some("acc-c1"),
            model_requested: Some("claude-opus-4-6"),
            attempted_models: &[],
            scope: &per_model,
            zero_side_effects: true,
            now_ms,
            class_b_disabled: false,
        };
        assert_eq!(
            select_next_fallback_model(&base),
            ModelDowngradeOutcome::OptInDisabled
        );
        assert_eq!(
            select_next_fallback_model(&ModelDowngradeRequest {
                class_b_disabled: true,
                ..base
            }),
            ModelDowngradeOutcome::OptInDisabled
        );
        assert_eq!(
            select_next_fallback_model(&ModelDowngradeRequest {
                scope: &RateLimitScope::AccountWide,
                ..base
            }),
            ModelDowngradeOutcome::OptInDisabled
        );
        assert_eq!(
            select_next_fallback_model(&ModelDowngradeRequest {
                zero_side_effects: false,
                ..base
            }),
            ModelDowngradeOutcome::OptInDisabled
        );

        let windows = vec![
            mk_window(
                "claude",
                "acc-c1",
                "weekly-opus",
                "limited",
                Some("2026-12-07T00:00:00Z"),
                "2026-12-06T11:55:00Z",
                false,
            ),
            mk_window(
                "claude",
                "acc-c1",
                "weekly-sonnet",
                "limited",
                Some("2026-12-06T15:00:00Z"),
                "2026-12-06T11:55:00Z",
                false,
            ),
        ];
        assert_eq!(
            select_next_fallback_model(&ModelDowngradeRequest {
                windows: &windows,
                ..base
            }),
            ModelDowngradeOutcome::OptInDisabled
        );

        let attempted = vec![
            "claude-opus-4-6".to_string(),
            "claude-haiku-4-5".to_string(),
        ];
        assert_eq!(
            select_next_fallback_model(&ModelDowngradeRequest {
                windows: &windows,
                attempted_models: &attempted,
                ..base
            }),
            ModelDowngradeOutcome::OptInDisabled
        );
    }

    #[test]
    fn per_model_limit_plan_never_pollutes_account_wide_cooldown_and_telemetry_never_forges_observed()
     {
        let dir = std::env::temp_dir().join(format!("af-g4-scope-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let db = DeskDb::open_in_memory(Some(&af_desk_db::test_support::migrations_dir())).unwrap();
        db.create_provider_account(&json!({
            "id": "acc-c1",
            "providerKind": "claude",
            "label": "c1",
            "enabled": true,
            "authMode": "subscription_cli",
            "profileIsolation": "isolated_dir",
            "profileDir": "profiles/acc-c1"
        }))
        .unwrap();

        let _ = plan_session_failover_on_db_with_scope(
            &db,
            &SessionFailoverPlanInput {
                data_dir: &dir,
                provider: "claude",
                failed_account_id: Some("acc-c1"),
                failed_account_auth_generation: Some(1),
                resets_at: Some("2099-01-01T00:00:00Z"),
                session_id: "sess-1",
                attempted: &["acc-c1".to_string()],
                scope: &RateLimitScope::PerModel {
                    window_id: "weekly-opus".to_string(),
                },
            },
        );
        let windows = db.usage_limits().unwrap().windows;
        assert!(
            windows
                .iter()
                .any(|w| w.window_id == "weekly-opus" && w.status == "limited")
        );
        assert!(!windows.iter().any(|w| w.window_id == "account"));
        let now_ms = DateTime::parse_from_rfc3339("2026-12-06T12:00:00Z")
            .unwrap()
            .timestamp_millis();
        assert!(!is_account_wide_rate_limited(
            &windows,
            "claude",
            Some("acc-c1"),
            now_ms
        ));
        assert!(is_model_rate_limited(
            &windows,
            "claude",
            Some("acc-c1"),
            "claude-opus-4-6",
            now_ms
        ));
        assert!(!is_model_rate_limited(
            &windows,
            "claude",
            Some("acc-c1"),
            "claude-sonnet-4-5",
            now_ms
        ));

        let telemetry_unobserved = build_model_telemetry_payload(&TurnModelTelemetryInput {
            session_id: "sess-1",
            turn_id: "turn-1",
            thread_id: "th-1",
            project_id: None,
            provider: "agy",
            account_id: Some("acc-a1"),
            status: "completed",
            error_code: None,
            model_requested: Some("claude-opus-5-5-high"),
            model_executed: Some("claude-opus-5-5-high"),
            model_observed: None,
            downgraded: false,
            limit_scope: None,
            attempted_models: &["claude-opus-5-5-high".to_string()],
            invocation_id: None,
            parent_invocation_id: None,
            latency: None,
        });
        assert_eq!(
            telemetry_unobserved["modelRequested"],
            "claude-opus-5-5-high"
        );
        assert!(telemetry_unobserved["modelObserved"].is_null());
        assert!(telemetry_unobserved.get("invocationId").is_none());
        assert!(telemetry_unobserved.get("parentInvocationId").is_none());
        assert!(telemetry_unobserved.get("latency").is_none());

        let latency = TurnLatencyBreakdown {
            queue_wait_ms: Some(12),
            workspace_wait_ms: None,
            prompt_assembly_ms: Some(34),
            spawn_ms: Some(56),
            first_output_ms: Some(78),
            execution_ms: Some(190),
            total_ms: 292,
        };
        let telemetry_with_latency = build_model_telemetry_payload(&TurnModelTelemetryInput {
            session_id: "sess-1",
            turn_id: "turn-2",
            thread_id: "th-1",
            project_id: Some("proj-1"),
            provider: "claude",
            account_id: Some("acc-c1"),
            status: "completed",
            error_code: None,
            model_requested: Some("claude-opus-4-6"),
            model_executed: Some("claude-opus-4-6"),
            model_observed: Some("claude-opus-4-6"),
            downgraded: false,
            limit_scope: None,
            attempted_models: &["claude-opus-4-6".to_string()],
            invocation_id: Some("inv-child"),
            parent_invocation_id: Some("inv-parent"),
            latency: Some(&latency),
        });
        assert_eq!(telemetry_with_latency["invocationId"], "inv-child");
        assert_eq!(telemetry_with_latency["parentInvocationId"], "inv-parent");
        assert_eq!(
            telemetry_with_latency["latency"],
            json!({
                "queueWaitMs": 12,
                "promptAssemblyMs": 34,
                "spawnMs": 56,
                "firstOutputMs": 78,
                "executionMs": 190,
                "totalMs": 292,
            })
        );

        let downgrade_payload = build_model_downgrade_event_payload(&ModelDowngradeEventInput {
            provider: "claude",
            account_id: Some("acc-c1"),
            account_label: Some("c1"),
            model_requested: Some("claude-opus-4-6"),
            model_executed: "claude-sonnet-4-5",
            model_observed: Some("claude-sonnet-4-5-2026"),
            attempted_models: &[
                "claude-opus-4-6".to_string(),
                "claude-sonnet-4-5".to_string(),
            ],
            resets_at: Some("2099-01-01T00:00:00Z"),
            target_id: "sess-1",
            project_id: None,
        });
        assert_eq!(downgrade_payload["reason"], "model_usage_limit_reached");
        assert_eq!(downgrade_payload["from"]["model"], "claude-opus-4-6");
        assert_eq!(downgrade_payload["to"]["model"], "claude-sonnet-4-5");
        assert_eq!(downgrade_payload["modelRequested"], "claude-opus-4-6");
        assert_eq!(downgrade_payload["modelObserved"], "claude-sonnet-4-5-2026");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn scoped_rate_limit_rejects_stale_or_missing_generation_and_preserves_host_alias_gen_zero() {
        let db = DeskDb::open_in_memory(Some(&af_desk_db::test_support::migrations_dir())).unwrap();
        db.create_provider_account(&json!({
            "id": "acc-gen-1",
            "providerKind": "codex",
            "label": "gen-1",
            "enabled": true,
            "authMode": "subscription_cli",
            "profileIsolation": "isolated_dir",
            "profileDir": "profiles/acc-gen-1"
        }))
        .unwrap();
        let next_gen = db
            .bump_provider_account_auth_generation("acc-gen-1")
            .expect("bump gen");
        assert_eq!(next_gen, 2);

        set_account_rate_limit(
            &db,
            "codex",
            Some("acc-gen-1"),
            Some(1),
            Some("2099-01-01T00:00:00Z"),
            true,
            Some("sess-stale"),
        );
        set_account_rate_limit(
            &db,
            "codex",
            Some("acc-gen-1"),
            None,
            Some("2099-01-01T00:00:00Z"),
            true,
            Some("sess-none"),
        );
        assert!(db.usage_limits().unwrap().windows.is_empty());

        set_account_rate_limit(
            &db,
            "codex",
            Some("acc-gen-1"),
            Some(next_gen),
            Some("2099-01-01T00:00:00Z"),
            true,
            Some("sess-cur"),
        );
        set_account_rate_limit(
            &db,
            "codex",
            None,
            Some(0),
            Some("2099-01-01T00:00:00Z"),
            true,
            Some("sess-host"),
        );
        let windows = db.usage_limits().unwrap().windows;
        assert_eq!(windows.len(), 2);
        assert!(
            windows
                .iter()
                .any(|w| w.account_id == "acc-gen-1" && w.status == "limited")
        );
        assert!(
            windows
                .iter()
                .any(|w| w.account_id == "default:codex" && w.status == "limited")
        );
    }

    #[test]
    fn a_model_limit_blocks_only_that_model_on_every_provider_and_a_new_one() {
        let per_model = |window_id: &str| RateLimitScope::PerModel {
            window_id: window_id.to_string(),
        };
        let classify = |provider: &str, model: &str, limited: &[&str]| {
            let windows: Vec<(&str, &str)> = limited.iter().map(|id| (*id, "limited")).collect();
            classify_usage_limit_scope(provider, Some(model), None, &windows)
        };
        let ids = af_protocol::providers::ProviderId::ALL
            .iter()
            .map(|p| p.id());
        for provider in ids.chain(["newcli"]) {
            let blocks_only_the_account = af_protocol::providers::ProviderId::resolve(provider)
                .is_some_and(|known| {
                    known.registration().limit_scope == af_protocol::providers::LimitScope::Account
                });
            assert_eq!(
                classify(provider, "alpha-large", &["model:alpha-large"]),
                if blocks_only_the_account {
                    RateLimitScope::AccountWide
                } else {
                    per_model("model:alpha-large")
                },
                "{provider}"
            );
            assert_eq!(
                classify(provider, "alpha-large", &["model:alpha"]),
                RateLimitScope::AccountWide,
                "{provider}"
            );
            assert_eq!(
                classify(provider, "alpha-large", &["model:alpha-large", "weekly"]),
                RateLimitScope::AccountWide,
                "{provider}"
            );
            if provider != "claude" {
                assert!(
                    is_account_wide_window_id(provider, "seven_day_haiku"),
                    "{provider}"
                );
                assert_eq!(
                    classify(provider, "alpha-large", &["model:alpha-large", "5h-opus"]),
                    RateLimitScope::AccountWide,
                    "{provider}"
                );
            }
        }
        for provider in af_protocol::providers::ProviderId::ALL {
            let registration = provider.registration();
            let af_protocol::providers::LimitScope::AccountAndModel(windows) =
                registration.limit_scope
            else {
                continue;
            };
            for window in windows {
                for id in window.window_ids {
                    assert!(!is_account_wide_window_id(registration.id, id), "{id}");
                    assert_eq!(
                        classify(registration.id, window.model_scope, &[id]),
                        per_model(id),
                        "{id}"
                    );
                }
            }
        }
        assert_eq!(
            classify("claude", "claude-haiku-5-5", &["seven_day_haiku"]),
            per_model("seven_day_haiku")
        );
        assert_eq!(
            classify("claude", "claude-opus-5-5", &["seven_day_haiku"]),
            RateLimitScope::AccountWide
        );
        assert!(is_account_wide_window_id("claude", "seven_day_oauth_apps"));
    }
}
