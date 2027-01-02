use std::time::Duration;

use af_desk_db::validation::truncate_utf8_chars;
use af_redact::redact_sensitive_text_untruncated;
use serde_json::{Value, json};

pub use crate::cli_turn_types::{
    CliRateLimitWindow, CliTurnError, ToolProfile, TurnPermissionPolicy,
};
use crate::providers::SupportedProvider;
use crate::providers::drivers::{
    json_f64, json_i64, json_object_has_error_signal, non_empty_trimmed, parse_json_objects_rev,
};

const DEFAULT_INACTIVITY_TIMEOUT_SECS: u64 = 600;
/// Codex server-side startup budget before client startup timeout expires.
pub const CODEX_SERVER_STARTUP_TIMEOUT: Duration = Duration::from_secs(15);
/// Codex client startup wait timeout; strictly greater than `CODEX_SERVER_STARTUP_TIMEOUT`.
pub const CODEX_CLIENT_STARTUP_TIMEOUT: Duration = Duration::from_secs(30);
pub(crate) const MIN_PROGRESS_HEARTBEAT_INTERVAL: Duration = Duration::from_millis(10);
pub const MAX_ERROR_MESSAGE_CHARS: usize = 2000;
/// Hard byte cap for buffered provider CLI stdout (1 MiB).
pub const MAX_CLI_STDOUT_BYTES: usize = 1_048_576;
/// Hard byte cap for buffered provider CLI stderr (64 KiB).
pub const MAX_CLI_STDERR_BYTES: usize = 65_536;

const MAX_TOOL_EVENTS_PER_OUTPUT: usize = 32;
const MAX_TOOL_EVENT_DETAIL_CHARS: usize = 120;

pub(crate) fn effective_permission_policy(
    tool_profile: ToolProfile,
    requested: TurnPermissionPolicy,
) -> TurnPermissionPolicy {
    match tool_profile {
        ToolProfile::ReadOnlyExplorer => TurnPermissionPolicy::ReadOnly,
        ToolProfile::NoTools => {
            if requested == TurnPermissionPolicy::ReadOnly {
                TurnPermissionPolicy::ReadOnly
            } else {
                TurnPermissionPolicy::UnattendedReject
            }
        }
        ToolProfile::WriteWorker => requested,
    }
}

pub(crate) fn effective_tool_profile_for_policy(
    tool_profile: ToolProfile,
    policy: TurnPermissionPolicy,
) -> ToolProfile {
    match policy {
        TurnPermissionPolicy::UnattendedReject => ToolProfile::NoTools,
        TurnPermissionPolicy::ReadOnly => match tool_profile {
            ToolProfile::NoTools => ToolProfile::NoTools,
            ToolProfile::ReadOnlyExplorer | ToolProfile::WriteWorker => {
                ToolProfile::ReadOnlyExplorer
            }
        },
        TurnPermissionPolicy::BotWorkspaceWrite
        | TurnPermissionPolicy::Supervised
        | TurnPermissionPolicy::WorkspaceAutoEdit
        | TurnPermissionPolicy::FullBypass => tool_profile,
    }
}

/// Resolves the structural tool profile for a session role.
pub fn tool_profile_for_session_role(role: &str) -> ToolProfile {
    match role.trim().to_ascii_lowercase().as_str() {
        "orchestrator" | "pm" | "explorer" | "researcher" | "readonly" | "read-only" => {
            ToolProfile::ReadOnlyExplorer
        }
        _ => ToolProfile::WriteWorker,
    }
}

/// Lifecycle trace identifiers correlating provider invocations across `@bot` handoffs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InvocationTrace {
    pub invocation_id: String,
    pub parent_invocation_id: Option<String>,
}

impl InvocationTrace {
    /// Creates a new root invocation trace with no parent.
    pub fn root() -> Self {
        Self {
            invocation_id: uuid::Uuid::new_v4().to_string(),
            parent_invocation_id: None,
        }
    }

    /// Creates a child invocation trace linked to `parent_invocation_id`.
    pub fn child(parent_invocation_id: impl Into<String>) -> Self {
        Self {
            invocation_id: uuid::Uuid::new_v4().to_string(),
            parent_invocation_id: Some(parent_invocation_id.into()),
        }
    }
}

fn sanitize_activity_text(raw: &str, max_chars: usize) -> String {
    let redacted = redact_sensitive_text_untruncated(raw);
    let collapsed = redacted.split_whitespace().collect::<Vec<_>>().join(" ");
    truncate_utf8_chars(&collapsed, max_chars).to_owned()
}

pub fn push_activity_event(out: &mut Vec<Value>, kind: &str, name: &str, detail: &str) {
    if out.len() >= MAX_TOOL_EVENTS_PER_OUTPUT {
        return;
    }
    let clean_kind = match kind {
        "skill" => "skill",
        "bot" => "bot",
        _ => "tool",
    };
    let clean_name = sanitize_activity_text(name, MAX_TOOL_EVENT_DETAIL_CHARS);
    if clean_name.is_empty() {
        return;
    }
    let clean_detail = sanitize_activity_text(detail, MAX_TOOL_EVENT_DETAIL_CHARS);
    let entry = json!({
        "tool": clean_name,
        "status": "done",
        "kind": clean_kind,
        "name": clean_name,
        "detail": clean_detail,
        "summary": clean_detail,
    });
    if !out.contains(&entry) {
        out.push(entry);
    }
}

