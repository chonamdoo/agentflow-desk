use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use af_desk_db::storage_maintenance::{
    EVENTS_MIN_RETAIN_DAYS, EVENTS_PRUNE_BATCH_ROWS, IDLE_SHRINK_MS, INCREMENTAL_VACUUM_PAGES,
    ITEM_SEARCH_BACKFILL_BATCH_ROWS, MAINTENANCE_BATCH_ROWS,
};
use af_desk_db::{DbError, DeskDb};
use chrono::{Duration as ChronoDuration, Utc};
use tokio::sync::watch;

use crate::disk_guard::{DiskGuard, StorageGate};
use crate::event_hub::Batch4State;
use crate::routes_batch1::run_db;
use crate::routes_batch3::session_delete::remove_deleted_session_files;

const STORAGE_MAINTENANCE_INTERVAL: Duration = Duration::from_secs(60);
const SESSION_PURGE_BACKOFF: Duration = Duration::from_millis(10);
const SESSION_PURGE_SLOW_WAIT: Duration = Duration::from_secs(5);

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StorageMaintenanceTickReport {
    pub estop_active: bool,
    pub purged_rows: usize,
    pub deleted_temp_files: usize,
    pub skipped_estop_screenshots: usize,
    pub pruned_events: usize,
    pub ran_incremental_vacuum: bool,
    pub ran_shrink_memory: bool,
    pub skipped_low_disk: bool,
}

