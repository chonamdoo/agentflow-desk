use crate::SkillBundleError;
use crate::skill_md::is_valid_skill_name;

use super::{MANIFEST_YAML, SKILL_MD};

const ALLOWED_TOP_DIRS: &[&str] = &["references", "scripts", "assets"];
const MAX_SEGMENT_BYTES: usize = 100;
const MAX_PATH_BYTES: usize = 240;
const MAX_VERSION_PART_DIGITS: usize = 9;

const WINDOWS_RESERVED_STEMS: &[&str] = &["con", "prn", "aux", "nul"];

fn is_windows_reserved(segment: &str) -> bool {
    let stem = segment.split('.').next().unwrap_or(segment);
    if WINDOWS_RESERVED_STEMS
        .iter()
        .any(|reserved| stem.eq_ignore_ascii_case(reserved))
    {
        return true;
    }
    let bytes = stem.as_bytes();
    bytes.len() == 4
        && (bytes[..3].eq_ignore_ascii_case(b"com") || bytes[..3].eq_ignore_ascii_case(b"lpt"))
        && matches!(bytes[3], b'1'..=b'9')
}

/// Returns true for a segment made only of ASCII letters, digits, `.`, `_` and `-` that is not hidden,
/// does not end in a dot, and is not a Windows reserved device name.
pub fn is_safe_segment(segment: &str) -> bool {
    !segment.is_empty()
        && segment.len() <= MAX_SEGMENT_BYTES
        && !segment.starts_with('.')
        && !segment.ends_with('.')
        && !is_windows_reserved(segment)
        && segment
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}

/// Returns true for a segment that may name a top-level entry of a skill tree.
pub fn is_allowed_top_entry(segment: &str, is_dir: bool) -> bool {
    if is_dir {
        ALLOWED_TOP_DIRS.contains(&segment)
    } else {
        segment == SKILL_MD || segment == MANIFEST_YAML
    }
}

/// Validates a release-relative file path against the skill tree allowlist.
pub fn validate_rel_path(path: &str) -> Result<(), SkillBundleError> {
    let reject = |reason: &str| {
        Err(SkillBundleError::rejected(
            "path_not_allowed",
            format!("{reason}: {path}"),
        ))
    };
    if path.is_empty() || path.len() > MAX_PATH_BYTES {
        return reject("Path is empty or too long");
    }
    let mut segments = path.split('/');
    let Some(first) = segments.next() else {
        return reject("Path is empty or too long");
    };
    if !is_safe_segment(first) {
        return reject(&format!("Unsafe or hidden path segment '{first}'"));
    }
    let mut has_more = false;
    for seg in segments {
        has_more = true;
        if !is_safe_segment(seg) {
            return reject(&format!("Unsafe or hidden path segment '{seg}'"));
        }
    }
    if !has_more {
        return if is_allowed_top_entry(first, false) {
            Ok(())
        } else {
            reject("Only SKILL.md and manifest.yaml may sit at the skill root")
        };
    }
    if !ALLOWED_TOP_DIRS.contains(&first) {
        return reject("Top-level directory must be references, scripts or assets");
    }
    Ok(())
}

/// Validates a skill name against the Agent Skills naming rule.
pub fn validate_skill_name(name: &str) -> Result<(), SkillBundleError> {
    if is_valid_skill_name(name) && !is_windows_reserved(name) {
        return Ok(());
    }
    Err(SkillBundleError::rejected(
        "invalid_skill_name",
        format!(
            "Skill name '{name}' must be 1-64 lowercase letters, digits or hyphens and not a reserved device name"
        ),
    ))
}

/// Validates a channel name (same character rule as skill names).
pub fn validate_channel_name(channel: &str) -> Result<(), SkillBundleError> {
    if is_valid_skill_name(channel) && !is_windows_reserved(channel) {
        return Ok(());
    }
    Err(SkillBundleError::rejected(
        "invalid_channel_name",
        format!(
            "Channel name '{channel}' must be 1-64 lowercase letters, digits or hyphens and not a reserved device name"
        ),
    ))
}

/// Validates a `MAJOR.MINOR.PATCH` version without leading zeros.
pub fn validate_version(version: &str) -> Result<(), SkillBundleError> {
    let parts: Vec<&str> = version.split('.').collect();
    let well_formed = parts.len() == 3
        && parts.iter().all(|part| {
            !part.is_empty()
                && part.len() <= MAX_VERSION_PART_DIGITS
                && part.bytes().all(|b| b.is_ascii_digit())
                && (part.len() == 1 || !part.starts_with('0'))
        });
    if well_formed {
        return Ok(());
    }
    Err(SkillBundleError::rejected(
        "invalid_version",
        format!("Version '{version}' must be MAJOR.MINOR.PATCH without leading zeros"),
    ))
}

/// Returns true for a revocation reason code: 1-64 characters of `[a-z0-9_-]`.
pub fn is_revocation_reason(reason: &str) -> bool {
    (1..=64).contains(&reason.len())
        && reason
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'_' | b'-'))
}

/// Validates a revocation reason code.
pub fn validate_revocation_reason(reason: &str) -> Result<(), SkillBundleError> {
    if is_revocation_reason(reason) {
        return Ok(());
    }
    Err(SkillBundleError::rejected(
        "invalid_reason",
        format!("Revocation reason '{reason}' must match [a-z0-9_-]{{1,64}}"),
    ))
}
