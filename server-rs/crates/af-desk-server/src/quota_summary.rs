use std::cmp::Ordering;
use std::collections::HashMap;
use std::path::Path;

use af_desk_db::{DeskDb, RateLimitWindowRecord};
use af_protocol::{
    LimitingWindowSummary, QuotaOrigin, QuotaScope, RateLimitObservationSource,
    normalize_provider_key,
};
use chrono::{DateTime, Utc};
use serde::Serialize;

use crate::account_auth_runtime::{UsageCacheKey, UsagePolicySnapshot, UsageQueryCache};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WindowScopeMeta {
    pub auth_generation: i64,
    pub observation_source: RateLimitObservationSource,
    pub observed_at: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct DetailedQuotaSummary {
    pub limiting: LimitingWindowSummary,
    pub status: &'static str,
    pub state: &'static str,
    pub validity: &'static str,
    pub observed_at: Option<String>,
    pub unavailable_reason: Option<&'static str>,
    pub has_active_window: bool,
    pub has_unmeasured_active_limit: bool,
    pub primary_data_source: Option<&'static str>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EnrichedRateLimitWindow {
    #[serde(flatten)]
    pub window: RateLimitWindowRecord,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub host_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub auth_generation: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub observation_source: Option<RateLimitObservationSource>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model_scope: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub quota_origin: Option<QuotaOrigin>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub quota_scope: Option<QuotaScope>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub shared_pool_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub remaining_is_zero: Option<bool>,
}

#[derive(Debug, Clone)]
pub struct WindowAccountQuotaMeta {
    pub scope: QuotaScope,
    pub shared_pool_id: Option<String>,
    pub shared_pool: bool,
}

pub(crate) fn parse_observation_source(raw: &str) -> Option<RateLimitObservationSource> {
    match raw {
        "official_cli" => Some(RateLimitObservationSource::OfficialCli),
        "rate_limit_header" => Some(RateLimitObservationSource::RateLimitHeader),
        "synthetic" => Some(RateLimitObservationSource::Synthetic),
        "legacy_unverified" => Some(RateLimitObservationSource::LegacyUnverified),
        _ => None,
    }
}

pub(crate) fn parse_rfc3339_utc(raw: &str) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(raw)
        .ok()
        .map(|dt| dt.with_timezone(&Utc))
}

pub fn earliest_reset_iso<'a>(resets: impl IntoIterator<Item = &'a str>) -> Option<String> {
    let mut best: Option<(DateTime<Utc>, &str)> = None;
    for raw in resets {
        let Some(dt) = parse_rfc3339_utc(raw) else {
            continue;
        };
        let replace = match best {
            None => true,
            Some((best_dt, best_raw)) => dt.cmp(&best_dt).then_with(|| raw.cmp(best_raw)).is_lt(),
        };
        if replace {
            best = Some((dt, raw));
        }
    }
    best.map(|(_, raw)| raw.to_owned())
}

pub type WindowMetaAndGenerations = (
    HashMap<(String, String, String), WindowScopeMeta>,
    HashMap<String, (String, i64)>,
);

pub fn load_active_window_meta_and_generations(
    db: &DeskDb,
) -> Result<WindowMetaAndGenerations, af_desk_db::DbError> {
    let mut meta = HashMap::new();
    let mut generations = HashMap::new();
    db.with_conn(|conn| {
        let mut account_scopes: HashMap<String, (String, i64, bool)> = HashMap::new();
        let mut acc_stmt = conn.prepare(
            "SELECT id, provider_kind, auth_generation, archived_at IS NOT NULL FROM provider_accounts",
        )?;
        let acc_rows = acc_stmt.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, i64>(2)?,
                r.get::<_, bool>(3)?,
            ))
        })?;
        for row in acc_rows {
            let (id, provider_kind, auth_gen, archived) = row?;
            let norm_provider = normalize_provider_key(&provider_kind);
            let effective_gen = auth_gen.max(1);
            if !archived {
                generations.insert(id.clone(), (norm_provider.clone(), effective_gen));
            }
            account_scopes.insert(id, (norm_provider, effective_gen, archived));
        }

        let mut stmt = conn.prepare(
            "SELECT provider, account_id, window_id, auth_generation, observation_source, observed_at FROM rate_limit_windows",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, i64>(3)?,
                r.get::<_, String>(4)?,
                r.get::<_, String>(5)?,
            ))
        })?;
        for row in rows {
            let (provider, account_id, window_id, auth_generation, raw_source, observed_at) = row?;
            let Some(observation_source) = parse_observation_source(&raw_source) else {
                continue;
            };
            let norm_provider = normalize_provider_key(&provider);
            let active = match account_scopes.get(&account_id) {
                Some((acc_provider, acc_gen, archived)) => {
                    !*archived && *acc_provider == norm_provider && *acc_gen == auth_generation
                }
                None => {
                    auth_generation == 0
                        && (account_id == format!("default:{norm_provider}")
                            || account_id == format!("host:{norm_provider}"))
                }
            };
            if !active {
                continue;
            }
            meta.insert(
                (norm_provider, account_id, window_id),
                WindowScopeMeta {
                    auth_generation,
                    observation_source,
                    observed_at,
                },
            );
        }
        Ok(())
    })?;
    Ok((meta, generations))
}

pub fn window_is_current(
    w: &RateLimitWindowRecord,
    scope: &WindowScopeMeta,
    now: DateTime<Utc>,
) -> bool {
    if scope.observed_at != w.observed_at
        || scope.observation_source == RateLimitObservationSource::LegacyUnverified
    {
        return false;
    }
    if crate::providers::SupportedProvider::from_id(&w.provider)
        .is_ok_and(crate::providers::SupportedProvider::manual_account_quota)
    {
        let cutoff = now - chrono::Duration::minutes(5);
        if w.stale || w.status == "stale" {
            return parse_rfc3339_utc(&w.observed_at).is_some_and(|dt| dt > cutoff);
        }
        return w
            .resets_at
            .as_deref()
            .is_none_or(|raw| parse_rfc3339_utc(raw).is_some_and(|dt| dt > cutoff));
    }
    true
}

