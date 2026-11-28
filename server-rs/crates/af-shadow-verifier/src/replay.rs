use std::collections::BTreeMap;
use std::time::Duration;

use bytes::Bytes;
use http::header::{AUTHORIZATION, CONTENT_TYPE, HOST};
use http::{HeaderMap, HeaderName, HeaderValue, Method, Request, Uri};
use http_body_util::{BodyExt, Full};
use hyper_util::rt::TokioIo;
use sha2::{Digest, Sha256};
use thiserror::Error;
use tokio::net::TcpStream;
use tokio::time::timeout;

use crate::cassette::{CassetteCase, REDACTED_VALUE, RecordedHttpCase, is_sensitive_header};
use crate::diff::redact::redact_location_preview;
use crate::diff::{
    DiffReport, HeaderCompareOptions, HttpResponseSnapshot, Mismatch,
    compare_http_responses_with_options, compare_ws_transcripts_with_options, make_mismatch,
};
use crate::replay_ws::{WsSessionOutcome, run_ws_session};

const HTTP_TIMEOUT: Duration = Duration::from_secs(15);
const MAX_HTTP_RESPONSE_BODY_BYTES: usize = 4 * 1024 * 1024;

#[derive(Debug, Error)]
pub enum ReplayError {
    #[error("cassette contains zero cases")]
    EmptyCassette,
    #[error("case {case_id} requires bearer auth but no token was provided")]
    MissingToken { case_id: String },
    #[error("invalid target URL {url}: {message}")]
    InvalidUrl { url: String, message: String },
    #[error("invalid HTTP method {method} in case {case_id}: {message}")]
    InvalidMethod {
        case_id: String,
        method: String,
        message: String,
    },
    #[error("invalid header {name} in case {case_id}: {message}")]
    InvalidHeader {
        case_id: String,
        name: String,
        message: String,
    },
    #[error("transport error for {target} ({case_id}): {message}")]
    Transport {
        target: String,
        case_id: String,
        message: String,
    },
}

#[derive(Debug, Clone)]
pub(crate) struct ParsedTarget {
    pub host_header: String,
    pub port: u16,
    pub connect_addr: String,
    pub base_path: String,
    pub is_ws: bool,
}

fn parse_target_url(raw: &str) -> Result<ParsedTarget, ReplayError> {
    let uri: Uri = raw
        .parse()
        .map_err(|err: http::uri::InvalidUri| ReplayError::InvalidUrl {
            url: redact_location_preview(raw),
            message: err.to_string(),
        })?;
    let scheme = uri.scheme_str().unwrap_or("http");
    let is_ws = match scheme {
        "http" => false,
        "ws" => true,
        other => {
            return Err(ReplayError::InvalidUrl {
                url: redact_location_preview(raw),
                message: format!("unsupported scheme {other}"),
            });
        }
    };
    let authority = uri.authority().ok_or_else(|| ReplayError::InvalidUrl {
        url: redact_location_preview(raw),
        message: "missing host in URL".to_string(),
    })?;
    if authority.as_str().contains('@') || authority.as_str().contains("%40") {
        return Err(ReplayError::InvalidUrl {
            url: redact_location_preview(raw),
            message: "target URL must not contain userinfo".to_string(),
        });
    }
    let host = authority.host();
    let port = authority.port_u16().unwrap_or(80);
    let connect_addr = if host.contains(':') && !host.starts_with('[') {
        format!("[{host}]:{port}")
    } else {
        format!("{host}:{port}")
    };
    let base_path = uri.path().trim_end_matches('/').to_string();
    Ok(ParsedTarget {
        host_header: authority.as_str().to_string(),
        port,
        connect_addr,
        base_path,
        is_ws,
    })
}

pub(crate) fn join_request_path(base_path: &str, case_path: &str) -> String {
    let normalized_case = if case_path.starts_with('/') {
        case_path.to_string()
    } else {
        format!("/{case_path}")
    };
    if base_path.is_empty() {
        normalized_case
    } else {
        format!("{base_path}{normalized_case}")
    }
}

pub fn is_valid_bearer_header_token(tok: &str) -> bool {
    tok.is_ascii() && HeaderValue::from_str(&format!("Bearer {tok}")).is_ok()
}

fn apply_headers(
    case_id: &str,
    headers: &BTreeMap<String, String>,
    auth: Option<&str>,
    token: Option<&str>,
    has_json_body: bool,
    target_headers: &mut HeaderMap,
) -> Result<(), ReplayError> {
    let mut has_content_type = false;
    for (name, value) in headers {
        if name.eq_ignore_ascii_case("content-length") {
            continue;
        }
        if is_sensitive_header(name) && value == REDACTED_VALUE {
            continue;
        }
        if name.eq_ignore_ascii_case("content-type") {
            has_content_type = true;
        }
        let header_name =
            HeaderName::from_bytes(name.as_bytes()).map_err(|err| ReplayError::InvalidHeader {
                case_id: case_id.to_string(),
                name: name.clone(),
                message: err.to_string(),
            })?;
        let header_value =
            HeaderValue::from_str(value).map_err(|err| ReplayError::InvalidHeader {
                case_id: case_id.to_string(),
                name: name.clone(),
                message: err.to_string(),
            })?;
        target_headers.insert(header_name, header_value);
    }

    if has_json_body && !has_content_type {
        target_headers.insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
    }

    if auth == Some("bearer") {
        let tok = token
            .filter(|t| !t.is_empty())
            .ok_or_else(|| ReplayError::MissingToken {
                case_id: case_id.to_string(),
            })?;
        if !is_valid_bearer_header_token(tok) {
            return Err(ReplayError::InvalidHeader {
                case_id: case_id.to_string(),
                name: "authorization".to_string(),
                message: "invalid bearer token header value".to_string(),
            });
        }
        let bearer = format!("Bearer {tok}");
        let header_value =
            HeaderValue::from_str(&bearer).map_err(|err| ReplayError::InvalidHeader {
                case_id: case_id.to_string(),
                name: "authorization".to_string(),
                message: err.to_string(),
            })?;
        target_headers.insert(AUTHORIZATION, header_value);
    }

    Ok(())
}

fn sha256_hex_lower(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(64);
    for b in digest {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 0x0f) as usize] as char);
    }
    out
}