pub(crate) fn summarize_tool_input(input: Option<&Value>) -> String {
    let Some(val) = input else {
        return String::new();
    };
    if let Some(s) = val.as_str() {
        return sanitize_activity_text(s, MAX_TOOL_EVENT_DETAIL_CHARS);
    }
    if let Some(obj) = val.as_object() {
        for key in [
            "command",
            "cmd",
            "query",
            "file_path",
            "path",
            "pattern",
            "url",
            "skill",
            "tool",
            "prompt",
        ] {
            if let Some(text) = obj.get(key).and_then(Value::as_str)
                && !text.trim().is_empty()
            {
                return sanitize_activity_text(text, MAX_TOOL_EVENT_DETAIL_CHARS);
            }
        }
        if let Some(first_path) = obj
            .get("changes")
            .and_then(Value::as_array)
            .and_then(|arr| arr.first())
            .and_then(|c| c.get("path"))
            .and_then(Value::as_str)
        {
            return sanitize_activity_text(first_path, MAX_TOOL_EVENT_DETAIL_CHARS);
        }
    }
    String::new()
}

pub(crate) fn extract_preformatted_activity_events(val: &Value, out: &mut Vec<Value>) {
    let Some(arr) = val
        .get("toolEvents")
        .or_else(|| val.get("tool_events"))
        .and_then(Value::as_array)
    else {
        return;
    };
    for item in arr {
        let Some(name) = item
            .get("name")
            .or_else(|| item.get("tool"))
            .and_then(Value::as_str)
        else {
            continue;
        };
        let kind = item.get("kind").and_then(Value::as_str).unwrap_or("tool");
        let detail = item.get("detail").and_then(Value::as_str).unwrap_or("");
        push_activity_event(out, kind, name, detail);
    }
}

fn extract_tool_entry_from_object(obj: &Value, out: &mut Vec<Value>) {
    let name = obj
        .get("name")
        .or_else(|| obj.get("tool"))
        .or_else(|| obj.get("toolName"))
        .or_else(|| obj.get("function").and_then(|func| func.get("name")))
        .and_then(Value::as_str);
    let Some(name) = name else {
        return;
    };
    let input = obj
        .get("input")
        .or_else(|| obj.get("arguments"))
        .or_else(|| obj.get("args"))
        .or_else(|| obj.get("function").and_then(|func| func.get("arguments")));
    if name.eq_ignore_ascii_case("Skill") {
        let skill_name = input
            .and_then(|i| i.get("skill").or_else(|| i.get("name")))
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(name);
        let detail = input
            .and_then(|i| i.get("args"))
            .and_then(Value::as_str)
            .unwrap_or("");
        push_activity_event(out, "skill", skill_name, detail);
    } else {
        push_activity_event(out, "tool", name, &summarize_tool_input(input));
    }
}

pub fn extract_claude_or_agy_tool_events(val: &Value, out: &mut Vec<Value>, depth: usize) {
    if depth >= 6 || out.len() >= MAX_TOOL_EVENTS_PER_OUTPUT {
        return;
    }
    match val {
        Value::Array(items) => {
            for item in items {
                extract_claude_or_agy_tool_events(item, out, depth + 1);
            }
        }
        Value::Object(map) => {
            extract_preformatted_activity_events(val, out);
            if matches!(
                map.get("type").and_then(Value::as_str),
                Some("tool_use" | "tool_call" | "function_call")
            ) {
                extract_tool_entry_from_object(val, out);
            }
            for list_key in ["tool_calls", "toolCalls", "tools", "tool_uses", "toolUses"] {
                if list_key == "tools" && (val["type"] == "system" || val["subtype"] == "init") {
                    continue;
                }
                if let Some(Value::Array(entries)) = map.get(list_key) {
                    for entry in entries {
                        if let Some(name) = entry.as_str() {
                            push_activity_event(out, "tool", name, "");
                        } else if entry.is_object() {
                            extract_tool_entry_from_object(entry, out);
                        }
                    }
                }
            }
            for child_key in [
                "content",
                "message",
                "messages",
                "result",
                "response",
                "parts",
                "candidates",
            ] {
                if let Some(child) = map.get(child_key) {
                    extract_claude_or_agy_tool_events(child, out, depth + 1);
                }
            }
        }
        _ => {}
    }
}

pub(crate) fn extract_codex_item_tool_event(item: &Value, out: &mut Vec<Value>) {
    match item.get("type").and_then(Value::as_str) {
        Some("command_execution") => {
            let detail = item.get("command").and_then(Value::as_str).unwrap_or("");
            push_activity_event(out, "tool", "command_execution", detail);
        }
        Some("mcp_tool_call") => {
            let name = item
                .get("tool")
                .or_else(|| item.get("name"))
                .or_else(|| item.get("toolName"))
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
                .unwrap_or("mcp_tool_call");
            let detail = item
                .get("server")
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
                .map(str::to_owned)
                .unwrap_or_else(|| {
                    summarize_tool_input(item.get("arguments").or_else(|| item.get("input")))
                });
            push_activity_event(out, "tool", name, &detail);
        }
        Some("web_search") => {
            let detail = item.get("query").and_then(Value::as_str).unwrap_or("");
            push_activity_event(out, "tool", "web_search", detail);
        }
        Some("file_change") => {
            if let Some(changes) = item.get("changes").and_then(Value::as_array) {
                for change in changes {
                    if out.len() >= MAX_TOOL_EVENTS_PER_OUTPUT {
                        break;
                    }
                    if let Some(path) = change.get("path").and_then(Value::as_str) {
                        push_activity_event(out, "tool", "file_change", path);
                    }
                }
            }
        }
        Some("tool_call" | "function_call" | "tool_use" | "custom_tool_call") => {
            extract_tool_entry_from_object(item, out);
        }
        _ => {}
    }
}

fn parse_resets_at_value(val: Option<&Value>) -> Option<String> {
    let val = val?;
    if let Some(s) = val.as_str() {
        let trimmed = s.trim();
        if trimmed.is_empty() {
            return None;
        }
        if let Ok(num) = trimmed.parse::<f64>()
            && num.is_finite()
            && num > 0.0
        {
            return unix_to_rfc3339(num);
        }
        return Some(trimmed.to_string());
    }
    if let Some(num) = val.as_f64()
        && num.is_finite()
        && num > 0.0
    {
        return unix_to_rfc3339(num);
    }
    None
}

