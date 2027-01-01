use std::path::Path;

use af_desk_db_base::BaseDb;
pub use af_desk_db_base::storage_maintenance::{
    BOT_BLOCKS_TOMBSTONE_SQL, BOT_SCREENSHOT_TTL_MS, EVENTS_MIN_RETAIN_DAYS,
    EVENTS_MIN_RETAIN_ROWS, EVENTS_PRUNE_BATCH_ROWS, EventsPruneOutcome, HistoryPurgeOutcome,
    IDLE_SHRINK_MS, INCREMENTAL_VACUUM_LARGE_FREELIST_BYTES,
    INCREMENTAL_VACUUM_MAX_BYTES_PER_SLICE, INCREMENTAL_VACUUM_MAX_PAGES,
    INCREMENTAL_VACUUM_MIN_FREELIST_BYTES, INCREMENTAL_VACUUM_PAGES, MAINTENANCE_BATCH_ROWS,
    MemoryRestoreSnapshot, MemoryTombstoneRecord, MemoryTombstoneSanitizationReport,
    ROOM_CARDS_TOMBSTONE_SQL, SHORT_LIVED_SQLITE_CACHE_SIZE_KIB, StagedAutoVacuumOutcome,
    StagedMemoryProjectionCleanup, TEMP_ATTACHMENT_TTL_MS, TempBlobGcOutcome, VerifiedBackupMeta,
    VerifiedOfflineServerLock, adaptive_incremental_vacuum_pages,
    migrate_db_to_incremental_auto_vacuum_staged, read_live_memory_restore_snapshot,
    reconcile_staged_memory_tombstones, tombstone_if_bot_conversation_purging,
    vacuum_into_verified_from_path, verify_sqlite_snapshot_readonly,
};
pub use af_desk_db_core::{
    ITEM_SEARCH_BACKFILL_BATCH_ROWS, ItemSearchBackfillOutcome, ItemSearchBackfillState,
};
use af_desk_db_core::{now_millis, with_write_tx};
use rusqlite::{Connection, params};

use crate::migrate::{DbError, DeskDb};

fn close_pending_bot_restart_for_conversation_on_tx(
    tx: &Connection,
    conversation_id: &str,
) -> Result<usize, DbError> {
    crate::bot_restart_continue::close_pending_for_conversation_on_conn(
        tx,
        conversation_id,
        crate::bot_restart_continue::BotRestartContinueReason::Stopped,
    )
}

pub fn apply_migrations_to_staged_db_path(
    staged_db_path: &Path,
    migrations_dir: Option<&Path>,
) -> Result<(), DbError> {
    af_desk_db_base::storage_maintenance::apply_migrations_to_staged_db_path_with(
        staged_db_path,
        migrations_dir,
        crate::migrate::apply_migrations_to_staging_conn,
    )
}

pub fn restore_offline_verified_backup_staged<T>(
    offline_lock: &VerifiedOfflineServerLock,
    db_path: &Path,
    backup_path: &Path,
    migrations_dir: Option<&Path>,
    sanitize_staged: impl FnOnce(&Path, &Path) -> Result<T, DbError>,
) -> Result<(T, MemoryTombstoneSanitizationReport), DbError> {
    af_desk_db_base::storage_maintenance::restore_offline_verified_backup_staged_with(
        offline_lock,
        db_path,
        backup_path,
        migrations_dir,
        crate::migrate::apply_migrations_to_staging_conn,
        crate::session_purge::hide_deleted_session_on_conn,
        sanitize_staged,
    )
}

impl DeskDb {
    pub fn migrations_dir(&self) -> Option<&Path> {
        self.migrations_dir.as_deref()
    }

    pub fn record_projection_mark(&self, consumer: &str, through_seq: i64) -> Result<(), DbError> {
        BaseDb(&self.handle).record_projection_mark(consumer, through_seq)
    }

