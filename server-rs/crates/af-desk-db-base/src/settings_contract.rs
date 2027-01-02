use std::collections::HashSet;

use af_protocol::image_engines::ImageEngine;
use af_protocol::providers::ProviderId;
use chrono::DateTime;
use serde_json::{Map, Value, json};

use crate::settings::{
    AF_ATTACH_SAFE_INTEGER_MAX, BOTS_OPT_IN_BOOL_KEYS, LSP_OPT_IN_BOOL_KEYS, LimitResumeMode,
    PROVIDERS_OPT_IN_BOOL_KEYS, RESPONSE_STYLE_CUSTOM_TEXT_MAX_CHARS, SESSIONS_BOOL_KEYS,
    SETTINGS_SCHEMA_VERSION, TokenSaverLevel, is_valid_http_endpoint_host,
    is_valid_response_style_preset, is_valid_team_turn_limit, normalize_autonomy_level,
    normalize_theme_mode, normalize_ui_locale, read_settings_schema_version,
    validate_team_turn_limit,
};
use af_desk_db_core::DbError;

pub(crate) const ROLE_DEFAULT_KEYS: &[&str] =
    &["orchestrator", "pm", "agent", "reviewer", "proposer"];
const UTILITY_MODEL_JOB_KEYS: &[&str] = &[
    "followups",
    "readAloudSummary",
    "sessionTitles",
    "noticeSummaries",
    "handoffSummaries",
];
const FAILOVER_SCOPE_KEYS: &[&str] = &["bots", "sessions"];
const OBSOLETE_FAILOVER_SCOPE_KEYS: &[&str] = &["roles", "afPreStart"];
const NOTIFICATION_CATEGORY_KEYS: &[&str] = &[
    "needs_you",
    "failure",
    "factory",
    "automation",
    "turn_completed",
];
const AF_PROGRESS_KEYS: &[&str] = &[
    "providerBackoffDeadlineMs",
    "ciDeadlineMs",
    "workerTurnDeadlineMs",
    "maxRetries",
];
const DESKTOP_BOOL_KEYS: &[&str] = &["launchAtLogin", "closeToTray", "keepAwake", "nativeBrowser"];

pub(crate) fn invalid_patch(message: impl Into<String>) -> DbError {
    DbError::InvalidInput {
        code: "invalid_settings_patch",
        message: message.into(),
    }
}

fn require_object<'a>(val: &'a Value, name: &str) -> Result<&'a Map<String, Value>, DbError> {
    val.as_object()
        .ok_or_else(|| invalid_patch(format!("{name} must be an object")))
}

pub(crate) fn is_valid_provider_id(raw: &str) -> bool {
    let bytes = raw.as_bytes();
    !bytes.is_empty()
        && bytes.len() <= 40
        && bytes[0].is_ascii_lowercase()
        && bytes[1..]
            .iter()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == b'-')
}

pub(crate) fn is_valid_provider_account_id(raw: &str) -> bool {
    let bytes = raw.as_bytes();
    !bytes.is_empty()
        && bytes.len() <= 80
        && (bytes[0].is_ascii_lowercase() || bytes[0].is_ascii_digit())
        && bytes[1..].iter().all(|&c| {
            c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, b':' | b'_' | b'-')
        })
}

pub fn is_valid_reasoning_effort(raw: &str) -> bool {
    matches!(raw, "minimal" | "low" | "medium" | "high" | "xhigh" | "max")
}

fn is_valid_route_slot(raw: &str) -> bool {
    matches!(
        raw,
        "orchestrator"
            | "pm"
            | "code_implement"
            | "code_review"
            | "code_propose"
            | "bot_turn"
            | "bot_draft"
            | "bot_polish"
    )
}

fn is_valid_dictation_engine(raw: &str) -> bool {
    matches!(raw, "browser" | "elevenlabs" | "openai" | "local")
}

fn is_valid_whisper_model(raw: &str) -> bool {
    matches!(
        raw,
        "tiny" | "tiny.en" | "base" | "base.en" | "small" | "small.en"
    )
}

fn is_valid_read_aloud_engine(raw: &str) -> bool {
    matches!(raw, "browser" | "elevenlabs")
}

fn is_valid_read_aloud_content(raw: &str) -> bool {
    matches!(raw, "summary" | "full")
}

fn is_valid_image_engine(raw: &str) -> bool {
    matches!(raw, "auto" | "none") || ImageEngine::from_id(raw).is_some()
}

fn is_valid_image_quality(raw: &str) -> bool {
    matches!(raw, "auto" | "low" | "medium" | "high")
}

fn is_valid_update_mode(raw: &str) -> bool {
    matches!(raw, "off" | "notify" | "auto")
}

fn is_valid_js_nonneg_int(val: &Value) -> bool {
    val.as_u64()
        .is_some_and(|n| n <= AF_ATTACH_SAFE_INTEGER_MAX)
}

fn is_valid_clock_hhmm(raw: &str) -> bool {
    let b = raw.as_bytes();
    if b.len() != 5 || b[2] != b':' {
        return false;
    }
    if !b[0].is_ascii_digit()
        || !b[1].is_ascii_digit()
        || !b[3].is_ascii_digit()
        || !b[4].is_ascii_digit()
    {
        return false;
    }
    let hour = (b[0] - b'0') * 10 + (b[1] - b'0');
    let minute = (b[3] - b'0') * 10 + (b[4] - b'0');
    hour <= 23 && minute <= 59
}

fn is_valid_quiet_hours(val: &Value) -> bool {
    let Some(obj) = val.as_object() else {
        return false;
    };
    obj.get("start")
        .and_then(Value::as_str)
        .is_some_and(is_valid_clock_hhmm)
        && obj
            .get("end")
            .and_then(Value::as_str)
            .is_some_and(is_valid_clock_hhmm)
        && obj.get("timezone").is_none_or(Value::is_string)
}

fn is_valid_iso_datetime(raw: &str) -> bool {
    DateTime::parse_from_rfc3339(raw).is_ok()
}

fn js_trimmed_str(raw: &str) -> &str {
    raw.trim_matches(|c: char| c == '\u{feff}' || (c.is_whitespace() && c != '\u{85}'))
}

fn js_trimmed_text(value: &Value, max_utf16: usize) -> Option<&str> {
    let text = js_trimmed_str(value.as_str()?);
    (!text.is_empty() && text.encode_utf16().count() <= max_utf16).then_some(text)
}

fn is_non_empty_string(value: &Value) -> bool {
    value.as_str().is_some_and(|s| !s.is_empty())
}

fn is_valid_model_ref(entry: &Value) -> bool {
    let Some(obj) = entry.as_object() else {
        return false;
    };
    obj.get("provider")
        .and_then(Value::as_str)
        .is_some_and(is_valid_provider_id)
        && obj.get("model").is_some_and(is_non_empty_string)
        && obj
            .get("effort")
            .is_none_or(|e| e.as_str().is_some_and(is_valid_reasoning_effort))
        && obj
            .get("accountId")
            .is_none_or(|id| id.as_str().is_some_and(is_valid_provider_account_id))
}

fn is_valid_workflow_provider(raw: &str) -> bool {
    ProviderId::resolve(raw).is_some()
}

fn is_valid_workflow_step_provider(raw: &str) -> bool {
    is_disable_target(crate::settings::normalize_provider_id(raw))
}

pub(crate) fn validate_settings_versions(settings: &Value) -> Result<(), DbError> {
    read_settings_schema_version(settings)?;
    if let Some(version) = settings.get("schemaVersion")
        && version.as_u64() != Some(SETTINGS_SCHEMA_VERSION)
    {
        return Err(invalid_patch(format!(
            "schemaVersion must be {SETTINGS_SCHEMA_VERSION}"
        )));
    }
    Ok(())
}

fn normalize_workflow_provider_field(obj: &mut Map<String, Value>) {
    if let Some(raw) = obj.get("provider").and_then(Value::as_str)
        && let Some(resolved) = ProviderId::resolve(raw)
        && raw != resolved.id()
    {
        obj.insert(
            "provider".to_string(),
            Value::String(resolved.id().to_string()),
        );
    }
}

pub(crate) fn normalize_workflow_defaults_providers_in_place(settings: &mut Value) {
    let Some(defaults) = settings
        .get_mut("af")
        .and_then(Value::as_object_mut)
        .and_then(|af| af.get_mut("workflowDefaults"))
        .and_then(Value::as_object_mut)
    else {
        return;
    };
    for entry in defaults.values_mut() {
        let Some(obj) = entry.as_object_mut() else {
            continue;
        };
        normalize_workflow_provider_field(obj);
        if let Some(steps) = obj.get_mut("steps").and_then(Value::as_object_mut) {
            for step in steps.values_mut() {
                if let Some(step_obj) = step.as_object_mut() {
                    normalize_workflow_provider_field(step_obj);
                }
            }
        }
    }
}

