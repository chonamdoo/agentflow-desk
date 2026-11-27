use std::collections::HashSet;
use std::time::Duration;

use bytes::Bytes;
use http::header::{CONNECTION, COOKIE, HOST, ORIGIN, SET_COOKIE, UPGRADE};
use http::{HeaderMap, HeaderName, HeaderValue, Request, StatusCode, Uri};
use http_body_util::Full;
use hyper::Response;
use hyper::body::Incoming;
use hyper_util::rt::TokioIo;
use thiserror::Error;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

use crate::auth::{is_valid_csp_host, strip_query_param, with_csp_header};
use crate::routes_wave0::json_error;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
const RESPONSE_HEADER_TIMEOUT: Duration = Duration::from_secs(30);
const MAX_UPSTREAM_HEADER_BYTES: usize = 64 * 1024;

const HOP_BY_HOP_HEADERS: &[&str] = &[
    "connection",
    "keep-alive",
    "proxy-authenticate",
    "proxy-authorization",
    "te",
    "trailer",
    "transfer-encoding",
    "upgrade",
];

#[derive(Debug, Clone)]
pub struct UpstreamTarget {
    pub host: String,
    pub port: u16,
    pub base_path: String,
    pub authority: String,
}

#[derive(Debug, Error)]
pub enum ProxyConfigError {
    #[error("invalid legacy upstream URL '{0}': expected http://<host>[:<port>][/<path>]")]
    InvalidUrl(String),
    #[error("unsupported legacy upstream scheme '{0}': only http is supported")]
    UnsupportedScheme(String),
}

pub enum ProxyOutcome {
    Streamed(Response<Incoming>),
    Buffered(Response<Full<Bytes>>),
}

impl UpstreamTarget {
    pub fn parse(raw: &str) -> Result<Self, ProxyConfigError> {
        let uri: Uri = raw
            .trim()
            .parse()
            .map_err(|_| ProxyConfigError::InvalidUrl(raw.to_string()))?;
        let scheme = uri
            .scheme_str()
            .ok_or_else(|| ProxyConfigError::InvalidUrl(raw.to_string()))?;
        if !scheme.eq_ignore_ascii_case("http") {
            return Err(ProxyConfigError::UnsupportedScheme(scheme.to_string()));
        }
        let authority = uri
            .authority()
            .ok_or_else(|| ProxyConfigError::InvalidUrl(raw.to_string()))?;
        let host = authority.host().to_string();
        if host.is_empty() {
            return Err(ProxyConfigError::InvalidUrl(raw.to_string()));
        }
        let port = authority.port_u16().unwrap_or(80);
        let base_path = uri.path().trim_end_matches('/').to_string();
        Ok(Self {
            host,
            port,
            base_path,
            authority: authority.as_str().to_string(),
        })
    }

    pub fn target_uri(&self, req_uri: &Uri, strip_token: bool) -> Result<Uri, http::uri::InvalidUri> {
        let pq = if strip_token {
            strip_query_param(req_uri.path(), req_uri.query(), "token")
        } else {
            req_uri
                .path_and_query()
                .map_or("/", |value| value.as_str())
                .to_string()
        };
        let joined = if self.base_path.is_empty() {
            pq
        } else {
            format!("{}{}", self.base_path, pq)
        };
        joined.parse()
    }
}

pub fn is_websocket_upgrade(headers: &HeaderMap) -> bool {
    let has_upgrade_conn = headers.get_all(CONNECTION).iter().any(|val| {
        val.to_str().is_ok_and(|raw| {
            raw.split(',')
                .any(|tok| tok.trim().eq_ignore_ascii_case("upgrade"))
        })
    });
    let has_ws_upgrade = headers
        .get(UPGRADE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.trim().eq_ignore_ascii_case("websocket"));
    has_upgrade_conn && has_ws_upgrade
}

