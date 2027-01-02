use serde_json::{Value, json};

use crate::error::DbError;

pub const IDLE_COMPACTION_DEFAULT_MIN_USED_PERCENT: u8 = 50;
pub const IDLE_COMPACTION_MIN_USED_PERCENT_FLOOR: u8 = 40;
pub const IDLE_COMPACTION_MIN_USED_PERCENT_CEILING: u8 = 90;

const SECTION_KEY: &str = "compaction";
const ENABLED_KEY: &str = "idleCompactEnabled";
const MIN_USED_PERCENT_KEY: &str = "idleCompactMinUsedPercent";

pub fn direct_api_fixed_host(harness: &str) -> Option<&'static str> {
    match harness {
        "anthropic-messages" => Some("api.anthropic.com"),
        "openai-responses" => Some("api.openai.com"),
        "google-generate-content" => Some("generativelanguage.googleapis.com"),
        _ => None,
    }
}

fn parse_enabled(raw: Option<&Value>) -> Option<bool> {
    match raw {
        None | Some(Value::Null) => Some(false),
        Some(value) => value.as_bool(),
    }
}

fn parse_min_used_percent(raw: Option<&Value>) -> Option<u8> {
    match raw {
        None | Some(Value::Null) => Some(IDLE_COMPACTION_DEFAULT_MIN_USED_PERCENT),
        Some(value) => value
            .as_i64()
            .and_then(|pct| u8::try_from(pct).ok())
            .filter(|pct| {
                (IDLE_COMPACTION_MIN_USED_PERCENT_FLOOR..=IDLE_COMPACTION_MIN_USED_PERCENT_CEILING)
                    .contains(pct)
            }),
    }
}

fn invalid_idle_setting(message: String) -> DbError {
    DbError::InvalidInput {
        code: "invalid_compaction_threshold",
        message,
    }
}

pub fn validate_idle_compaction_patch(patch: &Value) -> Result<(), DbError> {
    let Some(section) = patch.get(SECTION_KEY).and_then(Value::as_object) else {
        return Ok(());
    };
    if parse_enabled(section.get(ENABLED_KEY)).is_none() {
        return Err(invalid_idle_setting(format!(
            "{SECTION_KEY}.{ENABLED_KEY} must be a boolean or null"
        )));
    }
    if parse_min_used_percent(section.get(MIN_USED_PERCENT_KEY)).is_none() {
        return Err(invalid_idle_setting(format!(
            "{SECTION_KEY}.{MIN_USED_PERCENT_KEY} must be an integer between \
             {IDLE_COMPACTION_MIN_USED_PERCENT_FLOOR} and \
             {IDLE_COMPACTION_MIN_USED_PERCENT_CEILING} or null"
        )));
    }
    Ok(())
}

fn write_idle_fields(settings: &mut Value, enabled: bool, min_used_percent: u8) {
    let Some(root) = settings.as_object_mut() else {
        return;
    };
    let section = root
        .entry(SECTION_KEY.to_string())
        .or_insert_with(|| json!({}));
    if !section.is_object() {
        *section = json!({});
    }
    section[ENABLED_KEY] = json!(enabled);
    section[MIN_USED_PERCENT_KEY] = json!(min_used_percent);
}

pub fn effective_idle_compaction_fields(settings: &Value) -> (bool, u8) {
    let section = settings.get(SECTION_KEY);
    let enabled = parse_enabled(section.and_then(|s| s.get(ENABLED_KEY)));
    let min_used_percent =
        parse_min_used_percent(section.and_then(|s| s.get(MIN_USED_PERCENT_KEY)));
    match (enabled, min_used_percent) {
        (Some(enabled), Some(pct)) => (enabled, pct),
        _ => (false, IDLE_COMPACTION_DEFAULT_MIN_USED_PERCENT),
    }
}

pub fn normalize_idle_compaction_fields(settings: &mut Value) {
    let (enabled, min_used_percent) = effective_idle_compaction_fields(settings);
    write_idle_fields(settings, enabled, min_used_percent);
}

pub fn settle_idle_compaction_fields(settings: &mut Value, patch: &Value) {
    if patch.get(SECTION_KEY).is_some() {
        normalize_idle_compaction_fields(settings);
    }
}

pub fn is_map_delete_container(path: &[&str]) -> bool {
    matches!(
        path,
        ["projects"]
            | ["skillSourceChoices"]
            | ["projects", _, "skillSourceChoices"]
            | ["models", "custom"]
            | ["models", "hidden"]
            | ["providers", "fallbacks"]
            | ["providers", "projects"]
            | ["providers", "projects", _]
            | ["imageGeneration", "projects"]
            | ["tokenSaver", "projects"]
            | ["af", "workflowDefaults"]
    )
}

pub fn validate_completion_checks_setting(pid: &str, value: &Value) -> Result<(), DbError> {
    let Some(obj) = value.as_object() else {
        return Err(DbError::InvalidInput {
            code: "invalid_settings_patch",
            message: format!("projects.{pid}.completionChecks must be an object"),
        });
    };
    for key in obj.keys() {
        if !matches!(key.as_str(), "enabled" | "approvedHash" | "approvedAt") {
            return Err(DbError::InvalidInput {
                code: "invalid_settings_patch",
                message: format!("Unknown field projects.{pid}.completionChecks.{key}"),
            });
        }
    }
    let enabled = match obj.get("enabled") {
        Some(v) => v.as_bool().ok_or_else(|| DbError::InvalidInput {
            code: "invalid_settings_patch",
            message: format!("projects.{pid}.completionChecks.enabled must be a boolean"),
        })?,
        None => {
            return Err(DbError::InvalidInput {
                code: "invalid_settings_patch",
                message: format!("projects.{pid}.completionChecks.enabled is required"),
            });
        }
    };
    for key in ["approvedHash", "approvedAt"] {
        if let Some(v) = obj.get(key)
            && !v.is_null()
            && !v.is_string()
        {
            return Err(DbError::InvalidInput {
                code: "invalid_settings_patch",
                message: format!("projects.{pid}.completionChecks.{key} must be a string or null"),
            });
        }
    }
    if enabled
        && obj
            .get("approvedHash")
            .and_then(Value::as_str)
            .map(str::trim)
            .is_none_or(str::is_empty)
    {
        return Err(DbError::InvalidInput {
            code: "invalid_settings_patch",
            message: format!(
                "projects.{pid}.completionChecks.approvedHash is required when enabled"
            ),
        });
    }
    Ok(())
}

pub fn normalize_autonomy_level(raw: Option<&str>) -> Option<&'static str> {
    match raw.map(str::trim).map(str::to_ascii_lowercase).as_deref() {
        Some("read_only" | "readonly" | "read-only") => Some("read_only"),
        Some("supervised") => Some("supervised"),
        Some("auto") => Some("auto"),
        Some("full") => Some("full"),
        _ => None,
    }
}

pub fn is_unattended_started_by(started_by: &Value) -> bool {
    let kind = match started_by {
        Value::String(s) => s.trim(),
        Value::Object(obj) => obj
            .get("kind")
            .or_else(|| obj.get("type"))
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or_default(),
        _ => "",
    };
    !kind.is_empty() && !kind.eq_ignore_ascii_case("human") && !kind.eq_ignore_ascii_case("user")
}
