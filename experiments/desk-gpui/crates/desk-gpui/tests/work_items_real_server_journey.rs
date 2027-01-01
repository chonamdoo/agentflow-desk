use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use desk_protocol::{DeskClient, DeskConfig, HostMode};
use gpui::{
    AppContext, AsyncApp, Bounds, Entity, Pixels, Point, WindowBounds, WindowOptions, size,
};
use serde_json::{Value, json};

use crate::backend::{BackendController, BackendMsg, ConnectionMode};
use crate::bench::BenchTracker;
use crate::cli::Args;
use crate::icons::DeskAssets;
use crate::{DeskApp, build_app_keybindings, platform_titlebar_options};

static TEMP_SEQ: AtomicU64 = AtomicU64::new(1);

struct Journey {
    root: PathBuf,
    server: Mutex<Option<Child>>,
}

impl Journey {
    fn stop_server(&self) {
        if let Some(mut child) = self.server.lock().unwrap().take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }

    fn cleanup(&self) {
        self.stop_server();
        if let Err(err) = fs::remove_dir_all(&self.root) {
            eprintln!("WORK_ITEMS_JOURNEY cleanup failed: {err}");
            std::process::exit(1);
        }
    }
}

fn make_temp_dir(prefix: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("{prefix}-{}-{nanos}-{seq}", std::process::id()));
    fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

fn write_fake_cli(dir: &Path) -> PathBuf {
    let cli_path = dir.join("claude");
    let script = r#"#!/bin/sh
set -eu
if [ "${1:-}" = "auth" ] && [ "${2:-}" = "status" ]; then
  printf '%s\n' '{"loggedIn":true,"authMethod":"claude.ai","apiProvider":"firstParty","apiKeySource":"none","subscriptionType":"max","accountId":"acct-wi-e2e-synthetic","orgId":"org-wi-e2e-synthetic"}'
  exit 0
fi
case "$*" in
  *--version*)
    printf 'claude 2.1.100 (Claude Code)\n'
    exit 0
    ;;
  *--output-format*)
    printf '%s\n' '{"type":"system","subtype":"init","session_id":"cl-wi-1"}'
    printf '%s\n' '{"type":"result","subtype":"success","is_error":false,"result":"할 일 여정 준비 완료","session_id":"cl-wi-1"}'
    ;;
  *)
    printf '{"models":[{"value":"claude-sonnet-4-6","displayName":"Sonnet 4.6"}]}\n'
    ;;
esac
"#;
    fs::write(&cli_path, script).expect("write fake cli");
    fs::set_permissions(&cli_path, fs::Permissions::from_mode(0o755)).expect("chmod cli");
    cli_path
}

fn init_git_repo(dir: &Path) {
    fs::create_dir_all(dir).expect("mkdir repo");
    for args in [
        &["init", "-b", "main"][..],
        &["config", "user.name", "WorkItems Test"],
        &["config", "user.email", "workitems@example.com"],
    ] {
        let st = Command::new("git")
            .args(args)
            .current_dir(dir)
            .status()
            .expect("git init");
        assert!(st.success(), "git {args:?} failed");
    }
    fs::write(dir.join("README.md"), "# work items repo\n").expect("write README");
    for args in [&["add", "README.md"][..], &["commit", "-m", "init"]] {
        let st = Command::new("git")
            .args(args)
            .current_dir(dir)
            .status()
            .expect("git commit");
        assert!(st.success(), "git {args:?} failed");
    }
}

fn seed_settings(data_dir: &Path, cli_bin: &Path) {
    fs::create_dir_all(data_dir).expect("mkdir data_dir");
    let settings = json!({
        "setupCompleted": true,
        "setup": { "completed": true },
        "providers": {
            "claude": { "path": cli_bin.display().to_string() },
            "allowlist": [
                { "provider": "claude", "model": "claude-sonnet-4-6", "account": "default" }
            ]
        }
    });
    fs::write(
        data_dir.join("settings.json"),
        serde_json::to_string_pretty(&settings).expect("encode settings"),
    )
    .expect("write settings.json");
}

