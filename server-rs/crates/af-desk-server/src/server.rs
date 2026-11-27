use std::collections::BTreeMap;
use std::future::Future;
use std::net::SocketAddr;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

use bytes::Bytes;
use http::header::{CONNECTION, CONTENT_LENGTH, SET_COOKIE, TRANSFER_ENCODING};
use http::{HeaderMap, HeaderName, HeaderValue, Method, Request, StatusCode, Version};
use http_body_util::Full;
use hyper::Response;
use serde::Serialize;
use tokio::fs::OpenOptions;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{Mutex, oneshot};

use crate::auth::{AuthConfig, AuthDecision, authorize_request};
use crate::boot_hold::{boot_hold_response, is_boot_hold_blocked_start_path};
use crate::config::Config;
use crate::proxy::{UpstreamTarget, forward_request, not_found_response};
use crate::routes_wave0::{ResumeHandler, Wave0Context, json_error, try_handle_wave0};

const MAX_HEADER_BYTES: usize = 64 * 1024;
const MAX_BODY_BYTES: usize = 16 * 1024 * 1024;

const REDACTED_HEADERS: &[&str] = &[
    "authorization",
    "cookie",
    "set-cookie",
    "x-api-key",
    "proxy-authorization",
];

#[derive(Debug, Serialize)]
struct ShadowLogRecord {
    id: String,
    method: String,
    path: String,
    headers: BTreeMap<String, String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    body: Option<String>,
}

pub struct ShadowLogger {
    file: Mutex<tokio::fs::File>,
    seq: AtomicU64,
}

impl ShadowLogger {
    pub async fn open(path: &Path) -> std::io::Result<Self> {
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            tokio::fs::create_dir_all(parent).await?;
        }
        let file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
            .await?;
        Ok(Self {
            file: Mutex::new(file),
            seq: AtomicU64::new(1),
        })
    }

    pub async fn log_request(
        &self,
        method: &str,
        uri: &http::Uri,
        headers: &HeaderMap,
        body: &[u8],
    ) {
        let id_num = self.seq.fetch_add(1, Ordering::Relaxed);
        let record = ShadowLogRecord {
            id: format!("req-{id_num:06}"),
            method: method.to_string(),
            path: redact_uri_path(uri),
            headers: redact_headers(headers),
            body: if body.is_empty() {
                None
            } else {
                Some(String::from_utf8_lossy(body).into_owned())
            },
        };
        let Ok(mut line) = serde_json::to_string(&record) else {
            return;
        };
        line.push('\n');
        let mut guard = self.file.lock().await;
        let _ = guard.write_all(line.as_bytes()).await;
        let _ = guard.flush().await;
    }
}

pub fn redact_headers(headers: &HeaderMap) -> BTreeMap<String, String> {
    let mut map = BTreeMap::new();
    for (name, value) in headers {
        let lower = name.as_str().to_ascii_lowercase();
        let val = if REDACTED_HEADERS.contains(&lower.as_str()) {
            "[REDACTED]".to_string()
        } else {
            value.to_str().unwrap_or("").to_string()
        };
        map.insert(lower, val);
    }
    map
}

fn redact_uri_path(uri: &http::Uri) -> String {
    let path = uri.path();
    let Some(query) = uri.query() else {
        return path.to_string();
    };
    let redacted_pairs: Vec<String> = query
        .split('&')
        .map(|pair| {
            if let Some((k, _)) = pair.split_once('=')
                && k == "token"
            {
                return "token=[REDACTED]".to_string();
            }
            pair.to_string()
        })
        .collect();
    format!("{path}?{}", redacted_pairs.join("&"))
}

pub struct ServerState {
    pub config: Config,
    pub auth: AuthConfig,
    pub started_at: Instant,
    pub upstream: Option<UpstreamTarget>,
    pub shadow_logger: Option<ShadowLogger>,
    pub resume_handler: Option<ResumeHandler>,
}

