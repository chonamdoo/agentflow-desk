use std::fs;
use std::path::Path;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SettingsData {
    pub raw: Value,
}

pub fn default_settings_json() -> Value {
    json!({
        "version": 1,
        "setupCompleted": false,
        "theme": "system",
        "locale": "ko",
        "providers": {
            "disabled": [],
            "default": "claude",
            "roles": {}
        },
        "factory": {
            "enabled": false
        },
        "usage": {
            "budgets": [],
            "prices": []
        },
        "projects": {}
    })
}

pub fn read_settings_json(data_dir: &Path) -> Value {
    let mut base = default_settings_json();
    let file = data_dir.join("settings.json");
    if let Ok(text) = fs::read_to_string(&file)
        && let Ok(parsed) = serde_json::from_str::<Value>(&text)
        && parsed.is_object()
    {
        deep_merge_in_place(&mut base, parsed);
    }
    base
}

fn deep_merge_in_place(base: &mut Value, patch: Value) {
    match (base, patch) {
        (Value::Object(base_map), Value::Object(patch_map)) => {
            for (k, v) in patch_map {
                if v.is_null() {
                    if let Some(existing) = base_map.get(&k)
                        && existing.is_object()
                    {
                        base_map.remove(&k);
                        continue;
                    }
                    base_map.entry(k).or_insert(Value::Null);
                    continue;
                }
                match base_map.get_mut(&k) {
                    Some(existing) if existing.is_object() && v.is_object() => {
                        deep_merge_in_place(existing, v);
                    }
                    _ => {
                        base_map.insert(k, v);
                    }
                }
            }
        }
        (target, replacement) => {
            *target = replacement;
        }
    }
}

pub fn read_usage_settings_json(data_dir: &Path) -> Value {
    let default = json!({
        "timezone": null,
        "budgets": [],
        "prices": []
    });
    let file = data_dir.join("usage-settings.json");
    if let Ok(text) = fs::read_to_string(&file)
        && let Ok(mut parsed) = serde_json::from_str::<Value>(&text)
        && let Some(obj) = parsed.as_object_mut()
    {
        ensure_default_fields(obj, &default);
        return parsed;
    }
    default
}

fn ensure_default_fields(obj: &mut Map<String, Value>, defaults: &Value) {
    if let Some(def_map) = defaults.as_object() {
        for (k, v) in def_map {
            obj.entry(k.clone()).or_insert_with(|| v.clone());
        }
    }
}