fn unix_to_rfc3339(raw: f64) -> Option<String> {
    let millis = if raw >= 10_000_000_000.0 {
        raw.round() as i64
    } else {
        (raw * 1000.0).round() as i64
    };
    chrono::DateTime::from_timestamp_millis(millis)
        .map(|dt| dt.to_rfc3339_opts(chrono::SecondsFormat::Secs, true))
}

fn normalize_claude_window_id(raw: &str) -> String {
    match raw.trim() {
        "five_hour" => "5h".to_string(),
        "seven_day" => "weekly".to_string(),
        "seven_day_opus" => "weekly-opus".to_string(),
        "seven_day_sonnet" => "weekly-sonnet".to_string(),
        "" => "unknown".to_string(),
        other => other.to_string(),
    }
}

fn explicit_claude_window_minutes(raw: &str) -> Option<i64> {
    match raw.trim() {
        "five_hour" => Some(300),
        "seven_day" | "seven_day_opus" | "seven_day_sonnet" => Some(10_080),
        _ => None,
    }
}

pub(crate) fn extract_window_minutes(value: &Value) -> Option<i64> {
    json_i64(
        value,
        &[
            "window_minutes",
            "windowMinutes",
            "windowDurationMins",
            "window_duration_mins",
            "windowDurationMinutes",
            "window_duration_minutes",
        ],
    )
    .filter(|&m| m > 0)
}

fn normalize_codex_window_id(window_minutes: Option<i64>, fallback: &str) -> String {
    match window_minutes {
        Some(300) => "5h".to_string(),
        Some(10_080) => "weekly".to_string(),
        Some(m) if m > 0 && m % 1440 == 0 => format!("{}d", m / 1440),
        Some(m) if m > 0 && m % 60 == 0 => format!("{}h", m / 60),
        Some(m) if m > 0 => format!("{m}m"),
        _ => fallback.to_string(),
    }
}

fn normalize_rate_limit_status(
    raw: Option<&str>,
    used_percent: Option<f64>,
    reached: bool,
) -> String {
    if reached {
        return "limited".into();
    }
    if let Some(status) = raw.map(str::trim).filter(|s| !s.is_empty()) {
        return match status.to_ascii_lowercase().as_str() {
            "rejected" | "limited" => "limited".to_string(),
            "allowed_warning" | "warning" => "warning".to_string(),
            "allowed" | "ok" => "ok".to_string(),
            other => other.to_string(),
        };
    }
    if used_percent.is_some_and(|p| p >= 100.0) {
        "limited".to_string()
    } else if used_percent.is_some_and(|p| p >= 80.0) {
        "warning".to_string()
    } else {
        "ok".to_string()
    }
}

pub(crate) fn upsert_rate_limit_entry(
    out: &mut Vec<CliRateLimitWindow>,
    mut entry: CliRateLimitWindow,
) {
    if let Some(existing) = out.iter_mut().find(|w| w.window_id == entry.window_id) {
        entry.window_minutes = entry.window_minutes.or(existing.window_minutes);
        *existing = entry;
    } else {
        out.push(entry);
    }
}

fn extract_rate_limit_used_percent(value: &Value, scale_unit_utilization: bool) -> Option<f64> {
    if let Some(used) = json_f64(
        value,
        &[
            "used_percent",
            "usedPercent",
            "used_percentage",
            "usedPercentage",
        ],
    )
    .filter(|v| v.is_finite())
    {
        return Some(used.clamp(0.0, 100.0));
    }
    if let Some(util) = json_f64(value, &["utilization"]).filter(|v| v.is_finite()) {
        let pct = if scale_unit_utilization && (0.0..=1.0).contains(&util) {
            util * 100.0
        } else {
            util
        };
        return Some(pct.clamp(0.0, 100.0));
    }
    json_f64(
        value,
        &[
            "remaining_percent",
            "remainingPercent",
            "remaining_percentage",
            "remainingPercentage",
        ],
    )
    .filter(|v| v.is_finite())
    .map(|rem| (100.0 - rem).clamp(0.0, 100.0))
}

fn parse_claude_rate_limit_info(info: &Value, out: &mut Vec<CliRateLimitWindow>) {
    let Some(obj) = info.as_object() else {
        return;
    };
    let explicit_id = non_empty_trimmed(info.get("rateLimitType"))
        .or_else(|| non_empty_trimmed(info.get("rate_limit_type")))
        .or_else(|| non_empty_trimmed(info.get("window_id")))
        .or_else(|| non_empty_trimmed(info.get("windowId")))
        .or_else(|| non_empty_trimmed(info.get("id")));
    if explicit_id.is_none()
        && [
            "five_hour",
            "seven_day",
            "seven_day_opus",
            "seven_day_sonnet",
        ]
        .iter()
        .any(|k| obj.get(*k).is_some_and(Value::is_object))
    {
        parse_generic_rate_limits_with_scale(info, out, true);
        return;
    }
    let raw_id = explicit_id.unwrap_or_else(|| "unknown".to_string());
    let window_id = normalize_claude_window_id(&raw_id);
    let used_percent = extract_rate_limit_used_percent(info, true);
    let raw_status = non_empty_trimmed(info.get("status"));
    let status = normalize_rate_limit_status(raw_status.as_deref(), used_percent, false);
    let resets_at = parse_resets_at_value(info.get("resetsAt").or_else(|| info.get("resets_at")));
    let window_minutes =
        extract_window_minutes(info).or_else(|| explicit_claude_window_minutes(&raw_id));
    upsert_rate_limit_entry(
        out,
        CliRateLimitWindow {
            window_id,
            status,
            used_percent,
            resets_at,
            window_minutes,
        },
    );
}

pub(crate) fn parse_generic_rate_limits(container: &Value, out: &mut Vec<CliRateLimitWindow>) {
    parse_generic_rate_limits_with_scale(container, out, false);
}

