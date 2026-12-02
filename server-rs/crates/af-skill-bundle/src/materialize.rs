use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::SkillBundleError;
use crate::fs_no_follow::{
    ensure_dir_chain_no_follow, read_desk_skill_dir_tree_no_follow, walk_existing_dir_no_follow,
    write_skill_file_no_follow,
};
use crate::lock::verify_release_files;
use crate::registry::{ReviewedRelease, find_reviewed_release};
use crate::store::SKILL_MD;
use crate::store::paths::validate_rel_path;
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

    pub fn active_dir_rel_str(self, skill_id: &str) -> String {
        match self {
            Self::Claude => format!(".claude/skills/{skill_id}"),
            Self::Codex | Self::Agy => format!(".agents/skills/{skill_id}"),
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

fn remove_tree_no_follow(path: &Path) -> Result<(), SkillBundleError> {
    let meta = fs::symlink_metadata(path)?;
    if meta.file_type().is_symlink() {
        return Err(SkillBundleError::rejected(
            "symlink_rejected",
            format!("Symlink rejected during cleanup: {}", path.display()),
        ));
    }
    if meta.file_type().is_dir() {
        for entry_res in fs::read_dir(path)? {
            let entry = entry_res?;
            remove_tree_no_follow(&entry.path())?;
        }
        fs::remove_dir(path)?;
    } else {
        fs::remove_file(path)?;
    }
    Ok(())
}

fn prune_stale_entries_no_follow(
    dir: &Path,
    prefix: &str,
    declared_files: &BTreeSet<&str>,
    declared_dirs: &BTreeSet<String>,
) -> Result<(), SkillBundleError> {
    for entry_res in fs::read_dir(dir)? {
        let entry = entry_res?;
        let child = entry.path();
        let meta = fs::symlink_metadata(&child)?;
        if meta.file_type().is_symlink() {
            return Err(SkillBundleError::rejected(
                "symlink_rejected",
                format!("Symlink rejected in skill directory: {}", child.display()),
            ));
        }
        let Some(name) = entry.file_name().to_str().map(ToString::to_string) else {
            remove_tree_no_follow(&child)?;
            continue;
        };
        let rel = if prefix.is_empty() {
            name
        } else {
            format!("{prefix}/{name}")
        };
        if meta.file_type().is_dir() {
            if declared_dirs.contains(&rel) {
                prune_stale_entries_no_follow(&child, &rel, declared_files, declared_dirs)?;
            } else {
                remove_tree_no_follow(&child)?;
            }
        } else if !declared_files.contains(rel.as_str()) {
            fs::remove_file(&child)?;
        }
    }
    Ok(())
}

/// Materializes a reviewed `desk` release into `<cwd>/<active-client-dir>/<id>/` without following symlinks and prunes stale files.
pub fn materialize_release(
    client: ClientTarget,
    cwd: &Path,
    id: &str,
    version: &str,
) -> Result<PathBuf, SkillBundleError> {
    let rel = require_non_revoked_release(id, version)?;
    let _ = verify_release_files(&rel.id, &rel.release, &rel.files)?;
    let skill_dir = ensure_dir_chain_no_follow(cwd, &client.active_dir_rel_str(id))?;

    let mut declared_files = BTreeSet::new();
    let mut declared_dirs = BTreeSet::new();
    for &(rel_path, _) in &rel.files {
        validate_rel_path(rel_path)?;
        declared_files.insert(rel_path);
        let mut prefix = String::new();
        let parts: Vec<&str> = rel_path.split('/').collect();
        for part in &parts[..parts.len().saturating_sub(1)] {
            if !prefix.is_empty() {
                prefix.push('/');
            }
            prefix.push_str(part);
            declared_dirs.insert(prefix.clone());
        }
    }

    prune_stale_entries_no_follow(&skill_dir, "", &declared_files, &declared_dirs)?;
    for &(rel_path, bytes) in &rel.files {
        let _ = write_skill_file_no_follow(&skill_dir, rel_path, bytes)?;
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

/// Verifies materialized bytes on disk against the reviewed release, rejecting symlinks, extra files, and shadowing skills.
pub fn verify_materialized(
    client: ClientTarget,
    client_version: &str,
    cwd: &Path,
    home_dir: Option<&Path>,
    id: &str,
    version: &str,
) -> Result<MaterializeVerifyReport, SkillBundleError> {
    let rel = require_non_revoked_release(id, version)?;
    let skill_dir = walk_existing_dir_no_follow(cwd, &client.active_dir_rel_str(id), false)?;
    let loaded = read_desk_skill_dir_tree_no_follow(&skill_dir)?;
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
