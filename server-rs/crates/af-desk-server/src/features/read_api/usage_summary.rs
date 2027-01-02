use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;

use af_desk_db::read::UsageAccount;
use af_desk_db::{
    RateLimitWindowRecord, RateLimitsResponse, is_provider_disabled, read_disabled_providers,
};
use af_protocol::{QuotaOrigin, QuotaScope, normalize_provider_key};
use chrono::{DateTime, Utc};
use serde::Serialize;
use sha2::{Digest, Sha256};

use crate::account_auth_runtime::UsageQueryCache;
pub use crate::provider_secrets_store::{AccountProbeSnapshot, read_probes_map};
use crate::providers::{QuotaRefreshPolicy, SupportedProvider};
use crate::quota_summary::{
    EnrichedRateLimitWindow, WindowAccountQuotaMeta, WindowScopeMeta, enrich_windows_with_origin,
    peek_usage_snapshot, summarize_windows_with_optional_meta,
};

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Response {
    #[serde(skip_serializing_if = "Option::is_none")]
    host_id: Option<String>,
    windows: Vec<EnrichedRateLimitWindow>,
    warn_percent: i64,
    billing: BTreeMap<String, String>,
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
    #[serde(skip_serializing_if = "Option::is_none")]
    host_id: Option<String>,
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
    data_source: String,
    fetched_at: Option<String>,
    next_fetch_allowed_at: Option<String>,
    validity: &'static str,
    unavailable_reason: Option<&'static str>,
    manual_refresh_allowed: bool,
    min_interval_seconds: u64,
    limiting_window_id: Option<String>,
    limiting_remaining_percent: Option<f64>,
    limiting_resets_at: Option<String>,
    limiting_used_percent_at: Option<String>,
    earliest_resets_at: Option<String>,
    auth_generation: Option<i64>,
    quota_origin: QuotaOrigin,
    quota_scope: QuotaScope,
    #[serde(skip_serializing_if = "Option::is_none")]
    shared_pool_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    shared_account_count: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    remaining_is_zero: Option<bool>,
}

fn entry(
    host_id: Option<&str>,
    provider: &str,
    id: &str,
    label: Option<String>,
    source: &'static str,
) -> Entry {
    let display_name = SupportedProvider::from_id(provider)
        .map(|kind| kind.descriptor().display_name)
        .unwrap_or(provider);
    let min_interval_seconds =
        crate::account_auth_runtime::UsageQueryCache::min_interval_secs_for_provider(
            provider,
            crate::account_auth_runtime::DEFAULT_USAGE_MIN_INTERVAL_SECS,
        );
    Entry {
        host_id: host_id.map(ToString::to_string),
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
        data_source: "unavailable".to_owned(),
        fetched_at: None,
        next_fetch_allowed_at: None,
        validity: "unavailable",
        unavailable_reason: Some("not_supported"),
        manual_refresh_allowed: false,
        min_interval_seconds,
        limiting_window_id: None,
        limiting_remaining_percent: None,
        limiting_resets_at: None,
        limiting_used_percent_at: None,
        earliest_resets_at: None,
        auth_generation: None,
        quota_origin: QuotaOrigin::Unknown,
        quota_scope: QuotaScope::Unknown,
        shared_pool_id: None,
        shared_account_count: None,
        remaining_is_zero: None,
    }
}

fn format_host_pool_id(host_id: Option<&str>, norm_provider: &str) -> String {
    match host_id {
        Some(hid) => format!("{hid}:{norm_provider}:host"),
        None => format!("{norm_provider}:host"),
    }
}

fn format_subject_pool_id(
    host_id: Option<&str>,
    norm_provider: &str,
    subject: &str,
    org: Option<&str>,
) -> String {
    let mut hasher = Sha256::new();
    hasher.update(norm_provider.as_bytes());
    hasher.update(b"\0");
    hasher.update(subject.as_bytes());
    hasher.update(b"\0");
    hasher.update(org.unwrap_or_default().as_bytes());
    let digest = hasher.finalize();
    let short_hex: String = digest.iter().take(6).map(|b| format!("{b:02x}")).collect();
    match host_id {
        Some(hid) => format!("{hid}:{norm_provider}:pool:{short_hex}"),
        None => format!("{norm_provider}:pool:{short_hex}"),
    }
}

fn verified_subject_pool_key(snapshot: &AccountProbeSnapshot) -> Option<(String, Option<String>)> {
    if snapshot.verification_state.as_deref() != Some("verified") {
        return None;
    }
    let subject = snapshot
        .bound_subject
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())?;
    let observed_subject = snapshot
        .identity_subject
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())?;
    if subject != observed_subject {
        return None;
    }
    if subject.contains('@')
        || crate::providers::claude_auth::is_email_subject(
            subject,
            snapshot.account_email.as_deref(),
        )
        || snapshot.bound_org.as_deref().is_some_and(|org| {
            !org.trim().is_empty() && snapshot.identity_org.as_deref() != Some(org)
        })
    {
        return None;
    }
    let org = snapshot
        .bound_org
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or_else(|| {
            snapshot
                .identity_org
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
        })
        .map(ToString::to_string);
    Some((subject.to_string(), org))
}

fn find_root(parent: &mut [usize], mut x: usize) -> usize {
    while parent[x] != x {
        parent[x] = parent[parent[x]];
        x = parent[x];
    }
    x
}

fn union_nodes(parent: &mut [usize], a: usize, b: usize) {
    let ra = find_root(parent, a);
    let rb = find_root(parent, b);
    if ra != rb {
        if ra < rb {
            parent[rb] = ra;
        } else {
            parent[ra] = rb;
        }
    }
}

fn probe_for_pool_member<'a>(
    probes: &'a BTreeMap<String, AccountProbeSnapshot>,
    provider: &str,
    account_id: &str,
    source_and_iso: &str,
    now: DateTime<Utc>,
) -> Option<&'a AccountProbeSnapshot> {
    if source_and_iso == "host"
        && let Ok(kind) = SupportedProvider::from_id(provider)
    {
        let default_id = format!("default:{}", kind.id());
        let host_id = format!("host:{}", kind.id());
        return resolve_host_probe_snapshot(probes, kind, &default_id, &host_id, now);
    }
    probes.get(account_id)
}

