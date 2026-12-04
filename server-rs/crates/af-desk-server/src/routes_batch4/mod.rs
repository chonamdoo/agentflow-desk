pub use crate::features::realtime::mcp_endpoint;
pub use crate::features::realtime::runner_hub;
pub use crate::features::realtime::sse_streams;
pub use crate::features::realtime::ws_hub;

use std::future::Future;
use std::path::Path;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicI64, Ordering};
use std::time::Duration;

use af_desk_db::{DeskDb, EventRecord};
use bytes::Bytes;
use http::header::{CONNECTION, SEC_WEBSOCKET_ACCEPT, SEC_WEBSOCKET_KEY, SET_COOKIE, UPGRADE};
use http::{HeaderValue, Method, Response, StatusCode};
use http_body_util::Full;
use hyper::upgrade::OnUpgrade;
use serde_json::{Value, json};
use tokio::sync::{Mutex, broadcast};
use tokio_tungstenite::tungstenite::handshake::derive_accept_key;

use crate::computer_use::ComputerUseManager;
use crate::config::HostMode;
use crate::http1::{BoxBody, empty_status_response};
use crate::routes_batch1::run_db;
use crate::routes_wave0::{HostRuntimeState, json_error_opts, json_response_opts};

pub const EVENT_DRAIN_PAGE_SIZE: usize = 500;

pub type NativeWsFuture = Pin<Box<dyn Future<Output = ()> + Send>>;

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
    pub db_notify_tx: broadcast::Sender<()>,
    pub browser_relay_tx: broadcast::Sender<String>,
    pub last_broadcast_seq: AtomicI64,
    pub computer_use: Arc<ComputerUseManager>,
    publish_lock: Mutex<()>,
    ws_reconcile_interval: std::sync::Mutex<Option<Duration>>,
}

impl Default for Batch4State {
    fn default() -> Self {
        let (events_tx, _) = broadcast::channel(256);
        let (ephemeral_tx, _) = broadcast::channel(256);
        let (db_notify_tx, _) = broadcast::channel(256);
        let (browser_relay_tx, _) = broadcast::channel(128);
        Self {
            events_tx,
            ephemeral_tx,
            db_notify_tx,
            browser_relay_tx,
            last_broadcast_seq: AtomicI64::new(0),
            computer_use: Arc::new(ComputerUseManager::new()),
            publish_lock: Mutex::new(()),
            ws_reconcile_interval: std::sync::Mutex::new(None),
        }
    }
}

impl Batch4State {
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

    pub fn publish_records(&self, records: &[EventRecord]) {
        for ev in records {
            self.last_broadcast_seq.fetch_max(ev.seq, Ordering::AcqRel);
            let bot_id = ev
                .payload
                .get("botId")
                .and_then(Value::as_str)
                .map(ToString::to_string);
            self.publish_event(
                ev.seq,
                &ev.event_type,
                bot_id,
                ev.session_id.clone(),
                ev.payload.clone(),
            );
        }
        let _ = self.db_notify_tx.send(());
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
}

/// Request context for the live `/readyz` readiness probe.
pub struct ReadyzContext<'a> {
    pub db: Option<&'a Arc<DeskDb>>,
    pub realtime: &'a Arc<Batch4State>,
    pub host_state: &'a HostRuntimeState,
    pub version: &'a str,
    pub instance_id: &'a str,
    pub csp_host: Option<&'a str>,
    pub skip_csp: bool,
}

/// Evaluates live SQLite readability and event-store readiness for `GET /readyz`.
pub async fn handle_readyz(ctx: &ReadyzContext<'_>) -> Response<Full<Bytes>> {
    let host_mode = ctx.host_state.current_mode();
    if host_mode == HostMode::BootHold {
        return json_response_opts(
            StatusCode::SERVICE_UNAVAILABLE,
            &json!({
                "ok": false,
                "ready": false,
                "reason": "boot_hold",
                "version": ctx.version,
                "instanceId": ctx.instance_id,
                "hostMode": host_mode.as_str(),
                "checks": {
                    "sqlite": false,
                    "eventStore": false
                }
            }),
            ctx.csp_host,
            ctx.skip_csp,
        );
    }

    let Some(db) = ctx.db else {
        return json_response_opts(
            StatusCode::SERVICE_UNAVAILABLE,
            &json!({
                "ok": false,
                "ready": false,
                "reason": "database_unavailable",
                "version": ctx.version,
                "instanceId": ctx.instance_id,
                "hostMode": host_mode.as_str(),
                "checks": {
                    "sqlite": false,
                    "eventStore": false
                }
            }),
            ctx.csp_host,
            ctx.skip_csp,
        );
    };

    match run_db(db, |d| d.check_realtime_readiness()).await {
        Ok(probe) => json_response_opts(
            StatusCode::OK,
            &json!({
                "ok": true,
                "ready": true,
                "version": ctx.version,
                "instanceId": ctx.instance_id,
                "hostMode": host_mode.as_str(),
                "estop": probe.estop,
                "checks": {
                    "sqlite": true,
                    "eventStore": true
                },
                "eventHeadSeq": probe.event_head_seq,
                "eventMinSeq": probe.event_min_seq,
                "lastBroadcastSeq": ctx.realtime.last_broadcast_seq.load(Ordering::Acquire)
            }),
            ctx.csp_host,
            ctx.skip_csp,
        ),
        Err(err) => json_response_opts(
            StatusCode::SERVICE_UNAVAILABLE,
            &json!({
                "ok": false,
                "ready": false,
                "reason": "database_not_ready",
                "error": err.to_string(),
                "version": ctx.version,
                "instanceId": ctx.instance_id,
                "hostMode": host_mode.as_str(),
                "checks": {
                    "sqlite": false,
                    "eventStore": false
                }
            }),
            ctx.csp_host,
            ctx.skip_csp,
        ),
    }
}

