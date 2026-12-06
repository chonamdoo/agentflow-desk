use std::collections::BTreeMap;
use std::sync::OnceLock;

use serde_json::Map;

use crate::SkillBundleError;
use crate::lock::{
    SkillLock, SkillLockEntry, SkillRelease, parse_skill_lock_str, validate_release_metadata,
    verify_release_bytes, verify_release_files,
};
use crate::skill_md::ParsedDeskSkillMd;
use crate::store::SKILL_MD;

const EMBEDDED_LOCK_JSON: &str = include_str!("../../../../skills/skills.lock.json");

include!(concat!(env!("OUT_DIR"), "/embedded_releases_gen.rs"));

/// Self-verified embedded release loaded from reviewed repository assets.
#[derive(Debug, Clone)]
pub struct ReviewedRelease {
    pub id: String,
    pub tier: String,
    pub release: SkillRelease,
    pub raw_skill_md: &'static [u8],
    pub files: Vec<(&'static str, &'static [u8])>,
    pub parsed: ParsedDeskSkillMd,
}

static REVIEWED_RELEASES: OnceLock<Result<Vec<ReviewedRelease>, String>> = OnceLock::new();

fn purged_tombstone_parsed(skill_id: &str, release: &SkillRelease) -> ParsedDeskSkillMd {
    ParsedDeskSkillMd {
        name: skill_id.to_string(),
        description: String::new(),
        license: release.license.clone(),
        version: release.version.clone(),
        metadata: BTreeMap::new(),
        raw_frontmatter: Map::new(),
        instructions_md: String::new(),
        body_sha256: release.body.sha256.clone(),
        body_bytes: usize::try_from(release.body.bytes).unwrap_or(0),
    }
}

fn validate_purged_entry_successor(entry: &SkillLockEntry) -> Result<(), SkillBundleError> {
    let has_active_release = entry.releases.iter().any(|r| !r.revoked && !r.purged);
    if let Some(purged_rel) = entry.releases.iter().find(|r| r.purged)
        && !has_active_release
    {
        validate_release_metadata(&entry.id, purged_rel)?;
        return Err(SkillBundleError::rejected(
            "purged_without_active_successor",
            format!(
                "Purged release {}@{} requires an active non-revoked successor of the same skill",
                entry.id, purged_rel.version
            ),
        ));
    }
    Ok(())
}

/// Builds and verifies reviewed single-file releases against custom bytes (used by tamper/revocation tests).
pub fn build_reviewed_registry_with(
    lock: &SkillLock,
    bytes_for: impl Fn(&str, &str) -> Option<&'static [u8]>,
) -> Result<Vec<ReviewedRelease>, SkillBundleError> {
    let mut out = Vec::new();
    for entry in &lock.skills {
        validate_purged_entry_successor(entry)?;
        for release in &entry.releases {
            if release.purged {
                validate_release_metadata(&entry.id, release)?;
                if bytes_for(&entry.id, &release.version).is_some() {
                    return Err(SkillBundleError::rejected(
                        "purged_release_embedded",
                        format!(
                            "Purged release {}@{} must embed 0 bytes",
                            entry.id, release.version
                        ),
                    ));
                }
                out.push(ReviewedRelease {
                    id: entry.id.clone(),
                    tier: entry.tier.clone(),
                    release: release.clone(),
                    raw_skill_md: b"",
                    files: Vec::new(),
                    parsed: purged_tombstone_parsed(&entry.id, release),
                });
                continue;
            }
            let raw = bytes_for(&entry.id, &release.version).ok_or_else(|| {
                SkillBundleError::rejected(
                    "missing_embedded_release",
                    format!(
                        "Embedded bytes missing for locked release {}@{}",
                        entry.id, release.version
                    ),
                )
            })?;
            let parsed = verify_release_bytes(&entry.id, release, raw)?;
            out.push(ReviewedRelease {
                id: entry.id.clone(),
                tier: entry.tier.clone(),
                release: release.clone(),
                raw_skill_md: raw,
                files: vec![(SKILL_MD, raw)],
                parsed,
            });
        }
    }
    Ok(out)
}

