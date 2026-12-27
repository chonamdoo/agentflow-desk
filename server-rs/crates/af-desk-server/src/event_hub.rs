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
        let guard = self.entries.lock().ok()?;
        guard
            .iter()
            .find(|entry| {
                entry.rev_key == *rev_key && entry.expires_at_ms.is_none_or(|exp| now_ms < exp)
            })
            .cloned()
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
    last_event_window: std::sync::Mutex<Option<(i64, Option<i64>)>>,
    pub snapshot_revision: AtomicU64,
    pub snapshot_etag_cache: Arc<SnapshotEtagCache>,
    pub computer_use: Arc<ComputerUseManager>,
    pub pty_sessions: Arc<PtySessionRegistry>,
    publish_lock: Mutex<()>,
    ws_reconcile_interval: std::sync::Mutex<Option<Duration>>,
    #[cfg(any(test, feature = "test-support"))]
    delegation_poll_interval: std::sync::Mutex<Option<Duration>>,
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
            last_event_window: std::sync::Mutex::new(None),
            snapshot_revision: AtomicU64::new(1),
            snapshot_etag_cache: Arc::new(SnapshotEtagCache::default()),
            computer_use: Arc::new(ComputerUseManager::new()),
            pty_sessions: Arc::new(PtySessionRegistry::new()),
            publish_lock: Mutex::new(()),
            ws_reconcile_interval: std::sync::Mutex::new(None),
            #[cfg(any(test, feature = "test-support"))]
            delegation_poll_interval: std::sync::Mutex::new(None),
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
        scan = 0;
        realtime.last_broadcast_seq.store(0, Ordering::Release);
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

fn read_db_change_token(db: &DeskDb) -> Option<(u64, i64)> {
    db.with_conn(|conn| {
        let total = conn.total_changes();
        let data_version: i64 = conn.pragma_query_value(None, "data_version", |row| row.get(0))?;
        Ok((total, data_version))
    })
    .ok()
}

pub fn spawn_db_event_watcher(
    db: Arc<DeskDb>,
    realtime: Arc<Batch4State>,
    mut shutdown_rx: tokio::sync::watch::Receiver<bool>,
) {
    tokio::spawn(async move {
        let mut last_token = run_db(&db, |d| Ok(read_db_change_token(d)))
            .await
            .ok()
            .flatten();
        let mut ticker = tokio::time::interval(DB_EVENT_WATCH_INTERVAL);
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        ticker.tick().await;
        loop {
            tokio::select! {
                _ = shutdown_rx.changed() => {
                    if *shutdown_rx.borrow() {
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
                        sync_db_events_and_notify(&db, &realtime).await;
                        last_token = run_db(&db, |d| Ok(read_db_change_token(d)))
                            .await
                            .ok()
                            .flatten()
                            .or(Some(token));
                    }
                }
            }
        }
    });
}
