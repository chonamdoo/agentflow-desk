use std::convert::Infallible;
use std::future::Future;
use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;
use std::time::{Duration, Instant};

use bytes::Bytes;
use http::header::{CONNECTION, CONTENT_LENGTH, HOST, SET_COOKIE, TRANSFER_ENCODING};
use http::{HeaderValue, Method, Request, Response, StatusCode, Version};
use http_body_util::Full;
use hyper::body::{Body, Incoming};
use hyper_util::rt::{TokioIo, TokioTimer};
use tokio::io::{AsyncRead, AsyncWrite, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::sync::{oneshot, watch};
use tokio::task::JoinSet;

use crate::auth::{
    AuthConfig, AuthDecision, authorize_request, decode_hono_path, first_host_header,
    forbidden_network_response, has_upgrade_header, is_loopback_ip, joined_host_header,
};
use crate::body_limit::{ATTACHMENT_API_BODY_LIMIT_BYTES, resolve_api_body_limit};
use crate::boot_hold::{boot_hold_response, is_boot_hold_blocked_start_path};
use crate::config::{Config, HostMode};
use crate::http1::{
    BoxBody, MAX_HEADER_BYTES, boxed_response, drain_early_body, empty_boxed_response,
    empty_status_response, is_valid_http_host, parse_content_length_header,
    payload_too_large_response, read_bounded_body,
};
use crate::lock::DeskServerLock;
use crate::proxy::{
    ProxyForwardOpts, UpstreamTarget, WsUpgradeOpts, forward_request, forward_websocket_upgrade,
    is_websocket_upgrade, not_found_response,
};
use crate::routes_wave0::{
    HostRuntimeState, ResumeHandler, Wave0Context, command_resume_handler, json_error_opts,
    try_handle_wave0,
};
use crate::shadow_log::ShadowLogger;

const RESUME_SHUTDOWN_DELAY: Duration = Duration::from_millis(50);
const DRAIN_CONNECTIONS_TIMEOUT: Duration = Duration::from_secs(2);
pub const MAX_CONCURRENT_CONNECTIONS: usize = 512;

pub struct ServerState {
    pub config: Config,
    pub auth: AuthConfig,
    pub started_at: Instant,
    pub host_state: HostRuntimeState,
    pub upstream: Option<UpstreamTarget>,
    pub shadow_logger: Option<ShadowLogger>,
    pub resume_handler: Option<ResumeHandler>,
    pub lock: std::sync::Mutex<Option<DeskServerLock>>,
    pub shutdown_tx: watch::Sender<bool>,
    pub resume_deadline_tx: watch::Sender<Option<tokio::time::Instant>>,
}

impl ServerState {
    pub async fn from_config(
        config: Config,
        bound_port: u16,
        resume_handler: Option<ResumeHandler>,
    ) -> Result<Self, Box<dyn std::error::Error + Send + Sync>> {
        if config.legacy_upstream.is_some()
            && (config.resume_cmd.is_some() || resume_handler.is_some())
        {
            return Err(Box::new(
                crate::config::ConfigError::ResumeCmdWithLegacyUpstream,
            ));
        }
        let lock = Some(if config.legacy_upstream.is_some() {
            DeskServerLock::acquire_dedicated(&config.lock_home)?
        } else {
            DeskServerLock::acquire(&config.lock_home)?
        });
        let upstream = config
            .legacy_upstream
            .as_deref()
            .map(UpstreamTarget::parse)
            .transpose()?;
        let shadow_logger = match config.shadow_log.as_deref() {
            Some(path) => Some(ShadowLogger::open(path).await?),
            None => None,
        };
        let auth = AuthConfig::new(config.token.clone(), bound_port, &config.allowed_origins);
        let host_state = HostRuntimeState::new(config.host_mode);
        let effective_resume_handler =
            resume_handler.or_else(|| config.resume_cmd.clone().map(command_resume_handler));
        let (shutdown_tx, _) = watch::channel(false);
        let (resume_deadline_tx, _) = watch::channel(None);
        Ok(Self {
            config,
            auth,
            started_at: Instant::now(),
            host_state,
            upstream,
            shadow_logger,
            resume_handler: effective_resume_handler,
            lock: std::sync::Mutex::new(lock),
            shutdown_tx,
            resume_deadline_tx,
        })
    }

    pub fn release_lock(&self) {
        if let Ok(mut guard) = self.lock.lock()
            && let Some(mut lock) = guard.take()
        {
            lock.release();
        }
    }
}

pub struct RunningServer {
    pub local_addr: SocketAddr,
    state: Arc<ServerState>,
    shutdown_tx: Option<oneshot::Sender<()>>,
    task: tokio::task::JoinHandle<Result<(), std::io::Error>>,
}

impl RunningServer {
    pub fn port(&self) -> u16 {
        self.local_addr.port()
    }

    pub fn current_host_mode(&self) -> HostMode {
        self.state.host_state.current_mode()
    }

    pub fn url(&self) -> String {
        let ip = self.local_addr.ip();
        if ip.is_ipv6() {
            format!("http://[{ip}]:{}", self.local_addr.port())
        } else {
            format!("http://{ip}:{}", self.local_addr.port())
        }
    }

    pub async fn wait(self) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
        self.task.await??;
        Ok(())
    }

    pub async fn shutdown(mut self) {
        if let Some(tx) = self.shutdown_tx.take() {
            let _ = tx.send(());
        }
        let _ = self.task.await;
    }
}

