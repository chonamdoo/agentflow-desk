use std::collections::{BTreeMap, HashSet};
use std::path::Path;

use af_desk_db::read::UsageAccount;
use af_desk_db::{
    RateLimitWindowRecord, RateLimitsResponse, is_provider_disabled, read_disabled_providers,
};
use chrono::{DateTime, Utc};
use serde::Serialize;

use crate::provider_secrets_store::{AccountProbeSnapshot, read_probes_map};
use crate::providers::{QuotaRefreshPolicy, SupportedProvider};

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

fn probe_signed_out(
    probes: &BTreeMap<String, AccountProbeSnapshot>,
    id: &str,
    now: DateTime<Utc>,
) -> bool {
    probes.get(id).is_some_and(|p| {
        matches!(p.auth_state.as_str(), "needs_login" | "not_connected")
            || p.login_expires_at
                .as_deref()
                .is_some_and(|v| passed(v, now))
    })
}

fn host_probe_signed_out(
    probes: &BTreeMap<String, AccountProbeSnapshot>,
    provider: SupportedProvider,
    default_id: &str,
    host_id: &str,
    now: DateTime<Utc>,
) -> bool {
    probe_signed_out(probes, default_id, now)
        || probe_signed_out(probes, host_id, now)
        || provider
            .descriptor()
            .setup
            .legacy_account_aliases
            .iter()
            .any(|alias| probe_signed_out(probes, alias, now))
}

fn subscription_unavailable_reason(
    provider: Option<SupportedProvider>,
    signed_out: bool,
) -> &'static str {
    if signed_out {
        "auth_failed"
    } else if provider
        .is_some_and(|p| p.descriptor().quota_refresh == QuotaRefreshPolicy::ManualOnly)
    {
        "manual_only"
    } else {
        "not_supported"
    }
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
                let signed_out = probe_signed_out(&probes, id, now);
                row.unavailable_reason = Some(subscription_unavailable_reason(
                    SupportedProvider::from_id(provider).ok(),
                    signed_out,
                ));
                if !signed_out {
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
        let mut row = entry(provider_id, &default_id, None, "host");
        let signed_out = host_probe_signed_out(&probes, provider, &default_id, &host_id, now);
        row.unavailable_reason = Some(subscription_unavailable_reason(Some(provider), signed_out));
        entries.push(row);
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

    #[test]
    fn host_summary_reports_manual_only_not_supported_auth_failed_and_expired() {
        let dir =
            std::env::temp_dir().join(format!("af-usage-summary-host-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).expect("mkdir");
        let empty_limits = RateLimitsResponse {
            windows: Vec::new(),
            warn_percent: 85,
            billing: BTreeMap::new(),
        };
        let providers = [
            SupportedProvider::Claude,
            SupportedProvider::Codex,
            SupportedProvider::Agy,
        ];

        let cold = response(empty_limits, Vec::new(), &dir, &providers);
        let find_entry = |res: &Response, id: &str| {
            res.summary
                .entries
                .iter()
                .find(|e| e.account_id == id)
                .unwrap_or_else(|| panic!("missing {id}"))
        };
        let agy_cold = find_entry(&cold, "default:agy");
        assert_eq!(agy_cold.source, "host");
        assert_eq!(agy_cold.state, "unknown");
        assert_eq!(agy_cold.validity, "unavailable");
        assert_eq!(agy_cold.unavailable_reason, Some("manual_only"));
        let claude_cold = find_entry(&cold, "default:claude");
        assert_eq!(claude_cold.source, "host");
        assert_eq!(claude_cold.state, "unknown");
        assert_eq!(claude_cold.unavailable_reason, Some("not_supported"));
        let codex_cold = find_entry(&cold, "default:codex");
        assert_eq!(codex_cold.source, "host");
        assert_eq!(codex_cold.state, "unknown");
        assert_eq!(codex_cold.unavailable_reason, Some("not_supported"));

        let mut probes = BTreeMap::new();
        probes.insert(
            "legacy:agy".to_string(),
            AccountProbeSnapshot::needs_login(
                None,
                Some("2020-01-01T00:00:00Z".to_string()),
                "expired".to_string(),
            ),
        );
        std::fs::write(
            dir.join(crate::provider_secrets_store::PROBE_CACHE_FILE_NAME),
            serde_json::to_string(&probes).expect("serialize probes"),
        )
        .expect("write probes");
        let auth_failed = response(
            RateLimitsResponse {
                windows: Vec::new(),
                warn_percent: 85,
                billing: BTreeMap::new(),
            },
            Vec::new(),
            &dir,
            &providers,
        );
        let agy_auth = find_entry(&auth_failed, "default:agy");
        assert_eq!(agy_auth.state, "unknown");
        assert_eq!(agy_auth.unavailable_reason, Some("auth_failed"));
        assert_eq!(
            find_entry(&auth_failed, "default:claude").unavailable_reason,
            Some("not_supported")
        );

        let _ =
            std::fs::remove_file(dir.join(crate::provider_secrets_store::PROBE_CACHE_FILE_NAME));
        let expired = response(
            RateLimitsResponse {
                windows: vec![RateLimitWindowRecord {
                    account_id: "default:agy".to_string(),
                    account_label: None,
                    provider: "agy".to_string(),
                    window_id: "weekly".to_string(),
                    label: "weekly".to_string(),
                    status: "expired".to_string(),
                    used_percent: Some(37.0),
                    used_percent_at: None,
                    resets_at: Some("2020-01-01T00:00:00Z".to_string()),
                    observed_at: "2026-12-06T00:00:00Z".to_string(),
                    stale: false,
                    session_id: None,
                }],
                warn_percent: 85,
                billing: BTreeMap::new(),
            },
            Vec::new(),
            &dir,
            &providers,
        );
        let agy_expired = find_entry(&expired, "default:agy");
        assert_eq!(agy_expired.source, "host");
        assert_eq!(agy_expired.state, "expired");
        assert_eq!(agy_expired.validity, "expired");
        assert_eq!(agy_expired.unavailable_reason, None);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
