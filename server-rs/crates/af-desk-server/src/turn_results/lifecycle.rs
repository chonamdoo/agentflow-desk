use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use af_desk_db::DeskDb;
use af_desk_db::turn_results::{TurnNoticeInput, TurnResultArtifactInput};
use serde_json::{Value, json};
use tokio::sync::watch;

use super::copy::{
    CopiedFile, CopyBatchResult, cleanup_newly_created_files, copy_changed_files_async,
};
use super::workdir_scan::{WorkdirSnapshot, capture_changed_files_async, capture_snapshot_async};
use crate::disk_guard::DiskGuard;
use crate::event_hub::{Batch4State, sync_db_events_and_notify};
use crate::http_primitives::run_db;
use crate::mcp_schema_compat::is_class_b_off;
use crate::workspace_isolation::canonical_workspace_lease_key;

const NOTICE_CODE_SKIPPED: &str = "turn_results_skipped";
const MAX_NOTICE_DATA_ITEMS: usize = 50;
const SETTLE_WAIT_TIMEOUT: Duration = Duration::from_secs(2);

static NEXT_TURN_TOKEN: AtomicU64 = AtomicU64::new(1);
static OVERLAP_TRACKER: OnceLock<OverlapTracker> = OnceLock::new();

struct ActiveTurnEntry {
    token: u64,
    can_write: bool,
    tainted: bool,
    settling: bool,
}

struct DirBucket {
    entries: Vec<ActiveTurnEntry>,
    done_tx: watch::Sender<u64>,
    done_rx: watch::Receiver<u64>,
}

impl DirBucket {
    fn new() -> Self {
        let (done_tx, done_rx) = watch::channel(0u64);
        Self {
            entries: Vec::new(),
            done_tx,
            done_rx,
        }
    }
}

#[derive(Default)]
struct OverlapTracker {
    dirs: Mutex<HashMap<PathBuf, DirBucket>>,
}

struct TrackerReleaseGuard {
    key: PathBuf,
    token: u64,
    active: bool,
}

impl TrackerReleaseGuard {
    fn new(key: PathBuf, token: u64) -> Self {
        Self {
            key,
            token,
            active: true,
        }
    }

    fn disarm(mut self) {
        self.active = false;
    }
}

impl Drop for TrackerReleaseGuard {
    fn drop(&mut self) {
        if self.active {
            OverlapTracker::global().release(&self.key, self.token);
        }
    }
}

