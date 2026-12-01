use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::SkillBundleError;
use crate::fs_no_follow::{MAX_DESK_SKILL_MD_BYTES, read_regular_file_no_follow};
use crate::lock::verify_release_files;
use crate::registry::{ReviewedRelease, find_reviewed_release};
use crate::store::paths::validate_rel_path;
use crate::store::{MAX_TEXT_FILE_BYTES, SKILL_MD};
use crate::tree::sha256_lower_hex;

/// Target CLI surface for local skill materialization.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ClientTarget {
    Claude,
    Codex,
    Agy,
}

impl ClientTarget {
    pub fn parse(raw: &str) -> Result<Self, SkillBundleError> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "claude" => Ok(Self::Claude),
            "codex" => Ok(Self::Codex),
            "agy" => Ok(Self::Agy),
            other => Err(SkillBundleError::rejected(
                "invalid_client",
                format!("Unsupported client '{other}'"),
            )),
        }
    }

    pub fn active_dir_rel(self, skill_id: &str) -> PathBuf {
        match self {
            Self::Claude => Path::new(".claude").join("skills").join(skill_id),
            Self::Codex | Self::Agy => Path::new(".agents").join("skills").join(skill_id),
        }
    }

    pub fn active_rel_str(self, skill_id: &str) -> String {
        match self {
            Self::Claude => format!(".claude/skills/{skill_id}/SKILL.md"),
            Self::Codex | Self::Agy => format!(".agents/skills/{skill_id}/SKILL.md"),
        }
    }
}

/// Evidence report produced by `verify --materialized`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MaterializeVerifyReport {
    pub client: ClientTarget,
    pub client_version: String,
    pub cwd: String,
    pub release: String,
    pub active_path: String,
    pub selected_sha256: String,
    pub shadowed_by: Vec<String>,
}

fn require_non_revoked_release(
    id: &str,
    version: &str,
) -> Result<&'static ReviewedRelease, SkillBundleError> {
    let Some(rel) = find_reviewed_release(id, version)? else {
        return Err(SkillBundleError::rejected(
            "release_not_found",
            format!("Reviewed release {id}@{version} not found"),
        ));
    };
    if rel.release.revoked {
        return Err(SkillBundleError::rejected(
            "release_revoked",
            format!("Release {id}@{version} has been revoked"),
        ));
    }
    Ok(rel)
}

/// Materializes a reviewed `desk` release into `<cwd>/<active-client-dir>/<id>/` and returns the `SKILL.md` path.
pub fn materialize_release(
    client: ClientTarget,
    cwd: &Path,
    id: &str,
    version: &str,
) -> Result<PathBuf, SkillBundleError> {
    let rel = require_non_revoked_release(id, version)?;
    let _ = verify_release_files(&rel.id, &rel.release, &rel.files)?;
    let skill_dir = cwd.join(client.active_dir_rel(id));
    fs::create_dir_all(&skill_dir)?;
    for &(rel_path, bytes) in &rel.files {
        validate_rel_path(rel_path)?;
        let target = skill_dir.join(rel_path);
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(&target, bytes)?;
    }
    Ok(skill_dir.join(SKILL_MD))
}

fn collect_shadow_paths(
    client: ClientTarget,
    cwd: &Path,
    home_dir: Option<&Path>,
    skill_id: &str,
    active_path: &Path,
) -> Vec<String> {
    let mut shadows = Vec::new();
    let canonical_active = fs::canonicalize(active_path).ok();

    let project_subdirs: &[&str] = match client {
        ClientTarget::Claude => &[".claude/skills"],
        ClientTarget::Codex => &[".agents/skills"],
        ClientTarget::Agy => &[".agents/skills", ".agent/skills"],
    };
    let mut ancestor_opt = Some(cwd);
    while let Some(dir) = ancestor_opt {
        for sub in project_subdirs {
            let candidate = dir.join(sub).join(skill_id).join("SKILL.md");
            if candidate.exists() {
                let is_active = canonical_active
                    .as_ref()
                    .is_some_and(|act| fs::canonicalize(&candidate).ok().as_ref() == Some(act));
                if !is_active {
                    shadows.push(candidate.to_string_lossy().into_owned());
                }
            }
        }
        ancestor_opt = dir.parent();
    }

    if let Some(home) = home_dir {
        let user_subdirs: &[&str] = match client {
            ClientTarget::Claude => &[".claude/skills"],
            ClientTarget::Codex => &[".codex/skills", ".agents/skills"],
            ClientTarget::Agy => &[".agents/skills", ".agent/skills"],
        };
        for sub in user_subdirs {
            let candidate = home.join(sub).join(skill_id).join("SKILL.md");
            if candidate.exists() {
                let is_active = canonical_active
                    .as_ref()
                    .is_some_and(|act| fs::canonicalize(&candidate).ok().as_ref() == Some(act));
                if !is_active {
                    shadows.push(candidate.to_string_lossy().into_owned());
                }
            }
        }
    }

    shadows.sort();
    shadows.dedup();
    shadows
}

/// Verifies materialized bytes on disk against the reviewed release and detects shadowing skills.
pub fn verify_materialized(
    client: ClientTarget,
    client_version: &str,
    cwd: &Path,
    home_dir: Option<&Path>,
    id: &str,
    version: &str,
) -> Result<MaterializeVerifyReport, SkillBundleError> {
    let rel = require_non_revoked_release(id, version)?;
    let base_rel = client
        .active_dir_rel(id)
        .to_string_lossy()
        .replace('\\', "/");
    let mut loaded: Vec<(String, Vec<u8>)> = Vec::with_capacity(rel.release.files.len());
    for file in &rel.release.files {
        validate_rel_path(&file.rel_path)?;
        let rel_str = format!("{base_rel}/{}", file.rel_path);
        let max_bytes = if file.rel_path == SKILL_MD {
            MAX_DESK_SKILL_MD_BYTES
        } else {
            MAX_TEXT_FILE_BYTES
        };
        let bytes = read_regular_file_no_follow(cwd, &rel_str, max_bytes)?;
        loaded.push((file.rel_path.clone(), bytes));
    }
    let borrowed: Vec<(&str, &[u8])> = loaded
        .iter()
        .map(|(path, bytes)| (path.as_str(), bytes.as_slice()))
        .collect();
    let _ = verify_release_files(&rel.id, &rel.release, &borrowed)?;
    let raw_skill_md = loaded
        .iter()
        .find(|(path, _)| path == SKILL_MD)
        .map(|(_, bytes)| bytes.as_slice())
        .ok_or_else(|| {
            SkillBundleError::rejected("missing_skill_file", "Materialized SKILL.md missing")
        })?;
    let selected_sha256 = sha256_lower_hex(raw_skill_md);
    let active_path = cwd.join(client.active_rel_str(id));
    let shadowed_by = collect_shadow_paths(client, cwd, home_dir, id, &active_path);
    if !shadowed_by.is_empty() {
        return Err(SkillBundleError::rejected(
            "skill_shadowed",
            format!(
                "Materialized skill {}@{} at {} is shadowed by: {}",
                id,
                version,
                active_path.display(),
                shadowed_by.join(", ")
            ),
        ));
    }

    Ok(MaterializeVerifyReport {
        client,
        client_version: client_version.to_string(),
        cwd: cwd.to_string_lossy().into_owned(),
        release: format!("{id}@{version}"),
        active_path: active_path.to_string_lossy().into_owned(),
        selected_sha256,
        shadowed_by,
    })
}
