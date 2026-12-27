use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::BotsDb;
use crate::read_bots::get_bot_on_conn;
use af_desk_db_core::{DbError, append_event_on_conn, new_uuid, now_iso, with_write_tx};

pub const KNOWLEDGE_ACCESS_NONE: &str = "none";
pub const KNOWLEDGE_ACCESS_READ_ONLY: &str = "read_only";
pub const KNOWLEDGE_ACCESS_READ_WRITE: &str = "read_write";

pub const ERR_INVALID_KNOWLEDGE_FOLDER: &str = "invalid_knowledge_folder";
pub const ERR_INVALID_KNOWLEDGE_FOLDER_ACCESS: &str = "invalid_knowledge_folder_access";
pub const ERR_KNOWLEDGE_FOLDER_NOT_FOUND: &str = "knowledge_folder_not_found";
pub const ERR_KNOWLEDGE_FOLDER_CONFLICT: &str = "knowledge_folder_conflict";

const MAX_LABEL_LEN: usize = 120;
const MAX_FOLDER_ID_LEN: usize = 128;
const MAX_ALLOWED_SUBPATHS: usize = 32;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KnowledgeFolderBindingRecord {
    pub folder_id: String,
    pub bot_id: String,
    pub access: String,
    pub allowed_subpaths: Vec<String>,
    #[serde(skip_serializing, default)]
    pub allowed_subpaths_invalid: bool,
    pub owner_confirmed: bool,
    pub updated_at: String,
    #[serde(skip_serializing, default)]
    pub updated_by_actor: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KnowledgeFolderRecord {
    pub folder_id: String,
    pub label: String,
    pub root_path: String,
    pub default_access: String,
    pub owner_confirmed: bool,
    pub created_at: String,
    pub updated_at: String,
    #[serde(skip_serializing, default)]
    pub created_by_actor: String,
    pub bindings: Vec<KnowledgeFolderBindingRecord>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BotKnowledgeFolderView {
    pub bot_id: String,
    pub folder_id: String,
    pub label: String,
    pub root_path: String,
    pub default_access: String,
    pub effective_access: String,
    pub explicitly_bound: bool,
    pub allowed_subpaths: Vec<String>,
    #[serde(skip_serializing, default)]
    pub allowed_subpaths_invalid: bool,
    pub owner_confirmed: bool,
    pub updated_at: String,
}

#[derive(Debug, Clone, Copy)]
pub struct CreateKnowledgeFolderInput<'a> {
    pub label: &'a str,
    pub root_path: &'a str,
    pub default_access: &'a str,
    pub owner_confirmed: bool,
    pub actor: &'a str,
}

#[derive(Debug, Clone, Copy)]
pub struct UpdateKnowledgeFolderInput<'a> {
    pub folder_id: &'a str,
    pub label: Option<&'a str>,
    pub default_access: Option<&'a str>,
    pub owner_confirmed: bool,
    pub actor: &'a str,
}

#[derive(Debug, Clone, Copy)]
pub struct UpsertKnowledgeFolderBindingInput<'a> {
    pub folder_id: &'a str,
    pub bot_id: &'a str,
    pub access: &'a str,
    pub allowed_subpaths: &'a [String],
    pub owner_confirmed: bool,
    pub actor: &'a str,
}

#[derive(Debug, Clone, Copy)]
pub struct RecordKnowledgeFolderWriteEventInput<'a> {
    pub folder_id: &'a str,
    pub bot_id: &'a str,
    pub rel_path: &'a str,
    pub mode: &'a str,
    pub byte_len: usize,
    pub sha256: &'a str,
    pub actor: &'a str,
}

pub fn is_valid_knowledge_folder_id(raw: &str) -> bool {
    !raw.is_empty()
        && raw.len() <= MAX_FOLDER_ID_LEN
        && raw
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
}

pub fn is_valid_default_access(raw: &str) -> bool {
    matches!(raw, KNOWLEDGE_ACCESS_NONE | KNOWLEDGE_ACCESS_READ_ONLY)
}