impl ServerState {
    pub async fn from_config(
        config: Config,
        bound_port: u16,
        resume_handler: Option<ResumeHandler>,
    ) -> Result<Self, Box<dyn std::error::Error + Send + Sync>> {
        let upstream = config
            .legacy_upstream
            .as_deref()
            .map(UpstreamTarget::parse)
            .transpose()?;
        let shadow_logger = match config.shadow_log.as_deref() {
            Some(path) => Some(ShadowLogger::open(path).await?),
            None => None,
        };
        let auth = AuthConfig::new(config.token.clone(), bound_port);
        Ok(Self {
            config,
            auth,
            started_at: Instant::now(),
            upstream,
            shadow_logger,
            resume_handler,
        })
    }
}

pub struct RunningServer {
    pub local_addr: SocketAddr,
    shutdown_tx: Option<oneshot::Sender<()>>,
    task: tokio::task::JoinHandle<()>,
}

impl RunningServer {
    pub fn port(&self) -> u16 {
        self.local_addr.port()
    }

    pub fn url(&self) -> String {
        let ip = self.local_addr.ip();
        if ip.is_ipv6() {
            format!("http://[{ip}]:{}", self.local_addr.port())
        } else {
            format!("http://{ip}:{}", self.local_addr.port())
        }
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
    let (shutdown_tx, shutdown_rx) = oneshot::channel();
    let task = tokio::spawn(async move {
        let _ = serve_with_shutdown(listener, state, async {
            let _ = shutdown_rx.await;
        })
        .await;
    });
    Ok(RunningServer {
        local_addr,
        shutdown_tx: Some(shutdown_tx),
        task,
    })
}

pub async fn serve_until_ctrl_c(
    listener: TcpListener,
    state: Arc<ServerState>,
) -> Result<(), std::io::Error> {
    serve_with_shutdown(listener, state, async {
        let _ = tokio::signal::ctrl_c().await;
    })
    .await
}

async fn serve_with_shutdown<F>(
    listener: TcpListener,
    state: Arc<ServerState>,
    shutdown: F,
) -> Result<(), std::io::Error>
where
    F: Future<Output = ()>,
{
    tokio::pin!(shutdown);
    loop {
        tokio::select! {
            _ = &mut shutdown => {
                break;
            }
            accepted = listener.accept() => {
                let (stream, _) = match accepted {
                    Ok(pair) => pair,
                    Err(_) => continue,
                };
                let conn_state = Arc::clone(&state);
                tokio::spawn(async move {
                    serve_http1_connection(stream, move |req| {
                        let st = Arc::clone(&conn_state);
                        async move { handle_request(req, st).await }
                    })
                    .await;
                });
            }
        }
    }
    Ok(())
}

pub async fn serve_http1_connection<H, Fut>(mut stream: TcpStream, handler: H)
where
    H: Fn(Request<Full<Bytes>>) -> Fut + Send + Sync,
    Fut: Future<Output = Response<Full<Bytes>>> + Send,
{
    let mut read_buf: Vec<u8> = Vec::with_capacity(4096);
    loop {
        let parsed = match read_http1_request(&mut stream, &mut read_buf).await {
            Ok(Some(req)) => req,
            Ok(None) => break,
            Err(err_resp) => {
                let _ = write_http1_response(&mut stream, err_resp, false, false).await;
                break;
            }
        };

        let is_head = parsed.request.method() == Method::HEAD;
        let keep_alive = parsed.keep_alive;
        let response = handler(parsed.request).await;
        if write_http1_response(&mut stream, response, is_head, keep_alive)
            .await
            .is_err()
        {
            break;
        }
        if !keep_alive {
            break;
        }
    }
}

struct ParsedHttp1Request {
    request: Request<Full<Bytes>>,
    keep_alive: bool,
}

async fn read_http1_request(
    stream: &mut TcpStream,
    buf: &mut Vec<u8>,
) -> Result<Option<ParsedHttp1Request>, Response<Full<Bytes>>> {
    let (head_len, method_str, uri_str, minor_version, header_pairs) = loop {
        let mut headers = [httparse::EMPTY_HEADER; 64];
        let mut req = httparse::Request::new(&mut headers);
        match req.parse(buf) {
            Ok(httparse::Status::Complete(len)) => {
                let Some(method) = req.method else {
                    return Err(json_error(StatusCode::BAD_REQUEST, "bad_request", "Missing HTTP method"));
                };
                let Some(path) = req.path else {
                    return Err(json_error(StatusCode::BAD_REQUEST, "bad_request", "Missing HTTP path"));
                };
                let minor = req.version.unwrap_or(1);
                let mut pairs = Vec::with_capacity(req.headers.len());
                for h in req.headers {
                    pairs.push((h.name.to_string(), h.value.to_vec()));
                }
                break (len, method.to_string(), path.to_string(), minor, pairs);
            }
            Ok(httparse::Status::Partial) => {
                if buf.len() >= MAX_HEADER_BYTES {
                    return Err(json_error(
                        StatusCode::REQUEST_HEADER_FIELDS_TOO_LARGE,
                        "bad_request",
                        "HTTP headers exceed maximum size",
                    ));
                }
                let mut chunk = [0u8; 4096];
                let n = stream.read(&mut chunk).await.map_err(|_| {
                    json_error(StatusCode::BAD_REQUEST, "bad_request", "Socket read failed")
                })?;
                if n == 0 {
                    if buf.is_empty() {
                        return Ok(None);
                    }
                    return Err(json_error(
                        StatusCode::BAD_REQUEST,
                        "bad_request",
                        "Unexpected EOF while reading HTTP headers",
                    ));
                }
                buf.extend_from_slice(&chunk[..n]);
            }
            Err(_) => {
                return Err(json_error(
                    StatusCode::BAD_REQUEST,
                    "bad_request",
                    "Malformed HTTP request",
                ));
            }
        }
    };

    buf.drain(..head_len);

    let mut header_map = HeaderMap::new();
    for (name, val) in header_pairs {
        let Ok(h_name) = HeaderName::from_bytes(name.as_bytes()) else {
            return Err(json_error(
                StatusCode::BAD_REQUEST,
                "bad_request",
                "Invalid HTTP header name",
            ));
        };
        let Ok(h_val) = HeaderValue::from_bytes(&val) else {
            return Err(json_error(
                StatusCode::BAD_REQUEST,
                "bad_request",
                "Invalid HTTP header value",
            ));
        };
        header_map.append(h_name, h_val);
    }

    let keep_alive = determine_keep_alive(minor_version, &header_map);
    let body_bytes = read_request_body(stream, buf, &header_map).await?;

    let method = Method::from_bytes(method_str.as_bytes())
        .map_err(|_| json_error(StatusCode::BAD_REQUEST, "bad_request", "Invalid HTTP method"))?;
    let uri: http::Uri = uri_str
        .parse()
        .map_err(|_| json_error(StatusCode::BAD_REQUEST, "bad_request", "Invalid request URI"))?;

    let mut builder = Request::builder().method(method).uri(uri).version(
        if minor_version == 0 {
            Version::HTTP_10
        } else {
            Version::HTTP_11
        },
    );
    if let Some(headers_mut) = builder.headers_mut() {
        *headers_mut = header_map;
    }
    let request = builder
        .body(Full::new(body_bytes))
        .map_err(|_| json_error(StatusCode::BAD_REQUEST, "bad_request", "Failed to build request"))?;

    Ok(Some(ParsedHttp1Request {
        request,
        keep_alive,
    }))
}

fn determine_keep_alive(minor_version: u8, headers: &HeaderMap) -> bool {
    let mut wants_close = false;
    let mut wants_keep_alive = false;
    for val in headers.get_all(CONNECTION) {
        if let Ok(raw) = val.to_str() {
            for token in raw.split(',') {
                let lower = token.trim().to_ascii_lowercase();
                if lower == "close" {
                    wants_close = true;
                } else if lower == "keep-alive" {
                    wants_keep_alive = true;
                }
            }
        }
    }
    if wants_close {
        false
    } else if minor_version == 0 {
        wants_keep_alive
    } else {
        true
    }
}

async fn read_request_body(
    stream: &mut TcpStream,
    buf: &mut Vec<u8>,
    headers: &HeaderMap,
) -> Result<Bytes, Response<Full<Bytes>>> {
    let is_chunked = headers.get_all(TRANSFER_ENCODING).iter().any(|val| {
        val.to_str()
            .is_ok_and(|s| s.to_ascii_lowercase().contains("chunked"))
    });
    if is_chunked {
        return read_chunked_body(stream, buf).await;
    }

    let mut content_length: Option<usize> = None;
    for val in headers.get_all(CONTENT_LENGTH) {
        let raw = val.to_str().map_err(|_| {
            json_error(StatusCode::BAD_REQUEST, "bad_request", "Invalid Content-Length")
        })?;
        let parsed = raw.trim().parse::<usize>().map_err(|_| {
            json_error(StatusCode::BAD_REQUEST, "bad_request", "Invalid Content-Length")
        })?;
        if let Some(prev) = content_length
            && prev != parsed
        {
            return Err(json_error(
                StatusCode::BAD_REQUEST,
                "bad_request",
                "Conflicting Content-Length headers",
            ));
        }
        content_length = Some(parsed);
    }

    let Some(len) = content_length else {
        return Ok(Bytes::new());
    };
    if len > MAX_BODY_BYTES {
        return Err(json_error(
            StatusCode::PAYLOAD_TOO_LARGE,
            "payload_too_large",
            "Request body exceeds maximum size",
        ));
    }
    while buf.len() < len {
        let mut chunk = [0u8; 4096];
        let n = stream.read(&mut chunk).await.map_err(|_| {
            json_error(StatusCode::BAD_REQUEST, "bad_request", "Failed to read body")
        })?;
        if n == 0 {
            return Err(json_error(
                StatusCode::BAD_REQUEST,
                "bad_request",
                "Unexpected EOF while reading body",
            ));
        }
        buf.extend_from_slice(&chunk[..n]);
    }
    let body: Vec<u8> = buf.drain(..len).collect();
    Ok(Bytes::from(body))
}

async fn read_chunked_body(
    stream: &mut TcpStream,
    buf: &mut Vec<u8>,
) -> Result<Bytes, Response<Full<Bytes>>> {
    let mut out = Vec::new();
    loop {
        let (consumed, chunk_size) = loop {
            match httparse::parse_chunk_size(buf) {
                Ok(httparse::Status::Complete((idx, size))) => {
                    let size_usize = usize::try_from(size).map_err(|_| {
                        json_error(
                            StatusCode::PAYLOAD_TOO_LARGE,
                            "payload_too_large",
                            "Chunk size overflow",
                        )
                    })?;
                    break (idx, size_usize);
                }
                Ok(httparse::Status::Partial) => {
                    let mut tmp = [0u8; 4096];
                    let n = stream.read(&mut tmp).await.map_err(|_| {
                        json_error(
                            StatusCode::BAD_REQUEST,
                            "bad_request",
                            "Failed to read chunked body",
                        )
                    })?;
                    if n == 0 {
                        return Err(json_error(
                            StatusCode::BAD_REQUEST,
                            "bad_request",
                            "Unexpected EOF in chunked body",
                        ));
                    }
                    buf.extend_from_slice(&tmp[..n]);
                }
                Err(_) => {
                    return Err(json_error(
                        StatusCode::BAD_REQUEST,
                        "bad_request",
                        "Malformed chunked body",
                    ));
                }
            }
        };
        buf.drain(..consumed);

        if chunk_size == 0 {
            while !buf.starts_with(b"\r\n") && !buf.windows(4).any(|w| w == b"\r\n\r\n") {
                let mut tmp = [0u8; 1024];
                let n = stream.read(&mut tmp).await.map_err(|_| {
                    json_error(
                        StatusCode::BAD_REQUEST,
                        "bad_request",
                        "Failed to read chunk trailer",
                    )
                })?;
                if n == 0 {
                    break;
                }
                buf.extend_from_slice(&tmp[..n]);
            }
            if buf.starts_with(b"\r\n") {
                buf.drain(..2);
            } else if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                buf.drain(..pos + 4);
            }
            break;
        }

        if out.len().saturating_add(chunk_size) > MAX_BODY_BYTES {
            return Err(json_error(
                StatusCode::PAYLOAD_TOO_LARGE,
                "payload_too_large",
                "Chunked body exceeds maximum size",
            ));
        }

        let need = chunk_size + 2;
        while buf.len() < need {
            let mut tmp = [0u8; 4096];
            let n = stream.read(&mut tmp).await.map_err(|_| {
                json_error(
                    StatusCode::BAD_REQUEST,
                    "bad_request",
                    "Failed to read chunk data",
                )
            })?;
            if n == 0 {
                return Err(json_error(
                    StatusCode::BAD_REQUEST,
                    "bad_request",
                    "Unexpected EOF in chunk data",
                ));
            }
            buf.extend_from_slice(&tmp[..n]);
        }
        out.extend_from_slice(&buf[..chunk_size]);
        if &buf[chunk_size..chunk_size + 2] != b"\r\n" {
            return Err(json_error(
                StatusCode::BAD_REQUEST,
                "bad_request",
                "Missing CRLF after chunk",
            ));
        }
        buf.drain(..need);
    }
    Ok(Bytes::from(out))
}