fn validate_role_defaults(val: &Value, path: &str) -> Result<(), DbError> {
    let obj = require_object(val, path)?;
    if let Some(provider) = obj.get("provider")
        && !provider.as_str().is_some_and(is_valid_provider_id)
    {
        return Err(invalid_patch(format!("{path}.provider is invalid")));
    }
    if let Some(model) = obj.get("model")
        && !model.is_null()
        && !model.is_string()
    {
        return Err(invalid_patch(format!(
            "{path}.model must be string or null"
        )));
    }
    if let Some(effort) = obj.get("effort")
        && !effort.is_null()
        && !effort.as_str().is_some_and(is_valid_reasoning_effort)
    {
        return Err(invalid_patch(format!("{path}.effort is invalid")));
    }
    Ok(())
}

fn validate_model_ref_list(val: &Value, path: &str, max_len: usize) -> Result<(), DbError> {
    let Some(arr) = val.as_array() else {
        return Err(invalid_patch(format!("{path} must be an array")));
    };
    if arr.len() > max_len {
        return Err(invalid_patch(format!(
            "{path} must have <= {max_len} entries"
        )));
    }
    if !arr.iter().all(is_valid_model_ref) {
        return Err(invalid_patch(format!("Invalid entry in {path}")));
    }
    Ok(())
}

fn validate_provider_slot_override(val: &Value, path: &str) -> Result<(), DbError> {
    let obj = require_object(val, path)?;
    if let Some(provider) = obj.get("provider")
        && !provider.as_str().is_some_and(is_valid_provider_id)
    {
        return Err(invalid_patch(format!("{path}.provider is invalid")));
    }
    if let Some(account_id) = obj.get("accountId")
        && !account_id.is_null()
        && !account_id
            .as_str()
            .is_some_and(is_valid_provider_account_id)
    {
        return Err(invalid_patch(format!("{path}.accountId is invalid")));
    }
    if let Some(model) = obj.get("model")
        && !model.is_null()
        && !is_non_empty_string(model)
    {
        return Err(invalid_patch(format!(
            "{path}.model must be a non-empty string or null"
        )));
    }
    if let Some(effort) = obj.get("effort")
        && !effort.is_null()
        && !effort.as_str().is_some_and(is_valid_reasoning_effort)
    {
        return Err(invalid_patch(format!("{path}.effort is invalid")));
    }
    if let Some(fallback) = obj.get("fallback") {
        validate_model_ref_list(fallback, &format!("{path}.fallback"), 6)?;
    }
    if let Some(timeout) = obj.get("timeoutMs")
        && !timeout
            .as_u64()
            .is_some_and(|ms| (1..=300_000).contains(&ms))
    {
        return Err(invalid_patch(format!(
            "{path}.timeoutMs must be an integer between 1 and 300000"
        )));
    }
    Ok(())
}

pub(crate) fn is_disable_target(id: &str) -> bool {
    crate::settings::is_known_provider_id(id) || crate::settings::is_direct_api_runtime_id(id)
}

fn is_stored_disable_target(id: &str) -> bool {
    is_valid_provider_id(id) && is_disable_target(crate::settings::normalize_provider_id(id))
}

fn validate_providers_contract(
    providers: &Value,
    allow_map_null_deletes: bool,
) -> Result<(), DbError> {
    let obj = require_object(providers, "providers")?;
    for role in ROLE_DEFAULT_KEYS {
        if let Some(role_val) = obj.get(*role) {
            validate_role_defaults(role_val, &format!("providers.{role}"))?;
        }
    }
    if let Some(fallbacks) = obj.get("fallbacks") {
        for (slot, list) in require_object(fallbacks, "providers.fallbacks")? {
            if allow_map_null_deletes && list.is_null() {
                continue;
            }
            if !is_valid_route_slot(slot) {
                return Err(invalid_patch(format!(
                    "Invalid route slot in providers.fallbacks: '{slot}'"
                )));
            }
            validate_model_ref_list(list, &format!("providers.fallbacks.{slot}"), 6)?;
        }
    }
    if let Some(projects) = obj.get("projects") {
        for (pid, entry) in require_object(projects, "providers.projects")? {
            if allow_map_null_deletes && entry.is_null() {
                continue;
            }
            for (slot, slot_val) in require_object(entry, &format!("providers.projects.{pid}"))? {
                if allow_map_null_deletes && slot_val.is_null() {
                    continue;
                }
                if !is_valid_route_slot(slot) {
                    return Err(invalid_patch(format!(
                        "Invalid route slot in providers.projects.{pid}: '{slot}'"
                    )));
                }
                validate_provider_slot_override(
                    slot_val,
                    &format!("providers.projects.{pid}.{slot}"),
                )?;
            }
        }
    }
    if obj
        .get("agyReadOnlySandbox")
        .is_some_and(|v| !v.is_boolean() && !v.is_null())
    {
        return Err(invalid_patch(
            "providers.agyReadOnlySandbox must be a boolean or null",
        ));
    }
    for field in PROVIDERS_OPT_IN_BOOL_KEYS {
        if obj.get(*field).is_some_and(|v| !v.is_boolean()) {
            return Err(invalid_patch(format!(
                "providers.{field} must be a boolean"
            )));
        }
    }
    if obj
        .get("autoSwitchOnLimit")
        .is_some_and(|v| !v.is_boolean())
    {
        return Err(invalid_patch(
            "providers.autoSwitchOnLimit must be a boolean",
        ));
    }
    if allow_map_null_deletes && obj.contains_key("failoverChain") {
        return Err(invalid_patch(
            "providers.failoverChain is obsolete and cannot be written",
        ));
    }
    if let Some(scopes) = obj.get("autoFailoverScopes") {
        let scopes_obj = require_object(scopes, "providers.autoFailoverScopes")?;
        if allow_map_null_deletes {
            for key in OBSOLETE_FAILOVER_SCOPE_KEYS {
                if scopes_obj.contains_key(*key) {
                    return Err(invalid_patch(format!(
                        "providers.autoFailoverScopes.{key} is obsolete and cannot be written"
                    )));
                }
            }
        }
        for key in FAILOVER_SCOPE_KEYS {
            if scopes_obj.get(*key).is_some_and(|v| !v.is_boolean()) {
                return Err(invalid_patch(format!(
                    "providers.autoFailoverScopes.{key} must be a boolean"
                )));
            }
        }
    }
    if let Some(cooldown) = obj.get("failoverCooldownMs")
        && !cooldown
            .as_u64()
            .is_some_and(|ms| (60_000..=86_400_000).contains(&ms))
    {
        return Err(invalid_patch(
            "providers.failoverCooldownMs must be an integer between 60000 and 86400000",
        ));
    }
    if allow_map_null_deletes && obj.contains_key("returnOnReset") {
        return Err(invalid_patch(
            "providers.returnOnReset is obsolete and cannot be written",
        ));
    }
    if let Some(disabled) = obj.get("disabled") {
        let Some(arr) = disabled.as_array() else {
            return Err(invalid_patch("providers.disabled must be an array"));
        };
        if !arr
            .iter()
            .all(|v| v.as_str().is_some_and(is_stored_disable_target))
        {
            return Err(invalid_patch("Invalid entry in providers.disabled"));
        }
    }
    if let Some(hosts) = obj.get("httpEndpointHosts") {
        let Some(arr) = hosts.as_array() else {
            return Err(invalid_patch(
                "providers.httpEndpointHosts must be an array",
            ));
        };
        if !arr
            .iter()
            .all(|v| v.as_str().is_some_and(is_valid_http_endpoint_host))
        {
            return Err(invalid_patch(
                "Invalid entry in providers.httpEndpointHosts",
            ));
        }
    }
    Ok(())
}