fn parse_generic_rate_limits_with_scale(
    container: &Value,
    out: &mut Vec<CliRateLimitWindow>,
    scale_unit_utilization: bool,
) {
    if let Some(arr) = container.as_array() {
        for item in arr {
            if let Some(win_id) = non_empty_trimmed(item.get("window_id"))
                .or_else(|| non_empty_trimmed(item.get("windowId")))
                .or_else(|| non_empty_trimmed(item.get("id")))
            {
                let used_percent = extract_rate_limit_used_percent(item, true);
                let raw_status = non_empty_trimmed(item.get("status"));
                let status =
                    normalize_rate_limit_status(raw_status.as_deref(), used_percent, false);
                let resets_at =
                    parse_resets_at_value(item.get("resets_at").or_else(|| item.get("resetsAt")));
                let window_minutes = extract_window_minutes(item)
                    .or_else(|| explicit_claude_window_minutes(&win_id));
                upsert_rate_limit_entry(
                    out,
                    CliRateLimitWindow {
                        window_id: normalize_claude_window_id(&win_id),
                        status,
                        used_percent,
                        resets_at,
                        window_minutes,
                    },
                );
            }
        }
        return;
    }

    let Some(obj) = container.as_object() else {
        return;
    };
    let reached = obj
        .get("rate_limit_reached_type")
        .or_else(|| obj.get("rateLimitReachedType"));
    if reached.and_then(Value::as_str).is_some_and(|r| {
        !matches!(r, "primary" | "secondary") || !obj.get(r).is_some_and(Value::is_object)
    }) || obj.get("spendControlReached").and_then(Value::as_bool) == Some(true)
    {
        upsert_rate_limit_entry(
            out,
            CliRateLimitWindow {
                window_id: "account".into(),
                status: "restricted".into(),
                used_percent: None,
                resets_at: None,
                window_minutes: None,
            },
        );
    }
    for slot in ["primary", "secondary"] {
        if let Some(w) = obj.get(slot).filter(|v| v.is_object()) {
            let used_percent = extract_rate_limit_used_percent(w, scale_unit_utilization);
            let window_minutes = extract_window_minutes(w);
            let window_id = non_empty_trimmed(w.get("window_id"))
                .or_else(|| non_empty_trimmed(w.get("windowId")))
                .or_else(|| non_empty_trimmed(w.get("id")))
                .unwrap_or_else(|| normalize_codex_window_id(window_minutes, slot));
            let raw_status = non_empty_trimmed(w.get("status"));
            let status = normalize_rate_limit_status(
                raw_status.as_deref(),
                used_percent,
                reached.and_then(Value::as_str) == Some(slot),
            );
            let resets_at = parse_resets_at_value(w.get("resets_at").or_else(|| w.get("resetsAt")));
            upsert_rate_limit_entry(
                out,
                CliRateLimitWindow {
                    window_id,
                    status,
                    used_percent,
                    resets_at,
                    window_minutes,
                },
            );
        }
    }
    for (key, mapped, default_minutes) in [
        ("five_hour", "5h", 300),
        ("seven_day", "weekly", 10_080),
        ("seven_day_opus", "weekly-opus", 10_080),
        ("seven_day_sonnet", "weekly-sonnet", 10_080),
    ] {
        if let Some(w) = obj.get(key).filter(|v| v.is_object()) {
            let used_percent = extract_rate_limit_used_percent(w, scale_unit_utilization);
            let raw_status = non_empty_trimmed(w.get("status"));
            let status = normalize_rate_limit_status(raw_status.as_deref(), used_percent, false);
            let resets_at = parse_resets_at_value(w.get("resets_at").or_else(|| w.get("resetsAt")));
            let window_minutes = extract_window_minutes(w).or(Some(default_minutes));
            upsert_rate_limit_entry(
                out,
                CliRateLimitWindow {
                    window_id: mapped.to_string(),
                    status,
                    used_percent,
                    resets_at,
                    window_minutes,
                },
            );
        }
    }
}

pub fn collect_rate_limits_from_value(val: &Value, out: &mut Vec<CliRateLimitWindow>) {
    if let Some(info) = val.get("rate_limit_info") {
        parse_claude_rate_limit_info(info, out);
    } else if val.get("type").and_then(Value::as_str) == Some("rate_limit_event") {
        parse_claude_rate_limit_info(val, out);
    }
    if let Some(events) = val.get("rate_limit_events").and_then(Value::as_array) {
        for ev in events {
            collect_rate_limits_from_value(ev, out);
        }
    }
    for container in [
        Some(val),
        val.get("payload"),
        val.get("msg"),
        val.get("info"),
        val.get("params")
            .filter(|_| val["method"] == "account/rateLimits/updated"),
    ]
    .into_iter()
    .flatten()
    {
        crate::providers::codex::collect_codex_rate_limits(container, out);
    }
}

fn extract_direct_json_error_message(val: &Value) -> Option<String> {
    non_empty_trimmed(val.get("result"))
        .or_else(|| {
            val.get("error")
                .and_then(|e| non_empty_trimmed(e.get("message")))
        })
        .or_else(|| non_empty_trimmed(val.get("error")))
        .or_else(|| non_empty_trimmed(val.get("message")))
        .or_else(|| {
            val.get("error")
                .and_then(|e| e.get("error"))
                .and_then(|e| non_empty_trimmed(e.get("message")))
        })
        .or_else(|| non_empty_trimmed(val.get("detail")))
        .or_else(|| non_empty_trimmed(val.get("error_description")))
}

