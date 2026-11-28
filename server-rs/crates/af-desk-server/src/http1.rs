use std::time::Duration;

use bytes::Bytes;
use http::header::{CONNECTION, CONTENT_LENGTH, EXPECT, HOST, TRANSFER_ENCODING};
use http::request::Parts;
use http::{HeaderMap, HeaderName, HeaderValue, Method, Request, StatusCode, Version};
use http_body_util::{BodyExt, Full};
use hyper::Response;
use hyper::body::Incoming;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

use crate::proxy::{PinnedUpstreamConn, parse_connection_headers};
use crate::routes_wave0::json_error_opts;

pub const MAX_HEADER_BYTES: usize = 16 * 1024;
const MAX_HEADER_COUNT: usize = 2000;
const KEEP_ALIVE_IDLE_TIMEOUT: Duration = Duration::from_secs(5);
const HEADER_READ_TIMEOUT: Duration = Duration::from_secs(30);
const BODY_READ_TIMEOUT: Duration = Duration::from_secs(60);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BodyFraming {
    Empty,
    ContentLength(usize),
    Chunked,
}

pub struct ParsedHttp1Head {
    pub parts: Parts,
    pub framing: BodyFraming,
    pub keep_alive: bool,
}

pub struct HeadError {
    pub response: Response<Full<Bytes>>,
    pub skip_csp: bool,
}

fn head_err(status: StatusCode, code: &str, message: &str, skip_csp: bool) -> HeadError {
    HeadError {
        response: json_error_opts(status, code, message, None, skip_csp),
        skip_csp,
    }
}

fn hono_empty_err(status: StatusCode) -> HeadError {
    let resp = Response::builder()
        .status(status)
        .body(Full::new(Bytes::new()))
        .unwrap_or_else(|_| Response::new(Full::new(Bytes::new())));
    HeadError {
        response: resp,
        skip_csp: true,
    }
}

pub async fn read_http1_head<S: AsyncRead + AsyncWrite + Unpin>(
    stream: &mut S,
    buf: &mut Vec<u8>,
    is_keepalive_reuse: bool,
    shutdown_rx: &mut tokio::sync::watch::Receiver<bool>,
) -> Result<Option<ParsedHttp1Head>, HeadError> {
    if is_keepalive_reuse && buf.is_empty() {
        if *shutdown_rx.borrow() {
            return Ok(None);
        }
        let mut first = [0u8; 4096];
        let idle_read = tokio::select! {
            _ = shutdown_rx.changed() => return Ok(None),
            res = tokio::time::timeout(KEEP_ALIVE_IDLE_TIMEOUT, stream.read(&mut first)) => res,
        };
        match idle_read {
            Ok(Ok(0)) | Err(_) => return Ok(None),
            Ok(Ok(n)) => buf.extend_from_slice(&first[..n]),
            Ok(Err(_)) => {
                return Err(head_err(
                    StatusCode::BAD_REQUEST,
                    "bad_request",
                    "Socket read failed",
                    false,
                ));
            }
        }
    }

    let deadline = tokio::time::Instant::now() + HEADER_READ_TIMEOUT;
    let (head_len, method_str, uri_str, minor_version, header_pairs) = loop {
        let mut headers = vec![httparse::EMPTY_HEADER; MAX_HEADER_COUNT];
        let mut req = httparse::Request::new(&mut headers);
        match req.parse(buf) {
            Ok(httparse::Status::Complete(len)) => {
                if len > MAX_HEADER_BYTES {
                    return Err(head_err(
                        StatusCode::REQUEST_HEADER_FIELDS_TOO_LARGE,
                        "bad_request",
                        "HTTP headers exceed maximum size",
                        false,
                    ));
                }
                let Some(method) = req.method else {
                    return Err(head_err(
                        StatusCode::BAD_REQUEST,
                        "bad_request",
                        "Missing HTTP method",
                        false,
                    ));
                };
                let Some(path) = req.path else {
                    return Err(head_err(
                        StatusCode::BAD_REQUEST,
                        "bad_request",
                        "Missing HTTP path",
                        false,
                    ));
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
                    return Err(head_err(
                        StatusCode::REQUEST_HEADER_FIELDS_TOO_LARGE,
                        "bad_request",
                        "HTTP headers exceed maximum size",
                        false,
                    ));
                }
                let wait_duration = deadline.saturating_duration_since(tokio::time::Instant::now());
                if wait_duration.is_zero() {
                    return Err(head_err(
                        StatusCode::REQUEST_TIMEOUT,
                        "request_timeout",
                        "Timed out waiting for HTTP headers",
                        false,
                    ));
                }
                let mut chunk = [0u8; 4096];
                let n = match tokio::time::timeout(wait_duration, stream.read(&mut chunk)).await {
                    Ok(Ok(n)) => n,
                    Ok(Err(_)) => {
                        return Err(head_err(
                            StatusCode::BAD_REQUEST,
                            "bad_request",
                            "Socket read failed",
                            false,
                        ));
                    }
                    Err(_) => {
                        return Err(head_err(
                            StatusCode::REQUEST_TIMEOUT,
                            "request_timeout",
                            "Timed out waiting for HTTP headers",
                            false,
                        ));
                    }
                };
                if n == 0 {
                    if buf.is_empty() {
                        return Ok(None);
                    }
                    return Err(head_err(
                        StatusCode::BAD_REQUEST,
                        "bad_request",
                        "Unexpected EOF while reading HTTP headers",
                        false,
                    ));
                }
                buf.extend_from_slice(&chunk[..n]);
            }
            Err(_) => {
                return Err(head_err(
                    StatusCode::BAD_REQUEST,
                    "bad_request",
                    "Malformed HTTP request",
                    false,
                ));
            }
        }
    };

    buf.drain(..head_len);

    let skip_csp = crate::auth::has_upgrade_header_values(
        header_pairs
            .iter()
            .filter(|(name, _)| name.eq_ignore_ascii_case("upgrade"))
            .map(|(_, val)| val.as_slice()),
    );

    let mut header_map = HeaderMap::new();
    for (name, val) in header_pairs {
        let Ok(h_name) = HeaderName::from_bytes(name.as_bytes()) else {
            return Err(head_err(
                StatusCode::BAD_REQUEST,
                "bad_request",
                "Invalid HTTP header name",
                skip_csp,
            ));
        };
        let Ok(h_val) = HeaderValue::from_bytes(&val) else {
            return Err(head_err(
                StatusCode::BAD_REQUEST,
                "bad_request",
                "Invalid HTTP header value",
                skip_csp,
            ));
        };
        header_map.append(h_name, h_val);
    }

    let framing = determine_body_framing(&header_map, skip_csp).map_err(|err| HeadError {
        response: *err,
        skip_csp,
    })?;
    let keep_alive = determine_keep_alive(minor_version, &header_map);
    let method = Method::from_bytes(method_str.as_bytes()).map_err(|_| {
        head_err(
            StatusCode::BAD_REQUEST,
            "bad_request",
            "Invalid HTTP method",
            skip_csp,
        )
    })?;
    if method == Method::CONNECT {
        return Ok(None);
    }
    let is_ws = crate::proxy::is_websocket_upgrade(&header_map);
    let is_upgrade = crate::proxy::is_http_upgrade(&header_map);
    if is_upgrade && !is_ws {
        return Ok(None);
    }
    if minor_version >= 1 && !is_upgrade && !header_map.contains_key(HOST) {
        return Err(hono_empty_err(StatusCode::BAD_REQUEST));
    }
    if minor_version >= 1 && !is_upgrade && header_map.contains_key(EXPECT) {
        let mut joined = String::new();
        for val in header_map.get_all(EXPECT) {
            if !joined.is_empty() {
                joined.push_str(", ");
            }
            for &b in val.as_bytes() {
                joined.push(b as char);
            }
        }
        if !matches_node_100_continue(&joined) {
            return Err(hono_empty_err(StatusCode::EXPECTATION_FAILED));
        }
        if stream
            .write_all(b"HTTP/1.1 100 Continue\r\n\r\n")
            .await
            .is_err()
            || stream.flush().await.is_err()
        {
            return Ok(None);
        }
    }

    let uri_path_part = uri_str.split('?').next().unwrap_or(&uri_str);
    if uri_path_part.contains('\\') {
        return Err(hono_empty_err(StatusCode::BAD_REQUEST));
    }
    let is_abs_form = uri_str.starts_with("http://") || uri_str.starts_with("https://");
    let uri_to_parse: std::borrow::Cow<'_, str> = if is_abs_form {
        let Some(normalized) = normalize_abs_form_url(&uri_str) else {
            return Err(hono_empty_err(if is_ws {
                StatusCode::INTERNAL_SERVER_ERROR
            } else {
                StatusCode::BAD_REQUEST
            }));
        };
        std::borrow::Cow::Owned(normalized)
    } else {
        std::borrow::Cow::Borrowed(&uri_str)
    };
    let uri: http::Uri = uri_to_parse.as_ref().parse().map_err(|_| {
        head_err(
            StatusCode::BAD_REQUEST,
            "bad_request",
            "Invalid request URI",
            skip_csp,
        )
    })?;
    if !is_abs_form {
        match header_map.get(HOST) {
            None => {
                if !is_ws {
                    return Err(hono_empty_err(StatusCode::BAD_REQUEST));
                }
            }
            Some(first_host_val) => {
                let Ok(host_str) = first_host_val.to_str() else {
                    return Err(hono_empty_err(if is_ws {
                        StatusCode::INTERNAL_SERVER_ERROR
                    } else {
                        StatusCode::BAD_REQUEST
                    }));
                };
                let trimmed =
                    host_str.trim_matches(|c: char| matches!(c, ' ' | '\t' | '\r' | '\n'));
                if trimmed.is_empty() {
                    return Err(hono_empty_err(StatusCode::BAD_REQUEST));
                }
                match validate_hono_build_url_host(trimmed, &uri_str) {
                    HostBuildResult::Ok => {}
                    HostBuildResult::RequestError400 => {
                        return Err(hono_empty_err(StatusCode::BAD_REQUEST));
                    }
                    HostBuildResult::UrlTypeError => {
                        return Err(hono_empty_err(if is_ws {
                            StatusCode::INTERNAL_SERVER_ERROR
                        } else {
                            StatusCode::BAD_REQUEST
                        }));
                    }
                }
            }
        }
    }

    let mut builder = Request::builder()
        .method(method)
        .uri(uri)
        .version(if minor_version == 0 {
            Version::HTTP_10
        } else {
            Version::HTTP_11
        });
    if let Some(headers_mut) = builder.headers_mut() {
        *headers_mut = header_map;
    }
    let req = builder.body(()).map_err(|_| {
        head_err(
            StatusCode::BAD_REQUEST,
            "bad_request",
            "Failed to build request",
            skip_csp,
        )
    })?;
    let (parts, _) = req.into_parts();

    Ok(Some(ParsedHttp1Head {
        parts,
        framing,
        keep_alive,
    }))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum HostBuildResult {
    Ok,
    RequestError400,
    UrlTypeError,
}