fn start_isolated_server(journey: &Journey, token: &str) -> String {
    let root = &journey.root;
    let data_dir = &root.join("data");
    let lock_home = &root.join("lock-home");
    let cli_bin = &root.join("bin/claude");
    fs::create_dir_all(lock_home).expect("mkdir lock_home");
    let state_root = root.join("af-state-root");
    fs::create_dir_all(&state_root).expect("mkdir state_root");
    let mut cmd = Command::new(crate::test_server_bin::af_desk_server_bin());
    cmd.arg("--host")
        .arg("127.0.0.1")
        .arg("--port")
        .arg("0")
        .arg("--data-dir")
        .arg(data_dir)
        .arg("--lock-home")
        .arg(lock_home)
        .arg("--migrations-dir")
        .arg(crate::test_server_bin::migrations_dir())
        .env("AFDESK_TOKEN", token)
        .env("AFDESK_HOME", data_dir)
        .env("AF_DESK_HOME", data_dir)
        .env("HOME", lock_home)
        .env_remove("AF_BIN")
        .env("AFDESK_DISABLE_LIVE_MODEL_DISCOVERY", "1")
        .env("AFDESK_TEST_GH_BIN", root.join("absent"))
        .env("AFDESK_TEST_DISCOVERY_BIN_CLAUDE", cli_bin)
        .env("AFDESK_TEST_DISCOVERY_BIN_CODEX", root.join("absent"))
        .env("AFDESK_TEST_DISCOVERY_BIN_AGY", root.join("absent"))
        .env("AGENT_FLOW_STATE_ROOT", &state_root)
        .env(
            "PATH",
            format!("{}:/usr/bin:/bin", root.join("bin").display()),
        )
        .env_remove("AGY_HOME")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit());

    let mut child = cmd.spawn().expect("spawn af-desk-server");
    let stdout = child.stdout.take().expect("server stdout");
    *journey.server.lock().unwrap() = Some(child);
    let mut reader = BufReader::new(stdout);
    let mut line = String::new();
    let n = reader.read_line(&mut line).expect("read ready line");
    assert!(n > 0, "af-desk-server exited before ready JSON");
    let ready: Value = serde_json::from_str(line.trim()).expect("parse ready JSON");
    assert_eq!(ready["ready"], json!(true), "unexpected ready: {ready}");
    let port = ready["port"].as_u64().expect("ready port");
    std::thread::spawn(move || {
        let mut sink = String::new();
        while reader.read_line(&mut sink).unwrap_or(0) > 0 {
            sink.clear();
        }
    });
    format!("http://127.0.0.1:{port}")
}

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
        .set_read_timeout(Some(Duration::from_secs(15)))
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
    let trimmed = body_raw.trim();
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
        serde_json::from_str(trimmed).unwrap_or(Value::Null)
    };
    (status, parsed)
}

fn wait_server_session_idle(base_url: &str, token: &str, sid: &str) {
    let started = Instant::now();
    let mut last = Value::Null;
    while started.elapsed() < Duration::from_secs(20) {
        let (st, snap) = http_json(
            base_url,
            "GET",
            &format!("/api/sessions/{sid}"),
            token,
            None,
        );
        if st == 200
            && snap["session"]["status"] == "idle"
            && snap["items"]
                .as_array()
                .is_some_and(|items| !items.is_empty())
        {
            return;
        }
        last = snap;
        std::thread::sleep(Duration::from_millis(30));
    }
    panic!(
        "timed out waiting for work-items session {sid} idle with messages: status={} items={}",
        last["session"]["status"],
        last["items"].as_array().map_or(0, Vec::len)
    );
}

async fn wait_for(
    cx: &mut AsyncApp,
    label: &str,
    timeout: Duration,
    mut pred: impl FnMut(&mut AsyncApp) -> bool,
) {
    let started = Instant::now();
    while !pred(cx) {
        assert!(started.elapsed() < timeout, "timed out waiting for {label}");
        cx.background_executor()
            .timer(Duration::from_millis(25))
            .await;
    }
}

fn observe_frame(
    cx: &mut AsyncApp,
    window: gpui::AnyWindowHandle,
) -> Vec<gpui::observe::ObservedNode> {
    window
        .update(cx, |_, win, cx| {
            win.observe_begin();
            win.draw(cx).clear();
            win.observe_take()
        })
        .expect("observe window frame")
}

fn find_visible_node_center(
    nodes: &[gpui::observe::ObservedNode],
    id: &str,
) -> Option<Point<Pixels>> {
    let node = nodes.iter().find(|n| n.id.as_deref() == Some(id))?;
    let b = node.bounds;
    let zero = Pixels::from(0.0);
    let slop = Pixels::from(1.0);
    if b.size.width > zero
        && b.size.height > zero
        && b.left() + slop >= node.clip.left()
        && b.right() <= node.clip.right() + slop
        && b.top() + slop >= node.clip.top()
        && b.bottom() <= node.clip.bottom() + slop
    {
        Some(b.center())
    } else {
        None
    }
}

async fn wait_for_visible_node_center(
    cx: &mut AsyncApp,
    window: gpui::AnyWindowHandle,
    id: &str,
    label: &str,
) -> Point<Pixels> {
    let started = Instant::now();
    loop {
        let nodes = observe_frame(cx, window);
        if let Some(center) = find_visible_node_center(&nodes, id) {
            return center;
        }
        if started.elapsed() >= Duration::from_secs(15) {
            let matching = nodes
                .iter()
                .find(|n| n.id.as_deref() == Some(id))
                .map(|n| format!("bounds={:?} clip={:?}", n.bounds, n.clip));
            let wi_ids: Vec<_> = nodes
                .iter()
                .filter_map(|n| n.id.as_deref())
                .filter(|s| s.contains("work-item"))
                .collect();
            panic!(
                "timed out waiting for visible selector '{id}' ({label}); match={matching:?}; work_item_ids={wi_ids:?}"
            );
        }
        cx.background_executor()
            .timer(Duration::from_millis(25))
            .await;
    }
}