/// Runs one bounded storage maintenance cycle respecting `estop=1`, `StorageGate`, and the 2 GiB `DiskGuard`.
pub async fn run_storage_maintenance_tick(
    db: &Arc<DeskDb>,
    realtime: &Arc<Batch4State>,
    storage_gate: &Arc<StorageGate>,
    disk_guard: &Arc<DiskGuard>,
    data_dir: &Path,
    required_consumers: &[&'static str],
) -> StorageMaintenanceTickReport {
    let mut report = StorageMaintenanceTickReport::default();

    let Some(_shared_gate) = storage_gate.try_read() else {
        return report;
    };

    let estop_active = run_db(db, |d| d.get_estop_state().map(|(e, _, _)| e))
        .await
        .unwrap_or(false);
    report.estop_active = estop_active;

    let now_ms = Utc::now().timestamp_millis();
    if let Ok(sessions) = run_db(db, |d| d.pending_session_purges()).await {
        for session_id in sessions {
            remove_deleted_session_files(data_dir, &session_id);
        }
    }
    let recent_cutoff_ms = now_ms.saturating_sub(86_400_000);
    if let Ok(bot_convs) = run_db(db, move |d| {
        d.pending_bot_conversation_purges(recent_cutoff_ms)
    })
    .await
    {
        for (conversation_id, bot_id) in bot_convs {
            crate::agy_account::remove_private_chat_gemini_dir_for_bot(
                data_dir,
                &bot_id,
                &conversation_id,
            );
        }
    }
    if let Ok(purge) = run_db(db, |d| d.run_history_purge_batch(MAINTENANCE_BATCH_ROWS)).await {
        report.purged_rows = purge.deleted_rows;
    }

    let dir_for_gc = data_dir.to_path_buf();
    let now_u64 = u64::try_from(now_ms).unwrap_or(0);
    let _ = run_db(db, move |d| {
        let _ = crate::secret_requests::sweep_expired_secret_requests(d, None, now_u64);
        Ok(())
    })
    .await;
    if let Ok(gc) = run_db(db, move |d| {
        d.reclaim_expired_temp_blobs(&dir_for_gc, now_ms, estop_active, MAINTENANCE_BATCH_ROWS)
    })
    .await
    {
        report.deleted_temp_files = gc.deleted_files;
        report.skipped_estop_screenshots = gc.skipped_estop_screenshots;
    }
    crate::project_materials::doc_draft_sweep::sweep_stale_doc_draft_artifacts_best_effort(
        db, data_dir,
    )
    .await;

    let broadcast_seq = realtime.last_broadcast_seq.load(Ordering::Acquire);
    let cutoff_iso = (Utc::now() - ChronoDuration::days(EVENTS_MIN_RETAIN_DAYS)).to_rfc3339();
    let consumers: Vec<&'static str> = required_consumers.to_vec();
    if let Ok(pruned) = run_db(db, move |d| {
        d.prune_events_batch(
            &cutoff_iso,
            broadcast_seq,
            &consumers,
            EVENTS_PRUNE_BATCH_ROWS,
        )
    })
    .await
    {
        report.pruned_events = pruned.deleted_rows;
        if pruned.deleted_rows > 0 {
            realtime.invalidate_event_window();
        }
    }

    if disk_guard.ensure_free_space(data_dir, 0).is_err() {
        report.skipped_low_disk = true;
        return report;
    }

    if let Ok(vac) = run_db(db, |d| {
        d.run_incremental_vacuum_adaptive(INCREMENTAL_VACUUM_PAGES)
    })
    .await
    {
        report.ran_incremental_vacuum = vac;
    }
    if let Ok(shrunk) = run_db(db, |d| d.run_shrink_memory_if_idle(IDLE_SHRINK_MS)).await {
        report.ran_shrink_memory = shrunk;
    }
    report
}

/// Spawns the background storage maintenance loop for `HostMode::Normal` only.
pub fn spawn_storage_maintenance(
    db: Arc<DeskDb>,
    realtime: Arc<Batch4State>,
    storage_gate: Arc<StorageGate>,
    disk_guard: Arc<DiskGuard>,
    data_dir: PathBuf,
    vault: Option<Arc<crate::vault::ServerVault>>,
    mut shutdown_rx: watch::Receiver<bool>,
) {
    crate::providers::agy_sandbox_profile::sweep_stale_leader_tmp_dirs_in(
        &std::env::temp_dir(),
        crate::lock::is_pid_alive,
    );
    spawn_session_purge(
        Arc::clone(&db),
        Arc::clone(&storage_gate),
        data_dir.clone(),
        shutdown_rx.clone(),
    );
    spawn_item_search_backfill(
        Arc::clone(&db),
        Arc::clone(&storage_gate),
        shutdown_rx.clone(),
    );
    tokio::spawn(async move {
        let mut ticker = tokio::time::interval(STORAGE_MAINTENANCE_INTERVAL);
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        ticker.tick().await;
        loop {
            tokio::select! {
                _ = ticker.tick() => {
                    if *shutdown_rx.borrow() {
                        break;
                    }
                    if let Some(ref v) = vault {
                        let v_sweep = Arc::clone(v);
                        let now_u64 = u64::try_from(Utc::now().timestamp_millis()).unwrap_or(0);
                        let _ = run_db(&db, move |d| {
                            let _ = crate::secret_requests::sweep_expired_secret_requests(
                                d,
                                Some(&v_sweep),
                                now_u64,
                            );
                            Ok(())
                        })
                        .await;
                    }
                    let _ = run_storage_maintenance_tick(
                        &db,
                        &realtime,
                        &storage_gate,
                        &disk_guard,
                        &data_dir,
                        &["realtime_hub"],
                    )
                    .await;
                }
                changed = shutdown_rx.changed() => {
                    if changed.is_err() || *shutdown_rx.borrow() {
                        break;
                    }
                }
            }
        }
    });
}

const ITEM_SEARCH_BACKFILL_RETRY_BASE: Duration = Duration::from_secs(1);
const ITEM_SEARCH_BACKFILL_RETRY_MAX: Duration = Duration::from_secs(60);

fn spawn_item_search_backfill(
    db: Arc<DeskDb>,
    storage_gate: Arc<StorageGate>,
    mut shutdown_rx: watch::Receiver<bool>,
) {
    tokio::spawn(async move {
        let mut logged_start = false;
        let mut retry_delay = ITEM_SEARCH_BACKFILL_RETRY_BASE;
        while !stop_requested(&shutdown_rx) {
            let outcome = when_database_free(&db, &storage_gate, &shutdown_rx, |d: &DeskDb| {
                d.try_run_item_search_backfill_batch(ITEM_SEARCH_BACKFILL_BATCH_ROWS)
            })
            .await;
            match outcome {
                Some(Ok(res)) if res.done => {
                    if logged_start {
                        eprintln!(
                            "item_search bigram backfill: complete at target rowid {}",
                            res.target_rowid
                        );
                    }
                    return;
                }
                Some(Ok(res)) => {
                    retry_delay = ITEM_SEARCH_BACKFILL_RETRY_BASE;
                    if !logged_start {
                        logged_start = true;
                        eprintln!(
                            "item_search bigram backfill: remaining through rowid {} of {}",
                            res.unindexed_upper_rowid, res.target_rowid
                        );
                    }
                    tokio::select! {
                        _ = tokio::time::sleep(SESSION_PURGE_BACKOFF) => {}
                        _ = shutdown_rx.changed() => {}
                    }
                }
                Some(Err(error)) => {
                    eprintln!(
                        "item_search bigram backfill: batch failed ({error}), retrying in {}s",
                        retry_delay.as_secs()
                    );
                    tokio::select! {
                        _ = tokio::time::sleep(retry_delay) => {}
                        _ = shutdown_rx.changed() => {}
                    }
                    retry_delay = (retry_delay * 2).min(ITEM_SEARCH_BACKFILL_RETRY_MAX);
                }
                None => {
                    return;
                }
            }
        }
    });
}

fn spawn_session_purge(
    db: Arc<DeskDb>,
    storage_gate: Arc<StorageGate>,
    data_dir: PathBuf,
    mut shutdown_rx: watch::Receiver<bool>,
) {
    tokio::spawn(async move {
        let mut ticker = tokio::time::interval(STORAGE_MAINTENANCE_INTERVAL);
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        while !stop_requested(&shutdown_rx) {
            tokio::select! {
                _ = ticker.tick() => {
                    drain_session_purges(&db, &storage_gate, &data_dir, &shutdown_rx).await;
                }
                _ = shutdown_rx.changed() => {}
            }
        }
    });
}

fn stop_requested(shutdown_rx: &watch::Receiver<bool>) -> bool {
    *shutdown_rx.borrow() || shutdown_rx.has_changed().is_err()
}

async fn drain_session_purges(
    db: &Arc<DeskDb>,
    storage_gate: &StorageGate,
    data_dir: &Path,
    shutdown_rx: &watch::Receiver<bool>,
) {
    let listed = when_database_free(db, storage_gate, shutdown_rx, |d: &DeskDb| {
        d.try_pending_session_purges()
    })
    .await;
    let session_ids = match listed {
        Some(Ok(session_ids)) => session_ids,
        Some(Err(error)) => {
            eprintln!("session purge: could not list accepted deletes: {error}");
            return;
        }
        None => return,
    };
    for session_id in session_ids {
        remove_deleted_session_files(data_dir, &session_id);
        loop {
            let id = session_id.clone();
            let batch = when_database_free(db, storage_gate, shutdown_rx, move |d: &DeskDb| {
                d.try_run_session_purge_batch(&id, MAINTENANCE_BATCH_ROWS)
            })
            .await;
            match batch {
                Some(Ok((_, true))) => break,
                Some(Ok((deleted, false))) if deleted > 0 => {
                    tokio::time::sleep(SESSION_PURGE_BACKOFF).await;
                }
                Some(Ok(_)) => {
                    eprintln!("session purge: {session_id} made no progress, retrying later");
                    break;
                }
                Some(Err(error)) => {
                    eprintln!("session purge: {session_id} failed, retrying later: {error}");
                    break;
                }
                None => {
                    eprintln!("session purge: stopped for shutdown, continuing at next start");
                    return;
                }
            }
        }
    }
}

async fn when_database_free<T, F>(
    db: &Arc<DeskDb>,
    storage_gate: &StorageGate,
    shutdown_rx: &watch::Receiver<bool>,
    step: F,
) -> Option<Result<T, DbError>>
where
    T: Send + 'static,
    F: Fn(&DeskDb) -> Result<Option<T>, DbError> + Clone + Send + 'static,
{
    let mut waited = Duration::ZERO;
    while !stop_requested(shutdown_rx) {
        if let Some(_shared_gate) = storage_gate.try_read() {
            match run_db(db, step.clone()).await {
                Ok(Some(value)) => return Some(Ok(value)),
                Ok(None) => {}
                Err(error) => return Some(Err(error)),
            }
        }
        tokio::time::sleep(SESSION_PURGE_BACKOFF).await;
        waited += SESSION_PURGE_BACKOFF;
        if waited == SESSION_PURGE_SLOW_WAIT {
            eprintln!("session purge: still waiting for the database");
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::PathBuf;
    use std::sync::Arc;

    use af_desk_db::DeskDb;
    use af_desk_db::storage_maintenance::{
        INCREMENTAL_VACUUM_PAGES, SHORT_LIVED_SQLITE_CACHE_SIZE_KIB,
    };

    use super::run_storage_maintenance_tick;
    use crate::disk_guard::{DiskGuard, StorageGate};
    use crate::event_hub::Batch4State;

    #[tokio::test]
    async fn maintenance_tick_reclaims_adaptive_pages_on_full_path() {
        let root = std::env::temp_dir().join(format!("af-maint-tick-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&root).expect("create temp root");
        let db_path = root.join("agentflow.db");
        let migrations_dir =
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../af-desk-db/migrations");
        let db = Arc::new(DeskDb::open(&db_path, Some(&migrations_dir)).expect("open db"));

        db.with_conn(|conn| {
            conn.execute_batch("CREATE TABLE vac_scratch (id INTEGER PRIMARY KEY, payload BLOB);")?;
            let tx = conn.unchecked_transaction()?;
            for id in 0..68i64 {
                tx.execute(
                    "INSERT INTO vac_scratch (id, payload) VALUES (?1, zeroblob(1048576))",
                    [id],
                )?;
            }
            tx.commit()?;
            conn.execute("DELETE FROM vac_scratch;", [])?;
            Ok(())
        })
        .expect("seed freelist");

        let realtime = Arc::new(Batch4State::default());
        let storage_gate = Arc::new(StorageGate::default());
        let disk_guard = Arc::new(DiskGuard::new());
        disk_guard.set_override_free_bytes(Some(10 * 1024 * 1024 * 1024));

        let read_freelist = || -> i64 {
            db.with_conn(|conn| Ok(conn.query_row("PRAGMA freelist_count;", [], |r| r.get(0))?))
                .expect("read freelist")
        };

        let before_large = read_freelist();
        assert!(before_large >= 16_384);
        let large_report = run_storage_maintenance_tick(
            &db,
            &realtime,
            &storage_gate,
            &disk_guard,
            &root,
            &["realtime_hub"],
        )
        .await;
        assert!(large_report.ran_incremental_vacuum);
        let after_large = read_freelist();
        assert_eq!(before_large - after_large, INCREMENTAL_VACUUM_PAGES * 16);
        assert!(after_large < 16_384);

        let medium_report = run_storage_maintenance_tick(
            &db,
            &realtime,
            &storage_gate,
            &disk_guard,
            &root,
            &["realtime_hub"],
        )
        .await;
        assert!(medium_report.ran_incremental_vacuum);
        let after_medium = read_freelist();
        assert_eq!(after_large - after_medium, INCREMENTAL_VACUUM_PAGES * 8);

        let cache_size: i64 = db
            .with_conn(|conn| Ok(conn.query_row("PRAGMA cache_size;", [], |r| r.get(0))?))
            .expect("read cache_size");
        assert_ne!(cache_size, SHORT_LIVED_SQLITE_CACHE_SIZE_KIB);

        let _ = fs::remove_dir_all(&root);
    }
}