impl OverlapTracker {
    fn global() -> &'static Self {
        OVERLAP_TRACKER.get_or_init(Self::default)
    }

    async fn acquire(&self, key: &Path, can_write: bool) -> (u64, bool) {
        let token = NEXT_TURN_TOKEN.fetch_add(1, Ordering::Relaxed);
        let deadline = tokio::time::Instant::now() + SETTLE_WAIT_TIMEOUT;
        let mut timed_out = false;
        loop {
            let wait_rx = {
                let mut dirs = self.dirs.lock().unwrap_or_else(|p| p.into_inner());
                let maybe_rx = dirs.get_mut(key).and_then(|bucket| {
                    let has_settling = bucket.entries.iter().any(|entry| entry.settling);
                    let has_running = bucket.entries.iter().any(|entry| !entry.settling);
                    if !timed_out && has_settling && !has_running {
                        let mut rx = bucket.done_rx.clone();
                        let _ = rx.borrow_and_update();
                        Some(rx)
                    } else {
                        None
                    }
                });
                match maybe_rx {
                    Some(rx) => Some(rx),
                    None => {
                        let bucket = dirs.entry(key.to_path_buf()).or_insert_with(DirBucket::new);
                        let mut tainted = timed_out;
                        for entry in &mut bucket.entries {
                            if entry.can_write || timed_out {
                                tainted = true;
                            }
                            if can_write || timed_out {
                                entry.tainted = true;
                            }
                        }
                        bucket.entries.push(ActiveTurnEntry {
                            token,
                            can_write,
                            tainted,
                            settling: false,
                        });
                        return (token, tainted);
                    }
                }
            };
            if let Some(mut rx) = wait_rx {
                let remain = deadline.saturating_duration_since(tokio::time::Instant::now());
                if remain.is_zero() {
                    timed_out = true;
                    continue;
                }
                if tokio::time::timeout(remain, rx.changed()).await.is_err() {
                    timed_out = true;
                }
            }
        }
    }

    fn prepare_settle(
        &self,
        key: &Path,
        token: u64,
        needs_scan: bool,
    ) -> Option<TrackerReleaseGuard> {
        let mut dirs = self.dirs.lock().unwrap_or_else(|p| p.into_inner());
        let bucket = dirs.get_mut(key)?;
        let idx = bucket
            .entries
            .iter()
            .position(|entry| entry.token == token)?;
        if !needs_scan || bucket.entries[idx].tainted {
            bucket.entries.swap_remove(idx);
            bucket.done_tx.send_modify(|v| *v = v.wrapping_add(1));
            if bucket.entries.is_empty() {
                dirs.remove(key);
            }
            return None;
        }
        bucket.entries[idx].settling = true;
        Some(TrackerReleaseGuard::new(key.to_path_buf(), token))
    }

    fn release(&self, key: &Path, token: u64) {
        let mut dirs = self.dirs.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(bucket) = dirs.get_mut(key) {
            if let Some(idx) = bucket.entries.iter().position(|entry| entry.token == token) {
                bucket.entries.swap_remove(idx);
            }
            bucket.done_tx.send_modify(|v| *v = v.wrapping_add(1));
            if bucket.entries.is_empty() {
                dirs.remove(key);
            }
        }
    }

    fn is_tainted(&self, key: &Path, token: u64) -> bool {
        let dirs = self.dirs.lock().unwrap_or_else(|p| p.into_inner());
        dirs.get(key)
            .and_then(|bucket| bucket.entries.iter().find(|entry| entry.token == token))
            .is_none_or(|entry| entry.tainted)
    }
}

pub struct TurnResultsStart<'a> {
    pub db: &'a Arc<DeskDb>,
    pub realtime: &'a Arc<Batch4State>,
    pub disk_guard: &'a Arc<DiskGuard>,
    pub data_dir: &'a Path,
    pub session_id: &'a str,
    pub thread_id: &'a str,
    pub turn_id: &'a str,
    pub cwd: &'a Path,
    pub can_write: bool,
}

struct TurnResultsRun {
    db: Arc<DeskDb>,
    realtime: Arc<Batch4State>,
    disk_guard: Arc<DiskGuard>,
    data_dir: PathBuf,
    session_id: String,
    thread_id: String,
    turn_id: String,
    key: PathBuf,
    token: u64,
    before: Option<WorkdirSnapshot>,
}

pub struct TurnResultsGuard(Option<TurnResultsRun>);

pub async fn start_turn(start: TurnResultsStart<'_>) -> TurnResultsGuard {
    if is_class_b_off() {
        return TurnResultsGuard(None);
    }
    let key = canonical_workspace_lease_key(start.cwd);
    let (token, tainted) = OverlapTracker::global()
        .acquire(&key, start.can_write)
        .await;
    let acquire_guard = TrackerReleaseGuard::new(key.clone(), token);
    let before = if tainted {
        None
    } else {
        match capture_snapshot_async(start.cwd.to_path_buf(), start.data_dir.to_path_buf()).await {
            Ok(snapshot) => Some(snapshot),
            Err(err) => {
                eprintln!(
                    "turn_results start snapshot failed for {}:{}: {err}",
                    start.session_id, start.turn_id
                );
                None
            }
        }
    };
    acquire_guard.disarm();
    TurnResultsGuard(Some(TurnResultsRun {
        db: Arc::clone(start.db),
        realtime: Arc::clone(start.realtime),
        disk_guard: Arc::clone(start.disk_guard),
        data_dir: start.data_dir.to_path_buf(),
        session_id: start.session_id.to_string(),
        thread_id: start.thread_id.to_string(),
        turn_id: start.turn_id.to_string(),
        key,
        token,
        before,
    }))
}