fn press_and_release(win: &mut gpui::Window, cx: &mut gpui::App, position: Point<Pixels>) {
    use gpui::{
        Modifiers, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, PlatformInput,
    };
    let modifiers = Modifiers::default();
    win.observe_dispatch_event(
        PlatformInput::MouseMove(MouseMoveEvent {
            position,
            pressed_button: None,
            modifiers,
        }),
        cx,
    );
    win.observe_dispatch_event(
        PlatformInput::MouseDown(MouseDownEvent {
            button: MouseButton::Left,
            position,
            modifiers,
            click_count: 1,
            first_mouse: false,
        }),
        cx,
    );
    win.observe_dispatch_event(
        PlatformInput::MouseUp(MouseUpEvent {
            button: MouseButton::Left,
            position,
            modifiers,
            click_count: 1,
        }),
        cx,
    );
}

async fn click_selector(cx: &mut AsyncApp, window: gpui::AnyWindowHandle, id: &str, label: &str) {
    let center = wait_for_visible_node_center(cx, window, id, label).await;
    window
        .update(cx, |_, win, cx| {
            press_and_release(win, cx, center);
            win.draw(cx).clear();
        })
        .expect("dispatch click on selector");
}

fn dispatch_text(cx: &mut AsyncApp, window: gpui::AnyWindowHandle, text: &str) {
    use gpui::{Keystroke, Modifiers};
    window
        .update(cx, |_, win, cx| {
            for ch in text.chars() {
                let s = ch.to_string();
                win.dispatch_keystroke(
                    Keystroke {
                        modifiers: Modifiers::default(),
                        key: s.clone(),
                        key_char: Some(s),
                    },
                    cx,
                );
            }
            win.draw(cx).clear();
        })
        .expect("dispatch text keystrokes");
}

fn work_items_bar_contains_text(nodes: &[gpui::observe::ObservedNode], needle: &str) -> bool {
    let Some(bar) = nodes
        .iter()
        .find(|n| n.id.as_deref() == Some("thread-work-items-bar"))
    else {
        return false;
    };
    nodes.iter().any(|n| {
        n.bounds.top() >= bar.bounds.top()
            && n.bounds.bottom() <= bar.bounds.bottom()
            && n.text.as_ref().is_some_and(|t| t.text.contains(needle))
    })
}

fn mcp_upsert_work_item(
    base_url: &str,
    token: &str,
    sid: &str,
    title: &str,
    verbatim_constraint: Option<&str>,
) -> (u16, Value) {
    let mut args = json!({
        "sessionId": sid,
        "title": title,
    });
    if let Some(constraint) = verbatim_constraint {
        args["verbatimConstraint"] = json!(constraint);
    }
    http_json(
        base_url,
        "POST",
        "/mcp",
        token,
        Some(&json!({
            "jsonrpc": "2.0",
            "id": 3359,
            "method": "tools/call",
            "params": {
                "name": "desk_session_work_items_upsert",
                "arguments": args
            }
        })),
    )
}

fn mcp_transition_work_item(
    base_url: &str,
    token: &str,
    sid: &str,
    item_id: &str,
    status: &str,
    expected_revision: i64,
    done_evidence: Option<&str>,
) -> (u16, Value) {
    let mut args = json!({
        "sessionId": sid,
        "itemId": item_id,
        "status": status,
        "expectedRevision": expected_revision,
    });
    if let Some(evidence) = done_evidence {
        args["doneEvidence"] = json!(evidence);
    }
    http_json(
        base_url,
        "POST",
        "/mcp",
        token,
        Some(&json!({
            "jsonrpc": "2.0",
            "id": 3360,
            "method": "tools/call",
            "params": {
                "name": "desk_session_work_items_transition",
                "arguments": args
            }
        })),
    )
}

fn find_server_work_item(base_url: &str, token: &str, sid: &str, item_id: &str) -> Option<Value> {
    let (st, resp) = http_json(
        base_url,
        "GET",
        &format!("/api/sessions/{sid}/work-items"),
        token,
        None,
    );
    assert_eq!(st, 200, "GET work-items HTTP {st}: {resp}");
    resp["workItems"]
        .as_array()
        .expect("workItems array")
        .iter()
        .find(|item| item["id"].as_str() == Some(item_id))
        .cloned()
}

fn displayed_row_index(cx: &mut AsyncApp, app: &Entity<DeskApp>, item_id: &str) -> usize {
    app.read_with(cx, |app, cx| {
        let pane = app.thread_pane.read(cx);
        let displayed = crate::thread_pane::filter_displayed_work_items(
            &pane.work_items,
            pane.work_items_show_closed,
        );
        displayed
            .iter()
            .position(|w| w.id == item_id)
            .unwrap_or_else(|| panic!("work item {item_id} missing from displayed list"))
    })
    .expect("read displayed work item row index")
}

async fn scroll_work_item_selector_into_view(
    cx: &mut AsyncApp,
    window: gpui::AnyWindowHandle,
    app: &Entity<DeskApp>,
    selector: &str,
) {
    let nodes = observe_frame(cx, window);
    let Some(node) = nodes.iter().find(|n| n.id.as_deref() == Some(selector)) else {
        return;
    };
    let slop = Pixels::from(1.0);
    let above = node.bounds.top() + slop < node.clip.top();
    let below = node.bounds.bottom() > node.clip.bottom() + slop;
    if !above && !below {
        return;
    }
    window
        .update(cx, |_, win, cx| {
            win.draw(cx).clear();
            let handle = app
                .read(cx)
                .thread_pane
                .read(cx)
                .work_items_scroll_handle
                .clone();
            let current_y = handle.offset().y;
            let max_y = handle.max_offset().height;
            let next_y = if above {
                (current_y + (node.clip.top() - node.bounds.top()) + slop).min(Pixels::from(0.0))
            } else {
                (current_y - (node.bounds.bottom() - node.clip.bottom()) - slop).max(-max_y)
            };
            handle.set_offset(Point::new(Pixels::from(0.0), next_y));
            win.draw(cx).clear();
        })
        .expect("scroll work items list to reveal selector");
}