pub async fn forward_request(
    upstream: &UpstreamTarget,
    req: Request<Full<Bytes>>,
    rust_port: u16,
    csp_host: Option<&str>,
    strip_token: bool,
) -> ProxyOutcome {
    let connect_addr = format!("{}:{}", upstream.host, upstream.port);
    let stream = match tokio::time::timeout(CONNECT_TIMEOUT, TcpStream::connect(&connect_addr)).await
    {
        Ok(Ok(stream)) => stream,
        Ok(Err(err)) => {
            return ProxyOutcome::Buffered(json_error(
                StatusCode::BAD_GATEWAY,
                "bad_gateway",
                &format!("Failed to connect to legacy upstream: {err}"),
                csp_host,
            ));
        }
        Err(_) => {
            return ProxyOutcome::Buffered(json_error(
                StatusCode::GATEWAY_TIMEOUT,
                "gateway_timeout",
                "Timed out connecting to legacy upstream",
                csp_host,
            ));
        }
    };

    let io = TokioIo::new(stream);
    let (mut sender, conn) = match hyper::client::conn::http1::handshake(io).await {
        Ok(pair) => pair,
        Err(err) => {
            return ProxyOutcome::Buffered(json_error(
                StatusCode::BAD_GATEWAY,
                "bad_gateway",
                &format!("Upstream HTTP handshake failed: {err}"),
                csp_host,
            ));
        }
    };
    tokio::spawn(async move {
        let _ = conn.await;
    });

    let (parts, body) = req.into_parts();
    let target_uri = match upstream.target_uri(&parts.uri, strip_token) {
        Ok(uri) => uri,
        Err(err) => {
            return ProxyOutcome::Buffered(json_error(
                StatusCode::BAD_REQUEST,
                "bad_request",
                &format!("Invalid target URI: {err}"),
                csp_host,
            ));
        }
    };

    let dynamic_hop_headers = parse_connection_headers(&parts.headers);
    let mut outbound = Request::builder().method(parts.method).uri(target_uri);
    for (name, value) in &parts.headers {
        let lower = name.as_str().to_ascii_lowercase();
        if lower == "host"
            || lower == "content-length"
            || HOP_BY_HOP_HEADERS.contains(&lower.as_str())
            || dynamic_hop_headers.contains(&lower)
        {
            continue;
        }
        if lower == "origin"
            && let Ok(origin_str) = value.to_str()
        {
            let rewritten = rewrite_origin_for_upstream(origin_str, rust_port, upstream.port);
            outbound = outbound.header(ORIGIN, rewritten);
            continue;
        }
        if lower == "cookie"
            && let Ok(cookie_str) = value.to_str()
        {
            let translated = translate_cookie_header(cookie_str, rust_port, upstream.port);
            outbound = outbound.header(COOKIE, translated);
            continue;
        }
        outbound = outbound.header(name, value);
    }
    outbound = outbound.header(HOST, &upstream.authority);

    let outbound_req = match outbound.body(body) {
        Ok(req) => req,
        Err(err) => {
            return ProxyOutcome::Buffered(json_error(
                StatusCode::BAD_GATEWAY,
                "bad_gateway",
                &format!("Failed to build upstream request: {err}"),
                csp_host,
            ));
        }
    };

    let upstream_res =
        match tokio::time::timeout(RESPONSE_HEADER_TIMEOUT, sender.send_request(outbound_req))
            .await
        {
            Ok(Ok(res)) => res,
            Ok(Err(err)) => {
                return ProxyOutcome::Buffered(json_error(
                    StatusCode::BAD_GATEWAY,
                    "bad_gateway",
                    &format!("Upstream request failed: {err}"),
                    csp_host,
                ));
            }
            Err(_) => {
                return ProxyOutcome::Buffered(json_error(
                    StatusCode::GATEWAY_TIMEOUT,
                    "gateway_timeout",
                    "Upstream response timed out",
                    csp_host,
                ));
            }
        };

    let (mut res_parts, res_body) = upstream_res.into_parts();
    translate_response_headers(
        &mut res_parts.headers,
        upstream.port,
        rust_port,
        &upstream.authority,
        csp_host,
    );
    let rebuilt = Response::from_parts(res_parts, res_body);
    ProxyOutcome::Streamed(with_csp_header(rebuilt, csp_host))
}

