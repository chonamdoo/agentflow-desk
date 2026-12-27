use std::sync::Arc;
use std::sync::atomic::{AtomicI64, Ordering};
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

pub struct Batch4State {
    pub events_tx: broadcast::Sender<RealtimeEvent>,
    pub ephemeral_tx: broadcast::Sender<EphemeralEvent>,
    pub frame_tx: broadcast::Sender<Arc<str>>,
    pub db_notify_tx: broadcast::Sender<()>,
    pub personal_capability_tx: broadcast::Sender<()>,
    pub last_broadcast_seq: AtomicI64,
    pub computer_use: Arc<ComputerUseManager>,
    pub pty_sessions: Arc<PtySessionRegistry>,
    publish_lock: Mutex<()>,
    ws_reconcile_interval: std::sync::Mutex<Option<Duration>>,
    #[cfg(any(test, feature = "test-support"))]
    delegation_poll_interval: std::sync::Mutex<Option<Duration>>,
    host_mode: std::sync::Mutex<Option<crate::routes_wave0::HostModeHandle>>,
    setup_status_cache: std::sync::Mutex<Option<Arc<dyn ProviderLoginStatusCache>>>,
    session_event_enricher: std::sync::Mutex<Option<Arc<dyn SessionEventEnricher>>>,
    data_dir: std::sync::Mutex<Option<std::path::PathBuf>>,
}

pub trait ProviderLoginStatusCache: Send + Sync {
    fn invalidate_provider(&self, provider_id: &str);
}

pub trait SessionEventEnricher: Send + Sync {
    fn enrich_session_events(
        &self,
        db: &DeskDb,
        data_dir: &std::path::Path,
        events: &mut [af_desk_db::models::EventRecord],
        is_replay: bool,
    );
}

impl Default for Batch4State {
    fn default() -> Self {
        let (events_tx, _) = broadcast::channel(256);
        let (ephemeral_tx, _) = broadcast::channel(256);
        let (frame_tx, _) = broadcast::channel(64);
        let (db_notify_tx, _) = broadcast::channel(256);
        let (personal_capability_tx, _) = broadcast::channel(64);
        Self {
            events_tx,
            ephemeral_tx,
            frame_tx,
            db_notify_tx,
            personal_capability_tx,
            last_broadcast_seq: AtomicI64::new(0),
            computer_use: Arc::new(ComputerUseManager::new()),
            pty_sessions: Arc::new(PtySessionRegistry::new()),
            publish_lock: Mutex::new(()),
            ws_reconcile_interval: std::sync::Mutex::new(None),
            #[cfg(any(test, feature = "test-support"))]
            delegation_poll_interval: std::sync::Mutex::new(None),
            host_mode: std::sync::Mutex::new(None),
            setup_status_cache: std::sync::Mutex::new(None),
            session_event_enricher: std::sync::Mutex::new(None),
            data_dir: std::sync::Mutex::new(None),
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
        if let Ok(mut guard) = self.host_mode.lock() {
            *guard = handle;
        }
    }

    pub fn set_data_dir(&self, data_dir: Option<std::path::PathBuf>) {
        if let Ok(mut guard) = self.data_dir.lock() {
            *guard = data_dir;
        }
    }

    pub fn data_dir(&self) -> Option<std::path::PathBuf> {
        self.data_dir.lock().ok().and_then(|guard| guard.clone())
    }

    pub fn set_session_event_enricher(&self, enricher: Option<Arc<dyn SessionEventEnricher>>) {
        if let Ok(mut guard) = self.session_event_enricher.lock() {
            *guard = enricher;
        }
    }

    pub fn session_event_enricher(&self) -> Option<Arc<dyn SessionEventEnricher>> {
        self.session_event_enricher
            .lock()
            .ok()
            .and_then(|guard| guard.clone())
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

    pub fn publish_personal_capability_changed(&self) {
        let _ = self.personal_capability_tx.send(());
    }

    pub fn subscribe_personal_capability_changed(&self) -> broadcast::Receiver<()> {
        self.personal_capability_tx.subscribe()
    }

    pub fn notify_db_changed(&self) {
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
    let Ok(target) = run_db(db, |d| d.head_seq()).await else {
        realtime.notify_db_changed();
        return;
    };

    let mut scan = realtime.last_broadcast_seq.load(Ordering::Acquire);
    while scan < target {
        let page_from = scan;
        let data_dir = realtime.data_dir();
        let enricher = realtime.session_event_enricher();
        let Ok(events) = run_db(db, move |d| {
            let mut events = d.list_events_in_range(page_from, target, EVENT_DRAIN_PAGE_SIZE)?;
            if let (Some(dir), Some(enricher)) = (data_dir.as_deref(), enricher.as_deref()) {
                enricher.enrich_session_events(d, dir, &mut events, false);
            }
            Ok(events)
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
    if published_seq > 0 {
        let _ = run_db(db, move |d| {
            d.record_projection_mark("realtime_hub", published_seq)
        })
        .await;
    }

    realtime.notify_db_changed();
}
