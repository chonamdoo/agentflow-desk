use std::collections::BTreeMap;
use std::fs;
use std::path::{Component, Path, PathBuf};

use rusqlite::{Connection, OpenFlags, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::migrate::{DbError, DeskDb};
use crate::session_purge::{hide_deleted_session_on_conn, purge_session_batch_on_conn};
use crate::write::{append_event_on_conn, now_millis, with_write_tx};

pub const MAINTENANCE_BATCH_ROWS: usize = 50;
pub const EVENTS_MIN_RETAIN_ROWS: i64 = 10_000;
pub const EVENTS_MIN_RETAIN_DAYS: i64 = 7;
pub const IDLE_SHRINK_MS: i64 = 30_000;
pub const INCREMENTAL_VACUUM_PAGES: i64 = 128;
pub const INCREMENTAL_VACUUM_MAX_PAGES: i64 = 2048;
pub const INCREMENTAL_VACUUM_MAX_BYTES_PER_SLICE: i64 = 8 * 1024 * 1024;
pub const INCREMENTAL_VACUUM_MIN_FREELIST_BYTES: i64 = 16 * 1024 * 1024;
pub const INCREMENTAL_VACUUM_LARGE_FREELIST_BYTES: i64 = 64 * 1024 * 1024;
pub const SHORT_LIVED_SQLITE_CACHE_SIZE_KIB: i64 = -65_536;

fn configure_short_lived_cache_size(conn: &Connection) -> Result<(), DbError> {
    conn.pragma_update(None, "cache_size", SHORT_LIVED_SQLITE_CACHE_SIZE_KIB)?;
    Ok(())
}

pub fn adaptive_incremental_vacuum_pages(
    base_pages: i64,
    freelist_pages: i64,
    page_size: i64,
    idle_ms: i64,
    min_idle_ms: i64,
) -> i64 {
    if freelist_pages <= 0 {
        return 0;
    }
    let safe_page_size = page_size.max(1);
    let max_pages_by_bytes = (INCREMENTAL_VACUUM_MAX_BYTES_PER_SLICE / safe_page_size).max(1);
    let max_pages = INCREMENTAL_VACUUM_MAX_PAGES.min(max_pages_by_bytes);
    let base = base_pages.clamp(1, max_pages);
    let freelist_bytes = freelist_pages.saturating_mul(safe_page_size);
    let budget = if idle_ms >= min_idle_ms {
        if freelist_bytes >= INCREMENTAL_VACUUM_LARGE_FREELIST_BYTES {
            base.saturating_mul(16)
        } else if freelist_bytes >= INCREMENTAL_VACUUM_MIN_FREELIST_BYTES {
            base.saturating_mul(8)
        } else {
            base
        }
    } else {
        base
    };
    budget.clamp(1, max_pages).min(freelist_pages)
}
pub const TEMP_ATTACHMENT_TTL_MS: i64 = 24 * 60 * 60 * 1000;
pub const UPLOAD_PART_TTL_MS: i64 = 60 * 60 * 1000;
pub const BOT_SCREENSHOT_TTL_MS: i64 = 14 * 24 * 60 * 60 * 1000;
const ALLOWED_TEMP_ROOTS: [&str; 3] = ["chat-attachments", "uploads", "bots"];

const CONVERSATION_REF_KIND: &str = "conversation_ref";
const CONVERSATION_REF_TOMBSTONE_QUOTE: &str = "[삭제된 인용]";
const CONVERSATION_REF_PREFIX: &str = "conv:";
const CONVERSATION_REF_PURGED: &str = "conv:purged";

fn is_conversation_ref_evidence(item: &Value) -> bool {
    item.get("kind").and_then(Value::as_str) == Some(CONVERSATION_REF_KIND)
}

fn tombstone_evidence_item(item: &mut Value) -> bool {
    let Some(map) = item.as_object_mut() else {
        return false;
    };
    let already = map.len() == 2
        && map.get("quote").and_then(Value::as_str) == Some(CONVERSATION_REF_TOMBSTONE_QUOTE);
    if already {
        return false;
    }
    map.clear();
    map.insert("kind".to_string(), json!(CONVERSATION_REF_KIND));
    map.insert("quote".to_string(), json!(CONVERSATION_REF_TOMBSTONE_QUOTE));
    true
}

fn purge_triangulation_refs(triangulation: &mut Value) -> bool {
    let mut changed = false;
    let Some(votes) = triangulation.get_mut("votes").and_then(Value::as_array_mut) else {
        return false;
    };
    for vote in votes {
        let Some(refs) = vote.get_mut("evidenceRefs").and_then(Value::as_array_mut) else {
            continue;
        };
        for item in refs {
            let rewrite = item.as_str().is_some_and(|r| {
                r.starts_with(CONVERSATION_REF_PREFIX) && r != CONVERSATION_REF_PURGED
            });
            if rewrite {
                *item = json!(CONVERSATION_REF_PURGED);
                changed = true;
            }
        }
    }
    changed
}

fn tombstone_conversation_refs(value: &mut Value) -> bool {
    match value {
        Value::Array(items) => items.iter_mut().fold(false, |changed, item| {
            tombstone_conversation_refs(item) | changed
        }),
        Value::Object(map) => {
            let mut changed = false;
            for (key, child) in map.iter_mut() {
                match (key.as_str(), child) {
                    ("evidence", Value::Array(items)) => {
                        for item in items.iter_mut() {
                            if is_conversation_ref_evidence(item) {
                                changed |= tombstone_evidence_item(item);
                            } else {
                                changed |= tombstone_conversation_refs(item);
                            }
                        }
                    }
                    ("triangulation", child) => {
                        changed |= purge_triangulation_refs(child);
                        changed |= tombstone_conversation_refs(child);
                    }
                    (_, child) => changed |= tombstone_conversation_refs(child),
                }
            }
            changed
        }
        _ => false,
    }
}

fn tombstone_json_text(raw: &str) -> Result<Option<String>, DbError> {
    let Ok(mut value) = serde_json::from_str::<Value>(raw) else {
        return Ok(None);
    };
    if !tombstone_conversation_refs(&mut value) {
        return Ok(None);
    }
    Ok(Some(serde_json::to_string(&value)?))
}

pub const ROOM_CARDS_TOMBSTONE_SQL: &str =
    "SELECT card_id, options_json, evidence_json FROM p4_room_owner_cards
     WHERE room_id = ?1
       AND (instr(COALESCE(options_json, ''), 'conv') > 0
            OR instr(COALESCE(evidence_json, ''), 'conv') > 0)";

pub const BOT_BLOCKS_TOMBSTONE_SQL: &str =
    "SELECT bot_id, block_id, block_json FROM bot_genui_blocks
     WHERE conversation_id = ?1 AND instr(block_json, 'conv') > 0";

pub(crate) fn tombstone_if_bot_conversation_purging(
    conn: &Connection,
    conversation_id: &str,
) -> Result<bool, DbError> {
    let purging: bool = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM history_purge WHERE kind = 'bot_conversation' AND owner_id = ?1)
             OR EXISTS(SELECT 1 FROM bot_conversations WHERE conversation_id = ?1 AND archived_at IS NOT NULL)",
        [conversation_id],
        |r| r.get(0),
    )?;
    if purging {
        tombstone_conversation_refs_on_conn(conn, "bot_conversation", conversation_id)?;
    }
    Ok(purging)
}

fn tombstone_conversation_refs_on_conn(
    conn: &Connection,
    kind: &str,
    owner_id: &str,
) -> Result<(), DbError> {
    if kind == "room" {
        let mut stmt = conn.prepare(ROOM_CARDS_TOMBSTONE_SQL)?;
        let rows = stmt
            .query_map([owner_id], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, Option<String>>(1)?,
                    r.get::<_, Option<String>>(2)?,
                ))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        drop(stmt);
        for (card_id, options, evidence) in rows {
            let options = options.as_deref().map(tombstone_json_text).transpose()?;
            let evidence = evidence.as_deref().map(tombstone_json_text).transpose()?;
            if let Some(Some(next)) = options {
                conn.execute(
                    "UPDATE p4_room_owner_cards SET options_json = ?1 WHERE card_id = ?2",
                    params![next, card_id],
                )?;
            }
            if let Some(Some(next)) = evidence {
                conn.execute(
                    "UPDATE p4_room_owner_cards SET evidence_json = ?1 WHERE card_id = ?2",
                    params![next, card_id],
                )?;
            }
        }
        return Ok(());
    }
    let mut stmt = conn.prepare(BOT_BLOCKS_TOMBSTONE_SQL)?;
    let rows = stmt
        .query_map([owner_id], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
            ))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    drop(stmt);
    for (bot_id, block_id, raw) in rows {
        if let Some(next) = tombstone_json_text(&raw)? {
            conn.execute(
                "UPDATE bot_genui_blocks SET block_json = ?1 WHERE bot_id = ?2 AND block_id = ?3",
                params![next, bot_id, block_id],
            )?;
        }
    }
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EventsPruneOutcome {
    pub deleted_rows: usize,
    pub safe_watermark: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HistoryPurgeOutcome {
    pub deleted_rows: usize,
    pub jobs_completed: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TempBlobGcOutcome {
    pub deleted_files: usize,
    pub skipped_estop_screenshots: usize,
    pub skipped_pinned: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VerifiedBackupMeta {
    pub backup_path: PathBuf,
    pub byte_len: u64,
    pub integrity_ok: bool,
    pub foreign_keys_ok: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StagedAutoVacuumOutcome {
    AlreadyIncremental,
    Migrated { staging_verified_bytes: u64 },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MemoryTombstoneRecord {
    pub bot_id: String,
    pub note_id: String,
    pub rev: i64,
    pub forgotten_at: i64,
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct MemoryRestoreSnapshot {
    pub tombstones: Vec<MemoryTombstoneRecord>,
    pub memory_generations: BTreeMap<String, i64>,
    pub resume_epochs: BTreeMap<String, i64>,
}

#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MemoryTombstoneSanitizationReport {
    pub preserved_tombstones: usize,
    pub purged_memory_notes: usize,
    pub cleared_resume_tokens: usize,
    pub bumped_resume_epochs: usize,
    pub bumped_memory_generations: usize,
    pub cleared_projected_memory_files: usize,
}

pub struct StagedMemoryProjectionCleanup {
    entries: Vec<(PathBuf, PathBuf)>,
}

impl StagedMemoryProjectionCleanup {
    pub fn stage(data_dir: &Path, nonce: &str) -> Result<Self, DbError> {
        let bots_root = data_dir.join("bots");
        let root_meta = match fs::symlink_metadata(&bots_root) {
            Ok(meta) => meta,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                return Ok(Self {
                    entries: Vec::new(),
                });
            }
            Err(err) => {
                return Err(DbError::Conflict {
                    code: "projected_memory_cleanup_failed",
                    message: format!("Failed to inspect projected bot memory directory: {err}"),
                });
            }
        };
        if root_meta.file_type().is_symlink() || !root_meta.is_dir() {
            return Err(DbError::Conflict {
                code: "projected_memory_cleanup_failed",
                message: "Projected bot memory root must be a regular non-symlink directory"
                    .to_string(),
            });
        }
        let read_dir = fs::read_dir(&bots_root).map_err(|err| DbError::Conflict {
            code: "projected_memory_cleanup_failed",
            message: format!("Failed to read projected bot memory directory: {err}"),
        })?;

        let mut staged = Self {
            entries: Vec::new(),
        };
        for entry_res in read_dir {
            let entry = match entry_res {
                Ok(e) => e,
                Err(err) => {
                    staged.rollback();
                    return Err(DbError::Conflict {
                        code: "projected_memory_cleanup_failed",
                        message: format!("Failed to enumerate projected bot directory: {err}"),
                    });
                }
            };
            let bot_dir = entry.path();
            let dir_meta = match fs::symlink_metadata(&bot_dir) {
                Ok(meta) => meta,
                Err(err) => {
                    staged.rollback();
                    return Err(DbError::Conflict {
                        code: "projected_memory_cleanup_failed",
                        message: format!("Failed to inspect projected bot directory: {err}"),
                    });
                }
            };
            if dir_meta.file_type().is_symlink() {
                staged.rollback();
                return Err(DbError::Conflict {
                    code: "projected_memory_cleanup_failed",
                    message: "Projected bot directory must not be a symlink".to_string(),
                });
            }
            if !dir_meta.is_dir() {
                continue;
            }
            let memory_file = bot_dir.join("MEMORY.md");
            let file_meta = match fs::symlink_metadata(&memory_file) {
                Ok(meta) => meta,
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => continue,
                Err(err) => {
                    staged.rollback();
                    return Err(DbError::Conflict {
                        code: "projected_memory_cleanup_failed",
                        message: format!("Failed to inspect projected MEMORY.md: {err}"),
                    });
                }
            };
            if file_meta.file_type().is_symlink() || !file_meta.is_file() {
                staged.rollback();
                return Err(DbError::Conflict {
                    code: "projected_memory_cleanup_failed",
                    message: "Projected MEMORY.md must be a regular non-symlink file".to_string(),
                });
            }
            let backup_file = bot_dir.join(format!("MEMORY.md.restore-{nonce}.bak"));
            if let Err(err) = fs::rename(&memory_file, &backup_file) {
                staged.rollback();
                return Err(DbError::Conflict {
                    code: "projected_memory_cleanup_failed",
                    message: format!("Failed to stage projected MEMORY.md removal: {err}"),
                });
            }
            staged.entries.push((memory_file, backup_file));
        }
        Ok(staged)
    }

    pub fn staged_count(&self) -> usize {
        self.entries.len()
    }

    pub fn rollback(&mut self) {
        for (orig, bak) in self.entries.drain(..).rev() {
            let _ = fs::rename(&bak, &orig);
        }
    }

    pub fn commit(mut self) {
        for (orig, bak) in self.entries.drain(..) {
            let _ = fs::remove_file(&bak);
            if let Some(dir) = orig.parent() {
                let _ = fsync_dir(dir);
            }
        }
    }
}

fn resolve_allowed_temp_path(data_dir: &Path, relpath: &str) -> Option<PathBuf> {
    let trimmed = relpath.trim().trim_start_matches(['/', '\\']);
    if trimmed.is_empty() || trimmed.contains("agent-flow") {
        return None;
    }
    let rel = Path::new(trimmed);
    let mut comps = rel.components();
    let first = match comps.next()? {
        Component::Normal(seg) => seg.to_str()?,
        _ => return None,
    };
    if !ALLOWED_TEMP_ROOTS.contains(&first) {
        return None;
    }
    let allowed_root = data_dir.join(first);
    let mut joined = allowed_root.clone();
    let mut tail_segs = Vec::new();
    for comp in comps {
        match comp {
            Component::Normal(seg) => {
                if seg == "agent-flow" {
                    return None;
                }
                joined.push(seg);
                tail_segs.push(seg);
            }
            _ => return None,
        }
    }
    if tail_segs.is_empty() {
        return None;
    }
    let mut cursor = data_dir.to_path_buf();
    for comp in rel.components() {
        if let Component::Normal(seg) = comp {
            cursor.push(seg);
            if let Ok(meta) = fs::symlink_metadata(&cursor)
                && meta.file_type().is_symlink()
            {
                return None;
            }
        }
    }
    if allowed_root.exists() {
        let canon_root = fs::canonicalize(&allowed_root).ok()?;
        if let Some(parent) = joined.parent()
            && parent.exists()
        {
            let canon_parent = fs::canonicalize(parent).ok()?;
            if !canon_parent.starts_with(&canon_root) {
                return None;
            }
            let file_name = joined.file_name()?;
            let reanchored = canon_parent.join(file_name);
            if let Ok(meta) = fs::symlink_metadata(&reanchored)
                && meta.file_type().is_symlink()
            {
                return None;
            }
            return Some(reanchored);
        }
    }
    Some(joined)
}

fn table_exists(conn: &Connection, table: &str) -> Result<bool, DbError> {
    let hit: bool = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?1)",
        [table],
        |r| r.get(0),
    )?;
    Ok(hit)
}

fn table_has_column(conn: &Connection, table: &str, column: &str) -> Result<bool, DbError> {
    let safe_table = table.replace('"', "");
    let mut stmt = conn.prepare(&format!("PRAGMA table_info(\"{safe_table}\")"))?;
    let mut rows = stmt.query([])?;
    while let Some(row) = rows.next()? {
        if row.get::<_, String>(1)? == column {
            return Ok(true);
        }
    }
    Ok(false)
}

pub fn read_live_memory_restore_snapshot(
    live_db_path: &Path,
) -> Result<MemoryRestoreSnapshot, DbError> {
    let conn = Connection::open_with_flags(live_db_path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    conn.execute_batch("PRAGMA busy_timeout = 5000;")?;
    let mut snapshot = MemoryRestoreSnapshot::default();

    if table_exists(&conn, "bot_memory_tombstones")? {
        let mut stmt = conn.prepare(
            "SELECT bot_id, note_id, rev, forgotten_at \
             FROM bot_memory_tombstones \
             ORDER BY bot_id ASC, note_id ASC",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(MemoryTombstoneRecord {
                bot_id: r.get(0)?,
                note_id: r.get(1)?,
                rev: r.get(2)?,
                forgotten_at: r.get(3)?,
            })
        })?;
        for row in rows {
            let record = row?;
            if record.rev < 1 || record.forgotten_at < 0 {
                return Err(DbError::Conflict {
                    code: "backup_verification_failed",
                    message: format!(
                        "Invalid live memory tombstone ({}, {}) rev={} forgotten_at={}",
                        record.bot_id, record.note_id, record.rev, record.forgotten_at
                    ),
                });
            }
            snapshot.tombstones.push(record);
        }
    }

    if table_exists(&conn, "bots")? && table_has_column(&conn, "bots", "memory_generation")? {
        let mut stmt = conn.prepare("SELECT bot_id, memory_generation FROM bots")?;
        let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))?;
        for row in rows {
            let (bot_id, generation) = row?;
            if generation < 1 {
                return Err(DbError::Conflict {
                    code: "backup_verification_failed",
                    message: format!("Invalid live bots.memory_generation for {bot_id}"),
                });
            }
            let entry = snapshot.memory_generations.entry(bot_id).or_insert(0);
            *entry = (*entry).max(generation);
        }
    }

    if table_exists(&conn, "bot_memory_generation_floors")? {
        let mut stmt = conn.prepare(
            "SELECT bot_id, min_generation, updated_at FROM bot_memory_generation_floors",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, i64>(2)?,
            ))
        })?;
        for row in rows {
            let (bot_id, generation, updated_at) = row?;
            if generation < 1 || updated_at < 0 {
                return Err(DbError::Conflict {
                    code: "backup_verification_failed",
                    message: format!("Invalid live bot_memory_generation_floors row for {bot_id}"),
                });
            }
            let entry = snapshot.memory_generations.entry(bot_id).or_insert(0);
            *entry = (*entry).max(generation);
        }
    }

    if table_exists(&conn, "bot_turn_contexts")?
        && table_has_column(&conn, "bot_turn_contexts", "memory_generation")?
    {
        let mut stmt = conn.prepare(
            "SELECT bot_id, MAX(memory_generation) FROM bot_turn_contexts GROUP BY bot_id",
        )?;
        let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))?;
        for row in rows {
            let (bot_id, generation) = row?;
            if generation >= 1 {
                let entry = snapshot.memory_generations.entry(bot_id).or_insert(0);
                *entry = (*entry).max(generation);
            }
        }
    }

    if table_exists(&conn, "bot_conversations")?
        && table_has_column(&conn, "bot_conversations", "resume_epoch")?
    {
        let mut stmt =
            conn.prepare("SELECT conversation_id, resume_epoch FROM bot_conversations")?;
        let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))?;
        for row in rows {
            let (conv_id, epoch) = row?;
            if epoch < 0 {
                return Err(DbError::Conflict {
                    code: "backup_verification_failed",
                    message: format!("Invalid live bot_conversations.resume_epoch for {conv_id}"),
                });
            }
            let entry = snapshot.resume_epochs.entry(conv_id).or_insert(0);
            *entry = (*entry).max(epoch);
        }
    }

    if table_exists(&conn, "bot_conversation_resume_floors")? {
        let mut stmt = conn.prepare(
            "SELECT conversation_id, min_resume_epoch, updated_at FROM bot_conversation_resume_floors",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, i64>(2)?,
            ))
        })?;
        for row in rows {
            let (conv_id, epoch, updated_at) = row?;
            if epoch < 0 || updated_at < 0 {
                return Err(DbError::Conflict {
                    code: "backup_verification_failed",
                    message: format!(
                        "Invalid live bot_conversation_resume_floors row for {conv_id}"
                    ),
                });
            }
            let entry = snapshot.resume_epochs.entry(conv_id).or_insert(0);
            *entry = (*entry).max(epoch);
        }
    }

    Ok(snapshot)
}

