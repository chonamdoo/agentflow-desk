use std::convert::Infallible;
use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;
use std::time::{Duration, Instant};

use bytes::Bytes;
use futures_util::{SinkExt, StreamExt};
use http::{HeaderValue, Method, Request, Response, StatusCode, header};
use http_body_util::Full;
use hyper::body::Incoming;
use hyper::server::conn::http1;
use hyper::service::service_fn;
use hyper::upgrade::Upgraded;
use hyper_util::rt::TokioIo;
use tokio::net::TcpListener;
use tokio::sync::{broadcast, watch};
use tokio::task::JoinHandle;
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
    ClientAuthOk, ClientHello, HostAuthOk, HostHello, RELAY_ENVELOPE_HEADER_LEN, RELAY_SUBPROTOCOL,
    RelayChallenge, RelayEnvelope, RelayErrorFrame,
};
use crate::relay_routing::{AttachClientError, ForwardError, RegisterHostError, RelayHub};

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

struct RelayApp {
    config: RelayConfig,
    metrics: Arc<RelayMetrics>,
    verifier: AdmissionVerifier,
    ip_limiter: KeyedRateLimiter<IpAddr>,
    hub: RelayHub,
}

pub struct RelayServer {
    local_addr: SocketAddr,
    metrics: Arc<RelayMetrics>,
    drain_timeout: Duration,
    stop_tx: watch::Sender<bool>,
    app: Arc<RelayApp>,
    accept_task: JoinHandle<()>,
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
        let hub = RelayHub::new(config.clone(), Arc::clone(&metrics));
        let app = Arc::new(RelayApp {
            config,
            metrics: Arc::clone(&metrics),
            verifier,
            ip_limiter,
            hub,
        });

