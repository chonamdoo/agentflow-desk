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
use tokio_tungstenite::tungstenite::protocol::{Role, WebSocketConfig};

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
const WS_SESSION_TIMEOUT: Duration = Duration::from_secs(5);
const WS_BODY_TIMEOUT: Duration = Duration::from_secs(10);
const MAX_WS_HEADER_BYTES: usize = 64 * 1024;
const MAX_WS_REJECTION_BODY_BYTES: usize = 4 * 1024 * 1024;
const MAX_WS_MESSAGE_BYTES: usize = 1024 * 1024;
const MAX_WS_FRAME_BYTES: usize = 1024 * 1024;
const MAX_WS_TRANSCRIPT_BYTES: usize = 4 * 1024 * 1024;
const MAX_WS_CONTROL_FRAMES: usize = 64;
const MAX_WS_DATA_FRAMES: usize = 1024;
const MAX_RESPONSE_HEADERS: usize = 256;
const MAX_INTERMEDIATE_1XX: usize = 16;

struct WsReplayLimits {
    first_frame_timeout: Duration,
    idle_frame_timeout: Duration,
    close_timeout: Duration,
    session_timeout: Duration,
    max_control_frames: usize,
    max_data_frames: usize,
    max_message_bytes: usize,
    max_frame_bytes: usize,
    max_transcript_bytes: usize,
    max_rejection_body_bytes: usize,
}

impl Default for WsReplayLimits {
    fn default() -> Self {
        Self {
            first_frame_timeout: WS_FIRST_FRAME_TIMEOUT,
            idle_frame_timeout: WS_IDLE_FRAME_TIMEOUT,
            close_timeout: WS_CLOSE_TIMEOUT,
            session_timeout: WS_SESSION_TIMEOUT,
            max_control_frames: MAX_WS_CONTROL_FRAMES,
            max_data_frames: MAX_WS_DATA_FRAMES,
            max_message_bytes: MAX_WS_MESSAGE_BYTES,
            max_frame_bytes: MAX_WS_FRAME_BYTES,
            max_transcript_bytes: MAX_WS_TRANSCRIPT_BYTES,
            max_rejection_body_bytes: MAX_WS_REJECTION_BODY_BYTES,
        }
    }
}

enum WsFrameAction {
    Continue,
    Close,
    ControlLimit,
    DataLimit,
    TranscriptLimit,
}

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

fn push_ws_frame_checked(
    frames: &mut Vec<WsFrameSnapshot>,
    transcript_bytes: &mut usize,
    max_transcript_bytes: usize,
    kind: &str,
    text: String,
) -> bool {
    let Some(next_total) = transcript_bytes.checked_add(text.len()) else {
        return false;
    };
    if next_total > max_transcript_bytes {
        return false;
    }
    *transcript_bytes = next_total;
    frames.push(WsFrameSnapshot {
        kind: kind.to_string(),
        text,
    });
    true
}

