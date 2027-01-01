use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

use af_skill_bundle::fs_no_follow::{
    MAX_DESK_SKILL_MD_BYTES, read_desk_skill_dir_tree_no_follow, read_regular_file_no_follow,
    write_skill_file_no_follow,
};
use af_skill_bundle::lock::verify_release_files;
use af_skill_bundle::registry::{ReviewedRelease, find_reviewed_release, reviewed_releases};
use af_skill_bundle::skill_md::parse_desk_skill_md;
use af_skill_bundle::store::SKILL_MD;
use af_skill_bundle::tree::{classify_skill_role, compute_desk_tree_v1, sha256_lower_hex};
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::{Value, json};

use crate::BotsDb;
use crate::bot_home_skills::compute_skill_tree_sha256;
use crate::bot_policy::ActionClass;
use crate::write_bots::inspect_text_clean;
use af_desk_db_core::DbError;
use af_desk_db_core::{append_event_on_conn, new_uuid, now_millis, with_write_tx};

/// Host-reserved tool descriptor enforced by gate and execution guards.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReservedHostTool {
    pub tool: &'static str,
    pub class: ActionClass,
    pub reversible: bool,
    pub requires_binding: &'static str,
    pub requires_capability: &'static str,
    pub parkable: bool,
}

/// Verified release binding attached exclusively by server runtime for reviewed desk releases.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillReleaseBinding {
    pub release_id: String,
    pub skill_id: String,
    pub version: String,
    pub tree_sha256: String,
    pub skill_md_sha256: String,
    pub body_sha256: String,
    pub tool_policy: Vec<String>,
    pub instructions_md: String,
}

/// Resolved pinned skill bytes plus optional verified desk release binding.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedBotSkill {
    pub skill_id: String,
    pub name: String,
    pub version: Option<String>,
    pub tree_sha256: String,
    pub allowed_tools: Vec<String>,
    pub instructions_md: String,
    pub raw_skill_md: Vec<u8>,
    pub release_binding: Option<SkillReleaseBinding>,
}

/// Looks up a host-reserved tool by exact name.
pub fn lookup_reserved_host_tool(tool_name: &str) -> Option<ReservedHostTool> {
    match tool_name {
        "get_qa_request" => Some(ReservedHostTool {
            tool: "get_qa_request",
            class: ActionClass::ReadLocal,
            reversible: true,
            requires_binding: "desk/qa-summary",
            requires_capability: "qa.read",
            parkable: false,
        }),
        _ => None,
    }
}

/// Returns true for host-only capabilities that must never surface as MCP tool filters on non-skill turns.
#[cfg(any(test, feature = "test-support"))]
pub fn is_host_only_capability(capability: &str) -> bool {
    capability == "qa.read"
}

/// Filters pinned skill tool scopes and capability names for non-skill turns without leaking host-reserved tools.
#[cfg(any(test, feature = "test-support"))]
pub fn filter_mcp_allowed_tools_for_non_skill_turn(
    pin_tool_lists: &[Vec<String>],
    bot_capabilities: &[String],
) -> (Vec<String>, bool) {
    let mut has_skill_tool_scope = false;
    let mut allowed: BTreeSet<String> = BTreeSet::new();

    for tools in pin_tool_lists {
        if tools.iter().any(|t| t == "*") {
            continue;
        }
        let filtered: Vec<&str> = tools
            .iter()
            .map(String::as_str)
            .filter(|t| lookup_reserved_host_tool(t).is_none())
            .collect();
        if filtered.is_empty() {
            continue;
        }
        has_skill_tool_scope = true;
        for tool in filtered {
            allowed.insert(tool.to_string());
        }
    }

    for cap in bot_capabilities {
        if !is_host_only_capability(cap) && !cap.trim().is_empty() {
            allowed.insert(cap.clone());
        }
    }

    (allowed.into_iter().collect(), has_skill_tool_scope)
}

fn to_string_set(items: &[String]) -> BTreeSet<&str> {
    items.iter().map(String::as_str).collect()
}