    pub fn prune_events_batch(
        &self,
        cutoff_iso: &str,
        max_broadcast_seq: i64,
        required_consumers: &[&str],
        batch_limit: usize,
    ) -> Result<EventsPruneOutcome, DbError> {
        BaseDb(&self.handle).prune_events_batch(
            cutoff_iso,
            max_broadcast_seq,
            required_consumers,
            batch_limit,
        )
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn enqueue_history_purge(&self, kind: &str, owner_id: &str) -> Result<(), DbError> {
        BaseDb(&self.handle).enqueue_history_purge(kind, owner_id)
    }

    pub fn pending_bot_conversation_purges(
        &self,
        finished_after_ms: i64,
    ) -> Result<Vec<(String, String)>, DbError> {
        BaseDb(&self.handle).pending_bot_conversation_purges(finished_after_ms)
    }

    pub fn is_bot_conversation_purging(&self, conversation_id: &str) -> Result<bool, DbError> {
        BaseDb(&self.handle).is_bot_conversation_purging(conversation_id)
    }

    pub fn enqueue_bot_conversation_purge(
        &self,
        bot_id: &str,
        conversation_id: &str,
    ) -> Result<(), DbError> {
        if conversation_id.trim().is_empty() {
            return Err(DbError::NotFound {
                code: "conversation_not_found",
                message: "Conversation not found".to_string(),
            });
        }
        let bot = self.get_bot(bot_id)?;
        let canonical_bot_id = bot["botId"].as_str().unwrap_or(bot_id).to_string();
        BaseDb(&self.handle).enqueue_bot_conversation_purge_for_canonical(
            &canonical_bot_id,
            conversation_id,
            close_pending_bot_restart_for_conversation_on_tx,
        )
    }

    pub fn run_history_purge_batch(
        &self,
        batch_limit: usize,
    ) -> Result<HistoryPurgeOutcome, DbError> {
        BaseDb(&self.handle).run_history_purge_batch_with(
            batch_limit,
            crate::session_purge::purge_session_batch_on_conn,
        )
    }

    pub fn register_chat_attachment_tx(
        tx: &Connection,
        owner_id: &str,
        attachment: &crate::write_sessions::RegisterArtifactParams<'_>,
    ) -> Result<(), DbError> {
        BaseDb::register_temp_blob_tx(
            tx,
            attachment.id,
            attachment.rel_path,
            "chat_attachment",
            now_millis() + TEMP_ATTACHMENT_TTL_MS,
        )?;
        if !BaseDb::pin_temp_blob_tx(tx, attachment.id, "chat_message", owner_id)? {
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
        BaseDb::register_temp_blob_tx(tx, id, relpath, kind, expires_ms)
    }

    pub fn pin_temp_blob_tx(
        tx: &Connection,
        blob_id: &str,
        kind: &str,
        owner_id: &str,
    ) -> Result<bool, DbError> {
        BaseDb::pin_temp_blob_tx(tx, blob_id, kind, owner_id)
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn register_temp_blob(
        &self,
        id: &str,
        relpath: &str,
        kind: &str,
        expires_ms: i64,
    ) -> Result<(), DbError> {
        BaseDb(&self.handle).register_temp_blob(id, relpath, kind, expires_ms)
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn pin_temp_blob(
        &self,
        blob_id: &str,
        kind: &str,
        owner_id: &str,
    ) -> Result<bool, DbError> {
        BaseDb(&self.handle).pin_temp_blob(blob_id, kind, owner_id)
    }

    pub fn reclaim_expired_temp_blobs(
        &self,
        data_dir: &Path,
        now_ms: i64,
        estop_active: bool,
        batch_limit: usize,
    ) -> Result<TempBlobGcOutcome, DbError> {
        BaseDb(&self.handle).reclaim_expired_temp_blobs(data_dir, now_ms, estop_active, batch_limit)
    }

    pub fn run_incremental_vacuum_adaptive(&self, base_pages: i64) -> Result<bool, DbError> {
        BaseDb(&self.handle).run_incremental_vacuum_adaptive(base_pages)
    }

    pub fn run_shrink_memory_if_idle(&self, min_idle_ms: i64) -> Result<bool, DbError> {
        BaseDb(&self.handle).run_shrink_memory_if_idle(min_idle_ms)
    }

    pub fn vacuum_into_verified(&self, target_path: &Path) -> Result<VerifiedBackupMeta, DbError> {
        BaseDb(&self.handle).vacuum_into_verified(target_path)
    }

    pub fn item_search_backfill_state(&self) -> Result<Option<ItemSearchBackfillState>, DbError> {
        self.with_read_conn(af_desk_db_core::read_bigram_backfill_state_on_conn)
    }

    pub fn try_run_item_search_backfill_batch(
        &self,
        batch_limit: usize,
    ) -> Result<Option<ItemSearchBackfillOutcome>, DbError> {
        let cap = batch_limit.clamp(1, 2_000);
        self.try_with_conn_maintenance(|conn| {
            let Some(state) = af_desk_db_core::read_bigram_backfill_state_on_conn(conn)? else {
                return Ok(ItemSearchBackfillOutcome {
                    indexed_rows: 0,
                    unindexed_upper_rowid: 0,
                    target_rowid: 0,
                    done: true,
                });
            };
            if state.done {
                return Ok(ItemSearchBackfillOutcome {
                    indexed_rows: 0,
                    unindexed_upper_rowid: state.unindexed_upper_rowid,
                    target_rowid: state.target_rowid,
                    done: true,
                });
            }
            with_write_tx(conn, |tx| {
                let Some(cur) = af_desk_db_core::read_bigram_backfill_state_on_conn(tx)? else {
                    return Ok(ItemSearchBackfillOutcome {
                        indexed_rows: 0,
                        unindexed_upper_rowid: 0,
                        target_rowid: 0,
                        done: true,
                    });
                };
                if cur.done {
                    return Ok(ItemSearchBackfillOutcome {
                        indexed_rows: 0,
                        unindexed_upper_rowid: cur.unindexed_upper_rowid,
                        target_rowid: cur.target_rowid,
                        done: true,
                    });
                }
                let mut rows_stmt = tx.prepare(
                    "SELECT i.rowid, i.kind, i.data, isrc.text
                     FROM items i
                     LEFT JOIN item_search isrc
                       ON isrc.session_id = i.session_id AND isrc.item_id = i.id
                     WHERE i.rowid <= ?1
                     ORDER BY i.rowid DESC
                     LIMIT ?2",
                )?;
                let batch = rows_stmt
                    .query_map(params![cur.unindexed_upper_rowid, cap as i64], |r| {
                        Ok((
                            r.get::<_, i64>(0)?,
                            r.get::<_, String>(1)?,
                            r.get::<_, String>(2)?,
                            r.get::<_, Option<String>>(3)?,
                        ))
                    })?
                    .collect::<Result<Vec<_>, _>>()?;
                drop(rows_stmt);
                if batch.is_empty() {
                    tx.execute(
                        "UPDATE item_search_bigram_state
                         SET unindexed_upper_rowid = 0, done = 1
                         WHERE id = 1",
                        [],
                    )?;
                    return Ok(ItemSearchBackfillOutcome {
                        indexed_rows: 0,
                        unindexed_upper_rowid: 0,
                        target_rowid: cur.target_rowid,
                        done: true,
                    });
                }
                let mut oldest_rowid = cur.unindexed_upper_rowid;
                let fetched_rows = batch.len();
                let mut indexed_rows = 0usize;
                let mut indexed_chars = 0usize;
                let mut stopped_by_char_cap = false;
                for (rowid, kind, raw_data, indexed_text) in batch {
                    let text = match indexed_text {
                        Some(t) => t,
                        None => crate::read::extract_item_search_text_from_raw(&kind, &raw_data),
                    };
                    let text_chars = text.len();
                    if indexed_rows > 0
                        && indexed_chars.saturating_add(text_chars)
                            > af_desk_db_core::ITEM_SEARCH_BACKFILL_MAX_CHARS
                    {
                        stopped_by_char_cap = true;
                        break;
                    }
                    let folded = af_desk_db_core::validation::fold_text_for_search(&text);
                    af_desk_db_core::replace_bigram_row_on_conn(tx, rowid, &folded, true)?;
                    oldest_rowid = rowid;
                    indexed_rows += 1;
                    indexed_chars = indexed_chars.saturating_add(text_chars);
                }
                let next_upper = oldest_rowid.saturating_sub(1);
                let finished = next_upper <= 0 || (fetched_rows < cap && !stopped_by_char_cap);
                let stored_upper = if finished { 0 } else { next_upper };
                tx.execute(
                    "UPDATE item_search_bigram_state
                     SET unindexed_upper_rowid = ?1, done = ?2
                     WHERE id = 1",
                    params![stored_upper, i64::from(finished)],
                )?;
                Ok(ItemSearchBackfillOutcome {
                    indexed_rows,
                    unindexed_upper_rowid: stored_upper,
                    target_rowid: cur.target_rowid,
                    done: finished,
                })
            })
        })
    }
}
