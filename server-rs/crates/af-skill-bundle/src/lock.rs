use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::SkillBundleError;
use crate::fs_no_follow::{assert_desk_skill_dir_absent_no_follow, read_desk_skill_tree_no_follow};
use crate::skill_md::{is_valid_skill_name, parse_desk_skill_md};
use crate::store::gate::{GateFile, enforce_publish_gate};
use crate::store::paths::validate_rel_path;
use crate::store::{MAX_FILES, MAX_TEXT_FILE_BYTES, MAX_TEXT_TOTAL_BYTES, SKILL_MD};
use crate::tree::{compute_desk_tree_v1_borrowed, sha256_lower_hex};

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
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub purged: bool,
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

pub const CORE_OWNED_SKILLS: &[&str] = &[
    "agent-flow",
    "code-generation-discipline",
    "comment-authoring-discipline",
    "ideation-partner",
    "tdd",
];

pub(crate) fn allows_purge_without_active_successor(entry: &SkillLockEntry) -> bool {
    CORE_OWNED_SKILLS.contains(&entry.id.as_str())
        && !entry.releases.is_empty()
        && entry.releases.iter().all(|r| r.revoked)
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
        let has_active_release = entry.releases.iter().any(|r| !r.revoked && !r.purged);
        if let Some(purged_rel) = entry.releases.iter().find(|r| r.purged)
            && !has_active_release
            && !allows_purge_without_active_successor(entry)
        {
            return Err(SkillBundleError::rejected(
                "purged_without_active_successor",
                format!(
                    "Purged release {}@{} requires an active non-revoked successor of the same skill",
                    entry.id, purged_rel.version
                ),
            ));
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
    let path_matches = release
        .source
        .path
        .strip_prefix("skills/desk/")
        .and_then(|rest| rest.strip_prefix(skill_id))
        .and_then(|rest| rest.strip_prefix('/'))
        == Some(release.version.as_str());
    if !path_matches {
        let expected_path = format!("skills/desk/{skill_id}/{}", release.version);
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
    if release.files.is_empty() || release.files.len() > MAX_FILES {
        return Err(SkillBundleError::rejected(
            "invalid_release_files",
            format!(
                "Release {skill_id}@{} must declare 1..={MAX_FILES} files",
                release.version
            ),
        ));
    }
    let mut seen_paths = (release.files.len() > 16).then(BTreeSet::new);
    let mut has_skill_md = false;
    for (idx, file) in release.files.iter().enumerate() {
        validate_rel_path(&file.rel_path)?;
        let is_dup = match seen_paths.as_mut() {
            Some(set) => !set.insert(file.rel_path.as_str()),
            None => release.files[..idx]
                .iter()
                .any(|prev| prev.rel_path == file.rel_path),
        };
        if is_dup {
            return Err(SkillBundleError::rejected(
                "invalid_release_files",
                format!(
                    "Release {skill_id}@{} declares duplicate file '{}'",
                    release.version, file.rel_path
                ),
            ));
        }
        if file.rel_path == SKILL_MD {
            has_skill_md = true;
        }
        if !is_lower_hex(&file.sha256, 64) {
            return Err(SkillBundleError::rejected(
                "invalid_file_sha256",
                format!(
                    "Release {skill_id}@{} '{}' sha256 must be 64 lowercase hex chars",
                    release.version, file.rel_path
                ),
            ));
        }
    }
    if !has_skill_md {
        return Err(SkillBundleError::rejected(
            "invalid_release_files",
            format!(
                "Release {skill_id}@{} must declare SKILL.md",
                release.version
            ),
        ));
    }
    if release.purged && !release.revoked {
        return Err(SkillBundleError::rejected(
            "purged_requires_revoked",
            format!(
                "Purged release {skill_id}@{} must also be revoked",
                release.version
            ),
        ));
    }
    Ok(())
}

/// Verifies all raw files of a release against its locked `SkillRelease` metadata and publication gate.
pub fn verify_release_files(
    skill_id: &str,
    release: &SkillRelease,
    files: &[(&str, &[u8])],
) -> Result<crate::skill_md::ParsedDeskSkillMd, SkillBundleError> {
    verify_release_files_inner(skill_id, release, files, true)
}

fn verify_release_files_inner(
    skill_id: &str,
    release: &SkillRelease,
    files: &[(&str, &[u8])],
    validate_meta: bool,
) -> Result<crate::skill_md::ParsedDeskSkillMd, SkillBundleError> {
    if validate_meta {
        validate_release_metadata(skill_id, release)?;
    }

    let mut provided: BTreeMap<&str, &[u8]> = BTreeMap::new();
    for &(rel_path, bytes) in files {
        if provided.insert(rel_path, bytes).is_some() {
            return Err(SkillBundleError::rejected(
                "unexpected_skill_files",
                format!(
                    "Release {skill_id}@{} received duplicate file '{rel_path}'",
                    release.version
                ),
            ));
        }
    }

    if release.files.len() <= 16 {
        for &rel_path in provided.keys() {
            if !release.files.iter().any(|f| f.rel_path == rel_path) {
                return Err(SkillBundleError::rejected(
                    "unexpected_skill_files",
                    format!(
                        "Unexpected file '{rel_path}' in desk skill release {skill_id}@{}",
                        release.version
                    ),
                ));
            }
        }
    } else {
        let declared: BTreeSet<&str> = release.files.iter().map(|f| f.rel_path.as_str()).collect();
        for &rel_path in provided.keys() {
            if !declared.contains(rel_path) {
                return Err(SkillBundleError::rejected(
                    "unexpected_skill_files",
                    format!(
                        "Unexpected file '{rel_path}' in desk skill release {skill_id}@{}",
                        release.version
                    ),
                ));
            }
        }
    }

    let mut tree_entries: Vec<(&str, u64, String)> = Vec::with_capacity(release.files.len());
    let mut gate_files = Vec::with_capacity(release.files.len());
    let mut text_total = 0u64;

    for locked_file in &release.files {
        let Some(&raw_bytes) = provided.get(locked_file.rel_path.as_str()) else {
            return Err(SkillBundleError::rejected(
                "missing_skill_file",
                format!(
                    "Release {skill_id}@{} missing locked file '{}'",
                    release.version, locked_file.rel_path
                ),
            ));
        };
        let actual_bytes = raw_bytes.len() as u64;
        if actual_bytes > MAX_TEXT_FILE_BYTES {
            return Err(SkillBundleError::rejected(
                "text_file_too_large",
                format!(
                    "Release {skill_id}@{} file '{}' is {actual_bytes} bytes; the limit is {MAX_TEXT_FILE_BYTES}",
                    release.version, locked_file.rel_path
                ),
            ));
        }
        text_total = text_total.saturating_add(actual_bytes);
        let actual_sha = sha256_lower_hex(raw_bytes);
        if actual_bytes != locked_file.bytes || actual_sha != locked_file.sha256 {
            return Err(SkillBundleError::rejected(
                "file_digest_mismatch",
                format!(
                    "Release {skill_id}@{} '{}' mismatch: locked ({}, {}), got ({}, {})",
                    release.version,
                    locked_file.rel_path,
                    locked_file.bytes,
                    locked_file.sha256,
                    actual_bytes,
                    actual_sha
                ),
            ));
        }
        tree_entries.push((locked_file.rel_path.as_str(), actual_bytes, actual_sha));
        gate_files.push(GateFile {
            path: locked_file.rel_path.as_str(),
            bytes: raw_bytes,
        });
    }

    if text_total > MAX_TEXT_TOTAL_BYTES {
        return Err(SkillBundleError::rejected(
            "skill_text_too_large",
            format!(
                "Release {skill_id}@{} text files total {text_total} bytes; the limit is {MAX_TEXT_TOTAL_BYTES}",
                release.version
            ),
        ));
    }

    let borrowed_tree: Vec<(&str, u64, &str)> = tree_entries
        .iter()
        .map(|(path, bytes, sha)| (*path, *bytes, sha.as_str()))
        .collect();
    let tree_sha = compute_desk_tree_v1_borrowed(&borrowed_tree);
    if tree_sha != release.tree.sha256 {
        return Err(SkillBundleError::rejected(
            "tree_digest_mismatch",
            format!(
                "Release {skill_id}@{} tree mismatch: locked {}, got {}",
                release.version, release.tree.sha256, tree_sha
            ),
        ));
    }

    enforce_publish_gate(skill_id, &gate_files)?;

    let skill_md_bytes = provided.get(SKILL_MD).copied().ok_or_else(|| {
        SkillBundleError::rejected(
            "missing_skill_file",
            format!("Release {skill_id}@{} missing SKILL.md", release.version),
        )
    })?;
    let parsed = parse_desk_skill_md(skill_md_bytes)?;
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

/// Verifies raw `SKILL.md` bytes against a single-file locked `SkillRelease` metadata record.
pub fn verify_release_bytes(
    skill_id: &str,
    release: &SkillRelease,
    raw_bytes: &[u8],
) -> Result<crate::skill_md::ParsedDeskSkillMd, SkillBundleError> {
    verify_release_files(skill_id, release, &[(SKILL_MD, raw_bytes)])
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
            if cur_rel.source != base_rel.source
                || cur_rel.files != base_rel.files
                || cur_rel.tree != base_rel.tree
                || cur_rel.body != base_rel.body
                || cur_rel.tool_policy != base_rel.tool_policy
                || cur_rel.license != base_rel.license
                || cur_rel.provenance != base_rel.provenance
            {
                return Err(SkillBundleError::rejected(
                    "release_rewritten",
                    format!(
                        "Previously reviewed release {}@{} cannot be modified after review",
                        entry.id, base_rel.version
                    ),
                ));
            }
            if base_rel.revoked && !cur_rel.revoked {
                return Err(SkillBundleError::rejected(
                    "release_unrevoked",
                    format!(
                        "Revoked release {}@{} cannot be unrevoked",
                        entry.id, base_rel.version
                    ),
                ));
            }
            if base_rel.purged && !cur_rel.purged {
                return Err(SkillBundleError::rejected(
                    "release_unpurged",
                    format!(
                        "Purged release {}@{} cannot be unpurged",
                        entry.id, base_rel.version
                    ),
                ));
            }
        }
    }
    let base_keys: BTreeSet<(&str, &str)> = base
        .skills
        .iter()
        .flat_map(|entry| {
            entry
                .releases
                .iter()
                .map(move |rel| (entry.id.as_str(), rel.version.as_str()))
        })
        .collect();
    for ((id, version), rel) in &current_map {
        if !base_keys.contains(&(*id, *version)) {
            if CORE_OWNED_SKILLS.contains(id) {
                return Err(SkillBundleError::rejected(
                    "core_skill_readded_to_desk",
                    format!(
                        "Skill {id}@{version} cannot be re-added as a new skills/desk release"
                    ),
                ));
            }
            if rel.purged {
                return Err(SkillBundleError::rejected(
                    "release_born_purged",
                    format!("New release {id}@{version} cannot be added already purged"),
                ));
            }
            if rel.revoked {
                return Err(SkillBundleError::rejected(
                    "release_born_revoked",
                    format!("New release {id}@{version} cannot be added already revoked"),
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
            if release.purged {
                assert_desk_skill_dir_absent_no_follow(repo_root, &release.source.path)?;
                continue;
            }
            let tree_files = read_desk_skill_tree_no_follow(repo_root, &release.source.path)?;
            let borrowed: Vec<(&str, &[u8])> = tree_files
                .iter()
                .map(|(path, bytes)| (path.as_str(), bytes.as_slice()))
                .collect();
            let _ = verify_release_files_inner(&entry.id, release, &borrowed, false)?;
        }
    }
    Ok(())
}