async fn ensure_expanded(cx: &mut AsyncApp, window: gpui::AnyWindowHandle, app: &Entity<DeskApp>) {
    let expanded = app
        .read_with(cx, |app, cx| app.thread_pane.read(cx).work_items_expanded)
        .unwrap_or(false);
    if !expanded {
        click_selector(cx, window, "work-items-toggle", "할 일 펼치기 단추").await;
        wait_for(cx, "work items expanded", Duration::from_secs(5), |cx| {
            app.read_with(cx, |app, cx| app.thread_pane.read(cx).work_items_expanded)
                .unwrap_or(false)
        })
        .await;
    }
}

async fn step_add_and_sync_remote_work_items(
    cx: &mut AsyncApp,
    window: gpui::AnyWindowHandle,
    app: &Entity<DeskApp>,
    base_url: &str,
    token: &str,
    sid: &str,
) -> (String, String) {
    let human_title = "저장 방식 확인";
    let human_constraint = "30번 저장 유지";
    click_selector(cx, window, "work-items-add-toggle", "할 일 넣기 단추").await;
    click_selector(cx, window, "work-item-title-input", "할 일 제목 입력 칸").await;
    dispatch_text(cx, window, human_title);
    click_selector(
        cx,
        window,
        "work-item-constraint-input",
        "할 일 조건 입력 칸",
    )
    .await;
    dispatch_text(cx, window, human_constraint);
    click_selector(cx, window, "work-item-create-submit", "할 일 넣기 제출").await;

    wait_for(
        cx,
        "human-created work item displayed on screen",
        Duration::from_secs(15),
        |cx| {
            app.read_with(cx, |app, cx| {
                app.thread_pane.read(cx).work_items.iter().any(|w| {
                    w.title == human_title
                        && w.verbatim_constraint.as_deref() == Some(human_constraint)
                        && w.status == "open"
                        && w.revision == 1
                })
            })
            .unwrap_or(false)
        },
    )
    .await;
    let human_item_id = app
        .read_with(cx, |app, cx| {
            app.thread_pane
                .read(cx)
                .work_items
                .iter()
                .find(|w| w.title == human_title)
                .expect("human work item")
                .id
                .clone()
        })
        .expect("read human_item_id");
    let server_human = find_server_work_item(base_url, token, sid, &human_item_id)
        .expect("second device GET must include human work item");
    assert_eq!(server_human["title"], human_title);
    assert_eq!(server_human["verbatimConstraint"], human_constraint);
    assert_eq!(server_human["status"], "open");
    assert_eq!(server_human["revision"], 1);

    let remote_title = "다른 기기 할 일";
    let (st_remote, remote_json) = http_json(
        base_url,
        "POST",
        &format!("/api/sessions/{sid}/work-items"),
        token,
        Some(&json!({
            "title": remote_title,
            "verbatimConstraint": "자동 동기화 확인",
            "idempotencyKey": "wi-journey-remote-1",
        })),
    );
    assert!(
        st_remote == 200 || st_remote == 201,
        "remote POST work-item HTTP {st_remote}: {remote_json}"
    );
    let remote_item_id = remote_json["workItem"]["id"]
        .as_str()
        .expect("remote workItem id")
        .to_string();
    wait_for(
        cx,
        "remote REST work item pushed without manual refresh",
        Duration::from_secs(15),
        |cx| {
            app.read_with(cx, |app, cx| {
                app.thread_pane.read(cx).work_items.iter().any(|w| {
                    w.id == remote_item_id
                        && w.title == remote_title
                        && w.verbatim_constraint.as_deref() == Some("자동 동기화 확인")
                        && w.status == "open"
                        && w.revision == 1
                })
            })
            .unwrap_or(false)
        },
    )
    .await;
    ensure_expanded(cx, window, app).await;
    let _ = wait_for_visible_node_center(cx, window, "work-item-row-0", "첫 할 일 줄").await;
    let _ = wait_for_visible_node_center(cx, window, "work-item-row-1", "둘째 할 일 줄").await;
    (human_item_id, remote_item_id)
}

