use std::future::Future;
use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;
use std::time::{Duration, Instant};

use bytes::Bytes;
use http::header::SET_COOKIE;
use http::{HeaderValue, Method, Request, StatusCode, Version};
use http_body_util::Full;
use hyper::Response;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::sync::{oneshot, watch};
use tokio::task::JoinSet;

use crate::auth::{
    AuthConfig, AuthDecision, authorize_request, decode_hono_path, forbidden_network_response,
    has_upgrade_header, is_loopback_ip, with_csp_header,
};
use crate::body_limit::{ATTACHMENT_API_BODY_LIMIT_BYTES, resolve_api_body_limit};
use crate::boot_hold::{boot_hold_response, is_boot_hold_blocked_start_path};
use crate::config::{Config, HostMode};
use crate::http1::{
    BodyDrainState, BodyFraming, BodyReadCtx, MAX_HEADER_BYTES, drain_pending_get_head_body,
    finish_early_response, read_http1_body_with_discard, read_http1_head, write_buffered_response,
    write_streamed_response,
};
use crate::lock::DeskServerLock;
use crate::proxy::{
    ProxyForwardOpts, ProxyOutcome, UpstreamTarget, WsUpgradeOpts, forward_request_with_cancel,
    forward_websocket_upgrade, is_websocket_upgrade, not_found_response,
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

async fn write_forbidden_network_and_shutdown<S: AsyncRead + AsyncWrite + Unpin>(mut stream: S) {
    let _ = tokio::time::timeout(
        Duration::from_secs(2),
        write_buffered_response(
            &mut stream,
            forbidden_network_response(),
            false,
            false,
            Version::HTTP_11,
        ),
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

pub async fn handle_connection<S: AsyncRead + AsyncWrite + Unpin + Send>(
    mut stream: S,
    peer_ip: IpAddr,
    state: Arc<ServerState>,
    mut shutdown_rx: watch::Receiver<bool>,
) {
    if !is_loopback_ip(peer_ip) {
        write_forbidden_network_and_shutdown(stream).await;
        return;
    }
    let mut buf = Vec::with_capacity(4096);
    let mut is_keepalive_reuse = false;
    loop {
        let head = match read_http1_head(
            &mut stream,
            &mut buf,
            is_keepalive_reuse,
            &mut shutdown_rx,
        )
        .await
        {
            Ok(Some(parsed)) => parsed,
            Ok(None) => break,
            Err(head_err) => {
                let resp = if head_err.skip_csp {
                    head_err.response
                } else {
                    with_csp_header(head_err.response, None)
                };
                let _ = write_buffered_response(&mut stream, resp, false, false, Version::HTTP_11)
                    .await;
                break;
            }
        };

        let is_ws_upgrade = is_websocket_upgrade(&head.parts.headers);
        let raw_host = if is_ws_upgrade {
            crate::auth::first_host_header(&head.parts.headers)
        } else {
            crate::auth::joined_host_header(&head.parts.headers)
        };
        let csp_host = raw_host.as_deref();
        let req_version = head.parts.version;
        let is_head = head.parts.method == Method::HEAD;
        let skip_csp = has_upgrade_header(&head.parts);

        let auth_parts =
            match authorize_request(&head.parts, peer_ip, &state.auth, state.upstream.is_some()) {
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
                    let resp = if is_ws_upgrade {
                        resp.map(|_| Full::new(Bytes::new()))
                    } else {
                        resp
                    };
                    let _ = write_buffered_response(
                        &mut stream,
                        resp,
                        is_head && !is_ws_upgrade,
                        false,
                        req_version,
                    )
                    .await;
                    finish_early_response(&mut stream).await;
                    break;
                }
            };

        let max_body_bytes = if auth_parts.proxy_only && state.upstream.is_some() {
            ATTACHMENT_API_BODY_LIMIT_BYTES
        } else if auth_parts.decoded_path == "/api" || auth_parts.decoded_path.starts_with("/api/")
        {
            resolve_api_body_limit(&head.parts.method, &auth_parts.resolved_path)
        } else {
            ATTACHMENT_API_BODY_LIMIT_BYTES
        };
        let boot_hold_immediate_len = match head.framing {
            BodyFraming::Empty => Some(0),
            BodyFraming::ContentLength(len) if len <= max_body_bytes => Some(len),
            _ => None,
        };
        if !is_ws_upgrade
            && is_boot_hold_blocked(
                &state,
                &head.parts.method,
                &auth_parts.decoded_path,
                auth_parts.proxy_only,
            )
            && let Some(cl_len) = boot_hold_immediate_len
        {
            let (drained_body, keep_alive, needs_early_finish) = if cl_len == 0 {
                (Vec::new(), head.keep_alive, false)
            } else if buf.len() >= cl_len {
                let drained: Vec<u8> = buf.drain(..cl_len).collect();
                (drained, head.keep_alive, false)
            } else {
                (Vec::new(), false, true)
            };
            if let Some(logger) = &state.shadow_logger {
                logger
                    .log_request(
                        head.parts.method.as_str(),
                        &head.parts.uri,
                        &head.parts.headers,
                        &drained_body,
                    )
                    .await;
            }
            let resp = attach_cookie(
                boot_hold_response(csp_host, skip_csp),
                auth_parts.set_cookie,
            );
            let ok = write_buffered_response(&mut stream, resp, is_head, keep_alive, req_version)
                .await
                .is_ok();
            if needs_early_finish {
                finish_early_response(&mut stream).await;
                break;
            }
            if !ok || !keep_alive {
                break;
            }
            is_keepalive_reuse = true;
            continue;
        }
        let immediate_chunked_get_head = state.upstream.is_none()
            || (!auth_parts.proxy_only
                && is_native_wave0_path(&head.parts.method, &auth_parts.decoded_path));
        let (body_bytes, drain_state) = match read_http1_body_with_discard(
            &mut stream,
            &mut buf,
            &head.parts,
            head.framing,
            max_body_bytes,
            BodyReadCtx {
                csp_host,
                skip_csp,
                immediate_chunked_get_head,
            },
        )
        .await
        {
            Ok(res) => res,
            Err(err_resp) => {
                let err_resp = if is_ws_upgrade {
                    err_resp.map(|_| Full::new(Bytes::new()))
                } else {
                    err_resp
                };
                let _ = write_buffered_response(
                    &mut stream,
                    err_resp,
                    is_head && !is_ws_upgrade,
                    false,
                    req_version,
                )
                .await;
                finish_early_response(&mut stream).await;
                break;
            }
        };

        if is_ws_upgrade {
            if !auth_parts.proxy_only
                && let Some(logger) = &state.shadow_logger
            {
                logger
                    .log_request(
                        head.parts.method.as_str(),
                        &head.parts.uri,
                        &head.parts.headers,
                        &body_bytes,
                    )
                    .await;
            }
            if let Some(upstream) = &state.upstream {
                forward_websocket_upgrade(
                    upstream,
                    &head.parts,
                    stream,
                    &body_bytes,
                    &buf,
                    WsUpgradeOpts {
                        rust_port: state.auth.port,
                        csp_host,
                        strip_token: auth_parts.strip_query_token,
                        rust_set_cookie: auth_parts.set_cookie.as_deref(),
                    },
                )
                .await;
            } else {
                let resp = attach_cookie(
                    not_found_response(csp_host, skip_csp),
                    auth_parts.set_cookie,
                )
                .map(|_| Full::new(Bytes::new()));
                let _ = write_buffered_response(&mut stream, resp, false, false, req_version).await;
            }
            break;
        }

        if !auth_parts.proxy_only
            && let Some(logger) = &state.shadow_logger
        {
            logger
                .log_request(
                    head.parts.method.as_str(),
                    &head.parts.uri,
                    &head.parts.headers,
                    &body_bytes,
                )
                .await;
        }

        let is_resume_call =
            head.parts.method == Method::POST && auth_parts.decoded_path == "/api/host/resume";
        let is_shutdown_call = state.upstream.is_some()
            && head.parts.method == Method::POST
            && auth_parts.decoded_path == "/api/shutdown";

        let outcome = dispatch_authenticated(
            DispatchArgs {
                parts: head.parts,
                body_bytes,
                use_chunked: head.framing == crate::http1::BodyFraming::Chunked,
                decoded_path: &auth_parts.decoded_path,
                set_cookie: auth_parts.set_cookie,
                strip_query_token: auth_parts.strip_query_token,
                proxy_only: auth_parts.proxy_only,
                csp_host,
                skip_csp,
                cancel_on_disconnect: !(is_resume_call || is_shutdown_call),
                client_stream: &mut stream,
                read_buf: &mut buf,
            },
            &state,
        )
        .await;

        let status_is_ok = match &outcome {
            ProxyOutcome::Buffered(r) => r.status() == StatusCode::OK,
            ProxyOutcome::Streamed { response, .. } => response.status() == StatusCode::OK,
            ProxyOutcome::ClientDisconnected => false,
        };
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
        }
        let body_discarded = matches!(drain_state, BodyDrainState::Discarded);
        let conn_keep_alive = head.keep_alive && !shutdown_triggered && !body_discarded;

        let write_outcome = match outcome {
            ProxyOutcome::Buffered(resp) => {
                write_buffered_response(&mut stream, resp, is_head, conn_keep_alive, req_version)
                    .await
                    .map(|()| conn_keep_alive)
            }
            ProxyOutcome::Streamed {
                response,
                upstream_conn,
            } => {
                write_streamed_response(
                    &mut stream,
                    &mut buf,
                    response,
                    upstream_conn,
                    is_head,
                    conn_keep_alive,
                    req_version,
                )
                .await
            }
            ProxyOutcome::ClientDisconnected => break,
        };
        if shutdown_triggered {
            if write_outcome.is_ok() {
                let _ = stream.flush().await;
                let _ = stream.shutdown().await;
            }
            break;
        }
        let Ok(keep_alive) = write_outcome else {
            break;
        };
        if body_discarded
            || (!keep_alive
                && matches!(
                    drain_state,
                    BodyDrainState::PendingContentLength(_) | BodyDrainState::PendingChunked(_)
                ))
        {
            finish_early_response(&mut stream).await;
        }
        if !keep_alive {
            break;
        }
        if !drain_pending_get_head_body(&mut stream, &mut buf, drain_state, &mut shutdown_rx).await
        {
            break;
        }
        is_keepalive_reuse = true;
    }
}

async fn wait_client_disconnect<S: AsyncRead + Unpin>(stream: &mut S, buf: &mut Vec<u8>) {
    let mut probe = [0u8; 512];
    while buf.len() < MAX_HEADER_BYTES {
        let max_read = MAX_HEADER_BYTES.saturating_sub(buf.len()).min(probe.len());
        match stream.read(&mut probe[..max_read]).await {
            Ok(0) | Err(_) => return,
            Ok(n) => buf.extend_from_slice(&probe[..n]),
        }
    }
    std::future::pending::<()>().await;
}

struct DispatchArgs<'a, S> {
    parts: http::request::Parts,
    body_bytes: Bytes,
    use_chunked: bool,
    decoded_path: &'a str,
    set_cookie: Option<String>,
    strip_query_token: bool,
    proxy_only: bool,
    csp_host: Option<&'a str>,
    skip_csp: bool,
    cancel_on_disconnect: bool,
    client_stream: &'a mut S,
    read_buf: &'a mut Vec<u8>,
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

async fn dispatch_authenticated<S: AsyncRead + Unpin + Send>(
    args: DispatchArgs<'_, S>,
    state: &ServerState,
) -> ProxyOutcome {
    let DispatchArgs {
        parts,
        body_bytes,
        use_chunked,
        decoded_path,
        set_cookie,
        strip_query_token,
        proxy_only,
        csp_host,
        skip_csp,
        cancel_on_disconnect,
        client_stream,
        read_buf,
    } = args;

    if is_boot_hold_blocked(state, &parts.method, decoded_path, proxy_only) {
        return ProxyOutcome::Buffered(attach_cookie(
            boot_hold_response(csp_host, skip_csp),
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
        csp_host,
        skip_csp,
        proxy_only,
        has_upstream: state.upstream.is_some(),
    };
    if let Some(resp) = try_handle_wave0(&parts.method, decoded_path, &wave0_ctx).await {
        return ProxyOutcome::Buffered(attach_cookie(resp, set_cookie));
    }

    match &state.upstream {
        Some(upstream) => {
            let dedup_set_cookie = set_cookie.is_some();
            let reconstructed = Request::from_parts(parts, body_bytes);
            let cancel = async {
                if cancel_on_disconnect {
                    wait_client_disconnect(client_stream, read_buf).await;
                } else {
                    std::future::pending::<()>().await;
                }
            };
            let outcome = forward_request_with_cancel(
                upstream,
                reconstructed,
                ProxyForwardOpts {
                    rust_port: state.auth.port,
                    csp_host,
                    skip_csp,
                    strip_token: strip_query_token,
                    dedup_set_cookie,
                    use_chunked,
                },
                cancel,
            )
            .await;
            match outcome {
                ProxyOutcome::Buffered(resp) => {
                    ProxyOutcome::Buffered(attach_cookie(resp, set_cookie))
                }
                ProxyOutcome::Streamed {
                    response,
                    upstream_conn,
                } => ProxyOutcome::Streamed {
                    response: attach_cookie(response, set_cookie),
                    upstream_conn,
                },
                ProxyOutcome::ClientDisconnected => ProxyOutcome::ClientDisconnected,
            }
        }
        None if proxy_only => ProxyOutcome::Buffered(json_error_opts(
            StatusCode::UNAUTHORIZED,
            "unauthorized",
            "Missing or invalid token",
            csp_host,
            skip_csp,
        )),
        None => ProxyOutcome::Buffered(attach_cookie(
            not_found_response(csp_host, skip_csp),
            set_cookie,
        )),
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