fn push_ws_message(
    frames: &mut Vec<WsFrameSnapshot>,
    data_frames: &mut usize,
    control_frames: &mut usize,
    transcript_bytes: &mut usize,
    limits: &WsReplayLimits,
    message: Message,
) -> WsFrameAction {
    match message {
        Message::Text(text) => {
            *data_frames += 1;
            if *data_frames > limits.max_data_frames {
                return WsFrameAction::DataLimit;
            }
            if !push_ws_frame_checked(
                frames,
                transcript_bytes,
                limits.max_transcript_bytes,
                "text",
                text.to_string(),
            ) {
                return WsFrameAction::TranscriptLimit;
            }
            WsFrameAction::Continue
        }
        Message::Binary(bin) => {
            *data_frames += 1;
            if *data_frames > limits.max_data_frames {
                return WsFrameAction::DataLimit;
            }
            let encoded = format_binary_hex(&bin);
            if !push_ws_frame_checked(
                frames,
                transcript_bytes,
                limits.max_transcript_bytes,
                "binary",
                encoded,
            ) {
                return WsFrameAction::TranscriptLimit;
            }
            WsFrameAction::Continue
        }
        Message::Ping(data) => {
            *control_frames += 1;
            if *control_frames > limits.max_control_frames {
                return WsFrameAction::ControlLimit;
            }
            let encoded = format_binary_hex(&data);
            if !push_ws_frame_checked(
                frames,
                transcript_bytes,
                limits.max_transcript_bytes,
                "ping",
                encoded,
            ) {
                return WsFrameAction::TranscriptLimit;
            }
            WsFrameAction::Continue
        }
        Message::Pong(data) => {
            *control_frames += 1;
            if *control_frames > limits.max_control_frames {
                return WsFrameAction::ControlLimit;
            }
            let encoded = format_binary_hex(&data);
            if !push_ws_frame_checked(
                frames,
                transcript_bytes,
                limits.max_transcript_bytes,
                "pong",
                encoded,
            ) {
                return WsFrameAction::TranscriptLimit;
            }
            WsFrameAction::Continue
        }
        Message::Close(close_frame) => {
            let text = match close_frame {
                Some(cf) => format!("{}:{}", cf.code, cf.reason),
                None => String::new(),
            };
            if !push_ws_frame_checked(
                frames,
                transcript_bytes,
                limits.max_transcript_bytes,
                "close",
                text,
            ) {
                return WsFrameAction::TranscriptLimit;
            }
            WsFrameAction::Close
        }
        Message::Frame(_) => WsFrameAction::Continue,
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

async fn read_more_bounded(
    stream: &mut TcpStream,
    buf: &mut Vec<u8>,
    wire_bytes: &mut usize,
    max_wire_bytes: usize,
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
    let Some(next_wire) = wire_bytes.checked_add(n) else {
        return Err(ReplayError::Transport {
            target: target.connect_addr.clone(),
            case_id: case_id.to_string(),
            message: "WebSocket rejection body exceeded limit".to_string(),
        });
    };
    if next_wire > max_wire_bytes {
        return Err(ReplayError::Transport {
            target: target.connect_addr.clone(),
            case_id: case_id.to_string(),
            message: "WebSocket rejection body exceeded limit".to_string(),
        });
    }
    *wire_bytes = next_wire;
    buf.extend_from_slice(&chunk[..n]);
    Ok(n)
}

async fn decode_chunked_body(
    stream: &mut TcpStream,
    mut buf: Vec<u8>,
    max_wire_bytes: usize,
    target: &ParsedTarget,
    case_id: &str,
) -> Result<Vec<u8>, ReplayError> {
    let mut wire_bytes = buf.len();
    if wire_bytes > max_wire_bytes {
        return Err(ReplayError::Transport {
            target: target.connect_addr.clone(),
            case_id: case_id.to_string(),
            message: "WebSocket rejection body exceeded limit".to_string(),
        });
    }
    let mut body = Vec::new();
    let mut pos = 0usize;
    loop {
        if pos > 0 {
            buf.drain(..pos);
            pos = 0;
        }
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
            if read_more_bounded(
                stream,
                &mut buf,
                &mut wire_bytes,
                max_wire_bytes,
                target,
                case_id,
            )
            .await?
                == 0
            {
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
        if !hex_size
            .bytes()
            .next()
            .is_some_and(|b| b.is_ascii_hexdigit())
        {
            return Err(ReplayError::Transport {
                target: target.connect_addr.clone(),
                case_id: case_id.to_string(),
                message: "invalid chunk size".to_string(),
            });
        }
        let chunk_len =
            usize::from_str_radix(hex_size, 16).map_err(|_| ReplayError::Transport {
                target: target.connect_addr.clone(),
                case_id: case_id.to_string(),
                message: "invalid chunk size".to_string(),
            })?;
        pos = line_end + 2;
        if chunk_len == 0 {
            loop {
                if pos > 0 {
                    buf.drain(..pos);
                    pos = 0;
                }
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
                    if read_more_bounded(
                        stream,
                        &mut buf,
                        &mut wire_bytes,
                        max_wire_bytes,
                        target,
                        case_id,
                    )
                    .await?
                        == 0
                    {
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
        if body.len().saturating_add(chunk_len) > max_wire_bytes {
            return Err(ReplayError::Transport {
                target: target.connect_addr.clone(),
                case_id: case_id.to_string(),
                message: "WebSocket rejection body exceeded limit".to_string(),
            });
        }
        while buf.len() < pos + chunk_len + 2 {
            if read_more_bounded(
                stream,
                &mut buf,
                &mut wire_bytes,
                max_wire_bytes,
                target,
                case_id,
            )
            .await?
                == 0
            {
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

struct RejectionBodyCtx<'a> {
    deadline: tokio::time::Instant,
    max_wire_bytes: usize,
    target: &'a ParsedTarget,
    case_id: &'a str,
}

async fn read_non_101_body(
    stream: &mut TcpStream,
    status: u16,
    headers: &BTreeMap<String, String>,
    mut leftover: Vec<u8>,
    ctx: &RejectionBodyCtx<'_>,
) -> Result<Vec<u8>, ReplayError> {
    if (100..200).contains(&status) || status == 204 || status == 304 {
        return Ok(Vec::new());
    }
    let remaining = ctx
        .deadline
        .saturating_duration_since(tokio::time::Instant::now());
    if remaining.is_zero() {
        return Err(ReplayError::Transport {
            target: ctx.target.connect_addr.clone(),
            case_id: ctx.case_id.to_string(),
            message: "WebSocket replay exceeded overall deadline".to_string(),
        });
    }
    let body_wait = WS_BODY_TIMEOUT.min(remaining);
    let is_chunked = headers
        .get("transfer-encoding")
        .is_some_and(|te| te.to_ascii_lowercase().contains("chunked"));
    if is_chunked {
        return timeout(
            body_wait,
            decode_chunked_body(
                stream,
                leftover,
                ctx.max_wire_bytes,
                ctx.target,
                ctx.case_id,
            ),
        )
        .await
        .map_err(|_| ReplayError::Transport {
            target: ctx.target.connect_addr.clone(),
            case_id: ctx.case_id.to_string(),
            message: "timed out reading chunked rejection body".to_string(),
        })?;
    }
    let mut wire_bytes = leftover.len();
    if wire_bytes > ctx.max_wire_bytes {
        return Err(ReplayError::Transport {
            target: ctx.target.connect_addr.clone(),
            case_id: ctx.case_id.to_string(),
            message: "WebSocket rejection body exceeded limit".to_string(),
        });
    }
    if let Some(cl_raw) = headers.get("content-length") {
        let len = cl_raw
            .trim()
            .parse::<usize>()
            .map_err(|_| ReplayError::Transport {
                target: ctx.target.connect_addr.clone(),
                case_id: ctx.case_id.to_string(),
                message: "invalid Content-Length".to_string(),
            })?;
        if len > ctx.max_wire_bytes {
            return Err(ReplayError::Transport {
                target: ctx.target.connect_addr.clone(),
                case_id: ctx.case_id.to_string(),
                message: "WebSocket rejection body exceeded limit".to_string(),
            });
        }
        timeout(body_wait, async {
            while leftover.len() < len {
                if read_more_bounded(
                    stream,
                    &mut leftover,
                    &mut wire_bytes,
                    ctx.max_wire_bytes,
                    ctx.target,
                    ctx.case_id,
                )
                .await?
                    == 0
                {
                    return Err(ReplayError::Transport {
                        target: ctx.target.connect_addr.clone(),
                        case_id: ctx.case_id.to_string(),
                        message: "unexpected EOF reading Content-Length body".to_string(),
                    });
                }
            }
            leftover.truncate(len);
            Ok(leftover)
        })
        .await
        .map_err(|_| ReplayError::Transport {
            target: ctx.target.connect_addr.clone(),
            case_id: ctx.case_id.to_string(),
            message: "timed out reading rejection body".to_string(),
        })?
    } else {
        timeout(body_wait, async {
            loop {
                if read_more_bounded(
                    stream,
                    &mut leftover,
                    &mut wire_bytes,
                    ctx.max_wire_bytes,
                    ctx.target,
                    ctx.case_id,
                )
                .await?
                    == 0
                {
                    return Ok(leftover);
                }
            }
        })
        .await
        .map_err(|_| ReplayError::Transport {
            target: ctx.target.connect_addr.clone(),
            case_id: ctx.case_id.to_string(),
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
    run_ws_session_with_limits(target, case, token, &WsReplayLimits::default()).await
}

async fn run_ws_session_with_limits(
    target: &ParsedTarget,
    case: &RecordedWsCase,
    token: Option<&str>,
    limits: &WsReplayLimits,
) -> Result<WsSessionOutcome, ReplayError> {
    let sec_key = generate_key();
    let expected_accept = derive_accept_key(sec_key.as_bytes());
    let req_bytes = build_ws_upgrade_request(target, case, token, &sec_key)?;
    let deadline = tokio::time::Instant::now() + limits.session_timeout;
    let connect_wait =
        WS_CONNECT_TIMEOUT.min(deadline.saturating_duration_since(tokio::time::Instant::now()));

    let (mut stream, status, headers, leftover) = timeout(connect_wait, async {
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
        let rej_ctx = RejectionBodyCtx {
            deadline,
            max_wire_bytes: limits.max_rejection_body_bytes,
            target,
            case_id: &case.id,
        };
        let body = read_non_101_body(&mut stream, status, &headers, leftover, &rej_ctx).await?;
        return Ok(WsSessionOutcome::HttpRejected(HttpResponseSnapshot {
            status,
            headers,
            body,
        }));
    }

    validate_101_headers(&headers, &expected_accept, target, &case.id)?;
    let ws_config = WebSocketConfig::default()
        .max_message_size(Some(limits.max_message_bytes))
        .max_frame_size(Some(limits.max_frame_bytes));
    let mut ws_stream =
        WebSocketStream::from_partially_read(stream, leftover, Role::Client, Some(ws_config)).await;

    for payload in &case.send_frames {
        let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
        if remaining.is_zero() {
            return Err(ReplayError::Transport {
                target: target.connect_addr.clone(),
                case_id: case.id.clone(),
                message: "WebSocket replay exceeded overall deadline while sending frames"
                    .to_string(),
            });
        }
        timeout(
            remaining,
            ws_stream.send(Message::Text(payload.clone().into())),
        )
        .await
        .map_err(|_| ReplayError::Transport {
            target: target.connect_addr.clone(),
            case_id: case.id.clone(),
            message: "WebSocket replay exceeded overall deadline while sending frames".to_string(),
        })?
        .map_err(|err| ReplayError::Transport {
            target: target.connect_addr.clone(),
            case_id: case.id.clone(),
            message: err.to_string(),
        })?;
    }

    let mut frames = Vec::new();
    let mut data_frames = 0usize;
    let mut control_frames = 0usize;
    let mut transcript_bytes = 0usize;
    let mut saw_close = false;
    loop {
        if let Some(expected) = case.expected_frames
            && data_frames >= expected
        {
            break;
        }
        let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
        if remaining.is_zero() {
            return Err(ReplayError::Transport {
                target: target.connect_addr.clone(),
                case_id: case.id.clone(),
                message: format!(
                    "WebSocket replay exceeded overall deadline after {data_frames} data frames"
                ),
            });
        }
        let per_frame_wait = if data_frames == 0 {
            limits.first_frame_timeout
        } else {
            limits.idle_frame_timeout
        };
        let wait_duration = per_frame_wait.min(remaining);
        match timeout(wait_duration, ws_stream.next()).await {
            Ok(Some(Ok(msg))) => {
                match push_ws_message(
                    &mut frames,
                    &mut data_frames,
                    &mut control_frames,
                    &mut transcript_bytes,
                    limits,
                    msg,
                ) {
                    WsFrameAction::Continue => {}
                    WsFrameAction::ControlLimit => {
                        return Err(ReplayError::Transport {
                            target: target.connect_addr.clone(),
                            case_id: case.id.clone(),
                            message: format!(
                                "WebSocket control frame count exceeded limit ({})",
                                limits.max_control_frames
                            ),
                        });
                    }
                    WsFrameAction::DataLimit => {
                        return Err(ReplayError::Transport {
                            target: target.connect_addr.clone(),
                            case_id: case.id.clone(),
                            message: format!(
                                "WebSocket data frame count exceeded limit ({})",
                                limits.max_data_frames
                            ),
                        });
                    }
                    WsFrameAction::TranscriptLimit => {
                        return Err(ReplayError::Transport {
                            target: target.connect_addr.clone(),
                            case_id: case.id.clone(),
                            message: format!(
                                "WebSocket transcript exceeded {} byte limit",
                                limits.max_transcript_bytes
                            ),
                        });
                    }
                    WsFrameAction::Close => {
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
                if tokio::time::Instant::now() >= deadline {
                    return Err(ReplayError::Transport {
                        target: target.connect_addr.clone(),
                        case_id: case.id.clone(),
                        message: format!(
                            "WebSocket replay exceeded overall deadline after {data_frames} data frames"
                        ),
                    });
                }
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
        let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
        if remaining.is_zero() {
            return Err(ReplayError::Transport {
                target: target.connect_addr.clone(),
                case_id: case.id.clone(),
                message: format!(
                    "WebSocket replay exceeded overall deadline after {data_frames} data frames"
                ),
            });
        }
        timeout(remaining, ws_stream.send(Message::Close(None)))
            .await
            .map_err(|_| ReplayError::Transport {
                target: target.connect_addr.clone(),
                case_id: case.id.clone(),
                message: "WebSocket timed out waiting for close handshake".to_string(),
            })?
            .map_err(|err| ReplayError::Transport {
                target: target.connect_addr.clone(),
                case_id: case.id.clone(),
                message: err.to_string(),
            })?;
        let close_wait = limits
            .close_timeout
            .min(deadline.saturating_duration_since(tokio::time::Instant::now()));
        let close_res = timeout(close_wait, async {
            while let Some(item) = ws_stream.next().await {
                let msg = item.map_err(|err| ReplayError::Transport {
                    target: target.connect_addr.clone(),
                    case_id: case.id.clone(),
                    message: err.to_string(),
                })?;
                match push_ws_message(
                    &mut frames,
                    &mut data_frames,
                    &mut control_frames,
                    &mut transcript_bytes,
                    limits,
                    msg,
                ) {
                    WsFrameAction::Continue => {}
                    WsFrameAction::Close => return Ok(()),
                    WsFrameAction::ControlLimit => {
                        return Err(ReplayError::Transport {
                            target: target.connect_addr.clone(),
                            case_id: case.id.clone(),
                            message: format!(
                                "WebSocket control frame count exceeded limit ({})",
                                limits.max_control_frames
                            ),
                        });
                    }
                    WsFrameAction::DataLimit => {
                        return Err(ReplayError::Transport {
                            target: target.connect_addr.clone(),
                            case_id: case.id.clone(),
                            message: format!(
                                "WebSocket data frame count exceeded limit ({})",
                                limits.max_data_frames
                            ),
                        });
                    }
                    WsFrameAction::TranscriptLimit => {
                        return Err(ReplayError::Transport {
                            target: target.connect_addr.clone(),
                            case_id: case.id.clone(),
                            message: format!(
                                "WebSocket transcript exceeded {} byte limit",
                                limits.max_transcript_bytes
                            ),
                        });
                    }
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
    use bytes::Bytes;
    use tokio::net::TcpListener;
    use tokio_tungstenite::accept_async;

    use super::*;

    async fn spawn_ping_flood_ws_server(interval: Duration) -> std::net::SocketAddr {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let addr = listener.local_addr().expect("addr");
        tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                tokio::spawn(async move {
                    let Ok(mut ws) = accept_async(stream).await else {
                        return;
                    };
                    loop {
                        if ws
                            .send(Message::Ping(Bytes::from_static(b"hb")))
                            .await
                            .is_err()
                        {
                            break;
                        }
                        tokio::time::sleep(interval).await;
                    }
                });
            }
        });
        addr
    }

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

    #[tokio::test]
    async fn ws_replay_caps_control_frames_and_overall_deadline() {
        let fast_ping_addr = spawn_ping_flood_ws_server(Duration::from_millis(5)).await;
        let fast_target = ParsedTarget {
            host_header: fast_ping_addr.to_string(),
            port: fast_ping_addr.port(),
            connect_addr: fast_ping_addr.to_string(),
            base_path: String::new(),
            is_ws: true,
        };
        let case = RecordedWsCase {
            id: "ws-ping-flood".to_string(),
            path: "/ws".to_string(),
            headers: BTreeMap::new(),
            auth: Some("none".to_string()),
            send_frames: Vec::new(),
            expected_frames: Some(1),
            volatile: BTreeMap::new(),
        };
        let control_cap_limits = WsReplayLimits {
            first_frame_timeout: Duration::from_millis(200),
            idle_frame_timeout: Duration::from_millis(200),
            close_timeout: Duration::from_millis(200),
            session_timeout: Duration::from_secs(2),
            max_control_frames: 4,
            max_data_frames: 16,
            ..Default::default()
        };
        let cap_err = run_ws_session_with_limits(&fast_target, &case, None, &control_cap_limits)
            .await
            .err()
            .expect("control frame flood should fail");
        match cap_err {
            ReplayError::Transport { message, .. } => {
                assert!(
                    message.contains("control frame count exceeded limit (4)"),
                    "unexpected message: {message}"
                );
            }
            other => panic!("unexpected error: {other:?}"),
        }

        let slow_ping_addr = spawn_ping_flood_ws_server(Duration::from_millis(25)).await;
        let slow_target = ParsedTarget {
            host_header: slow_ping_addr.to_string(),
            port: slow_ping_addr.port(),
            connect_addr: slow_ping_addr.to_string(),
            base_path: String::new(),
            is_ws: true,
        };
        let deadline_limits = WsReplayLimits {
            first_frame_timeout: Duration::from_millis(80),
            idle_frame_timeout: Duration::from_millis(80),
            close_timeout: Duration::from_millis(80),
            session_timeout: Duration::from_millis(120),
            max_control_frames: 100,
            max_data_frames: 16,
            ..Default::default()
        };
        let deadline_err = run_ws_session_with_limits(&slow_target, &case, None, &deadline_limits)
            .await
            .err()
            .expect("continuous control frames should hit overall deadline");
        match deadline_err {
            ReplayError::Transport { message, .. } => {
                assert!(
                    message.contains("overall deadline"),
                    "unexpected message: {message}"
                );
            }
            other => panic!("unexpected error: {other:?}"),
        }
    }

    #[tokio::test]
    async fn ws_replay_shares_deadline_and_caps_wire_rejection_and_transcript_bytes() {
        let slow_hs_listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let slow_hs_addr = slow_hs_listener.local_addr().expect("addr");
        tokio::spawn(async move {
            while let Ok((mut stream, _)) = slow_hs_listener.accept().await {
                tokio::spawn(async move {
                    let mut buf = [0u8; 1024];
                    let _ = stream.read(&mut buf).await;
                    tokio::time::sleep(Duration::from_millis(500)).await;
                    let _ = stream.shutdown().await;
                });
            }
        });
        let slow_hs_target = ParsedTarget {
            host_header: slow_hs_addr.to_string(),
            port: slow_hs_addr.port(),
            connect_addr: slow_hs_addr.to_string(),
            base_path: String::new(),
            is_ws: true,
        };
        let case = RecordedWsCase {
            id: "ws-shared-deadline".to_string(),
            path: "/ws".to_string(),
            headers: BTreeMap::new(),
            auth: Some("none".to_string()),
            send_frames: Vec::new(),
            expected_frames: Some(1),
            volatile: BTreeMap::new(),
        };
        let short_limits = WsReplayLimits {
            first_frame_timeout: Duration::from_secs(5),
            idle_frame_timeout: Duration::from_secs(5),
            close_timeout: Duration::from_secs(5),
            session_timeout: Duration::from_millis(80),
            ..Default::default()
        };
        let start = std::time::Instant::now();
        let hs_err = run_ws_session_with_limits(&slow_hs_target, &case, None, &short_limits)
            .await
            .err()
            .expect("slow handshake must hit session_timeout");
        let elapsed = start.elapsed();
        assert!(
            elapsed >= Duration::from_millis(50) && elapsed < Duration::from_millis(250),
            "handshake ignored overall session_timeout: elapsed={elapsed:?}, err={hs_err}"
        );
        assert!(
            hs_err.to_string().contains("timed out"),
            "expected timeout error, got: {hs_err}"
        );

        let rej_listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let rej_addr = rej_listener.local_addr().expect("addr");
        tokio::spawn(async move {
            while let Ok((mut stream, _)) = rej_listener.accept().await {
                tokio::spawn(async move {
                    let mut buf = [0u8; 1024];
                    let _ = stream.read(&mut buf).await;
                    let req = String::from_utf8_lossy(&buf);
                    let resp = if req.contains("/bad-chunk") {
                        "HTTP/1.1 400 Bad Request\r\nTransfer-Encoding: chunked\r\n\r\nhttps://alice:s3cret_pw@example.com\r\n"
                    } else if req.contains("/bad-cl") {
                        "HTTP/1.1 400 Bad Request\r\nContent-Length: https://alice:s3cret_pw@example.com\r\n\r\n"
                    } else {
                        "HTTP/1.1 400 Bad Request\r\nTransfer-Encoding: chunked\r\n\r\n1\r\na\r\n0\r\nX-Trailer-Pad: 0123456789abcdef\r\nX-Trailer-Pad2: 0123456789abcdef\r\n\r\n"
                    };
                    let _ = stream.write_all(resp.as_bytes()).await;
                    let _ = stream.shutdown().await;
                });
            }
        });
        let rej_target = ParsedTarget {
            host_header: rej_addr.to_string(),
            port: rej_addr.port(),
            connect_addr: rej_addr.to_string(),
            base_path: String::new(),
            is_ws: true,
        };
        for path in ["/bad-chunk", "/bad-cl"] {
            let err_case = RecordedWsCase {
                id: "ws-secret-err".to_string(),
                path: path.to_string(),
                ..case.clone()
            };
            let err = run_ws_session_with_limits(
                &rej_target,
                &err_case,
                None,
                &WsReplayLimits::default(),
            )
            .await
            .err()
            .expect("invalid rejection framing must fail");
            let disp = err.to_string();
            let dbg = format!("{err:?}");
            for text in [&disp, &dbg] {
                assert!(!text.contains("alice"), "leaked user in {text}");
                assert!(!text.contains("s3cret_pw"), "leaked password in {text}");
            }
        }
        let wire_cap_case = RecordedWsCase {
            id: "ws-wire-cap".to_string(),
            path: "/wire-cap".to_string(),
            ..case.clone()
        };
        let wire_cap_limits = WsReplayLimits {
            max_rejection_body_bytes: 32,
            ..Default::default()
        };
        let wire_err =
            run_ws_session_with_limits(&rej_target, &wire_cap_case, None, &wire_cap_limits)
                .await
                .err()
                .expect("raw wire bytes including trailers must hit cap");
        assert!(wire_err.to_string().contains("exceeded limit"));

        let big_msg_listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let big_msg_addr = big_msg_listener.local_addr().expect("addr");
        tokio::spawn(async move {
            while let Ok((stream, _)) = big_msg_listener.accept().await {
                tokio::spawn(async move {
                    let Ok(mut ws) = accept_async(stream).await else {
                        return;
                    };
                    let _ = ws.send(Message::Text("a".repeat(200).into())).await;
                    let _ = ws.send(Message::Text("b".repeat(200).into())).await;
                });
            }
        });
        let big_msg_target = ParsedTarget {
            host_header: big_msg_addr.to_string(),
            port: big_msg_addr.port(),
            connect_addr: big_msg_addr.to_string(),
            base_path: String::new(),
            is_ws: true,
        };
        let msg_limit_case = RecordedWsCase {
            id: "ws-msg-cap".to_string(),
            path: "/ws".to_string(),
            expected_frames: Some(2),
            ..case.clone()
        };
        let msg_cap_limits = WsReplayLimits {
            max_message_bytes: 128,
            max_frame_bytes: 1024,
            ..Default::default()
        };
        let msg_err =
            run_ws_session_with_limits(&big_msg_target, &msg_limit_case, None, &msg_cap_limits)
                .await
                .err()
                .expect("message exceeding max_message_bytes must fail");
        let msg_err_text = msg_err.to_string();
        assert!(
            msg_err_text.contains("Message too long") || msg_err_text.contains("200 > 128"),
            "expected max_message_bytes rejection, got: {msg_err_text}"
        );
        let transcript_cap_limits = WsReplayLimits {
            max_message_bytes: 1024,
            max_frame_bytes: 1024,
            max_transcript_bytes: 250,
            ..Default::default()
        };
        let transcript_err = run_ws_session_with_limits(
            &big_msg_target,
            &msg_limit_case,
            None,
            &transcript_cap_limits,
        )
        .await
        .err()
        .expect("transcript budget exceeded");
        assert!(transcript_err.to_string().contains("250 byte limit"));
    }
}
