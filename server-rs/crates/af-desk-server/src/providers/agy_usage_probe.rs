use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use af_redact::{
    is_sensitive_json_key, redact_sensitive_text_untruncated, scan_secret_spans,
    strip_untrusted_control_and_bidi_chars,
};
use chrono::{DateTime, TimeZone, Utc};
use serde_json::Value;

use crate::agy_account::is_legacy_agy_alias;
use crate::providers::ProviderDescriptor;
use crate::providers::drivers::{json_f64, non_empty_trimmed};
use crate::session_runner::{
    CliRateLimitWindow, parse_generic_rate_limits, text_indicates_auth_error,
};
use crate::setup_status::{SetupCheck, fix_cmd, parse_version};

pub const AGY_USAGE_PROBE_ENABLED: bool = false;
pub const AGY_USAGE_PROBE_ALLOW_ISOLATED_ACCOUNTS: bool = false;
pub const AGY_USAGE_PROBE_MIN_VERSION: (u64, u64, u64) = (1, 5, 22);
pub const AGY_USAGE_PROBE_CACHE_TTL: Duration = Duration::from_secs(300);
pub const AGY_USAGE_PROBE_TIMEOUT: Duration = Duration::from_secs(15);
pub const CLASS_B_OFF_ENV: &str = "AFDESK_B_OFF";
pub const AGY_PROBE_VERSION_ARGS: [&str; 1] = ["--version"];
pub const AGY_PROBE_USAGE_JSON_ARGS: [&str; 2] = ["usage", "--json"];
pub const AGY_PROBE_STRIP_PARENT_ENV_KEYS: [&str; 3] =
    ["CLAUDECODE", "CODEX_THREAD_ID", "AF_HOST_SESSION"];
pub const AGY_PROBE_STRIP_PARENT_ENV_PREFIX: &str = "ANTIGRAVITY_";

pub fn is_parent_session_env_key(key: &str) -> bool {
    AGY_PROBE_STRIP_PARENT_ENV_KEYS.contains(&key)
        || key.starts_with(AGY_PROBE_STRIP_PARENT_ENV_PREFIX)
}

const MAX_WINDOW_ID_CHARS: usize = 80;
const QUOTA_CONTAINER_KEYS: [&str; 8] = [
    "windows",
    "rateLimits",
    "rate_limits",
    "buckets",
    "quotas",
    "models",
    "limits",
    "tiers",
];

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
    let is_legacy = acc
        .get("id")
        .and_then(Value::as_str)
        .is_some_and(is_legacy_agy_alias);
    !is_legacy && acc.get("profileIsolation").and_then(Value::as_str) == Some("isolated_dir")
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

    pub fn with_class_b_off(mut self, off: bool) -> Self {
        self.class_b_off = Some(off);
        self
    }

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
        if is_agy_usage_command_success(obj)
            || explicit_auth == Some(true)
            || !windows.is_empty()
            || has_valid_quota_container(obj)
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

fn is_agy_usage_command_success(obj: &serde_json::Map<String, Value>) -> bool {
    let status_ok = obj
        .get("status")
        .and_then(Value::as_str)
        .is_some_and(|s| s.trim().eq_ignore_ascii_case("success"));
    let cmd_ok = obj
        .get("command")
        .and_then(|c| c.get("name"))
        .and_then(Value::as_str)
        .is_some_and(|n| n.trim().eq_ignore_ascii_case("usage"));
    status_ok && cmd_ok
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
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return false;
    }
    if text_indicates_auth_error(trimmed) {
        return true;
    }
    let lower = trimmed.to_ascii_lowercase();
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

fn has_valid_quota_container(obj: &serde_json::Map<String, Value>) -> bool {
    if has_non_null_error(obj) {
        return false;
    }
    QUOTA_CONTAINER_KEYS.iter().any(|key| match obj.get(*key) {
        Some(Value::Array(_)) => true,
        Some(Value::Object(map)) => !map.is_empty(),
        None | Some(Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_)) => false,
    })
}

