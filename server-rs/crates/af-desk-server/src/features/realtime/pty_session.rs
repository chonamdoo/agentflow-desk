use std::path::PathBuf;
use std::sync::Arc;

use af_desk_db::DeskDb;
use futures_util::SinkExt;
use hyper::upgrade::Upgraded;
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::Message;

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
    use std::collections::{BTreeMap, BTreeSet, VecDeque};
    use std::io::ErrorKind;
    use std::path::{Path, PathBuf};
    use std::process::{ExitStatus, Stdio};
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

    use crate::config::TOKEN_ENV_VAR;
    use crate::providers::drivers::reap_child_process_group;
    use crate::routes_batch1::{parse_query_map, run_db};

    use super::super::ws_hub::resolve_pty_ready_payload;
    use super::{control_frame_text, send_pty_error};

    const DEFAULT_COLS: u16 = 80;
    const DEFAULT_ROWS: u16 = 24;
    const MAX_COLS: u16 = 1000;
    const MAX_ROWS: u16 = 500;
    const PTY_READ_BUF_BYTES: usize = 4096;
    const MAX_PENDING_WRITE_BYTES: usize = 1_000_000;
    const POST_EXIT_DRAIN_WINDOW: Duration = Duration::from_millis(150);
    const CHILD_EXIT_WAIT_TIMEOUT: Duration = Duration::from_secs(5);
    const REAP_TERM_GRACE: Duration = Duration::from_millis(150);
    const REAP_POLL_INTERVAL: Duration = Duration::from_millis(20);

    struct PtyLaunchParams {
        cols: u16,
        rows: u16,
        cwd: PathBuf,
        command: Option<String>,
    }

    #[derive(Debug, PartialEq, Eq)]
    enum IncomingWsAction {
        Input(Vec<u8>),
        Resize { cols: u16, rows: u16 },
        Kill,
        Ignore,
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
            if let Ok(handle) = tokio::runtime::Handle::try_current() {
                handle.spawn(async move {
                    terminate_pty_tree_async(pid, tty.as_deref(), &[], &[]).await;
                });
            } else {
                let _ = std::thread::Builder::new()
                    .name("af-pty-reap".to_string())
                    .spawn(move || terminate_pty_tree_blocking(pid, tty.as_deref()));
            }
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

    fn run_kill_cmd(signal_arg: &str, target: &str) -> bool {
        for kill_bin in ["/bin/kill", "/usr/bin/kill"] {
            match std::process::Command::new(kill_bin)
                .args([signal_arg, "--", target])
                .env("LC_ALL", "C")
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
            {
                Ok(status) => return status.success(),
                Err(err) if err.kind() == ErrorKind::NotFound => continue,
                Err(_) => return false,
            }
        }
        false
    }

    fn is_pid_running(pid: u32) -> bool {
        let target = pid.to_string();
        for kill_bin in ["/bin/kill", "/usr/bin/kill"] {
            match std::process::Command::new(kill_bin)
                .args(["-0", "--", target.as_str()])
                .env("LC_ALL", "C")
                .stdout(Stdio::null())
                .stderr(Stdio::piped())
                .output()
            {
                Ok(out) => {
                    let stderr = String::from_utf8_lossy(&out.stderr);
                    return crate::lock::interpret_kill_probe(out.status.success(), &stderr);
                }
                Err(err) if err.kind() == ErrorKind::NotFound => continue,
                Err(_) => return false,
            }
        }
        false
    }

    fn collect_pty_targets(root_pid: u32, tty: Option<&str>) -> (Vec<u32>, Vec<u32>) {
        let self_pid = std::process::id();
        let mut all_procs: Vec<(u32, u32, u32)> = Vec::new();
        let mut self_pgid: Option<u32> = None;

        if let Ok(out) = std::process::Command::new("ps")
            .args(["-ax", "-o", "pid=,ppid=,pgid="])
            .env("LC_ALL", "C")
            .output()
            && out.status.success()
        {
            for line in String::from_utf8_lossy(&out.stdout).lines() {
                let mut parts = line.split_whitespace();
                let (Some(p), Some(pp), Some(pg)) = (
                    parts.next().and_then(|s| s.parse::<u32>().ok()),
                    parts.next().and_then(|s| s.parse::<u32>().ok()),
                    parts.next().and_then(|s| s.parse::<u32>().ok()),
                ) else {
                    continue;
                };
                if p == self_pid {
                    self_pgid = Some(pg);
                }
                all_procs.push((p, pp, pg));
            }
        }

        let is_safe = |id: u32| -> bool {
            id > 1 && id <= i32::MAX as u32 && id != self_pid && Some(id) != self_pgid
        };

        let mut target_pids = BTreeSet::new();
        let mut target_pgids = BTreeSet::new();
        if is_safe(root_pid) {
            target_pids.insert(root_pid);
            target_pgids.insert(root_pid);
        }

        let mut queue = VecDeque::new();
        queue.push_back(root_pid);
        while let Some(parent) = queue.pop_front() {
            for &(pid, ppid, pgid) in &all_procs {
                if ppid == parent && is_safe(pid) && target_pids.insert(pid) {
                    if is_safe(pgid) {
                        target_pgids.insert(pgid);
                    }
                    queue.push_back(pid);
                }
            }
        }

        if let Some(tty_name) = tty
            && let Ok(out) = std::process::Command::new("ps")
                .args(["-t", tty_name, "-o", "pid=,pgid="])
                .env("LC_ALL", "C")
                .output()
            && out.status.success()
        {
            for line in String::from_utf8_lossy(&out.stdout).lines() {
                let mut parts = line.split_whitespace();
                let (Some(pid), Some(pgid)) = (
                    parts.next().and_then(|s| s.parse::<u32>().ok()),
                    parts.next().and_then(|s| s.parse::<u32>().ok()),
                ) else {
                    continue;
                };
                if is_safe(pid) {
                    target_pids.insert(pid);
                }
                if is_safe(pgid) {
                    target_pgids.insert(pgid);
                }
            }
        }

        (
            target_pids.into_iter().collect(),
            target_pgids.into_iter().collect(),
        )
    }

    fn signal_targets(pids: &[u32], pgids: &[u32], signal: &str) {
        let sig_arg = format!("-{signal}");
        for &pgid in pgids {
            let _ = run_kill_cmd(&sig_arg, &format!("-{pgid}"));
        }
        for &pid in pids {
            let _ = run_kill_cmd(&sig_arg, &pid.to_string());
        }
    }

    fn terminate_pty_tree_blocking(root_pid: u32, tty: Option<&str>) {
        let (pids, pgids) = collect_pty_targets(root_pid, tty);
        if pids.is_empty() && pgids.is_empty() {
            return;
        }
        signal_targets(&pids, &pgids, "TERM");
        let deadline = std::time::Instant::now() + REAP_TERM_GRACE;
        while pids.iter().any(|&pid| is_pid_running(pid)) {
            let now = std::time::Instant::now();
            if now >= deadline {
                signal_targets(&pids, &pgids, "KILL");
                break;
            }
            std::thread::sleep(REAP_POLL_INTERVAL.min(deadline - now));
        }
        let (post_pids, post_pgids) = collect_pty_targets(root_pid, tty);
        let survivors: Vec<u32> = post_pids
            .into_iter()
            .filter(|&pid| is_pid_running(pid))
            .collect();
        if !survivors.is_empty() {
            signal_targets(&survivors, &post_pgids, "KILL");
        }
    }

    async fn terminate_pty_tree_async(
        root_pid: u32,
        tty: Option<&str>,
        seed_pids: &[u32],
        seed_pgids: &[u32],
    ) {
        let (fresh_pids, fresh_pgids) = collect_pty_targets(root_pid, tty);
        let mut all_pids: BTreeSet<u32> = seed_pids.iter().copied().collect();
        all_pids.extend(fresh_pids);
        let mut all_pgids: BTreeSet<u32> = seed_pgids.iter().copied().collect();
        all_pgids.extend(fresh_pgids);
        let pids: Vec<u32> = all_pids.into_iter().collect();
        let pgids: Vec<u32> = all_pgids.into_iter().collect();
        if pids.is_empty() && pgids.is_empty() {
            return;
        }
        signal_targets(&pids, &pgids, "TERM");
        let deadline = tokio::time::Instant::now() + REAP_TERM_GRACE;
        while pids.iter().any(|&pid| is_pid_running(pid)) {
            let now = tokio::time::Instant::now();
            if now >= deadline {
                signal_targets(&pids, &pgids, "KILL");
                break;
            }
            tokio::time::sleep(REAP_POLL_INTERVAL.min(deadline - now)).await;
        }
        let (post_pids, post_pgids) = collect_pty_targets(root_pid, tty);
        let mut final_pids: BTreeSet<u32> = pids.into_iter().collect();
        final_pids.extend(post_pids);
        let mut final_pgids: BTreeSet<u32> = pgids.into_iter().collect();
        final_pgids.extend(post_pgids);
        let survivors: Vec<u32> = final_pids
            .into_iter()
            .filter(|&pid| is_pid_running(pid))
            .collect();
        let pgid_vec: Vec<u32> = final_pgids.into_iter().collect();
        if !survivors.is_empty() {
            signal_targets(&survivors, &pgid_vec, "KILL");
        }
    }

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

    pub(in super::super) async fn run_pty_ws(
        ws: &mut WebSocketStream<TokioIo<Upgraded>>,
        db: Arc<DeskDb>,
        raw_query: Option<String>,
        data_dir: Option<PathBuf>,
    ) {
        let launch =
            match resolve_pty_launch_params(&db, raw_query.as_deref(), data_dir.as_ref()).await {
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
            .env_remove(TOKEN_ENV_VAR)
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
        let mut guard = PtySessionGuard::new(pid, pty_tty.clone());

        let pty_id = format!("pty-{}", uuid::Uuid::new_v4());
        let opened = control_frame_text(&json!({
            "type": "opened",
            "ptyId": pty_id,
            "pid": pid,
            "attached": false,
        }));
        if ws.send(Message::Text(opened.into())).await.is_err() {
            let tty_now = pty_tty.or_else(|| query_pty_tty(pid));
            let (seed_pids, seed_pgids) = if pid > 1 {
                collect_pty_targets(pid, tty_now.as_deref())
            } else {
                (Vec::new(), Vec::new())
            };
            drop(pty);
            let _ = reap_pty_and_descendants(
                &mut child,
                pid,
                tty_now.as_deref(),
                &seed_pids,
                &seed_pgids,
            )
            .await;
            guard.disarm();
            return;
        }

        let (mut pty_read, mut pty_write) = pty.into_split();
        let mut read_buf = [0u8; PTY_READ_BUF_BYTES];
        let mut pending_write: VecDeque<u8> = VecDeque::new();
        let mut pty_write_closed = false;
        let mut utf8_tail = Vec::new();
        let mut pty_eof = false;
        let mut exit_status: Option<ExitStatus> = None;
        let mut ws_closed = false;
        let mut kill_requested = false;
        let mut input_overflow = false;

        loop {
            let write_len = pending_write.as_slices().0.len();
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
                incoming = ws.next() => {
                    match incoming {
                        Some(Ok(Message::Text(txt))) => {
                            match parse_ws_text_command(txt.as_str()) {
                                IncomingWsAction::Input(bytes) => {
                                    if pending_write.len().saturating_add(bytes.len()) > MAX_PENDING_WRITE_BYTES {
                                        input_overflow = true;
                                        break;
                                    }
                                    if !pty_write_closed {
                                        pending_write.extend(bytes);
                                    }
                                }
                                IncomingWsAction::Resize { cols, rows } => {
                                    let _ = pty_write.resize(pty_process::Size::new(rows, cols));
                                }
                                IncomingWsAction::Kill => {
                                    kill_requested = true;
                                    break;
                                }
                                IncomingWsAction::Ignore => {}
                            }
                        }
                        Some(Ok(Message::Binary(bytes))) => {
                            if pending_write.len().saturating_add(bytes.len()) > MAX_PENDING_WRITE_BYTES {
                                input_overflow = true;
                                break;
                            }
                            if !pty_write_closed {
                                pending_write.extend(bytes.as_ref());
                            }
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

        let tty_for_reap = pty_tty.or_else(|| if pid > 1 { query_pty_tty(pid) } else { None });
        let (pre_pids, pre_pgids) = if pid > 1 {
            collect_pty_targets(pid, tty_for_reap.as_deref())
        } else {
            (Vec::new(), Vec::new())
        };

        if ws_closed || input_overflow {
            drop(pty_read);
            drop(pty_write);
            if !pre_pids.is_empty() || !pre_pgids.is_empty() {
                signal_targets(&pre_pids, &pre_pgids, "TERM");
            }
            let _ = reap_pty_and_descendants(
                &mut child,
                pid,
                tty_for_reap.as_deref(),
                &pre_pids,
                &pre_pgids,
            )
            .await;
            guard.disarm();
            if input_overflow {
                send_pty_error(ws, "PTY input buffer limit exceeded").await;
            }
            return;
        }

        if kill_requested {
            drop(pty_read);
            drop(pty_write);
            if !pre_pids.is_empty() || !pre_pgids.is_empty() {
                signal_targets(&pre_pids, &pre_pgids, "TERM");
            }
            let reaped_status = reap_pty_and_descendants(
                &mut child,
                pid,
                tty_for_reap.as_deref(),
                &pre_pids,
                &pre_pgids,
            )
            .await;
            guard.disarm();
            let exit_code = exit_status.or(reaped_status).and_then(|s| s.code());
            let exited = control_frame_text(&json!({
                "type": "exited",
                "ptyId": pty_id,
                "exitCode": exit_code,
            }));
            let _ = ws.send(Message::Text(exited.into())).await;
            let _ = ws.close(None).await;
            return;
        }

        let drain_ok = if !pty_eof {
            drain_post_exit_pty_output(ws, &mut pty_read, &mut utf8_tail).await
        } else {
            let tail = flush_utf8_tail(&mut utf8_tail);
            tail.is_empty() || ws.send(Message::Text(tail.into())).await.is_ok()
        };

        drop(pty_read);
        drop(pty_write);
        if exit_status.is_none() {
            exit_status = reap_pty_and_descendants(
                &mut child,
                pid,
                tty_for_reap.as_deref(),
                &pre_pids,
                &pre_pgids,
            )
            .await;
        } else if !pre_pids.is_empty() || !pre_pgids.is_empty() {
            terminate_pty_tree_async(pid, tty_for_reap.as_deref(), &pre_pids, &pre_pgids).await;
        }
        guard.disarm();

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

    #[cfg(test)]
    mod tests {
        use super::{
            IncomingWsAction, decode_utf8_streaming, flush_utf8_tail, parse_ws_text_command,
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
    }
}

#[cfg(unix)]
pub(super) async fn run_pty_ws(
    ws: &mut WebSocketStream<TokioIo<Upgraded>>,
    db: Arc<DeskDb>,
    raw_query: Option<String>,
    data_dir: Option<PathBuf>,
) {
    unix_pty::run_pty_ws(ws, db, raw_query, data_dir).await;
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