fn resolve_shared_pools_for_accounts(
    members: &[(usize, &str, &str, &str)],
    probes: &BTreeMap<String, AccountProbeSnapshot>,
    host_id: Option<&str>,
) -> HashMap<usize, (String, u32, QuotaScope)> {
    let now = Utc::now();
    let n = members.len();
    let mut parent: Vec<usize> = (0..n).collect();
    let mut is_host_member = vec![false; n];
    let mut host_group_first: HashMap<String, usize> = HashMap::new();
    let mut subject_group_first: HashMap<String, usize> = HashMap::new();
    let mut member_subject_pool_id: Vec<Option<String>> = vec![None; n];

    for (pos, &(idx, provider, account_id, source_and_iso)) in members.iter().enumerate() {
        let norm_provider = normalize_provider_key(provider);
        let probe = probe_for_pool_member(probes, provider, account_id, source_and_iso, now);
        let is_host_source = source_and_iso == "host";
        let is_host_shared_account = source_and_iso == "host_default"
            || probe.and_then(|p| p.isolation_status.as_deref()) == Some("host_shared");
        if is_host_source || is_host_shared_account {
            is_host_member[pos] = source_and_iso != "host";
            let pool_key = format_host_pool_id(host_id, &norm_provider);
            if let Some(&first) = host_group_first.get(&pool_key) {
                union_nodes(&mut parent, first, pos);
            } else {
                host_group_first.insert(pool_key, pos);
            }
        }
        if let Some(snap) = probe
            && let Some((subject, org)) = verified_subject_pool_key(snap)
        {
            let pool_id = format_subject_pool_id(host_id, &norm_provider, &subject, org.as_deref());
            member_subject_pool_id[pos] = Some(pool_id.clone());
            if let Some(&first) = subject_group_first.get(&pool_id) {
                union_nodes(&mut parent, first, pos);
            } else {
                subject_group_first.insert(pool_id, pos);
            }
        }
        let _ = idx;
    }

    let mut components: HashMap<usize, Vec<usize>> = HashMap::new();
    for pos in 0..n {
        let root = find_root(&mut parent, pos);
        components.entry(root).or_default().push(pos);
    }

    let mut out = HashMap::new();
    for comp in components.into_values() {
        let count = comp.len() as u32;
        let has_host_source = comp.iter().any(|&pos| members[pos].3 == "host");
        let has_registered_host_member = comp.iter().any(|&pos| is_host_member[pos]);
        let is_host_pool = has_registered_host_member || (has_host_source && count >= 2);
        if is_host_pool {
            let norm_provider = normalize_provider_key(members[comp[0]].1);
            let pool_id = format_host_pool_id(host_id, &norm_provider);
            for pos in comp {
                out.insert(
                    members[pos].0,
                    (pool_id.clone(), count, QuotaScope::SharedHost),
                );
            }
        } else if count >= 2 {
            let pool_id = comp
                .iter()
                .find_map(|&pos| member_subject_pool_id[pos].clone())
                .unwrap_or_else(|| {
                    let norm_provider = normalize_provider_key(members[comp[0]].1);
                    format_host_pool_id(host_id, &norm_provider)
                });
            for pos in comp {
                out.insert(
                    members[pos].0,
                    (pool_id.clone(), count, QuotaScope::SharedAccountPool),
                );
            }
        }
    }

    out
}

pub(super) fn classify_window_account_meta(
    accounts: &[UsageAccount],
    windows: &[RateLimitWindowRecord],
    dir: &Path,
    host_id: Option<&str>,
) -> HashMap<(String, String), WindowAccountQuotaMeta> {
    let disabled = read_disabled_providers(dir);
    let probes = read_probes_map(dir);
    let mut members: Vec<(usize, &str, &str, &str)> = Vec::new();
    let mut seen: HashSet<(&str, &str)> = HashSet::new();
    for acc in accounts {
        if !acc.active
            || acc.auth_mode == "local_none"
            || acc.auth_mode == "api_key"
            || is_provider_disabled(acc.provider.as_str(), &disabled)
        {
            continue;
        }
        if seen.insert((acc.provider.as_str(), acc.id.as_str())) {
            members.push((
                members.len(),
                acc.provider.as_str(),
                acc.id.as_str(),
                acc.profile_isolation.as_str(),
            ));
        }
    }
    for w in windows {
        if is_provider_disabled(w.provider.as_str(), &disabled) {
            continue;
        }
        let is_host = w.account_id.strip_prefix("default:") == Some(w.provider.as_str())
            || w.account_id.strip_prefix("host:") == Some(w.provider.as_str());
        if is_host && seen.insert((w.provider.as_str(), w.account_id.as_str())) {
            members.push((
                members.len(),
                w.provider.as_str(),
                w.account_id.as_str(),
                "host",
            ));
        }
    }
    let shared_pools = resolve_shared_pools_for_accounts(&members, &probes, host_id);
    let mut out = HashMap::new();
    for &(idx, provider, account_id, _) in &members {
        let (scope, shared_pool_id, shared_pool) =
            if let Some((pool_id, _, scope)) = shared_pools.get(&idx) {
                (*scope, Some(pool_id.clone()), true)
            } else {
                (QuotaScope::Account, None, false)
            };
        out.insert(
            (normalize_provider_key(provider), account_id.to_string()),
            WindowAccountQuotaMeta {
                scope,
                shared_pool_id,
                shared_pool,
            },
        );
    }
    out
}