fn format_whatwg_ipv6(addr: std::net::Ipv6Addr) -> String {
    let segs = addr.segments();
    let mut best_start = None;
    let mut best_len = 0usize;
    let mut cur_start = None;
    let mut cur_len = 0usize;
    for (idx, &seg) in segs.iter().enumerate() {
        if seg == 0 {
            if cur_start.is_none() {
                cur_start = Some(idx);
                cur_len = 1;
            } else {
                cur_len += 1;
            }
            if cur_len > best_len && cur_len >= 2 {
                best_start = cur_start;
                best_len = cur_len;
            }
        } else {
            cur_start = None;
            cur_len = 0;
        }
    }
    let mut out = String::new();
    let mut idx = 0usize;
    while idx < 8 {
        if Some(idx) == best_start {
            out.push_str("::");
            idx += best_len;
            continue;
        }
        if idx > 0 && !out.ends_with("::") {
            out.push(':');
        }
        out.push_str(&format!("{:x}", segs[idx]));
        idx += 1;
    }
    out
}

fn parse_whatwg_ipv4_part(raw: &str) -> Option<u64> {
    if raw.is_empty() {
        return None;
    }
    if let Some(hex_body) = raw.strip_prefix("0x").or_else(|| raw.strip_prefix("0X")) {
        if hex_body.is_empty() {
            return Some(0);
        }
        return u64::from_str_radix(hex_body, 16).ok();
    }
    if raw.len() > 1 && raw.starts_with('0') {
        return u64::from_str_radix(&raw[1..], 8).ok();
    }
    raw.parse::<u64>().ok()
}

fn is_whatwg_number_label(label: &str) -> bool {
    if label.is_empty() {
        return false;
    }
    if label.bytes().all(|b| b.is_ascii_digit()) {
        return true;
    }
    if let Some(hex_body) = label
        .strip_prefix("0x")
        .or_else(|| label.strip_prefix("0X"))
    {
        return hex_body.bytes().all(|b| b.is_ascii_hexdigit());
    }
    false
}

