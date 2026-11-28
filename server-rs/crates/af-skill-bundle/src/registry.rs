use std::sync::OnceLock;

use crate::SkillBundleError;
use crate::lock::{SkillLock, SkillRelease, parse_skill_lock_str, verify_release_bytes};
use crate::skill_md::ParsedDeskSkillMd;

const EMBEDDED_LOCK_JSON: &str = include_str!("../../../../skills/skills.lock.json");
const QA_SUMMARY_1_0_0_SKILL_MD: &[u8] =
    include_bytes!("../../../../skills/desk/qa-summary/1.0.0/SKILL.md");

/// Self-verified embedded release loaded from reviewed repository assets.
#[derive(Debug, Clone)]
pub struct ReviewedRelease {
    pub id: String,
    pub tier: String,
    pub release: SkillRelease,
    pub raw_skill_md: &'static [u8],
    pub parsed: ParsedDeskSkillMd,
}

static REVIEWED_RELEASES: OnceLock<Result<Vec<ReviewedRelease>, String>> = OnceLock::new();

fn embedded_bytes_for(skill_id: &str, version: &str) -> Option<&'static [u8]> {
    match (skill_id, version) {
        ("qa-summary", "1.0.0") => Some(QA_SUMMARY_1_0_0_SKILL_MD),
        _ => None,
    }
}

/// Builds and verifies reviewed releases against custom bytes (used by tamper/revocation tests).
pub fn build_reviewed_registry_with(
    lock: &SkillLock,
    bytes_for: impl Fn(&str, &str) -> Option<&'static [u8]>,
) -> Result<Vec<ReviewedRelease>, SkillBundleError> {
    let mut out = Vec::new();
    for entry in &lock.skills {
        for release in &entry.releases {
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
        build_reviewed_registry_with(&lock, embedded_bytes_for).map_err(|e| e.to_string())
    });
    match cached {
        Ok(list) => Ok(list.as_slice()),
        Err(msg) => Err(SkillBundleError::rejected(
            "registry_verification_failed",
            msg.clone(),
        )),
    }
}

/// Finds a reviewed non-revoked release by `(id, version)`.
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
