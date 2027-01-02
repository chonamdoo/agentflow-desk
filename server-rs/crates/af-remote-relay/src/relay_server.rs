use std::convert::Infallible;
use std::net::{IpAddr, SocketAddr};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use bytes::Bytes;
use futures_util::{SinkExt, StreamExt};
use http::{HeaderValue, Method, Request, Response, StatusCode, header};
use http_body_util::Full;
use hyper::body::Incoming;
use hyper::server::conn::http1;
use hyper::service::service_fn;
use hyper::upgrade::Upgraded;
use hyper_util::rt::{TokioIo, TokioTimer};
use tokio::net::TcpListener;
use tokio::sync::{OwnedSemaphorePermit, Semaphore, watch};
use tokio::task::{JoinHandle, JoinSet};
use tokio::time::Instant;
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::handshake::derive_accept_key;
use tokio_tungstenite::tungstenite::protocol::frame::coding::CloseCode;
use tokio_tungstenite::tungstenite::protocol::{CloseFrame, Role, WebSocketConfig};

use crate::admission::{AdmissionVerifier, random_hex, unix_now_secs};
use crate::config::{ConfigError, RelayConfig};
use crate::metrics::RelayMetrics;
use crate::quota::KeyedRateLimiter;
use crate::relay_protocol::{
    ClientAuthOk, ClientHello, EnvelopeKind, HostAuthOk, HostHello, RELAY_SUBPROTOCOL,
    RelayChallenge, RelayEnvelope, RelayErrorFrame,
};
use crate::relay_routing::{
    ActivateRouteError, AttachClientError, ForwardError, RegisterHostError, RelayHub,
};

const HEALTHZ_PATH: &str = "/healthz";
const READYZ_PATH: &str = "/readyz";
const HOST_WS_PATH: &str = "/v1/relay/host";
const CLIENT_WS_PATH: &str = "/v1/relay/client";
const CHALLENGE_BYTES: usize = 32;
const CHALLENGE_TTL_SECS: u64 = 15;

#[derive(Debug, thiserror::Error)]
pub enum RelayError {
    #[error(transparent)]
    Config(#[from] ConfigError),
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
}

struct TaskSetState {
    closed: bool,
    tasks: JoinSet<()>,
}

struct TaskTracker {
    tx: watch::Sender<usize>,
    state: Mutex<TaskSetState>,
}

impl TaskTracker {
    fn new() -> Self {
        let (tx, _) = watch::channel(0);
        Self {
            tx,
            state: Mutex::new(TaskSetState {
                closed: false,
                tasks: JoinSet::new(),
            }),
        }
    }

    fn spawn<F>(self: &Arc<Self>, fut: F) -> bool
    where
        F: std::future::Future<Output = ()> + Send + 'static,
    {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        while state.tasks.try_join_next().is_some() {}
        if state.closed {
            return false;
        }
        let guard = self.acquire();
        state.tasks.spawn(async move {
            let _guard = guard;
            fut.await;
        });
        true
    }

    fn acquire(self: &Arc<Self>) -> TaskGuard {
        self.tx.send_modify(|count| {
            *count = count.saturating_add(1);
        });
        TaskGuard {
            tracker: Arc::clone(self),
        }
    }

    async fn wait_for_zero(&self) {
        let mut rx = self.tx.subscribe();
        let _ = rx.wait_for(|count| *count == 0).await;
    }

