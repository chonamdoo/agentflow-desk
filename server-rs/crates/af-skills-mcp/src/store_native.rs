use af_skill_bundle::store::SKILL_MD;
use af_skill_bundle::store::intake::as_text;
use serde_json::{Map, Value, json};

use crate::beta_sep2640::mark_cacheable;
use crate::catalog::{RpcErr, native_resource_uri, native_skill_uri, page_bounds};
use crate::store_source::{
    ExcludedRelease, StoreSnapshot, StoreSource, VerifiedSkill, parse_native_uri,
};
use af_skill_bundle::store::channel::ChannelSignature;

pub const META_PREFIX: &str = "com.agentflow.skills/";

const BASE64_ALPHABET: &[u8; 64] =
    b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

/// Returns true when the URI is shaped like a native release URI and therefore belongs to the store.
pub fn is_native_uri(uri: &str) -> bool {
    parse_native_uri(uri).is_some()
}

/// Returns the MIME type for a file path given whether its bytes are served as text.
pub fn mime_type_for(rel_path: &str, is_text: bool) -> &'static str {
    if !is_text {
        return "application/octet-stream";
    }
    let extension = rel_path.rsplit_once('.').map(|(_, ext)| ext);
    match extension {
        Some(ext) if ext.eq_ignore_ascii_case("md") || ext.eq_ignore_ascii_case("markdown") => {
            "text/markdown"
        }
        Some(ext) if ext.eq_ignore_ascii_case("json") => "application/json",
        _ => "text/plain",
    }
}

/// Encodes bytes as standard padded base64.
pub fn base64_encode(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b0 = u32::from(chunk[0]);
        let b1 = u32::from(chunk.get(1).copied().unwrap_or(0));
        let b2 = u32::from(chunk.get(2).copied().unwrap_or(0));
        let triple = (b0 << 16) | (b1 << 8) | b2;
        for (position, shift) in [18, 12, 6, 0].into_iter().enumerate() {
            if position <= chunk.len() {
                let index = ((triple >> shift) & 0x3f) as usize;
                out.push(char::from(BASE64_ALPHABET[index]));
            } else {
                out.push('=');
            }
        }
    }
    out
}

fn resource_entries(skill: &VerifiedSkill) -> Vec<Value> {
    skill
        .ordered_paths()
        .into_iter()
        .filter_map(|path| skill.manifest.file(path))
        .map(|file| {
            json!({
                "uri": native_resource_uri(&skill.version, &skill.name, &file.path),
                "digest": format!("sha256:{}", file.sha256),
                "size": file.size
            })
        })
        .collect()
}

fn meta_key(name: &str) -> String {
    format!("{META_PREFIX}{name}")
}

fn native_skill_json(skill: &VerifiedSkill) -> Value {
    let mut entry = json!({
        "uri": native_skill_uri(&skill.version, &skill.name),
        "frontmatter": skill.frontmatter.fields,
        "resources": resource_entries(skill)
    });
    if let Some(envelope) = &skill.signature {
        entry["_meta"] = json!({ meta_key("release"): envelope });
    }
    entry
}

fn channel_meta(snapshot: &StoreSnapshot<'_>) -> Map<String, Value> {
    let mut meta = Map::new();
    meta.insert(meta_key("revision"), json!(snapshot.revision()));
    let signature = snapshot.channel_signature();
    meta.insert(meta_key("channelSignature"), json!(signature.status()));
    if let ChannelSignature::Signed(envelope) = signature {
        meta.insert(meta_key("channel"), json!(envelope));
    }
    meta
}

fn excluded_json(excluded: &[ExcludedRelease]) -> Value {
    Value::Array(
        excluded
            .iter()
            .map(|entry| json!({ "release": entry.release, "code": entry.code }))
            .collect(),
    )
}