pub fn is_valid_binding_access(raw: &str) -> bool {
    matches!(
        raw,
        KNOWLEDGE_ACCESS_NONE | KNOWLEDGE_ACCESS_READ_ONLY | KNOWLEDGE_ACCESS_READ_WRITE
    )
}

fn invalid_folder(message: impl Into<String>) -> DbError {
    DbError::InvalidInput {
        code: ERR_INVALID_KNOWLEDGE_FOLDER,
        message: message.into(),
    }
}

fn invalid_access(message: impl Into<String>) -> DbError {
    DbError::InvalidInput {
        code: ERR_INVALID_KNOWLEDGE_FOLDER_ACCESS,
        message: message.into(),
    }
}

fn folder_not_found(folder_id: &str) -> DbError {
    DbError::NotFound {
        code: ERR_KNOWLEDGE_FOLDER_NOT_FOUND,
        message: format!("Knowledge folder {folder_id} not found"),
    }
}

fn parse_allowed_subpaths(raw: &str) -> (Vec<String>, bool) {
    match serde_json::from_str::<Vec<String>>(raw) {
        Ok(paths) => (paths, false),
        Err(_) => (Vec::new(), true),
    }
}

fn resolve_canonical_bot_id(conn: &Connection, bot_id_or_slug: &str) -> Result<String, DbError> {
    let bot = get_bot_on_conn(conn, bot_id_or_slug)?;
    bot.get("botId")
        .and_then(serde_json::Value::as_str)
        .map(str::trim)
        .filter(|id| !id.is_empty())
        .map(ToString::to_string)
        .ok_or_else(|| DbError::NotFound {
            code: "bot_not_found",
            message: format!("Bot {bot_id_or_slug} not found"),
        })
}

fn validate_label(raw: &str) -> Result<String, DbError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(invalid_folder("Folder label must be non-empty."));
    }
    if trimmed.chars().count() > MAX_LABEL_LEN {
        return Err(invalid_folder(format!(
            "Folder label must be at most {MAX_LABEL_LEN} characters."
        )));
    }
    if trimmed.chars().any(char::is_control) {
        return Err(invalid_folder(
            "Folder label must not contain control characters.",
        ));
    }
    Ok(trimmed.to_string())
}

fn validate_subpaths(subpaths: &[String]) -> Result<String, DbError> {
    if subpaths.len() > MAX_ALLOWED_SUBPATHS {
        return Err(invalid_folder(format!(
            "allowedSubpaths may contain at most {MAX_ALLOWED_SUBPATHS} entries."
        )));
    }
    serde_json::to_string(subpaths).map_err(|err| invalid_folder(err.to_string()))
}

fn load_bindings_for_folder(
    conn: &Connection,
    folder_id: &str,
) -> Result<Vec<KnowledgeFolderBindingRecord>, DbError> {
    let mut stmt = conn.prepare(
        "SELECT folder_id, bot_id, access, allowed_subpaths_json, owner_confirmed, updated_by_actor, updated_at \
         FROM bot_knowledge_folder_bindings \
         WHERE folder_id = ?1 \
         ORDER BY bot_id ASC",
    )?;
    let rows = stmt.query_map([folder_id], |row| {
        let subpaths_json: String = row.get(3)?;
        let owner_confirmed: i64 = row.get(4)?;
        let (allowed_subpaths, allowed_subpaths_invalid) = parse_allowed_subpaths(&subpaths_json);
        Ok(KnowledgeFolderBindingRecord {
            folder_id: row.get(0)?,
            bot_id: row.get(1)?,
            access: row.get(2)?,
            allowed_subpaths,
            allowed_subpaths_invalid,
            owner_confirmed: owner_confirmed != 0,
            updated_by_actor: row.get(5)?,
            updated_at: row.get(6)?,
        })
    })?;
    Ok(rows.collect::<Result<Vec<_>, _>>()?)
}