    async fn abort_and_join_all(&self) {
        loop {
            let mut tasks = {
                let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
                state.closed = true;
                if state.tasks.is_empty() {
                    return;
                }
                std::mem::take(&mut state.tasks)
            };
            tasks.abort_all();
            while tasks.join_next().await.is_some() {}
        }
    }
}

struct TaskGuard {
    tracker: Arc<TaskTracker>,
}

impl Drop for TaskGuard {
    fn drop(&mut self) {
        self.tracker.tx.send_modify(|count| {
            *count = count.saturating_sub(1);
        });
    }
}

struct RelayApp {
    config: RelayConfig,
    metrics: Arc<RelayMetrics>,
    verifier: AdmissionVerifier,
    ip_limiter: KeyedRateLimiter<IpAddr>,
    hub: RelayHub,
    task_tracker: Arc<TaskTracker>,
}

pub struct RelayServer {
    local_addr: SocketAddr,
    metrics: Arc<RelayMetrics>,
    drain_timeout: Duration,
    stop_tx: watch::Sender<bool>,
    app: Arc<RelayApp>,
    accept_task: JoinHandle<()>,
}

async fn wait_for_true(rx: &mut watch::Receiver<bool>) {
    if *rx.borrow_and_update() {
        return;
    }
    loop {
        if rx.changed().await.is_err() || *rx.borrow_and_update() {
            return;
        }
    }
}

impl RelayServer {
    pub async fn start(config: RelayConfig) -> Result<Self, RelayError> {
        config.validate()?;
        let listener = TcpListener::bind(config.bind_addr).await?;
        let local_addr = listener.local_addr()?;
        let drain_timeout = config.drain_timeout;
        let metrics = Arc::new(RelayMetrics::new());
        let verifier = AdmissionVerifier::new(
            config.host_auth.clone(),
            config.client_ticket_secret.clone(),
            config.max_clock_skew_secs,
            config.replay_cache_capacity,
            config.replay_ttl_secs,
        );
        let ip_limiter = KeyedRateLimiter::new(
            config.ip_limiter_capacity,
            u64::from(config.ip_rate_burst),
            u64::from(config.ip_rate_per_sec),
        );
        let tcp_semaphore = Arc::new(Semaphore::new(config.max_tcp_connections));
        let task_tracker = Arc::new(TaskTracker::new());
        let hub = RelayHub::new(config.clone(), Arc::clone(&metrics));
        let app = Arc::new(RelayApp {
            config,
            metrics: Arc::clone(&metrics),
            verifier,
            ip_limiter,
            hub,
            task_tracker,
        });

        let (stop_tx, mut stop_rx) = watch::channel(false);
        let accept_app = Arc::clone(&app);
        let accept_task = tokio::spawn(async move {
            loop {
                tokio::select! {
                    _ = wait_for_true(&mut stop_rx) => {
                        break;
                    }
                    accepted = listener.accept() => {
                        let Ok((stream, peer_addr)) = accepted else {
                            continue;
                        };
                        let Ok(permit) = Arc::clone(&tcp_semaphore).try_acquire_owned() else {
                            drop(stream);
                            continue;
                        };
                        let _ = stream.set_nodelay(true);
                        let conn_app = Arc::clone(&accept_app);
                        let mut conn_stop_rx = stop_rx.clone();
                        let conn_tracker = Arc::clone(&conn_app.task_tracker);
                        let permit_slot = Arc::new(Mutex::new(Some(permit)));
                        conn_tracker.spawn(async move {
                            let io = TokioIo::new(stream);
                            let svc_app = Arc::clone(&conn_app);
                            let svc_stop_rx = conn_stop_rx.clone();
                            let svc_permit = Arc::clone(&permit_slot);
                            let svc = service_fn(move |req| {
                                handle_http_request(
                                    req,
                                    peer_addr.ip(),
                                    Arc::clone(&svc_app),
                                    svc_stop_rx.clone(),
                                    Arc::clone(&svc_permit),
                                )
                            });
                            let conn = http1::Builder::new()
                                .keep_alive(false)
                                .header_read_timeout(conn_app.config.header_read_timeout)
                                .timer(TokioTimer::new())
                                .serve_connection(io, svc)
                                .with_upgrades();
                            tokio::select! {
                                _ = conn => {}
                                _ = wait_for_true(&mut conn_stop_rx) => {}
                            }
                            drop(permit_slot);
                        });
                    }
                }
            }
        });

        Ok(Self {
            local_addr,
            metrics,
            drain_timeout,
            stop_tx,
            app,
            accept_task,
        })
    }

    pub fn local_addr(&self) -> SocketAddr {
        self.local_addr
    }

    pub fn metrics(&self) -> Arc<RelayMetrics> {
        Arc::clone(&self.metrics)
    }

    pub fn initiate_drain(&self) {
        self.app.hub.trigger_drain();
    }

    pub async fn shutdown(self) {
        self.initiate_drain();
        let _ =
            tokio::time::timeout(self.drain_timeout, self.app.task_tracker.wait_for_zero()).await;
        let _ = self.stop_tx.send(true);
        let _ = self.accept_task.await;
        let final_wait = self.app.config.ws_write_timeout.max(Duration::from_secs(1));
        let _ = tokio::time::timeout(final_wait, self.app.task_tracker.wait_for_zero()).await;
        self.app.task_tracker.abort_and_join_all().await;
    }
}

fn plain_response(status: StatusCode, body: &'static str) -> Response<Full<Bytes>> {
    Response::builder()
        .status(status)
        .header(header::CONTENT_TYPE, "text/plain; charset=utf-8")
        .header(header::CACHE_CONTROL, "no-store")
        .header(header::CONNECTION, "close")
        .header("x-content-type-options", "nosniff")
        .body(Full::new(Bytes::from_static(body.as_bytes())))
        .expect("static response")
}

fn json_response(status: StatusCode, body: Vec<u8>) -> Response<Full<Bytes>> {
    Response::builder()
        .status(status)
        .header(header::CONTENT_TYPE, "application/json; charset=utf-8")
        .header(header::CACHE_CONTROL, "no-store")
        .header(header::CONNECTION, "close")
        .header("x-content-type-options", "nosniff")
        .body(Full::new(Bytes::from(body)))
        .expect("json response")
}

fn is_websocket_upgrade(req: &Request<Incoming>) -> bool {
    let has_upgrade = req
        .headers()
        .get(header::UPGRADE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.eq_ignore_ascii_case("websocket"));
    let has_connection = req
        .headers()
        .get(header::CONNECTION)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| {
            v.split(',')
                .any(|part| part.trim().eq_ignore_ascii_case("upgrade"))
        });
    has_upgrade && has_connection
}

