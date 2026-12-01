use serde_json::{Map, Value};

use crate::SkillBundleError;
use crate::store::paths::validate_skill_name;
use crate::store::{MAX_DESCRIPTION_CHARS, SKILL_MD};

const DELIMITER: &str = "---";

/// Frontmatter of a stored `SKILL.md`: required `name` and `description` plus every other key as strings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillFrontmatter {
    pub name: String,
    pub description: String,
    pub fields: Map<String, Value>,
}

fn invalid(message: impl Into<String>) -> SkillBundleError {
    SkillBundleError::rejected("invalid_frontmatter", message)
}

fn unquote(raw: &str) -> Result<String, SkillBundleError> {
    let trimmed = raw.trim();
    let quoted_by =
        |quote: char| trimmed.len() >= 2 && trimmed.starts_with(quote) && trimmed.ends_with(quote);
    if quoted_by('"') {
        return serde_json::from_str::<String>(trimmed)
            .map_err(|err| invalid(format!("Bad double-quoted scalar: {err}")));
    }
    if quoted_by('\'') {
        return Ok(trimmed[1..trimmed.len() - 1].replace("''", "'"));
    }
    let plain = trimmed.split(" #").next().unwrap_or(trimmed).trim_end();
    if plain.starts_with(['>', '|', '[', '{', '&', '*', '!', '%', '@', '`']) {
        return Err(invalid(format!(
            "Unsupported YAML construct in value '{plain}': use a plain or quoted single-line scalar"
        )));
    }
    Ok(plain.to_string())
}

fn split_pair(line: &str) -> Result<(&str, &str), SkillBundleError> {
    let (key, value) = line
        .split_once(':')
        .ok_or_else(|| invalid(format!("Malformed frontmatter line: {line}")))?;
    let key = key.trim();
    let well_formed = !key.is_empty()
        && key
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'));
    if !well_formed {
        return Err(invalid(format!(
            "Malformed frontmatter key in line: {line}"
        )));
    }
    Ok((key, value))
}

fn frontmatter_block(text: &str) -> Result<Vec<&str>, SkillBundleError> {
    let mut lines = text.lines().map(|line| line.trim_end_matches('\r'));
    if lines.next() != Some(DELIMITER) {
        return Err(invalid(format!(
            "{SKILL_MD} must start with a '---' frontmatter delimiter"
        )));
    }
    let mut block = Vec::new();
    for line in lines {
        if line == DELIMITER {
            return Ok(block);
        }
        block.push(line);
    }
    Err(invalid(format!(
        "{SKILL_MD} frontmatter is missing the closing '---'"
    )))
}

/// Parses the YAML frontmatter of a `SKILL.md` and enforces the `name` and `description` rules.
pub fn parse_skill_frontmatter(text: &str) -> Result<SkillFrontmatter, SkillBundleError> {
    let mut fields = Map::new();
    let mut open_mapping: Option<String> = None;

    for line in frontmatter_block(text)? {
        if line.trim().is_empty() || line.trim_start().starts_with('#') {
            continue;
        }
        if line.starts_with('\t') {
            return Err(invalid("Tabs are not allowed in frontmatter indentation"));
        }
        if line.starts_with(' ') {
            let Some(parent) = open_mapping.as_deref() else {
                return Err(invalid(format!("Unexpected indented line: {line}")));
            };
            let (key, value) = split_pair(line.trim_start())?;
            let value = unquote(value)?;
            let Some(Value::Object(nested)) = fields.get_mut(parent) else {
                return Err(invalid(format!("Unexpected indented line: {line}")));
            };
            if nested
                .insert(key.to_string(), Value::String(value))
                .is_some()
            {
                return Err(invalid(format!("Duplicate key '{key}' under '{parent}'")));
            }
            continue;
        }
        let (key, value) = split_pair(line)?;
        let value = value.trim();
        let entry = if value.is_empty() {
            open_mapping = Some(key.to_string());
            Value::Object(Map::new())
        } else {
            open_mapping = None;
            Value::String(unquote(value)?)
        };
        if fields.insert(key.to_string(), entry).is_some() {
            return Err(invalid(format!("Duplicate frontmatter key '{key}'")));
        }
    }

    let take_string = |fields: &Map<String, Value>, key: &str| match fields.get(key) {
        Some(Value::String(text)) => Ok(text.clone()),
        _ => Err(invalid(format!(
            "Frontmatter requires a scalar '{key}' value"
        ))),
    };
    let name = take_string(&fields, "name")?;
    validate_skill_name(&name)?;
    let description = take_string(&fields, "description")?;
    if description.trim().is_empty() || description.chars().count() > MAX_DESCRIPTION_CHARS {
        return Err(SkillBundleError::rejected(
            "invalid_skill_description",
            format!("Frontmatter description must be 1..={MAX_DESCRIPTION_CHARS} characters"),
        ));
    }
    Ok(SkillFrontmatter {
        name,
        description,
        fields,
    })
}
