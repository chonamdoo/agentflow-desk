use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::ExitStatus;
use std::sync::Arc;
use std::time::Duration;

use af_desk_db::DeskDb;
use futures_util::{SinkExt, StreamExt};
use hyper::upgrade::Upgraded;
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::Message;

use crate::routes_batch1::{parse_query_map, run_db};

use super::ws_hub::resolve_pty_ready_payload;

const PTY_CONTROL_PREFIX: char = '\u{0000}';
const DEFAULT_COLS: u16 = 80;
const DEFAULT_ROWS: u16 = 24;
const MAX_COLS: u16 = 1000;
const MAX_ROWS: u16 = 500;
const PTY_READ_BUF_BYTES: usize = 4096;
const POST_EXIT_DRAIN_WINDOW: Duration = Duration::from_millis(150);
const CHILD_EXIT_WAIT_TIMEOUT: Duration = Duration::from_secs(5);

struct PtyLaunchParams {
    cols: u16,
    rows: u16,
    cwd: PathBuf,
    command: Option<String>,
}

enum IncomingWsAction {
    Input(Vec<u8>),
    Resize { cols: u16, rows: u16 },
    Kill,
    Ignore,
}

fn control_frame_text(payload: &Value) -> String {
    format!("{PTY_CONTROL_PREFIX}{payload}")
}

async fn send_pty_error(ws: &mut WebSocketStream<TokioIo<Upgraded>>, message: &str) {
    let frame = control_frame_text(&json!({
        "type": "error",
        "message": message,
    }));
    let _ = ws.send(Message::Text(frame.into())).await;
    let _ = ws.close(None).await;
}

fn parse_dimension(
    raw: Option<&String>,
    default: u16,
    max: u16,
    name: &str,
) -> Result<u16, String> {
    let Some(val) = raw.map(|s| s.trim()).filter(|s| !s.is_empty()) else {
        return Ok(default);
    };
    let parsed = val
        .parse::<u16>()
        .map_err(|_| format!("{name} must be an integer in 1..={max}"))?;
    if !(1..=max).contains(&parsed) {
        return Err(format!("{name} must be in 1..={max}, got {parsed}"));
    }
    Ok(parsed)
}

async fn resolve_pty_launch_params(
    db: &Arc<DeskDb>,
    raw_query: Option<&str>,
    data_dir: Option<&PathBuf>,
) -> Result<PtyLaunchParams, String> {
    let q = parse_query_map(raw_query);
    if let Some(pty_id) = q.get("ptyId").map(|s| s.trim()).filter(|s| !s.is_empty()) {
        return Err(format!("PTY session '{pty_id}' not found"));
    }
    let cols = parse_dimension(q.get("cols"), DEFAULT_COLS, MAX_COLS, "cols")?;
    let rows = parse_dimension(q.get("rows"), DEFAULT_ROWS, MAX_ROWS, "rows")?;
    let command = q
        .get("command")
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    if let Some(ref cmd) = command
        && cmd.contains('\0')
    {
        return Err("command must not contain NUL bytes".to_string());
    }

    let cwd = if let Some(raw_cwd) = q.get("cwd").map(|s| s.trim()).filter(|s| !s.is_empty()) {
        if raw_cwd.contains('\0') {
            return Err("cwd must not contain NUL bytes".to_string());
        }
        let path = PathBuf::from(raw_cwd);
        if !path.is_dir() {
            return Err(format!("cwd does not exist: {raw_cwd}"));
        }
        path
    } else {
        let mut session_cwd: Option<PathBuf> = None;
        if let Some(sid) = q
            .get("sessionId")
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            && let Ok(session) = run_db(db, move |d| d.get_session(&sid)).await
        {
            session_cwd = session
                .worktree_path
                .as_deref()
                .map(PathBuf::from)
                .filter(|p| p.is_dir())
                .or_else(|| {
                    let p = PathBuf::from(&session.cwd);
                    p.is_dir().then_some(p)
                });
        }
        session_cwd
            .or_else(|| data_dir.filter(|d| d.is_dir()).cloned())
            .or_else(|| std::env::current_dir().ok().filter(|d| d.is_dir()))
            .unwrap_or_else(std::env::temp_dir)
    };

    Ok(PtyLaunchParams {
        cols,
        rows,
        cwd,
        command,
    })
}