fn classify_entry_quota(
    entries: &mut [Entry],
    accounts: &[UsageAccount],
    probes: &BTreeMap<String, AccountProbeSnapshot>,
    host_id: Option<&str>,
) -> HashMap<(String, String), WindowAccountQuotaMeta> {
    let account_isolation: HashMap<(&str, &str), &str> = accounts
        .iter()
        .map(|acc| {
            (
                (acc.provider.as_str(), acc.id.as_str()),
                acc.profile_isolation.as_str(),
            )
        })
        .collect();

    let members: Vec<(usize, &str, &str, &str)> = entries
        .iter()
        .enumerate()
        .filter_map(|(idx, row)| {
            if row.state == "unmetered" {
                return None;
            }
            let kind = if row.source == af_protocol::providers::AccountSource::HostLogin.as_str() {
                "host"
            } else {
                account_isolation
                    .get(&(row.provider.as_str(), row.account_id.as_str()))
                    .copied()
                    .unwrap_or("")
            };
            Some((idx, row.provider.as_str(), row.account_id.as_str(), kind))
        })
        .collect();

    let dense_members: Vec<(usize, &str, &str, &str)> = members
        .iter()
        .enumerate()
        .map(|(dense_idx, &(_, provider, account_id, kind))| {
            (dense_idx, provider, account_id, kind)
        })
        .collect();
    let shared_dense = resolve_shared_pools_for_accounts(&dense_members, probes, host_id);
    let mut shared_map: HashMap<usize, (String, u32, QuotaScope)> = HashMap::new();
    let mut pool_has_fresh_measurement: HashMap<String, bool> = HashMap::new();
    for (dense_idx, (pool_id, count, scope)) in shared_dense {
        let entry_idx = members[dense_idx].0;
        let row = &entries[entry_idx];
        let is_fresh_measured = row.validity == "fresh" && row.limiting_remaining_percent.is_some();
        if is_fresh_measured {
            pool_has_fresh_measurement.insert(pool_id.clone(), true);
        }
        shared_map.insert(entry_idx, (pool_id, count, scope));
    }

    let mut window_account_meta = HashMap::new();
    for (idx, row) in entries.iter_mut().enumerate() {
        let remaining_is_zero = if row.validity == "fresh" {
            row.limiting_remaining_percent.map(|rem| rem == 0.0)
        } else {
            None
        };
        row.remaining_is_zero = remaining_is_zero;

        let (origin, scope, shared_pool_id, shared_account_count, shared_pool) =
            if let Some((pool_id, count, scope)) = shared_map.remove(&idx) {
                let has_fresh = pool_has_fresh_measurement
                    .get(&pool_id)
                    .copied()
                    .unwrap_or(false);
                let origin = if row.validity == "fresh" && remaining_is_zero == Some(true) {
                    QuotaOrigin::Zero
                } else if matches!(row.validity, "stale" | "expired") {
                    QuotaOrigin::Stale
                } else if has_fresh {
                    QuotaOrigin::Shared
                } else {
                    QuotaOrigin::Unknown
                };
                (origin, scope, Some(pool_id), Some(count), true)
            } else if row.state == "unmetered" || row.unavailable_reason == Some("not_supported") {
                (QuotaOrigin::Unknown, QuotaScope::Unknown, None, None, false)
            } else if matches!(row.validity, "stale" | "expired") {
                (QuotaOrigin::Stale, QuotaScope::Account, None, None, false)
            } else if row.validity == "fresh" && remaining_is_zero == Some(true) {
                (QuotaOrigin::Zero, QuotaScope::Account, None, None, false)
            } else if row.validity == "fresh" && row.limiting_remaining_percent.is_some() {
                (
                    QuotaOrigin::Measured,
                    QuotaScope::Account,
                    None,
                    None,
                    false,
                )
            } else {
                (QuotaOrigin::Unknown, QuotaScope::Account, None, None, false)
            };

        row.quota_origin = origin;
        row.quota_scope = scope;
        row.shared_pool_id = shared_pool_id.clone();
        row.shared_account_count = shared_account_count;

        window_account_meta.insert(
            (
                normalize_provider_key(&row.provider),
                row.account_id.clone(),
            ),
            WindowAccountQuotaMeta {
                scope,
                shared_pool_id,
                shared_pool,
            },
        );
    }

    window_account_meta
}

fn passed(raw: &str, now: DateTime<Utc>) -> bool {
    !DateTime::parse_from_rfc3339(raw).is_ok_and(|at| at > now)
}

