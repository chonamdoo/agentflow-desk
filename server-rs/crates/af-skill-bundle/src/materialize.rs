use std::collections::{BTreeSet, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use serde::{Deserialize, Deserializer, Serialize, Serializer};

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

const EMBEDDED_CLIENT_TARGETS: &str = include_str!("../client-targets.json");
const MAX_CLIENT_ID_LEN: usize = 64;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum McpConfigFormat {
    JsonMcpServersStdio,
    JsonMcpServers,
    TomlMcpServers,
}

impl McpConfigFormat {
    pub fn parse(raw: &str) -> Result<Self, SkillBundleError> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "json_mcp_servers_stdio" | "json-stdio" => Ok(Self::JsonMcpServersStdio),
            "json_mcp_servers" | "json" => Ok(Self::JsonMcpServers),
            "toml_mcp_servers" | "toml" => Ok(Self::TomlMcpServers),
            other => Err(SkillBundleError::rejected(
                "invalid_config_format",
                format!("Unsupported config format '{other}': expected json-stdio, json, or toml"),
            )),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ClientTargetSpec {
    pub id: String,
    #[serde(default)]
    pub aliases: Vec<String>,
    pub project_dir: String,
    #[serde(default)]
    pub project_shadow_dirs: Vec<String>,
    #[serde(default)]
    pub user_shadow_dirs: Vec<String>,
    pub mcp_config_format: McpConfigFormat,
}

pub fn validate_client_id(raw: &str) -> Result<String, SkillBundleError> {
    let normalized = raw.trim().to_ascii_lowercase();
    let bytes = normalized.as_bytes();
    if bytes.is_empty()
        || bytes.len() > MAX_CLIENT_ID_LEN
        || !bytes[0].is_ascii_alphanumeric()
        || !bytes
            .iter()
            .all(|&b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'-' | b'_'))
    {
        return Err(SkillBundleError::rejected(
            "invalid_client",
            format!("Unsupported client '{raw}'"),
        ));
    }
    Ok(normalized)
}

fn validate_rel_skill_dir(raw: &str) -> Result<String, SkillBundleError> {
    let trimmed = raw.trim().trim_end_matches('/');
    if trimmed.is_empty()
        || trimmed.starts_with('/')
        || trimmed.contains('\\')
        || trimmed.contains('\0')
        || trimmed
            .split('/')
            .any(|seg| seg.is_empty() || seg == "." || seg == ".." || seg.contains(':'))
    {
        return Err(SkillBundleError::rejected(
            "invalid_client_dir",
            format!("Invalid relative skill directory '{raw}'"),
        ));
    }
    Ok(trimmed.to_string())
}

impl ClientTargetSpec {
    pub fn validate(self) -> Result<Self, SkillBundleError> {
        let id = validate_client_id(&self.id)?;
        let aliases = self
            .aliases
            .into_iter()
            .map(|alias| validate_client_id(&alias))
            .collect::<Result<Vec<_>, _>>()?;
        let project_dir = validate_rel_skill_dir(&self.project_dir)?;
        let mut project_shadow_dirs = self
            .project_shadow_dirs
            .into_iter()
            .map(|dir| validate_rel_skill_dir(&dir))
            .collect::<Result<Vec<_>, _>>()?;
        if !project_shadow_dirs.iter().any(|dir| dir == &project_dir) {
            project_shadow_dirs.push(project_dir.clone());
        }
        let user_shadow_dirs = if self.user_shadow_dirs.is_empty() {
            vec![project_dir.clone()]
        } else {
            self.user_shadow_dirs
                .into_iter()
                .map(|dir| validate_rel_skill_dir(&dir))
                .collect::<Result<Vec<_>, _>>()?
        };
        Ok(Self {
            id,
            aliases,
            project_dir,
            project_shadow_dirs,
            user_shadow_dirs,
            mcp_config_format: self.mcp_config_format,
        })
    }

    pub fn matches(&self, raw: &str) -> bool {
        let key = raw.trim();
        self.id.eq_ignore_ascii_case(key)
            || self
                .aliases
                .iter()
                .any(|alias| alias.eq_ignore_ascii_case(key))
    }
}

pub fn validate_client_target_specs(
    specs: &[ClientTargetSpec],
) -> Result<Vec<ClientTargetSpec>, SkillBundleError> {
    let mut seen_names = HashSet::new();
    let mut validated = Vec::with_capacity(specs.len());
    for spec in specs {
        let item = spec.clone().validate()?;
        if !seen_names.insert(item.id.clone()) {
            return Err(SkillBundleError::rejected(
                "duplicate_client_id",
                format!("Duplicate client target id or alias '{}'", item.id),
            ));
        }
        for alias in &item.aliases {
            if !seen_names.insert(alias.clone()) {
                return Err(SkillBundleError::rejected(
                    "duplicate_client_id",
                    format!("Duplicate client target id or alias '{alias}'"),
                ));
            }
        }
        validated.push(item);
    }
    Ok(validated)
}

pub fn builtin_client_targets() -> &'static [ClientTargetSpec] {
    static TARGETS: OnceLock<Vec<ClientTargetSpec>> = OnceLock::new();
    TARGETS
        .get_or_init(|| {
            let parsed: Vec<ClientTargetSpec> =
                serde_json::from_str(EMBEDDED_CLIENT_TARGETS).expect("valid client-targets.json");
            validate_client_target_specs(&parsed).expect("valid builtin client targets")
        })
        .as_slice()
}