fn validate_utility_model_contract(val: &Value) -> Result<(), DbError> {
    let obj = require_object(val, "utilityModel")?;
    if let Some(provider) = obj.get("provider")
        && !provider.as_str().is_some_and(is_valid_provider_id)
    {
        return Err(invalid_patch("Invalid utilityModel.provider"));
    }
    if let Some(model) = obj.get("model")
        && !model.is_null()
        && !model.is_string()
    {
        return Err(invalid_patch("utilityModel.model must be a string or null"));
    }
    if let Some(jobs) = obj.get("jobs") {
        let jobs_obj = require_object(jobs, "utilityModel.jobs")?;
        for field in UTILITY_MODEL_JOB_KEYS {
            if jobs_obj.get(*field).is_some_and(|v| !v.is_boolean()) {
                return Err(invalid_patch(format!(
                    "utilityModel.jobs.{field} must be a boolean"
                )));
            }
        }
    }
    Ok(())
}

fn validate_custom_models(custom: &Value, allow_map_null_deletes: bool) -> Result<(), DbError> {
    for (provider, entries) in require_object(custom, "models.custom")? {
        if !is_valid_provider_id(provider) {
            if allow_map_null_deletes && entries.is_null() {
                continue;
            }
            return Err(invalid_patch(format!(
                "Invalid provider ID in models.custom: '{provider}'"
            )));
        }
        let Some(arr) = entries.as_array() else {
            return Err(invalid_patch(format!(
                "models.custom.{provider} must be an array"
            )));
        };
        let mut seen = HashSet::with_capacity(arr.len());
        for entry in arr {
            let Some(obj) = entry.as_object() else {
                return Err(invalid_patch(format!(
                    "models.custom.{provider} entries must be objects"
                )));
            };
            let Some(id) = obj.get("id").and_then(|v| js_trimmed_text(v, 200)) else {
                return Err(invalid_patch(format!(
                    "models.custom.{provider} entry id must be 1..=200 chars"
                )));
            };
            if !seen.insert(id) {
                return Err(invalid_patch(format!(
                    "Duplicate custom model id '{id}' in models.custom.{provider}"
                )));
            }
            if let Some(label) = obj.get("label")
                && js_trimmed_text(label, 100).is_none()
            {
                return Err(invalid_patch(format!(
                    "models.custom.{provider} entry label must be 1..=100 chars"
                )));
            }
        }
    }
    Ok(())
}

fn validate_models_contract(val: &Value, allow_map_null_deletes: bool) -> Result<(), DbError> {
    let obj = require_object(val, "models")?;
    if let Some(favorites) = obj.get("favorites") {
        let Some(arr) = favorites.as_array() else {
            return Err(invalid_patch("models.favorites must be an array"));
        };
        if !arr.iter().all(is_valid_model_ref) {
            return Err(invalid_patch("Invalid models.favorites entry"));
        }
    }
    if let Some(hidden) = obj.get("hidden") {
        for (provider, ids) in require_object(hidden, "models.hidden")? {
            if !is_valid_provider_id(provider) {
                if allow_map_null_deletes && ids.is_null() {
                    continue;
                }
                return Err(invalid_patch(format!(
                    "Invalid provider ID in models.hidden: '{provider}'"
                )));
            }
            let Some(arr) = ids.as_array() else {
                return Err(invalid_patch(format!(
                    "models.hidden.{provider} must be an array"
                )));
            };
            if !arr.iter().all(is_non_empty_string) {
                return Err(invalid_patch(format!(
                    "Invalid entry in models.hidden.{provider}"
                )));
            }
        }
    }
    if let Some(custom) = obj.get("custom") {
        validate_custom_models(custom, allow_map_null_deletes)?;
    }
    Ok(())
}

fn validate_followups_contract(val: &Value) -> Result<(), DbError> {
    let obj = require_object(val, "followups")?;
    for key in ["enabled", "sendOnClick"] {
        if obj.get(key).is_some_and(|v| !v.is_boolean()) {
            return Err(invalid_patch(format!("followups.{key} must be a boolean")));
        }
    }
    Ok(())
}

fn validate_voice_contract(val: &Value) -> Result<(), DbError> {
    let obj = require_object(val, "voice")?;
    if let Some(dictation) = obj.get("dictation") {
        let d = require_object(dictation, "voice.dictation")?;
        if let Some(engine) = d.get("engine")
            && !engine.as_str().is_some_and(is_valid_dictation_engine)
        {
            return Err(invalid_patch("Invalid voice.dictation.engine"));
        }
        for key in ["pushToTalkShortcut", "language"] {
            if let Some(v) = d.get(key)
                && !v.is_null()
                && !v.is_string()
            {
                return Err(invalid_patch(format!(
                    "voice.dictation.{key} must be string or null"
                )));
            }
        }
        if let Some(local) = d.get("local") {
            let l = require_object(local, "voice.dictation.local")?;
            if let Some(model) = l.get("model")
                && !model.as_str().is_some_and(is_valid_whisper_model)
            {
                return Err(invalid_patch("Invalid voice.dictation.local.model"));
            }
        }
    }
    if let Some(read_aloud) = obj.get("readAloud") {
        let r = require_object(read_aloud, "voice.readAloud")?;
        for key in ["enabled", "announceSpeaker", "onlyWhenUnfocused"] {
            if r.get(key).is_some_and(|v| !v.is_boolean()) {
                return Err(invalid_patch(format!(
                    "voice.readAloud.{key} must be a boolean"
                )));
            }
        }
        if let Some(engine) = r.get("engine")
            && !engine.as_str().is_some_and(is_valid_read_aloud_engine)
        {
            return Err(invalid_patch("Invalid voice.readAloud.engine"));
        }
        if let Some(voice) = r.get("voice")
            && !voice.is_null()
            && !voice.is_string()
        {
            return Err(invalid_patch(
                "voice.readAloud.voice must be string or null",
            ));
        }
        if let Some(content) = r.get("content")
            && !content.as_str().is_some_and(is_valid_read_aloud_content)
        {
            return Err(invalid_patch("Invalid voice.readAloud.content"));
        }
        if let Some(qh) = r.get("quietHours")
            && !qh.is_null()
            && !is_valid_quiet_hours(qh)
        {
            return Err(invalid_patch("Invalid voice.readAloud.quietHours"));
        }
    }
    Ok(())
}

fn validate_image_generation_contract(
    val: &Value,
    allow_map_null_deletes: bool,
) -> Result<(), DbError> {
    let obj = require_object(val, "imageGeneration")?;
    if let Some(engine) = obj.get("engine")
        && !engine.as_str().is_some_and(is_valid_image_engine)
    {
        return Err(invalid_patch("Invalid imageGeneration.engine"));
    }
    if obj.get("defaultSize").is_some_and(|v| !v.is_string()) {
        return Err(invalid_patch(
            "imageGeneration.defaultSize must be a string",
        ));
    }
    if let Some(quality) = obj.get("quality")
        && !quality.as_str().is_some_and(is_valid_image_quality)
    {
        return Err(invalid_patch("Invalid imageGeneration.quality"));
    }
    if let Some(cap) = obj.get("dailyCap")
        && !is_valid_js_nonneg_int(cap)
    {
        return Err(invalid_patch(
            "imageGeneration.dailyCap must be a non-negative integer",
        ));
    }
    if let Some(projects) = obj.get("projects") {
        for (pid, entry) in require_object(projects, "imageGeneration.projects")? {
            if allow_map_null_deletes && entry.is_null() {
                continue;
            }
            let p_obj = require_object(entry, &format!("imageGeneration.projects.{pid}"))?;
            if let Some(engine) = p_obj.get("engine")
                && !engine.as_str().is_some_and(is_valid_image_engine)
            {
                return Err(invalid_patch(format!(
                    "Invalid imageGeneration.projects.{pid}.engine"
                )));
            }
            if p_obj.get("defaultSize").is_some_and(|v| !v.is_string()) {
                return Err(invalid_patch(format!(
                    "imageGeneration.projects.{pid}.defaultSize must be a string"
                )));
            }
            if let Some(quality) = p_obj.get("quality")
                && !quality.as_str().is_some_and(is_valid_image_quality)
            {
                return Err(invalid_patch(format!(
                    "Invalid imageGeneration.projects.{pid}.quality"
                )));
            }
            if let Some(cap) = p_obj.get("dailyCap")
                && !is_valid_js_nonneg_int(cap)
            {
                return Err(invalid_patch(format!(
                    "imageGeneration.projects.{pid}.dailyCap must be a non-negative integer"
                )));
            }
        }
    }
    Ok(())
}

fn validate_notifications_contract(val: &Value) -> Result<(), DbError> {
    let obj = require_object(val, "notifications")?;
    for key in ["toasts", "browser", "sound"] {
        if obj.get(key).is_some_and(|v| !v.is_boolean()) {
            return Err(invalid_patch(format!(
                "notifications.{key} must be a boolean"
            )));
        }
    }
    if let Some(cats) = obj.get("categories") {
        let c_obj = require_object(cats, "notifications.categories")?;
        for key in NOTIFICATION_CATEGORY_KEYS {
            if c_obj.get(*key).is_some_and(|v| !v.is_boolean()) {
                return Err(invalid_patch(format!(
                    "notifications.categories.{key} must be a boolean"
                )));
            }
        }
    }
    Ok(())
}

