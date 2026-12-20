use std::collections::{BTreeMap, HashSet};
use std::path::Path;

use af_desk_db::read::UsageAccount;
use af_desk_db::{
    RateLimitWindowRecord, RateLimitsResponse, is_provider_disabled, read_disabled_providers,
};
use chrono::{DateTime, Utc};
use serde::Serialize;

use crate::provider_secrets_store::read_probes_map;
use crate::providers::SupportedProvider;

#[derive(Serialize)]
pub(super) struct Response {
    #[serde(flatten)]
    limits: RateLimitsResponse,
    summary: Summary,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Summary {
    refresh_after_seconds: u64,
    entries: Vec<Entry>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Entry {
    provider: String,
    account_id: String,
    display_name: String,
    account_label: Option<String>,
    source: &'static str,
    state: &'static str,
    remaining_percent: Option<u8>,
    observed_at: Option<String>,
    resets_at: Option<String>,
    window_id: Option<String>,
    data_source: &'static str,
    fetched_at: Option<String>,
    next_fetch_allowed_at: Option<String>,
    validity: &'static str,
    unavailable_reason: Option<&'static str>,
    min_interval_seconds: u64,
}

fn entry(provider: &str, id: &str, label: Option<String>, source: &'static str) -> Entry {
    let display_name = SupportedProvider::from_id(provider)
        .map(|kind| kind.descriptor().display_name)
        .unwrap_or(provider);
    let min_interval_seconds =
        crate::account_auth_runtime::UsageQueryCache::min_interval_secs_for_provider(
            provider,
            crate::account_auth_runtime::DEFAULT_USAGE_MIN_INTERVAL_SECS,
        );
    Entry {
        provider: provider.to_owned(),
        account_id: id.to_owned(),
        display_name: display_name.to_owned(),
        account_label: label,
        source,
        state: "unknown",
        remaining_percent: None,
        observed_at: None,
        resets_at: None,
        window_id: None,
        data_source: "unavailable",
        fetched_at: None,
        next_fetch_allowed_at: None,
        validity: "unavailable",
        unavailable_reason: Some("not_supported"),
        min_interval_seconds,
    }
}

fn passed(raw: &str, now: DateTime<Utc>) -> bool {
    !DateTime::parse_from_rfc3339(raw).is_ok_and(|at| at > now)
}

fn apply(row: &mut Entry, w: &RateLimitWindowRecord, now: DateTime<Utc>) {
    let expired = w.status == "expired" || w.resets_at.as_deref().is_some_and(|v| passed(v, now));
    let old =
        w.stale || w.status == "stale" || DateTime::parse_from_rfc3339(&w.observed_at).is_err();
    let remaining = match w.status.as_str() {
        "limited" | "restricted" => Some(0),
        "warning" | "ok" => w
            .used_percent
            .filter(|v| v.is_finite())
            .map(|v| 100 - v.clamp(0., 100.).round() as u8),
        _ => None,
    };
    if expired || old || remaining.is_none() {
        if row.window_id.is_some() {
            return;
        }
        row.state = if expired {
            "expired"
        } else if old {
            "stale"
        } else {
            "unknown"
        };
    } else {
        if row
            .remaining_percent
            .is_some_and(|pct| Some(pct) <= remaining)
        {
            return;
        }
        row.state = "available";
        row.remaining_percent = remaining;
    }
    row.observed_at = Some(w.observed_at.clone());
    row.fetched_at = Some(w.observed_at.clone());
    row.next_fetch_allowed_at = DateTime::parse_from_rfc3339(&w.observed_at)
        .ok()
        .map(|dt| (dt + chrono::TimeDelta::seconds(row.min_interval_seconds as i64)).to_rfc3339());
    row.data_source = "official_cli";
    row.validity = match row.state {
        "available" => "fresh",
        "expired" => "expired",
        "stale" => "stale",
        _ => "unavailable",
    };
    row.unavailable_reason = if row.validity == "unavailable" {
        Some("fetch_failed")
    } else {
        None
    };
    row.resets_at = w.resets_at.clone();
    row.window_id = Some(w.window_id.clone());
}

pub(super) fn response(
    limits: RateLimitsResponse,
    accounts: Vec<UsageAccount>,
    dir: &Path,
    host_providers: &[SupportedProvider],
) -> Response {
    let disabled = read_disabled_providers(dir);
    let probes = read_probes_map(dir);
    let now = Utc::now();
    let mut entries = Vec::new();
    let mut index = BTreeMap::new();
    let mut reserved = HashSet::new();
    let mut account_providers = HashSet::new();
    for account in &accounts {
        let provider = account.provider.as_str();
        let id = account.id.as_str();
        reserved.insert(id);
        if !account.active || is_provider_disabled(provider, &disabled) {
            continue;
        }
        let label = (!account.label.is_empty()).then(|| account.label.clone());
        let mut row = entry(provider, id, label, "account");
        match account.auth_mode.as_str() {
            "local_none" => {
                row.state = "unmetered";
                row.data_source = "local_ledger";
                row.unavailable_reason = Some("not_supported");
            }
            "subscription_cli" => {
                let signed_out = probes.get(id).is_some_and(|p| {
                    matches!(p.auth_state.as_str(), "needs_login" | "not_connected")
                        || p.login_expires_at
                            .as_deref()
                            .is_some_and(|v| passed(v, now))
                });
                if signed_out {
                    row.unavailable_reason = Some("auth_failed");
                } else {
                    if SupportedProvider::from_id(provider).is_ok_and(|p| {
                        p.descriptor().quota_refresh
                            == crate::providers::QuotaRefreshPolicy::ManualOnly
                    }) {
                        row.unavailable_reason = Some("manual_only");
                    }
                    index.insert((provider, id), entries.len());
                }
            }
            _ => continue,
        }
        if let Ok(kind) = SupportedProvider::from_id(provider) {
            account_providers.insert(kind);
        }
        entries.push(row);
    }
    for w in &limits.windows {
        let provider = w.provider.as_str();
        let id = w.account_id.as_str();
        let key = (provider, id);
        if !reserved.contains(id)
            && !is_provider_disabled(provider, &disabled)
            && (id.strip_prefix("default:") == Some(provider)
                || id.strip_prefix("host:") == Some(provider))
        {
            index.entry(key).or_insert_with(|| {
                entries.push(entry(provider, id, None, "host"));
                entries.len() - 1
            });
        }
        if let Some(&i) = index.get(&key) {
            apply(&mut entries[i], w, now);
        }
    }
    for &provider in host_providers {
        let provider_id = provider.id();
        if is_provider_disabled(provider_id, &disabled) || account_providers.contains(&provider) {
            continue;
        }
        let default_id = format!("default:{provider_id}");
        let host_id = format!("host:{provider_id}");
        if reserved.contains(default_id.as_str())
            || reserved.contains(host_id.as_str())
            || index.contains_key(&(provider_id, default_id.as_str()))
            || index.contains_key(&(provider_id, host_id.as_str()))
        {
            continue;
        }
        entries.push(entry(provider_id, &default_id, None, "host"));
    }
    Response {
        limits,
        summary: Summary {
            refresh_after_seconds: 60,
            entries,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn active_api_key_db_account_does_not_suppress_host_cli_synthesis() {
        let dir =
            std::env::temp_dir().join(format!("af-usage-summary-test-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).expect("mkdir");
        let limits = RateLimitsResponse {
            windows: Vec::new(),
            warn_percent: 85,
            billing: BTreeMap::new(),
        };
        let accounts = vec![
            UsageAccount {
                id: "acc-claude-api".to_string(),
                provider: "claude".to_string(),
                label: "Claude API".to_string(),
                auth_mode: "api_key".to_string(),
                active: true,
            },
            UsageAccount {
                id: "acc-codex-api".to_string(),
                provider: "codex".to_string(),
                label: "Codex API".to_string(),
                auth_mode: "api_key".to_string(),
                active: true,
            },
            UsageAccount {
                id: "acc-agy-sub".to_string(),
                provider: "agy".to_string(),
                label: "Team AGY".to_string(),
                auth_mode: "subscription_cli".to_string(),
                active: true,
            },
        ];
        let res = response(
            limits,
            accounts,
            &dir,
            &[
                SupportedProvider::Claude,
                SupportedProvider::Codex,
                SupportedProvider::Agy,
            ],
        );
        let ids: Vec<(&str, &str)> = res
            .summary
            .entries
            .iter()
            .map(|e| (e.account_id.as_str(), e.source))
            .collect();
        assert!(ids.contains(&("default:claude", "host")), "{ids:?}");
        assert!(ids.contains(&("default:codex", "host")), "{ids:?}");
        assert!(ids.contains(&("acc-agy-sub", "account")), "{ids:?}");
        assert!(!ids.iter().any(|(id, _)| *id == "default:agy"), "{ids:?}");
        assert!(
            !ids.iter().any(|(id, _)| *id == "acc-claude-api"),
            "{ids:?}"
        );
        assert!(!ids.iter().any(|(id, _)| *id == "acc-codex-api"), "{ids:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