fn get_folder_on_conn(
    conn: &Connection,
    folder_id: &str,
) -> Result<KnowledgeFolderRecord, DbError> {
    let row = conn
        .query_row(
            "SELECT folder_id, label, root_path, default_access, owner_confirmed, created_by_actor, created_at, updated_at \
             FROM bot_knowledge_folders \
             WHERE folder_id = ?1",
            [folder_id],
            |row| {
                let owner_confirmed: i64 = row.get(4)?;
                Ok(KnowledgeFolderRecord {
                    folder_id: row.get(0)?,
                    label: row.get(1)?,
                    root_path: row.get(2)?,
                    default_access: row.get(3)?,
                    owner_confirmed: owner_confirmed != 0,
                    created_by_actor: row.get(5)?,
                    created_at: row.get(6)?,
                    updated_at: row.get(7)?,
                    bindings: Vec::new(),
                })
            },
        )
        .optional()?
        .ok_or_else(|| folder_not_found(folder_id))?;
    let bindings = load_bindings_for_folder(conn, folder_id)?;
    Ok(KnowledgeFolderRecord { bindings, ..row })
}

fn effective_view_for_bot(
    bot_id: &str,
    folder: &KnowledgeFolderRecord,
    binding: Option<&KnowledgeFolderBindingRecord>,
) -> BotKnowledgeFolderView {
    match binding {
        Some(binding) => {
            let effective_access = if binding.allowed_subpaths_invalid
                || (binding.access == KNOWLEDGE_ACCESS_READ_WRITE && !binding.owner_confirmed)
            {
                KNOWLEDGE_ACCESS_NONE.to_string()
            } else {
                binding.access.clone()
            };
            BotKnowledgeFolderView {
                bot_id: bot_id.to_string(),
                folder_id: folder.folder_id.clone(),
                label: folder.label.clone(),
                root_path: folder.root_path.clone(),
                default_access: folder.default_access.clone(),
                effective_access,
                explicitly_bound: true,
                allowed_subpaths: binding.allowed_subpaths.clone(),
                allowed_subpaths_invalid: binding.allowed_subpaths_invalid,
                owner_confirmed: binding.owner_confirmed,
                updated_at: binding.updated_at.clone(),
            }
        }
        None => {
            let effective_access = if folder.default_access == KNOWLEDGE_ACCESS_READ_ONLY {
                KNOWLEDGE_ACCESS_READ_ONLY.to_string()
            } else {
                KNOWLEDGE_ACCESS_NONE.to_string()
            };
            BotKnowledgeFolderView {
                bot_id: bot_id.to_string(),
                folder_id: folder.folder_id.clone(),
                label: folder.label.clone(),
                root_path: folder.root_path.clone(),
                default_access: folder.default_access.clone(),
                effective_access,
                explicitly_bound: false,
                allowed_subpaths: Vec::new(),
                allowed_subpaths_invalid: false,
                owner_confirmed: folder.owner_confirmed,
                updated_at: folder.updated_at.clone(),
            }
        }
    }
}

fn list_knowledge_folders_on_conn(
    conn: &Connection,
) -> Result<Vec<KnowledgeFolderRecord>, DbError> {
    let mut stmt = conn.prepare(
        "SELECT folder_id, label, root_path, default_access, owner_confirmed, created_by_actor, created_at, updated_at \
         FROM bot_knowledge_folders \
         ORDER BY created_at ASC, folder_id ASC",
    )?;
    let rows = stmt
        .query_map([], |row| {
            let owner_confirmed: i64 = row.get(4)?;
            Ok(KnowledgeFolderRecord {
                folder_id: row.get(0)?,
                label: row.get(1)?,
                root_path: row.get(2)?,
                default_access: row.get(3)?,
                owner_confirmed: owner_confirmed != 0,
                created_by_actor: row.get(5)?,
                created_at: row.get(6)?,
                updated_at: row.get(7)?,
                bindings: Vec::new(),
            })
        })?
        .collect::<Result<Vec<_>, _>>()?;
    let mut out = Vec::with_capacity(rows.len());
    for mut row in rows {
        row.bindings = load_bindings_for_folder(conn, &row.folder_id)?;
        out.push(row);
    }
    Ok(out)
}