fn validate_factory_contract(val: &Value) -> Result<(), DbError> {
    let obj = require_object(val, "factory")?;
    for key in ["enabled", "lessonsAutoInject", "killSwitch"] {
        if obj.get(key).is_some_and(|v| !v.is_boolean()) {
            return Err(invalid_patch(format!("factory.{key} must be a boolean")));
        }
    }
    if let Some(rev) = obj.get("killSwitchRevision")
        && !is_valid_js_nonneg_int(rev)
    {
        return Err(invalid_patch(
            "factory.killSwitchRevision must be a non-negative integer",
        ));
    }
    Ok(())
}

fn validate_updates_contract(val: &Value) -> Result<(), DbError> {
    let obj = require_object(val, "updates")?;
    if let Some(mode) = obj.get("mode")
        && !mode.as_str().is_some_and(is_valid_update_mode)
    {
        return Err(invalid_patch("updates.mode must be off, notify, or auto"));
    }
    Ok(())
}

fn validate_desktop_contract(val: &Value) -> Result<(), DbError> {
    let obj = require_object(val, "desktop")?;
    for key in DESKTOP_BOOL_KEYS {
        if obj.get(*key).is_some_and(|v| !v.is_boolean()) {
            return Err(invalid_patch(format!("desktop.{key} must be a boolean")));
        }
    }
    Ok(())
}

fn validate_setup_contract(val: &Value) -> Result<(), DbError> {
    let obj = require_object(val, "setup")?;
    if obj.get("completed").is_some_and(|v| !v.is_boolean()) {
        return Err(invalid_patch("setup.completed must be a boolean"));
    }
    if let Some(completed_at) = obj.get("completedAt")
        && !completed_at.is_null()
        && !completed_at.as_str().is_some_and(is_valid_iso_datetime)
    {
        return Err(invalid_patch(
            "setup.completedAt must be an ISO datetime string or null",
        ));
    }
    Ok(())
}

fn validate_af_contract(val: &Value, allow_map_null_deletes: bool) -> Result<(), DbError> {
    let obj = require_object(val, "af")?;
    if let Some(attach) = obj.get("attach") {
        let a = require_object(attach, "af.attach")?;
        for key in ["fastExitThresholdMs", "maxFastExits", "backoffMs"] {
            if let Some(v) = a.get(key)
                && !is_valid_js_nonneg_int(v)
            {
                return Err(invalid_patch(format!(
                    "af.attach.{key} must be a non-negative integer"
                )));
            }
        }
        if let Some(stalled) = a.get("maxStalledTurns")
            && stalled.as_u64().is_none_or(|n| n > 100)
        {
            return Err(invalid_patch(
                "af.attach.maxStalledTurns must be an integer between 0 and 100",
            ));
        }
    }
    if let Some(progress) = obj.get("progress") {
        let p = require_object(progress, "af.progress")?;
        for key in AF_PROGRESS_KEYS {
            if let Some(v) = p.get(*key)
                && !is_valid_js_nonneg_int(v)
            {
                return Err(invalid_patch(format!(
                    "af.progress.{key} must be a non-negative integer"
                )));
            }
        }
    }
    if let Some(workflows) = obj.get("workflowDefaults") {
        for (key, entry) in require_object(workflows, "af.workflowDefaults")? {
            if allow_map_null_deletes && entry.is_null() {
                continue;
            }
            let w = require_object(entry, &format!("af.workflowDefaults.{key}"))?;
            if let Some(provider) = w.get("provider")
                && !provider.is_null()
                && !provider.as_str().is_some_and(is_valid_workflow_provider)
            {
                return Err(invalid_patch(format!(
                    "Invalid af.workflowDefaults.{key}.provider"
                )));
            }
            if let Some(model) = w.get("model")
                && !model.is_null()
                && model.as_str().is_none_or(|s| js_trimmed_str(s).is_empty())
            {
                return Err(invalid_patch(format!(
                    "af.workflowDefaults.{key}.model must be a non-empty string or null"
                )));
            }
            if let Some(effort) = w.get("effort")
                && !effort.is_null()
                && !effort.as_str().is_some_and(is_valid_reasoning_effort)
            {
                return Err(invalid_patch(format!(
                    "Invalid af.workflowDefaults.{key}.effort"
                )));
            }
            if let Some(steps) = w.get("steps") {
                if allow_map_null_deletes && steps.is_null() {
                    continue;
                }
                for (step_key, step_val) in
                    require_object(steps, &format!("af.workflowDefaults.{key}.steps"))?
                {
                    if allow_map_null_deletes && step_val.is_null() {
                        continue;
                    }
                    let step_path = format!("af.workflowDefaults.{key}.steps.{step_key}");
                    let step = require_object(step_val, &step_path)?;
                    if let Some(provider) = step.get("provider")
                        && !provider.is_null()
                        && !provider
                            .as_str()
                            .is_some_and(is_valid_workflow_step_provider)
                    {
                        return Err(invalid_patch(format!(
                            "{step_path}.provider has unknown provider {provider}"
                        )));
                    }
                    if let Some(model) = step.get("model")
                        && !model.is_null()
                        && model.as_str().is_none_or(|s| js_trimmed_str(s).is_empty())
                    {
                        return Err(invalid_patch(format!(
                            "{step_path}.model must be a non-empty string or null"
                        )));
                    }
                    if let Some(effort) = step.get("effort")
                        && !effort.is_null()
                        && !effort.as_str().is_some_and(is_valid_reasoning_effort)
                    {
                        return Err(invalid_patch(format!("Invalid {step_path}.effort")));
                    }
                }
            }
        }
    }
    Ok(())
}

fn validate_mcp_contract(val: &Value) -> Result<(), DbError> {
    let obj = require_object(val, "mcp")?;
    if let Some(hosts) = obj.get("remoteRegistryHosts") {
        let Some(arr) = hosts.as_array() else {
            return Err(invalid_patch("mcp.remoteRegistryHosts must be an array"));
        };
        if !arr
            .iter()
            .all(|v| v.as_str().is_some_and(is_valid_http_endpoint_host))
        {
            return Err(invalid_patch("Invalid entry in mcp.remoteRegistryHosts"));
        }
    }
    Ok(())
}

fn validate_token_saver_merged(val: &Value, allow_map_null_deletes: bool) -> Result<(), DbError> {
    let obj = require_object(val, "tokenSaver")?;
    if let Some(def) = obj.get("default")
        && def
            .as_str()
            .is_none_or(|s| TokenSaverLevel::parse(s).is_none())
    {
        return Err(invalid_patch(
            "tokenSaver.default must be off, lite, full, or ultra",
        ));
    }
    if let Some(roles) = obj.get("roles") {
        for (k, v) in require_object(roles, "tokenSaver.roles")? {
            if !v.is_null()
                && v.as_str()
                    .is_none_or(|s| TokenSaverLevel::parse(s).is_none())
            {
                return Err(invalid_patch(format!(
                    "tokenSaver.roles.{k} must be off, lite, full, ultra, or null"
                )));
            }
        }
    }
    if let Some(projs) = obj.get("projects") {
        for (pid, v) in require_object(projs, "tokenSaver.projects")? {
            if allow_map_null_deletes && v.is_null() {
                continue;
            }
            let ok = v.as_object().is_some_and(|o| {
                o.get("level")
                    .and_then(Value::as_str)
                    .is_some_and(|s| TokenSaverLevel::parse(s).is_some())
            });
            if !ok {
                return Err(invalid_patch(format!(
                    "tokenSaver.projects.{pid}.level must be off, lite, full, or ultra"
                )));
            }
        }
    }
    Ok(())
}

fn validate_response_style_contract(val: &Value) -> Result<(), DbError> {
    let obj = require_object(val, "responseStyle")?;
    if let Some(preset) = obj.get("preset")
        && !preset.as_str().is_some_and(is_valid_response_style_preset)
    {
        return Err(invalid_patch("Invalid responseStyle.preset"));
    }
    if let Some(custom_text) = obj.get("customText") {
        let Some(text) = custom_text.as_str() else {
            return Err(invalid_patch("responseStyle.customText must be a string"));
        };
        if text.chars().count() > RESPONSE_STYLE_CUSTOM_TEXT_MAX_CHARS {
            return Err(invalid_patch(format!(
                "responseStyle.customText must not exceed {RESPONSE_STYLE_CUSTOM_TEXT_MAX_CHARS} characters"
            )));
        }
    }
    Ok(())
}

