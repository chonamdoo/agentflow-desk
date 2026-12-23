use std::path::Path;

use af_protocol::feature_discovery::FeatureSettingSource;
use serde_json::Value;

pub fn resolve_explicit_bool_setting(
    data_dir: Option<&Path>,
    settings: Option<&Value>,
    pointer: &str,
) -> Option<bool> {
    if let Some(s) = settings {
        return s.pointer(pointer).and_then(Value::as_bool);
    }
    let dir = data_dir?;
    match af_desk_db::settings::try_read_settings_json(dir) {
        Ok(s) => s.pointer(pointer).and_then(Value::as_bool),
        Err(_) => Some(false),
    }
}

pub fn resolve_bool_setting_with_env_raw(
    explicit: Option<bool>,
    env_raw: Option<&str>,
) -> (bool, FeatureSettingSource) {
    if let Some(val) = explicit {
        return (val, FeatureSettingSource::Settings);
    }
    if let Some(raw) = env_raw {
        let trimmed = raw.trim();
        if !trimmed.is_empty() {
            return (trimmed == "1", FeatureSettingSource::Environment);
        }
    }
    (false, FeatureSettingSource::Default)
}

pub fn resolve_bool_setting_with_env(
    data_dir: Option<&Path>,
    settings: Option<&Value>,
    pointer: &str,
    env_var: &str,
) -> (bool, FeatureSettingSource) {
    let explicit = resolve_explicit_bool_setting(data_dir, settings, pointer);
    let env_raw = std::env::var(env_var).ok();
    resolve_bool_setting_with_env_raw(explicit, env_raw.as_deref())
}
