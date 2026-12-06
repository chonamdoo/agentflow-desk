use std::collections::{BTreeMap, HashSet};
use std::time::Duration;

use serde_json::{Value, json};

use crate::agy_acp::{
    ACP_CLIENT_NAME, ACP_CLIENT_TITLE, ACP_CLIENT_VERSION, ACP_PROTOCOL_VERSION, AGY_ACP_ARGS,
    AGY_ACP_STRIP_ENV_KEYS,
};
use crate::model_discovery::DISCOVERY_TIMEOUT;

pub const AGY_ACP_MODEL_DISCOVERY_ENABLED: bool = false;
pub const CLASS_B_OFF_ENV: &str = "AFDESK_B_OFF";
pub const AGY_MODEL_DISCOVERY_ACP_ARGS: [&str; 3] = AGY_ACP_ARGS;
pub const AGY_MODELS_SUBCOMMAND_ARGS: [&str; 1] = ["models"];
pub const AGY_DISCOVERY_STRIP_PARENT_ENV_KEYS: [&str; 3] =
    ["CLAUDECODE", "CODEX_THREAD_ID", "AF_HOST_SESSION"];
pub const AGY_DISCOVERY_STRIP_PARENT_ENV_PREFIX: &str = "ANTIGRAVITY_";
pub const AGY_REVIEWER_ALLOWED_MODEL_PREFIX: &str = "gemini-";
pub const AGY_DISCOVERY_CLIENT_NAME: &str = ACP_CLIENT_NAME;
pub const AGY_DISCOVERY_CLIENT_TITLE: &str = ACP_CLIENT_TITLE;
pub const AGY_DISCOVERY_CLIENT_VERSION: &str = ACP_CLIENT_VERSION;
pub const AGY_DISCOVERY_PROTOCOL_VERSION: u64 = ACP_PROTOCOL_VERSION;

pub(crate) const MODEL_CONFIG_ID: &str = "model";
pub(crate) const THOUGHT_LEVEL_CONFIG_ID: &str = "thought_level";
pub(crate) const JSONRPC_METHOD_NOT_FOUND: i64 = -32601;
pub(crate) const MAX_ACP_DISCOVERY_LINES: usize = 2048;
pub(crate) const MAX_ACP_DISCOVERY_MODELS: usize = 64;

const MODEL_PLACEHOLDER_PREFIX: &str = "MODEL_PLACEHOLDER_";
const KNOWN_EFFORT_SUFFIXES: [&str; 6] = ["minimal", "low", "medium", "high", "xhigh", "max"];

pub fn is_class_b_off_value(raw: Option<&str>) -> bool {
    raw.map(|v| v.trim() == "1").unwrap_or(false)
}

pub fn is_class_b_off() -> bool {
    let val = std::env::var(CLASS_B_OFF_ENV).ok();
    is_class_b_off_value(val.as_deref())
}

pub fn is_agy_reviewer_allowed_model(model_id: &str) -> bool {
    let trimmed = model_id.trim();
    model_id == trimmed
        && trimmed.len() > AGY_REVIEWER_ALLOWED_MODEL_PREFIX.len()
        && trimmed.starts_with(AGY_REVIEWER_ALLOWED_MODEL_PREFIX)
        && !is_placeholder_model_key(trimmed)
}

pub fn agy_discovery_env_removals<'a>(
    parent_keys: impl IntoIterator<Item = &'a str>,
    extra_env: Option<&BTreeMap<String, String>>,
) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut removals = Vec::new();
    for key in AGY_ACP_STRIP_ENV_KEYS
        .iter()
        .chain(AGY_DISCOVERY_STRIP_PARENT_ENV_KEYS.iter())
        .copied()
    {
        if !extra_env.is_some_and(|map| map.contains_key(key)) && seen.insert(key.to_string()) {
            removals.push(key.to_string());
        }
    }
    for key in parent_keys {
        if key.starts_with(AGY_DISCOVERY_STRIP_PARENT_ENV_PREFIX)
            && !extra_env.is_some_and(|map| map.contains_key(key))
            && seen.insert(key.to_string())
        {
            removals.push(key.to_string());
        }
    }
    removals
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AgyModelDiscoveryOptions {
    pub acp_discovery_enabled: bool,
    pub class_b_off: Option<bool>,
    pub timeout: Duration,
}