fn validate_settings_contract_inner(
    settings: &Value,
    allow_map_null_deletes: bool,
) -> Result<(), DbError> {
    let root = require_object(settings, "settings")?;
    validate_settings_versions(settings)?;
    if let Some(theme) = root.get("theme")
        && theme
            .as_str()
            .is_none_or(|s| normalize_theme_mode(Some(s)).is_none())
    {
        return Err(invalid_patch("theme must be system, dark, or light"));
    }
    if let Some(locale) = root.get("locale")
        && locale
            .as_str()
            .is_none_or(|s| normalize_ui_locale(Some(s)).is_none())
    {
        return Err(invalid_patch("locale must be ko or en"));
    }
    if let Some(appearance) = root.get("appearance")
        && !(allow_map_null_deletes && appearance.is_null())
    {
        let obj = require_object(appearance, "appearance")?;
        if let Some(theme) = obj.get("theme")
            && theme
                .as_str()
                .is_none_or(|s| normalize_theme_mode(Some(s)).is_none())
        {
            return Err(invalid_patch(
                "appearance.theme must be system, dark, or light",
            ));
        }
        if let Some(lang) = obj.get("language")
            && lang
                .as_str()
                .is_none_or(|s| normalize_ui_locale(Some(s)).is_none())
        {
            return Err(invalid_patch("appearance.language must be ko or en"));
        }
    }
    if let Some(autonomy) = root.get("autonomy") {
        let obj = require_object(autonomy, "autonomy")?;
        if let Some(default_val) = obj.get("default")
            && default_val
                .as_str()
                .and_then(|s| normalize_autonomy_level(Some(s)))
                .is_none()
        {
            return Err(invalid_patch(
                "autonomy.default must be read_only, supervised, auto, or full",
            ));
        }
        for field in ["ownerCap", "unattendedCap"] {
            if let Some(val) = obj.get(field)
                && !val.is_null()
                && val
                    .as_str()
                    .and_then(|s| normalize_autonomy_level(Some(s)))
                    .is_none()
            {
                return Err(invalid_patch(format!(
                    "autonomy.{field} must be read_only, supervised, auto, full, or null"
                )));
            }
        }
    }
    if let Some(providers) = root.get("providers") {
        validate_providers_contract(providers, allow_map_null_deletes)?;
    }
    if let Some(utility) = root.get("utilityModel") {
        validate_utility_model_contract(utility)?;
    }
    if let Some(models) = root.get("models") {
        validate_models_contract(models, allow_map_null_deletes)?;
    }
    if let Some(followups) = root.get("followups") {
        validate_followups_contract(followups)?;
    }
    if let Some(voice) = root.get("voice") {
        validate_voice_contract(voice)?;
    }
    if let Some(image_gen) = root.get("imageGeneration") {
        validate_image_generation_contract(image_gen, allow_map_null_deletes)?;
    }
    if let Some(notifications) = root.get("notifications") {
        validate_notifications_contract(notifications)?;
    }
    if let Some(factory) = root.get("factory") {
        validate_factory_contract(factory)?;
    }
    if let Some(wt) = root.get("worktrees") {
        let obj = require_object(wt, "worktrees")?;
        if obj.get("cleanup").is_some_and(|v| !v.is_boolean()) {
            return Err(invalid_patch("worktrees.cleanup must be a boolean"));
        }
        if let Some(days) = obj.get("afterDays")
            && !days.as_u64().is_some_and(|d| (1..=365).contains(&d))
        {
            return Err(invalid_patch(
                "worktrees.afterDays must be an integer between 1 and 365",
            ));
        }
    }
    if let Some(lsp) = root.get("lsp") {
        let obj = require_object(lsp, "lsp")?;
        for field in LSP_OPT_IN_BOOL_KEYS {
            if obj.get(*field).is_some_and(|v| !v.is_boolean()) {
                return Err(invalid_patch(format!("lsp.{field} must be a boolean")));
            }
        }
    }
    if let Some(sess) = root.get("sessions") {
        let obj = require_object(sess, "sessions")?;
        validate_team_turn_limit(obj)?;
        for field in SESSIONS_BOOL_KEYS {
            if obj.get(*field).is_some_and(|v| !v.is_boolean()) {
                return Err(invalid_patch(format!("sessions.{field} must be a boolean")));
            }
        }
        if let Some(mode) = obj.get("limitResumeMode")
            && mode.as_str().and_then(LimitResumeMode::parse).is_none()
        {
            return Err(invalid_patch(
                "sessions.limitResumeMode must be manual, notify, or auto_resume",
            ));
        }
    }
    if let Some(bots) = root.get("bots") {
        let obj = require_object(bots, "bots")?;
        for field in BOTS_OPT_IN_BOOL_KEYS {
            if obj.get(*field).is_some_and(|v| !v.is_boolean()) {
                return Err(invalid_patch(format!("bots.{field} must be a boolean")));
            }
        }
    }
    if let Some(ts) = root.get("tokenSaver") {
        validate_token_saver_merged(ts, allow_map_null_deletes)?;
    }
    if let Some(auto) = root.get("automations") {
        let obj = require_object(auto, "automations")?;
        if obj.get("enabled").is_some_and(|v| !v.is_boolean()) {
            return Err(invalid_patch("automations.enabled must be a boolean"));
        }
    }
    if let Some(updates) = root.get("updates") {
        validate_updates_contract(updates)?;
    }
    if let Some(desktop) = root.get("desktop") {
        validate_desktop_contract(desktop)?;
    }
    if let Some(setup_completed) = root.get("setupCompleted")
        && !setup_completed.is_boolean()
    {
        return Err(invalid_patch("setupCompleted must be a boolean"));
    }
    if let Some(setup) = root.get("setup") {
        validate_setup_contract(setup)?;
    }
    if let Some(af) = root.get("af") {
        validate_af_contract(af, allow_map_null_deletes)?;
    }
    if let Some(mcp) = root.get("mcp") {
        validate_mcp_contract(mcp)?;
    }
    if let Some(rs) = root.get("responseStyle") {
        validate_response_style_contract(rs)?;
    }
    Ok(())
}

pub(crate) fn validate_settings_contract_patch(patch: &Value) -> Result<(), DbError> {
    validate_settings_contract_inner(patch, true)
}

pub(crate) fn validate_merged_settings_contract(settings: &Value) -> Result<(), DbError> {
    validate_settings_contract_inner(settings, false)
}

pub fn normalize_validated_settings_fields_in_place(settings: &mut Value) {
    let Some(root) = settings.as_object_mut() else {
        return;
    };
    if let Some(providers) = root.get_mut("providers").and_then(Value::as_object_mut) {
        providers.remove("failoverChain");
        providers.remove("returnOnReset");
        if let Some(scopes) = providers
            .get_mut("autoFailoverScopes")
            .and_then(Value::as_object_mut)
        {
            for key in OBSOLETE_FAILOVER_SCOPE_KEYS {
                scopes.remove(*key);
            }
        }
    }
    if let Some(autonomy) = root.get_mut("autonomy").and_then(Value::as_object_mut) {
        for field in ["default", "ownerCap", "unattendedCap"] {
            if let Some(norm) = autonomy
                .get(field)
                .and_then(Value::as_str)
                .and_then(|s| normalize_autonomy_level(Some(s)))
            {
                autonomy.insert(field.to_string(), Value::String(norm.to_string()));
            }
        }
    }
    if let Some(ts) = root.get_mut("tokenSaver").and_then(Value::as_object_mut) {
        if let Some(level) = ts
            .get("default")
            .and_then(Value::as_str)
            .and_then(TokenSaverLevel::parse)
        {
            ts.insert("default".to_string(), Value::String(level.as_str().into()));
        }
        if let Some(roles) = ts.get_mut("roles").and_then(Value::as_object_mut) {
            for value in roles.values_mut() {
                if let Some(level) = value.as_str().and_then(TokenSaverLevel::parse) {
                    *value = Value::String(level.as_str().into());
                }
            }
        }
        if let Some(projs) = ts.get_mut("projects").and_then(Value::as_object_mut) {
            for entry in projs.values_mut() {
                if let Some(obj) = entry.as_object_mut()
                    && let Some(level) = obj
                        .get("level")
                        .and_then(Value::as_str)
                        .and_then(TokenSaverLevel::parse)
                {
                    obj.insert("level".to_string(), Value::String(level.as_str().into()));
                }
            }
        }
    }
}