fn unwrap_embedded_json_object(raw: &str) -> Option<(Option<String>, Value)> {
    let trimmed = raw.trim();
    let start = trimmed.find('{')?;
    let end = trimmed.rfind('}')?;
    if start >= end {
        return None;
    }
    let nested = serde_json::from_str::<Value>(&trimmed[start..=end]).ok()?;
    if !nested.is_object() {
        return None;
    }
    let prefix = trimmed[..start].trim().trim_end_matches(':').trim();
    let prefix_opt = (!prefix.is_empty()).then(|| prefix.to_string());
    Some((prefix_opt, nested))
}

fn strip_embedded_json_message(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if let Some((prefix_opt, nested)) = unwrap_embedded_json_object(trimmed) {
        if let Some(inner) = extract_direct_json_error_message(&nested) {
            return strip_embedded_json_message(&inner).or(prefix_opt);
        }
        return prefix_opt;
    }
    (!trimmed.is_empty()).then(|| trimmed.to_string())
}

fn extract_clean_json_error_message(val: &Value) -> Option<String> {
    let raw = extract_direct_json_error_message(val)?;
    strip_embedded_json_message(&raw)
}

fn find_structured_error_object(raw: &str) -> Option<Value> {
    let objects = parse_json_objects_rev(raw);
    if let Some(with_msg) = objects.iter().find(|obj| {
        json_object_has_error_signal(obj) && extract_clean_json_error_message(obj).is_some()
    }) {
        return Some(with_msg.clone());
    }
    objects.into_iter().find(json_object_has_error_signal)
}

fn collect_error_tags(val: &Value) -> Vec<String> {
    let candidates = [
        val.get("api_error"),
        val.get("api_error_type"),
        val.get("code"),
        val.get("error").and_then(|e| e.get("type")),
        val.get("error").and_then(|e| e.get("code")),
    ];
    candidates
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty())
        .collect()
}

fn extract_http_status_code(val: &Value) -> Option<i64> {
    val.get("api_error_status")
        .and_then(Value::as_i64)
        .or_else(|| val.get("status").and_then(Value::as_i64))
        .or_else(|| {
            val.get("error")
                .and_then(|e| e.get("status"))
                .and_then(Value::as_i64)
        })
        .or_else(|| {
            val.get("error")
                .and_then(|e| e.get("code"))
                .and_then(Value::as_i64)
        })
}

fn text_indicates_http_429(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    lower.contains("http 429")
        || lower.contains("status 429")
        || lower.contains("status: 429")
        || lower.contains("error: 429")
        || lower.contains("error 429")
        || lower.contains("429 too many requests")
}

pub(crate) fn text_indicates_rate_limit(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    lower.contains("usage limit")
        || lower.contains("hit your limit")
        || lower.contains("rate limit")
        || lower.contains("rate_limit")
        || lower.contains("usage_limit_reached")
        || lower.contains("weekly limit")
        || lower.contains("quota exceeded")
        || lower.contains("too many requests")
        || text_indicates_http_429(&lower)
}

pub(crate) fn text_indicates_auth_error(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    lower.contains("failed to authenticate")
        || lower.contains("oauth session expired")
        || lower.contains("session expired")
        || lower.contains("session has expired")
        || lower.contains("could not be refreshed")
        || lower.contains("invalid_grant")
        || lower.contains("re-authenticate")
        || lower.contains("reauthenticate")
        || lower.contains("not logged in")
        || lower.contains("please log in")
        || lower.contains("please login")
        || lower.contains("login required")
        || lower.contains("authentication expired")
        || lower.contains("auth expired")
        || lower.contains("credentials expired")
        || lower.contains("refresh token revoked")
        || lower.contains("invalid api key")
        || lower.contains("invalid x-api-key")
        || lower.contains("token expired")
        || lower.contains("expired token")
        || lower.contains("unauthenticated")
        || lower.contains("not authenticated")
}

pub(crate) fn text_indicates_unsupported_model(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    lower.contains("model is not supported")
        || lower.contains("not supported when using codex")
        || lower.contains("unsupported model")
        || lower.contains("unsupported_model")
        || lower.contains("model_not_found")
        || lower.contains("model not found")
        || lower.contains("does not exist or you do not have access")
}

pub(crate) fn text_indicates_context_full(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    lower.contains("prompt is too long")
        || lower.contains("blocking_limit")
        || lower.contains("context_length_exceeded")
        || lower.contains("context length exceeded")
        || lower.contains("maximum context length")
        || lower.contains("exceeds the context window")
        || lower.contains("exceeded the context window")
        || lower.contains("context window exceeded")
        || lower.contains("context window limit")
        || lower.contains("input is too long")
        || lower.contains("prompt is too large")
        || lower.contains("too many tokens")
}

fn provider_display_label(provider: &str) -> &str {
    if let Ok(official) = SupportedProvider::from_id(provider) {
        return official.descriptor().display_name;
    }
    let trimmed = provider.trim();
    if trimmed.is_empty() { "CLI" } else { trimmed }
}

fn provider_switch_alternatives(provider: &str, disabled: &[String]) -> String {
    let current = SupportedProvider::from_id(provider).ok();
    SupportedProvider::ALL
        .into_iter()
        .filter(|candidate| Some(*candidate) != current)
        .map(SupportedProvider::id)
        .filter(|id| !af_desk_db::is_provider_disabled(id, disabled))
        .collect::<Vec<_>>()
        .join(", ")
}

pub(crate) fn has_provider_switch_alternative(provider: &str, disabled: &[String]) -> bool {
    !provider_switch_alternatives(provider, disabled).is_empty()
}

fn provider_login_hint(provider: &str) -> Option<&'static str> {
    SupportedProvider::from_id(provider).map_or(Some("CLI 로그인"), |p| {
        p.descriptor().setup.sign_in_command()
    })
}