pub fn extract_agy_usage_windows(val: &Value) -> Vec<CliRateLimitWindow> {
    let mut out = Vec::new();
    if let Some(groups) = val
        .pointer("/command/data/groups")
        .and_then(Value::as_array)
    {
        extract_agy_grouped_buckets(groups, &mut out);
        return out;
    }

    parse_generic_rate_limits(val, &mut out);
    sanitize_windows(&mut out);

    if let Some(obj) = val.as_object() {
        for key in QUOTA_CONTAINER_KEYS {
            if let Some(container) = obj.get(key) {
                parse_agy_window_container(container, &mut out);
            }
        }
        if let Some(plan) = obj.get("plan").filter(|v| v.is_object()) {
            parse_agy_window_container(plan, &mut out);
        }
        if let Some(win) = parse_agy_window_item(val, None) {
            upsert_window(&mut out, win);
        }
    }
    out
}

fn extract_agy_grouped_buckets(groups: &[Value], out: &mut Vec<CliRateLimitWindow>) {
    let mut raw_id_counts: HashMap<String, usize> = HashMap::new();
    for group in groups {
        if let Some(buckets) = group.get("buckets").and_then(Value::as_array) {
            for bucket in buckets {
                if let Some(raw_id) = non_empty_trimmed(bucket.get("id")) {
                    *raw_id_counts.entry(raw_id).or_insert(0) += 1;
                }
            }
        }
    }

    for (group_idx, group) in groups.iter().enumerate() {
        let safe_group_name = non_empty_trimmed(group.get("name"))
            .as_deref()
            .and_then(sanitize_window_id)
            .unwrap_or_else(|| format!("group-{group_idx}"));
        let Some(buckets) = group.get("buckets").and_then(Value::as_array) else {
            continue;
        };
        for (bucket_idx, bucket) in buckets.iter().enumerate() {
            let Some(obj) = bucket.as_object() else {
                continue;
            };
            let used_percent = extract_used_percent(bucket);
            let resets_at = extract_resets_at(bucket);
            let recognized_status =
                parse_rate_limit_status(non_empty_trimmed(obj.get("status")).as_deref());
            if used_percent.is_none() && resets_at.is_none() && recognized_status.is_none() {
                continue;
            }
            let safe_window = non_empty_trimmed(obj.get("window"))
                .as_deref()
                .and_then(sanitize_window_id);
            let candidate_id = if let Some(raw_id) = non_empty_trimmed(obj.get("id")) {
                let Some(clean_id) = sanitize_window_id(&raw_id) else {
                    continue;
                };
                if raw_id_counts.get(&raw_id).copied().unwrap_or(0) <= 1 {
                    clean_id
                } else {
                    match safe_window.as_deref() {
                        Some(win) if !clean_id.eq_ignore_ascii_case(win) => {
                            format!("{safe_group_name}:{clean_id}:{win}")
                        }
                        Some(_) | None => format!("{safe_group_name}:{clean_id}"),
                    }
                }
            } else {
                match safe_window.as_deref() {
                    Some(win) => format!("{safe_group_name}:{win}"),
                    None => format!("{safe_group_name}:{bucket_idx}"),
                }
            };
            let Some(mut window_id) = sanitize_window_id(&candidate_id) else {
                continue;
            };
            if out.iter().any(|existing| existing.window_id == window_id) {
                let deduped = format!("{window_id}:{bucket_idx}");
                let Some(clean_deduped) = sanitize_window_id(&deduped) else {
                    continue;
                };
                window_id = clean_deduped;
            }
            let status = normalize_status(recognized_status, used_percent);
            upsert_window(
                out,
                CliRateLimitWindow {
                    window_id,
                    status,
                    used_percent,
                    resets_at,
                },
            );
        }
    }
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
        w.resets_at = w.resets_at.as_deref().and_then(sanitize_reset_iso);
        true
    });
}