pub async fn bind_listener(host: &str, port: u16) -> std::io::Result<TcpListener> {
    TcpListener::bind((host, port)).await
}

pub async fn spawn_server(
    config: Config,
    resume_handler: Option<ResumeHandler>,
) -> Result<RunningServer, Box<dyn std::error::Error + Send + Sync>> {
    let listener = bind_listener(&config.host, config.port).await?;
    let local_addr = listener.local_addr()?;
    let state =
        Arc::new(ServerState::from_config(config, local_addr.port(), resume_handler).await?);
    let server_state = Arc::clone(&state);
    let (shutdown_tx, shutdown_rx) = oneshot::channel();
    let task = tokio::spawn(async move {
        serve_with_shutdown(listener, server_state, async {
            let _ = shutdown_rx.await;
        })
        .await
    });
    Ok(RunningServer {
        local_addr,
        state,
        shutdown_tx: Some(shutdown_tx),
        task,
    })
}

pub struct ShutdownSignals {
    #[cfg(unix)]
    sigterm: tokio::signal::unix::Signal,
    #[cfg(unix)]
    sigint: tokio::signal::unix::Signal,
}

impl ShutdownSignals {
    pub fn register() -> std::io::Result<Self> {
        #[cfg(unix)]
        {
            Ok(Self {
                sigterm: tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())?,
                sigint: tokio::signal::unix::signal(tokio::signal::unix::SignalKind::interrupt())?,
            })
        }
        #[cfg(not(unix))]
        {
            Ok(Self {})
        }
    }

    pub async fn recv(&mut self) {
        #[cfg(unix)]
        {
            tokio::select! {
                _ = self.sigterm.recv() => {}
                _ = self.sigint.recv() => {}
            }
        }
        #[cfg(not(unix))]
        {
            let _ = tokio::signal::ctrl_c().await;
        }
    }
}

pub async fn serve_until_ctrl_c(
    listener: TcpListener,
    state: Arc<ServerState>,
) -> Result<(), std::io::Error> {
    let signals = ShutdownSignals::register()?;
    serve_with_signals(listener, state, signals).await
}

pub async fn serve_with_signals(
    listener: TcpListener,
    state: Arc<ServerState>,
    mut signals: ShutdownSignals,
) -> Result<(), std::io::Error> {
    serve_with_shutdown(listener, state, signals.recv()).await
}

async fn serve_with_shutdown<F>(
    listener: TcpListener,
    state: Arc<ServerState>,
    shutdown: F,
) -> Result<(), std::io::Error>
where
    F: Future<Output = ()>,
{
    serve_with_shutdown_limit(listener, state, MAX_CONCURRENT_CONNECTIONS, shutdown).await
}