fn has_required_subprotocol(req: &Request<Incoming>) -> bool {
    req.headers()
        .get(header::SEC_WEBSOCKET_PROTOCOL)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|proto_header| {
            proto_header
                .split(',')
                .any(|p| p.trim() == RELAY_SUBPROTOCOL)
        })
}

fn build_ws_upgrade_response(req: &Request<Incoming>) -> Option<Response<Full<Bytes>>> {
    let key = req
        .headers()
        .get(header::SEC_WEBSOCKET_KEY)?
        .to_str()
        .ok()?;
    let version = req
        .headers()
        .get(header::SEC_WEBSOCKET_VERSION)?
        .to_str()
        .ok()?;
    if version != "13" || !has_required_subprotocol(req) {
        return None;
    }
    let accept = derive_accept_key(key.as_bytes());
    Response::builder()
        .status(StatusCode::SWITCHING_PROTOCOLS)
        .header(header::CONNECTION, "Upgrade")
        .header(header::UPGRADE, "websocket")
        .header(header::SEC_WEBSOCKET_ACCEPT, accept)
        .header(
            header::SEC_WEBSOCKET_PROTOCOL,
            HeaderValue::from_static(RELAY_SUBPROTOCOL),
        )
        .body(Full::new(Bytes::new()))
        .ok()
}

fn ws_config(max_message_bytes: usize) -> WebSocketConfig {
    WebSocketConfig::default()
        .max_message_size(Some(max_message_bytes))
        .max_frame_size(Some(max_message_bytes))
        .accept_unmasked_frames(false)
}

async fn handle_http_request(
    mut req: Request<Incoming>,
    peer_ip: IpAddr,
    app: Arc<RelayApp>,
    stop_rx: watch::Receiver<bool>,
    permit_slot: Arc<Mutex<Option<OwnedSemaphorePermit>>>,
) -> Result<Response<Full<Bytes>>, Infallible> {
    if req.uri().scheme().is_some() || req.uri().authority().is_some() {
        app.metrics.inc_rejected_auth();
        return Ok(plain_response(
            StatusCode::BAD_REQUEST,
            "absolute uri forbidden",
        ));
    }
    let path = req.uri().path().to_string();
    let method = req.method().clone();

    if path == HEALTHZ_PATH && method == Method::GET {
        let body = serde_json::to_vec(&app.metrics.snapshot()).unwrap_or_else(|_| b"{}".to_vec());
        return Ok(json_response(StatusCode::OK, body));
    }
    if path == READYZ_PATH && method == Method::GET {
        let snap = app.metrics.snapshot();
        let status = if snap.draining {
            StatusCode::SERVICE_UNAVAILABLE
        } else {
            StatusCode::OK
        };
        let body = serde_json::to_vec(&snap).unwrap_or_else(|_| b"{}".to_vec());
        return Ok(json_response(status, body));
    }

    if path != HOST_WS_PATH && path != CLIENT_WS_PATH {
        return Ok(plain_response(StatusCode::NOT_FOUND, "not found"));
    }
    if method != Method::GET {
        return Ok(plain_response(
            StatusCode::METHOD_NOT_ALLOWED,
            "method not allowed",
        ));
    }
    if req.uri().query().is_some() {
        app.metrics.inc_rejected_auth();
        return Ok(plain_response(
            StatusCode::BAD_REQUEST,
            "query parameters forbidden",
        ));
    }
    let drain_rx = app.hub.subscribe_drain();
    if *drain_rx.borrow() || *stop_rx.borrow() || app.metrics.is_draining() {
        return Ok(plain_response(
            StatusCode::SERVICE_UNAVAILABLE,
            "relay draining",
        ));
    }
    if !app.ip_limiter.allow(peer_ip, 1) {
        app.metrics.inc_rejected_rate_limit();
        return Ok(plain_response(
            StatusCode::TOO_MANY_REQUESTS,
            "rate limited",
        ));
    }
    if !is_websocket_upgrade(&req) {
        return Ok(plain_response(
            StatusCode::UPGRADE_REQUIRED,
            "websocket required",
        ));
    }
    if !has_required_subprotocol(&req) {
        app.metrics.inc_rejected_auth();
        return Ok(plain_response(
            StatusCode::BAD_REQUEST,
            "unsupported subprotocol",
        ));
    }
    if !app
        .metrics
        .try_acquire_pending_auth(app.config.max_pending_auth)
    {
        app.metrics.inc_rejected_rate_limit();
        return Ok(plain_response(
            StatusCode::SERVICE_UNAVAILABLE,
            "auth capacity reached",
        ));
    }

    let Some(response) = build_ws_upgrade_response(&req) else {
        app.metrics.release_pending_auth();
        return Ok(plain_response(
            StatusCode::BAD_REQUEST,
            "invalid websocket upgrade",
        ));
    };

    let on_upgrade = hyper::upgrade::on(&mut req);
    let is_host = path == HOST_WS_PATH;
    let ws_tracker = Arc::clone(&app.task_tracker);
    let auth_guard = PendingAuthGuard::new(Arc::clone(&app.metrics));
    let tcp_permit = permit_slot.lock().unwrap_or_else(|e| e.into_inner()).take();
    let spawned = ws_tracker.spawn(async move {
        let _permit = tcp_permit;
        let mut stop_rx = stop_rx;
        let mut drain_rx = drain_rx;
        let upgrade_res = tokio::select! {
            res = on_upgrade => Some(res),
            _ = wait_for_true(&mut stop_rx) => None,
            _ = wait_for_true(&mut drain_rx) => None,
        };
        let Some(Ok(upgraded)) = upgrade_res else {
            return;
        };
        if is_host {
            serve_host_connection(upgraded, app, auth_guard, drain_rx, stop_rx).await;
        } else {
            serve_client_connection(upgraded, app, auth_guard, drain_rx, stop_rx).await;
        }
    });
    if !spawned {
        return Ok(plain_response(
            StatusCode::SERVICE_UNAVAILABLE,
            "relay draining",
        ));
    }

    Ok(response)
}

