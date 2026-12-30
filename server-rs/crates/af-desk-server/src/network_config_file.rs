use std::collections::HashSet;
use std::fs;
use std::io::ErrorKind;
use std::path::Path;

use serde_json::{Value, json};

pub fn filter_revoked_network_devices(net: &mut Value, revoked_ids: &HashSet<String>) {
    if revoked_ids.is_empty() {
        return;
    }
    if let Some(arr) = net.get_mut("devices").and_then(Value::as_array_mut) {
        arr.retain(|dev| {
            dev.get("id")
                .and_then(Value::as_str)
                .is_none_or(|id| !revoked_ids.contains(id))
        });
    }
}

pub fn sanitize_network_response(mut net: Value) -> Value {
    if let Some(obj) = net.as_object_mut() {
        obj.remove("passwordHash");
        obj.remove("password");
    }
    if let Some(arr) = net.get_mut("devices").and_then(Value::as_array_mut) {
        for dev in arr {
            if let Some(obj) = dev.as_object_mut() {
                obj.remove("tokenHash");
                obj.entry("is_current").or_insert_with(|| json!(false));
            }
        }
    }
    net
}

fn default_network_json(port: u16) -> Value {
    json!({
        "enabled": false,
        "port": port,
        "hasPassword": false,
        "devices": [],
    })
}

pub fn read_network_json_for_update(data_dir: &Path, port: u16) -> Result<Value, String> {
    let file = data_dir.join("remote-access.json");
    match fs::read_to_string(&file) {
        Ok(raw) => {
            let val: Value = serde_json::from_str(&raw)
                .map_err(|err| format!("Failed to parse existing remote access state: {err}"))?;
            if val.is_object() {
                Ok(val)
            } else {
                Err("Existing remote access state is not a JSON object.".to_string())
            }
        }
        Err(err) if err.kind() == ErrorKind::NotFound => Ok(default_network_json(port)),
        Err(err) => Err(format!(
            "Failed to read existing remote access state: {err}"
        )),
    }
}

pub fn read_network_json(data_dir: &Path, port: u16) -> Value {
    let file = data_dir.join("remote-access.json");
    if let Ok(raw) = fs::read_to_string(file)
        && let Ok(val) = serde_json::from_str::<Value>(&raw)
        && val.is_object()
    {
        return val;
    }
    default_network_json(port)
}