pub async fn forward_websocket_upgrade(
    upstream: &UpstreamTarget,
    parts: &http::request::Parts,
    mut client_stream: TcpStream,
    client_leftover: &[u8],
    rust_port: u16,
    csp_host: Option<&str>,
    strip_token: bool,
) {
    let connect_addr = format!("{}:{}", upstream.host, upstream.port);
    let mut upstream_stream =
        match tokio::time::timeout(CONNECT_TIMEOUT, TcpStream::connect(&connect_addr)).await {
            Ok(Ok(stream)) => stream,
            Ok(Err(err)) => {
                let err_resp = json_error(
                    StatusCode::BAD_GATEWAY,
                    "bad_gateway",
                    &format!("Failed to connect to legacy upstream for WebSocket: {err}"),
                    csp_host,
                );
                let _ = crate::http1::write_buffered_response(
                    &mut client_stream,
                    err_resp,
                    false,
                    false,
                    parts.version,
                )
                .await;
                return;
            }
            Err(_) => {
                let err_resp = json_error(
                    StatusCode::GATEWAY_TIMEOUT,
                    "gateway_timeout",
                    "Timed out connecting to legacy upstream for WebSocket",
                    csp_host,
                );
                let _ = crate::http1::write_buffered_response(
                    &mut client_stream,
                    err_resp,
                    false,
                    false,
                    parts.version,
                )
                .await;
                return;
            }
        };

    let target_uri = match upstream.target_uri(&parts.uri, strip_token) {
        Ok(uri) => uri,
        Err(err) => {
            let err_resp = json_error(
                StatusCode::BAD_REQUEST,
                "bad_request",
                &format!("Invalid target URI: {err}"),
                csp_host,
            );
            let _ = crate::http1::write_buffered_response(
                &mut client_stream,
                err_resp,
                false,
                false,
                parts.version,
            )
            .await;
            return;
        }
    };

    let mut req_head = format!(
        "{} {} HTTP/1.1\r\nhost: {}\r\n",
        parts.method.as_str(),
        target_uri,
        upstream.authority
    );
    for (name, value) in &parts.headers {
        let lower = name.as_str().to_ascii_lowercase();
        if lower == "host" {
            continue;
        }
        let Ok(val_str) = value.to_str() else {
            continue;
        };
        let mapped = if lower == "origin" {
            rewrite_origin_for_upstream(val_str, rust_port, upstream.port)
        } else if lower == "cookie" {
            translate_cookie_header(val_str, rust_port, upstream.port)
        } else {
            val_str.to_string()
        };
        req_head.push_str(name.as_str());
        req_head.push_str(": ");
        req_head.push_str(&mapped);
        req_head.push_str("\r\n");
    }
    req_head.push_str("\r\n");

    if upstream_stream.write_all(req_head.as_bytes()).await.is_err()
        || (!client_leftover.is_empty()
            && upstream_stream.write_all(client_leftover).await.is_err())
        || upstream_stream.flush().await.is_err()
    {
        return;
    }

    let mut up_buf = Vec::with_capacity(4096);
    let read_res = tokio::time::timeout(RESPONSE_HEADER_TIMEOUT, async {
        loop {
            let mut headers = vec![httparse::EMPTY_HEADER; 2000];
            let mut resp = httparse::Response::new(&mut headers);
            match resp.parse(&up_buf) {
                Ok(httparse::Status::Complete(head_len)) => {
                    let code = resp.code.unwrap_or(502);
                    let reason = resp.reason.unwrap_or("").to_string();
                    let pairs: Vec<(String, Vec<u8>)> = resp
                        .headers
                        .iter()
                        .map(|h| (h.name.to_string(), h.value.to_vec()))
                        .collect();
                    return Ok((head_len, code, reason, pairs));
                }
                Ok(httparse::Status::Partial) => {
                    if up_buf.len() >= MAX_UPSTREAM_HEADER_BYTES {
                        return Err("Upstream response headers exceed maximum size");
                    }
                    let mut chunk = [0u8; 4096];
                    match upstream_stream.read(&mut chunk).await {
                        Ok(0) => return Err("Upstream closed before completing handshake"),
                        Ok(n) => up_buf.extend_from_slice(&chunk[..n]),
                        Err(_) => return Err("Upstream socket read failed"),
                    }
                }
                Err(_) => return Err("Malformed upstream HTTP response"),
            }
        }
    })
    .await;

    let (head_len, code, reason, pairs) = match read_res {
        Ok(Ok(parsed)) => parsed,
        Ok(Err(msg)) => {
            let err_resp = json_error(StatusCode::BAD_GATEWAY, "bad_gateway", msg, csp_host);
            let _ = crate::http1::write_buffered_response(
                &mut client_stream,
                err_resp,
                false,
                false,
                parts.version,
            )
            .await;
            return;
        }
        Err(_) => {
            let err_resp = json_error(
                StatusCode::GATEWAY_TIMEOUT,
                "gateway_timeout",
                "Upstream WebSocket handshake timed out",
                csp_host,
            );
            let _ = crate::http1::write_buffered_response(
                &mut client_stream,
                err_resp,
                false,
                false,
                parts.version,
            )
            .await;
            return;
        }
    };

    let mut resp_head = format!("HTTP/1.1 {code} {reason}\r\n");
    for (name, val) in pairs {
        if name.eq_ignore_ascii_case("set-cookie") {
            let translated = translate_set_cookie_bytes(&val, upstream.port, rust_port);
            resp_head.push_str(&name);
            resp_head.push_str(": ");
            let _ = client_stream.write_all(resp_head.as_bytes()).await;
            resp_head.clear();
            let _ = client_stream.write_all(&translated).await;
            resp_head.push_str("\r\n");
            continue;
        }
        let Ok(val_str) = std::str::from_utf8(&val) else {
            continue;
        };
        let out_val = if name.eq_ignore_ascii_case("content-security-policy") {
            rewrite_csp_host(val_str, &upstream.authority, csp_host)
        } else {
            val_str.to_string()
        };
        resp_head.push_str(&name);
        resp_head.push_str(": ");
        resp_head.push_str(&out_val);
        resp_head.push_str("\r\n");
    }
    resp_head.push_str("\r\n");

    let upstream_leftover = &up_buf[head_len..];
    let mut initial_out = resp_head.into_bytes();
    initial_out.extend_from_slice(upstream_leftover);
    if client_stream.write_all(&initial_out).await.is_err() {
        return;
    }
    if client_stream.flush().await.is_err() {
        return;
    }

    if code == 101 {
        let _ = tokio::io::copy_bidirectional(&mut client_stream, &mut upstream_stream).await;
    } else {
        let _ = tokio::io::copy(&mut upstream_stream, &mut client_stream).await;
    }
}