pub async fn serve_with_shutdown_limit<F>(
    listener: TcpListener,
    state: Arc<ServerState>,
    max_connections: usize,
    shutdown: F,
) -> Result<(), std::io::Error>
where
    F: Future<Output = ()>,
{
    let mut shutdown_rx = state.shutdown_tx.subscribe();
    let mut resume_deadline_rx = state.resume_deadline_tx.subscribe();
    let mut resume_deadline = *resume_deadline_rx.borrow();
    let mut join_set = JoinSet::new();
    let conn_semaphore = Arc::new(tokio::sync::Semaphore::new(max_connections.max(1)));
    tokio::pin!(shutdown);
    loop {
        if *shutdown_rx.borrow() {
            break;
        }
        tokio::select! {
            _ = &mut shutdown => {
                let _ = state.shutdown_tx.send(true);
                break;
            }
            changed = shutdown_rx.changed() => {
                if changed.is_err() || *shutdown_rx.borrow() {
                    break;
                }
            }
            changed = resume_deadline_rx.changed() => {
                if changed.is_ok() && resume_deadline.is_none() {
                    resume_deadline = *resume_deadline_rx.borrow();
                }
            }
            _ = async {
                match resume_deadline {
                    Some(deadline) => tokio::time::sleep_until(deadline).await,
                    None => std::future::pending::<()>().await,
                }
            }, if resume_deadline.is_some() => {
                let _ = state.shutdown_tx.send(true);
                break;
            }
            Some(_) = join_set.join_next(), if !join_set.is_empty() => {}
            accepted = listener.accept() => {
                let (stream, peer_addr) = match accepted {
                    Ok(pair) => pair,
                    Err(_) => continue,
                };
                dispatch_accepted_stream(
                    stream,
                    peer_addr.ip(),
                    &state,
                    &conn_semaphore,
                    &mut join_set,
                );
            }
        }
    }
    let drain_res = tokio::time::timeout(DRAIN_CONNECTIONS_TIMEOUT, async {
        while join_set.join_next().await.is_some() {}
    })
    .await;
    if drain_res.is_err() {
        join_set.abort_all();
        while join_set.join_next().await.is_some() {}
    }
    state.release_lock();
    Ok(())
}

pub fn dispatch_accepted_stream<S: AsyncRead + AsyncWrite + Unpin + Send + 'static>(
    stream: S,
    peer_ip: IpAddr,
    state: &Arc<ServerState>,
    conn_semaphore: &Arc<tokio::sync::Semaphore>,
    join_set: &mut JoinSet<()>,
) {
    let Ok(permit) = conn_semaphore.clone().try_acquire_owned() else {
        drop(stream);
        return;
    };
    if !is_loopback_ip(peer_ip) {
        join_set.spawn(async move {
            let _permit = permit;
            write_forbidden_network_and_shutdown(stream).await;
        });
        return;
    }
    let conn_state = Arc::clone(state);
    let conn_shutdown = state.shutdown_tx.subscribe();
    join_set.spawn(async move {
        let _permit = permit;
        handle_connection(stream, peer_ip, conn_state, conn_shutdown).await;
    });
}

async fn write_raw_http_response<S: AsyncWrite + Unpin>(
    stream: &mut S,
    response: Response<Full<Bytes>>,
) -> std::io::Result<()> {
    let (parts, body) = response.into_parts();
    let body_bytes = body.into_inner().unwrap_or_default();
    let reason = parts.status.canonical_reason().unwrap_or("");
    let mut head = format!("HTTP/1.1 {} {reason}\r\n", parts.status.as_u16()).into_bytes();
    for (name, value) in &parts.headers {
        let lower = name.as_str().to_ascii_lowercase();
        if lower == "content-length" || lower == "transfer-encoding" || lower == "connection" {
            continue;
        }
        head.extend_from_slice(name.as_str().as_bytes());
        head.extend_from_slice(b": ");
        head.extend_from_slice(value.as_bytes());
        head.extend_from_slice(b"\r\n");
    }
    head.extend_from_slice(format!("content-length: {}\r\n", body_bytes.len()).as_bytes());
    head.extend_from_slice(b"connection: close\r\n\r\n");
    stream.write_all(&head).await?;
    if !body_bytes.is_empty() {
        stream.write_all(&body_bytes).await?;
    }
    stream.flush().await
}

