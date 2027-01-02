use std::collections::HashSet;
use std::sync::Arc;
use std::sync::atomic::{AtomicI64, AtomicU64, Ordering};
use std::time::Duration;

use af_desk_db::DeskDb;
use serde_json::Value;
use tokio::sync::{Mutex, broadcast};

use crate::computer_use::ComputerUseManager;
use crate::http_primitives::run_db;
use crate::pty_registry::PtySessionRegistry;

pub const EVENT_DRAIN_PAGE_SIZE: usize = 500;

/// Lightweight in-memory WebSocket event delivered without writing to SQLite `events`.
#[derive(Debug, Clone)]
pub struct EphemeralEvent {
    pub event_type: String,
    pub bot_id: Option<String>,
    pub session_id: Option<String>,
    pub payload: Value,
    pub ts: String,
}

#[derive(Debug, Clone)]
pub struct RealtimeEvent {
    pub seq: i64,
    pub event_type: String,
    pub bot_id: Option<String>,
    pub session_id: Option<String>,
    pub payload: Value,
}

const SNAPSHOT_ETAG_CACHE_MAX_ENTRIES: usize = 32;

#[derive(Debug, Clone)]
pub struct CachedSnapshotEtag {
    pub rev_key: [u8; 32],
    pub etag_opaque: String,
    pub locale: &'static str,
    pub expires_at_ms: Option<u64>,
    pub cli_fp_digest: String,
    pub provider_accounts: Vec<Value>,
}

#[derive(Default)]
pub struct SnapshotEtagCache {
    entries: std::sync::Mutex<Vec<CachedSnapshotEtag>>,
}

impl SnapshotEtagCache {
    pub fn lookup(&self, rev_key: &[u8; 32], now_ms: u64) -> Option<CachedSnapshotEtag> {
        let mut guard = self.entries.lock().ok()?;
        let pos = guard.iter().position(|entry| {
            entry.rev_key == *rev_key && entry.expires_at_ms.is_none_or(|exp| now_ms < exp)
        })?;
        let entry = guard.remove(pos);
        guard.push(entry.clone());
        Some(entry)
    }

    pub fn insert(&self, entry: CachedSnapshotEtag) {
        let Ok(mut guard) = self.entries.lock() else {
            return;
        };
        if let Some(pos) = guard
            .iter()
            .position(|existing| existing.rev_key == entry.rev_key)
        {
            guard.remove(pos);
        }
        guard.push(entry);
        if guard.len() > SNAPSHOT_ETAG_CACHE_MAX_ENTRIES {
            let overflow = guard.len() - SNAPSHOT_ETAG_CACHE_MAX_ENTRIES;
            guard.drain(0..overflow);
        }
    }
}

pub struct Batch4State {
    pub events_tx: broadcast::Sender<RealtimeEvent>,
    pub ephemeral_tx: broadcast::Sender<EphemeralEvent>,
    pub frame_tx: broadcast::Sender<Arc<str>>,
    pub af_inbox_tx: broadcast::Sender<Vec<af_desk_db::InboxItemRecord>>,
    pub db_notify_tx: broadcast::Sender<()>,
    pub personal_capability_tx: broadcast::Sender<()>,
    pub last_broadcast_seq: AtomicI64,
    db_event_seed_token: std::sync::Mutex<Option<(u64, i64)>>,
    last_event_window: std::sync::Mutex<Option<(i64, Option<i64>)>>,
    pub snapshot_revision: AtomicU64,
    pub snapshot_etag_cache: Arc<SnapshotEtagCache>,
    pub computer_use: Arc<ComputerUseManager>,
    pub pty_sessions: Arc<PtySessionRegistry>,
    publish_lock: Mutex<()>,
    ws_reconcile_interval: std::sync::Mutex<Option<Duration>>,
    #[cfg(any(test, feature = "test-support"))]
    delegation_poll_interval: std::sync::Mutex<Option<Duration>>,
    #[cfg(any(test, feature = "test-support"))]
    af_abort_timeout_override: std::sync::Mutex<Option<Duration>>,
    #[cfg(any(test, feature = "test-support"))]
    af_abort_retry_backoff_override_ms: std::sync::Mutex<Option<i64>>,
    in_flight_af_abort_retries: std::sync::Mutex<HashSet<String>>,
    host_mode: std::sync::Mutex<Option<crate::routes_wave0::HostModeHandle>>,
    setup_status_cache: std::sync::Mutex<Option<Arc<dyn ProviderLoginStatusCache>>>,
}

