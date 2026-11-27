use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use http::HeaderMap;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::time::timeout;
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::handshake::client::generate_key;
use tokio_tungstenite::tungstenite::handshake::derive_accept_key;
use tokio_tungstenite::tungstenite::protocol::Role;

use crate::cassette::{REDACTED_VALUE, RecordedWsCase, is_sensitive_header};
use crate::diff::{HttpResponseSnapshot, WsFrameSnapshot};
use crate::replay::{
    ParsedTarget, ReplayError, collect_response_headers, is_valid_bearer_header_token,
    join_request_path,
};

const WS_CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const WS_FIRST_FRAME_TIMEOUT: Duration = Duration::from_millis(500);
const WS_IDLE_FRAME_TIMEOUT: Duration = Duration::from_millis(200);
const WS_CLOSE_TIMEOUT: Duration = Duration::from_secs(1);
const WS_BODY_TIMEOUT: Duration = Duration::from_secs(10);
const MAX_WS_HEADER_BYTES: usize = 64 * 1024;
const MAX_WS_REJECTION_BODY_BYTES: usize = 4 * 1024 * 1024;
const MAX_RESPONSE_HEADERS: usize = 256;
const MAX_INTERMEDIATE_1XX: usize = 16;

pub(crate) enum WsSessionOutcome {
    Upgraded {
        headers: BTreeMap<String, String>,
        frames: Vec<WsFrameSnapshot>,
    },
    HttpRejected(HttpResponseSnapshot),
}

fn format_binary_hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        let _ = write!(&mut out, "{byte:02x}");
    }
    out
}

