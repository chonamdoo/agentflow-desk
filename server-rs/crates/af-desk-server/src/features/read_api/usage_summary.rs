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
    manual_refresh_allowed: bool,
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
        manual_refresh_allowed: false,
        min_interval_seconds,
    }
}

fn passed(raw: &str, now: DateTime<Utc>) -> bool {
    !DateTime::parse_from_rfc3339(raw).is_ok_and(|at| at > now)
}

fn snapshot_signed_out(snapshot: &AccountProbeSnapshot, now: DateTime<Utc>) -> bool {
    matches!(snapshot.auth_state.as_str(), "needs_login" | "not_connected")
        || snapshot
            .login_expires_at
            .as_deref()
            .is_some_and(|v| passed(v, now))
}

fn probe_signed_out(
    probes: &BTreeMap<String, AccountProbeSnapshot>,
    id: &str,
    now: DateTime<Utc>,
) -> bool {
    probes.get(id).is_some_and(|p| snapshot_signed_out(p, now))
}

fn parse_checked_at(raw: &str) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(raw)
        .ok()
        .map(|dt| dt.with_timezone(&Utc))
}

fn resolve_host_probe_snapshot<'a>(
    probes: &'a BTreeMap<String, AccountProbeSnapshot>,
    provider: SupportedProvider,
    default_id: &str,
    host_id: &str,
    now: DateTime<Utc>,
) -> Option<&'a AccountProbeSnapshot> {
    let mut seen = HashSet::new();
    let mut candidates = Vec::new();
    for key in [default_id, host_id].into_iter().chain(
        provider
            .descriptor()
            .setup
            .legacy_account_aliases
            .iter()
            .copied(),
    ) {
        if !seen.insert(key) {
            continue;
        }
        if let Some(snapshot) = probes.get(key) {
            candidates.push(snapshot);
        }
    }
    if candidates.is_empty() {
        return None;
    }
    let mut best: Option<(DateTime<Utc>, &'a AccountProbeSnapshot)> = None;
    for &snapshot in &candidates {
        let Some(checked_at) = parse_checked_at(&snapshot.last_checked_at) else {
            return candidates
                .iter()
                .copied()
                .find(|candidate| snapshot_signed_out(candidate, now))
                .or_else(|| candidates.first().copied());
        };
        if best.is_none_or(|(best_at, _)| checked_at > best_at) {
            best = Some((checked_at, snapshot));
        }
    }
    best.map(|(_, snapshot)| snapshot)
}

fn host_probe_signed_out(
    probes: &BTreeMap<String, AccountProbeSnapshot>,
    provider: SupportedProvider,
    default_id: &str,
    host_id: &str,
    now: DateTime<Utc>,
) -> bool {
    resolve_host_probe_snapshot(probes, provider, default_id, host_id, now)
        .is_some_and(|snapshot| snapshot_signed_out(snapshot, now))
}

fn is_manual_only(provider: Option<SupportedProvider>) -> bool {
    provider.is_some_and(|p| p.descriptor().quota_refresh == QuotaRefreshPolicy::ManualOnly)
}

fn host_manual_refresh_allowed(
    probes: &BTreeMap<String, AccountProbeSnapshot>,
    provider: Option<SupportedProvider>,
    now: DateTime<Utc>,
) -> bool {
    let Some(kind) = provider else {
        return false;
    };
    if kind.descriptor().quota_refresh != QuotaRefreshPolicy::ManualOnly {
        return false;
    }
    let provider_id = kind.id();
    let default_id = format!("default:{provider_id}");
    let host_id = format!("host:{provider_id}");
    !host_probe_signed_out(probes, kind, &default_id, &host_id, now)
}

