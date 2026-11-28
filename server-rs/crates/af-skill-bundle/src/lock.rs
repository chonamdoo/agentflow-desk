use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::SkillBundleError;
use crate::fs_no_follow::read_single_desk_skill_subpath_no_follow;
use crate::skill_md::{is_valid_skill_name, parse_desk_skill_md};
use crate::tree::{compute_desk_tree_v1, sha256_lower_hex};

/// Root lockfile structure matching `skills/skills.lock.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct SkillLock {
    pub schema: u32,
    pub skills: Vec<SkillLockEntry>,
}

/// Skill entry in `skills.lock.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct SkillLockEntry {
    pub id: String,
    pub tier: String,
    pub releases: Vec<SkillRelease>,
}

/// Immutable reviewed release entry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct SkillRelease {
    pub version: String,
    pub source: SkillReleaseSource,
    pub files: Vec<SkillReleaseFile>,
    pub tree: SkillReleaseTree,
    pub body: SkillReleaseBody,
    pub tool_policy: Vec<String>,
    pub license: String,
    pub provenance: SkillReleaseProvenance,
    pub revoked: bool,
}

/// Canonical repository source coordinates for a release.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct SkillReleaseSource {
    pub path: String,
    pub base_commit: String,
}

/// Locked file metadata inside a release.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct SkillReleaseFile {
    pub rel_path: String,
    pub sha256: String,
    pub bytes: u64,
}

/// Tree digest descriptor for a release.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct SkillReleaseTree {
    pub algo: String,
    pub sha256: String,
}

/// Canonical body digest descriptor for a release.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct SkillReleaseBody {
    pub algo: String,
    pub sha256: String,
    pub bytes: u64,
}

/// Release provenance metadata.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct SkillReleaseProvenance {
    pub origin: String,
    pub upstream: Option<String>,
}