pub(crate) fn collect_response_headers(headers: &HeaderMap) -> BTreeMap<String, String> {
    let mut out: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for (name, value) in headers {
        let key = name.as_str().to_ascii_lowercase();
        let val = value
            .to_str()
            .map(|s| s.trim().to_string())
            .unwrap_or_else(|_| {
                let bytes = value.as_bytes();
                format!(
                    "\x00<non-ascii:len={},sha256={}>",
                    bytes.len(),
                    sha256_hex_lower(bytes)
                )
            });
        out.entry(key).or_default().push(val);
    }
    let mut merged = BTreeMap::new();
    for (key, values) in out {
        let sep = if key == "set-cookie" { "\n" } else { ", " };
        merged.insert(key, values.join(sep));
    }
    merged
}

async fn read_bounded_http_body(
    mut body: hyper::body::Incoming,
    max_bytes: usize,
    target: &ParsedTarget,
    case_id: &str,
) -> Result<Vec<u8>, ReplayError> {
    let mut out = Vec::new();
    while let Some(frame_res) = body.frame().await {
        let frame = frame_res.map_err(|err| ReplayError::Transport {
            target: target.connect_addr.clone(),
            case_id: case_id.to_string(),
            message: err.to_string(),
        })?;
        if let Some(chunk) = frame.data_ref() {
            if out.len().saturating_add(chunk.len()) > max_bytes {
                return Err(ReplayError::Transport {
                    target: target.connect_addr.clone(),
                    case_id: case_id.to_string(),
                    message: format!("HTTP response body exceeded {max_bytes} byte limit"),
                });
            }
            out.extend_from_slice(chunk);
        }
    }
    Ok(out)
}

fn parse_early_content_length(headers: &HeaderMap) -> Option<usize> {
    let mut expected: Option<usize> = None;
    for raw_val in headers.get_all(http::header::CONTENT_LENGTH) {
        let s = raw_val.to_str().ok()?;
        for part in s.split(',') {
            let parsed = part.trim().parse::<usize>().ok()?;
            if let Some(prev) = expected {
                if prev != parsed {
                    return None;
                }
            } else {
                expected = Some(parsed);
            }
        }
    }
    expected
}

async fn send_http_request(
    target: &ParsedTarget,
    case: &RecordedHttpCase,
    token: Option<&str>,
) -> Result<HttpResponseSnapshot, ReplayError> {
    send_http_request_with_body_limit(target, case, token, MAX_HTTP_RESPONSE_BODY_BYTES).await
}

async fn send_http_request_with_body_limit(
    target: &ParsedTarget,
    case: &RecordedHttpCase,
    token: Option<&str>,
    max_body_bytes: usize,
) -> Result<HttpResponseSnapshot, ReplayError> {
    if target.is_ws {
        return Err(ReplayError::InvalidUrl {
            url: redact_location_preview(&target.host_header),
            message: "expected http target URL for HTTP case".to_string(),
        });
    }
    let method: Method = case
        .method
        .parse()
        .map_err(
            |err: http::method::InvalidMethod| ReplayError::InvalidMethod {
                case_id: case.id.clone(),
                method: case.method.clone(),
                message: err.to_string(),
            },
        )?;
    let is_head = method == Method::HEAD;
    let request_path = join_request_path(&target.base_path, &case.path);
    let body_bytes = case
        .body
        .as_ref()
        .map(|b| Bytes::from(b.as_bytes().to_vec()))
        .unwrap_or_default();
    let trimmed_body = case.body.as_deref().map(str::trim).unwrap_or("");
    let has_json_body = trimmed_body.starts_with('{') || trimmed_body.starts_with('[');

    let mut builder = Request::builder().method(method).uri(request_path);
    {
        let headers = builder
            .headers_mut()
            .ok_or_else(|| ReplayError::Transport {
                target: target.connect_addr.clone(),
                case_id: case.id.clone(),
                message: "failed to access request headers".to_string(),
            })?;
        let host_val = HeaderValue::from_str(&target.host_header).map_err(|err| {
            ReplayError::InvalidHeader {
                case_id: case.id.clone(),
                name: "host".to_string(),
                message: err.to_string(),
            }
        })?;
        headers.insert(HOST, host_val);
        apply_headers(
            &case.id,
            &case.headers,
            case.auth.as_deref(),
            token,
            has_json_body,
            headers,
        )?;
    }
    let req = builder
        .body(Full::new(body_bytes))
        .map_err(|err| ReplayError::Transport {
            target: target.connect_addr.clone(),
            case_id: case.id.clone(),
            message: err.to_string(),
        })?;

    timeout(HTTP_TIMEOUT, async {
        let stream = TcpStream::connect(&target.connect_addr)
            .await
            .map_err(|err| ReplayError::Transport {
                target: target.connect_addr.clone(),
                case_id: case.id.clone(),
                message: err.to_string(),
            })?;
        let io = TokioIo::new(stream);
        let (mut sender, conn) =
            hyper::client::conn::http1::handshake(io)
                .await
                .map_err(|err| ReplayError::Transport {
                    target: target.connect_addr.clone(),
                    case_id: case.id.clone(),
                    message: err.to_string(),
                })?;
        tokio::spawn(async move {
            let _ = conn.await;
        });
        let res = sender
            .send_request(req)
            .await
            .map_err(|err| ReplayError::Transport {
                target: target.connect_addr.clone(),
                case_id: case.id.clone(),
                message: err.to_string(),
            })?;
        let status = res.status().as_u16();
        let bodyless_response =
            is_head || (100..200).contains(&status) || status == 204 || status == 304;
        if !bodyless_response
            && let Some(cl_len) = parse_early_content_length(res.headers())
            && cl_len > max_body_bytes
        {
            return Err(ReplayError::Transport {
                target: target.connect_addr.clone(),
                case_id: case.id.clone(),
                message: format!("HTTP response body exceeded {max_body_bytes} byte limit"),
            });
        }
        let headers = collect_response_headers(res.headers());
        let body =
            read_bounded_http_body(res.into_body(), max_body_bytes, target, &case.id).await?;
        Ok(HttpResponseSnapshot {
            status,
            headers,
            body,
        })
    })
    .await
    .map_err(|_| ReplayError::Transport {
        target: target.connect_addr.clone(),
        case_id: case.id.clone(),
        message: "HTTP request timed out".to_string(),
    })?
}

fn validate_cases_auth(cases: &[CassetteCase], token: Option<&str>) -> Result<(), ReplayError> {
    let has_token = token.is_some_and(|t| !t.is_empty());
    for case in cases {
        let (case_id, auth) = match case {
            CassetteCase::Http(c) => (c.id.as_str(), c.auth.as_deref()),
            CassetteCase::Ws(c) => (c.id.as_str(), c.auth.as_deref()),
        };
        if auth == Some("bearer") && !has_token {
            return Err(ReplayError::MissingToken {
                case_id: case_id.to_string(),
            });
        }
    }
    Ok(())
}

