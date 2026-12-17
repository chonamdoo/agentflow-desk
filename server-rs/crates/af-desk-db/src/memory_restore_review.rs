use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use af_redact::{redact_sensitive_text_untruncated, truncate_preview};
use rusqlite::{Connection, OpenFlags, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::migrate::{DbError, DeskDb};
use crate::write::{append_event_on_conn, now_millis, with_write_tx};
use crate::write_bots::{
    MEMORY_MAX_ACTIVE_PER_BOT, bump_memory_generation_on_conn, inspect_text_clean,
    validate_memory_body, validate_memory_title,
};

pub const MAX_UNFORGET_ITEMS: usize = 64;
pub const MEMORY_RESTORE_PREVIEW_TITLE_CHARS: usize = 80;
pub const MEMORY_RESTORE_PREVIEW_BODY_CHARS: usize = 160;
pub const ERR_INVALID_UNFORGET_REQUEST: &str = "invalid_unforget_request";
pub const ERR_UNFORGET_NOT_ELIGIBLE: &str = "unforget_not_eligible";
pub const ERR_BACKUP_MEMORY_UNREADABLE: &str = "backup_memory_unreadable";

const BACKUP_NOTE_COLUMNS: &[&str] = &[
    "bot_id",
    "note_id",
    "rev",
    "title",
    "body",
    "body_sha256",
    "provenance",
    "status",
    "source_run_id",
    "source_taint",
    "source_ref",
    "scope_ref",
    "pinned",
    "priority",
    "expires_at",
    "created_at",
    "updated_at",
    "expiry_notice_emitted",
];

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UnforgetItemRef {
    pub bot_id: String,
    pub note_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MemoryRestorePreviewItem {
    pub bot_id: String,
    pub note_id: String,
    pub backup_rev: i64,
    pub tombstone_rev: i64,
    pub forgotten_at: i64,
    pub status: String,
    pub provenance: String,
    pub title_preview: String,
    pub body_preview: String,
    pub body_sha256: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MemoryRestorePreview {
    pub items: Vec<MemoryRestorePreviewItem>,
    pub default_action: &'static str,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UnforgottenNote {
    pub bot_id: String,
    pub note_id: String,
    pub rev: i64,
    pub cleared_tombstone_rev: i64,
    pub memory_generation: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UnforgetResult {
    pub restored: Vec<UnforgottenNote>,
    pub kept_forgotten: usize,
}

#[derive(Debug, Clone)]
struct BackupNoteRow {
    rev: i64,
    title: String,
    body: String,
    body_sha256: String,
    provenance: String,
    status: String,
    source_run_id: Option<String>,
    source_taint: i64,
    source_ref: Option<String>,
    scope_ref: Option<String>,
    pinned: i64,
    priority: i64,
    expires_at: Option<i64>,
    created_at: i64,
    expiry_notice_emitted: i64,
}

fn scrub_preview(raw: &str, max_chars: usize) -> String {
    truncate_preview(&redact_sensitive_text_untruncated(raw), max_chars)
}

fn backup_memory_err(message: String) -> DbError {
    DbError::Conflict {
        code: ERR_BACKUP_MEMORY_UNREADABLE,
        message,
    }
}

fn open_backup_readonly(backup_path: &Path) -> Result<Connection, DbError> {
    let conn = Connection::open_with_flags(
        backup_path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .map_err(|err| backup_memory_err(format!("Failed to open backup read-only: {err}")))?;
    conn.execute_batch("PRAGMA query_only = ON; PRAGMA busy_timeout = 5000;")?;
    Ok(conn)
}

fn backup_has_note_columns(conn: &Connection) -> Result<bool, DbError> {
    let mut stmt = conn.prepare("PRAGMA table_info(\"p4_bot_memory_notes\")")?;
    let names: BTreeSet<String> = stmt
        .query_map([], |r| r.get::<_, String>(1))?
        .collect::<Result<_, _>>()?;
    Ok(BACKUP_NOTE_COLUMNS.iter().all(|col| names.contains(*col)))
}

fn read_backup_note(
    conn: &Connection,
    bot_id: &str,
    note_id: &str,
) -> Result<Option<BackupNoteRow>, DbError> {
    Ok(conn
        .query_row(
            "SELECT rev, title, body, body_sha256, provenance, status, source_run_id, \
             source_taint, source_ref, scope_ref, pinned, priority, expires_at, created_at, \
             expiry_notice_emitted \
             FROM p4_bot_memory_notes WHERE bot_id = ?1 AND note_id = ?2 LIMIT 1",
            params![bot_id, note_id],
            |r| {
                Ok(BackupNoteRow {
                    rev: r.get(0)?,
                    title: r.get(1)?,
                    body: r.get(2)?,
                    body_sha256: r.get(3)?,
                    provenance: r.get(4)?,
                    status: r.get(5)?,
                    source_run_id: r.get(6)?,
                    source_taint: r.get(7)?,
                    source_ref: r.get(8)?,
                    scope_ref: r.get(9)?,
                    pinned: r.get(10)?,
                    priority: r.get(11)?,
                    expires_at: r.get(12)?,
                    created_at: r.get(13)?,
                    expiry_notice_emitted: r.get(14)?,
                })
            },
        )
        .optional()?)
}

fn read_backup_notes_for(
    backup_path: &Path,
    keys: &[(String, String, i64, i64)],
) -> Result<BTreeMap<(String, String), BackupNoteRow>, DbError> {
    let conn = open_backup_readonly(backup_path)?;
    if !backup_has_note_columns(&conn)? {
        return Err(backup_memory_err(
            "Backup does not carry a readable memory note table".to_string(),
        ));
    }
    let mut out = BTreeMap::new();
    for (bot_id, note_id, _, _) in keys {
        if let Some(row) = read_backup_note(&conn, bot_id, note_id)? {
            out.insert((bot_id.clone(), note_id.clone()), row);
        }
    }
    Ok(out)
}

fn live_tombstones_without_note(
    conn: &Connection,
) -> Result<Vec<(String, String, i64, i64)>, DbError> {
    let mut stmt = conn.prepare(
        "SELECT t.bot_id, t.note_id, t.rev, t.forgotten_at \
         FROM bot_memory_tombstones t \
         INNER JOIN bots b ON b.bot_id = t.bot_id \
         WHERE NOT EXISTS ( \
             SELECT 1 FROM p4_bot_memory_notes n \
             WHERE n.bot_id = t.bot_id AND n.note_id = t.note_id \
         ) \
         ORDER BY t.bot_id ASC, t.note_id ASC",
    )?;
    let rows = stmt
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(rows)
}

fn normalize_allowlist(items: &[UnforgetItemRef]) -> Result<Vec<UnforgetItemRef>, DbError> {
    if items.is_empty() || items.len() > MAX_UNFORGET_ITEMS {
        return Err(DbError::InvalidInput {
            code: ERR_INVALID_UNFORGET_REQUEST,
            message: format!("items must list 1..={MAX_UNFORGET_ITEMS} explicit memory notes"),
        });
    }
    let mut set = BTreeSet::new();
    for item in items {
        let bot_id = item.bot_id.trim();
        let note_id = item.note_id.trim();
        if bot_id.is_empty()
            || note_id.is_empty()
            || bot_id.contains('\0')
            || note_id.contains('\0')
        {
            return Err(DbError::InvalidInput {
                code: ERR_INVALID_UNFORGET_REQUEST,
                message: "Each item needs a non-empty botId and noteId".to_string(),
            });
        }
        set.insert(UnforgetItemRef {
            bot_id: bot_id.to_string(),
            note_id: note_id.to_string(),
        });
    }
    Ok(set.into_iter().collect())
}

impl DeskDb {
    pub fn preview_forgotten_memory_in_backup(
        &self,
        backup_path: &Path,
    ) -> Result<MemoryRestorePreview, DbError> {
        let tombstones = self.with_conn(live_tombstones_without_note)?;
        let notes = read_backup_notes_for(backup_path, &tombstones)?;
        let items = tombstones
            .into_iter()
            .filter_map(|(bot_id, note_id, tombstone_rev, forgotten_at)| {
                let row = notes.get(&(bot_id.clone(), note_id.clone()))?;
                Some(MemoryRestorePreviewItem {
                    bot_id,
                    note_id,
                    backup_rev: row.rev,
                    tombstone_rev,
                    forgotten_at,
                    status: row.status.clone(),
                    provenance: row.provenance.clone(),
                    title_preview: scrub_preview(&row.title, MEMORY_RESTORE_PREVIEW_TITLE_CHARS),
                    body_preview: scrub_preview(&row.body, MEMORY_RESTORE_PREVIEW_BODY_CHARS),
                    body_sha256: row.body_sha256.clone(),
                })
            })
            .collect();
        Ok(MemoryRestorePreview {
            items,
            default_action: "keep_forgotten",
        })
    }

    pub fn unforget_memory_from_backup(
        &self,
        backup_path: &Path,
        allowlist: &[UnforgetItemRef],
    ) -> Result<UnforgetResult, DbError> {
        let selected = normalize_allowlist(allowlist)?;
        let keys: Vec<(String, String, i64, i64)> = selected
            .iter()
            .map(|i| (i.bot_id.clone(), i.note_id.clone(), 0, 0))
            .collect();
        let notes = read_backup_notes_for(backup_path, &keys)?;
        for row in notes.values() {
            validate_memory_title(&row.title)?;
            validate_memory_body(&row.body)?;
            for extra in [row.source_ref.as_deref(), row.scope_ref.as_deref()]
                .into_iter()
                .flatten()
            {
                inspect_text_clean(extra)?;
            }
        }
        let now = now_millis();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let mut restored = Vec::with_capacity(selected.len());
                for item in &selected {
                    let key = (item.bot_id.clone(), item.note_id.clone());
                    let tombstone_rev: Option<i64> = tx
                        .query_row(
                            "SELECT t.rev FROM bot_memory_tombstones t \
                             INNER JOIN bots b ON b.bot_id = t.bot_id \
                             WHERE t.bot_id = ?1 AND t.note_id = ?2 LIMIT 1",
                            params![item.bot_id, item.note_id],
                            |r| r.get(0),
                        )
                        .optional()?;
                    let live_note: Option<i64> = tx
                        .query_row(
                            "SELECT rev FROM p4_bot_memory_notes WHERE bot_id = ?1 AND note_id = ?2 LIMIT 1",
                            params![item.bot_id, item.note_id],
                            |r| r.get(0),
                        )
                        .optional()?;
                    let (Some(trev), None, Some(row)) = (tombstone_rev, live_note, notes.get(&key))
                    else {
                        return Err(DbError::Conflict {
                            code: ERR_UNFORGET_NOT_ELIGIBLE,
                            message: format!(
                                "Memory note ({}, {}) is not a forgotten note present in this backup",
                                item.bot_id, item.note_id
                            ),
                        });
                    };
                    if row.status == "active" {
                        let active_cnt: i64 = tx.query_row(
                            "SELECT COUNT(*) FROM p4_bot_memory_notes WHERE bot_id = ?1 AND status = 'active'",
                            [&item.bot_id],
                            |r| r.get(0),
                        )?;
                        if active_cnt >= MEMORY_MAX_ACTIVE_PER_BOT {
                            return Err(DbError::Conflict {
                                code: "active_limit_exceeded",
                                message: format!(
                                    "Bot {} reached active note limit ({MEMORY_MAX_ACTIVE_PER_BOT})",
                                    item.bot_id
                                ),
                            });
                        }
                    }
                    let next_rev = row.rev.max(trev) + 1;
                    let deleted = tx.execute(
                        "DELETE FROM bot_memory_tombstones WHERE bot_id = ?1 AND note_id = ?2 AND rev = ?3",
                        params![item.bot_id, item.note_id, trev],
                    )?;
                    if deleted != 1 {
                        return Err(DbError::Conflict {
                            code: "memory_revision_conflict",
                            message: "Concurrent modification restoring memory note".to_string(),
                        });
                    }
                    tx.execute(
                        "INSERT INTO p4_bot_memory_notes \
                         (bot_id, note_id, rev, title, body, body_sha256, provenance, status, \
                          source_run_id, source_taint, source_ref, scope_ref, pinned, priority, \
                          expires_at, created_at, updated_at, expiry_notice_emitted) \
                         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18)",
                        params![
                            item.bot_id,
                            item.note_id,
                            next_rev,
                            row.title,
                            row.body,
                            row.body_sha256,
                            row.provenance,
                            row.status,
                            row.source_run_id,
                            row.source_taint,
                            row.source_ref,
                            row.scope_ref,
                            row.pinned,
                            row.priority,
                            row.expires_at,
                            row.created_at,
                            now,
                            row.expiry_notice_emitted
                        ],
                    )?;
                    let mem_gen = bump_memory_generation_on_conn(tx, &item.bot_id, now)?;
                    append_event_on_conn(
                        tx,
                        None,
                        "bot.memory.changed",
                        &json!({
                            "botId": item.bot_id,
                            "noteId": item.note_id,
                            "rev": next_rev,
                            "action": "unforget",
                            "memoryGeneration": mem_gen
                        }),
                    )?;
                    restored.push(UnforgottenNote {
                        bot_id: item.bot_id.clone(),
                        note_id: item.note_id.clone(),
                        rev: next_rev,
                        cleared_tombstone_rev: trev,
                        memory_generation: mem_gen,
                    });
                }
                let kept_forgotten: i64 = tx.query_row(
                    "SELECT COUNT(*) FROM bot_memory_tombstones",
                    [],
                    |r| r.get(0),
                )?;
                Ok(UnforgetResult {
                    restored,
                    kept_forgotten: usize::try_from(kept_forgotten).unwrap_or(0),
                })
            })
        })
    }
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use serde_json::json;

    use super::{ERR_UNFORGET_NOT_ELIGIBLE, UnforgetItemRef};
    use crate::storage_maintenance::{
        VerifiedOfflineServerLock, restore_offline_verified_backup_staged,
    };
    use crate::write_bots::AppendMemoryNoteInput;
    use crate::{DbError, DeskDb};

    const SECRET: &str = "sk-ant-api03-ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghij0123456789";

    struct TempDir(PathBuf);

    impl TempDir {
        fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn tempdir() -> TempDir {
        let dir = std::env::temp_dir().join(format!("af-1420-{}", crate::write::new_uuid()));
        std::fs::create_dir_all(&dir).expect("create temp dir");
        TempDir(dir)
    }

    fn migrations_dir() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("migrations")
    }

    fn create_bot(db: &DeskDb, bot_id: &str) {
        db.upsert_provider_binding(
            &format!("bind-{bot_id}"),
            &json!({ "harness": "codex", "model": "gpt-5", "authMode": "host_cli_login" }),
        )
        .expect("binding");
        db.create_bot(&json!({
            "botId": bot_id,
            "slug": bot_id,
            "displayName": bot_id,
            "kind": "assistant",
            "role": "Helper",
            "bindingId": format!("bind-{bot_id}")
        }))
        .expect("bot");
    }

    fn append(db: &DeskDb, note_id: &str, body: &str) {
        db.append_bot_memory_note(AppendMemoryNoteInput {
            bot_id: "bot-r",
            note_id,
            title: note_id,
            body,
            pinned: false,
            priority: 1,
            expires_at: None,
            scope_ref: None,
        })
        .expect("append");
    }

    fn seeded(dir: &Path) -> (DeskDb, PathBuf, PathBuf) {
        let db_path = dir.join("agentflow.db");
        let backup = dir.join("backup-c55.db");
        let db = DeskDb::open(&db_path, Some(&migrations_dir())).expect("open");
        create_bot(&db, "bot-r");
        append(&db, "keep", "KEEP_1420");
        append(&db, "pick", "PICK_1420");
        append(&db, "leak", "LEAK_1420 key placeholder");
        db.with_conn(|c| {
            c.execute(
                "UPDATE p4_bot_memory_notes SET body = ?1 WHERE bot_id = 'bot-r' AND note_id = 'leak'",
                [format!("LEAK_1420 key {SECRET}")],
            )?;
            Ok(())
        })
        .expect("seed legacy secret body");
        append(&db, "stay", "STAY_1420");
        db.vacuum_into_verified(&backup).expect("backup");
        db.forget_bot_memory_note("bot-r", "pick", 1)
            .expect("forget pick");
        db.forget_bot_memory_note("bot-r", "stay", 1)
            .expect("forget stay");
        db.forget_bot_memory_note("bot-r", "leak", 1)
            .expect("forget leak");
        (db, db_path, backup)
    }

    fn tombstones(db: &DeskDb) -> Vec<(String, i64)> {
        db.with_conn(|c| {
            let mut s = c.prepare(
                "SELECT note_id, rev FROM bot_memory_tombstones WHERE bot_id = 'bot-r' ORDER BY note_id",
            )?;
            let rows = s
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(rows)
        })
        .expect("tombstones")
    }

    fn active_ids(db: &DeskDb) -> Vec<String> {
        let listed = db.list_bot_memory_notes("bot-r", false).expect("list");
        let mut ids: Vec<String> = listed
            .iter()
            .filter_map(|n| n["noteId"].as_str().map(ToString::to_string))
            .collect();
        ids.sort();
        ids
    }

    fn pick() -> UnforgetItemRef {
        UnforgetItemRef {
            bot_id: "bot-r".to_string(),
            note_id: "pick".to_string(),
        }
    }

    #[test]
    fn default_offline_restore_keeps_every_tombstone_and_restores_zero_forgotten_notes() {
        let dir = tempdir();
        let (db, db_path, backup) = seeded(dir.path());
        db.close().expect("close");
        drop(db);
        let lock_path = dir.path().join("desk.server.lock");
        std::fs::write(&lock_path, format!("{}\n", std::process::id())).expect("lock");
        let lock = VerifiedOfflineServerLock::verify_owned_lock_file(&lock_path).expect("verify");
        let ((), report) = restore_offline_verified_backup_staged(
            &lock,
            &db_path,
            &backup,
            Some(&migrations_dir()),
            |_, _| Ok(()),
        )
        .expect("restore");
        assert_eq!(report.preserved_tombstones, 3);
        assert_eq!(report.purged_memory_notes, 3);
        let db = DeskDb::open(&db_path, Some(&migrations_dir())).expect("reopen");
        assert_eq!(active_ids(&db), vec!["keep".to_string()]);
        assert_eq!(tombstones(&db).len(), 3);
    }

    #[test]
    fn preview_is_read_only_scrubs_secrets_and_lists_only_forgotten_backup_notes() {
        let dir = tempdir();
        let (db, _, backup) = seeded(dir.path());
        let before = tombstones(&db);
        let backup_bytes = std::fs::read(&backup).expect("read backup");
        let preview = db
            .preview_forgotten_memory_in_backup(&backup)
            .expect("preview");
        let ids: Vec<&str> = preview.items.iter().map(|i| i.note_id.as_str()).collect();
        assert_eq!(ids, vec!["leak", "pick", "stay"]);
        assert_eq!(preview.default_action, "keep_forgotten");
        let encoded = serde_json::to_string(&preview).expect("encode");
        assert!(!encoded.contains(SECRET), "{encoded}");
        assert!(encoded.contains("PICK_1420"), "{encoded}");
        assert!(encoded.contains("LEAK_1420"), "{encoded}");
        assert_eq!(tombstones(&db), before);
        assert_eq!(active_ids(&db), vec!["keep".to_string()]);
        assert_eq!(std::fs::read(&backup).expect("reread"), backup_bytes);
    }

    #[test]
    fn explicit_allowlist_restores_only_selected_note_atomically_and_survives_reopen() {
        let dir = tempdir();
        let (db, db_path, backup) = seeded(dir.path());
        let gen_before = db.get_bot("bot-r").expect("bot")["memoryGeneration"].clone();

        let bad = db.unforget_memory_from_backup(
            &backup,
            &[
                pick(),
                UnforgetItemRef {
                    bot_id: "bot-r".to_string(),
                    note_id: "keep".to_string(),
                },
            ],
        );
        assert!(matches!(
            bad,
            Err(DbError::Conflict { code, .. }) if code == ERR_UNFORGET_NOT_ELIGIBLE
        ));
        assert_eq!(tombstones(&db).len(), 3);
        assert_eq!(active_ids(&db), vec!["keep".to_string()]);

        let leak = db.unforget_memory_from_backup(
            &backup,
            &[
                pick(),
                UnforgetItemRef {
                    bot_id: "bot-r".to_string(),
                    note_id: "leak".to_string(),
                },
            ],
        );
        assert!(matches!(
            leak,
            Err(DbError::InvalidInput { code, .. }) if code == "secret_detected"
        ));
        assert_eq!(tombstones(&db).len(), 3);
        assert_eq!(active_ids(&db), vec!["keep".to_string()]);

        let result = db
            .unforget_memory_from_backup(&backup, &[pick(), pick()])
            .expect("unforget");
        assert_eq!(result.restored.len(), 1);
        assert_eq!(result.restored[0].rev, 3);
        assert_eq!(result.restored[0].cleared_tombstone_rev, 2);
        assert_eq!(result.kept_forgotten, 2);
        assert_ne!(
            db.get_bot("bot-r").expect("bot")["memoryGeneration"],
            gen_before
        );
        assert_eq!(
            tombstones(&db),
            vec![("leak".to_string(), 2), ("stay".to_string(), 2)]
        );
        assert_eq!(
            active_ids(&db),
            vec!["keep".to_string(), "pick".to_string()]
        );

        let again = db.unforget_memory_from_backup(&backup, &[pick()]);
        assert!(matches!(
            again,
            Err(DbError::Conflict { code, .. }) if code == ERR_UNFORGET_NOT_ELIGIBLE
        ));
        db.close().expect("close");
        drop(db);
        let db = DeskDb::open(&db_path, Some(&migrations_dir())).expect("reopen");
        assert_eq!(
            active_ids(&db),
            vec!["keep".to_string(), "pick".to_string()]
        );
        assert_eq!(
            tombstones(&db),
            vec![("leak".to_string(), 2), ("stay".to_string(), 2)]
        );
        let pack = db.build_bot_memory_pack("bot-r", None, None).expect("pack");
        let pack_text = pack.to_string();
        assert!(pack_text.contains("PICK_1420"), "{pack_text}");
        assert!(!pack_text.contains("STAY_1420"), "{pack_text}");
    }

    #[test]
    fn empty_allowlist_is_rejected_without_writes() {
        let dir = tempdir();
        let (db, _, backup) = seeded(dir.path());
        assert!(matches!(
            db.unforget_memory_from_backup(&backup, &[]),
            Err(DbError::InvalidInput { .. })
        ));
        assert_eq!(tombstones(&db).len(), 3);
    }
}