/// Builds and verifies reviewed multi-file releases against custom embedded file slices.
pub fn build_reviewed_registry_with_files(
    lock: &SkillLock,
    files_for: impl Fn(&str, &str) -> Option<&'static [(&'static str, &'static [u8])]>,
) -> Result<Vec<ReviewedRelease>, SkillBundleError> {
    let mut out = Vec::new();
    for entry in &lock.skills {
        validate_purged_entry_successor(entry)?;
        for release in &entry.releases {
            if release.purged {
                validate_release_metadata(&entry.id, release)?;
                if files_for(&entry.id, &release.version).is_some() {
                    return Err(SkillBundleError::rejected(
                        "purged_release_embedded",
                        format!(
                            "Purged release {}@{} must embed 0 bytes",
                            entry.id, release.version
                        ),
                    ));
                }
                out.push(ReviewedRelease {
                    id: entry.id.clone(),
                    tier: entry.tier.clone(),
                    release: release.clone(),
                    raw_skill_md: b"",
                    files: Vec::new(),
                    parsed: purged_tombstone_parsed(&entry.id, release),
                });
                continue;
            }
            let files = files_for(&entry.id, &release.version).ok_or_else(|| {
                SkillBundleError::rejected(
                    "missing_embedded_release",
                    format!(
                        "Embedded files missing for locked release {}@{}",
                        entry.id, release.version
                    ),
                )
            })?;
            let parsed = verify_release_files(&entry.id, release, files)?;
            let raw_skill_md = files
                .iter()
                .find(|(path, _)| *path == SKILL_MD)
                .map(|(_, bytes)| *bytes)
                .ok_or_else(|| {
                    SkillBundleError::rejected(
                        "missing_skill_file",
                        format!(
                            "Embedded SKILL.md missing for {}@{}",
                            entry.id, release.version
                        ),
                    )
                })?;
            out.push(ReviewedRelease {
                id: entry.id.clone(),
                tier: entry.tier.clone(),
                release: release.clone(),
                raw_skill_md,
                files: files.to_vec(),
                parsed,
            });
        }
    }
    Ok(out)
}

/// Returns the startup self-verified reviewed release registry.
pub fn reviewed_releases() -> Result<&'static [ReviewedRelease], SkillBundleError> {
    let cached = REVIEWED_RELEASES.get_or_init(|| {
        let lock = parse_skill_lock_str(EMBEDDED_LOCK_JSON).map_err(|e| e.to_string())?;
        build_reviewed_registry_with_files(&lock, embedded_files_for).map_err(|e| e.to_string())
    });
    match cached {
        Ok(list) => Ok(list.as_slice()),
        Err(msg) => Err(SkillBundleError::rejected(
            "registry_verification_failed",
            msg.clone(),
        )),
    }
}

/// Finds a reviewed release by `(id, version)`, revoked releases included.
pub fn find_reviewed_release(
    id: &str,
    version: &str,
) -> Result<Option<&'static ReviewedRelease>, SkillBundleError> {
    let releases = reviewed_releases()?;
    Ok(releases
        .iter()
        .find(|r| r.id == id && r.release.version == version))
}

/// Finds a reviewed release by its `desk-tree-v1` SHA-256 digest.
pub fn find_reviewed_release_by_tree(
    tree_sha256: &str,
) -> Result<Option<&'static ReviewedRelease>, SkillBundleError> {
    let releases = reviewed_releases()?;
    Ok(releases
        .iter()
        .find(|r| r.release.tree.sha256 == tree_sha256))
}

pub fn embedded_bytes_for_release(skill_id: &str, version: &str) -> usize {
    embedded_files_for(skill_id, version)
        .map(|files| files.iter().map(|(_, bytes)| bytes.len()).sum())
        .unwrap_or(0)
}