pub async fn replay_cases(
    legacy_url: &str,
    candidate_url: &str,
    cases: &[CassetteCase],
    token: Option<&str>,
) -> Result<DiffReport, ReplayError> {
    if cases.is_empty() {
        return Err(ReplayError::EmptyCassette);
    }
    validate_cases_auth(cases, token)?;

    let legacy_target = parse_target_url(legacy_url)?;
    let candidate_target = parse_target_url(candidate_url)?;

    let mut all_mismatches: Vec<Mismatch> = Vec::new();
    let mut mismatched_cases = 0usize;

    for case in cases {
        let case_mismatches = match case {
            CassetteCase::Http(http_case) => {
                let legacy_res = send_http_request(&legacy_target, http_case, token).await?;
                let candidate_res = send_http_request(&candidate_target, http_case, token).await?;
                let options = HeaderCompareOptions {
                    method: Some(http_case.method.clone()),
                    legacy_host: Some(legacy_target.host_header.clone()),
                    candidate_host: Some(candidate_target.host_header.clone()),
                    legacy_port: Some(legacy_target.port),
                    candidate_port: Some(candidate_target.port),
                    normalize_host_port: true,
                };
                compare_http_responses_with_options(
                    &http_case.id,
                    &legacy_res,
                    &candidate_res,
                    &http_case.volatile,
                    &options,
                )
            }
            CassetteCase::Ws(ws_case) => {
                let legacy_out = run_ws_session(&legacy_target, ws_case, token).await?;
                let candidate_out = run_ws_session(&candidate_target, ws_case, token).await?;
                let options = HeaderCompareOptions {
                    method: Some("GET".to_string()),
                    legacy_host: Some(legacy_target.host_header.clone()),
                    candidate_host: Some(candidate_target.host_header.clone()),
                    legacy_port: Some(legacy_target.port),
                    candidate_port: Some(candidate_target.port),
                    normalize_host_port: true,
                };
                match (legacy_out, candidate_out) {
                    (
                        WsSessionOutcome::Upgraded {
                            headers: lh,
                            frames: lf,
                        },
                        WsSessionOutcome::Upgraded {
                            headers: ch,
                            frames: cf,
                        },
                    ) => compare_ws_transcripts_with_options(
                        &ws_case.id,
                        &lh,
                        &lf,
                        &ch,
                        &cf,
                        &ws_case.volatile,
                        &options,
                    ),
                    (
                        WsSessionOutcome::HttpRejected(l_http),
                        WsSessionOutcome::HttpRejected(c_http),
                    ) => {
                        let mut mismatches = compare_http_responses_with_options(
                            &ws_case.id,
                            &l_http,
                            &c_http,
                            &ws_case.volatile,
                            &options,
                        );
                        if let Some(expected) = ws_case.expected_frames
                            && expected > 0
                        {
                            mismatches.push(make_mismatch(
                                &ws_case.id,
                                "ws_frame_count",
                                "$frames.length",
                                format!("0 (http {})", l_http.status),
                                format!("expected>={expected} (http {})", c_http.status),
                                "http_rejected",
                                "expected_frames",
                            ));
                        }
                        mismatches
                    }
                    (WsSessionOutcome::Upgraded { .. }, WsSessionOutcome::HttpRejected(c_http)) => {
                        vec![make_mismatch(
                            &ws_case.id,
                            "ws_handshake_status",
                            "$status",
                            "101".to_string(),
                            c_http.status.to_string(),
                            "101",
                            &c_http.status.to_string(),
                        )]
                    }
                    (WsSessionOutcome::HttpRejected(l_http), WsSessionOutcome::Upgraded { .. }) => {
                        vec![make_mismatch(
                            &ws_case.id,
                            "ws_handshake_status",
                            "$status",
                            l_http.status.to_string(),
                            "101".to_string(),
                            &l_http.status.to_string(),
                            "101",
                        )]
                    }
                }
            }
        };

        if !case_mismatches.is_empty() {
            mismatched_cases += 1;
            all_mismatches.extend(case_mismatches);
        }
    }

    Ok(DiffReport::build(
        cases.len(),
        mismatched_cases,
        all_mismatches,
    ))
}

#[cfg(test)]
mod tests {
    use std::net::SocketAddr;

    use futures_util::{SinkExt, StreamExt};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;
    use tokio_tungstenite::tungstenite::Message;
    use tokio_tungstenite::tungstenite::handshake::derive_accept_key;
    use tokio_tungstenite::tungstenite::protocol::frame::coding::CloseCode;
    use tokio_tungstenite::tungstenite::protocol::{CloseFrame, Role};
    use tokio_tungstenite::{WebSocketStream, accept_async};

    use super::*;
    use crate::cassette::{RecordedWsCase, VolatileFieldRule};

    enum WsRejectMockMode {
        ContentLength,
        SplitChunked,
        TruncatedChunkedTrailer,
    }

