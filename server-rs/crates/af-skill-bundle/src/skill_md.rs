use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::SkillBundleError;
use crate::tree::compute_desk_body_v1;

pub const MAX_SKILL_NAME_BYTES: usize = 64;
pub const MAX_SKILL_DESCRIPTION_BYTES: usize = 240;
pub const MAX_FRONTMATTER_BYTES: usize = 4_096;
pub const MAX_SKILL_BODY_BYTES: usize = 32_768;

/// Parsed and validated canonical `desk` tier `SKILL.md` document.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ParsedDeskSkillMd {
    pub name: String,
    pub description: String,
    pub license: String,
    pub version: String,
    pub metadata: BTreeMap<String, String>,
    pub raw_frontmatter: Map<String, Value>,
    pub instructions_md: String,
    pub body_sha256: String,
    pub body_bytes: usize,
}

fn contains_forbidden_unicode(text: &str) -> bool {
    text.chars().any(|ch| {
        matches!(
            ch,
            '\u{200B}'..='\u{200F}'
                | '\u{202A}'..='\u{202E}'
                | '\u{2060}'..='\u{206F}'
                | '\u{FEFF}'
                | '\u{007F}'
        ) || (ch.is_control() && ch != '\n')
    })
}

/// Returns true when `name` matches canonical `^[a-z0-9][a-z0-9-]*$` within 64 bytes.
pub fn is_valid_skill_name(name: &str) -> bool {
    let bytes = name.as_bytes();
    if bytes.is_empty() || bytes.len() > MAX_SKILL_NAME_BYTES {
        return false;
    }
    let first = bytes[0];
    if !(first.is_ascii_lowercase() || first.is_ascii_digit()) {
        return false;
    }
    bytes
        .iter()
        .all(|&b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

fn unquote_yaml_scalar(raw: &str) -> Result<String, SkillBundleError> {
    let trimmed = raw.trim();
    if trimmed.len() >= 2 && trimmed.starts_with('"') && trimmed.ends_with('"') {
        serde_json::from_str::<String>(trimmed).map_err(|err| {
            SkillBundleError::rejected("invalid_frontmatter", format!("Bad quoted scalar: {err}"))
        })
    } else if trimmed.len() >= 2 && trimmed.starts_with('\'') && trimmed.ends_with('\'') {
        Ok(trimmed[1..trimmed.len() - 1].replace("''", "'"))
    } else {
        Ok(trimmed.to_string())
    }
}

fn contains_dynamic_body_syntax(body: &str) -> Option<&'static str> {
    if body.contains("$ARGUMENTS") {
        return Some("$ARGUMENTS substitution is forbidden in static desk skills");
    }
    let bytes = body.as_bytes();
    for (idx, &b) in bytes.iter().enumerate() {
        if b == b'$' {
            if let Some(&next) = bytes.get(idx + 1) {
                if next.is_ascii_digit() {
                    return Some("positional $N substitution is forbidden in static desk skills");
                }
                if next == b'{' && body[idx..].contains("${ARGUMENTS") {
                    return Some(
                        "argument template substitution is forbidden in static desk skills",
                    );
                }
            }
        } else if b == b'!' && bytes.get(idx + 1) == Some(&b'`') {
            return Some("shell command interpolation !`...` is forbidden in static desk skills");
        }
    }
    for line in body.lines() {
        let trimmed = line.trim_start();
        if trimmed.starts_with("hooks:") {
            return Some("hook declarations are forbidden in static desk skills");
        }
    }
    None
}

/// Parses and enforces hygiene, portable frontmatter, and static body rules on raw `SKILL.md` bytes.
pub fn parse_desk_skill_md(raw_bytes: &[u8]) -> Result<ParsedDeskSkillMd, SkillBundleError> {
    if raw_bytes.starts_with(&[0xEF, 0xBB, 0xBF]) || raw_bytes.contains(&0) {
        return Err(SkillBundleError::rejected(
            "invalid_skill_markdown",
            "SKILL.md must be plain UTF-8 without BOM or NUL bytes",
        ));
    }
    let text = std::str::from_utf8(raw_bytes).map_err(|_| {
        SkillBundleError::rejected("invalid_skill_markdown", "SKILL.md must be valid UTF-8")
    })?;
    if text.contains('\r') {
        return Err(SkillBundleError::rejected(
            "invalid_skill_markdown",
            "SKILL.md must use LF line endings only",
        ));
    }
    if contains_forbidden_unicode(text) {
        return Err(SkillBundleError::rejected(
            "invalid_skill_markdown",
            "SKILL.md contains disallowed control or invisible unicode characters",
        ));
    }

    let Some(after_open) = text.strip_prefix("---\n") else {
        return Err(SkillBundleError::rejected(
            "invalid_frontmatter",
            "SKILL.md must start with YAML frontmatter delimiter '---'",
        ));
    };
    let Some(close_idx) = after_open.find("\n---\n") else {
        return Err(SkillBundleError::rejected(
            "invalid_frontmatter",
            "SKILL.md frontmatter is missing closing '---'",
        ));
    };

    let frontmatter_str = &after_open[..close_idx];
    if frontmatter_str.len() > MAX_FRONTMATTER_BYTES {
        return Err(SkillBundleError::rejected(
            "frontmatter_too_large",
            format!("Frontmatter exceeds {MAX_FRONTMATTER_BYTES} bytes"),
        ));
    }

    let raw_body = &after_open[close_idx + "\n---\n".len()..];
    let instructions_md = raw_body.trim().to_string();
    if instructions_md.is_empty() {
        return Err(SkillBundleError::rejected(
            "empty_skill_body",
            "SKILL.md body must be non-empty",
        ));
    }
    if instructions_md.len() > MAX_SKILL_BODY_BYTES {
        return Err(SkillBundleError::rejected(
            "body_too_large",
            format!("SKILL.md body exceeds {MAX_SKILL_BODY_BYTES} bytes"),
        ));
    }
    if let Some(reason) = contains_dynamic_body_syntax(&instructions_md) {
        return Err(SkillBundleError::rejected("dynamic_skill_syntax", reason));
    }

    let mut top_scalars: BTreeMap<String, String> = BTreeMap::new();
    let mut metadata: BTreeMap<String, String> = BTreeMap::new();
    let mut raw_frontmatter = Map::new();
    let mut in_metadata = false;

    for raw_line in frontmatter_str.lines() {
        if raw_line.trim().is_empty() || raw_line.trim_start().starts_with('#') {
            continue;
        }
        let is_indented = raw_line.starts_with("  ") || raw_line.starts_with('\t');
        if is_indented {
            if !in_metadata {
                return Err(SkillBundleError::rejected(
                    "invalid_frontmatter",
                    "Unexpected indented line outside metadata map",
                ));
            }
            if raw_line.starts_with('\t') {
                return Err(SkillBundleError::rejected(
                    "invalid_frontmatter",
                    "Tabs are forbidden in YAML frontmatter indentation",
                ));
            }
            let trimmed = raw_line.trim_start();
            let Some((k, v)) = trimmed.split_once(':') else {
                return Err(SkillBundleError::rejected(
                    "invalid_frontmatter",
                    format!("Malformed metadata entry: {trimmed}"),
                ));
            };
            let key = k.trim();
            let val_raw = v.trim();
            if key.is_empty() || val_raw.is_empty() {
                return Err(SkillBundleError::rejected(
                    "invalid_frontmatter",
                    "Nested or empty metadata entry is not allowed",
                ));
            }
            let val = unquote_yaml_scalar(val_raw)?;
            if metadata.insert(key.to_string(), val).is_some() {
                return Err(SkillBundleError::rejected(
                    "duplicate_frontmatter_key",
                    format!("Duplicate metadata key '{key}'"),
                ));
            }
            continue;
        }

        in_metadata = false;
        let Some((k, v)) = raw_line.split_once(':') else {
            return Err(SkillBundleError::rejected(
                "invalid_frontmatter",
                format!("Malformed frontmatter line: {raw_line}"),
            ));
        };
        let key = k.trim();
        let val_raw = v.trim();
        if matches!(key, "allowed-tools" | "allowedTools") {
            return Err(SkillBundleError::rejected(
                "forbidden_frontmatter_key",
                format!("'{key}' is forbidden in desk tier SKILL.md"),
            ));
        }
        if !matches!(key, "name" | "description" | "license" | "metadata") {
            return Err(SkillBundleError::rejected(
                "unknown_frontmatter_key",
                format!("Unknown frontmatter key '{key}' in desk tier SKILL.md"),
            ));
        }
        if key == "metadata" {
            if !val_raw.is_empty() {
                return Err(SkillBundleError::rejected(
                    "invalid_frontmatter",
                    "metadata must be a mapping block",
                ));
            }
            if raw_frontmatter.contains_key("metadata") {
                return Err(SkillBundleError::rejected(
                    "duplicate_frontmatter_key",
                    "Duplicate metadata key",
                ));
            }
            in_metadata = true;
            continue;
        }
        let val = unquote_yaml_scalar(val_raw)?;
        if top_scalars.insert(key.to_string(), val.clone()).is_some() {
            return Err(SkillBundleError::rejected(
                "duplicate_frontmatter_key",
                format!("Duplicate frontmatter key '{key}'"),
            ));
        }
        raw_frontmatter.insert(key.to_string(), Value::String(val));
    }

    if !metadata.is_empty() {
        let mut meta_obj = Map::new();
        for (k, v) in &metadata {
            meta_obj.insert(k.clone(), Value::String(v.clone()));
        }
        raw_frontmatter.insert("metadata".to_string(), Value::Object(meta_obj));
    }

    let name = top_scalars.remove("name").unwrap_or_default();
    if !is_valid_skill_name(&name) {
        return Err(SkillBundleError::rejected(
            "invalid_skill_name",
            "Frontmatter name must match ^[a-z0-9][a-z0-9-]*$ within 64 bytes",
        ));
    }
    let description = top_scalars.remove("description").unwrap_or_default();
    if description.is_empty() || description.len() > MAX_SKILL_DESCRIPTION_BYTES {
        return Err(SkillBundleError::rejected(
            "invalid_skill_description",
            format!("Frontmatter description must be 1..={MAX_SKILL_DESCRIPTION_BYTES} bytes"),
        ));
    }
    let license = top_scalars.remove("license").unwrap_or_default();
    if license.trim().is_empty() {
        return Err(SkillBundleError::rejected(
            "missing_license",
            "Frontmatter license is required",
        ));
    }
    let version = metadata.get("version").cloned().unwrap_or_default();
    if version.trim().is_empty() {
        return Err(SkillBundleError::rejected(
            "missing_version",
            "Frontmatter metadata.version is required",
        ));
    }

    let (body_sha256, body_bytes) = compute_desk_body_v1(&instructions_md);

    Ok(ParsedDeskSkillMd {
        name,
        description,
        license,
        version,
        metadata,
        raw_frontmatter,
        instructions_md,
        body_sha256,
        body_bytes,
    })
}