#[derive(Default)]
struct LiveDeletions {
    memory: MemoryRestoreSnapshot,
    purges: Vec<HistoryPurgeRecord>,
}

struct HistoryPurgeRecord {
    kind: String,
    owner_id: String,
    cursor_seq: i64,
    requested_ms: i64,
    done: i64,
    finished_ms: Option<i64>,
}

fn read_history_purges(conn: &Connection) -> Result<Vec<HistoryPurgeRecord>, DbError> {
    if !table_exists(conn, "history_purge")? {
        return Ok(Vec::new());
    }
    let mut stmt = conn.prepare(
        "SELECT kind, owner_id, cursor_seq, requested_ms, done, finished_ms FROM history_purge",
    )?;
    let rows = stmt
        .query_map([], |r| {
            Ok(HistoryPurgeRecord {
                kind: r.get(0)?,
                owner_id: r.get(1)?,
                cursor_seq: r.get(2)?,
                requested_ms: r.get(3)?,
                done: r.get(4)?,
                finished_ms: r.get(5)?,
            })
        })?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(rows)
}

fn read_live_history_purges(live_db_path: &Path) -> Result<Vec<HistoryPurgeRecord>, DbError> {
    let conn = Connection::open_with_flags(live_db_path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    conn.execute_batch("PRAGMA busy_timeout = 5000;")?;
    read_history_purges(&conn)
}

fn reapply_staged_history_purges(
    staged_db_path: &Path,
    live_purges: &[HistoryPurgeRecord],
) -> Result<(), DbError> {
    let conn = Connection::open(staged_db_path)?;
    conn.execute_batch(
        "PRAGMA foreign_keys = ON;
         PRAGMA busy_timeout = 5000;
         PRAGMA journal_mode = DELETE;",
    )?;
    configure_short_lived_cache_size(&conn)?;
    with_write_tx(&conn, |tx| {
        for rec in live_purges {
            tx.execute(
                "INSERT INTO history_purge (kind, owner_id, cursor_seq, requested_ms, done, finished_ms)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)
                 ON CONFLICT(kind, owner_id) DO NOTHING",
                params![
                    rec.kind,
                    rec.owner_id,
                    rec.cursor_seq,
                    rec.requested_ms,
                    rec.done,
                    rec.finished_ms
                ],
            )?;
        }
        for rec in read_history_purges(tx)? {
            hide_purged_history_on_conn(tx, &rec.kind, &rec.owner_id, rec.requested_ms)?;
            tx.execute(
                "UPDATE history_purge SET cursor_seq = -1, done = 0, finished_ms = NULL
                 WHERE kind = ?1 AND owner_id = ?2
                   AND EXISTS (
                       SELECT 1 FROM p4_room_messages WHERE ?1 = 'room' AND room_id = ?2
                       UNION ALL
                       SELECT 1 FROM bot_chat_messages
                       WHERE ?1 = 'bot_conversation' AND conversation_id = ?2
                       UNION ALL
                       SELECT 1 FROM items WHERE ?1 = 'session' AND session_id = ?2
                       UNION ALL
                       SELECT 1 FROM turns WHERE ?1 = 'session' AND session_id = ?2
                       UNION ALL
                       SELECT 1 FROM item_search WHERE ?1 = 'session' AND session_id = ?2
                   )",
                params![rec.kind, rec.owner_id],
            )?;
            tombstone_conversation_refs_on_conn(tx, &rec.kind, &rec.owner_id)?;
        }
        Ok(())
    })
}

fn hide_purged_history_on_conn(
    conn: &Connection,
    kind: &str,
    owner_id: &str,
    now: i64,
) -> Result<(), DbError> {
    if kind == "session" {
        return hide_deleted_session_on_conn(conn, owner_id, now);
    }
    if kind == "room" {
        conn.execute(
            "UPDATE p4_rooms
             SET state = 'ARCHIVED', turn_owner = NULL, archived_at = COALESCE(archived_at, ?1), updated_at = ?1
             WHERE room_id = ?2",
            params![now, owner_id],
        )?;
    } else {
        conn.execute(
            "UPDATE bot_conversations
             SET archived_at = COALESCE(archived_at, ?1), updated_at = ?1
             WHERE conversation_id = ?2",
            params![now, owner_id],
        )?;
    }
    conn.execute(
        "DELETE FROM blob_pin WHERE kind = 'chat_message' AND owner_id = ?1",
        [owner_id],
    )?;
    Ok(())
}

pub fn reconcile_staged_memory_tombstones(
    staged_db_path: &Path,
    live_snapshot: &MemoryRestoreSnapshot,
) -> Result<MemoryTombstoneSanitizationReport, DbError> {
    let now = now_millis();
    let mut expected_generations: BTreeMap<String, i64> = BTreeMap::new();
    let mut expected_resume_epochs: BTreeMap<String, i64> = BTreeMap::new();
    let report = {
        let conn = Connection::open(staged_db_path)?;
        conn.execute_batch(
            "PRAGMA foreign_keys = ON;
             PRAGMA busy_timeout = 5000;
             PRAGMA journal_mode = DELETE;",
        )?;
        configure_short_lived_cache_size(&conn)?;
        for required_table in [
            "bot_memory_tombstones",
            "bot_memory_generation_floors",
            "bot_conversation_resume_floors",
        ] {
            if !table_exists(&conn, required_table)? {
                return Err(DbError::Conflict {
                    code: "backup_verification_failed",
                    message: format!("Restored database is missing {required_table} table"),
                });
            }
        }
        let report = with_write_tx(&conn, |tx| {
            {
                let mut upsert = tx.prepare(
                    "INSERT INTO bot_memory_tombstones (bot_id, note_id, rev, forgotten_at) \
                     VALUES (?1, ?2, ?3, ?4) \
                     ON CONFLICT(bot_id, note_id) DO UPDATE SET \
                     rev = MAX(bot_memory_tombstones.rev, excluded.rev), \
                     forgotten_at = MAX(bot_memory_tombstones.forgotten_at, excluded.forgotten_at)",
                )?;
                for rec in &live_snapshot.tombstones {
                    upsert.execute(params![rec.bot_id, rec.note_id, rec.rev, rec.forgotten_at])?;
                }
            }

            let purged_memory_notes = if table_exists(tx, "p4_bot_memory_notes")? {
                tx.execute(
                    "DELETE FROM p4_bot_memory_notes \
                     WHERE EXISTS ( \
                         SELECT 1 FROM bot_memory_tombstones t \
                         WHERE t.bot_id = p4_bot_memory_notes.bot_id \
                           AND t.note_id = p4_bot_memory_notes.note_id \
                     )",
                    [],
                )?
            } else {
                0
            };

            let mut merged_gen_floors: BTreeMap<String, i64> = BTreeMap::new();
            let mut merged_gen_updated_at: BTreeMap<String, i64> = BTreeMap::new();
            {
                let mut stmt = tx.prepare(
                    "SELECT bot_id, min_generation, updated_at FROM bot_memory_generation_floors",
                )?;
                let rows = stmt.query_map([], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, i64>(1)?,
                        r.get::<_, i64>(2)?,
                    ))
                })?;
                for row in rows {
                    let (bot_id, generation, updated_at) = row?;
                    if generation < 1 || updated_at < 0 {
                        return Err(DbError::Conflict {
                            code: "backup_verification_failed",
                            message: format!(
                                "Invalid backup bot_memory_generation_floors row for {bot_id}"
                            ),
                        });
                    }
                    let ts_entry = merged_gen_updated_at.entry(bot_id.clone()).or_insert(0);
                    *ts_entry = (*ts_entry).max(updated_at);
                    let entry = merged_gen_floors.entry(bot_id).or_insert(0);
                    *entry = (*entry).max(generation);
                }
            }
            if table_exists(tx, "bot_turn_contexts")?
                && table_has_column(tx, "bot_turn_contexts", "memory_generation")?
            {
                let mut stmt = tx.prepare(
                    "SELECT bot_id, MAX(memory_generation) FROM bot_turn_contexts GROUP BY bot_id",
                )?;
                let rows =
                    stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))?;
                for row in rows {
                    let (bot_id, generation) = row?;
                    if generation >= 1 {
                        let entry = merged_gen_floors.entry(bot_id).or_insert(0);
                        *entry = (*entry).max(generation);
                    }
                }
            }
            for (bot_id, &live_gen) in &live_snapshot.memory_generations {
                let entry = merged_gen_floors.entry(bot_id.clone()).or_insert(0);
                *entry = (*entry).max(live_gen);
            }

            let mut bumped_memory_generations = 0usize;
            if table_exists(tx, "bots")? && table_has_column(tx, "bots", "memory_generation")? {
                let bots: Vec<(String, i64)> = {
                    let mut stmt = tx.prepare("SELECT bot_id, memory_generation FROM bots")?;
                    let rows =
                        stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))?;
                    rows.collect::<Result<Vec<_>, _>>()?
                };
                let has_updated_at = table_has_column(tx, "bots", "updated_at")?;
                for (bot_id, backup_gen) in bots {
                    if backup_gen < 1 {
                        return Err(DbError::Conflict {
                            code: "backup_verification_failed",
                            message: format!("Invalid backup bots.memory_generation for {bot_id}"),
                        });
                    }
                    let floor_gen = merged_gen_floors.get(&bot_id).copied().unwrap_or(0);
                    let next_gen = backup_gen.max(floor_gen) + 1;
                    if has_updated_at {
                        tx.execute(
                            "UPDATE bots SET memory_generation = ?1, updated_at = ?2 WHERE bot_id = ?3",
                            params![next_gen, now, bot_id],
                        )?;
                    } else {
                        tx.execute(
                            "UPDATE bots SET memory_generation = ?1 WHERE bot_id = ?2",
                            params![next_gen, bot_id],
                        )?;
                    }
                    merged_gen_floors.insert(bot_id.clone(), next_gen);
                    expected_generations.insert(bot_id, next_gen);
                    bumped_memory_generations += 1;
                }
            }

            {
                let mut upsert_gen = tx.prepare(
                    "INSERT INTO bot_memory_generation_floors (bot_id, min_generation, updated_at) \
                     VALUES (?1, ?2, ?3) \
                     ON CONFLICT(bot_id) DO UPDATE SET \
                     min_generation = MAX(bot_memory_generation_floors.min_generation, excluded.min_generation), \
                     updated_at = MAX(bot_memory_generation_floors.updated_at, excluded.updated_at)",
                )?;
                for (bot_id, &min_gen) in &merged_gen_floors {
                    if min_gen >= 1 {
                        let floor_ts = merged_gen_updated_at
                            .get(bot_id)
                            .copied()
                            .unwrap_or(0)
                            .max(now);
                        upsert_gen.execute(params![bot_id, min_gen, floor_ts])?;
                    }
                }
            }

            let mut merged_resume_floors: BTreeMap<String, i64> = BTreeMap::new();
            let mut merged_resume_updated_at: BTreeMap<String, i64> = BTreeMap::new();
            {
                let mut stmt = tx.prepare(
                    "SELECT conversation_id, min_resume_epoch, updated_at FROM bot_conversation_resume_floors",
                )?;
                let rows = stmt.query_map([], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, i64>(1)?,
                        r.get::<_, i64>(2)?,
                    ))
                })?;
                for row in rows {
                    let (conv_id, epoch, updated_at) = row?;
                    if epoch < 0 || updated_at < 0 {
                        return Err(DbError::Conflict {
                            code: "backup_verification_failed",
                            message: format!(
                                "Invalid backup bot_conversation_resume_floors row for {conv_id}"
                            ),
                        });
                    }
                    let ts_entry = merged_resume_updated_at.entry(conv_id.clone()).or_insert(0);
                    *ts_entry = (*ts_entry).max(updated_at);
                    let entry = merged_resume_floors.entry(conv_id).or_insert(0);
                    *entry = (*entry).max(epoch);
                }
            }
            for (conv_id, &live_epoch) in &live_snapshot.resume_epochs {
                let entry = merged_resume_floors.entry(conv_id.clone()).or_insert(0);
                *entry = (*entry).max(live_epoch);
            }

            let mut cleared_resume_tokens = 0usize;
            let mut bumped_resume_epochs = 0usize;
            if table_exists(tx, "bot_conversations")?
                && table_has_column(tx, "bot_conversations", "resume_token")?
                && table_has_column(tx, "bot_conversations", "resume_binding_hash")?
                && table_has_column(tx, "bot_conversations", "resume_epoch")?
            {
                let conversations: Vec<(String, i64, bool)> = {
                    let mut stmt = tx.prepare(
                        "SELECT conversation_id, resume_epoch, \
                         (resume_token IS NOT NULL OR resume_binding_hash IS NOT NULL) \
                         FROM bot_conversations",
                    )?;
                    let rows = stmt.query_map([], |r| {
                        Ok((
                            r.get::<_, String>(0)?,
                            r.get::<_, i64>(1)?,
                            r.get::<_, i64>(2)? != 0,
                        ))
                    })?;
                    rows.collect::<Result<Vec<_>, _>>()?
                };
                let has_updated_at = table_has_column(tx, "bot_conversations", "updated_at")?;
                for (conv_id, backup_epoch, had_token) in conversations {
                    if backup_epoch < 0 {
                        return Err(DbError::Conflict {
                            code: "backup_verification_failed",
                            message: format!(
                                "Invalid backup bot_conversations.resume_epoch for {conv_id}"
                            ),
                        });
                    }
                    let floor_epoch = merged_resume_floors.get(&conv_id).copied().unwrap_or(0);
                    let next_epoch = backup_epoch.max(floor_epoch) + 1;
                    if has_updated_at {
                        tx.execute(
                            "UPDATE bot_conversations \
                             SET resume_token = NULL, \
                                 resume_binding_hash = NULL, \
                                 resume_epoch = ?1, \
                                 updated_at = ?2 \
                             WHERE conversation_id = ?3",
                            params![next_epoch, now, conv_id],
                        )?;
                    } else {
                        tx.execute(
                            "UPDATE bot_conversations \
                             SET resume_token = NULL, \
                                 resume_binding_hash = NULL, \
                                 resume_epoch = ?1 \
                             WHERE conversation_id = ?2",
                            params![next_epoch, conv_id],
                        )?;
                    }
                    if had_token {
                        cleared_resume_tokens += 1;
                    }
                    bumped_resume_epochs += 1;
                    merged_resume_floors.insert(conv_id.clone(), next_epoch);
                    expected_resume_epochs.insert(conv_id, next_epoch);
                }
            }

            {
                let mut upsert_resume = tx.prepare(
                    "INSERT INTO bot_conversation_resume_floors (conversation_id, min_resume_epoch, updated_at) \
                     VALUES (?1, ?2, ?3) \
                     ON CONFLICT(conversation_id) DO UPDATE SET \
                     min_resume_epoch = MAX(bot_conversation_resume_floors.min_resume_epoch, excluded.min_resume_epoch), \
                     updated_at = MAX(bot_conversation_resume_floors.updated_at, excluded.updated_at)",
                )?;
                for (conv_id, &min_epoch) in &merged_resume_floors {
                    if min_epoch >= 0 {
                        let floor_ts = merged_resume_updated_at
                            .get(conv_id)
                            .copied()
                            .unwrap_or(0)
                            .max(now);
                        upsert_resume.execute(params![conv_id, min_epoch, floor_ts])?;
                    }
                }
            }

            let preserved_count: i64 =
                tx.query_row("SELECT COUNT(*) FROM bot_memory_tombstones", [], |r| {
                    r.get(0)
                })?;

            Ok(MemoryTombstoneSanitizationReport {
                preserved_tombstones: usize::try_from(preserved_count).unwrap_or(0),
                purged_memory_notes,
                cleared_resume_tokens,
                bumped_resume_epochs,
                bumped_memory_generations,
                cleared_projected_memory_files: 0,
            })
        })?;
        conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);")?;
        report
    };

    for suffix in ["-wal", "-shm"] {
        let sidecar = PathBuf::from(format!("{}{suffix}", staged_db_path.display()));
        let _ = fs::remove_file(sidecar);
    }

    let ro = Connection::open_with_flags(staged_db_path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    ro.execute_batch("PRAGMA busy_timeout = 5000;")?;
    configure_short_lived_cache_size(&ro)?;

    if table_exists(&ro, "p4_bot_memory_notes")? {
        let leaked: i64 = ro.query_row(
            "SELECT COUNT(*) \
             FROM p4_bot_memory_notes n \
             INNER JOIN bot_memory_tombstones t \
                 ON t.bot_id = n.bot_id AND t.note_id = n.note_id",
            [],
            |r| r.get(0),
        )?;
        if leaked != 0 {
            return Err(DbError::Conflict {
                code: "backup_verification_failed",
                message: format!(
                    "Post-restore verification failed: {leaked} tombstoned memory notes remain"
                ),
            });
        }
    }

    for rec in &live_snapshot.tombstones {
        let found: Option<(i64, i64)> = ro
            .query_row(
                "SELECT rev, forgotten_at FROM bot_memory_tombstones \
                 WHERE bot_id = ?1 AND note_id = ?2 LIMIT 1",
                params![rec.bot_id, rec.note_id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        match found {
            Some((rev, forgotten_at)) if rev >= rec.rev && forgotten_at >= rec.forgotten_at => {}
            _ => {
                return Err(DbError::Conflict {
                    code: "backup_verification_failed",
                    message: format!(
                        "Post-restore verification failed: missing memory tombstone ({}, {})",
                        rec.bot_id, rec.note_id
                    ),
                });
            }
        }
    }

    for (bot_id, &live_gen) in &live_snapshot.memory_generations {
        let stored_floor: Option<i64> = ro
            .query_row(
                "SELECT min_generation FROM bot_memory_generation_floors WHERE bot_id = ?1 LIMIT 1",
                [bot_id],
                |r| r.get(0),
            )
            .optional()?;
        if stored_floor.is_none_or(|g| g < live_gen) {
            return Err(DbError::Conflict {
                code: "backup_verification_failed",
                message: format!(
                    "Post-restore verification failed: missing memory generation floor for {bot_id}"
                ),
            });
        }
    }

    if !expected_generations.is_empty() {
        let mut stmt = ro.prepare("SELECT bot_id, memory_generation FROM bots")?;
        let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))?;
        for row in rows {
            let (bot_id, actual_gen) = row?;
            if let Some(&expected_gen) = expected_generations.get(&bot_id)
                && actual_gen != expected_gen
            {
                return Err(DbError::Conflict {
                    code: "backup_verification_failed",
                    message: format!(
                        "Post-restore verification failed: bots.memory_generation mismatch for {bot_id}"
                    ),
                });
            }
        }
    }

    for (conv_id, &live_epoch) in &live_snapshot.resume_epochs {
        let stored_floor: Option<i64> = ro
            .query_row(
                "SELECT min_resume_epoch FROM bot_conversation_resume_floors \
                 WHERE conversation_id = ?1 LIMIT 1",
                [conv_id],
                |r| r.get(0),
            )
            .optional()?;
        if stored_floor.is_none_or(|e| e < live_epoch) {
            return Err(DbError::Conflict {
                code: "backup_verification_failed",
                message: format!(
                    "Post-restore verification failed: missing resume epoch floor for {conv_id}"
                ),
            });
        }
    }

    if table_exists(&ro, "bot_conversations")?
        && table_has_column(&ro, "bot_conversations", "resume_token")?
        && table_has_column(&ro, "bot_conversations", "resume_binding_hash")?
    {
        let remaining_tokens: i64 = ro.query_row(
            "SELECT COUNT(*) FROM bot_conversations \
             WHERE resume_token IS NOT NULL OR resume_binding_hash IS NOT NULL",
            [],
            |r| r.get(0),
        )?;
        if remaining_tokens != 0 {
            return Err(DbError::Conflict {
                code: "backup_verification_failed",
                message: format!(
                    "Post-restore verification failed: {remaining_tokens} stale bot resume tokens remain"
                ),
            });
        }
        if !expected_resume_epochs.is_empty() {
            let mut stmt =
                ro.prepare("SELECT conversation_id, resume_epoch FROM bot_conversations")?;
            let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))?;
            for row in rows {
                let (conv_id, actual_epoch) = row?;
                if let Some(&expected_epoch) = expected_resume_epochs.get(&conv_id)
                    && actual_epoch != expected_epoch
                {
                    return Err(DbError::Conflict {
                        code: "backup_verification_failed",
                        message: format!(
                            "Post-restore verification failed: bot_conversations.resume_epoch mismatch for {conv_id}"
                        ),
                    });
                }
            }
        }
    }

    let mut fk_stmt = ro.prepare("PRAGMA foreign_key_check;")?;
    let mut fk_rows = fk_stmt.query([])?;
    if let Some(first) = fk_rows.next()? {
        let table: String = first.get(0).unwrap_or_default();
        return Err(DbError::ForeignKeyCheck(format!("table={table}")));
    }

    Ok(report)
}