async fn step_mcp_done_report_complete_and_reject_revert(
    cx: &mut AsyncApp,
    window: gpui::AnyWindowHandle,
    app: &Entity<DeskApp>,
    base_url: &str,
    token: &str,
    sid: &str,
    human_item_id: &str,
) -> String {
    let (st_prot, prot_resp) =
        mcp_transition_work_item(base_url, token, sid, human_item_id, "in_progress", 1, None);
    assert_eq!(
        st_prot, 200,
        "MCP human-protected HTTP {st_prot}: {prot_resp}"
    );
    assert_eq!(
        prot_resp["error"]["data"]["code"], "work_item_human_protected",
        "human-created item must be protected from AgentMcp: {prot_resp}"
    );

    let agent_title = "AI 진행 보고 항목";
    let (st_upsert, upsert_resp) = mcp_upsert_work_item(
        base_url,
        token,
        sid,
        agent_title,
        Some("보고 근거 표시 확인"),
    );
    assert_eq!(st_upsert, 200, "MCP upsert HTTP {st_upsert}: {upsert_resp}");
    assert!(
        upsert_resp.get("error").is_none(),
        "MCP upsert error: {upsert_resp}"
    );
    let agent_item_id = upsert_resp["result"]["structuredContent"]["workItem"]["id"]
        .as_str()
        .expect("agent workItem id")
        .to_string();
    wait_for(
        cx,
        "MCP-created work item pushed without manual refresh",
        Duration::from_secs(15),
        |cx| {
            app.read_with(cx, |app, cx| {
                app.thread_pane
                    .read(cx)
                    .work_items
                    .iter()
                    .any(|w| w.id == agent_item_id && w.status == "open" && w.revision == 1)
            })
            .unwrap_or(false)
        },
    )
    .await;

    let report_evidence = "cargo test 통과 · 저장 30회 확인";
    let (st_mcp, mcp_ok) = mcp_transition_work_item(
        base_url,
        token,
        sid,
        &agent_item_id,
        "in_progress",
        1,
        Some(report_evidence),
    );
    assert_eq!(st_mcp, 200, "MCP in_progress HTTP {st_mcp}: {mcp_ok}");
    assert!(
        mcp_ok.get("error").is_none(),
        "MCP in_progress error: {mcp_ok}"
    );
    assert_eq!(
        mcp_ok["result"]["structuredContent"]["workItem"]["status"],
        "in_progress"
    );
    assert_eq!(
        mcp_ok["result"]["structuredContent"]["workItem"]["doneReport"]["evidence"],
        report_evidence
    );
    assert_eq!(
        mcp_ok["result"]["structuredContent"]["workItem"]["revision"],
        2
    );
    wait_for(
        cx,
        "MCP in_progress status and doneReport reflected on screen",
        Duration::from_secs(15),
        |cx| {
            let state_ok = app
                .read_with(cx, |app, cx| {
                    app.thread_pane.read(cx).work_items.iter().any(|w| {
                        w.id == agent_item_id
                            && w.status == "in_progress"
                            && w.revision == 2
                            && w.done_report
                                .as_ref()
                                .is_some_and(|r| r.evidence == report_evidence)
                    })
                })
                .unwrap_or(false);
            let nodes = observe_frame(cx, window);
            state_ok
                && work_items_bar_contains_text(&nodes, "진행 중")
                && work_items_bar_contains_text(&nodes, "AI 완료 보고")
                && work_items_bar_contains_text(&nodes, report_evidence)
        },
    )
    .await;

    let agent_idx = displayed_row_index(cx, app, &agent_item_id);
    let agent_confirm_id = format!("work-item-confirm-{agent_idx}");
    scroll_work_item_selector_into_view(cx, window, app, &agent_confirm_id).await;
    click_selector(cx, window, &agent_confirm_id, "할 일 완료 처리 단추").await;
    wait_for(
        cx,
        "human completion verified_done clears doneReport on screen",
        Duration::from_secs(15),
        |cx| {
            app.read_with(cx, |app, cx| {
                app.thread_pane.read(cx).work_items.iter().any(|w| {
                    w.id == agent_item_id
                        && w.status == "verified_done"
                        && w.evidence_ref.as_deref() == Some("user_confirmed")
                        && w.done_report.is_none()
                        && w.revision == 3
                })
            })
            .unwrap_or(false)
        },
    )
    .await;
    let server_done = find_server_work_item(base_url, token, sid, &agent_item_id)
        .expect("server item after completion");
    assert_eq!(server_done["status"], "verified_done");
    assert_eq!(server_done["evidenceRef"], "user_confirmed");
    assert!(server_done["doneReport"].is_null());
    assert_eq!(server_done["revision"], 3);

    let (st_missing_rev, missing_rev_resp) = http_json(
        base_url,
        "PATCH",
        &format!("/api/sessions/{sid}/work-items/{agent_item_id}"),
        token,
        Some(&json!({ "status": "open" })),
    );
    assert_eq!(
        st_missing_rev, 409,
        "missing expectedRevision must return 409: {missing_rev_resp}"
    );
    assert_eq!(
        missing_rev_resp["error"]["code"], "work_item_revision_conflict",
        "unexpected missing expectedRevision body: {missing_rev_resp}"
    );

    let (st_revert, revert_resp) =
        mcp_transition_work_item(base_url, token, sid, &agent_item_id, "open", 3, None);
    assert_eq!(st_revert, 200, "MCP revert HTTP {st_revert}: {revert_resp}");
    assert_eq!(
        revert_resp["error"]["data"]["code"], "mcp_terminal_status_locked",
        "unexpected MCP revert response: {revert_resp}"
    );
    click_selector(cx, window, "work-items-toggle-closed", "완료·제외 보기").await;
    wait_for(
        cx,
        "closed work items toggle enabled",
        Duration::from_secs(10),
        |cx| {
            app.read_with(cx, |app, cx| {
                app.thread_pane.read(cx).work_items_show_closed
            })
            .unwrap_or(false)
        },
    )
    .await;
    let done_idx = displayed_row_index(cx, app, &agent_item_id);
    let done_row_id = format!("work-item-row-{done_idx}");
    scroll_work_item_selector_into_view(cx, window, app, &done_row_id).await;
    let _ = wait_for_visible_node_center(cx, window, &done_row_id, "완료된 할 일 줄").await;
    agent_item_id
}