        let (stop_tx, mut stop_rx) = watch::channel(false);
        let accept_app = Arc::clone(&app);
        let accept_task = tokio::spawn(async move {
            loop {
                tokio::select! {
                    changed = stop_rx.changed() => {
                        if changed.is_err() || *stop_rx.borrow() {
                            break;
                        }
                    }
                    accepted = listener.accept() => {
                        let Ok((stream, peer_addr)) = accepted else {
                            continue;
                        };
                        let _ = stream.set_nodelay(true);
                        let conn_app = Arc::clone(&accept_app);
                        tokio::spawn(async move {
                            let io = TokioIo::new(stream);
                            let svc = service_fn(move |req| {
                                handle_http_request(req, peer_addr.ip(), Arc::clone(&conn_app))
                            });
                            let _ = http1::Builder::new()
                                .serve_connection(io, svc)
                                .with_upgrades()
                                .await;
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
        let deadline = Instant::now() + self.drain_timeout;
        while Instant::now() < deadline {
            let snap = self.metrics.snapshot();
            if snap.active_hosts == 0 && snap.active_clients == 0 && snap.pending_auth == 0 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        let _ = self.stop_tx.send(true);
        let _ = self.accept_task.await;
    }
}

fn plain_response(status: StatusCode, body: &'static str) -> Response<Full<Bytes>> {
    Response::builder()
        .status(status)
        .header(header::CONTENT_TYPE, "text/plain; charset=utf-8")
        .header(header::CACHE_CONTROL, "no-store")
        .header("x-content-type-options", "nosniff")
        .body(Full::new(Bytes::from_static(body.as_bytes())))
        .expect("static response")
}

fn json_response(status: StatusCode, body: Vec<u8>) -> Response<Full<Bytes>> {
    Response::builder()
        .status(status)
        .header(header::CONTENT_TYPE, "application/json; charset=utf-8")
        .header(header::CACHE_CONTROL, "no-store")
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
    if version != "13" {
        return None;
    }
    let accept = derive_accept_key(key.as_bytes());
    let mut builder = Response::builder()
        .status(StatusCode::SWITCHING_PROTOCOLS)
        .header(header::CONNECTION, "Upgrade")
        .header(header::UPGRADE, "websocket")
        .header(header::SEC_WEBSOCKET_ACCEPT, accept);
    if let Some(proto_header) = req
        .headers()
        .get(header::SEC_WEBSOCKET_PROTOCOL)
        .and_then(|v| v.to_str().ok())
        && proto_header
            .split(',')
            .any(|p| p.trim() == RELAY_SUBPROTOCOL)
    {
        builder = builder.header(
            header::SEC_WEBSOCKET_PROTOCOL,
            HeaderValue::from_static(RELAY_SUBPROTOCOL),
        );
    }
    builder.body(Full::new(Bytes::new())).ok()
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
) -> Result<Response<Full<Bytes>>, Infallible> {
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
    if app.metrics.is_draining() {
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
    tokio::spawn(async move {
        let Ok(upgraded) = on_upgrade.await else {
            app.metrics.release_pending_auth();
            return;
        };
        if is_host {
            serve_host_connection(upgraded, app).await;
        } else {
            serve_client_connection(upgraded, app).await;
        }
    });

    Ok(response)
}

async fn send_error_and_close(
    ws: &mut WebSocketStream<TokioIo<Upgraded>>,
    code: CloseCode,
    error: &'static str,
) {
    if let Ok(text) = serde_json::to_string(&RelayErrorFrame {
        error: error.to_string(),
    }) {
        let _ = ws.send(Message::Text(text.into())).await;
    }
    let _ = ws
        .send(Message::Close(Some(CloseFrame {
            code,
            reason: error.into(),
        })))
        .await;
}

async fn send_close(
    ws: &mut WebSocketStream<TokioIo<Upgraded>>,
    code: CloseCode,
    reason: &'static str,
) {
    let _ = ws
        .send(Message::Close(Some(CloseFrame {
            code,
            reason: reason.into(),
        })))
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

async fn serve_host_connection(upgraded: Upgraded, app: Arc<RelayApp>) {
    let mut auth_guard = PendingAuthGuard::new(Arc::clone(&app.metrics));
    let max_msg_bytes = app.config.max_frame_bytes + RELAY_ENVELOPE_HEADER_LEN;
    let mut ws = WebSocketStream::from_raw_socket(
        TokioIo::new(upgraded),
        Role::Server,
        Some(ws_config(max_msg_bytes)),
    )
    .await;

    let Ok(nonce) = random_hex(CHALLENGE_BYTES) else {
        send_error_and_close(&mut ws, CloseCode::Error, "rng_error").await;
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
    if ws.send(Message::Text(challenge_json.into())).await.is_err() {
        return;
    }

    let raw_hello = match read_auth_text(
        &mut ws,
        app.config.auth_timeout,
        app.config.max_control_frame_bytes,
    )
    .await
    {
        Ok(text) => text,
        Err(reason) => {
            if reason == "oversized_control" {
                app.metrics.inc_rejected_oversized();
            } else {
                app.metrics.inc_rejected_auth();
            }
            send_error_and_close(&mut ws, CloseCode::Policy, reason).await;
            return;
        }
    };

    let Ok(hello) = serde_json::from_str::<HostHello>(&raw_hello) else {
        app.metrics.inc_rejected_auth();
        send_error_and_close(&mut ws, CloseCode::Policy, "invalid_host_hello").await;
        return;
    };

    let fingerprint = match app.verifier.verify_host(&hello, &nonce, unix_now_secs()) {
        Ok(fp) => fp,
        Err(_) => {
            app.metrics.inc_rejected_auth();
            send_error_and_close(&mut ws, CloseCode::Policy, "unauthorized").await;
            return;
        }
    };

    if app.metrics.is_draining() {
        send_error_and_close(&mut ws, CloseCode::Away, "relay_draining").await;
        return;
    }

    let mut registered =
        match app
            .hub
            .register_host(hello.host_id, fingerprint, hello.replace_existing)
        {
            Ok(reg) => reg,
            Err(RegisterHostError::SlotOccupied) => {
                send_error_and_close(&mut ws, CloseCode::Policy, "host_slot_occupied").await;
                return;
            }
            Err(RegisterHostError::HostLimitReached) => {
                send_error_and_close(&mut ws, CloseCode::Again, "host_limit_reached").await;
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
        && ws.send(Message::Text(text.into())).await.is_err()
    {
        app.hub
            .unregister_host(&registered.host_id, registered.generation);
        return;
    }

    tracing::info!(event = "host_connected");
    let mut drain_rx = app.hub.subscribe_drain();
    let mut ping_interval = tokio::time::interval(app.config.ping_interval);
    ping_interval.tick().await;
    let mut idle_check = tokio::time::interval(app.config.idle_timeout.min(Duration::from_secs(5)));
    idle_check.tick().await;
    let mut last_activity = Instant::now();

    loop {
        tokio::select! {
            _ = drain_rx.recv() => {
                send_close(&mut ws, CloseCode::Away, "relay_draining").await;
                break;
            }
            reason = &mut registered.shutdown_rx => {
                let close_reason = reason.unwrap_or("closed");
                send_close(&mut ws, CloseCode::Away, close_reason).await;
                break;
            }
            _ = ping_interval.tick() => {
                if ws.send(Message::Ping(Bytes::new())).await.is_err() {
                    break;
                }
            }
            _ = idle_check.tick() => {
                if last_activity.elapsed() >= app.config.idle_timeout {
                    send_close(&mut ws, CloseCode::Normal, "idle_timeout").await;
                    break;
                }
            }
            outbound = registered.rx.recv() => {
                let Some(env) = outbound else {
                    break;
                };
                match env.encode(app.config.max_frame_bytes) {
                    Ok(bytes) => {
                        if ws.send(Message::Binary(bytes)).await.is_err() {
                            break;
                        }
                    }
                    Err(_) => {
                        app.metrics.inc_rejected_oversized();
                        send_close(&mut ws, CloseCode::Size, "frame_too_large").await;
                        break;
                    }
                }
            }
            inbound = ws.next() => {
                let Some(msg_res) = inbound else {
                    break;
                };
                let msg = match msg_res {
                    Ok(m) => m,
                    Err(err) => {
                        if is_size_limit_error(&err) {
                            app.metrics.inc_rejected_oversized();
                            send_close(&mut ws, CloseCode::Size, "frame_too_large").await;
                        }
                        break;
                    }
                };
                last_activity = Instant::now();
                match msg {
                    Message::Binary(data) => {
                        let env = match RelayEnvelope::decode(&data, app.config.max_frame_bytes) {
                            Ok(env) => env,
                            Err(crate::relay_protocol::EnvelopeError::OversizedPayload) => {
                                app.metrics.inc_rejected_oversized();
                                send_close(&mut ws, CloseCode::Size, "frame_too_large").await;
                                break;
                            }
                            Err(_) => {
                                send_close(&mut ws, CloseCode::Protocol, "invalid_envelope").await;
                                break;
                            }
                        };
                        match app.hub.forward_host_to_client(
                            &registered.host_id,
                            registered.generation,
                            env,
                        ) {
                            Ok(_) | Err(ForwardError::SlowConsumer) => {}
                            Err(ForwardError::Oversized) => {
                                send_close(&mut ws, CloseCode::Size, "frame_too_large").await;
                                break;
                            }
                            Err(ForwardError::RateLimited) => {
                                send_close(&mut ws, CloseCode::Policy, "rate_limited").await;
                                break;
                            }
                            Err(ForwardError::HostOffline) | Err(ForwardError::Backpressure) | Err(ForwardError::UnknownRoute) => {
                                break;
                            }
                        }
                    }
                    Message::Ping(payload) => {
                        if ws.send(Message::Pong(payload)).await.is_err() {
                            break;
                        }
                    }
                    Message::Pong(_) => {}
                    Message::Close(_) => break,
                    Message::Text(_) => {
                        send_close(&mut ws, CloseCode::Unsupported, "binary_required").await;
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

async fn serve_client_connection(upgraded: Upgraded, app: Arc<RelayApp>) {
    let mut auth_guard = PendingAuthGuard::new(Arc::clone(&app.metrics));
    let mut ws = WebSocketStream::from_raw_socket(
        TokioIo::new(upgraded),
        Role::Server,
        Some(ws_config(app.config.max_frame_bytes)),
    )
    .await;

    let Ok(nonce) = random_hex(CHALLENGE_BYTES) else {
        send_error_and_close(&mut ws, CloseCode::Error, "rng_error").await;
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
    if ws.send(Message::Text(challenge_json.into())).await.is_err() {
        return;
    }

    let raw_hello = match read_auth_text(
        &mut ws,
        app.config.auth_timeout,
        app.config.max_control_frame_bytes,
    )
    .await
    {
        Ok(text) => text,
        Err(reason) => {
            if reason == "oversized_control" {
                app.metrics.inc_rejected_oversized();
            } else {
                app.metrics.inc_rejected_auth();
            }
            send_error_and_close(&mut ws, CloseCode::Policy, reason).await;
            return;
        }
    };

    let Ok(hello) = serde_json::from_str::<ClientHello>(&raw_hello) else {
        app.metrics.inc_rejected_auth();
        send_error_and_close(&mut ws, CloseCode::Policy, "invalid_client_hello").await;
        return;
    };

    if app.verifier.verify_client(&hello, unix_now_secs()).is_err() {
        app.metrics.inc_rejected_auth();
        send_error_and_close(&mut ws, CloseCode::Policy, "unauthorized").await;
        return;
    }

    if app.metrics.is_draining() {
        send_error_and_close(&mut ws, CloseCode::Away, "relay_draining").await;
        return;
    }

    let mut attached =
        match app
            .hub
            .attach_client(&hello.host_id, hello.session_slot, hello.client_conn_id)
        {
            Ok(att) => att,
            Err(AttachClientError::HostOffline) => {
                send_error_and_close(&mut ws, CloseCode::Away, "host_offline").await;
                return;
            }
            Err(AttachClientError::HostClientLimit | AttachClientError::GlobalClientLimit) => {
                send_error_and_close(&mut ws, CloseCode::Policy, "client_limit_reached").await;
                return;
            }
            Err(AttachClientError::Backpressure) => {
                send_error_and_close(&mut ws, CloseCode::Again, "backpressure").await;
                return;
            }
            Err(AttachClientError::RngFailed) => {
                send_error_and_close(&mut ws, CloseCode::Error, "rng_error").await;
                return;
            }
        };
    auth_guard.release();

    let auth_ok = ClientAuthOk {
        status: "ok".to_string(),
        max_frame_bytes: app.config.max_frame_bytes,
        idle_timeout_secs: app.config.idle_timeout.as_secs(),
        handover: attached.handover,
    };
    if let Ok(text) = serde_json::to_string(&auth_ok)
        && ws.send(Message::Text(text.into())).await.is_err()
    {
        app.hub.detach_client(
            &attached.host_id,
            attached.host_generation,
            attached.route_id,
            "write_failed",
        );
        return;
    }

    tracing::info!(event = "client_connected", handover = attached.handover);
    let mut drain_rx: broadcast::Receiver<()> = app.hub.subscribe_drain();
    let mut ping_interval = tokio::time::interval(app.config.ping_interval);
    ping_interval.tick().await;
    let mut idle_check = tokio::time::interval(app.config.idle_timeout.min(Duration::from_secs(5)));
    idle_check.tick().await;
    let mut last_activity = Instant::now();
    let mut detach_reason = "disconnected";

    loop {
        tokio::select! {
            _ = drain_rx.recv() => {
                detach_reason = "relay_draining";
                send_close(&mut ws, CloseCode::Away, "relay_draining").await;
                break;
            }
            reason = &mut attached.shutdown_rx => {
                detach_reason = reason.unwrap_or("closed");
                send_close(&mut ws, CloseCode::Away, detach_reason).await;
                break;
            }
            _ = ping_interval.tick() => {
                if ws.send(Message::Ping(Bytes::new())).await.is_err() {
                    break;
                }
            }
            _ = idle_check.tick() => {
                if last_activity.elapsed() >= app.config.idle_timeout {
                    detach_reason = "idle_timeout";
                    send_close(&mut ws, CloseCode::Normal, "idle_timeout").await;
                    break;
                }
            }
            outbound = attached.rx.recv() => {
                let Some(payload) = outbound else {
                    break;
                };
                if ws.send(Message::Binary(payload)).await.is_err() {
                    detach_reason = "write_failed";
                    break;
                }
            }
            inbound = ws.next() => {
                let Some(msg_res) = inbound else {
                    break;
                };
                let msg = match msg_res {
                    Ok(m) => m,
                    Err(err) => {
                        if is_size_limit_error(&err) {
                            detach_reason = "frame_too_large";
                            app.metrics.inc_rejected_oversized();
                            send_close(&mut ws, CloseCode::Size, "frame_too_large").await;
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
                                send_close(&mut ws, CloseCode::Size, "frame_too_large").await;
                                break;
                            }
                            Err(ForwardError::RateLimited) => {
                                detach_reason = "rate_limited";
                                send_close(&mut ws, CloseCode::Policy, "rate_limited").await;
                                break;
                            }
                            Err(ForwardError::Backpressure) => {
                                detach_reason = "backpressure";
                                send_close(&mut ws, CloseCode::Again, "backpressure").await;
                                break;
                            }
                            Err(ForwardError::HostOffline) | Err(ForwardError::UnknownRoute) | Err(ForwardError::SlowConsumer) => {
                                detach_reason = "host_offline";
                                send_close(&mut ws, CloseCode::Away, "host_offline").await;
                                break;
                            }
                        }
                    }
                    Message::Ping(payload) => {
                        if ws.send(Message::Pong(payload)).await.is_err() {
                            break;
                        }
                    }
                    Message::Pong(_) => {}
                    Message::Close(_) => break,
                    Message::Text(_) => {
                        detach_reason = "binary_required";
                        send_close(&mut ws, CloseCode::Unsupported, "binary_required").await;
                        break;
                    }
                    Message::Frame(_) => {}
                }
            }
        }
    }

    app.hub.detach_client(
        &attached.host_id,
        attached.host_generation,
        attached.route_id,
        detach_reason,
    );
    tracing::info!(event = "client_disconnected");
}