/// Target CLI surface for local skill materialization.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClientTarget {
    spec: ClientTargetSpec,
}

impl Serialize for ClientTarget {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.spec.id)
    }
}

impl<'de> Deserialize<'de> for ClientTarget {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let raw = String::deserialize(deserializer)?;
        Self::parse(&raw).map_err(serde::de::Error::custom)
    }
}

impl ClientTarget {
    pub fn from_spec(spec: ClientTargetSpec) -> Result<Self, SkillBundleError> {
        Ok(Self {
            spec: spec.validate()?,
        })
    }

    pub fn parse_with_specs(
        raw: &str,
        specs: &[ClientTargetSpec],
    ) -> Result<Self, SkillBundleError> {
        let validated = validate_client_target_specs(specs)?;
        let key = raw.trim().to_ascii_lowercase();
        let Some(spec) = validated.into_iter().find(|spec| spec.matches(&key)) else {
            return Err(SkillBundleError::rejected(
                "invalid_client",
                format!("Unsupported client '{key}'"),
            ));
        };
        Ok(Self { spec })
    }

    pub fn parse(raw: &str) -> Result<Self, SkillBundleError> {
        Self::parse_with_specs(raw, builtin_client_targets())
    }

    pub fn parse_or_override(
        raw: &str,
        project_dir: Option<&str>,
        project_shadow_dirs: &[String],
        user_shadow_dirs: &[String],
        mcp_config_format: Option<McpConfigFormat>,
    ) -> Result<Self, SkillBundleError> {
        if project_dir.is_none()
            && project_shadow_dirs.is_empty()
            && user_shadow_dirs.is_empty()
            && mcp_config_format.is_none()
        {
            return Self::parse(raw);
        }
        let base = Self::parse(raw).ok();
        let Some(resolved_project_dir) = project_dir
            .map(ToString::to_string)
            .or_else(|| base.as_ref().map(|target| target.spec.project_dir.clone()))
        else {
            return Err(SkillBundleError::rejected(
                "invalid_client",
                format!(
                    "Unsupported client '{}'; pass --project-skills-dir to declare an unregistered client",
                    raw.trim().to_ascii_lowercase()
                ),
            ));
        };
        let resolved_project_shadows = if project_shadow_dirs.is_empty() {
            base.as_ref()
                .map(|target| target.spec.project_shadow_dirs.clone())
                .unwrap_or_default()
        } else {
            project_shadow_dirs.to_vec()
        };
        let resolved_user_shadows = if user_shadow_dirs.is_empty() {
            base.as_ref()
                .map(|target| target.spec.user_shadow_dirs.clone())
                .unwrap_or_default()
        } else {
            user_shadow_dirs.to_vec()
        };
        let resolved_format = mcp_config_format
            .or_else(|| base.as_ref().map(|target| target.spec.mcp_config_format))
            .unwrap_or(McpConfigFormat::JsonMcpServers);
        Self::from_spec(ClientTargetSpec {
            id: base
                .as_ref()
                .map(|target| target.spec.id.clone())
                .unwrap_or_else(|| raw.to_string()),
            aliases: Vec::new(),
            project_dir: resolved_project_dir,
            project_shadow_dirs: resolved_project_shadows,
            user_shadow_dirs: resolved_user_shadows,
            mcp_config_format: resolved_format,
        })
    }

    pub fn id(&self) -> &str {
        &self.spec.id
    }

    pub fn project_dir(&self) -> &str {
        &self.spec.project_dir
    }

    pub fn project_shadow_dirs(&self) -> &[String] {
        &self.spec.project_shadow_dirs
    }

    pub fn user_shadow_dirs(&self) -> &[String] {
        &self.spec.user_shadow_dirs
    }

    pub fn mcp_config_format(&self) -> McpConfigFormat {
        self.spec.mcp_config_format
    }

    pub fn spec(&self) -> &ClientTargetSpec {
        &self.spec
    }

    pub fn active_dir_rel_str(&self, skill_id: &str) -> String {
        format!("{}/{skill_id}", self.spec.project_dir)
    }

    pub fn active_rel_str(&self, skill_id: &str) -> String {
        format!("{}/{skill_id}/{SKILL_MD}", self.spec.project_dir)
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
    client: &ClientTarget,
    cwd: &Path,
    home_dir: Option<&Path>,
    skill_id: &str,
    active_path: &Path,
) -> Vec<String> {
    let mut shadows = Vec::new();
    let canonical_active = fs::canonicalize(active_path).ok();

    let mut ancestor_opt = Some(cwd);
    while let Some(dir) = ancestor_opt {
        for sub in client.project_shadow_dirs() {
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
        for sub in client.user_shadow_dirs() {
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
    let shadowed_by = collect_shadow_paths(&client, cwd, home_dir, id, &active_path);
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