pub struct VerifiedOfflineServerLock {
    lock_path: PathBuf,
    #[cfg(unix)]
    dev: u64,
    #[cfg(unix)]
    ino: u64,
}

impl VerifiedOfflineServerLock {
    pub fn verify_owned_lock_file(lock_path: &Path) -> Result<Self, DbError> {
        let valid_name = lock_path
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| n == "desk.server.lock");
        if !valid_name {
            return Err(DbError::Conflict {
                code: "server_lock_required",
                message: "Offline restore requires an owned desk.server.lock file".to_string(),
            });
        }
        let meta = fs::symlink_metadata(lock_path).map_err(|err| DbError::Conflict {
            code: "server_lock_required",
            message: format!("Failed to verify desk.server.lock: {err}"),
        })?;
        if meta.file_type().is_symlink() || !meta.is_file() {
            return Err(DbError::Conflict {
                code: "server_lock_required",
                message: "desk.server.lock must be a regular non-symlink file".to_string(),
            });
        }
        let raw = fs::read_to_string(lock_path).map_err(|err| DbError::Conflict {
            code: "server_lock_required",
            message: format!("Failed to read desk.server.lock: {err}"),
        })?;
        let pid = raw.trim().parse::<u32>().ok();
        if pid != Some(std::process::id()) {
            return Err(DbError::Conflict {
                code: "server_lock_required",
                message: "desk.server.lock is not owned by the current offline restore process"
                    .to_string(),
            });
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            Ok(Self {
                lock_path: lock_path.to_path_buf(),
                dev: meta.dev(),
                ino: meta.ino(),
            })
        }
        #[cfg(not(unix))]
        {
            Ok(Self {
                lock_path: lock_path.to_path_buf(),
            })
        }
    }

    pub fn verify_still_owned(&self) -> Result<(), DbError> {
        let rechecked = Self::verify_owned_lock_file(&self.lock_path)?;
        #[cfg(unix)]
        if rechecked.dev != self.dev || rechecked.ino != self.ino {
            return Err(DbError::Conflict {
                code: "server_lock_required",
                message: "desk.server.lock identity changed during offline restore".to_string(),
            });
        }
        #[cfg(not(unix))]
        let _ = rechecked;
        Ok(())
    }
}

pub fn apply_migrations_to_staged_db_path(
    staged_db_path: &Path,
    migrations_dir: Option<&Path>,
) -> Result<(), DbError> {
    let stage_conn = Connection::open(staged_db_path)?;
    configure_short_lived_cache_size(&stage_conn)?;
    crate::migrate::apply_migrations_to_staging_conn(&stage_conn, migrations_dir)
}

fn cleanup_sqlite_staging_files(path: &Path) {
    let _ = fs::remove_file(path);
    let wal = PathBuf::from(format!("{}-wal", path.display()));
    let shm = PathBuf::from(format!("{}-shm", path.display()));
    let _ = fs::remove_file(wal);
    let _ = fs::remove_file(shm);
}

fn prepare_staged_backup_file<T>(
    db_path: &Path,
    backup_path: &Path,
    backup_byte_len: u64,
    migrations_dir: Option<&Path>,
    staged_path: &Path,
    live: &LiveDeletions,
    sanitize_staged: impl FnOnce(&Path, &Path) -> Result<T, DbError>,
) -> Result<(T, MemoryTombstoneSanitizationReport), DbError> {
    cleanup_sqlite_staging_files(staged_path);
    fs::copy(backup_path, staged_path)?;

    let prep_result = (|| -> Result<(T, MemoryTombstoneSanitizationReport), DbError> {
        {
            use std::io::Read as _;
            let mut hdr = [0u8; 16];
            let mut f = fs::File::open(staged_path)?;
            if backup_byte_len < 16
                || f.read_exact(&mut hdr).is_err()
                || &hdr != b"SQLite format 3\0"
            {
                return Err(DbError::InvalidInput {
                    code: "invalid_backup_file",
                    message: "Backup file is not a valid SQLite database".to_string(),
                });
            }
        }
        verify_sqlite_snapshot_readonly(staged_path, false).map_err(|err| match err {
            DbError::Sqlite(sq) => DbError::Conflict {
                code: "backup_verification_failed",
                message: format!("Backup SQLite verification failed: {sq}"),
            },
            other => other,
        })?;
        {
            let ro = Connection::open_with_flags(staged_path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
            let has_bots: Option<i64> = ro
                .query_row(
                    "SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'bots' LIMIT 1",
                    [],
                    |r| r.get(0),
                )
                .optional()?;
            let has_flags: Option<i64> = ro
                .query_row(
                    "SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'desk_flags' LIMIT 1",
                    [],
                    |r| r.get(0),
                )
                .optional()?;
            if has_bots.is_none() || has_flags.is_none() {
                return Err(DbError::InvalidInput {
                    code: "invalid_backup_schema",
                    message: "Backup database is missing required Desk tables".to_string(),
                });
            }
        }
        {
            let stage_conn = Connection::open(staged_path)?;
            configure_short_lived_cache_size(&stage_conn)?;
            crate::migrate::apply_migrations_to_staging_conn(&stage_conn, migrations_dir)?;
        }
        let outcome = sanitize_staged(db_path, staged_path)?;
        let memory_report = reconcile_staged_memory_tombstones(staged_path, &live.memory)?;
        reapply_staged_history_purges(staged_path, &live.purges)?;
        verify_sqlite_snapshot_readonly(staged_path, false)?;
        fsync_file(staged_path)?;
        Ok((outcome, memory_report))
    })();

    if prep_result.is_err() {
        cleanup_sqlite_staging_files(staged_path);
    }
    prep_result
}

pub fn restore_offline_verified_backup_staged<T>(
    offline_lock: &VerifiedOfflineServerLock,
    db_path: &Path,
    backup_path: &Path,
    migrations_dir: Option<&Path>,
    sanitize_staged: impl FnOnce(&Path, &Path) -> Result<T, DbError>,
) -> Result<(T, MemoryTombstoneSanitizationReport), DbError> {
    offline_lock.verify_still_owned()?;
    let meta = fs::symlink_metadata(backup_path).map_err(|err| {
        if err.kind() == std::io::ErrorKind::NotFound {
            DbError::NotFound {
                code: "backup_not_found",
                message: "Backup file not found".to_string(),
            }
        } else {
            DbError::Io(err)
        }
    })?;
    if meta.file_type().is_symlink() || !meta.is_file() {
        return Err(DbError::InvalidInput {
            code: "invalid_backup_file",
            message: "Backup path must be a regular non-symlink file".to_string(),
        });
    }

    let mut live_journal_guard = LiveJournalModeGuard::new(db_path);
    let live = if db_path.is_file() {
        {
            let live_conn = Connection::open(db_path)?;
            live_conn.execute_batch("PRAGMA busy_timeout = 5000;")?;
            let (busy, log_frames, checkpointed_frames): (i64, i64, i64) =
                live_conn.query_row("PRAGMA wal_checkpoint(TRUNCATE);", [], |r| {
                    Ok((r.get(0)?, r.get(1)?, r.get(2)?))
                })?;
            if busy != 0 || log_frames != checkpointed_frames {
                return Err(DbError::Conflict {
                    code: "wal_checkpoint_incomplete",
                    message: format!(
                        "Incomplete WAL checkpoint before offline backup restore (busy={busy}, log={log_frames}, checkpointed={checkpointed_frames})"
                    ),
                });
            }
            let previous_mode: String =
                live_conn.query_row("PRAGMA journal_mode;", [], |r| r.get(0))?;
            live_journal_guard.restore_wal = previous_mode.eq_ignore_ascii_case("wal");
            live_conn.execute_batch("PRAGMA journal_mode = DELETE;")?;
        }
        LiveDeletions {
            memory: read_live_memory_restore_snapshot(db_path)?,
            purges: read_live_history_purges(db_path)?,
        }
    } else {
        LiveDeletions::default()
    };

    let file_name = db_path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("agentflow.db");
    let parent = db_path.parent().unwrap_or_else(|| Path::new("."));
    let nonce = crate::write::new_uuid();
    let staged_path = parent.join(format!("{file_name}.restore-{nonce}.staging"));
    let fallback_path = parent.join(format!("{file_name}.restore-{nonce}.bak"));

    let (outcome, mut memory_report) = prepare_staged_backup_file(
        db_path,
        backup_path,
        meta.len(),
        migrations_dir,
        &staged_path,
        &live,
        sanitize_staged,
    )?;

    if let Err(err) = offline_lock.verify_still_owned() {
        cleanup_sqlite_staging_files(&staged_path);
        return Err(err);
    }

    let mut staged_projections = match StagedMemoryProjectionCleanup::stage(parent, &nonce) {
        Ok(s) => s,
        Err(err) => {
            cleanup_sqlite_staging_files(&staged_path);
            return Err(err);
        }
    };
    memory_report.cleared_projected_memory_files = staged_projections.staged_count();

    let had_live_db = db_path.is_file();
    if had_live_db
        && let Err(err) = fs::copy(db_path, &fallback_path).and_then(|_| {
            fsync_file(&fallback_path).map_err(|e| match e {
                DbError::Io(io) => io,
                other => std::io::Error::other(other.to_string()),
            })
        })
    {
        staged_projections.rollback();
        cleanup_sqlite_staging_files(&staged_path);
        let _ = fs::remove_file(&fallback_path);
        return Err(DbError::Io(err));
    }

    for suffix in ["-wal", "-shm"] {
        let sidecar = parent.join(format!("{file_name}{suffix}"));
        if sidecar.exists() {
            let _ = fs::remove_file(sidecar);
        }
    }

    if let Err(err) = fs::rename(&staged_path, db_path) {
        staged_projections.rollback();
        cleanup_sqlite_staging_files(&staged_path);
        let _ = fs::remove_file(&fallback_path);
        return Err(DbError::Io(err));
    }
    if let Err(err) = fsync_dir(parent) {
        let restored_original = if had_live_db {
            fs::rename(&fallback_path, db_path).is_ok()
        } else {
            fs::remove_file(db_path).is_ok()
        };
        if restored_original {
            let _ = fsync_dir(parent);
            staged_projections.rollback();
        } else {
            live_journal_guard.disarm();
            staged_projections.commit();
        }
        return Err(err);
    }

    if let Err(err) = verify_sqlite_snapshot_readonly(db_path, false) {
        for suffix in ["-wal", "-shm"] {
            let sidecar = parent.join(format!("{file_name}{suffix}"));
            let _ = fs::remove_file(sidecar);
        }
        let restored_original = if had_live_db {
            fs::rename(&fallback_path, db_path).is_ok()
        } else {
            fs::remove_file(db_path).is_ok()
        };
        if restored_original {
            let _ = fsync_dir(parent);
            staged_projections.rollback();
        } else {
            live_journal_guard.disarm();
            staged_projections.commit();
        }
        return Err(err);
    }

    live_journal_guard.disarm();
    staged_projections.commit();
    let _ = fs::remove_file(&fallback_path);
    Ok((outcome, memory_report))
}

struct LiveJournalModeGuard<'a> {
    db_path: &'a Path,
    restore_wal: bool,
}

