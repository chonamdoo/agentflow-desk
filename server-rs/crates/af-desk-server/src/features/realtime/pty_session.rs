use std::path::PathBuf;
use std::sync::Arc;

use af_desk_db::DeskDb;
use futures_util::SinkExt;
use hyper::upgrade::Upgraded;
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::Message;

use crate::event_hub::Batch4State;

const PTY_CONTROL_PREFIX: char = '\u{0000}';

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

#[cfg(unix)]
mod unix_pty {
    use std::collections::{BTreeMap, VecDeque};
    use std::path::{Path, PathBuf};
    use std::process::ExitStatus;
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    use af_desk_db::DeskDb;
    use futures_util::{SinkExt, StreamExt};
    use hyper::upgrade::Upgraded;
    use hyper_util::rt::TokioIo;
    use serde_json::{Value, json};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::sync::{Notify, mpsc, oneshot};
    use tokio_tungstenite::WebSocketStream;
    use tokio_tungstenite::tungstenite::Message;

    use crate::config::TOKEN_ENV_VAR;
    use crate::event_hub::Batch4State;
    use crate::providers::drivers::reap_child_process_group;
    use crate::pty_registry::{
        AttachOutcome, AttachedClient, CLIENT_EVENT_QUEUE_CAP, MAX_SCROLLBACK_BYTES,
        ManagedPtyEntry, PtyOutboundEvent, PtySessionCommand, PtySessionRegistry,
        PtySessionSharedState, ScrollbackBuffer, collect_pty_targets, signal_targets,
        terminate_pty_tree_async, terminate_pty_tree_blocking,
    };
    use crate::publish_credential::{
        CODEDEN_GIT_CREDENTIAL_FILE_ENV, PUBLISH_GIT_PASSWORD_ENV, PUBLISH_GIT_USERNAME_ENV,
        is_stripped_publish_credential_env_key, resolve_publish_credential_file_path,
    };
    use crate::routes_batch1::{parse_query_map, run_db};
    use crate::vault::{AFDESK_VAULT_KEY_ENV, scrub_vault_env_map};

    use super::super::ws_hub::resolve_pty_ready_payload;
    use super::{control_frame_text, send_pty_error};

    const DEFAULT_COLS: u16 = 80;
    const DEFAULT_ROWS: u16 = 24;
    const MAX_COLS: u16 = 1000;
    const MAX_ROWS: u16 = 500;
    const PTY_READ_BUF_BYTES: usize = 4096;
    const MAX_PENDING_WRITE_BYTES: usize = 1_000_000;
    const SESSION_CMD_QUEUE_CAP: usize = 256;
    const CLIENT_DELIVERY_TIMEOUT: Duration = Duration::from_millis(500);
    const POST_EXIT_DRAIN_WINDOW: Duration = Duration::from_millis(150);
    const CHILD_EXIT_WAIT_TIMEOUT: Duration = Duration::from_secs(5);

    enum PtyConnectMode {
        Attach {
            pty_id: String,
            cols: Option<u16>,
            rows: Option<u16>,
        },
        Create(PtyLaunchParams),
    }

    struct PtyLaunchParams {
        cols: u16,
        rows: u16,
        cwd: PathBuf,
        command: Option<String>,
        session_id: Option<String>,
    }

    #[derive(Debug, PartialEq, Eq)]
    enum IncomingWsAction {
        Input(Vec<u8>),
        Resize { cols: u16, rows: u16 },
        Kill,
        Ignore,
    }

    struct WsAttachGuard {
        registry: Arc<PtySessionRegistry>,
        pty_id: String,
        client_id: u64,
        armed: bool,
    }

    impl WsAttachGuard {
        fn new(registry: Arc<PtySessionRegistry>, pty_id: String, client_id: u64) -> Self {
            Self {
                registry,
                pty_id,
                client_id,
                armed: true,
            }
        }

        fn disarm(&mut self) {
            self.armed = false;
        }
    }

    impl Drop for WsAttachGuard {
        fn drop(&mut self) {
            if self.armed {
                self.registry.detach(&self.pty_id, self.client_id);
            }
        }
    }

    struct PtySessionGuard {
        pid: u32,
        tty: Option<String>,
        armed: bool,
    }

    impl PtySessionGuard {
        fn new(pid: u32, tty: Option<String>) -> Self {
            Self {
                pid,
                tty,
                armed: pid > 1,
            }
        }

        fn disarm(&mut self) {
            self.armed = false;
        }
    }

    impl Drop for PtySessionGuard {
        fn drop(&mut self) {
            if !self.armed {
                return;
            }
            let pid = self.pid;
            let tty = self.tty.take();
            terminate_pty_tree_blocking(pid, tty.as_deref());
        }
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

    fn parse_optional_dimension(
        raw: Option<&String>,
        max: u16,
        name: &str,
    ) -> Result<Option<u16>, String> {
        let Some(val) = raw.map(|s| s.trim()).filter(|s| !s.is_empty()) else {
            return Ok(None);
        };
        let parsed = val
            .parse::<u16>()
            .map_err(|_| format!("{name} must be an integer in 1..={max}"))?;
        if !(1..=max).contains(&parsed) {
            return Err(format!("{name} must be in 1..={max}, got {parsed}"));
        }
        Ok(Some(parsed))
    }