async fn step_reopen_completed_and_verify_history(
    cx: &mut AsyncApp,
    window: gpui::AnyWindowHandle,
    app: &Entity<DeskApp>,
    base_url: &str,
    token: &str,
    sid: &str,
    agent_item_id: &str,
) {
    let done_idx = displayed_row_index(cx, app, agent_item_id);
    click_selector(
        cx,
        window,
        &format!("work-item-more-{done_idx}"),
        "완료된 할 일 더 보기 단추",
    )
    .await;
    click_selector(cx, window, "work-item-menu-open", "완료된 할 일 다시 열기").await;
    wait_for(
        cx,
        "reopened work item returns to open status at revision 4",
        Duration::from_secs(15),
        |cx| {
            app.read_with(cx, |app, cx| {
                app.thread_pane.read(cx).work_items.iter().any(|w| {
                    w.id == agent_item_id
                        && w.status == "open"
                        && w.revision == 4
                        && w.done_report.is_none()
                })
            })
            .unwrap_or(false)
        },
    )
    .await;
    let server_reopened = find_server_work_item(base_url, token, sid, agent_item_id)
        .expect("server item after reopen");
    assert_eq!(server_reopened["status"], "open");
    assert_eq!(server_reopened["revision"], 4);

    click_selector(cx, window, "work-items-history-toggle", "바뀐 기록 열기").await;
    wait_for(
        cx,
        "audit history panel loads real entries and collapses list mutually exclusively",
        Duration::from_secs(15),
        |cx| {
            let state_ok = app
                .read_with(cx, |app, cx| {
                    let pane = app.thread_pane.read(cx);
                    pane.work_items_history_open
                        && !pane.work_items_expanded
                        && !pane.work_item_add_open
                        && !pane.work_items_history_loading
                        && pane.work_items_history_error.is_none()
                        && pane
                            .work_items_history
                            .iter()
                            .any(|e| e.work_item_id == agent_item_id && e.revision == 4)
                })
                .unwrap_or(false);
            let nodes = observe_frame(cx, window);
            state_ok
                && find_visible_node_center(&nodes, "work-items-history-panel").is_some()
                && work_items_bar_contains_text(&nodes, "완료 → 대기")
        },
    )
    .await;
    click_selector(cx, window, "work-items-history-toggle", "바뀐 기록 닫기").await;
}

async fn step_stale_revision_conflict_refreshes_with_korean_notice(
    cx: &mut AsyncApp,
    window: gpui::AnyWindowHandle,
    app: &Entity<DeskApp>,
    base_url: &str,
    token: &str,
    sid: &str,
    remote_item_id: &str,
) {
    ensure_expanded(cx, window, app).await;
    let remote_idx = displayed_row_index(cx, app, remote_item_id);
    let remote_more_id = format!("work-item-more-{remote_idx}");
    scroll_work_item_selector_into_view(cx, window, app, &remote_more_id).await;
    click_selector(cx, window, &remote_more_id, "할 일 더 보기 단추").await;
    let _ = wait_for_visible_node_center(
        cx,
        window,
        "work-item-menu-in_progress",
        "더 보기 진행 중 항목",
    )
    .await;

    let (st_bump, bump_resp) = http_json(
        base_url,
        "PATCH",
        &format!("/api/sessions/{sid}/work-items/{remote_item_id}"),
        token,
        Some(&json!({ "status": "blocked", "expectedRevision": 1 })),
    );
    assert_eq!(st_bump, 200, "remote bump HTTP {st_bump}: {bump_resp}");
    assert_eq!(bump_resp["workItem"]["status"], "blocked");
    assert_eq!(bump_resp["workItem"]["revision"], 2);
    wait_for(
        cx,
        "screen receives remote blocked revision 2 while menu holds revision 1",
        Duration::from_secs(15),
        |cx| {
            app.read_with(cx, |app, cx| {
                app.thread_pane
                    .read(cx)
                    .work_items
                    .iter()
                    .any(|w| w.id == remote_item_id && w.status == "blocked" && w.revision == 2)
            })
            .unwrap_or(false)
        },
    )
    .await;

    click_selector(
        cx,
        window,
        "work-item-menu-in_progress",
        "낡은 버전으로 진행 중 전환",
    )
    .await;
    wait_for(
        cx,
        "409 revision conflict notice shown and latest blocked state retained",
        Duration::from_secs(15),
        |cx| {
            let state_ok = app
                .read_with(cx, |app, cx| {
                    let pane = app.thread_pane.read(cx);
                    pane.work_items_error
                        .as_deref()
                        .is_some_and(|msg| msg.contains("다른 기기나 AI가 먼저"))
                        && pane.work_items.iter().any(|w| {
                            w.id == remote_item_id && w.status == "blocked" && w.revision == 2
                        })
                })
                .unwrap_or(false);
            state_ok
                && find_visible_node_center(&observe_frame(cx, window), "work-items-error-banner")
                    .is_some()
        },
    )
    .await;
    let server_after = find_server_work_item(base_url, token, sid, remote_item_id)
        .expect("server item after 409 conflict");
    assert_eq!(server_after["status"], "blocked");
    assert_eq!(server_after["revision"], 2);
}