async fn ws_send_timeout(
    ws: &mut WebSocketStream<TokioIo<Upgraded>>,
    msg: Message,
    timeout: Duration,
) -> bool {
    matches!(
        tokio::time::timeout(timeout, ws.send(msg)).await,
        Ok(Ok(()))
    )
}

async fn send_error_and_close(
    ws: &mut WebSocketStream<TokioIo<Upgraded>>,
    code: CloseCode,
    error: &'static str,
    write_timeout: Duration,
) {
    if let Ok(text) = serde_json::to_string(&RelayErrorFrame {
        error: error.to_string(),
    }) && !ws_send_timeout(ws, Message::Text(text.into()), write_timeout).await
    {
        return;
    }
    let _ = ws_send_timeout(
        ws,
        Message::Close(Some(CloseFrame {
            code,
            reason: error.into(),
        })),
        write_timeout,
    )
    .await;
}

async fn send_close(
    ws: &mut WebSocketStream<TokioIo<Upgraded>>,
    code: CloseCode,
    reason: &'static str,
    write_timeout: Duration,
) {
    let _ = ws_send_timeout(
        ws,
        Message::Close(Some(CloseFrame {
            code,
            reason: reason.into(),
        })),
        write_timeout,
    )
    .await;
}

async fn read_auth_text(
    ws: &mut WebSocketStream<TokioIo<Upgraded>>,
    timeout: Duration,
    max_control_bytes: usize,
) -> Result<String, &'static str> {
    let next = tokio::time::timeout(timeout, ws.next())
        .await
        .map_err(|_| "auth_timeout")?;
    let msg = next.ok_or("closed")?.map_err(|_| "protocol_error")?;
    match msg {
        Message::Text(text) => {
            if text.len() > max_control_bytes {
                Err("oversized_control")
            } else {
                Ok(text.to_string())
            }
        }
        Message::Close(_) => Err("closed"),
        _ => Err("auth_required"),
    }
}

struct PendingAuthGuard {
    metrics: Arc<RelayMetrics>,
    released: bool,
}

impl PendingAuthGuard {
    fn new(metrics: Arc<RelayMetrics>) -> Self {
        Self {
            metrics,
            released: false,
        }
    }

    fn release(&mut self) {
        if !self.released {
            self.metrics.release_pending_auth();
            self.released = true;
        }
    }
}

impl Drop for PendingAuthGuard {
    fn drop(&mut self) {
        self.release();
    }
}

fn is_size_limit_error(err: &tokio_tungstenite::tungstenite::Error) -> bool {
    matches!(
        err,
        tokio_tungstenite::tungstenite::Error::Capacity(
            tokio_tungstenite::tungstenite::error::CapacityError::MessageTooLong { .. }
        )
    )
}

