use std::collections::{BTreeMap, VecDeque};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use bytes::Bytes;
use http::header::{CACHE_CONTROL, CONTENT_LENGTH, EXPECT, HeaderMap, TRANSFER_ENCODING};
use http::{HeaderValue, Response, StatusCode};
use http_body_util::{BodyExt, Empty, Full};
use hyper::body::{Body, Incoming};
use tokio::sync::watch;

use crate::routes_wave0::json_error_opts;

pub const MAX_HEADER_BYTES: usize = 16 * 1024;
pub const MAX_HEADERS: usize = 2000;
pub const HEADER_READ_TIMEOUT: Duration = Duration::from_secs(5);
const BODY_READ_TIMEOUT: Duration = Duration::from_secs(60);
const EARLY_DRAIN_TIMEOUT: Duration = Duration::from_millis(50);
const EARLY_DRAIN_MAX_BYTES: usize = 2 * 1024 * 1024;

pub type BoxBodyError = Box<dyn std::error::Error + Send + Sync>;
pub type BoxBody = http_body_util::combinators::BoxBody<Bytes, BoxBodyError>;
pub type PreResponse1xx = Arc<Mutex<VecDeque<Bytes>>>;

#[derive(Default)]
pub struct ChunkSizeTracker {
    pub declared_chunks: BTreeMap<u64, u64>,
}

impl ChunkSizeTracker {
    pub fn declared_exceeded(&self, req_id: u64, max_body_bytes: usize) -> bool {
        self.declared_chunks
            .get(&req_id)
            .is_some_and(|&total| total > max_body_bytes as u64)
    }

    pub fn prune_before(&mut self, min_req_id: u64) {
        self.declared_chunks.retain(|&id, _| id >= min_req_id);
    }
}

#[derive(Clone)]
pub struct ChunkSizeWatch {
    pub tracker: Arc<Mutex<ChunkSizeTracker>>,
    pub watch_rx: watch::Receiver<u64>,
}

impl ChunkSizeWatch {
    pub fn declared_exceeded(&self, req_id: u64, max_body_bytes: usize) -> bool {
        self.tracker
            .lock()
            .is_ok_and(|t| t.declared_exceeded(req_id, max_body_bytes))
    }

    pub fn prune_before(&self, min_req_id: u64) {
        if let Ok(mut t) = self.tracker.lock() {
            t.prune_before(min_req_id);
        }
    }
}

pub fn empty_body() -> BoxBody {
    Empty::<Bytes>::new()
        .map_err(|never| match never {})
        .boxed()
}

pub fn boxed_response(resp: Response<Full<Bytes>>) -> Response<BoxBody> {
    resp.map(|full| full.map_err(|never| match never {}).boxed())
}

pub fn empty_boxed_response<B>(resp: Response<B>) -> Response<BoxBody> {
    resp.map(|_| empty_body())
}

pub fn empty_status_response(status: StatusCode) -> Response<BoxBody> {
    Response::builder()
        .status(status)
        .body(empty_body())
        .unwrap_or_else(|_| Response::new(empty_body()))
}

pub fn parse_content_length_header(headers: &HeaderMap) -> Option<usize> {
    headers
        .get(CONTENT_LENGTH)
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.trim().parse::<usize>().ok())
}

pub fn has_unsupported_transfer_encoding(headers: &HeaderMap) -> bool {
    let mut token_count = 0usize;
    for val in headers.get_all(TRANSFER_ENCODING) {
        let Ok(raw) = val.to_str() else {
            return true;
        };
        for part in raw.split(',') {
            let trimmed = part.trim();
            if trimmed.is_empty() {
                continue;
            }
            token_count += 1;
            if !trimmed.eq_ignore_ascii_case("chunked") || token_count > 1 {
                return true;
            }
        }
    }
    false
}

pub fn payload_too_large_response(
    max_size: usize,
    csp_host: Option<&str>,
    skip_csp: bool,
) -> Response<BoxBody> {
    let mut resp = json_error_opts(
        StatusCode::PAYLOAD_TOO_LARGE,
        "payload_too_large",
        &format!("Request body exceeds maximum size of {max_size} bytes"),
        csp_host,
        skip_csp,
    );
    resp.headers_mut()
        .insert(CACHE_CONTROL, HeaderValue::from_static("no-store"));
    boxed_response(resp)
}

pub async fn drain_early_body_bytes(
    headers: &HeaderMap,
    mut body: Incoming,
    max_collect_bytes: usize,
) -> (Bytes, bool) {
    if headers.contains_key(EXPECT) || body.is_end_stream() {
        return (Bytes::new(), body.is_end_stream());
    }
    let cap = max_collect_bytes.min(EARLY_DRAIN_MAX_BYTES);
    let mut out = Vec::new();
    let mut drained = 0usize;
    let mut finished = false;
    let _ = tokio::time::timeout(EARLY_DRAIN_TIMEOUT, async {
        while drained < EARLY_DRAIN_MAX_BYTES {
            match body.frame().await {
                Some(Ok(frame)) => {
                    if let Ok(data) = frame.into_data() {
                        drained = drained.saturating_add(data.len());
                        if out.len().saturating_add(data.len()) <= cap {
                            out.extend_from_slice(&data);
                        }
                    }
                }
                Some(Err(_)) => break,
                None => {
                    finished = true;
                    break;
                }
            }
        }
    })
    .await;
    (Bytes::from(out), finished)
}