pub fn is_lower_hex(value: &str, expected_len: usize) -> bool {
    value.len() == expected_len
        && value
            .bytes()
            .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// Parses and strictly validates lockfile JSON (`deny_unknown_fields`).
pub fn parse_skill_lock_str(raw: &str) -> Result<SkillLock, SkillBundleError> {
    let lock: SkillLock = serde_json::from_str(raw)?;
    validate_lock_structure(&lock)?;
    Ok(lock)
}

/// Loads and parses a `skills.lock.json` file from disk.
pub fn read_skill_lock_file(path: &Path) -> Result<SkillLock, SkillBundleError> {
    let raw = fs::read_to_string(path)?;
    parse_skill_lock_str(&raw)
}

fn is_safe_single_segment(value: &str) -> bool {
    !value.is_empty()
        && value != "."
        && value != ".."
        && !value.contains('/')
        && !value.contains('\\')
        && !value.contains('\0')
        && !value.contains("..")
}

fn validate_lock_structure(lock: &SkillLock) -> Result<(), SkillBundleError> {
    if lock.schema != 1 {
        return Err(SkillBundleError::rejected(
            "invalid_lock_schema",
            format!("Unsupported lock schema {}, expected 1", lock.schema),
        ));
    }
    let mut seen_ids = BTreeSet::new();
    for entry in &lock.skills {
        if !is_valid_skill_name(&entry.id) {
            return Err(SkillBundleError::rejected(
                "invalid_lock_entry",
                format!(
                    "Skill entry id '{}' must match ^[a-z0-9][a-z0-9-]*$ within 64 bytes",
                    entry.id
                ),
            ));
        }
        if !seen_ids.insert(entry.id.as_str()) {
            return Err(SkillBundleError::rejected(
                "duplicate_skill_entry",
                format!("Duplicate skill id '{}' in lockfile", entry.id),
            ));
        }
        if entry.tier != "desk" {
            return Err(SkillBundleError::rejected(
                "invalid_lock_tier",
                format!("Unsupported tier '{}' for {}", entry.tier, entry.id),
            ));
        }
        let mut seen_versions = BTreeSet::new();
        for release in &entry.releases {
            if !is_safe_single_segment(&release.version) {
                return Err(SkillBundleError::rejected(
                    "invalid_release_version",
                    format!(
                        "Release {} has invalid version '{}'",
                        entry.id, release.version
                    ),
                ));
            }
            if !seen_versions.insert(release.version.as_str()) {
                return Err(SkillBundleError::rejected(
                    "duplicate_release_version",
                    format!(
                        "Duplicate release {}@{} in lockfile",
                        entry.id, release.version
                    ),
                ));
            }
            validate_release_metadata(&entry.id, release)?;
        }
    }
    Ok(())
}

pub(crate) fn validate_release_metadata(
    skill_id: &str,
    release: &SkillRelease,
) -> Result<(), SkillBundleError> {
    if !is_valid_skill_name(skill_id) {
        return Err(SkillBundleError::rejected(
            "invalid_skill_name",
            format!("Invalid skill id '{skill_id}'"),
        ));
    }
    if !is_safe_single_segment(&release.version) {
        return Err(SkillBundleError::rejected(
            "invalid_release_version",
            format!("Invalid release version '{}'", release.version),
        ));
    }
    let expected_path = format!("skills/desk/{skill_id}/{}", release.version);
    if release.source.path != expected_path {
        return Err(SkillBundleError::rejected(
            "invalid_source_path",
            format!(
                "Release {skill_id}@{} source.path '{}' must equal '{expected_path}'",
                release.version, release.source.path
            ),
        ));
    }
    if !is_lower_hex(&release.source.base_commit, 40) {
        return Err(SkillBundleError::rejected(
            "invalid_base_commit",
            format!(
                "Release {skill_id}@{} has invalid baseCommit",
                release.version
            ),
        ));
    }
    if release.tree.algo != "desk-tree-v1" || !is_lower_hex(&release.tree.sha256, 64) {
        return Err(SkillBundleError::rejected(
            "invalid_tree_descriptor",
            format!(
                "Release {skill_id}@{} must use desk-tree-v1 with 64-hex sha256",
                release.version
            ),
        ));
    }
    if release.body.algo != "desk-body-v1" || !is_lower_hex(&release.body.sha256, 64) {
        return Err(SkillBundleError::rejected(
            "invalid_body_descriptor",
            format!(
                "Release {skill_id}@{} must use desk-body-v1 with 64-hex sha256",
                release.version
            ),
        ));
    }
    if release.files.len() != 1 || release.files[0].rel_path != "SKILL.md" {
        return Err(SkillBundleError::rejected(
            "invalid_release_files",
            format!(
                "Release {skill_id}@{} must declare strictly SKILL.md",
                release.version
            ),
        ));
    }
    if !is_lower_hex(&release.files[0].sha256, 64) {
        return Err(SkillBundleError::rejected(
            "invalid_file_sha256",
            format!(
                "Release {skill_id}@{} SKILL.md sha256 must be 64 lowercase hex chars",
                release.version
            ),
        ));
    }
    Ok(())
}

/// Verifies raw `SKILL.md` bytes against a locked `SkillRelease` metadata record.
pub fn verify_release_bytes(
    skill_id: &str,
    release: &SkillRelease,
    raw_bytes: &[u8],
) -> Result<crate::skill_md::ParsedDeskSkillMd, SkillBundleError> {
    validate_release_metadata(skill_id, release)?;
    let locked_file = &release.files[0];
    let actual_bytes = raw_bytes.len() as u64;
    let actual_sha = sha256_lower_hex(raw_bytes);
    if actual_bytes != locked_file.bytes || actual_sha != locked_file.sha256 {
        return Err(SkillBundleError::rejected(
            "file_digest_mismatch",
            format!(
                "Release {skill_id}@{} SKILL.md mismatch: locked ({}, {}), got ({}, {})",
                release.version, locked_file.bytes, locked_file.sha256, actual_bytes, actual_sha
            ),
        ));
    }
    let tree_sha = compute_desk_tree_v1(&[("SKILL.md".to_string(), actual_bytes, actual_sha)]);
    if tree_sha != release.tree.sha256 {
        return Err(SkillBundleError::rejected(
            "tree_digest_mismatch",
            format!(
                "Release {skill_id}@{} tree mismatch: locked {}, got {}",
                release.version, release.tree.sha256, tree_sha
            ),
        ));
    }
    let parsed = parse_desk_skill_md(raw_bytes)?;
    if parsed.name != skill_id {
        return Err(SkillBundleError::rejected(
            "skill_name_mismatch",
            format!(
                "Frontmatter name '{}' does not match skill id '{skill_id}'",
                parsed.name
            ),
        ));
    }
    if parsed.version != release.version {
        return Err(SkillBundleError::rejected(
            "skill_version_mismatch",
            format!(
                "Frontmatter version '{}' does not match lock version '{}'",
                parsed.version, release.version
            ),
        ));
    }
    if parsed.license != release.license {
        return Err(SkillBundleError::rejected(
            "skill_license_mismatch",
            format!(
                "Frontmatter license '{}' does not match lock license '{}'",
                parsed.license, release.license
            ),
        ));
    }
    if parsed.body_sha256 != release.body.sha256 || parsed.body_bytes as u64 != release.body.bytes {
        return Err(SkillBundleError::rejected(
            "body_digest_mismatch",
            format!(
                "Release {skill_id}@{} body mismatch: locked ({}, {}), got ({}, {})",
                release.version,
                release.body.bytes,
                release.body.sha256,
                parsed.body_bytes,
                parsed.body_sha256
            ),
        ));
    }
    Ok(parsed)
}

/// Checks immutability of previously reviewed releases when `--base-lock` is provided.
pub fn verify_base_lock_immutability(
    current: &SkillLock,
    base: &SkillLock,
) -> Result<(), SkillBundleError> {
    let mut current_map: BTreeMap<(&str, &str), &SkillRelease> = BTreeMap::new();
    for entry in &current.skills {
        for rel in &entry.releases {
            current_map.insert((entry.id.as_str(), rel.version.as_str()), rel);
        }
    }
    for entry in &base.skills {
        for base_rel in &entry.releases {
            let key = (entry.id.as_str(), base_rel.version.as_str());
            let Some(cur_rel) = current_map.get(&key) else {
                return Err(SkillBundleError::rejected(
                    "release_rewritten",
                    format!(
                        "Previously reviewed release {}@{} was removed",
                        entry.id, base_rel.version
                    ),
                ));
            };
            if cur_rel.source.path != base_rel.source.path
                || cur_rel.files != base_rel.files
                || cur_rel.tree != base_rel.tree
                || cur_rel.body != base_rel.body
                || cur_rel.tool_policy != base_rel.tool_policy
            {
                return Err(SkillBundleError::rejected(
                    "release_rewritten",
                    format!(
                        "Previously reviewed release {}@{} cannot be modified after review",
                        entry.id, base_rel.version
                    ),
                ));
            }
        }
    }
    Ok(())
}

/// Verifies every release in `lock` against the repository filesystem without following symlinks.
pub fn verify_lock_against_repo(
    repo_root: &Path,
    lock: &SkillLock,
    base_lock: Option<&SkillLock>,
) -> Result<(), SkillBundleError> {
    validate_lock_structure(lock)?;
    if let Some(base) = base_lock {
        validate_lock_structure(base)?;
        verify_base_lock_immutability(lock, base)?;
    }
    for entry in &lock.skills {
        for release in &entry.releases {
            let raw_bytes =
                read_single_desk_skill_subpath_no_follow(repo_root, &release.source.path)?;
            let _ = verify_release_bytes(&entry.id, release, &raw_bytes)?;
        }
    }
    Ok(())
}
