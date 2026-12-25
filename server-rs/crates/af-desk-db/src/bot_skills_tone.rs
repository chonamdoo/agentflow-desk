use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::bot_home_skills::{
    check_estop_on_conn, compute_skill_tree_sha256, ensure_contained_subdir, ensure_real_dir,
    remove_tree_safe, set_file_readonly, validate_safe_id, validate_skill_md_file,
};
use crate::migrate::{DbError, DeskDb};
use crate::read_bots::{bot_flag_on_conn, get_bot_on_conn};
use crate::write::{append_event_on_conn, new_uuid, now_millis, sha256_lower_hex, with_write_tx};
use crate::write_bots::{
    PinBotSkillInput, ensure_bot_not_archived, inspect_text_clean, pin_bot_skill_on_tx,
    validate_pin_bot_skill_input,
};

const BOT_TONE_FLAG_PREFIX: &str = "bot_tone";
pub const MAX_TONE_FILE_BYTES: usize = 64 * 1024;
pub const MAX_TONE_FILENAME_BYTES: usize = 128;
pub const IMPORTED_SKILL_GIT_COMMIT: &str = "0000000000000000000000000000000000000000";

/// Uploaded tone guidance file stored per bot (`Bot G-1`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BotToneFile {
    pub file_name: String,
    pub content: String,
    pub sha256: String,
    pub bytes: usize,
    pub updated_at: i64,
}

/// Extracted file entry for importing a verified skill bundle (`Bot G-4`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportBotSkillFile {
    pub rel_path: String,
    pub bytes: Vec<u8>,
}

/// Verified skill package metadata and files to stage and pin onto a bot.
#[derive(Debug, Clone)]
pub struct ImportBotSkillInput {
    pub skill_id: String,
    pub name: String,
    pub description: String,
    pub triggers: Vec<String>,
    pub allowed_tools: Vec<String>,
    pub version: Option<String>,
    pub instructions_bytes: i64,
    pub files: Vec<ImportBotSkillFile>,
}

fn validate_tone_file_payload(file_name: &str, content: &str) -> Result<(String, String), DbError> {
    let clean_name = file_name.trim();
    if clean_name.is_empty()
        || clean_name.len() > MAX_TONE_FILENAME_BYTES
        || clean_name == "."
        || clean_name == ".."
        || clean_name.contains('/')
        || clean_name.contains('\\')
        || clean_name.contains("..")
        || clean_name.contains('\0')
        || clean_name.bytes().any(|b| b < 0x20 || b == 0x7f)
    {
        return Err(DbError::InvalidInput {
            code: "invalid_tone_file",
            message: "Tone fileName must be a clean .md or .txt filename".to_string(),
        });
    }
    let lower = clean_name.to_ascii_lowercase();
    if !(lower.ends_with(".md") || lower.ends_with(".txt")) {
        return Err(DbError::InvalidInput {
            code: "invalid_tone_file",
            message: "Tone file must have a .md or .txt extension".to_string(),
        });
    }
    inspect_text_clean(clean_name)?;

    if content.starts_with('\u{feff}') || content.contains('\0') {
        return Err(DbError::InvalidInput {
            code: "invalid_tone_file",
            message: "Tone file must be plain UTF-8 without BOM or NUL bytes".to_string(),
        });
    }
    if content.len() > MAX_TONE_FILE_BYTES {
        return Err(DbError::InvalidInput {
            code: "tone_file_too_large",
            message: format!("Tone file exceeds {MAX_TONE_FILE_BYTES} bytes"),
        });
    }
    let trimmed = content.trim();
    if trimmed.is_empty() {
        return Err(DbError::InvalidInput {
            code: "empty_tone_file",
            message: "Tone file content must not be empty".to_string(),
        });
    }
    inspect_text_clean(trimmed)?;
    Ok((clean_name.to_string(), trimmed.to_string()))
}