pub trait ProviderLoginStatusCache: Send + Sync {
    fn invalidate_provider(&self, provider_id: &str);
}

impl Default for Batch4State {
    fn default() -> Self {
        let (events_tx, _) = broadcast::channel(256);
        let (ephemeral_tx, _) = broadcast::channel(256);
        let (frame_tx, _) = broadcast::channel(64);
        let (af_inbox_tx, _) = broadcast::channel(64);
        let (db_notify_tx, _) = broadcast::channel(256);
        let (personal_capability_tx, _) = broadcast::channel(64);
        Self {
            events_tx,
            ephemeral_tx,
            frame_tx,
            af_inbox_tx,
            db_notify_tx,
            personal_capability_tx,
            last_broadcast_seq: AtomicI64::new(0),
            db_event_seed_token: std::sync::Mutex::new(None),
            last_event_window: std::sync::Mutex::new(None),
            snapshot_revision: AtomicU64::new(1),
            snapshot_etag_cache: Arc::new(SnapshotEtagCache::default()),
            computer_use: Arc::new(ComputerUseManager::new()),
            pty_sessions: Arc::new(PtySessionRegistry::new()),
            publish_lock: Mutex::new(()),
            ws_reconcile_interval: std::sync::Mutex::new(None),
            #[cfg(any(test, feature = "test-support"))]
            delegation_poll_interval: std::sync::Mutex::new(None),
            #[cfg(any(test, feature = "test-support"))]
            af_abort_timeout_override: std::sync::Mutex::new(None),
            #[cfg(any(test, feature = "test-support"))]
            af_abort_retry_backoff_override_ms: std::sync::Mutex::new(None),
            in_flight_af_abort_retries: std::sync::Mutex::new(HashSet::new()),
            host_mode: std::sync::Mutex::new(None),
            setup_status_cache: std::sync::Mutex::new(None),
        }
    }
}

impl Batch4State {
    #[cfg(any(test, feature = "test-support"))]
    pub fn set_ws_reconcile_interval(&self, interval: Option<Duration>) {
        if let Ok(mut guard) = self.ws_reconcile_interval.lock() {
            *guard = interval;
        }
    }