pub(crate) fn format_usage_limit_message(
    provider: &str,
    human_reason: &str,
    disabled: &[String],
) -> String {
    let label = provider_display_label(provider);
    let alts = provider_switch_alternatives(provider, disabled);
    if alts.is_empty() {
        return format!(
            "{label} 사용 한도에 도달했습니다: {human_reason}\n현재 사용 가능한 다른 프로바이더가 없습니다. 다른 계정으로 전환하거나 한도가 초기화된 뒤 다시 시도해주세요."
        );
    }
    format!(
        "{label} 사용 한도에 도달했습니다: {human_reason}\n하단 모델 선택에서 다른 프로바이더({alts})나 계정으로 전환해 이어서 진행할 수 있습니다."
    )
}

pub(crate) fn format_auth_required_message(provider: &str, human_reason: &str) -> String {
    let label = provider_display_label(provider);
    let Some(login_hint) = provider_login_hint(provider) else {
        return format!(
            "{label} 인증이 필요합니다: {human_reason}\n이 프로바이더는 로그인 명령이 없습니다. 모델 서버의 인증 설정을 확인한 뒤 다시 시도해주세요."
        );
    };
    format!(
        "{label} 인증이 필요합니다: {human_reason}\n터미널에서 `{login_hint}` 실행 또는 설정에서 로그인한 뒤 다시 시도해주세요."
    )
}

pub(crate) fn format_unsupported_model_message(provider: &str, human_reason: &str) -> String {
    let label = provider_display_label(provider);
    format!(
        "{label}에서 선택한 모델이 지원되지 않습니다: {human_reason}\n하단 모델 선택이나 봇 설정에서 기본값 또는 지원 모델로 변경한 뒤 다시 시도해주세요."
    )
}

pub(crate) fn format_context_full_message(provider: &str, human_reason: &str) -> String {
    let label = provider_display_label(provider);
    format!(
        "{label} 컨텍스트 한도에 도달했습니다: {human_reason}\n이전 대화 연결을 초기화했으므로 다음 턴에서 요약된 문맥으로 이어서 진행됩니다."
    )
}

fn reset_hint(text: &str) -> Option<String> {
    let hint = text.lines().next()?.trim();
    if hint.is_empty() || hint.chars().count() > 120 {
        return None;
    }
    Some(redact_sensitive_text_untruncated(hint))
}

fn structured_reset_hint(error: &Value) -> Option<String> {
    [error, &error["error"]]
        .into_iter()
        .flat_map(|value| [value.get("resetsAt"), value.get("resets_at")])
        .flatten()
        .filter_map(Value::as_str)
        .find_map(reset_hint)
}

struct CliErrorPolicy<'a> {
    fallback_code: &'static str,
    allow_unsupported_model_text: bool,
    disabled_providers: &'a [String],
}

fn classify_error_from_parts(
    provider: &str,
    human_reason: Option<String>,
    raw_hint: Option<&str>,
    status_code: Option<i64>,
    tags: &[String],
    options: CliErrorPolicy<'_>,
) -> CliTurnError {
    let CliErrorPolicy {
        fallback_code,
        allow_unsupported_model_text,
        disabled_providers,
    } = options;
    let classified_failure = crate::account_auth_runtime::classify_cli_failure(
        status_code.and_then(|v| u16::try_from(v).ok()),
        tags,
        raw_hint,
        human_reason.as_deref(),
        false,
    );

    let has_plain_text_429 = raw_hint.is_some_and(text_indicates_http_429)
        || human_reason.as_deref().is_some_and(text_indicates_http_429);

    if status_code != Some(429)
        && !has_plain_text_429
        && let Some(ref classified) = classified_failure
        && classified.failure_class
            == crate::account_auth_runtime::AccountFailureClass::BillingInactive
    {
        let reason = human_reason.unwrap_or_else(|| classified.message_prefix.to_string());
        let msg = format!("{} ({reason})", classified.message_prefix);
        return CliTurnError {
            code: classified.code,
            message: truncate_utf8_chars(&msg, MAX_ERROR_MESSAGE_CHARS).to_string(),
            resets_at: None,
            usage: None,
        };
    }

    let is_rate_limit = status_code == Some(429)
        || tags.iter().any(|t| {
            t == "usage_limit_reached"
                || t.contains("rate_limit")
                || t.contains("quota")
                || t == "too_many_requests"
        })
        || raw_hint.is_some_and(text_indicates_rate_limit)
        || human_reason
            .as_deref()
            .is_some_and(text_indicates_rate_limit);

    if is_rate_limit {
        let reason =
            human_reason.unwrap_or_else(|| "요청 또는 사용량 한도를 초과했습니다".to_string());
        let msg = format_usage_limit_message(provider, &reason, disabled_providers);
        return CliTurnError {
            code: "usage_limit_reached",
            message: truncate_utf8_chars(&msg, MAX_ERROR_MESSAGE_CHARS).to_string(),
            resets_at: reason
                .split_once(" · resets ")
                .and_then(|(_, hint)| reset_hint(hint)),
            usage: None,
        };
    }

    if let Some(classified) = classified_failure {
        let reason = human_reason.unwrap_or_else(|| classified.message_prefix.to_string());
        let msg = if classified.code == "auth_required" {
            format_auth_required_message(provider, &reason)
        } else {
            format!("{} ({reason})", classified.message_prefix)
        };
        return CliTurnError {
            code: classified.code,
            message: truncate_utf8_chars(&msg, MAX_ERROR_MESSAGE_CHARS).to_string(),
            resets_at: None,
            usage: None,
        };
    }

    let is_explicit_auth = raw_hint.is_some_and(text_indicates_auth_error)
        || human_reason
            .as_deref()
            .is_some_and(text_indicates_auth_error);

    if is_explicit_auth {
        let reason =
            human_reason.unwrap_or_else(|| "인증이 만료되었거나 로그인이 필요합니다".to_string());
        let msg = format_auth_required_message(provider, &reason);
        return CliTurnError {
            code: "auth_required",
            message: truncate_utf8_chars(&msg, MAX_ERROR_MESSAGE_CHARS).to_string(),
            resets_at: None,
            usage: None,
        };
    }

    let is_unsupported_model = tags.iter().any(|t| {
        t == "unsupported_model" || t == "model_not_found" || t.contains("unsupported_model")
    }) || (allow_unsupported_model_text
        && (raw_hint.is_some_and(text_indicates_unsupported_model)
            || human_reason
                .as_deref()
                .is_some_and(text_indicates_unsupported_model)));

    if is_unsupported_model {
        let reason = human_reason
            .unwrap_or_else(|| "선택한 모델이 현재 계정/CLI에서 지원되지 않습니다".to_string());
        let msg = format_unsupported_model_message(provider, &reason);
        return CliTurnError {
            code: "unsupported_model",
            message: truncate_utf8_chars(&msg, MAX_ERROR_MESSAGE_CHARS).to_string(),
            resets_at: None,
            usage: None,
        };
    }

    let is_context_full = tags.iter().any(|t| {
        t == "context_full"
            || t == "context_length_exceeded"
            || t == "blocking_limit"
            || t.contains("context_length")
            || t.contains("prompt_too_long")
    }) || raw_hint.is_some_and(text_indicates_context_full)
        || human_reason
            .as_deref()
            .is_some_and(text_indicates_context_full);

    if is_context_full {
        let reason = human_reason
            .unwrap_or_else(|| "프롬프트 길이가 모델 컨텍스트 한도를 초과했습니다".to_string());
        let msg = format_context_full_message(provider, &reason);
        return CliTurnError {
            code: "context_full",
            message: truncate_utf8_chars(&msg, MAX_ERROR_MESSAGE_CHARS).to_string(),
            resets_at: None,
            usage: None,
        };
    }

    let label = provider_display_label(provider);
    let reason = human_reason.unwrap_or_else(|| format!("{label} CLI 실행 중 오류가 발생했습니다"));
    CliTurnError {
        code: fallback_code,
        message: truncate_utf8_chars(&reason, MAX_ERROR_MESSAGE_CHARS).to_string(),
        resets_at: None,
        usage: None,
    }
}