fn extract_ready_env(ready: &Value) -> BTreeMap<String, String> {
    let mut env = BTreeMap::new();
    if let Some(obj) = ready.get("env").and_then(Value::as_object) {
        for (k, v) in obj {
            if let Some(val) = v.as_str() {
                env.insert(k.clone(), val.to_string());
            }
        }
    }
    env
}

fn decode_utf8_streaming(pending: &mut Vec<u8>, chunk: &[u8]) -> String {
    if chunk.is_empty() {
        return String::new();
    }
    let mut out = String::new();
    let combined;
    let slice: &[u8] = if pending.is_empty() {
        chunk
    } else {
        pending.extend_from_slice(chunk);
        combined = std::mem::take(pending);
        &combined
    };

    let mut pos = 0;
    while pos < slice.len() {
        match std::str::from_utf8(&slice[pos..]) {
            Ok(valid) => {
                out.push_str(valid);
                pos = slice.len();
            }
            Err(err) => {
                let valid_up_to = err.valid_up_to();
                if valid_up_to > 0 {
                    let valid =
                        std::str::from_utf8(&slice[pos..pos + valid_up_to]).unwrap_or_default();
                    out.push_str(valid);
                    pos += valid_up_to;
                }
                match err.error_len() {
                    None => {
                        pending.extend_from_slice(&slice[pos..]);
                        break;
                    }
                    Some(invalid_len) => {
                        out.push('\u{FFFD}');
                        pos += invalid_len;
                    }
                }
            }
        }
    }
    if out.contains('\0') {
        out.replace('\0', "")
    } else {
        out
    }
}

fn flush_utf8_tail(pending: &mut Vec<u8>) -> String {
    if pending.is_empty() {
        return String::new();
    }
    let flushed = String::from_utf8_lossy(pending).into_owned();
    pending.clear();
    if flushed.contains('\0') {
        flushed.replace('\0', "")
    } else {
        flushed
    }
}

fn parse_ws_text_command(txt: &str) -> IncomingWsAction {
    match serde_json::from_str::<Value>(txt) {
        Ok(Value::Object(obj)) => match obj.get("type").and_then(Value::as_str) {
            Some("resize") => {
                let cols = obj
                    .get("cols")
                    .and_then(Value::as_u64)
                    .and_then(|v| u16::try_from(v).ok());
                let rows = obj
                    .get("rows")
                    .and_then(Value::as_u64)
                    .and_then(|v| u16::try_from(v).ok());
                if let (Some(c), Some(r)) = (cols, rows)
                    && (1..=MAX_COLS).contains(&c)
                    && (1..=MAX_ROWS).contains(&r)
                {
                    IncomingWsAction::Resize { cols: c, rows: r }
                } else {
                    IncomingWsAction::Ignore
                }
            }
            Some("kill") => IncomingWsAction::Kill,
            Some("input") => match obj.get("data").and_then(Value::as_str) {
                Some(data) if !data.is_empty() => IncomingWsAction::Input(data.as_bytes().to_vec()),
                _ => IncomingWsAction::Ignore,
            },
            _ => IncomingWsAction::Ignore,
        },
        Ok(_) | Err(_) => {
            if txt.is_empty() {
                IncomingWsAction::Ignore
            } else {
                IncomingWsAction::Input(txt.as_bytes().to_vec())
            }
        }
    }
}

#[cfg(unix)]
fn is_pty_eof_error(err: &std::io::Error) -> bool {
    err.raw_os_error() == Some(libc::EIO)
}