    pub fn ws_reconcile_interval(&self) -> Option<Duration> {
        self.ws_reconcile_interval
            .lock()
            .ok()
            .and_then(|guard| *guard)
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn set_delegation_poll_interval(&self, interval: Option<Duration>) {
        if let Ok(mut guard) = self.delegation_poll_interval.lock() {
            *guard = interval;
        }
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn delegation_poll_interval(&self) -> Option<Duration> {
        self.delegation_poll_interval
            .lock()
            .ok()
            .and_then(|guard| *guard)
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn set_af_abort_timings(&self, timeout: Option<Duration>, base_backoff_ms: Option<i64>) {
        if let Ok(mut guard) = self.af_abort_timeout_override.lock() {
            *guard = timeout;
        }
        if let Ok(mut guard) = self.af_abort_retry_backoff_override_ms.lock() {
            *guard = base_backoff_ms;
        }
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn af_abort_timeout_override(&self) -> Option<Duration> {
        self.af_abort_timeout_override
            .lock()
            .ok()
            .and_then(|guard| *guard)
    }

    #[cfg(not(any(test, feature = "test-support")))]
    pub fn af_abort_timeout_override(&self) -> Option<Duration> {
        None
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn af_abort_retry_backoff_override_ms(&self) -> Option<i64> {
        self.af_abort_retry_backoff_override_ms
            .lock()
            .ok()
            .and_then(|guard| *guard)
    }

    #[cfg(not(any(test, feature = "test-support")))]
    pub fn af_abort_retry_backoff_override_ms(&self) -> Option<i64> {
        None
    }

    pub fn try_begin_af_abort_retry(&self, delegation_id: &str) -> bool {
        self.in_flight_af_abort_retries
            .lock()
            .map(|mut set| set.insert(delegation_id.to_string()))
            .unwrap_or(false)
    }

    pub fn finish_af_abort_retry(&self, delegation_id: &str) {
        if let Ok(mut set) = self.in_flight_af_abort_retries.lock() {
            set.remove(delegation_id);
        }
    }

    pub fn set_setup_status_cache(&self, cache: Option<Arc<dyn ProviderLoginStatusCache>>) {
        if let Ok(mut guard) = self.setup_status_cache.lock() {
            *guard = cache;
        }
    }

    pub fn invalidate_provider_login_status(&self, provider_id: &str) {
        self.bump_snapshot_revision();
        let cache = self
            .setup_status_cache
            .lock()
            .ok()
            .and_then(|guard| guard.clone());
        if let Some(cache) = cache {
            cache.invalidate_provider(provider_id);
        }
    }

    pub fn set_host_mode(&self, handle: Option<crate::routes_wave0::HostModeHandle>) {
        self.bump_snapshot_revision();
        if let Ok(mut guard) = self.host_mode.lock() {
            *guard = handle;
        }
    }

    pub fn bump_snapshot_revision(&self) -> u64 {
        self.snapshot_revision.fetch_add(1, Ordering::Release) + 1
    }

    pub fn snapshot_revision(&self) -> u64 {
        self.snapshot_revision.load(Ordering::Acquire)
    }

    fn record_initial_db_event_cursor(&self, token: (u64, i64), head: i64) {
        if head > 0 {
            let _ = self.last_broadcast_seq.compare_exchange(
                0,
                head,
                Ordering::AcqRel,
                Ordering::Acquire,
            );
        }
        *self
            .db_event_seed_token
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(token);
    }

    fn take_initial_db_event_token(&self) -> Option<(u64, i64)> {
        self.db_event_seed_token
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take()
    }

    pub fn last_event_window(&self) -> Option<(i64, Option<i64>)> {
        self.last_event_window.lock().ok().and_then(|guard| *guard)
    }

    pub fn invalidate_event_window(&self) {
        self.set_last_event_window(None);
    }

    fn set_last_event_window(&self, window: Option<(i64, Option<i64>)>) {
        if let Ok(mut guard) = self.last_event_window.lock() {
            *guard = window;
        }
    }

    pub fn current_host_mode(&self) -> af_protocol::host_mode::HostMode {
        self.host_mode
            .lock()
            .ok()
            .and_then(|guard| {
                guard
                    .as_ref()
                    .map(crate::routes_wave0::HostModeHandle::current_mode)
            })
            .unwrap_or(af_protocol::host_mode::HostMode::Normal)
    }
    pub fn publish_event(
        &self,
        seq: i64,
        event_type: &str,
        bot_id: Option<String>,
        session_id: Option<String>,
        payload: Value,
    ) {
        let _ = self.events_tx.send(RealtimeEvent {
            seq,
            event_type: event_type.to_string(),
            bot_id,
            session_id,
            payload,
        });
    }

    /// Broadcasts a transient WebSocket progress event without persisting a row in SQLite `events`.
    pub fn publish_ephemeral_event(
        &self,
        event_type: &str,
        bot_id: Option<String>,
        session_id: Option<String>,
        payload: Value,
    ) {
        let _ = self.ephemeral_tx.send(EphemeralEvent {
            event_type: event_type.to_string(),
            bot_id,
            session_id,
            payload,
            ts: chrono::Utc::now().to_rfc3339(),
        });
    }

    pub fn publish_frame(&self, frame: Value) {
        let _ = self.frame_tx.send(Arc::from(frame.to_string()));
    }

    pub fn subscribe_frames(&self) -> broadcast::Receiver<Arc<str>> {
        self.frame_tx.subscribe()
    }

    pub fn publish_computed_af_inbox(&self, items: Vec<af_desk_db::InboxItemRecord>) {
        self.bump_snapshot_revision();
        let _ = self.af_inbox_tx.send(items);
    }

    pub fn subscribe_computed_af_inbox(
        &self,
    ) -> broadcast::Receiver<Vec<af_desk_db::InboxItemRecord>> {
        self.af_inbox_tx.subscribe()
    }

    pub fn publish_personal_capability_changed(&self) {
        self.bump_snapshot_revision();
        let _ = self.personal_capability_tx.send(());
    }

    pub fn subscribe_personal_capability_changed(&self) -> broadcast::Receiver<()> {
        self.personal_capability_tx.subscribe()
    }

    pub fn notify_db_changed(&self) {
        self.invalidate_event_window();
        self.bump_snapshot_revision();
        let _ = self.db_notify_tx.send(());
    }

    fn notify_db_changed_preserving_window(&self) {
        self.bump_snapshot_revision();
        let _ = self.db_notify_tx.send(());
    }

    pub fn subscribe(&self) -> broadcast::Receiver<RealtimeEvent> {
        self.events_tx.subscribe()
    }

    /// Subscribes to transient in-memory WebSocket events broadcast via `publish_ephemeral_event`.
    pub fn subscribe_ephemeral(&self) -> broadcast::Receiver<EphemeralEvent> {
        self.ephemeral_tx.subscribe()
    }

    pub fn ephemeral_receiver_count(&self) -> usize {
        self.ephemeral_tx.receiver_count()
    }
}

/// Drains all committed `events` rows past `last_broadcast_seq` up to the current DB head
/// under a single-publisher lock, broadcasting every page in strict `seq` order.
pub async fn sync_db_events_and_notify(db: &Arc<DeskDb>, realtime: &Arc<Batch4State>) {
    let _guard = realtime.publish_lock.lock().await;
    let Ok((target, min_seq)) = run_db(db, |d| Ok((d.head_seq()?, d.min_event_seq()?))).await
    else {
        realtime.set_last_event_window(None);
        realtime.notify_db_changed();
        return;
    };

    let mut scan = realtime.last_broadcast_seq.load(Ordering::Acquire);
    if target < scan {
        realtime.last_broadcast_seq.store(target, Ordering::Release);
        scan = target;
    }
    while scan < target {
        let page_from = scan;
        let Ok(events) = run_db(db, move |d| {
            d.list_events_in_range(page_from, target, EVENT_DRAIN_PAGE_SIZE)
        })
        .await
        else {
            break;
        };
        if events.is_empty() {
            realtime.last_broadcast_seq.store(target, Ordering::Release);
            break;
        }
        let page_len = events.len();
        for ev in &events {
            let mut payload = ev.payload.clone();
            if af_desk_db::models::normalize_session_event_payload(&ev.event_type, &mut payload) {
                let bot_id = payload
                    .get("botId")
                    .and_then(Value::as_str)
                    .map(ToString::to_string);
                realtime.publish_event(
                    ev.seq,
                    &ev.event_type,
                    bot_id,
                    ev.session_id.clone(),
                    payload,
                );
            }
            scan = ev.seq;
            realtime.last_broadcast_seq.store(scan, Ordering::Release);
        }
        if page_len < EVENT_DRAIN_PAGE_SIZE {
            realtime
                .last_broadcast_seq
                .store(scan.max(target), Ordering::Release);
            break;
        }
        tokio::task::yield_now().await;
    }

    let published_seq = realtime.last_broadcast_seq.load(Ordering::Acquire);
    realtime.set_last_event_window(Some((target.max(published_seq), min_seq)));
    if published_seq > 0 {
        let _ = run_db(db, move |d| {
            d.record_projection_mark("realtime_hub", published_seq)
        })
        .await;
    }

    realtime.notify_db_changed_preserving_window();
}

const DB_EVENT_WATCH_INTERVAL: Duration = Duration::from_millis(500);

pub fn try_read_db_change_token(db: &DeskDb) -> Result<Option<(u64, i64)>, af_desk_db::DbError> {
    db.try_with_conn_maintenance(|conn| {
        let total = conn.total_changes();
        let data_version: i64 = conn.pragma_query_value(None, "data_version", |row| row.get(0))?;
        Ok((total, data_version))
    })
}

fn read_db_change_token(db: &DeskDb) -> Option<(u64, i64)> {
    try_read_db_change_token(db).ok().flatten()
}

fn read_change_token_and_head_on_conn(
    conn: &af_desk_db::rusqlite::Connection,
) -> Result<((u64, i64), i64), af_desk_db::DbError> {
    let total = conn.total_changes();
    let data_version: i64 = conn.pragma_query_value(None, "data_version", |row| row.get(0))?;
    let head: i64 = conn.query_row("SELECT COALESCE(MAX(seq), 0) FROM events", [], |r| r.get(0))?;
    Ok(((total, data_version), head))
}

fn read_db_change_token_and_head(db: &DeskDb) -> Option<((u64, i64), i64)> {
    db.try_with_conn_maintenance(read_change_token_and_head_on_conn)
        .ok()
        .flatten()
}

pub async fn seed_db_event_cursor(
    db: &Arc<DeskDb>,
    realtime: &Batch4State,
) -> Result<(u64, i64), af_desk_db::DbError> {
    let _guard = realtime.publish_lock.lock().await;
    let (token, head) = run_db(db, |d| d.with_conn(read_change_token_and_head_on_conn))
        .await
        .inspect_err(|err| eprintln!("Failed to seed DB event cursor: {err}"))?;
    realtime.record_initial_db_event_cursor(token, head);
    Ok(token)
}

const DB_WATCHER_MAX_SYNC_RETRIES: usize = 2;

pub async fn start_db_event_watcher(
    db: Arc<DeskDb>,
    realtime: Arc<Batch4State>,
    shutdown_rx: tokio::sync::watch::Receiver<bool>,
) -> Result<(), af_desk_db::DbError> {
    let token = match realtime.take_initial_db_event_token() {
        Some(token) => token,
        None => seed_db_event_cursor(&db, &realtime).await?,
    };
    tokio::spawn(run_db_event_watcher_loop(
        db,
        realtime,
        shutdown_rx,
        Some(token),
    ));
    Ok(())
}

async fn run_db_event_watcher_loop(
    db: Arc<DeskDb>,
    realtime: Arc<Batch4State>,
    mut shutdown_rx: tokio::sync::watch::Receiver<bool>,
    mut last_token: Option<(u64, i64)>,
) {
    let mut ticker = tokio::time::interval(DB_EVENT_WATCH_INTERVAL);
    ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    ticker.tick().await;
    loop {
        tokio::select! {
            changed = shutdown_rx.changed() => {
                if changed.is_err() || *shutdown_rx.borrow() {
                    break;
                }
            }
            _ = ticker.tick() => {
                let current = run_db(&db, |d| Ok(read_db_change_token(d)))
                    .await
                    .ok()
                    .flatten();
                if let Some(token) = current
                    && last_token != Some(token)
                {
                    let mut settled_token = None;
                    for _ in 0..DB_WATCHER_MAX_SYNC_RETRIES {
                        sync_db_events_and_notify(&db, &realtime).await;
                        let post = run_db(&db, |d| Ok(read_db_change_token_and_head(d)))
                            .await
                            .ok()
                            .flatten();
                        if let Some((post_token, head)) = post {
                            let published =
                                realtime.last_broadcast_seq.load(Ordering::Acquire);
                            if head == published {
                                settled_token = Some(post_token);
                                break;
                            }
                        } else {
                            break;
                        }
                    }
                    last_token = settled_token;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn read_db_change_token_preserves_idle_millis() {
        let db =
            DeskDb::open_in_memory(Some(&af_desk_db::test_support::migrations_dir())).expect("db");
        std::thread::sleep(Duration::from_millis(25));
        let before = db.idle_millis();
        assert!(before >= 20, "before={before}");
        assert!(read_db_change_token(&db).is_some());
        let after = db.idle_millis();
        assert!(after >= before, "before={before} after={after}");
    }

    #[tokio::test]
    async fn watcher_seeds_head_seq_and_exits_when_shutdown_sender_drops() {
        let db = Arc::new(
            DeskDb::open_in_memory(Some(&af_desk_db::test_support::migrations_dir())).expect("db"),
        );
        let seq = db
            .append_event(
                None,
                "providers.updated",
                &serde_json::json!({ "ok": true }),
            )
            .expect("append");
        assert!(seq > 0);
        let realtime = Arc::new(Batch4State::default());
        assert_eq!(realtime.last_broadcast_seq.load(Ordering::Acquire), 0);
        let (stop_tx, stop_rx) = tokio::sync::watch::channel(false);
        start_db_event_watcher(Arc::clone(&db), Arc::clone(&realtime), stop_rx)
            .await
            .expect("watcher should seed last_broadcast_seq to head_seq");
        assert_eq!(realtime.last_broadcast_seq.load(Ordering::Acquire), seq);
        drop(stop_tx);
        tokio::time::sleep(Duration::from_millis(20)).await;
    }

    #[tokio::test]
    async fn sync_resets_to_target_without_replaying_when_target_is_below_scan() {
        let db = Arc::new(
            DeskDb::open_in_memory(Some(&af_desk_db::test_support::migrations_dir())).expect("db"),
        );
        let seq = db
            .append_event(
                None,
                "providers.updated",
                &serde_json::json!({ "ok": true }),
            )
            .expect("append");
        let realtime = Arc::new(Batch4State::default());
        let mut rx = realtime.subscribe();
        realtime
            .last_broadcast_seq
            .store(seq + 50, Ordering::Release);
        sync_db_events_and_notify(&db, &realtime).await;
        assert_eq!(realtime.last_broadcast_seq.load(Ordering::Acquire), seq);
        assert!(rx.try_recv().is_err());
    }

    #[tokio::test]
    async fn start_watcher_delivers_only_new_event_across_boot_sync_and_watch_loop() {
        let db_path = std::env::temp_dir().join(format!(
            "af-event-hub-start-seed-{}-{}.db",
            std::process::id(),
            chrono::Utc::now().timestamp_nanos_opt().unwrap_or_default()
        ));
        let db = Arc::new(
            DeskDb::open(&db_path, Some(&af_desk_db::test_support::migrations_dir())).expect("db"),
        );
        let before = db
            .append_event(
                None,
                "bot.approval.created",
                &serde_json::json!({ "approvalId": "old-approval" }),
            )
            .expect("append before");
        let realtime = Arc::new(Batch4State::default());

        seed_db_event_cursor(&db, &realtime)
            .await
            .expect("seed cursor");
        assert_eq!(realtime.last_broadcast_seq.load(Ordering::Acquire), before);

        let mut rx = realtime.subscribe();
        sync_db_events_and_notify(&db, &realtime).await;
        assert!(rx.try_recv().is_err(), "old approval must not replay");

        let after = DeskDb::open(&db_path, Some(&af_desk_db::test_support::migrations_dir()))
            .expect("open second conn")
            .append_event(
                None,
                "inbox.created",
                &serde_json::json!({ "item": { "id": "after" } }),
            )
            .expect("append after");

        let (stop_tx, stop_rx) = tokio::sync::watch::channel(false);
        start_db_event_watcher(Arc::clone(&db), Arc::clone(&realtime), stop_rx)
            .await
            .expect("start watcher");
        assert_eq!(realtime.last_broadcast_seq.load(Ordering::Acquire), before);

        let ev = tokio::time::timeout(Duration::from_secs(2), rx.recv())
            .await
            .expect("watcher loop timed out")
            .expect("after event must be broadcast");
        assert_eq!(ev.seq, after);
        assert_eq!(ev.payload["item"]["id"], "after");
        assert!(rx.try_recv().is_err(), "no extra events expected");

        let _ = stop_tx.send(true);
        drop(db);
        let _ = std::fs::remove_file(&db_path);
        let _ = std::fs::remove_file(db_path.with_extension("db-wal"));
        let _ = std::fs::remove_file(db_path.with_extension("db-shm"));
    }

    #[tokio::test]
    async fn seed_db_event_cursor_propagates_error_without_spawning_watcher() {
        let db = Arc::new(DeskDb::open_in_memory(None).expect("open db"));
        db.with_conn(|conn| {
            conn.execute_batch("DROP TABLE events;")?;
            Ok(())
        })
        .expect("drop events table in isolated memory db");
        let realtime = Arc::new(Batch4State::default());
        let (_stop_tx, stop_rx) = tokio::sync::watch::channel(false);

        let err = start_db_event_watcher(db, Arc::clone(&realtime), stop_rx)
            .await
            .expect_err("missing events table must fail cursor seed");
        assert!(!err.to_string().is_empty());
        assert!(realtime.take_initial_db_event_token().is_none());
        assert_eq!(realtime.last_broadcast_seq.load(Ordering::Acquire), 0);
    }
}