impl<'a> LiveJournalModeGuard<'a> {
    fn new(db_path: &'a Path) -> Self {
        Self {
            db_path,
            restore_wal: false,
        }
    }

    fn disarm(&mut self) {
        self.restore_wal = false;
    }
}

impl Drop for LiveJournalModeGuard<'_> {
    fn drop(&mut self) {
        if !self.restore_wal || !self.db_path.is_file() {
            return;
        }
        if let Ok(conn) = Connection::open(self.db_path) {
            let _ = conn.execute_batch(
                "PRAGMA busy_timeout = 5000;
                 PRAGMA journal_mode = WAL;",
            );
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
struct MigrationParitySnapshot {
    table_counts: Vec<(&'static str, i64)>,
    bot_run_chain_heads: Vec<(String, i64, String)>,
}

fn capture_migration_parity(conn: &Connection) -> Result<MigrationParitySnapshot, DbError> {
    const CHECKED_TABLES: [&str; 6] = [
        "events",
        "p4_room_messages",
        "bot_chat_messages",
        "bot_run_events",
        "bot_stream",
        "sessions",
    ];
    let mut table_counts = Vec::with_capacity(CHECKED_TABLES.len());
    for table in CHECKED_TABLES {
        if table_exists(conn, table)? {
            let count: i64 =
                conn.query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |r| r.get(0))?;
            table_counts.push((table, count));
        }
    }
    let mut bot_run_chain_heads = Vec::new();
    if table_exists(conn, "bot_run_events")? {
        let mut stmt = conn.prepare(
            "SELECT e.run_id, e.seq, e.sha256
             FROM bot_run_events e
             INNER JOIN (
                 SELECT run_id, MAX(seq) AS max_seq
                 FROM bot_run_events
                 GROUP BY run_id
             ) h ON h.run_id = e.run_id AND h.max_seq = e.seq
             ORDER BY e.run_id ASC",
        )?;
        bot_run_chain_heads = stmt
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
            .collect::<Result<Vec<_>, _>>()?;
    }
    Ok(MigrationParitySnapshot {
        table_counts,
        bot_run_chain_heads,
    })
}

fn fsync_file(path: &Path) -> Result<(), DbError> {
    fs::File::open(path)?.sync_all()?;
    Ok(())
}

#[cfg(unix)]
fn fsync_dir(dir: &Path) -> Result<(), DbError> {
    let file = fs::File::open(dir)?;
    if let Err(err) = file.sync_all() {
        let ignore = matches!(
            err.kind(),
            std::io::ErrorKind::InvalidInput | std::io::ErrorKind::IsADirectory
        ) || matches!(err.raw_os_error(), Some(9 | 21 | 22));
        if !ignore {
            return Err(err.into());
        }
    }
    Ok(())
}

#[cfg(not(unix))]
fn fsync_dir(_dir: &Path) -> Result<(), DbError> {
    Ok(())
}

pub fn verify_sqlite_snapshot_readonly(
    target_path: &Path,
    require_incremental: bool,
) -> Result<VerifiedBackupMeta, DbError> {
    let ro = Connection::open_with_flags(target_path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    ro.execute_batch("PRAGMA busy_timeout = 5000;")?;
    configure_short_lived_cache_size(&ro)?;
    if require_incremental {
        let mode: i64 = ro.query_row("PRAGMA auto_vacuum;", [], |r| r.get(0))?;
        if mode != 2 {
            return Err(DbError::Conflict {
                code: "auto_vacuum_verification_failed",
                message: format!("Expected auto_vacuum=2 after staging migration, got {mode}"),
            });
        }
    }
    let integrity: String = ro.query_row("PRAGMA integrity_check;", [], |r| r.get(0))?;
    if !integrity.eq_ignore_ascii_case("ok") {
        return Err(DbError::Conflict {
            code: "sqlite_integrity_failed",
            message: format!("SQLite integrity_check failed: {integrity}"),
        });
    }
    let mut fk_stmt = ro.prepare("PRAGMA foreign_key_check;")?;
    let mut fk_rows = fk_stmt.query([])?;
    if let Some(first) = fk_rows.next()? {
        let table: String = first.get(0).unwrap_or_default();
        return Err(DbError::ForeignKeyCheck(format!("table={table}")));
    }
    drop(fk_rows);
    drop(fk_stmt);
    let byte_len = fs::metadata(target_path)?.len();
    Ok(VerifiedBackupMeta {
        backup_path: target_path.to_path_buf(),
        byte_len,
        integrity_ok: true,
        foreign_keys_ok: true,
    })
}

/// Migrates an offline SQLite database from `auto_vacuum=NONE` to `INCREMENTAL` via a same-filesystem verified staging copy.
/// Callers MUST hold `desk.server.lock` with zero open `DeskDb` connections and sufficient free disk (`>= 2 GiB + 2 * db_size`).
pub fn migrate_db_to_incremental_auto_vacuum_staged(
    db_path: &Path,
) -> Result<StagedAutoVacuumOutcome, DbError> {
    if !db_path.is_file() {
        return Ok(StagedAutoVacuumOutcome::AlreadyIncremental);
    }
    let src_parity = {
        let src_conn = Connection::open(db_path)?;
        src_conn.execute_batch("PRAGMA busy_timeout = 5000;")?;
        let current_mode: i64 = src_conn.query_row("PRAGMA auto_vacuum;", [], |r| r.get(0))?;
        if current_mode == 2 {
            return Ok(StagedAutoVacuumOutcome::AlreadyIncremental);
        }
        let (busy, log_frames, checkpointed_frames): (i64, i64, i64) =
            src_conn.query_row("PRAGMA wal_checkpoint(TRUNCATE);", [], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?))
            })?;
        if busy != 0 || log_frames != checkpointed_frames {
            return Err(DbError::Conflict {
                code: "wal_checkpoint_incomplete",
                message: format!(
                    "Incomplete WAL checkpoint before staged auto_vacuum migration (busy={busy}, log={log_frames}, checkpointed={checkpointed_frames})"
                ),
            });
        }
        capture_migration_parity(&src_conn)?
    };

    let file_name = db_path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("agentflow.db");
    let parent = db_path.parent().unwrap_or_else(|| Path::new("."));
    let staging_path = parent.join(format!("{file_name}.autovac.staging"));
    if staging_path.exists() {
        fs::remove_file(&staging_path)?;
    }

    fs::copy(db_path, &staging_path)?;

    let stage_result = (|| -> Result<u64, DbError> {
        {
            let stage_conn = Connection::open(&staging_path)?;
            configure_short_lived_cache_size(&stage_conn)?;
            stage_conn.execute_batch(
                "PRAGMA busy_timeout = 5000;
                 PRAGMA journal_mode = DELETE;
                 PRAGMA auto_vacuum = INCREMENTAL;
                 VACUUM;",
            )?;
        }
        let verified = verify_sqlite_snapshot_readonly(&staging_path, true)?;
        let ro = Connection::open_with_flags(&staging_path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        configure_short_lived_cache_size(&ro)?;
        let dst_parity = capture_migration_parity(&ro)?;
        if dst_parity != src_parity {
            return Err(DbError::Conflict {
                code: "staging_row_count_mismatch",
                message: "Staging verification parity mismatch".to_string(),
            });
        }
        drop(ro);
        fsync_file(&staging_path)?;
        Ok(verified.byte_len)
    })();

    match stage_result {
        Ok(bytes) => {
            for suffix in ["-wal", "-shm"] {
                let sidecar = parent.join(format!("{file_name}{suffix}"));
                if sidecar.exists() {
                    fs::remove_file(sidecar)?;
                }
            }
            fs::rename(&staging_path, db_path)?;
            fsync_dir(parent)?;
            Ok(StagedAutoVacuumOutcome::Migrated {
                staging_verified_bytes: bytes,
            })
        }
        Err(err) => {
            let _ = fs::remove_file(&staging_path);
            Err(err)
        }
    }
}

/// Creates a verified SQLite backup from `db_path` using a dedicated short-lived connection without holding `DeskDb`'s global mutex.
pub fn vacuum_into_verified_from_path(
    db_path: &Path,
    target_path: &Path,
) -> Result<VerifiedBackupMeta, DbError> {
    if let Some(parent) = target_path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent)?;
    }
    if target_path.exists() {
        fs::remove_file(target_path)?;
    }
    let escaped = target_path.to_string_lossy().replace('\'', "''");
    {
        let conn = Connection::open(db_path)?;
        conn.execute_batch("PRAGMA busy_timeout = 5000;")?;
        configure_short_lived_cache_size(&conn)?;
        conn.execute_batch(&format!("VACUUM INTO '{escaped}';"))?;
    }
    match verify_sqlite_snapshot_readonly(target_path, false) {
        Ok(meta) => {
            fsync_file(target_path)?;
            Ok(meta)
        }
        Err(err) => {
            let _ = fs::remove_file(target_path);
            Err(err)
        }
    }
}

impl DeskDb {
    pub fn migrations_dir(&self) -> Option<&Path> {
        self.migrations_dir.as_deref()
    }