/// Runs the 5-point release binding verification for a multi-file resolved pinned bot skill.
pub fn verify_desk_release_binding_files_with(
    skill_id: &str,
    catalog_version: Option<&str>,
    pinned_tree_sha256: &str,
    catalog_allowed_tools: &[String],
    disk_files: &[(&str, &[u8])],
    releases: &[ReviewedRelease],
) -> Option<SkillReleaseBinding> {
    let candidate = releases.iter().find(|rel| {
        rel.id == skill_id && !rel.release.revoked && rel.release.tree.sha256 == pinned_tree_sha256
    })?;

    if catalog_version != Some(candidate.release.version.as_str()) {
        return None;
    }
    if to_string_set(catalog_allowed_tools) != to_string_set(&candidate.release.tool_policy) {
        return None;
    }
    let parsed = verify_release_files(&candidate.id, &candidate.release, disk_files).ok()?;
    let skill_md_sha256 = candidate
        .release
        .files
        .iter()
        .find(|f| f.rel_path == SKILL_MD)?
        .sha256
        .clone();

    Some(SkillReleaseBinding {
        release_id: format!("desk/{}", candidate.id),
        skill_id: candidate.id.clone(),
        version: candidate.release.version.clone(),
        tree_sha256: candidate.release.tree.sha256.clone(),
        skill_md_sha256,
        body_sha256: parsed.body_sha256,
        tool_policy: candidate.release.tool_policy.clone(),
        instructions_md: parsed.instructions_md,
    })
}

/// Runs the 5-point release binding verification for a single-file resolved pinned bot skill.
#[cfg(any(test, feature = "test-support"))]
pub fn verify_desk_release_binding_with(
    skill_id: &str,
    catalog_version: Option<&str>,
    pinned_tree_sha256: &str,
    catalog_allowed_tools: &[String],
    disk_raw_bytes: &[u8],
    releases: &[ReviewedRelease],
) -> Option<SkillReleaseBinding> {
    verify_desk_release_binding_files_with(
        skill_id,
        catalog_version,
        pinned_tree_sha256,
        catalog_allowed_tools,
        &[(SKILL_MD, disk_raw_bytes)],
        releases,
    )
}

/// Verifies a multi-file pinned bot skill against the embedded reviewed release registry.
pub fn verify_desk_release_binding_files(
    skill_id: &str,
    catalog_version: Option<&str>,
    pinned_tree_sha256: &str,
    catalog_allowed_tools: &[String],
    disk_files: &[(&str, &[u8])],
) -> Option<SkillReleaseBinding> {
    let releases = reviewed_releases().ok()?;
    verify_desk_release_binding_files_with(
        skill_id,
        catalog_version,
        pinned_tree_sha256,
        catalog_allowed_tools,
        disk_files,
        releases,
    )
}

fn ensure_dir_no_symlink(path: &Path) -> Result<PathBuf, DbError> {
    if let Ok(meta) = fs::symlink_metadata(path) {
        if meta.file_type().is_symlink() {
            return Err(DbError::Forbidden {
                code: "symlink_rejected",
                message: format!("Directory cannot be a symlink: {}", path.display()),
            });
        }
        if !meta.file_type().is_dir() {
            return Err(DbError::InvalidInput {
                code: "not_a_directory",
                message: format!("Expected directory: {}", path.display()),
            });
        }
    } else {
        fs::create_dir_all(path)?;
    }
    fs::canonicalize(path).map_err(DbError::from)
}

fn set_readonly_file(path: &Path) -> Result<(), DbError> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(0o444))?;
    }
    #[cfg(not(unix))]
    {
        let mut perms = fs::metadata(path)?.permissions();
        perms.set_readonly(true);
        fs::set_permissions(path, perms)?;
    }
    Ok(())
}