async fn write_forbidden_network_and_shutdown<S: AsyncRead + AsyncWrite + Unpin>(mut stream: S) {
    let _ = tokio::time::timeout(
        Duration::from_secs(2),
        write_raw_http_response(&mut stream, forbidden_network_response()),
    )
    .await;
    let _ = stream.shutdown().await;
}

struct AuthParts {
    set_cookie: Option<String>,
    strip_query_token: bool,
    resolved_path: String,
    decoded_path: String,
    proxy_only: bool,
}

pub async fn handle_connection<S: AsyncRead + AsyncWrite + Unpin + Send + 'static>(
    stream: S,
    peer_ip: IpAddr,
    state: Arc<ServerState>,
    mut shutdown_rx: watch::Receiver<bool>,
) {
    if !is_loopback_ip(peer_ip) {
        write_forbidden_network_and_shutdown(stream).await;
        return;
    }

    let mut builder = hyper::server::conn::http1::Builder::new();
    builder
        .max_buf_size(MAX_HEADER_BYTES)
        .max_header_size(MAX_HEADER_BYTES)
        .preserve_header_case(true)
        .keep_alive(true)
        .timer(TokioTimer::new());

    let service =
        hyper::service::service_fn(move |req: Request<Incoming>| {
            let conn_state = Arc::clone(&state);
            let is_lifecycle = req.method() == Method::POST
                && matches!(
                    decode_hono_path(&crate::auth::resolve_pathname(req.uri().path())).as_str(),
                    "/api/host/resume" | "/api/shutdown"
                )
                && !is_websocket_upgrade(req.headers());
            if is_lifecycle {
                let (tx, rx) = oneshot::channel();
                tokio::spawn(async move {
                    let Ok(resp) = handle_http_request(req, peer_ip, conn_state).await;
                    let _ = tx.send(resp);
                });
                Box::pin(async move {
                    Ok::<_, Infallible>(rx.await.unwrap_or_else(|_| {
                        empty_status_response(StatusCode::INTERNAL_SERVER_ERROR)
                    }))
                })
                    as std::pin::Pin<
                        Box<dyn Future<Output = Result<Response<BoxBody>, Infallible>> + Send>,
                    >
            } else {
                Box::pin(handle_http_request(req, peer_ip, conn_state))
            }
        });
    let conn = builder
        .serve_connection(TokioIo::new(stream), service)
        .with_upgrades();
    tokio::pin!(conn);

    loop {
        if *shutdown_rx.borrow() {
            conn.as_mut().graceful_shutdown();
            break;
        }
        tokio::select! {
            res = &mut conn => {
                let _ = res;
                return;
            }
            changed = shutdown_rx.changed() => {
                if changed.is_err() || *shutdown_rx.borrow() {
                    conn.as_mut().graceful_shutdown();
                    break;
                }
            }
        }
    }
    let _ = (&mut conn).await;
}

fn has_valid_host_headers(parts: &http::request::Parts, is_ws_upgrade: bool) -> bool {
    if !parts.headers.contains_key(HOST) {
        return parts.version != Version::HTTP_11;
    }
    if is_ws_upgrade {
        return first_host_header(&parts.headers).is_some_and(|h| is_valid_http_host(&h));
    }
    parts.headers.get_all(HOST).iter().all(|val| {
        val.to_str()
            .ok()
            .map(|s| s.trim_matches(|c: char| matches!(c, ' ' | '\t' | '\r' | '\n')))
            .is_some_and(is_valid_http_host)
    })
}

fn with_close_header(mut resp: Response<BoxBody>) -> Response<BoxBody> {
    resp.headers_mut()
        .insert(CONNECTION, HeaderValue::from_static("close"));
    resp
}

fn finalize_local_response(resp: Response<Full<Bytes>>, is_head: bool) -> Response<BoxBody> {
    if is_head {
        empty_boxed_response(resp)
    } else {
        boxed_response(resp)
    }
}

fn ws_rejected_response(resp: Response<BoxBody>, is_head: bool) -> Response<BoxBody> {
    let mut out = empty_boxed_response(resp);
    if is_head {
        out.headers_mut()
            .insert(CONTENT_LENGTH, HeaderValue::from_static("0"));
    }
    with_close_header(out)
}