pub(crate) fn bot_tone_file_on_conn(
    conn: &Connection,
    bot_id: &str,
) -> Result<Option<BotToneFile>, DbError> {
    let Some(raw) = bot_flag_on_conn(conn, BOT_TONE_FLAG_PREFIX, bot_id)? else {
        return Ok(None);
    };
    let parsed = serde_json::from_str::<BotToneFile>(&raw)?;
    if parsed.content.trim().is_empty() {
        return Ok(None);
    }
    Ok(Some(parsed))
}

fn validate_skill_rel_path(rel_path: &str) -> Result<(), DbError> {
    let trimmed = rel_path.trim();
    if trimmed.is_empty()
        || trimmed.len() > 240
        || trimmed.starts_with(['/', '\\'])
        || trimmed.contains(['\0', '\\', ':'])
    {
        return Err(DbError::InvalidInput {
            code: "invalid_skill_path",
            message: format!("Unsafe skill relative path '{rel_path}'"),
        });
    }
    for seg in trimmed.split('/') {
        let _ = validate_safe_id(seg, "invalid_skill_path", "skill file path segment")?;
    }
    Ok(())
}

impl DeskDb {
    /// Returns the persisted tone guidance file for a bot, if configured.
    pub fn get_bot_tone_file(&self, bot_id: &str) -> Result<Option<BotToneFile>, DbError> {
        self.with_conn(|conn| {
            let bot = get_bot_on_conn(conn, bot_id)?;
            let bid = bot["botId"].as_str().unwrap_or(bot_id);
            bot_tone_file_on_conn(conn, bid)
        })
    }