pub async fn drain_early_body(headers: &HeaderMap, body: Incoming) {
    let _ = drain_early_body_bytes(headers, body, 0).await;
}

pub async fn drain_get_head_body(mut body: Incoming, max_body_bytes: usize) {
    let _ = tokio::time::timeout(HEADER_READ_TIMEOUT, async {
        let mut drained = 0usize;
        while let Some(Ok(frame)) = body.frame().await {
            if let Ok(data) = frame.into_data() {
                drained = drained.saturating_add(data.len());
                if drained > max_body_bytes {
                    break;
                }
            }
        }
    })
    .await;
}

async fn wait_chunk_exceeded(watch: Option<(u64, &ChunkSizeWatch)>, max_body_bytes: usize) {
    let Some((req_id, cw)) = watch else {
        std::future::pending::<()>().await;
        return;
    };
    let mut rx = cw.watch_rx.clone();
    loop {
        if cw.declared_exceeded(req_id, max_body_bytes) {
            return;
        }
        if rx.changed().await.is_err() {
            std::future::pending::<()>().await;
        }
    }
}

pub async fn read_bounded_body(
    headers: &HeaderMap,
    mut body: Incoming,
    max_body_bytes: usize,
    csp_host: Option<&str>,
    skip_csp: bool,
    chunk_watch: Option<(u64, &ChunkSizeWatch)>,
) -> Result<Bytes, Box<Response<BoxBody>>> {
    let size_exceeded = parse_content_length_header(headers).is_some_and(|cl| cl > max_body_bytes)
        || body
            .size_hint()
            .exact()
            .is_some_and(|n| n > max_body_bytes as u64)
        || chunk_watch.is_some_and(|(id, cw)| cw.declared_exceeded(id, max_body_bytes));
    if size_exceeded {
        drain_early_body(headers, body).await;
        return Err(Box::new(payload_too_large_response(
            max_body_bytes,
            csp_host,
            skip_csp,
        )));
    }
    if body.is_end_stream() {
        return Ok(Bytes::new());
    }

    let deadline = tokio::time::Instant::now() + BODY_READ_TIMEOUT;
    let mut out = Vec::new();
    loop {
        let next = tokio::select! {
            _ = wait_chunk_exceeded(chunk_watch, max_body_bytes), if chunk_watch.is_some() => {
                drain_early_body(headers, body).await;
                return Err(Box::new(payload_too_large_response(
                    max_body_bytes,
                    csp_host,
                    skip_csp,
                )));
            }
            res = tokio::time::timeout_at(deadline, body.frame()) => match res {
                Ok(frame_opt) => frame_opt,
                Err(_) => {
                    return Err(Box::new(boxed_response(json_error_opts(
                        StatusCode::REQUEST_TIMEOUT,
                        "request_timeout",
                        "Timed out reading request body",
                        csp_host,
                        skip_csp,
                    ))));
                }
            }
        };
        let Some(frame_res) = next else {
            break;
        };
        let frame = match frame_res {
            Ok(frame) => frame,
            Err(_) => {
                if chunk_watch.is_some_and(|(id, cw)| cw.declared_exceeded(id, max_body_bytes)) {
                    return Err(Box::new(payload_too_large_response(
                        max_body_bytes,
                        csp_host,
                        skip_csp,
                    )));
                }
                return Err(Box::new(boxed_response(json_error_opts(
                    StatusCode::BAD_REQUEST,
                    "bad_request",
                    "Failed to read request body",
                    csp_host,
                    skip_csp,
                ))));
            }
        };
        if let Ok(data) = frame.into_data() {
            if out.len().saturating_add(data.len()) > max_body_bytes {
                drain_early_body(headers, body).await;
                return Err(Box::new(payload_too_large_response(
                    max_body_bytes,
                    csp_host,
                    skip_csp,
                )));
            }
            out.extend_from_slice(&data);
        }
    }
    Ok(Bytes::from(out))
}

fn has_valid_optional_port(port_str: &str) -> bool {
    !port_str.is_empty()
        && port_str.bytes().all(|b| b.is_ascii_digit())
        && port_str.parse::<u16>().is_ok()
}

pub fn is_valid_http_host(raw_host: &str) -> bool {
    if raw_host.is_empty()
        || !raw_host.is_ascii()
        || raw_host
            .bytes()
            .any(|b| b.is_ascii_whitespace() || matches!(b, b'@' | b'/' | b'?' | b'#' | b'\\'))
    {
        return false;
    }
    if let Some(after_bracket) = raw_host.strip_prefix('[') {
        let Some(close) = after_bracket.find(']') else {
            return false;
        };
        let rest = &after_bracket[close + 1..];
        if !rest.is_empty() {
            let Some(port_str) = rest.strip_prefix(':') else {
                return false;
            };
            if !has_valid_optional_port(port_str) {
                return false;
            }
        }
    } else if let Some(colon) = raw_host.find(':') {
        let port_str = &raw_host[colon + 1..];
        if port_str.contains(':') || !has_valid_optional_port(port_str) {
            return false;
        }
    }
    url::Url::parse(&format!("http://{raw_host}/")).is_ok()
}
