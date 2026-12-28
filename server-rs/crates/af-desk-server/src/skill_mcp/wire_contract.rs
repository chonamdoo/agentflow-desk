use std::collections::BTreeSet;

use af_skill_bundle::tree::sha256_lower_hex;
use serde_json::{Map, Value, json};

use super::{SKILL_MCP_TOOLS, is_safe_skill_rel_path};

pub const SKILL_GET_TOOL_NAME: &str = SKILL_MCP_TOOLS[1];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SkillGetServerKind {
    Distribution,
    Execution,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExpectedSkillFile {
    pub rel_path: String,
    pub bytes: u64,
    pub sha256: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExpectedSkillRelease {
    pub id: String,
    pub version: Option<String>,
    pub files: Vec<ExpectedSkillFile>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DecodedSkillFile {
    pub rel_path: String,
    pub text: String,
    pub reported_bytes: u64,
    pub reported_sha256: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DecodedSkillGetResponse {
    Distribution {
        id: String,
        version: String,
        files: Vec<DecodedSkillFile>,
    },
    Execution {
        text: String,
        reported_id: Option<String>,
        reported_version: Option<String>,
        reported_rel_path: Option<String>,
        reported_bytes: Option<u64>,
        reported_sha256: Option<String>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VerifiedSkillFile {
    pub rel_path: String,
    pub text: String,
    pub bytes: u64,
    pub sha256: String,
    pub reported_bytes: Option<u64>,
    pub reported_sha256: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VerifiedSkillPayload {
    pub server_kind: SkillGetServerKind,
    pub reported_id: Option<String>,
    pub reported_version: Option<String>,
    pub reported_rel_path: Option<String>,
    pub files: Vec<VerifiedSkillFile>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SkillVerifyError {
    InvalidResponse(&'static str),
    MissingMetadata(&'static str),
    IdMismatch {
        expected: String,
        actual: String,
    },
    VersionMismatch {
        expected: String,
        actual: String,
    },
    MissingFile {
        rel_path: String,
    },
    ByteLengthMismatch {
        rel_path: String,
        expected: u64,
        actual: u64,
    },
    DigestMismatch {
        rel_path: String,
        expected: String,
        actual: String,
    },
}

pub fn canonical_skills_get_params(id: &str, version: Option<&str>) -> Value {
    let mut args = Map::new();
    args.insert("id".to_string(), json!(id));
    if let Some(ver) = version {
        args.insert("version".to_string(), json!(ver));
    }
    json!({
        "name": SKILL_GET_TOOL_NAME,
        "arguments": args
    })
}

pub fn normalize_sha256_hex(raw: &str) -> Result<String, SkillVerifyError> {
    let hex = raw.strip_prefix("sha256:").unwrap_or(raw);
    if hex.len() != 64 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(SkillVerifyError::InvalidResponse(
            "invalid sha256 digest format",
        ));
    }
    Ok(hex.to_ascii_lowercase())
}

fn required_non_empty_str<'a>(
    obj: &'a Map<String, Value>,
    key: &str,
    err: &'static str,
) -> Result<&'a str, SkillVerifyError> {
    let value = obj
        .get(key)
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .ok_or(SkillVerifyError::MissingMetadata(err))?;
    Ok(value)
}

fn optional_non_empty_str(
    obj: Option<&Map<String, Value>>,
    key: &str,
    err: &'static str,
) -> Result<Option<String>, SkillVerifyError> {
    let Some(value) = obj.and_then(|map| map.get(key)) else {
        return Ok(None);
    };
    let text = value
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or(SkillVerifyError::InvalidResponse(err))?;
    Ok(Some(text.to_owned()))
}

fn optional_u64(
    obj: Option<&Map<String, Value>>,
    key: &str,
    err: &'static str,
) -> Result<Option<u64>, SkillVerifyError> {
    let Some(value) = obj.and_then(|map| map.get(key)) else {
        return Ok(None);
    };
    let number = value
        .as_u64()
        .ok_or(SkillVerifyError::InvalidResponse(err))?;
    Ok(Some(number))
}

fn extract_execution_sha256(
    root: &Map<String, Value>,
    structured: Option<&Map<String, Value>>,
) -> Result<Option<String>, SkillVerifyError> {
    let top_raw = match root.get("sha256") {
        None => None,
        Some(value) => Some(value.as_str().ok_or(SkillVerifyError::InvalidResponse(
            "execution sha256 must be a string",
        ))?),
    };
    let sc_raw = match structured.and_then(|sc| sc.get("sha256").or_else(|| sc.get("digest"))) {
        None => None,
        Some(value) => Some(value.as_str().ok_or(SkillVerifyError::InvalidResponse(
            "structured sha256 must be a string",
        ))?),
    };
    match (top_raw, sc_raw) {
        (None, None) => Ok(None),
        (Some(raw), None) | (None, Some(raw)) => normalize_sha256_hex(raw).map(Some),
        (Some(top), Some(sc)) => {
            let top_hex = normalize_sha256_hex(top)?;
            let sc_hex = normalize_sha256_hex(sc)?;
            if top_hex != sc_hex {
                return Err(SkillVerifyError::DigestMismatch {
                    rel_path: "SKILL.md".to_string(),
                    expected: top_hex,
                    actual: sc_hex,
                });
            }
            Ok(Some(top_hex))
        }
    }
}

pub fn decode_skills_get_response(
    kind: SkillGetServerKind,
    result: &Value,
) -> Result<DecodedSkillGetResponse, SkillVerifyError> {
    let root = result.as_object().ok_or(SkillVerifyError::InvalidResponse(
        "result must be a JSON object",
    ))?;
    if root.get("isError").and_then(Value::as_bool) == Some(true) {
        return Err(SkillVerifyError::InvalidResponse(
            "tool result reported isError=true",
        ));
    }

    match kind {
        SkillGetServerKind::Distribution => {
            let skill = root
                .get("structuredContent")
                .and_then(Value::as_object)
                .and_then(|sc| sc.get("skill"))
                .and_then(Value::as_object)
                .ok_or(SkillVerifyError::MissingMetadata(
                    "missing structuredContent.skill",
                ))?;
            let id = required_non_empty_str(skill, "id", "missing skill.id")?.to_owned();
            let version =
                required_non_empty_str(skill, "version", "missing skill.version")?.to_owned();
            let raw_files = skill
                .get("files")
                .and_then(Value::as_array)
                .filter(|items| !items.is_empty())
                .ok_or(SkillVerifyError::MissingMetadata("missing skill.files"))?;
            let mut files = Vec::with_capacity(raw_files.len());
            let mut seen = BTreeSet::new();
            for item in raw_files {
                let obj = item
                    .as_object()
                    .ok_or(SkillVerifyError::InvalidResponse("file must be an object"))?;
                let rel_path = required_non_empty_str(obj, "relPath", "missing file.relPath")?;
                if !is_safe_skill_rel_path(rel_path) {
                    return Err(SkillVerifyError::InvalidResponse("unsafe file.relPath"));
                }
                if !seen.insert(rel_path.to_owned()) {
                    return Err(SkillVerifyError::InvalidResponse("duplicate file.relPath"));
                }
                let text = obj
                    .get("text")
                    .and_then(Value::as_str)
                    .ok_or(SkillVerifyError::MissingMetadata("missing file.text"))?
                    .to_owned();
                let reported_bytes = obj
                    .get("bytes")
                    .and_then(Value::as_u64)
                    .ok_or(SkillVerifyError::MissingMetadata("missing file.bytes"))?;
                let raw_digest = required_non_empty_str(obj, "digest", "missing file.digest")?;
                let reported_sha256 = normalize_sha256_hex(raw_digest)?;
                files.push(DecodedSkillFile {
                    rel_path: rel_path.to_owned(),
                    text,
                    reported_bytes,
                    reported_sha256,
                });
            }
            Ok(DecodedSkillGetResponse::Distribution { id, version, files })
        }
        SkillGetServerKind::Execution => {
            let content = root
                .get("content")
                .and_then(Value::as_array)
                .ok_or(SkillVerifyError::InvalidResponse("missing content array"))?;
            let [item] = content.as_slice() else {
                return Err(SkillVerifyError::InvalidResponse(
                    "expected single content item",
                ));
            };
            let item_obj = item.as_object().ok_or(SkillVerifyError::InvalidResponse(
                "content item must be an object",
            ))?;
            if item_obj.get("type").and_then(Value::as_str) != Some("text") {
                return Err(SkillVerifyError::InvalidResponse(
                    "expected text content item",
                ));
            }
            let text = item_obj
                .get("text")
                .and_then(Value::as_str)
                .ok_or(SkillVerifyError::InvalidResponse("missing content text"))?
                .to_owned();
            let structured = match root.get("structuredContent") {
                None | Some(Value::Null) => None,
                Some(Value::Object(map)) => Some(map),
                Some(_) => {
                    return Err(SkillVerifyError::InvalidResponse(
                        "execution structuredContent must be an object",
                    ));
                }
            };
            let reported_id = optional_non_empty_str(structured, "id", "invalid structured id")?;
            let reported_version =
                optional_non_empty_str(structured, "version", "invalid structured version")?;
            let reported_rel_path =
                optional_non_empty_str(structured, "relPath", "invalid structured relPath")?;
            if let Some(ref rel) = reported_rel_path
                && !is_safe_skill_rel_path(rel)
            {
                return Err(SkillVerifyError::InvalidResponse(
                    "unsafe structured relPath",
                ));
            }
            let reported_bytes = optional_u64(structured, "bytes", "invalid structured bytes")?;
            let reported_sha256 = extract_execution_sha256(root, structured)?;
            Ok(DecodedSkillGetResponse::Execution {
                text,
                reported_id,
                reported_version,
                reported_rel_path,
                reported_bytes,
                reported_sha256,
            })
        }
    }
}

fn verify_bytes_and_digest(
    rel_path: &str,
    text: &str,
    expected_bytes: u64,
    expected_sha256: &str,
) -> Result<(), SkillVerifyError> {
    let actual_bytes = text.len() as u64;
    if actual_bytes != expected_bytes {
        return Err(SkillVerifyError::ByteLengthMismatch {
            rel_path: rel_path.to_owned(),
            expected: expected_bytes,
            actual: actual_bytes,
        });
    }
    let actual_sha256 = sha256_lower_hex(text.as_bytes());
    if actual_sha256 != expected_sha256 {
        return Err(SkillVerifyError::DigestMismatch {
            rel_path: rel_path.to_owned(),
            expected: expected_sha256.to_owned(),
            actual: actual_sha256,
        });
    }
    Ok(())
}

pub fn verify_skills_get_response(
    kind: SkillGetServerKind,
    result: &Value,
    expected: &ExpectedSkillRelease,
) -> Result<VerifiedSkillPayload, SkillVerifyError> {
    let decoded = decode_skills_get_response(kind, result)?;
    match decoded {
        DecodedSkillGetResponse::Distribution { id, version, files } => {
            if expected.files.is_empty() {
                return Err(SkillVerifyError::MissingMetadata("missing expected files"));
            }
            if id != expected.id {
                return Err(SkillVerifyError::IdMismatch {
                    expected: expected.id.clone(),
                    actual: id,
                });
            }
            if let Some(ref exp_ver) = expected.version
                && &version != exp_ver
            {
                return Err(SkillVerifyError::VersionMismatch {
                    expected: exp_ver.clone(),
                    actual: version,
                });
            }
            let mut verified = Vec::with_capacity(expected.files.len());
            for exp_file in &expected.files {
                let exp_sha = normalize_sha256_hex(&exp_file.sha256)?;
                let found = files
                    .iter()
                    .find(|file| file.rel_path == exp_file.rel_path)
                    .ok_or_else(|| SkillVerifyError::MissingFile {
                        rel_path: exp_file.rel_path.clone(),
                    })?;
                if found.reported_bytes != exp_file.bytes {
                    return Err(SkillVerifyError::ByteLengthMismatch {
                        rel_path: exp_file.rel_path.clone(),
                        expected: exp_file.bytes,
                        actual: found.reported_bytes,
                    });
                }
                if found.reported_sha256 != exp_sha {
                    return Err(SkillVerifyError::DigestMismatch {
                        rel_path: exp_file.rel_path.clone(),
                        expected: exp_sha,
                        actual: found.reported_sha256.clone(),
                    });
                }
                verify_bytes_and_digest(&exp_file.rel_path, &found.text, exp_file.bytes, &exp_sha)?;
                verified.push(VerifiedSkillFile {
                    rel_path: exp_file.rel_path.clone(),
                    text: found.text.clone(),
                    bytes: exp_file.bytes,
                    sha256: exp_sha,
                    reported_bytes: Some(found.reported_bytes),
                    reported_sha256: Some(found.reported_sha256.clone()),
                });
            }
            Ok(VerifiedSkillPayload {
                server_kind: SkillGetServerKind::Distribution,
                reported_id: Some(id),
                reported_version: Some(version),
                reported_rel_path: verified.first().map(|f| f.rel_path.clone()),
                files: verified,
            })
        }
        DecodedSkillGetResponse::Execution {
            text,
            reported_id,
            reported_version,
            reported_rel_path,
            reported_bytes,
            reported_sha256,
        } => {
            let skill_md = expected
                .files
                .iter()
                .find(|file| file.rel_path == "SKILL.md")
                .ok_or_else(|| SkillVerifyError::MissingFile {
                    rel_path: "SKILL.md".to_string(),
                })?;
            let exp_sha = normalize_sha256_hex(&skill_md.sha256)?;
            if let Some(ref actual_id) = reported_id
                && actual_id != &expected.id
            {
                return Err(SkillVerifyError::IdMismatch {
                    expected: expected.id.clone(),
                    actual: actual_id.clone(),
                });
            }
            if let (Some(exp_ver), Some(actual_ver)) = (&expected.version, &reported_version)
                && actual_ver != exp_ver
            {
                return Err(SkillVerifyError::VersionMismatch {
                    expected: exp_ver.clone(),
                    actual: actual_ver.clone(),
                });
            }
            if let Some(ref rel) = reported_rel_path
                && rel != "SKILL.md"
            {
                return Err(SkillVerifyError::MissingFile {
                    rel_path: rel.clone(),
                });
            }
            if let Some(actual_bytes) = reported_bytes
                && actual_bytes != skill_md.bytes
            {
                return Err(SkillVerifyError::ByteLengthMismatch {
                    rel_path: "SKILL.md".to_string(),
                    expected: skill_md.bytes,
                    actual: actual_bytes,
                });
            }
            if let Some(ref actual_sha) = reported_sha256
                && actual_sha != &exp_sha
            {
                return Err(SkillVerifyError::DigestMismatch {
                    rel_path: "SKILL.md".to_string(),
                    expected: exp_sha,
                    actual: actual_sha.clone(),
                });
            }
            verify_bytes_and_digest("SKILL.md", &text, skill_md.bytes, &exp_sha)?;
            Ok(VerifiedSkillPayload {
                server_kind: SkillGetServerKind::Execution,
                reported_id,
                reported_version,
                reported_rel_path,
                files: vec![VerifiedSkillFile {
                    rel_path: "SKILL.md".to_string(),
                    text,
                    bytes: skill_md.bytes,
                    sha256: exp_sha,
                    reported_bytes,
                    reported_sha256,
                }],
            })
        }
    }
}

pub fn require_full_metadata(payload: &VerifiedSkillPayload) -> Result<(), SkillVerifyError> {
    if payload.reported_id.is_none() {
        return Err(SkillVerifyError::MissingMetadata("missing reported id"));
    }
    if payload.reported_version.is_none() {
        return Err(SkillVerifyError::MissingMetadata(
            "missing reported version",
        ));
    }
    if payload.reported_rel_path.is_none() {
        return Err(SkillVerifyError::MissingMetadata(
            "missing reported relPath",
        ));
    }
    if payload.files.is_empty() {
        return Err(SkillVerifyError::MissingMetadata("missing verified files"));
    }
    for file in &payload.files {
        if file.reported_bytes.is_none() {
            return Err(SkillVerifyError::MissingMetadata("missing reported bytes"));
        }
        if file.reported_sha256.is_none() {
            return Err(SkillVerifyError::MissingMetadata("missing reported sha256"));
        }
    }
    Ok(())
}