async fn write_http1_response(
    stream: &mut TcpStream,
    response: Response<Full<Bytes>>,
    is_head: bool,
    keep_alive: bool,
) -> std::io::Result<()> {
    let (parts, body) = response.into_parts();
    let body_bytes = body.into_inner().unwrap_or_default();
    let reason = parts.status.canonical_reason().unwrap_or("");
    let mut head = format!("HTTP/1.1 {} {reason}\r\n", parts.status.as_u16());
    for (name, value) in &parts.headers {
        let lower = name.as_str().to_ascii_lowercase();
        if lower == "content-length" || lower == "transfer-encoding" || lower == "connection" {
            continue;
        }
        if let Ok(val_str) = value.to_str() {
            head.push_str(name.as_str());
            head.push_str(": ");
            head.push_str(val_str);
            head.push_str("\r\n");
        }
    }
    head.push_str(&format!("content-length: {}\r\n", body_bytes.len()));
    head.push_str(if keep_alive {
        "connection: keep-alive\r\n\r\n"
    } else {
        "connection: close\r\n\r\n"
    });

    stream.write_all(head.as_bytes()).await?;
    if !is_head && !body_bytes.is_empty() {
        stream.write_all(&body_bytes).await?;
    }
    stream.flush().await
}

pub async fn handle_request(
    req: Request<Full<Bytes>>,
    state: Arc<ServerState>,
) -> Response<Full<Bytes>> {
    let (parts, body) = req.into_parts();
    let body_bytes = body.into_inner().unwrap_or_default();

    if let Some(logger) = &state.shadow_logger {
        logger
            .log_request(
                parts.method.as_str(),
                &parts.uri,
                &parts.headers,
                &body_bytes,
            )
            .await;
    }

    let set_cookie = match authorize_request(&parts, &state.auth) {
        AuthDecision::Allow { set_cookie } => set_cookie,
        AuthDecision::Respond(resp) => return resp,
    };

    let path = parts.uri.path();
    if state.config.host_mode == crate::config::HostMode::BootHold
        && path.starts_with("/api/")
        && is_boot_hold_blocked_start_path(parts.method.as_str(), path)
    {
        return attach_cookie(boot_hold_response(), set_cookie);
    }

    let wave0_ctx = Wave0Context {
        version: &state.config.version,
        started_at: state.started_at,
        instance_id: &state.config.instance_id,
        host_mode: state.config.host_mode,
        headless_host: state.config.headless_host,
        resume_handler: state.resume_handler.as_ref(),
    };
    if let Some(resp) = try_handle_wave0(&parts.method, path, &wave0_ctx).await {
        return attach_cookie(resp, set_cookie);
    }

    let resp = match &state.upstream {
        Some(upstream) => {
            let reconstructed = Request::from_parts(parts, Full::new(body_bytes));
            forward_request(upstream, reconstructed).await
        }
        None => not_found_response(),
    };

    attach_cookie(resp, set_cookie)
}

fn attach_cookie(
    mut response: Response<Full<Bytes>>,
    set_cookie: Option<String>,
) -> Response<Full<Bytes>> {
    if let Some(cookie) = set_cookie
        && let Ok(val) = HeaderValue::from_str(&cookie)
    {
        response.headers_mut().append(SET_COOKIE, val);
    }
    response
}