fn parse_whatwg_ipv4(stripped: &str) -> Option<std::net::Ipv4Addr> {
    let parts: Vec<&str> = stripped.split('.').collect();
    if parts.is_empty() || parts.len() > 4 {
        return None;
    }
    let mut numbers = Vec::with_capacity(parts.len());
    for part in parts {
        numbers.push(parse_whatwg_ipv4_part(part)?);
    }
    let last = *numbers.last()?;
    let limit = 256u64.pow((5 - numbers.len()) as u32);
    if last >= limit {
        return None;
    }
    for &n in &numbers[..numbers.len() - 1] {
        if n > 255 {
            return None;
        }
    }
    let mut ipv4_val = last;
    for (idx, &n) in numbers[..numbers.len() - 1].iter().enumerate() {
        ipv4_val += n * 256u64.pow((3 - idx) as u32);
    }
    u32::try_from(ipv4_val).ok().map(std::net::Ipv4Addr::from)
}

fn validate_whatwg_host_name(name: &str) -> HostBuildResult {
    if name.is_empty() || name.chars().any(crate::idna::is_uts46_disallowed_char) {
        return HostBuildResult::UrlTypeError;
    }
    if name.contains('%') {
        let Some(decoded) = crate::idna::normalize_uts46_host(name) else {
            return HostBuildResult::UrlTypeError;
        };
        let stripped = decoded.strip_suffix('.').unwrap_or(&decoded);
        let last_label = stripped.rsplit('.').next().unwrap_or("");
        if is_whatwg_number_label(last_label) && parse_whatwg_ipv4(stripped).is_none() {
            return HostBuildResult::UrlTypeError;
        }
        return HostBuildResult::RequestError400;
    }
    if name.to_ascii_lowercase().split('.').any(|label| {
        label.starts_with("xn--") && crate::idna::punycode_decode_label(label).is_none()
    }) {
        return HostBuildResult::UrlTypeError;
    }
    let stripped = name.strip_suffix('.').unwrap_or(name);
    let last_label = stripped.rsplit('.').next().unwrap_or("");
    if is_whatwg_number_label(last_label) {
        let Some(ipv4) = parse_whatwg_ipv4(stripped) else {
            return HostBuildResult::UrlTypeError;
        };
        if ipv4.to_string() != name.to_ascii_lowercase() {
            return HostBuildResult::RequestError400;
        }
    }
    HostBuildResult::Ok
}

fn is_hono_fast_valid_port(port: &str) -> bool {
    let bytes = port.as_bytes();
    if !bytes.iter().all(|b| b.is_ascii_digit()) {
        return false;
    }
    match bytes.first() {
        Some(b'1'..=b'5') => bytes.len() == 4 || bytes.len() == 5,
        Some(b'6'..=b'9') => bytes.len() == 4,
        _ => false,
    }
}

fn is_hono_fast_valid_host(host: &str) -> bool {
    let (name, port_opt) = match host.split_once(':') {
        Some((name, port)) => (name, Some(port)),
        None => (host, None),
    };
    if name.is_empty()
        || !name
            .bytes()
            .all(|b| matches!(b, b'a'..=b'z' | b'0'..=b'9' | b'.' | b'_' | b'-'))
    {
        return false;
    }
    match port_opt {
        Some(port) => is_hono_fast_valid_port(port),
        None => true,
    }
}

fn is_hono_fast_valid_request_url(uri_str: &str) -> bool {
    let Some(rest) = uri_str.strip_prefix('/') else {
        return false;
    };
    rest.bytes().all(|b| {
        matches!(
            b,
            b'!' | b'#' | b'$' | b'&'..=b';' | b'=' | b'?'..=b'[' | b']' | b'_' | b'a'..=b'z' | b'~'
        )
    })
}

fn has_hono_dot_segment(uri_str: &str) -> bool {
    let bytes = uri_str.as_bytes();
    for (idx, &b) in bytes.iter().enumerate() {
        if b != b'/' {
            continue;
        }
        let after = &bytes[idx + 1..];
        let dot_len = if after.starts_with(b"..") {
            2
        } else if after.starts_with(b".") {
            1
        } else {
            continue;
        };
        if matches!(after.get(dot_len).copied(), None | Some(b'/' | b'?' | b'#')) {
            return true;
        }
    }
    false
}

fn is_valid_url_port(port: &str, allow_empty: bool) -> bool {
    if port.is_empty() {
        return allow_empty;
    }
    port.bytes().all(|b| b.is_ascii_digit()) && port.parse::<u16>().is_ok()
}

fn is_js_word_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

fn matches_node_100_continue(joined: &str) -> bool {
    let needle = b"100-continue";
    let bytes = joined.as_bytes();
    if bytes.len() < needle.len() {
        return false;
    }
    for i in 0..=bytes.len() - needle.len() {
        if bytes[i..i + needle.len()].eq_ignore_ascii_case(needle) {
            let left_ok = i == 0 || !is_js_word_byte(bytes[i - 1]);
            let right_ok =
                i + needle.len() == bytes.len() || !is_js_word_byte(bytes[i + needle.len()]);
            if left_ok && right_ok {
                return true;
            }
        }
    }
    false
}

fn percent_decode_utf8_host(host_raw: &str) -> Option<String> {
    crate::idna::normalize_uts46_host(host_raw)
}

fn normalize_abs_form_url(uri_str: &str) -> Option<String> {
    let (scheme, after_scheme) = uri_str.split_once("://")?;
    let trimmed = after_scheme.trim_start_matches('/');
    let auth_end = trimmed.find(['/', '?', '#']).unwrap_or(trimmed.len());
    let authority = &trimmed[..auth_end];
    let rest = &trimmed[auth_end..];
    if authority.is_empty() {
        return None;
    }
    let (userinfo_prefix, host_port) = match authority.rsplit_once('@') {
        Some((user, hp)) => (Some(user), hp),
        None => (None, authority),
    };
    if host_port.is_empty() {
        return None;
    }
    let norm_host_port = if let Some(after_open) = host_port.strip_prefix('[') {
        let close_idx = after_open.find(']')?;
        let addr = after_open[..close_idx].parse::<std::net::Ipv6Addr>().ok()?;
        let port_rest = &after_open[close_idx + 1..];
        let norm_ip = format!("[{}]", format_whatwg_ipv6(addr));
        if port_rest.is_empty() {
            norm_ip
        } else {
            let port = port_rest.strip_prefix(':')?;
            if !is_valid_url_port(port, true) {
                return None;
            }
            if port.is_empty() {
                norm_ip
            } else {
                format!("{norm_ip}:{port}")
            }
        }
    } else {
        let (host_raw, port_opt) = match host_port.split_once(':') {
            Some((h, p)) => {
                if p.contains(':') || !is_valid_url_port(p, true) {
                    return None;
                }
                (h, if p.is_empty() { None } else { Some(p) })
            }
            None => (host_port, None),
        };
        if host_raw.is_empty() || host_raw.chars().any(crate::idna::is_uts46_disallowed_char) {
            return None;
        }
        let host_ascii = if host_raw.contains('%')
            || !host_raw.is_ascii()
            || host_raw
                .to_ascii_lowercase()
                .split('.')
                .any(|label| label.starts_with("xn--"))
        {
            percent_decode_utf8_host(host_raw)?
        } else {
            host_raw.to_ascii_lowercase()
        };
        if validate_whatwg_host_name(&host_ascii) == HostBuildResult::UrlTypeError {
            return None;
        }
        match port_opt {
            Some(p) => format!("{host_ascii}:{p}"),
            None => host_ascii,
        }
    };
    let norm_authority = match userinfo_prefix {
        Some(u) => format!("{u}@{norm_host_port}"),
        None => norm_host_port,
    };
    let norm_rest = if rest.is_empty() || rest.starts_with(['?', '#']) {
        format!("/{rest}")
    } else {
        rest.to_string()
    };
    Some(format!("{scheme}://{norm_authority}{norm_rest}"))
}

