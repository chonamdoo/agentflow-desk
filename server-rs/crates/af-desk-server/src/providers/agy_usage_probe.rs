use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, UNIX_EPOCH};

use af_redact::{
    is_sensitive_json_key, redact_sensitive_text_untruncated, scan_secret_spans,
    strip_untrusted_control_and_bidi_chars,
};
use chrono::{DateTime, TimeZone, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::agy_account::{
    AGY_MIN_USAGE_FETCH_INTERVAL_SECS, AgyAcpSessionTracker, is_legacy_agy_alias,
};
use crate::cli_turn_types::CliRateLimitWindow;
use crate::providers::ProviderDescriptor;
pub use crate::providers::drivers::{json_f64, non_empty_trimmed};
use crate::setup_status::{SetupCheck, fix_cmd, parse_version};

/// Enables live `agy --version` and `agy usage --json` Class B probing by default.
/// Backed by PR #575 (`docs/evidence/w7c-tier2-live/`: `agy usage --json` 5148.1ms / 3987.1ms < 15s).
pub const AGY_USAGE_PROBE_ENABLED: bool = true;
pub const HOST_PROVIDER_ID: &str = af_protocol::providers::ProviderId::Agy.id();

pub fn host_account_id() -> String {
    format!("default:{HOST_PROVIDER_ID}")
}
/// Explicit Unship Trigger under ADR-0002 §2.3 and ADR-0023 for removing this Class B usage probe.
pub const UNSHIP_TRIGGER: &str = "remove when agy CLI exposes an official machine-readable auth/quota status API without spawning usage --json";
pub const AGY_USAGE_PROBE_ALLOW_ISOLATED_ACCOUNTS: bool = false;
pub const AGY_USAGE_PROBE_MIN_VERSION: (u64, u64, u64) = (1, 5, 22);
pub const AGY_USAGE_PROBE_CACHE_TTL: Duration =
    Duration::from_secs(AGY_MIN_USAGE_FETCH_INTERVAL_SECS);
pub const AGY_USAGE_PROBE_TIMEOUT: Duration = Duration::from_secs(15);
pub const CLASS_B_OFF_ENV: &str = "AFDESK_B_OFF";
pub const AGY_PROBE_VERSION_ARGS: [&str; 1] = ["--version"];
pub const AGY_PROBE_USAGE_JSON_ARGS: [&str; 2] = ["usage", "--json"];
pub const AGY_PROBE_STRIP_PARENT_ENV_KEYS: [&str; 3] =
    ["CLAUDECODE", "CODEX_THREAD_ID", "AF_HOST_SESSION"];
pub const AGY_PROBE_STRIP_PARENT_ENV_PREFIX: &str = "ANTIGRAVITY_";

const MAX_WINDOW_ID_CHARS: usize = 80;

pub fn is_parent_session_env_key(key: &str) -> bool {
    AGY_PROBE_STRIP_PARENT_ENV_KEYS.contains(&key)
        || key.starts_with(AGY_PROBE_STRIP_PARENT_ENV_PREFIX)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AgyProbeCommand {
    Version,
    UsageJson,
}

impl AgyProbeCommand {
    pub const fn args(self) -> &'static [&'static str] {
        match self {
            Self::Version => &AGY_PROBE_VERSION_ARGS,
            Self::UsageJson => &AGY_PROBE_USAGE_JSON_ARGS,
        }
    }
}

pub fn is_class_b_off_value(raw: Option<&str>) -> bool {
    raw.map(|v| v.trim() == "1").unwrap_or(false)
}

pub fn is_class_b_off() -> bool {
    let val = std::env::var(CLASS_B_OFF_ENV).ok();
    is_class_b_off_value(val.as_deref())
}

pub fn is_isolated_agy_account(account: Option<&Value>) -> bool {
    let Some(acc) = account else {
        return false;
    };
    !af_protocol::providers::account_source_is_host(acc.get("source").and_then(Value::as_str))
        && acc.get("profileIsolation").and_then(Value::as_str) == Some("isolated_dir")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AgyUsageProbeOptions {
    pub enabled: bool,
    pub allow_isolated_accounts: bool,
    pub class_b_off: Option<bool>,
    pub allow_system_dirs: bool,
    pub timeout: Duration,
    pub cache_ttl: Duration,
}

impl AgyUsageProbeOptions {
    pub fn production() -> Self {
        Self {
            enabled: AGY_USAGE_PROBE_ENABLED,
            allow_isolated_accounts: AGY_USAGE_PROBE_ALLOW_ISOLATED_ACCOUNTS,
            class_b_off: None,
            allow_system_dirs: true,
            timeout: AGY_USAGE_PROBE_TIMEOUT,
            cache_ttl: AGY_USAGE_PROBE_CACHE_TTL,
        }
    }

    pub fn for_test(enabled: bool, timeout: Duration, cache_ttl: Duration) -> Self {
        Self {
            enabled,
            allow_isolated_accounts: AGY_USAGE_PROBE_ALLOW_ISOLATED_ACCOUNTS,
            class_b_off: Some(false),
            allow_system_dirs: false,
            timeout,
            cache_ttl,
        }
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn with_class_b_off(mut self, off: bool) -> Self {
        self.class_b_off = Some(off);
        self
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn with_isolated_accounts(mut self, allow: bool) -> Self {
        self.allow_isolated_accounts = allow;
        self
    }

    pub fn is_active(&self) -> bool {
        self.enabled && !self.class_b_off.unwrap_or_else(is_class_b_off)
    }
}

pub fn parse_semver_triple(raw: &str) -> Option<(u64, u64, u64)> {
    let parsed = parse_version(raw)?;
    let core = parsed.split(['-', '+']).next()?;
    let mut parts = core.split('.');
    let major = parts.next()?.parse::<u64>().ok()?;
    let minor = parts.next()?.parse::<u64>().ok()?;
    let patch = match parts.next() {
        Some(seg) => seg.parse::<u64>().ok()?,
        None => 0,
    };
    Some((major, minor, patch))
}

pub fn meets_min_usage_probe_version(raw: &str) -> bool {
    parse_semver_triple(raw).is_some_and(|triple| triple >= AGY_USAGE_PROBE_MIN_VERSION)
}

#[derive(Debug, Clone, PartialEq)]
pub enum AgyUsageProbeOutcome {
    LoggedIn { windows: Vec<CliRateLimitWindow> },
    LoggedOut,
    TimedOut,
    SpawnError,
    Unknown,
}

pub fn parse_agy_usage_probe_output(
    exit_code: Option<i32>,
    timed_out: bool,
    spawn_error: Option<&str>,
    stdout: &str,
    stderr: &str,
) -> AgyUsageProbeOutcome {
    if timed_out {
        return AgyUsageProbeOutcome::TimedOut;
    }
    if spawn_error.is_some() {
        return AgyUsageProbeOutcome::SpawnError;
    }

    let trimmed = stdout.trim();
    if let Ok(val) = serde_json::from_str::<Value>(trimmed)
        && let Some(obj) = val.as_object()
    {
        let explicit_auth = obj
            .get("loggedIn")
            .or_else(|| obj.get("logged_in"))
            .or_else(|| obj.get("authenticated"))
            .and_then(Value::as_bool);
        if explicit_auth == Some(false) {
            return AgyUsageProbeOutcome::LoggedOut;
        }
        if json_indicates_logged_out(obj) {
            return AgyUsageProbeOutcome::LoggedOut;
        }
        if exit_code != Some(0) {
            if indicates_agy_logged_out(stderr) || indicates_agy_logged_out(stdout) {
                return AgyUsageProbeOutcome::LoggedOut;
            }
            return AgyUsageProbeOutcome::Unknown;
        }
        if has_failure_status(obj) || has_non_null_error(obj) {
            return AgyUsageProbeOutcome::Unknown;
        }
        let windows = extract_agy_usage_windows(&val);
        if is_agy_usage_command_success(&val) || explicit_auth == Some(true) || !windows.is_empty()
        {
            return AgyUsageProbeOutcome::LoggedIn { windows };
        }
        return AgyUsageProbeOutcome::Unknown;
    }

    if exit_code != Some(0)
        && (indicates_agy_logged_out(stderr) || indicates_agy_logged_out(stdout))
    {
        return AgyUsageProbeOutcome::LoggedOut;
    }
    AgyUsageProbeOutcome::Unknown
}

fn is_agy_usage_command_success(val: &Value) -> bool {
    let status_ok = val
        .get("status")
        .and_then(Value::as_str)
        .is_some_and(|s| s.trim().eq_ignore_ascii_case("success"));
    let cmd_ok = val
        .pointer("/command/name")
        .and_then(Value::as_str)
        .is_some_and(|n| n.trim().eq_ignore_ascii_case("usage"));
    let groups_ok = val
        .pointer("/command/data/groups")
        .is_some_and(Value::is_array);
    status_ok && cmd_ok && groups_ok
}

fn has_non_null_error(obj: &serde_json::Map<String, Value>) -> bool {
    obj.get("error").is_some_and(|v| !v.is_null())
}

fn has_failure_status(obj: &serde_json::Map<String, Value>) -> bool {
    let Some(status) = obj.get("status").and_then(Value::as_str) else {
        return false;
    };
    let lower = status.trim().to_ascii_lowercase();
    !lower.is_empty() && !matches!(lower.as_str(), "success" | "ok" | "active" | "allowed")
}

fn json_indicates_logged_out(obj: &serde_json::Map<String, Value>) -> bool {
    if let Some(status) = obj.get("status").and_then(Value::as_str) {
        let lower = status.trim().to_ascii_lowercase();
        if matches!(
            lower.as_str(),
            "unauthenticated" | "logged_out" | "not_logged_in" | "auth_required" | "unauthorized"
        ) {
            return true;
        }
    }
    if let Some(err) = obj.get("error") {
        if let Some(msg) = err.as_str()
            && indicates_agy_logged_out(msg)
        {
            return true;
        }
        if let Some(err_obj) = err.as_object() {
            for key in ["code", "status", "message"] {
                if let Some(text) = err_obj.get(key).and_then(Value::as_str)
                    && indicates_agy_logged_out(text)
                {
                    return true;
                }
            }
        }
    }
    if has_failure_status(obj) {
        for key in ["message", "response"] {
            if let Some(text) = obj.get(key).and_then(Value::as_str)
                && indicates_agy_logged_out(text)
            {
                return true;
            }
        }
    }
    false
}

fn indicates_agy_logged_out(text: &str) -> bool {
    let stripped = text
        .trim()
        .to_ascii_lowercase()
        .replace("please sign in to view account usage", "");
    let lower = stripped.trim();
    if lower.is_empty() {
        return false;
    }
    lower.contains("not logged in")
        || lower.contains("not signed in")
        || lower.contains("not authenticated")
        || lower.contains("please authenticate")
        || lower.contains("logged out")
        || lower.contains("login required")
        || lower.contains("log in required")
        || lower.contains("sign in required")
        || lower.contains("sign-in required")
        || lower.contains("please log in")
        || lower.contains("please sign in")
        || lower.contains("authentication required")
        || lower.contains("unauthenticated")
        || lower.contains("no active login")
        || lower.contains("no credentials")
        || lower.contains("credentials not found")
        || lower.contains("agy acp --login")
        || lower.contains("agy --login")
        || lower.contains("agy login")
        || lower.contains("agy auth login")
}

pub fn extract_agy_usage_windows(val: &Value) -> Vec<CliRateLimitWindow> {
    let mut out = Vec::new();
    let Some(groups) = val
        .pointer("/command/data/groups")
        .and_then(Value::as_array)
    else {
        return out;
    };
    extract_agy_grouped_buckets(groups, &mut out);
    sanitize_windows(&mut out);
    out
}

fn extract_agy_grouped_buckets(groups: &[Value], out: &mut Vec<CliRateLimitWindow>) {
    let mut raw_id_counts: HashMap<String, usize> = HashMap::new();
    let mut group_name_counts: HashMap<String, usize> = HashMap::new();
    let mut group_names: Vec<String> = Vec::with_capacity(groups.len());

    for (group_idx, group) in groups.iter().enumerate() {
        let safe_group_name = non_empty_trimmed(group.get("name"))
            .as_deref()
            .and_then(sanitize_window_id_untruncated)
            .unwrap_or_else(|| format!("group-{group_idx}"));
        *group_name_counts
            .entry(safe_group_name.clone())
            .or_insert(0) += 1;
        group_names.push(safe_group_name);
        if let Some(buckets) = group.get("buckets").and_then(Value::as_array) {
            for bucket in buckets {
                if let Some(raw_id) = non_empty_trimmed(bucket.get("id")) {
                    *raw_id_counts.entry(raw_id).or_insert(0) += 1;
                }
            }
        }
    }

    for (group_idx, group) in groups.iter().enumerate() {
        let base_group_name = &group_names[group_idx];
        let group_label = if group_name_counts.get(base_group_name).copied().unwrap_or(0) > 1 {
            format!("{base_group_name}:g{group_idx}")
        } else {
            base_group_name.clone()
        };
        let Some(buckets) = group.get("buckets").and_then(Value::as_array) else {
            continue;
        };
        for (bucket_idx, bucket) in buckets.iter().enumerate() {
            let Some(obj) = bucket.as_object() else {
                continue;
            };
            if obj.get("disabled") == Some(&Value::Bool(true)) {
                continue;
            }
            let Some(used_percent) = extract_used_percent(bucket) else {
                continue;
            };
            let resets_at = extract_resets_at(bucket);
            let recognized_status =
                parse_rate_limit_status(non_empty_trimmed(obj.get("status")).as_deref());
            let safe_window = non_empty_trimmed(obj.get("window"))
                .as_deref()
                .and_then(sanitize_window_id_untruncated);
            let candidate_id = if let Some(raw_id) = non_empty_trimmed(obj.get("id")) {
                let Some(clean_id) = sanitize_window_id_untruncated(&raw_id) else {
                    continue;
                };
                if raw_id_counts.get(&raw_id).copied().unwrap_or(0) <= 1 {
                    clean_id
                } else {
                    match safe_window.as_deref() {
                        Some(win) if !clean_id.eq_ignore_ascii_case(win) => {
                            format!("{group_label}:{clean_id}:{win}")
                        }
                        Some(_) | None => format!("{group_label}:{clean_id}"),
                    }
                }
            } else {
                match safe_window.as_deref() {
                    Some(win) => format!("{group_label}:{win}"),
                    None => format!("{group_label}:{bucket_idx}"),
                }
            };
            let Some(window_id) =
                allocate_unique_window_id(&candidate_id, group_idx, bucket_idx, out)
            else {
                continue;
            };
            let window_minutes = crate::cli_output::extract_window_minutes(bucket);
            let status = normalize_status(recognized_status, Some(used_percent));
            out.push(CliRateLimitWindow {
                window_id,
                status,
                used_percent: Some(used_percent),
                resets_at,
                window_minutes,
            });
        }
    }
}

fn allocate_unique_window_id(
    candidate: &str,
    group_idx: usize,
    bucket_idx: usize,
    existing: &[CliRateLimitWindow],
) -> Option<String> {
    let clean = sanitize_window_id_untruncated(candidate)?;
    let truncated: String = clean.chars().take(MAX_WINDOW_ID_CHARS).collect();
    if !existing.iter().any(|w| w.window_id == truncated) {
        return Some(truncated);
    }
    let suffix = format!(":g{group_idx}:b{bucket_idx}");
    let suffix_len = suffix.chars().count();
    let prefix_len = MAX_WINDOW_ID_CHARS.saturating_sub(suffix_len);
    let prefix: String = clean.chars().take(prefix_len).collect();
    let disambiguated = format!("{prefix}{suffix}");
    if !existing.iter().any(|w| w.window_id == disambiguated) {
        return sanitize_window_id(&disambiguated);
    }
    for extra in 1usize..=64 {
        let extra_suffix = format!(":g{group_idx}:b{bucket_idx}:{extra}");
        let extra_prefix_len = MAX_WINDOW_ID_CHARS.saturating_sub(extra_suffix.chars().count());
        let extra_prefix: String = clean.chars().take(extra_prefix_len).collect();
        let candidate_extra = format!("{extra_prefix}{extra_suffix}");
        if !existing.iter().any(|w| w.window_id == candidate_extra) {
            return sanitize_window_id(&candidate_extra);
        }
    }
    None
}

fn sanitize_windows(windows: &mut Vec<CliRateLimitWindow>) {
    windows.retain_mut(|w| {
        let Some(clean_id) = sanitize_window_id(&w.window_id) else {
            return false;
        };
        w.window_id = clean_id;
        w.used_percent = w
            .used_percent
            .filter(|v| v.is_finite())
            .map(|v| v.clamp(0.0, 100.0));
        w.status = canonical_window_status(&w.status, w.used_percent).to_string();
        w.resets_at = w.resets_at.as_deref().and_then(sanitize_reset_iso);
        true
    });
}

fn extract_used_percent(item: &Value) -> Option<f64> {
    if let Some(used_pct) =
        json_f64(item, &["used_percent", "usedPercent"]).filter(|v| v.is_finite())
    {
        return Some(used_pct.clamp(0.0, 100.0));
    }
    if let Some(util) = json_f64(item, &["utilization"]).filter(|v| v.is_finite()) {
        let pct = if (0.0..=1.0).contains(&util) {
            util * 100.0
        } else {
            util
        };
        return Some(pct.clamp(0.0, 100.0));
    }
    if let Some(rem_pct) =
        json_f64(item, &["remaining_percent", "remainingPercent"]).filter(|v| v.is_finite())
    {
        return Some((100.0 - rem_pct).clamp(0.0, 100.0));
    }
    if let Some(rem_frac) =
        json_f64(item, &["remaining_fraction", "remainingFraction"]).filter(|v| v.is_finite())
    {
        return Some(((1.0 - rem_frac) * 100.0).clamp(0.0, 100.0));
    }
    let limit = json_f64(item, &["limit", "quotaLimit", "quota_limit", "max"])
        .filter(|v| v.is_finite() && *v > 0.0)?;
    if let Some(used) = json_f64(item, &["used", "consumed", "usage"]).filter(|v| v.is_finite()) {
        return Some(((used / limit) * 100.0).clamp(0.0, 100.0));
    }
    if let Some(remaining) = json_f64(item, &["remaining", "available"]).filter(|v| v.is_finite()) {
        return Some((((limit - remaining) / limit) * 100.0).clamp(0.0, 100.0));
    }
    None
}

fn extract_resets_at(item: &Value) -> Option<String> {
    let raw = item
        .get("resetsAt")
        .or_else(|| item.get("resets_at"))
        .or_else(|| item.get("resetAt"))
        .or_else(|| item.get("reset_at"))
        .or_else(|| item.get("resetTime"))
        .or_else(|| item.get("reset_time"))?;
    if let Some(s) = raw.as_str() {
        return sanitize_reset_iso(s);
    }
    if let Some(n) = raw.as_i64() {
        let secs = if n > 10_000_000_000 { n / 1000 } else { n };
        return Utc
            .timestamp_opt(secs, 0)
            .single()
            .map(|dt| dt.to_rfc3339());
    }
    None
}

fn sanitize_reset_iso(raw: &str) -> Option<String> {
    DateTime::parse_from_rfc3339(raw.trim())
        .ok()
        .map(|dt| dt.with_timezone(&Utc).to_rfc3339())
}

fn sanitize_window_id_untruncated(raw: &str) -> Option<String> {
    let stripped = strip_untrusted_control_and_bidi_chars(raw, false);
    let trimmed = stripped.trim();
    if trimmed.is_empty()
        || trimmed.contains('@')
        || trimmed.contains("://")
        || trimmed.contains("[REDACTED")
        || is_sensitive_json_key(trimmed)
    {
        return None;
    }
    let scan = scan_secret_spans(trimmed);
    if scan.fail_closed || !scan.spans.is_empty() {
        return None;
    }
    let redacted = redact_sensitive_text_untruncated(trimmed);
    if redacted != trimmed {
        return None;
    }
    Some(trimmed.to_string())
}

fn sanitize_window_id(raw: &str) -> Option<String> {
    sanitize_window_id_untruncated(raw)
        .map(|clean| clean.chars().take(MAX_WINDOW_ID_CHARS).collect())
}

fn parse_rate_limit_status(raw: Option<&str>) -> Option<&'static str> {
    let text = raw?;
    let lower = text.trim().to_ascii_lowercase();
    match lower.as_str() {
        "rejected" | "restricted" | "blocked" | "denied" | "suspended" | "limited"
        | "exhausted" | "exceeded" | "throttled" | "rate_limited" => Some("limited"),
        "allowed_warning" | "warning" | "low" => Some("warning"),
        "allowed" | "ok" | "normal" => Some("ok"),
        _ => None,
    }
}

fn canonical_window_status(raw: &str, used_percent: Option<f64>) -> &'static str {
    match raw {
        "limited" => "limited",
        "warning" => "warning",
        "ok" => "ok",
        _ => match used_percent {
            Some(pct) if pct >= 100.0 => "limited",
            Some(pct) if pct >= 80.0 => "warning",
            Some(_) | None => "ok",
        },
    }
}

fn normalize_status(recognized: Option<&'static str>, used_percent: Option<f64>) -> String {
    if let Some(status) = recognized {
        return canonical_window_status(status, used_percent).to_string();
    }
    canonical_window_status("", used_percent).to_string()
}

pub fn apply_agy_usage_outcome_to_check(
    check: &mut SetupCheck,
    outcome: AgyUsageProbeOutcome,
    desc: &ProviderDescriptor,
) {
    let login = fix_cmd("login", desc.setup.login_command, None);
    check.account = None;
    check.auth_method = None;
    check.login_expires_at = None;
    match outcome {
        AgyUsageProbeOutcome::LoggedIn { .. } => {
            check.state = "ok".to_string();
            check.logged_in = Some(true);
            check.login_deferred_to_session = false;
            check.message = "로그인됨".to_string();
            check.detail = None;
            check.fix = None;
        }
        AgyUsageProbeOutcome::LoggedOut => {
            check.state = "missing".to_string();
            check.logged_in = Some(false);
            check.login_deferred_to_session = false;
            check.message = format!("{} 로그인이 필요합니다", desc.setup.label);
            check.detail = None;
            check.fix = Some(login);
        }
        AgyUsageProbeOutcome::TimedOut => {
            check.state = "unknown".to_string();
            check.logged_in = None;
            check.login_deferred_to_session = true;
            check.message = "세션 시작 시 확인".to_string();
            check.detail = Some("`agy usage --json` 실행 시간이 초과되었습니다.".to_string());
            check.fix = Some(login);
        }
        AgyUsageProbeOutcome::SpawnError | AgyUsageProbeOutcome::Unknown => {
            check.state = "unknown".to_string();
            check.logged_in = None;
            check.login_deferred_to_session = true;
            check.message = "세션 시작 시 확인".to_string();
            check.detail = None;
            check.fix = Some(login);
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct AgyQuotaCacheKey {
    pub bin_path: PathBuf,
    pub bin_len: u64,
    pub bin_mtime_ns: u128,
    pub home_dir: PathBuf,
    pub agy_home: String,
    pub force_file_token_storage: bool,
}

impl AgyQuotaCacheKey {
    pub fn from_probe_env(
        bin_path: &Path,
        home_dir: &Path,
        agy_home: &str,
        force_file_token_storage: bool,
    ) -> Self {
        let (bin_len, bin_mtime_ns) = fs::metadata(bin_path)
            .map(|meta| {
                let len = meta.len();
                let mtime_ns = meta
                    .modified()
                    .ok()
                    .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                    .map_or(0, |d| d.as_nanos());
                (len, mtime_ns)
            })
            .unwrap_or((0, 0));
        Self {
            bin_path: bin_path.to_path_buf(),
            bin_len,
            bin_mtime_ns,
            home_dir: home_dir.to_path_buf(),
            agy_home: agy_home.to_string(),
            force_file_token_storage,
        }
    }
}

#[derive(Debug, Clone)]
struct AgyQuotaCacheEntry {
    checked_at: Instant,
    windows: Option<Vec<CliRateLimitWindow>>,
}

#[derive(Default)]
pub struct AgyQuotaProbeCache {
    entries: Mutex<HashMap<AgyQuotaCacheKey, AgyQuotaCacheEntry>>,
    refresh_lock: tokio::sync::Mutex<()>,
    provenance: AgyProvenanceUsageCache,
}

impl AgyQuotaProbeCache {
    pub fn provenance(&self) -> &AgyProvenanceUsageCache {
        &self.provenance
    }

    pub fn read_fresh_cached(
        &self,
        key: &AgyQuotaCacheKey,
        ttl: Duration,
    ) -> Option<Option<Vec<CliRateLimitWindow>>> {
        let guard = self
            .entries
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let entry = guard.get(key)?;
        if entry.checked_at.elapsed() >= ttl {
            return None;
        }
        Some(entry.windows.clone())
    }

    pub fn store(&self, key: AgyQuotaCacheKey, windows: Option<Vec<CliRateLimitWindow>>) {
        let mut guard = self
            .entries
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        guard.insert(
            key,
            AgyQuotaCacheEntry {
                checked_at: Instant::now(),
                windows,
            },
        );
    }

    pub(crate) async fn lock_refresh(&self) -> tokio::sync::MutexGuard<'_, ()> {
        self.refresh_lock.lock().await
    }
}

#[derive(Debug, Clone)]
pub struct HostAgyObservation {
    pub key: AgyQuotaCacheKey,
    pub checked: Instant,
    pub observed_at: String,
    pub version: Option<String>,
    pub outcome: AgyUsageProbeOutcome,
}

impl HostAgyObservation {
    pub fn is_fresh(&self, ttl: Duration) -> bool {
        self.checked.elapsed() < ttl.min(AGY_USAGE_PROBE_CACHE_TTL)
    }
}

pub fn host_usage_for_limits(
    data_dir: &Path,
    setup: &crate::setup_status::SetupStatusCache,
) -> Option<HostAgyObservation> {
    let observation = setup.host_agy_usage()?;
    if is_class_b_off()
        || af_desk_db::is_provider_disabled("agy", &af_desk_db::read_disabled_providers(data_dir))
    {
        return None;
    }
    let now = Utc::now();
    if crate::provider_secrets_store::read_probes_map(data_dir)
        .iter()
        .any(|(account, probe)| {
            is_legacy_agy_alias(account)
                && (probe
                    .login_expires_at
                    .as_deref()
                    .is_some_and(|at| !DateTime::parse_from_rfc3339(at).is_ok_and(|at| at > now))
                    || (!probe.probe_ok() && probe.last_checked_at >= observation.observed_at))
        })
    {
        return None;
    }
    Some(observation)
}

pub fn append_host_usage(
    limits: &mut af_desk_db::RateLimitsResponse,
    db: &af_desk_db::DeskDb,
    observation: HostAgyObservation,
) -> Vec<String> {
    let mut appended = Vec::new();
    let HostAgyObservation {
        observed_at,
        outcome: AgyUsageProbeOutcome::LoggedIn { windows },
        ..
    } = observation
    else {
        return appended;
    };
    let provider = "agy";
    let id = "default:agy";
    if !matches!(
        db.get_provider_account(id),
        Err(af_desk_db::DbError::NotFound { .. })
    ) {
        return appended;
    }
    let now = Utc::now();
    let passed = |at: &str| !DateTime::parse_from_rfc3339(at).is_ok_and(|at| at > now);
    for window in windows {
        if window.resets_at.as_deref().is_some_and(passed)
            || limits.windows.iter().any(|w| {
                w.account_id == id
                    && w.window_id == window.window_id
                    && (w.provider != provider || w.observed_at >= observed_at)
            })
        {
            continue;
        }
        let valid_used = window
            .used_percent
            .filter(|v| v.is_finite() && (0.0..=100.0).contains(v));
        appended.push(window.window_id.clone());
        limits
            .windows
            .retain(|w| w.account_id != id || w.window_id != window.window_id);
        limits.windows.push(af_desk_db::RateLimitWindowRecord {
            account_id: id.into(),
            account_label: None,
            provider: provider.into(),
            label: window.window_id.clone(),
            window_id: window.window_id,
            status: window.status,
            used_percent: valid_used,
            used_percent_at: valid_used.map(|_| observed_at.clone()),
            resets_at: window.resets_at,
            window_minutes: window.window_minutes.filter(|&m| m > 0),
            observed_at: observed_at.clone(),
            stale: false,
            session_id: None,
        });
        limits
            .billing
            .entry(provider.into())
            .or_insert_with(|| "subscription".into());
    }
    appended
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgyUsageDataSource {
    OfficialCli,
    Unavailable,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgyUsageValidity {
    Fresh,
    Stale,
    Expired,
    Unavailable,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgyUsageUnavailableReason {
    NotSupported,
    IdentityUnverified,
    AuthFailed,
    ManualOnly,
    RateLimited,
    FetchFailed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgyUsageFailureKind {
    AuthExpired,
    NoQuotaSummary,
    UsageQueryDenied,
    ModelOrModeRestricted,
    RateLimited { retry_after_secs: Option<u64> },
    TimedOut,
    SpawnError,
    TransientFetchFailed,
}

#[derive(Debug, Clone, PartialEq)]
pub struct AgyUsageProbeReport {
    pub account_id: String,
    pub auth_generation: u64,
    pub data_source: AgyUsageDataSource,
    pub validity: AgyUsageValidity,
    pub unavailable_reason: Option<AgyUsageUnavailableReason>,
    pub failure_kind: Option<AgyUsageFailureKind>,
    pub account_confirmed: bool,
    pub identity_verified: bool,
    pub windows: Vec<CliRateLimitWindow>,
    pub fetched_at: Option<String>,
    pub next_fetch_allowed_at: Option<String>,
    pub resets_at: Option<String>,
    pub earliest_resets_at: Option<String>,
    pub limiting_window_id: Option<String>,
    pub limiting_remaining_percent: Option<f64>,
    pub limiting_used_percent_at: Option<String>,
    pub retry_after_secs: Option<u64>,
    pub triggers_login_command: bool,
    pub preserves_prior_records: bool,
}

impl AgyUsageProbeReport {
    pub fn unavailable(
        account_id: impl Into<String>,
        auth_generation: u64,
        reason: AgyUsageUnavailableReason,
        failure_kind: Option<AgyUsageFailureKind>,
    ) -> Self {
        Self {
            account_id: account_id.into(),
            auth_generation,
            data_source: AgyUsageDataSource::Unavailable,
            validity: AgyUsageValidity::Unavailable,
            unavailable_reason: Some(reason),
            failure_kind,
            account_confirmed: false,
            identity_verified: false,
            windows: Vec::new(),
            fetched_at: None,
            next_fetch_allowed_at: None,
            resets_at: None,
            earliest_resets_at: None,
            limiting_window_id: None,
            limiting_remaining_percent: None,
            limiting_used_percent_at: None,
            retry_after_secs: match failure_kind {
                Some(AgyUsageFailureKind::RateLimited { retry_after_secs }) => retry_after_secs,
                _ => None,
            },
            triggers_login_command: false,
            preserves_prior_records: true,
        }
    }
}

pub fn extract_retry_after_secs(stdout: &str, stderr: &str) -> Option<u64> {
    if let Ok(val) = serde_json::from_str::<Value>(stdout.trim()) {
        for ptr in [
            "/retryAfterSeconds",
            "/retry_after_seconds",
            "/retryAfter",
            "/retry_after",
            "/error/retryAfterSeconds",
            "/error/retry_after_seconds",
            "/error/retryAfter",
            "/error/retry_after",
        ] {
            if let Some(secs) = val.pointer(ptr).and_then(Value::as_u64).filter(|s| *s > 0) {
                return Some(secs.min(86_400));
            }
        }
    }
    for text in [stderr, stdout] {
        let lower = text.to_ascii_lowercase();
        for marker in ["retry-after:", "retry_after:", "retry after "] {
            if let Some(idx) = lower.find(marker) {
                let tail = lower[idx + marker.len()..].trim_start();
                let digits: String = tail.chars().take_while(|ch| ch.is_ascii_digit()).collect();
                if let Ok(secs) = digits.parse::<u64>()
                    && secs > 0
                {
                    return Some(secs.min(86_400));
                }
            }
        }
    }
    None
}

fn indicates_no_quota_summary(text: &str) -> bool {
    text.trim()
        .to_ascii_lowercase()
        .contains("no quota summary is available for this account")
}

fn indicates_usage_query_denied(text: &str) -> bool {
    let lower = text.trim().to_ascii_lowercase();
    if lower.is_empty() {
        return false;
    }
    lower.contains("permission_denied")
        || lower.contains("permission denied")
        || lower.contains("403 forbidden")
        || lower.contains("http 403")
        || lower.contains("status 403")
        || lower.contains("usage access denied")
        || lower.contains("quota access denied")
        || lower.contains("usage query denied")
        || lower.contains("usage endpoint forbidden")
        || lower.contains("usage not enabled")
        || lower.contains("insufficient permissions")
}

fn indicates_usage_model_or_mode_restricted(text: &str) -> bool {
    let lower = text.trim().to_ascii_lowercase();
    if lower.is_empty() {
        return false;
    }
    lower.contains("unsupported model")
        || lower.contains("model is not supported")
        || lower.contains("model not supported")
        || lower.contains("model not available")
        || lower.contains("unsupported permission mode")
        || lower.contains("permission mode not supported")
        || lower.contains("mode not supported")
}

fn indicates_usage_rate_limited(text: &str) -> bool {
    let lower = text.trim().to_ascii_lowercase();
    if lower.is_empty() {
        return false;
    }
    lower.contains("http 429")
        || lower.contains("status 429")
        || lower.contains("status: 429")
        || lower.contains("error 429")
        || lower.contains("error: 429")
        || lower.contains("code 429")
        || lower.contains("\"code\":429")
        || lower.contains("\"code\": 429")
        || lower.contains("too many requests")
        || lower.contains("resource_exhausted")
        || lower.contains("rate limit")
        || lower.contains("rate_limited")
        || lower.contains("retry-after")
}

fn summarize_agy_windows(
    account_id: &str,
    windows: &[CliRateLimitWindow],
    observed_at: &str,
    now: DateTime<Utc>,
) -> af_protocol::LimitingWindowSummary {
    let records: Vec<af_desk_db::RateLimitWindowRecord> = windows
        .iter()
        .map(|w| {
            let valid_used = w
                .used_percent
                .filter(|v| v.is_finite() && (0.0..=100.0).contains(v));
            af_desk_db::RateLimitWindowRecord {
                account_id: account_id.to_string(),
                account_label: None,
                provider: "agy".to_string(),
                window_id: w.window_id.clone(),
                label: w.window_id.clone(),
                status: w.status.clone(),
                used_percent: valid_used,
                used_percent_at: valid_used.map(|_| observed_at.to_string()),
                resets_at: w.resets_at.clone(),
                window_minutes: w.window_minutes.filter(|&m| m > 0),
                observed_at: observed_at.to_string(),
                stale: false,
                session_id: None,
            }
        })
        .collect();
    crate::quota_summary::summarize_rate_limit_windows(&records, now)
}

#[derive(Debug, Clone, Copy)]
pub struct AgyUsageProbeOutputInput<'a> {
    pub account_id: &'a str,
    pub auth_generation: u64,
    pub exit_code: Option<i32>,
    pub timed_out: bool,
    pub spawn_error: Option<&'a str>,
    pub stdout: &'a str,
    pub stderr: &'a str,
    pub min_interval: Duration,
}

pub fn parse_agy_usage_probe_report(input: &AgyUsageProbeOutputInput<'_>) -> AgyUsageProbeReport {
    let account_id = input.account_id;
    let auth_generation = input.auth_generation;
    let exit_code = input.exit_code;
    let timed_out = input.timed_out;
    let spawn_error = input.spawn_error;
    let stdout = input.stdout;
    let stderr = input.stderr;
    let min_interval = input.min_interval;
    let now = Utc::now();
    let fetched_at = Some(now.to_rfc3339());
    let default_next = |dur: Duration| {
        chrono::Duration::from_std(dur)
            .ok()
            .map(|delta| (now + delta).to_rfc3339())
    };
    if timed_out {
        let mut report = AgyUsageProbeReport::unavailable(
            account_id,
            auth_generation,
            AgyUsageUnavailableReason::FetchFailed,
            Some(AgyUsageFailureKind::TimedOut),
        );
        report.fetched_at = fetched_at;
        report.next_fetch_allowed_at = default_next(min_interval);
        return report;
    }
    if spawn_error.is_some() {
        let mut report = AgyUsageProbeReport::unavailable(
            account_id,
            auth_generation,
            AgyUsageUnavailableReason::FetchFailed,
            Some(AgyUsageFailureKind::SpawnError),
        );
        report.fetched_at = fetched_at;
        report.next_fetch_allowed_at = default_next(min_interval);
        return report;
    }

    let parsed_json = serde_json::from_str::<Value>(stdout.trim()).ok();
    let json_failed = parsed_json
        .as_ref()
        .and_then(Value::as_object)
        .is_some_and(|obj| has_failure_status(obj) || has_non_null_error(obj));
    let failed_probe = exit_code != Some(0) || json_failed;
    let combined = format!("{stdout}\n{stderr}");
    if failed_probe && indicates_usage_rate_limited(&combined) {
        let retry_after = extract_retry_after_secs(stdout, stderr);
        let wait_dur = retry_after
            .map(Duration::from_secs)
            .map_or(min_interval, |ra| ra.max(min_interval));
        let mut report = AgyUsageProbeReport::unavailable(
            account_id,
            auth_generation,
            AgyUsageUnavailableReason::RateLimited,
            Some(AgyUsageFailureKind::RateLimited {
                retry_after_secs: retry_after,
            }),
        );
        report.fetched_at = fetched_at;
        report.next_fetch_allowed_at = default_next(wait_dur);
        return report;
    }
    if failed_probe && indicates_usage_model_or_mode_restricted(&combined) {
        let mut report = AgyUsageProbeReport::unavailable(
            account_id,
            auth_generation,
            AgyUsageUnavailableReason::NotSupported,
            Some(AgyUsageFailureKind::ModelOrModeRestricted),
        );
        report.fetched_at = fetched_at;
        report.next_fetch_allowed_at = default_next(min_interval);
        return report;
    }
    if failed_probe
        && indicates_usage_query_denied(&combined)
        && !indicates_agy_logged_out(&combined)
    {
        let mut report = AgyUsageProbeReport::unavailable(
            account_id,
            auth_generation,
            AgyUsageUnavailableReason::FetchFailed,
            Some(AgyUsageFailureKind::UsageQueryDenied),
        );
        report.fetched_at = fetched_at;
        report.next_fetch_allowed_at = default_next(min_interval);
        return report;
    }

    match parse_agy_usage_probe_output(exit_code, timed_out, spawn_error, stdout, stderr) {
        AgyUsageProbeOutcome::LoggedIn { windows } => {
            let observed_at = now.to_rfc3339();
            let summary = summarize_agy_windows(account_id, &windows, &observed_at, now);
            let has_windows = !windows.is_empty();
            AgyUsageProbeReport {
                account_id: account_id.to_string(),
                auth_generation,
                data_source: AgyUsageDataSource::OfficialCli,
                validity: if has_windows {
                    AgyUsageValidity::Fresh
                } else {
                    AgyUsageValidity::Unavailable
                },
                unavailable_reason: if has_windows {
                    None
                } else {
                    Some(AgyUsageUnavailableReason::NotSupported)
                },
                failure_kind: None,
                account_confirmed: true,
                identity_verified: false,
                windows,
                fetched_at,
                next_fetch_allowed_at: default_next(min_interval),
                resets_at: summary.limiting_resets_at,
                earliest_resets_at: summary.earliest_resets_at,
                limiting_window_id: summary.limiting_window_id,
                limiting_remaining_percent: summary.limiting_remaining_percent,
                limiting_used_percent_at: summary.limiting_used_percent_at,
                retry_after_secs: None,
                triggers_login_command: false,
                preserves_prior_records: true,
            }
        }
        AgyUsageProbeOutcome::LoggedOut => {
            let mut report = AgyUsageProbeReport::unavailable(
                account_id,
                auth_generation,
                AgyUsageUnavailableReason::AuthFailed,
                Some(AgyUsageFailureKind::AuthExpired),
            );
            report.fetched_at = fetched_at;
            report.next_fetch_allowed_at = default_next(min_interval);
            report
        }
        AgyUsageProbeOutcome::TimedOut => {
            let mut report = AgyUsageProbeReport::unavailable(
                account_id,
                auth_generation,
                AgyUsageUnavailableReason::FetchFailed,
                Some(AgyUsageFailureKind::TimedOut),
            );
            report.fetched_at = fetched_at;
            report.next_fetch_allowed_at = default_next(min_interval);
            report
        }
        AgyUsageProbeOutcome::SpawnError => {
            let mut report = AgyUsageProbeReport::unavailable(
                account_id,
                auth_generation,
                AgyUsageUnavailableReason::FetchFailed,
                Some(AgyUsageFailureKind::SpawnError),
            );
            report.fetched_at = fetched_at;
            report.next_fetch_allowed_at = default_next(min_interval);
            report
        }
        AgyUsageProbeOutcome::Unknown => {
            if let Ok(val) = serde_json::from_str::<Value>(stdout.trim())
                && val.get("error").is_some_and(|e| !e.is_null())
                && indicates_usage_rate_limited(&combined)
            {
                let retry_after = extract_retry_after_secs(stdout, stderr);
                let wait_dur = retry_after
                    .map(Duration::from_secs)
                    .map_or(min_interval, |ra| ra.max(min_interval));
                let mut report = AgyUsageProbeReport::unavailable(
                    account_id,
                    auth_generation,
                    AgyUsageUnavailableReason::RateLimited,
                    Some(AgyUsageFailureKind::RateLimited {
                        retry_after_secs: retry_after,
                    }),
                );
                report.fetched_at = fetched_at;
                report.next_fetch_allowed_at = default_next(wait_dur);
                return report;
            }
            if indicates_no_quota_summary(&combined) {
                let mut report = AgyUsageProbeReport::unavailable(
                    account_id,
                    auth_generation,
                    AgyUsageUnavailableReason::NotSupported,
                    Some(AgyUsageFailureKind::NoQuotaSummary),
                );
                report.fetched_at = fetched_at;
                report.next_fetch_allowed_at = default_next(min_interval);
                return report;
            }
            let mut report = AgyUsageProbeReport::unavailable(
                account_id,
                auth_generation,
                AgyUsageUnavailableReason::FetchFailed,
                Some(AgyUsageFailureKind::TransientFetchFailed),
            );
            report.fetched_at = fetched_at;
            report.next_fetch_allowed_at = default_next(min_interval);
            report
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct AgyUsageProvenanceCacheKey {
    pub account_id: String,
    pub auth_generation: u64,
    pub probe_key: AgyQuotaCacheKey,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AgyProvenanceCachePolicy {
    pub min_fetch_interval: Duration,
}

impl AgyProvenanceCachePolicy {
    pub const fn production() -> Self {
        Self {
            min_fetch_interval: AGY_USAGE_PROBE_CACHE_TTL,
        }
    }

    pub const fn for_test(min_fetch_interval: Duration) -> Self {
        Self { min_fetch_interval }
    }

    pub fn effective_min_interval(
        self,
        requested: Duration,
        enforce_production_floor: bool,
    ) -> Duration {
        let base = if enforce_production_floor {
            self.min_fetch_interval.max(AGY_USAGE_PROBE_CACHE_TTL)
        } else {
            self.min_fetch_interval
        };
        requested.max(base)
    }
}

pub(crate) fn outcome_from_usage_report(report: &AgyUsageProbeReport) -> AgyUsageProbeOutcome {
    if report.account_confirmed && report.data_source == AgyUsageDataSource::OfficialCli {
        return AgyUsageProbeOutcome::LoggedIn {
            windows: report.windows.clone(),
        };
    }
    match report.failure_kind {
        Some(AgyUsageFailureKind::AuthExpired) => AgyUsageProbeOutcome::LoggedOut,
        Some(AgyUsageFailureKind::TimedOut) => AgyUsageProbeOutcome::TimedOut,
        Some(AgyUsageFailureKind::SpawnError) => AgyUsageProbeOutcome::SpawnError,
        _ => AgyUsageProbeOutcome::Unknown,
    }
}

#[derive(Debug, Clone)]
struct AgyProvenanceCacheEntry {
    next_fetch_allowed_at: Instant,
    cli_version: Option<String>,
    report: AgyUsageProbeReport,
}

#[derive(Default)]
struct AgyProvenanceCacheInner {
    entries: HashMap<AgyUsageProvenanceCacheKey, AgyProvenanceCacheEntry>,
    latest_generations: HashMap<String, u64>,
}

const MAX_KEY_LOCKS_BEFORE_PRUNE: usize = 64;

#[derive(Default)]
pub struct AgyProvenanceUsageCache {
    inner: Mutex<AgyProvenanceCacheInner>,
    key_locks: Mutex<HashMap<AgyUsageProvenanceCacheKey, Arc<tokio::sync::Mutex<()>>>>,
    acp_sessions: AgyAcpSessionTracker,
}

impl AgyProvenanceUsageCache {
    pub fn acp_sessions(&self) -> &AgyAcpSessionTracker {
        &self.acp_sessions
    }

    pub fn lock_for_key(&self, key: &AgyUsageProvenanceCacheKey) -> Arc<tokio::sync::Mutex<()>> {
        let mut guard = self
            .key_locks
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if guard.len() >= MAX_KEY_LOCKS_BEFORE_PRUNE {
            guard.retain(|k, lock| k == key || Arc::strong_count(lock) > 1);
        }
        guard
            .entry(key.clone())
            .or_insert_with(|| Arc::new(tokio::sync::Mutex::new(())))
            .clone()
    }

    pub(crate) fn read_within_floor_with_version(
        &self,
        key: &AgyUsageProvenanceCacheKey,
    ) -> Option<(Option<String>, AgyUsageProbeReport)> {
        let now_inst = Instant::now();
        let now_utc = Utc::now();
        let guard = self
            .inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let latest = guard.latest_generations.get(&key.account_id).copied();
        let effective_key = match latest {
            Some(latest_gen) if latest_gen > key.auth_generation => AgyUsageProvenanceCacheKey {
                account_id: key.account_id.clone(),
                auth_generation: latest_gen,
                probe_key: key.probe_key.clone(),
            },
            _ => key.clone(),
        };
        let entry = guard.entries.get(&effective_key)?;
        if let (Some(resets_at), Some(fetched_at)) = (
            entry
                .report
                .earliest_resets_at
                .as_deref()
                .or(entry.report.resets_at.as_deref()),
            entry.report.fetched_at.as_deref(),
        ) && let (Ok(reset_dt), Ok(fetch_dt)) = (
            DateTime::parse_from_rfc3339(resets_at),
            DateTime::parse_from_rfc3339(fetched_at),
        ) && reset_dt.with_timezone(&Utc) > fetch_dt.with_timezone(&Utc)
            && reset_dt.with_timezone(&Utc) <= now_utc
        {
            return None;
        }
        if now_inst >= entry.next_fetch_allowed_at {
            return None;
        }
        Some((entry.cli_version.clone(), entry.report.clone()))
    }

    pub(crate) fn store_if_current_generation_with_version(
        &self,
        key: AgyUsageProvenanceCacheKey,
        cli_version: Option<String>,
        report: AgyUsageProbeReport,
        floor: Duration,
    ) -> bool {
        let effective_wait = report
            .retry_after_secs
            .map(Duration::from_secs)
            .map_or(floor, |ra| ra.max(floor));
        let mut guard = self
            .inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(&latest) = guard.latest_generations.get(&key.account_id)
            && key.auth_generation < latest
        {
            return false;
        }
        guard
            .latest_generations
            .insert(key.account_id.clone(), key.auth_generation);
        guard.entries.insert(
            key,
            AgyProvenanceCacheEntry {
                next_fetch_allowed_at: Instant::now() + effective_wait,
                cli_version,
                report,
            },
        );
        true
    }

    pub fn current_generation(&self, account_id: &str) -> u64 {
        let guard = self
            .inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        guard
            .latest_generations
            .get(account_id)
            .copied()
            .unwrap_or(0)
    }

    pub fn bump_generation(&self, account_id: &str) -> u64 {
        let mut guard = self
            .inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let entry = guard
            .latest_generations
            .entry(account_id.to_string())
            .or_insert(0);
        *entry += 1;
        let next = *entry;
        guard.entries.retain(|k, _| k.account_id != account_id);
        drop(guard);
        let mut locks_guard = self
            .key_locks
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        locks_guard.retain(|k, lock| k.account_id != account_id || Arc::strong_count(lock) > 1);
        drop(locks_guard);
        self.acp_sessions
            .invalidate_account_at_generation(account_id, next);
        next
    }

    pub fn invalidate_account(&self, account_id: &str) {
        let mut guard = self
            .inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        guard.entries.retain(|k, _| k.account_id != account_id);
        drop(guard);
        let mut locks_guard = self
            .key_locks
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        locks_guard.retain(|k, lock| k.account_id != account_id || Arc::strong_count(lock) > 1);
    }
}

#[cfg(test)]
mod tests {
    use super::{extract_agy_usage_windows, is_isolated_agy_account};
    use serde_json::json;

    #[test]
    fn is_isolated_agy_account_uses_source_instead_of_id_string() {
        let stored = json!({
            "id": "default:agy",
            "source": af_protocol::providers::AccountSource::Registered.as_str(),
            "profileIsolation": "isolated_dir",
        });
        assert!(is_isolated_agy_account(Some(&stored)));

        let host = json!({
            "id": "default:agy",
            "source": af_protocol::providers::AccountSource::HostLogin.as_str(),
            "profileIsolation": "isolated_dir",
        });
        assert!(!is_isolated_agy_account(Some(&host)));
        assert!(!is_isolated_agy_account(None));
    }

    #[test]
    fn extract_agy_usage_windows_keeps_positive_window_minutes_and_ignores_non_positive() {
        let payload = json!({
            "status": "success",
            "command": {
                "name": "usage",
                "data": {
                    "groups": [{
                        "name": "Models",
                        "buckets": [
                            { "id": "pos-a", "usedPercent": 20.0, "windowDurationMins": 300 },
                            { "id": "pos-b", "usedPercent": 35.0, "window_minutes": 10080 },
                            { "id": "zero", "usedPercent": 40.0, "windowMinutes": 0 },
                            { "id": "neg", "usedPercent": 50.0, "window_duration_minutes": -60 },
                            { "id": "missing", "usedPercent": 10.0 }
                        ]
                    }]
                }
            }
        });
        let windows = extract_agy_usage_windows(&payload);
        let by_id = |id: &str| {
            windows
                .iter()
                .find(|w| w.window_id == id)
                .map(|w| w.window_minutes)
        };
        assert_eq!(by_id("pos-a"), Some(Some(300)));
        assert_eq!(by_id("pos-b"), Some(Some(10_080)));
        assert_eq!(by_id("zero"), Some(None));
        assert_eq!(by_id("neg"), Some(None));
        assert_eq!(by_id("missing"), Some(None));
    }
}