    /// Persists the highest event sequence processed by a named projection consumer.
    pub fn record_projection_mark(&self, consumer: &str, through_seq: i64) -> Result<(), DbError> {
        let name = consumer.trim();
        if name.is_empty() || through_seq < 0 {
            return Err(DbError::InvalidInput {
                code: "invalid_projection_mark",
                message: "consumer and non-negative through_seq are required".to_string(),
            });
        }
        let now = now_millis();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                tx.execute(
                    "INSERT INTO projection_mark (consumer, through_seq, updated_at)
                     VALUES (?1, ?2, ?3)
                     ON CONFLICT(consumer) DO UPDATE SET
                        through_seq = MAX(projection_mark.through_seq, excluded.through_seq),
                        updated_at = excluded.updated_at",
                    params![name, through_seq, now],
                )?;
                Ok(())
            })
        })
    }

    /// Prunes at most `batch_limit` (capped at 50) old `events` rows while preserving recent 7 days, latest 10,000 rows, broadcast watermark, and required `projection_mark` consumers.
    pub fn prune_events_batch(
        &self,
        cutoff_iso: &str,
        max_broadcast_seq: i64,
        required_consumers: &[&str],
        batch_limit: usize,
    ) -> Result<EventsPruneOutcome, DbError> {
        if max_broadcast_seq <= 0 {
            return Ok(EventsPruneOutcome {
                deleted_rows: 0,
                safe_watermark: None,
            });
        }
        let cap = batch_limit.clamp(1, MAINTENANCE_BATCH_ROWS);
        let res = self.try_with_conn_maintenance(|conn| {
            with_write_tx(conn, |tx| {
                let mut watermark = max_broadcast_seq;
                for consumer in required_consumers {
                    let mark: Option<i64> = tx
                        .query_row(
                            "SELECT through_seq FROM projection_mark WHERE consumer = ?1 LIMIT 1",
                            [consumer],
                            |r| r.get(0),
                        )
                        .optional()?;
                    let Some(seq) = mark.filter(|&s| s > 0) else {
                        return Ok(EventsPruneOutcome {
                            deleted_rows: 0,
                            safe_watermark: None,
                        });
                    };
                    watermark = watermark.min(seq);
                }

                let keep_floor_seq: Option<i64> = tx
                    .query_row(
                        "SELECT seq FROM events ORDER BY seq DESC LIMIT 1 OFFSET ?1",
                        [EVENTS_MIN_RETAIN_ROWS - 1],
                        |r| r.get(0),
                    )
                    .optional()?;
                let Some(floor_seq) = keep_floor_seq else {
                    return Ok(EventsPruneOutcome {
                        deleted_rows: 0,
                        safe_watermark: Some(watermark),
                    });
                };

                let prune_ceiling = watermark.min(floor_seq.saturating_sub(1));
                if prune_ceiling <= 0 {
                    return Ok(EventsPruneOutcome {
                        deleted_rows: 0,
                        safe_watermark: Some(watermark),
                    });
                }

                let mut stmt = tx.prepare(
                    "SELECT seq, ts FROM events
                     WHERE seq <= ?1
                     ORDER BY seq ASC
                     LIMIT ?2",
                )?;
                let candidates = stmt
                    .query_map(params![prune_ceiling, cap as i64], |r| {
                        Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?))
                    })?
                    .collect::<Result<Vec<_>, _>>()?;
                drop(stmt);

                let mut to_delete = Vec::new();
                for (seq, ts) in candidates {
                    if ts.as_str() >= cutoff_iso {
                        break;
                    }
                    to_delete.push(seq);
                }
                if to_delete.is_empty() {
                    return Ok(EventsPruneOutcome {
                        deleted_rows: 0,
                        safe_watermark: Some(watermark),
                    });
                }
                let max_del_seq = *to_delete.last().unwrap_or(&0);
                let deleted = tx.execute(
                    "DELETE FROM events WHERE seq <= ?1 AND ts < ?2",
                    params![max_del_seq, cutoff_iso],
                )?;
                Ok(EventsPruneOutcome {
                    deleted_rows: deleted,
                    safe_watermark: Some(watermark),
                })
            })
        })?;
        Ok(res.unwrap_or(EventsPruneOutcome {
            deleted_rows: 0,
            safe_watermark: None,
        }))
    }

    /// Enqueues an explicit user history purge job for a room or 1:1 bot conversation without touching `bot_run_events`.
    pub fn enqueue_history_purge(&self, kind: &str, owner_id: &str) -> Result<(), DbError> {
        if !matches!(kind, "room" | "bot_conversation") {
            return Err(DbError::InvalidInput {
                code: "invalid_purge_kind",
                message: format!("Unsupported purge kind: {kind}"),
            });
        }
        let now = now_millis();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                hide_purged_history_on_conn(tx, kind, owner_id, now)?;
                tx.execute(
                    "INSERT INTO history_purge (kind, owner_id, cursor_seq, requested_ms, done, finished_ms)
                     VALUES (?1, ?2, -1, ?3, 0, NULL)
                     ON CONFLICT(kind, owner_id) DO NOTHING",
                    params![kind, owner_id, now],
                )?;
                tombstone_conversation_refs_on_conn(tx, kind, owner_id)?;
                Ok(())
            })
        })
    }

    /// Verifies conversation ownership for `bot_id`, archives it, unpins its attachments, and queues background history purge.
    pub fn enqueue_bot_conversation_purge(
        &self,
        bot_id: &str,
        conversation_id: &str,
    ) -> Result<(), DbError> {
        let trimmed_conv = conversation_id.trim();
        if trimmed_conv.is_empty() {
            return Err(DbError::NotFound {
                code: "conversation_not_found",
                message: "Conversation not found".to_string(),
            });
        }
        let bot = self.get_bot(bot_id)?;
        let canonical_bot_id = bot["botId"].as_str().unwrap_or(bot_id).to_string();
        let now = now_millis();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let owned: bool = tx.query_row(
                    "SELECT EXISTS(
                         SELECT 1 FROM bot_conversations
                         WHERE conversation_id = ?1 AND bot_id = ?2
                     )",
                    params![trimmed_conv, canonical_bot_id],
                    |r| r.get(0),
                )?;
                if !owned {
                    return Err(DbError::NotFound {
                        code: "conversation_not_found",
                        message: format!("No conversation {trimmed_conv} for bot {canonical_bot_id}"),
                    });
                }
                tx.execute(
                    "UPDATE bot_conversations
                     SET archived_at = COALESCE(archived_at, ?1), updated_at = ?1
                     WHERE conversation_id = ?2 AND bot_id = ?3",
                    params![now, trimmed_conv, canonical_bot_id],
                )?;
                tx.execute(
                    "DELETE FROM blob_pin WHERE kind = 'chat_message' AND owner_id = ?1",
                    [trimmed_conv],
                )?;
                tx.execute(
                    "INSERT INTO history_purge (kind, owner_id, cursor_seq, requested_ms, done, finished_ms)
                     VALUES ('bot_conversation', ?1, -1, ?2, 0, NULL)
                     ON CONFLICT(kind, owner_id) DO NOTHING",
                    params![trimmed_conv, now],
                )?;
                tombstone_conversation_refs_on_conn(tx, "bot_conversation", trimmed_conv)?;
                append_event_on_conn(
                    tx,
                    None,
                    "bot.chat.conversation_deleted",
                    &json!({
                        "botId": canonical_bot_id,
                        "conversationId": trimmed_conv,
                    }),
                )?;
                append_event_on_conn(
                    tx,
                    None,
                    "bot.updated",
                    &json!({
                        "botId": canonical_bot_id,
                        "action": "updated",
                    }),
                )?;
                Ok(())
            })
        })
    }

    /// Executes one bounded batch (max 50 rows) of queued explicit user history purge jobs.
    pub fn run_history_purge_batch(
        &self,
        batch_limit: usize,
    ) -> Result<HistoryPurgeOutcome, DbError> {
        let cap = batch_limit.clamp(1, MAINTENANCE_BATCH_ROWS);
        let now = now_millis();
        let res = self.try_with_conn_maintenance(|conn| {
            with_write_tx(conn, |tx| {
                let job: Option<(String, String, i64)> = tx
                    .query_row(
                        "SELECT hp.kind, hp.owner_id, hp.cursor_seq
                         FROM history_purge hp
                         WHERE hp.done = 0
                           AND NOT (
                               hp.kind = 'room'
                               AND EXISTS (
                                   SELECT 1 FROM p4_rooms r
                                   WHERE r.room_id = hp.owner_id AND r.state = 'TURN_ACTIVE'
                               )
                           )
                         ORDER BY hp.requested_ms ASC
                         LIMIT 1",
                        [],
                        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                    )
                    .optional()?;
                let Some((kind, owner_id, cursor_seq)) = job else {
                    return Ok(HistoryPurgeOutcome {
                        deleted_rows: 0,
                        jobs_completed: 0,
                    });
                };

                if kind == "session" {
                    let (deleted_rows, finished) =
                        purge_session_batch_on_conn(tx, &owner_id, cap, now)?;
                    return Ok(HistoryPurgeOutcome {
                        deleted_rows,
                        jobs_completed: usize::from(finished),
                    });
                }

                if kind == "room" {
                    let mut stmt = tx.prepare(
                        "SELECT msg_id, seq_order FROM p4_room_messages
                         WHERE room_id = ?1
                         ORDER BY seq_order ASC LIMIT ?2",
                    )?;
                    let batch = stmt
                        .query_map(params![owner_id, cap as i64], |r| {
                            Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))
                        })?
                        .collect::<Result<Vec<_>, _>>()?;
                    drop(stmt);

                    let mut last_seq = cursor_seq;
                    for (msg_id, seq_order) in &batch {
                        tx.execute(
                            "DELETE FROM tool_output_blobs WHERE owner_kind = 'room_message' AND owner_id = ?1",
                            [msg_id],
                        )?;
                        tx.execute("DELETE FROM p4_room_messages WHERE msg_id = ?1", [msg_id])?;
                        last_seq = *seq_order;
                    }
                    let remaining: i64 = tx.query_row(
                        "SELECT COUNT(*) FROM p4_room_messages WHERE room_id = ?1",
                        [&owner_id],
                        |r| r.get(0),
                    )?;
                    if remaining == 0 {
                        tx.execute(
                            "DELETE FROM prompt_checkpoint
                             WHERE kind = 'chain'
                               AND scope_id IN (SELECT chain_id FROM p4_room_chains WHERE room_id = ?1)",
                            [&owner_id],
                        )?;
                        tx.execute(
                            "UPDATE history_purge SET cursor_seq = ?1, done = 1, finished_ms = ?2
                             WHERE kind = 'room' AND owner_id = ?3",
                            params![last_seq, now, owner_id],
                        )?;
                        tombstone_conversation_refs_on_conn(tx, "room", &owner_id)?;
                        return Ok(HistoryPurgeOutcome {
                            deleted_rows: batch.len(),
                            jobs_completed: 1,
                        });
                    }
                    tx.execute(
                        "UPDATE history_purge SET cursor_seq = ?1 WHERE kind = 'room' AND owner_id = ?2",
                        params![last_seq, owner_id],
                    )?;
                    return Ok(HistoryPurgeOutcome {
                        deleted_rows: batch.len(),
                        jobs_completed: 0,
                    });
                }

                let mut stmt = tx.prepare(
                    "SELECT message_id, seq FROM bot_chat_messages
                     WHERE conversation_id = ?1
                     ORDER BY seq ASC LIMIT ?2",
                )?;
                let batch = stmt
                    .query_map(params![owner_id, cap as i64], |r| {
                        Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))
                    })?
                    .collect::<Result<Vec<_>, _>>()?;
                drop(stmt);

                let mut last_seq = cursor_seq;
                for (msg_id, seq) in &batch {
                    tx.execute(
                        "DELETE FROM tool_output_blobs WHERE owner_kind = 'bot_chat_message' AND owner_id = ?1",
                        [msg_id],
                    )?;
                    tx.execute(
                        "DELETE FROM bot_chat_messages WHERE message_id = ?1",
                        [msg_id],
                    )?;
                    last_seq = *seq;
                }
                let remaining: i64 = tx.query_row(
                    "SELECT COUNT(*) FROM bot_chat_messages WHERE conversation_id = ?1",
                    [&owner_id],
                    |r| r.get(0),
                )?;
                if remaining == 0 {
                    tx.execute(
                        "DELETE FROM prompt_checkpoint WHERE kind = 'conversation' AND scope_id = ?1",
                        [&owner_id],
                    )?;
                    tx.execute(
                        "UPDATE history_purge SET cursor_seq = ?1, done = 1, finished_ms = ?2
                         WHERE kind = 'bot_conversation' AND owner_id = ?3",
                        params![last_seq, now, owner_id],
                    )?;
                    tombstone_conversation_refs_on_conn(tx, "bot_conversation", &owner_id)?;
                    return Ok(HistoryPurgeOutcome {
                        deleted_rows: batch.len(),
                        jobs_completed: 1,
                    });
                }
                tx.execute(
                    "UPDATE history_purge SET cursor_seq = ?1 WHERE kind = 'bot_conversation' AND owner_id = ?2",
                    params![last_seq, owner_id],
                )?;
                Ok(HistoryPurgeOutcome {
                    deleted_rows: batch.len(),
                    jobs_completed: 0,
                })
            })
        })?;
        Ok(res.unwrap_or(HistoryPurgeOutcome {
            deleted_rows: 0,
            jobs_completed: 0,
        }))
    }

    pub fn register_chat_attachment_tx(
        tx: &Connection,
        owner_id: &str,
        attachment: &crate::write_sessions::RegisterArtifactParams<'_>,
    ) -> Result<(), DbError> {
        Self::register_temp_blob_tx(
            tx,
            attachment.id,
            attachment.rel_path,
            "chat_attachment",
            now_millis() + TEMP_ATTACHMENT_TTL_MS,
        )?;
        if !Self::pin_temp_blob_tx(tx, attachment.id, "chat_message", owner_id)? {
            return Err(DbError::Conflict {
                code: "blob_unavailable",
                message: "Cannot pin a missing or expiring file".to_owned(),
            });
        }
        crate::write_sessions::register_artifact_on_conn(tx, attachment)
    }

    pub fn register_temp_blob_tx(
        tx: &Connection,
        id: &str,
        relpath: &str,
        kind: &str,
        expires_ms: i64,
    ) -> Result<(), DbError> {
        if !matches!(kind, "chat_attachment" | "upload_part" | "bot_screenshot") {
            return Err(DbError::InvalidInput {
                code: "invalid_temp_blob_kind",
                message: format!("Unsupported temp_blob kind: {kind}"),
            });
        }
        tx.execute(
            "INSERT INTO temp_blob (id, relpath, kind, expires_ms, phase, created_at)
             VALUES (?1, ?2, ?3, ?4, 'live', ?5)
             ON CONFLICT(relpath) DO UPDATE SET
                expires_ms = excluded.expires_ms",
            params![id, relpath, kind, expires_ms, now_millis()],
        )?;
        Ok(())
    }

    pub fn pin_temp_blob_tx(
        tx: &Connection,
        blob_id: &str,
        kind: &str,
        owner_id: &str,
    ) -> Result<bool, DbError> {
        let phase: Option<String> = tx
            .query_row(
                "SELECT phase FROM temp_blob WHERE id = ?1 LIMIT 1",
                [blob_id],
                |r| r.get(0),
            )
            .optional()?;
        if phase.as_deref() != Some("live") {
            return Ok(false);
        }
        tx.execute(
            "INSERT OR IGNORE INTO blob_pin (blob_id, kind, owner_id, created_at)
             VALUES (?1, ?2, ?3, ?4)",
            params![blob_id, kind, owner_id, now_millis()],
        )?;
        Ok(true)
    }

    /// Registers a temporary managed file (`chat_attachment`, `upload_part`, or `bot_screenshot`) for TTL reclamation.
    #[cfg(any(test, feature = "test-support"))]
    pub fn register_temp_blob(
        &self,
        id: &str,
        relpath: &str,
        kind: &str,
        expires_ms: i64,
    ) -> Result<(), DbError> {
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                Self::register_temp_blob_tx(tx, id, relpath, kind, expires_ms)
            })
        })
    }

    /// Pins a managed temporary file (e.g., to a message or `deliverable.sealed`) refusing pins once deletion started.
    #[cfg(any(test, feature = "test-support"))]
    pub fn pin_temp_blob(
        &self,
        blob_id: &str,
        kind: &str,
        owner_id: &str,
    ) -> Result<bool, DbError> {
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                Self::pin_temp_blob_tx(tx, blob_id, kind, owner_id)
            })
        })
    }

    /// Reclaims expired unpinned temporary files within strict allowed roots, skipping `bot_screenshot` when `estop_active`.
    pub fn reclaim_expired_temp_blobs(
        &self,
        data_dir: &Path,
        now_ms: i64,
        estop_active: bool,
        batch_limit: usize,
    ) -> Result<TempBlobGcOutcome, DbError> {
        let cap = batch_limit.clamp(1, MAINTENANCE_BATCH_ROWS);
        let mut skipped_estop = 0usize;
        let mut skipped_pinned = 0usize;

        let due_rows = self.try_with_conn_maintenance(|conn| {
            with_write_tx(conn, |tx| {
                skipped_pinned = tx.query_row(
                    "SELECT COUNT(*) FROM temp_blob tb
                     WHERE tb.phase IN ('live', 'deleting')
                       AND (tb.phase = 'deleting' OR tb.expires_ms <= ?1)
                       AND EXISTS (SELECT 1 FROM blob_pin bp WHERE bp.blob_id = tb.id)",
                    params![now_ms],
                    |r| r.get::<_, i64>(0),
                )? as usize;
                if estop_active {
                    skipped_estop = tx.query_row(
                        "SELECT COUNT(*) FROM temp_blob tb
                         WHERE tb.phase IN ('live', 'deleting')
                           AND (tb.phase = 'deleting' OR tb.expires_ms <= ?1)
                           AND tb.kind = 'bot_screenshot'
                           AND NOT EXISTS (SELECT 1 FROM blob_pin bp WHERE bp.blob_id = tb.id)",
                        params![now_ms],
                        |r| r.get::<_, i64>(0),
                    )? as usize;
                }
                let mut stmt = tx.prepare(
                    "SELECT tb.id, tb.relpath, tb.phase
                     FROM temp_blob tb
                     WHERE tb.phase IN ('live', 'deleting')
                       AND (tb.phase = 'deleting' OR tb.expires_ms <= ?1)
                       AND NOT EXISTS (SELECT 1 FROM blob_pin bp WHERE bp.blob_id = tb.id)
                       AND (?2 = 0 OR tb.kind <> 'bot_screenshot')
                     ORDER BY tb.expires_ms ASC, tb.id ASC
                     LIMIT ?3",
                )?;
                let candidates = stmt
                    .query_map(params![now_ms, i64::from(estop_active), cap as i64], |r| {
                        Ok((
                            r.get::<_, String>(0)?,
                            r.get::<_, String>(1)?,
                            r.get::<_, String>(2)?,
                        ))
                    })?
                    .collect::<Result<Vec<_>, _>>()?;
                drop(stmt);

                let mut marked = Vec::new();
                for (id, relpath, phase) in candidates {
                    if phase == "live" {
                        let changed = tx.execute(
                            "UPDATE temp_blob SET phase = 'deleting' WHERE id = ?1 AND phase = 'live'",
                            [&id],
                        )?;
                        if changed != 1 {
                            continue;
                        }
                    }
                    marked.push((id, relpath));
                }
                Ok(marked)
            })
        })?;

        let Some(marked) = due_rows else {
            return Ok(TempBlobGcOutcome {
                deleted_files: 0,
                skipped_estop_screenshots: skipped_estop,
                skipped_pinned,
            });
        };

        let mut deleted_files = 0usize;
        for (id, relpath) in marked {
            let Some(abs_path) = resolve_allowed_temp_path(data_dir, &relpath) else {
                let _ = self.try_with_conn_maintenance(|conn| {
                    with_write_tx(conn, |tx| {
                        tx.execute(
                            "UPDATE temp_blob SET phase = 'quarantined' WHERE id = ?1",
                            [&id],
                        )?;
                        Ok(())
                    })
                });
                continue;
            };
            let removed = match fs::remove_file(&abs_path) {
                Ok(()) => true,
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => true,
                Err(_) => false,
            };
            if removed {
                deleted_files += 1;
                let _ = self.try_with_conn_maintenance(|conn| {
                    with_write_tx(conn, |tx| {
                        tx.execute("DELETE FROM temp_blob WHERE id = ?1", [&id])?;
                        Ok(())
                    })
                });
            }
        }

        Ok(TempBlobGcOutcome {
            deleted_files,
            skipped_estop_screenshots: skipped_estop,
            skipped_pinned,
        })
    }

    /// Runs a single bounded `PRAGMA incremental_vacuum(pages)` slice when incremental mode is active and freelist exceeds thresholds.
    pub fn run_incremental_vacuum_slice(&self, pages: i64) -> Result<bool, DbError> {
        let clamped_pages = pages.clamp(1, INCREMENTAL_VACUUM_MAX_PAGES);
        self.run_incremental_vacuum_with_budget(|_, _| clamped_pages)
    }

    pub fn run_incremental_vacuum_adaptive(
        &self,
        base_pages: i64,
        min_idle_ms: i64,
    ) -> Result<bool, DbError> {
        let idle_ms = self.idle_millis();
        self.run_incremental_vacuum_adaptive_with_idle(base_pages, idle_ms, min_idle_ms)
    }

    pub fn run_incremental_vacuum_adaptive_with_idle(
        &self,
        base_pages: i64,
        idle_ms: i64,
        min_idle_ms: i64,
    ) -> Result<bool, DbError> {
        self.run_incremental_vacuum_with_budget(|freelist_count, page_size| {
            adaptive_incremental_vacuum_pages(
                base_pages,
                freelist_count,
                page_size,
                idle_ms,
                min_idle_ms,
            )
        })
    }

    fn run_incremental_vacuum_with_budget(
        &self,
        budget_fn: impl FnOnce(i64, i64) -> i64,
    ) -> Result<bool, DbError> {
        let ran = self.try_with_conn_maintenance(|conn| {
            let auto_vac: i64 = conn.query_row("PRAGMA auto_vacuum;", [], |r| r.get(0))?;
            if auto_vac != 2 {
                return Ok(false);
            }
            let freelist_count: i64 = conn.query_row("PRAGMA freelist_count;", [], |r| r.get(0))?;
            if freelist_count <= 0 {
                return Ok(false);
            }
            let page_count: i64 = conn.query_row("PRAGMA page_count;", [], |r| r.get(0))?;
            let page_size: i64 = conn.query_row("PRAGMA page_size;", [], |r| r.get(0))?;
            let freelist_bytes = freelist_count.saturating_mul(page_size);
            let ten_percent_pages = page_count / 10;
            if freelist_bytes >= INCREMENTAL_VACUUM_MIN_FREELIST_BYTES
                && freelist_count >= ten_percent_pages
            {
                let target_pages = budget_fn(freelist_count, page_size);
                if target_pages <= 0 {
                    return Ok(false);
                }
                let mut stmt =
                    conn.prepare(&format!("PRAGMA incremental_vacuum({target_pages});"))?;
                let mut rows = stmt.query([])?;
                while rows.next()?.is_some() {}
                return Ok(true);
            }
            Ok(false)
        })?;
        Ok(ran.unwrap_or(false))
    }

    /// Runs `PRAGMA shrink_memory` when no DB activity occurred for at least `min_idle_ms`.
    pub fn run_shrink_memory_if_idle(&self, min_idle_ms: i64) -> Result<bool, DbError> {
        if self.idle_millis() < min_idle_ms {
            return Ok(false);
        }
        let ran = self.try_with_conn_maintenance(|conn| {
            conn.execute_batch("PRAGMA shrink_memory;")?;
            Ok(true)
        })?;
        Ok(ran.unwrap_or(false))
    }

    /// Creates a verified SQLite backup using `VACUUM INTO` followed by read-only integrity and foreign-key verification.
    pub fn vacuum_into_verified(&self, target_path: &Path) -> Result<VerifiedBackupMeta, DbError> {
        if let Some(parent) = target_path.parent()
            && !parent.as_os_str().is_empty()
        {
            fs::create_dir_all(parent)?;
        }
        if target_path.exists() {
            fs::remove_file(target_path)?;
        }
        let escaped = target_path.to_string_lossy().replace('\'', "''");
        self.with_conn(|conn| {
            conn.execute_batch(&format!("VACUUM INTO '{escaped}';"))?;
            Ok(())
        })?;
        match verify_sqlite_snapshot_readonly(target_path, false) {
            Ok(meta) => Ok(meta),
            Err(err) => {
                let _ = fs::remove_file(target_path);
                Err(err)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::{SystemTime, UNIX_EPOCH};

    use rusqlite::{Connection, params};
    use serde_json::json;

    use super::{
        MemoryRestoreSnapshot, MemoryTombstoneRecord, VerifiedOfflineServerLock,
        reconcile_staged_memory_tombstones, restore_offline_verified_backup_staged,
    };
    use crate::write_bots::AppendMemoryNoteInput;
    use crate::{DbError, DeskDb};

    fn acquire_test_offline_lock(dir: &Path) -> VerifiedOfflineServerLock {
        let lock_path = dir.join("desk.server.lock");
        fs::write(&lock_path, format!("{}\n", std::process::id())).expect("write test server lock");
        VerifiedOfflineServerLock::verify_owned_lock_file(&lock_path).expect("verify test lock")
    }

    static SEQ: AtomicU64 = AtomicU64::new(1);

    fn unique_temp_dir(label: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let seq = SEQ.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "af-817-{label}-{}-{nanos}-{seq}",
            std::process::id()
        ));
        fs::create_dir_all(&dir).expect("create temp dir");
        dir
    }

    fn migrations_dir() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("migrations")
    }

    fn create_test_bot(db: &DeskDb, bot_id: &str, slug: &str) {
        db.upsert_provider_binding(
            &format!("bind-{bot_id}"),
            &json!({
                "harness": "codex",
                "model": "gpt-5",
                "authMode": "host_cli_login"
            }),
        )
        .expect("upsert binding");
        db.create_bot(&json!({
            "botId": bot_id,
            "slug": slug,
            "displayName": format!("Bot {slug}"),
            "kind": "assistant",
            "role": "Helper",
            "bindingId": format!("bind-{bot_id}")
        }))
        .expect("create bot");
    }

    #[test]
    fn forgotten_memory_does_not_resurrect_after_backup_restore_and_reopen_while_normal_memory_persists()
     {
        let dir = unique_temp_dir("single-restore");
        let db_path = dir.join("agentflow.db");
        let backup_path = dir.join("backup-before-forget.db");

        let db = DeskDb::open(&db_path, Some(&migrations_dir())).expect("open db");
        create_test_bot(&db, "bot-c55", "bot-c55");

        db.append_bot_memory_note(AppendMemoryNoteInput {
            bot_id: "bot-c55",
            note_id: "note-revoked",
            title: "Revoked Secret Note",
            body: "QAXREVOKED must never resurrect",
            pinned: true,
            priority: 10,
            expires_at: None,
            scope_ref: None,
        })
        .expect("append revoked note");

        db.append_bot_memory_note(AppendMemoryNoteInput {
            bot_id: "bot-c55",
            note_id: "note-normal",
            title: "Normal Retained Note",
            body: "QAXNORMAL stays across restore",
            pinned: false,
            priority: 5,
            expires_at: None,
            scope_ref: None,
        })
        .expect("append normal note");

        db.upsert_bot_chat_turn(
            "bot-c55",
            &json!({
                "conversationId": "conv-c55",
                "clientMessageId": "cm-1",
                "content": "hello"
            }),
        )
        .expect("create conversation");
        db.with_conn(|conn| {
            conn.execute(
                "UPDATE bot_conversations \
                 SET resume_token = 'tok-stale-before-forget', \
                     resume_binding_hash = 'hash-stale-before-forget' \
                 WHERE conversation_id = 'conv-c55'",
                [],
            )?;
            Ok(())
        })
        .expect("seed resume token");

        let turn_before = db
            .prepare_bot_turn_context(
                "bot-c55",
                &json!({
                    "conversationId": "conv-c55",
                    "turnKey": "turn-before",
                    "userText": "check memory"
                }),
            )
            .expect("prepare before forget");
        assert!(
            turn_before["memoryRenderedText"]
                .as_str()
                .unwrap_or("")
                .contains("QAXREVOKED")
        );
        let cached_key_before = turn_before["cacheKey"].clone();

        db.vacuum_into_verified(&backup_path)
            .expect("create backup before forget");

        let forgotten = db
            .forget_bot_memory_note("bot-c55", "note-revoked", 1)
            .expect("forget revoked note");
        assert_eq!(forgotten["tombstoneRev"], 2);

        db.with_conn(|conn| {
            let tok: Option<String> = conn.query_row(
                "SELECT resume_token FROM bot_conversations WHERE conversation_id = 'conv-c55'",
                [],
                |r| r.get(0),
            )?;
            assert_eq!(tok, None);
            Ok(())
        })
        .expect("forget clears active resume token");

        db.close().expect("close live db before offline restore");
        drop(db);
        let offline_lock = acquire_test_offline_lock(&dir);

        let ((), mem_report) = restore_offline_verified_backup_staged(
            &offline_lock,
            &db_path,
            &backup_path,
            Some(&migrations_dir()),
            |_, _| Ok(()),
        )
        .expect("restore older backup");
        assert_eq!(mem_report.preserved_tombstones, 1);
        assert_eq!(mem_report.purged_memory_notes, 1);
        assert_eq!(mem_report.cleared_resume_tokens, 1);
        assert_eq!(mem_report.bumped_memory_generations, 1);

        let db = DeskDb::open(&db_path, Some(&migrations_dir())).expect("reopen after restore");

        let listed_active = db
            .list_bot_memory_notes("bot-c55", false)
            .expect("list active after restore");
        let listed_all = db
            .list_bot_memory_notes("bot-c55", true)
            .expect("list all after restore");
        assert_eq!(listed_active.len(), 1);
        assert_eq!(listed_all.len(), 1);
        assert_eq!(listed_active[0]["noteId"], "note-normal");
        assert!(!listed_all.iter().any(|n| n["noteId"] == "note-revoked"));

        let pack_after = db
            .build_bot_memory_pack("bot-c55", None, None)
            .expect("pack after restore");
        let rendered_pack = pack_after["renderedText"].as_str().unwrap_or("");
        assert!(!rendered_pack.contains("QAXREVOKED"));
        assert!(rendered_pack.contains("QAXNORMAL"));

        let turn_after = db
            .prepare_bot_turn_context(
                "bot-c55",
                &json!({
                    "conversationId": "conv-c55",
                    "turnKey": "turn-after-restore",
                    "userText": "check memory after restore",
                    "cachedKey": cached_key_before
                }),
            )
            .expect("prepare after restore");
        assert_eq!(turn_after["cacheHit"], false);
        assert_eq!(turn_after["cacheMissReason"], "memory_generation_changed");
        let rendered_turn = turn_after["memoryRenderedText"].as_str().unwrap_or("");
        assert!(!rendered_turn.contains("QAXREVOKED"));
        assert!(rendered_turn.contains("QAXNORMAL"));
        assert_eq!(turn_after["memoryNoteIds"], json!(["note-normal"]));

        let resurrect_err = db
            .append_bot_memory_note(AppendMemoryNoteInput {
                bot_id: "bot-c55",
                note_id: "note-revoked",
                title: "Try Recreate",
                body: "QAXREVOKED again",
                pinned: false,
                priority: 0,
                expires_at: None,
                scope_ref: None,
            })
            .expect_err("re-appending forgotten note must fail");
        assert!(matches!(
            resurrect_err,
            DbError::Conflict {
                code: "note_forgotten",
                ..
            }
        ));

        db.with_conn(|conn| {
            let raw_count: i64 = conn.query_row(
                "SELECT COUNT(*) FROM p4_bot_memory_notes WHERE bot_id = 'bot-c55' AND note_id = 'note-revoked'",
                [],
                |r| r.get(0),
            )?;
            assert_eq!(raw_count, 0);
            let tok: Option<String> = conn.query_row(
                "SELECT resume_token FROM bot_conversations WHERE conversation_id = 'conv-c55'",
                [],
                |r| r.get(0),
            )?;
            assert_eq!(tok, None);
            Ok(())
        })
        .expect("verify raw table and resume token cleared");

        drop(db);

        let reopened = DeskDb::open(&db_path, Some(&migrations_dir())).expect("reopen db");
        let notes_reopened = reopened
            .list_bot_memory_notes("bot-c55", true)
            .expect("list after reopen");
        assert_eq!(notes_reopened.len(), 1);
        assert_eq!(notes_reopened[0]["noteId"], "note-normal");
        let pack_reopened = reopened
            .build_bot_memory_pack("bot-c55", None, None)
            .expect("pack after reopen");
        assert!(
            !pack_reopened["renderedText"]
                .as_str()
                .unwrap_or("")
                .contains("QAXREVOKED")
        );
        assert!(
            pack_reopened["renderedText"]
                .as_str()
                .unwrap_or("")
                .contains("QAXNORMAL")
        );

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn two_hop_restore_through_backup_missing_bot_still_preserves_tombstone_and_blocks_second_restore()
     {
        let dir = unique_temp_dir("two-hop-missing-bot");
        let db_path = dir.join("agentflow.db");
        let backup_before_bot2 = dir.join("backup-0-before-bot2.db");
        let backup_with_bot2 = dir.join("backup-1-with-bot2.db");

        let db = DeskDb::open(&db_path, Some(&migrations_dir())).expect("open db");
        create_test_bot(&db, "bot-alpha", "bot-alpha");
        db.append_bot_memory_note(AppendMemoryNoteInput {
            bot_id: "bot-alpha",
            note_id: "alpha-keep",
            title: "Alpha Keep",
            body: "ALPHA_KEEP_TEXT",
            pinned: false,
            priority: 1,
            expires_at: None,
            scope_ref: None,
        })
        .expect("append alpha note");

        db.vacuum_into_verified(&backup_before_bot2)
            .expect("create backup 0 without bot-beta");

        create_test_bot(&db, "bot-beta", "bot-beta");
        db.append_bot_memory_note(AppendMemoryNoteInput {
            bot_id: "bot-beta",
            note_id: "beta-revoked",
            title: "Beta Revoked",
            body: "QAXREVOKED_BETA_TWO_HOP",
            pinned: true,
            priority: 9,
            expires_at: None,
            scope_ref: None,
        })
        .expect("append beta revoked");
        db.append_bot_memory_note(AppendMemoryNoteInput {
            bot_id: "bot-beta",
            note_id: "beta-normal",
            title: "Beta Normal",
            body: "BETA_NORMAL_TEXT",
            pinned: false,
            priority: 2,
            expires_at: None,
            scope_ref: None,
        })
        .expect("append beta normal");

        db.upsert_bot_chat_turn(
            "bot-beta",
            &json!({
                "conversationId": "conv-beta-null-resume",
                "clientMessageId": "cm-beta-1",
                "content": "hello beta"
            }),
        )
        .expect("create beta conversation with null resume fields");

        let turn_before_forget = db
            .prepare_bot_turn_context(
                "bot-beta",
                &json!({
                    "conversationId": "conv-beta-null-resume",
                    "turnKey": "beta-turn-before",
                    "userText": "remember beta"
                }),
            )
            .expect("prepare before forget");
        let cached_key_before_forget = turn_before_forget["cacheKey"].clone();
        let gen_before_forget = turn_before_forget["memoryGeneration"].as_i64().unwrap();

        db.vacuum_into_verified(&backup_with_bot2)
            .expect("create backup 1 with bot-beta");

        db.forget_bot_memory_note("bot-beta", "beta-revoked", 1)
            .expect("forget beta-revoked");

        let turn_after_forget = db
            .prepare_bot_turn_context(
                "bot-beta",
                &json!({
                    "conversationId": "conv-beta-null-resume",
                    "turnKey": "beta-turn-after-forget",
                    "userText": "remember beta after forget"
                }),
            )
            .expect("prepare after forget");
        let cached_key_after_forget = turn_after_forget["cacheKey"].clone();
        let gen_after_forget = turn_after_forget["memoryGeneration"].as_i64().unwrap();
        assert!(gen_after_forget > gen_before_forget);

        let epoch_after_forget: i64 = db
            .with_conn(|conn| {
                Ok(conn.query_row(
                    "SELECT resume_epoch FROM bot_conversations WHERE conversation_id = 'conv-beta-null-resume'",
                    [],
                    |r| r.get(0),
                )?)
            })
            .expect("read epoch after forget");
        assert!(epoch_after_forget >= 1);

        db.close().expect("close live db before hop 1");
        drop(db);
        let offline_lock = acquire_test_offline_lock(&dir);

        let ((), report_hop1) = restore_offline_verified_backup_staged(
            &offline_lock,
            &db_path,
            &backup_before_bot2,
            Some(&migrations_dir()),
            |_, _| Ok(()),
        )
        .expect("restore backup 0 without bot-beta must succeed and keep tombstone");
        assert_eq!(report_hop1.preserved_tombstones, 1);
        assert_eq!(report_hop1.purged_memory_notes, 0);

        {
            let db = DeskDb::open(&db_path, Some(&migrations_dir())).expect("reopen after hop 1");
            db.with_conn(|conn| {
                let count: i64 = conn.query_row(
                    "SELECT COUNT(*) FROM bot_memory_tombstones WHERE bot_id = 'bot-beta' AND note_id = 'beta-revoked'",
                    [],
                    |r| r.get(0),
                )?;
                assert_eq!(count, 1);
                let gen_floor: i64 = conn.query_row(
                    "SELECT min_generation FROM bot_memory_generation_floors WHERE bot_id = 'bot-beta'",
                    [],
                    |r| r.get(0),
                )?;
                assert!(gen_floor >= gen_after_forget);
                let resume_floor: i64 = conn.query_row(
                    "SELECT min_resume_epoch FROM bot_conversation_resume_floors WHERE conversation_id = 'conv-beta-null-resume'",
                    [],
                    |r| r.get(0),
                )?;
                assert!(resume_floor >= epoch_after_forget);
                Ok(())
            })
            .expect("orphan tombstone and monotonic floors preserved after hop 1");
            db.close().expect("close db before hop 2");
        }

        let ((), report_hop2) = restore_offline_verified_backup_staged(
            &offline_lock,
            &db_path,
            &backup_with_bot2,
            Some(&migrations_dir()),
            |_, _| Ok(()),
        )
        .expect("restore backup 1 with bot-beta must purge forgotten note");
        assert_eq!(report_hop2.preserved_tombstones, 1);
        assert_eq!(report_hop2.purged_memory_notes, 1);
        assert!(report_hop2.bumped_resume_epochs >= 1);

        let db = DeskDb::open(&db_path, Some(&migrations_dir())).expect("reopen after hop 2");

        let beta_notes = db
            .list_bot_memory_notes("bot-beta", true)
            .expect("list beta notes after hop 2");
        assert_eq!(beta_notes.len(), 1);
        assert_eq!(beta_notes[0]["noteId"], "beta-normal");

        let beta_pack = db
            .build_bot_memory_pack("bot-beta", None, None)
            .expect("pack beta after hop 2");
        let rendered = beta_pack["renderedText"].as_str().unwrap_or("");
        assert!(!rendered.contains("QAXREVOKED_BETA_TWO_HOP"));
        assert!(rendered.contains("BETA_NORMAL_TEXT"));

        let turn_vs_before = db
            .prepare_bot_turn_context(
                "bot-beta",
                &json!({
                    "conversationId": "conv-beta-null-resume",
                    "turnKey": "beta-turn-hop2-vs-before",
                    "userText": "check cache before",
                    "cachedKey": cached_key_before_forget
                }),
            )
            .expect("prepare vs before forget");
        assert_eq!(turn_vs_before["cacheHit"], false);
        assert_eq!(
            turn_vs_before["cacheMissReason"],
            "memory_generation_changed"
        );

        let turn_vs_after = db
            .prepare_bot_turn_context(
                "bot-beta",
                &json!({
                    "conversationId": "conv-beta-null-resume",
                    "turnKey": "beta-turn-hop2-vs-after",
                    "userText": "check cache after",
                    "cachedKey": cached_key_after_forget
                }),
            )
            .expect("prepare vs after forget");
        assert_eq!(turn_vs_after["cacheHit"], false);
        assert_eq!(
            turn_vs_after["cacheMissReason"],
            "memory_generation_changed"
        );
        let gen_after_hop2 = turn_vs_after["memoryGeneration"].as_i64().unwrap();
        assert!(gen_after_hop2 > gen_after_forget);

        let epoch_after_hop2: i64 = db
            .with_conn(|conn| {
                Ok(conn.query_row(
                    "SELECT resume_epoch FROM bot_conversations WHERE conversation_id = 'conv-beta-null-resume'",
                    [],
                    |r| r.get(0),
                )?)
            })
            .expect("read epoch after hop 2");
        assert!(epoch_after_hop2 > epoch_after_forget);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn restore_unions_live_and_backup_tombstones_and_upgrades_legacy_fk_backup() {
        let dir = unique_temp_dir("union-and-legacy-fk");
        let db_path = dir.join("agentflow.db");
        let backup_path = dir.join("backup-legacy-fk.db");

        let db = DeskDb::open(&db_path, Some(&migrations_dir())).expect("open db");
        create_test_bot(&db, "bot-union", "bot-union");
        db.append_bot_memory_note(AppendMemoryNoteInput {
            bot_id: "bot-union",
            note_id: "note-a",
            title: "Note A",
            body: "QAXREVOKED_A",
            pinned: false,
            priority: 1,
            expires_at: None,
            scope_ref: None,
        })
        .expect("append note-a");
        db.append_bot_memory_note(AppendMemoryNoteInput {
            bot_id: "bot-union",
            note_id: "note-b",
            title: "Note B",
            body: "QAXREVOKED_B",
            pinned: false,
            priority: 1,
            expires_at: None,
            scope_ref: None,
        })
        .expect("append note-b");
        db.append_bot_memory_note(AppendMemoryNoteInput {
            bot_id: "bot-union",
            note_id: "note-c",
            title: "Note C",
            body: "NORMAL_C",
            pinned: false,
            priority: 1,
            expires_at: None,
            scope_ref: None,
        })
        .expect("append note-c");

        db.forget_bot_memory_note("bot-union", "note-b", 1)
            .expect("forget note-b before backup");
        db.vacuum_into_verified(&backup_path)
            .expect("backup with note-b tombstone");

        {
            let conn =
                Connection::open(&backup_path).expect("open backup to simulate pre-migration fk");
            conn.execute_batch(
                "PRAGMA foreign_keys = OFF;
                 CREATE TABLE __legacy_bot_memory_tombstones (
                     bot_id text NOT NULL,
                     note_id text NOT NULL,
                     rev integer NOT NULL,
                     forgotten_at integer NOT NULL,
                     CONSTRAINT bot_memory_tombstones_pk PRIMARY KEY(bot_id, note_id),
                     CONSTRAINT fk_bot_memory_tombstones_bot_id_bots_bot_id_fk FOREIGN KEY (bot_id) REFERENCES bots(bot_id),
                     CONSTRAINT bot_memory_tombstones_rev_chk CHECK(rev >= 1),
                     CONSTRAINT bot_memory_tombstones_forgotten_at_chk CHECK(forgotten_at >= 0)
                 );
                 INSERT INTO __legacy_bot_memory_tombstones SELECT bot_id, note_id, rev, forgotten_at FROM bot_memory_tombstones;
                 DROP TABLE bot_memory_tombstones;
                 ALTER TABLE __legacy_bot_memory_tombstones RENAME TO bot_memory_tombstones;
                 DROP TABLE IF EXISTS bot_memory_generation_floors;
                 DROP TABLE IF EXISTS bot_conversation_resume_floors;
                 DELETE FROM __drizzle_migrations WHERE name = '20261213010000_bot_memory_tombstones_detached';
                 PRAGMA foreign_keys = ON;",
            )
            .expect("simulate pre-migration fk backup");
        }

        db.forget_bot_memory_note("bot-union", "note-a", 1)
            .expect("forget note-a after backup");
        create_test_bot(&db, "bot-future", "bot-future");
        db.append_bot_memory_note(AppendMemoryNoteInput {
            bot_id: "bot-future",
            note_id: "future-revoked",
            title: "Future Revoked",
            body: "QAXREVOKED_FUTURE",
            pinned: false,
            priority: 1,
            expires_at: None,
            scope_ref: None,
        })
        .expect("append future-revoked");
        db.forget_bot_memory_note("bot-future", "future-revoked", 1)
            .expect("forget future-revoked");

        db.close().expect("close live db before union restore");
        drop(db);
        let offline_lock = acquire_test_offline_lock(&dir);

        let ((), report) = restore_offline_verified_backup_staged(
            &offline_lock,
            &db_path,
            &backup_path,
            Some(&migrations_dir()),
            |_, _| Ok(()),
        )
        .expect("restore pre-migration fk backup with union and orphan tombstone");
        assert_eq!(report.preserved_tombstones, 3);
        assert_eq!(report.purged_memory_notes, 1);

        let db = DeskDb::open(&db_path, Some(&migrations_dir())).expect("reopen after union");

        let notes = db
            .list_bot_memory_notes("bot-union", true)
            .expect("list notes after union restore");
        assert_eq!(notes.len(), 1);
        assert_eq!(notes[0]["noteId"], "note-c");

        db.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT bot_id, note_id FROM bot_memory_tombstones ORDER BY bot_id ASC, note_id ASC",
            )?;
            let pairs: Vec<(String, String)> = stmt
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
                .collect::<Result<Vec<_>, _>>()?;
            assert_eq!(
                pairs,
                vec![
                    ("bot-future".to_string(), "future-revoked".to_string()),
                    ("bot-union".to_string(), "note-a".to_string()),
                    ("bot-union".to_string(), "note-b".to_string()),
                ]
            );
            Ok(())
        })
        .expect("verify union of tombstones");

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn reconcile_fails_closed_when_staged_db_lacks_tombstone_table() {
        let dir = unique_temp_dir("fail-closed");
        let staged_path = dir.join("staged-missing-table.db");
        {
            let conn = Connection::open(&staged_path).expect("create minimal db");
            conn.execute("CREATE TABLE bots (bot_id TEXT PRIMARY KEY)", params![])
                .expect("create bots table");
        }

        let snapshot = MemoryRestoreSnapshot {
            tombstones: vec![MemoryTombstoneRecord {
                bot_id: "bot-1".to_string(),
                note_id: "note-1".to_string(),
                rev: 2,
                forgotten_at: 1000,
            }],
            memory_generations: Default::default(),
            resume_epochs: Default::default(),
        };
        let err = reconcile_staged_memory_tombstones(&staged_path, &snapshot)
            .expect_err("missing bot_memory_tombstones table must fail closed");
        assert!(matches!(
            err,
            DbError::Conflict {
                code: "backup_verification_failed",
                ..
            }
        ));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn offline_restore_fails_closed_on_readonly_memory_md_and_preserves_original_until_writable() {
        let dir = unique_temp_dir("offline-readonly-memory-md");
        let db_path = dir.join("agentflow.db");
        let backup_path = dir.join("backup-offline.db");

        {
            let db = DeskDb::open(&db_path, Some(&migrations_dir())).expect("open db");
            create_test_bot(&db, "bot-off", "bot-off");
            db.append_bot_memory_note(AppendMemoryNoteInput {
                bot_id: "bot-off",
                note_id: "off-revoked",
                title: "Offline Revoked",
                body: "QAXREVOKED_OFFLINE",
                pinned: true,
                priority: 5,
                expires_at: None,
                scope_ref: None,
            })
            .expect("append revoked");
            db.append_bot_memory_note(AppendMemoryNoteInput {
                bot_id: "bot-off",
                note_id: "off-normal",
                title: "Offline Normal",
                body: "QAXNORMAL_OFFLINE",
                pinned: false,
                priority: 1,
                expires_at: None,
                scope_ref: None,
            })
            .expect("append normal");
            db.vacuum_into_verified(&backup_path)
                .expect("create backup");
            db.forget_bot_memory_note("bot-off", "off-revoked", 1)
                .expect("forget revoked");
            db.append_bot_memory_note(AppendMemoryNoteInput {
                bot_id: "bot-off",
                note_id: "off-live-only",
                title: "Live Only",
                body: "LIVE_ONLY_MARKER",
                pinned: false,
                priority: 1,
                expires_at: None,
                scope_ref: None,
            })
            .expect("append live-only note");
            db.close().expect("close live db");
        }

        let bot_dir = dir.join("bots").join("bot-off");
        fs::create_dir_all(&bot_dir).expect("mkdir bot dir");
        let memory_md = bot_dir.join("MEMORY.md");
        fs::write(&memory_md, "QAXREVOKED_OFFLINE stale file").expect("write stale MEMORY.md");
        let offline_lock = acquire_test_offline_lock(&dir);

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&bot_dir, fs::Permissions::from_mode(0o555))
                .expect("chmod readonly");

            let err = restore_offline_verified_backup_staged(
                &offline_lock,
                &db_path,
                &backup_path,
                Some(&migrations_dir()),
                |_, _| Ok(()),
            )
            .expect_err("readonly bot dir must fail closed");
            assert!(matches!(
                err,
                DbError::Conflict {
                    code: "projected_memory_cleanup_failed",
                    ..
                }
            ));

            fs::set_permissions(&bot_dir, fs::Permissions::from_mode(0o755))
                .expect("restore permissions");
            assert_eq!(
                fs::read_to_string(&memory_md).expect("read preserved MEMORY.md"),
                "QAXREVOKED_OFFLINE stale file"
            );
            let check_db = DeskDb::open(&db_path, Some(&migrations_dir())).expect("reopen live db");
            let notes = check_db
                .list_bot_memory_notes("bot-off", true)
                .expect("list preserved live notes");
            assert!(notes.iter().any(|n| n["noteId"] == "off-live-only"));
            check_db.close().expect("close check db");
        }

        let ((), report) = restore_offline_verified_backup_staged(
            &offline_lock,
            &db_path,
            &backup_path,
            Some(&migrations_dir()),
            |_, _| Ok(()),
        )
        .expect("offline restore succeeds when writable");
        assert_eq!(report.preserved_tombstones, 1);
        assert_eq!(report.purged_memory_notes, 1);
        assert_eq!(report.cleared_projected_memory_files, 1);
        assert!(!memory_md.exists());

        let reopened =
            DeskDb::open(&db_path, Some(&migrations_dir())).expect("reopen after restore");
        let notes = reopened
            .list_bot_memory_notes("bot-off", true)
            .expect("list after offline restore");
        assert_eq!(notes.len(), 1);
        assert_eq!(notes[0]["noteId"], "off-normal");

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn restore_failure_preserves_original_live_db_and_projected_memory_md() {
        let dir = unique_temp_dir("failure-preserves-original");
        let db_path = dir.join("agentflow.db");
        let backup_path = dir.join("backup-orig.db");

        let db = DeskDb::open(&db_path, Some(&migrations_dir())).expect("open db");
        create_test_bot(&db, "bot-keep", "bot-keep");
        db.append_bot_memory_note(AppendMemoryNoteInput {
            bot_id: "bot-keep",
            note_id: "keep-note",
            title: "Keep",
            body: "KEEP_BEFORE_FAIL",
            pinned: false,
            priority: 1,
            expires_at: None,
            scope_ref: None,
        })
        .expect("append keep note");
        db.vacuum_into_verified(&backup_path)
            .expect("create backup");
        db.append_bot_memory_note(AppendMemoryNoteInput {
            bot_id: "bot-keep",
            note_id: "live-post-backup",
            title: "Live Post Backup",
            body: "MUST_SURVIVE_FAILED_RESTORE",
            pinned: false,
            priority: 1,
            expires_at: None,
            scope_ref: None,
        })
        .expect("append live-only note");

        let bot_dir = dir.join("bots").join("bot-keep");
        fs::create_dir_all(&bot_dir).expect("mkdir bot dir");
        let memory_md = bot_dir.join("MEMORY.md");
        fs::write(&memory_md, "ORIGINAL_MEMORY_MD").expect("write MEMORY.md");

        db.close().expect("close live db");
        drop(db);
        let offline_lock = acquire_test_offline_lock(&dir);

        let err = restore_offline_verified_backup_staged(
            &offline_lock,
            &db_path,
            &backup_path,
            Some(&migrations_dir()),
            |_, _| {
                Err::<(), _>(DbError::Conflict {
                    code: "backup_verification_failed",
                    message: "simulated sanitization failure".to_string(),
                })
            },
        )
        .expect_err("failed sanitize must reject restore");
        assert!(matches!(
            err,
            DbError::Conflict {
                code: "backup_verification_failed",
                ..
            }
        ));

        assert_eq!(
            fs::read_to_string(&memory_md).expect("read MEMORY.md"),
            "ORIGINAL_MEMORY_MD"
        );
        let db = DeskDb::open(&db_path, Some(&migrations_dir())).expect("reopen live db");
        let notes = db
            .list_bot_memory_notes("bot-keep", true)
            .expect("list live notes");
        assert!(notes.iter().any(|n| n["noteId"] == "live-post-backup"));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn offline_restore_requires_owned_desk_server_lock() {
        let dir = unique_temp_dir("offline-lock-guard");
        let db_path = dir.join("agentflow.db");
        let backup_path = dir.join("backup-lock.db");
        {
            let db = DeskDb::open(&db_path, Some(&migrations_dir())).expect("open db");
            create_test_bot(&db, "bot-lock", "bot-lock");
            db.vacuum_into_verified(&backup_path)
                .expect("create backup");
            db.close().expect("close db");
        }

        let missing_lock = dir.join("desk.server.lock");
        let err = VerifiedOfflineServerLock::verify_owned_lock_file(&missing_lock)
            .err()
            .expect("missing lock must fail");
        assert!(matches!(
            err,
            DbError::Conflict {
                code: "server_lock_required",
                ..
            }
        ));

        let wrong_name = dir.join("other.lock");
        fs::write(&wrong_name, format!("{}\n", std::process::id())).expect("write wrong name");
        let err = VerifiedOfflineServerLock::verify_owned_lock_file(&wrong_name)
            .err()
            .expect("wrong lock filename must fail");
        assert!(matches!(
            err,
            DbError::Conflict {
                code: "server_lock_required",
                ..
            }
        ));

        fs::write(&missing_lock, "99999999\n").expect("write foreign pid");
        let err = VerifiedOfflineServerLock::verify_owned_lock_file(&missing_lock)
            .err()
            .expect("foreign pid lock must fail");
        assert!(matches!(
            err,
            DbError::Conflict {
                code: "server_lock_required",
                ..
            }
        ));

        let owned_lock = acquire_test_offline_lock(&dir);
        fs::write(&missing_lock, "99999999\n").expect("overwrite lock with foreign pid");
        let err = restore_offline_verified_backup_staged(
            &owned_lock,
            &db_path,
            &backup_path,
            Some(&migrations_dir()),
            |_, _| Ok(()),
        )
        .expect_err("lost lock ownership must fail closed");
        assert!(matches!(
            err,
            DbError::Conflict {
                code: "server_lock_required",
                ..
            }
        ));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn recreating_bot_and_conversation_after_missing_bot_backup_respects_monotonic_floors() {
        let dir = unique_temp_dir("recreate-floors");
        let db_path = dir.join("agentflow.db");
        let backup_without_bot = dir.join("backup-0-without-bot.db");

        let (gen_after_forget, epoch_after_forget, cached_key_before_restore) = {
            let db = DeskDb::open(&db_path, Some(&migrations_dir())).expect("open db");
            create_test_bot(&db, "bot-anchor", "bot-anchor");
            db.vacuum_into_verified(&backup_without_bot)
                .expect("create backup 0 without bot-reborn");

            create_test_bot(&db, "bot-reborn", "bot-reborn");
            db.append_bot_memory_note(AppendMemoryNoteInput {
                bot_id: "bot-reborn",
                note_id: "reborn-revoked",
                title: "Reborn Revoked",
                body: "QAXREVOKED_REBORN",
                pinned: true,
                priority: 9,
                expires_at: None,
                scope_ref: None,
            })
            .expect("append revoked");
            db.upsert_bot_chat_turn(
                "bot-reborn",
                &json!({
                    "conversationId": "conv-reborn",
                    "clientMessageId": "cm-reborn-1",
                    "content": "hello reborn"
                }),
            )
            .expect("create conv-reborn");
            db.forget_bot_memory_note("bot-reborn", "reborn-revoked", 1)
                .expect("forget reborn-revoked");

            let turn = db
                .prepare_bot_turn_context(
                    "bot-reborn",
                    &json!({
                        "conversationId": "conv-reborn",
                        "turnKey": "turn-before-restore",
                        "userText": "check before restore"
                    }),
                )
                .expect("prepare before restore");
            let mem_gen = turn["memoryGeneration"].as_i64().expect("memoryGeneration");
            let cached_key = turn["cacheKey"].clone();
            let epoch: i64 = db
                .with_conn(|conn| {
                    Ok(conn.query_row(
                        "SELECT resume_epoch FROM bot_conversations WHERE conversation_id = 'conv-reborn'",
                        [],
                        |r| r.get(0),
                    )?)
                })
                .expect("read epoch");
            db.close().expect("close live db");
            (mem_gen, epoch, cached_key)
        };

        let offline_lock = acquire_test_offline_lock(&dir);
        let ((), report) = restore_offline_verified_backup_staged(
            &offline_lock,
            &db_path,
            &backup_without_bot,
            Some(&migrations_dir()),
            |_, _| Ok(()),
        )
        .expect("restore backup 0 without bot-reborn");
        assert_eq!(report.preserved_tombstones, 1);

        let db = DeskDb::open(&db_path, Some(&migrations_dir())).expect("reopen after restore");
        create_test_bot(&db, "bot-reborn", "bot-reborn");
        let reborn_bot = db.get_bot("bot-reborn").expect("get recreated bot");
        let gen_on_recreate = reborn_bot["memoryGeneration"]
            .as_i64()
            .expect("recreated memoryGeneration");
        assert!(gen_on_recreate > gen_after_forget);

        let err = db
            .append_bot_memory_note(AppendMemoryNoteInput {
                bot_id: "bot-reborn",
                note_id: "reborn-revoked",
                title: "Retry Revoked",
                body: "QAXREVOKED_REBORN",
                pinned: false,
                priority: 1,
                expires_at: None,
                scope_ref: None,
            })
            .expect_err("revoked note must stay blocked on recreated bot");
        assert!(matches!(
            err,
            DbError::Conflict {
                code: "note_forgotten",
                ..
            }
        ));

        db.upsert_bot_chat_turn(
            "bot-reborn",
            &json!({
                "conversationId": "conv-reborn",
                "clientMessageId": "cm-reborn-2",
                "content": "hello reborn again"
            }),
        )
        .expect("recreate conv-reborn");

        let epoch_on_recreate: i64 = db
            .with_conn(|conn| {
                Ok(conn.query_row(
                    "SELECT resume_epoch FROM bot_conversations WHERE conversation_id = 'conv-reborn'",
                    [],
                    |r| r.get(0),
                )?)
            })
            .expect("read recreated epoch");
        assert!(epoch_on_recreate > epoch_after_forget);

        let turn_after_recreate = db
            .prepare_bot_turn_context(
                "bot-reborn",
                &json!({
                    "conversationId": "conv-reborn",
                    "turnKey": "turn-after-recreate",
                    "userText": "check after recreate",
                    "cachedKey": cached_key_before_restore
                }),
            )
            .expect("prepare after recreate");
        assert_eq!(turn_after_recreate["cacheHit"], false);
        assert_eq!(
            turn_after_recreate["cacheMissReason"],
            "memory_generation_changed"
        );

        db.append_bot_memory_note(AppendMemoryNoteInput {
            bot_id: "bot-reborn",
            note_id: "reborn-new-note",
            title: "Fresh Note",
            body: "FRESH_REBORN_NOTE",
            pinned: false,
            priority: 1,
            expires_at: None,
            scope_ref: None,
        })
        .expect("append new note bumps floor");
        let (gen_after_append, floor_after_append): (i64, i64) = db
            .with_conn(|conn| {
                let g: i64 = conn.query_row(
                    "SELECT memory_generation FROM bots WHERE bot_id = 'bot-reborn'",
                    [],
                    |r| r.get(0),
                )?;
                let f: i64 = conn.query_row(
                    "SELECT min_generation FROM bot_memory_generation_floors WHERE bot_id = 'bot-reborn'",
                    [],
                    |r| r.get(0),
                )?;
                Ok((g, f))
            })
            .expect("read bumped gen and floor");
        assert!(gen_after_append > gen_on_recreate);
        assert_eq!(floor_after_append, gen_after_append);

        let (epoch_after_consume, resume_floor_after_consume): (i64, i64) = db
            .with_conn(|conn| {
                conn.execute(
                    "UPDATE bot_conversations SET resume_token = 'tok-reborn', resume_binding_hash = 'bind-hash' WHERE conversation_id = 'conv-reborn'",
                    [],
                )?;
                Ok(())
            })
            .and_then(|()| {
                db.consume_bot_conversation_resume_token("bot-reborn", "conv-reborn")?;
                db.with_conn(|conn| {
                    let e: i64 = conn.query_row(
                        "SELECT resume_epoch FROM bot_conversations WHERE conversation_id = 'conv-reborn'",
                        [],
                        |r| r.get(0),
                    )?;
                    let f: i64 = conn.query_row(
                        "SELECT min_resume_epoch FROM bot_conversation_resume_floors WHERE conversation_id = 'conv-reborn'",
                        [],
                        |r| r.get(0),
                    )?;
                    Ok((e, f))
                })
            })
            .expect("consume resume token bumps floor");
        assert!(epoch_after_consume > epoch_on_recreate);
        assert_eq!(resume_floor_after_consume, epoch_after_consume);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn adaptive_incremental_vacuum_pages_scales_when_idle_and_stays_bounded() {
        use super::{
            IDLE_SHRINK_MS, INCREMENTAL_VACUUM_MAX_PAGES, INCREMENTAL_VACUUM_PAGES,
            adaptive_incremental_vacuum_pages,
        };

        assert_eq!(
            adaptive_incremental_vacuum_pages(
                INCREMENTAL_VACUUM_PAGES,
                0,
                4096,
                IDLE_SHRINK_MS,
                IDLE_SHRINK_MS
            ),
            0
        );
        assert_eq!(
            adaptive_incremental_vacuum_pages(
                INCREMENTAL_VACUUM_PAGES,
                32_768,
                4096,
                0,
                IDLE_SHRINK_MS
            ),
            INCREMENTAL_VACUUM_PAGES
        );
        assert_eq!(
            adaptive_incremental_vacuum_pages(
                INCREMENTAL_VACUUM_PAGES,
                1024,
                4096,
                IDLE_SHRINK_MS,
                IDLE_SHRINK_MS
            ),
            INCREMENTAL_VACUUM_PAGES
        );
        assert_eq!(
            adaptive_incremental_vacuum_pages(
                INCREMENTAL_VACUUM_PAGES,
                64,
                4096,
                IDLE_SHRINK_MS,
                IDLE_SHRINK_MS
            ),
            64
        );
        assert_eq!(
            adaptive_incremental_vacuum_pages(
                INCREMENTAL_VACUUM_PAGES,
                4096,
                4096,
                IDLE_SHRINK_MS,
                IDLE_SHRINK_MS
            ),
            INCREMENTAL_VACUUM_PAGES * 8
        );
        assert_eq!(
            adaptive_incremental_vacuum_pages(
                INCREMENTAL_VACUUM_PAGES,
                16_384,
                4096,
                IDLE_SHRINK_MS,
                IDLE_SHRINK_MS
            ),
            INCREMENTAL_VACUUM_PAGES * 16
        );
        assert_eq!(
            adaptive_incremental_vacuum_pages(
                INCREMENTAL_VACUUM_PAGES,
                65_536,
                4096,
                IDLE_SHRINK_MS * 2,
                IDLE_SHRINK_MS
            ),
            INCREMENTAL_VACUUM_MAX_PAGES
        );
        assert_eq!(
            adaptive_incremental_vacuum_pages(
                INCREMENTAL_VACUUM_PAGES,
                8192,
                16_384,
                IDLE_SHRINK_MS,
                IDLE_SHRINK_MS
            ),
            512
        );
    }

    #[test]
    fn adaptive_incremental_vacuum_reclaims_large_freelist_faster_than_fixed_slice() {
        use super::{
            IDLE_SHRINK_MS, INCREMENTAL_VACUUM_PAGES, SHORT_LIVED_SQLITE_CACHE_SIZE_KIB,
            configure_short_lived_cache_size, vacuum_into_verified_from_path,
        };
        use rusqlite::OpenFlags;

        let dir = unique_temp_dir("adaptive-inc-vacuum");
        let db_path = dir.join("agentflow.db");
        let backup_path = dir.join("backup.db");
        let db = DeskDb::open(&db_path, Some(&migrations_dir())).expect("open db");

        let long_lived_cache: i64 = db
            .with_conn(|conn| Ok(conn.query_row("PRAGMA cache_size;", [], |r| r.get(0))?))
            .expect("read long-lived cache_size");
        assert_ne!(long_lived_cache, SHORT_LIVED_SQLITE_CACHE_SIZE_KIB);

        db.with_conn(|conn| {
            conn.execute_batch("CREATE TABLE vac_scratch (id INTEGER PRIMARY KEY, payload BLOB);")?;
            let tx = conn.unchecked_transaction()?;
            for id in 0..20i64 {
                tx.execute(
                    "INSERT INTO vac_scratch (id, payload) VALUES (?1, zeroblob(1048576))",
                    params![id],
                )?;
            }
            tx.commit()?;
            conn.execute("DELETE FROM vac_scratch;", [])?;
            Ok(())
        })
        .expect("seed freelist");

        let read_freelist = || -> i64 {
            db.with_conn(|conn| Ok(conn.query_row("PRAGMA freelist_count;", [], |r| r.get(0))?))
                .expect("read freelist_count")
        };

        let initial_freelist = read_freelist();
        assert!(initial_freelist >= 4096);

        let ran_active = db
            .run_incremental_vacuum_adaptive_with_idle(INCREMENTAL_VACUUM_PAGES, 0, IDLE_SHRINK_MS)
            .expect("active adaptive vacuum");
        assert!(ran_active);
        let after_active_freelist = read_freelist();
        let active_reclaimed = initial_freelist - after_active_freelist;
        assert_eq!(active_reclaimed, INCREMENTAL_VACUUM_PAGES);

        let ran_idle = db
            .run_incremental_vacuum_adaptive_with_idle(
                INCREMENTAL_VACUUM_PAGES,
                IDLE_SHRINK_MS,
                IDLE_SHRINK_MS,
            )
            .expect("idle adaptive vacuum");
        assert!(ran_idle);
        let after_idle_freelist = read_freelist();
        let idle_reclaimed = after_active_freelist - after_idle_freelist;
        assert_eq!(idle_reclaimed, INCREMENTAL_VACUUM_PAGES * 8);

        let meta = vacuum_into_verified_from_path(&db_path, &backup_path).expect("vacuum into");
        assert!(meta.integrity_ok);
        assert!(meta.foreign_keys_ok);

        let ro =
            Connection::open_with_flags(&backup_path, OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
        configure_short_lived_cache_size(&ro).expect("set short-lived cache_size");
        let ro_cache: i64 = ro
            .query_row("PRAGMA cache_size;", [], |r| r.get(0))
            .expect("read short-lived cache_size");
        assert_eq!(ro_cache, SHORT_LIVED_SQLITE_CACHE_SIZE_KIB);
        drop(ro);

        let long_lived_cache_after: i64 = db
            .with_conn(|conn| Ok(conn.query_row("PRAGMA cache_size;", [], |r| r.get(0))?))
            .expect("re-read long-lived cache_size");
        assert_eq!(long_lived_cache_after, long_lived_cache);

        let _ = fs::remove_dir_all(&dir);
    }
}
