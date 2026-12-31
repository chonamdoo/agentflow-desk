use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration as StdDuration, Instant, SystemTime, UNIX_EPOCH};

use clap::Parser;
use desk_protocol::{DeskClient, DeskConfig, HostMode};
use gpui::{
    AnyWindowHandle, App, AppContext, Application, AsyncApp, Bounds, Entity, WindowBounds,
    WindowOptions, point, px, size,
};
use serde_json::{Value, json};

use crate::backend::{BackendController, ConnectionMode};
use crate::bench::BenchTracker;
use crate::cli::Args;
use crate::genui_view::CoreInlineBlock;
use crate::icons::DeskAssets;
use crate::media_preview::ActiveRightPanel;
use crate::thread_pane::{ThreadItemView, ThreadRoleKind};
use crate::ui_components::nara::{
    NaraDesktopTier, QuestionDockAction, QuestionDockEditLock, should_hide_inline_a2ui_block,
    toggle_option,
};
use crate::{DeskApp, FoldableRightPanel, build_app_keybindings, platform_titlebar_options};

fn http_json(
    base_url: &str,
    method: &str,
    path: &str,
    token: &str,
    body: Option<&Value>,
) -> (u16, Value) {
    let addr = base_url.strip_prefix("http://").expect("http:// base_url");
    let mut stream = TcpStream::connect(addr).expect("connect server");
    stream
        .set_read_timeout(Some(StdDuration::from_secs(15)))
        .expect("set timeout");
    let payload = body
        .map(|v| serde_json::to_vec(v).expect("encode body"))
        .unwrap_or_default();
    let mut req = format!(
        "{method} {path} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\nAuthorization: Bearer {token}\r\n"
    );
    if !payload.is_empty() {
        req.push_str("Content-Type: application/json\r\n");
        req.push_str(&format!("Content-Length: {}\r\n", payload.len()));
    }
    req.push_str("\r\n");
    stream.write_all(req.as_bytes()).expect("write headers");
    if !payload.is_empty() {
        stream.write_all(&payload).expect("write payload");
    }
    let mut raw = Vec::new();
    stream.read_to_end(&mut raw).expect("read response");
    let text = String::from_utf8_lossy(&raw);
    let (head, body_raw) = text.split_once("\r\n\r\n").expect("split HTTP response");
    let status = head
        .lines()
        .next()
        .and_then(|l| l.split_whitespace().nth(1))
        .and_then(|s| s.parse::<u16>().ok())
        .expect("parse HTTP status");
    let parsed = if head
        .to_ascii_lowercase()
        .contains("transfer-encoding: chunked")
    {
        let mut decoded = String::new();
        let mut rest = body_raw;
        while let Some((size_hex, after)) = rest.split_once("\r\n") {
            let chunk_len = usize::from_str_radix(size_hex.trim(), 16).unwrap_or(0);
            if chunk_len == 0 || after.len() < chunk_len {
                break;
            }
            decoded.push_str(&after[..chunk_len]);
            rest = after[chunk_len..]
                .strip_prefix("\r\n")
                .unwrap_or(&after[chunk_len..]);
        }
        serde_json::from_str(&decoded).unwrap_or(Value::Null)
    } else {
        serde_json::from_str(body_raw.trim()).unwrap_or(Value::Null)
    };
    (status, parsed)
}

struct GateState {
    hold_enabled: bool,
    delete_held: bool,
    release: bool,
}

struct LiveSurfaceOrderGate {
    addr: SocketAddr,
    url: String,
    state: Arc<(Mutex<GateState>, Condvar)>,
    delete_held_rx: async_channel::Receiver<()>,
    list_forwarded_rx: async_channel::Receiver<()>,
    shutdown: Arc<AtomicBool>,
}

impl LiveSurfaceOrderGate {
    fn start(upstream_addr: String) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind order gate");
        let addr = listener.local_addr().expect("gate local addr");
        let state = Arc::new((
            Mutex::new(GateState {
                hold_enabled: false,
                delete_held: false,
                release: false,
            }),
            Condvar::new(),
        ));
        let (delete_held_tx, delete_held_rx) = async_channel::bounded(1);
        let (list_forwarded_tx, list_forwarded_rx) = async_channel::bounded(4);
        let shutdown = Arc::new(AtomicBool::new(false));
        let accept_state = Arc::clone(&state);
        let accept_shutdown = Arc::clone(&shutdown);
        std::thread::spawn(move || {
            for incoming in listener.incoming() {
                if accept_shutdown.load(Ordering::Acquire) {
                    break;
                }
                let Ok(client) = incoming else {
                    break;
                };
                let st = Arc::clone(&accept_state);
                let up = upstream_addr.clone();
                let dtx = delete_held_tx.clone();
                let ltx = list_forwarded_tx.clone();
                std::thread::spawn(move || {
                    proxy_gate_connection(client, &up, st, dtx, ltx);
                });
            }
        });
        Self {
            addr,
            url: format!("http://{addr}"),
            state,
            delete_held_rx,
            list_forwarded_rx,
            shutdown,
        }
    }

    fn arm_delete_hold(&self) {
        let (lock, cvar) = &*self.state;
        let mut guard = lock.lock().expect("gate lock");
        guard.hold_enabled = true;
        guard.delete_held = false;
        guard.release = false;
        cvar.notify_all();
    }

    fn release(&self) {
        let (lock, cvar) = &*self.state;
        let mut guard = lock.lock().expect("gate lock");
        guard.release = true;
        guard.hold_enabled = false;
        cvar.notify_all();
    }
}

impl Drop for LiveSurfaceOrderGate {
    fn drop(&mut self) {
        self.release();
        self.shutdown.store(true, Ordering::Release);
        let _ = TcpStream::connect(self.addr);
    }
}

fn find_header_end(buf: &[u8]) -> Option<usize> {
    buf.windows(4)
        .position(|w| w == b"\r\n\r\n")
        .map(|pos| pos + 4)
}

fn read_http_head(stream: &mut TcpStream, initial: &[u8]) -> Option<(Vec<u8>, Vec<u8>)> {
    let mut buf = initial.to_vec();
    let mut chunk = [0_u8; 4096];
    loop {
        if let Some(end) = find_header_end(&buf) {
            let leftover = buf.split_off(end);
            return Some((buf, leftover));
        }
        let n = stream.read(&mut chunk).ok()?;
        if n == 0 {
            return None;
        }
        buf.extend_from_slice(&chunk[..n]);
    }
}

fn header_value<'a>(head: &'a str, name: &str) -> Option<&'a str> {
    head.lines().skip(1).find_map(|line| {
        let (k, v) = line.split_once(':')?;
        k.trim().eq_ignore_ascii_case(name).then_some(v.trim())
    })
}

fn is_chunked_complete(buf: &[u8]) -> bool {
    let mut pos = 0_usize;
    loop {
        let Some(rel_end) = buf[pos..].windows(2).position(|w| w == b"\r\n") else {
            return false;
        };
        let size_line = &buf[pos..pos + rel_end];
        let Ok(size_str) = std::str::from_utf8(size_line) else {
            return false;
        };
        let hex = size_str.split(';').next().unwrap_or("").trim();
        let Ok(chunk_len) = usize::from_str_radix(hex, 16) else {
            return false;
        };
        pos += rel_end + 2;
        if chunk_len == 0 {
            if buf[pos..].starts_with(b"\r\n") {
                return true;
            }
            return buf[pos..].windows(4).any(|w| w == b"\r\n\r\n");
        }
        let next = pos.saturating_add(chunk_len).saturating_add(2);
        if buf.len() < next {
            return false;
        }
        pos = next;
    }
}

fn read_http_body(
    stream: &mut TcpStream,
    head: &[u8],
    status: Option<u16>,
    initial: Vec<u8>,
) -> Vec<u8> {
    if matches!(status, Some(100..=199 | 204 | 304)) {
        return Vec::new();
    }
    let head_str = String::from_utf8_lossy(head);
    let is_chunked = header_value(&head_str, "transfer-encoding")
        .is_some_and(|v| v.to_ascii_lowercase().contains("chunked"));
    let mut body = initial;
    let mut tmp = [0_u8; 4096];
    if is_chunked {
        while !is_chunked_complete(&body) {
            match stream.read(&mut tmp) {
                Ok(0) | Err(_) => break,
                Ok(n) => body.extend_from_slice(&tmp[..n]),
            }
        }
        return body;
    }
    if let Some(len) =
        header_value(&head_str, "content-length").and_then(|v| v.parse::<usize>().ok())
    {
        while body.len() < len {
            match stream.read(&mut tmp) {
                Ok(0) | Err(_) => break,
                Ok(n) => body.extend_from_slice(&tmp[..n]),
            }
        }
        return body;
    }
    if status.is_some()
        && header_value(&head_str, "connection").is_some_and(|v| v.eq_ignore_ascii_case("close"))
    {
        let _ = stream.read_to_end(&mut body);
    }
    body
}

fn proxy_gate_connection(
    mut client: TcpStream,
    upstream_addr: &str,
    state: Arc<(Mutex<GateState>, Condvar)>,
    delete_held_tx: async_channel::Sender<()>,
    list_forwarded_tx: async_channel::Sender<()>,
) {
    let Ok(mut upstream) = TcpStream::connect(upstream_addr) else {
        return;
    };
    let mut client_leftover = Vec::new();
    let mut upstream_leftover = Vec::new();
    loop {
        let Some((req_head, next_client_leftover)) = read_http_head(&mut client, &client_leftover)
        else {
            break;
        };
        let req_head_str = String::from_utf8_lossy(&req_head);
        let first_line = req_head_str.lines().next().unwrap_or("");
        let mut parts = first_line.split_whitespace();
        let method = parts.next().unwrap_or("").to_owned();
        let path = parts.next().unwrap_or("").to_owned();
        let req_body = read_http_body(&mut client, &req_head, None, next_client_leftover);
        client_leftover = Vec::new();

        if upstream.write_all(&req_head).is_err() || upstream.write_all(&req_body).is_err() {
            break;
        }
        let Some((resp_head, next_upstream_leftover)) =
            read_http_head(&mut upstream, &upstream_leftover)
        else {
            break;
        };
        let resp_head_str = String::from_utf8_lossy(&resp_head);
        let status = resp_head_str
            .lines()
            .next()
            .and_then(|l| l.split_whitespace().nth(1))
            .and_then(|s| s.parse::<u16>().ok());

        if status == Some(101) {
            if client.write_all(&resp_head).is_err() {
                break;
            }
            if !next_upstream_leftover.is_empty() {
                let (lock, cvar) = &*state;
                let mut guard = lock.lock().expect("gate lock");
                while guard.hold_enabled && !guard.release {
                    guard = cvar.wait(guard).expect("gate wait");
                }
                drop(guard);
                if client.write_all(&next_upstream_leftover).is_err() {
                    break;
                }
            }
            let Ok(mut client_reader) = client.try_clone() else {
                break;
            };
            let Ok(mut upstream_writer) = upstream.try_clone() else {
                break;
            };
            let up_thread = std::thread::spawn(move || {
                let _ = std::io::copy(&mut client_reader, &mut upstream_writer);
            });
            let mut buf = [0_u8; 4096];
            loop {
                match upstream.read(&mut buf) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => {
                        let (lock, cvar) = &*state;
                        let mut guard = lock.lock().expect("gate lock");
                        while guard.hold_enabled && !guard.release {
                            guard = cvar.wait(guard).expect("gate wait");
                        }
                        drop(guard);
                        if client.write_all(&buf[..n]).is_err() {
                            break;
                        }
                    }
                }
            }
            let _ = client.shutdown(std::net::Shutdown::Both);
            let _ = upstream.shutdown(std::net::Shutdown::Both);
            let _ = up_thread.join();
            break;
        }

        let resp_body = read_http_body(&mut upstream, &resp_head, status, next_upstream_leftover);
        upstream_leftover = Vec::new();
        let is_delete_surface = method == "DELETE" && path.starts_with("/api/live-surfaces/");
        let is_list_surfaces = method == "GET" && path.contains("/live-surfaces");
        if is_delete_surface {
            let (lock, cvar) = &*state;
            let mut guard = lock.lock().expect("gate lock");
            if guard.hold_enabled && !guard.release {
                guard.delete_held = true;
                let _ = delete_held_tx.try_send(());
                while !guard.release {
                    guard = cvar.wait(guard).expect("gate wait");
                }
            }
        }
        if client.write_all(&resp_head).is_err() || client.write_all(&resp_body).is_err() {
            break;
        }
        if is_list_surfaces {
            let (lock, _) = &*state;
            let guard = lock.lock().expect("gate lock");
            if guard.delete_held && !guard.release {
                let _ = list_forwarded_tx.try_send(());
            }
        }
        let req_close = header_value(&req_head_str, "connection")
            .is_some_and(|v| v.eq_ignore_ascii_case("close"));
        let resp_close = header_value(&resp_head_str, "connection")
            .is_some_and(|v| v.eq_ignore_ascii_case("close"));
        if req_close || resp_close {
            break;
        }
    }
}

struct RealServer {
    child: Child,
    root: PathBuf,
    url: String,
    token: String,
}

impl Drop for RealServer {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn start_server() -> RealServer {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("clock")
        .as_nanos();
    let root = std::env::temp_dir().join(format!("af-gpui-nara-w3-{}-{nanos}", std::process::id()));
    let (home, lock_dir, data_dir, bin_dir, state_dir) = (
        root.join("home"),
        root.join("lock"),
        root.join("data"),
        root.join("bin"),
        root.join("state"),
    );
    for dir in [&home, &lock_dir, &data_dir, &bin_dir, &state_dir] {
        std::fs::create_dir_all(dir).expect("mkdir");
    }
    let stub_claude = bin_dir.join("claude");
    let stub_marker = root.join("stub-invoked.log");
    std::fs::write(
        &stub_claude,
        format!(
            "#!/bin/sh\necho invoked >> \"{}\"\nexit 0\n",
            stub_marker.display()
        ),
    )
    .expect("write stub claude");
    let stub_adb = bin_dir.join("adb");
    std::fs::write(
        &stub_adb,
        "#!/bin/sh\ncase \"$*\" in\n*\"devices -l\"*) printf 'List of devices attached\\nemulator-5554 device model:stub\\nemulator-5556 device model:stub\\n';;\n*\"wm size\"*) printf 'Physical size: 1080x1920\\n';;\n*) exit 0;;\nesac\n",
    )
    .expect("write stub adb");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&stub_claude, std::fs::Permissions::from_mode(0o755))
            .expect("chmod stub claude");
        std::fs::set_permissions(&stub_adb, std::fs::Permissions::from_mode(0o755))
            .expect("chmod stub adb");
    }
    let token = format!("gpui-nara-w3-token-{nanos}");
    let mut child = Command::new(crate::test_server_bin::af_desk_server_bin())
        .env("HOME", &home)
        .env("AFDESK_HOME", &home)
        .env("AF_DESK_HOME", &data_dir)
        .env("AGENT_FLOW_STATE_ROOT", &state_dir)
        .env("AFDESK_TEST", "1")
        .env("AFDESK_ISOLATED_BIN_DIR", &bin_dir)
        .env("PATH", format!("{}:/usr/bin:/bin", bin_dir.display()))
        .env("AFDESK_DISABLE_LIVE_MODEL_DISCOVERY", "1")
        .env("AFDESK_TOKEN", &token)
        .env_remove("AF_BIN")
        .env_remove("AGY_HOME")
        .env_remove("AFDESK_TEST_PROVIDER_BIN")
        .args(["--host", "127.0.0.1", "--port", "0"])
        .arg("--lock-home")
        .arg(&lock_dir)
        .arg("--data-dir")
        .arg(&data_dir)
        .arg("--migrations-dir")
        .arg(crate::test_server_bin::migrations_dir())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn af-desk-server");
    let mut reader = BufReader::new(child.stdout.take().expect("server stdout"));
    let mut url = None;
    let mut line = String::new();
    for _ in 0..40 {
        line.clear();
        if reader.read_line(&mut line).expect("read ready line") == 0 {
            break;
        }
        if let Ok(value) = serde_json::from_str::<Value>(line.trim())
            && value["ready"] == true
            && let Some(found) = value["url"].as_str()
        {
            url = Some(found.to_string());
            break;
        }
    }
    RealServer {
        child,
        root,
        url: url.expect("af-desk-server ready JSON"),
        token,
    }
}

async fn wait_until(
    cx: &mut AsyncApp,
    app: &Entity<DeskApp>,
    label: &str,
    pred: impl Fn(&DeskApp) -> bool,
) {
    wait_until_app(cx, app, label, |app, _| pred(app)).await;
}

async fn wait_until_app(
    cx: &mut AsyncApp,
    app: &Entity<DeskApp>,
    label: &str,
    pred: impl Fn(&DeskApp, &App) -> bool,
) {
    let started = Instant::now();
    loop {
        let met = app
            .read_with(cx, |app, cx| pred(app, cx))
            .unwrap_or_else(|err| panic!("read app: {err}"));
        if met {
            return;
        }
        assert!(
            started.elapsed() < StdDuration::from_secs(20),
            "timed out waiting for {label}"
        );
        cx.background_executor()
            .timer(StdDuration::from_millis(25))
            .await;
    }
}