    async fn spawn_http_server(
        version: &'static str,
        expected_token: &'static str,
        ws_reject_mode: WsRejectMockMode,
    ) -> SocketAddr {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let addr = listener.local_addr().expect("addr");
        let mode_tag = match ws_reject_mode {
            WsRejectMockMode::ContentLength => 0u8,
            WsRejectMockMode::SplitChunked => 1u8,
            WsRejectMockMode::TruncatedChunkedTrailer => 2u8,
        };
        tokio::spawn(async move {
            loop {
                let Ok((mut stream, _)) = listener.accept().await else {
                    break;
                };
                tokio::spawn(async move {
                    let mut buf = vec![0u8; 4096];
                    let Ok(n) = stream.read(&mut buf).await else {
                        return;
                    };
                    let req_text = String::from_utf8_lossy(&buf[..n]);
                    let mut lines = req_text.split("\r\n");
                    let request_line = lines.next().unwrap_or("");
                    let mut parts = request_line.split_whitespace();
                    let method = parts.next().unwrap_or("");
                    let path = parts.next().unwrap_or("");
                    let expected_auth = format!("authorization: bearer {expected_token}");
                    let header_lines: Vec<&str> = lines.collect();
                    let auth_ok = header_lines
                        .iter()
                        .any(|line| line.to_ascii_lowercase() == expected_auth);
                    let evil_host = header_lines
                        .iter()
                        .any(|line| line.eq_ignore_ascii_case("host: evil.example"));

                    if method == "GET" && path == "/ws?ticket=bad" {
                        let body = format!(
                            r#"{{"error":{{"code":"sign_in_required","message":"Missing ticket ({version})"}}}}"#
                        );
                        match mode_tag {
                            1 => {
                                let head = "HTTP/1.1 401 Unauthorized\r\nContent-Type: application/json\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n";
                                let _ = stream.write_all(head.as_bytes()).await;
                                let _ = stream.flush().await;
                                tokio::time::sleep(Duration::from_millis(20)).await;
                                let chunked =
                                    format!("{:x}\r\n{body}\r\n0\r\nX-Tr: 1\r\n\r\n", body.len());
                                let _ = stream.write_all(chunked.as_bytes()).await;
                            }
                            2 => {
                                let truncated = format!(
                                    "HTTP/1.1 401 Unauthorized\r\nContent-Type: application/json\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n{:x}\r\n{body}\r\n0\r\n",
                                    body.len()
                                );
                                let _ = stream.write_all(truncated.as_bytes()).await;
                            }
                            _ => {
                                let raw = format!(
                                    "HTTP/1.1 401 Unauthorized\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                                    body.len()
                                );
                                let _ = stream.write_all(raw.as_bytes()).await;
                            }
                        }
                        let _ = stream.shutdown().await;
                        return;
                    }

                    let (status_line, body) = match (method, path) {
                        _ if evil_host => ("403 Forbidden", "Forbidden host".to_string()),
                        ("GET", "/api/health") | ("HEAD", "/api/health") => (
                            "200 OK",
                            format!(
                                r#"{{"ok":true,"version":"{version}","uptimeSec":1.25,"instanceId":"srv-1"}}"#
                            ),
                        ),
                        ("GET", "/api/host/status") if auth_ok => (
                            "200 OK",
                            r#"{"mode":"normal","canResume":false}"#.to_string(),
                        ),
                        ("GET", "/api/host/status") => (
                            "401 Unauthorized",
                            r#"{"error":{"code":"unauthorized"}}"#.to_string(),
                        ),
                        ("POST", "/api/host/resume") if auth_ok => (
                            "409 Conflict",
                            r#"{"error":{"code":"host_resume_forbidden","message":"Host cannot resume from mode \"normal\""}}"#.to_string(),
                        ),
                        _ => (
                            "404 Not Found",
                            r#"{"error":{"code":"not_found"}}"#.to_string(),
                        ),
                    };
                    let resp_body = if method == "HEAD" { "" } else { &body };
                    let raw_response = format!(
                        "HTTP/1.1 {status_line}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{resp_body}",
                        body.len()
                    );
                    let _ = stream.write_all(raw_response.as_bytes()).await;
                    let _ = stream.shutdown().await;
                });
            }
        });
        addr
    }

    enum WsMockBehavior {
        EchoAndClose,
        SendThreeDataAndClose,
        SendOneThenHang,
        SendOneThenCloseEarly,
        SendTwoThenCloseEarly,
        SendPingPongOneTextThenClose,
    }