fn parse_agy_window_container(container: &Value, out: &mut Vec<CliRateLimitWindow>) {
    let mut generic = Vec::new();
    parse_generic_rate_limits(container, &mut generic);
    sanitize_windows(&mut generic);
    for win in generic {
        upsert_window(out, win);
    }

    match container {
        Value::Array(items) => {
            for item in items {
                if let Some(win) = parse_agy_window_item(item, None) {
                    upsert_window(out, win);
                }
            }
        }
        Value::Object(map) => {
            for (k, v) in map {
                if is_sensitive_json_key(k) {
                    continue;
                }
                if let Some(arr) = v.as_array() {
                    for item in arr {
                        if let Some(win) = parse_agy_window_item(item, Some(k)) {
                            upsert_window(out, win);
                        }
                    }
                } else if v.is_object()
                    && let Some(win) = parse_agy_window_item(v, Some(k))
                {
                    upsert_window(out, win);
                }
            }
        }
        Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) => {}
    }
}

fn parse_agy_window_item(item: &Value, fallback_key: Option<&str>) -> Option<CliRateLimitWindow> {
    let obj = item.as_object()?;
    let used_percent = extract_used_percent(item);
    let recognized_status =
        parse_rate_limit_status(non_empty_trimmed(obj.get("status")).as_deref());
    let resets_at = extract_resets_at(item);
    if used_percent.is_none() && recognized_status.is_none() && resets_at.is_none() {
        return None;
    }

    let raw_id = non_empty_trimmed(obj.get("window_id"))
        .or_else(|| non_empty_trimmed(obj.get("windowId")))
        .or_else(|| non_empty_trimmed(obj.get("bucket")))
        .or_else(|| non_empty_trimmed(obj.get("modelId")))
        .or_else(|| non_empty_trimmed(obj.get("model")))
        .or_else(|| non_empty_trimmed(obj.get("id")))
        .or_else(|| fallback_key.map(ToString::to_string))
        .or_else(|| non_empty_trimmed(obj.get("name")))
        .or_else(|| non_empty_trimmed(obj.get("label")))?;
    let window_id = sanitize_window_id(&raw_id)?;
    let status = normalize_status(recognized_status, used_percent);

    Some(CliRateLimitWindow {
        window_id,
        status,
        used_percent,
        resets_at,
    })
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

fn sanitize_window_id(raw: &str) -> Option<String> {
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
    Some(trimmed.chars().take(MAX_WINDOW_ID_CHARS).collect())
}

fn parse_rate_limit_status(raw: Option<&str>) -> Option<&'static str> {
    let text = raw?;
    let lower = text.trim().to_ascii_lowercase();
    match lower.as_str() {
        "restricted" | "blocked" | "denied" | "suspended" => Some("restricted"),
        "limited" | "exhausted" | "exceeded" | "throttled" | "rate_limited" => Some("limited"),
        "warning" | "low" => Some("warning"),
        "allowed" | "normal" => Some("allowed"),
        _ => None,
    }
}

fn normalize_status(recognized: Option<&'static str>, used_percent: Option<f64>) -> String {
    if let Some(status) = recognized {
        return status.to_string();
    }
    match used_percent {
        Some(pct) if pct >= 100.0 => "limited".to_string(),
        Some(pct) if pct >= 85.0 => "warning".to_string(),
        Some(_) | None => "allowed".to_string(),
    }
}

fn upsert_window(out: &mut Vec<CliRateLimitWindow>, entry: CliRateLimitWindow) {
    if let Some(existing) = out.iter_mut().find(|w| w.window_id == entry.window_id) {
        *existing = entry;
    } else {
        out.push(entry);
    }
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
struct AgyQuotaCacheKey {
    bin_path: PathBuf,
    agy_home: String,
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
}

impl AgyQuotaProbeCache {
    pub fn read_fresh_cached(
        &self,
        bin_path: &Path,
        agy_home: &str,
        ttl: Duration,
    ) -> Option<Option<Vec<CliRateLimitWindow>>> {
        let key = AgyQuotaCacheKey {
            bin_path: bin_path.to_path_buf(),
            agy_home: agy_home.to_string(),
        };
        let guard = self
            .entries
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let entry = guard.get(&key)?;
        if entry.checked_at.elapsed() >= ttl {
            return None;
        }
        Some(entry.windows.clone())
    }

    pub fn store(&self, bin_path: &Path, agy_home: &str, windows: Option<Vec<CliRateLimitWindow>>) {
        let key = AgyQuotaCacheKey {
            bin_path: bin_path.to_path_buf(),
            agy_home: agy_home.to_string(),
        };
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
