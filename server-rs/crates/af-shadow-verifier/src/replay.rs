use std::collections::BTreeMap;
use std::time::Duration;

use bytes::Bytes;
use futures_util::{SinkExt, StreamExt};
use http::header::{AUTHORIZATION, CONTENT_TYPE, HOST};
use http::{HeaderMap, HeaderName, HeaderValue, Method, Request, Uri};
use http_body_util::{BodyExt, Full};
use hyper_util::rt::TokioIo;
use thiserror::Error;
use tokio::net::TcpStream;
use tokio::time::timeout;
use tokio_tungstenite::connect_async;
use tokio_tungstenite::tungstenite::Error as WsError;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;

use crate::cassette::{
    CassetteCase, REDACTED_VALUE, RecordedHttpCase, RecordedWsCase, is_sensitive_header,
};
use crate::diff::{
    DiffReport, HeaderCompareOptions, HttpResponseSnapshot, Mismatch, WsFrameSnapshot,
    compare_http_responses_with_options, compare_ws_transcripts, make_mismatch,
};

const HTTP_TIMEOUT: Duration = Duration::from_secs(15);
const WS_CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const WS_FIRST_FRAME_TIMEOUT: Duration = Duration::from_millis(500);
const WS_IDLE_FRAME_TIMEOUT: Duration = Duration::from_millis(200);
const WS_CLOSE_TIMEOUT: Duration = Duration::from_secs(1);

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
struct ParsedTarget {
    host_header: String,
    port: u16,
    connect_addr: String,
    base_path: String,
    is_ws: bool,
}

enum WsSessionOutcome {
    Upgraded(Vec<WsFrameSnapshot>),
    HttpRejected(HttpResponseSnapshot),
}