    async fn resolve_pty_connect_mode(
        db: &Arc<DeskDb>,
        raw_query: Option<&str>,
        data_dir: Option<&PathBuf>,
    ) -> Result<PtyConnectMode, String> {
        let q = parse_query_map(raw_query);
        if let Some(pty_id) = q.get("ptyId").map(|s| s.trim()).filter(|s| !s.is_empty()) {
            if pty_id.contains('\0') {
                return Err("ptyId must not contain NUL bytes".to_string());
            }
            let cols = parse_optional_dimension(q.get("cols"), MAX_COLS, "cols")?;
            let rows = parse_optional_dimension(q.get("rows"), MAX_ROWS, "rows")?;
            return Ok(PtyConnectMode::Attach {
                pty_id: pty_id.to_string(),
                cols,
                rows,
            });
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

        let session_id = q
            .get("sessionId")
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());

        if let Some(sid) = session_id.clone() {
            match run_db(db, move |d| d.ensure_session_worktree_available(&sid)).await {
                Ok(()) | Err(af_desk_db::DbError::NotFound { .. }) => {}
                Err(err) => return Err(err.to_string()),
            }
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
            if let Some(sid) = session_id.clone()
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

        Ok(PtyConnectMode::Create(PtyLaunchParams {
            cols,
            rows,
            cwd,
            command,
            session_id,
        }))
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

    fn scrub_pty_env_map(env: &mut BTreeMap<String, String>, isolation_active: bool) {
        scrub_vault_env_map(env);
        env.remove(TOKEN_ENV_VAR);
        env.retain(|k, _| !is_stripped_publish_credential_env_key(k, isolation_active));
    }

    fn apply_pty_command_env_scrubbing(
        cmd: pty_process::Command,
        ready_env: &mut BTreeMap<String, String>,
    ) -> pty_process::Command {
        let isolation_active = resolve_publish_credential_file_path(None, None).is_some();
        scrub_pty_env_map(ready_env, isolation_active);
        let mut cmd = cmd
            .env_remove(TOKEN_ENV_VAR)
            .env_remove(AFDESK_VAULT_KEY_ENV)
            .env_remove(CODEDEN_GIT_CREDENTIAL_FILE_ENV)
            .env_remove(PUBLISH_GIT_USERNAME_ENV)
            .env_remove(PUBLISH_GIT_PASSWORD_ENV);
        if isolation_active {
            cmd = cmd.env_remove("GH_TOKEN");
        }
        cmd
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
                    Some(data) if !data.is_empty() => {
                        IncomingWsAction::Input(data.as_bytes().to_vec())
                    }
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

    fn is_pty_eof_error(err: &std::io::Error) -> bool {
        err.raw_os_error() == Some(libc::EIO)
    }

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

    fn query_pty_tty(pid: u32) -> Option<String> {
        let out = std::process::Command::new("ps")
            .args(["-p", &pid.to_string(), "-o", "tty="])
            .env("LC_ALL", "C")
            .output()
            .ok()?;
        if !out.status.success() {
            return None;
        }
        let tty = String::from_utf8_lossy(&out.stdout).trim().to_string();
        if tty.is_empty()
            || tty == "??"
            || tty == "-"
            || !tty
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'/' | b'-' | b'_'))
        {
            return None;
        }
        Some(tty)
    }

    async fn reap_pty_and_descendants(
        child: &mut tokio::process::Child,
        root_pid: u32,
        tty: Option<&str>,
        seed_pids: &[u32],
        seed_pgids: &[u32],
    ) -> Option<ExitStatus> {
        let mut exit_status = match child.try_wait() {
            Ok(Some(status)) => Some(status),
            _ => None,
        };
        terminate_pty_tree_async(root_pid, tty, seed_pids, seed_pgids).await;
        reap_child_process_group(Some(root_pid), Duration::from_millis(50)).await;
        if exit_status.is_none() {
            let _ = child.kill().await;
            exit_status = match tokio::time::timeout(CHILD_EXIT_WAIT_TIMEOUT, child.wait()).await {
                Ok(Ok(status)) => Some(status),
                _ => None,
            };
        }
        exit_status
    }

    async fn reap_while_discarding_output(
        reap: impl Future<Output = Option<ExitStatus>>,
        pty_read: &mut pty_process::OwnedReadPty,
        mut pty_eof: bool,
    ) -> Option<ExitStatus> {
        let mut buf = [0u8; PTY_READ_BUF_BYTES];
        tokio::pin!(reap);
        loop {
            tokio::select! {
                status = &mut reap => return status,
                read_res = pty_read.read(&mut buf), if !pty_eof => {
                    pty_eof = !matches!(read_res, Ok(n) if n > 0);
                }
            }
        }
    }

    async fn deliver_output_to_client(state: &Arc<Mutex<PtySessionSharedState>>, text: String) {
        if text.is_empty() {
            return;
        }
        let target = {
            let Ok(mut st) = state.lock() else {
                return;
            };
            st.scrollback.push(&text);
            st.active_client.as_ref().map(|c| (c.id, c.tx.clone()))
        };
        if let Some((client_id, tx)) = target {
            let failed = match tx.try_send(PtyOutboundEvent::Output(text)) {
                Ok(()) => false,
                Err(mpsc::error::TrySendError::Full(ev)) => {
                    tokio::time::timeout(CLIENT_DELIVERY_TIMEOUT, tx.send(ev))
                        .await
                        .is_err_and(|_| true)
                }
                Err(mpsc::error::TrySendError::Closed(_)) => true,
            };
            if failed
                && let Ok(mut st) = state.lock()
                && st.active_client.as_ref().is_some_and(|c| c.id == client_id)
            {
                st.active_client = None;
                st.detached_at = Some(tokio::time::Instant::now());
            }
        }
    }

    async fn drain_post_exit_pty_output(
        state: &Arc<Mutex<PtySessionSharedState>>,
        pty_read: &mut pty_process::OwnedReadPty,
        utf8_tail: &mut Vec<u8>,
    ) {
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
                    deliver_output_to_client(state, text).await;
                }
                Ok(Err(err)) if is_pty_eof_error(&err) => break,
                Ok(Err(_)) | Err(_) => break,
            }
        }
        let tail = flush_utf8_tail(utf8_tail);
        deliver_output_to_client(state, tail).await;
    }

    struct ManagedPtyTaskArgs {
        pty_id: String,
        pid: u32,
        guard: PtySessionGuard,
        pty: pty_process::Pty,
        child: tokio::process::Child,
        cmd_rx: mpsc::Receiver<PtySessionCommand>,
        state: Arc<Mutex<PtySessionSharedState>>,
        detach_notify: Arc<Notify>,
        registry: Arc<PtySessionRegistry>,
    }

    async fn run_managed_pty_session(args: ManagedPtyTaskArgs) {
        let ManagedPtyTaskArgs {
            pty_id,
            pid,
            guard,
            pty,
            mut child,
            mut cmd_rx,
            state,
            detach_notify,
            registry,
        } = args;

        let (mut pty_read, mut pty_write) = pty.into_split();
        let mut guard = guard;
        let mut read_buf = [0u8; PTY_READ_BUF_BYTES];
        let mut pending_write: VecDeque<u8> = VecDeque::new();
        let mut pty_write_closed = false;
        let mut utf8_tail = Vec::new();
        let mut pty_eof = false;
        let mut exit_status: Option<ExitStatus> = None;
        let mut kill_reply: Option<oneshot::Sender<Option<i32>>> = None;
        let mut shutdown_reply: Option<oneshot::Sender<()>> = None;
        let mut idle_timed_out = false;

        loop {
            let write_len = pending_write.as_slices().0.len();
            let idle_deadline = state
                .lock()
                .ok()
                .and_then(|st| st.detached_at)
                .map(|ts| ts + registry.detached_idle_ttl);

            tokio::select! {
                read_res = pty_read.read(&mut read_buf), if !pty_eof => {
                    match read_res {
                        Ok(0) => {
                            pty_eof = true;
                        }
                        Ok(n) => {
                            let text = decode_utf8_streaming(&mut utf8_tail, &read_buf[..n]);
                            deliver_output_to_client(&state, text).await;
                        }
                        Err(err) if is_pty_eof_error(&err) => {
                            pty_eof = true;
                        }
                        Err(_) => {
                            pty_eof = true;
                        }
                    }
                }
                write_res = pty_write.write(pending_write.as_slices().0), if write_len > 0 && !pty_write_closed => {
                    match write_res {
                        Ok(0) | Err(_) => {
                            pty_write_closed = true;
                            pending_write.clear();
                        }
                        Ok(n) => {
                            pending_write.drain(..n);
                        }
                    }
                }
                wait_res = child.wait() => {
                    exit_status = wait_res.ok();
                    break;
                }
                cmd = cmd_rx.recv() => {
                    match cmd {
                        Some(PtySessionCommand::Input { bytes, client_id }) => {
                            if pending_write.len().saturating_add(bytes.len()) > MAX_PENDING_WRITE_BYTES {
                                let target = state.lock().ok().and_then(|st| {
                                    st.active_client
                                        .as_ref()
                                        .filter(|c| c.id == client_id)
                                        .map(|c| c.tx.clone())
                                });
                                if let Some(tx) = target {
                                    let _ = tx.try_send(PtyOutboundEvent::Error(
                                        "PTY input buffer limit exceeded".to_string(),
                                    ));
                                }
                            } else if !pty_write_closed {
                                pending_write.extend(bytes);
                            }
                        }
                        Some(PtySessionCommand::Resize { cols, rows }) => {
                            let _ = pty_write.resize(pty_process::Size::new(rows, cols));
                            if let Ok(mut st) = state.lock() {
                                st.cols = cols;
                                st.rows = rows;
                            }
                        }
                        Some(PtySessionCommand::Kill { reply }) => {
                            kill_reply = Some(reply);
                            break;
                        }
                        Some(PtySessionCommand::Shutdown { reply }) => {
                            shutdown_reply = Some(reply);
                            break;
                        }
                        None => {
                            idle_timed_out = true;
                            break;
                        }
                    }
                }
                _ = detach_notify.notified() => {}
                _ = async {
                    match idle_deadline {
                        Some(deadline) => tokio::time::sleep_until(deadline).await,
                        None => std::future::pending::<()>().await,
                    }
                }, if idle_deadline.is_some() => {
                    let expired = state.lock().ok().is_some_and(|st| {
                        st.active_client.is_none()
                            && st.detached_at.is_some_and(|ts| {
                                tokio::time::Instant::now().saturating_duration_since(ts)
                                    >= registry.detached_idle_ttl
                            })
                    });
                    if expired {
                        idle_timed_out = true;
                        break;
                    }
                }
            }
        }

        let tty_for_reap = guard
            .tty
            .clone()
            .or_else(|| if pid > 1 { query_pty_tty(pid) } else { None });
        let (pre_pids, pre_pgids) = if pid > 1 {
            collect_pty_targets(pid, tty_for_reap.as_deref())
        } else {
            (Vec::new(), Vec::new())
        };

        if kill_reply.is_some() || shutdown_reply.is_some() || idle_timed_out {
            if !pre_pids.is_empty() || !pre_pgids.is_empty() {
                signal_targets(&pre_pids, &pre_pgids, "TERM");
            }
            let reaped_status = reap_while_discarding_output(
                reap_pty_and_descendants(
                    &mut child,
                    pid,
                    tty_for_reap.as_deref(),
                    &pre_pids,
                    &pre_pgids,
                ),
                &mut pty_read,
                pty_eof,
            )
            .await;
            guard.disarm();
            let exit_code = exit_status.or(reaped_status).and_then(|s| s.code());
            if let Ok(mut st) = state.lock() {
                st.exited = true;
                st.exit_code = exit_code;
                st.exited_at = Some(tokio::time::Instant::now());
                st.active_client = None;
            }
            let _ = registry.remove_from_map(&pty_id);
            if let Some(reply) = kill_reply {
                let _ = reply.send(exit_code);
            }
            if let Some(reply) = shutdown_reply {
                let _ = reply.send(());
            }
            return;
        }

        if !pty_eof {
            drain_post_exit_pty_output(&state, &mut pty_read, &mut utf8_tail).await;
        } else {
            let tail = flush_utf8_tail(&mut utf8_tail);
            deliver_output_to_client(&state, tail).await;
        }

        if exit_status.is_none() {
            exit_status = reap_while_discarding_output(
                reap_pty_and_descendants(
                    &mut child,
                    pid,
                    tty_for_reap.as_deref(),
                    &pre_pids,
                    &pre_pgids,
                ),
                &mut pty_read,
                pty_eof,
            )
            .await;
        } else if !pre_pids.is_empty() || !pre_pgids.is_empty() {
            terminate_pty_tree_async(pid, tty_for_reap.as_deref(), &pre_pids, &pre_pgids).await;
        }
        guard.disarm();

        let exit_code = exit_status.and_then(|s| s.code());
        let attached_client = {
            let Ok(mut st) = state.lock() else {
                let _ = registry.remove_from_map(&pty_id);
                return;
            };
            st.exited = true;
            st.exit_code = exit_code;
            st.exited_at = Some(tokio::time::Instant::now());
            st.active_client.take()
        };

        if let Some(client) = attached_client {
            let _ = registry.remove_from_map(&pty_id);
            let _ = tokio::time::timeout(
                CLIENT_DELIVERY_TIMEOUT,
                client.tx.send(PtyOutboundEvent::Exited(exit_code)),
            )
            .await;
        }
    }

    async fn bridge_ws_to_pty(
        ws: &mut WebSocketStream<TokioIo<Upgraded>>,
        pty_id: &str,
        client_id: u64,
        mut client_rx: mpsc::Receiver<PtyOutboundEvent>,
        cmd_tx: mpsc::Sender<PtySessionCommand>,
        attach_guard: &mut WsAttachGuard,
    ) {
        loop {
            tokio::select! {
                ev = client_rx.recv() => {
                    match ev {
                        Some(PtyOutboundEvent::Output(text)) => {
                            if ws.send(Message::Text(text.into())).await.is_err() {
                                break;
                            }
                        }
                        Some(PtyOutboundEvent::Error(msg)) => {
                            send_pty_error(ws, &msg).await;
                            break;
                        }
                        Some(PtyOutboundEvent::Exited(exit_code)) => {
                            attach_guard.disarm();
                            let exited = control_frame_text(&json!({
                                "type": "exited",
                                "ptyId": pty_id,
                                "exitCode": exit_code,
                            }));
                            let _ = ws.send(Message::Text(exited.into())).await;
                            let _ = ws.close(None).await;
                            break;
                        }
                        Some(PtyOutboundEvent::Replaced) => {
                            attach_guard.disarm();
                            let _ = ws.close(None).await;
                            break;
                        }
                        None => {
                            let _ = ws.close(None).await;
                            break;
                        }
                    }
                }
                incoming = ws.next() => {
                    match incoming {
                        Some(Ok(Message::Text(txt))) => {
                            match parse_ws_text_command(txt.as_str()) {
                                IncomingWsAction::Input(bytes) => {
                                    if bytes.len() > MAX_PENDING_WRITE_BYTES {
                                        send_pty_error(ws, "PTY input buffer limit exceeded").await;
                                        break;
                                    }
                                    if cmd_tx
                                        .send(PtySessionCommand::Input { bytes, client_id })
                                        .await
                                        .is_err()
                                    {
                                        break;
                                    }
                                }
                                IncomingWsAction::Resize { cols, rows } => {
                                    let _ = cmd_tx
                                        .send(PtySessionCommand::Resize { cols, rows })
                                        .await;
                                }
                                IncomingWsAction::Kill => {
                                    attach_guard.disarm();
                                    let (reply_tx, reply_rx) = oneshot::channel();
                                    let exit_code = if cmd_tx
                                        .send(PtySessionCommand::Kill { reply: reply_tx })
                                        .await
                                        .is_ok()
                                    {
                                        reply_rx.await.ok().flatten()
                                    } else {
                                        None
                                    };
                                    let exited = control_frame_text(&json!({
                                        "type": "exited",
                                        "ptyId": pty_id,
                                        "exitCode": exit_code,
                                    }));
                                    let _ = ws.send(Message::Text(exited.into())).await;
                                    let _ = ws.close(None).await;
                                    break;
                                }
                                IncomingWsAction::Ignore => {}
                            }
                        }
                        Some(Ok(Message::Binary(bytes))) => {
                            if bytes.len() > MAX_PENDING_WRITE_BYTES {
                                send_pty_error(ws, "PTY input buffer limit exceeded").await;
                                break;
                            }
                            if cmd_tx
                                .send(PtySessionCommand::Input {
                                    bytes: bytes.to_vec(),
                                    client_id,
                                })
                                .await
                                .is_err()
                            {
                                break;
                            }
                        }
                        Some(Ok(Message::Ping(data))) => {
                            if ws.send(Message::Pong(data)).await.is_err() {
                                break;
                            }
                        }
                        Some(Ok(Message::Close(_))) | None | Some(Err(_)) => {
                            break;
                        }
                        _ => {}
                    }
                }
            }
        }
    }

    pub(in super::super) async fn run_pty_ws(
        ws: &mut WebSocketStream<TokioIo<Upgraded>>,
        db: Arc<DeskDb>,
        realtime: Arc<Batch4State>,
        raw_query: Option<String>,
        data_dir: Option<PathBuf>,
    ) {
        let mode =
            match resolve_pty_connect_mode(&db, raw_query.as_deref(), data_dir.as_ref()).await {
                Ok(mode) => mode,
                Err(msg) => {
                    send_pty_error(ws, &msg).await;
                    return;
                }
            };

        match mode {
            PtyConnectMode::Attach { pty_id, cols, rows } => {
                match realtime.pty_sessions.attach(&pty_id, cols, rows) {
                    AttachOutcome::NotFound => {
                        send_pty_error(ws, &format!("PTY session '{pty_id}' not found")).await;
                    }
                    AttachOutcome::AlreadyExited {
                        pid,
                        cols,
                        rows,
                        scrollback,
                        exit_code,
                    } => {
                        let ready = resolve_pty_ready_payload(
                            &db,
                            raw_query.as_deref(),
                            data_dir.as_ref(),
                            cols,
                            rows,
                        )
                        .await;
                        if ws
                            .send(Message::Text(ready.to_string().into()))
                            .await
                            .is_err()
                        {
                            return;
                        }
                        let opened = control_frame_text(&json!({
                            "type": "opened",
                            "ptyId": pty_id,
                            "pid": pid,
                            "attached": true,
                        }));
                        if ws.send(Message::Text(opened.into())).await.is_err() {
                            return;
                        }
                        if !scrollback.is_empty()
                            && ws.send(Message::Text(scrollback.into())).await.is_err()
                        {
                            return;
                        }
                        let exited = control_frame_text(&json!({
                            "type": "exited",
                            "ptyId": pty_id,
                            "exitCode": exit_code,
                        }));
                        let _ = ws.send(Message::Text(exited.into())).await;
                        let _ = ws.close(None).await;
                    }
                    AttachOutcome::Live {
                        pid,
                        cols,
                        rows,
                        scrollback,
                        client_id,
                        client_rx,
                        cmd_tx,
                    } => {
                        let mut attach_guard = WsAttachGuard::new(
                            Arc::clone(&realtime.pty_sessions),
                            pty_id.clone(),
                            client_id,
                        );
                        let ready = resolve_pty_ready_payload(
                            &db,
                            raw_query.as_deref(),
                            data_dir.as_ref(),
                            cols,
                            rows,
                        )
                        .await;
                        if ws
                            .send(Message::Text(ready.to_string().into()))
                            .await
                            .is_err()
                        {
                            return;
                        }
                        let opened = control_frame_text(&json!({
                            "type": "opened",
                            "ptyId": pty_id,
                            "pid": pid,
                            "attached": true,
                        }));
                        if ws.send(Message::Text(opened.into())).await.is_err() {
                            return;
                        }
                        if !scrollback.is_empty()
                            && ws.send(Message::Text(scrollback.into())).await.is_err()
                        {
                            return;
                        }
                        bridge_ws_to_pty(
                            ws,
                            &pty_id,
                            client_id,
                            client_rx,
                            cmd_tx,
                            &mut attach_guard,
                        )
                        .await;
                    }
                }
            }
            PtyConnectMode::Create(launch) => {
                let pending_launch = match realtime
                    .pty_sessions
                    .begin_launch(launch.session_id.clone(), &launch.cwd)
                {
                    Ok(pending) => pending,
                    Err(msg) => {
                        send_pty_error(ws, &msg).await;
                        return;
                    }
                };
                if let Some(sid) = launch.session_id.clone() {
                    match run_db(&db, move |d| d.ensure_session_worktree_available(&sid)).await {
                        Ok(()) | Err(af_desk_db::DbError::NotFound { .. }) => {}
                        Err(err) => {
                            send_pty_error(ws, &err.to_string()).await;
                            return;
                        }
                    }
                }

                let ready = resolve_pty_ready_payload(
                    &db,
                    raw_query.as_deref(),
                    data_dir.as_ref(),
                    launch.cols,
                    launch.rows,
                )
                .await;
                let mut ready_env = extract_ready_env(&ready);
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
                let cmd = pty_process::Command::new(&program)
                    .args(&args)
                    .current_dir(pending_launch.cwd())
                    .kill_on_drop(true);
                let cmd = apply_pty_command_env_scrubbing(cmd, &mut ready_env)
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
                let pty_tty = if pid > 1 { query_pty_tty(pid) } else { None };
                let mut pre_guard = PtySessionGuard::new(pid, pty_tty.clone());

                let pty_id = format!("pty-{}", uuid::Uuid::new_v4());
                let client_id = realtime.pty_sessions.alloc_client_id();
                let (client_tx, client_rx) = mpsc::channel(CLIENT_EVENT_QUEUE_CAP);
                let (cmd_tx, cmd_rx) = mpsc::channel(SESSION_CMD_QUEUE_CAP);
                let state = Arc::new(Mutex::new(PtySessionSharedState {
                    scrollback: ScrollbackBuffer::new(MAX_SCROLLBACK_BYTES),
                    cols: launch.cols,
                    rows: launch.rows,
                    active_client: Some(AttachedClient {
                        id: client_id,
                        tx: client_tx,
                    }),
                    detached_at: None,
                    exited: false,
                    exit_code: None,
                    exited_at: None,
                }));
                let detach_notify = Arc::new(Notify::new());

                let opened = control_frame_text(&json!({
                    "type": "opened",
                    "ptyId": pty_id,
                    "pid": pid,
                    "attached": false,
                }));
                if ws.send(Message::Text(opened.into())).await.is_err() {
                    let tty_now =
                        pty_tty.or_else(|| if pid > 1 { query_pty_tty(pid) } else { None });
                    let (seed_pids, seed_pgids) = if pid > 1 {
                        collect_pty_targets(pid, tty_now.as_deref())
                    } else {
                        (Vec::new(), Vec::new())
                    };
                    let _ = reap_pty_and_descendants(
                        &mut child,
                        pid,
                        tty_now.as_deref(),
                        &seed_pids,
                        &seed_pgids,
                    )
                    .await;
                    pre_guard.disarm();
                    return;
                }

                let task_args = ManagedPtyTaskArgs {
                    pty_id: pty_id.clone(),
                    pid,
                    guard: pre_guard,
                    pty,
                    child,
                    cmd_rx,
                    state: Arc::clone(&state),
                    detach_notify: Arc::clone(&detach_notify),
                    registry: Arc::clone(&realtime.pty_sessions),
                };
                let task = tokio::spawn(run_managed_pty_session(task_args));
                let entry = ManagedPtyEntry {
                    pid,
                    session_id: launch.session_id,
                    cmd_tx: cmd_tx.clone(),
                    state,
                    detach_notify,
                    task,
                };
                if let Err(rejected) = pending_launch.register(pty_id.clone(), entry) {
                    PtySessionRegistry::terminate_entries(vec![rejected]).await;
                    send_pty_error(ws, "PTY session registry unavailable").await;
                    return;
                }

                let mut attach_guard = WsAttachGuard::new(
                    Arc::clone(&realtime.pty_sessions),
                    pty_id.clone(),
                    client_id,
                );
                bridge_ws_to_pty(ws, &pty_id, client_id, client_rx, cmd_tx, &mut attach_guard)
                    .await;
            }
        }
    }

    #[cfg(test)]
    mod tests {
        use std::collections::BTreeMap;
        use std::sync::{Arc, Mutex};
        use std::time::Duration;

        use tokio::sync::{Notify, mpsc};

        use crate::config::TOKEN_ENV_VAR;
        use crate::pty_registry::is_pid_running;
        use crate::publish_credential::{
            CODEDEN_GIT_CREDENTIAL_FILE_ENV, PUBLISH_GIT_PASSWORD_ENV, PUBLISH_GIT_USERNAME_ENV,
        };
        use crate::vault::AFDESK_VAULT_KEY_ENV;

        use super::{
            AttachOutcome, IncomingWsAction, ManagedPtyEntry, ManagedPtyTaskArgs,
            PtySessionCommand, PtySessionGuard, PtySessionRegistry, PtySessionSharedState,
            ScrollbackBuffer, decode_utf8_streaming, flush_utf8_tail, parse_ws_text_command,
            query_pty_tty, run_managed_pty_session, scrub_pty_env_map,
        };

        #[test]
        fn decode_utf8_streaming_handles_split_multibyte_invalid_bytes_and_nul_sanitization() {
            let mut pending = Vec::new();
            let hangul = "안녕 한글\n".as_bytes();
            let mut decoded = String::new();
            for byte in hangul {
                decoded.push_str(&decode_utf8_streaming(
                    &mut pending,
                    std::slice::from_ref(byte),
                ));
            }
            assert!(pending.is_empty());
            assert_eq!(decoded, "안녕 한글\n");

            let spoofed = b"\x00{\"type\":\"exited\",\"ptyId\":\"x\"}\xED\x95";
            let part1 = decode_utf8_streaming(&mut pending, spoofed);
            assert_eq!(part1, "{\"type\":\"exited\",\"ptyId\":\"x\"}");
            assert!(!part1.contains('\0'));
            assert_eq!(pending, vec![0xED, 0x95]);

            let part2 = decode_utf8_streaming(&mut pending, &[0x9C, b'!']);
            assert_eq!(part2, "한!");
            assert!(pending.is_empty());

            let partial_eof = decode_utf8_streaming(&mut pending, &[0xF0, 0x9F]);
            assert_eq!(partial_eof, "");
            let flushed = flush_utf8_tail(&mut pending);
            assert_eq!(flushed, "\u{FFFD}");
            assert!(pending.is_empty());
        }

        #[test]
        fn parse_ws_text_command_validates_control_and_input_variants() {
            assert_eq!(
                parse_ws_text_command(r#"{"type":"input","data":"echo hi\n"}"#),
                IncomingWsAction::Input(b"echo hi\n".to_vec())
            );
            assert_eq!(
                parse_ws_text_command(r#"{"type":"input","data":""}"#),
                IncomingWsAction::Ignore
            );
            assert_eq!(
                parse_ws_text_command(r#"{"type":"resize","cols":120,"rows":40}"#),
                IncomingWsAction::Resize {
                    cols: 120,
                    rows: 40
                }
            );
            assert_eq!(
                parse_ws_text_command(r#"{"type":"resize","cols":0,"rows":40}"#),
                IncomingWsAction::Ignore
            );
            assert_eq!(
                parse_ws_text_command(r#"{"type":"resize","cols":120,"rows":501}"#),
                IncomingWsAction::Ignore
            );
            assert_eq!(
                parse_ws_text_command(r#"{"type":"kill"}"#),
                IncomingWsAction::Kill
            );
            assert_eq!(
                parse_ws_text_command(r#"{"unknown":true}"#),
                IncomingWsAction::Ignore
            );
            assert_eq!(
                parse_ws_text_command("42"),
                IncomingWsAction::Input(b"42".to_vec())
            );
            assert_eq!(
                parse_ws_text_command("raw line\n"),
                IncomingWsAction::Input(b"raw line\n".to_vec())
            );
            assert_eq!(parse_ws_text_command(""), IncomingWsAction::Ignore);
        }

        #[test]
        fn scrollback_buffer_enforces_byte_cap_on_utf8_boundaries() {
            let mut buf = ScrollbackBuffer::new(10);
            buf.push("abcd");
            buf.push("efgh");
            assert_eq!(buf.snapshot(), "abcdefgh");
            buf.push("12345");
            assert_eq!(buf.snapshot(), "defgh12345");
            assert!(buf.snapshot().len() <= 10);

            let mut utf8_buf = ScrollbackBuffer::new(7);
            utf8_buf.push("가나다라마");
            let snap = utf8_buf.snapshot();
            assert!(snap.len() <= 7);
            assert_eq!(snap, "라마");
        }

        #[test]
        fn scrub_pty_env_map_removes_vault_token_and_publish_secrets() {
            let mut env = BTreeMap::from([
                (
                    AFDESK_VAULT_KEY_ENV.to_string(),
                    "secret-vault-key".to_string(),
                ),
                (TOKEN_ENV_VAR.to_string(), "secret-token".to_string()),
                (
                    CODEDEN_GIT_CREDENTIAL_FILE_ENV.to_string(),
                    "/tmp/cred".to_string(),
                ),
                (
                    PUBLISH_GIT_USERNAME_ENV.to_string(),
                    "x-access-token".to_string(),
                ),
                (
                    PUBLISH_GIT_PASSWORD_ENV.to_string(),
                    "ghp_secret".to_string(),
                ),
                ("GH_TOKEN".to_string(), "gho_secret".to_string()),
                ("AGY_HOME".to_string(), "/tmp/agy".to_string()),
            ]);

            scrub_pty_env_map(&mut env, true);
            assert!(!env.contains_key(AFDESK_VAULT_KEY_ENV));
            assert!(!env.contains_key(TOKEN_ENV_VAR));
            assert!(!env.contains_key(CODEDEN_GIT_CREDENTIAL_FILE_ENV));
            assert!(!env.contains_key(PUBLISH_GIT_USERNAME_ENV));
            assert!(!env.contains_key(PUBLISH_GIT_PASSWORD_ENV));
            assert!(!env.contains_key("GH_TOKEN"));
            assert_eq!(env.get("AGY_HOME").map(String::as_str), Some("/tmp/agy"));
        }

        #[tokio::test]
        async fn cancelling_an_unpolled_pty_task_reaps_only_its_terminal_before_return() {
            let registry = Arc::new(PtySessionRegistry::default());
            let (other_pty, other_pts) = pty_process::open().expect("other pty");
            let mut other = pty_process::Command::new("/bin/sleep")
                .arg("30")
                .kill_on_drop(true)
                .spawn(other_pts)
                .expect("other child");
            let other_pid = other.id().expect("other pid");
            let (mut pty, pts) = pty_process::open().expect("target pty");
            let child = pty_process::Command::new("/bin/sh")
                .args(["-c", "sleep 30 & echo $!; wait"])
                .kill_on_drop(true)
                .spawn(pts)
                .expect("target child");
            let pid = child.id().expect("target pid");
            let mut descendant = String::new();
            tokio::time::timeout(
                Duration::from_secs(5),
                tokio::io::AsyncBufReadExt::read_line(
                    &mut tokio::io::BufReader::new(&mut pty),
                    &mut descendant,
                ),
            )
            .await
            .expect("descendant startup")
            .expect("descendant pid line");
            let descendant: u32 = descendant.trim().parse().expect("descendant pid");
            assert!(is_pid_running(descendant));
            let (cmd_tx, cmd_rx) = mpsc::channel(1);
            assert!(
                cmd_tx
                    .try_send(PtySessionCommand::Resize { cols: 80, rows: 24 })
                    .is_ok()
            );
            let state = Arc::new(Mutex::new(PtySessionSharedState {
                scrollback: ScrollbackBuffer::new(1024),
                cols: 80,
                rows: 24,
                active_client: None,
                detached_at: None,
                exited: false,
                exit_code: None,
                exited_at: None,
            }));
            let detach_notify = Arc::new(Notify::new());
            let args = ManagedPtyTaskArgs {
                pty_id: "unpolled".to_owned(),
                pid,
                guard: PtySessionGuard::new(pid, query_pty_tty(pid)),
                pty,
                child,
                cmd_rx,
                state: Arc::clone(&state),
                detach_notify: Arc::clone(&detach_notify),
                registry,
            };
            let task = tokio::spawn(run_managed_pty_session(args));
            PtySessionRegistry::terminate_entries(vec![ManagedPtyEntry {
                pid,
                session_id: None,
                cmd_tx,
                state,
                detach_notify,
                task,
            }])
            .await;
            assert!(!is_pid_running(pid));
            assert!(!is_pid_running(descendant));
            assert!(is_pid_running(other_pid));
            other.kill().await.expect("reap other child");
            drop(other_pty);
        }

        #[tokio::test]
        async fn detached_pty_is_reaped_after_idle_timeout_and_on_session_kill() {
            let registry = Arc::new(PtySessionRegistry::with_ttls(
                Duration::from_millis(120),
                Duration::from_secs(5),
            ));

            let (pty, pts) = pty_process::open().expect("open pty");
            let child = pty_process::Command::new("/bin/sh")
                .args(["-c", "trap '' HUP TERM; exec yes"])
                .kill_on_drop(true)
                .spawn(pts)
                .expect("spawn pty");
            let pid = child.id().expect("pid");
            let tty = query_pty_tty(pid);
            let (cmd_tx, cmd_rx) = mpsc::channel(16);
            let state = Arc::new(Mutex::new(PtySessionSharedState {
                scrollback: ScrollbackBuffer::new(1024),
                cols: 80,
                rows: 24,
                active_client: None,
                detached_at: Some(tokio::time::Instant::now()),
                exited: false,
                exit_code: None,
                exited_at: None,
            }));
            let detach_notify = Arc::new(Notify::new());
            let task = tokio::spawn(run_managed_pty_session(ManagedPtyTaskArgs {
                pty_id: "pty-idle-test".to_string(),
                pid,
                guard: PtySessionGuard::new(pid, tty),
                pty,
                child,
                cmd_rx,
                state: Arc::clone(&state),
                detach_notify: Arc::clone(&detach_notify),
                registry: Arc::clone(&registry),
            }));
            registry
                .insert_entry(
                    "pty-idle-test".to_string(),
                    ManagedPtyEntry {
                        pid,
                        session_id: Some("sess-1".to_string()),
                        cmd_tx,
                        state,
                        detach_notify,
                        task,
                    },
                )
                .ok()
                .expect("insert idle entry");

            let deadline = tokio::time::Instant::now() + Duration::from_secs(3);
            while is_pid_running(pid) && tokio::time::Instant::now() < deadline {
                tokio::time::sleep(Duration::from_millis(25)).await;
            }
            assert!(!is_pid_running(pid));
            assert!(matches!(
                registry.attach("pty-idle-test", None, None),
                AttachOutcome::NotFound
            ));

            let (pty2, pts2) = pty_process::open().expect("open pty 2");
            let child2 = pty_process::Command::new("/bin/sh")
                .args(["-c", "sleep 30"])
                .kill_on_drop(true)
                .spawn(pts2)
                .expect("spawn pty 2");
            let pid2 = child2.id().expect("pid 2");
            let tty2 = query_pty_tty(pid2);
            let (cmd_tx2, cmd_rx2) = mpsc::channel(16);
            let state2 = Arc::new(Mutex::new(PtySessionSharedState {
                scrollback: ScrollbackBuffer::new(1024),
                cols: 80,
                rows: 24,
                active_client: None,
                detached_at: None,
                exited: false,
                exit_code: None,
                exited_at: None,
            }));
            let detach_notify2 = Arc::new(Notify::new());
            let task2 = tokio::spawn(run_managed_pty_session(ManagedPtyTaskArgs {
                pty_id: "pty-sess-kill".to_string(),
                pid: pid2,
                guard: PtySessionGuard::new(pid2, tty2),
                pty: pty2,
                child: child2,
                cmd_rx: cmd_rx2,
                state: Arc::clone(&state2),
                detach_notify: Arc::clone(&detach_notify2),
                registry: Arc::clone(&registry),
            }));
            registry
                .insert_entry(
                    "pty-sess-kill".to_string(),
                    ManagedPtyEntry {
                        pid: pid2,
                        session_id: Some("sess-kill-target".to_string()),
                        cmd_tx: cmd_tx2,
                        state: state2,
                        detach_notify: detach_notify2,
                        task: task2,
                    },
                )
                .ok()
                .expect("insert session entry");

            assert!(is_pid_running(pid2));
            registry.kill_for_session("sess-kill-target").await;
            let deadline2 = tokio::time::Instant::now() + Duration::from_secs(3);
            while is_pid_running(pid2) && tokio::time::Instant::now() < deadline2 {
                tokio::time::sleep(Duration::from_millis(25)).await;
            }
            assert!(!is_pid_running(pid2));
            assert!(matches!(
                registry.attach("pty-sess-kill", None, None),
                AttachOutcome::NotFound
            ));
        }

        #[tokio::test]
        async fn pty_session_id_only_is_refused_while_worktree_is_retiring() {
            use af_desk_db::DeskDb;
            use serde_json::json;

            use super::{PtyConnectMode, resolve_pty_connect_mode};

            let root = std::env::temp_dir().join(format!("af-pty-retire-{}", uuid::Uuid::new_v4()));
            let repo = root.join("repo");
            let worktree = root.join("wt");
            let moved = root.join("moved");
            std::fs::create_dir_all(&repo).expect("repo");
            let run_git = |args: &[&str]| {
                let out = crate::git_env::git_std_command()
                    .arg("-C")
                    .arg(&repo)
                    .args([
                        "-c",
                        "commit.gpgsign=false",
                        "-c",
                        "core.hooksPath=/dev/null",
                    ])
                    .args(args)
                    .env("GIT_AUTHOR_NAME", "Test")
                    .env("GIT_AUTHOR_EMAIL", "test@example.com")
                    .env("GIT_COMMITTER_NAME", "Test")
                    .env("GIT_COMMITTER_EMAIL", "test@example.com")
                    .output()
                    .expect("git");
                assert!(out.status.success(), "git {args:?}: {out:?}");
            };
            run_git(&["init"]);
            std::fs::write(repo.join("README.md"), "hi\n").expect("readme");
            run_git(&["add", "."]);
            run_git(&["commit", "-m", "init"]);
            run_git(&[
                "worktree",
                "add",
                "--detach",
                worktree.to_str().expect("wt utf8"),
                "HEAD",
            ]);
            let migrations = af_desk_db::test_support::migrations_dir();
            let db = Arc::new(DeskDb::open_in_memory(Some(&migrations)).expect("db"));
            let (project, _) = db
                .create_project(&json!({
                    "name": "pty-retire",
                    "path": repo.display().to_string()
                }))
                .expect("project");
            let canon = std::fs::canonicalize(&worktree).expect("canon");
            let meta = std::fs::symlink_metadata(&canon).expect("meta");
            let fp = af_desk_db::worktree_claims::worktree_fingerprint(&canon, &meta).expect("fp");
            let session_id = af_desk_db::write::new_uuid();
            let path = canon.display().to_string();
            let proof = af_desk_db::worktree_claims::CreatedWorktree {
                session_id: session_id.clone(),
                project_id: project.id.clone(),
                path: path.clone(),
                fingerprint: fp,
            };
            let (session, _) = db
                .create_derived_session_with_worktree(
                    &json!({
                        "id": session_id,
                        "projectId": project.id,
                        "role": "agent",
                        "provider": "claude",
                        "cwd": path,
                        "worktreePath": path
                    }),
                    None,
                    None,
                    af_desk_db::UsageInitiatorKind::Unknown,
                    &proof,
                )
                .expect("session");
            db.set_session_archived(&session.id, true).expect("archive");
            let claim = db
                .claim_worktree_retirement(&session.id, &path, None)
                .expect("claim")
                .expect("unused worktree");
            let query = format!("sessionId={}", session.id);

            let refused_present = resolve_pty_connect_mode(&db, Some(&query), Some(&root))
                .await
                .err()
                .expect("retiring session must be refused");
            assert!(
                refused_present.contains("worktree_retiring"),
                "{refused_present}"
            );

            std::fs::rename(&worktree, &moved).expect("move aside");
            let refused_moved = resolve_pty_connect_mode(&db, Some(&query), Some(&root))
                .await
                .err()
                .expect("retiring session with moved folder must not fall back");
            assert!(
                refused_moved.contains("worktree_retiring"),
                "{refused_moved}"
            );

            std::fs::rename(&moved, &worktree).expect("move back");
            drop(claim);
            let allowed = resolve_pty_connect_mode(&db, Some(&query), Some(&root))
                .await
                .expect("released session");
            assert!(matches!(allowed, PtyConnectMode::Create(_)));
            let _ = std::fs::remove_dir_all(&root);
        }
    }
}

#[cfg(unix)]
pub(super) async fn run_pty_ws(
    ws: &mut WebSocketStream<TokioIo<Upgraded>>,
    db: Arc<DeskDb>,
    realtime: Arc<Batch4State>,
    raw_query: Option<String>,
    data_dir: Option<PathBuf>,
) {
    unix_pty::run_pty_ws(ws, db, realtime, raw_query, data_dir).await;
}

#[cfg(not(unix))]
pub(super) async fn run_pty_ws(
    ws: &mut WebSocketStream<TokioIo<Upgraded>>,
    _db: Arc<DeskDb>,
    _realtime: Arc<Batch4State>,
    _raw_query: Option<String>,
    _data_dir: Option<PathBuf>,
) {
    send_pty_error(ws, "PTY sessions are only supported on Unix hosts").await;
}
