use std::time::Duration;

use bytes::Bytes;
use http::header::{CONTENT_LENGTH, EXPECT, HeaderMap};
use http::{Response, StatusCode};
use http_body_util::{BodyExt, Empty, Full};
use hyper::body::{Body, Incoming};

use crate::routes_wave0::json_error_opts;

pub const MAX_HEADER_BYTES: usize = 16 * 1024;
const BODY_READ_TIMEOUT: Duration = Duration::from_secs(60);
const EARLY_DRAIN_TIMEOUT: Duration = Duration::from_millis(50);
const EARLY_DRAIN_MAX_BYTES: usize = 2 * 1024 * 1024;

pub type BoxBodyError = Box<dyn std::error::Error + Send + Sync>;
pub type BoxBody = http_body_util::combinators::BoxBody<Bytes, BoxBodyError>;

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

pub fn payload_too_large_response(
    max_size: usize,
    csp_host: Option<&str>,
    skip_csp: bool,
) -> Response<BoxBody> {
    boxed_response(json_error_opts(
        StatusCode::PAYLOAD_TOO_LARGE,
        "payload_too_large",
        &format!("Request body exceeds maximum size of {max_size} bytes"),
        csp_host,
        skip_csp,
    ))
}

pub async fn drain_early_body(headers: &HeaderMap, mut body: Incoming) {
    if headers.contains_key(EXPECT) || body.is_end_stream() {
        return;
    }
    let _ = tokio::time::timeout(EARLY_DRAIN_TIMEOUT, async {
        let mut drained = 0usize;
        while drained < EARLY_DRAIN_MAX_BYTES {
            match body.frame().await {
                Some(Ok(frame)) => {
                    if let Ok(data) = frame.into_data() {
                        drained = drained.saturating_add(data.len());
                    }
                }
                Some(Err(_)) | None => break,
            }
        }
    })
    .await;
}

pub async fn read_bounded_body(
    headers: &HeaderMap,
    mut body: Incoming,
    max_body_bytes: usize,
    csp_host: Option<&str>,
    skip_csp: bool,
) -> Result<Bytes, Box<Response<BoxBody>>> {
    if parse_content_length_header(headers).is_some_and(|cl| cl > max_body_bytes)
        || body
            .size_hint()
            .exact()
            .is_some_and(|n| n > max_body_bytes as u64)
    {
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
        let Ok(next) = tokio::time::timeout_at(deadline, body.frame()).await else {
            return Err(Box::new(boxed_response(json_error_opts(
                StatusCode::REQUEST_TIMEOUT,
                "request_timeout",
                "Timed out reading request body",
                csp_host,
                skip_csp,
            ))));
        };
        let Some(frame_res) = next else {
            break;
        };
        let frame = frame_res.map_err(|_| {
            Box::new(boxed_response(json_error_opts(
                StatusCode::BAD_REQUEST,
                "bad_request",
                "Failed to read request body",
                csp_host,
                skip_csp,
            )))
        })?;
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
