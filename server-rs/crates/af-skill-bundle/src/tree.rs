use std::collections::BTreeMap;

use serde_json::Value;
use sha2::{Digest, Sha256};

/// Computes the lowercase hexadecimal SHA-256 digest of raw bytes.
pub fn sha256_lower_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    format!("{:x}", hasher.finalize())
}

/// Serializes JSON deterministically with lexicographically sorted object keys.
pub fn canonical_json_string(value: &Value) -> String {
    serde_json::to_string(&sort_json_value(value)).unwrap_or_else(|_| "null".to_string())
}

fn sort_json_value(value: &Value) -> Value {
    match value {
        Value::Object(map) => {
            let sorted: BTreeMap<String, Value> = map
                .iter()
                .map(|(k, v)| (k.clone(), sort_json_value(v)))
                .collect();
            Value::Object(sorted.into_iter().collect())
        }
        Value::Array(items) => Value::Array(items.iter().map(sort_json_value).collect()),
        other => other.clone(),
    }
}

/// Classifies a relative path inside a `desk` skill tree into its manifest role.
pub fn classify_skill_role(rel_path: &str) -> &'static str {
    if rel_path == "SKILL.md" {
        "skill_md"
    } else if rel_path.starts_with("references/") {
        "reference"
    } else if rel_path.starts_with("scripts/") {
        "script"
    } else {
        "asset"
    }
}

/// Computes the `desk-tree-v1` digest from `(rel_path, bytes, sha256)` entries.
pub fn compute_desk_tree_v1(entries: &[(String, u64, String)]) -> String {
    let mut sorted = entries.to_vec();
    sorted.sort_by(|a, b| a.0.cmp(&b.0));
    let digest_entries: Vec<Value> = sorted
        .into_iter()
        .map(|(rel_path, bytes, sha256)| {
            let role = classify_skill_role(&rel_path);
            Value::Array(vec![
                Value::String(rel_path),
                Value::String(role.to_string()),
                Value::String(sha256),
                Value::from(bytes),
            ])
        })
        .collect();
    sha256_lower_hex(canonical_json_string(&Value::Array(digest_entries)).as_bytes())
}

/// Computes the `desk-body-v1` digest and byte length of canonical skill instructions.
pub fn compute_desk_body_v1(instructions_md: &str) -> (String, usize) {
    let bytes = instructions_md.as_bytes();
    (sha256_lower_hex(bytes), bytes.len())
}