pub fn classify_cli_turn_error(
    provider: &str,
    stdout: &str,
    stderr: &str,
    exit_code: Option<i32>,
    disabled_providers: &[String],
) -> CliTurnError {
    let structured = find_structured_error_object(stdout)
        .map(|obj| (obj, stderr.trim()))
        .or_else(|| find_structured_error_object(stderr).map(|obj| (obj, stdout.trim())));

    if let Some((err_obj, alt_stream)) = structured {
        let raw_direct = extract_direct_json_error_message(&err_obj);
        let embedded = raw_direct.as_deref().and_then(unwrap_embedded_json_object);
        let mut human_reason = extract_clean_json_error_message(&err_obj);
        if human_reason.is_none()
            && !alt_stream.is_empty()
            && parse_json_objects_rev(alt_stream).is_empty()
        {
            human_reason = strip_embedded_json_message(alt_stream);
        }

        let status_code = extract_http_status_code(&err_obj).or_else(|| {
            embedded
                .as_ref()
                .and_then(|(_, nested)| extract_http_status_code(nested))
        });
        let mut tags = collect_error_tags(&err_obj);
        if let Some((_, nested)) = &embedded {
            tags.extend(collect_error_tags(nested));
        }

        let resets_at = structured_reset_hint(&err_obj).or_else(|| {
            embedded
                .as_ref()
                .and_then(|(_, nested)| structured_reset_hint(nested))
        });
        return classify_error_from_parts(
            provider,
            human_reason,
            raw_direct.as_deref(),
            status_code,
            &tags,
            CliErrorPolicy {
                fallback_code: "cli_error",
                allow_unsupported_model_text: true,
                disabled_providers,
            },
        )
        .with_reset_hint(resets_at);
    }

    let from_stderr = !stderr.trim().is_empty();
    let plain = if from_stderr {
        stderr.trim().to_string()
    } else if !stdout.trim().is_empty() {
        stdout.trim().to_string()
    } else {
        format!(
            "Provider CLI exited with status {}",
            exit_code.map_or_else(|| "signal".to_string(), |c| c.to_string())
        )
    };

    if let Some((_, nested)) = unwrap_embedded_json_object(&plain) {
        let clean = strip_embedded_json_message(&plain);
        let status_code = extract_http_status_code(&nested);
        let tags = collect_error_tags(&nested);
        return classify_error_from_parts(
            provider,
            clean,
            Some(&plain),
            status_code,
            &tags,
            CliErrorPolicy {
                fallback_code: "cli_exit_nonzero",
                allow_unsupported_model_text: true,
                disabled_providers,
            },
        )
        .with_reset_hint(structured_reset_hint(&nested));
    }

    classify_error_from_parts(
        provider,
        Some(plain),
        None,
        None,
        &[],
        CliErrorPolicy {
            fallback_code: "cli_exit_nonzero",
            allow_unsupported_model_text: from_stderr,
            disabled_providers,
        },
    )
}

pub fn inactivity_timeout_duration() -> Duration {
    let secs = std::env::var("AFDESK_INACTIVITY_TIMEOUT_SECS")
        .ok()
        .and_then(|raw| raw.trim().parse::<u64>().ok())
        .filter(|&s| s > 0)
        .unwrap_or(DEFAULT_INACTIVITY_TIMEOUT_SECS);
    Duration::from_secs(secs)
}

pub(crate) fn codex_startup_timeout_duration() -> Duration {
    if let Ok(raw) = std::env::var("AFDESK_CODEX_STARTUP_TIMEOUT_MS")
        && let Ok(ms) = raw.trim().parse::<u64>()
        && ms > 0
    {
        return Duration::from_millis(ms);
    }
    validate_codex_startup_timeouts(CODEX_CLIENT_STARTUP_TIMEOUT, CODEX_SERVER_STARTUP_TIMEOUT)
        .expect("codex client startup timeout must exceed server startup timeout");
    CODEX_CLIENT_STARTUP_TIMEOUT
}