fn remove_dir_clean(path: &Path) {
    if let Ok(meta) = fs::symlink_metadata(path) {
        if meta.file_type().is_dir() {
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o755));
            }
            if let Ok(entries) = fs::read_dir(path) {
                for entry in entries.flatten() {
                    remove_dir_clean(&entry.path());
                }
            }
            let _ = fs::remove_dir(path);
        } else {
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o644));
            }
            let _ = fs::remove_file(path);
        }
    }
}

fn extract_fallback_instructions(raw_bytes: &[u8]) -> Result<String, DbError> {
    let text = std::str::from_utf8(raw_bytes).map_err(|_| DbError::InvalidInput {
        code: "invalid_skill_markdown",
        message: "SKILL.md must be valid UTF-8".to_string(),
    })?;
    let normalized = text
        .strip_prefix('\u{feff}')
        .unwrap_or(text)
        .replace("\r\n", "\n")
        .replace('\r', "\n");
    let body = if let Some(after) = normalized.strip_prefix("---\n")
        && let Some(end) = after.find("\n---\n")
    {
        &after[end + "\n---\n".len()..]
    } else {
        normalized.as_str()
    };
    let trimmed = body.trim();
    if trimmed.is_empty() {
        return Err(DbError::Conflict {
            code: "skill_instructions_unavailable",
            message: "SKILL.md body is empty".to_string(),
        });
    }
    Ok(trimmed.to_string())
}