async fn serve_host_connection(
    upgraded: Upgraded,
    app: Arc<RelayApp>,
    mut auth_guard: PendingAuthGuard,
    mut drain_rx: watch::Receiver<bool>,
    mut stop_rx: watch::Receiver<bool>,
) {
    let write_timeout = app.config.ws_write_timeout;
    let max_payload_bytes = app.config.max_payload_bytes();
    let mut ws = WebSocketStream::from_raw_socket(
        TokioIo::new(upgraded),
        Role::Server,
        Some(ws_config(app.config.max_frame_bytes)),
    )
    .await;

    let Ok(nonce) = random_hex(CHALLENGE_BYTES) else {
        send_error_and_close(&mut ws, CloseCode::Error, "rng_error", write_timeout).await;
        return;
    };
    let challenge = RelayChallenge {
        protocol: RELAY_SUBPROTOCOL.to_string(),
        role: "host".to_string(),
        nonce: nonce.clone(),
        expires_at_unix_secs: unix_now_secs().saturating_add(CHALLENGE_TTL_SECS),
        max_frame_bytes: app.config.max_frame_bytes,
    };
    let Ok(challenge_json) = serde_json::to_string(&challenge) else {
        return;
    };
    if !ws_send_timeout(&mut ws, Message::Text(challenge_json.into()), write_timeout).await {
        return;
    }

    let raw_hello = tokio::select! {
        res = read_auth_text(
            &mut ws,
            app.config.auth_timeout,
            app.config.max_control_frame_bytes,
        ) => res,
        _ = wait_for_true(&mut stop_rx) => Err("relay_draining"),
        _ = wait_for_true(&mut drain_rx) => Err("relay_draining"),
    };
    let raw_hello = match raw_hello {
        Ok(text) => text,
        Err(reason) => {
            if reason == "oversized_control" {
                app.metrics.inc_rejected_oversized();
            } else if reason != "relay_draining" {
                app.metrics.inc_rejected_auth();
            }
            let close_code = if reason == "relay_draining" {
                CloseCode::Away
            } else {
                CloseCode::Policy
            };
            send_error_and_close(&mut ws, close_code, reason, write_timeout).await;
            return;
        }
    };

    let Ok(hello) = serde_json::from_str::<HostHello>(&raw_hello) else {
        app.metrics.inc_rejected_auth();
        send_error_and_close(
            &mut ws,
            CloseCode::Policy,
            "invalid_host_hello",
            write_timeout,
        )
        .await;
        return;
    };

    let fingerprint = match app.verifier.verify_host(&hello, &nonce, unix_now_secs()) {
        Ok(fp) => fp,
        Err(_) => {
            app.metrics.inc_rejected_auth();
            send_error_and_close(&mut ws, CloseCode::Policy, "unauthorized", write_timeout).await;
            return;
        }
    };

    if *drain_rx.borrow() || *stop_rx.borrow() || app.metrics.is_draining() {
        send_error_and_close(&mut ws, CloseCode::Away, "relay_draining", write_timeout).await;
        return;
    }

    let mut registered =
        match app
            .hub
            .register_host(hello.host_id, fingerprint, hello.replace_existing)
        {
            Ok(reg) => reg,
            Err(RegisterHostError::SlotOccupied) => {
                send_error_and_close(
                    &mut ws,
                    CloseCode::Policy,
                    "host_slot_occupied",
                    write_timeout,
                )
                .await;
                return;
            }
            Err(RegisterHostError::HostLimitReached) => {
                send_error_and_close(
                    &mut ws,
                    CloseCode::Again,
                    "host_limit_reached",
                    write_timeout,
                )
                .await;
                return;
            }
        };
    auth_guard.release();

    let auth_ok = HostAuthOk {
        status: "ok".to_string(),
        max_frame_bytes: app.config.max_frame_bytes,
        max_clients: app.config.max_clients_per_host,
        idle_timeout_secs: app.config.idle_timeout.as_secs(),
    };
    if let Ok(text) = serde_json::to_string(&auth_ok)
        && !ws_send_timeout(&mut ws, Message::Text(text.into()), write_timeout).await
    {
        app.hub
            .unregister_host(&registered.host_id, registered.generation);
        return;
    }

    tracing::info!(event = "host_connected");
    let mut ping_interval = tokio::time::interval(app.config.ping_interval);
    ping_interval.tick().await;
    let mut idle_check = tokio::time::interval(app.config.idle_timeout.min(Duration::from_secs(5)));
    idle_check.tick().await;
    let mut last_activity = Instant::now();

    enum HostEvent {
        Shutdown(&'static str),
        Outbound(Option<RelayEnvelope>),
        Ping,
        IdleCheck,
        Inbound(Option<Result<Message, tokio_tungstenite::tungstenite::Error>>),
    }

    loop {
        let event = tokio::select! {
            biased;
            _ = wait_for_true(&mut stop_rx) => HostEvent::Shutdown("relay_draining"),
            _ = wait_for_true(&mut drain_rx) => HostEvent::Shutdown("relay_draining"),
            reason = &mut registered.shutdown_rx => HostEvent::Shutdown(reason.unwrap_or("closed")),
            op = async {
                tokio::select! {
                    outbound = registered.outbound.next() => HostEvent::Outbound(outbound),
                    _ = ping_interval.tick() => HostEvent::Ping,
                    _ = idle_check.tick() => HostEvent::IdleCheck,
                    inbound = ws.next() => HostEvent::Inbound(inbound),
                }
            } => op,
        };
        match event {
            HostEvent::Shutdown(close_reason) => {
                send_close(&mut ws, CloseCode::Away, close_reason, write_timeout).await;
                break;
            }
            HostEvent::Outbound(outbound) => {
                let Some(env) = outbound else {
                    break;
                };
                match env.encode(max_payload_bytes) {
                    Ok(bytes) => {
                        if !ws_send_timeout(&mut ws, Message::Binary(bytes), write_timeout).await {
                            break;
                        }
                    }
                    Err(_) => {
                        app.metrics.inc_rejected_oversized();
                        send_close(&mut ws, CloseCode::Size, "frame_too_large", write_timeout)
                            .await;
                        break;
                    }
                }
            }
            HostEvent::Ping => {
                if !ws_send_timeout(&mut ws, Message::Ping(Bytes::new()), write_timeout).await {
                    break;
                }
            }
            HostEvent::IdleCheck => {
                if last_activity.elapsed() >= app.config.idle_timeout {
                    send_close(&mut ws, CloseCode::Normal, "idle_timeout", write_timeout).await;
                    break;
                }
            }
            HostEvent::Inbound(inbound) => {
                let Some(msg_res) = inbound else {
                    break;
                };
                let msg = match msg_res {
                    Ok(m) => m,
                    Err(err) => {
                        if is_size_limit_error(&err) {
                            app.metrics.inc_rejected_oversized();
                            send_close(&mut ws, CloseCode::Size, "frame_too_large", write_timeout)
                                .await;
                        }
                        break;
                    }
                };
                last_activity = Instant::now();
                match msg {
                    Message::Binary(data) => {
                        let env = match RelayEnvelope::decode_bytes(data, max_payload_bytes) {
                            Ok(env) => env,
                            Err(crate::relay_protocol::EnvelopeError::OversizedPayload) => {
                                app.metrics.inc_rejected_oversized();
                                send_close(
                                    &mut ws,
                                    CloseCode::Size,
                                    "frame_too_large",
                                    write_timeout,
                                )
                                .await;
                                break;
                            }
                            Err(_) => {
                                send_close(
                                    &mut ws,
                                    CloseCode::Protocol,
                                    "invalid_envelope",
                                    write_timeout,
                                )
                                .await;
                                break;
                            }
                        };
                        if env.kind == EnvelopeKind::ActivateRoute {
                            match app.hub.activate_route(
                                &registered.host_id,
                                registered.generation,
                                env.route_id,
                            ) {
                                Ok(()) | Err(ActivateRouteError::UnknownPendingRoute) => {}
                                Err(ActivateRouteError::Backpressure) => {
                                    send_close(
                                        &mut ws,
                                        CloseCode::Again,
                                        "control_backpressure",
                                        write_timeout,
                                    )
                                    .await;
                                    break;
                                }
                                Err(ActivateRouteError::HostOffline) => break,
                            }
                            continue;
                        }
                        match app.hub.forward_host_to_client(
                            &registered.host_id,
                            registered.generation,
                            env,
                        ) {
                            Ok(_) | Err(ForwardError::SlowConsumer) => {}
                            Err(ForwardError::Oversized) => {
                                send_close(
                                    &mut ws,
                                    CloseCode::Size,
                                    "frame_too_large",
                                    write_timeout,
                                )
                                .await;
                                break;
                            }
                            Err(ForwardError::RateLimited) => {
                                send_close(
                                    &mut ws,
                                    CloseCode::Policy,
                                    "rate_limited",
                                    write_timeout,
                                )
                                .await;
                                break;
                            }
                            Err(ForwardError::HostOffline)
                            | Err(ForwardError::Backpressure)
                            | Err(ForwardError::UnknownRoute) => {
                                break;
                            }
                        }
                    }
                    Message::Ping(payload) => {
                        if !ws_send_timeout(&mut ws, Message::Pong(payload), write_timeout).await {
                            break;
                        }
                    }
                    Message::Pong(_) => {}
                    Message::Close(_) => break,
                    Message::Text(_) => {
                        send_close(
                            &mut ws,
                            CloseCode::Unsupported,
                            "binary_required",
                            write_timeout,
                        )
                        .await;
                        break;
                    }
                    Message::Frame(_) => {}
                }
            }
        }
    }

    app.hub
        .unregister_host(&registered.host_id, registered.generation);
    tracing::info!(event = "host_disconnected");
}

async fn wait_promoted(promoted_rx: &mut Option<tokio::sync::oneshot::Receiver<()>>) -> bool {
    let Some(rx) = promoted_rx.as_mut() else {
        return std::future::pending().await;
    };
    let ok = rx.await.is_ok();
    *promoted_rx = None;
    ok
}

async fn serve_client_connection(
    upgraded: Upgraded,
    app: Arc<RelayApp>,
    mut auth_guard: PendingAuthGuard,
    mut drain_rx: watch::Receiver<bool>,
    mut stop_rx: watch::Receiver<bool>,
) {
    let write_timeout = app.config.ws_write_timeout;
    let mut ws = WebSocketStream::from_raw_socket(
        TokioIo::new(upgraded),
        Role::Server,
        Some(ws_config(app.config.max_frame_bytes)),
    )
    .await;

    let Ok(nonce) = random_hex(CHALLENGE_BYTES) else {
        send_error_and_close(&mut ws, CloseCode::Error, "rng_error", write_timeout).await;
        return;
    };
    let challenge = RelayChallenge {
        protocol: RELAY_SUBPROTOCOL.to_string(),
        role: "client".to_string(),
        nonce,
        expires_at_unix_secs: unix_now_secs().saturating_add(CHALLENGE_TTL_SECS),
        max_frame_bytes: app.config.max_frame_bytes,
    };
    let Ok(challenge_json) = serde_json::to_string(&challenge) else {
        return;
    };
    if !ws_send_timeout(&mut ws, Message::Text(challenge_json.into()), write_timeout).await {
        return;
    }

    let raw_hello = tokio::select! {
        res = read_auth_text(
            &mut ws,
            app.config.auth_timeout,
            app.config.max_control_frame_bytes,
        ) => res,
        _ = wait_for_true(&mut stop_rx) => Err("relay_draining"),
        _ = wait_for_true(&mut drain_rx) => Err("relay_draining"),
    };
    let raw_hello = match raw_hello {
        Ok(text) => text,
        Err(reason) => {
            if reason == "oversized_control" {
                app.metrics.inc_rejected_oversized();
            } else if reason != "relay_draining" {
                app.metrics.inc_rejected_auth();
            }
            let close_code = if reason == "relay_draining" {
                CloseCode::Away
            } else {
                CloseCode::Policy
            };
            send_error_and_close(&mut ws, close_code, reason, write_timeout).await;
            return;
        }
    };

    let Ok(hello) = serde_json::from_str::<ClientHello>(&raw_hello) else {
        app.metrics.inc_rejected_auth();
        send_error_and_close(
            &mut ws,
            CloseCode::Policy,
            "invalid_client_hello",
            write_timeout,
        )
        .await;
        return;
    };

    if app.verifier.verify_client(&hello, unix_now_secs()).is_err() {
        app.metrics.inc_rejected_auth();
        send_error_and_close(&mut ws, CloseCode::Policy, "unauthorized", write_timeout).await;
        return;
    }

    if *drain_rx.borrow() || *stop_rx.borrow() || app.metrics.is_draining() {
        send_error_and_close(&mut ws, CloseCode::Away, "relay_draining", write_timeout).await;
        return;
    }

    let mut attached =
        match app
            .hub
            .attach_client(&hello.host_id, hello.session_slot, hello.client_conn_id)
        {
            Ok(att) => att,
            Err(AttachClientError::HostOffline) => {
                send_error_and_close(&mut ws, CloseCode::Away, "host_offline", write_timeout).await;
                return;
            }
            Err(AttachClientError::HostClientLimit | AttachClientError::GlobalClientLimit) => {
                send_error_and_close(
                    &mut ws,
                    CloseCode::Policy,
                    "client_limit_reached",
                    write_timeout,
                )
                .await;
                return;
            }
            Err(AttachClientError::Backpressure) => {
                send_error_and_close(&mut ws, CloseCode::Again, "backpressure", write_timeout)
                    .await;
                return;
            }
            Err(AttachClientError::RngFailed) => {
                send_error_and_close(&mut ws, CloseCode::Error, "rng_error", write_timeout).await;
                return;
            }
        };
    auth_guard.release();

    let auth_ok = ClientAuthOk {
        status: "ok".to_string(),
        max_frame_bytes: app.config.max_frame_bytes,
        idle_timeout_secs: app.config.idle_timeout.as_secs(),
        handover: attached.handover,
        pending_handover: attached.pending_handover,
    };
    if let Ok(text) = serde_json::to_string(&auth_ok)
        && !ws_send_timeout(&mut ws, Message::Text(text.into()), write_timeout).await
    {
        app.hub.detach_client(
            &attached.host_id,
            attached.host_generation,
            attached.route_id,
            "write_failed",
        );
        return;
    }

    tracing::info!(
        event = "client_connected",
        handover = attached.handover,
        pending_handover = attached.pending_handover
    );
    let mut ping_interval = tokio::time::interval(app.config.ping_interval);
    ping_interval.tick().await;
    let mut idle_check = tokio::time::interval(app.config.idle_timeout.min(Duration::from_secs(5)));
    idle_check.tick().await;
    let mut last_activity = Instant::now();
    let mut pending_handover = attached.pending_handover;
    let mut promoted_rx = attached.promoted_rx;
    let handover_deadline = Instant::now() + app.config.handover_timeout;
    let mut detach_reason = "disconnected";
    let mut detached = false;

    enum ClientEvent {
        Shutdown(&'static str),
        Promoted(bool),
        HandoverTimeout,
        Ping,
        IdleCheck,
        Outbound(Option<Bytes>),
        Inbound(Option<Result<Message, tokio_tungstenite::tungstenite::Error>>),
    }

    loop {
        let event = tokio::select! {
            biased;
            _ = wait_for_true(&mut stop_rx) => ClientEvent::Shutdown("relay_draining"),
            _ = wait_for_true(&mut drain_rx) => ClientEvent::Shutdown("relay_draining"),
            reason = &mut attached.shutdown_rx => ClientEvent::Shutdown(reason.unwrap_or("closed")),
            promoted = wait_promoted(&mut promoted_rx), if pending_handover => ClientEvent::Promoted(promoted),
            _ = tokio::time::sleep_until(handover_deadline), if pending_handover => ClientEvent::HandoverTimeout,
            op = async {
                tokio::select! {
                    _ = ping_interval.tick() => ClientEvent::Ping,
                    _ = idle_check.tick() => ClientEvent::IdleCheck,
                    outbound = attached.rx.recv() => ClientEvent::Outbound(outbound),
                    inbound = ws.next() => ClientEvent::Inbound(inbound),
                }
            } => op,
        };
        match event {
            ClientEvent::Shutdown(reason) => {
                detach_reason = reason;
                send_close(&mut ws, CloseCode::Away, detach_reason, write_timeout).await;
                break;
            }
            ClientEvent::Promoted(promoted) => {
                if promoted {
                    pending_handover = false;
                }
            }
            ClientEvent::HandoverTimeout => {
                detach_reason = "handover_timeout";
                app.hub.detach_client(
                    &attached.host_id,
                    attached.host_generation,
                    attached.route_id,
                    detach_reason,
                );
                detached = true;
                send_close(
                    &mut ws,
                    CloseCode::Policy,
                    "handover_timeout",
                    write_timeout,
                )
                .await;
                break;
            }
            ClientEvent::Ping => {
                if !ws_send_timeout(&mut ws, Message::Ping(Bytes::new()), write_timeout).await {
                    break;
                }
            }
            ClientEvent::IdleCheck => {
                if last_activity.elapsed() >= app.config.idle_timeout {
                    detach_reason = "idle_timeout";
                    send_close(&mut ws, CloseCode::Normal, "idle_timeout", write_timeout).await;
                    break;
                }
            }
            ClientEvent::Outbound(outbound) => {
                let Some(payload) = outbound else {
                    break;
                };
                if !ws_send_timeout(&mut ws, Message::Binary(payload), write_timeout).await {
                    detach_reason = "write_failed";
                    break;
                }
            }
            ClientEvent::Inbound(inbound) => {
                let Some(msg_res) = inbound else {
                    break;
                };
                let msg = match msg_res {
                    Ok(m) => m,
                    Err(err) => {
                        if is_size_limit_error(&err) {
                            detach_reason = "frame_too_large";
                            app.metrics.inc_rejected_oversized();
                            send_close(&mut ws, CloseCode::Size, "frame_too_large", write_timeout)
                                .await;
                        }
                        break;
                    }
                };
                last_activity = Instant::now();
                match msg {
                    Message::Binary(data) => {
                        match app.hub.forward_client_to_host(
                            &attached.host_id,
                            attached.host_generation,
                            attached.route_id,
                            data,
                        ) {
                            Ok(()) => {}
                            Err(ForwardError::Oversized) => {
                                detach_reason = "frame_too_large";
                                send_close(
                                    &mut ws,
                                    CloseCode::Size,
                                    "frame_too_large",
                                    write_timeout,
                                )
                                .await;
                                break;
                            }
                            Err(ForwardError::RateLimited) => {
                                detach_reason = "rate_limited";
                                send_close(
                                    &mut ws,
                                    CloseCode::Policy,
                                    "rate_limited",
                                    write_timeout,
                                )
                                .await;
                                break;
                            }
                            Err(ForwardError::Backpressure) => {
                                detach_reason = "backpressure";
                                send_close(
                                    &mut ws,
                                    CloseCode::Again,
                                    "backpressure",
                                    write_timeout,
                                )
                                .await;
                                break;
                            }
                            Err(ForwardError::HostOffline)
                            | Err(ForwardError::UnknownRoute)
                            | Err(ForwardError::SlowConsumer) => {
                                detach_reason = "host_offline";
                                send_close(&mut ws, CloseCode::Away, "host_offline", write_timeout)
                                    .await;
                                break;
                            }
                        }
                    }
                    Message::Ping(payload) => {
                        if !ws_send_timeout(&mut ws, Message::Pong(payload), write_timeout).await {
                            break;
                        }
                    }
                    Message::Pong(_) => {}
                    Message::Close(_) => break,
                    Message::Text(_) => {
                        detach_reason = "binary_required";
                        send_close(
                            &mut ws,
                            CloseCode::Unsupported,
                            "binary_required",
                            write_timeout,
                        )
                        .await;
                        break;
                    }
                    Message::Frame(_) => {}
                }
            }
        }
    }

    if !detached {
        app.hub.detach_client(
            &attached.host_id,
            attached.host_generation,
            attached.route_id,
            detach_reason,
        );
    }
    tracing::info!(event = "client_disconnected");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn task_tracker_abort_and_join_all_stops_lingering_tasks() {
        let tracker = Arc::new(TaskTracker::new());
        let spawned = tracker.spawn(async {
            std::future::pending::<()>().await;
        });
        assert!(spawned);
        assert_eq!(*tracker.tx.borrow(), 1);

        tracker.abort_and_join_all().await;
        assert_eq!(*tracker.tx.borrow(), 0);
        assert!(!tracker.spawn(async {}));
    }
}