pub struct PendingTurnResults {
    db: Arc<DeskDb>,
    realtime: Arc<Batch4State>,
    session_id: String,
    thread_id: String,
    turn_id: String,
    batch: Option<CopyBatchResult>,
}

impl PendingTurnResults {
    pub async fn commit(mut self) {
        if let Some(batch) = self.batch.take() {
            persist_batch(
                &self.db,
                &self.realtime,
                &self.session_id,
                &self.thread_id,
                &self.turn_id,
                batch,
            )
            .await;
        }
    }
}

impl Drop for PendingTurnResults {
    fn drop(&mut self) {
        if let Some(batch) = self.batch.take() {
            cleanup_newly_created_files(batch.results_dir.as_deref(), &batch.copied);
        }
    }
}

impl TurnResultsGuard {
    pub async fn stage(&mut self) -> Option<PendingTurnResults> {
        let run = self.0.take()?;
        let needs_scan = !is_class_b_off() && run.before.is_some();
        let release_guard =
            OverlapTracker::global().prepare_settle(&run.key, run.token, needs_scan)?;
        stage_turn(run, release_guard).await
    }

    pub async fn finish(&mut self) {
        if let Some(pending) = self.stage().await {
            pending.commit().await;
        }
    }
}

impl Drop for TurnResultsGuard {
    fn drop(&mut self) {
        if let Some(run) = self.0.take() {
            let needs_scan = !is_class_b_off() && run.before.is_some();
            if let Some(release_guard) =
                OverlapTracker::global().prepare_settle(&run.key, run.token, needs_scan)
                && let Ok(handle) = tokio::runtime::Handle::try_current()
            {
                handle.spawn(async move {
                    if let Some(pending) = stage_turn(run, release_guard).await {
                        pending.commit().await;
                    }
                });
            }
        }
    }
}

struct CancelOnDrop {
    flag: Arc<AtomicBool>,
    active: bool,
}

impl CancelOnDrop {
    fn new(flag: Arc<AtomicBool>) -> Self {
        Self { flag, active: true }
    }

    fn disarm(mut self) {
        self.active = false;
    }
}

impl Drop for CancelOnDrop {
    fn drop(&mut self) {
        if self.active {
            self.flag.store(true, Ordering::Release);
        }
    }
}

async fn stage_turn(
    run: TurnResultsRun,
    release_guard: TrackerReleaseGuard,
) -> Option<PendingTurnResults> {
    if is_class_b_off() {
        return None;
    }
    let before = run.before?;
    let (after, changes) = match capture_changed_files_async(before, run.data_dir.clone()).await {
        Ok(pair) => pair,
        Err(err) => {
            eprintln!(
                "turn_results end snapshot failed for {}:{}: {err}",
                run.session_id, run.turn_id
            );
            return None;
        }
    };
    if changes.is_empty() {
        return None;
    }
    if is_class_b_off() || OverlapTracker::global().is_tainted(&run.key, run.token) {
        return None;
    }
    let cancel_flag = Arc::new(AtomicBool::new(false));
    let cancel_guard = CancelOnDrop::new(Arc::clone(&cancel_flag));
    let staged = match copy_changed_files_async(
        after.root_dir,
        run.data_dir.clone(),
        run.session_id.clone(),
        run.turn_id.clone(),
        changes,
        Arc::clone(&run.disk_guard),
        cancel_flag,
    )
    .await
    {
        Ok(staged) => staged,
        Err(err) => {
            eprintln!(
                "turn_results copy failed for {}:{}: {err}",
                run.session_id, run.turn_id
            );
            return None;
        }
    };
    if is_class_b_off() || OverlapTracker::global().is_tainted(&run.key, run.token) {
        drop(staged);
        return None;
    }
    cancel_guard.disarm();
    let batch = staged.disarm();
    drop(release_guard);
    Some(PendingTurnResults {
        db: run.db,
        realtime: run.realtime,
        session_id: run.session_id,
        thread_id: run.thread_id,
        turn_id: run.turn_id,
        batch: Some(batch),
    })
}

