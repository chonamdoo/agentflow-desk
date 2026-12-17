use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use af_redact::{redact_sensitive_text_untruncated, truncate_preview};
use rusqlite::{Connection, OpenFlags, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::migrate::{DbError, DeskDb};
use crate::write::{append_event_on_conn, now_millis, sha256_lower_hex, with_write_tx};
use crate::write_bots::{
    MEMORY_MAX_ACTIVE_PER_BOT, bump_memory_generation_on_conn, validate_memory_body,
    validate_memory_title, validate_opt_memory_ref,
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

const NOTE_PROVENANCES: &[&str] = &["owner", "verified", "bot_proposed"];
const NOTE_STATUSES: &[&str] = &["active", "pending", "quarantined", "expired"];

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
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

impl BackupNoteRow {
    fn body_sha256(&self) -> String {
        sha256_lower_hex(self.body.as_bytes())
    }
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

fn backup_sql_err(err: rusqlite::Error) -> DbError {
    backup_memory_err(format!("Backup memory notes are unreadable: {err}"))
}

fn backup_uri(backup_path: &Path) -> Result<String, DbError> {
    let Some(raw) = backup_path.to_str() else {
        return Err(backup_memory_err(
            "Backup path is not valid UTF-8".to_string(),
        ));
    };
    if raw.is_empty() || raw.contains('\0') {
        return Err(backup_memory_err("Backup path is invalid".to_string()));
    }
    let mut uri = String::from("file:");
    for byte in raw.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'/' | b'.' | b'_' | b'-' | b'~') {
            uri.push(char::from(byte));
        } else {
            uri.push_str(&format!("%{byte:02X}"));
        }
    }
    uri.push_str("?mode=ro&immutable=1");
    Ok(uri)
}

fn open_backup_readonly(backup_path: &Path) -> Result<Connection, DbError> {
    let uri = backup_uri(backup_path)?;
    let conn = Connection::open_with_flags(
        uri,
        OpenFlags::SQLITE_OPEN_READ_ONLY
            | OpenFlags::SQLITE_OPEN_URI
            | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .map_err(|err| backup_memory_err(format!("Failed to open backup read-only: {err}")))?;
    conn.execute_batch("PRAGMA trusted_schema = OFF; PRAGMA query_only = ON;")
        .map_err(backup_sql_err)?;
    Ok(conn)
}

fn backup_has_note_table(conn: &Connection) -> Result<bool, rusqlite::Error> {
    let kind: Option<String> = conn
        .query_row(
            "SELECT type FROM sqlite_master WHERE name = 'p4_bot_memory_notes' LIMIT 1",
            [],
            |r| r.get(0),
        )
        .optional()?;
    if kind.as_deref() != Some("table") {
        return Ok(false);
    }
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
) -> Result<Option<BackupNoteRow>, rusqlite::Error> {
    conn.query_row(
        "SELECT rev, title, body, provenance, status, source_run_id, \
         source_taint, source_ref, scope_ref, pinned, priority, expires_at, created_at, \
         expiry_notice_emitted \
         FROM p4_bot_memory_notes WHERE bot_id = ?1 AND note_id = ?2 LIMIT 1",
        params![bot_id, note_id],
        |r| {
            Ok(BackupNoteRow {
                rev: r.get(0)?,
                title: r.get(1)?,
                body: r.get(2)?,
                provenance: r.get(3)?,
                status: r.get(4)?,
                source_run_id: r.get(5)?,
                source_taint: r.get(6)?,
                source_ref: r.get(7)?,
                scope_ref: r.get(8)?,
                pinned: r.get(9)?,
                priority: r.get(10)?,
                expires_at: r.get(11)?,
                created_at: r.get(12)?,
                expiry_notice_emitted: r.get(13)?,
            })
        },
    )
    .optional()
}

fn check_backup_row(bot_id: &str, note_id: &str, row: &BackupNoteRow) -> Result<(), DbError> {
    let bad = |why: &str| {
        Err(backup_memory_err(format!(
            "Backup memory note ({bot_id}, {note_id}) is malformed: {why}"
        )))
    };
    if row.rev < 1 {
        return bad("rev");
    }
    if !NOTE_PROVENANCES.contains(&row.provenance.as_str()) {
        return bad("provenance");
    }
    if !NOTE_STATUSES.contains(&row.status.as_str()) {
        return bad("status");
    }
    if row.provenance == "bot_proposed" && row.status == "active" {
        return bad("bot_proposed note cannot be active");
    }
    if row.provenance == "verified" && row.expires_at.is_none() {
        return bad("verified note needs expires_at");
    }
    if row.status == "quarantined" && row.source_ref.is_none() {
        return bad("quarantined note needs source_ref");
    }
    if !matches!(row.source_taint, 0 | 1) {
        return bad("source_taint");
    }
    if !matches!(row.pinned, 0 | 1) {
        return bad("pinned");
    }
    if !matches!(row.expiry_notice_emitted, 0 | 1) {
        return bad("expiry_notice_emitted");
    }
    if row.expires_at.is_some_and(|ts| ts < 0) || row.created_at < 0 {
        return bad("timestamp");
    }
    if row
        .source_run_id
        .as_deref()
        .is_some_and(|id| id.trim().is_empty() || id.contains('\0'))
    {
        return bad("source_run_id");
    }
    Ok(())
}

fn read_backup_notes_for(
    backup_path: &Path,
    keys: &[(String, String, i64, i64)],
) -> Result<BTreeMap<(String, String), BackupNoteRow>, DbError> {
    let conn = open_backup_readonly(backup_path)?;
    if !backup_has_note_table(&conn).map_err(backup_sql_err)? {
        return Err(backup_memory_err(
            "Backup does not carry a readable memory note table".to_string(),
        ));
    }
    let mut out = BTreeMap::new();
    for (bot_id, note_id, _, _) in keys {
        if let Some(row) = read_backup_note(&conn, bot_id, note_id).map_err(backup_sql_err)? {
            check_backup_row(bot_id, note_id, &row)?;
            out.insert((bot_id.clone(), note_id.clone()), row);
        }
    }
    Ok(out)
}

const LIVE_TOMBSTONES_WITHOUT_NOTE: &str = "FROM bot_memory_tombstones t \
     INNER JOIN bots b ON b.bot_id = t.bot_id \
     WHERE NOT EXISTS ( \
         SELECT 1 FROM p4_bot_memory_notes n \
         WHERE n.bot_id = t.bot_id AND n.note_id = t.note_id \
     )";

fn live_tombstones_without_note(
    conn: &Connection,
) -> Result<Vec<(String, String, i64, i64)>, DbError> {
    let mut stmt = conn.prepare(&format!(
        "SELECT t.bot_id, t.note_id, t.rev, t.forgotten_at {LIVE_TOMBSTONES_WITHOUT_NOTE} \
         ORDER BY t.bot_id ASC, t.note_id ASC"
    ))?;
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
                    body_sha256: row.body_sha256(),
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
            validate_opt_memory_ref(row.source_ref.as_deref(), "sourceRef")?;
            validate_opt_memory_ref(row.scope_ref.as_deref(), "scopeRef")?;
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
                    let next_rev = row.rev.max(trev).saturating_add(1);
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
                            row.body_sha256(),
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
                    &format!("SELECT COUNT(*) {LIVE_TOMBSTONES_WITHOUT_NOTE}"),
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

    use super::{ERR_BACKUP_MEMORY_UNREADABLE, ERR_UNFORGET_NOT_ELIGIBLE, UnforgetItemRef};
    use crate::storage_maintenance::{
        VerifiedOfflineServerLock, restore_offline_verified_backup_staged,
    };
    use crate::write::sha256_lower_hex;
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

    fn item(note_id: &str) -> UnforgetItemRef {
        UnforgetItemRef {
            bot_id: "bot-r".to_string(),
            note_id: note_id.to_string(),
        }
    }

    fn memory_changed_events(db: &DeskDb) -> i64 {
        db.with_conn(|c| {
            Ok(c.query_row(
                "SELECT COUNT(*) FROM events WHERE type = 'bot.memory.changed'",
                [],
                |r| r.get(0),
            )?)
        })
        .expect("events")
    }

    fn snapshot(db: &DeskDb) -> (Vec<(String, i64)>, Vec<String>, serde_json::Value, i64) {
        (
            tombstones(db),
            active_ids(db),
            db.get_bot("bot-r").expect("bot")["memoryGeneration"].clone(),
            memory_changed_events(db),
        )
    }

    fn tamper_backup(backup: &Path, sql: &str) {
        let conn = rusqlite::Connection::open(backup).expect("open backup rw");
        conn.execute_batch(&format!(
            "PRAGMA ignore_check_constraints = ON; PRAGMA journal_mode = DELETE; {sql}"
        ))
        .expect("tamper backup");
    }

    fn assert_backup_unreadable<T: std::fmt::Debug>(res: Result<T, DbError>) {
        match res {
            Err(DbError::Conflict { code, .. }) => assert_eq!(code, ERR_BACKUP_MEMORY_UNREADABLE),
            other => panic!("expected backup_memory_unreadable, got {other:?}"),
        }
    }

    #[test]
    fn mid_transaction_failure_after_first_item_ran_rolls_back_every_write() {
        let dir = tempdir();
        let (db, _, backup) = seeded(dir.path());
        let before = snapshot(&db);

        let missing = db.unforget_memory_from_backup(&backup, &[item("zzz-missing"), pick()]);
        assert!(matches!(
            missing,
            Err(DbError::Conflict { code, .. }) if code == ERR_UNFORGET_NOT_ELIGIBLE
        ));
        assert_eq!(snapshot(&db), before);

        for n in 0..(super::MEMORY_MAX_ACTIVE_PER_BOT - 2) {
            append(&db, &format!("fill-{n:03}"), "FILL_1420");
        }
        let before = snapshot(&db);
        assert_eq!(before.1.len(), 199);

        let over = db.unforget_memory_from_backup(&backup, &[item("stay"), pick()]);
        assert!(matches!(
            over,
            Err(DbError::Conflict { code, .. }) if code == "active_limit_exceeded"
        ));
        assert_eq!(snapshot(&db), before);

        let ok = db
            .unforget_memory_from_backup(&backup, &[pick()])
            .expect("single item fits");
        assert_eq!(ok.restored.len(), 1);
        assert_eq!(memory_changed_events(&db), before.3 + 1);
    }

    #[test]
    fn unforget_rejects_invalid_backup_refs_with_save_path_code() {
        let dir = tempdir();
        let (db, _, backup) = seeded(dir.path());
        let before = snapshot(&db);
        tamper_backup(
            &backup,
            "UPDATE p4_bot_memory_notes SET scope_ref = '   ' WHERE note_id = 'pick';",
        );
        assert!(matches!(
            db.unforget_memory_from_backup(&backup, &[pick()]),
            Err(DbError::InvalidInput { code, .. }) if code == "invalid_memory_ref"
        ));
        tamper_backup(
            &backup,
            &format!(
                "UPDATE p4_bot_memory_notes SET scope_ref = NULL, source_ref = 'ref {SECRET}' \
                 WHERE note_id = 'pick';"
            ),
        );
        assert!(matches!(
            db.unforget_memory_from_backup(&backup, &[pick()]),
            Err(DbError::InvalidInput { code, .. }) if code == "secret_detected"
        ));
        assert_eq!(snapshot(&db), before);
    }

    #[test]
    fn unforget_recomputes_body_sha256_instead_of_trusting_backup() {
        let dir = tempdir();
        let (db, _, backup) = seeded(dir.path());
        tamper_backup(
            &backup,
            "UPDATE p4_bot_memory_notes SET body_sha256 = 'deadbeef' WHERE note_id = 'pick';",
        );
        let preview = db
            .preview_forgotten_memory_in_backup(&backup)
            .expect("preview");
        let expected = sha256_lower_hex(b"PICK_1420");
        let picked = preview
            .items
            .iter()
            .find(|i| i.note_id == "pick")
            .expect("pick in preview");
        assert_eq!(picked.body_sha256, expected);
        db.unforget_memory_from_backup(&backup, &[pick()])
            .expect("unforget");
        let stored: String = db
            .with_conn(|c| {
                Ok(c.query_row(
                    "SELECT body_sha256 FROM p4_bot_memory_notes WHERE bot_id = 'bot-r' AND note_id = 'pick'",
                    [],
                    |r| r.get(0),
                )?)
            })
            .expect("stored sha");
        assert_eq!(stored, expected);
    }

    #[test]
    fn malformed_backup_rows_are_rejected_as_unreadable_without_writes() {
        for sql in [
            "UPDATE p4_bot_memory_notes SET status = 'bogus' WHERE note_id = 'pick';",
            "UPDATE p4_bot_memory_notes SET provenance = 'stranger' WHERE note_id = 'pick';",
            "UPDATE p4_bot_memory_notes SET provenance = 'bot_proposed', status = 'active' WHERE note_id = 'pick';",
            "UPDATE p4_bot_memory_notes SET provenance = 'verified', expires_at = NULL WHERE note_id = 'pick';",
            "UPDATE p4_bot_memory_notes SET status = 'quarantined', source_ref = NULL WHERE note_id = 'pick';",
            "UPDATE p4_bot_memory_notes SET pinned = 7 WHERE note_id = 'pick';",
            "UPDATE p4_bot_memory_notes SET source_taint = 2 WHERE note_id = 'pick';",
            "UPDATE p4_bot_memory_notes SET rev = 0 WHERE note_id = 'pick';",
            "UPDATE p4_bot_memory_notes SET title = x'00ff' WHERE note_id = 'pick';",
        ] {
            let dir = tempdir();
            let (db, _, backup) = seeded(dir.path());
            let before = snapshot(&db);
            tamper_backup(&backup, sql);
            assert_backup_unreadable(db.unforget_memory_from_backup(&backup, &[pick()]));
            assert_backup_unreadable(db.preview_forgotten_memory_in_backup(&backup));
            assert_eq!(snapshot(&db), before, "{sql}");
        }
    }

    #[test]
    fn backup_note_view_or_null_column_is_unreadable_not_internal_error() {
        let cols = super::BACKUP_NOTE_COLUMNS.join(", ");
        for (name, ddl) in [
            (
                "view.db",
                format!(
                    "CREATE VIEW p4_bot_memory_notes AS WITH RECURSIVE c(x) AS \
                     (SELECT 1 UNION ALL SELECT x + 1 FROM c) SELECT {} FROM c;",
                    super::BACKUP_NOTE_COLUMNS
                        .iter()
                        .map(|c| format!("x AS {c}"))
                        .collect::<Vec<_>>()
                        .join(", ")
                ),
            ),
            (
                "null.db",
                format!(
                    "CREATE TABLE p4_bot_memory_notes ({cols}); \
                     INSERT INTO p4_bot_memory_notes (bot_id, note_id, rev, title) \
                     VALUES ('bot-r', 'pick', 1, NULL);"
                ),
            ),
        ] {
            let dir = tempdir();
            let (db, _, _) = seeded(dir.path());
            let before = snapshot(&db);
            let bad = dir.path().join(name);
            let conn = rusqlite::Connection::open(&bad).expect("create bad backup");
            conn.execute_batch(&ddl).expect("ddl");
            drop(conn);
            assert_backup_unreadable(db.preview_forgotten_memory_in_backup(&bad));
            assert_backup_unreadable(db.unforget_memory_from_backup(&bad, &[pick()]));
            assert_eq!(snapshot(&db), before, "{name}");
        }
    }

    #[test]
    fn backup_path_with_uri_metacharacters_opens_read_only() {
        let dir = tempdir();
        let (db, _, backup) = seeded(dir.path());
        let odd = dir.path().join("back up%3F?#x.db");
        std::fs::copy(&backup, &odd).expect("copy");
        let preview = db
            .preview_forgotten_memory_in_backup(&odd)
            .expect("preview");
        assert_eq!(preview.items.len(), 3);
        assert_backup_unreadable(
            db.preview_forgotten_memory_in_backup(&dir.path().join("missing.db")),
        );
    }

    #[test]
    fn unforget_item_ref_rejects_unknown_fields() {
        let parsed = serde_json::from_value::<Vec<UnforgetItemRef>>(json!([
            { "botId": "bot-r", "noteId": "pick", "status": "active" }
        ]));
        assert!(parsed.is_err());
    }

    #[test]
    fn kept_forgotten_counts_remaining_live_tombstones_without_live_note() {
        let dir = tempdir();
        let (db, _, backup) = seeded(dir.path());
        db.with_conn(|c| {
            c.execute(
                "INSERT INTO bot_memory_tombstones (bot_id, note_id, rev, forgotten_at) \
                 SELECT bot_id, 'keep', 9, 1 FROM bots WHERE bot_id = 'bot-r'",
                [],
            )?;
            Ok(())
        })
        .expect("shadow tombstone");
        let result = db
            .unforget_memory_from_backup(&backup, &[pick()])
            .expect("unforget");
        assert_eq!(result.kept_forgotten, 2);
    }
}