fn sanitize_role_defaults(obj: &mut Map<String, Value>) {
    if let Some(provider) = obj.get("provider")
        && !provider.as_str().is_some_and(is_valid_provider_id)
    {
        obj.remove("provider");
    }
    if let Some(model) = obj.get("model")
        && !model.is_null()
        && !model.is_string()
    {
        obj.insert("model".to_string(), Value::Null);
    }
    if let Some(effort) = obj.get("effort")
        && !effort.is_null()
        && !effort.as_str().is_some_and(is_valid_reasoning_effort)
    {
        obj.insert("effort".to_string(), Value::Null);
    }
}

fn sanitize_provider_slot_override(obj: &mut Map<String, Value>) {
    if let Some(provider) = obj.get("provider")
        && !provider.as_str().is_some_and(is_valid_provider_id)
    {
        obj.remove("provider");
    }
    if let Some(account_id) = obj.get("accountId")
        && !account_id.is_null()
        && !account_id
            .as_str()
            .is_some_and(is_valid_provider_account_id)
    {
        obj.insert("accountId".to_string(), Value::Null);
    }
    if let Some(model) = obj.get("model")
        && !model.is_null()
        && !is_non_empty_string(model)
    {
        obj.insert("model".to_string(), Value::Null);
    }
    if let Some(effort) = obj.get("effort")
        && !effort.is_null()
        && !effort.as_str().is_some_and(is_valid_reasoning_effort)
    {
        obj.insert("effort".to_string(), Value::Null);
    }
    if let Some(fallback) = obj.get_mut("fallback") {
        if let Some(arr) = fallback.as_array_mut() {
            arr.retain(is_valid_model_ref);
            arr.truncate(6);
        } else {
            obj.remove("fallback");
        }
    }
    if let Some(timeout) = obj.get("timeoutMs")
        && !timeout
            .as_u64()
            .is_some_and(|ms| (1..=300_000).contains(&ms))
    {
        obj.remove("timeoutMs");
    }
}

fn sanitize_providers(root: &mut Map<String, Value>) {
    let Some(providers) = root.get_mut("providers") else {
        return;
    };
    let Some(obj) = providers.as_object_mut() else {
        root.remove("providers");
        return;
    };
    for role in ROLE_DEFAULT_KEYS {
        if let Some(role_val) = obj.get_mut(*role) {
            if let Some(role_obj) = role_val.as_object_mut() {
                sanitize_role_defaults(role_obj);
            } else {
                obj.remove(*role);
            }
        }
    }
    if let Some(fallbacks) = obj.get_mut("fallbacks") {
        if let Some(fb_map) = fallbacks.as_object_mut() {
            fb_map.retain(|slot, list| {
                if !is_valid_route_slot(slot) {
                    return false;
                }
                let Some(arr) = list.as_array_mut() else {
                    return false;
                };
                arr.retain(is_valid_model_ref);
                arr.truncate(6);
                true
            });
        } else {
            obj.remove("fallbacks");
        }
    }
    if let Some(projects) = obj.get_mut("projects") {
        if let Some(proj_map) = projects.as_object_mut() {
            proj_map.retain(|_, entry| {
                let Some(slot_map) = entry.as_object_mut() else {
                    return false;
                };
                slot_map.retain(|slot, slot_val| {
                    if !is_valid_route_slot(slot) {
                        return false;
                    }
                    let Some(slot_obj) = slot_val.as_object_mut() else {
                        return false;
                    };
                    sanitize_provider_slot_override(slot_obj);
                    true
                });
                true
            });
        } else {
            obj.remove("projects");
        }
    }
    if obj
        .get("agyReadOnlySandbox")
        .is_some_and(|v| !v.is_boolean() && !v.is_null())
    {
        obj.remove("agyReadOnlySandbox");
    }
    for field in PROVIDERS_OPT_IN_BOOL_KEYS {
        if obj.get(*field).is_some_and(|v| !v.is_boolean()) {
            obj.remove(*field);
        }
    }
    if obj
        .get("autoSwitchOnLimit")
        .is_some_and(|v| !v.is_boolean())
    {
        obj.remove("autoSwitchOnLimit");
    }
    obj.remove("failoverChain");
    if let Some(scopes) = obj.get_mut("autoFailoverScopes") {
        if let Some(scopes_obj) = scopes.as_object_mut() {
            for key in OBSOLETE_FAILOVER_SCOPE_KEYS {
                scopes_obj.remove(*key);
            }
            for key in FAILOVER_SCOPE_KEYS {
                if scopes_obj.get(*key).is_some_and(|v| !v.is_boolean()) {
                    scopes_obj.remove(*key);
                }
            }
        } else {
            obj.remove("autoFailoverScopes");
        }
    }
    if let Some(cooldown) = obj.get("failoverCooldownMs")
        && !cooldown
            .as_u64()
            .is_some_and(|ms| (60_000..=86_400_000).contains(&ms))
    {
        obj.remove("failoverCooldownMs");
    }
    obj.remove("returnOnReset");
    if let Some(disabled) = obj.get_mut("disabled") {
        if let Some(arr) = disabled.as_array_mut() {
            let mut seen = HashSet::with_capacity(arr.len());
            arr.retain(|v| {
                v.as_str()
                    .filter(|s| is_stored_disable_target(s))
                    .is_some_and(|s| seen.insert(s.to_owned()))
            });
        } else {
            obj.insert("disabled".to_string(), json!([]));
        }
    }
    if let Some(hosts) = obj.get_mut("httpEndpointHosts") {
        if let Some(arr) = hosts.as_array_mut() {
            arr.retain(|v| v.as_str().is_some_and(is_valid_http_endpoint_host));
        } else {
            obj.insert("httpEndpointHosts".to_string(), json!([]));
        }
    }
}

fn sanitize_utility_model(root: &mut Map<String, Value>) {
    let Some(utility) = root.get_mut("utilityModel") else {
        return;
    };
    let Some(obj) = utility.as_object_mut() else {
        root.remove("utilityModel");
        return;
    };
    if let Some(provider) = obj.get("provider")
        && !provider.as_str().is_some_and(is_valid_provider_id)
    {
        obj.remove("provider");
    }
    if let Some(model) = obj.get("model")
        && !model.is_null()
        && !model.is_string()
    {
        obj.insert("model".to_string(), Value::Null);
    }
    if let Some(jobs) = obj.get_mut("jobs") {
        if let Some(jobs_obj) = jobs.as_object_mut() {
            for field in UTILITY_MODEL_JOB_KEYS {
                if jobs_obj.get(*field).is_some_and(|v| !v.is_boolean()) {
                    jobs_obj.remove(*field);
                }
            }
        } else {
            obj.remove("jobs");
        }
    }
}

fn sanitize_models(root: &mut Map<String, Value>) {
    let Some(models) = root.get_mut("models") else {
        return;
    };
    let Some(obj) = models.as_object_mut() else {
        root.remove("models");
        return;
    };
    if let Some(hidden) = obj.get_mut("hidden") {
        if let Some(hidden_map) = hidden.as_object_mut() {
            hidden_map.retain(|provider, ids| {
                let Some(arr) = ids.as_array_mut() else {
                    return false;
                };
                if !is_valid_provider_id(provider) {
                    return false;
                }
                arr.retain(is_non_empty_string);
                true
            });
        } else {
            obj.remove("hidden");
        }
    }
    if let Some(favorites) = obj.get_mut("favorites") {
        if let Some(entries) = favorites.as_array_mut() {
            entries.retain(is_valid_model_ref);
        } else {
            obj.remove("favorites");
        }
    }
    if let Some(custom) = obj.get_mut("custom") {
        if validate_custom_models(custom, false).is_ok() {
            return;
        }
        let Some(custom_map) = custom.as_object_mut() else {
            obj.remove("custom");
            return;
        };
        custom_map.retain(|provider, entries| {
            let Some(arr) = entries.as_array_mut() else {
                return false;
            };
            if !is_valid_provider_id(provider) {
                return false;
            }
            let mut ids = HashSet::with_capacity(arr.len());
            arr.retain_mut(|entry| {
                if entry.is_string() {
                    let Some(trimmed) = js_trimmed_text(entry, 200) else {
                        return false;
                    };
                    if !ids.insert(trimmed.to_owned()) {
                        return false;
                    }
                    *entry = json!({ "id": trimmed });
                    return true;
                }
                let Some(fields) = entry.as_object_mut() else {
                    return false;
                };
                let Some(id) = fields
                    .get("id")
                    .and_then(|v| js_trimmed_text(v, 200))
                    .map(ToOwned::to_owned)
                else {
                    return false;
                };
                if !ids.insert(id) {
                    return false;
                }
                if fields
                    .get("label")
                    .is_some_and(|v| js_trimmed_text(v, 100).is_none())
                {
                    fields.remove("label");
                }
                true
            });
            true
        });
    }
}