async fn persist_batch(
    db: &Arc<DeskDb>,
    realtime: &Arc<Batch4State>,
    session_id: &str,
    thread_id: &str,
    turn_id: &str,
    batch: CopyBatchResult,
) {
    let notice_message = batch.notice_message();
    let CopyBatchResult {
        results_dir,
        copied,
        skipped,
    } = batch;
    let mut should_notify = false;
    if !copied.is_empty() {
        should_notify |=
            register_copied_artifacts(db, session_id, turn_id, results_dir.as_deref(), copied)
                .await;
    }
    if let Some(message) = notice_message {
        should_notify |=
            record_skipped_notice(db, session_id, thread_id, turn_id, message, skipped).await;
    }
    if should_notify {
        sync_db_events_and_notify(db, realtime).await;
    }
}

async fn register_copied_artifacts(
    db: &Arc<DeskDb>,
    session_id: &str,
    turn_id: &str,
    results_dir: Option<&crate::artifact_security::PinnedDir>,
    copied: Vec<CopiedFile>,
) -> bool {
    let sid = session_id.to_string();
    let tid = turn_id.to_string();
    let copied_for_db = copied.clone();
    match run_db(db, move |d| {
        let mut entries = Vec::with_capacity(copied_for_db.len());
        for file in &copied_for_db {
            match i64::try_from(file.size_bytes) {
                Ok(size_bytes) => entries.push(TurnResultArtifactInput {
                    kind: file.kind,
                    name: &file.name,
                    media_type: &file.media_type,
                    rel_path: &file.rel_path,
                    size_bytes,
                    sha256: Some(&file.sha256),
                }),
                Err(_) => {
                    eprintln!(
                        "turn_results file size overflow for {sid}:{tid}: {}",
                        file.name
                    );
                }
            }
        }
        if entries.is_empty() {
            return Ok(false);
        }
        let reg = d.register_turn_results(&sid, &tid, &entries)?;
        Ok(!reg.inserted.is_empty())
    })
    .await
    {
        Ok(inserted_any) => inserted_any,
        Err(err) => {
            cleanup_newly_created_files(results_dir, &copied);
            crate::session_runner::turn_db_failed();
            eprintln!("turn_results db registration failed for {session_id}:{turn_id}: {err}");
            false
        }
    }
}