fn validate_hono_build_url_host(host: &str, uri_str: &str) -> HostBuildResult {
    let non_slash_target = !uri_str.is_empty() && !uri_str.starts_with('/');
    if is_hono_fast_valid_host(host) {
        if non_slash_target {
            return HostBuildResult::RequestError400;
        }
        if is_hono_fast_valid_request_url(uri_str) && !has_hono_dot_segment(uri_str) {
            return HostBuildResult::Ok;
        }
        let name = host.split_once(':').map_or(host, |(n, _)| n);
        if validate_whatwg_host_name(name) == HostBuildResult::UrlTypeError {
            return HostBuildResult::UrlTypeError;
        }
        return HostBuildResult::Ok;
    }
    if non_slash_target {
        let target_auth = uri_str.split(['?', '#']).next().unwrap_or(uri_str);
        if !target_auth.is_empty() {
            let combined = format!("{host}{target_auth}");
            return match validate_hono_build_url_host_non_fast(&combined) {
                HostBuildResult::UrlTypeError => HostBuildResult::UrlTypeError,
                HostBuildResult::RequestError400 | HostBuildResult::Ok => {
                    HostBuildResult::RequestError400
                }
            };
        }
    }
    let res = validate_hono_build_url_host_non_fast(host);
    if res == HostBuildResult::Ok && non_slash_target {
        return HostBuildResult::RequestError400;
    }
    res
}

fn validate_hono_build_url_host_non_fast(host: &str) -> HostBuildResult {
    if let Some(after_open) = host.strip_prefix('[') {
        let Some(close_idx) = after_open.find(']') else {
            return HostBuildResult::UrlTypeError;
        };
        let ipv6_str = &after_open[..close_idx];
        let Ok(addr) = ipv6_str.parse::<std::net::Ipv6Addr>() else {
            return HostBuildResult::UrlTypeError;
        };
        let rest = &after_open[close_idx + 1..];
        if !rest.is_empty() {
            let Some(port) = rest.strip_prefix(':') else {
                return HostBuildResult::UrlTypeError;
            };
            if port.is_empty() {
                return HostBuildResult::RequestError400;
            }
            if !is_valid_url_port(port, false) {
                return HostBuildResult::UrlTypeError;
            }
        }
        if format_whatwg_ipv6(addr) != ipv6_str.to_ascii_lowercase() {
            return HostBuildResult::RequestError400;
        }
        return HostBuildResult::Ok;
    }
    match host.split_once(':') {
        Some((name, port)) => {
            if port.contains(':') {
                return HostBuildResult::UrlTypeError;
            }
            let name_res = validate_whatwg_host_name(name);
            if name_res == HostBuildResult::UrlTypeError {
                return HostBuildResult::UrlTypeError;
            }
            if port.is_empty() {
                return HostBuildResult::RequestError400;
            }
            if !is_valid_url_port(port, false) {
                return HostBuildResult::UrlTypeError;
            }
            name_res
        }
        None => validate_whatwg_host_name(host),
    }
}