fn sanitize_voice(root: &mut Map<String, Value>) {
    let Some(voice) = root.get_mut("voice") else {
        return;
    };
    let Some(obj) = voice.as_object_mut() else {
        root.remove("voice");
        return;
    };
    if let Some(dictation) = obj.get_mut("dictation") {
        if let Some(d) = dictation.as_object_mut() {
            if let Some(engine) = d.get("engine")
                && !engine.as_str().is_some_and(is_valid_dictation_engine)
            {
                d.remove("engine");
            }
            for key in ["pushToTalkShortcut", "language"] {
                if let Some(v) = d.get(key)
                    && !v.is_null()
                    && !v.is_string()
                {
                    d.insert(key.to_string(), Value::Null);
                }
            }
            if let Some(local) = d.get_mut("local") {
                if let Some(l) = local.as_object_mut() {
                    if let Some(model) = l.get("model")
                        && !model.as_str().is_some_and(is_valid_whisper_model)
                    {
                        l.remove("model");
                    }
                } else {
                    d.remove("local");
                }
            }
        } else {
            obj.remove("dictation");
        }
    }
    if let Some(read_aloud) = obj.get_mut("readAloud") {
        if let Some(r) = read_aloud.as_object_mut() {
            for key in ["enabled", "announceSpeaker", "onlyWhenUnfocused"] {
                if r.get(key).is_some_and(|v| !v.is_boolean()) {
                    r.remove(key);
                }
            }
            if let Some(engine) = r.get("engine")
                && !engine.as_str().is_some_and(is_valid_read_aloud_engine)
            {
                r.remove("engine");
            }
            if let Some(v) = r.get("voice")
                && !v.is_null()
                && !v.is_string()
            {
                r.insert("voice".to_string(), Value::Null);
            }
            if let Some(content) = r.get("content")
                && !content.as_str().is_some_and(is_valid_read_aloud_content)
            {
                r.remove("content");
            }
            if let Some(qh) = r.get("quietHours")
                && !qh.is_null()
                && !is_valid_quiet_hours(qh)
            {
                r.insert("quietHours".to_string(), Value::Null);
            }
        } else {
            obj.remove("readAloud");
        }
    }
}

const IMAGE_QUALITY_CHOSEN: &str = "qualityChosen";

pub fn mark_chosen_image_quality(settings: &mut Value, patch: &Value) {
    let Some(picked) = patch.get("imageGeneration") else {
        return;
    };
    let Some(saved) = settings.get_mut("imageGeneration") else {
        return;
    };
    mark_image_quality_scope(saved, picked);
    if let Some(projects) = picked.get("projects").and_then(Value::as_object) {
        for (id, entry) in projects {
            if let Some(scope) = saved.get_mut("projects").and_then(|all| all.get_mut(id)) {
                mark_image_quality_scope(scope, entry);
            }
        }
    }
}

fn mark_image_quality_scope(saved: &mut Value, picked: &Value) {
    let Some(quality) = picked.get("quality").and_then(Value::as_str) else {
        return;
    };
    let Some(saved) = saved.as_object_mut() else {
        return;
    };
    if quality == "auto" {
        saved.insert(IMAGE_QUALITY_CHOSEN.to_string(), Value::Bool(true));
    } else {
        saved.remove(IMAGE_QUALITY_CHOSEN);
    }
}

fn read_unchosen_auto_as_low(scope: &mut Map<String, Value>) {
    let chosen = scope.remove(IMAGE_QUALITY_CHOSEN) == Some(Value::Bool(true));
    if !chosen && scope.get("quality").and_then(Value::as_str) == Some("auto") {
        scope.insert("quality".to_string(), json!("low"));
    }
}

fn sanitize_image_generation(root: &mut Map<String, Value>) {
    let ig = root.entry("imageGeneration").or_insert_with(|| json!({}));
    if !ig.is_object() {
        *ig = json!({});
    }
    let Some(obj) = ig.as_object_mut() else {
        return;
    };
    if let Some(engine) = obj.get("engine")
        && !engine.as_str().is_some_and(is_valid_image_engine)
    {
        obj.remove("engine");
    }
    if obj.get("defaultSize").is_some_and(|v| !v.is_string()) {
        obj.remove("defaultSize");
    }
    if let Some(quality) = obj.get("quality")
        && !quality.as_str().is_some_and(is_valid_image_quality)
    {
        obj.remove("quality");
    }
    read_unchosen_auto_as_low(obj);
    obj.entry("quality").or_insert_with(|| json!("low"));
    if let Some(cap) = obj.get("dailyCap")
        && !is_valid_js_nonneg_int(cap)
    {
        obj.remove("dailyCap");
    }
    if let Some(projects) = obj.get_mut("projects") {
        if let Some(proj_map) = projects.as_object_mut() {
            proj_map.retain(|_, entry| {
                let Some(p_obj) = entry.as_object_mut() else {
                    return false;
                };
                if let Some(engine) = p_obj.get("engine")
                    && !engine.as_str().is_some_and(is_valid_image_engine)
                {
                    p_obj.remove("engine");
                }
                if p_obj.get("defaultSize").is_some_and(|v| !v.is_string()) {
                    p_obj.remove("defaultSize");
                }
                if let Some(quality) = p_obj.get("quality")
                    && !quality.as_str().is_some_and(is_valid_image_quality)
                {
                    p_obj.remove("quality");
                }
                read_unchosen_auto_as_low(p_obj);
                if let Some(cap) = p_obj.get("dailyCap")
                    && !is_valid_js_nonneg_int(cap)
                {
                    p_obj.remove("dailyCap");
                }
                true
            });
        } else {
            obj.remove("projects");
        }
    }
}

fn sanitize_token_saver(root: &mut Map<String, Value>) {
    let Some(ts) = root.get_mut("tokenSaver") else {
        return;
    };
    let Some(obj) = ts.as_object_mut() else {
        root.remove("tokenSaver");
        return;
    };
    if let Some(def) = obj.get("default") {
        if let Some(level) = def.as_str().and_then(TokenSaverLevel::parse) {
            obj.insert("default".to_string(), Value::String(level.as_str().into()));
        } else {
            obj.remove("default");
        }
    }
    if let Some(roles) = obj.get_mut("roles") {
        if let Some(r_obj) = roles.as_object_mut() {
            for value in r_obj.values_mut() {
                *value = value
                    .as_str()
                    .and_then(TokenSaverLevel::parse)
                    .map_or(Value::Null, |level| Value::String(level.as_str().into()));
            }
        } else {
            obj.remove("roles");
        }
    }
    if let Some(projs) = obj.get_mut("projects") {
        if let Some(p_map) = projs.as_object_mut() {
            p_map.retain(|_, entry| {
                let Some(p_obj) = entry.as_object_mut() else {
                    return false;
                };
                let Some(level) = p_obj
                    .get("level")
                    .and_then(Value::as_str)
                    .and_then(TokenSaverLevel::parse)
                else {
                    return false;
                };
                p_obj.insert("level".to_string(), Value::String(level.as_str().into()));
                true
            });
        } else {
            obj.remove("projects");
        }
    }
}

fn sanitize_workflow_fields(w_obj: &mut Map<String, Value>, allow_retired: bool) {
    if let Some(provider) = w_obj.get("provider")
        && !provider.is_null()
    {
        let resolved = provider.as_str().and_then(|raw| {
            if allow_retired {
                is_valid_workflow_step_provider(raw)
                    .then(|| crate::settings::normalize_provider_id(raw))
            } else {
                ProviderId::resolve(raw).map(ProviderId::id)
            }
        });
        match resolved {
            Some(canonical) => {
                if provider.as_str() != Some(canonical) {
                    w_obj.insert("provider".to_string(), Value::String(canonical.into()));
                }
            }
            None => {
                w_obj.insert("provider".to_string(), Value::Null);
            }
        }
    }
    if let Some(model) = w_obj.get("model")
        && !model.is_null()
        && model.as_str().is_none_or(|s| js_trimmed_str(s).is_empty())
    {
        w_obj.insert("model".to_string(), Value::Null);
    }
    if let Some(effort) = w_obj.get("effort")
        && !effort.is_null()
        && !effort.as_str().is_some_and(is_valid_reasoning_effort)
    {
        w_obj.insert("effort".to_string(), Value::Null);
    }
}