pub fn quota_identity_matches(
    snapshot: Option<&crate::provider_secrets_store::AccountProbeSnapshot>,
    generation: i64,
    isolated: bool,
    now: DateTime<Utc>,
) -> bool {
    if isolated {
        return crate::provider_headroom::verify_account_identity(snapshot, generation, now)
            .is_ok();
    }
    snapshot.is_some_and(|s| {
        s.auth_generation == Some(generation)
            && s.verification_state.as_deref() == Some("verified")
            && matches!(s.auth_state.as_str(), "ready" | "expiring")
            && s.identity_subject
                .as_deref()
                .is_some_and(|v| !v.trim().is_empty())
            && s.identity_subject == s.bound_subject
            && s.identity_org == s.bound_org
            && s.login_expires_at
                .as_deref()
                .is_none_or(|raw| parse_rfc3339_utc(raw).is_some_and(|dt| dt > now))
    })
}

pub fn peek_usage_snapshot(
    cache: &UsageQueryCache,
    data_dir: &Path,
    provider: &str,
    account_id: &str,
    auth_generation: i64,
    org_id: Option<String>,
) -> Option<UsagePolicySnapshot> {
    let key = UsageCacheKey {
        org_id,
        host_id: data_dir.display().to_string(),
        provider: normalize_provider_key(provider),
        account_id: account_id.to_string(),
        auth_generation,
        window_scope: "default".to_string(),
    };
    cache.peek(&key)
}

pub fn window_meta_lookup<'a>(
    meta: &'a HashMap<(String, String, String), WindowScopeMeta>,
    window: &RateLimitWindowRecord,
) -> Option<&'a WindowScopeMeta> {
    let key = (
        normalize_provider_key(&window.provider),
        window.account_id.clone(),
        window.window_id.clone(),
    );
    meta.get(&key)
}

struct EvaluatedWindow<'a> {
    observed_dt: Option<DateTime<Utc>>,
    reset_state: ResetState<'a>,
    is_expired: bool,
    is_stale: bool,
    is_invalid_ts: bool,
    is_limited: bool,
    is_restricted: bool,
    is_warning: bool,
    is_ok: bool,
    used_percent_at: Option<(DateTime<Utc>, &'a str)>,
    measured_remaining: Option<f64>,
}

fn evaluate_window_measurement<'a>(
    w: &'a RateLimitWindowRecord,
    is_synthetic: bool,
    now: DateTime<Utc>,
) -> EvaluatedWindow<'a> {
    let observed_dt = parse_rfc3339_utc(&w.observed_at);
    let reset_state = match w.resets_at.as_deref() {
        None => ResetState::ValidNone,
        Some(raw) => match parse_rfc3339_utc(raw) {
            Some(dt) if dt <= now => ResetState::Elapsed,
            Some(dt) => ResetState::ValidFuture(dt, raw),
            None => ResetState::Invalid,
        },
    };
    let is_expired =
        w.status.eq_ignore_ascii_case("expired") || matches!(reset_state, ResetState::Elapsed);
    let is_invalid_ts = observed_dt.is_none() || matches!(reset_state, ResetState::Invalid);
    let is_stale = w.stale || w.status.eq_ignore_ascii_case("stale");
    let is_limited = w.status.eq_ignore_ascii_case("limited");
    let is_restricted = w.status.eq_ignore_ascii_case("restricted");
    let is_warning = w.status.eq_ignore_ascii_case("warning");
    let is_ok = w.status.eq_ignore_ascii_case("ok");
    let used_percent_at = w
        .used_percent_at
        .as_deref()
        .and_then(|raw| parse_rfc3339_utc(raw).map(|dt| (dt, raw)));
    let raw_measured = if is_synthetic {
        None
    } else {
        w.used_percent
            .filter(|v| v.is_finite() && (0.0..=100.0).contains(v))
    };
    let measured_remaining = if is_expired || is_stale || is_invalid_ts {
        None
    } else {
        match (raw_measured, observed_dt) {
            (Some(used), Some(obs_dt)) if is_limited || is_restricted => {
                let fresh_measurement =
                    used_percent_at.is_some_and(|(measured_dt, _)| measured_dt >= obs_dt);
                if used >= 100.0 || fresh_measurement {
                    Some(normalize_zero(100.0 - used))
                } else {
                    None
                }
            }
            (Some(used), Some(_)) => Some(normalize_zero(100.0 - used)),
            _ => None,
        }
    };
    EvaluatedWindow {
        observed_dt,
        reset_state,
        is_expired,
        is_stale,
        is_invalid_ts,
        is_limited,
        is_restricted,
        is_warning,
        is_ok,
        used_percent_at,
        measured_remaining,
    }
}

pub fn classify_window_quota_origin(
    window: &RateLimitWindowRecord,
    meta: Option<&WindowScopeMeta>,
    account_meta: Option<&WindowAccountQuotaMeta>,
    now: DateTime<Utc>,
) -> (QuotaOrigin, QuotaScope, Option<String>, Option<bool>) {
    let scope = account_meta.map(|m| m.scope).unwrap_or(QuotaScope::Account);
    let shared_pool_id = account_meta.and_then(|m| m.shared_pool_id.clone());
    let is_shared = account_meta.is_some_and(|m| m.shared_pool);
    let source = meta.map(|m| m.observation_source);
    let verified = matches!(
        source,
        Some(RateLimitObservationSource::OfficialCli | RateLimitObservationSource::RateLimitHeader)
    );
    let eval = evaluate_window_measurement(window, !verified, now);
    let remaining_is_zero = if verified {
        eval.measured_remaining.map(|rem| rem == 0.0)
    } else {
        None
    };
    let origin = if !verified {
        QuotaOrigin::Unknown
    } else if eval.is_expired || eval.is_stale || eval.is_invalid_ts {
        QuotaOrigin::Stale
    } else if remaining_is_zero == Some(true) {
        QuotaOrigin::Zero
    } else if eval.measured_remaining.is_some() {
        if is_shared {
            QuotaOrigin::Shared
        } else {
            QuotaOrigin::Measured
        }
    } else {
        QuotaOrigin::Unknown
    };
    (origin, scope, shared_pool_id, remaining_is_zero)
}