fn subscription_unavailable_reason(
    provider: Option<SupportedProvider>,
    signed_out: bool,
) -> Option<&'static str> {
    if signed_out {
        Some("auth_failed")
    } else if is_manual_only(provider) {
        Some("manual_only")
    } else if provider.is_some() {
        None
    } else {
        Some("not_supported")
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
                row.unavailable_reason = subscription_unavailable_reason(
                    SupportedProvider::from_id(provider).ok(),
                    signed_out,
                );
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
                let mut row = entry(provider, id, None, "host");
                row.manual_refresh_allowed = host_manual_refresh_allowed(
                    &probes,
                    SupportedProvider::from_id(provider).ok(),
                    now,
                );
                entries.push(row);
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
        row.unavailable_reason = subscription_unavailable_reason(Some(provider), signed_out);
        row.manual_refresh_allowed = !signed_out && is_manual_only(Some(provider));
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

    fn find_entry<'a>(res: &'a Response, id: &str) -> &'a Entry {
        res.summary
            .entries
            .iter()
            .find(|e| e.account_id == id)
            .unwrap_or_else(|| panic!("missing {id}"))
    }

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
        let find_entry = |id: &str| {
            res.summary
                .entries
                .iter()
                .find(|e| e.account_id == id)
                .unwrap_or_else(|| panic!("missing {id}"))
        };
        assert!(!find_entry("acc-agy-sub").manual_refresh_allowed);
        assert_eq!(
            find_entry("acc-agy-sub").unavailable_reason,
            Some("manual_only")
        );
        assert!(!find_entry("default:claude").manual_refresh_allowed);
        assert_eq!(find_entry("default:claude").unavailable_reason, None);
        assert!(!find_entry("default:codex").manual_refresh_allowed);
        assert_eq!(find_entry("default:codex").unavailable_reason, None);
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
        let agy_cold = find_entry(&cold, "default:agy");
        assert_eq!(agy_cold.source, "host");
        assert_eq!(agy_cold.state, "unknown");
        assert_eq!(agy_cold.validity, "unavailable");
        assert_eq!(agy_cold.unavailable_reason, Some("manual_only"));
        assert!(agy_cold.manual_refresh_allowed);
        let claude_cold = find_entry(&cold, "default:claude");
        assert_eq!(claude_cold.source, "host");
        assert_eq!(claude_cold.state, "unknown");
        assert_eq!(claude_cold.unavailable_reason, None);
        assert!(!claude_cold.manual_refresh_allowed);
        let codex_cold = find_entry(&cold, "default:codex");
        assert_eq!(codex_cold.source, "host");
        assert_eq!(codex_cold.state, "unknown");
        assert_eq!(codex_cold.unavailable_reason, None);
        assert!(!codex_cold.manual_refresh_allowed);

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
        assert!(!agy_auth.manual_refresh_allowed);
        let claude_auth_side = find_entry(&auth_failed, "default:claude");
        assert_eq!(claude_auth_side.unavailable_reason, None);
        assert!(!claude_auth_side.manual_refresh_allowed);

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
        assert!(agy_expired.manual_refresh_allowed);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn manual_refresh_allowed_and_unavailable_reason_contract() {
        let dir = std::env::temp_dir().join(format!(
            "af-usage-summary-contract-{}",
            uuid::Uuid::new_v4()
        ));
        std::fs::create_dir_all(&dir).expect("mkdir");
        let providers = [
            SupportedProvider::Claude,
            SupportedProvider::Codex,
            SupportedProvider::Agy,
        ];
        let window = |provider: &str, account_id: &str, status: &str, used_percent: Option<f64>, stale: bool| {
            RateLimitWindowRecord {
                account_id: account_id.to_string(),
                account_label: None,
                provider: provider.to_string(),
                window_id: "weekly".to_string(),
                label: "weekly".to_string(),
                status: status.to_string(),
                used_percent,
                used_percent_at: None,
                resets_at: None,
                observed_at: "2026-12-06T00:00:00Z".to_string(),
                stale,
                session_id: None,
            }
        };

        for (status, used, stale, expected_validity, expected_reason) in [
            ("ok", Some(37.0), false, "fresh", None),
            ("expired", Some(37.0), false, "expired", None),
            ("ok", Some(37.0), true, "stale", None),
            ("unknown", None, false, "unavailable", Some("fetch_failed")),
        ] {
            let res = response(
                RateLimitsResponse {
                    windows: vec![
                        window("agy", "default:agy", status, used, stale),
                        window("claude", "default:claude", "ok", Some(20.0), false),
                    ],
                    warn_percent: 85,
                    billing: BTreeMap::new(),
                },
                Vec::new(),
                &dir,
                &providers,
            );
            let agy = find_entry(&res, "default:agy");
            assert_eq!(agy.validity, expected_validity);
            assert_eq!(agy.unavailable_reason, expected_reason);
            assert!(agy.manual_refresh_allowed);
            let claude = find_entry(&res, "default:claude");
            assert_eq!(claude.validity, "fresh");
            assert!(!claude.manual_refresh_allowed);
            let encoded = serde_json::to_value(&res).expect("serialize response");
            let agy_json = encoded["summary"]["entries"]
                .as_array()
                .expect("entries")
                .iter()
                .find(|e| e["accountId"] == "default:agy")
                .expect("agy json");
            assert_eq!(agy_json["manualRefreshAllowed"], true);
        }

        let mut probes = BTreeMap::new();
        probes.insert(
            "legacy:agy".to_string(),
            AccountProbeSnapshot::needs_login(None, None, "signed out".to_string()),
        );
        probes.insert(
            "acc-claude-out".to_string(),
            AccountProbeSnapshot::needs_login(None, None, "signed out".to_string()),
        );
        std::fs::write(
            dir.join(crate::provider_secrets_store::PROBE_CACHE_FILE_NAME),
            serde_json::to_string(&probes).expect("serialize probes"),
        )
        .expect("write probes");

        let signed_out_with_window = response(
            RateLimitsResponse {
                windows: vec![window("agy", "default:agy", "ok", Some(37.0), false)],
                warn_percent: 85,
                billing: BTreeMap::new(),
            },
            Vec::new(),
            &dir,
            &providers,
        );
        assert!(!find_entry(&signed_out_with_window, "default:agy").manual_refresh_allowed);

        let accounts = vec![
            UsageAccount {
                id: "acc-agy-sub".to_string(),
                provider: "agy".to_string(),
                label: "AGY Sub".to_string(),
                auth_mode: "subscription_cli".to_string(),
                active: true,
            },
            UsageAccount {
                id: "acc-claude-sub".to_string(),
                provider: "claude".to_string(),
                label: "Claude Sub".to_string(),
                auth_mode: "subscription_cli".to_string(),
                active: true,
            },
            UsageAccount {
                id: "acc-claude-out".to_string(),
                provider: "claude".to_string(),
                label: "Claude Out".to_string(),
                auth_mode: "subscription_cli".to_string(),
                active: true,
            },
            UsageAccount {
                id: "acc-unsupported-sub".to_string(),
                provider: "cursor".to_string(),
                label: "Cursor Sub".to_string(),
                auth_mode: "subscription_cli".to_string(),
                active: true,
            },
            UsageAccount {
                id: "acc-local".to_string(),
                provider: "agy".to_string(),
                label: "Local".to_string(),
                auth_mode: "local_none".to_string(),
                active: true,
            },
        ];
        let account_res = response(
            RateLimitsResponse {
                windows: Vec::new(),
                warn_percent: 85,
                billing: BTreeMap::new(),
            },
            accounts,
            &dir,
            &providers,
        );
        let agy_sub = find_entry(&account_res, "acc-agy-sub");
        assert_eq!(agy_sub.source, "account");
        assert_eq!(agy_sub.unavailable_reason, Some("manual_only"));
        assert!(!agy_sub.manual_refresh_allowed);
        let claude_sub = find_entry(&account_res, "acc-claude-sub");
        assert_eq!(claude_sub.source, "account");
        assert_eq!(claude_sub.unavailable_reason, None);
        assert!(!claude_sub.manual_refresh_allowed);
        let claude_out = find_entry(&account_res, "acc-claude-out");
        assert_eq!(claude_out.source, "account");
        assert_eq!(claude_out.unavailable_reason, Some("auth_failed"));
        assert!(!claude_out.manual_refresh_allowed);
        let unsupported_sub = find_entry(&account_res, "acc-unsupported-sub");
        assert_eq!(unsupported_sub.source, "account");
        assert_eq!(unsupported_sub.unavailable_reason, Some("not_supported"));
        assert!(!unsupported_sub.manual_refresh_allowed);
        let local = find_entry(&account_res, "acc-local");
        assert_eq!(local.state, "unmetered");
        assert_eq!(local.unavailable_reason, Some("not_supported"));
        assert!(!local.manual_refresh_allowed);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn host_probe_resolution_uses_freshest_timestamp_canonical_ties_and_conservative_malformed() {
        let dir = std::env::temp_dir().join(format!(
            "af-usage-summary-host-probe-resolution-{}",
            uuid::Uuid::new_v4()
        ));
        std::fs::create_dir_all(&dir).expect("mkdir");
        let providers = [SupportedProvider::Claude, SupportedProvider::Agy];
        let snap = |auth_state: &str, last_checked_at: &str, login_expires_at: Option<&str>| {
            AccountProbeSnapshot {
                auth_state: auth_state.to_string(),
                last_checked_at: last_checked_at.to_string(),
                login_expires_at: login_expires_at.map(ToString::to_string),
                ..AccountProbeSnapshot::default()
            }
        };
        let eval = |probes: BTreeMap<String, AccountProbeSnapshot>,
                    windows: Vec<RateLimitWindowRecord>| {
            std::fs::write(
                dir.join(crate::provider_secrets_store::PROBE_CACHE_FILE_NAME),
                serde_json::to_string(&probes).expect("serialize probes"),
            )
            .expect("write probes");
            response(
                RateLimitsResponse {
                    windows,
                    warn_percent: 85,
                    billing: BTreeMap::new(),
                },
                Vec::new(),
                &dir,
                &providers,
            )
        };
        let agy_window = || {
            vec![RateLimitWindowRecord {
                account_id: "default:agy".to_string(),
                account_label: None,
                provider: "agy".to_string(),
                window_id: "weekly".to_string(),
                label: "weekly".to_string(),
                status: "ok".to_string(),
                used_percent: Some(37.0),
                used_percent_at: None,
                resets_at: None,
                observed_at: "2026-12-21T00:00:00Z".to_string(),
                stale: false,
                session_id: None,
            }]
        };

        let mut probes = BTreeMap::new();
        probes.insert(
            "legacy:agy".to_string(),
            snap("needs_login", "2026-12-21T00:00:00Z", None),
        );
        probes.insert(
            "default:agy".to_string(),
            snap("ready", "2026-12-21T01:00:00Z", None),
        );
        probes.insert(
            "acc-other-agy".to_string(),
            snap("needs_login", "2026-12-21T02:00:00Z", None),
        );
        probes.insert(
            "default:claude".to_string(),
            snap("needs_login", "2026-12-21T02:00:00Z", None),
        );
        let newer_default = eval(probes.clone(), Vec::new());
        let agy = find_entry(&newer_default, "default:agy");
        assert_eq!(agy.unavailable_reason, Some("manual_only"));
        assert!(agy.manual_refresh_allowed);
        let claude = find_entry(&newer_default, "default:claude");
        assert_eq!(claude.unavailable_reason, Some("auth_failed"));
        assert!(!claude.manual_refresh_allowed);
        let newer_default_window = eval(probes, agy_window());
        assert!(find_entry(&newer_default_window, "default:agy").manual_refresh_allowed);

        let mut probes = BTreeMap::new();
        probes.insert(
            "default:agy".to_string(),
            snap("ready", "2026-12-21T00:00:00Z", None),
        );
        probes.insert(
            "legacy:agy".to_string(),
            snap("needs_login", "2026-12-21T01:00:00Z", None),
        );
        let newer_legacy_logout = eval(probes.clone(), Vec::new());
        let agy = find_entry(&newer_legacy_logout, "default:agy");
        assert_eq!(agy.unavailable_reason, Some("auth_failed"));
        assert!(!agy.manual_refresh_allowed);
        let newer_legacy_window = eval(probes, agy_window());
        assert!(!find_entry(&newer_legacy_window, "default:agy").manual_refresh_allowed);

        let mut probes = BTreeMap::new();
        probes.insert(
            "default:agy".to_string(),
            snap("ready", "2026-12-21T00:00:00Z", None),
        );
        probes.insert(
            "host:agy".to_string(),
            snap("not_connected", "2026-12-21T01:00:00Z", None),
        );
        let newer_host_logout = eval(probes, Vec::new());
        let agy = find_entry(&newer_host_logout, "default:agy");
        assert_eq!(agy.unavailable_reason, Some("auth_failed"));
        assert!(!agy.manual_refresh_allowed);

        let mut probes = BTreeMap::new();
        probes.insert(
            "default:agy".to_string(),
            snap("needs_login", "2026-12-21T00:00:00Z", None),
        );
        probes.insert(
            "host:agy".to_string(),
            snap("ready", "2026-12-21T01:00:00Z", None),
        );
        let newer_host_connected = eval(probes.clone(), Vec::new());
        let agy = find_entry(&newer_host_connected, "default:agy");
        assert_eq!(agy.unavailable_reason, Some("manual_only"));
        assert!(agy.manual_refresh_allowed);
        let newer_host_window = eval(probes, agy_window());
        assert!(find_entry(&newer_host_window, "default:agy").manual_refresh_allowed);

        let mut probes = BTreeMap::new();
        probes.insert(
            "default:agy".to_string(),
            snap("ready", "2026-12-21T00:00:00Z", None),
        );
        probes.insert(
            "legacy:agy".to_string(),
            snap("needs_login", "2026-12-21T09:00:00+09:00", None),
        );
        let tie_default_wins = eval(probes, Vec::new());
        let agy = find_entry(&tie_default_wins, "default:agy");
        assert_eq!(agy.unavailable_reason, Some("manual_only"));
        assert!(agy.manual_refresh_allowed);

        let mut probes = BTreeMap::new();
        probes.insert(
            "default:agy".to_string(),
            snap("needs_login", "2026-12-21T00:00:00Z", None),
        );
        probes.insert(
            "legacy:agy".to_string(),
            snap("ready", "2026-12-21T00:00:00Z", None),
        );
        let tie_default_signed_out = eval(probes, Vec::new());
        let agy = find_entry(&tie_default_signed_out, "default:agy");
        assert_eq!(agy.unavailable_reason, Some("auth_failed"));
        assert!(!agy.manual_refresh_allowed);

        let mut probes = BTreeMap::new();
        probes.insert(
            "host:agy".to_string(),
            snap("ready", "2026-12-21T00:00:00Z", None),
        );
        probes.insert(
            "legacy:agy".to_string(),
            snap("needs_login", "2026-12-21T00:00:00Z", None),
        );
        let tie_host_over_legacy = eval(probes, Vec::new());
        let agy = find_entry(&tie_host_over_legacy, "default:agy");
        assert_eq!(agy.unavailable_reason, Some("manual_only"));
        assert!(agy.manual_refresh_allowed);

        let mut probes = BTreeMap::new();
        probes.insert(
            "legacy:agy".to_string(),
            snap("ready", "2026-12-21T00:00:00Z", None),
        );
        probes.insert(
            "default:agy".to_string(),
            snap("ready", "2026-12-21T01:00:00Z", Some("2020-01-01T00:00:00Z")),
        );
        let expired_newest = eval(probes, Vec::new());
        let agy = find_entry(&expired_newest, "default:agy");
        assert_eq!(agy.unavailable_reason, Some("auth_failed"));
        assert!(!agy.manual_refresh_allowed);

        let mut probes = BTreeMap::new();
        probes.insert(
            "legacy:agy".to_string(),
            snap("ready", "2026-12-21T00:00:00Z", Some("2020-01-01T00:00:00Z")),
        );
        probes.insert(
            "default:agy".to_string(),
            snap("ready", "2026-12-21T01:00:00Z", Some("2099-01-01T00:00:00Z")),
        );
        let refreshed_expiry = eval(probes, Vec::new());
        let agy = find_entry(&refreshed_expiry, "default:agy");
        assert_eq!(agy.unavailable_reason, Some("manual_only"));
        assert!(agy.manual_refresh_allowed);

        for malformed_probes in [
            BTreeMap::from([
                (
                    "default:agy".to_string(),
                    snap("ready", "2026-12-21T01:00:00Z", None),
                ),
                (
                    "legacy:agy".to_string(),
                    snap("needs_login", "not-a-timestamp", None),
                ),
            ]),
            BTreeMap::from([
                ("default:agy".to_string(), snap("ready", "", None)),
                (
                    "legacy:agy".to_string(),
                    snap("needs_login", "2026-12-21T00:00:00Z", None),
                ),
            ]),
            BTreeMap::from([
                (
                    "default:agy".to_string(),
                    snap("needs_login", "corrupt", None),
                ),
                (
                    "legacy:agy".to_string(),
                    snap("ready", "2026-12-21T01:00:00Z", None),
                ),
            ]),
        ] {
            let malformed_res = eval(malformed_probes, Vec::new());
            let agy = find_entry(&malformed_res, "default:agy");
            assert_eq!(agy.unavailable_reason, Some("auth_failed"));
            assert!(!agy.manual_refresh_allowed);
        }

        let mut probes = BTreeMap::new();
        probes.insert(
            "default:agy".to_string(),
            snap("ready", "corrupt", None),
        );
        probes.insert(
            "legacy:agy".to_string(),
            snap("ready", "2026-12-21T01:00:00Z", None),
        );
        probes.insert(
            "default:claude".to_string(),
            snap("ready", "2026-12-21T01:00:00Z", None),
        );
        let malformed_both_ready = eval(probes, Vec::new());
        let agy = find_entry(&malformed_both_ready, "default:agy");
        assert_eq!(agy.unavailable_reason, Some("manual_only"));
        assert!(agy.manual_refresh_allowed);
        let claude = find_entry(&malformed_both_ready, "default:claude");
        assert_eq!(claude.unavailable_reason, None);
        assert!(!claude.manual_refresh_allowed);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
