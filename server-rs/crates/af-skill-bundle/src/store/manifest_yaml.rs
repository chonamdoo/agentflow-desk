use std::collections::BTreeSet;

use serde_json::{Map, Value};

use crate::SkillBundleError;
use crate::store::MANIFEST_YAML;
use crate::store::frontmatter::parse_manifest_mapping;
use crate::store::paths::validate_rel_path;

const MANIFEST_KEYS: &[&str] = &[
    "name",
    "version",
    "attach",
    "inject",
    "requires_skills",
    "also_review",
    "requires",
    "produces",
    "cost_hint",
    "host_delivery",
    "hosts",
    "routing",
    "skip_when",
    "required_read",
];
const SKIP_WHEN_KEYS: &[&str] = &["mode", "architecture", "stacks_any", "stacks_none"];
const SKIP_MODES: &[&str] = &["code", "doc", "general"];
const ARCHITECTURES: &[&str] = &[
    "none",
    "custom",
    "clean",
    "hexagonal",
    "fsd",
    "feature",
    "compiler",
    "cli",
    "library",
];
const HOST_DELIVERIES: &[&str] = &["explicit", "implicit", "none"];

/// What a validated `manifest.yaml` tells the publish gate.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ManifestSummary {
    pub inject: Vec<String>,
}

fn invalid(message: impl Into<String>) -> SkillBundleError {
    SkillBundleError::rejected("invalid_manifest", message)
}

fn is_name(text: &str) -> bool {
    (1..=64).contains(&text.len())
        && text
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

fn list<'a>(value: &'a Value, key: &str) -> Result<&'a [Value], SkillBundleError> {
    value
        .as_array()
        .map(Vec::as_slice)
        .ok_or_else(|| invalid(format!("manifest.yaml '{key}' must be a list")))
}

fn names_list(value: &Value, key: &str) -> Result<(), SkillBundleError> {
    let slice = list(value, key)?;
    let mut seen = (slice.len() > 1).then(BTreeSet::new);
    for item_val in slice {
        let item = item_val
            .as_str()
            .ok_or_else(|| invalid(format!("manifest.yaml '{key}' must hold strings")))?;
        if !is_name(item) {
            return Err(invalid(format!(
                "manifest.yaml '{key}' entry '{item}' must match [a-z0-9-]{{1,64}}"
            )));
        }
        if let Some(set) = seen.as_mut()
            && !set.insert(item)
        {
            return Err(invalid(format!(
                "manifest.yaml '{key}' lists '{item}' more than once"
            )));
        }
    }
    Ok(())
}

fn one_of_list(value: &Value, key: &str, allowed: &[&str]) -> Result<(), SkillBundleError> {
    for item_val in list(value, key)? {
        let item = item_val
            .as_str()
            .ok_or_else(|| invalid(format!("manifest.yaml '{key}' must hold strings")))?;
        if !allowed.contains(&item) {
            return Err(invalid(format!(
                "manifest.yaml '{key}' entry '{item}' must be one of {}",
                allowed.join(", ")
            )));
        }
    }
    Ok(())
}

fn check_skip_when(value: &Value) -> Result<(), SkillBundleError> {
    let object = value
        .as_object()
        .ok_or_else(|| invalid("manifest.yaml 'skip_when' must be a mapping"))?;
    reject_unknown(object, SKIP_WHEN_KEYS, "manifest.yaml skip_when")?;
    for (key, entry) in object {
        let path = format!("skip_when.{key}");
        match key.as_str() {
            "mode" => one_of_list(entry, &path, SKIP_MODES)?,
            "architecture" => one_of_list(entry, &path, ARCHITECTURES)?,
            _ => names_list(entry, &path)?,
        }
    }
    Ok(())
}

fn reject_unknown(
    object: &Map<String, Value>,
    allowed: &[&str],
    scope: &str,
) -> Result<(), SkillBundleError> {
    if object.keys().all(|key| allowed.contains(&key.as_str())) {
        return Ok(());
    }
    let unknown: Vec<&str> = object
        .keys()
        .map(String::as_str)
        .filter(|key| !allowed.contains(key))
        .collect();
    Err(invalid(format!(
        "{scope} has unknown keys: {}",
        unknown.join(", ")
    )))
}

fn check_inject(
    value: &Value,
    release_paths: &BTreeSet<&str>,
) -> Result<Vec<String>, SkillBundleError> {
    let slice = list(value, "inject")?;
    let mut inject = Vec::with_capacity(slice.len());
    for item in slice {
        let path = item
            .as_str()
            .ok_or_else(|| invalid("manifest.yaml 'inject' must hold strings"))?;
        validate_rel_path(path).map_err(|err| invalid(format!("inject entry: {err}")))?;
        if path == MANIFEST_YAML || !release_paths.contains(path) {
            return Err(invalid(format!(
                "inject entry '{path}' is not a file of this release"
            )));
        }
        inject.push(path.to_string());
    }
    Ok(inject)
}

/// Validates a `manifest.yaml` against agentflow-core's strict key list and value types.
///
/// `name` must equal the skill name when present, and every `inject` entry must be a file of the release.
pub fn validate_manifest_yaml(
    skill_name: &str,
    bytes: &[u8],
    release_paths: &BTreeSet<&str>,
) -> Result<ManifestSummary, SkillBundleError> {
    let text = std::str::from_utf8(bytes).map_err(|_| invalid("manifest.yaml must be UTF-8"))?;
    let map = parse_manifest_mapping(text)?;
    reject_unknown(&map, MANIFEST_KEYS, "manifest.yaml")?;
    let mut summary = ManifestSummary::default();
    for (key, value) in &map {
        match key.as_str() {
            "name" => {
                if value.as_str() != Some(skill_name) {
                    return Err(invalid(format!(
                        "manifest.yaml name must equal the skill name '{skill_name}'"
                    )));
                }
            }
            "host_delivery" => {
                if !value.as_str().is_some_and(|v| HOST_DELIVERIES.contains(&v)) {
                    return Err(invalid(format!(
                        "manifest.yaml 'host_delivery' must be one of {}",
                        HOST_DELIVERIES.join(", ")
                    )));
                }
            }
            "inject" => summary.inject = check_inject(value, release_paths)?,
            "requires_skills" => names_list(value, "requires_skills")?,
            "skip_when" => check_skip_when(value)?,
            "required_read" if !value.is_boolean() => {
                return Err(invalid(
                    "manifest.yaml 'required_read' must be true or false",
                ));
            }
            _ => {}
        }
    }
    Ok(summary)
}