async fn resize_window_and_draw(
    cx: &mut AsyncApp,
    window: AnyWindowHandle,
    width: f32,
    height: f32,
) {
    let target = size(px(width), px(height));
    cx.update_window(window, |_, w, _| {
        w.resize(target);
    })
    .expect("resize viewport");
    let deadline = Instant::now() + StdDuration::from_secs(3);
    loop {
        let current = cx
            .update_window(window, |_, w, _| w.viewport_size())
            .expect("read viewport size");
        if current == target {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "timed out waiting for viewport resize to {target:?}, got {current:?}"
        );
        cx.background_executor()
            .timer(StdDuration::from_millis(16))
            .await;
    }
    cx.update_window(window, |_, w, cx| {
        w.draw(cx).clear();
    })
    .expect("draw resized viewport");
}

fn sample_a2ui_express_item(session_id: &str, message_id: &str) -> ThreadItemView {
    let a2ui_0 = json!({
        "version": "1.0",
        "surfaceId": "express-0",
        "catalogId": "agentflow.a2ui.v1",
        "root": "root",
        "components": [
            {"id": "root", "component": "Card", "child": "c1"},
            {"id": "c1", "component": "Column", "children": ["title", "order", "screens", "send"]},
            {"id": "title", "component": "Text", "text": "앱 화면 맞추기", "variant": "h3"},
            {"id": "order", "component": "ChoicePicker", "label": "어느 앱부터 맞출까요?", "options": [
                {"id": "web", "label": "웹", "description": "바로 확인", "recommended": true},
                {"id": "mac", "label": "Mac"}
            ], "value": {"@path": "/order"}},
            {"id": "screens", "component": "ChoicePicker", "label": "어느 화면을 넣을까요?", "options": [
                {"id": "chat", "label": "대화", "recommended": true},
                {"id": "ask", "label": "확인"}
            ], "value": {"@path": "/screens"}, "variant": "multipleSelection"},
            {"id": "send", "component": "Button", "label": "보내기", "action": {"event": {"name": "choice.submit", "context": {"order": {"@path": "/order"}, "screens": {"@path": "/screens"}}}}}
        ],
        "dataModel": {"order": "", "screens": []}
    });
    let a2ui_1 = json!({
        "version": "1.0",
        "surfaceId": "express-0",
        "catalogId": "agentflow.a2ui.v1",
        "root": "root",
        "components": [
            {"id": "root", "component": "Card", "child": "c1"},
            {"id": "c1", "component": "Column", "children": ["when", "send"]},
            {"id": "when", "component": "ChoicePicker", "label": "언제 알려 드릴까요?", "options": [
                {"id": "now", "label": "지금"},
                {"id": "later", "label": "나중에"}
            ], "value": {"@path": "/when"}},
            {"id": "send", "component": "Button", "label": "보내기", "action": {"event": {"name": "choice.submit", "context": {"when": {"@path": "/when"}}}}}
        ],
        "dataModel": {"when": ""}
    });
    let raw_0: desk_protocol::InlineGenUiBlock = serde_json::from_value(json!({
        "fenceIndex": 0,
        "block": { "kind": "choice_list", "title": "앱 화면 맞추기" },
        "a2ui": a2ui_0
    }))
    .expect("inline block 0");
    let raw_1: desk_protocol::InlineGenUiBlock = serde_json::from_value(json!({
        "fenceIndex": 1,
        "block": { "kind": "choice_list", "title": "알림 시점" },
        "a2ui": a2ui_1
    }))
    .expect("inline block 1");
    let _ = session_id;
    ThreadItemView {
        id: message_id.to_string(),
        badge: "Nara".to_string(),
        role_kind: ThreadRoleKind::Assistant,
        body: "정해 주실 것이 있어요.".to_string(),
        meta: None,
        error_summary: None,
        file_evidence: None,
        genui_blocks: Some(Arc::new(vec![
            CoreInlineBlock::resolve(message_id, &raw_0),
            CoreInlineBlock::resolve(message_id, &raw_1),
        ])),
    }
}