async fn handle_http_request(
    mut req: Request<Incoming>,
    peer_ip: IpAddr,
    state: Arc<ServerState>,
) -> Result<Response<BoxBody>, Infallible> {
    let is_ws_upgrade = is_websocket_upgrade(req.headers());
    let on_upgrade = is_ws_upgrade.then(|| hyper::upgrade::on(&mut req));
    let (parts, body) = req.into_parts();

    if !has_valid_host_headers(&parts, is_ws_upgrade) {
        return Ok(with_close_header(empty_status_response(
            StatusCode::BAD_REQUEST,
        )));
    }

    let raw_host = if is_ws_upgrade {
        first_host_header(&parts.headers)
    } else {
        joined_host_header(&parts.headers)
    };
    let csp_host = raw_host.as_deref();
    let is_head = parts.method == Method::HEAD;
    let skip_csp = has_upgrade_header(&parts);

    let auth_parts = match authorize_request(&parts, peer_ip, &state.auth, state.upstream.is_some())
    {
        AuthDecision::Allow {
            set_cookie,
            strip_query_token,
            resolved_path,
            decoded_path,
        } => AuthParts {
            set_cookie,
            strip_query_token,
            resolved_path,
            decoded_path,
            proxy_only: false,
        },
        AuthDecision::ProxyOnly {
            strip_query_token,
            resolved_path,
        } => AuthParts {
            set_cookie: None,
            strip_query_token,
            decoded_path: decode_hono_path(&resolved_path),
            resolved_path,
            proxy_only: true,
        },
        AuthDecision::Respond(resp) => {
            drain_early_body(&parts.headers, body).await;
            if is_ws_upgrade {
                return Ok(ws_rejected_response(boxed_response(resp), is_head));
            }
            return Ok(finalize_local_response(resp, is_head));
        }
    };

    let max_body_bytes = if auth_parts.proxy_only && state.upstream.is_some() {
        ATTACHMENT_API_BODY_LIMIT_BYTES
    } else if auth_parts.decoded_path == "/api" || auth_parts.decoded_path.starts_with("/api/") {
        resolve_api_body_limit(&parts.method, &auth_parts.resolved_path)
    } else {
        ATTACHMENT_API_BODY_LIMIT_BYTES
    };

    let ignore_get_head_body_limit =
        matches!(parts.method, Method::GET | Method::HEAD) && !is_ws_upgrade;
    if !ignore_get_head_body_limit {
        let cl_over = parse_content_length_header(&parts.headers)
            .is_some_and(|cl| cl > max_body_bytes)
            || body
                .size_hint()
                .exact()
                .is_some_and(|exact| exact > max_body_bytes as u64);
        if cl_over {
            drain_early_body(&parts.headers, body).await;
            let err_resp = payload_too_large_response(max_body_bytes, csp_host, skip_csp);
            if is_ws_upgrade {
                return Ok(ws_rejected_response(err_resp, is_head));
            }
            return Ok(if is_head {
                empty_boxed_response(err_resp)
            } else {
                err_resp
            });
        }
    }

    if !is_ws_upgrade
        && is_boot_hold_blocked(
            &state,
            &parts.method,
            &auth_parts.decoded_path,
            auth_parts.proxy_only,
        )
        && (parts.headers.contains_key(CONTENT_LENGTH) || body.is_end_stream())
    {
        if let Some(logger) = &state.shadow_logger {
            logger
                .log_request(parts.method.as_str(), &parts.uri, &parts.headers, &[])
                .await;
        }
        return Ok(boxed_response(attach_cookie(
            boot_hold_response(csp_host, skip_csp),
            auth_parts.set_cookie,
        )));
    }

    let is_resume_call = !is_ws_upgrade
        && parts.method == Method::POST
        && auth_parts.decoded_path == "/api/host/resume";
    let is_shutdown_call = !is_ws_upgrade
        && state.upstream.is_some()
        && parts.method == Method::POST
        && auth_parts.decoded_path == "/api/shutdown";

    if is_resume_call || is_shutdown_call {
        let (tx, rx) = oneshot::channel();
        let bg_state = Arc::clone(&state);
        tokio::spawn(async move {
            let csp_host_ref = raw_host.as_deref();
            let body_bytes = match read_bounded_body(
                &parts.headers,
                body,
                max_body_bytes,
                csp_host_ref,
                skip_csp,
            )
            .await
            {
                Ok(bytes) => bytes,
                Err(err_resp) => {
                    let _ = tx.send(*err_resp);
                    return;
                }
            };
            if !auth_parts.proxy_only
                && let Some(logger) = &bg_state.shadow_logger
            {
                logger
                    .log_request(
                        parts.method.as_str(),
                        &parts.uri,
                        &parts.headers,
                        &body_bytes,
                    )
                    .await;
            }
            let args = OwnedDispatchArgs {
                parts,
                body_bytes,
                decoded_path: auth_parts.decoded_path,
                set_cookie: auth_parts.set_cookie,
                strip_query_token: auth_parts.strip_query_token,
                proxy_only: auth_parts.proxy_only,
                csp_host: raw_host,
                skip_csp,
                is_resume_call,
                is_shutdown_call,
            };
            let resp = dispatch_and_apply_lifecycle(args, &bg_state).await;
            let _ = tx.send(resp);
        });
        return Ok(rx
            .await
            .unwrap_or_else(|_| empty_status_response(StatusCode::INTERNAL_SERVER_ERROR)));
    }

    let body_bytes = if is_ws_upgrade {
        match read_bounded_body(&parts.headers, body, max_body_bytes, csp_host, skip_csp).await {
            Ok(bytes) => bytes,
            Err(err_resp) => return Ok(ws_rejected_response(*err_resp, is_head)),
        }
    } else if ignore_get_head_body_limit {
        let skip_body_read = state.upstream.is_none()
            || (!auth_parts.proxy_only
                && is_native_wave0_path(&parts.method, &auth_parts.decoded_path));
        if skip_body_read || body.is_end_stream() {
            Bytes::new()
        } else if parts.headers.contains_key(TRANSFER_ENCODING)
            || parse_content_length_header(&parts.headers).is_some_and(|cl| cl <= max_body_bytes)
        {
            match read_bounded_body(&parts.headers, body, max_body_bytes, csp_host, skip_csp).await
            {
                Ok(bytes) => bytes,
                Err(_) => Bytes::new(),
            }
        } else {
            Bytes::new()
        }
    } else {
        match read_bounded_body(&parts.headers, body, max_body_bytes, csp_host, skip_csp).await {
            Ok(bytes) => bytes,
            Err(err_resp) => return Ok(*err_resp),
        }
    };

    if is_ws_upgrade {
        if !auth_parts.proxy_only
            && let Some(logger) = &state.shadow_logger
        {
            logger
                .log_request(
                    parts.method.as_str(),
                    &parts.uri,
                    &parts.headers,
                    &body_bytes,
                )
                .await;
        }
        if let Some(upstream) = &state.upstream {
            return Ok(forward_websocket_upgrade(
                upstream,
                &parts,
                body_bytes,
                on_upgrade,
                WsUpgradeOpts {
                    rust_port: state.auth.port,
                    csp_host,
                    strip_token: auth_parts.strip_query_token,
                    rust_set_cookie: auth_parts.set_cookie.as_deref(),
                },
            )
            .await);
        }
        let resp = boxed_response(attach_cookie(
            not_found_response(csp_host, skip_csp),
            auth_parts.set_cookie,
        ));
        return Ok(ws_rejected_response(resp, is_head));
    }

    if !auth_parts.proxy_only
        && let Some(logger) = &state.shadow_logger
    {
        logger
            .log_request(
                parts.method.as_str(),
                &parts.uri,
                &parts.headers,
                &body_bytes,
            )
            .await;
    }

    let args = OwnedDispatchArgs {
        parts,
        body_bytes,
        decoded_path: auth_parts.decoded_path,
        set_cookie: auth_parts.set_cookie,
        strip_query_token: auth_parts.strip_query_token,
        proxy_only: auth_parts.proxy_only,
        csp_host: raw_host,
        skip_csp,
        is_resume_call: false,
        is_shutdown_call: false,
    };

    Ok(dispatch_and_apply_lifecycle(args, &state).await)
}

