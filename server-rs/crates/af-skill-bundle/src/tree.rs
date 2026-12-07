use std::collections::BTreeMap;
use std::io::Write;

use serde_json::Value;
use sha2::{Digest, Sha256};

fn digest_to_lower_hex(digest: &[u8; 32]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut buf = [0u8; 64];
    for (i, &byte) in digest.iter().enumerate() {
        buf[i * 2] = HEX[(byte >> 4) as usize];
        buf[i * 2 + 1] = HEX[(byte & 0x0f) as usize];
    }
    std::str::from_utf8(&buf).expect("ascii hex").to_owned()
}

struct Sha256Writer(Sha256);

impl Write for Sha256Writer {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.update(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// Computes the lowercase hexadecimal SHA-256 digest of raw bytes.
pub fn sha256_lower_hex(bytes: &[u8]) -> String {
    let digest: [u8; 32] = Sha256::digest(bytes).into();
    digest_to_lower_hex(&digest)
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

pub(crate) fn compute_desk_tree_v1_borrowed(entries: &[(&str, u64, &str)]) -> String {
    let mut sorted = entries.to_vec();
    sorted.sort_by(|a, b| a.0.cmp(b.0));
    let mut writer = Sha256Writer(Sha256::new());
    let _ = writer.write_all(b"[");
    for (idx, &(rel_path, bytes, sha256)) in sorted.iter().enumerate() {
        if idx > 0 {
            let _ = writer.write_all(b",");
        }
        let role = classify_skill_role(rel_path);
        let _ = serde_json::to_writer(&mut writer, &(rel_path, role, sha256, bytes));
    }
    let _ = writer.write_all(b"]");
    let digest: [u8; 32] = writer.0.finalize().into();
    digest_to_lower_hex(&digest)
}

/// Computes the `desk-tree-v1` digest from `(rel_path, bytes, sha256)` entries.
pub fn compute_desk_tree_v1(entries: &[(String, u64, String)]) -> String {
    let borrowed: Vec<(&str, u64, &str)> = entries
        .iter()
        .map(|(rel_path, bytes, sha256)| (rel_path.as_str(), *bytes, sha256.as_str()))
        .collect();
    compute_desk_tree_v1_borrowed(&borrowed)
}

/// Computes the `desk-body-v1` digest and byte length of canonical skill instructions.
pub fn compute_desk_body_v1(instructions_md: &str) -> (String, usize) {
    let bytes = instructions_md.as_bytes();
    (sha256_lower_hex(bytes), bytes.len())
}