fn push_ws_message(
    frames: &mut Vec<WsFrameSnapshot>,
    data_frames: &mut usize,
    message: Message,
) -> bool {
    match message {
        Message::Text(text) => {
            *data_frames += 1;
            frames.push(WsFrameSnapshot {
                kind: "text".to_string(),
                text: text.to_string(),
            });
            false
        }
        Message::Binary(bin) => {
            *data_frames += 1;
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

fn build_ws_upgrade_request(
    target: &ParsedTarget,
    case: &RecordedWsCase,
    token: Option<&str>,
    sec_key: &str,
) -> Result<Vec<u8>, ReplayError> {
    let request_path = join_request_path(&target.base_path, &case.path);
    let mut host_header = target.host_header.clone();
    let mut extra_headers = Vec::new();
    let mut has_auth_override = false;

    for (name, value) in &case.headers {
        if name.eq_ignore_ascii_case("host") {
            if !value.is_ascii() || value.contains('\r') || value.contains('\n') {
                return Err(ReplayError::InvalidHeader {
                    case_id: case.id.clone(),
                    name: name.clone(),
                    message: "invalid header value".to_string(),
                });
            }
            host_header = value.clone();
            continue;
        }
        if name.eq_ignore_ascii_case("upgrade")
            || name.eq_ignore_ascii_case("connection")
            || name.eq_ignore_ascii_case("sec-websocket-key")
            || name.eq_ignore_ascii_case("sec-websocket-version")
            || name.eq_ignore_ascii_case("content-length")
        {
            continue;
        }
        if is_sensitive_header(name) && value == REDACTED_VALUE {
            continue;
        }
        if !value.is_ascii() || value.contains('\r') || value.contains('\n') {
            return Err(ReplayError::InvalidHeader {
                case_id: case.id.clone(),
                name: name.clone(),
                message: "invalid header value".to_string(),
            });
        }
        if name.eq_ignore_ascii_case("authorization") {
            has_auth_override = true;
        }
        extra_headers.push((name.as_str(), value.as_str()));
    }

    let mut raw = String::new();
    let _ = write!(&mut raw, "GET {request_path} HTTP/1.1\r\n");
    let _ = write!(&mut raw, "Host: {host_header}\r\n");
    raw.push_str("Upgrade: websocket\r\n");
    raw.push_str("Connection: Upgrade\r\n");
    let _ = write!(&mut raw, "Sec-WebSocket-Key: {sec_key}\r\n");
    raw.push_str("Sec-WebSocket-Version: 13\r\n");
    for (name, value) in extra_headers {
        let _ = write!(&mut raw, "{name}: {value}\r\n");
    }
    if case.auth.as_deref() == Some("bearer") && !has_auth_override {
        let tok = token
            .filter(|t| !t.is_empty())
            .ok_or_else(|| ReplayError::MissingToken {
                case_id: case.id.clone(),
            })?;
        if !is_valid_bearer_header_token(tok) {
            return Err(ReplayError::InvalidHeader {
                case_id: case.id.clone(),
                name: "authorization".to_string(),
                message: "invalid bearer token header value".to_string(),
            });
        }
        let _ = write!(&mut raw, "Authorization: Bearer {tok}\r\n");
    }
    raw.push_str("\r\n");
    Ok(raw.into_bytes())
}

fn find_header_end(buf: &[u8]) -> Option<usize> {
    buf.windows(4)
        .position(|w| w == b"\r\n\r\n")
        .map(|pos| pos + 4)
}

async fn read_http_head(
    stream: &mut TcpStream,
    buf: &mut Vec<u8>,
    target: &ParsedTarget,
    case_id: &str,
) -> Result<(u16, BTreeMap<String, String>), ReplayError> {
    let mut chunk = [0u8; 4096];
    let header_end = loop {
        if let Some(end) = find_header_end(buf) {
            break end;
        }
        if buf.len() >= MAX_WS_HEADER_BYTES {
            return Err(ReplayError::Transport {
                target: target.connect_addr.clone(),
                case_id: case_id.to_string(),
                message: "WebSocket HTTP response headers exceeded 64 KiB".to_string(),
            });
        }
        let n = stream
            .read(&mut chunk)
            .await
            .map_err(|err| ReplayError::Transport {
                target: target.connect_addr.clone(),
                case_id: case_id.to_string(),
                message: err.to_string(),
            })?;
        if n == 0 {
            return Err(ReplayError::Transport {
                target: target.connect_addr.clone(),
                case_id: case_id.to_string(),
                message: "EOF before WebSocket HTTP response headers".to_string(),
            });
        }
        buf.extend_from_slice(&chunk[..n]);
    };

    let mut parsed_headers = [httparse::EMPTY_HEADER; MAX_RESPONSE_HEADERS];
    let mut resp = httparse::Response::new(&mut parsed_headers);
    let status = match resp.parse(&buf[..header_end]) {
        Ok(httparse::Status::Complete(_)) => resp.code.ok_or_else(|| ReplayError::Transport {
            target: target.connect_addr.clone(),
            case_id: case_id.to_string(),
            message: "missing HTTP status code".to_string(),
        })?,
        Ok(httparse::Status::Partial) => {
            return Err(ReplayError::Transport {
                target: target.connect_addr.clone(),
                case_id: case_id.to_string(),
                message: "incomplete HTTP response headers".to_string(),
            });
        }
        Err(err) => {
            return Err(ReplayError::Transport {
                target: target.connect_addr.clone(),
                case_id: case_id.to_string(),
                message: format!("invalid HTTP response header: {err}"),
            });
        }
    };

    let mut header_map = HeaderMap::new();
    for hdr in resp.headers {
        if let (Ok(name), Ok(val)) = (
            http::HeaderName::from_bytes(hdr.name.as_bytes()),
            http::HeaderValue::from_bytes(hdr.value),
        ) {
            header_map.append(name, val);
        }
    }
    let headers = collect_response_headers(&header_map);
    buf.drain(..header_end);
    Ok((status, headers))
}

async fn read_final_ws_http_head(
    stream: &mut TcpStream,
    target: &ParsedTarget,
    case_id: &str,
) -> Result<(u16, BTreeMap<String, String>, Vec<u8>), ReplayError> {
    let mut buf = Vec::with_capacity(4096);
    for _ in 0..=MAX_INTERMEDIATE_1XX {
        let (status, headers) = read_http_head(stream, &mut buf, target, case_id).await?;
        if (100..200).contains(&status) && status != 101 {
            continue;
        }
        return Ok((status, headers, buf));
    }
    Err(ReplayError::Transport {
        target: target.connect_addr.clone(),
        case_id: case_id.to_string(),
        message: "too many intermediate 1xx responses during WebSocket handshake".to_string(),
    })
}

async fn read_more(
    stream: &mut TcpStream,
    buf: &mut Vec<u8>,
    target: &ParsedTarget,
    case_id: &str,
) -> Result<usize, ReplayError> {
    let mut chunk = [0u8; 4096];
    let n = stream
        .read(&mut chunk)
        .await
        .map_err(|err| ReplayError::Transport {
            target: target.connect_addr.clone(),
            case_id: case_id.to_string(),
            message: err.to_string(),
        })?;
    buf.extend_from_slice(&chunk[..n]);
    Ok(n)
}

async fn decode_chunked_body(
    stream: &mut TcpStream,
    mut buf: Vec<u8>,
    target: &ParsedTarget,
    case_id: &str,
) -> Result<Vec<u8>, ReplayError> {
    let mut body = Vec::new();
    let mut pos = 0usize;
    loop {
        let line_end = loop {
            if let Some(rel) = buf[pos..].windows(2).position(|w| w == b"\r\n") {
                break pos + rel;
            }
            if buf.len() - pos > 8192 {
                return Err(ReplayError::Transport {
                    target: target.connect_addr.clone(),
                    case_id: case_id.to_string(),
                    message: "chunked size line too long".to_string(),
                });
            }
            if read_more(stream, &mut buf, target, case_id).await? == 0 {
                return Err(ReplayError::Transport {
                    target: target.connect_addr.clone(),
                    case_id: case_id.to_string(),
                    message: "unexpected EOF reading chunked size".to_string(),
                });
            }
        };
        let size_line =
            std::str::from_utf8(&buf[pos..line_end]).map_err(|_| ReplayError::Transport {
                target: target.connect_addr.clone(),
                case_id: case_id.to_string(),
                message: "non-UTF8 chunk size".to_string(),
            })?;
        let hex_size = size_line.split(';').next().unwrap_or("").trim();
        let chunk_len =
            usize::from_str_radix(hex_size, 16).map_err(|_| ReplayError::Transport {
                target: target.connect_addr.clone(),
                case_id: case_id.to_string(),
                message: format!("invalid chunk size `{hex_size}`"),
            })?;
        pos = line_end + 2;
        if chunk_len == 0 {
            loop {
                let trailer_end = loop {
                    if let Some(rel) = buf[pos..].windows(2).position(|w| w == b"\r\n") {
                        break pos + rel;
                    }
                    if buf.len() - pos > 8192 {
                        return Err(ReplayError::Transport {
                            target: target.connect_addr.clone(),
                            case_id: case_id.to_string(),
                            message: "chunked trailer line too long".to_string(),
                        });
                    }
                    if read_more(stream, &mut buf, target, case_id).await? == 0 {
                        return Err(ReplayError::Transport {
                            target: target.connect_addr.clone(),
                            case_id: case_id.to_string(),
                            message: "unexpected EOF reading chunked trailers".to_string(),
                        });
                    }
                };
                if trailer_end == pos {
                    return Ok(body);
                }
                pos = trailer_end + 2;
            }
        }
        if body.len().saturating_add(chunk_len) > MAX_WS_REJECTION_BODY_BYTES {
            return Err(ReplayError::Transport {
                target: target.connect_addr.clone(),
                case_id: case_id.to_string(),
                message: "WebSocket rejection body exceeded limit".to_string(),
            });
        }
        while buf.len() < pos + chunk_len + 2 {
            if read_more(stream, &mut buf, target, case_id).await? == 0 {
                return Err(ReplayError::Transport {
                    target: target.connect_addr.clone(),
                    case_id: case_id.to_string(),
                    message: "unexpected EOF inside chunked body".to_string(),
                });
            }
        }
        body.extend_from_slice(&buf[pos..pos + chunk_len]);
        if &buf[pos + chunk_len..pos + chunk_len + 2] != b"\r\n" {
            return Err(ReplayError::Transport {
                target: target.connect_addr.clone(),
                case_id: case_id.to_string(),
                message: "missing CRLF after chunk payload".to_string(),
            });
        }
        pos += chunk_len + 2;
    }
}

async fn read_non_101_body(
    stream: &mut TcpStream,
    status: u16,
    headers: &BTreeMap<String, String>,
    mut leftover: Vec<u8>,
    target: &ParsedTarget,
    case_id: &str,
) -> Result<Vec<u8>, ReplayError> {
    if (100..200).contains(&status) || status == 204 || status == 304 {
        return Ok(Vec::new());
    }
    let is_chunked = headers
        .get("transfer-encoding")
        .is_some_and(|te| te.to_ascii_lowercase().contains("chunked"));
    if is_chunked {
        return timeout(
            WS_BODY_TIMEOUT,
            decode_chunked_body(stream, leftover, target, case_id),
        )
        .await
        .map_err(|_| ReplayError::Transport {
            target: target.connect_addr.clone(),
            case_id: case_id.to_string(),
            message: "timed out reading chunked rejection body".to_string(),
        })?;
    }
    if let Some(cl_raw) = headers.get("content-length") {
        let len = cl_raw
            .trim()
            .parse::<usize>()
            .map_err(|_| ReplayError::Transport {
                target: target.connect_addr.clone(),
                case_id: case_id.to_string(),
                message: format!("invalid Content-Length `{cl_raw}`"),
            })?;
        if len > MAX_WS_REJECTION_BODY_BYTES {
            return Err(ReplayError::Transport {
                target: target.connect_addr.clone(),
                case_id: case_id.to_string(),
                message: "WebSocket rejection body exceeded limit".to_string(),
            });
        }
        timeout(WS_BODY_TIMEOUT, async {
            while leftover.len() < len {
                if read_more(stream, &mut leftover, target, case_id).await? == 0 {
                    return Err(ReplayError::Transport {
                        target: target.connect_addr.clone(),
                        case_id: case_id.to_string(),
                        message: "unexpected EOF reading Content-Length body".to_string(),
                    });
                }
            }
            leftover.truncate(len);
            Ok(leftover)
        })
        .await
        .map_err(|_| ReplayError::Transport {
            target: target.connect_addr.clone(),
            case_id: case_id.to_string(),
            message: "timed out reading rejection body".to_string(),
        })?
    } else {
        timeout(WS_BODY_TIMEOUT, async {
            loop {
                if leftover.len() > MAX_WS_REJECTION_BODY_BYTES {
                    return Err(ReplayError::Transport {
                        target: target.connect_addr.clone(),
                        case_id: case_id.to_string(),
                        message: "WebSocket rejection body exceeded limit".to_string(),
                    });
                }
                if read_more(stream, &mut leftover, target, case_id).await? == 0 {
                    return Ok(leftover);
                }
            }
        })
        .await
        .map_err(|_| ReplayError::Transport {
            target: target.connect_addr.clone(),
            case_id: case_id.to_string(),
            message: "timed out reading EOF-delimited rejection body".to_string(),
        })?
    }
}

fn validate_101_headers(
    headers: &BTreeMap<String, String>,
    expected_accept: &str,
    target: &ParsedTarget,
    case_id: &str,
) -> Result<(), ReplayError> {
    let upgrade_ok = headers
        .get("upgrade")
        .is_some_and(|v| v.trim().eq_ignore_ascii_case("websocket"));
    let conn_ok = headers.get("connection").is_some_and(|v| {
        v.split(',')
            .any(|tok| tok.trim().eq_ignore_ascii_case("upgrade"))
    });
    let accept_ok = headers
        .get("sec-websocket-accept")
        .is_some_and(|v| v.trim() == expected_accept);
    if !upgrade_ok || !conn_ok || !accept_ok {
        return Err(ReplayError::Transport {
            target: target.connect_addr.clone(),
            case_id: case_id.to_string(),
            message: "invalid 101 WebSocket handshake response headers".to_string(),
        });
    }
    Ok(())
}

pub(crate) async fn run_ws_session(
    target: &ParsedTarget,
    case: &RecordedWsCase,
    token: Option<&str>,
) -> Result<WsSessionOutcome, ReplayError> {
    let sec_key = generate_key();
    let expected_accept = derive_accept_key(sec_key.as_bytes());
    let req_bytes = build_ws_upgrade_request(target, case, token, &sec_key)?;

    let (mut stream, status, headers, leftover) = timeout(WS_CONNECT_TIMEOUT, async {
        let mut stream = TcpStream::connect(&target.connect_addr)
            .await
            .map_err(|err| ReplayError::Transport {
                target: target.connect_addr.clone(),
                case_id: case.id.clone(),
                message: err.to_string(),
            })?;
        stream
            .write_all(&req_bytes)
            .await
            .map_err(|err| ReplayError::Transport {
                target: target.connect_addr.clone(),
                case_id: case.id.clone(),
                message: err.to_string(),
            })?;
        let (status, headers, leftover) =
            read_final_ws_http_head(&mut stream, target, &case.id).await?;
        Ok::<_, ReplayError>((stream, status, headers, leftover))
    })
    .await
    .map_err(|_| ReplayError::Transport {
        target: target.connect_addr.clone(),
        case_id: case.id.clone(),
        message: "WebSocket connect timed out".to_string(),
    })??;

    if status != 101 {
        let body =
            read_non_101_body(&mut stream, status, &headers, leftover, target, &case.id).await?;
        return Ok(WsSessionOutcome::HttpRejected(HttpResponseSnapshot {
            status,
            headers,
            body,
        }));
    }

    validate_101_headers(&headers, &expected_accept, target, &case.id)?;
    let mut ws_stream =
        WebSocketStream::from_partially_read(stream, leftover, Role::Client, None).await;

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
    let mut data_frames = 0usize;
    let mut saw_close = false;
    loop {
        if let Some(expected) = case.expected_frames
            && data_frames >= expected
        {
            break;
        }
        let wait_duration = if data_frames == 0 {
            WS_FIRST_FRAME_TIMEOUT
        } else {
            WS_IDLE_FRAME_TIMEOUT
        };
        match timeout(wait_duration, ws_stream.next()).await {
            Ok(Some(Ok(msg))) => {
                if push_ws_message(&mut frames, &mut data_frames, msg) {
                    saw_close = true;
                    if let Some(expected) = case.expected_frames
                        && data_frames < expected
                    {
                        return Err(ReplayError::Transport {
                            target: target.connect_addr.clone(),
                            case_id: case.id.clone(),
                            message: format!(
                                "WebSocket closed early after {data_frames} data frames (expected {expected})"
                            ),
                        });
                    }
                    break;
                }
            }
            Ok(None) => {
                if let Some(expected) = case.expected_frames
                    && data_frames < expected
                {
                    return Err(ReplayError::Transport {
                        target: target.connect_addr.clone(),
                        case_id: case.id.clone(),
                        message: format!(
                            "WebSocket EOF after {data_frames} data frames (expected {expected})"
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
                            "WebSocket timed out after {data_frames} data frames (expected {expected})"
                        ),
                    });
                }
                return Err(ReplayError::Transport {
                    target: target.connect_addr.clone(),
                    case_id: case.id.clone(),
                    message: format!(
                        "WebSocket read timed out after {data_frames} data frames without Close frame"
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
                if push_ws_message(&mut frames, &mut data_frames, msg) {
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

    Ok(WsSessionOutcome::Upgraded { headers, frames })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn build_ws_upgrade_request_rejects_invalid_header_bearer_tokens() {
        let target = ParsedTarget {
            host_header: "127.0.0.1:4317".to_string(),
            port: 4317,
            connect_addr: "127.0.0.1:4317".to_string(),
            base_path: String::new(),
            is_ws: true,
        };
        let case = RecordedWsCase {
            id: "ws-bearer-ctl".to_string(),
            path: "/ws".to_string(),
            headers: BTreeMap::new(),
            auth: Some("bearer".to_string()),
            send_frames: Vec::new(),
            expected_frames: None,
            volatile: BTreeMap::new(),
        };
        assert!(
            build_ws_upgrade_request(&target, &case, Some("ok_ascii_token_0123456789abcdef"), "k")
                .is_ok()
        );
        for bad in [
            "\u{10000}".repeat(16),
            "0123456789abcdef\x000123456789abcdef".to_string(),
            "0123456789abcdef\x7f0123456789abcdef".to_string(),
        ] {
            let err = build_ws_upgrade_request(&target, &case, Some(&bad), "k").unwrap_err();
            assert!(matches!(err, ReplayError::InvalidHeader { .. }));
        }
    }
}