pub fn validate_codex_startup_timeouts(
    client: Duration,
    server: Duration,
) -> Result<(), &'static str> {
    if client.is_zero() || server.is_zero() {
        return Err("codex startup timeouts must be positive");
    }
    if client <= server {
        return Err("codex client startup timeout must exceed server startup timeout");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{CliRateLimitWindow, upsert_rate_limit_entry};

    #[test]
    fn upsert_rate_limit_entry_preserves_existing_window_minutes_when_missing() {
        let mut windows = Vec::new();
        upsert_rate_limit_entry(
            &mut windows,
            CliRateLimitWindow {
                window_id: "5h".to_string(),
                status: "ok".to_string(),
                used_percent: Some(20.0),
                resets_at: None,
                window_minutes: Some(300),
            },
        );
        upsert_rate_limit_entry(
            &mut windows,
            CliRateLimitWindow {
                window_id: "5h".to_string(),
                status: "warning".to_string(),
                used_percent: Some(85.0),
                resets_at: None,
                window_minutes: None,
            },
        );
        assert_eq!(windows.len(), 1);
        assert_eq!(windows[0].status, "warning");
        assert_eq!(windows[0].used_percent, Some(85.0));
        assert_eq!(windows[0].window_minutes, Some(300));

        upsert_rate_limit_entry(
            &mut windows,
            CliRateLimitWindow {
                window_id: "5h".to_string(),
                status: "limited".to_string(),
                used_percent: Some(100.0),
                resets_at: None,
                window_minutes: Some(360),
            },
        );
        assert_eq!(windows[0].window_minutes, Some(360));
    }

    #[test]
    fn billing_error_402_and_no_allowance_classify_as_billing_inactive_not_rate_limit() {
        let billing_402 = super::classify_cli_turn_error(
            "claude",
            r#"{"type":"error","error":{"status":402,"code":"billing_error","message":"no subscription allowance / quota unavailable"}}"#,
            "",
            Some(1),
            &[],
        );
        assert_eq!(billing_402.code, "billing_inactive");

        let no_allowance = super::classify_cli_turn_error(
            "codex",
            r#"{"type":"error","error":{"code":"no_allowance","message":"No subscription allowance for this CLI account"}}"#,
            "",
            Some(1),
            &[],
        );
        assert_eq!(no_allowance.code, "billing_inactive");

        let rate_429 = super::classify_cli_turn_error(
            "claude",
            r#"{"type":"error","error":{"status":429,"code":"billing_error","message":"rate limit exceeded"}}"#,
            "",
            Some(1),
            &[],
        );
        assert_eq!(rate_429.code, "usage_limit_reached");

        let plain_429 = super::classify_cli_turn_error(
            "claude",
            r#"{"type":"error","error":{"code":"billing_error","message":"HTTP 429 too many requests"}}"#,
            "",
            Some(1),
            &[],
        );
        assert_eq!(plain_429.code, "usage_limit_reached");

        let combined_quota_unavail = super::classify_cli_turn_error(
            "claude",
            r#"{"type":"error","error":{"code":"billing_error","message":"quota api unavailable"}}"#,
            "",
            Some(1),
            &[],
        );
        assert_eq!(combined_quota_unavail.code, "billing_inactive");

        assert!(!af_desk_db::is_retryable_failure_code("billing_inactive"));
        assert!(!af_desk_db::is_retryable_failure_code(
            "subscription_suspended"
        ));
    }

    #[test]
    fn http_400_unsupported_model_is_not_shadowed_by_model_restricted() {
        let tagged = super::classify_cli_turn_error(
            "codex",
            r#"{"type":"error","error":{"status":400,"code":"unsupported_model","message":"The requested model is not supported"}}"#,
            "",
            Some(1),
            &[],
        );
        assert_eq!(tagged.code, "unsupported_model");

        let tagged_plan_phrase = super::classify_cli_turn_error(
            "codex",
            r#"{"type":"error","error":{"status":400,"code":"unsupported_model","message":"The requested model is not supported on your plan"}}"#,
            "",
            Some(1),
            &[],
        );
        assert_eq!(tagged_plan_phrase.code, "unsupported_model");

        let plain_stderr = super::classify_cli_turn_error(
            "codex",
            "",
            "The requested model is not supported",
            Some(1),
            &[],
        );
        assert_eq!(plain_stderr.code, "unsupported_model");
    }

    #[test]
    fn usage_limit_message_excludes_disabled_providers_and_avoids_empty_parens() {
        #[cfg(not(feature = "synthetic-provider"))]
        let expected_partial = "agy, grok";
        #[cfg(feature = "synthetic-provider")]
        let expected_partial = "agy, grok, synthetic, synthetic-local";
        #[cfg(not(feature = "synthetic-provider"))]
        let all_others = ["codex", "agy", "grok"];
        #[cfg(feature = "synthetic-provider")]
        let all_others = ["codex", "agy", "grok", "synthetic", "synthetic-local"];

        let disabled_one = vec!["codex".to_string(), "codex".to_string()];
        let partial = super::format_usage_limit_message("claude-code", "limit", &disabled_one);
        let expected_hint =
            format!("하단 모델 선택에서 다른 프로바이더({expected_partial})나 계정으로 전환");
        assert!(partial.contains(&expected_hint), "unexpected: {partial}");

        let all_disabled: Vec<String> = all_others.into_iter().map(ToString::to_string).collect();
        let empty = super::format_usage_limit_message("claude", "limit", &all_disabled);
        assert!(!empty.contains("()"), "empty parens in: {empty}");
        assert!(
            !empty.contains("다른 프로바이더("),
            "impossible switch hint in: {empty}"
        );
        assert!(
            empty.contains("현재 사용 가능한 다른 프로바이더가 없습니다"),
            "missing fallback hint in: {empty}"
        );
    }
}