fn check_pin_consistent_with_catalog(
    conn: &Connection,
    bot_id: &str,
    skill_id: &str,
) -> Result<(), DbError> {
    let pin: Option<(String, String)> = conn
        .query_row(
            "SELECT git_commit, tree_sha256 FROM bot_skills WHERE bot_id = ?1 AND skill_id = ?2 LIMIT 1",
            params![bot_id, skill_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    let cat: Option<(String, String)> = conn
        .query_row(
            "SELECT git_commit, tree_sha256 FROM bot_skill_catalog WHERE bot_id = ?1 AND skill_id = ?2 LIMIT 1",
            params![bot_id, skill_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    if let (Some((pc, pt)), Some((cc, ct))) = (&pin, &cat)
        && (pc != cc || pt != ct)
    {
        return Err(DbError::Conflict {
            code: "skill_pin_conflict",
            message: format!("Conflicting pin metadata for ({bot_id}, {skill_id})"),
        });
    }
    if pin.is_none() && cat.is_some() {
        return Err(DbError::Conflict {
            code: "skill_pin_conflict",
            message: format!("Catalog entry exists without pin for ({bot_id}, {skill_id})"),
        });
    }
    Ok(())
}

impl BotsDb<'_> {
    /// Installs a verified embedded desk release atomically into a bot's skill store and directory.
    pub fn install_bot_skill_release(
        &self,
        bot_id: &str,
        bots_root: &Path,
        release_id: &str,
        version: &str,
        expected_tree_sha256: &str,
    ) -> Result<Value, DbError> {
        let releases = reviewed_releases().map_err(|e| DbError::Conflict {
            code: "registry_verification_failed",
            message: e.to_string(),
        })?;
        let Some(reviewed) =
            find_reviewed_release(release_id, version).map_err(|e| DbError::Conflict {
                code: "registry_verification_failed",
                message: e.to_string(),
            })?
        else {
            return Err(DbError::NotFound {
                code: "release_not_found",
                message: format!("Reviewed release {release_id}@{version} not found"),
            });
        };
        if reviewed.release.revoked {
            let message = af_skill_bundle::withdrawn_skills::format_withdrawn_skill_error(
                "Skill", release_id,
            )
            .unwrap_or_else(|| format!("Release {release_id}@{version} has been revoked"));
            return Err(DbError::Conflict {
                code: "release_revoked",
                message,
            });
        }
        if reviewed.release.tree.sha256 != expected_tree_sha256 {
            return Err(DbError::Conflict {
                code: "tree_sha256_mismatch",
                message: format!(
                    "Expected treeSha256 {expected_tree_sha256}, reviewed release has {}",
                    reviewed.release.tree.sha256
                ),
            });
        }
        let parsed = verify_release_files(&reviewed.id, &reviewed.release, &reviewed.files)
            .map_err(|e| DbError::Conflict {
                code: "release_verification_failed",
                message: e.to_string(),
            })?;
        for &(rel_path, bytes) in &reviewed.files {
            std::str::from_utf8(bytes).map_err(|_| DbError::InvalidInput {
                code: "invalid_skill_markdown",
                message: format!("{rel_path} must be UTF-8"),
            })?;
        }
        inspect_text_clean(&parsed.name)?;
        inspect_text_clean(&parsed.description)?;

        let bot = self.get_bot(bot_id)?;
        let bid = bot
            .get("botId")
            .and_then(Value::as_str)
            .unwrap_or(bot_id)
            .to_string();

        let bots_canon = ensure_dir_no_symlink(bots_root)?;
        let bot_dir = ensure_dir_no_symlink(&bots_canon.join(&bid))?;
        let skills_root = ensure_dir_no_symlink(&bot_dir.join("skills"))?;

        let tmp_dir = skills_root.join(format!(".tmp-{release_id}-{}", new_uuid()));
        fs::create_dir_all(&tmp_dir)?;
        for &(rel_path, bytes) in &reviewed.files {
            let written = write_skill_file_no_follow(&tmp_dir, rel_path, bytes).map_err(|e| {
                remove_dir_clean(&tmp_dir);
                DbError::Forbidden {
                    code: "release_stage_failed",
                    message: e.to_string(),
                }
            })?;
            if let Err(err) = set_readonly_file(&written) {
                remove_dir_clean(&tmp_dir);
                return Err(err);
            }
        }

        let manifest_entries: Vec<Value> = reviewed
            .release
            .files
            .iter()
            .map(|file| {
                json!({
                    "relPath": file.rel_path,
                    "role": classify_skill_role(&file.rel_path),
                    "sha256": file.sha256,
                    "bytes": file.bytes,
                    "inert": false
                })
            })
            .collect();
        let manifest_json = serde_json::to_string(&manifest_entries)?;
        let triggers_json = serde_json::to_string(&vec![format!("/skill:{release_id}")])?;
        let tools_json = serde_json::to_string(&reviewed.release.tool_policy)?;
        let now = now_millis();

        let tx_res = self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let estop_val: Option<String> = tx
                    .query_row(
                        "SELECT value FROM desk_flags WHERE key = 'estop' LIMIT 1",
                        [],
                        |r| r.get(0),
                    )
                    .optional()?;
                if matches!(estop_val.as_deref(), Some("1") | Some("true") | Some("on")) {
                    return Err(DbError::Forbidden {
                        code: "estop_active",
                        message: "Nara emergency stop is active".to_string(),
                    });
                }
                check_pin_consistent_with_catalog(tx, &bid, release_id)?;

                let existing_tree: Option<String> = tx
                    .query_row(
                        "SELECT tree_sha256 FROM bot_skills WHERE bot_id = ?1 AND skill_id = ?2 LIMIT 1",
                        params![bid, release_id],
                        |r| r.get(0),
                    )
                    .optional()?;
                if let Some(prev_tree) = existing_tree {
                    let is_known_release = releases
                        .iter()
                        .any(|r| r.id == release_id && r.release.tree.sha256 == prev_tree);
                    if !is_known_release {
                        return Err(DbError::Conflict {
                            code: "skill_id_conflict",
                            message: format!(
                                "Bot {bid} already has a non-release skill pinned under id '{release_id}'"
                            ),
                        });
                    }
                }

                tx.execute(
                    "INSERT INTO bot_skills (bot_id, skill_id, git_commit, tree_sha256, pinned_by, pinned_at) \
                     VALUES (?1, ?2, ?3, ?4, 'owner', ?5) \
                     ON CONFLICT(bot_id, skill_id) DO UPDATE SET \
                     git_commit = excluded.git_commit, tree_sha256 = excluded.tree_sha256, \
                     pinned_by = 'owner', pinned_at = excluded.pinned_at",
                    params![
                        bid,
                        release_id,
                        reviewed.release.source.base_commit,
                        reviewed.release.tree.sha256,
                        now
                    ],
                )?;
                tx.execute(
                    "INSERT INTO bot_skill_catalog \
                     (bot_id, skill_id, git_commit, tree_sha256, name, description, triggers_json, \
                      allowed_tools_json, version, manifest_json, instructions_bytes, origin, pinned_by, pinned_at) \
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, 'owner', 'owner', ?12) \
                     ON CONFLICT(bot_id, skill_id) DO UPDATE SET \
                     git_commit = excluded.git_commit, tree_sha256 = excluded.tree_sha256, \
                     name = excluded.name, description = excluded.description, \
                     triggers_json = excluded.triggers_json, allowed_tools_json = excluded.allowed_tools_json, \
                     version = excluded.version, manifest_json = excluded.manifest_json, \
                     instructions_bytes = excluded.instructions_bytes, origin = 'owner', \
                     pinned_by = 'owner', pinned_at = excluded.pinned_at",
                    params![
                        bid,
                        release_id,
                        reviewed.release.source.base_commit,
                        reviewed.release.tree.sha256,
                        parsed.name,
                        parsed.description,
                        triggers_json,
                        tools_json,
                        reviewed.release.version,
                        manifest_json,
                        parsed.body_bytes as i64,
                        now
                    ],
                )?;
                tx.execute(
                    "UPDATE bots SET policy_epoch = policy_epoch + 1, updated_at = ?2 WHERE bot_id = ?1",
                    params![bid, now],
                )?;
                tx.execute(
                    "UPDATE bot_approvals SET status = 'void' WHERE bot_id = ?1 AND status IN ('pending', 'approved')",
                    [&bid],
                )?;
                crate::document_drafts::cancel_document_drafts_for_bot_on_tx(tx, &bid, now)?;
                append_event_on_conn(
                    tx,
                    None,
                    "bot.skill.installed",
                    &json!({
                        "botId": bid,
                        "skillId": release_id,
                        "version": reviewed.release.version,
                        "treeSha256": reviewed.release.tree.sha256
                    }),
                )?;
                Ok(())
            })
        });

        if let Err(err) = tx_res {
            remove_dir_clean(&tmp_dir);
            return Err(err);
        }

        let dest_dir = skills_root.join(release_id);
        let mut backup_dir: Option<PathBuf> = None;
        if let Ok(meta) = fs::symlink_metadata(&dest_dir) {
            if meta.file_type().is_symlink() {
                remove_dir_clean(&tmp_dir);
                return Err(DbError::Forbidden {
                    code: "symlink_rejected",
                    message: format!(
                        "Destination path cannot be a symlink: {}",
                        dest_dir.display()
                    ),
                });
            }
            let bkp = skills_root.join(format!(".old-{release_id}-{}", new_uuid()));
            if let Err(err) = fs::rename(&dest_dir, &bkp) {
                remove_dir_clean(&tmp_dir);
                return Err(err.into());
            }
            backup_dir = Some(bkp);
        }
        if let Err(err) = fs::rename(&tmp_dir, &dest_dir) {
            if let Some(ref bkp) = backup_dir {
                let _ = fs::rename(bkp, &dest_dir);
            }
            remove_dir_clean(&tmp_dir);
            return Err(err.into());
        }
        if let Some(bkp) = backup_dir {
            remove_dir_clean(&bkp);
        }

        Ok(json!({
            "ok": true,
            "botId": bid,
            "skillId": release_id,
            "version": reviewed.release.version,
            "treeSha256": reviewed.release.tree.sha256,
            "toolPolicy": reviewed.release.tool_policy,
            "installedAt": now
        }))
    }

    /// Resolves a pinned bot skill from `bot_skills`/`bot_skill_catalog` + bot skill directory.
    pub fn resolve_pinned_bot_skill_for_turn(
        &self,
        bot_id: &str,
        bots_root: &Path,
        requested_skill: &str,
    ) -> Result<ResolvedBotSkill, DbError> {
        let req_trimmed = requested_skill.trim();
        if req_trimmed.is_empty() {
            return Err(DbError::InvalidInput {
                code: "invalid_skill_id",
                message: "Skill name must not be empty".to_string(),
            });
        }
        let bot = self.get_bot(bot_id)?;
        let bid = bot
            .get("botId")
            .and_then(Value::as_str)
            .unwrap_or(bot_id)
            .to_string();

        #[derive(Clone)]
        struct PinnedRow {
            skill_id: String,
            git_commit: String,
            tree_sha256: String,
            name: String,
            version: Option<String>,
            allowed_tools: Vec<String>,
        }

        let matched: PinnedRow = self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT s.skill_id, s.git_commit, s.tree_sha256, c.git_commit, c.tree_sha256, \
                 c.name, c.version, c.allowed_tools_json \
                 FROM bot_skills s \
                 LEFT JOIN bot_skill_catalog c ON c.bot_id = s.bot_id AND c.skill_id = s.skill_id \
                 WHERE s.bot_id = ?1",
            )?;
            let rows = stmt.query_map([&bid], |r| {
                let skill_id: String = r.get(0)?;
                let pin_commit: String = r.get(1)?;
                let pin_tree: String = r.get(2)?;
                let cat_commit: Option<String> = r.get(3)?;
                let cat_tree: Option<String> = r.get(4)?;
                let name: Option<String> = r.get(5)?;
                let version: Option<String> = r.get(6)?;
                let tools_raw: Option<String> = r.get(7)?;
                Ok((
                    skill_id, pin_commit, pin_tree, cat_commit, cat_tree, name, version, tools_raw,
                ))
            })?;

            let mut pinned_entries = Vec::new();
            for row in rows {
                let (sid, pc, pt, cc, ct, name, version, tools_raw) = row?;
                if (cc.as_deref() != Some(pc.as_str()) || ct.as_deref() != Some(pt.as_str()))
                    && (cc.is_some() || ct.is_some())
                {
                    return Err(DbError::Conflict {
                        code: "skill_pin_conflict",
                        message: format!("Pin/catalog mismatch for skill ({bid}, {sid})"),
                    });
                }
                let allowed_tools: Vec<String> = tools_raw
                    .as_deref()
                    .and_then(|s| serde_json::from_str::<Vec<String>>(s).ok())
                    .unwrap_or_default();
                pinned_entries.push(PinnedRow {
                    name: name.unwrap_or_else(|| sid.clone()),
                    skill_id: sid,
                    git_commit: pc,
                    tree_sha256: pt,
                    version,
                    allowed_tools,
                });
            }

            if let Some(exact) = pinned_entries.iter().find(|r| r.skill_id == req_trimmed) {
                return Ok(exact.clone());
            }
            let aliases: Vec<PinnedRow> = pinned_entries
                .into_iter()
                .filter(|r| r.name == req_trimmed)
                .collect();
            match aliases.len() {
                0 => Err(DbError::NotFound {
                    code: "skill_not_pinned",
                    message: format!("Skill '{req_trimmed}' is not pinned for bot {bid}"),
                }),
                1 => Ok(aliases.into_iter().next().unwrap_or_else(|| unreachable!())),
                _ => Err(DbError::Conflict {
                    code: "skill_ambiguous",
                    message: format!("Skill alias '{req_trimmed}' matches multiple pinned skills"),
                }),
            }
        })?;

        let _ = matched.git_commit;
        let skill_dir = bots_root.join(&bid).join("skills").join(&matched.skill_id);
        let is_reviewed_pin = reviewed_releases().is_ok_and(|releases| {
            releases.iter().any(|rel| {
                rel.id == matched.skill_id && rel.release.tree.sha256 == matched.tree_sha256
            })
        });

        let (raw_bytes, release_binding) = if is_reviewed_pin {
            let disk_tree = match read_desk_skill_dir_tree_no_follow(&skill_dir) {
                Ok(files) => files,
                Err(af_skill_bundle::SkillBundleError::Io(_)) => {
                    return Err(DbError::Conflict {
                        code: "skill_instructions_unavailable",
                        message: format!(
                            "Skill instructions missing on disk for pinned skill '{}'",
                            matched.skill_id
                        ),
                    });
                }
                Err(err) => {
                    return Err(DbError::Forbidden {
                        code: "skill_instructions_unavailable",
                        message: err.to_string(),
                    });
                }
            };
            let Some(skill_md_bytes) = disk_tree
                .iter()
                .find(|(path, _)| path == SKILL_MD)
                .map(|(_, bytes)| bytes.clone())
            else {
                return Err(DbError::Conflict {
                    code: "skill_instructions_unavailable",
                    message: format!(
                        "Skill instructions missing on disk for pinned skill '{}'",
                        matched.skill_id
                    ),
                });
            };
            let tree_entries: Vec<(String, u64, String)> = disk_tree
                .iter()
                .map(|(path, bytes)| (path.clone(), bytes.len() as u64, sha256_lower_hex(bytes)))
                .collect();
            let desk_tree = compute_desk_tree_v1(&tree_entries);
            if desk_tree != matched.tree_sha256 {
                return Err(DbError::Conflict {
                    code: "skill_pin_mismatch",
                    message: format!(
                        "Pinned treeSha256 {} does not match on-disk bytes ({desk_tree})",
                        matched.tree_sha256
                    ),
                });
            }
            let borrowed_files: Vec<(&str, &[u8])> = disk_tree
                .iter()
                .map(|(path, bytes)| (path.as_str(), bytes.as_slice()))
                .collect();
            let binding = verify_desk_release_binding_files(
                &matched.skill_id,
                matched.version.as_deref(),
                &matched.tree_sha256,
                &matched.allowed_tools,
                &borrowed_files,
            );
            (skill_md_bytes, binding)
        } else {
            let skill_md_bytes =
                match read_regular_file_no_follow(&skill_dir, SKILL_MD, MAX_DESK_SKILL_MD_BYTES) {
                    Ok(bytes) => bytes,
                    Err(af_skill_bundle::SkillBundleError::Io(_)) => {
                        return Err(DbError::Conflict {
                            code: "skill_instructions_unavailable",
                            message: format!(
                                "Skill instructions missing on disk for pinned skill '{}'",
                                matched.skill_id
                            ),
                        });
                    }
                    Err(err) => {
                        return Err(DbError::Forbidden {
                            code: "skill_instructions_unavailable",
                            message: err.to_string(),
                        });
                    }
                };
            let file_sha = sha256_lower_hex(&skill_md_bytes);
            let desk_tree = compute_desk_tree_v1(&[(
                SKILL_MD.to_string(),
                skill_md_bytes.len() as u64,
                file_sha,
            )]);
            if desk_tree != matched.tree_sha256 {
                let legacy_matches = matched.skill_id != "qa-summary"
                    && compute_skill_tree_sha256(&skill_dir)
                        .map(|(legacy_sha, _)| legacy_sha == matched.tree_sha256)
                        .unwrap_or(false);
                if !legacy_matches {
                    return Err(DbError::Conflict {
                        code: "skill_pin_mismatch",
                        message: format!(
                            "Pinned treeSha256 {} does not match on-disk bytes ({desk_tree})",
                            matched.tree_sha256
                        ),
                    });
                }
            }
            (skill_md_bytes, None)
        };

        let instructions_md = if let Some(ref binding) = release_binding {
            binding.instructions_md.clone()
        } else if let Ok(parsed) = parse_desk_skill_md(&raw_bytes) {
            parsed.instructions_md
        } else {
            extract_fallback_instructions(&raw_bytes)?
        };

        Ok(ResolvedBotSkill {
            skill_id: matched.skill_id,
            name: matched.name,
            version: matched.version,
            tree_sha256: matched.tree_sha256,
            allowed_tools: matched.allowed_tools,
            instructions_md,
            raw_skill_md: raw_bytes,
            release_binding,
        })
    }
}