struct OwnedDispatchArgs {
    parts: http::request::Parts,
    body_bytes: Bytes,
    decoded_path: String,
    set_cookie: Option<String>,
    strip_query_token: bool,
    proxy_only: bool,
    csp_host: Option<String>,
    skip_csp: bool,
    is_resume_call: bool,
    is_shutdown_call: bool,
}

async fn dispatch_and_apply_lifecycle(
    args: OwnedDispatchArgs,
    state: &ServerState,
) -> Response<BoxBody> {
    let is_resume_call = args.is_resume_call;
    let is_shutdown_call = args.is_shutdown_call;
    let resp = dispatch_authenticated(args, state).await;
    let status_is_ok = resp.status() == StatusCode::OK;
    let resume_succeeded = is_resume_call && status_is_ok;
    let shutdown_triggered = resume_succeeded || (is_shutdown_call && status_is_ok);
    if resume_succeeded && state.upstream.is_some() {
        state.host_state.mark_resumed(HostMode::Normal);
    }
    if shutdown_triggered {
        let _ = state.resume_deadline_tx.send_if_modified(|current| {
            if current.is_some() {
                false
            } else {
                *current = Some(tokio::time::Instant::now() + RESUME_SHUTDOWN_DELAY);
                true
            }
        });
        return with_close_header(resp);
    }
    resp
}