pub struct Batch4HttpContext<'a> {
    pub db: &'a Arc<DeskDb>,
    pub realtime: &'a Arc<Batch4State>,
    pub computer_use: &'a Arc<ComputerUseManager>,
    pub install_token: &'a str,
    pub version: &'a str,
    pub csp_host: Option<&'a str>,
    pub skip_csp: bool,
    pub raw_query: Option<&'a str>,
    pub headers: &'a http::HeaderMap,
    pub body: &'a [u8],
}

pub enum Batch4HttpOutcome {
    Buffered(Response<Full<Bytes>>),
    Streaming(Response<BoxBody>),
}

pub async fn try_handle_batch4_http(
    method: &Method,
    decoded_path: &str,
    ctx: &Batch4HttpContext<'_>,
) -> Option<Batch4HttpOutcome> {
    if let Some(resp) =
        crate::computer_use::routes::try_handle_computer_http(method, decoded_path, ctx).await
    {
        return Some(Batch4HttpOutcome::Buffered(resp));
    }
    if decoded_path == "/mcp" {
        return Some(Batch4HttpOutcome::Buffered(
            mcp_endpoint::handle(method, ctx).await,
        ));
    }
    if decoded_path == "/runner/status" && *method == Method::GET {
        return Some(Batch4HttpOutcome::Buffered(
            runner_hub::handle_status(ctx).await,
        ));
    }
    if *method == Method::GET {
        if let Some(rest) = decoded_path.strip_prefix("/api/ag-ui/bots/")
            && let Some(bot_id) = rest.strip_suffix("/stream")
            && !bot_id.is_empty()
        {
            return Some(sse_streams::handle_ag_ui_stream(bot_id, ctx).await);
        }
        if let Some(rest) = decoded_path.strip_prefix("/api/bots/")
            && let Some(bot_id) = rest.strip_suffix("/computer/stream")
            && !bot_id.is_empty()
        {
            return Some(sse_streams::handle_computer_stream(bot_id, ctx).await);
        }
    }
    None
}

pub struct Batch4WsParams<'a> {
    pub parts: &'a http::request::Parts,
    pub decoded_path: &'a str,
    pub set_cookie: Option<&'a str>,
    pub csp_host: Option<&'a str>,
    pub skip_csp: bool,
    pub db: &'a Arc<DeskDb>,
    pub realtime: &'a Arc<Batch4State>,
    pub data_dir: Option<&'a Path>,
    pub server_version: &'a str,
    pub on_upgrade: Option<OnUpgrade>,
}

pub fn try_handle_batch4_ws(
    params: Batch4WsParams<'_>,
) -> Option<(Response<BoxBody>, Option<NativeWsFuture>)> {
    if !matches!(
        params.decoded_path,
        "/ws" | "/ws/pty" | "/ws/browser" | "/ws/browser-host" | "/runner"
    ) {
        return None;
    }

    let ws_key = params
        .parts
        .headers
        .get(SEC_WEBSOCKET_KEY)
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|s| !s.is_empty());

    let Some(key) = ws_key else {
        let resp = json_error_opts(
            StatusCode::BAD_REQUEST,
            "invalid_websocket_upgrade",
            "Missing Sec-WebSocket-Key header",
            params.csp_host,
            params.skip_csp,
        );
        return Some((crate::http1::boxed_response(resp), None));
    };

    let Some(on_upgrade) = params.on_upgrade else {
        let resp = json_error_opts(
            StatusCode::BAD_REQUEST,
            "invalid_websocket_upgrade",
            "WebSocket upgrade handle unavailable",
            params.csp_host,
            params.skip_csp,
        );
        return Some((crate::http1::boxed_response(resp), None));
    };

    let accept = derive_accept_key(key.as_bytes());
    let mut builder = Response::builder()
        .status(StatusCode::SWITCHING_PROTOCOLS)
        .header(UPGRADE, "websocket")
        .header(CONNECTION, "Upgrade")
        .header(SEC_WEBSOCKET_ACCEPT, accept);
    if let Some(cookie) = params.set_cookie
        && let Ok(val) = HeaderValue::from_str(cookie)
    {
        builder = builder.header(SET_COOKIE, val);
    }
    let resp = builder
        .body(empty_status_response(StatusCode::SWITCHING_PROTOCOLS).into_body())
        .unwrap_or_else(|_| empty_status_response(StatusCode::INTERNAL_SERVER_ERROR));

    let path = params.decoded_path.to_string();
    let db = Arc::clone(params.db);
    let realtime = Arc::clone(params.realtime);
    let raw_query = params.parts.uri.query().map(ToString::to_string);
    let data_dir = params.data_dir.map(Path::to_path_buf);
    let server_version = params.server_version.to_string();
    let fut: NativeWsFuture = Box::pin(async move {
        let Ok(upgraded) = on_upgrade.await else {
            return;
        };
        if path == "/runner" {
            runner_hub::serve_runner_ws(upgraded, db, realtime).await;
        } else {
            ws_hub::serve_socket(
                path,
                upgraded,
                db,
                realtime,
                server_version,
                raw_query,
                data_dir,
            )
            .await;
        }
    });
    Some((resp, Some(fut)))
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
            let bot_id = ev
                .payload
                .get("botId")
                .and_then(Value::as_str)
                .map(ToString::to_string);
            realtime.publish_event(
                ev.seq,
                &ev.event_type,
                bot_id,
                ev.session_id.clone(),
                ev.payload.clone(),
            );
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