fn snapshot_signed_out(snapshot: &AccountProbeSnapshot, now: DateTime<Utc>) -> bool {
    matches!(
        snapshot.auth_state.as_str(),
        "needs_login" | "not_connected"
    ) || snapshot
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

pub(super) fn host_probe_signed_out(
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

fn apply_summary(
    row: &mut Entry,
    windows: &[RateLimitWindowRecord],
    window_meta: Option<&HashMap<(String, String, String), WindowScopeMeta>>,
    now: DateTime<Utc>,
    expected_auth_generation: Option<i64>,
) {
    let summary = summarize_windows_with_optional_meta(
        windows,
        window_meta,
        now,
        expected_auth_generation,
        None,
    );
    row.state = summary.state;
    row.remaining_percent = summary
        .limiting
        .limiting_remaining_percent
        .map(|v| v.round().clamp(0.0, 100.0) as u8);
    row.observed_at = summary.observed_at;
    row.resets_at = summary.limiting.limiting_resets_at.clone();
    row.window_id = summary.limiting.limiting_window_id.clone();
    if let Some(src) = summary.primary_data_source {
        row.data_source = src.to_owned();
    }
    row.validity = summary.validity;
    if summary.unavailable_reason.is_some()
        || (summary.has_active_window && summary.validity != "unavailable")
        || matches!(summary.state, "expired" | "stale")
    {
        row.unavailable_reason = summary.unavailable_reason;
    }
    row.limiting_window_id = summary.limiting.limiting_window_id;
    row.limiting_remaining_percent = summary.limiting.limiting_remaining_percent;
    row.limiting_resets_at = summary.limiting.limiting_resets_at;
    row.limiting_used_percent_at = summary.limiting.limiting_used_percent_at;
    row.earliest_resets_at = summary.limiting.earliest_resets_at;
    if summary.limiting.auth_generation.is_some() {
        row.auth_generation = summary.limiting.auth_generation;
    }
}

pub(super) struct SummaryRequest<'a> {
    pub host_id: Option<&'a str>,
    pub limits: RateLimitsResponse,
    pub accounts: Vec<UsageAccount>,
    pub dir: &'a Path,
    pub host_providers: &'a [SupportedProvider],
    pub usage_cache: Option<&'a UsageQueryCache>,
    pub window_meta: Option<&'a HashMap<(String, String, String), WindowScopeMeta>>,
    pub account_generations: &'a HashMap<String, (String, i64)>,
}

#[cfg(test)]
pub(super) fn response(
    limits: RateLimitsResponse,
    accounts: Vec<UsageAccount>,
    dir: &Path,
    host_providers: &[SupportedProvider],
) -> Response {
    let account_generations = HashMap::new();
    build_summary_response(SummaryRequest {
        host_id: None,
        limits,
        accounts,
        dir,
        host_providers,
        usage_cache: None,
        window_meta: None,
        account_generations: &account_generations,
    })
}

pub(super) fn response_with_cache(input: SummaryRequest<'_>) -> Response {
    build_summary_response(input)
}

fn build_summary_response(input: SummaryRequest<'_>) -> Response {
    let SummaryRequest {
        host_id,
        limits,
        accounts,
        dir,
        host_providers,
        usage_cache,
        window_meta,
        account_generations,
    } = input;
    let normalized_host_id = host_id.map(str::trim).filter(|s| !s.is_empty());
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
        let mut row = entry(
            normalized_host_id,
            provider,
            id,
            label,
            af_protocol::providers::AccountSource::Registered.as_str(),
        );
        row.auth_generation = account_generations
            .get(id)
            .filter(|(p, _)| p == &normalize_provider_key(provider))
            .map(|(_, g)| *g);
        match account.auth_mode.as_str() {
            "local_none" => {
                row.state = "unmetered";
                row.data_source = "local_ledger".to_owned();
                row.unavailable_reason = Some("not_supported");
            }
            "subscription_cli" => {
                let signed_out = probe_signed_out(&probes, id, now);
                row.unavailable_reason = subscription_unavailable_reason(
                    SupportedProvider::from_id(provider).ok(),
                    signed_out,
                );
                let kind = SupportedProvider::from_id(provider).ok();
                let can_probe =
                    kind.is_some_and(|p| p.account_capabilities().per_account_usage_source);
                row.manual_refresh_allowed = !signed_out && can_probe && is_manual_only(kind);
                if !signed_out
                    && row.auth_generation.is_some_and(|generation| {
                        !can_probe
                            || !crate::quota_summary::quota_identity_matches(
                                probes.get(id),
                                generation,
                                account.profile_isolation == "isolated_dir",
                                now,
                            )
                    })
                {
                    row.unavailable_reason = Some("identity_unverified");
                } else if !signed_out {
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

    let mut windows_by_entry: BTreeMap<usize, Vec<RateLimitWindowRecord>> = BTreeMap::new();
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
                let mut row = entry(
                    normalized_host_id,
                    provider,
                    id,
                    None,
                    af_protocol::providers::AccountSource::HostLogin.as_str(),
                );
                row.auth_generation = Some(0);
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
            windows_by_entry.entry(i).or_default().push(w.clone());
        }
    }

    for (i, group) in windows_by_entry {
        let expected_gen = entries[i].auth_generation;
        apply_summary(&mut entries[i], &group, window_meta, now, expected_gen);
    }

    for &provider in host_providers {
        let provider_id = provider.id();
        if is_provider_disabled(provider_id, &disabled) || account_providers.contains(&provider) {
            continue;
        }
        let default_id = format!("default:{provider_id}");
        let host_id_key = format!("host:{provider_id}");
        if reserved.contains(default_id.as_str())
            || reserved.contains(host_id_key.as_str())
            || index.contains_key(&(provider_id, default_id.as_str()))
            || index.contains_key(&(provider_id, host_id_key.as_str()))
        {
            continue;
        }
        let mut row = entry(
            normalized_host_id,
            provider_id,
            &default_id,
            None,
            af_protocol::providers::AccountSource::HostLogin.as_str(),
        );
        row.auth_generation = Some(0);
        let signed_out = host_probe_signed_out(&probes, provider, &default_id, &host_id_key, now);
        row.unavailable_reason = subscription_unavailable_reason(Some(provider), signed_out);
        row.manual_refresh_allowed = !signed_out && is_manual_only(Some(provider));
        entries.push(row);
    }

    if let Some(cache) = usage_cache {
        for row in &mut entries {
            if !matches!(
                row.unavailable_reason,
                Some("identity_unverified" | "auth_failed")
            ) && let Some(auth_gen) = row.auth_generation
                && let Some(snap) = peek_usage_snapshot(
                    cache,
                    dir,
                    &row.provider,
                    &row.account_id,
                    auth_gen,
                    probes
                        .get(&row.account_id)
                        .and_then(|p| p.bound_org.clone()),
                )
            {
                row.fetched_at = snap.fetched_at;
                row.next_fetch_allowed_at = snap.next_fetch_allowed_at;
                if row.data_source == "unavailable" && snap.data_source != "unavailable" {
                    row.data_source = snap.data_source;
                }
            }
        }
    }

    let window_account_meta =
        classify_entry_quota(&mut entries, &accounts, &probes, normalized_host_id);
    let enriched_windows = match window_meta {
        Some(meta) => enrich_windows_with_origin(
            limits.windows,
            meta,
            normalized_host_id,
            &window_account_meta,
        ),
        None => enrich_windows_with_origin(
            limits.windows,
            &HashMap::new(),
            normalized_host_id,
            &window_account_meta,
        ),
    };
    Response {
        host_id: normalized_host_id.map(ToString::to_string),
        windows: enriched_windows,
        warn_percent: limits.warn_percent,
        billing: limits.billing,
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
                profile_isolation: "host_default".to_string(),
                active: true,
            },
            UsageAccount {
                id: "acc-codex-api".to_string(),
                provider: "codex".to_string(),
                label: "Codex API".to_string(),
                auth_mode: "api_key".to_string(),
                profile_isolation: "host_default".to_string(),
                active: true,
            },
            UsageAccount {
                id: "acc-agy-sub".to_string(),
                provider: "agy".to_string(),
                label: "Team AGY".to_string(),
                auth_mode: "subscription_cli".to_string(),
                profile_isolation: "isolated_dir".to_string(),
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
                    window_minutes: None,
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
        let window = |provider: &str,
                      account_id: &str,
                      status: &str,
                      used_percent: Option<f64>,
                      stale: bool| {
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
                window_minutes: None,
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
                profile_isolation: "isolated_dir".to_string(),
                active: true,
            },
            UsageAccount {
                id: "acc-claude-sub".to_string(),
                provider: "claude".to_string(),
                label: "Claude Sub".to_string(),
                auth_mode: "subscription_cli".to_string(),
                profile_isolation: "isolated_dir".to_string(),
                active: true,
            },
            UsageAccount {
                id: "acc-claude-out".to_string(),
                provider: "claude".to_string(),
                label: "Claude Out".to_string(),
                auth_mode: "subscription_cli".to_string(),
                profile_isolation: "isolated_dir".to_string(),
                active: true,
            },
            UsageAccount {
                id: "acc-unsupported-sub".to_string(),
                provider: "cursor".to_string(),
                label: "Cursor Sub".to_string(),
                auth_mode: "subscription_cli".to_string(),
                profile_isolation: "isolated_dir".to_string(),
                active: true,
            },
            UsageAccount {
                id: "acc-local".to_string(),
                provider: "agy".to_string(),
                label: "Local".to_string(),
                auth_mode: "local_none".to_string(),
                profile_isolation: "host_default".to_string(),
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
                window_minutes: None,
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
            snap(
                "ready",
                "2026-12-21T01:00:00Z",
                Some("2020-01-01T00:00:00Z"),
            ),
        );
        let expired_newest = eval(probes, Vec::new());
        let agy = find_entry(&expired_newest, "default:agy");
        assert_eq!(agy.unavailable_reason, Some("auth_failed"));
        assert!(!agy.manual_refresh_allowed);

        let mut probes = BTreeMap::new();
        probes.insert(
            "legacy:agy".to_string(),
            snap(
                "ready",
                "2026-12-21T00:00:00Z",
                Some("2020-01-01T00:00:00Z"),
            ),
        );
        probes.insert(
            "default:agy".to_string(),
            snap(
                "ready",
                "2026-12-21T01:00:00Z",
                Some("2099-01-01T00:00:00Z"),
            ),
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
        probes.insert("default:agy".to_string(), snap("ready", "corrupt", None));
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

    #[test]
    fn summary_distinguishes_observed_measured_and_fetched_timestamps_and_fractional_limits() {
        let dir =
            std::env::temp_dir().join(format!("af-usage-summary-paired-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).expect("mkdir");
        let now = Utc::now();
        let reset_5h = (now + chrono::TimeDelta::hours(4)).to_rfc3339();
        let reset_weekly = (now + chrono::TimeDelta::hours(12)).to_rfc3339();
        let observed = (now - chrono::TimeDelta::minutes(1)).to_rfc3339();
        let measured = (now - chrono::TimeDelta::minutes(7)).to_rfc3339();
        let limits = RateLimitsResponse {
            windows: vec![
                RateLimitWindowRecord {
                    account_id: "acc-codex-1".to_string(),
                    account_label: None,
                    provider: "codex".to_string(),
                    window_id: "5h".to_string(),
                    label: "5h".to_string(),
                    status: "ok".to_string(),
                    used_percent: Some(20.0),
                    used_percent_at: Some(measured.clone()),
                    resets_at: Some(reset_5h.clone()),
                    window_minutes: None,
                    observed_at: observed.clone(),
                    stale: false,
                    session_id: None,
                },
                RateLimitWindowRecord {
                    account_id: "acc-codex-1".to_string(),
                    account_label: None,
                    provider: "codex".to_string(),
                    window_id: "weekly".to_string(),
                    label: "weekly".to_string(),
                    status: "warning".to_string(),
                    used_percent: Some(85.6),
                    used_percent_at: Some(measured.clone()),
                    resets_at: Some(reset_weekly.clone()),
                    window_minutes: None,
                    observed_at: observed.clone(),
                    stale: false,
                    session_id: None,
                },
            ],
            warn_percent: 85,
            billing: BTreeMap::new(),
        };
        let accounts = vec![UsageAccount {
            id: "acc-codex-1".to_string(),
            provider: "codex".to_string(),
            label: "Work".to_string(),
            auth_mode: "subscription_cli".to_string(),
            profile_isolation: "isolated_dir".to_string(),
            active: true,
        }];
        let res = response(limits, accounts, &dir, &[]);
        let row = find_entry(&res, "acc-codex-1");
        assert_eq!(row.state, "available");
        assert_eq!(row.validity, "fresh");
        assert_eq!(row.window_id.as_deref(), Some("weekly"));
        assert_eq!(row.limiting_window_id.as_deref(), Some("weekly"));
        assert_eq!(row.remaining_percent, Some(14));
        assert!((row.limiting_remaining_percent.unwrap() - 14.4).abs() < 1e-9);
        assert_eq!(row.resets_at.as_deref(), Some(reset_weekly.as_str()));
        assert_eq!(
            row.limiting_resets_at.as_deref(),
            Some(reset_weekly.as_str())
        );
        assert_eq!(row.earliest_resets_at.as_deref(), Some(reset_5h.as_str()));
        assert_eq!(row.observed_at.as_deref(), Some(observed.as_str()));
        assert_eq!(
            row.limiting_used_percent_at.as_deref(),
            Some(measured.as_str())
        );
        assert_eq!(row.fetched_at, None);
        assert_eq!(row.next_fetch_allowed_at, None);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn usage_limits_response_serializes_window_minutes_only_when_present() {
        let dir = std::env::temp_dir().join(format!(
            "af-usage-window-minutes-{}",
            chrono::Utc::now().timestamp_nanos_opt().unwrap_or(0)
        ));
        let _ = std::fs::create_dir_all(&dir);
        let now = Utc::now().to_rfc3339();
        let limits = RateLimitsResponse {
            windows: vec![
                RateLimitWindowRecord {
                    account_id: "default:codex".to_string(),
                    account_label: None,
                    provider: "codex".to_string(),
                    window_id: "5h".to_string(),
                    label: "5h".to_string(),
                    status: "ok".to_string(),
                    used_percent: Some(25.0),
                    used_percent_at: Some(now.clone()),
                    resets_at: None,
                    window_minutes: Some(300),
                    observed_at: now.clone(),
                    stale: false,
                    session_id: None,
                },
                RateLimitWindowRecord {
                    account_id: "default:agy".to_string(),
                    account_label: None,
                    provider: "agy".to_string(),
                    window_id: "weekly".to_string(),
                    label: "weekly".to_string(),
                    status: "ok".to_string(),
                    used_percent: Some(10.0),
                    used_percent_at: Some(now.clone()),
                    resets_at: None,
                    window_minutes: None,
                    observed_at: now,
                    stale: false,
                    session_id: None,
                },
            ],
            warn_percent: 85,
            billing: BTreeMap::new(),
        };
        let res = response(limits, Vec::new(), &dir, &[]);
        let json = serde_json::to_value(&res).expect("serialize response");
        let windows = json["windows"].as_array().expect("windows array");
        let codex = windows
            .iter()
            .find(|w| w["provider"] == "codex")
            .expect("codex window");
        assert_eq!(codex["windowMinutes"], 300);
        let agy = windows
            .iter()
            .find(|w| w["provider"] == "agy")
            .expect("agy window");
        assert!(agy.get("windowMinutes").is_none());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn quota_origin_distinguishes_measured_shared_unknown_stale_and_zero_without_splitting() {
        let dir =
            std::env::temp_dir().join(format!("af-usage-quota-origin-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).expect("mkdir");
        let now = Utc::now();
        let future_reset = (now + chrono::TimeDelta::hours(4)).to_rfc3339();
        let observed = (now - chrono::TimeDelta::minutes(1)).to_rfc3339();

        let shared_probe = |subject: &str, org: &str, iso: &str| AccountProbeSnapshot {
            auth_generation: Some(1),
            identity_source: Some("official_cli".into()),
            auth_state: "ready".to_string(),
            verification_state: Some("verified".to_string()),
            isolation_status: Some(iso.to_string()),
            identity_subject: Some(subject.to_string()),
            identity_org: Some(org.to_string()),
            bound_subject: Some(subject.to_string()),
            bound_org: Some(org.to_string()),
            last_checked_at: observed.clone(),
            ..AccountProbeSnapshot::default()
        };
        let mut probes = BTreeMap::new();
        for id in [
            "acc-acme-low",
            "acc-acme-zero",
            "acc-acme-stale",
            "acc-acme-synth",
        ] {
            probes.insert(
                id.to_owned(),
                shared_probe(id, "org-acme", "isolated_verified"),
            );
        }
        assert!(
            super::verified_subject_pool_key(&shared_probe(
                "same@example.com",
                "org-acme",
                "isolated_verified"
            ))
            .is_none()
        );
        let email_hash = format!("{:x}", Sha256::digest(b"email:same@example.com"));
        let mut fallback = shared_probe(&email_hash, "org-acme", "isolated_verified");
        fallback.account_email = Some("Same@Example.com".into());
        assert!(super::verified_subject_pool_key(&fallback).is_none());
        probes.insert(
            "acc-codex-host".to_string(),
            shared_probe("sub-host", "org-1", "host_shared"),
        );
        probes.insert(
            "acc-acme-pool-a".to_string(),
            shared_probe("secret-user-id", "org-acme", "isolated_verified"),
        );
        probes.insert(
            "acc-acme-pool-b".to_string(),
            shared_probe("secret-user-id", "org-acme", "isolated_verified"),
        );
        std::fs::write(
            dir.join(crate::provider_secrets_store::PROBE_CACHE_FILE_NAME),
            serde_json::to_string(&probes).expect("serialize probes"),
        )
        .expect("write probes");

        let mk_win =
            |provider: &str, account_id: &str, status: &str, used: Option<f64>, stale: bool| {
                RateLimitWindowRecord {
                    account_id: account_id.to_string(),
                    account_label: None,
                    provider: provider.to_string(),
                    window_id: "weekly".to_string(),
                    label: "weekly".to_string(),
                    status: status.to_string(),
                    used_percent: used,
                    used_percent_at: used.map(|_| observed.clone()),
                    resets_at: Some(future_reset.clone()),
                    window_minutes: Some(10080),
                    observed_at: observed.clone(),
                    stale,
                    session_id: None,
                }
            };

        let limits = RateLimitsResponse {
            windows: vec![
                mk_win("codex", "default:codex", "ok", Some(20.0), false),
                mk_win("claude", "acc-acme-low", "warning", Some(99.6), false),
                mk_win("claude", "acc-acme-zero", "limited", Some(100.0), false),
                mk_win("claude", "acc-acme-stale", "stale", Some(40.0), true),
                mk_win("claude", "acc-acme-synth", "ok", Some(10.0), false),
                mk_win("claude", "acc-acme-pool-a", "ok", Some(30.0), false),
            ],
            warn_percent: 85,
            billing: BTreeMap::new(),
        };
        let accounts = vec![
            UsageAccount {
                id: "acc-codex-host".to_string(),
                provider: "codex".to_string(),
                label: "Host Alias".to_string(),
                auth_mode: "subscription_cli".to_string(),
                profile_isolation: "host_default".to_string(),
                active: true,
            },
            UsageAccount {
                id: "acc-acme-low".to_string(),
                provider: "claude".to_string(),
                label: "Low".to_string(),
                auth_mode: "subscription_cli".to_string(),
                profile_isolation: "isolated_dir".to_string(),
                active: true,
            },
            UsageAccount {
                id: "acc-acme-zero".to_string(),
                provider: "claude".to_string(),
                label: "Zero".to_string(),
                auth_mode: "subscription_cli".to_string(),
                profile_isolation: "isolated_dir".to_string(),
                active: true,
            },
            UsageAccount {
                id: "acc-acme-stale".to_string(),
                provider: "claude".to_string(),
                label: "Stale".to_string(),
                auth_mode: "subscription_cli".to_string(),
                profile_isolation: "isolated_dir".to_string(),
                active: true,
            },
            UsageAccount {
                id: "acc-acme-synth".to_string(),
                provider: "claude".to_string(),
                label: "Synthetic".to_string(),
                auth_mode: "subscription_cli".to_string(),
                profile_isolation: "isolated_dir".to_string(),
                active: true,
            },
            UsageAccount {
                id: "acc-acme-pool-a".to_string(),
                provider: "claude".to_string(),
                label: "Pool A".to_string(),
                auth_mode: "subscription_cli".to_string(),
                profile_isolation: "isolated_dir".to_string(),
                active: true,
            },
            UsageAccount {
                id: "acc-acme-pool-b".to_string(),
                provider: "claude".to_string(),
                label: "Pool B".to_string(),
                auth_mode: "subscription_cli".to_string(),
                profile_isolation: "isolated_dir".to_string(),
                active: true,
            },
        ];

        let mut window_meta = HashMap::new();
        for (prov, acc, src, auth_gen) in [
            (
                "codex",
                "default:codex",
                af_protocol::RateLimitObservationSource::OfficialCli,
                0,
            ),
            (
                "claude",
                "acc-acme-low",
                af_protocol::RateLimitObservationSource::RateLimitHeader,
                1,
            ),
            (
                "claude",
                "acc-acme-zero",
                af_protocol::RateLimitObservationSource::RateLimitHeader,
                1,
            ),
            (
                "claude",
                "acc-acme-stale",
                af_protocol::RateLimitObservationSource::RateLimitHeader,
                1,
            ),
            (
                "claude",
                "acc-acme-synth",
                af_protocol::RateLimitObservationSource::Synthetic,
                1,
            ),
            (
                "claude",
                "acc-acme-pool-a",
                af_protocol::RateLimitObservationSource::OfficialCli,
                1,
            ),
        ] {
            window_meta.insert(
                (prov.to_string(), acc.to_string(), "weekly".to_string()),
                WindowScopeMeta {
                    auth_generation: auth_gen,
                    observation_source: src,
                    observed_at: observed.clone(),
                },
            );
        }
        let mut account_generations = HashMap::new();
        for acc in &accounts {
            account_generations.insert(acc.id.clone(), (acc.provider.clone(), 1));
        }

        let res = response_with_cache(SummaryRequest {
            host_id: Some("mac-studio-1"),
            limits,
            accounts,
            dir: &dir,
            host_providers: &[],
            usage_cache: None,
            window_meta: Some(&window_meta),
            account_generations: &account_generations,
        });

        assert_eq!(res.host_id.as_deref(), Some("mac-studio-1"));

        let low = find_entry(&res, "acc-acme-low");
        assert_eq!(low.host_id.as_deref(), Some("mac-studio-1"));
        assert_eq!(low.quota_origin, QuotaOrigin::Measured);
        assert_eq!(low.quota_scope, QuotaScope::Account);
        assert_eq!(low.remaining_percent, Some(0));
        assert!((low.limiting_remaining_percent.unwrap() - 0.4).abs() < 1e-9);
        assert_eq!(low.remaining_is_zero, Some(false));

        let zero = find_entry(&res, "acc-acme-zero");
        assert_eq!(zero.quota_origin, QuotaOrigin::Zero);
        assert_eq!(zero.quota_scope, QuotaScope::Account);
        assert_eq!(zero.remaining_percent, Some(0));
        assert_eq!(zero.limiting_remaining_percent, Some(0.0));
        assert_eq!(zero.remaining_is_zero, Some(true));

        let stale = find_entry(&res, "acc-acme-stale");
        assert_eq!(stale.quota_origin, QuotaOrigin::Stale);
        assert_eq!(stale.validity, "stale");
        assert_eq!(stale.limiting_remaining_percent, None);
        assert_eq!(stale.remaining_is_zero, None);

        let synth = find_entry(&res, "acc-acme-synth");
        assert_eq!(synth.quota_origin, QuotaOrigin::Unknown);
        assert_eq!(synth.validity, "unavailable");
        assert_eq!(synth.limiting_remaining_percent, None);
        assert_eq!(synth.remaining_is_zero, None);

        let codex_default = find_entry(&res, "default:codex");
        let codex_host_acc = find_entry(&res, "acc-codex-host");
        assert_eq!(codex_default.quota_origin, QuotaOrigin::Shared);
        assert_eq!(codex_default.quota_scope, QuotaScope::SharedHost);
        assert_eq!(
            codex_default.shared_pool_id.as_deref(),
            Some("mac-studio-1:codex:host")
        );
        assert_eq!(codex_default.shared_account_count, Some(2));
        assert_eq!(codex_default.limiting_remaining_percent, Some(80.0));
        assert_eq!(codex_host_acc.quota_origin, QuotaOrigin::Shared);
        assert_eq!(codex_host_acc.quota_scope, QuotaScope::SharedHost);
        assert_eq!(codex_host_acc.shared_pool_id, codex_default.shared_pool_id);
        assert_eq!(codex_host_acc.shared_account_count, Some(2));
        assert_eq!(codex_host_acc.limiting_remaining_percent, None);

        let pool_a = find_entry(&res, "acc-acme-pool-a");
        let pool_b = find_entry(&res, "acc-acme-pool-b");
        assert_eq!(pool_a.quota_origin, QuotaOrigin::Shared);
        assert_eq!(pool_a.quota_scope, QuotaScope::SharedAccountPool);
        assert_eq!(pool_b.quota_origin, QuotaOrigin::Shared);
        assert_eq!(pool_b.quota_scope, QuotaScope::SharedAccountPool);
        assert_eq!(pool_a.shared_pool_id, pool_b.shared_pool_id);
        assert_eq!(pool_a.shared_account_count, Some(2));
        assert_eq!(pool_a.limiting_remaining_percent, Some(70.0));
        assert_eq!(pool_b.limiting_remaining_percent, None);
        let pool_id = pool_a.shared_pool_id.as_deref().expect("pool id");
        assert!(!pool_id.contains("secret-user"), "{pool_id}");
        assert!(
            pool_id.starts_with("mac-studio-1:claude:pool:"),
            "{pool_id}"
        );

        let encoded = serde_json::to_value(&res).expect("serialize");
        let windows = encoded["windows"].as_array().expect("windows");
        let codex_win = windows
            .iter()
            .find(|w| w["accountId"] == "default:codex")
            .expect("codex window");
        assert_eq!(codex_win["hostId"], "mac-studio-1");
        assert_eq!(codex_win["quotaOrigin"], "shared");
        assert_eq!(codex_win["quotaScope"], "shared_host");
        assert_eq!(codex_win["sharedPoolId"], "mac-studio-1:codex:host");
        let low_win = windows
            .iter()
            .find(|w| w["accountId"] == "acc-acme-low")
            .expect("low window");
        assert_eq!(low_win["quotaOrigin"], "measured");
        assert_eq!(low_win["remainingIsZero"], false);
        let zero_win = windows
            .iter()
            .find(|w| w["accountId"] == "acc-acme-zero")
            .expect("zero window");
        assert_eq!(zero_win["quotaOrigin"], "zero");
        assert_eq!(zero_win["remainingIsZero"], true);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn shared_pool_merges_host_and_isolated_same_subject_handles_empty_org_stale_and_disabled() {
        let dir =
            std::env::temp_dir().join(format!("af-usage-pool-merge-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).expect("mkdir");
        let now = Utc::now();
        let future_reset = (now + chrono::TimeDelta::hours(4)).to_rfc3339();
        let observed = (now - chrono::TimeDelta::minutes(1)).to_rfc3339();
        let probe = |subject: &str, bound_org: Option<&str>, id_org: Option<&str>, iso: &str| {
            AccountProbeSnapshot {
                auth_state: "ready".to_string(),
                verification_state: Some("verified".to_string()),
                isolation_status: Some(iso.to_string()),
                identity_subject: Some(subject.to_string()),
                identity_org: id_org.map(ToString::to_string),
                bound_subject: Some(subject.to_string()),
                bound_org: bound_org.map(ToString::to_string),
                last_checked_at: observed.clone(),
                ..AccountProbeSnapshot::default()
            }
        };
        let probes = BTreeMap::from([
            (
                "default:codex".to_string(),
                probe("shared-sub", Some(""), Some("org-x"), "host_shared"),
            ),
            (
                "acc-iso-1".to_string(),
                probe(
                    "shared-sub",
                    Some("org-x"),
                    Some("org-x"),
                    "isolated_verified",
                ),
            ),
            (
                "acc-iso-2".to_string(),
                probe("shared-sub", Some(""), Some("org-x"), "isolated_verified"),
            ),
            (
                "acc-off-1".to_string(),
                probe(
                    "off-sub",
                    Some("org-off"),
                    Some("org-off"),
                    "isolated_verified",
                ),
            ),
            (
                "acc-off-2".to_string(),
                probe(
                    "off-sub",
                    Some("org-off"),
                    Some("org-off"),
                    "isolated_verified",
                ),
            ),
        ]);
        std::fs::write(
            dir.join(crate::provider_secrets_store::PROBE_CACHE_FILE_NAME),
            serde_json::to_string(&probes).expect("serialize probes"),
        )
        .expect("write probes");
        std::fs::write(
            dir.join("settings.json"),
            r#"{"providers":{"disabled":["claude"]}}"#,
        )
        .expect("write settings");

        let mk_win =
            |provider: &str, account_id: &str, status: &str, used: Option<f64>, stale: bool| {
                RateLimitWindowRecord {
                    account_id: account_id.to_string(),
                    account_label: None,
                    provider: provider.to_string(),
                    window_id: "weekly".to_string(),
                    label: "weekly".to_string(),
                    status: status.to_string(),
                    used_percent: used,
                    used_percent_at: used.map(|_| observed.clone()),
                    resets_at: Some(future_reset.clone()),
                    window_minutes: None,
                    observed_at: observed.clone(),
                    stale,
                    session_id: None,
                }
            };

        let mk_accounts = || {
            vec![
                UsageAccount {
                    id: "acc-iso-1".to_string(),
                    provider: "codex".to_string(),
                    label: "Iso 1".to_string(),
                    auth_mode: "subscription_cli".to_string(),
                    profile_isolation: "isolated_dir".to_string(),
                    active: true,
                },
                UsageAccount {
                    id: "acc-iso-2".to_string(),
                    provider: "codex".to_string(),
                    label: "Iso 2".to_string(),
                    auth_mode: "subscription_cli".to_string(),
                    profile_isolation: "isolated_dir".to_string(),
                    active: true,
                },
                UsageAccount {
                    id: "acc-off-1".to_string(),
                    provider: "claude".to_string(),
                    label: "Off 1".to_string(),
                    auth_mode: "subscription_cli".to_string(),
                    profile_isolation: "isolated_dir".to_string(),
                    active: true,
                },
                UsageAccount {
                    id: "acc-off-2".to_string(),
                    provider: "claude".to_string(),
                    label: "Off 2".to_string(),
                    auth_mode: "subscription_cli".to_string(),
                    profile_isolation: "isolated_dir".to_string(),
                    active: true,
                },
            ]
        };
        let windows = vec![mk_win("codex", "default:codex", "ok", Some(25.0), false)];
        let window_meta = HashMap::from([(
            (
                "codex".to_string(),
                "default:codex".to_string(),
                "weekly".to_string(),
            ),
            WindowScopeMeta {
                auth_generation: 0,
                observation_source: af_protocol::RateLimitObservationSource::OfficialCli,
                observed_at: observed.clone(),
            },
        )]);
        let account_generations = HashMap::from([
            ("acc-iso-1".to_string(), ("codex".to_string(), 1)),
            ("acc-iso-2".to_string(), ("codex".to_string(), 1)),
        ]);

        let res = response_with_cache(SummaryRequest {
            host_id: Some("env-abc"),
            limits: RateLimitsResponse {
                windows: windows.clone(),
                warn_percent: 85,
                billing: BTreeMap::new(),
            },
            accounts: mk_accounts(),
            dir: &dir,
            host_providers: &[],
            usage_cache: None,
            window_meta: Some(&window_meta),
            account_generations: &account_generations,
        });
        let h = find_entry(&res, "default:codex");
        let i1 = find_entry(&res, "acc-iso-1");
        let i2 = find_entry(&res, "acc-iso-2");
        assert_eq!(h.quota_scope, QuotaScope::SharedHost);
        assert_eq!(i1.quota_scope, QuotaScope::SharedHost);
        assert_eq!(i2.quota_scope, QuotaScope::SharedHost);
        assert_eq!(h.shared_pool_id.as_deref(), Some("env-abc:codex:host"));
        assert_eq!(i1.shared_pool_id, h.shared_pool_id);
        assert_eq!(i2.shared_pool_id, h.shared_pool_id);
        assert_eq!(h.shared_account_count, Some(3));
        assert_eq!(i1.shared_account_count, Some(3));
        assert_eq!(i2.shared_account_count, Some(3));
        assert_eq!(h.quota_origin, QuotaOrigin::Shared);
        assert_eq!(i1.quota_origin, QuotaOrigin::Shared);
        assert_eq!(i2.quota_origin, QuotaOrigin::Shared);
        assert_eq!(h.limiting_remaining_percent, Some(75.0));
        assert_eq!(i1.limiting_remaining_percent, None);
        assert_eq!(i2.limiting_remaining_percent, None);

        let meta_map =
            classify_window_account_meta(&mk_accounts(), &windows, &dir, Some("env-abc"));
        assert!(!meta_map.contains_key(&("claude".to_string(), "acc-off-1".to_string())));
        assert!(!meta_map.contains_key(&("claude".to_string(), "acc-off-2".to_string())));

        let stale_windows = vec![mk_win("codex", "default:codex", "stale", Some(25.0), true)];
        let stale_res = response_with_cache(SummaryRequest {
            host_id: Some("env-abc"),
            limits: RateLimitsResponse {
                windows: stale_windows,
                warn_percent: 85,
                billing: BTreeMap::new(),
            },
            accounts: mk_accounts(),
            dir: &dir,
            host_providers: &[],
            usage_cache: None,
            window_meta: Some(&window_meta),
            account_generations: &account_generations,
        });
        let stale_h = find_entry(&stale_res, "default:codex");
        let stale_i1 = find_entry(&stale_res, "acc-iso-1");
        assert_eq!(stale_h.quota_scope, QuotaScope::SharedHost);
        assert_eq!(stale_h.quota_origin, QuotaOrigin::Stale);
        assert_eq!(stale_i1.quota_scope, QuotaScope::SharedHost);
        assert_eq!(stale_i1.quota_origin, QuotaOrigin::Unknown);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