fn is_boot_hold_blocked(
    state: &ServerState,
    method: &Method,
    decoded_path: &str,
    proxy_only: bool,
) -> bool {
    !proxy_only
        && state.host_state.current_mode() == HostMode::BootHold
        && decoded_path.starts_with("/api/")
        && is_boot_hold_blocked_start_path(method.as_str(), decoded_path)
}

fn is_native_wave0_path(method: &Method, decoded_path: &str) -> bool {
    matches!(*method, Method::GET | Method::HEAD)
        && matches!(decoded_path, "/api/health" | "/api/host/status")
}

async fn dispatch_authenticated(args: OwnedDispatchArgs, state: &ServerState) -> Response<BoxBody> {
    let OwnedDispatchArgs {
        parts,
        body_bytes,
        decoded_path,
        set_cookie,
        strip_query_token,
        proxy_only,
        csp_host,
        skip_csp,
        ..
    } = args;
    let csp_host_ref = csp_host.as_deref();

    if is_boot_hold_blocked(state, &parts.method, &decoded_path, proxy_only) {
        return boxed_response(attach_cookie(
            boot_hold_response(csp_host_ref, skip_csp),
            set_cookie,
        ));
    }

    let wave0_ctx = Wave0Context {
        version: &state.config.version,
        started_at: state.started_at,
        instance_id: &state.config.instance_id,
        host_state: &state.host_state,
        headless_host: state.config.headless_host,
        resume_handler: state.resume_handler.as_ref(),
        csp_host: csp_host_ref,
        skip_csp,
        proxy_only,
        has_upstream: state.upstream.is_some(),
    };
    if let Some(resp) = try_handle_wave0(&parts.method, &decoded_path, &wave0_ctx).await {
        return finalize_local_response(
            attach_cookie(resp, set_cookie),
            parts.method == Method::HEAD,
        );
    }

    match &state.upstream {
        Some(upstream) => {
            let dedup_set_cookie = set_cookie.is_some();
            let reconstructed = Request::from_parts(parts, body_bytes);
            let resp = forward_request(
                upstream,
                reconstructed,
                ProxyForwardOpts {
                    rust_port: state.auth.port,
                    csp_host: csp_host_ref,
                    skip_csp,
                    strip_token: strip_query_token,
                    dedup_set_cookie,
                },
            )
            .await;
            attach_cookie(resp, set_cookie)
        }
        None if proxy_only => finalize_local_response(
            json_error_opts(
                StatusCode::UNAUTHORIZED,
                "unauthorized",
                "Missing or invalid token",
                csp_host_ref,
                skip_csp,
            ),
            parts.method == Method::HEAD,
        ),
        None => finalize_local_response(
            attach_cookie(not_found_response(csp_host_ref, skip_csp), set_cookie),
            parts.method == Method::HEAD,
        ),
    }
}

fn attach_cookie<B>(mut response: Response<B>, set_cookie: Option<String>) -> Response<B> {
    if let Some(cookie) = set_cookie
        && let Ok(val) = HeaderValue::from_str(&cookie)
    {
        response.headers_mut().append(SET_COOKIE, val);
    }
    response
}