impl AgyModelDiscoveryOptions {
    pub fn production() -> Self {
        Self {
            acp_discovery_enabled: AGY_ACP_MODEL_DISCOVERY_ENABLED,
            class_b_off: None,
            timeout: DISCOVERY_TIMEOUT,
        }
    }

    pub fn for_test(acp_discovery_enabled: bool, timeout: Duration) -> Self {
        Self {
            acp_discovery_enabled,
            class_b_off: Some(false),
            timeout,
        }
    }

    pub fn with_class_b_off(mut self, off: bool) -> Self {
        self.class_b_off = Some(off);
        self
    }

    pub fn is_acp_active(&self) -> bool {
        self.acp_discovery_enabled && !self.class_b_off.unwrap_or_else(is_class_b_off)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgyDiscoveredBaseModel {
    pub id: String,
    pub label: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct AgyThoughtLevelSpec {
    pub efforts: Vec<String>,
    pub default_effort: Option<String>,
}

fn is_placeholder_model_key(value: &str) -> bool {
    value
        .trim()
        .get(..MODEL_PLACEHOLDER_PREFIX.len())
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case(MODEL_PLACEHOLDER_PREFIX))
}

fn config_option_matches(option: &Value, config_id: &str) -> bool {
    option
        .get("id")
        .or_else(|| option.get("configId"))
        .and_then(Value::as_str)
        == Some(config_id)
}

fn find_config_option<'a>(setup: &'a Value, config_id: &str) -> Option<&'a Value> {
    if let Some(options) = setup.get("configOptions").and_then(Value::as_array)
        && let Some(option) = options
            .iter()
            .find(|option| config_option_matches(option, config_id))
    {
        return Some(option);
    }
    config_option_matches(setup, config_id).then_some(setup)
}