fn parse_target_url(raw: &str) -> Result<ParsedTarget, ReplayError> {
    let uri: Uri = raw.parse().map_err(|err: http::uri::InvalidUri| ReplayError::InvalidUrl {
        url: raw.to_string(),
        message: err.to_string(),
    })?;
    let scheme = uri.scheme_str().unwrap_or("http");
    let is_ws = match scheme {
        "http" => false,
        "ws" => true,
        other => {
            return Err(ReplayError::InvalidUrl {
                url: raw.to_string(),
                message: format!("unsupported scheme {other}"),
            });
        }
    };
    let authority = uri.authority().ok_or_else(|| ReplayError::InvalidUrl {
        url: raw.to_string(),
        message: "missing host in URL".to_string(),
    })?;
    let host = authority.host();
    let port = authority.port_u16().unwrap_or(80);
    let connect_addr = if host.contains(':') {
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

fn join_request_path(base_path: &str, case_path: &str) -> String {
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
        let header_value = HeaderValue::from_str(value).map_err(|err| ReplayError::InvalidHeader {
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
        let tok = token.filter(|t| !t.is_empty()).ok_or_else(|| ReplayError::MissingToken {
            case_id: case_id.to_string(),
        })?;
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

fn collect_response_headers(headers: &HeaderMap) -> BTreeMap<String, String> {
    let mut out: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for (name, value) in headers {
        let key = name.as_str().to_ascii_lowercase();
        let val = value
            .to_str()
            .map(|s| s.trim().to_string())
            .unwrap_or_else(|_| format!("<non-ascii:{} bytes>", value.as_bytes().len()));
        out.entry(key).or_default().push(val);
    }
    let mut merged = BTreeMap::new();
    for (key, values) in out {
        let sep = if key == "set-cookie" { "\n" } else { ", " };
        merged.insert(key, values.join(sep));
    }
    merged
}

async fn send_http_request(
    target: &ParsedTarget,
    case: &RecordedHttpCase,
    token: Option<&str>,
) -> Result<HttpResponseSnapshot, ReplayError> {
    if target.is_ws {
        return Err(ReplayError::InvalidUrl {
            url: target.host_header.clone(),
            message: "expected http target URL for HTTP case".to_string(),
        });
    }
    let method: Method =
        case.method
            .parse()
            .map_err(|err: http::method::InvalidMethod| ReplayError::InvalidMethod {
                case_id: case.id.clone(),
                method: case.method.clone(),
                message: err.to_string(),
            })?;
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
        let host_val =
            HeaderValue::from_str(&target.host_header).map_err(|err| ReplayError::InvalidHeader {
                case_id: case.id.clone(),
                name: "host".to_string(),
                message: err.to_string(),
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
        let (mut sender, conn) = hyper::client::conn::http1::handshake(io)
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
        let headers = collect_response_headers(res.headers());
        let collected = res
            .into_body()
            .collect()
            .await
            .map_err(|err| ReplayError::Transport {
                target: target.connect_addr.clone(),
                case_id: case.id.clone(),
                message: err.to_string(),
            })?;
        Ok(HttpResponseSnapshot {
            status,
            headers,
            body: collected.to_bytes().to_vec(),
        })
    })
    .await
    .map_err(|_| ReplayError::Transport {
        target: target.connect_addr.clone(),
        case_id: case.id.clone(),
        message: "HTTP request timed out".to_string(),
    })?
}

fn format_binary_hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        use std::fmt::Write as _;
        let _ = write!(&mut out, "{byte:02x}");
    }
    out
}

fn push_ws_message(frames: &mut Vec<WsFrameSnapshot>, message: Message) -> bool {
    match message {
        Message::Text(text) => {
            frames.push(WsFrameSnapshot {
                kind: "text".to_string(),
                text: text.to_string(),
            });
            false
        }
        Message::Binary(bin) => {
            frames.push(WsFrameSnapshot {
                kind: "binary".to_string(),
                text: format_binary_hex(&bin),
            });
            false
        }
        Message::Ping(data) => {
            frames.push(WsFrameSnapshot {
                kind: "ping".to_string(),
                text: format_binary_hex(&data),
            });
            false
        }
        Message::Pong(data) => {
            frames.push(WsFrameSnapshot {
                kind: "pong".to_string(),
                text: format_binary_hex(&data),
            });
            false
        }
        Message::Close(close_frame) => {
            let text = match close_frame {
                Some(cf) => format!("{}:{}", cf.code, cf.reason),
                None => String::new(),
            };
            frames.push(WsFrameSnapshot {
                kind: "close".to_string(),
                text,
            });
            true
        }
        Message::Frame(_) => false,
    }
}

async fn run_ws_session(
    target: &ParsedTarget,
    case: &RecordedWsCase,
    token: Option<&str>,
) -> Result<WsSessionOutcome, ReplayError> {
    let request_path = join_request_path(&target.base_path, &case.path);
    let ws_url = format!("ws://{}{}", target.host_header, request_path);
    let mut request = ws_url
        .into_client_request()
        .map_err(|err| ReplayError::InvalidUrl {
            url: target.host_header.clone(),
            message: err.to_string(),
        })?;
    apply_headers(
        &case.id,
        &case.headers,
        case.auth.as_deref(),
        token,
        false,
        request.headers_mut(),
    )?;

    let connect_result = timeout(WS_CONNECT_TIMEOUT, connect_async(request))
        .await
        .map_err(|_| ReplayError::Transport {
            target: target.connect_addr.clone(),
            case_id: case.id.clone(),
            message: "WebSocket connect timed out".to_string(),
        })?;

    let mut ws_stream = match connect_result {
        Ok((stream, _)) => stream,
        Err(WsError::Http(resp)) => {
            let status = resp.status().as_u16();
            let headers = collect_response_headers(resp.headers());
            let body = resp.into_body().unwrap_or_default();
            return Ok(WsSessionOutcome::HttpRejected(HttpResponseSnapshot {
                status,
                headers,
                body,
            }));
        }
        Err(err) => {
            return Err(ReplayError::Transport {
                target: target.connect_addr.clone(),
                case_id: case.id.clone(),
                message: err.to_string(),
            });
        }
    };

    for payload in &case.send_frames {
        ws_stream
            .send(Message::Text(payload.clone().into()))
            .await
            .map_err(|err| ReplayError::Transport {
                target: target.connect_addr.clone(),
                case_id: case.id.clone(),
                message: err.to_string(),
            })?;
    }

    let mut frames = Vec::new();
    let mut saw_close = false;
    loop {
        if let Some(expected) = case.expected_frames
            && frames.len() >= expected
        {
            break;
        }
        let wait_duration = if frames.is_empty() {
            WS_FIRST_FRAME_TIMEOUT
        } else {
            WS_IDLE_FRAME_TIMEOUT
        };
        match timeout(wait_duration, ws_stream.next()).await {
            Ok(Some(Ok(msg))) => {
                if push_ws_message(&mut frames, msg) {
                    saw_close = true;
                    if let Some(expected) = case.expected_frames
                        && frames.len() < expected
                    {
                        return Err(ReplayError::Transport {
                            target: target.connect_addr.clone(),
                            case_id: case.id.clone(),
                            message: format!(
                                "WebSocket closed early after {} frames (expected {expected})",
                                frames.len()
                            ),
                        });
                    }
                    break;
                }
            }
            Ok(None) => {
                if let Some(expected) = case.expected_frames
                    && frames.len() < expected
                {
                    return Err(ReplayError::Transport {
                        target: target.connect_addr.clone(),
                        case_id: case.id.clone(),
                        message: format!(
                            "WebSocket EOF after {} frames (expected {expected})",
                            frames.len()
                        ),
                    });
                }
                if !saw_close {
                    return Err(ReplayError::Transport {
                        target: target.connect_addr.clone(),
                        case_id: case.id.clone(),
                        message: "WebSocket stream ended without Close frame".to_string(),
                    });
                }
                break;
            }
            Ok(Some(Err(err))) => {
                return Err(ReplayError::Transport {
                    target: target.connect_addr.clone(),
                    case_id: case.id.clone(),
                    message: err.to_string(),
                });
            }
            Err(_) => {
                if let Some(expected) = case.expected_frames {
                    return Err(ReplayError::Transport {
                        target: target.connect_addr.clone(),
                        case_id: case.id.clone(),
                        message: format!(
                            "WebSocket timed out after {} frames (expected {expected})",
                            frames.len()
                        ),
                    });
                }
                return Err(ReplayError::Transport {
                    target: target.connect_addr.clone(),
                    case_id: case.id.clone(),
                    message: format!(
                        "WebSocket read timed out after {} frames without Close frame",
                        frames.len()
                    ),
                });
            }
        }
    }

    if !saw_close {
        ws_stream
            .send(Message::Close(None))
            .await
            .map_err(|err| ReplayError::Transport {
                target: target.connect_addr.clone(),
                case_id: case.id.clone(),
                message: err.to_string(),
            })?;
        let close_res = timeout(WS_CLOSE_TIMEOUT, async {
            while let Some(item) = ws_stream.next().await {
                let msg = item.map_err(|err| ReplayError::Transport {
                    target: target.connect_addr.clone(),
                    case_id: case.id.clone(),
                    message: err.to_string(),
                })?;
                if push_ws_message(&mut frames, msg) {
                    return Ok(());
                }
            }
            Err(ReplayError::Transport {
                target: target.connect_addr.clone(),
                case_id: case.id.clone(),
                message: "WebSocket closed without echoing Close frame".to_string(),
            })
        })
        .await;
        match close_res {
            Ok(Ok(())) => {}
            Ok(Err(err)) => return Err(err),
            Err(_) => {
                return Err(ReplayError::Transport {
                    target: target.connect_addr.clone(),
                    case_id: case.id.clone(),
                    message: "WebSocket timed out waiting for close handshake".to_string(),
                });
            }
        }
    }

    Ok(WsSessionOutcome::Upgraded(frames))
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
                let candidate_res =
                    send_http_request(&candidate_target, http_case, token).await?;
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
                match (legacy_out, candidate_out) {
                    (WsSessionOutcome::Upgraded(lf), WsSessionOutcome::Upgraded(cf)) => {
                        compare_ws_transcripts(&ws_case.id, &lf, &cf, &ws_case.volatile)
                    }
                    (
                        WsSessionOutcome::HttpRejected(l_http),
                        WsSessionOutcome::HttpRejected(c_http),
                    ) => {
                        let options = HeaderCompareOptions {
                            method: Some("GET".to_string()),
                            legacy_host: Some(legacy_target.host_header.clone()),
                            candidate_host: Some(candidate_target.host_header.clone()),
                            legacy_port: Some(legacy_target.port),
                            candidate_port: Some(candidate_target.port),
                            normalize_host_port: true,
                        };
                        compare_http_responses_with_options(
                            &ws_case.id,
                            &l_http,
                            &c_http,
                            &ws_case.volatile,
                            &options,
                        )
                    }
                    (WsSessionOutcome::Upgraded(_), WsSessionOutcome::HttpRejected(c_http)) => {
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
                    (WsSessionOutcome::HttpRejected(l_http), WsSessionOutcome::Upgraded(_)) => {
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

    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;
    use tokio_tungstenite::accept_async;
    use tokio_tungstenite::tungstenite::protocol::CloseFrame;
    use tokio_tungstenite::tungstenite::protocol::frame::coding::CloseCode;

    use super::*;
    use crate::cassette::VolatileFieldRule;

    async fn spawn_http_server(
        version: &'static str,
        expected_token: &'static str,
    ) -> SocketAddr {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let addr = listener.local_addr().expect("addr");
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
                        ("GET", "/ws?ticket=bad") => (
                            "401 Unauthorized",
                            r#"{"error":{"code":"sign_in_required","message":"Missing or invalid WebSocket ticket."}}"#.to_string(),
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
        SendOneThenHang,
        SendOneThenCloseEarly,
    }

    async fn spawn_ws_server(behavior: WsMockBehavior) -> SocketAddr {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let addr = listener.local_addr().expect("addr");
        tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                let mode = match behavior {
                    WsMockBehavior::EchoAndClose => 0,
                    WsMockBehavior::SendOneThenHang => 1,
                    WsMockBehavior::SendOneThenCloseEarly => 2,
                };
                tokio::spawn(async move {
                    if let Ok(mut ws) = accept_async(stream).await {
                        if mode == 1 {
                            let _ = ws.send(Message::Text(r#"{"partial":1}"#.into())).await;
                            tokio::time::sleep(Duration::from_secs(5)).await;
                            return;
                        }
                        if mode == 2 {
                            let _ = ws.send(Message::Text(r#"{"partial":1}"#.into())).await;
                            let _ = ws
                                .close(Some(CloseFrame {
                                    code: CloseCode::Normal,
                                    reason: "early".into(),
                                }))
                                .await;
                            return;
                        }
                        while let Some(Ok(msg)) = ws.next().await {
                            if let Message::Text(txt) = msg {
                                let _ = ws.send(Message::Ping(Bytes::from_static(b"hb"))).await;
                                let reply = format!(
                                    r#"{{"echo":{txt},"ts":"2026-11-27T12:00:00Z"}}"#
                                );
                                let _ = ws.send(Message::Text(reply.into())).await;
                                let _ = ws
                                    .close(Some(CloseFrame {
                                        code: CloseCode::Normal,
                                        reason: "done".into(),
                                    }))
                                    .await;
                                break;
                            }
                        }
                    }
                });
            }
        });
        addr
    }

    #[tokio::test]
    async fn replays_http_and_ws_against_matching_mutant_and_timeout_targets() {
        let legacy_addr = spawn_http_server("1.0.0", "tok-1").await;
        let good_addr = spawn_http_server("1.0.0", "tok-1").await;
        let mutant_addr = spawn_http_server("0.0.0-mutant", "tok-1").await;

        let mut volatile = BTreeMap::new();
        volatile.insert(
            "$.uptimeSec".to_string(),
            VolatileFieldRule::NumberNonNegative,
        );
        volatile.insert("$.instanceId".to_string(), VolatileFieldRule::NonEmptyString);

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
        let ws_reject_report = replay_cases(
            &format!("http://{legacy_addr}"),
            &format!("http://{good_addr}"),
            &ws_reject_cases,
            None,
        )
        .await
        .expect("ws non-101 compared cleanly");
        assert!(ws_reject_report.ok);
        assert_eq!(ws_reject_report.matched, 1);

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
        assert!(matches!(midstream_timeout, Err(ReplayError::Transport { .. })));

        let ws_early_close = spawn_ws_server(WsMockBehavior::SendOneThenCloseEarly).await;
        let ws_cases_expected = vec![CassetteCase::Ws(RecordedWsCase {
            id: "ws-expected".to_string(),
            path: "/ws".to_string(),
            headers: BTreeMap::new(),
            auth: Some("none".to_string()),
            send_frames: vec![r#""hi""#.to_string()],
            expected_frames: Some(3),
            volatile: ws_volatile,
        })];
        let early_err = replay_cases(
            &format!("http://{ws_legacy}"),
            &format!("http://{ws_early_close}"),
            &ws_cases_expected,
            None,
        )
        .await;
        assert!(matches!(early_err, Err(ReplayError::Transport { .. })));
    }
}