    async fn spawn_ws_server(behavior: WsMockBehavior) -> SocketAddr {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let addr = listener.local_addr().expect("addr");
        tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                let mode = match behavior {
                    WsMockBehavior::EchoAndClose => 0,
                    WsMockBehavior::SendThreeDataAndClose => 4,
                    WsMockBehavior::SendOneThenHang => 1,
                    WsMockBehavior::SendOneThenCloseEarly => 2,
                    WsMockBehavior::SendTwoThenCloseEarly => 3,
                    WsMockBehavior::SendPingPongOneTextThenClose => 5,
                };
                tokio::spawn(async move {
                    if let Ok(mut ws) = accept_async(stream).await {
                        if mode == 1 {
                            let _ = ws.send(Message::Text(r#"{"partial":1}"#.into())).await;
                            tokio::time::sleep(Duration::from_secs(5)).await;
                            return;
                        }
                        if mode == 2 || mode == 3 {
                            let _ = ws.next().await;
                            let _ = ws.send(Message::Text(r#"{"partial":1}"#.into())).await;
                            if mode == 3 {
                                let _ = ws.send(Message::Text(r#"{"partial":2}"#.into())).await;
                            }
                            let _ = ws
                                .close(Some(CloseFrame {
                                    code: CloseCode::Normal,
                                    reason: "early".into(),
                                }))
                                .await;
                            while let Some(Ok(msg)) = ws.next().await {
                                if matches!(msg, Message::Close(_)) {
                                    break;
                                }
                            }
                            return;
                        }
                        if mode == 5 {
                            let _ = ws.next().await;
                            let _ = ws.send(Message::Ping(Bytes::from_static(b"p1"))).await;
                            let _ = ws.send(Message::Pong(Bytes::from_static(b"p2"))).await;
                            let _ = ws.send(Message::Text(r#"{"only":1}"#.into())).await;
                            let _ = ws
                                .close(Some(CloseFrame {
                                    code: CloseCode::Normal,
                                    reason: "early-with-ping".into(),
                                }))
                                .await;
                            while let Some(Ok(msg)) = ws.next().await {
                                if matches!(msg, Message::Close(_)) {
                                    break;
                                }
                            }
                            return;
                        }
                        if mode == 4 {
                            while let Some(Ok(msg)) = ws.next().await {
                                if let Message::Text(txt) = msg {
                                    let _ = ws.send(Message::Text(r#"{"seq":1}"#.into())).await;
                                    let _ = ws.send(Message::Text(r#"{"seq":2}"#.into())).await;
                                    let reply =
                                        format!(r#"{{"echo":{txt},"ts":"2026-11-27T12:00:00Z"}}"#);
                                    let _ = ws.send(Message::Text(reply.into())).await;
                                    let _ = ws
                                        .close(Some(CloseFrame {
                                            code: CloseCode::Normal,
                                            reason: "done".into(),
                                        }))
                                        .await;
                                    while let Some(Ok(msg)) = ws.next().await {
                                        if matches!(msg, Message::Close(_)) {
                                            break;
                                        }
                                    }
                                    break;
                                }
                            }
                            return;
                        }
                        while let Some(Ok(msg)) = ws.next().await {
                            if let Message::Text(txt) = msg {
                                let _ = ws.send(Message::Ping(Bytes::from_static(b"hb"))).await;
                                let reply =
                                    format!(r#"{{"echo":{txt},"ts":"2026-11-27T12:00:00Z"}}"#);
                                let _ = ws.send(Message::Text(reply.into())).await;
                                let _ = ws
                                    .close(Some(CloseFrame {
                                        code: CloseCode::Normal,
                                        reason: "done".into(),
                                    }))
                                    .await;
                                while let Some(Ok(msg)) = ws.next().await {
                                    if matches!(msg, Message::Close(_)) {
                                        break;
                                    }
                                }
                                break;
                            }
                        }
                    }
                });
            }
        });
        addr
    }

    async fn spawn_raw_ws_handshake_server(
        send_early_hints: bool,
        upgrade_header: &'static str,
        connection_header: &'static str,
    ) -> SocketAddr {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let addr = listener.local_addr().expect("addr");
        tokio::spawn(async move {
            while let Ok((mut stream, _)) = listener.accept().await {
                tokio::spawn(async move {
                    let mut buf = vec![0u8; 4096];
                    let Ok(n) = stream.read(&mut buf).await else {
                        return;
                    };
                    let req = String::from_utf8_lossy(&buf[..n]);
                    let key = req
                        .split("\r\n")
                        .find_map(|l| {
                            let (k, v) = l.split_once(':')?;
                            k.trim()
                                .eq_ignore_ascii_case("sec-websocket-key")
                                .then(|| v.trim().to_string())
                        })
                        .unwrap_or_default();
                    let accept = derive_accept_key(key.as_bytes());
                    let mut resp = String::new();
                    if send_early_hints {
                        resp.push_str(
                            "HTTP/1.1 103 Early Hints\r\nLink: </app.js>; rel=preload\r\n\r\n",
                        );
                    }
                    resp.push_str(&format!(
                        "HTTP/1.1 101 Switching Protocols\r\nUpgrade: {upgrade_header}\r\nConnection: {connection_header}\r\nSec-WebSocket-Accept: {accept}\r\n\r\n"
                    ));
                    let _ = stream.write_all(resp.as_bytes()).await;
                    let mut ws = WebSocketStream::from_raw_socket(stream, Role::Server, None).await;
                    let _ = ws
                        .send(Message::Text(r#"{"ts":"2026-11-27T12:00:00Z"}"#.into()))
                        .await;
                    let _ = ws
                        .close(Some(CloseFrame {
                            code: CloseCode::Normal,
                            reason: "ok".into(),
                        }))
                        .await;
                    while let Some(Ok(msg)) = ws.next().await {
                        if matches!(msg, Message::Close(_)) {
                            break;
                        }
                    }
                });
            }
        });
        addr
    }

    #[tokio::test]
    async fn replays_http_and_ws_against_matching_mutant_and_timeout_targets() {
        let legacy_addr =
            spawn_http_server("1.0.0", "tok-1", WsRejectMockMode::ContentLength).await;
        let good_addr = spawn_http_server("1.0.0", "tok-1", WsRejectMockMode::SplitChunked).await;
        let mutant_addr =
            spawn_http_server("0.0.0-mutant", "tok-1", WsRejectMockMode::SplitChunked).await;
        let truncated_trailer_addr =
            spawn_http_server("1.0.0", "tok-1", WsRejectMockMode::TruncatedChunkedTrailer).await;

        let mut volatile = BTreeMap::new();
        volatile.insert(
            "$.uptimeSec".to_string(),
            VolatileFieldRule::NumberNonNegative,
        );
        volatile.insert(
            "$.instanceId".to_string(),
            VolatileFieldRule::NonEmptyString,
        );

        let cases = vec![
            CassetteCase::Http(RecordedHttpCase {
                id: "health".to_string(),
                method: "GET".to_string(),
                path: "/api/health".to_string(),
                headers: BTreeMap::new(),
                auth: Some("none".to_string()),
                body: None,
                volatile: volatile.clone(),
            }),
            CassetteCase::Http(RecordedHttpCase {
                id: "health-head".to_string(),
                method: "HEAD".to_string(),
                path: "/api/health".to_string(),
                headers: BTreeMap::new(),
                auth: Some("none".to_string()),
                body: None,
                volatile,
            }),
            CassetteCase::Http(RecordedHttpCase {
                id: "host-auth".to_string(),
                method: "GET".to_string(),
                path: "/api/host/status".to_string(),
                headers: BTreeMap::new(),
                auth: Some("bearer".to_string()),
                body: None,
                volatile: BTreeMap::new(),
            }),
            CassetteCase::Http(RecordedHttpCase {
                id: "host-unauth".to_string(),
                method: "GET".to_string(),
                path: "/api/host/status".to_string(),
                headers: BTreeMap::new(),
                auth: Some("none".to_string()),
                body: None,
                volatile: BTreeMap::new(),
            }),
            CassetteCase::Http(RecordedHttpCase {
                id: "host-resume".to_string(),
                method: "POST".to_string(),
                path: "/api/host/resume".to_string(),
                headers: BTreeMap::new(),
                auth: Some("bearer".to_string()),
                body: Some("{}".to_string()),
                volatile: BTreeMap::new(),
            }),
            CassetteCase::Http(RecordedHttpCase {
                id: "evil-host".to_string(),
                method: "GET".to_string(),
                path: "/api/host/status".to_string(),
                headers: BTreeMap::from([("host".to_string(), "evil.example".to_string())]),
                auth: Some("none".to_string()),
                body: None,
                volatile: BTreeMap::new(),
            }),
        ];

        let ok_report = replay_cases(
            &format!("http://{legacy_addr}"),
            &format!("http://{good_addr}"),
            &cases,
            Some("tok-1"),
        )
        .await
        .expect("replay ok");
        assert!(ok_report.ok);
        assert_eq!(ok_report.total, 6);
        assert_eq!(ok_report.matched, 6);

        let missing_tok = replay_cases(
            &format!("http://{legacy_addr}"),
            &format!("http://{good_addr}"),
            &cases,
            None,
        )
        .await;
        assert!(matches!(missing_tok, Err(ReplayError::MissingToken { .. })));

        let mutant_report = replay_cases(
            &format!("http://{legacy_addr}"),
            &format!("http://{mutant_addr}"),
            &cases,
            Some("tok-1"),
        )
        .await
        .expect("replay mutant");
        assert!(!mutant_report.ok);
        assert_eq!(mutant_report.mismatched, 2);
        assert_eq!(mutant_report.mismatches[0].path, "$.version");
        assert_eq!(mutant_report.mismatches[1].path, "$content-length");

        let ws_reject_cases = vec![CassetteCase::Ws(RecordedWsCase {
            id: "ws-bad-ticket".to_string(),
            path: "/ws?ticket=bad".to_string(),
            headers: BTreeMap::new(),
            auth: Some("none".to_string()),
            send_frames: Vec::new(),
            expected_frames: None,
            volatile: BTreeMap::new(),
        })];
        let ws_reject_ok = replay_cases(
            &format!("http://{legacy_addr}"),
            &format!("http://{good_addr}"),
            &ws_reject_cases,
            None,
        )
        .await
        .expect("ws non-101 split chunked body matches");
        assert!(ws_reject_ok.ok);

        let ws_reject_expected_cases = vec![CassetteCase::Ws(RecordedWsCase {
            id: "ws-bad-ticket-expected".to_string(),
            path: "/ws?ticket=bad".to_string(),
            headers: BTreeMap::new(),
            auth: Some("none".to_string()),
            send_frames: Vec::new(),
            expected_frames: Some(1),
            volatile: BTreeMap::new(),
        })];
        let ws_reject_expected_err = replay_cases(
            &format!("http://{legacy_addr}"),
            &format!("http://{good_addr}"),
            &ws_reject_expected_cases,
            None,
        )
        .await
        .expect("ws non-101 with expected_frames reports mismatch");
        assert!(!ws_reject_expected_err.ok);
        assert_eq!(ws_reject_expected_err.mismatched, 1);
        assert_eq!(ws_reject_expected_err.mismatches[0].kind, "ws_frame_count");
        assert_eq!(ws_reject_expected_err.mismatches[0].path, "$frames.length");

        let ws_reject_diff = replay_cases(
            &format!("http://{legacy_addr}"),
            &format!("http://{mutant_addr}"),
            &ws_reject_cases,
            None,
        )
        .await
        .expect("ws non-101 split chunked body diff caught");
        assert!(!ws_reject_diff.ok);
        assert_eq!(ws_reject_diff.mismatches[0].path, "$.error.message");

        let ws_truncated_err = replay_cases(
            &format!("http://{legacy_addr}"),
            &format!("http://{truncated_trailer_addr}"),
            &ws_reject_cases,
            None,
        )
        .await;
        assert!(matches!(
            ws_truncated_err,
            Err(ReplayError::Transport { .. })
        ));

        let ws_103 = spawn_raw_ws_handshake_server(true, "WebSocket", "keep-alive, Upgrade").await;
        let ws_101 = spawn_raw_ws_handshake_server(false, "websocket", "Upgrade").await;
        let ws_bad_upgrade =
            spawn_raw_ws_handshake_server(false, "not-websocket-at-all", "Upgrade").await;
        let ws_bad_conn = spawn_raw_ws_handshake_server(false, "websocket", "downgrade").await;
        let ws_1xx_cases = vec![CassetteCase::Ws(RecordedWsCase {
            id: "ws-103".to_string(),
            path: "/ws".to_string(),
            headers: BTreeMap::new(),
            auth: Some("none".to_string()),
            send_frames: Vec::new(),
            expected_frames: None,
            volatile: BTreeMap::from([("$.ts".to_string(), VolatileFieldRule::IsoTimestamp)]),
        })];
        let ws_103_ok = replay_cases(
            &format!("http://{ws_103}"),
            &format!("http://{ws_101}"),
            &ws_1xx_cases,
            None,
        )
        .await
        .expect("103 early hints skips to 101");
        assert!(ws_103_ok.ok);
        assert!(
            replay_cases(
                &format!("http://{ws_101}"),
                &format!("http://{ws_bad_upgrade}"),
                &ws_1xx_cases,
                None,
            )
            .await
            .is_err()
        );
        assert!(
            replay_cases(
                &format!("http://{ws_101}"),
                &format!("http://{ws_bad_conn}"),
                &ws_1xx_cases,
                None,
            )
            .await
            .is_err()
        );

        let ws_legacy = spawn_ws_server(WsMockBehavior::EchoAndClose).await;
        let ws_cand = spawn_ws_server(WsMockBehavior::EchoAndClose).await;
        let mut ws_volatile = BTreeMap::new();
        ws_volatile.insert("$.ts".to_string(), VolatileFieldRule::IsoTimestamp);
        let ws_cases_none = vec![CassetteCase::Ws(RecordedWsCase {
            id: "ws-echo-close".to_string(),
            path: "/ws".to_string(),
            headers: BTreeMap::new(),
            auth: Some("none".to_string()),
            send_frames: vec![r#""hi""#.to_string()],
            expected_frames: None,
            volatile: ws_volatile.clone(),
        })];
        let ws_report = replay_cases(
            &format!("http://{ws_legacy}"),
            &format!("http://{ws_cand}"),
            &ws_cases_none,
            None,
        )
        .await
        .expect("ws replay");
        assert!(ws_report.ok);

        let ws_hang_after_frame = spawn_ws_server(WsMockBehavior::SendOneThenHang).await;
        let midstream_timeout = replay_cases(
            &format!("http://{ws_legacy}"),
            &format!("http://{ws_hang_after_frame}"),
            &ws_cases_none,
            None,
        )
        .await;
        assert!(matches!(
            midstream_timeout,
            Err(ReplayError::Transport { .. })
        ));

        let ws_three_legacy = spawn_ws_server(WsMockBehavior::SendThreeDataAndClose).await;
        let ws_early_close_1 = spawn_ws_server(WsMockBehavior::SendOneThenCloseEarly).await;
        let ws_early_close_2 = spawn_ws_server(WsMockBehavior::SendTwoThenCloseEarly).await;
        let ws_ping_pong_1_text =
            spawn_ws_server(WsMockBehavior::SendPingPongOneTextThenClose).await;
        let ws_cases_expected = vec![CassetteCase::Ws(RecordedWsCase {
            id: "ws-expected".to_string(),
            path: "/ws".to_string(),
            headers: BTreeMap::new(),
            auth: Some("none".to_string()),
            send_frames: vec![r#""hi""#.to_string()],
            expected_frames: Some(3),
            volatile: ws_volatile,
        })];
        let cand_early_1 = replay_cases(
            &format!("http://{ws_three_legacy}"),
            &format!("http://{ws_early_close_1}"),
            &ws_cases_expected,
            None,
        )
        .await;
        match cand_early_1 {
            Err(ReplayError::Transport {
                target,
                case_id,
                message,
            }) => {
                assert_eq!(target, ws_early_close_1.to_string());
                assert_eq!(case_id, "ws-expected");
                assert_eq!(
                    message,
                    "WebSocket closed early after 1 data frames (expected 3)"
                );
            }
            other => panic!("expected candidate early close transport error, got {other:?}"),
        }

        let cand_early_2 = replay_cases(
            &format!("http://{ws_three_legacy}"),
            &format!("http://{ws_early_close_2}"),
            &ws_cases_expected,
            None,
        )
        .await;
        match cand_early_2 {
            Err(ReplayError::Transport {
                target,
                case_id,
                message,
            }) => {
                assert_eq!(target, ws_early_close_2.to_string());
                assert_eq!(case_id, "ws-expected");
                assert_eq!(
                    message,
                    "WebSocket closed early after 2 data frames (expected 3)"
                );
            }
            other => panic!("expected candidate early close transport error, got {other:?}"),
        }

        let cand_ping_not_counted = replay_cases(
            &format!("http://{ws_three_legacy}"),
            &format!("http://{ws_ping_pong_1_text}"),
            &ws_cases_expected,
            None,
        )
        .await;
        match cand_ping_not_counted {
            Err(ReplayError::Transport {
                target,
                case_id,
                message,
            }) => {
                assert_eq!(target, ws_ping_pong_1_text.to_string());
                assert_eq!(case_id, "ws-expected");
                assert_eq!(
                    message,
                    "WebSocket closed early after 1 data frames (expected 3)"
                );
            }
            other => panic!("expected ping-not-counted early close error, got {other:?}"),
        }

        let legacy_early = replay_cases(
            &format!("http://{ws_early_close_1}"),
            &format!("http://{ws_three_legacy}"),
            &ws_cases_expected,
            None,
        )
        .await;
        match legacy_early {
            Err(ReplayError::Transport {
                target,
                case_id,
                message,
            }) => {
                assert_eq!(target, ws_early_close_1.to_string());
                assert_eq!(case_id, "ws-expected");
                assert_eq!(
                    message,
                    "WebSocket closed early after 1 data frames (expected 3)"
                );
            }
            other => panic!("expected legacy early close transport error, got {other:?}"),
        }
    }

    #[test]
    fn collect_response_headers_hashes_non_ascii_without_secret_leak_or_ascii_collision() {
        let mut legacy_map = HeaderMap::new();
        legacy_map.insert("location", HeaderValue::from_bytes(b"/\xff").unwrap());
        let mut candidate_map = HeaderMap::new();
        candidate_map.insert("location", HeaderValue::from_bytes(b"/\xfe").unwrap());

        let legacy_headers = collect_response_headers(&legacy_map);
        let candidate_headers = collect_response_headers(&candidate_map);
        let legacy_loc = legacy_headers.get("location").unwrap();
        let candidate_loc = candidate_headers.get("location").unwrap();
        assert_ne!(legacy_loc, candidate_loc);
        assert!(legacy_loc.starts_with("\x00<non-ascii:len=2,sha256="));
        assert!(candidate_loc.starts_with("\x00<non-ascii:len=2,sha256="));

        let legacy_snap = HttpResponseSnapshot {
            status: 302,
            headers: legacy_headers.clone(),
            body: Vec::new(),
        };
        let candidate_snap = HttpResponseSnapshot {
            status: 302,
            headers: candidate_headers,
            body: Vec::new(),
        };
        let mismatches = compare_http_responses_with_options(
            "non-ascii-location",
            &legacy_snap,
            &candidate_snap,
            &BTreeMap::new(),
            &HeaderCompareOptions::default(),
        );
        assert_eq!(mismatches.len(), 1);
        assert_eq!(mismatches[0].path, "$location");

        let ascii_literal = legacy_loc.trim_start_matches('\0');
        let mut ascii_map = HeaderMap::new();
        ascii_map.insert("location", HeaderValue::from_str(ascii_literal).unwrap());
        let ascii_headers = collect_response_headers(&ascii_map);
        assert_ne!(ascii_headers.get("location"), Some(legacy_loc));
        let ascii_snap = HttpResponseSnapshot {
            status: 302,
            headers: ascii_headers,
            body: Vec::new(),
        };
        let collision_mismatches = compare_http_responses_with_options(
            "non-ascii-vs-literal",
            &legacy_snap,
            &ascii_snap,
            &BTreeMap::new(),
            &HeaderCompareOptions::default(),
        );
        assert_eq!(collision_mismatches.len(), 1);
        assert_eq!(collision_mismatches[0].path, "$location");

        let mut secret_map = HeaderMap::new();
        secret_map.insert(
            "location",
            HeaderValue::from_bytes(b"/cb?token=TOP_SECRET&\xff").unwrap(),
        );
        let secret_headers = collect_response_headers(&secret_map);
        let secret_loc = secret_headers.get("location").unwrap();
        assert!(!secret_loc.contains("TOP_SECRET"));
        assert!(secret_loc.starts_with("\x00<non-ascii:len=22,sha256="));
        let mut ok_map = HeaderMap::new();
        ok_map.insert("location", HeaderValue::from_static("/ok"));
        let secret_snap = HttpResponseSnapshot {
            status: 302,
            headers: secret_headers,
            body: Vec::new(),
        };
        let ok_snap = HttpResponseSnapshot {
            status: 302,
            headers: collect_response_headers(&ok_map),
            body: Vec::new(),
        };
        let secret_mismatches = compare_http_responses_with_options(
            "non-ascii-secret",
            &secret_snap,
            &ok_snap,
            &BTreeMap::new(),
            &HeaderCompareOptions::default(),
        );
        assert_eq!(secret_mismatches.len(), 1);
        assert!(!secret_mismatches[0].legacy.contains("TOP_SECRET"));
        assert!(!secret_mismatches[0].legacy.starts_with('\0'));
        assert!(
            secret_mismatches[0]
                .legacy
                .starts_with("<non-ascii:len=22,sha256=")
        );
    }

    #[test]
    fn parse_target_url_handles_ipv6_without_double_brackets() {
        let http_target = parse_target_url("http://[::1]:4317/api/host/status").unwrap();
        assert_eq!(http_target.connect_addr, "[::1]:4317");
        assert_eq!(http_target.host_header, "[::1]:4317");

        let ws_target = parse_target_url("ws://[::1]:4317/ws").unwrap();
        assert_eq!(ws_target.connect_addr, "[::1]:4317");
        assert!(ws_target.is_ws);
    }

    #[test]
    fn parse_target_url_redacts_rejected_urls_and_rejects_userinfo() {
        for bad in [
            "http://alice:s3cret_pw@bad host/cb?token=TOK_S",
            "https://alice:s3cret_pw@127.0.0.1:4317/cb?token=TOK_S",
            "http:///?token=TOK_S",
            "http://alice:s3cret_pw@127.0.0.1:4317/cb?token=TOK_S",
            "http://alice:s3cret_pw%40bad host/cb?token=TOK_S",
            "http://alice:s3cret_pw%40127.0.0.1:4317/cb?token=TOK_S",
            "http:/\t/alice:s3cret_pw@127.0.0.1:4317/cb?token=TOK_S",
            "http:alice:s3cret_pw@127.0.0.1:4317/cb?token=TOK_S",
        ] {
            let err = parse_target_url(bad).unwrap_err();
            let rendered = err.to_string();
            assert!(!rendered.contains("alice"), "leaked user in {rendered}");
            assert!(
                !rendered.contains("s3cret_pw"),
                "leaked password in {rendered}"
            );
            assert!(!rendered.contains("TOK_S"), "leaked token in {rendered}");
            assert!(
                rendered.contains("[REDACTED sha256:"),
                "missing redaction marker in {rendered}"
            );
        }
    }

    #[tokio::test]
    async fn send_http_request_rejects_oversized_response_bodies() {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let addr = listener.local_addr().expect("addr");
        tokio::spawn(async move {
            while let Ok((mut stream, _)) = listener.accept().await {
                tokio::spawn(async move {
                    let mut buf = [0u8; 1024];
                    let _ = stream.read(&mut buf).await;
                    let body_chunk = "a".repeat(2048);
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n{:x}\r\n{body_chunk}\r\n0\r\n\r\n",
                        body_chunk.len()
                    );
                    let _ = stream.write_all(resp.as_bytes()).await;
                    let _ = stream.shutdown().await;
                });
            }
        });

        let target = parse_target_url(&format!("http://{addr}")).unwrap();
        let case = RecordedHttpCase {
            id: "big-body".to_string(),
            method: "GET".to_string(),
            path: "/big".to_string(),
            headers: BTreeMap::new(),
            auth: Some("none".to_string()),
            body: None,
            volatile: BTreeMap::new(),
        };
        let ok = send_http_request_with_body_limit(&target, &case, None, 2048)
            .await
            .expect("exact limit should succeed");
        assert_eq!(ok.body.len(), 2048);

        let err = send_http_request_with_body_limit(&target, &case, None, 1024)
            .await
            .unwrap_err();
        match err {
            ReplayError::Transport { message, .. } => {
                assert!(
                    message.contains("exceeded 1024 byte limit"),
                    "unexpected message: {message}"
                );
            }
            other => panic!("unexpected error: {other:?}"),
        }

        let cl_listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let cl_addr = cl_listener.local_addr().expect("addr");
        tokio::spawn(async move {
            while let Ok((mut stream, _)) = cl_listener.accept().await {
                tokio::spawn(async move {
                    let mut buf = [0u8; 1024];
                    let Ok(n) = stream.read(&mut buf).await else {
                        return;
                    };
                    let req_line = String::from_utf8_lossy(&buf[..n]);
                    let resp = if req_line.starts_with("HEAD ") {
                        "HTTP/1.1 200 OK\r\nContent-Length: 5000000\r\nConnection: close\r\n\r\n"
                    } else if req_line.contains(" /not-modified ") {
                        "HTTP/1.1 304 Not Modified\r\nContent-Length: 5000000\r\nConnection: close\r\n\r\n"
                    } else if req_line.contains(" /dup-cl ") {
                        "HTTP/1.1 200 OK\r\nContent-Length: 5000000\r\nContent-Length: 5000000\r\nConnection: close\r\n\r\n"
                    } else {
                        "HTTP/1.1 204 No Content\r\nContent-Length: 5000000\r\nConnection: close\r\n\r\n"
                    };
                    let _ = stream.write_all(resp.as_bytes()).await;
                    let _ = stream.shutdown().await;
                });
            }
        });
        let cl_target = parse_target_url(&format!("http://{cl_addr}")).unwrap();
        let head_case = RecordedHttpCase {
            id: "head-big-cl".to_string(),
            method: "HEAD".to_string(),
            path: "/asset".to_string(),
            headers: BTreeMap::new(),
            auth: Some("none".to_string()),
            body: None,
            volatile: BTreeMap::new(),
        };
        let head_res = send_http_request_with_body_limit(&cl_target, &head_case, None, 1024)
            .await
            .expect("HEAD with large Content-Length must succeed");
        assert!(head_res.body.is_empty());

        let case_304 = RecordedHttpCase {
            id: "304-big-cl".to_string(),
            method: "GET".to_string(),
            path: "/not-modified".to_string(),
            headers: BTreeMap::new(),
            auth: Some("none".to_string()),
            body: None,
            volatile: BTreeMap::new(),
        };
        let res_304 = send_http_request_with_body_limit(&cl_target, &case_304, None, 1024)
            .await
            .expect("304 with large Content-Length must succeed");
        assert!(res_304.body.is_empty());

        let case_204 = RecordedHttpCase {
            id: "204-big-cl".to_string(),
            method: "GET".to_string(),
            path: "/no-content".to_string(),
            headers: BTreeMap::new(),
            auth: Some("none".to_string()),
            body: None,
            volatile: BTreeMap::new(),
        };
        let res_204 = send_http_request_with_body_limit(&cl_target, &case_204, None, 1024)
            .await
            .expect("204 with large Content-Length must succeed");
        assert!(res_204.body.is_empty());

        let dup_cl_case = RecordedHttpCase {
            id: "dup-cl-big".to_string(),
            method: "GET".to_string(),
            path: "/dup-cl".to_string(),
            headers: BTreeMap::new(),
            auth: Some("none".to_string()),
            body: None,
            volatile: BTreeMap::new(),
        };
        let dup_cl_err = send_http_request_with_body_limit(&cl_target, &dup_cl_case, None, 1024)
            .await
            .unwrap_err();
        match dup_cl_err {
            ReplayError::Transport { message, .. } => {
                assert!(
                    message.contains("exceeded 1024 byte limit"),
                    "unexpected message: {message}"
                );
            }
            other => panic!("unexpected error: {other:?}"),
        }
    }
}