pub fn run() {
    let server = start_server();
    let workspace_dir = server.root.join("workspace");
    std::fs::create_dir_all(&workspace_dir).expect("mkdir workspace");
    let (proj_st, proj_resp) = http_json(
        &server.url,
        "POST",
        "/api/projects",
        &server.token,
        Some(&json!({
            "name": "nara-w3-proj",
            "path": workspace_dir.display().to_string(),
        })),
    );
    assert!(
        matches!(proj_st, 200 | 201),
        "create project HTTP {proj_st}: {proj_resp}"
    );
    let project_id = proj_resp["id"]
        .as_str()
        .or_else(|| proj_resp["project"]["id"].as_str())
        .expect("project id")
        .to_string();
    let (sess_st, sess_resp) = http_json(
        &server.url,
        "POST",
        "/api/sessions",
        &server.token,
        Some(&json!({
            "projectId": project_id,
            "provider": "claude",
            "model": "claude-sonnet-4-6",
            "role": "worker",
            "autonomy": "supervised",
            "title": "Nara Wave 3",
            "cwd": workspace_dir.display().to_string(),
        })),
    );
    assert!(
        matches!(sess_st, 200 | 201),
        "create session HTTP {sess_st}: {sess_resp}"
    );
    let real_session_id = sess_resp["sessionId"]
        .as_str()
        .or_else(|| sess_resp["session"]["id"].as_str())
        .expect("session id")
        .to_string();
    let server_url = server.url.clone();
    let server_token = server.token.clone();

    let runtime = Arc::new(
        tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .expect("tokio runtime"),
    );
    let config = DeskConfig::new(server.url.clone(), server.token.clone()).expect("desk config");
    let client = DeskClient::new(config).expect("desk client");
    runtime
        .block_on(client.complete_setup())
        .expect("complete setup");

    let rt_pin = Arc::clone(&runtime);
    let client_pin = client.clone();
    let project_id_for_pin = project_id.clone();
    let cwd_for_pin = workspace_dir.display().to_string();
    let (ui_tx, ui_rx) = async_channel::unbounded();
    let backend = Arc::new(BackendController::new(Arc::clone(&runtime), ui_tx));
    backend.connect_client(client);
    let bench = Arc::new(Mutex::new(BenchTracker::start_from(
        Instant::now(),
        None,
        None,
    )));
    let args = Args::parse_from(["desk-gpui"]);
    let server_slot = Arc::new(Mutex::new(Some(server)));
    let on_panic = Arc::clone(&server_slot);
    let report_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        report_hook(info);
        if let Ok(mut slot) = on_panic.try_lock() {
            drop(slot.take());
        }
        std::process::exit(1);
    }));

    Application::new()
        .with_assets(DeskAssets)
        .run(move |cx: &mut App| {
            cx.bind_keys(build_app_keybindings());
            let app_slot: Arc<Mutex<Option<Entity<DeskApp>>>> = Arc::new(Mutex::new(None));
            let app_slot_init = Arc::clone(&app_slot);
            let backend_for_app = Arc::clone(&backend);
            let window = cx.open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                        point(px(-20000.0), px(-20000.0)),
                        size(px(1440.0), px(900.0)),
                    ))),
                    titlebar: Some(platform_titlebar_options()),
                    show: false,
                    focus: false,
                    ..Default::default()
                },
                move |window, cx| {
                    let entity = cx.new(|cx| {
                        DeskApp::new(
                            window,
                            cx,
                            &args,
                            backend_for_app,
                            bench,
                            ui_rx,
                            None,
                            ConnectionMode::Local {
                                is_standalone: true,
                                identity: None,
                            },
                            Some(HostMode::Normal),
                            None,
                        )
                    });
                    if let Ok(mut slot) = app_slot_init.lock() {
                        *slot = Some(entity.clone());
                    }
                    entity
                },
            );
            let window: AnyWindowHandle = window.expect("open hidden window").into();
            let app = app_slot.lock().expect("slot").clone().expect("app");
            cx.spawn(async move |cx: &mut AsyncApp| {
                wait_until(cx, &app, "connected", |app| {
                    app.surface_state.connection.connected
                })
                .await;

                let sid_for_title = real_session_id.clone();
                let started = Instant::now();
                loop {
                    let listed = app
                        .read_with(cx, |app, cx| {
                            app.task_pane
                                .read(cx)
                                .sessions
                                .iter()
                                .any(|s| s.id == sid_for_title && s.title == "Nara Wave 3")
                        })
                        .expect("read task_pane sessions");
                    if listed {
                        break;
                    }
                    assert!(
                        started.elapsed() < StdDuration::from_secs(20),
                        "timed out waiting for real session listed in task_pane"
                    );
                    cx.background_executor()
                        .timer(StdDuration::from_millis(25))
                        .await;
                }
                app.update(cx, |app, cx| {
                    app.active_session_id = Some(sid_for_title.clone());
                    app.thread_pane.update(cx, |pane, _| {
                        pane.session_id = Some(sid_for_title.clone());
                        pane.displayed_session_id = Some(sid_for_title.clone());
                        pane.session_title = "새 작업".to_string();
                    });
                    assert_eq!(
                        app.active_session_title(cx).as_deref(),
                        Some("Nara Wave 3"),
                        "placeholder title must fall back to real session title"
                    );
                    app.thread_pane.update(cx, |pane, _| {
                        pane.session_title = String::new();
                    });
                    assert_eq!(
                        app.active_session_title(cx).as_deref(),
                        Some("Nara Wave 3"),
                        "empty title must fall back to real session title"
                    );
                    app.thread_pane.update(cx, |pane, _| {
                        pane.session_title = sid_for_title.clone();
                    });
                    assert_eq!(
                        app.active_session_title(cx).as_deref(),
                        Some("Nara Wave 3"),
                        "raw session id title must fall back to real session title"
                    );
                })
                .expect("verify real session title fallback");

                for ix in 0..14 {
                    let body = format!(
                        "실서버 스크롤 도크 확인 {ix}\n추가 줄 A {ix}\n추가 줄 B {ix}\n추가 줄 C {ix}"
                    );
                    let (st, resp) = http_json(
                        &server_url,
                        "POST",
                        &format!("/api/sessions/{sid_for_title}/messages"),
                        &server_token,
                        Some(&json!({ "text": body })),
                    );
                    assert!(
                        matches!(st, 200 | 201 | 202),
                        "seed message {ix} HTTP {st}: {resp}"
                    );
                }

                let dock_probe: crate::bots_pane::LayoutProbe =
                    Arc::new(Mutex::new(std::collections::BTreeMap::new()));
                let dock_click_probe: crate::features::workflows::af_start_modal::AfStartClickProbe =
                    Default::default();
                let dock_probe_attach = Arc::clone(&dock_probe);
                let dock_click_attach = dock_click_probe.clone();
                app.update(cx, |app, cx| {
                    app.thread_pane.update(cx, |pane, _| {
                        pane.layout_probe = Some(dock_probe_attach);
                        pane.dock_click_probe = Some(dock_click_attach);
                    });
                    app.active_session_id = None;
                    app.select_session(sid_for_title.clone(), cx);
                })
                .expect("select real session for dock journey");

                let sid_loaded = sid_for_title.clone();
                let load_started = Instant::now();
                loop {
                    let (ready, count) = app
                        .read_with(cx, |app, cx| {
                            let pane = app.thread_pane.read(cx);
                            (
                                pane.displayed_session_id.as_deref() == Some(sid_loaded.as_str())
                                    && pane.items.len() >= 14,
                                pane.items.len(),
                            )
                        })
                        .expect("read loaded thread");
                    if ready {
                        break;
                    }
                    assert!(
                        load_started.elapsed() < StdDuration::from_secs(20),
                        "timed out waiting for real transcript messages (got {count})"
                    );
                    cx.background_executor()
                        .timer(StdDuration::from_millis(25))
                        .await;
                }

                cx.update_window(window, |_, window, cx| {
                    window.draw(cx).clear();
                })
                .expect("draw real session transcript");

                let list = app
                    .update(cx, |app, cx| {
                        app.thread_pane.update(cx, |pane, cx| {
                            assert!(pane.delegate_jump_to_bottom);
                            pane.set_floating_dock_state(None, false);
                            cx.notify();
                            pane.transcript_probe().0.clone()
                        })
                    })
                    .expect("grab transcript list");
                list.scroll_to(gpui::ListOffset {
                    item_ix: 0,
                    offset_in_item: px(0.0),
                });
                app.update(cx, |app, cx| {
                    app.thread_pane.update(cx, |pane, cx| {
                        assert!(pane.can_scroll_to_bottom());
                        cx.notify();
                    });
                })
                .expect("verify scrolled up");

                cx.update_window(window, |_, window, cx| {
                    window.draw(cx).clear();
                })
                .expect("mount floating scroll dock");
                cx.background_executor()
                    .timer(StdDuration::from_millis(240))
                    .await;
                dock_probe.lock().expect("dock probe").clear();
                dock_click_probe.borrow_mut().clear();
                cx.update_window(window, |_, window, cx| {
                    window.draw(cx).clear();
                })
                .expect("draw settled floating scroll dock");

                {
                    let map = dock_probe.lock().expect("dock probe");
                    let dock_b = *map
                        .get("floating-activity-scroll-dock")
                        .expect("mounted floating-activity-scroll-dock missing");
                    let btn_b = *map
                        .get("floating-scroll-to-bottom-btn")
                        .expect("mounted floating-scroll-to-bottom-btn missing");
                    assert!(
                        !map.contains_key("thread-jump-to-latest"),
                        "duplicate thread-jump-to-latest rendered"
                    );
                    assert!(
                        f32::from(dock_b.size.width) > 0.0 && f32::from(dock_b.size.height) > 0.0,
                        "zero-size floating-activity-scroll-dock: {dock_b:?}"
                    );
                    assert!(
                        f32::from(btn_b.size.width) >= 28.0 && f32::from(btn_b.size.height) >= 28.0,
                        "floating-scroll-to-bottom-btn did not settle to full size: {btn_b:?}"
                    );
                }

                let scroll_click = dock_click_probe
                    .borrow()
                    .get("floating-scroll-to-bottom-btn")
                    .cloned()
                    .expect("mounted floating-scroll-to-bottom-btn click handler missing");
                cx.update_window(window, |_, window, cx| {
                    scroll_click(window, cx);
                })
                .expect("click mounted floating-scroll-to-bottom-btn");

                dock_probe.lock().expect("dock probe").clear();
                cx.update_window(window, |_, window, cx| {
                    window.draw(cx).clear();
                })
                .expect("draw after scroll-to-bottom click");

                app.update(cx, |app, cx| {
                    let pane = app.thread_pane.read(cx);
                    assert!(
                        !pane.can_scroll_to_bottom(),
                        "clicking floating-scroll-to-bottom-btn must return to bottom"
                    );
                    app.thread_pane.update(cx, |pane, _| {
                        pane.layout_probe = None;
                        pane.dock_click_probe = None;
                    });
                })
                .expect("verify returned to bottom");
                assert!(
                    !dock_probe
                        .lock()
                        .expect("dock probe")
                        .contains_key("floating-activity-scroll-dock"),
                    "floating-activity-scroll-dock must hide at bottom with no activity pill"
                );

                app.update(cx, |app, cx| {
                    app.right_panel.set_diff_open(true);
                    app.sync_nara_fold(1440.0, 900.0, cx);
                    assert_eq!(app.nara_fold.tier(), NaraDesktopTier::Wide);
                    assert_eq!(app.active_right_panel(), ActiveRightPanel::DiffOrBrowser);

                    app.sync_nara_fold(960.0, 720.0, cx);
                    assert_eq!(app.nara_fold.tier(), NaraDesktopTier::Medium);
                    assert!(!app.right_panel.diff_open);
                    assert_eq!(
                        app.nara_fold.saved_right_panel(),
                        Some(FoldableRightPanel::DiffOrBrowser)
                    );

                    app.sync_nara_fold(960.0, 375.0, cx);
                    assert_eq!(app.nara_fold.tier(), NaraDesktopTier::Narrow);
                    assert_eq!(
                        app.nara_fold.saved_right_panel(),
                        Some(FoldableRightPanel::DiffOrBrowser)
                    );

                    app.sync_nara_fold(1440.0, 375.0, cx);
                    assert_eq!(app.nara_fold.tier(), NaraDesktopTier::Narrow);
                    assert!(!app.right_panel.diff_open);

                    app.sync_nara_fold(1440.0, 900.0, cx);
                    assert_eq!(app.nara_fold.tier(), NaraDesktopTier::Wide);
                    assert!(app.right_panel.diff_open);
                    assert_eq!(app.nara_fold.saved_right_panel(), None);
                    assert_eq!(app.overview_override, None);

                    app.right_panel.set_diff_open(false);
                    assert!(app.overview_open(1440.0, 900.0));
                    app.sync_nara_fold(960.0, 720.0, cx);
                    assert_eq!(app.nara_fold.tier(), NaraDesktopTier::Medium);
                    assert_eq!(
                        app.nara_fold.saved_right_panel(),
                        Some(FoldableRightPanel::Overview)
                    );
                    assert!(!app.overview_open(960.0, 720.0));

                    app.sync_nara_fold(680.0, 720.0, cx);
                    assert_eq!(app.nara_fold.tier(), NaraDesktopTier::Narrow);
                    assert_eq!(
                        app.nara_fold.saved_right_panel(),
                        Some(FoldableRightPanel::Overview)
                    );

                    app.sync_nara_fold(1440.0, 900.0, cx);
                    assert_eq!(app.nara_fold.tier(), NaraDesktopTier::Wide);
                    assert!(app.overview_open(1440.0, 900.0));
                    assert_eq!(app.nara_fold.saved_right_panel(), None);

                    app.live_surface_width_px = 620.0;
                    app.live_surface_panel.update(cx, |panel, _| {
                        panel.state.dismissed = false;
                    });
                    app.overview_override = None;
                    app.show_sidebar = true;
                    app.right_panel.open_live_surface();
                    app.sync_nara_fold(1440.0, 900.0, cx);
                    assert_eq!(app.active_right_panel(), ActiveRightPanel::LiveSurface);
                    assert!(app.overview_open(1440.0, 900.0));
                    assert_eq!(app.workspace_rail_width_for_viewport(1440.0, 900.0), 0.0);
                    assert!(app.show_sidebar);
                    assert!(app.sidebar_auto_collapsed_for_live_surface(1440.0, 900.0));
                    assert!(app.live_surface_resize_focus.tab_stop);

                    app.toggle_overview(1440.0, 900.0, cx);
                    assert!(!app.overview_open(1440.0, 900.0));
                    assert_eq!(app.active_right_panel(), ActiveRightPanel::LiveSurface);
                    assert_eq!(app.live_surface_width_px, 620.0);
                    assert_eq!(
                        app.workspace_rail_width_for_viewport(1440.0, 900.0),
                        crate::theme::nara_layout::SIDEBAR_WIDE_PX
                    );

                    app.live_surface_width_px = 760.0;
                    app.sync_nara_fold(1180.0, 900.0, cx);
                    app.right_panel.open_live_surface();
                    assert!(!app.overview_open(1180.0, 900.0));
                    assert!(app.sidebar_auto_collapsed_for_live_surface(1180.0, 900.0));
                    assert_eq!(app.workspace_rail_width_for_viewport(1180.0, 900.0), 0.0);
                    app.sync_nara_fold(1440.0, 900.0, cx);
                    app.live_surface_width_px = 620.0;
                    app.right_panel.open_live_surface();

                    app.right_panel.close_live_surface();
                    assert!(!app.overview_open(1440.0, 900.0));
                    app.right_panel.open_live_surface();
                    assert!(!app.overview_open(1440.0, 900.0));
                    assert_eq!(app.active_right_panel(), ActiveRightPanel::LiveSurface);

                    app.toggle_overview(1440.0, 900.0, cx);
                    assert!(app.overview_open(1440.0, 900.0));
                    assert_eq!(app.active_right_panel(), ActiveRightPanel::LiveSurface);
                    assert_eq!(app.live_surface_width_px, 620.0);

                    app.right_panel.close_live_surface();
                    assert!(app.overview_open(1440.0, 900.0));
                    assert_eq!(
                        app.workspace_rail_width_for_viewport(1440.0, 900.0),
                        crate::theme::nara_layout::SIDEBAR_WIDE_PX
                    );

                    app.right_panel.open_live_surface();
                    app.sync_nara_fold(1440.0, 900.0, cx);
                    app.sync_nara_fold(960.0, 720.0, cx);
                    assert!(!app.right_panel.live_surface_open);
                    assert_eq!(
                        app.nara_fold.saved_right_panel(),
                        Some(FoldableRightPanel::LiveSurface)
                    );
                    assert_eq!(app.live_surface_width_px, 620.0);
                    app.right_panel.open_live_surface();
                    app.overview_override = Some((app.center_mode, true));
                    app.toggle_overview(960.0, 720.0, cx);
                    assert_eq!(app.overview_override, Some((app.center_mode, true)));
                    app.show_sidebar = true;
                    app.live_surface_width_px = 440.0;
                    assert!(!app.sidebar_auto_collapsed_for_live_surface(960.0, 720.0));
                    assert_eq!(
                        app.workspace_rail_width_for_viewport(960.0, 720.0),
                        crate::theme::nara_layout::SIDEBAR_NARROW_PX
                    );
                    app.live_surface_width_px = 620.0;
                    assert!(!app.sidebar_auto_collapsed_for_live_surface(1100.0, 720.0));
                    assert_eq!(
                        app.workspace_rail_width_for_viewport(1100.0, 720.0),
                        crate::theme::nara_layout::SIDEBAR_WIDE_PX
                    );
                    {
                        let st = &app.live_surface_panel.read(cx).state;
                        assert!(
                            !st.dismissed
                                && st.has_live_surface_capability()
                                && st.surfaces.is_empty()
                                && st.active_surface().is_none()
                                && !st.connected,
                            "expected un-dismissed empty mirror with capability: dismissed={} cap={} surfaces={} active={:?} connected={}",
                            st.dismissed,
                            st.has_live_surface_capability(),
                            st.surfaces.len(),
                            st.active_surface_id,
                            st.connected,
                        );
                    }
                    app.right_panel.close_live_surface();
                    assert!(app.overview_open(960.0, 720.0));
                    app.overview_override = None;
                    app.sync_nara_fold(1440.0, 900.0, cx);
                    assert_eq!(app.nara_fold.tier(), NaraDesktopTier::Wide);
                    assert!(!app.right_panel.live_surface_open);
                    assert_eq!(app.active_right_panel(), ActiveRightPanel::None);
                    assert_eq!(app.nara_fold.saved_right_panel(), None);
                    assert!(app.overview_open(1440.0, 900.0));
                    assert_eq!(app.live_surface_width_px, 620.0);
                    assert_eq!(
                        app.workspace_rail_width_for_viewport(1440.0, 900.0),
                        crate::theme::nara_layout::SIDEBAR_WIDE_PX
                    );
                    app.overview_override = None;
                })
                .expect("verify 3->2->1 fold restore");

                let ls_sid = real_session_id.clone();
                let (ls_cap_status, ls_cap_body) =
                    http_json(&server_url, "GET", "/api/snapshot", &server_token, None);
                assert_eq!(ls_cap_status, 200, "snapshot={ls_cap_body}");
                let ls_caps: desk_protocol::Capabilities =
                    serde_json::from_value(ls_cap_body["capabilities"].clone())
                        .expect("decode snapshot capabilities");
                assert!(
                    matches!(
                        ls_caps
                            .items
                            .get(desk_protocol::live_surface::CAP_LIVE_SURFACE),
                        Some(desk_protocol::CapabilityState::Available)
                    ),
                    "expected live.surface available with isolated stub adb"
                );
                let (ls1_status, ls1_body) = http_json(
                    &server_url,
                    "POST",
                    &format!("/api/sessions/{ls_sid}/live-surfaces"),
                    &server_token,
                    Some(&json!({
                        "kind": "android",
                        "targetId": "emulator-5554",
                        "viewerMode": "expanded",
                        "maxFps": 10
                    })),
                );
                assert_eq!(ls1_status, 201, "create ls1={ls1_body}");
                let ls1_id = ls1_body["surfaceId"].as_str().expect("ls1 id").to_string();
                let (ls2_status, ls2_body) = http_json(
                    &server_url,
                    "POST",
                    &format!("/api/sessions/{ls_sid}/live-surfaces"),
                    &server_token,
                    Some(&json!({
                        "kind": "android",
                        "targetId": "emulator-5556",
                        "viewerMode": "expanded",
                        "maxFps": 10
                    })),
                );
                assert_eq!(ls2_status, 201, "create ls2={ls2_body}");
                let ls2_id = ls2_body["surfaceId"].as_str().expect("ls2 id").to_string();

                app.update(cx, |app, cx| {
                    app.thread_pane.update(cx, |pane, _| {
                        pane.composer.replace_text_in_range(None, "미러 초안 유지");
                    });
                    app.overview_override = Some((app.center_mode, true));
                    app.live_surface_width_px = 440.0;
                    let conn_gen = app.backend.connection_generation();
                    app.live_surface_panel.update(cx, |panel, cx| {
                        panel.set_capabilities(Some(ls_caps.clone()), cx);
                        panel.set_session(Some(ls_sid.clone()), conn_gen, cx);
                        panel.refresh_list(cx);
                    });
                })
                .expect("seed live surface panel against real server");
                let ls_list_start = Instant::now();
                loop {
                    let count = app
                        .read_with(cx, |app, cx| {
                            app.live_surface_panel.read(cx).state.surfaces.len()
                        })
                        .expect("read live surface count");
                    if count == 2 {
                        break;
                    }
                    assert!(
                        ls_list_start.elapsed() < StdDuration::from_secs(10),
                        "timed out waiting for 2 live surfaces, got {count}"
                    );
                    cx.background_executor()
                        .timer(StdDuration::from_millis(25))
                        .await;
                }

                app.update(cx, |app, cx| {
                    app.live_surface_panel.update(cx, |panel, cx| {
                        panel.expand_to_right_panel(cx);
                    });
                    app.right_panel.open_live_surface();
                })
                .expect("open live surface right panel");
                cx.update_window(window, |_, win, cx| {
                    win.resize(size(px(1440.0), px(900.0)));
                    win.draw(cx).clear();
                })
                .expect("draw wide chat mirror thread");
                let ls_conn_start = Instant::now();
                loop {
                    let connected = app
                        .read_with(cx, |app, cx| {
                            app.live_surface_panel.read(cx).state.connected
                        })
                        .expect("read live surface connected");
                    if connected {
                        break;
                    }
                    assert!(
                        ls_conn_start.elapsed() < StdDuration::from_secs(10),
                        "timed out waiting for real /ws/live-surface connection"
                    );
                    cx.background_executor()
                        .timer(StdDuration::from_millis(25))
                        .await;
                }

                let before_resize_w = app
                    .read_with(cx, |app, _| app.live_surface_width_px)
                    .expect("read width before keyboard resize");
                cx.update_window(window, |_, win, cx| {
                    let focus = app.read(cx).live_surface_resize_focus.clone();
                    focus.focus(win);
                    assert!(focus.is_focused(win), "resize handle must accept focus");
                    win.draw(cx).clear();
                    win.dispatch_keystroke(gpui::Keystroke::parse("left").expect("left key"), cx);
                    win.draw(cx).clear();
                })
                .expect("dispatch keyboard resize left");
                let after_left_w = app
                    .read_with(cx, |app, _| app.live_surface_width_px)
                    .expect("read width after left key");
                assert!(
                    after_left_w > before_resize_w,
                    "expected left arrow to widen mirror: before={before_resize_w} after={after_left_w}"
                );
                cx.update_window(window, |_, win, cx| {
                    win.dispatch_keystroke(gpui::Keystroke::parse("right").expect("right key"), cx);
                    win.draw(cx).clear();
                })
                .expect("dispatch keyboard resize right");
                let after_right_w = app
                    .read_with(cx, |app, _| app.live_surface_width_px)
                    .expect("read width after right key");
                assert_eq!(after_right_w, before_resize_w);

                use crate::features::live_surface::state::LiveSurfacePanelMode;

                app.update(cx, |app, cx| {
                    app.show_sidebar = true;
                    app.live_surface_width_px = 620.0;
                    cx.notify();
                })
                .expect("set 620px width");
                cx.update_window(window, |_, win, cx| win.draw(cx).clear())
                    .expect("draw 620px mirror baseline");

                let mirror_sid = app
                    .read_with(cx, |app, cx| {
                        let st = &app.live_surface_panel.read(cx).state;
                        assert_eq!(app.nara_fold.tier(), NaraDesktopTier::Wide);
                        assert_eq!(app.active_right_panel(), ActiveRightPanel::LiveSurface);
                        assert_eq!(st.mode, LiveSurfacePanelMode::RightPanel);
                        assert!(st.connected && !st.dismissed && app.overview_open(1440.0, 900.0));
                        assert!(app.sidebar_auto_collapsed_for_live_surface(1440.0, 900.0));
                        assert_eq!(app.workspace_rail_width_for_viewport(1440.0, 900.0), 0.0);
                        st.active_surface_id.clone().expect("active mirror id")
                    })
                    .expect("read connected mirror baseline");

                let side_w = |ov: bool| {
                    if ov { 0.0 } else { crate::theme::nara_layout::SIDEBAR_WIDE_PX }
                };
                let assert_mirror_fold = |app: &DeskApp, cx: &App, restored: bool, ov: bool| {
                    let st = &app.live_surface_panel.read(cx).state;
                    let (rp, saved) = if restored {
                        (ActiveRightPanel::LiveSurface, None)
                    } else {
                        (ActiveRightPanel::None, Some(FoldableRightPanel::LiveSurface))
                    };
                    assert_eq!(app.active_right_panel(), rp);
                    assert_eq!(app.nara_fold.saved_right_panel(), saved);
                    if restored {
                        assert_eq!(app.overview_open(1440.0, 900.0), ov);
                        assert_eq!(app.overview_override, Some((app.center_mode, ov)));
                        assert_eq!(app.sidebar_auto_collapsed_for_live_surface(1440.0, 900.0), ov);
                        assert_eq!(app.workspace_rail_width_for_viewport(1440.0, 900.0), side_w(ov));
                    } else {
                        assert!(!app.overview_open(960.0, 720.0));
                        if !ov {
                            assert_eq!(app.overview_override, Some((app.center_mode, false)));
                        }
                    }
                    assert!(!st.dismissed && st.connected);
                    assert!(!st.pending_claim_request && !st.holds_local_control_lease);
                    assert_eq!(st.active_surface_id.as_deref(), Some(mirror_sid.as_str()));
                    assert_eq!(app.live_surface_width_px, 620.0);
                    assert_eq!(app.thread_pane.read(cx).composer.text(), "미러 초안 유지");
                };

                for (label, toggle_before, ov) in [
                    ("overview-on", false, true),
                    ("overview-hidden", true, false),
                    ("overview-reopened", true, true),
                ] {
                    if toggle_before {
                        app.update(cx, |app, cx| {
                            app.toggle_overview(1440.0, 900.0, cx);
                            assert_eq!(app.overview_open(1440.0, 900.0), ov);
                            assert_eq!(app.overview_override, Some((app.center_mode, ov)));
                            assert_eq!(app.active_right_panel(), ActiveRightPanel::LiveSurface);
                            assert_eq!(
                                app.workspace_rail_width_for_viewport(1440.0, 900.0),
                                side_w(ov)
                            );
                        })
                        .expect("toggle overview with connected mirror");
                    }
                    for (w, h, tier, open, mode, restored) in [
                        (
                            960.0,
                            720.0,
                            NaraDesktopTier::Medium,
                            false,
                            LiveSurfacePanelMode::Pip,
                            false,
                        ),
                        (
                            1440.0,
                            900.0,
                            NaraDesktopTier::Wide,
                            true,
                            LiveSurfacePanelMode::RightPanel,
                            true,
                        ),
                    ] {
                        resize_window_and_draw(cx, window, w, h).await;
                        wait_until_app(cx, &app, &format!("mirror {w} ({label})"), |app, cx| {
                            let st = &app.live_surface_panel.read(cx).state;
                            app.nara_fold.tier() == tier
                                && app.right_panel.live_surface_open == open
                                && st.mode == mode
                                && (!restored || st.connected)
                        })
                        .await;
                        if restored {
                            cx.update_window(window, |_, win, cx| win.draw(cx).clear())
                                .expect("draw restored mirror");
                        }
                        app.read_with(cx, |app, cx| assert_mirror_fold(app, cx, restored, ov))
                            .expect("verify connected mirror fold state");
                    }
                }

                let prev_center_mode = app
                    .read_with(cx, |app, _| app.center_mode)
                    .expect("read center mode before non-chat roundtrip");
                let is_collapsed_pip = |app: &DeskApp, cx: &App| {
                    app.nara_fold.tier() == NaraDesktopTier::Medium
                        && !app.right_panel.live_surface_open
                        && app.live_surface_panel.read(cx).state.mode == LiveSurfacePanelMode::Pip
                };
                let is_restored_mirror = |app: &DeskApp, cx: &App| {
                    let st = &app.live_surface_panel.read(cx).state;
                    app.right_panel.live_surface_open
                        && st.mode == LiveSurfacePanelMode::RightPanel
                        && st.connected
                };
                let assert_parked_pip =
                    |app: &DeskApp, cx: &App, saved: Option<FoldableRightPanel>| {
                        let st = &app.live_surface_panel.read(cx).state;
                        assert_eq!(app.nara_fold.tier(), NaraDesktopTier::Wide);
                        assert!(!app.right_panel.live_surface_open);
                        assert_eq!(app.active_right_panel(), ActiveRightPanel::None);
                        assert_eq!(st.mode, LiveSurfacePanelMode::Pip);
                        assert_eq!(app.nara_fold.saved_right_panel(), saved);
                    };

                for (label, away_mode, deferred_race) in [
                    ("confirm-roundtrip", crate::CenterMode::Confirm, false),
                    ("schedule-roundtrip", crate::CenterMode::Schedule, false),
                    ("deferred-race", crate::CenterMode::Confirm, true),
                ] {
                    resize_window_and_draw(cx, window, 960.0, 720.0).await;
                    wait_until_app(cx, &app, &format!("collapsed before {label}"), is_collapsed_pip)
                        .await;
                    if deferred_race {
                        app.update(cx, |app, cx| {
                            app.sync_nara_fold(1440.0, 900.0, cx);
                            assert!(app.right_panel.live_surface_open);
                            app.center_mode = away_mode;
                            cx.notify();
                        })
                        .expect("leave conversation before deferred restore runs");
                        wait_until_app(cx, &app, "deferred restore cleared slot", |app, cx| {
                            !app.right_panel.live_surface_open
                                && app.live_surface_panel.read(cx).state.mode
                                    == LiveSurfacePanelMode::Pip
                        })
                        .await;
                    } else {
                        app.update(cx, |app, cx| {
                            app.center_mode = away_mode;
                            cx.notify();
                        })
                        .expect("enter non-chat mode while collapsed");
                    }
                    resize_window_and_draw(cx, window, 1440.0, 900.0).await;
                    app.read_with(cx, |app, cx| {
                        assert_parked_pip(app, cx, Some(FoldableRightPanel::LiveSurface));
                    })
                    .expect("verify mirror stays pip while away on wide");
                    app.update(cx, |app, cx| {
                        app.center_mode = prev_center_mode;
                        cx.notify();
                    })
                    .expect("return to conversation from non-chat mode");
                    cx.update_window(window, |_, win, cx| win.draw(cx).clear())
                        .expect("draw after returning to conversation");
                    wait_until_app(cx, &app, &format!("restored after {label}"), is_restored_mirror)
                        .await;
                    app.read_with(cx, |app, cx| assert_mirror_fold(app, cx, true, true))
                        .expect("verify mirror restored after away mode");
                }

                resize_window_and_draw(cx, window, 960.0, 720.0).await;
                wait_until_app(cx, &app, "mirror collapsed before cap loss", is_collapsed_pip)
                    .await;
                app.update(cx, |app, cx| {
                    app.center_mode = crate::CenterMode::Confirm;
                    cx.notify();
                })
                .expect("enter confirm before capability loss");
                resize_window_and_draw(cx, window, 1440.0, 900.0).await;
                let saved_caps = app
                    .update(cx, |app, cx| {
                        let prev = app.live_surface_panel.update(cx, |panel, _| {
                            panel.state.capabilities.take()
                        });
                        app.sync_nara_fold(1440.0, 900.0, cx);
                        assert_eq!(app.nara_fold.saved_right_panel(), None);
                        assert_eq!(
                            app.saved_fold_overview_override,
                            Some((prev_center_mode, true))
                        );
                        app.live_surface_panel.update(cx, |panel, _| {
                            panel.state.capabilities = prev.clone();
                        });
                        app.center_mode = prev_center_mode;
                        cx.notify();
                        prev
                    })
                    .expect("drop capability while parked in confirm");
                assert!(saved_caps.is_some());
                cx.update_window(window, |_, win, cx| win.draw(cx).clear())
                    .expect("draw after returning without ghost restore");
                app.read_with(cx, |app, cx| {
                    assert_parked_pip(app, cx, None);
                    assert_eq!(app.overview_override, Some((prev_center_mode, true)));
                    assert!(app.overview_open(1440.0, 900.0));
                    assert_eq!(app.thread_pane.read(cx).composer.text(), "미러 초안 유지");
                })
                .expect("verify no ghost restore and thread state preserved after cap loss");
                app.update(cx, |app, cx| {
                    app.live_surface_panel.update(cx, |panel, cx| {
                        panel.expand_to_right_panel(cx);
                    });
                })
                .expect("reopen mirror for dismiss check");
                wait_until_app(cx, &app, "mirror reopened before dismiss", is_restored_mirror)
                    .await;

                resize_window_and_draw(cx, window, 960.0, 720.0).await;
                wait_until_app(cx, &app, "mirror collapsed before dismiss", |app, cx| {
                    app.nara_fold.tier() == NaraDesktopTier::Medium
                        && !app.right_panel.live_surface_open
                        && app.live_surface_panel.read(cx).state.mode == LiveSurfacePanelMode::Pip
                })
                .await;
                app.update(cx, |app, cx| {
                    assert_eq!(
                        app.nara_fold.saved_right_panel(),
                        Some(FoldableRightPanel::LiveSurface)
                    );
                    app.live_surface_panel.update(cx, |panel, cx| {
                        panel.request_delete_confirmation(cx);
                        assert!(panel.state.confirm_delete_matches_active());
                        panel.dismiss(cx);
                    });
                    app.right_panel.close_live_surface();
                })
                .expect("dismiss live surface via X while collapsed");
                resize_window_and_draw(cx, window, 1440.0, 900.0).await;
                wait_until_app(cx, &app, "wide after dismissed mirror", |app, _| {
                    app.nara_fold.tier() == NaraDesktopTier::Wide
                })
                .await;
                let (after_x_status, after_x_body) = http_json(
                    &server_url,
                    "GET",
                    &format!("/api/sessions/{ls_sid}/live-surfaces"),
                    &server_token,
                    None,
                );
                assert_eq!(after_x_status, 200, "list after X={after_x_body}");
                assert_eq!(
                    after_x_body["surfaces"].as_array().map(|a| a.len()),
                    Some(2),
                    "X must keep both server surfaces alive: {after_x_body}"
                );
                app.read_with(cx, |app, cx| {
                    let st = &app.live_surface_panel.read(cx).state;
                    assert!(!app.right_panel.live_surface_open);
                    assert_eq!(app.active_right_panel(), ActiveRightPanel::None);
                    assert_eq!(app.nara_fold.saved_right_panel(), None);
                    assert!(st.dismissed && st.mode == LiveSurfacePanelMode::Hidden);
                    assert!(
                        !st.connected && !st.holds_local_control_lease && !st.pending_claim_request
                    );
                    assert!(st.confirm_delete_surface_id.is_none() && st.text_notice.is_none());
                    assert_eq!(app.overview_override, Some((app.center_mode, true)));
                    assert!(app.overview_open(1440.0, 900.0));
                    assert_eq!(app.thread_pane.read(cx).composer.text(), "미러 초안 유지");
                })
                .expect("verify state preserved after X");

                let deleted_id = app
                    .read_with(cx, |app, cx| {
                        app.live_surface_panel
                            .read(cx)
                            .state
                            .active_surface_id
                            .clone()
                    })
                    .expect("read active surface id before delete")
                    .expect("active surface id must exist");
                assert!(
                    deleted_id == ls1_id || deleted_id == ls2_id,
                    "unexpected active surface id: {deleted_id}"
                );
                let expected_kept_id = if deleted_id == ls1_id {
                    ls2_id.clone()
                } else {
                    ls1_id.clone()
                };
                let upstream_addr = server_url
                    .strip_prefix("http://")
                    .expect("http:// server_url")
                    .to_string();
                let order_gate = LiveSurfaceOrderGate::start(upstream_addr);
                let gated_config = DeskConfig::new(order_gate.url.clone(), server_token.clone())
                    .expect("gated desk config");
                let gated_client = DeskClient::new(gated_config).expect("gated desk client");
                let gated_slot = Arc::new(Mutex::new(Some(gated_client)));
                let (panel_updated_tx, panel_updated_rx) = async_channel::unbounded();
                let panel_obs = app
                    .update(cx, |app, cx| {
                        let tx = panel_updated_tx.clone();
                        let obs = cx.observe(&app.live_surface_panel, move |_, _, _| {
                            let _ = tx.try_send(());
                        });
                        app.live_surface_panel.update(cx, |panel, cx| {
                            panel.set_backend_context(gated_slot, Arc::clone(&runtime));
                            panel.expand_to_right_panel(cx);
                        });
                        obs
                    })
                    .expect("connect live surface panel through order gate");
                let ls_reconn_start = Instant::now();
                loop {
                    let ready = app
                        .read_with(cx, |app, cx| {
                            app.live_surface_panel.read(cx).state.connected
                                && app.right_panel.live_surface_open
                        })
                        .expect("read live surface connected via gate");
                    if ready {
                        break;
                    }
                    assert!(
                        ls_reconn_start.elapsed() < StdDuration::from_secs(10),
                        "timed out waiting for gated /ws/live-surface connection"
                    );
                    cx.background_executor()
                        .timer(StdDuration::from_millis(25))
                        .await;
                }
                app.update(cx, |app, cx| {
                    app.live_surface_panel.update(cx, |panel, _| {
                        panel.state.expand_to_right_panel();
                        assert_eq!(
                            panel.state.mode,
                            crate::features::live_surface::state::LiveSurfacePanelMode::RightPanel
                        );
                    });
                })
                .expect("ensure right panel mode before delete");
                order_gate.arm_delete_hold();
                app.update(cx, |app, cx| {
                    app.live_surface_panel.update(cx, |panel, cx| {
                        panel.request_delete_confirmation(cx);
                        assert!(panel.state.confirm_delete_matches_active());
                        panel.delete_active_surface(cx);
                    });
                })
                .expect("confirm and delete active surface");
                order_gate
                    .delete_held_rx
                    .recv()
                    .await
                    .expect("real DELETE response held at gate");
                while panel_updated_rx.try_recv().is_ok() {}
                app.update(cx, |app, cx| {
                    app.live_surface_panel.update(cx, |panel, cx| {
                        panel.refresh_list(cx);
                    });
                })
                .expect("trigger real refresh_list while DELETE is in flight");
                order_gate
                    .list_forwarded_rx
                    .recv()
                    .await
                    .expect("real GET list without deleted surface forwarded");
                panel_updated_rx
                    .recv()
                    .await
                    .expect("panel processed real list response");
                app.read_with(cx, |app, cx| {
                    let panel = app.live_surface_panel.read(cx);
                    assert_eq!(
                        panel.state.active_surface_id.as_deref(),
                        Some(deleted_id.as_str()),
                        "in-flight DELETE must not let faster list remove active surface"
                    );
                    assert_eq!(
                        panel.state.surfaces.len(),
                        2,
                        "both surfaces must stay present until DELETE responds"
                    );
                    assert!(
                        panel.state.surfaces.iter().any(|s| s.surface_id == deleted_id)
                            && panel
                                .state
                                .surfaces
                                .iter()
                                .any(|s| s.surface_id == expected_kept_id)
                    );
                    assert_eq!(
                        panel.state.mode,
                        crate::features::live_surface::state::LiveSurfacePanelMode::RightPanel
                    );
                    assert!(panel.state.connected);
                })
                .expect("verify active surface preserved during faster list refresh");
                order_gate.release();
                let ls_del_start = Instant::now();
                loop {
                    let remaining = app
                        .read_with(cx, |app, cx| {
                            app.live_surface_panel.read(cx).state.surfaces.len()
                        })
                        .expect("read remaining surfaces");
                    if remaining == 1 {
                        break;
                    }
                    assert!(
                        ls_del_start.elapsed() < StdDuration::from_secs(10),
                        "timed out waiting for active surface deletion, remaining={remaining}"
                    );
                    panel_updated_rx
                        .recv()
                        .await
                        .expect("panel update after DELETE release");
                }
                app.read_with(cx, |app, cx| {
                    let panel = app.live_surface_panel.read(cx);
                    assert_eq!(
                        panel.state.active_surface_id.as_deref(),
                        Some(expected_kept_id.as_str())
                    );
                })
                .expect("verify kept surface selected after DELETE release");
                drop(panel_obs);
                drop(order_gate);
                let (after_del_status, after_del_body) = http_json(
                    &server_url,
                    "GET",
                    &format!("/api/sessions/{ls_sid}/live-surfaces"),
                    &server_token,
                    None,
                );
                assert_eq!(after_del_status, 200, "list after del={after_del_body}");
                let remaining_arr = after_del_body["surfaces"].as_array().expect("surfaces arr");
                assert_eq!(remaining_arr.len(), 1);
                assert_eq!(
                    remaining_arr[0]["surfaceId"].as_str(),
                    Some(expected_kept_id.as_str())
                );
                let (clean_status, _) = http_json(
                    &server_url,
                    "DELETE",
                    &format!("/api/live-surfaces/{expected_kept_id}"),
                    &server_token,
                    None,
                );
                assert_eq!(clean_status, 200);
                app.update(cx, |app, cx| {
                    let conn_gen = app.backend.connection_generation();
                    app.live_surface_panel.update(cx, |panel, cx| {
                        panel.dismiss(cx);
                        panel.set_session(None, conn_gen, cx);
                    });
                    app.right_panel.close_live_surface();
                    app.live_surface_width_px = crate::media_preview::LIVE_SURFACE_DEFAULT_WIDTH_PX;
                    app.overview_override = None;
                    app.show_sidebar = true;
                    app.thread_pane.update(cx, |pane, _| {
                        pane.composer.clear();
                    });
                    cx.notify();
                })
                .expect("clean up live surface panel state");
                cx.update_window(window, |_, win, cx| {
                    win.draw(cx).clear();
                })
                .expect("redraw after live surface cleanup");

                let sid_for_ui = real_session_id.clone();
                let url_for_ui = server_url.clone();
                let token_for_ui = server_token.clone();
                let mut sent_text_to_verify = String::new();
                app.update(cx, |app, cx| {
                    app.thread_pane.update(cx, |pane, cx| {
                        pane.session_id = Some(sid_for_ui.clone());
                        pane.displayed_session_id = Some(sid_for_ui.clone());
                        pane.set_items(
                            sid_for_ui.clone(),
                            vec![sample_a2ui_express_item(&sid_for_ui, "msg-w3")],
                        );
                        let payload = pane
                            .question_dock
                            .active_payload
                            .clone()
                            .expect("a2ui express payload docked");
                        let hidden = pane.question_dock.hidden_inline_keys();
                        assert!(should_hide_inline_a2ui_block(
                            &hidden,
                            "msg-w3",
                            "msg-w3:a2ui:0"
                        ));
                        assert!(!should_hide_inline_a2ui_block(
                            &hidden,
                            "msg-w3",
                            "msg-w3:a2ui:1"
                        ));

                        let key = payload.key.clone();
                        pane.composer.replace_text_in_range(None, "10개");
                        pane.question_dock
                            .sync_free_text(pane.composer.text(), QuestionDockEditLock::Open);
                        assert_eq!(pane.composer.text(), "10개");
                        assert!(pane.question_dock.draft_for(&key).selected_ids("order").is_empty());
                        assert!(!pane.question_dock.try_numeric_shortcut(
                            "1",
                            true,
                            false,
                            false,
                            false,
                            QuestionDockEditLock::Open,
                        ));
                        assert!(pane.question_dock.draft_for(&key).selected_ids("order").is_empty());
                        pane.composer.clear();
                        pane.question_dock
                            .sync_free_text("", QuestionDockEditLock::Open);

                        let draft = pane.question_dock.draft_mut(&key);
                        assert!(
                            toggle_option(
                                draft,
                                &payload.questions[0],
                                "web",
                                QuestionDockEditLock::Open,
                            )
                            .is_ok()
                        );
                        let (step1, _) = pane
                            .question_dock
                            .advance_or_submit("", QuestionDockEditLock::Open);
                        assert_eq!(step1, QuestionDockAction::Advanced(1));

                        let draft = pane.question_dock.draft_mut(&key);
                        assert!(
                            toggle_option(
                                draft,
                                &payload.questions[1],
                                "chat",
                                QuestionDockEditLock::Open,
                            )
                            .is_ok()
                        );
                        let (submit_action, _) = pane
                            .question_dock
                            .advance_or_submit("", QuestionDockEditLock::Open);
                        let crate::ui_components::nara::QuestionDockAction::Submit(
                            crate::ui_components::nara::QuestionDockSubmitPayload::Messages {
                                text,
                            },
                        ) = submit_action
                        else {
                            panic!("expected A2UI Messages submit payload, got {submit_action:?}");
                        };
                        sent_text_to_verify = text;
                        pane.question_dock.begin_a2ui_submit(
                            &sid_for_ui,
                            "msg-w3",
                            "msg-w3:a2ui:0",
                            sent_text_to_verify.clone(),
                            payload.clone(),
                        );
                        let (handled, _) = pane.question_dock.finish_a2ui_submit(
                            &sent_text_to_verify,
                            true,
                            Some("전송 실패".to_string()),
                        );
                        assert!(handled);
                        assert!(pane.question_dock.active_payload.is_some());
                        assert!(!pane.question_dock.submitted_a2ui_keys.contains(&(
                            "msg-w3".to_string(),
                            "msg-w3:a2ui:0".to_string(),
                        )));
                        pane.question_dock.begin_a2ui_submit(
                            &sid_for_ui,
                            "msg-w3",
                            "msg-w3:a2ui:0",
                            sent_text_to_verify.clone(),
                            payload,
                        );
                        let (committed, _) = pane.question_dock.finish_a2ui_submit(
                            &sent_text_to_verify,
                            false,
                            None,
                        );
                        assert!(committed);
                        let hidden_after = pane.question_dock.hidden_inline_keys();
                        assert!(should_hide_inline_a2ui_block(
                            &hidden_after,
                            "msg-w3",
                            "msg-w3:a2ui:0"
                        ));
                        assert!(!should_hide_inline_a2ui_block(
                            &hidden_after,
                            "msg-w3",
                            "msg-w3:a2ui:1"
                        ));
                        cx.notify();
                    });
                })
                .expect("verify docked a2ui express flow");

                let (msg_st, msg_resp) = http_json(
                    &url_for_ui,
                    "POST",
                    &format!("/api/sessions/{sid_for_ui}/messages"),
                    &token_for_ui,
                    Some(&json!({ "text": sent_text_to_verify })),
                );
                assert!(
                    matches!(msg_st, 200 | 201 | 202),
                    "POST /api/sessions/{sid_for_ui}/messages HTTP {msg_st}: {msg_resp}"
                );

                let (resp_st, resp_body) = http_json(
                    &url_for_ui,
                    "POST",
                    &format!("/api/sessions/{sid_for_ui}/respond"),
                    &token_for_ui,
                    Some(&json!({
                        "requestId": "req-missing-w3",
                        "response": { "kind": "answer", "answers": { "q1": ["a"] } }
                    })),
                );
                assert_eq!(
                    resp_st, 404,
                    "expected 404 request_not_found for missing respond request, got {resp_st}: {resp_body}"
                );
                assert_eq!(resp_body["error"]["code"], "request_not_found");

                app.update(cx, |app, cx| {
                    app.thread_pane.update(cx, |pane, cx| {
                        pane.items.clear();
                        let meta = crate::session_question_card::SessionQuestionMeta {
                            inbox_id: "inb-w3".to_string(),
                            session_id: sid_for_ui.clone(),
                            request_id: "req-409-w3".to_string(),
                            item_id: "item-w3".to_string(),
                            title: "질문".to_string(),
                            body: String::new(),
                            questions: vec![desk_protocol::UserQuestionPrompt {
                                id: "q1".to_string(),
                                header: Some("선택".to_string()),
                                question: "선택해 주세요".to_string(),
                                multi_select: false,
                                allow_free_text: true,
                                options: vec![desk_protocol::UserQuestionOption {
                                    id: "a".to_string(),
                                    label: "A".to_string(),
                                    description: None,
                                }],
                            }],
                        };
                        pane.set_respond_question_dock(Some(meta.clone()), true, false, false, None, None);
                        assert!(pane.question_dock.active_payload.is_some());
                        let settled_err = crate::session_question_card::SessionQuestionRespondError::from_desk_error(
                            &desk_protocol::DeskError::HttpStatus {
                                status: 409,
                                message: r#"{"error":{"code":"request_already_settled"}}"#.to_string(),
                            },
                        );
                        pane.finish_question_dock_respond(&sid_for_ui, "req-409-w3", &Err(settled_err));
                        assert!(pane.question_dock.active_payload.is_none());
                        assert!(pane.question_dock.is_respond_settled(&sid_for_ui, "req-409-w3"));
                        assert!(pane.question_dock.should_show_closed_notice(Some(&sid_for_ui)));
                        pane.set_respond_question_dock(Some(meta), true, false, false, None, None);
                        assert!(pane.question_dock.active_payload.is_none());

                        let stop_meta = crate::session_question_card::SessionQuestionMeta {
                            inbox_id: "inb-stop".to_string(),
                            session_id: sid_for_ui.clone(),
                            request_id: "req-stop-w3".to_string(),
                            item_id: "item-stop".to_string(),
                            title: "질문".to_string(),
                            body: String::new(),
                            questions: vec![desk_protocol::UserQuestionPrompt {
                                id: "q1".to_string(),
                                header: Some("선택".to_string()),
                                question: "중단 테스트".to_string(),
                                multi_select: false,
                                allow_free_text: true,
                                options: vec![desk_protocol::UserQuestionOption {
                                    id: "a".to_string(),
                                    label: "A".to_string(),
                                    description: None,
                                }],
                            }],
                        };
                        pane.set_respond_question_dock(Some(stop_meta.clone()), true, false, false, None, None);
                        assert!(pane.question_dock.active_payload.is_some());
                        pane.mark_question_dock_closed_for_session(&sid_for_ui);
                        assert!(pane.question_dock.is_respond_settled(&sid_for_ui, "req-stop-w3"));
                        assert!(pane.question_dock.should_show_closed_notice(Some(&sid_for_ui)));
                        pane.set_respond_question_dock(Some(stop_meta), true, false, false, None, None);
                        assert!(pane.question_dock.active_payload.is_none());
                        cx.notify();
                    });
                })
                .expect("verify 409 settled and stop prevent resurrection");

                let (ws_state_rx, mut ws_notice_rx) = app
                    .read_with(cx, |app, _| {
                        let slot = app.backend.shared_realtime_slot();
                        let guard = slot.lock().expect("realtime slot");
                        let handle = guard.as_ref().expect("active realtime handle");
                        (handle.state(), handle.subscribe_notices())
                    })
                    .expect("subscribe realtime handle");
                let seq_before_pin = ws_state_rx.borrow().last_seq;
                let proto_before_pin = ws_state_rx
                    .borrow()
                    .snapshot
                    .as_ref()
                    .and_then(|snap| snap.sessions.iter().find(|s| s.id == sid_for_ui))
                    .and_then(|s| s.pinned_at.clone());
                assert!(
                    proto_before_pin.is_none(),
                    "expected unpinned session in protocol state before pin, got {proto_before_pin:?}"
                );

                let pinned_session = rt_pin
                    .block_on(client_pin.set_session_pinned(&sid_for_ui, true))
                    .expect("DeskClient::set_session_pinned(true)");
                let pinned_at_val = pinned_session
                    .pinned_at
                    .clone()
                    .expect("pinned_at returned from server");
                let mut saw_pin_ws_events = false;
                let pin_wait_start = Instant::now();
                loop {
                    while let Ok(notice) = ws_notice_rx.try_recv() {
                        if let desk_protocol::RealtimeNotice::EventsApplied { last_seq, count } =
                            notice
                            && last_seq > seq_before_pin
                            && count > 0
                        {
                            saw_pin_ws_events = true;
                        }
                    }
                    let proto_pinned = {
                        let state = ws_state_rx.borrow();
                        (
                            state.last_seq,
                            state
                                .snapshot
                                .as_ref()
                                .and_then(|snap| snap.sessions.iter().find(|s| s.id == sid_for_ui))
                                .and_then(|s| s.pinned_at.clone()),
                        )
                    };
                    let propagated = app
                        .read_with(cx, |app, cx| {
                            app.task_pane
                                .read(cx)
                                .sessions
                                .iter()
                                .find(|s| s.id == sid_for_ui)
                                .and_then(|s| s.pinned_at.clone())
                        })
                        .expect("read task_pane pinned_at");
                    if saw_pin_ws_events
                        && proto_pinned.0 > seq_before_pin
                        && proto_pinned.1.as_deref() == Some(pinned_at_val.as_str())
                        && propagated.as_deref() == Some(pinned_at_val.as_str())
                    {
                        break;
                    }
                    assert!(
                        pin_wait_start.elapsed() < StdDuration::from_secs(10),
                        "timed out waiting for WS session.updated pin propagation (ws_notice={saw_pin_ws_events}, proto={proto_pinned:?}, ui={propagated:?}, seq_before={seq_before_pin}, expected={pinned_at_val})"
                    );
                    cx.background_executor()
                        .timer(StdDuration::from_millis(50))
                        .await;
                }

                let pin_probe: crate::bots_pane::LayoutProbe =
                    Arc::new(Mutex::new(std::collections::BTreeMap::new()));
                app.update(cx, |app, cx| {
                    app.task_pane.update(cx, |pane, cx| {
                        pane.layout_probe = Some(Arc::clone(&pin_probe));
                        cx.notify();
                    });
                    cx.notify();
                })
                .expect("attach pinned label probe");
                for _ in 0..2 {
                    window
                        .update(cx, |_, w, cx| {
                            let _ = w.draw(cx);
                        })
                        .expect("draw pinned sidebar");
                }
                let pinned_title_w = pin_probe
                    .lock()
                    .expect("pin_probe")
                    .get("sidebar-pinned-0-title")
                    .map(|b| f32::from(b.size.width))
                    .unwrap_or(0.0);
                assert!(
                    pinned_title_w > 40.0,
                    "real-server pinned row title collapsed to w={pinned_title_w:.1}"
                );
                app.read_with(cx, |app, cx| {
                    let tp = app.task_pane.read(cx);
                    let entry_matches = tp
                        .filtered_entries()
                        .iter()
                        .filter(|e| matches!(e, crate::task_pane::TaskEntry::Session(s) if s.id == sid_for_ui))
                        .count();
                    assert_eq!(
                        entry_matches, 1,
                        "expected pinned session {sid_for_ui} to appear once in sidebar entries, got {entry_matches}"
                    );
                })
                .expect("verify no duplicate pinned sidebar entry");
                app.update(cx, |app, cx| {
                    app.task_pane.update(cx, |pane, _| {
                        pane.layout_probe = None;
                    });
                    cx.notify();
                })
                .expect("detach pinned label probe");

                let thread_probe: crate::bots_pane::LayoutProbe =
                    Arc::new(Mutex::new(std::collections::BTreeMap::new()));
                app.update(cx, |app, cx| {
                    app.thread_pane.update(cx, |pane, cx| {
                        pane.layout_probe = Some(Arc::clone(&thread_probe));
                        pane.session_id = Some(sid_for_ui.clone());
                        pane.displayed_session_id = Some(sid_for_ui.clone());
                        pane.session_status = "idle".to_string();
                        pane.queued_messages.clear();
                        pane.set_items(
                            sid_for_ui.clone(),
                            vec![
                                ThreadItemView {
                                    id: "w3-pin-u1".into(),
                                    badge: "나".into(),
                                    role_kind: ThreadRoleKind::User,
                                    body: "짧은 질문".into(),
                                    meta: None,
                                    error_summary: None,
                                    file_evidence: None,
                                    genui_blocks: None,
                                },
                                ThreadItemView {
                                    id: "w3-pin-a1".into(),
                                    badge: "에이전트".into(),
                                    role_kind: ThreadRoleKind::Assistant,
                                    body: "짧은 답변입니다.".into(),
                                    meta: None,
                                    error_summary: None,
                                    file_evidence: None,
                                    genui_blocks: None,
                                },
                            ],
                        );
                        pane.pending_approvals = vec![crate::inbox_pane::InboxItemView {
                            id: "w3-pin-appr".into(),
                            kind: "approval".into(),
                            status: "open".into(),
                            priority: "normal".into(),
                            title: "승인".into(),
                            body: "실행 승인".into(),
                            project_id: Some(project_id_for_pin.clone()),
                            session_id: Some(sid_for_ui.clone()),
                            request_id: Some("w3-pin-req".into()),
                            is_factory_paused: false,
                        }];
                        cx.notify();
                    });
                    cx.notify();
                })
                .expect("attach pinned thread fade probe");
                for _ in 0..3 {
                    window
                        .update(cx, |_, w, cx| {
                            let _ = w.draw(cx);
                        })
                        .expect("draw pinned session thread");
                }
                {
                    let map = thread_probe.lock().expect("thread_probe");
                    assert!(
                        map.contains_key("thread-list"),
                        "expected thread-list to render in real pinned session"
                    );
                    assert!(
                        !map.contains_key("thread-top-fade"),
                        "unscrolled short real pinned session unexpectedly rendered thread-top-fade"
                    );
                }

                let (orig_host_resources, orig_host_menu_open) = app
                    .read_with(cx, |app, _| {
                        (
                            app.surface_state.host_resources.clone(),
                            app.surface_state.host_alert_menu_open,
                        )
                    })
                    .expect("save host resources state");
                let host_cases = vec![
                    (
                        "cpu-collapsed",
                        1440.0_f32,
                        false,
                        crate::ui_components::nara::HostResourcesSnapshot {
                            host_name: Some("작업실".to_string()),
                            cpu_busy_ratio: Some(0.94),
                            overloaded: true,
                            pressure_kind: Some(crate::ui_components::nara::HostPressureKind::Cpu),
                            memory_total_bytes: None,
                            memory_used_bytes: None,
                            disk_free_bytes: None,
                            disk_low: false,
                            waiting_tasks_count: Some(2),
                        },
                        true,
                        false,
                        Some(46.0_f32),
                        false,
                    ),
                    (
                        "cpu-expanded",
                        1440.0_f32,
                        true,
                        crate::ui_components::nara::HostResourcesSnapshot {
                            host_name: Some("작업실".to_string()),
                            cpu_busy_ratio: Some(0.94),
                            overloaded: true,
                            pressure_kind: Some(crate::ui_components::nara::HostPressureKind::Cpu),
                            memory_total_bytes: None,
                            memory_used_bytes: None,
                            disk_free_bytes: None,
                            disk_low: false,
                            waiting_tasks_count: Some(2),
                        },
                        true,
                        true,
                        None,
                        false,
                    ),
                    (
                        "disk-collapsed",
                        1440.0_f32,
                        false,
                        crate::ui_components::nara::HostResourcesSnapshot {
                            host_name: Some("작업실".to_string()),
                            cpu_busy_ratio: None,
                            overloaded: false,
                            pressure_kind: Some(crate::ui_components::nara::HostPressureKind::Disk),
                            memory_total_bytes: None,
                            memory_used_bytes: None,
                            disk_free_bytes: Some(4_200_000_000),
                            disk_low: true,
                            waiting_tasks_count: None,
                        },
                        true,
                        false,
                        Some(46.0_f32),
                        false,
                    ),
                    (
                        "cpu-disk-collapsed",
                        1440.0_f32,
                        false,
                        crate::ui_components::nara::HostResourcesSnapshot {
                            host_name: Some("작업실".to_string()),
                            cpu_busy_ratio: Some(0.94),
                            overloaded: true,
                            pressure_kind: Some(crate::ui_components::nara::HostPressureKind::Cpu),
                            memory_total_bytes: None,
                            memory_used_bytes: None,
                            disk_free_bytes: Some(4_200_000_000),
                            disk_low: true,
                            waiting_tasks_count: Some(2),
                        },
                        true,
                        false,
                        Some(46.0_f32),
                        false,
                    ),
                    (
                        "cpu-disk-expanded",
                        1440.0_f32,
                        true,
                        crate::ui_components::nara::HostResourcesSnapshot {
                            host_name: Some("작업실".to_string()),
                            cpu_busy_ratio: Some(0.94),
                            overloaded: true,
                            pressure_kind: Some(crate::ui_components::nara::HostPressureKind::Cpu),
                            memory_total_bytes: None,
                            memory_used_bytes: None,
                            disk_free_bytes: Some(4_200_000_000),
                            disk_low: true,
                            waiting_tasks_count: Some(2),
                        },
                        true,
                        true,
                        None,
                        false,
                    ),
                    (
                        "memory-collapsed",
                        1440.0_f32,
                        false,
                        crate::ui_components::nara::HostResourcesSnapshot {
                            host_name: Some("작업실".to_string()),
                            cpu_busy_ratio: None,
                            overloaded: false,
                            pressure_kind: Some(
                                crate::ui_components::nara::HostPressureKind::Memory,
                            ),
                            memory_total_bytes: Some(32 * 1024_u64.pow(3)),
                            memory_used_bytes: Some(30 * 1024_u64.pow(3)),
                            disk_free_bytes: None,
                            disk_low: false,
                            waiting_tasks_count: None,
                        },
                        true,
                        false,
                        Some(46.0_f32),
                        false,
                    ),
                ];
                for (
                    case_name,
                    win_w,
                    menu_open,
                    snap,
                    expect_action,
                    expect_expanded,
                    max_banner_h,
                    allow_narrow_fade,
                ) in host_cases
                {
                    let notice = app
                        .update(cx, |app, cx| {
                            let dev = app.host_alert_device_id();
                            let now_ms = chrono::Utc::now().timestamp_millis();
                            app.surface_state.set_host_resources(&dev, Some(snap), now_ms);
                            app.surface_state.host_alert_menu_open = menu_open;
                            cx.notify();
                            app.surface_state
                                .visible_host_resource_notice(&dev, now_ms)
                                .expect("injected host resource notice must be visible")
                        })
                        .expect("inject host resources");
                    if case_name == "disk-collapsed" {
                        assert!(
                            notice.metrics.contains("남은 공간 4.2 GB")
                                && notice.metrics.contains("빌드가 멈출 수 있어요"),
                            "disk collapsed notice must keep consequence copy, got {:?}",
                            notice.metrics
                        );
                        assert!(notice.can_free_disk && !notice.can_snooze);
                    }
                    if case_name.starts_with("cpu-disk-") {
                        assert!(
                            notice.metrics.contains("남은 공간 4.2 GB")
                                && notice.metrics.contains("CPU 94%")
                                && notice.metrics.contains("대기 2"),
                            "{case_name}: multi-warning metrics lost data: {:?}",
                            notice.metrics
                        );
                        assert!(notice.reason.is_some() && !notice.can_snooze);
                    }
                    thread_probe.lock().expect("thread_probe").clear();
                    for _ in 0..3 {
                        window
                            .update(cx, |_, w, cx| {
                                let _ = w.draw(cx);
                            })
                            .expect("draw injected host notice");
                    }
                    let map = thread_probe.lock().expect("thread_probe");
                    let banner_b = *map
                        .get("host-notice-banner")
                        .unwrap_or_else(|| panic!("{case_name}: missing host-notice-banner"));
                    let action_b = map.get("host-notice-action").copied();
                    let expanded_b = map.get("host-notice-expanded").copied();
                    let list_b = map.get("thread-list").copied();
                    let has_fade = map.contains_key("thread-top-fade");
                    println!(
                        "[host_notice:{case_name}] win_w={win_w:.0} banner=({:.1}..{:.1} w={:.1} h={:.1}) action={:?} expanded={:?} list_h={:.1} top_fade={has_fade}",
                        f32::from(banner_b.origin.x),
                        f32::from(banner_b.origin.x + banner_b.size.width),
                        f32::from(banner_b.size.width),
                        f32::from(banner_b.size.height),
                        action_b.map(|b| (
                            f32::from(b.origin.x),
                            f32::from(b.origin.x + b.size.width),
                            f32::from(b.size.height),
                        )),
                        expanded_b.map(|b| (
                            f32::from(b.origin.y),
                            f32::from(b.origin.y + b.size.height),
                            f32::from(b.size.height),
                        )),
                        list_b.map(|b| f32::from(b.size.height)).unwrap_or(0.0),
                    );
                    assert!(
                        f32::from(banner_b.origin.x) >= -1.0
                            && f32::from(banner_b.origin.x + banner_b.size.width) <= win_w + 1.0,
                        "{case_name}: host-notice-banner overflowed window width {win_w}: {banner_b:?}"
                    );
                    if let Some(max_h) = max_banner_h {
                        assert!(
                            f32::from(banner_b.size.height) <= max_h,
                            "{case_name}: collapsed host-notice-banner exceeded {max_h:.1}px: {banner_b:?}"
                        );
                    }
                    assert_eq!(
                        action_b.is_some(),
                        expect_action,
                        "{case_name}: unexpected host-notice-action presence"
                    );
                    if let Some(ab) = action_b {
                        assert!(
                            f32::from(ab.origin.x) >= f32::from(banner_b.origin.x) - 1.0
                                && f32::from(ab.origin.x + ab.size.width)
                                    <= f32::from(banner_b.origin.x + banner_b.size.width) + 1.0
                                && f32::from(ab.origin.y + ab.size.height)
                                    <= f32::from(banner_b.origin.y + banner_b.size.height) + 1.0,
                            "{case_name}: action clipped outside banner (banner={banner_b:?}, action={ab:?})"
                        );
                    }
                    assert_eq!(
                        expanded_b.is_some(),
                        expect_expanded,
                        "{case_name}: unexpected host-notice-expanded presence"
                    );
                    if let Some(eb) = expanded_b {
                        assert!(
                            f32::from(eb.origin.y + eb.size.height)
                                <= f32::from(banner_b.origin.y + banner_b.size.height) + 1.0,
                            "{case_name}: expanded clipped outside banner (banner={banner_b:?}, expanded={eb:?})"
                        );
                    }
                    if !allow_narrow_fade {
                        assert!(
                            list_b.is_some(),
                            "{case_name}: expected thread-list to render"
                        );
                        assert!(
                            !has_fade,
                            "{case_name}: unscrolled short pinned session unexpectedly rendered thread-top-fade (list={list_b:?}, banner={banner_b:?})"
                        );
                    }
                }
                {
                    let live_w = DeskApp::resolve_host_notice_center_width(
                        1180.0 - 240.0,
                        1180.0,
                        NaraDesktopTier::Wide,
                        false,
                        false,
                        true,
                        false,
                    );
                    assert!(
                        (live_w - 500.0).abs() < 0.5 && DeskApp::is_host_notice_bar_compact(live_w),
                        "expected 1180/240/440 live/image drawer center=500 compact=true, got {live_w}"
                    );
                    let diff_w = DeskApp::resolve_host_notice_center_width(
                        1180.0 - 260.0,
                        1180.0,
                        NaraDesktopTier::Wide,
                        false,
                        true,
                        false,
                        false,
                    );
                    assert!(
                        (diff_w - 540.0).abs() < 0.5 && DeskApp::is_host_notice_bar_compact(diff_w),
                        "expected 1180/260/380 diff drawer center=540 compact=true, got {diff_w}"
                    );
                    let wf_w = DeskApp::resolve_host_notice_center_width(
                        1180.0 - 240.0,
                        1180.0,
                        NaraDesktopTier::Wide,
                        true,
                        false,
                        false,
                        false,
                    );
                    assert!(
                        (wf_w - 652.0).abs() < 0.5 && DeskApp::is_host_notice_bar_compact(wf_w),
                        "expected 1180/240/288 workflow drawer center=652 compact=true, got {wf_w}"
                    );
                    let wide_ov_w = DeskApp::resolve_host_notice_center_width(
                        1440.0 - 240.0,
                        1440.0,
                        NaraDesktopTier::Wide,
                        false,
                        false,
                        false,
                        true,
                    );
                    assert!(
                        wide_ov_w > 728.0 && !DeskApp::is_host_notice_bar_compact(wide_ov_w),
                        "expected 1440/240/overview side non-compact, got {wide_ov_w}"
                    );
                    let medium_w = DeskApp::resolve_host_notice_center_width(
                        960.0 - 240.0,
                        960.0,
                        NaraDesktopTier::Medium,
                        false,
                        true,
                        false,
                        false,
                    );
                    assert!(
                        (medium_w - 720.0).abs() < 0.5
                            && DeskApp::is_host_notice_bar_compact(medium_w),
                        "expected Medium overlay drawer not subtracted from center=720, got {medium_w}"
                    );

                    let orig_diff_open = app
                        .read_with(cx, |app, _| app.right_panel.diff_open)
                        .expect("read orig diff_open");
                    app.update(cx, |app, cx| {
                        let dev = app.host_alert_device_id();
                        let now_ms = chrono::Utc::now().timestamp_millis();
                        app.right_panel.set_diff_open(true);
                        app.surface_state.set_host_resources(
                            &dev,
                            Some(crate::ui_components::nara::HostResourcesSnapshot {
                                host_name: Some(
                                    "very-long-development-workstation-hostname-01".to_string(),
                                ),
                                cpu_busy_ratio: Some(0.94),
                                overloaded: true,
                                pressure_kind: Some(
                                    crate::ui_components::nara::HostPressureKind::Cpu,
                                ),
                                memory_total_bytes: None,
                                memory_used_bytes: None,
                                disk_free_bytes: Some(4_200_000_000),
                                disk_low: true,
                                waiting_tasks_count: Some(2),
                            }),
                            now_ms,
                        );
                        app.surface_state.host_alert_menu_open = false;
                        cx.notify();
                    })
                    .expect("open diff drawer with host notice");
                    thread_probe.lock().expect("thread_probe").clear();
                    for _ in 0..3 {
                        window
                            .update(cx, |_, w, cx| {
                                let _ = w.draw(cx);
                            })
                            .expect("draw diff drawer with host notice");
                    }
                    {
                        let map = thread_probe.lock().expect("thread_probe");
                        let bb = *map
                            .get("host-notice-banner")
                            .expect("diff-drawer host-notice-banner");
                        let ab = *map
                            .get("host-notice-action")
                            .expect("diff-drawer host-notice-action");
                        let lb = *map.get("thread-list").expect("diff-drawer thread-list");
                        println!(
                            "[host_notice:diff-drawer-1440] banner=({:.1}..{:.1} w={:.1} h={:.1}) action=({:.1}..{:.1} h={:.1}) list_w={:.1} list_h={:.1} top_fade={}",
                            f32::from(bb.origin.x),
                            f32::from(bb.origin.x + bb.size.width),
                            f32::from(bb.size.width),
                            f32::from(bb.size.height),
                            f32::from(ab.origin.x),
                            f32::from(ab.origin.x + ab.size.width),
                            f32::from(ab.size.height),
                            f32::from(lb.size.width),
                            f32::from(lb.size.height),
                            map.contains_key("thread-top-fade"),
                        );
                        assert!(
                            f32::from(bb.origin.x + bb.size.width)
                                <= f32::from(lb.origin.x + lb.size.width) + 1.0,
                            "diff-drawer banner overflowed center column (banner={bb:?}, list={lb:?})"
                        );
                        assert!(
                            f32::from(ab.origin.x + ab.size.width)
                                <= f32::from(bb.origin.x + bb.size.width) + 1.0,
                            "diff-drawer action clipped outside banner (banner={bb:?}, action={ab:?})"
                        );
                    }
                    app.update(cx, |app, cx| {
                        app.right_panel.set_diff_open(orig_diff_open);
                        cx.notify();
                    })
                    .expect("restore orig diff_open");

                    struct DeskAppHostBannerHost {
                        app: Entity<DeskApp>,
                        center_width: f32,
                    }
                    impl gpui::Render for DeskAppHostBannerHost {
                        fn render(
                            &mut self,
                            _window: &mut gpui::Window,
                            cx: &mut gpui::Context<Self>,
                        ) -> impl gpui::IntoElement {
                            use gpui::{ParentElement, Styled, div};
                            let palette =
                                crate::theme::ThemePalette::for_mode(crate::theme::ThemeMode::Dark);
                            let banner = self.app.update(cx, |app, cx| {
                                app.render_host_notice_banner(self.center_width, palette, cx)
                            });
                            div().w(px(self.center_width)).children(banner)
                        }
                    }
                    let narrow_cases = [
                        (
                            "narrow-disk-collapsed",
                            false,
                            crate::ui_components::nara::HostResourcesSnapshot {
                                host_name: Some("작업실".to_string()),
                                cpu_busy_ratio: None,
                                overloaded: false,
                                pressure_kind: Some(
                                    crate::ui_components::nara::HostPressureKind::Disk,
                                ),
                                memory_total_bytes: None,
                                memory_used_bytes: None,
                                disk_free_bytes: Some(4_200_000_000),
                                disk_low: true,
                                waiting_tasks_count: None,
                            },
                            true,
                            false,
                            96.0_f32,
                        ),
                        (
                            "narrow-cpu-expanded",
                            true,
                            crate::ui_components::nara::HostResourcesSnapshot {
                                host_name: Some("작업실".to_string()),
                                cpu_busy_ratio: Some(0.94),
                                overloaded: true,
                                pressure_kind: Some(
                                    crate::ui_components::nara::HostPressureKind::Cpu,
                                ),
                                memory_total_bytes: None,
                                memory_used_bytes: None,
                                disk_free_bytes: None,
                                disk_low: false,
                                waiting_tasks_count: Some(2),
                            },
                            true,
                            true,
                            148.0_f32,
                        ),
                        (
                            "narrow-cpu-disk-collapsed",
                            false,
                            crate::ui_components::nara::HostResourcesSnapshot {
                                host_name: Some(
                                    "very-long-development-workstation-hostname-01".to_string(),
                                ),
                                cpu_busy_ratio: Some(0.94),
                                overloaded: true,
                                pressure_kind: Some(
                                    crate::ui_components::nara::HostPressureKind::Cpu,
                                ),
                                memory_total_bytes: None,
                                memory_used_bytes: None,
                                disk_free_bytes: Some(4_200_000_000),
                                disk_low: true,
                                waiting_tasks_count: Some(2),
                            },
                            true,
                            false,
                            116.0_f32,
                        ),
                        (
                            "narrow-cpu-disk-expanded",
                            true,
                            crate::ui_components::nara::HostResourcesSnapshot {
                                host_name: Some(
                                    "very-long-development-workstation-hostname-01".to_string(),
                                ),
                                cpu_busy_ratio: Some(0.94),
                                overloaded: true,
                                pressure_kind: Some(
                                    crate::ui_components::nara::HostPressureKind::Cpu,
                                ),
                                memory_total_bytes: None,
                                memory_used_bytes: None,
                                disk_free_bytes: Some(4_200_000_000),
                                disk_low: true,
                                waiting_tasks_count: Some(2),
                            },
                            true,
                            true,
                            148.0_f32,
                        ),
                        (
                            "narrow-memory-empty-metrics",
                            false,
                            crate::ui_components::nara::HostResourcesSnapshot {
                                host_name: Some("작업실".to_string()),
                                cpu_busy_ratio: None,
                                overloaded: false,
                                pressure_kind: Some(
                                    crate::ui_components::nara::HostPressureKind::Memory,
                                ),
                                memory_total_bytes: Some(32 * 1024_u64.pow(3)),
                                memory_used_bytes: None,
                                disk_free_bytes: None,
                                disk_low: false,
                                waiting_tasks_count: None,
                            },
                            true,
                            false,
                            64.0_f32,
                        ),
                    ];
                    for (name, menu_open, snap, expect_action, expect_expanded, max_h) in
                        narrow_cases
                    {
                        let notice = app
                            .update(cx, |app, cx| {
                                let dev = app.host_alert_device_id();
                                let now_ms = chrono::Utc::now().timestamp_millis();
                                app.surface_state
                                    .set_host_resources(&dev, Some(snap), now_ms);
                                app.surface_state.host_alert_menu_open = menu_open;
                                cx.notify();
                                app.surface_state
                                    .visible_host_resource_notice(&dev, now_ms)
                                    .expect("narrow notice")
                            })
                            .expect("inject narrow host resources");
                        if name == "narrow-memory-empty-metrics" {
                            assert!(notice.metrics.is_empty());
                        }
                        thread_probe.lock().expect("thread_probe").clear();
                        let app_for_host = app.clone();
                        let nwin = cx
                            .open_window(
                                WindowOptions {
                                    window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                                        point(px(-20000.0), px(-20000.0)),
                                        size(px(500.0), px(360.0)),
                                    ))),
                                    titlebar: None,
                                    show: false,
                                    focus: false,
                                    ..Default::default()
                                },
                                move |_, cx| {
                                    cx.new(|_| DeskAppHostBannerHost {
                                        app: app_for_host,
                                        center_width: 500.0,
                                    })
                                },
                            )
                            .expect("open narrow real DeskApp host notice window");
                        let nwin_handle: AnyWindowHandle = nwin.into();
                        for _ in 0..2 {
                            cx.update_window(nwin_handle, |_, w, cx| {
                                let _ = w.draw(cx);
                            })
                            .expect("draw narrow real DeskApp host notice");
                        }
                        {
                            let map = thread_probe.lock().expect("thread_probe");
                            let bb = *map.get("host-notice-banner").expect("narrow banner");
                            let ab = map.get("host-notice-action").copied();
                            let eb = map.get("host-notice-expanded").copied();
                            println!(
                                "[host_notice:{name}] center_w=500 banner=({:.1}..{:.1} w={:.1} h={:.1}) action={:?} expanded={:?}",
                                f32::from(bb.origin.x),
                                f32::from(bb.origin.x + bb.size.width),
                                f32::from(bb.size.width),
                                f32::from(bb.size.height),
                                ab.map(|b| (
                                    f32::from(b.origin.x),
                                    f32::from(b.origin.x + b.size.width),
                                    f32::from(b.size.height),
                                )),
                                eb.map(|b| (
                                    f32::from(b.origin.y),
                                    f32::from(b.origin.y + b.size.height),
                                    f32::from(b.size.height),
                                )),
                            );
                            assert!(
                                f32::from(bb.origin.x + bb.size.width) <= 500.0 + 1.0,
                                "{name}: banner overflowed 500px: {bb:?}"
                            );
                            assert!(
                                f32::from(bb.size.height) <= max_h,
                                "{name}: banner wrapped too tall (>{max_h:.1}px): {bb:?}"
                            );
                            assert_eq!(ab.is_some(), expect_action, "{name}: action mismatch");
                            if let Some(ab) = ab {
                                assert!(
                                    f32::from(ab.origin.x + ab.size.width)
                                        <= f32::from(bb.origin.x + bb.size.width) + 1.0
                                        && f32::from(ab.origin.y + ab.size.height)
                                            <= f32::from(bb.origin.y + bb.size.height) + 1.0,
                                    "{name}: action clipped outside banner (banner={bb:?}, action={ab:?})"
                                );
                            }
                            assert_eq!(eb.is_some(), expect_expanded, "{name}: expanded mismatch");
                            if let Some(eb) = eb {
                                assert!(
                                    f32::from(eb.origin.y + eb.size.height)
                                        <= f32::from(bb.origin.y + bb.size.height) + 1.0,
                                    "{name}: expanded clipped outside banner (banner={bb:?}, expanded={eb:?})"
                                );
                            }
                        }
                        cx.update_window(nwin_handle, |_, w, _| {
                            w.remove_window();
                        })
                        .expect("close narrow real DeskApp host notice window");
                    }
                }
                app.update(cx, |app, cx| {
                    let dev = app.host_alert_device_id();
                    let now_ms = chrono::Utc::now().timestamp_millis();
                    app.surface_state
                        .set_host_resources(&dev, orig_host_resources, now_ms);
                    app.surface_state.host_alert_menu_open = orig_host_menu_open;
                    app.thread_pane.update(cx, |pane, _| {
                        pane.pending_approvals.clear();
                        pane.layout_probe = None;
                    });
                    cx.notify();
                })
                .expect("restore host resources and detach probe");

                let seq_before_unpin = ws_state_rx.borrow().last_seq;
                let unpinned_session = rt_pin
                    .block_on(client_pin.set_session_pinned(&sid_for_ui, false))
                    .expect("DeskClient::set_session_pinned(false)");
                assert!(unpinned_session.pinned_at.is_none());
                let mut saw_unpin_ws_events = false;
                let unpin_wait_start = Instant::now();
                loop {
                    while let Ok(notice) = ws_notice_rx.try_recv() {
                        if let desk_protocol::RealtimeNotice::EventsApplied { last_seq, count } =
                            notice
                            && last_seq > seq_before_unpin
                            && count > 0
                        {
                            saw_unpin_ws_events = true;
                        }
                    }
                    let proto_unpinned = {
                        let state = ws_state_rx.borrow();
                        (
                            state.last_seq,
                            state
                                .snapshot
                                .as_ref()
                                .and_then(|snap| snap.sessions.iter().find(|s| s.id == sid_for_ui))
                                .map(|s| s.pinned_at.is_none())
                                .unwrap_or(false),
                        )
                    };
                    let cleared = app
                        .read_with(cx, |app, cx| {
                            app.task_pane
                                .read(cx)
                                .sessions
                                .iter()
                                .find(|s| s.id == sid_for_ui)
                                .is_some_and(|s| s.pinned_at.is_none())
                        })
                        .expect("read task_pane unpinned");
                    if saw_unpin_ws_events
                        && proto_unpinned.0 > seq_before_unpin
                        && proto_unpinned.1
                        && cleared
                    {
                        break;
                    }
                    assert!(
                        unpin_wait_start.elapsed() < StdDuration::from_secs(10),
                        "timed out waiting for WS session.updated unpin propagation (ws_notice={saw_unpin_ws_events}, proto={proto_unpinned:?}, ui={cleared}, seq_before={seq_before_unpin})"
                    );
                    cx.background_executor()
                        .timer(StdDuration::from_millis(50))
                        .await;
                }

                assert_eq!(
                    crate::task_pane::compare_pinned_at_desc_id_asc(None, "z", None, "a"),
                    std::cmp::Ordering::Equal
                );
                assert_eq!(
                    crate::task_pane::compare_pinned_at_desc_id_asc(
                        Some("2026-12-28T10:00:00Z"),
                        "a",
                        Some("invalid-ts"),
                        "b"
                    ),
                    std::cmp::Ordering::Less
                );

                let (second_st, second_resp) = http_json(
                    &server_url,
                    "POST",
                    "/api/sessions",
                    &server_token,
                    Some(&json!({
                        "projectId": project_id_for_pin,
                        "provider": "claude",
                        "model": "claude-sonnet-4-6",
                        "role": "worker",
                        "autonomy": "supervised",
                        "title": "Second Pin Order Session",
                        "cwd": cwd_for_pin,
                    })),
                );
                assert!(matches!(second_st, 200 | 201));
                let second_sid = second_resp["sessionId"]
                    .as_str()
                    .or_else(|| second_resp["session"]["id"].as_str())
                    .expect("second session id")
                    .to_string();
                wait_until(cx, &app, "second session in project tasks", |app| {
                    app.projects
                        .iter()
                        .find(|p| p.id == project_id_for_pin)
                        .is_some_and(|p| {
                            let has_first = p
                                .tasks
                                .iter()
                                .any(|t| t.session_id.as_deref() == Some(sid_for_ui.as_str()));
                            let has_second = p
                                .tasks
                                .iter()
                                .any(|t| t.session_id.as_deref() == Some(second_sid.as_str()));
                            has_first && has_second
                        })
                })
                .await;
                let before_pin_order: Vec<String> = app
                    .read_with(cx, |app, _| {
                        app.projects
                            .iter()
                            .find(|p| p.id == project_id_for_pin)
                            .expect("project for pin order")
                            .tasks
                            .iter()
                            .map(|t| t.id.clone())
                            .collect()
                    })
                    .expect("read before_pin_order");
                assert!(before_pin_order.len() >= 2);
                let lower_sid = before_pin_order.last().expect("lower session").clone();
                assert_ne!(lower_sid, before_pin_order[0]);

                let pin_order_draft = "고정 해제 순서 확인 초안";
                app.update(cx, |app, cx| {
                    app.thread_pane.update(cx, |pane, cx| {
                        pane.composer.clear();
                        pane.composer.replace_text_in_range(None, pin_order_draft);
                        cx.notify();
                    });
                    let slot = app.session_slot.clone();
                    app.handle_backend_msg(
                        crate::backend::BackendMsg::RequestToggleSessionPin {
                            session_id: lower_sid.clone(),
                            pinned: true,
                        },
                        &slot,
                        cx,
                    );
                    let pinned_order: Vec<String> = app
                        .projects
                        .iter()
                        .find(|p| p.id == project_id_for_pin)
                        .expect("project after pin")
                        .tasks
                        .iter()
                        .map(|t| t.id.clone())
                        .collect();
                    assert_eq!(pinned_order[0], lower_sid);
                    assert_eq!(
                        pinned_order.iter().filter(|id| *id == &lower_sid).count(),
                        1
                    );
                    let tp = app.task_pane.read(cx);
                    assert_eq!(
                        tp.filtered_entries()
                            .iter()
                            .filter(|e| matches!(e, crate::task_pane::TaskEntry::Session(s) if s.id == lower_sid))
                            .count(),
                        1
                    );
                    assert_eq!(
                        app.thread_pane.read(cx).composer.text(),
                        pin_order_draft
                    );
                    app.handle_backend_msg(
                        crate::backend::BackendMsg::RequestToggleSessionPin {
                            session_id: lower_sid.clone(),
                            pinned: false,
                        },
                        &slot,
                        cx,
                    );
                    let immediate_unpinned_order: Vec<String> = app
                        .projects
                        .iter()
                        .find(|p| p.id == project_id_for_pin)
                        .expect("project immediately after unpin")
                        .tasks
                        .iter()
                        .map(|t| t.id.clone())
                        .collect();
                    assert_eq!(
                        immediate_unpinned_order, before_pin_order,
                        "local unpin must immediately restore project task order"
                    );
                })
                .expect("dispatch real pin/unpin sequence on lower session");
                wait_until(cx, &app, "real pin/unpin settled on lower session", |app| {
                    !app.pending_pin_states.contains_key(&lower_sid)
                })
                .await;
                let lower_unpinned_after_settle = app
                    .read_with(cx, |app, cx| {
                        app.task_pane
                            .read(cx)
                            .sessions
                            .iter()
                            .find(|s| s.id == lower_sid)
                            .is_some_and(|s| s.pinned_at.is_none())
                    })
                    .expect("verify lower_sid unpinned after settle");
                assert!(lower_unpinned_after_settle);
                let draft_after_settle = app
                    .read_with(cx, |app, cx| {
                        app.thread_pane.read(cx).composer.text().to_string()
                    })
                    .expect("read draft after pin/unpin settle");
                assert_eq!(draft_after_settle, pin_order_draft);
                let order_after_settle: Vec<String> = app
                    .read_with(cx, |app, _| {
                        app.projects
                            .iter()
                            .find(|p| p.id == project_id_for_pin)
                            .expect("project after pin/unpin settle")
                            .tasks
                            .iter()
                            .map(|t| t.id.clone())
                            .collect()
                    })
                    .expect("read order_after_settle");
                println!(
                    "[pin_order] before={before_pin_order:?} after_server_settle={order_after_settle:?} lower_sid={lower_sid}"
                );

                app.update(cx, |app, cx| {
                    let pin_view = |app: &DeskApp, cx: &gpui::App, sid: &str| {
                        let tasks = &app
                            .projects
                            .iter()
                            .find(|p| p.id == project_id_for_pin)
                            .expect("project for local pin rollback")
                            .tasks;
                        let row_pin = app
                            .task_pane
                            .read(cx)
                            .sessions
                            .iter()
                            .find(|s| s.id == sid)
                            .expect("visible session row")
                            .pinned_at
                            .clone();
                        let task_pin = tasks
                            .iter()
                            .find(|t| t.id == sid)
                            .expect("visible project task")
                            .pinned_at
                            .clone();
                        let order: Vec<String> = tasks.iter().map(|t| t.id.clone()).collect();
                        (row_pin, task_pin, order)
                    };
                    let visible_sid = app
                        .projects
                        .iter()
                        .find(|p| p.id == project_id_for_pin)
                        .and_then(|p| p.tasks.last())
                        .expect("visible task to pin")
                        .id
                        .clone();
                    let baseline = pin_view(app, cx, &visible_sid);
                    assert_eq!((&baseline.0, &baseline.1), (&None, &None));
                    assert_ne!(baseline.2[0], visible_sid);

                    let slot = app.session_slot.clone();
                    let client_slot = app.backend.shared_client_slot();
                    let client = client_slot.lock().expect("client slot").take();
                    assert!(client.is_some());
                    app.handle_backend_msg(
                        crate::backend::BackendMsg::RequestToggleSessionPin {
                            session_id: visible_sid.clone(),
                            pinned: true,
                        },
                        &slot,
                        cx,
                    );
                    *client_slot.lock().expect("client slot") = client;
                    let optimistic = pin_view(app, cx, &visible_sid);
                    assert!(optimistic.0.is_some() && optimistic.1.is_some());
                    assert_eq!(optimistic.2[0], visible_sid);

                    let pending = app
                        .pending_pin_states
                        .get(&visible_sid)
                        .expect("pending pin");
                    let (connection, seq) = (pending.connection, pending.latest_seq);
                    app.handle_backend_msg(
                        crate::backend::BackendMsg::SessionPinUpdated {
                            session_id: visible_sid.clone(),
                            connection,
                            seq,
                            pinned: true,
                            result: Err("pin rejected".to_string()),
                        },
                        &slot,
                        cx,
                    );
                    assert_eq!(
                        pin_view(app, cx, &visible_sid),
                        baseline,
                        "failed pin must restore the local baseline before any refetch"
                    );
                    assert_eq!(
                        app.action_notice.take(),
                        Some(("pin rejected".to_string(), true))
                    );
                })
                .expect("roll back failed pin on a visible session");

                app.update(cx, |app, _| {
                    *app.draft_home_model.lock().expect("home model draft") =
                        Some(crate::model_picker::ModelSelection {
                            provider: "codex".to_string(),
                            model: None,
                            effort: None,
                            service_tier: None,
                        });
                    app.backend.update_role_provider_defaults(
                        "disabled",
                        "codex".to_string(),
                        None,
                        None,
                    );
                })
                .expect("send a home model edit the live server rejects");
                wait_until(cx, &app, "home model error kept after the snapshot", |app| {
                    app.draft_home_model
                        .lock()
                        .expect("home model draft")
                        .is_none()
                        && app.action_notice.as_ref().is_some_and(|(msg, is_err)| {
                            *is_err && msg == "기본 모델을 저장하지 못했습니다. 설정값을 다시 선택해 주세요."
                        })
                })
                .await;

                app.update(cx, |app, _| {
                    app.backend.update_role_provider_defaults(
                        "orchestrator",
                        "codex".to_string(),
                        None,
                        None,
                    );
                })
                .expect("retry the home model edit with a valid role");
                wait_until(cx, &app, "home model error cleared on success", |app| {
                    app.action_notice.is_none()
                })
                .await;

                let (arch_create_st, arch_create_resp) = http_json(
                    &server_url,
                    "POST",
                    "/api/sessions",
                    &server_token,
                    Some(&json!({
                        "projectId": project_id_for_pin,
                        "provider": "claude",
                        "model": "claude-sonnet-4-6",
                        "role": "worker",
                        "autonomy": "supervised",
                        "title": "Archive Pin Guard",
                        "cwd": cwd_for_pin,
                    })),
                );
                assert!(matches!(arch_create_st, 200 | 201));
                let archived_sid = arch_create_resp["sessionId"]
                    .as_str()
                    .or_else(|| arch_create_resp["session"]["id"].as_str())
                    .expect("archived session id")
                    .to_string();
                let arch_appear_start = Instant::now();
                let (stale_archived_item, stale_archived_task) = loop {
                    let found = app
                        .read_with(cx, |app, cx| {
                            let item = app
                                .task_pane
                                .read(cx)
                                .sessions
                                .iter()
                                .find(|s| s.id == archived_sid)
                                .cloned()?;
                            let task = app
                                .projects
                                .iter()
                                .find(|p| p.id == project_id_for_pin)?
                                .tasks
                                .iter()
                                .find(|t| t.id == archived_sid)
                                .cloned()?;
                            Some((item, task))
                        })
                        .expect("read archived session item");
                    if let Some(pair) = found {
                        break pair;
                    }
                    assert!(
                        arch_appear_start.elapsed() < StdDuration::from_secs(10),
                        "timed out waiting for session {archived_sid} to appear before archive"
                    );
                    cx.background_executor()
                        .timer(StdDuration::from_millis(25))
                        .await;
                };
                rt_pin
                    .block_on(client_pin.archive_session(&archived_sid, true))
                    .expect("archive session");
                let arch_hide_start = Instant::now();
                loop {
                    let still_visible = app
                        .read_with(cx, |app, cx| {
                            app.task_pane
                                .read(cx)
                                .sessions
                                .iter()
                                .any(|s| s.id == archived_sid)
                        })
                        .expect("check archived session hidden");
                    if !still_visible {
                        break;
                    }
                    assert!(
                        arch_hide_start.elapsed() < StdDuration::from_secs(10),
                        "timed out waiting for session.archived to hide {archived_sid}"
                    );
                    cx.background_executor()
                        .timer(StdDuration::from_millis(25))
                        .await;
                }

                let pin_draft_text = "고정 토글 중 초안 유지";
                let mut expected_rollback_order = Vec::new();
                app.update(cx, |app, cx| {
                    app.thread_pane.update(cx, |pane, cx| {
                        pane.composer.clear();
                        pane.composer.replace_text_in_range(None, pin_draft_text);
                        cx.notify();
                    });
                    app.action_notice = None;
                    app.task_pane.update(cx, |pane, cx| {
                        let mut next = pane.sessions.clone();
                        next.push(stale_archived_item.clone());
                        let active = pane.active_session_id.clone();
                        pane.sync_sessions(next, active);
                        cx.notify();
                    });
                    let project = app
                        .projects
                        .iter_mut()
                        .find(|p| p.id == project_id_for_pin)
                        .expect("project for rollback");
                    project.tasks.push(stale_archived_task.clone());
                    let next_base = app
                        .project_task_base_orders
                        .get(&project_id_for_pin)
                        .and_then(|m| m.values().copied().max())
                        .map_or(0, |m| m + 1);
                    app.project_task_base_orders
                        .entry(project_id_for_pin.clone())
                        .or_default()
                        .insert(archived_sid.clone(), next_base);
                    expected_rollback_order = project.tasks.iter().map(|t| t.id.clone()).collect();
                    assert_eq!(expected_rollback_order.last(), Some(&archived_sid));
                    assert_ne!(expected_rollback_order[0], archived_sid);

                    let slot = app.session_slot.clone();
                    app.handle_backend_msg(
                        crate::backend::BackendMsg::RequestToggleSessionPin {
                            session_id: archived_sid.clone(),
                            pinned: true,
                        },
                        &slot,
                        cx,
                    );
                    let optimistic_order: Vec<String> = app
                        .projects
                        .iter()
                        .find(|p| p.id == project_id_for_pin)
                        .expect("project after optimistic archived pin")
                        .tasks
                        .iter()
                        .map(|t| t.id.clone())
                        .collect();
                    assert_eq!(optimistic_order[0], archived_sid);
                })
                .expect("dispatch real toggle pin on archived session");
                wait_until(cx, &app, "real 409 session_archived pin rollback", |app| {
                    !app.pending_pin_states.contains_key(&archived_sid)
                        && app.action_notice.as_ref().is_some_and(|(msg, is_err)| {
                            *is_err && msg.contains("409") && msg.contains("session_archived")
                        })
                })
                .await;
                wait_until(cx, &app, "failed pin refetch drops the stale archived row", |app| {
                    app.projects
                        .iter()
                        .find(|p| p.id == project_id_for_pin)
                        .is_some_and(|p| p.tasks.iter().all(|t| t.id != archived_sid))
                })
                .await;
                expected_rollback_order.retain(|id| *id != archived_sid);
                app.read_with(cx, |app, cx| {
                    let after_rollback_order: Vec<String> = app
                        .projects
                        .iter()
                        .find(|p| p.id == project_id_for_pin)
                        .expect("project after rollback")
                        .tasks
                        .iter()
                        .map(|t| t.id.clone())
                        .collect();
                    assert_eq!(
                        after_rollback_order, expected_rollback_order,
                        "expected live task order restored after 409 session_archived rollback and refetch"
                    );
                    assert_eq!(
                        app.thread_pane.read(cx).composer.text(),
                        pin_draft_text,
                        "expected composer draft preserved across failed pin toggle"
                    );
                })
                .expect("verify pin rollback state");

                assert_eq!(crate::task_pane::normalize_session_title("..."), "새 작업");
                assert_eq!(crate::task_pane::normalize_session_title("…"), "새 작업");
                assert_eq!(
                    crate::task_pane::normalize_session_title("운동 저장할 때 앱이 죽음"),
                    "운동 저장할 때 앱이 죽음"
                );

                cx.update_window(window, |_, window, cx| {
                    window.draw(cx).clear();
                })
                .expect("draw window");

                verify_settings_overlay_journey(cx, window, &app, &archived_sid).await;

                drop(server_slot.lock().ok().and_then(|mut slot| slot.take()));
                println!("PASS nara_wave3_real_server_journey");
                std::process::exit(0);
            })
            .detach();
        });
}

