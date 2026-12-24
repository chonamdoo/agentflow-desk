use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use af_desk_db::storage_maintenance::{
    EVENTS_MIN_RETAIN_DAYS, IDLE_SHRINK_MS, INCREMENTAL_VACUUM_PAGES, MAINTENANCE_BATCH_ROWS,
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

    if let Ok(sessions) = run_db(db, |d| d.pending_session_purges()).await {
        for session_id in sessions {
            remove_deleted_session_files(data_dir, &session_id);
        }
    }
    if let Ok(purge) = run_db(db, |d| d.run_history_purge_batch(MAINTENANCE_BATCH_ROWS)).await {
        report.purged_rows = purge.deleted_rows;
    }

    let dir_for_gc = data_dir.to_path_buf();
    let now_ms = Utc::now().timestamp_millis();
    if let Ok(gc) = run_db(db, move |d| {
        d.reclaim_expired_temp_blobs(&dir_for_gc, now_ms, estop_active, MAINTENANCE_BATCH_ROWS)
    })
    .await
    {
        report.deleted_temp_files = gc.deleted_files;
        report.skipped_estop_screenshots = gc.skipped_estop_screenshots;
    }

    let broadcast_seq = realtime.last_broadcast_seq.load(Ordering::Acquire);
    let cutoff_iso = (Utc::now() - ChronoDuration::days(EVENTS_MIN_RETAIN_DAYS)).to_rfc3339();
    let consumers: Vec<&'static str> = required_consumers.to_vec();
    if let Ok(pruned) = run_db(db, move |d| {
        d.prune_events_batch(
            &cutoff_iso,
            broadcast_seq,
            &consumers,
            MAINTENANCE_BATCH_ROWS,
        )
    })
    .await
    {
        report.pruned_events = pruned.deleted_rows;
    }

    if disk_guard.ensure_free_space(data_dir, 0).is_err() {
        report.skipped_low_disk = true;
        return report;
    }

    if let Ok(vac) = run_db(db, |d| {
        d.run_incremental_vacuum_slice(INCREMENTAL_VACUUM_PAGES)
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
    mut shutdown_rx: watch::Receiver<bool>,
) {
    spawn_session_purge(
        Arc::clone(&db),
        Arc::clone(&storage_gate),
        data_dir.clone(),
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