#[cfg(unix)]
fn resolve_shell_command(command: Option<&str>) -> (String, Vec<String>) {
    if let Some(cmd) = command {
        return (
            "/bin/sh".to_string(),
            vec!["-c".to_string(), cmd.to_string()],
        );
    }
    if let Ok(raw_shell) = std::env::var("SHELL") {
        let trimmed = raw_shell.trim();
        if !trimmed.is_empty() && Path::new(trimmed).is_file() {
            return (trimmed.to_string(), Vec::new());
        }
    }
    ("/bin/sh".to_string(), Vec::new())
}

#[cfg(unix)]
async fn drain_post_exit_pty_output(
    ws: &mut WebSocketStream<TokioIo<Upgraded>>,
    pty_read: &mut pty_process::OwnedReadPty,
    utf8_tail: &mut Vec<u8>,
) -> bool {
    let mut buf = [0u8; PTY_READ_BUF_BYTES];
    let deadline = tokio::time::Instant::now() + POST_EXIT_DRAIN_WINDOW;
    loop {
        let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
        if remaining.is_zero() {
            break;
        }
        match tokio::time::timeout(remaining, pty_read.read(&mut buf)).await {
            Ok(Ok(0)) => break,
            Ok(Ok(n)) => {
                let text = decode_utf8_streaming(utf8_tail, &buf[..n]);
                if !text.is_empty() && ws.send(Message::Text(text.into())).await.is_err() {
                    return false;
                }
            }
            Ok(Err(err)) if is_pty_eof_error(&err) => break,
            Ok(Err(_)) | Err(_) => break,
        }
    }
    let tail = flush_utf8_tail(utf8_tail);
    if !tail.is_empty() && ws.send(Message::Text(tail.into())).await.is_err() {
        return false;
    }
    true
}

#[cfg(unix)]
async fn terminate_and_reap_child(child: &mut tokio::process::Child) {
    if matches!(child.try_wait(), Ok(Some(_))) {
        return;
    }
    let _ = child.kill().await;
}

#[cfg(unix)]
async fn wait_child_exit_status(child: &mut tokio::process::Child) -> Option<ExitStatus> {
    match tokio::time::timeout(CHILD_EXIT_WAIT_TIMEOUT, child.wait()).await {
        Ok(Ok(status)) => Some(status),
        Ok(Err(_)) => None,
        Err(_) => {
            let _ = child.kill().await;
            None
        }
    }
}