pub fn not_found_response(csp_host: Option<&str>) -> Response<Full<Bytes>> {
    json_error(StatusCode::NOT_FOUND, "not_found", "Not found", csp_host)
}

pub fn rewrite_origin_for_upstream(origin: &str, from_port: u16, to_port: u16) -> String {
    let hosts = ["127.0.0.1", "localhost", "[::1]"];
    for host in hosts {
        let from_origin = format!("http://{host}:{from_port}");
        if origin == from_origin {
            return format!("http://{host}:{to_port}");
        }
    }
    origin.to_string()
}

pub fn translate_cookie_header(raw: &str, from_port: u16, to_port: u16) -> String {
    let from_name = format!("codeden_token_{from_port}");
    let to_name = format!("codeden_token_{to_port}");
    raw.split(';')
        .map(|part| {
            let trimmed = part.trim();
            if let Some((name, val)) = trimmed.split_once('=')
                && name.trim() == from_name
            {
                return format!("{to_name}={}", val.trim());
            }
            trimmed.to_string()
        })
        .collect::<Vec<_>>()
        .join("; ")
}

pub fn translate_set_cookie_bytes(raw: &[u8], from_port: u16, to_port: u16) -> Vec<u8> {
    let from_prefix = format!("codeden_token_{from_port}=");
    let to_prefix = format!("codeden_token_{to_port}=");
    if let Some(rest) = raw.strip_prefix(from_prefix.as_bytes()) {
        let mut out = to_prefix.into_bytes();
        out.extend_from_slice(rest);
        out
    } else {
        raw.to_vec()
    }
}

pub fn rewrite_csp_host(
    raw_csp: &str,
    upstream_authority: &str,
    rust_host: Option<&str>,
) -> String {
    let Some(target) = rust_host.filter(|h| is_valid_csp_host(h)) else {
        return raw_csp.to_string();
    };
    let mut updated = raw_csp.to_string();
    for scheme in ["ws://", "wss://"] {
        let from = format!("{scheme}{upstream_authority}");
        let to = format!("{scheme}{target}");
        updated = updated.replace(&from, &to);
    }
    updated
}

fn translate_response_headers(
    headers: &mut HeaderMap,
    from_port: u16,
    to_port: u16,
    upstream_authority: &str,
    csp_host: Option<&str>,
) {
    let mut updated_cookies = Vec::new();
    for value in headers.get_all(SET_COOKIE) {
        updated_cookies.push(translate_set_cookie_bytes(value.as_bytes(), from_port, to_port));
    }
    if !updated_cookies.is_empty() {
        headers.remove(SET_COOKIE);
        for cookie_bytes in updated_cookies {
            if let Ok(val) = HeaderValue::from_bytes(&cookie_bytes) {
                headers.append(SET_COOKIE, val);
            }
        }
    }

    let csp_name = HeaderName::from_static("content-security-policy");
    if let Some(existing) = headers.get(&csp_name).and_then(|v| v.to_str().ok()) {
        let rewritten = rewrite_csp_host(existing, upstream_authority, csp_host);
        if let Ok(val) = HeaderValue::from_str(&rewritten) {
            headers.insert(csp_name, val);
        }
    }
}

pub fn parse_connection_headers(headers: &HeaderMap) -> HashSet<String> {
    let mut result = HashSet::new();
    for val in headers.get_all(CONNECTION) {
        if let Ok(raw) = val.to_str() {
            for token in raw.split(',') {
                let trimmed = token.trim().to_ascii_lowercase();
                if !trimmed.is_empty() {
                    result.insert(trimmed);
                }
            }
        }
    }
    result
}