pub fn enrich_windows(
    windows: Vec<RateLimitWindowRecord>,
    meta: &HashMap<(String, String, String), WindowScopeMeta>,
) -> Vec<EnrichedRateLimitWindow> {
    enrich_windows_with_origin(windows, meta, None, &HashMap::new())
}

pub fn enrich_windows_with_origin(
    windows: Vec<RateLimitWindowRecord>,
    meta: &HashMap<(String, String, String), WindowScopeMeta>,
    host_id: Option<&str>,
    account_meta: &HashMap<(String, String), WindowAccountQuotaMeta>,
) -> Vec<EnrichedRateLimitWindow> {
    let now = Utc::now();
    let owned_host_id = host_id
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string);
    windows
        .into_iter()
        .map(|window| {
            let entry = window_meta_lookup(meta, &window);
            let norm_provider = normalize_provider_key(&window.provider);
            let acct_meta = account_meta.get(&(norm_provider, window.account_id.clone()));
            let (quota_origin, quota_scope, shared_pool_id, remaining_is_zero) =
                classify_window_quota_origin(&window, entry, acct_meta, now);
            let model_scope = af_protocol::providers::provider_window_model_scope(
                &window.provider,
                &window.window_id,
            )
            .map(ToString::to_string);
            EnrichedRateLimitWindow {
                model_scope,
                window,
                host_id: owned_host_id.clone(),
                auth_generation: entry.map(|m| m.auth_generation),
                observation_source: entry.map(|m| m.observation_source),
                quota_origin: Some(quota_origin),
                quota_scope: Some(quota_scope),
                shared_pool_id,
                remaining_is_zero,
            }
        })
        .collect()
}

enum ResetState<'a> {
    ValidNone,
    ValidFuture(DateTime<Utc>, &'a str),
    Elapsed,
    Invalid,
}

struct LimitingCandidate<'a> {
    window_id: &'a str,
    remaining_percent: f64,
    resets_at: Option<(DateTime<Utc>, &'a str)>,
    used_percent_at: Option<(DateTime<Utc>, &'a str)>,
    observed_dt: DateTime<Utc>,
}

fn compare_limiting(a: &LimitingCandidate<'_>, b: &LimitingCandidate<'_>) -> Ordering {
    let rem_ord = a.remaining_percent.total_cmp(&b.remaining_percent);
    if rem_ord != Ordering::Equal {
        return rem_ord;
    }
    let measured_ord = match (&a.used_percent_at, &b.used_percent_at) {
        (Some((adt, _)), Some((bdt, _))) => bdt.cmp(adt),
        (Some(_), None) => Ordering::Less,
        (None, Some(_)) => Ordering::Greater,
        (None, None) => Ordering::Equal,
    };
    if measured_ord != Ordering::Equal {
        return measured_ord;
    }
    let reset_ord = match (&a.resets_at, &b.resets_at) {
        (Some((adt, _)), Some((bdt, _))) => adt.cmp(bdt),
        (Some(_), None) => Ordering::Less,
        (None, Some(_)) => Ordering::Greater,
        (None, None) => Ordering::Equal,
    };
    if reset_ord != Ordering::Equal {
        return reset_ord;
    }
    a.window_id
        .cmp(b.window_id)
        .then_with(|| b.observed_dt.cmp(&a.observed_dt))
}

fn normalize_zero(value: f64) -> f64 {
    if value == 0.0 { 0.0 } else { value }
}

pub(crate) fn summarize_rate_limit_windows(
    windows: &[RateLimitWindowRecord],
    now: DateTime<Utc>,
) -> LimitingWindowSummary {
    summarize_windows_with_optional_meta(windows, None, now, None, None).limiting
}

pub fn normalize_fallback_status(raw: Option<&str>) -> &'static str {
    match raw {
        Some("ok") => "ok",
        Some("warning") => "warning",
        Some("limited") => "limited",
        Some("restricted") => "restricted",
        Some("stale") => "stale",
        Some("expired") => "expired",
        Some("manual_only") => "manual_only",
        _ => "unknown",
    }
}