impl BotsDb<'_> {
    pub fn list_knowledge_folders(&self) -> Result<Vec<KnowledgeFolderRecord>, DbError> {
        self.with_conn(list_knowledge_folders_on_conn)
    }

    pub fn get_knowledge_folder(&self, folder_id: &str) -> Result<KnowledgeFolderRecord, DbError> {
        if !is_valid_knowledge_folder_id(folder_id) {
            return Err(invalid_folder("Invalid knowledge folder id."));
        }
        self.with_conn(|conn| get_folder_on_conn(conn, folder_id))
    }

    pub fn create_knowledge_folder(
        &self,
        input: CreateKnowledgeFolderInput<'_>,
    ) -> Result<KnowledgeFolderRecord, DbError> {
        let label = validate_label(input.label)?;
        if input.root_path.trim().is_empty() {
            return Err(invalid_folder("rootPath must be non-empty."));
        }
        if !is_valid_default_access(input.default_access) {
            return Err(invalid_access(
                "defaultAccess must be 'none' or 'read_only'. Write access must be granted per bot.",
            ));
        }
        if !input.owner_confirmed {
            return Err(DbError::Forbidden {
                code: "owner_confirmation_required",
                message: "Registering a shared knowledge folder requires confirmedByOwner: true."
                    .to_string(),
            });
        }
        let folder_id = format!("kf_{}", new_uuid());
        let now = now_iso();
        let owner_int = i64::from(input.owner_confirmed);
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let duplicate: Option<String> = tx
                    .query_row(
                        "SELECT folder_id FROM bot_knowledge_folders WHERE root_path = ?1",
                        [input.root_path],
                        |row| row.get(0),
                    )
                    .optional()?;
                if duplicate.is_some() {
                    return Err(DbError::Conflict {
                        code: ERR_KNOWLEDGE_FOLDER_CONFLICT,
                        message: "This knowledge folder path is already registered.".to_string(),
                    });
                }
                tx.execute(
                    "INSERT INTO bot_knowledge_folders \
                     (folder_id, label, root_path, default_access, owner_confirmed, created_by_actor, created_at, updated_at) \
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                    params![
                        folder_id,
                        label,
                        input.root_path,
                        input.default_access,
                        owner_int,
                        input.actor,
                        now,
                        now
                    ],
                )?;
                append_event_on_conn(
                    tx,
                    None,
                    "bot.knowledge_folder.created",
                    &json!({
                        "folderId": folder_id,
                        "label": label,
                        "defaultAccess": input.default_access,
                        "actor": input.actor,
                    }),
                )?;
                get_folder_on_conn(tx, &folder_id)
            })
        })
    }

    pub fn update_knowledge_folder(
        &self,
        input: UpdateKnowledgeFolderInput<'_>,
    ) -> Result<KnowledgeFolderRecord, DbError> {
        if !is_valid_knowledge_folder_id(input.folder_id) {
            return Err(invalid_folder("Invalid knowledge folder id."));
        }
        if !input.owner_confirmed {
            return Err(DbError::Forbidden {
                code: "owner_confirmation_required",
                message: "Updating a shared knowledge folder requires confirmedByOwner: true."
                    .to_string(),
            });
        }
        let next_label = input.label.map(validate_label).transpose()?;
        if let Some(default_access) = input.default_access
            && !is_valid_default_access(default_access)
        {
            return Err(invalid_access(
                "defaultAccess must be 'none' or 'read_only'. Write access must be granted per bot.",
            ));
        }
        let now = now_iso();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let current = get_folder_on_conn(tx, input.folder_id)?;
                let label = next_label.unwrap_or(current.label);
                let default_access = input
                    .default_access
                    .map(ToString::to_string)
                    .unwrap_or(current.default_access);
                tx.execute(
                    "UPDATE bot_knowledge_folders \
                     SET label = ?1, default_access = ?2, owner_confirmed = 1, updated_at = ?3 \
                     WHERE folder_id = ?4",
                    params![label, default_access, now, input.folder_id],
                )?;
                append_event_on_conn(
                    tx,
                    None,
                    "bot.knowledge_folder.updated",
                    &json!({
                        "folderId": input.folder_id,
                        "label": label,
                        "defaultAccess": default_access,
                        "actor": input.actor,
                    }),
                )?;
                get_folder_on_conn(tx, input.folder_id)
            })
        })
    }

    pub fn delete_knowledge_folder(
        &self,
        folder_id: &str,
        owner_confirmed: bool,
        actor: &str,
    ) -> Result<(), DbError> {
        if !is_valid_knowledge_folder_id(folder_id) {
            return Err(invalid_folder("Invalid knowledge folder id."));
        }
        if !owner_confirmed {
            return Err(DbError::Forbidden {
                code: "owner_confirmation_required",
                message: "Deleting a shared knowledge folder requires confirmedByOwner: true."
                    .to_string(),
            });
        }
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let deleted = tx.execute(
                    "DELETE FROM bot_knowledge_folders WHERE folder_id = ?1",
                    [folder_id],
                )?;
                if deleted == 0 {
                    return Err(folder_not_found(folder_id));
                }
                append_event_on_conn(
                    tx,
                    None,
                    "bot.knowledge_folder.deleted",
                    &json!({
                        "folderId": folder_id,
                        "actor": actor,
                    }),
                )?;
                Ok(())
            })
        })
    }

    pub fn upsert_knowledge_folder_binding(
        &self,
        input: UpsertKnowledgeFolderBindingInput<'_>,
    ) -> Result<KnowledgeFolderBindingRecord, DbError> {
        if !is_valid_knowledge_folder_id(input.folder_id) {
            return Err(invalid_folder("Invalid knowledge folder id."));
        }
        if !is_valid_binding_access(input.access) {
            return Err(invalid_access(
                "access must be 'none', 'read_only', or 'read_write'.",
            ));
        }
        if !input.owner_confirmed {
            return Err(DbError::Forbidden {
                code: "owner_confirmation_required",
                message: "Changing a bot knowledge folder binding requires confirmedByOwner: true."
                    .to_string(),
            });
        }
        let subpaths_json = validate_subpaths(input.allowed_subpaths)?;
        let now = now_iso();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let _ = get_folder_on_conn(tx, input.folder_id)?;
                let canonical_bot_id = resolve_canonical_bot_id(tx, input.bot_id)?;
                tx.execute(
                    "INSERT INTO bot_knowledge_folder_bindings \
                     (folder_id, bot_id, access, allowed_subpaths_json, owner_confirmed, updated_by_actor, updated_at) \
                     VALUES (?1, ?2, ?3, ?4, 1, ?5, ?6) \
                     ON CONFLICT(folder_id, bot_id) DO UPDATE SET \
                         access = excluded.access, \
                         allowed_subpaths_json = excluded.allowed_subpaths_json, \
                         owner_confirmed = 1, \
                         updated_by_actor = excluded.updated_by_actor, \
                         updated_at = excluded.updated_at",
                    params![
                        input.folder_id,
                        canonical_bot_id,
                        input.access,
                        subpaths_json,
                        input.actor,
                        now
                    ],
                )?;
                append_event_on_conn(
                    tx,
                    None,
                    "bot.knowledge_folder.binding_updated",
                    &json!({
                        "folderId": input.folder_id,
                        "botId": canonical_bot_id,
                        "access": input.access,
                        "allowedSubpaths": input.allowed_subpaths,
                        "actor": input.actor,
                    }),
                )?;
                Ok(KnowledgeFolderBindingRecord {
                    folder_id: input.folder_id.to_string(),
                    bot_id: canonical_bot_id,
                    access: input.access.to_string(),
                    allowed_subpaths: input.allowed_subpaths.to_vec(),
                    allowed_subpaths_invalid: false,
                    owner_confirmed: true,
                    updated_by_actor: input.actor.to_string(),
                    updated_at: now,
                })
            })
        })
    }

    pub fn delete_knowledge_folder_binding(
        &self,
        folder_id: &str,
        bot_id: &str,
        owner_confirmed: bool,
        actor: &str,
    ) -> Result<String, DbError> {
        if !is_valid_knowledge_folder_id(folder_id) {
            return Err(invalid_folder("Invalid knowledge folder id."));
        }
        if !owner_confirmed {
            return Err(DbError::Forbidden {
                code: "owner_confirmation_required",
                message: "Removing a bot knowledge folder binding requires confirmedByOwner: true."
                    .to_string(),
            });
        }
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let _ = get_folder_on_conn(tx, folder_id)?;
                let canonical_bot_id = resolve_canonical_bot_id(tx, bot_id)?;
                let deleted = tx.execute(
                    "DELETE FROM bot_knowledge_folder_bindings WHERE folder_id = ?1 AND bot_id = ?2",
                    params![folder_id, canonical_bot_id],
                )?;
                if deleted == 0 {
                    return Err(DbError::NotFound {
                        code: "knowledge_folder_binding_not_found",
                        message: format!(
                            "No binding between bot {canonical_bot_id} and folder {folder_id}"
                        ),
                    });
                }
                append_event_on_conn(
                    tx,
                    None,
                    "bot.knowledge_folder.binding_deleted",
                    &json!({
                        "folderId": folder_id,
                        "botId": canonical_bot_id,
                        "actor": actor,
                    }),
                )?;
                Ok(canonical_bot_id)
            })
        })
    }

    pub fn list_bot_knowledge_folders(
        &self,
        bot_id: &str,
    ) -> Result<(String, Vec<BotKnowledgeFolderView>), DbError> {
        self.with_conn(|conn| {
            let canonical_bot_id = resolve_canonical_bot_id(conn, bot_id)?;
            let folders = list_knowledge_folders_on_conn(conn)?;
            let views = folders
                .iter()
                .filter_map(|folder| {
                    let binding = folder
                        .bindings
                        .iter()
                        .find(|b| b.bot_id == canonical_bot_id);
                    let view = effective_view_for_bot(&canonical_bot_id, folder, binding);
                    (view.explicitly_bound || view.effective_access != KNOWLEDGE_ACCESS_NONE)
                        .then_some(view)
                })
                .collect();
            Ok((canonical_bot_id, views))
        })
    }

    pub fn resolve_bot_knowledge_folder_access(
        &self,
        bot_id: &str,
        folder_id: &str,
    ) -> Result<BotKnowledgeFolderView, DbError> {
        if !is_valid_knowledge_folder_id(folder_id) {
            return Err(invalid_folder("Invalid knowledge folder id."));
        }
        self.with_conn(|conn| {
            let canonical_bot_id = resolve_canonical_bot_id(conn, bot_id)?;
            let folder = get_folder_on_conn(conn, folder_id)?;
            let binding = folder
                .bindings
                .iter()
                .find(|b| b.bot_id == canonical_bot_id);
            Ok(effective_view_for_bot(&canonical_bot_id, &folder, binding))
        })
    }

    pub fn record_knowledge_folder_write_event(
        &self,
        input: RecordKnowledgeFolderWriteEventInput<'_>,
    ) -> Result<(), DbError> {
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let canonical_bot_id = resolve_canonical_bot_id(tx, input.bot_id)?;
                append_event_on_conn(
                    tx,
                    None,
                    "bot.knowledge_folder.note_written",
                    &json!({
                        "folderId": input.folder_id,
                        "botId": canonical_bot_id,
                        "path": input.rel_path,
                        "mode": input.mode,
                        "byteLen": input.byte_len,
                        "version": input.sha256,
                        "actor": input.actor,
                    }),
                )?;
                Ok(())
            })
        })
    }
}