#[cfg(unix)]
pub(super) async fn run_pty_ws(
    ws: &mut WebSocketStream<TokioIo<Upgraded>>,
    db: Arc<DeskDb>,
    raw_query: Option<String>,
    data_dir: Option<PathBuf>,
) {
    let launch = match resolve_pty_launch_params(&db, raw_query.as_deref(), data_dir.as_ref()).await
    {
        Ok(params) => params,
        Err(msg) => {
            send_pty_error(ws, &msg).await;
            return;
        }
    };

    let ready = resolve_pty_ready_payload(
        &db,
        raw_query.as_deref(),
        data_dir.as_ref(),
        launch.cols,
        launch.rows,
    )
    .await;
    let ready_env = extract_ready_env(&ready);
    if ws
        .send(Message::Text(ready.to_string().into()))
        .await
        .is_err()
    {
        return;
    }

    let (pty, pts) = match pty_process::open() {
        Ok(pair) => pair,
        Err(err) => {
            send_pty_error(ws, &format!("failed to open PTY: {err}")).await;
            return;
        }
    };
    if let Err(err) = pty.resize(pty_process::Size::new(launch.rows, launch.cols)) {
        send_pty_error(ws, &format!("failed to set initial PTY size: {err}")).await;
        return;
    }

    let (program, args) = resolve_shell_command(launch.command.as_deref());
    let mut cmd = pty_process::Command::new(&program);
    cmd = cmd
        .args(&args)
        .current_dir(&launch.cwd)
        .kill_on_drop(true)
        .env("TERM", "xterm-256color")
        .env("COLORTERM", "truecolor")
        .envs(ready_env);

    let mut child = match cmd.spawn(pts) {
        Ok(child) => child,
        Err(err) => {
            send_pty_error(ws, &format!("failed to spawn PTY process: {err}")).await;
            return;
        }
    };

    let pid = child.id().unwrap_or(0);
    let pty_id = format!("pty-{}", uuid::Uuid::new_v4());
    let opened = control_frame_text(&json!({
        "type": "opened",
        "ptyId": pty_id,
        "pid": pid,
        "attached": false,
    }));
    if ws.send(Message::Text(opened.into())).await.is_err() {
        drop(pty);
        terminate_and_reap_child(&mut child).await;
        return;
    }

    let (mut pty_read, mut pty_write) = pty.into_split();
    let mut read_buf = [0u8; PTY_READ_BUF_BYTES];
    let mut utf8_tail = Vec::new();
    let mut pty_eof = false;
    let mut exit_status: Option<ExitStatus> = None;
    let mut ws_closed = false;

    loop {
        tokio::select! {
            read_res = pty_read.read(&mut read_buf), if !pty_eof => {
                match read_res {
                    Ok(0) => {
                        pty_eof = true;
                    }
                    Ok(n) => {
                        let text = decode_utf8_streaming(&mut utf8_tail, &read_buf[..n]);
                        if !text.is_empty() && ws.send(Message::Text(text.into())).await.is_err() {
                            ws_closed = true;
                            break;
                        }
                    }
                    Err(err) if is_pty_eof_error(&err) => {
                        pty_eof = true;
                    }
                    Err(_) => {
                        pty_eof = true;
                    }
                }
            }
            wait_res = child.wait() => {
                exit_status = wait_res.ok();
                break;
            }
            incoming = ws.next() => {
                match incoming {
                    Some(Ok(Message::Text(txt))) => {
                        match parse_ws_text_command(txt.as_str()) {
                            IncomingWsAction::Input(bytes) => {
                                if pty_write.write_all(&bytes).await.is_err() {
                                    break;
                                }
                                let _ = pty_write.flush().await;
                            }
                            IncomingWsAction::Resize { cols, rows } => {
                                let _ = pty_write.resize(pty_process::Size::new(rows, cols));
                            }
                            IncomingWsAction::Kill => {
                                let _ = child.start_kill();
                            }
                            IncomingWsAction::Ignore => {}
                        }
                    }
                    Some(Ok(Message::Binary(bytes))) => {
                        if pty_write.write_all(&bytes).await.is_err() {
                            break;
                        }
                        let _ = pty_write.flush().await;
                    }
                    Some(Ok(Message::Ping(data))) => {
                        if ws.send(Message::Pong(data)).await.is_err() {
                            ws_closed = true;
                            break;
                        }
                    }
                    Some(Ok(Message::Close(_))) | None | Some(Err(_)) => {
                        ws_closed = true;
                        break;
                    }
                    _ => {}
                }
            }
        }
    }

    if ws_closed {
        drop(pty_read);
        drop(pty_write);
        terminate_and_reap_child(&mut child).await;
        return;
    }

    if exit_status.is_none() {
        exit_status = wait_child_exit_status(&mut child).await;
    }

    let drain_ok = if !pty_eof {
        drain_post_exit_pty_output(ws, &mut pty_read, &mut utf8_tail).await
    } else {
        let tail = flush_utf8_tail(&mut utf8_tail);
        tail.is_empty() || ws.send(Message::Text(tail.into())).await.is_ok()
    };

    drop(pty_read);
    drop(pty_write);

    if drain_ok {
        let exit_code = exit_status.and_then(|s| s.code());
        let exited = control_frame_text(&json!({
            "type": "exited",
            "ptyId": pty_id,
            "exitCode": exit_code,
        }));
        let _ = ws.send(Message::Text(exited.into())).await;
        let _ = ws.close(None).await;
    }
}

#[cfg(not(unix))]
pub(super) async fn run_pty_ws(
    ws: &mut WebSocketStream<TokioIo<Upgraded>>,
    _db: Arc<DeskDb>,
    _raw_query: Option<String>,
    _data_dir: Option<PathBuf>,
) {
    send_pty_error(ws, "PTY sessions are only supported on Unix hosts").await;
}