async fn verify_settings_overlay_journey(
    cx: &mut gpui::AsyncApp,
    window: gpui::AnyWindowHandle,
    app: &gpui::Entity<crate::DeskApp>,
    session_id: &str,
) {
    let initial_mode = app
        .read_with(cx, |app, _| app.center_mode)
        .expect("read initial center_mode");
    cx.update_window(window, |_, w, cx| {
        app.update(cx, |app, cx| {
            app.thread_pane.read(cx).focus_handle.focus(w);
        });
    })
    .expect("focus thread pane");
    cx.update_window(window, |_, w, cx| {
        w.draw(cx).clear();
    })
    .expect("draw before opening settings");

    let dispatch_key = |cx: &mut gpui::AsyncApp, spec: &str| {
        let keystroke = gpui::Keystroke::parse(spec).expect("valid keystroke spec");
        cx.update_window(window, |_, w, cx| {
            w.dispatch_keystroke(keystroke, cx);
        })
        .expect("dispatch keystroke");
    };

    app.update(cx, |app, cx| {
        app.open_settings_overlay(None, cx);
        app.find_settings(cx);
    })
    .expect("open settings overlay and focus search");
    cx.update_window(window, |_, w, cx| {
        w.draw(cx).clear();
    })
    .expect("draw settings search focus");
    let search_focused = cx
        .update_window(window, |_, w, cx| {
            app.read_with(cx, |app, cx| {
                app.settings_open
                    && app.center_mode == initial_mode
                    && app
                        .settings_search_input
                        .read(cx)
                        .focus_handle
                        .is_focused(w)
            })
        })
        .expect("check settings search focus");
    assert!(
        search_focused,
        "find_settings must keep focus on settings_search_input while preserving center_mode"
    );

    for (w_px, h_px, expect_single) in [
        (1280.0_f32, 800.0_f32, false),
        (960.0_f32, 720.0_f32, false),
        (640.0_f32, 640.0_f32, true),
    ] {
        let target = gpui::size(gpui::px(w_px), gpui::px(h_px));
        cx.update_window(window, |_, w, _| {
            w.resize(target);
        })
        .expect("resize settings overlay viewport");
        let resize_deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
        loop {
            let current = cx
                .update_window(window, |_, w, _| w.viewport_size())
                .expect("read viewport size");
            if current == target {
                break;
            }
            if std::time::Instant::now() >= resize_deadline {
                panic!("timed out waiting for viewport resize to {target:?}, got {current:?}");
            }
            cx.background_executor()
                .timer(std::time::Duration::from_millis(16))
                .await;
        }
        cx.update_window(window, |_, w, cx| {
            w.draw(cx).clear();
        })
        .expect("draw resized settings overlay");
        let mut seen_handles: Vec<gpui::FocusHandle> = Vec::new();
        for spec in [
            "tab",
            "tab",
            "tab",
            "tab",
            "tab",
            "tab",
            "tab",
            "tab",
            "shift-tab",
            "shift-tab",
            "shift-tab",
            "shift-tab",
            "shift-tab",
            "shift-tab",
            "shift-tab",
            "shift-tab",
        ] {
            dispatch_key(cx, spec);
            let (trapped, handle, single_col) = cx
                .update_window(window, |_, w, cx| {
                    app.read_with(cx, |app, cx| {
                        (
                            app.is_focus_inside_settings(w, cx),
                            w.focused(cx),
                            app.settings_single_column,
                        )
                    })
                })
                .expect("inspect focus after real Tab keystroke");
            assert_eq!(single_col, expect_single);
            assert!(
                trapped,
                "real {spec} keystroke escaped settings overlay at {w_px}x{h_px}"
            );
            if let Some(h) = handle
                && !seen_handles.iter().any(|existing| existing == &h)
            {
                seen_handles.push(h);
            }
        }
        if !expect_single {
            assert!(
                !seen_handles.is_empty(),
                "expected active focus handles inside settings overlay at {w_px}x{h_px}"
            );
        }
    }

    app.update(cx, |app, cx| {
        app.choose_settings_page(
            crate::SettingsPage::Native(crate::settings_pane::SettingsTab::General),
            cx,
        );
    })
    .expect("open general settings page for edit lifecycle check");
    cx.update_window(window, |_, w, cx| {
        w.draw(cx).clear();
    })
    .expect("draw general settings");
    let prev_saved_custom = app
        .read_with(cx, |app, cx| {
            app.settings_pane
                .read(cx)
                .settings
                .response_style
                .custom_text
                .clone()
        })
        .expect("read previous response style text");
    cx.update_window(window, |_, w, cx| {
        app.update(cx, |app, cx| {
            app.settings_pane.update(cx, |pane, cx| {
                pane.active_field =
                    Some(crate::settings_pane::SettingsTextField::ResponseStyleCustom);
                pane.response_style_custom_input = crate::composer::ComposerBuffer::default();
                pane.response_style_custom_input
                    .replace_and_mark_text_in_range(None, "간결한", Some(0..3));
                pane.focus_handle.focus(w);
                cx.notify();
            });
        });
    })
    .expect("seed Hangul IME composition in ResponseStyleCustom");
    cx.update_window(window, |_, w, cx| {
        w.draw(cx).clear();
    })
    .expect("draw active IME input");

    dispatch_key(cx, "tab");
    cx.update_window(window, |_, w, cx| {
        w.draw(cx).clear();
    })
    .expect("draw after Tab out of field");
    app.read_with(cx, |app, cx| {
        let pane = app.settings_pane.read(cx);
        assert!(
            pane.active_field.is_none(),
            "Tab must deactivate previous input field"
        );
        assert!(
            pane.response_style_custom_input.marked_range().is_none(),
            "Tab must clear active Hangul IME composition"
        );
        assert_eq!(
            pane.response_style_custom_input.text(),
            "간결한",
            "Tab must preserve Hangul draft text"
        );
        assert!(
            !pane.response_style_pending_patch() && !pane.busy,
            "Tab must not trigger unintended save"
        );
        assert_eq!(
            pane.settings.response_style.custom_text, prev_saved_custom,
            "Tab must not mutate saved response style"
        );
    })
    .expect("verify Tab edit lifecycle invariants");

    for spec in ["enter", "space", "x"] {
        dispatch_key(cx, spec);
    }
    cx.update_window(window, |_, w, cx| {
        w.draw(cx).clear();
    })
    .expect("draw after Enter/Space/char outside field");
    app.read_with(cx, |app, cx| {
        let pane = app.settings_pane.read(cx);
        assert!(pane.active_field.is_none());
        assert_eq!(
            pane.response_style_custom_input.text(),
            "간결한",
            "Enter/Space/char outside previous input must not mutate draft"
        );
        assert!(
            !pane.response_style_pending_patch() && !pane.busy,
            "Enter outside previous input must not trigger unintended save"
        );
        assert_eq!(
            pane.settings.response_style.custom_text, prev_saved_custom,
            "Enter outside previous input must not submit saved value"
        );
    })
    .expect("verify Enter/Space/char isolation");

    dispatch_key(cx, "shift-tab");
    dispatch_key(cx, "secondary-f");
    cx.update_window(window, |_, w, cx| {
        w.draw(cx).clear();
    })
    .expect("draw after Cmd+F following Shift+Tab");
    let cmd_f_focused = cx
        .update_window(window, |_, w, cx| {
            app.read_with(cx, |app, cx| {
                app.settings_open
                    && app
                        .settings_search_input
                        .read(cx)
                        .focus_handle
                        .is_focused(w)
            })
        })
        .expect("check Cmd+F focuses settings search");
    assert!(
        cmd_f_focused,
        "Cmd+F must focus settings_search_input after editing and Shift+Tab"
    );

    app.update(cx, |app, cx| {
        app.choose_settings_page(crate::SettingsPage::Devices, cx);
        app.show_mobile_pairing_modal = true;
        app.pending_mobile_pairing_focus = true;
        app.mobile_pairing_view.update(cx, |view, cx| {
            view.display_lang = crate::ui_components::nara::NaraDisplayLang::En;
            view.request_tailscale_opt_in(cx);
            assert!(view.pending_tailscale_opt_in);
            view.cancel_tailscale_opt_in(cx);
            assert!(!view.pending_tailscale_opt_in);
            view.request_tailscale_opt_in(cx);
        });
        cx.notify();
    })
    .expect("open devices and mobile pairing opt-in");
    cx.update_window(window, |_, w, cx| {
        w.draw(cx).clear();
    })
    .expect("draw mobile pairing modal");
    app.update(cx, |app, cx| {
        app.handle_backend_msg(
            crate::backend::BackendMsg::CloseMobilePairing,
            &app.session_slot.clone(),
            cx,
        );
    })
    .expect("close mobile pairing");
    cx.update_window(window, |_, w, cx| {
        w.draw(cx).clear();
    })
    .expect("draw after closing mobile pairing");
    let pairing_restored = cx
        .update_window(window, |_, w, cx| {
            app.read_with(cx, |app, cx| {
                !app.show_mobile_pairing_modal
                    && !app.mobile_pairing_view.read(cx).pending_tailscale_opt_in
                    && app.settings_open
                    && app.is_focus_inside_settings(w, cx)
            })
        })
        .expect("check focus restored to settings after closing pairing modal");
    assert!(
        pairing_restored,
        "closing mobile pairing must clear opt-in and restore focus to settings"
    );

    app.update(cx, |app, cx| {
        app.show_mobile_pairing_modal = true;
        app.pending_mobile_pairing_focus = true;
        let opt_in_clean = !app.mobile_pairing_view.read(cx).pending_tailscale_opt_in;
        assert!(
            opt_in_clean,
            "reopening mobile pairing must start without pending opt-in"
        );
        app.handle_backend_msg(
            crate::backend::BackendMsg::CloseMobilePairing,
            &app.session_slot.clone(),
            cx,
        );
    })
    .expect("reopen and close mobile pairing");

    app.update(cx, |app, cx| {
        app.open_usage_overlay(cx);
        assert!(!app.settings_open);
        assert!(app.usage_overlay.open);
        app.close_usage_overlay(cx);
        app.open_settings_overlay(
            Some(crate::SettingsPage::Native(
                crate::settings_pane::SettingsTab::General,
            )),
            cx,
        );
        assert!(app.settings_open);
        app.select_session_inner(session_id.to_string(), true, None, cx);
        assert!(
            !app.settings_open,
            "select_session_inner must dismiss settings overlay"
        );
    })
    .expect("verify usage overlay and session jump dismiss settings");

    app.update(cx, |app, cx| {
        app.open_settings_overlay(
            Some(crate::SettingsPage::Native(
                crate::settings_pane::SettingsTab::Models,
            )),
            cx,
        );
        app.open_subscription = Some(crate::subscription_rail::Selection::All);
    })
    .expect("open subscription popup inside models settings");
    cx.update_window(window, |_, w, cx| {
        w.draw(cx).clear();
    })
    .expect("draw subscription popup atop settings");
    let sub_popup_kept = app
        .read_with(cx, |app, _| {
            app.settings_open
                && app.open_subscription == Some(crate::subscription_rail::Selection::All)
        })
        .expect("read subscription popup state");
    assert!(
        sub_popup_kept,
        "Selection::All subscription popup must remain open atop Models settings"
    );

    let before_reopen_mode = cx
        .update_window(window, |_, w, cx| {
            app.update(cx, |app, cx| {
                app.close_settings_overlay(Some(w), cx);
                app.thread_pane.read(cx).focus_handle.focus(w);
                app.center_mode
            })
        })
        .expect("close settings and focus thread pane");
    cx.update_window(window, |_, w, cx| {
        w.draw(cx).clear();
    })
    .expect("draw before reopen");
    app.update(cx, |app, cx| {
        app.open_settings_overlay(
            Some(crate::SettingsPage::Native(
                crate::settings_pane::SettingsTab::General,
            )),
            cx,
        );
    })
    .expect("reopen settings for close focus restore");
    cx.update_window(window, |_, w, cx| {
        w.draw(cx).clear();
    })
    .expect("draw settings before close");
    dispatch_key(cx, "escape");
    dispatch_key(cx, "escape");
    cx.update_window(window, |_, w, cx| {
        w.draw(cx).clear();
    })
    .expect("draw after real Escape");
    let restored_to_thread = cx
        .update_window(window, |_, w, cx| {
            app.read_with(cx, |app, cx| {
                !app.settings_open
                    && app.center_mode == before_reopen_mode
                    && app.thread_pane.read(cx).focus_handle.is_focused(w)
            })
        })
        .expect("check focus restored to thread pane");
    assert!(
        restored_to_thread,
        "Escape must close settings overlay and restore focus and center_mode"
    );

    let saved_draft = "유지할 초안";
    cx.update_window(window, |_, w, cx| {
        app.update(cx, |app, cx| {
            app.thread_pane.update(cx, |pane, cx| {
                pane.composer.clear();
                pane.composer.replace_text_in_range(None, saved_draft);
                pane.focus_handle.focus(w);
                cx.notify();
            });
            app.open_host_picker(cx);
            assert!(app.show_target_switcher_menu);
        });
        w.draw(cx).clear();
    })
    .expect("open host picker with draft");
    dispatch_key(cx, "secondary-,");
    cx.update_window(window, |_, w, cx| {
        w.draw(cx).clear();
    })
    .expect("draw settings opened from host picker");
    let opened_over_picker = cx
        .update_window(window, |_, w, cx| {
            app.read_with(cx, |app, cx| {
                app.settings_open
                    && !app.show_target_switcher_menu
                    && !app.remote_access.keeps_new_draft
                    && app.is_focus_inside_settings(w, cx)
                    && app.thread_pane.read(cx).composer.text() == saved_draft
            })
        })
        .expect("check settings focus after host picker");
    assert!(
        opened_over_picker,
        "secondary-, must close host picker, focus settings, and preserve draft"
    );
    dispatch_key(cx, "escape");
    cx.update_window(window, |_, w, cx| {
        w.draw(cx).clear();
    })
    .expect("draw after single Escape from settings opened over host picker");
    let escaped_from_picker = cx
        .update_window(window, |_, w, cx| {
            app.read_with(cx, |app, cx| {
                !app.settings_open
                    && app.thread_pane.read(cx).focus_handle.is_focused(w)
                    && app.thread_pane.read(cx).composer.text() == saved_draft
            })
        })
        .expect("check single Escape restores focus and draft");
    assert!(
        escaped_from_picker,
        "first Escape must close settings and restore thread focus and draft"
    );

    app.update(cx, |app, cx| {
        app.remote_attach_progress =
            Some(crate::remote_attach::RemoteAttachProgress::checking_destination("demo"));
        app.open_settings_overlay(None, cx);
    })
    .expect("open settings while remote_attach_progress is visible");
    cx.update_window(window, |_, w, cx| {
        w.draw(cx).clear();
    })
    .expect("draw while remote_attach_progress blocks settings focus");
    let deferred_while_attach = cx
        .update_window(window, |_, w, cx| {
            app.read_with(cx, |app, cx| {
                app.settings_open
                    && app.pending_settings_focus
                    && !app.is_focus_inside_settings(w, cx)
            })
        })
        .expect("check settings focus deferred behind remote_attach_progress");
    assert!(
        deferred_while_attach,
        "settings focus request must stay deferred while a front modal is open"
    );
    app.update(cx, |app, cx| {
        app.remote_attach_progress = None;
        cx.notify();
    })
    .expect("dismiss remote_attach_progress");
    cx.update_window(window, |_, w, cx| {
        w.draw(cx).clear();
    })
    .expect("draw after remote_attach_progress dismissed");
    let focused_after_attach = cx
        .update_window(window, |_, w, cx| {
            app.read_with(cx, |app, cx| {
                app.settings_open
                    && !app.pending_settings_focus
                    && app.is_focus_inside_settings(w, cx)
            })
        })
        .expect("check deferred settings focus applies once front modal clears");
    assert!(
        focused_after_attach,
        "deferred settings focus must apply after remote_attach_progress clears"
    );
    dispatch_key(cx, "escape");
    app.update(cx, |app, cx| {
        app.remote_attach_progress =
            Some(crate::remote_attach::RemoteAttachProgress::checking_destination("demo"));
        app.open_settings_overlay(None, cx);
        app.find_settings(cx);
        app.close_settings_overlay(None, cx);
        assert!(
            !app.pending_settings_focus
                && !app.pending_settings_search_focus
                && !app.settings_focus_deferred
        );
        app.remote_attach_progress = None;
    })
    .expect("verify closing settings clears deferred focus flags");

    let expected_return_focus = cx
        .update_window(window, |_, w, cx| {
            app.update(cx, |app, cx| {
                let handle = app.thread_pane.read(cx).focus_handle.clone();
                handle.focus(w);
                app.open_host_picker(cx);
                app.remote_access.keeps_new_draft = true;
                app.open_host_onboarding(cx);
                assert!(!app.show_target_switcher_menu);
                assert!(app.remote_access.keeps_new_draft);
                assert!(app.remote_access.onboarding.read(cx).is_open());
                handle
            })
        })
        .expect("open host onboarding while keeps_new_draft is true");
    cx.update_window(window, |_, w, cx| {
        w.draw(cx).clear();
    })
    .expect("draw host onboarding");
    dispatch_key(cx, "secondary-,");
    cx.update_window(window, |_, w, cx| {
        w.draw(cx).clear();
    })
    .expect("draw settings opened behind host onboarding");
    let onboarding_kept_draft_and_focus = cx
        .update_window(window, |_, w, cx| {
            app.read_with(cx, |app, cx| {
                app.settings_open
                    && app.remote_access.keeps_new_draft
                    && app.remote_access.onboarding.read(cx).is_open()
                    && app.pending_settings_focus
                    && app.settings_focus_deferred
                    && !app.is_focus_inside_settings(w, cx)
            })
        })
        .expect("check onboarding keeps keeps_new_draft and focus");
    assert!(
        onboarding_kept_draft_and_focus,
        "secondary-, over host onboarding must keep keeps_new_draft and defer settings focus"
    );
    dispatch_key(cx, "escape");
    cx.update_window(window, |_, w, cx| {
        w.draw(cx).clear();
    })
    .expect("draw after closing host onboarding with Escape");
    let settings_focused_after_onboarding = cx
        .update_window(window, |_, w, cx| {
            app.read_with(cx, |app, cx| {
                !app.remote_access.onboarding.read(cx).is_open()
                    && app.settings_open
                    && !app.pending_settings_focus
                    && !app.settings_focus_deferred
                    && app.is_focus_inside_settings(w, cx)
                    && app.settings_return_focus.as_ref() == Some(&expected_return_focus)
            })
        })
        .expect("check settings focus and return target after onboarding closes");
    assert!(
        settings_focused_after_onboarding,
        "closing host onboarding must focus settings and record the workspace as return target"
    );
    dispatch_key(cx, "escape");
    cx.update_window(window, |_, w, cx| {
        w.draw(cx).clear();
    })
    .expect("draw after closing settings with Escape");
    let after_settings_close = cx
        .update_window(window, |_, w, cx| {
            app.read_with(cx, |app, cx| {
                !app.settings_open && app.thread_pane.read(cx).focus_handle.is_focused(w)
            })
        })
        .expect("check thread focus restored after closing settings");
    assert!(
        after_settings_close,
        "closing settings must restore focus to the workspace rather than the vanished onboarding modal"
    );
    app.update(cx, |app, cx| {
        app.thread_pane.update(cx, |pane, cx| {
            pane.composer.clear();
            cx.notify();
        });
    })
    .expect("clear synthetic draft");

    println!(
        "SETTINGS_OVERLAY_REAL_EVENTS_PROOF ok=true real_keystrokes=true ime_draft_preserved=true no_stale_save=true enter_space_isolated=true full_tab_shift_tab_wrap=true cmd_f=true esc_close=true qr_opt_in_reopen=true nav_dismiss=true focus_restore=true"
    );
}