    /// Validates and persists a per-bot tone guidance file (`Bot G-1`).
    pub fn set_bot_tone_file(
        &self,
        bot_id: &str,
        file_name: &str,
        content: &str,
    ) -> Result<BotToneFile, DbError> {
        let (clean_name, clean_content) = validate_tone_file_payload(file_name, content)?;
        let bytes = clean_content.len();
        let sha256 = sha256_lower_hex(clean_content.as_bytes());
        let now = now_millis();

        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let bot = get_bot_on_conn(tx, bot_id)?;
                let bid = bot["botId"].as_str().unwrap_or(bot_id).to_string();
                let record = BotToneFile {
                    file_name: clean_name,
                    content: clean_content,
                    sha256,
                    bytes,
                    updated_at: now,
                };
                let encoded = serde_json::to_string(&record)?;
                tx.execute(
                    "INSERT INTO desk_flags (key, value, updated_at) VALUES (?1, ?2, ?3)
                     ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
                    params![format!("{BOT_TONE_FLAG_PREFIX}:{bid}"), encoded, now],
                )?;
                tx.execute(
                    "UPDATE bots SET updated_at = ?2 WHERE bot_id = ?1",
                    params![bid, now],
                )?;
                append_event_on_conn(
                    tx,
                    None,
                    "bot.tone.updated",
                    &json!({
                        "botId": bid,
                        "fileName": record.file_name,
                        "sha256": record.sha256,
                        "bytes": record.bytes
                    }),
                )?;
                Ok(record)
            })
        })
    }

    /// Removes a bot's persisted tone guidance file (`Bot G-1`), returning whether one existed.
    pub fn delete_bot_tone_file(&self, bot_id: &str) -> Result<bool, DbError> {
        let now = now_millis();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let bot = get_bot_on_conn(tx, bot_id)?;
                let bid = bot["botId"].as_str().unwrap_or(bot_id).to_string();
                let removed = tx.execute(
                    "DELETE FROM desk_flags WHERE key = ?1",
                    [format!("{BOT_TONE_FLAG_PREFIX}:{bid}")],
                )? > 0;
                if removed {
                    tx.execute(
                        "UPDATE bots SET updated_at = ?2 WHERE bot_id = ?1",
                        params![bid, now],
                    )?;
                    append_event_on_conn(tx, None, "bot.tone.removed", &json!({ "botId": bid }))?;
                }
                Ok(removed)
            })
        })
    }

    /// Returns bot instructions merged with its persisted tone file for runtime execution.
    pub fn get_bot_effective_instructions_md(
        &self,
        bot_id: &str,
    ) -> Result<Option<String>, DbError> {
        self.with_conn(|conn| {
            let bot = get_bot_on_conn(conn, bot_id)?;
            let bid = bot["botId"].as_str().unwrap_or(bot_id);
            let soul = bot_flag_on_conn(conn, "bot_soul", bid)?
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty());
            let tone = bot_tone_file_on_conn(conn, bid)?;
            match (soul, tone) {
                (None, None) => Ok(None),
                (Some(s), None) => Ok(Some(s)),
                (None, Some(t)) => Ok(Some(format!("[Bot Tone ({})]\n{}", t.file_name, t.content))),
                (Some(s), Some(t)) => Ok(Some(format!(
                    "{s}\n\n[Bot Tone ({})]\n{}",
                    t.file_name, t.content
                ))),
            }
        })
    }

    /// Atomically stages, verifies, installs on disk, and pins an imported skill onto a bot (`Bot G-4`).
    pub fn install_imported_bot_skill(
        &self,
        bot_id: &str,
        bots_root: &Path,
        input: ImportBotSkillInput,
    ) -> Result<Value, DbError> {
        let safe_skill_id = validate_safe_id(&input.skill_id, "invalid_skill_id", "skillId")?;
        if !safe_skill_id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
            || safe_skill_id.len() > 64
        {
            return Err(DbError::InvalidInput {
                code: "invalid_skill_id",
                message: "skillId must contain lowercase ASCII letters, digits, or '-' (max 64)"
                    .to_string(),
            });
        }
        if input.files.is_empty() {
            return Err(DbError::InvalidInput {
                code: "empty_skill_bundle",
                message: "Imported skill bundle must contain files".to_string(),
            });
        }
        let bot = self.get_bot(bot_id)?;
        let resolved_bot_id = bot["botId"].as_str().unwrap_or(bot_id).to_string();
        ensure_bot_not_archived(&bot, &resolved_bot_id)?;

        let canonical_bots_root = ensure_real_dir(bots_root)?;
        let bot_home = ensure_contained_subdir(&canonical_bots_root, &resolved_bot_id)?;
        let bot_skills_root = ensure_contained_subdir(&bot_home, "skills")?;

        let stage_dir = bot_skills_root.join(format!(".tmp-import-{safe_skill_id}-{}", new_uuid()));
        fs::create_dir_all(&stage_dir)?;
        let stage_result = (|| -> Result<(String, Value), DbError> {
            let mut seen_lower = BTreeSet::new();
            for file in &input.files {
                validate_skill_rel_path(&file.rel_path)?;
                let lower = file.rel_path.to_ascii_lowercase();
                if !seen_lower.insert(lower) {
                    return Err(DbError::InvalidInput {
                        code: "duplicate_skill_path",
                        message: format!("Duplicate skill entry '{}'", file.rel_path),
                    });
                }
                let target = stage_dir.join(&file.rel_path);
                if let Some(parent) = target.parent() {
                    fs::create_dir_all(parent)?;
                }
                fs::write(&target, &file.bytes)?;
                set_file_readonly(&target)?;
            }
            let _ = validate_skill_md_file(&stage_dir)?;
            let (tree_sha256, tree_files) = compute_skill_tree_sha256(&stage_dir)?;
            let manifest_entries: Vec<Value> = tree_files
                .iter()
                .map(|f| {
                    json!({
                        "relPath": f.rel_path,
                        "role": f.role,
                        "sha256": f.sha256,
                        "bytes": f.bytes,
                        "inert": f.executable,
                    })
                })
                .collect();
            Ok((tree_sha256, Value::Array(manifest_entries)))
        })();

        let (tree_sha256, manifest) = match stage_result {
            Ok(pair) => pair,
            Err(err) => {
                let _ = remove_tree_safe(&stage_dir);
                return Err(err);
            }
        };

        let dest_dir = bot_skills_root.join(&safe_skill_id);
        if !dest_dir.starts_with(&bot_skills_root) {
            let _ = remove_tree_safe(&stage_dir);
            return Err(DbError::Forbidden {
                code: "path_escape",
                message: format!("Skill destination escapes root: {}", dest_dir.display()),
            });
        }
        let pin_input = PinBotSkillInput {
            bot_id: &resolved_bot_id,
            skill_id: &safe_skill_id,
            git_commit: IMPORTED_SKILL_GIT_COMMIT,
            tree_sha256: &tree_sha256,
            name: &input.name,
            description: &input.description,
            triggers: &input.triggers,
            allowed_tools: &input.allowed_tools,
            version: input.version.as_deref(),
            manifest: &manifest,
            instructions_bytes: input.instructions_bytes,
            origin: "imported",
        };
        if let Err(err) = validate_pin_bot_skill_input(&pin_input) {
            let _ = remove_tree_safe(&stage_dir);
            return Err(err);
        }
        let now = now_millis();

        let swap_outcome = self.with_conn(|conn| {
            let mut backup_dir: Option<PathBuf> = None;
            let mut swapped = false;
            let tx_res = with_write_tx(conn, |tx| {
                let live_bot = get_bot_on_conn(tx, &resolved_bot_id)?;
                ensure_bot_not_archived(&live_bot, &resolved_bot_id)?;
                check_estop_on_conn(tx)?;
                if let Ok(meta) = fs::symlink_metadata(&dest_dir) {
                    if meta.file_type().is_symlink() {
                        return Err(DbError::Forbidden {
                            code: "symlink_rejected",
                            message: format!(
                                "Existing skill path is a symlink: {}",
                                dest_dir.display()
                            ),
                        });
                    }
                    let bkp = bot_skills_root.join(format!(".old-{safe_skill_id}-{}", new_uuid()));
                    fs::rename(&dest_dir, &bkp)?;
                    backup_dir = Some(bkp);
                }
                fs::rename(&stage_dir, &dest_dir)?;
                swapped = true;
                pin_bot_skill_on_tx(tx, &pin_input, now)
            });
            match tx_res {
                Ok(_) => Ok((Ok(()), backup_dir, None)),
                Err(err) => {
                    let rollback_dir = if swapped {
                        let rb = bot_skills_root
                            .join(format!(".rollback-{safe_skill_id}-{}", new_uuid()));
                        if fs::rename(&dest_dir, &rb).is_ok() {
                            Some(rb)
                        } else {
                            let _ = remove_tree_safe(&dest_dir);
                            None
                        }
                    } else {
                        None
                    };
                    if let Some(bkp) = backup_dir {
                        let _ = fs::rename(&bkp, &dest_dir);
                    }
                    Ok((Err(err), None, rollback_dir))
                }
            }
        });

        let (inner_res, backup_dir, rollback_dir) = match swap_outcome {
            Ok(tuple) => tuple,
            Err(err) => {
                let _ = remove_tree_safe(&stage_dir);
                return Err(err);
            }
        };

        if let Some(bkp) = backup_dir {
            let _ = remove_tree_safe(&bkp);
        }
        if let Some(rb) = rollback_dir {
            let _ = remove_tree_safe(&rb);
        }

        match inner_res {
            Ok(()) => {
                let skills = self.list_bot_skills(&resolved_bot_id)?;
                let item = skills
                    .into_iter()
                    .find(|s| s.get("skillId").and_then(Value::as_str) == Some(&safe_skill_id))
                    .unwrap_or_else(|| {
                        json!({
                            "botId": resolved_bot_id,
                            "skillId": safe_skill_id,
                            "name": input.name,
                            "description": input.description,
                            "treeSha256": tree_sha256,
                            "origin": "imported"
                        })
                    });
                Ok(item)
            }
            Err(err) => {
                let _ = remove_tree_safe(&stage_dir);
                Err(err)
            }
        }
    }

    /// Unpins a bot skill, clears catalog/script approvals, bumps policy epoch, and prunes disk tree (`Bot G-4`).
    pub fn unpin_bot_skill(&self, bot_id: &str, skill_id: &str) -> Result<Value, DbError> {
        let safe_skill_id = validate_safe_id(skill_id, "invalid_skill_id", "skillId")?;
        let now = now_millis();

        let data_dir = self.data_dir().map(Path::to_path_buf);
        let (resolved_bot_id, trash_dir) = self.with_conn(|conn| {
            let mut moved_trash: Option<(PathBuf, PathBuf)> = None;
            let tx_res = with_write_tx(conn, |tx| {
                let bot = get_bot_on_conn(tx, bot_id)?;
                let bid = bot["botId"].as_str().unwrap_or(bot_id).to_string();
                ensure_bot_not_archived(&bot, &bid)?;

                let in_pins: Option<i64> = tx
                    .query_row(
                        "SELECT 1 FROM bot_skills WHERE bot_id = ?1 AND skill_id = ?2 LIMIT 1",
                        params![bid, safe_skill_id],
                        |r| r.get(0),
                    )
                    .optional()?;
                let in_catalog: Option<i64> = tx
                    .query_row(
                        "SELECT 1 FROM bot_skill_catalog WHERE bot_id = ?1 AND skill_id = ?2 LIMIT 1",
                        params![bid, safe_skill_id],
                        |r| r.get(0),
                    )
                    .optional()?;
                if in_pins.is_none() && in_catalog.is_none() {
                    return Err(DbError::NotFound {
                        code: "skill_not_found",
                        message: format!("Skill {safe_skill_id} is not pinned for bot {bid}"),
                    });
                }

                tx.execute(
                    "DELETE FROM bot_skill_script_approvals WHERE bot_id = ?1 AND skill_id = ?2",
                    params![bid, safe_skill_id],
                )?;
                tx.execute(
                    "DELETE FROM bot_skill_catalog WHERE bot_id = ?1 AND skill_id = ?2",
                    params![bid, safe_skill_id],
                )?;
                tx.execute(
                    "DELETE FROM bot_skills WHERE bot_id = ?1 AND skill_id = ?2",
                    params![bid, safe_skill_id],
                )?;
                tx.execute(
                    "UPDATE bots SET policy_epoch = policy_epoch + 1, updated_at = ?2 WHERE bot_id = ?1",
                    params![bid, now],
                )?;
                tx.execute(
                    "UPDATE bot_approvals SET status = 'void' WHERE bot_id = ?1 AND status IN ('pending', 'approved')",
                    [&bid],
                )?;
                append_event_on_conn(
                    tx,
                    None,
                    "bot.skill.unpinned",
                    &json!({
                        "botId": bid,
                        "skillId": safe_skill_id,
                    }),
                )?;
                if let Some(ref root_dir) = data_dir {
                    let bot_skills_dir = root_dir.join("bots").join(&bid).join("skills");
                    if let Ok(meta) = fs::symlink_metadata(&bot_skills_dir)
                        && !meta.file_type().is_symlink()
                        && meta.file_type().is_dir()
                        && let Ok(canon_skills_root) = fs::canonicalize(&bot_skills_dir)
                    {
                        let target = canon_skills_root.join(&safe_skill_id);
                        if target.starts_with(&canon_skills_root)
                            && let Ok(target_meta) = fs::symlink_metadata(&target)
                            && !target_meta.file_type().is_symlink()
                            && target_meta.file_type().is_dir()
                        {
                            let trash = canon_skills_root
                                .join(format!(".trash-{safe_skill_id}-{}", new_uuid()));
                            fs::rename(&target, &trash)?;
                            moved_trash = Some((target, trash));
                        }
                    }
                }
                Ok(bid)
            });
            match tx_res {
                Ok(bid) => Ok((bid, moved_trash.map(|(_, trash)| trash))),
                Err(err) => {
                    if let Some((target, trash)) = moved_trash {
                        let _ = fs::rename(&trash, &target);
                    }
                    Err(err)
                }
            }
        })?;

        if let Some(trash) = trash_dir {
            let _ = remove_tree_safe(&trash);
        }

        Ok(json!({
            "ok": true,
            "botId": resolved_bot_id,
            "skillId": safe_skill_id,
            "unpinned": true,
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn test_db() -> (PathBuf, DeskDb) {
        let root = std::env::temp_dir().join(format!("af-db-skills-tone-{}", new_uuid()));
        let data_dir = root.join("data");
        fs::create_dir_all(&data_dir).expect("data dir");
        let migrations = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src/migrations");
        let db = DeskDb::open(&data_dir.join("desk.sqlite"), Some(&migrations)).expect("db");
        (root, db)
    }

    #[test]
    fn g4_import_skill_tree_and_unpin_cleans_db_and_disk() {
        let (root, db) = test_db();
        let bots_root = root.join("data").join("bots");
        let bot = db
            .create_bot(&json!({ "displayName": "Skill Bot", "role": "researcher" }))
            .expect("create bot");
        let bot_id = bot["botId"].as_str().expect("botId").to_string();

        let skill_md = b"---\nname: zip-brief\ndescription: Summarize releases\n---\n\n# Zip Brief\nRun step by step.\n";
        let imported = db
            .install_imported_bot_skill(
                &bot_id,
                &bots_root,
                ImportBotSkillInput {
                    skill_id: "zip-brief".to_string(),
                    name: "zip-brief".to_string(),
                    description: "Summarize releases".to_string(),
                    triggers: vec!["/skill:zip-brief".to_string()],
                    allowed_tools: vec!["Read".to_string()],
                    version: Some("1.0.0".to_string()),
                    instructions_bytes: skill_md.len() as i64,
                    files: vec![
                        ImportBotSkillFile {
                            rel_path: "SKILL.md".to_string(),
                            bytes: skill_md.to_vec(),
                        },
                        ImportBotSkillFile {
                            rel_path: "references/notes.md".to_string(),
                            bytes: b"Ref note".to_vec(),
                        },
                    ],
                },
            )
            .expect("install imported skill");
        assert_eq!(imported["skillId"], "zip-brief");
        assert_eq!(imported["origin"], "imported");
        assert!(
            bots_root
                .join(&bot_id)
                .join("skills/zip-brief/SKILL.md")
                .is_file()
        );

        let v1_tree = imported["treeSha256"]
            .as_str()
            .expect("v1 tree")
            .to_string();
        let resolved = db
            .resolve_pinned_bot_skill_for_turn(&bot_id, &bots_root, "zip-brief")
            .expect("resolve pinned imported skill");
        assert_eq!(resolved.skill_id, "zip-brief");
        assert!(resolved.instructions_md.contains("Zip Brief"));

        let v2_skill_md =
            b"---\nname: zip-brief\ndescription: Replacement v2\n---\n\n# Zip Brief V2\n";
        let v2_input = ImportBotSkillInput {
            skill_id: "zip-brief".to_string(),
            name: "zip-brief".to_string(),
            description: "Replacement v2".to_string(),
            triggers: vec!["/skill:zip-brief".to_string()],
            allowed_tools: vec![],
            version: Some("2.0.0".to_string()),
            instructions_bytes: v2_skill_md.len() as i64,
            files: vec![ImportBotSkillFile {
                rel_path: "SKILL.md".to_string(),
                bytes: v2_skill_md.to_vec(),
            }],
        };

        db.with_conn(|conn| {
            conn.execute(
                "INSERT OR REPLACE INTO desk_flags (key, value, updated_at) VALUES ('estop', 'true', 1)",
                [],
            )?;
            Ok(())
        })
        .expect("set estop");
        assert!(
            db.install_imported_bot_skill(&bot_id, &bots_root, v2_input.clone())
                .is_err()
        );
        db.with_conn(|conn| {
            conn.execute("DELETE FROM desk_flags WHERE key = 'estop'", [])?;
            Ok(())
        })
        .expect("clear estop");

        let disk_md = fs::read(bots_root.join(&bot_id).join("skills/zip-brief/SKILL.md"))
            .expect("active v1 SKILL.md readable after estop reject");
        assert_eq!(disk_md.as_slice(), skill_md);
        let after_estop = db
            .resolve_pinned_bot_skill_for_turn(&bot_id, &bots_root, "zip-brief")
            .expect("resolve after estop reject");
        assert_eq!(after_estop.tree_sha256, v1_tree);

        db.with_conn(|conn| {
            conn.execute(
                "UPDATE bot_skill_catalog SET tree_sha256 = '0000000000000000000000000000000000000000000000000000000000000000' WHERE bot_id = ?1 AND skill_id = 'zip-brief'",
                [&bot_id],
            )?;
            Ok(())
        })
        .expect("simulate catalog conflict");
        assert!(
            db.install_imported_bot_skill(&bot_id, &bots_root, v2_input)
                .is_err()
        );
        db.with_conn(|conn| {
            conn.execute(
                "UPDATE bot_skill_catalog SET tree_sha256 = ?2 WHERE bot_id = ?1 AND skill_id = 'zip-brief'",
                params![bot_id, v1_tree],
            )?;
            Ok(())
        })
        .expect("restore catalog tree_sha256");
        let disk_md_after_pin_err =
            fs::read(bots_root.join(&bot_id).join("skills/zip-brief/SKILL.md"))
                .expect("active v1 SKILL.md readable after pin rejection");
        assert_eq!(disk_md_after_pin_err.as_slice(), skill_md);
        assert!(
            bots_root
                .join(&bot_id)
                .join("skills/zip-brief/references/notes.md")
                .is_file()
        );
        let after_pin_err = db
            .resolve_pinned_bot_skill_for_turn(&bot_id, &bots_root, "zip-brief")
            .expect("resolve after post-swap pin rejection");
        assert_eq!(after_pin_err.tree_sha256, v1_tree);

        let unpinned = db
            .unpin_bot_skill(&bot_id, "zip-brief")
            .expect("unpin skill");
        assert_eq!(unpinned["unpinned"], true);
        assert!(db.list_bot_skills(&bot_id).expect("list").is_empty());
        assert!(!bots_root.join(&bot_id).join("skills/zip-brief").exists());
        assert!(db.unpin_bot_skill(&bot_id, "zip-brief").is_err());

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn g1_tone_file_persists_validates_merges_and_removes() {
        let (root, db) = test_db();
        let bot = db
            .create_bot(&json!({
                "displayName": "Tone Bot",
                "role": "assistant",
                "instructionsMd": "Always cite sources."
            }))
            .expect("create bot");
        let bot_id = bot["botId"].as_str().expect("botId").to_string();

        assert!(db.set_bot_tone_file(&bot_id, "../bad.md", "hi").is_err());
        assert!(db.set_bot_tone_file(&bot_id, "tone.sh", "echo hi").is_err());
        assert!(db.set_bot_tone_file(&bot_id, "tone.md", "   ").is_err());
        assert!(
            db.set_bot_tone_file(&bot_id, "tone.md", "token: ghp_1234567890abcdef1234567890")
                .is_err()
        );

        let saved = db
            .set_bot_tone_file(&bot_id, "formal-ko.md", "항상 정중한 존댓말로 답합니다.")
            .expect("save tone");
        assert_eq!(saved.file_name, "formal-ko.md");

        let detail = db.get_bot_detail_payload(&bot_id).expect("detail");
        assert_eq!(detail["toneFile"]["fileName"], "formal-ko.md");
        assert_eq!(
            db.get_bot_instructions_md(&bot_id)
                .expect("raw instructions")
                .as_deref(),
            Some("Always cite sources.")
        );

        let effective = db
            .get_bot_effective_instructions_md(&bot_id)
            .expect("effective")
            .expect("merged");
        assert!(effective.contains("Always cite sources."));
        assert!(effective.contains("[Bot Tone (formal-ko.md)]"));
        assert!(effective.contains("항상 정중한 존댓말로 답합니다."));

        assert!(db.delete_bot_tone_file(&bot_id).expect("delete tone"));
        assert!(!db.delete_bot_tone_file(&bot_id).expect("idempotent delete"));
        assert_eq!(
            db.get_bot_effective_instructions_md(&bot_id)
                .expect("effective after delete")
                .as_deref(),
            Some("Always cite sources.")
        );

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn g4_archived_bot_rejects_skill_mutations_and_concurrent_imports_stay_consistent() {
        let (root, db) = test_db();
        let bots_root = root.join("data").join("bots");
        let bot = db
            .create_bot(&json!({ "displayName": "Race Bot", "role": "researcher" }))
            .expect("create bot");
        let bot_id = bot["botId"].as_str().expect("botId").to_string();

        let make_input = |tag: &str| {
            let body =
                format!("---\nname: race-skill\ndescription: Version {tag}\n---\n\n# Race {tag}\n");
            let bytes = body.into_bytes();
            ImportBotSkillInput {
                skill_id: "race-skill".to_string(),
                name: "race-skill".to_string(),
                description: format!("Version {tag}"),
                triggers: vec!["/skill:race-skill".to_string()],
                allowed_tools: vec![],
                version: Some(tag.to_string()),
                instructions_bytes: bytes.len() as i64,
                files: vec![ImportBotSkillFile {
                    rel_path: "SKILL.md".to_string(),
                    bytes,
                }],
            }
        };

        let a = make_input("1.0.0");
        let b = make_input("2.0.0");
        std::thread::scope(|s| {
            let db1 = db.clone();
            let r1 = bots_root.clone();
            let id1 = bot_id.clone();
            let t1 = s.spawn(move || db1.install_imported_bot_skill(&id1, &r1, a));

            let db2 = db.clone();
            let r2 = bots_root.clone();
            let id2 = bot_id.clone();
            let t2 = s.spawn(move || db2.install_imported_bot_skill(&id2, &r2, b));

            t1.join().expect("join 1").expect("import 1");
            t2.join().expect("join 2").expect("import 2");
        });

        let skills_dir = bots_root.join(&bot_id).join("skills");
        let dest_dir = skills_dir.join("race-skill");
        let (disk_tree, _) = compute_skill_tree_sha256(&dest_dir).expect("compute disk tree");
        let db_skills = db.list_bot_skills(&bot_id).expect("list skills");
        let db_tree = db_skills
            .iter()
            .find(|s| s["skillId"] == "race-skill")
            .and_then(|s| s["treeSha256"].as_str())
            .expect("db tree");
        assert_eq!(db_tree, disk_tree);
        for entry in fs::read_dir(&skills_dir).expect("read skills dir") {
            let name = entry
                .expect("entry")
                .file_name()
                .to_string_lossy()
                .to_string();
            assert!(!name.starts_with('.'), "leftover temp dir: {name}");
        }

        db.archive_bot(&bot_id).expect("archive bot");

        assert!(matches!(
            db.install_imported_bot_skill(&bot_id, &bots_root, make_input("3.0.0")),
            Err(DbError::Conflict {
                code: "bot_archived",
                ..
            })
        ));
        assert!(matches!(
            db.pin_bot_skill(PinBotSkillInput {
                bot_id: &bot_id,
                skill_id: "race-skill",
                git_commit: IMPORTED_SKILL_GIT_COMMIT,
                tree_sha256: &disk_tree,
                name: "race-skill",
                description: "Version 3",
                triggers: &[],
                allowed_tools: &[],
                version: Some("3.0.0"),
                manifest: &json!([]),
                instructions_bytes: 32,
                origin: "imported",
            }),
            Err(DbError::Conflict {
                code: "bot_archived",
                ..
            })
        ));
        assert!(matches!(
            db.unpin_bot_skill(&bot_id, "race-skill"),
            Err(DbError::Conflict {
                code: "bot_archived",
                ..
            })
        ));

        let _ = fs::remove_dir_all(&root);
    }
}