fn paged_result(
    key: &str,
    mut items: Vec<Value>,
    page_size: usize,
    cursor: Option<&str>,
) -> Result<Value, RpcErr> {
    let (start, end, next_cursor) = page_bounds(items.len(), page_size, cursor)?;
    let page: Vec<Value> = items.drain(start..end).collect();
    let mut obj = Map::new();
    obj.insert(key.to_string(), Value::Array(page));
    if let Some(next) = next_cursor {
        obj.insert("nextCursor".to_string(), Value::String(next));
    }
    Ok(mark_cacheable(Value::Object(obj)))
}

fn cursor_of(params: &Value) -> Result<Option<&str>, RpcErr> {
    crate::catalog::parse_optional_cursor(params)
}

fn required_uri(params: &Value) -> Result<&str, RpcErr> {
    params.get("uri").and_then(Value::as_str).ok_or_else(|| {
        (
            -32602,
            "Missing required string parameter 'uri'".to_string(),
        )
    })
}

/// Serves native `skills/list`: exactly the active, intact release of each skill.
pub fn skills_list(source: &StoreSource, params: &Value) -> Result<Value, RpcErr> {
    let cursor = cursor_of(params)?;
    let snapshot = source.snapshot()?;
    let report = snapshot.active_report();
    let skills = report.skills.iter().map(native_skill_json).collect();
    let mut result = paged_result("skills", skills, source.page_size(), cursor)?;
    let mut meta = channel_meta(&snapshot);
    meta.insert(meta_key("excluded"), excluded_json(&report.excluded));
    result["_meta"] = Value::Object(meta);
    Ok(result)
}

/// Serves native `skills/get` for any retained release.
pub fn skills_get(source: &StoreSource, params: &Value) -> Result<Value, RpcErr> {
    let uri = required_uri(params)?;
    let unknown = || (-32602, format!("Unknown skill URI: {uri}"));
    let native = parse_native_uri(uri)
        .filter(|n| n.rel_path == SKILL_MD)
        .ok_or_else(unknown)?;
    let snapshot = source.snapshot()?;
    let skill = snapshot.retained_skill(native.name, native.version)?;
    let mut result = mark_cacheable(json!({ "skill": native_skill_json(&skill) }));
    result["_meta"] = Value::Object(channel_meta(&snapshot));
    Ok(result)
}

/// Serves native `resources/list`: every file of every active skill, `SKILL.md` first.
pub fn resources_list(source: &StoreSource, params: &Value) -> Result<Value, RpcErr> {
    let cursor = cursor_of(params)?;
    let snapshot = source.snapshot()?;
    let resources = snapshot
        .active_skills()
        .iter()
        .flat_map(resource_list_entries)
        .collect();
    paged_result("resources", resources, source.page_size(), cursor)
}

fn resource_list_entries(skill: &VerifiedSkill) -> Vec<Value> {
    skill
        .ordered_paths()
        .into_iter()
        .filter_map(|path| skill.manifest.file(path))
        .map(|file| {
            let mut entry = json!({
                "uri": native_resource_uri(&skill.version, &skill.name, &file.path),
                "name": format!("{}/{}", skill.name, file.path),
                "mimeType": mime_type_for(&file.path, !skill.is_binary(&file.path)),
                "size": file.size,
                "digest": format!("sha256:{}", file.sha256)
            });
            if file.path == SKILL_MD {
                entry["description"] = json!(skill.frontmatter.description);
            }
            entry
        })
        .collect()
}

/// Serves native `resources/read` for any file of a retained release after re-verifying its bytes.
pub fn resources_read(source: &StoreSource, uri: &str) -> Result<Value, RpcErr> {
    let native =
        parse_native_uri(uri).ok_or_else(|| (-32602, format!("Unknown resource URI: {uri}")))?;
    let bytes = source.snapshot()?.read_file(&native)?;
    let text = as_text(&bytes);
    let mut content = json!({
        "uri": uri,
        "mimeType": mime_type_for(native.rel_path, text.is_some())
    });
    match text {
        Some(text) => content["text"] = Value::String(text.to_string()),
        None => content["blob"] = Value::String(base64_encode(&bytes)),
    }
    Ok(mark_cacheable(json!({ "contents": [content] })))
}