async fn step_real_session_switch_and_connection_replacement(
    cx: &mut AsyncApp,
    app: &Entity<DeskApp>,
    backend: &Arc<BackendController>,
    ui_tx: &async_channel::Sender<BackendMsg>,
    base_url: &str,
    token: &str,
    sids: (&str, &str),
) {
    let (sid_a, sid_b) = sids;
    let _ = ui_tx.try_send(BackendMsg::SelectSession(sid_b.to_string()));
    wait_for(
        cx,
        "switched cleanly to session B without session A work items",
        Duration::from_secs(15),
        |cx| {
            app.read_with(cx, |app, cx| {
                let pane = app.thread_pane.read(cx);
                pane.session_id.as_deref() == Some(sid_b)
                    && pane.visible_work_items().is_empty()
                    && !pane.work_item_add_open
                    && !pane.work_items_history_open
            })
            .unwrap_or(false)
        },
    )
    .await;

    let (st_b, b_json) = http_json(
        base_url,
        "POST",
        &format!("/api/sessions/{sid_b}/work-items"),
        token,
        Some(&json!({
            "title": "세션 B 전용 할 일",
            "idempotencyKey": "wi-journey-sess-b-1",
        })),
    );
    assert!(
        st_b == 200 || st_b == 201,
        "session B POST HTTP {st_b}: {b_json}"
    );
    wait_for(
        cx,
        "session B receives its own work item",
        Duration::from_secs(15),
        |cx| {
            app.read_with(cx, |app, cx| {
                app.thread_pane
                    .read(cx)
                    .visible_work_items()
                    .iter()
                    .any(|w| w.title == "세션 B 전용 할 일")
            })
            .unwrap_or(false)
        },
    )
    .await;

    let old_gen = backend.connection_generation();
    let replacement = DeskClient::new(DeskConfig::new(base_url, token).expect("replacement cfg"))
        .expect("client");
    backend.connect_client(replacement);
    let new_gen = backend.connection_generation();
    assert_ne!(old_gen, new_gen);
    let _ = ui_tx.try_send(BackendMsg::SelectSession(sid_a.to_string()));
    wait_for(
        cx,
        "returned to session A after real connection replacement",
        Duration::from_secs(15),
        |cx| {
            app.read_with(cx, |app, cx| {
                let pane = app.thread_pane.read(cx);
                pane.session_id.as_deref() == Some(sid_a)
                    && pane
                        .visible_work_items()
                        .iter()
                        .any(|w| w.title == "저장 방식 확인")
                    && pane
                        .visible_work_items()
                        .iter()
                        .all(|w| w.title != "세션 B 전용 할 일")
            })
            .unwrap_or(false)
        },
    )
    .await;
}