fn determine_body_framing(
    headers: &HeaderMap,
    skip_csp: bool,
) -> Result<BodyFraming, Box<Response<Full<Bytes>>>> {
    let mut has_te = false;
    let mut te_tokens: Vec<String> = Vec::new();
    for val in headers.get_all(TRANSFER_ENCODING) {
        has_te = true;
        let raw = val.to_str().map_err(|_| {
            Box::new(json_error_opts(
                StatusCode::BAD_REQUEST,
                "bad_request",
                "Invalid Transfer-Encoding header",
                None,
                skip_csp,
            ))
        })?;
        if raw.trim().is_empty() {
            return Err(Box::new(json_error_opts(
                StatusCode::BAD_REQUEST,
                "bad_request",
                "Empty Transfer-Encoding header",
                None,
                skip_csp,
            )));
        }
        for tok in raw.split(',') {
            let normalized = tok.trim().to_ascii_lowercase();
            if normalized.is_empty() {
                return Err(Box::new(json_error_opts(
                    StatusCode::BAD_REQUEST,
                    "bad_request",
                    "Empty Transfer-Encoding token",
                    None,
                    skip_csp,
                )));
            }
            te_tokens.push(normalized);
        }
    }

    let mut content_length: Option<usize> = None;
    for val in headers.get_all(CONTENT_LENGTH) {
        if content_length.is_some() {
            return Err(Box::new(json_error_opts(
                StatusCode::BAD_REQUEST,
                "bad_request",
                "Duplicate Content-Length headers",
                None,
                skip_csp,
            )));
        }
        let raw = val.to_str().map_err(|_| {
            Box::new(json_error_opts(
                StatusCode::BAD_REQUEST,
                "bad_request",
                "Invalid Content-Length",
                None,
                skip_csp,
            ))
        })?;
        let trimmed = raw.trim();
        if trimmed.is_empty() || !trimmed.bytes().all(|b| b.is_ascii_digit()) {
            return Err(Box::new(json_error_opts(
                StatusCode::BAD_REQUEST,
                "bad_request",
                "Invalid Content-Length",
                None,
                skip_csp,
            )));
        }
        let parsed = trimmed.parse::<usize>().map_err(|_| {
            Box::new(json_error_opts(
                StatusCode::BAD_REQUEST,
                "bad_request",
                "Invalid Content-Length",
                None,
                skip_csp,
            ))
        })?;
        content_length = Some(parsed);
    }

    if has_te {
        if te_tokens.is_empty() || content_length.is_some() {
            return Err(Box::new(json_error_opts(
                StatusCode::BAD_REQUEST,
                "bad_request",
                "Invalid or conflicting Transfer-Encoding header",
                None,
                skip_csp,
            )));
        }
        if te_tokens.as_slice() != ["chunked"] {
            return Err(Box::new(json_error_opts(
                StatusCode::NOT_IMPLEMENTED,
                "not_implemented",
                "Unsupported Transfer-Encoding",
                None,
                skip_csp,
            )));
        }
        return Ok(BodyFraming::Chunked);
    }

    match content_length {
        Some(0) | None => Ok(BodyFraming::Empty),
        Some(len) => Ok(BodyFraming::ContentLength(len)),
    }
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

fn is_rfc7230_tchar(b: u8) -> bool {
    b.is_ascii_alphanumeric()
        || matches!(
            b,
            b'!' | b'#'
                | b'$'
                | b'%'
                | b'&'
                | b'\''
                | b'*'
                | b'+'
                | b'-'
                | b'.'
                | b'^'
                | b'_'
                | b'`'
                | b'|'
                | b'~'
        )
}

enum TrailerScan {
    Complete(usize),
    Incomplete,
    TooLarge,
    Invalid,
}

enum BufferedChunkedScan {
    Complete,
    Incomplete,
    Invalid,
}

fn is_rfc7230_field_value_byte(b: u8) -> bool {
    b == b'\t' || (b >= 0x20 && b != 0x7f)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BodyDrainState {
    Done,
    Discarded,
    PendingContentLength(usize),
    PendingChunked(usize),
}

enum ImmediateChunkOutcome {
    Complete,
    InvalidOrEof,
    Incomplete,
}

fn parse_strict_chunk_size(buf: &[u8]) -> Result<httparse::Status<(usize, u64)>, ()> {
    if buf.is_empty() {
        return Ok(httparse::Status::Partial);
    }
    if !buf[0].is_ascii_hexdigit() {
        return Err(());
    }
    httparse::parse_chunk_size(buf).map_err(|_| ())
}

fn scan_chunk_trailers(slice: &[u8]) -> TrailerScan {
    let mut t_pos = 0usize;
    loop {
        if slice[t_pos..].starts_with(b"\r\n") {
            if t_pos + 2 > MAX_HEADER_BYTES {
                return TrailerScan::TooLarge;
            }
            return TrailerScan::Complete(t_pos + 2);
        }
        if slice[t_pos..].starts_with(b"\r") && slice.len() - t_pos == 1 {
            return if t_pos + 2 > MAX_HEADER_BYTES {
                TrailerScan::TooLarge
            } else {
                TrailerScan::Incomplete
            };
        }
        if t_pos + 2 > MAX_HEADER_BYTES {
            return TrailerScan::TooLarge;
        }
        let Some(rel_end) = slice[t_pos..].windows(2).position(|w| w == b"\r\n") else {
            return if slice.len() >= MAX_HEADER_BYTES {
                TrailerScan::TooLarge
            } else {
                TrailerScan::Incomplete
            };
        };
        if t_pos + rel_end + 2 > MAX_HEADER_BYTES {
            return TrailerScan::TooLarge;
        }
        let line = &slice[t_pos..t_pos + rel_end];
        let Some(colon) = line.iter().position(|&b| b == b':') else {
            return TrailerScan::Invalid;
        };
        if colon == 0 || !line[..colon].iter().copied().all(is_rfc7230_tchar) {
            return TrailerScan::Invalid;
        }
        if !line[colon + 1..]
            .iter()
            .copied()
            .all(is_rfc7230_field_value_byte)
        {
            return TrailerScan::Invalid;
        }
        t_pos += rel_end + 2;
    }
}

fn scan_buffered_chunked(buf: &mut Vec<u8>) -> BufferedChunkedScan {
    let mut pos = 0usize;
    loop {
        match parse_strict_chunk_size(&buf[pos..]) {
            Ok(httparse::Status::Complete((idx, size))) => {
                pos += idx;
                if size == 0 {
                    return match scan_chunk_trailers(&buf[pos..]) {
                        TrailerScan::Complete(t_len) => {
                            buf.drain(..pos + t_len);
                            BufferedChunkedScan::Complete
                        }
                        TrailerScan::Incomplete => BufferedChunkedScan::Incomplete,
                        TrailerScan::TooLarge | TrailerScan::Invalid => {
                            BufferedChunkedScan::Invalid
                        }
                    };
                }
                let Ok(chunk_size) = usize::try_from(size) else {
                    return BufferedChunkedScan::Invalid;
                };
                let Some(next_pos) = pos.checked_add(chunk_size).and_then(|p| p.checked_add(2))
                else {
                    return BufferedChunkedScan::Invalid;
                };
                if buf.len() < next_pos {
                    return BufferedChunkedScan::Incomplete;
                }
                if &buf[pos + chunk_size..next_pos] != b"\r\n" {
                    return BufferedChunkedScan::Invalid;
                }
                pos = next_pos;
            }
            Ok(httparse::Status::Partial) => return BufferedChunkedScan::Incomplete,
            Err(()) => return BufferedChunkedScan::Invalid,
        }
    }
}

async fn consume_immediate_chunked_get_head<S: AsyncRead + Unpin>(
    stream: &mut S,
    buf: &mut Vec<u8>,
) -> ImmediateChunkOutcome {
    let deadline = tokio::time::Instant::now() + Duration::from_millis(20);
    loop {
        match scan_buffered_chunked(buf) {
            BufferedChunkedScan::Complete => return ImmediateChunkOutcome::Complete,
            BufferedChunkedScan::Invalid => return ImmediateChunkOutcome::InvalidOrEof,
            BufferedChunkedScan::Incomplete => {
                if buf.len() >= 64 * 1024 + 4096 {
                    return ImmediateChunkOutcome::Incomplete;
                }
                let mut tmp = [0u8; 4096];
                match tokio::time::timeout_at(deadline, stream.read(&mut tmp)).await {
                    Ok(Ok(0)) | Ok(Err(_)) => return ImmediateChunkOutcome::InvalidOrEof,
                    Ok(Ok(n)) => buf.extend_from_slice(&tmp[..n]),
                    Err(_) => return ImmediateChunkOutcome::Incomplete,
                }
            }
        }
    }
}

#[derive(Clone, Copy)]
pub(crate) struct BodyReadCtx<'a> {
    pub csp_host: Option<&'a str>,
    pub skip_csp: bool,
    pub immediate_chunked_get_head: bool,
}

pub async fn read_http1_body<S: AsyncRead + AsyncWrite + Unpin>(
    stream: &mut S,
    buf: &mut Vec<u8>,
    parts: &Parts,
    framing: BodyFraming,
    max_body_bytes: usize,
    csp_host: Option<&str>,
    skip_csp: bool,
) -> Result<Bytes, Response<Full<Bytes>>> {
    read_http1_body_with_discard(
        stream,
        buf,
        parts,
        framing,
        max_body_bytes,
        BodyReadCtx {
            csp_host,
            skip_csp,
            immediate_chunked_get_head: false,
        },
    )
    .await
    .map(|(bytes, _)| bytes)
}

pub(crate) async fn read_http1_body_with_discard<S: AsyncRead + AsyncWrite + Unpin>(
    stream: &mut S,
    buf: &mut Vec<u8>,
    parts: &Parts,
    framing: BodyFraming,
    max_body_bytes: usize,
    ctx: BodyReadCtx<'_>,
) -> Result<(Bytes, BodyDrainState), Response<Full<Bytes>>> {
    let ignore_get_head_body_limit = matches!(parts.method, Method::GET | Method::HEAD)
        && !crate::proxy::is_websocket_upgrade(&parts.headers);
    if ignore_get_head_body_limit {
        match framing {
            BodyFraming::Empty | BodyFraming::ContentLength(0) => {
                return Ok((Bytes::new(), BodyDrainState::Done));
            }
            BodyFraming::ContentLength(len) => {
                if len > max_body_bytes {
                    return Ok((Bytes::new(), BodyDrainState::Discarded));
                }
                if buf.len() >= len {
                    buf.drain(..len);
                    return Ok((Bytes::new(), BodyDrainState::Done));
                }
                let remaining = len - buf.len();
                buf.clear();
                return Ok((
                    Bytes::new(),
                    BodyDrainState::PendingContentLength(remaining),
                ));
            }
            BodyFraming::Chunked if ctx.immediate_chunked_get_head => {
                let state = match consume_immediate_chunked_get_head(stream, buf).await {
                    ImmediateChunkOutcome::Complete => BodyDrainState::Done,
                    ImmediateChunkOutcome::InvalidOrEof => BodyDrainState::Discarded,
                    ImmediateChunkOutcome::Incomplete => {
                        BodyDrainState::PendingChunked(max_body_bytes)
                    }
                };
                return Ok((Bytes::new(), state));
            }
            BodyFraming::Chunked => {}
        }
    }

    if let BodyFraming::ContentLength(len) = framing
        && len > max_body_bytes
    {
        return Err(payload_too_large(
            max_body_bytes,
            ctx.csp_host,
            ctx.skip_csp,
        ));
    }

    let is_proxied_chunked_get = ignore_get_head_body_limit && framing == BodyFraming::Chunked;
    let timeout_dur = if is_proxied_chunked_get {
        Duration::from_millis(50)
    } else {
        BODY_READ_TIMEOUT
    };
    let deadline = tokio::time::Instant::now() + timeout_dur;
    match tokio::time::timeout_at(
        deadline,
        read_body_inner(
            stream,
            buf,
            framing,
            max_body_bytes,
            ignore_get_head_body_limit,
            ctx.csp_host,
            ctx.skip_csp,
        ),
    )
    .await
    {
        Ok(res) => res,
        Err(_) => {
            if is_proxied_chunked_get {
                Ok((Bytes::new(), BodyDrainState::PendingChunked(max_body_bytes)))
            } else {
                Err(json_error_opts(
                    StatusCode::REQUEST_TIMEOUT,
                    "request_timeout",
                    "Timed out reading request body",
                    ctx.csp_host,
                    ctx.skip_csp,
                ))
            }
        }
    }
}

async fn read_with_deadline<S: AsyncRead + Unpin>(
    stream: &mut S,
    dst: &mut [u8],
    deadline: tokio::time::Instant,
    shutdown_rx: &mut tokio::sync::watch::Receiver<bool>,
) -> Option<usize> {
    if *shutdown_rx.borrow() {
        return None;
    }
    let res = tokio::select! {
        _ = shutdown_rx.changed() => return None,
        res = tokio::time::timeout_at(deadline, stream.read(dst)) => res,
    };
    match res {
        Ok(Ok(n)) if n > 0 => Some(n),
        _ => None,
    }
}

pub(crate) async fn drain_pending_get_head_body<S: AsyncRead + Unpin>(
    stream: &mut S,
    buf: &mut Vec<u8>,
    state: BodyDrainState,
    shutdown_rx: &mut tokio::sync::watch::Receiver<bool>,
) -> bool {
    let deadline = tokio::time::Instant::now() + KEEP_ALIVE_IDLE_TIMEOUT;
    match state {
        BodyDrainState::Done => true,
        BodyDrainState::Discarded => false,
        BodyDrainState::PendingContentLength(mut remaining) => {
            if !buf.is_empty() {
                let take = buf.len().min(remaining);
                buf.drain(..take);
                remaining -= take;
            }
            let mut tmp = [0u8; 4096];
            while remaining > 0 {
                let Some(n) = read_with_deadline(stream, &mut tmp, deadline, shutdown_rx).await
                else {
                    return false;
                };
                if n <= remaining {
                    remaining -= n;
                } else {
                    buf.extend_from_slice(&tmp[remaining..n]);
                    remaining = 0;
                }
            }
            true
        }
        BodyDrainState::PendingChunked(max_drain_bytes) => {
            drain_chunked_stream_to_end(stream, buf, max_drain_bytes, deadline, shutdown_rx).await
        }
    }
}

async fn drain_chunked_stream_to_end<S: AsyncRead + Unpin>(
    stream: &mut S,
    buf: &mut Vec<u8>,
    max_drain_bytes: usize,
    deadline: tokio::time::Instant,
    shutdown_rx: &mut tokio::sync::watch::Receiver<bool>,
) -> bool {
    let mut total_drained = 0usize;
    let mut tmp = [0u8; 4096];
    loop {
        let (consumed, chunk_size) = loop {
            match parse_strict_chunk_size(buf) {
                Ok(httparse::Status::Complete((idx, size))) => {
                    let Ok(sz) = usize::try_from(size) else {
                        return false;
                    };
                    break (idx, sz);
                }
                Ok(httparse::Status::Partial) => {
                    if buf.len() >= MAX_HEADER_BYTES {
                        return false;
                    }
                    let Some(n) = read_with_deadline(stream, &mut tmp, deadline, shutdown_rx).await
                    else {
                        return false;
                    };
                    buf.extend_from_slice(&tmp[..n]);
                }
                Err(()) => return false,
            }
        };
        buf.drain(..consumed);

        if chunk_size == 0 {
            loop {
                match scan_chunk_trailers(buf) {
                    TrailerScan::Complete(t_len) => {
                        buf.drain(..t_len);
                        return true;
                    }
                    TrailerScan::TooLarge | TrailerScan::Invalid => return false,
                    TrailerScan::Incomplete => {
                        let Some(n) =
                            read_with_deadline(stream, &mut tmp, deadline, shutdown_rx).await
                        else {
                            return false;
                        };
                        buf.extend_from_slice(&tmp[..n]);
                    }
                }
            }
        }

        let Some(next_total) = total_drained.checked_add(chunk_size) else {
            return false;
        };
        if next_total > max_drain_bytes {
            return false;
        }
        total_drained = next_total;

        let mut remaining_data = chunk_size;
        if !buf.is_empty() {
            let take = buf.len().min(remaining_data);
            buf.drain(..take);
            remaining_data -= take;
        }
        while remaining_data > 0 {
            let Some(n) = read_with_deadline(stream, &mut tmp, deadline, shutdown_rx).await else {
                return false;
            };
            if n <= remaining_data {
                remaining_data -= n;
            } else {
                buf.extend_from_slice(&tmp[remaining_data..n]);
                remaining_data = 0;
            }
        }
        while buf.len() < 2 {
            let Some(n) = read_with_deadline(stream, &mut tmp, deadline, shutdown_rx).await else {
                return false;
            };
            buf.extend_from_slice(&tmp[..n]);
        }
        if &buf[..2] != b"\r\n" {
            return false;
        }
        buf.drain(..2);
    }
}

async fn read_body_inner<S: AsyncRead + Unpin>(
    stream: &mut S,
    buf: &mut Vec<u8>,
    framing: BodyFraming,
    max_body_bytes: usize,
    ignore_get_head_body_limit: bool,
    csp_host: Option<&str>,
    skip_csp: bool,
) -> Result<(Bytes, BodyDrainState), Response<Full<Bytes>>> {
    match framing {
        BodyFraming::Empty => Ok((Bytes::new(), BodyDrainState::Done)),
        BodyFraming::ContentLength(len) => {
            while buf.len() < len {
                let mut chunk = [0u8; 4096];
                let n = stream.read(&mut chunk).await.map_err(|_| {
                    json_error_opts(
                        StatusCode::BAD_REQUEST,
                        "bad_request",
                        "Failed to read body",
                        csp_host,
                        skip_csp,
                    )
                })?;
                if n == 0 {
                    return Err(json_error_opts(
                        StatusCode::BAD_REQUEST,
                        "bad_request",
                        "Unexpected EOF while reading body",
                        csp_host,
                        skip_csp,
                    ));
                }
                buf.extend_from_slice(&chunk[..n]);
            }
            let body: Vec<u8> = buf.drain(..len).collect();
            Ok((Bytes::from(body), BodyDrainState::Done))
        }
        BodyFraming::Chunked => {
            read_chunked_body(
                stream,
                buf,
                max_body_bytes,
                ignore_get_head_body_limit,
                csp_host,
                skip_csp,
            )
            .await
        }
    }
}

async fn read_chunked_body<S: AsyncRead + Unpin>(
    stream: &mut S,
    buf: &mut Vec<u8>,
    max_body_bytes: usize,
    ignore_get_head_body_limit: bool,
    csp_host: Option<&str>,
    skip_csp: bool,
) -> Result<(Bytes, BodyDrainState), Response<Full<Bytes>>> {
    let mut out = Vec::new();
    loop {
        let (consumed, chunk_size) = loop {
            match parse_strict_chunk_size(buf) {
                Ok(httparse::Status::Complete((idx, size))) => {
                    let size_usize = match usize::try_from(size) {
                        Ok(s) => s,
                        Err(_) => {
                            if ignore_get_head_body_limit {
                                return Ok((Bytes::new(), BodyDrainState::Discarded));
                            }
                            return Err(payload_too_large(max_body_bytes, csp_host, skip_csp));
                        }
                    };
                    break (idx, size_usize);
                }
                Ok(httparse::Status::Partial) => {
                    if buf.len() >= MAX_HEADER_BYTES {
                        return Err(json_error_opts(
                            StatusCode::BAD_REQUEST,
                            "bad_request",
                            "Chunk header exceeds maximum size",
                            csp_host,
                            skip_csp,
                        ));
                    }
                    let mut tmp = [0u8; 4096];
                    let n = stream.read(&mut tmp).await.map_err(|_| {
                        json_error_opts(
                            StatusCode::BAD_REQUEST,
                            "bad_request",
                            "Failed to read chunked body",
                            csp_host,
                            skip_csp,
                        )
                    })?;
                    if n == 0 {
                        return Err(json_error_opts(
                            StatusCode::BAD_REQUEST,
                            "bad_request",
                            "Unexpected EOF in chunked body",
                            csp_host,
                            skip_csp,
                        ));
                    }
                    buf.extend_from_slice(&tmp[..n]);
                }
                Err(()) => {
                    return Err(json_error_opts(
                        StatusCode::BAD_REQUEST,
                        "bad_request",
                        "Malformed chunked body",
                        csp_host,
                        skip_csp,
                    ));
                }
            }
        };
        buf.drain(..consumed);

        if chunk_size == 0 {
            drain_chunk_trailers(stream, buf, csp_host, skip_csp).await?;
            break;
        }

        if out.len().saturating_add(chunk_size) > max_body_bytes {
            if ignore_get_head_body_limit {
                return Ok((Bytes::new(), BodyDrainState::Discarded));
            }
            return Err(payload_too_large(max_body_bytes, csp_host, skip_csp));
        }

        let need = chunk_size + 2;
        while buf.len() < need {
            let mut tmp = [0u8; 4096];
            let n = stream.read(&mut tmp).await.map_err(|_| {
                json_error_opts(
                    StatusCode::BAD_REQUEST,
                    "bad_request",
                    "Failed to read chunk data",
                    csp_host,
                    skip_csp,
                )
            })?;
            if n == 0 {
                return Err(json_error_opts(
                    StatusCode::BAD_REQUEST,
                    "bad_request",
                    "Unexpected EOF in chunk data",
                    csp_host,
                    skip_csp,
                ));
            }
            buf.extend_from_slice(&tmp[..n]);
        }
        out.extend_from_slice(&buf[..chunk_size]);
        if &buf[chunk_size..chunk_size + 2] != b"\r\n" {
            return Err(json_error_opts(
                StatusCode::BAD_REQUEST,
                "bad_request",
                "Missing CRLF after chunk",
                csp_host,
                skip_csp,
            ));
        }
        buf.drain(..need);
    }
    Ok((Bytes::from(out), BodyDrainState::Done))
}

async fn drain_chunk_trailers<S: AsyncRead + Unpin>(
    stream: &mut S,
    buf: &mut Vec<u8>,
    csp_host: Option<&str>,
    skip_csp: bool,
) -> Result<(), Response<Full<Bytes>>> {
    loop {
        match scan_chunk_trailers(buf) {
            TrailerScan::Complete(consumed) => {
                buf.drain(..consumed);
                return Ok(());
            }
            TrailerScan::TooLarge => {
                return Err(json_error_opts(
                    StatusCode::REQUEST_HEADER_FIELDS_TOO_LARGE,
                    "bad_request",
                    "Chunk trailers exceed maximum size",
                    csp_host,
                    skip_csp,
                ));
            }
            TrailerScan::Invalid => {
                return Err(json_error_opts(
                    StatusCode::BAD_REQUEST,
                    "bad_request",
                    "Malformed chunk trailers",
                    csp_host,
                    skip_csp,
                ));
            }
            TrailerScan::Incomplete => {}
        }
        let mut tmp = [0u8; 1024];
        let n = stream.read(&mut tmp).await.map_err(|_| {
            json_error_opts(
                StatusCode::BAD_REQUEST,
                "bad_request",
                "Failed to read chunk trailer",
                csp_host,
                skip_csp,
            )
        })?;
        if n == 0 {
            return Err(json_error_opts(
                StatusCode::BAD_REQUEST,
                "bad_request",
                "Unexpected EOF in chunk trailers",
                csp_host,
                skip_csp,
            ));
        }
        buf.extend_from_slice(&tmp[..n]);
    }
}

fn payload_too_large(
    max_size: usize,
    csp_host: Option<&str>,
    skip_csp: bool,
) -> Response<Full<Bytes>> {
    json_error_opts(
        StatusCode::PAYLOAD_TOO_LARGE,
        "payload_too_large",
        &format!("Request body exceeds maximum size of {max_size} bytes"),
        csp_host,
        skip_csp,
    )
}

pub async fn finish_early_response<S: AsyncRead + AsyncWrite + Unpin>(stream: &mut S) {
    let _ = stream.shutdown().await;
    let mut drain = [0u8; 4096];
    let _ = tokio::time::timeout(Duration::from_millis(50), async {
        let mut total = 0usize;
        while total < 2 * 1024 * 1024 {
            match stream.read(&mut drain).await {
                Ok(0) | Err(_) => break,
                Ok(n) => total += n,
            }
        }
    })
    .await;
}

fn is_bodyless_response(status: StatusCode, is_head: bool) -> bool {
    is_head
        || status.is_informational()
        || status == StatusCode::NO_CONTENT
        || status == StatusCode::NOT_MODIFIED
}

pub async fn write_buffered_response<S: AsyncWrite + Unpin>(
    stream: &mut S,
    response: Response<Full<Bytes>>,
    is_head: bool,
    keep_alive: bool,
    _req_version: Version,
) -> std::io::Result<()> {
    let (parts, body) = response.into_parts();
    let body_bytes = body.into_inner().unwrap_or_default();
    let bodyless = is_bodyless_response(parts.status, is_head);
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
    if !bodyless {
        head.extend_from_slice(format!("content-length: {}\r\n", body_bytes.len()).as_bytes());
    }
    head.extend_from_slice(if keep_alive {
        b"connection: keep-alive\r\n\r\n"
    } else {
        b"connection: close\r\n\r\n"
    });

    stream.write_all(&head).await?;
    if !bodyless && !body_bytes.is_empty() {
        stream.write_all(&body_bytes).await?;
    }
    stream.flush().await
}

pub async fn write_streamed_response<S: AsyncRead + AsyncWrite + Unpin>(
    stream: &mut S,
    read_buf: &mut Vec<u8>,
    response: Response<Incoming>,
    mut upstream_conn: Option<PinnedUpstreamConn>,
    is_head: bool,
    keep_alive: bool,
    req_version: Version,
) -> std::io::Result<bool> {
    let (parts, mut body) = response.into_parts();
    let hop_headers = parse_connection_headers(&parts.headers);
    let upstream_cl = parts
        .headers
        .get(CONTENT_LENGTH)
        .and_then(|v| v.to_str().ok())
        .map(|s| s.to_string());

    let bodyless = is_bodyless_response(parts.status, is_head);
    let use_chunked = !bodyless && upstream_cl.is_none() && req_version == Version::HTTP_11;
    let raw_unframed = !bodyless && upstream_cl.is_none() && req_version == Version::HTTP_10;
    let out_keep_alive = keep_alive && !raw_unframed;

    let reason = parts.status.canonical_reason().unwrap_or("");
    let mut head = format!("HTTP/1.1 {} {reason}\r\n", parts.status.as_u16()).into_bytes();
    for (name, value) in &parts.headers {
        let lower = name.as_str().to_ascii_lowercase();
        if lower == "content-length"
            || lower == "transfer-encoding"
            || lower == "connection"
            || hop_headers.contains(&lower)
            || matches!(
                lower.as_str(),
                "keep-alive"
                    | "proxy-authenticate"
                    | "proxy-authorization"
                    | "te"
                    | "trailer"
                    | "upgrade"
            )
        {
            continue;
        }
        head.extend_from_slice(name.as_str().as_bytes());
        head.extend_from_slice(b": ");
        head.extend_from_slice(value.as_bytes());
        head.extend_from_slice(b"\r\n");
    }

    if let Some(cl) = upstream_cl {
        head.extend_from_slice(format!("content-length: {cl}\r\n").as_bytes());
    } else if use_chunked {
        head.extend_from_slice(b"transfer-encoding: chunked\r\n");
    }

    head.extend_from_slice(if out_keep_alive {
        b"connection: keep-alive\r\n\r\n"
    } else {
        b"connection: close\r\n\r\n"
    });

    stream.write_all(&head).await?;
    stream.flush().await?;

    if bodyless {
        return Ok(out_keep_alive);
    }

    let mut conn_done = upstream_conn.is_none();
    let mut probe = [0u8; 512];
    loop {
        let watch_client = read_buf.len() < MAX_HEADER_BYTES;
        let max_read = MAX_HEADER_BYTES
            .saturating_sub(read_buf.len())
            .min(probe.len());
        let frame_res = tokio::select! {
            next_frame = body.frame() => match next_frame {
                Some(res) => res,
                None => break,
            },
            conn_res = async {
                match upstream_conn.as_mut() {
                    Some(conn) => conn.await,
                    None => std::future::pending().await,
                }
            }, if !conn_done => {
                conn_done = true;
                if conn_res.is_err() {
                    return Ok(false);
                }
                continue;
            },
            read_res = stream.read(&mut probe[..max_read]), if watch_client => match read_res {
                Ok(0) | Err(_) => return Ok(false),
                Ok(n) => {
                    read_buf.extend_from_slice(&probe[..n]);
                    continue;
                }
            }
        };
        let Ok(frame) = frame_res else {
            return Ok(false);
        };
        if let Ok(data) = frame.into_data()
            && !data.is_empty()
        {
            if use_chunked {
                let prefix = format!("{:x}\r\n", data.len());
                stream.write_all(prefix.as_bytes()).await?;
                stream.write_all(&data).await?;
                stream.write_all(b"\r\n").await?;
            } else {
                stream.write_all(&data).await?;
            }
            stream.flush().await?;
        }
    }

    if use_chunked {
        stream.write_all(b"0\r\n\r\n").await?;
        stream.flush().await?;
    }

    Ok(out_keep_alive)
}