pub fn summarize_windows_with_optional_meta(
    windows: &[RateLimitWindowRecord],
    meta: Option<&HashMap<(String, String, String), WindowScopeMeta>>,
    now: DateTime<Utc>,
    expected_auth_generation: Option<i64>,
    fallback_status: Option<&str>,
) -> DetailedQuotaSummary {
    let mut best_limiting: Option<LimitingCandidate<'_>> = None;
    let mut earliest_resets: Option<(DateTime<Utc>, &str)> = None;
    let mut latest_active_observed: Option<(DateTime<Utc>, &str)> = None;
    let mut latest_any_observed: Option<(DateTime<Utc>, &str)> = None;
    let mut has_active_window = false;
    let mut has_limited = false;
    let mut has_restricted = false;
    let mut has_warning = false;
    let mut has_unmeasured_active_limit = false;
    let mut has_expired = false;
    let mut has_stale = false;
    let mut saw_official_cli = false;
    let mut saw_rate_limit_header = false;
    let mut saw_any_matching = false;

    for w in windows {
        let win_meta = meta.and_then(|m| window_meta_lookup(m, w));
        if meta.is_some() {
            let Some(m) = win_meta else {
                continue;
            };
            if let Some(expected) = expected_auth_generation
                && m.auth_generation != expected
            {
                continue;
            }
            if !m.observed_at.is_empty() && m.observed_at != w.observed_at {
                continue;
            }
        }
        let source = win_meta.map(|m| m.observation_source);
        if source == Some(RateLimitObservationSource::LegacyUnverified) {
            continue;
        }
        saw_any_matching = true;
        let is_synthetic = source == Some(RateLimitObservationSource::Synthetic);
        match source {
            Some(RateLimitObservationSource::RateLimitHeader) => saw_rate_limit_header = true,
            Some(RateLimitObservationSource::OfficialCli) => saw_official_cli = true,
            _ => {}
        }

        let eval = evaluate_window_measurement(w, is_synthetic, now);
        if let Some(dt) = eval.observed_dt {
            let replace = latest_any_observed.is_none_or(|(best_dt, best_raw)| {
                dt.cmp(&best_dt)
                    .then_with(|| best_raw.cmp(w.observed_at.as_str()))
                    .is_gt()
            });
            if replace {
                latest_any_observed = Some((dt, w.observed_at.as_str()));
            }
        }

        if eval.is_expired {
            has_expired = true;
            continue;
        }
        if eval.is_stale || eval.is_invalid_ts {
            has_stale = true;
            continue;
        }

        let Some(obs_dt) = eval.observed_dt else {
            continue;
        };
        has_active_window = true;

        let replace_obs = latest_active_observed.is_none_or(|(best_dt, best_raw)| {
            obs_dt
                .cmp(&best_dt)
                .then_with(|| best_raw.cmp(w.observed_at.as_str()))
                .is_gt()
        });
        if replace_obs {
            latest_active_observed = Some((obs_dt, w.observed_at.as_str()));
        }

        let future_reset = match eval.reset_state {
            ResetState::ValidFuture(dt, raw) => {
                let replace = earliest_resets.is_none_or(|(best_dt, best_raw)| {
                    dt.cmp(&best_dt).then_with(|| raw.cmp(best_raw)).is_lt()
                });
                if replace {
                    earliest_resets = Some((dt, raw));
                }
                Some((dt, raw))
            }
            _ => None,
        };

        if eval.is_limited {
            has_limited = true;
        } else if eval.is_restricted {
            has_restricted = true;
        } else if eval.is_warning {
            has_warning = true;
        }

        if (eval.is_limited || eval.is_restricted) && eval.measured_remaining.is_none() {
            has_unmeasured_active_limit = true;
            continue;
        }

        if (eval.is_ok || eval.is_warning || eval.is_limited || eval.is_restricted)
            && let Some(remaining_percent) = eval.measured_remaining
        {
            let candidate = LimitingCandidate {
                window_id: w.window_id.as_str(),
                remaining_percent,
                resets_at: future_reset,
                used_percent_at: eval.used_percent_at,
                observed_dt: obs_dt,
            };
            let replace = best_limiting
                .as_ref()
                .is_none_or(|cur| compare_limiting(&candidate, cur).is_lt());
            if replace {
                best_limiting = Some(candidate);
            }
        }
    }

    let primary_data_source = if saw_official_cli {
        Some("official_cli")
    } else if saw_rate_limit_header {
        Some("rate_limit_header")
    } else if meta.is_none() && saw_any_matching {
        Some("official_cli")
    } else {
        None
    };

    let earliest_resets_at = earliest_resets.map(|(_, raw)| raw.to_owned());

    if !saw_any_matching {
        return DetailedQuotaSummary {
            limiting: LimitingWindowSummary {
                earliest_resets_at: None,
                auth_generation: expected_auth_generation,
                ..LimitingWindowSummary::default()
            },
            status: normalize_fallback_status(fallback_status),
            state: "unknown",
            validity: "unavailable",
            observed_at: None,
            unavailable_reason: None,
            has_active_window: false,
            has_unmeasured_active_limit: false,
            primary_data_source: None,
        };
    }

    if !has_active_window {
        let (status, state, validity) = if has_expired {
            ("expired", "expired", "expired")
        } else if has_stale {
            ("stale", "stale", "stale")
        } else {
            (
                normalize_fallback_status(fallback_status),
                "unknown",
                "unavailable",
            )
        };
        return DetailedQuotaSummary {
            limiting: LimitingWindowSummary {
                earliest_resets_at: None,
                auth_generation: expected_auth_generation,
                ..LimitingWindowSummary::default()
            },
            status,
            state,
            validity,
            observed_at: latest_any_observed.map(|(_, raw)| raw.to_owned()),
            unavailable_reason: (validity == "unavailable").then_some("fetch_failed"),
            has_active_window: false,
            has_unmeasured_active_limit: false,
            primary_data_source,
        };
    }

    let observed_at = latest_active_observed.map(|(_, raw)| raw.to_owned());

    if has_unmeasured_active_limit {
        let (status, state) = if has_limited {
            ("limited", "limited")
        } else {
            ("restricted", "restricted")
        };
        return DetailedQuotaSummary {
            limiting: LimitingWindowSummary {
                limiting_window_id: None,
                limiting_remaining_percent: None,
                limiting_resets_at: None,
                limiting_used_percent_at: None,
                earliest_resets_at,
                auth_generation: expected_auth_generation,
            },
            status,
            state,
            validity: "fresh",
            observed_at,
            unavailable_reason: None,
            has_active_window: true,
            has_unmeasured_active_limit: true,
            primary_data_source,
        };
    }

    let status = if has_limited {
        "limited"
    } else if has_restricted {
        "restricted"
    } else if has_warning {
        "warning"
    } else {
        "ok"
    };

    match best_limiting {
        Some(winner) => DetailedQuotaSummary {
            limiting: LimitingWindowSummary {
                limiting_window_id: Some(winner.window_id.to_owned()),
                limiting_remaining_percent: Some(winner.remaining_percent),
                limiting_resets_at: winner.resets_at.map(|(_, raw)| raw.to_owned()),
                limiting_used_percent_at: winner.used_percent_at.map(|(_, raw)| raw.to_owned()),
                earliest_resets_at,
                auth_generation: expected_auth_generation,
            },
            status,
            state: "available",
            validity: "fresh",
            observed_at,
            unavailable_reason: None,
            has_active_window: true,
            has_unmeasured_active_limit: false,
            primary_data_source,
        },
        None => DetailedQuotaSummary {
            limiting: LimitingWindowSummary {
                limiting_window_id: None,
                limiting_remaining_percent: None,
                limiting_resets_at: None,
                limiting_used_percent_at: None,
                earliest_resets_at,
                auth_generation: expected_auth_generation,
            },
            status,
            state: "unknown",
            validity: "unavailable",
            observed_at,
            unavailable_reason: Some("fetch_failed"),
            has_active_window: true,
            has_unmeasured_active_limit: false,
            primary_data_source,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mk(
        window_id: &str,
        status: &str,
        used_percent: Option<f64>,
        used_percent_at: Option<&str>,
        resets_at: Option<&str>,
        observed_at: &str,
        stale: bool,
    ) -> RateLimitWindowRecord {
        RateLimitWindowRecord {
            account_id: "acc-1".to_string(),
            account_label: None,
            provider: "codex".to_string(),
            window_id: window_id.to_string(),
            label: window_id.to_string(),
            status: status.to_string(),
            used_percent,
            used_percent_at: used_percent_at.map(ToString::to_string),
            resets_at: resets_at.map(ToString::to_string),
            window_minutes: None,
            observed_at: observed_at.to_string(),
            stale,
            session_id: None,
        }
    }

    #[test]
    fn selects_limiting_window_and_earliest_reset_across_all_six_permutations() {
        let now = parse_rfc3339_utc("2026-12-22T12:00:00Z").unwrap();
        let w_5h = mk(
            "5h",
            "ok",
            Some(20.0),
            Some("2026-12-22T11:50:00Z"),
            Some("2026-12-22T18:00:00Z"),
            "2026-12-22T11:55:00Z",
            false,
        );
        let w_weekly = mk(
            "weekly",
            "warning",
            Some(90.0),
            Some("2026-12-22T11:42:00Z"),
            Some("2026-12-22T23:00:00Z"),
            "2026-12-22T11:59:00Z",
            false,
        );
        let w_extra = mk(
            "extra",
            "ok",
            Some(30.0),
            Some("2026-12-22T11:45:00Z"),
            Some("2026-12-22T16:00:00Z"),
            "2026-12-22T11:58:00Z",
            false,
        );
        let base = [w_5h, w_weekly, w_extra];
        let perms = [
            [0, 1, 2],
            [0, 2, 1],
            [1, 0, 2],
            [1, 2, 0],
            [2, 0, 1],
            [2, 1, 0],
        ];
        for perm in perms {
            let input = vec![
                base[perm[0]].clone(),
                base[perm[1]].clone(),
                base[perm[2]].clone(),
            ];
            let summary = summarize_rate_limit_windows(&input, now);
            assert!(summary.validate().is_ok(), "{summary:?}");
            assert_eq!(summary.limiting_window_id.as_deref(), Some("weekly"));
            assert_eq!(summary.limiting_remaining_percent, Some(10.0));
            assert_eq!(
                summary.limiting_resets_at.as_deref(),
                Some("2026-12-22T23:00:00Z")
            );
            assert_eq!(
                summary.limiting_used_percent_at.as_deref(),
                Some("2026-12-22T11:42:00Z")
            );
            assert_eq!(
                summary.earliest_resets_at.as_deref(),
                Some("2026-12-22T16:00:00Z")
            );
        }
    }

    #[test]
    fn preserves_unrounded_fractional_remaining_and_breaks_ties_deterministically() {
        let now = parse_rfc3339_utc("2026-12-22T12:00:00Z").unwrap();
        let a = mk(
            "a",
            "warning",
            Some(85.4),
            Some("2026-12-22T11:50:00Z"),
            Some("2026-12-22T18:00:00Z"),
            "2026-12-22T11:55:00Z",
            false,
        );
        let b = mk(
            "b",
            "warning",
            Some(85.6),
            Some("2026-12-22T11:50:00Z"),
            Some("2026-12-22T20:00:00Z"),
            "2026-12-22T11:55:00Z",
            false,
        );
        let s = summarize_rate_limit_windows(&[a, b], now);
        assert_eq!(s.limiting_window_id.as_deref(), Some("b"));
        assert!((s.limiting_remaining_percent.unwrap() - 14.4).abs() < 1e-9);

        let tie_old = mk(
            "a-old",
            "ok",
            Some(50.0),
            Some("2026-12-22T11:00:00Z"),
            Some("2026-12-22T15:00:00Z"),
            "2026-12-22T11:55:00Z",
            false,
        );
        let tie_new = mk(
            "z-new",
            "ok",
            Some(50.0),
            Some("2026-12-22T11:30:00Z"),
            Some("2026-12-22T22:00:00Z"),
            "2026-12-22T11:55:00Z",
            false,
        );
        let s2 = summarize_rate_limit_windows(&[tie_old, tie_new], now);
        assert_eq!(s2.limiting_window_id.as_deref(), Some("z-new"));

        let tie_late_reset = mk(
            "a-late",
            "ok",
            Some(50.0),
            Some("2026-12-22T11:30:00Z"),
            Some("2026-12-22T22:00:00Z"),
            "2026-12-22T11:55:00Z",
            false,
        );
        let tie_early_reset = mk(
            "z-early",
            "ok",
            Some(50.0),
            Some("2026-12-22T11:30:00Z"),
            Some("2026-12-22T18:00:00Z"),
            "2026-12-22T11:55:00Z",
            false,
        );
        let s3 = summarize_rate_limit_windows(&[tie_late_reset, tie_early_reset], now);
        assert_eq!(s3.limiting_window_id.as_deref(), Some("z-early"));

        let tie_id_b = mk(
            "b-win",
            "ok",
            Some(50.0),
            Some("2026-12-22T11:30:00Z"),
            Some("2026-12-22T18:00:00Z"),
            "2026-12-22T11:55:00Z",
            false,
        );
        let tie_id_a = mk(
            "a-win",
            "ok",
            Some(50.0),
            Some("2026-12-22T11:30:00Z"),
            Some("2026-12-22T18:00:00Z"),
            "2026-12-22T11:55:00Z",
            false,
        );
        let s4 = summarize_rate_limit_windows(&[tie_id_b, tie_id_a], now);
        assert_eq!(s4.limiting_window_id.as_deref(), Some("a-win"));
    }

    #[test]
    fn distinguishes_measured_zero_from_unmeasured_limits_and_filters_invalid_values() {
        let now = parse_rfc3339_utc("2026-12-22T12:00:00Z").unwrap();
        let zero_rem = mk(
            "weekly",
            "ok",
            Some(100.0),
            Some("2026-12-22T11:50:00Z"),
            Some("2026-12-22T20:00:00Z"),
            "2026-12-22T11:55:00Z",
            false,
        );
        let s_zero = summarize_rate_limit_windows(&[zero_rem], now);
        assert_eq!(s_zero.limiting_remaining_percent, Some(0.0));
        assert_eq!(s_zero.limiting_window_id.as_deref(), Some("weekly"));

        let unmeasured_limited = mk(
            "weekly",
            "limited",
            None,
            None,
            Some("2026-12-22T20:00:00Z"),
            "2026-12-22T11:55:00Z",
            false,
        );
        let healthy_5h = mk(
            "5h",
            "ok",
            Some(20.0),
            Some("2026-12-22T11:50:00Z"),
            Some("2026-12-22T18:00:00Z"),
            "2026-12-22T11:55:00Z",
            false,
        );
        let d_unmeasured = summarize_windows_with_optional_meta(
            &[healthy_5h, unmeasured_limited],
            None,
            now,
            Some(2),
            None,
        );
        assert!(d_unmeasured.limiting.validate().is_ok());
        assert_eq!(d_unmeasured.status, "limited");
        assert_eq!(d_unmeasured.state, "limited");
        assert!(d_unmeasured.has_unmeasured_active_limit);
        assert_eq!(d_unmeasured.limiting.limiting_remaining_percent, None);
        assert_eq!(d_unmeasured.limiting.limiting_window_id, None);
        assert_eq!(d_unmeasured.limiting.limiting_resets_at, None);
        assert_eq!(d_unmeasured.limiting.limiting_used_percent_at, None);
        assert_eq!(
            d_unmeasured.limiting.earliest_resets_at.as_deref(),
            Some("2026-12-22T18:00:00Z")
        );
        assert_eq!(d_unmeasured.limiting.auth_generation, Some(2));

        let non_finite = mk(
            "nan",
            "ok",
            Some(f64::NAN),
            None,
            Some("2026-12-22T18:00:00Z"),
            "2026-12-22T11:55:00Z",
            false,
        );
        let out_of_range = mk(
            "over",
            "ok",
            Some(120.0),
            None,
            Some("2026-12-22T18:00:00Z"),
            "2026-12-22T11:55:00Z",
            false,
        );
        let bad_reset = mk(
            "bad-reset",
            "ok",
            Some(10.0),
            Some("2026-12-22T11:50:00Z"),
            Some("not-a-timestamp"),
            "2026-12-22T11:55:00Z",
            false,
        );
        let bad_measured_at = mk(
            "bad-measured",
            "ok",
            Some(40.0),
            Some("bad-ts"),
            Some("2026-12-22T19:00:00Z"),
            "2026-12-22T11:55:00Z",
            false,
        );
        let s_filtered = summarize_rate_limit_windows(
            &[non_finite, out_of_range, bad_reset, bad_measured_at],
            now,
        );
        assert!(s_filtered.validate().is_ok());
        assert_eq!(
            s_filtered.limiting_window_id.as_deref(),
            Some("bad-measured")
        );
        assert_eq!(s_filtered.limiting_remaining_percent, Some(60.0));
        assert_eq!(s_filtered.limiting_used_percent_at, None);
    }

    #[test]
    fn excludes_mismatched_auth_generation_synthetic_measurement_and_legacy_unverified() {
        let now = parse_rfc3339_utc("2026-12-22T12:00:00Z").unwrap();
        let w_old_gen = mk(
            "weekly",
            "ok",
            Some(95.0),
            Some("2026-12-22T11:50:00Z"),
            Some("2026-12-22T20:00:00Z"),
            "2026-12-22T11:55:00Z",
            false,
        );
        let w_cur_gen = mk(
            "5h",
            "ok",
            Some(25.0),
            Some("2026-12-22T11:50:00Z"),
            Some("2026-12-22T18:00:00Z"),
            "2026-12-22T11:55:00Z",
            false,
        );
        let w_synth = mk(
            "account",
            "limited",
            Some(100.0),
            Some("2026-12-22T11:50:00Z"),
            Some("2026-12-22T19:00:00Z"),
            "2026-12-22T11:55:00Z",
            false,
        );
        let w_legacy = mk(
            "legacy",
            "ok",
            Some(99.0),
            Some("2026-12-22T11:50:00Z"),
            Some("2026-12-22T14:00:00Z"),
            "2026-12-22T11:55:00Z",
            false,
        );
        let mut meta = HashMap::new();
        meta.insert(
            (
                "codex".to_string(),
                "acc-1".to_string(),
                "weekly".to_string(),
            ),
            WindowScopeMeta {
                auth_generation: 1,
                observation_source: RateLimitObservationSource::OfficialCli,
                observed_at: "2026-12-22T11:55:00Z".to_string(),
            },
        );
        meta.insert(
            ("codex".to_string(), "acc-1".to_string(), "5h".to_string()),
            WindowScopeMeta {
                auth_generation: 2,
                observation_source: RateLimitObservationSource::OfficialCli,
                observed_at: "2026-12-22T11:55:00Z".to_string(),
            },
        );
        meta.insert(
            (
                "codex".to_string(),
                "acc-1".to_string(),
                "account".to_string(),
            ),
            WindowScopeMeta {
                auth_generation: 2,
                observation_source: RateLimitObservationSource::Synthetic,
                observed_at: "2026-12-22T11:55:00Z".to_string(),
            },
        );
        meta.insert(
            (
                "codex".to_string(),
                "acc-1".to_string(),
                "legacy".to_string(),
            ),
            WindowScopeMeta {
                auth_generation: 2,
                observation_source: RateLimitObservationSource::LegacyUnverified,
                observed_at: "2026-12-22T11:55:00Z".to_string(),
            },
        );

        let d_only_valid = summarize_windows_with_optional_meta(
            &[w_old_gen.clone(), w_cur_gen.clone(), w_legacy.clone()],
            Some(&meta),
            now,
            Some(2),
            None,
        );
        assert_eq!(
            d_only_valid.limiting.limiting_window_id.as_deref(),
            Some("5h")
        );
        assert_eq!(d_only_valid.limiting.limiting_remaining_percent, Some(75.0));
        assert_eq!(
            d_only_valid.limiting.earliest_resets_at.as_deref(),
            Some("2026-12-22T18:00:00Z")
        );

        let d_with_synth = summarize_windows_with_optional_meta(
            &[w_old_gen, w_cur_gen, w_synth, w_legacy],
            Some(&meta),
            now,
            Some(2),
            None,
        );
        assert!(d_with_synth.limiting.validate().is_ok());
        assert_eq!(d_with_synth.status, "limited");
        assert_eq!(d_with_synth.state, "limited");
        assert_eq!(d_with_synth.limiting.limiting_remaining_percent, None);
        assert_eq!(d_with_synth.limiting.limiting_window_id, None);
    }

    #[test]
    fn earliest_reset_iso_compares_actual_utc_instants() {
        let earliest = earliest_reset_iso([
            "2026-12-22T18:00:00Z",
            "2026-12-22T23:00:00+09:00",
            "not-a-timestamp",
        ]);
        assert_eq!(earliest.as_deref(), Some("2026-12-22T23:00:00+09:00"));
    }

    #[test]
    fn stale_used_percent_never_hides_limited_or_restricted_window() {
        let now = parse_rfc3339_utc("2026-12-22T12:00:00Z").unwrap();
        let stale_limited = mk(
            "weekly",
            "limited",
            Some(60.0),
            Some("2026-12-22T10:00:00Z"),
            Some("2026-12-22T20:00:00Z"),
            "2026-12-22T11:55:00Z",
            false,
        );
        let healthy_5h = mk(
            "5h",
            "ok",
            Some(20.0),
            Some("2026-12-22T11:50:00Z"),
            Some("2026-12-22T18:00:00Z"),
            "2026-12-22T11:55:00Z",
            false,
        );
        let d_stale_limited = summarize_windows_with_optional_meta(
            &[healthy_5h.clone(), stale_limited],
            None,
            now,
            Some(1),
            None,
        );
        assert_eq!(d_stale_limited.status, "limited");
        assert_eq!(d_stale_limited.state, "limited");
        assert!(d_stale_limited.has_unmeasured_active_limit);
        assert_eq!(d_stale_limited.limiting.limiting_remaining_percent, None);
        assert_eq!(d_stale_limited.limiting.limiting_window_id, None);
        assert_eq!(
            d_stale_limited.limiting.earliest_resets_at.as_deref(),
            Some("2026-12-22T18:00:00Z")
        );

        let restricted_no_ts = mk(
            "weekly",
            "restricted",
            Some(40.0),
            None,
            Some("2026-12-22T20:00:00Z"),
            "2026-12-22T11:55:00Z",
            false,
        );
        let d_restricted = summarize_windows_with_optional_meta(
            &[healthy_5h, restricted_no_ts],
            None,
            now,
            Some(1),
            None,
        );
        assert_eq!(d_restricted.status, "restricted");
        assert_eq!(d_restricted.state, "restricted");
        assert!(d_restricted.has_unmeasured_active_limit);
        assert_eq!(d_restricted.limiting.limiting_remaining_percent, None);

        let fresh_limited = mk(
            "weekly",
            "limited",
            Some(60.0),
            Some("2026-12-22T11:55:00Z"),
            Some("2026-12-22T20:00:00Z"),
            "2026-12-22T11:55:00Z",
            false,
        );
        let d_fresh =
            summarize_windows_with_optional_meta(&[fresh_limited], None, now, Some(1), None);
        assert_eq!(d_fresh.status, "limited");
        assert_eq!(d_fresh.state, "available");
        assert_eq!(d_fresh.limiting.limiting_remaining_percent, Some(40.0));

        let exhausted_old_ts = mk(
            "weekly",
            "limited",
            Some(100.0),
            Some("2026-12-22T09:00:00Z"),
            Some("2026-12-22T20:00:00Z"),
            "2026-12-22T11:55:00Z",
            false,
        );
        let d_exhausted =
            summarize_windows_with_optional_meta(&[exhausted_old_ts], None, now, Some(1), None);
        assert_eq!(d_exhausted.status, "limited");
        assert_eq!(d_exhausted.state, "available");
        assert_eq!(d_exhausted.limiting.limiting_remaining_percent, Some(0.0));
    }

    #[test]
    fn missing_or_stale_meta_fails_closed_and_synthetic_only_omits_official_data_source() {
        let now = parse_rfc3339_utc("2026-12-22T12:00:00Z").unwrap();
        let w = mk(
            "weekly",
            "ok",
            Some(30.0),
            Some("2026-12-22T11:50:00Z"),
            Some("2026-12-22T20:00:00Z"),
            "2026-12-22T11:55:00Z",
            false,
        );
        let empty_meta = HashMap::new();
        let missing = summarize_windows_with_optional_meta(
            std::slice::from_ref(&w),
            Some(&empty_meta),
            now,
            Some(1),
            None,
        );
        assert!(!missing.has_active_window);
        assert_eq!(missing.state, "unknown");
        assert_eq!(missing.limiting.limiting_remaining_percent, None);
        assert_eq!(missing.primary_data_source, None);

        let mut mismatched_obs_meta = HashMap::new();
        mismatched_obs_meta.insert(
            (
                "codex".to_string(),
                "acc-1".to_string(),
                "weekly".to_string(),
            ),
            WindowScopeMeta {
                auth_generation: 1,
                observation_source: RateLimitObservationSource::OfficialCli,
                observed_at: "2026-12-22T11:59:00Z".to_string(),
            },
        );
        let mismatch = summarize_windows_with_optional_meta(
            &[w],
            Some(&mismatched_obs_meta),
            now,
            Some(1),
            None,
        );
        assert!(!mismatch.has_active_window);
        assert_eq!(mismatch.limiting.limiting_remaining_percent, None);

        let w_synth = mk(
            "account",
            "limited",
            None,
            None,
            Some("2026-12-22T20:00:00Z"),
            "2026-12-22T11:55:00Z",
            false,
        );
        let mut synth_meta = HashMap::new();
        synth_meta.insert(
            (
                "codex".to_string(),
                "acc-1".to_string(),
                "account".to_string(),
            ),
            WindowScopeMeta {
                auth_generation: 1,
                observation_source: RateLimitObservationSource::Synthetic,
                observed_at: "2026-12-22T11:55:00Z".to_string(),
            },
        );
        let synth_only =
            summarize_windows_with_optional_meta(&[w_synth], Some(&synth_meta), now, Some(1), None);
        assert_eq!(synth_only.status, "limited");
        assert_eq!(synth_only.state, "limited");
        assert_eq!(synth_only.primary_data_source, None);
    }

    #[test]
    fn usage_windows_say_which_model_a_limit_blocks() {
        use af_protocol::providers::{LimitScope, ProviderId};

        let observed = "2026-12-06T11:50:00Z";
        let window = |provider: &str, window_id: &str| RateLimitWindowRecord {
            provider: provider.to_string(),
            ..mk(window_id, "limited", None, None, None, observed, false)
        };
        let sent = |provider: &str, window_id: &str| {
            let enriched = enrich_windows(vec![window(provider, window_id)], &HashMap::new());
            serde_json::to_value(&enriched[0]).expect("serialize")
        };
        let first_scoped = ProviderId::ALL.iter().find_map(|provider| {
            let LimitScope::AccountAndModel(windows) = provider.registration().limit_scope else {
                return None;
            };
            windows
                .first()
                .and_then(|win| win.window_ids.first().copied())
        });
        for provider in ProviderId::ALL {
            let registration = provider.registration();
            assert!(
                sent(registration.id, "weekly").get("modelScope").is_none(),
                "{} weekly",
                registration.id
            );
            match registration.limit_scope {
                LimitScope::AccountAndModel(windows) => {
                    for spec in windows {
                        for &window_id in spec.window_ids {
                            assert_eq!(
                                sent(registration.id, window_id)["modelScope"],
                                spec.model_scope,
                                "{} {window_id}",
                                registration.id
                            );
                        }
                    }
                }
                LimitScope::Account => {
                    if let Some(window_id) = first_scoped {
                        assert!(
                            sent(registration.id, window_id).get("modelScope").is_none(),
                            "{} {window_id}",
                            registration.id
                        );
                    }
                }
            }
        }
        assert_eq!(sent("newcli", "model:alpha")["modelScope"], "alpha");
        if let Some(window_id) = first_scoped {
            assert!(
                sent("newcli", window_id).get("modelScope").is_none(),
                "newcli {window_id}"
            );
        }
    }

    #[test]
    fn classify_window_quota_origin_matches_summary_for_unmeasured_limit_invalid_ts_and_shared() {
        let now = parse_rfc3339_utc("2026-12-29T12:00:00Z").unwrap();
        let meta = WindowScopeMeta {
            auth_generation: 1,
            observation_source: RateLimitObservationSource::OfficialCli,
            observed_at: "2026-12-29T11:55:00Z".to_string(),
        };
        let stale_limited = mk(
            "weekly",
            "limited",
            Some(97.0),
            Some("2026-12-29T11:40:00Z"),
            Some("2026-12-29T18:00:00Z"),
            "2026-12-29T11:55:00Z",
            false,
        );
        let (origin, _, _, is_zero) =
            classify_window_quota_origin(&stale_limited, Some(&meta), None, now);
        assert_eq!(origin, QuotaOrigin::Unknown);
        assert_eq!(is_zero, None);

        let invalid_obs = mk(
            "weekly",
            "ok",
            Some(20.0),
            Some("2026-12-29T11:40:00Z"),
            Some("2026-12-29T18:00:00Z"),
            "not-a-timestamp",
            false,
        );
        let (inv_origin, _, _, inv_zero) =
            classify_window_quota_origin(&invalid_obs, Some(&meta), None, now);
        assert_eq!(inv_origin, QuotaOrigin::Stale);
        assert_eq!(inv_zero, None);

        let invalid_reset = mk(
            "weekly",
            "ok",
            Some(20.0),
            Some("2026-12-29T11:40:00Z"),
            Some("bad-reset"),
            "2026-12-29T11:55:00Z",
            false,
        );
        let (reset_origin, _, _, reset_zero) =
            classify_window_quota_origin(&invalid_reset, Some(&meta), None, now);
        assert_eq!(reset_origin, QuotaOrigin::Stale);
        assert_eq!(reset_zero, None);

        let shared_meta = WindowAccountQuotaMeta {
            scope: QuotaScope::SharedHost,
            shared_pool_id: Some("env-1:acme:host".to_string()),
            shared_pool: true,
        };
        let (shared_stale_origin, shared_stale_scope, _, _) =
            classify_window_quota_origin(&invalid_obs, Some(&meta), Some(&shared_meta), now);
        assert_eq!(shared_stale_origin, QuotaOrigin::Stale);
        assert_eq!(shared_stale_scope, QuotaScope::SharedHost);

        let zero_win = mk(
            "weekly",
            "limited",
            Some(100.0),
            Some("2026-12-29T11:40:00Z"),
            Some("2026-12-29T18:00:00Z"),
            "2026-12-29T11:55:00Z",
            false,
        );
        let (shared_zero_origin, shared_zero_scope, _, shared_zero_flag) =
            classify_window_quota_origin(&zero_win, Some(&meta), Some(&shared_meta), now);
        assert_eq!(shared_zero_origin, QuotaOrigin::Zero);
        assert_eq!(shared_zero_scope, QuotaScope::SharedHost);
        assert_eq!(shared_zero_flag, Some(true));

        let unverified_meta = WindowScopeMeta {
            observation_source: RateLimitObservationSource::Synthetic,
            ..meta
        };
        let (synth_origin, synth_scope, _, _) = classify_window_quota_origin(
            &zero_win,
            Some(&unverified_meta),
            Some(&shared_meta),
            now,
        );
        assert_eq!(synth_origin, QuotaOrigin::Unknown);
        assert_eq!(synth_scope, QuotaScope::SharedHost);
    }
}