pub fn run() {
    let journey = Arc::new(Journey {
        root: make_temp_dir("af-wi-gpui-journey"),
        server: Mutex::new(None),
    });
    let panic_journey = Arc::clone(&journey);
    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        default_hook(info);
        panic_journey.cleanup();
        std::process::exit(1);
    }));
    let root = &journey.root;
    let data_dir = root.join("data");
    let bin_dir = root.join("bin");
    let repo_dir = root.join("demo-repo");
    fs::create_dir_all(&bin_dir).expect("mkdir bin_dir");
    init_git_repo(&repo_dir);
    let cli_bin = write_fake_cli(&bin_dir);
    seed_settings(&data_dir, &cli_bin);

    let host_token = "wi-gpui-journey-token-0123456789";
    let base_url = start_isolated_server(&journey, host_token);

    let (st_proj, proj_json) = http_json(
        &base_url,
        "POST",
        "/api/projects",
        host_token,
        Some(&json!({ "name": "wi-demo-repo", "path": repo_dir.display().to_string() })),
    );
    assert!(
        st_proj == 200 || st_proj == 201,
        "create project: {st_proj} {proj_json}"
    );
    let project_id = proj_json["project"]["id"]
        .as_str()
        .or_else(|| proj_json["id"].as_str())
        .expect("project_id")
        .to_string();

    let create_session = |title: &str| {
        let (st_sess, sess_json) = http_json(
            &base_url,
            "POST",
            "/api/sessions",
            host_token,
            Some(&json!({
                "projectId": project_id,
                "provider": "claude",
                "model": "claude-sonnet-4-6",
                "role": "worker",
                "title": title,
                "cwd": repo_dir.display().to_string(),
            })),
        );
        assert!(
            st_sess == 200 || st_sess == 201,
            "create session {title}: {st_sess} {sess_json}"
        );
        sess_json["sessionId"]
            .as_str()
            .or_else(|| sess_json["session"]["id"].as_str())
            .expect("session_id")
            .to_string()
    };
    let sid_a = create_session("할 일 여정 세션 A");
    let sid_b = create_session("할 일 여정 세션 B");
    let (st_msg, msg_json) = http_json(
        &base_url,
        "POST",
        &format!("/api/sessions/{sid_a}/messages"),
        host_token,
        Some(&json!({ "text": "할 일 여정을 시작한다." })),
    );
    assert_eq!(st_msg, 200, "send initial message: {msg_json}");
    wait_server_session_idle(&base_url, host_token, &sid_a);

    let runtime = Arc::new(
        tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .expect("tokio runtime"),
    );
    let (ui_tx, ui_rx) = async_channel::unbounded();
    let backend = Arc::new(BackendController::new(Arc::clone(&runtime), ui_tx.clone()));
    let client =
        DeskClient::new(DeskConfig::new(&base_url, host_token).expect("cfg")).expect("client");
    backend.connect_client(client);
    let bench = Arc::new(Mutex::new(BenchTracker::start_from(
        Instant::now(),
        None,
        None,
    )));
    let args = <Args as clap::Parser>::parse_from(["desk-gpui"]);
    let journey_completed = Arc::new(AtomicBool::new(false));
    let journey_completed_app = Arc::clone(&journey_completed);

    gpui::Application::new()
        .with_assets(DeskAssets)
        .run(move |cx: &mut gpui::App| {
            cx.bind_keys(build_app_keybindings());
            let backend_for_win = Arc::clone(&backend);
            let args_win = args.clone();
            let window_bounds = WindowBounds::Windowed(Bounds::new(
                Point::new(Pixels::from(-20000.0), Pixels::from(-20000.0)),
                size(Pixels::from(1440.0), Pixels::from(900.0)),
            ));
            let entity_slot: Arc<Mutex<Option<Entity<DeskApp>>>> = Arc::new(Mutex::new(None));
            let entity_slot_init = Arc::clone(&entity_slot);
            let app_handle = cx
                .open_window(
                    WindowOptions {
                        window_bounds: Some(window_bounds),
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
                                &args_win,
                                backend_for_win,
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
                        *entity_slot_init.lock().expect("entity_slot") = Some(entity.clone());
                        entity
                    },
                )
                .expect("open hidden DeskApp window");
            let window: gpui::AnyWindowHandle = app_handle.into();
            let app_entity = entity_slot
                .lock()
                .expect("entity_slot")
                .take()
                .expect("DeskApp entity");

            cx.spawn(async move |cx: &mut AsyncApp| {
                wait_for(
                    cx,
                    "session metadata loaded",
                    Duration::from_secs(15),
                    |cx| {
                        app_entity
                            .read_with(cx, |app, _| {
                                app.sessions_meta.contains_key(&sid_a)
                                    && app.sessions_meta.contains_key(&sid_b)
                            })
                            .unwrap_or(false)
                    },
                )
                .await;
                let _ = ui_tx.try_send(BackendMsg::SelectSession(sid_a.clone()));
                wait_for(
                    cx,
                    "active writable session A ready for work items",
                    Duration::from_secs(15),
                    |cx| {
                        app_entity
                            .read_with(cx, |app, cx| {
                                let pane = app.thread_pane.read(cx);
                                pane.session_id.as_deref() == Some(sid_a.as_str())
                                    && pane.can_mutate_work_items()
                                    && !pane.loading
                                    && !pane.items.is_empty()
                            })
                            .unwrap_or(false)
                    },
                )
                .await;

                let (human_item_id, remote_item_id) = step_add_and_sync_remote_work_items(
                    cx,
                    window,
                    &app_entity,
                    &base_url,
                    host_token,
                    &sid_a,
                )
                .await;
                let agent_item_id = step_mcp_done_report_complete_and_reject_revert(
                    cx,
                    window,
                    &app_entity,
                    &base_url,
                    host_token,
                    &sid_a,
                    &human_item_id,
                )
                .await;
                step_reopen_completed_and_verify_history(
                    cx,
                    window,
                    &app_entity,
                    &base_url,
                    host_token,
                    &sid_a,
                    &agent_item_id,
                )
                .await;
                step_stale_revision_conflict_refreshes_with_korean_notice(
                    cx,
                    window,
                    &app_entity,
                    &base_url,
                    host_token,
                    &sid_a,
                    &remote_item_id,
                )
                .await;
                step_real_session_switch_and_connection_replacement(
                    cx,
                    &app_entity,
                    &backend,
                    &ui_tx,
                    &base_url,
                    host_token,
                    (&sid_a, &sid_b),
                )
                .await;

                journey.cleanup();
                journey_completed_app.store(true, Ordering::SeqCst);
                eprintln!("WORK_ITEMS_REAL_SERVER_JOURNEY: PASSED");
                let _ = std::io::stdout().flush();
                let _ = std::io::stderr().flush();
                let _ = cx.update(|cx| cx.quit());
            })
            .detach();
        });

    assert!(
        journey_completed.load(Ordering::SeqCst),
        "GPUI Application::run exited before work_items journey completed"
    );
}