fn push_base_model(
    out: &mut Vec<AgyDiscoveredBaseModel>,
    seen: &mut HashSet<String>,
    entry: &Value,
) {
    if out.len() >= MAX_ACP_DISCOVERY_MODELS {
        return;
    }
    let Some(raw_id) = entry
        .get("value")
        .or_else(|| entry.get("id"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|id| !id.is_empty() && !is_placeholder_model_key(id))
    else {
        return;
    };
    if !seen.insert(raw_id.to_string()) {
        return;
    }
    let label = entry
        .get("name")
        .or_else(|| entry.get("label"))
        .or_else(|| entry.get("title"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .unwrap_or(raw_id)
        .to_string();
    out.push(AgyDiscoveredBaseModel {
        id: raw_id.to_string(),
        label,
    });
}

pub fn extract_acp_base_models(setup: &Value) -> Vec<AgyDiscoveredBaseModel> {
    let Some(option) = find_config_option(setup, MODEL_CONFIG_ID) else {
        return Vec::new();
    };
    let Some(entries) = option.get("options").and_then(Value::as_array) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for entry in entries {
        push_base_model(&mut out, &mut seen, entry);
        for nested in entry
            .get("options")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            push_base_model(&mut out, &mut seen, nested);
        }
    }
    out
}

pub fn extract_acp_config_current_value(setup: &Value, config_id: &str) -> Option<String> {
    find_config_option(setup, config_id)?
        .get("currentValue")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|val| !val.is_empty() && !is_placeholder_model_key(val))
        .map(ToString::to_string)
}

fn push_effort_value(out: &mut Vec<String>, seen: &mut HashSet<String>, entry: &Value) {
    let Some(raw) = entry
        .get("value")
        .or_else(|| entry.get("id"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|v| !v.is_empty())
    else {
        return;
    };
    if seen.insert(raw.to_string()) {
        out.push(raw.to_string());
    }
}

pub fn extract_acp_thought_levels(setup: &Value) -> AgyThoughtLevelSpec {
    let Some(option) = find_config_option(setup, THOUGHT_LEVEL_CONFIG_ID) else {
        return AgyThoughtLevelSpec::default();
    };
    let mut efforts = Vec::new();
    let mut seen = HashSet::new();
    if let Some(entries) = option.get("options").and_then(Value::as_array) {
        for entry in entries {
            push_effort_value(&mut efforts, &mut seen, entry);
            for nested in entry
                .get("options")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
            {
                push_effort_value(&mut efforts, &mut seen, nested);
            }
        }
    }
    let default_effort = extract_acp_config_current_value(setup, THOUGHT_LEVEL_CONFIG_ID)
        .filter(|cur| efforts.iter().any(|candidate| candidate == cur));
    AgyThoughtLevelSpec {
        efforts,
        default_effort,
    }
}

pub fn has_effort_suffix_matching(model_id: &str, efforts: &[String]) -> bool {
    let Some((base, suffix)) = model_id.trim().rsplit_once('-') else {
        return false;
    };
    if base.trim().is_empty() {
        return false;
    }
    efforts.iter().any(|e| e.eq_ignore_ascii_case(suffix))
        || KNOWN_EFFORT_SUFFIXES
            .iter()
            .any(|known| known.eq_ignore_ascii_case(suffix))
}

pub fn validate_agy_model_effort_pair(
    model_id: &str,
    effort: Option<&str>,
    base_models: &[String],
    levels: &[String],
) -> Result<(), String> {
    let Some(eff) = effort.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(());
    };
    let trimmed_model = model_id.trim();
    let is_known_base = base_models.iter().any(|m| m == trimmed_model);
    if !is_known_base && has_effort_suffix_matching(trimmed_model, levels) {
        return Err(format!(
            "Effort-suffixed agy model ID '{trimmed_model}' cannot be combined with separate effort '{eff}'"
        ));
    }
    if !base_models.is_empty() && !is_known_base {
        return Err(format!(
            "Model '{trimmed_model}' is not an ACP base model for agy effort selection"
        ));
    }
    if !levels.iter().any(|l| l.eq_ignore_ascii_case(eff)) {
        return Err(format!(
            "Effort '{eff}' is not in the discovered thought_level options for '{trimmed_model}'"
        ));
    }
    Ok(())
}

pub fn is_valid_agy_model_effort_pair(
    model_id: &str,
    effort: Option<&str>,
    base_models: &[String],
    levels: &[String],
) -> bool {
    validate_agy_model_effort_pair(model_id, effort, base_models, levels).is_ok()
}

pub fn build_acp_discovered_model_value(
    base: &AgyDiscoveredBaseModel,
    thought_levels: &AgyThoughtLevelSpec,
    is_default: bool,
) -> Value {
    let effs_allowed = !thought_levels.efforts.is_empty()
        && !has_effort_suffix_matching(&base.id, &thought_levels.efforts);
    let efforts: Vec<String> = if effs_allowed {
        thought_levels.efforts.clone()
    } else {
        Vec::new()
    };
    let default_effort = if effs_allowed {
        thought_levels.default_effort.clone()
    } else {
        None
    };
    json!({
        "id": base.id,
        "label": base.label,
        "efforts": efforts,
        "defaultEffort": default_effort,
        "isDefault": is_default,
        "reasoningEffort": effs_allowed,
    })
}

pub fn build_acp_initialize_request(id: u64) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "method": "initialize",
        "params": {
            "protocolVersion": AGY_DISCOVERY_PROTOCOL_VERSION,
            "clientCapabilities": {
                "fs": { "readTextFile": false, "writeTextFile": false },
                "terminal": false,
            },
            "clientInfo": {
                "name": AGY_DISCOVERY_CLIENT_NAME,
                "title": AGY_DISCOVERY_CLIENT_TITLE,
                "version": AGY_DISCOVERY_CLIENT_VERSION,
            },
        },
    })
}

pub fn build_acp_session_new_request(id: u64, cwd: &str) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "method": "session/new",
        "params": {
            "cwd": cwd,
            "mcpServers": [],
        },
    })
}

pub fn build_acp_set_model_request(id: u64, session_id: &str, base_model_id: &str) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "method": "session/set_config_option",
        "params": {
            "sessionId": session_id,
            "configId": MODEL_CONFIG_ID,
            "value": base_model_id,
        },
    })
}
