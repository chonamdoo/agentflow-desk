use std::collections::BTreeSet;
use std::fs;
use std::path::PathBuf;

use af_skill_bundle::tree::sha256_lower_hex;
use serde_json::{Map, Value};

pub const QA_NATIVE_URI: &str = "skill://desk/releases/1.0.0/qa-summary/SKILL.md";
pub const QA_LEGACY_URI: &str = "skill://desk/qa-summary/1.0.0/SKILL.md";
pub const PROTOCOL_META_KEY: &str = "io.modelcontextprotocol/protocolVersion";

pub fn qa_summary_source() -> String {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../../skills/desk/qa-summary/1.0.0/SKILL.md");
    fs::read_to_string(path).expect("qa-summary SKILL.md")
}

fn unquote(raw: &str) -> String {
    raw.strip_prefix('"')
        .and_then(|rest| rest.strip_suffix('"'))
        .unwrap_or(raw)
        .replace("\\\"", "\"")
}

pub fn independent_frontmatter(markdown: &str) -> Value {
    let inner = markdown
        .strip_prefix("---\n")
        .and_then(|rest| rest.split("\n---\n").next())
        .expect("frontmatter block");
    let mut top = Map::new();
    let mut nested = Map::new();
    let mut in_metadata = false;
    for line in inner.lines() {
        if let Some(indented) = line.strip_prefix("  ") {
            assert!(in_metadata, "unexpected indented line {line}");
            let (key, value) = indented.split_once(": ").expect("nested pair");
            nested.insert(key.to_string(), Value::String(unquote(value)));
            continue;
        }
        let (key, value) = line.split_once(':').expect("top-level pair");
        in_metadata = key == "metadata";
        if !in_metadata {
            top.insert(key.to_string(), Value::String(unquote(value.trim())));
        }
    }
    if !nested.is_empty() {
        top.insert("metadata".to_string(), Value::Object(nested));
    }
    Value::Object(top)
}

fn is_sha256_digest(digest: &str) -> bool {
    digest.strip_prefix("sha256:").is_some_and(|hex| {
        hex.len() == 64 && hex.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
    })
}

pub fn validate_native_skill(skill: &Value, source_markdown: &str) -> Result<(), String> {
    let uri = skill["uri"].as_str().ok_or("skill.uri missing")?;
    let location = uri.strip_prefix("skill://").ok_or("uri scheme")?;
    let (skill_path, file) = location.rsplit_once('/').ok_or("uri has no file path")?;
    if file != "SKILL.md" || skill_path.is_empty() || skill_path.split('/').any(str::is_empty) {
        return Err(format!("bad skill uri {uri}"));
    }
    let frontmatter = skill.get("frontmatter").ok_or("frontmatter missing")?;
    let name = frontmatter["name"].as_str().ok_or("frontmatter.name")?;
    if frontmatter["description"].as_str().is_none() {
        return Err("frontmatter.description missing".to_string());
    }
    if skill_path.rsplit('/').next() != Some(name) {
        return Err(format!("final skill-path segment != name '{name}'"));
    }
    if frontmatter != &independent_frontmatter(source_markdown) {
        return Err("frontmatter differs from SKILL.md frontmatter".to_string());
    }
    let resources = skill["resources"].as_array().ok_or("resources missing")?;
    let mut seen = BTreeSet::new();
    let mut skill_md_listed = false;
    for resource in resources {
        let obj = resource.as_object().ok_or("resource not an object")?;
        let res_uri = obj
            .get("uri")
            .and_then(Value::as_str)
            .ok_or("resource.uri")?;
        let digest = obj.get("digest").and_then(Value::as_str).ok_or("digest")?;
        let size = obj.get("size").and_then(Value::as_u64).ok_or("size")?;
        if obj.len() != 3 || !is_sha256_digest(digest) {
            return Err(format!("malformed resource entry for {res_uri}"));
        }
        if !res_uri.starts_with(&format!("skill://{skill_path}/")) || !seen.insert(res_uri) {
            return Err(format!(
                "resource uri outside skill path or duplicate: {res_uri}"
            ));
        }
        if res_uri == uri {
            skill_md_listed = true;
            let expected = format!("sha256:{}", sha256_lower_hex(source_markdown.as_bytes()));
            if digest != expected || size != source_markdown.len() as u64 {
                return Err("SKILL.md entry digest/size differ from the bytes on disk".to_string());
            }
        }
    }
    if !skill_md_listed {
        return Err("resources do not include SKILL.md itself".to_string());
    }
    Ok(())
}

pub fn verify_read_bytes(resource: &Value, text: &str) -> Result<(), String> {
    let digest = resource["digest"].as_str().ok_or("digest")?;
    let size = resource["size"].as_u64().ok_or("size")?;
    if digest != format!("sha256:{}", sha256_lower_hex(text.as_bytes())) {
        return Err("sha256 of read bytes differs from advertised digest".to_string());
    }
    if size != text.len() as u64 {
        return Err("byte length of read bytes differs from advertised size".to_string());
    }
    Ok(())
}

pub fn validate_cacheable(result: &Value, ttl_ms: u64, scope: &str) -> Result<(), String> {
    if result["resultType"] != "complete" {
        return Err("resultType must be complete".to_string());
    }
    if result["ttlMs"].as_u64() != Some(ttl_ms) {
        return Err("ttlMs missing or unexpected".to_string());
    }
    if result["cacheScope"] != scope {
        return Err(format!("cacheScope must be {scope}"));
    }
    Ok(())
}