async fn record_skipped_notice(
    db: &Arc<DeskDb>,
    session_id: &str,
    thread_id: &str,
    turn_id: &str,
    message: String,
    skipped: Vec<super::copy::SkippedFile>,
) -> bool {
    let sid = session_id.to_string();
    let thid = thread_id.to_string();
    let tid = turn_id.to_string();
    let skipped_count = skipped.len();
    let items: Vec<Value> = skipped
        .iter()
        .take(MAX_NOTICE_DATA_ITEMS)
        .map(|item| {
            json!({
                "name": item.name,
                "reason": item.reason.reason_ko(),
            })
        })
        .collect();
    let data = json!({
        "skippedCount": skipped_count,
        "truncated": skipped_count > MAX_NOTICE_DATA_ITEMS,
        "items": items,
    });
    match run_db(db, move |d| {
        let reg = d.record_turn_notice(&TurnNoticeInput {
            session_id: &sid,
            turn_id: &tid,
            thread_id: Some(&thid),
            level: "warning",
            code: NOTICE_CODE_SKIPPED,
            message: &message,
            data: Some(data),
        })?;
        Ok(reg.inserted)
    })
    .await
    {
        Ok(inserted) => inserted,
        Err(err) => {
            eprintln!("turn_results notice failed for {session_id}:{turn_id}: {err}");
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unique_key(label: &str) -> PathBuf {
        PathBuf::from(format!(
            "/tmp/af-turn-results-overlap-{label}-{}-{}",
            std::process::id(),
            uuid::Uuid::new_v4().simple()
        ))
    }

    #[tokio::test]
    async fn overlap_taints_both_writable_turns() {
        let tracker = OverlapTracker::default();
        let key = unique_key("two-writers");
        let (tok_a, tainted_a) = tracker.acquire(&key, true).await;
        let (tok_b, tainted_b) = tracker.acquire(&key, true).await;
        assert!(!tainted_a);
        assert!(tainted_b);
        assert!(tracker.is_tainted(&key, tok_a));
        assert!(tracker.is_tainted(&key, tok_b));
        assert!(tracker.prepare_settle(&key, tok_a, true).is_none());
        assert!(tracker.prepare_settle(&key, tok_b, true).is_none());
        assert!(tracker.prepare_settle(&key, tok_a, true).is_none());
    }

    #[tokio::test]
    async fn serial_writable_turns_waiting_on_settling_do_not_taint_each_other() {
        let tracker = Arc::new(OverlapTracker::default());
        let key = unique_key("serial-settling");
        let (tok_a, tainted_a) = tracker.acquire(&key, true).await;
        assert!(!tainted_a);
        let settling_guard = tracker
            .prepare_settle(&key, tok_a, true)
            .expect("enter settling");
        let tracker_b = Arc::clone(&tracker);
        let key_b = key.clone();
        let handle_b = tokio::spawn(async move { tracker_b.acquire(&key_b, true).await });
        tokio::time::sleep(Duration::from_millis(40)).await;
        assert!(!tracker.is_tainted(&key, tok_a));
        tracker.release(&key, tok_a);
        settling_guard.disarm();
        let (tok_b, tainted_b) = handle_b.await.expect("join turn b");
        assert!(!tainted_b);
        assert!(!tracker.is_tainted(&key, tok_b));
        tracker.release(&key, tok_b);
    }

    #[tokio::test]
    async fn register_copied_artifacts_cleans_up_new_files_on_db_error_only() {
        let base = std::env::temp_dir().join(format!(
            "af-turn-results-rollback-{}-{}",
            std::process::id(),
            uuid::Uuid::new_v4().simple()
        ));
        let data_dir = base.join("data");
        let res_dir = data_dir.join("artifacts/s-missing/results");
        std::fs::create_dir_all(&res_dir).expect("mkdir");
        let db = Arc::new(
            DeskDb::open(
                &base.join("agentflow.db"),
                Some(&af_desk_db::test_support::migrations_dir()),
            )
            .expect("open db"),
        );
        let new_file = res_dir.join("new.md");
        std::fs::write(&new_file, b"new").expect("write new");
        let new_meta = std::fs::metadata(&new_file).expect("new meta");
        let (new_dev, new_ino) = crate::artifact_security::file_dev_ino(&new_meta);
        let keep_file = res_dir.join("keep.md");
        std::fs::write(&keep_file, b"keep").expect("write keep");
        let keep_meta = std::fs::metadata(&keep_file).expect("keep meta");
        let (keep_dev, keep_ino) = crate::artifact_security::file_dev_ino(&keep_meta);
        let pinned = crate::artifact_security::open_pinned_dir(&res_dir).expect("pin");
        let copied = vec![
            CopiedFile {
                name: "new.md".to_string(),
                kind: "file",
                media_type: "text/markdown".to_string(),
                rel_path: "artifacts/s-missing/results/new.md".to_string(),
                size_bytes: 3,
                sha256: "0".repeat(64),
                stored_name: "new.md".to_string(),
                newly_created: true,
                stored_dev: new_dev,
                stored_ino: new_ino,
            },
            CopiedFile {
                name: "keep.md".to_string(),
                kind: "file",
                media_type: "text/markdown".to_string(),
                rel_path: "artifacts/s-missing/results/keep.md".to_string(),
                size_bytes: 4,
                sha256: "1".repeat(64),
                stored_name: "keep.md".to_string(),
                newly_created: false,
                stored_dev: keep_dev,
                stored_ino: keep_ino,
            },
        ];
        let inserted =
            register_copied_artifacts(&db, "s-missing", "t-1", Some(&pinned), copied).await;
        assert!(!inserted);
        assert!(!new_file.exists());
        assert!(keep_file.exists());
        let _ = std::fs::remove_dir_all(&base);
    }
}