fn sanitize_af_sections(root: &mut Map<String, Value>) {
    let Some(af) = root.get_mut("af") else {
        return;
    };
    let Some(obj) = af.as_object_mut() else {
        return;
    };
    if let Some(progress) = obj.get_mut("progress") {
        if let Some(p_obj) = progress.as_object_mut() {
            for key in AF_PROGRESS_KEYS {
                if let Some(v) = p_obj.get(*key)
                    && !is_valid_js_nonneg_int(v)
                {
                    p_obj.remove(*key);
                }
            }
        } else {
            obj.remove("progress");
        }
    }
    if let Some(workflows) = obj.get_mut("workflowDefaults") {
        if let Some(wf_map) = workflows.as_object_mut() {
            wf_map.retain(|_, entry| {
                let Some(w_obj) = entry.as_object_mut() else {
                    return false;
                };
                sanitize_workflow_fields(w_obj, false);
                if let Some(steps) = w_obj.get_mut("steps") {
                    if let Some(steps_map) = steps.as_object_mut() {
                        steps_map.retain(|_, step_val| {
                            let Some(step_obj) = step_val.as_object_mut() else {
                                return false;
                            };
                            sanitize_workflow_fields(step_obj, true);
                            true
                        });
                    } else {
                        w_obj.remove("steps");
                    }
                }
                true
            });
        } else {
            obj.remove("workflowDefaults");
        }
    }
}

pub(crate) fn sanitize_settings_contract_for_read(settings: &mut Value) {
    let Some(root) = settings.as_object_mut() else {
        return;
    };
    if let Some(autonomy) = root.get_mut("autonomy") {
        if let Some(obj) = autonomy.as_object_mut() {
            for field in ["default", "ownerCap", "unattendedCap"] {
                if let Some(val) = obj.get_mut(field)
                    && (field == "default" || !val.is_null())
                {
                    let level = normalize_autonomy_level(val.as_str()).unwrap_or("read_only");
                    *val = Value::String(level.into());
                }
            }
        } else {
            *autonomy =
                json!({"default":"read_only","ownerCap":"read_only","unattendedCap":"read_only"});
        }
    }
    if let Some(usage) = root.get_mut("usage") {
        if let Some(obj) = usage.as_object_mut() {
            for field in ["budgets", "prices"] {
                if let Some(v) = obj.get_mut(field) {
                    if let Some(rows) = v.as_array_mut() {
                        rows.retain(Value::is_object);
                    } else {
                        *v = json!([]);
                    }
                }
            }
        } else {
            *usage = json!({"budgets":[], "prices":[]});
        }
    }
    sanitize_providers(root);
    sanitize_utility_model(root);
    sanitize_models(root);
    if let Some(followups) = root.get_mut("followups") {
        if let Some(obj) = followups.as_object_mut() {
            for key in ["enabled", "sendOnClick"] {
                if obj.get(key).is_some_and(|v| !v.is_boolean()) {
                    obj.remove(key);
                }
            }
        } else {
            root.remove("followups");
        }
    }
    sanitize_voice(root);
    sanitize_image_generation(root);
    if let Some(notifications) = root.get_mut("notifications") {
        if let Some(obj) = notifications.as_object_mut() {
            for key in ["toasts", "browser", "sound"] {
                if obj.get(key).is_some_and(|v| !v.is_boolean()) {
                    obj.remove(key);
                }
            }
            if let Some(cats) = obj.get_mut("categories") {
                if let Some(c_obj) = cats.as_object_mut() {
                    for key in NOTIFICATION_CATEGORY_KEYS {
                        if c_obj.get(*key).is_some_and(|v| !v.is_boolean()) {
                            c_obj.remove(*key);
                        }
                    }
                } else {
                    obj.remove("categories");
                }
            }
        } else {
            root.remove("notifications");
        }
    }
    if let Some(factory) = root.get_mut("factory")
        && let Some(obj) = factory.as_object_mut()
    {
        for key in ["enabled", "lessonsAutoInject"] {
            if obj.get(key).is_some_and(|v| !v.is_boolean()) {
                obj.remove(key);
            }
        }
    }
    if let Some(wt) = root.get_mut("worktrees") {
        if let Some(obj) = wt.as_object_mut() {
            if obj.get("cleanup").is_some_and(|v| !v.is_boolean()) {
                obj.remove("cleanup");
            }
            if let Some(days) = obj.get("afterDays")
                && !days.as_u64().is_some_and(|d| (1..=365).contains(&d))
            {
                obj.remove("afterDays");
            }
        } else {
            root.remove("worktrees");
        }
    }
    if let Some(lsp) = root.get_mut("lsp") {
        if let Some(obj) = lsp.as_object_mut() {
            for field in LSP_OPT_IN_BOOL_KEYS {
                if obj.get(*field).is_some_and(|v| !v.is_boolean()) {
                    obj.remove(*field);
                }
            }
        } else {
            root.remove("lsp");
        }
    }
    if let Some(sess) = root.get_mut("sessions") {
        if let Some(obj) = sess.as_object_mut() {
            if obj.get("autoRetry").is_some_and(|v| !v.is_boolean()) {
                obj.insert("autoRetry".to_string(), Value::Bool(false));
            }
            if obj
                .get("teamTurnLimit")
                .is_some_and(|limit| !is_valid_team_turn_limit(limit))
            {
                obj.remove("teamTurnLimit");
            }
            for field in SESSIONS_BOOL_KEYS {
                if *field != "autoRetry" && obj.get(*field).is_some_and(|v| !v.is_boolean()) {
                    obj.remove(*field);
                }
            }
            if let Some(mode) = obj.get("limitResumeMode")
                && mode.as_str().and_then(LimitResumeMode::parse).is_none()
            {
                obj.insert(
                    "limitResumeMode".to_string(),
                    Value::String(LimitResumeMode::Manual.as_str().to_string()),
                );
            }
        } else {
            *sess = json!({
                "autoRetry": false,
                "limitResumeMode": LimitResumeMode::Manual.as_str()
            });
        }
    }
    if let Some(bots) = root.get_mut("bots") {
        if let Some(obj) = bots.as_object_mut() {
            for field in BOTS_OPT_IN_BOOL_KEYS {
                if obj.get(*field).is_some_and(|v| !v.is_boolean()) {
                    obj.remove(*field);
                }
            }
        } else {
            root.remove("bots");
        }
    }
    sanitize_token_saver(root);
    if let Some(auto) = root.get_mut("automations") {
        if let Some(obj) = auto.as_object_mut() {
            if obj.get("enabled").is_some_and(|v| !v.is_boolean()) {
                obj.remove("enabled");
            }
        } else {
            root.remove("automations");
        }
    }
    if let Some(updates) = root.get_mut("updates") {
        if let Some(obj) = updates.as_object_mut() {
            if let Some(mode) = obj.get("mode")
                && !mode.as_str().is_some_and(is_valid_update_mode)
            {
                obj.remove("mode");
            }
        } else {
            root.remove("updates");
        }
    }
    if let Some(desktop) = root.get_mut("desktop") {
        if let Some(obj) = desktop.as_object_mut() {
            for key in DESKTOP_BOOL_KEYS {
                if obj.get(*key).is_some_and(|v| !v.is_boolean()) {
                    obj.remove(*key);
                }
            }
        } else {
            root.remove("desktop");
        }
    }
    if let Some(setup) = root.get_mut("setup")
        && let Some(obj) = setup.as_object_mut()
        && let Some(completed_at) = obj.get("completedAt")
        && !completed_at.is_null()
        && !completed_at.as_str().is_some_and(is_valid_iso_datetime)
    {
        obj.insert("completedAt".to_string(), Value::Null);
    }
    sanitize_af_sections(root);
    if let Some(mcp) = root.get_mut("mcp") {
        if let Some(obj) = mcp.as_object_mut() {
            if let Some(hosts) = obj.get_mut("remoteRegistryHosts") {
                if let Some(arr) = hosts.as_array_mut() {
                    arr.retain(|v| v.as_str().is_some_and(is_valid_http_endpoint_host));
                } else {
                    obj.insert("remoteRegistryHosts".to_string(), json!([]));
                }
            }
        } else {
            root.remove("mcp");
        }
    }
}
