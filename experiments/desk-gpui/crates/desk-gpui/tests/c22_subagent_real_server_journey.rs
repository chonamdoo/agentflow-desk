use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use desk_protocol::{DeskClient, DeskConfig, HostMode, ItemStatus, LiveStreamSupport};
use gpui::{AppContext, AsyncApp, Bounds, Entity, Point, WindowBounds, WindowOptions, px, size};
use serde_json::{Value, json};

use crate::backend::{BackendController, BackendMsg, ConnectionMode};
use crate::bench::BenchTracker;
use crate::cli::Args;
use crate::icons::DeskAssets;
use crate::thread_pane::ThreadRoleKind;
use crate::todo_list::{
    STEP_CHECK_PROBE, STEP_CHECK_SIZE, STEP_MARK_PROBE, STEP_MARK_SIZE, TodoList, TodoState,
};
use crate::{CenterMode, DeskApp, build_app_keybindings, platform_titlebar_options};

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
            eprintln!("C22 cleanup failed: {err}");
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

fn write_fake_c22_claude(dir: &Path) -> PathBuf {
    let claude_path = dir.join("claude");
    let script = r#"#!/bin/sh
set -eu
if [ "${1:-}" = "auth" ] && [ "${2:-}" = "status" ]; then
  printf '%s\n' '{"loggedIn":true,"authMethod":"claude.ai","apiProvider":"firstParty","apiKeySource":"none","subscriptionType":"max","accountId":"acct-c22-e2e-synthetic","orgId":"org-c22-e2e-synthetic"}'
  exit 0
fi
case "$*" in
  *--version*)
    printf 'claude 2.1.100 (Claude Code)\n'
    exit 0
    ;;
  *--output-format*)
    printf '%s\n' '{"type":"system","subtype":"init","session_id":"cl-c22-1"}'
    printf '%s\n' '{"type":"assistant","message":{"content":[{"type":"tool_use","id":"c22-todo-1","name":"TodoWrite","input":{"todos":[{"content":"신청 화면과 저장 위치 찾기","status":"completed","activeForm":"찾는 중"},{"content":"모집 기간과 남은 자리 표시","status":"completed","activeForm":"표시하는 중"},{"content":"신청 마감 처리","status":"in_progress","activeForm":"처리하는 중"},{"content":"검사 4개 실행","status":"pending","activeForm":"실행하는 중"}]}}]}}'
    printf '%s\n' '{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"c22-todo-1","is_error":false,"content":"ok"}]}}'
    input=$(/bin/cat)
    case "$* $input" in
      *"[C22:todo-live]"*)
        waited=0
        while [ ! -e "${0%/*}/todo-release" ]; do
          waited=$((waited + 1))
          [ "$waited" -le 600 ] || exit 1
          /bin/sleep 0.1
        done
        printf '%s\n' '{"type":"assistant","message":{"content":[{"type":"tool_use","id":"c22-todo-2","name":"TodoWrite","input":{"todos":[{"content":"신청 화면과 저장 위치 찾기","status":"completed","activeForm":"찾는 중"},{"content":"모집 기간과 남은 자리 표시","status":"completed","activeForm":"표시하는 중"},{"content":"신청 마감 처리","status":"completed","activeForm":"처리하는 중"},{"content":"검사 4개 실행","status":"in_progress","activeForm":"실행하는 중"}]}}]}}'
        printf '%s\n' '{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"c22-todo-2","is_error":false,"content":"ok"}]}}'
        while [ ! -e "${0%/*}/turn-release" ]; do
          waited=$((waited + 1))
          [ "$waited" -le 600 ] || exit 1
          /bin/sleep 0.1
        done
        printf '%s\n' '{"type":"result","subtype":"success","is_error":false,"result":"검사는 다음에 이어서 합니다","session_id":"cl-c22-1"}'
        exit 0
        ;;
    esac
    printf '%s\n' '{"type":"assistant","message":{"content":[{"type":"tool_use","id":"c22-child-a","name":"Agent","input":{"description":"테스트 실패 원인 조사","subagent_type":"research"}}]}}'
    printf '%s\n' '{"type":"system","subtype":"task_started","task_id":"task-c22-a","tool_use_id":"c22-child-a","task_type":"local_agent","description":"테스트 실패 원인 조사"}'
    printf '%s\n' '{"type":"assistant","message":{"content":[{"type":"tool_use","id":"c22-child-b","name":"Agent","input":{"description":"변경 파일 검토","subagent_type":"reviewer"}}]}}'
    printf '%s\n' '{"type":"system","subtype":"task_started","task_id":"task-c22-b","tool_use_id":"c22-child-b","task_type":"local_agent","description":"변경 파일 검토"}'
    printf '%s\n' '{"type":"system","subtype":"task_notification","task_id":"task-c22-a","tool_use_id":"c22-child-a","status":"completed","summary":"원인 2건 확인","usage":{"total_tokens":512,"tool_uses":3,"duration_ms":900}}'
    printf '%s\n' '{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"c22-child-b","is_error":false,"content":"검토 완료"}]},"tool_use_result":{"agentId":"task-c22-b","status":"completed","totalTokens":770,"totalToolUseCount":4,"totalDurationMs":1150}}'
    printf '%s\n' '{"type":"result","subtype":"success","is_error":false,"result":"부모 최종 결과: 두 하위 작업 완료","session_id":"cl-c22-1"}'
    ;;
  *)
    printf '{"models":[{"value":"claude-sonnet-4-6","displayName":"Sonnet 4.6"}]}\n'
    ;;
esac
"#;
    fs::write(&claude_path, script).expect("write fake claude");
    fs::set_permissions(&claude_path, fs::Permissions::from_mode(0o755)).expect("chmod claude");
    claude_path
}

fn init_git_repo(dir: &Path) {
    fs::create_dir_all(dir).expect("mkdir repo");
    for args in [
        &["init", "-b", "main"][..],
        &["config", "user.name", "C22 Test"],
        &["config", "user.email", "c22@example.com"],
    ] {
        let st = Command::new("git")
            .args(args)
            .current_dir(dir)
            .status()
            .expect("git init");
        assert!(st.success(), "git {args:?} failed");
    }
    fs::write(dir.join("README.md"), "# c22 repo\n").expect("write README");
    for args in [&["add", "README.md"][..], &["commit", "-m", "init"]] {
        let st = Command::new("git")
            .args(args)
            .current_dir(dir)
            .status()
            .expect("git commit");
        assert!(st.success(), "git {args:?} failed");
    }
}

fn seed_settings(data_dir: &Path, claude_bin: &Path) {
    fs::create_dir_all(data_dir).expect("mkdir data_dir");
    let settings = json!({
        "setupCompleted": true,
        "setup": { "completed": true },
        "providers": {
            "claude": { "path": claude_bin.display().to_string() },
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
    let claude_bin = &root.join("bin/claude");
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
        .env("AFDESK_TEST_DISCOVERY_BIN_CLAUDE", claude_bin)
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
    http_json_with_timeout(base_url, method, path, token, body, Duration::from_secs(15))
}

fn http_json_with_timeout(
    base_url: &str,
    method: &str,
    path: &str,
    token: &str,
    body: Option<&Value>,
    read_timeout: Duration,
) -> (u16, Value) {
    let addr = base_url.strip_prefix("http://").expect("http:// base_url");
    let mut stream = TcpStream::connect(addr).expect("connect server");
    stream
        .set_read_timeout(Some(read_timeout))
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
    let start = Instant::now();
    let mut last = Value::Null;
    while start.elapsed() < Duration::from_secs(20) {
        let (st, snap) = http_json(
            base_url,
            "GET",
            &format!("/api/sessions/{sid}/snapshot"),
            token,
            None,
        );
        if st == 200
            && snap["turns"].as_array().is_some_and(|turns| {
                turns
                    .iter()
                    .any(|t| matches!(t["status"].as_str(), Some("failed" | "cancelled")))
            })
        {
            panic!(
                "C22 session {sid} turn failed before producing two subagents: status={} turns={}",
                snap["session"]["status"], snap["turns"]
            );
        }
        if st == 200
            && snap["session"]["status"] == "idle"
            && snap["items"].as_array().is_some_and(|items| {
                items
                    .iter()
                    .filter(|i| i["item"]["kind"] == "subagent")
                    .count()
                    == 2
            })
        {
            return;
        }
        last = snap;
        std::thread::sleep(Duration::from_millis(30));
    }
    let kinds: Vec<String> = last["items"]
        .as_array()
        .map(|items| {
            items
                .iter()
                .map(|i| format!("{}:{}", i["item"]["kind"], i["item"]["status"]))
                .collect()
        })
        .unwrap_or_default();
    panic!(
        "timed out waiting for C22 session {sid} idle with two subagents: status={} turns={} items={kinds:?}",
        last["session"]["status"], last["turns"]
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

struct PaneSubagentView {
    children: Vec<(String, String, ItemStatus, bool)>,
    root_thread_id: String,
    parent_final_result: Option<String>,
    provider_support: LiveStreamSupport,
    stop_buttons: usize,
    side_effects: usize,
}

fn read_pane_subagents(
    app_entity: &Entity<DeskApp>,
    cx: &mut AsyncApp,
) -> Option<PaneSubagentView> {
    app_entity
        .read_with(cx, |app, cx| {
            let pane = app.thread_pane.read(cx);
            let coord = pane.subagent_coordinator()?;
            let projection = coord.projection();
            Some(PaneSubagentView {
                children: projection
                    .children
                    .iter()
                    .map(|c| {
                        (
                            c.child_thread_id.clone(),
                            c.parent_thread_id.clone(),
                            c.status,
                            c.control.is_observation_only(),
                        )
                    })
                    .collect(),
                root_thread_id: projection.root_thread_id.clone(),
                parent_final_result: projection.parent_final_result.clone(),
                provider_support: projection.provider_support,
                stop_buttons: pane
                    .subagent_row_models()
                    .iter()
                    .filter(|r| r.shows_stop_button)
                    .count(),
                side_effects: coord.side_effect_count(),
            })
        })
        .ok()
        .flatten()
}

fn read_pane_todo(app_entity: &Entity<DeskApp>, cx: &mut AsyncApp) -> Option<TodoList> {
    app_entity
        .read_with(cx, |app, cx| {
            app.thread_pane.read(cx).items.iter().find_map(|item| {
                let ThreadRoleKind::TodoList(list) = &item.role_kind else {
                    return None;
                };
                assert_eq!(item.badge, list.title());
                Some((**list).clone())
            })
        })
        .ok()
        .flatten()
}

fn todo_states(list: &TodoList) -> Vec<TodoState> {
    list.entries.iter().map(|entry| entry.state).collect()
}

fn assert_check_sits_inside_its_ring(
    cx: &mut AsyncApp,
    window: gpui::AnyWindowHandle,
    app: &Entity<DeskApp>,
) {
    let probe: crate::bots_pane::LayoutProbe = Default::default();
    app.update(cx, |app, cx| {
        app.thread_pane.update(cx, |pane, cx| {
            pane.layout_probe = Some(probe.clone());
            cx.notify();
        });
    })
    .expect("attach layout probe");
    window
        .update(cx, |_, window, cx| window.draw(cx).clear())
        .expect("draw todo card");
    app.update(cx, |app, cx| {
        app.thread_pane
            .update(cx, |pane, _| pane.layout_probe = None);
    })
    .expect("detach layout probe");
    let map = probe.lock().expect("layout probe");
    let ring = map[STEP_MARK_PROBE];
    let check = map[STEP_CHECK_PROBE];
    eprintln!("C22_TODO_CHECK_BOUNDS ring={ring:?} check={check:?}");
    assert_eq!(ring.size, size(px(STEP_MARK_SIZE), px(STEP_MARK_SIZE)));
    assert_eq!(check.size, size(px(STEP_CHECK_SIZE), px(STEP_CHECK_SIZE)));
    assert_eq!(check.center(), ring.center());
    assert!(check.left() > ring.left() && check.right() < ring.right());
    assert!(check.top() > ring.top() && check.bottom() < ring.bottom());
}

pub fn run() {
    let journey = Arc::new(Journey {
        root: make_temp_dir("af-c22-gpui-journey"),
        server: Mutex::new(None),
    });
    let wall_journey_slot: Arc<Mutex<Option<Arc<Journey>>>> = Arc::new(Mutex::new(None));
    let panic_journey = Arc::clone(&journey);
    let panic_wall_journey = Arc::clone(&wall_journey_slot);
    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        default_hook(info);
        if let Some(wall) = panic_wall_journey
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take()
        {
            wall.cleanup();
        }
        panic_journey.cleanup();
        std::process::exit(1);
    }));
    let root = &journey.root;
    let data_dir = root.join("data");
    let bin_dir = root.join("bin");
    let repo_dir = root.join("demo-repo");
    fs::create_dir_all(&bin_dir).expect("mkdir bin_dir");
    init_git_repo(&repo_dir);
    let claude_bin = write_fake_c22_claude(&bin_dir);
    let todo_release = bin_dir.join("todo-release");
    let turn_release = bin_dir.join("turn-release");
    seed_settings(&data_dir, &claude_bin);

    let host_token = "c22-gpui-journey-token-0123456789";
    let base_url = start_isolated_server(&journey, host_token);

    let (st_proj, proj_json) = http_json(
        &base_url,
        "POST",
        "/api/projects",
        host_token,
        Some(&json!({ "name": "c22-demo-repo", "path": repo_dir.display().to_string() })),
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
            "title": "C22 부모 세션",
            "cwd": repo_dir.display().to_string(),
        })),
    );
    assert!(
        st_sess == 200 || st_sess == 201,
        "create session: {st_sess} {sess_json}"
    );
    let sid = sess_json["sessionId"]
        .as_str()
        .or_else(|| sess_json["session"]["id"].as_str())
        .expect("session_id")
        .to_string();
    let (st_msg, msg_json) = http_json(
        &base_url,
        "POST",
        &format!("/api/sessions/{sid}/messages"),
        host_token,
        Some(&json!({ "text": "[C22] 하위 작업 둘을 실행" })),
    );
    assert_eq!(st_msg, 200, "send message: {msg_json}");
    wait_server_session_idle(&base_url, host_token, &sid);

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
                Point::new(px(-20000.0), px(-20000.0)),
                size(px(1440.0), px(900.0)),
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
                            .read_with(cx, |app, _| app.sessions_meta.contains_key(&sid))
                            .unwrap_or(false)
                    },
                )
                .await;
                let _ = ui_tx.try_send(BackendMsg::SelectSession(sid.clone()));
                wait_for(
                    cx,
                    "two subagents projected",
                    Duration::from_secs(15),
                    |cx| {
                        read_pane_subagents(&app_entity, cx).is_some_and(|v| {
                            v.children.len() == 2
                                && v.provider_support == LiveStreamSupport::Supported
                        })
                    },
                )
                .await;

                let first = read_pane_subagents(&app_entity, cx).expect("first view");
                assert!(!first.root_thread_id.is_empty());
                assert_eq!(
                    first.parent_final_result.as_deref(),
                    Some("부모 최종 결과: 두 하위 작업 완료")
                );
                for (child_id, parent_id, status, observation_only) in &first.children {
                    assert_eq!(parent_id, &first.root_thread_id, "child {child_id} parent");
                    assert_eq!(*status, ItemStatus::Completed, "child {child_id} status");
                    assert!(
                        observation_only,
                        "child {child_id} must be observation-only"
                    );
                }
                assert_eq!(
                    first.stop_buttons, 0,
                    "observation-only rows show no stop control"
                );
                eprintln!("C22_STEP1_PARENT_TOOLS_AND_OBSERVATION_ONLY_VERIFIED");

                let ended = read_pane_todo(&app_entity, cx).expect("todo list in conversation");
                assert_eq!(ended.title(), "할 일 2/4");
                assert_eq!(
                    todo_states(&ended),
                    [
                        TodoState::Done,
                        TodoState::Done,
                        TodoState::Stopped,
                        TodoState::Pending
                    ]
                );
                assert_eq!(ended.entries[2].text, "신청 마감 처리");
                assert_check_sits_inside_its_ring(cx, window, &app_entity);

                let live_sid = start_todo_live_session(&base_url, host_token, &project_id, &repo_dir);
                wait_for(cx, "live session metadata", Duration::from_secs(15), |cx| {
                    app_entity
                        .read_with(cx, |app, _| app.sessions_meta.contains_key(&live_sid))
                        .unwrap_or(false)
                })
                .await;
                let _ = ui_tx.try_send(BackendMsg::SelectSession(live_sid.clone()));
                wait_for(cx, "running todo entry", Duration::from_secs(15), |cx| {
                    read_pane_todo(&app_entity, cx).is_some_and(|list| {
                        list.title() == "할 일 2/4" && todo_states(&list)[2] == TodoState::Running
                    })
                })
                .await;
                fs::write(&todo_release, "").expect("release second todo update");
                wait_for(cx, "todo update while viewing", Duration::from_secs(15), |cx| {
                    read_pane_todo(&app_entity, cx).is_some_and(|list| {
                        list.title() == "할 일 3/4" && todo_states(&list)[3] == TodoState::Running
                    })
                })
                .await;
                fs::write(&turn_release, "").expect("release turn end");
                wait_for(cx, "todo entry stops with the turn", Duration::from_secs(15), |cx| {
                    read_pane_todo(&app_entity, cx).is_some_and(|list| {
                        list.title() == "할 일 3/4" && todo_states(&list)[3] == TodoState::Stopped
                    })
                })
                .await;
                let _ = ui_tx.try_send(BackendMsg::SelectSession(sid.clone()));
                wait_for(cx, "return to the first session", Duration::from_secs(15), |cx| {
                    read_pane_subagents(&app_entity, cx).is_some_and(|v| v.children.len() == 2)
                })
                .await;
                eprintln!("C22_TODO_LIST_LIVE_AND_ENDED_VERIFIED");

                let (first_child, _, _, _) = first.children[0].clone();
                app_entity
                    .update(cx, |app, cx| {
                        app.thread_pane.update(cx, |pane, _| {
                            pane.open_subagent_child(&first_child);
                            pane.request_stop_subagent(&first_child);
                        });
                    })
                    .expect("open child and request stop");
                app_entity
                    .read_with(cx, |app, cx| {
                        let pane = app.thread_pane.read(cx);
                        let coord = pane.subagent_coordinator().expect("coordinator");
                        let crumb = coord.active_return_breadcrumb().expect("return breadcrumb");
                        assert_eq!(crumb.child_thread_id, first_child);
                        assert_eq!(crumb.parent_title, "C22 부모 세션");
                        assert_eq!(coord.side_effect_count(), 0);
                        assert_eq!(
                            pane.error_message.as_deref(),
                            Some("이미 끝난 하위 작업입니다.")
                        );
                    })
                    .expect("read breadcrumb");
                app_entity
                    .update(cx, |app, cx| {
                        app.thread_pane.update(cx, |pane, _| {
                            pane.return_to_subagent_parent();
                        });
                    })
                    .expect("return to parent");
                app_entity
                    .read_with(cx, |app, cx| {
                        let pane = app.thread_pane.read(cx);
                        let coord = pane.subagent_coordinator().expect("coordinator");
                        assert!(coord.active_return_breadcrumb().is_none());
                    })
                    .expect("breadcrumb cleared");
                eprintln!("C22_STEP2_RETURN_BREADCRUMB_AND_ZERO_SIDE_EFFECTS_VERIFIED");

                journey.stop_server();
                let base_url_after = start_isolated_server(&journey, host_token);
                let (marker_status, marker) = http_json(
                    &base_url_after,
                    "POST",
                    "/api/sessions",
                    host_token,
                    Some(&json!({
                        "projectId": project_id,
                        "provider": "claude",
                        "model": "claude-sonnet-4-6",
                        "role": "worker",
                        "title": "C22 재시작 확인",
                        "cwd": repo_dir.display().to_string(),
                    })),
                );
                assert!(matches!(marker_status, 200 | 201), "{marker}");
                let marker_sid = marker["sessionId"].as_str()
                    .or_else(|| marker["session"]["id"].as_str()).expect("restart session");
                assert_ne!(marker_sid, sid);
                let gen_before = backend.connection_generation();
                backend.connect_client(
                    DeskClient::new(DeskConfig::new(&base_url_after, host_token).expect("cfg"))
                        .expect("client after"),
                );
                wait_for(
                    cx,
                    "reconnect after restart",
                    Duration::from_secs(15),
                    |cx| {
                        backend.connection_generation() > gen_before
                            && app_entity
                                .read_with(cx, |app, _| app.quota_connection_generation.load(Ordering::Acquire) == backend.connection_generation()
                                    && app.sessions_meta.contains_key(marker_sid)
                                    && app.sessions_meta.contains_key(&sid))
                                .unwrap_or(false)
                    },
                )
                .await;
                app_entity.update(cx, |app, cx| {
                    app.thread_pane.update(cx, |pane, _| {
                        if let Some(coord) = pane.subagent_coordinator() {
                            let mut empty = coord.projection().clone();
                            empty.children.clear();
                            pane.set_subagents(&sid, empty, LiveStreamSupport::Unknown);
                        }
                        assert!(pane.subagent_coordinator().is_none());
                    });
                }).unwrap();
                ui_tx.try_send(BackendMsg::SelectSession(sid.clone())).expect("select restarted session");
                wait_for(
                    cx,
                    "subagents after restart",
                    Duration::from_secs(15),
                    |cx| {
                        read_pane_subagents(&app_entity, cx).is_some_and(|v| v.children.len() == 2)
                    },
                )
                .await;
                let after = read_pane_subagents(&app_entity, cx).expect("view after restart");
                assert_eq!(
                    after.children, first.children,
                    "children keep original parent"
                );
                assert_eq!(after.root_thread_id, first.root_thread_id);
                assert_eq!(after.parent_final_result, first.parent_final_result);
                assert_eq!(after.stop_buttons, 0);
                assert_eq!(after.side_effects, 0);
                eprintln!("C22_STEP3_RESTART_KEEPS_PARENT_SIBLINGS_AND_RESULT_VERIFIED");

                let initial_viewport = window
                    .update(cx, |_, win, _| win.viewport_size())
                    .expect("read initial viewport");
                verify_short_window(cx, window, &app_entity, &sid).await;
                eprintln!("C22_STEP4_SHORT_WINDOW_WITH_PENDING_APPROVALS_VERIFIED");
                app_entity.update(cx, |app, cx| {
                    app.thread_pane.update(cx, |pane, _| {
                        let mut projection = pane.subagent_coordinator().unwrap().projection().clone();
                        projection.parent_autonomy = desk_protocol::SubagentAutonomyLevel::Supervised;
                        let child = &mut projection.children[0];
                        let child_id = child.child_thread_id.clone();
                        child.status = ItemStatus::InProgress;
                        child.control = desk_protocol::SubagentControlCapability::IndividuallyControllable {
                            control_id: "missing-test-child".to_string(),
                        };
                        pane.reset_subagents();
                        pane.set_subagents_connected(false);
                        pane.set_subagents(&sid, projection.clone(), LiveStreamSupport::Unknown);
                        assert!(!pane.subagent_coordinator().unwrap().is_connected());
                        pane.request_stop_subagent(&child_id);
                        assert_eq!(pane.subagent_coordinator().unwrap().side_effect_count(), 0);
                        pane.refresh_subagent_support(&sid, LiveStreamSupport::Supported);
                        assert_eq!(pane.subagent_coordinator().unwrap().projection().provider_support, LiveStreamSupport::Supported);
                        pane.set_subagents_connected(true);
                        projection.children[0].control = desk_protocol::SubagentControlCapability::IndividuallyControllable {
                            control_id: "refreshed-test-child".to_string(),
                        };
                        pane.set_subagents(&sid, projection, LiveStreamSupport::Supported);
                        let revoked = Arc::new(AtomicBool::new(true));
                        let revoked_check = revoked.clone();
                        pane.set_on_stop_subagent(Arc::new(move || revoked_check.load(Ordering::Acquire)), Arc::new(|_| false));
                        pane.request_stop_subagent(&child_id);
                        assert_eq!(pane.subagent_coordinator().unwrap().side_effect_count(), 0);
                        revoked.store(false, Ordering::Release);
                        pane.request_stop_subagent(&child_id);
                        assert_eq!(pane.subagent_coordinator().unwrap().side_effect_count(), 1);
                        assert!(!pane.subagent_coordinator().unwrap().is_stopping(&child_id));
                    });
                }).unwrap();
                eprintln!("C22_STEP5_DISCONNECT_REVOKED_AND_RETRY_VERIFIED");

                let wall_ctx = BrowserWallCtx {
                    app_entity: &app_entity,
                    backend: &backend,
                    ui_tx: &ui_tx,
                    token: host_token,
                    viewport: initial_viewport,
                    wall_journey_slot: &wall_journey_slot,
                };
                verify_browser_wall_real_server_journey(cx, window, &wall_ctx).await;
                eprintln!("C22_STEP6_BROWSER_WALL_REAL_SERVER_VERIFIED");

                journey.cleanup();
                journey_completed_app.store(true, Ordering::SeqCst);
                eprintln!("C22_SUBAGENT_REAL_SERVER_JOURNEY: PASSED");
                let _ = std::io::stdout().flush();
                let _ = std::io::stderr().flush();
                let _ = cx.update(|cx| cx.quit());
            })
            .detach();
        });

    assert!(
        journey_completed.load(Ordering::SeqCst),
        "GPUI Application::run exited before C22 journey completed"
    );
}

fn start_todo_live_session(
    base_url: &str,
    token: &str,
    project_id: &str,
    repo_dir: &Path,
) -> String {
    let (status, created) = http_json(
        base_url,
        "POST",
        "/api/sessions",
        token,
        Some(&json!({
            "projectId": project_id,
            "provider": "claude",
            "model": "claude-sonnet-4-6",
            "role": "worker",
            "title": "C22 할 일 세션",
            "cwd": repo_dir.display().to_string(),
        })),
    );
    assert!(
        matches!(status, 200 | 201),
        "create live session: {created}"
    );
    let sid = created["sessionId"]
        .as_str()
        .or_else(|| created["session"]["id"].as_str())
        .expect("live session id")
        .to_string();
    let (status, sent) = http_json(
        base_url,
        "POST",
        &format!("/api/sessions/{sid}/messages"),
        token,
        Some(&json!({ "text": "[C22:todo-live] 할 일을 보여 주세요" })),
    );
    assert_eq!(status, 200, "send live message: {sent}");
    sid
}

async fn verify_short_window(
    cx: &mut AsyncApp,
    window: gpui::AnyWindowHandle,
    app: &Entity<DeskApp>,
    sid: &str,
) {
    use crate::inbox_pane::InboxItemView;
    use crate::theme::ThemeMode;

    let target = size(px(640.0), px(640.0));
    window.update(cx, |_, win, _| win.resize(target)).unwrap();
    wait_for(cx, "short window", Duration::from_secs(5), |cx| {
        window
            .update(cx, |_, win, _| win.viewport_size() == target)
            .unwrap()
    })
    .await;
    let probe: crate::bots_pane::LayoutProbe = Default::default();
    app.update(cx, |app, cx| {
        app.thread_pane.update(cx, |pane, cx| {
            let mut projection = pane.subagent_coordinator().unwrap().projection().clone();
            for i in 2..6 {
                let mut child = projection.children[0].clone();
                child.child_thread_id = format!("child-{i}");
                child.item_id = format!("item-{i}");
                child.title = format!("하위 작업 {i}");
                projection.children.push(child);
            }
            pane.set_subagents(sid, projection, LiveStreamSupport::Supported);
            pane.layout_probe = Some(probe.clone());
            cx.notify();
        });
    })
    .unwrap();

    for mode in [ThemeMode::Dark, ThemeMode::Light] {
        for count in [0, 4] {
            probe.lock().unwrap().clear();
            app.update(cx, |app, cx| {
                app.set_theme_mode(mode, cx);
                app.thread_pane.update(cx, |pane, cx| {
                    pane.pending_approvals = (0..count)
                        .map(|i| InboxItemView {
                            id: format!("approval-{i}"),
                            kind: "approval".into(),
                            status: "open".into(),
                            priority: "high".into(),
                            title: "파일 수정 확인".into(),
                            body: "수정을 승인할까요?".into(),
                            project_id: None,
                            session_id: Some(sid.into()),
                            request_id: Some(format!("req-{i}")),
                            is_factory_paused: false,
                        })
                        .collect();
                    cx.notify();
                });
            })
            .unwrap();
            window
                .update(cx, |_, window, cx| {
                    window.draw(cx).clear();
                    let pane = app.read(cx).thread_pane.read(cx);
                    let map = probe.lock().unwrap();
                    let list = map["thread-list"];
                    let card = map["thread-composer-card"];
                    let send = map["thread-send-btn"];
                    let panel = pane.subagent_scroll_handle.clone();
                    let pixel = px(1.0 / window.scale_factor());
                    assert!(
                        card.bottom() <= window.viewport_size().height,
                        "{mode:?} approvals={count} card={card:?}"
                    );
                    assert!(send.bottom() <= card.bottom());
                    assert!(list.size.height >= px(crate::theme::type_scale::LH_UI));
                    assert!(panel.bounds().size.height >= px(crate::theme::type_scale::LH_UI));
                    assert!(panel.bounds().bottom() <= list.top() + pixel);
                    assert!(panel.max_offset().height > px(0.0));
                    if count > 0 {
                        let approvals = &pane.approvals_scroll_handle;
                        assert!(approvals.max_offset().height > px(0.0));
                        assert!(list.bottom() <= approvals.bounds().top() + pixel);
                        assert!(approvals.bounds().bottom() <= card.top());
                    }
                    drop(map);
                    panel.set_offset(Point::new(px(0.0), -panel.max_offset().height));
                    window.draw(cx).clear();
                    assert!(panel.offset().y.abs() + pixel >= panel.max_offset().height);
                    assert_eq!(probe.lock().unwrap()["thread-composer-card"], card);
                    panel.set_offset(Point::default());
                })
                .unwrap();
        }
    }
}

struct LoginFixtureServer {
    port: u16,
    stop: Arc<AtomicBool>,
    handle: Option<std::thread::JoinHandle<()>>,
}

impl LoginFixtureServer {
    fn start() -> Self {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).expect("bind login fixture");
        listener
            .set_nonblocking(true)
            .expect("set fixture nonblocking");
        let port = listener.local_addr().expect("fixture addr").port();
        let stop = Arc::new(AtomicBool::new(false));
        let stop_bg = Arc::clone(&stop);
        let handle = std::thread::spawn(move || {
            let body = "<!doctype html><html><head><title>Sign in</title></head><body><form><label for=\"pw\">Password</label><input id=\"pw\" type=\"password\" name=\"password\" /></form></body></html>";
            while !stop_bg.load(Ordering::Acquire) {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
                        let mut buf = [0u8; 2048];
                        let _ = stream.read(&mut buf);
                        let response = format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                            body.len()
                        );
                        let _ = stream.write_all(response.as_bytes());
                        let _ = stream.flush();
                    }
                    Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {
                        std::thread::sleep(Duration::from_millis(20));
                    }
                    Err(_) => break,
                }
            }
        });
        Self {
            port,
            stop,
            handle: Some(handle),
        }
    }

    fn origin(&self) -> String {
        format!("http://127.0.0.1:{}", self.port)
    }
}

impl Drop for LoginFixtureServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

fn build_test_support_server_bin() -> PathBuf {
    static BIN: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
    BIN.get_or_init(|| {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .ancestors()
            .find(|p| p.join("server-rs/Cargo.toml").is_file())
            .expect("locate repo root")
            .to_path_buf();
        let raw_target_dir = std::env::var_os("CARGO_TARGET_DIR")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(std::env::temp_dir);
        let target_dir = if raw_target_dir.is_absolute() {
            raw_target_dir
        } else {
            std::env::current_dir()
                .ok()
                .map(|cwd| cwd.join(&raw_target_dir))
                .filter(|candidate| candidate.exists())
                .unwrap_or_else(|| root.join(&raw_target_dir))
        }
        .join("af-desk-server-test-support");
        let cargo = std::env::var("CARGO")
            .ok()
            .filter(|v| !v.trim().is_empty())
            .unwrap_or_else(|| "cargo".to_string());
        let status = Command::new(cargo)
            .current_dir(&root)
            .args(["build", "--locked", "--quiet", "--manifest-path"])
            .arg(root.join("server-rs/Cargo.toml"))
            .arg("--target-dir")
            .arg(&target_dir)
            .args([
                "-p",
                "af-desk-server",
                "--bin",
                "af-desk-server",
                "--features",
                "test-support",
            ])
            .status()
            .expect("invoke cargo build for test-support af-desk-server");
        assert!(
            status.success(),
            "cargo build af-desk-server --features test-support failed"
        );
        let bin = target_dir.join("debug").join("af-desk-server");
        assert!(
            bin.is_file(),
            "expected test-support server binary at {}",
            bin.display()
        );
        bin
    })
    .clone()
}

fn start_wall_server(journey: &Journey, token: &str, fixture_port: u16) -> String {
    let root = &journey.root;
    let data_dir = root.join("data");
    let lock_home = root.join("lock-home");
    let state_root = root.join("af-state-root");
    let claude_bin = root.join("bin/claude");
    fs::create_dir_all(&lock_home).expect("mkdir lock_home");
    fs::create_dir_all(&state_root).expect("mkdir state_root");
    seed_settings(&data_dir, &claude_bin);
    let mut cmd = Command::new(build_test_support_server_bin());
    cmd.arg("--host")
        .arg("127.0.0.1")
        .arg("--port")
        .arg("0")
        .arg("--data-dir")
        .arg(&data_dir)
        .arg("--lock-home")
        .arg(&lock_home)
        .arg("--migrations-dir")
        .arg(crate::test_server_bin::migrations_dir())
        .env("AFDESK_TOKEN", token)
        .env("AFDESK_HOME", &data_dir)
        .env("AF_DESK_HOME", &data_dir)
        .env("HOME", &lock_home)
        .env_remove("AF_BIN")
        .env("AFDESK_DISABLE_LIVE_MODEL_DISCOVERY", "1")
        .env("AF_TEST_BOT_FIXTURE_PORTS", fixture_port.to_string())
        .env("AGENT_FLOW_STATE_ROOT", &state_root)
        .env(
            "PATH",
            format!("{}:/usr/bin:/bin", root.join("bin").display()),
        )
        .env_remove("AGY_HOME")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit());
    let mut child = cmd.spawn().expect("spawn test-support af-desk-server");
    let stdout = child.stdout.take().expect("wall server stdout");
    *journey.server.lock().unwrap() = Some(child);
    let mut reader = BufReader::new(stdout);
    let mut line = String::new();
    let n = reader.read_line(&mut line).expect("read wall server ready");
    assert!(n > 0, "wall af-desk-server exited before ready JSON");
    let ready: Value = serde_json::from_str(line.trim()).expect("parse wall ready JSON");
    assert_eq!(
        ready["ready"],
        json!(true),
        "unexpected wall ready: {ready}"
    );
    let port = ready["port"].as_u64().expect("wall server port");
    std::thread::spawn(move || {
        let mut sink = String::new();
        while reader.read_line(&mut sink).unwrap_or(0) > 0 {
            sink.clear();
        }
    });
    format!("http://127.0.0.1:{port}")
}

fn read_sqlite_run_state(root: &Path, run_id: &str) -> String {
    assert!(
        run_id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_'),
        "unexpected run_id: {run_id}"
    );
    let db_path = root.join("data/agentflow.db");
    let mut child = Command::new("sqlite3")
        .arg("-readonly")
        .arg("-bail")
        .arg(&db_path)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn sqlite3");
    child
        .stdin
        .take()
        .expect("sqlite3 stdin")
        .write_all(
            format!(".timeout 10000\nSELECT state FROM bot_runs WHERE run_id = '{run_id}';\n")
                .as_bytes(),
        )
        .expect("write sqlite3 query");
    let output = child.wait_with_output().expect("wait sqlite3");
    assert!(
        output.status.success(),
        "sqlite3 failed ({}): {}",
        output.status,
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).trim().to_string()
}

fn server_run_state(base_url: &str, token: &str, bot_id: &str, run_id: &str) -> Option<String> {
    let (status, body) = http_json(
        base_url,
        "GET",
        &format!("/api/bots/{bot_id}/runs"),
        token,
        None,
    );
    if status != 200 {
        return None;
    }
    body["runs"]
        .as_array()?
        .iter()
        .find(|run| run["runId"].as_str() == Some(run_id))
        .and_then(|run| run["state"].as_str())
        .map(str::to_string)
}

#[cfg(feature = "gallery-observe")]
fn dispatch_mouse_click(win: &mut gpui::Window, cx: &mut gpui::App, position: Point<gpui::Pixels>) {
    let modifiers = gpui::Modifiers::default();
    win.observe_dispatch_event(
        gpui::PlatformInput::MouseMove(gpui::MouseMoveEvent {
            position,
            pressed_button: None,
            modifiers,
        }),
        cx,
    );
    win.observe_dispatch_event(
        gpui::PlatformInput::MouseDown(gpui::MouseDownEvent {
            button: gpui::MouseButton::Left,
            position,
            modifiers,
            click_count: 1,
            first_mouse: false,
        }),
        cx,
    );
    win.observe_dispatch_event(
        gpui::PlatformInput::MouseUp(gpui::MouseUpEvent {
            button: gpui::MouseButton::Left,
            position,
            modifiers,
            click_count: 1,
        }),
        cx,
    );
}

#[cfg(not(feature = "gallery-observe"))]
fn dispatch_mouse_click(
    _win: &mut gpui::Window,
    _cx: &mut gpui::App,
    _position: Point<gpui::Pixels>,
) {
    panic!(
        "c22 browser wall real click requires --features gallery-observe (tools/gallery/gpui-observe.patch)"
    );
}

#[cfg(feature = "gallery-observe")]
fn observe_node_center(
    cx: &mut AsyncApp,
    window: gpui::AnyWindowHandle,
    id: &str,
) -> Option<Point<gpui::Pixels>> {
    let (nodes, viewport) = window
        .update(cx, |_, win, cx| {
            win.observe_begin();
            win.draw(cx).clear();
            (win.observe_take(), win.viewport_size())
        })
        .expect("observe browser wall frame");
    let node = nodes.iter().find(|n| n.id.as_deref() == Some(id))?;
    let b = node.bounds;
    let c = node.clip;
    let visible = b.size.width > px(0.0)
        && b.size.height > px(0.0)
        && b.left() >= c.left()
        && b.right() <= c.right()
        && b.top() >= c.top()
        && b.bottom() <= c.bottom()
        && b.right() <= viewport.width
        && b.bottom() <= viewport.height;
    if visible {
        return Some(b.center());
    }
    if b.size.height > px(0.0) && (b.bottom() > c.bottom() || b.top() < c.top()) {
        let dy = if b.bottom() > c.bottom() {
            gpui::Pixels::from(-160.0)
        } else {
            gpui::Pixels::from(160.0)
        };
        let wheel_pos = c.center();
        let _ = window.update(cx, |_, win, cx| {
            win.observe_dispatch_event(
                gpui::PlatformInput::ScrollWheel(gpui::ScrollWheelEvent {
                    position: wheel_pos,
                    delta: gpui::ScrollDelta::Pixels(gpui::point(px(0.0), dy)),
                    modifiers: gpui::Modifiers::default(),
                    touch_phase: gpui::TouchPhase::Moved,
                }),
                cx,
            );
        });
    }
    None
}

#[cfg(not(feature = "gallery-observe"))]
fn observe_node_center(
    _cx: &mut AsyncApp,
    _window: gpui::AnyWindowHandle,
    _id: &str,
) -> Option<Point<gpui::Pixels>> {
    panic!(
        "c22 browser wall real click requires --features gallery-observe (tools/gallery/gpui-observe.patch)"
    );
}

#[cfg(feature = "gallery-observe")]
fn observe_has_node(cx: &mut AsyncApp, window: gpui::AnyWindowHandle, id: &str) -> bool {
    window
        .update(cx, |_, win, cx| {
            win.observe_begin();
            win.draw(cx).clear();
            win.observe_take()
        })
        .expect("observe browser wall frame")
        .iter()
        .any(|node| node.id.as_deref() == Some(id))
}

struct BrowserWallCtx<'a> {
    app_entity: &'a Entity<DeskApp>,
    backend: &'a BackendController,
    ui_tx: &'a async_channel::Sender<BackendMsg>,
    token: &'a str,
    viewport: gpui::Size<gpui::Pixels>,
    wall_journey_slot: &'a Arc<Mutex<Option<Arc<Journey>>>>,
}

async fn verify_browser_wall_real_server_journey(
    cx: &mut AsyncApp,
    window: gpui::AnyWindowHandle,
    wall_ctx: &BrowserWallCtx<'_>,
) {
    let app_entity = wall_ctx.app_entity;
    let backend = wall_ctx.backend;
    let ui_tx = wall_ctx.ui_tx;
    let token = wall_ctx.token;
    let target = wall_ctx.viewport;
    let wall_journey_slot = wall_ctx.wall_journey_slot;
    window.update(cx, |_, win, _| win.resize(target)).unwrap();
    wait_for(
        cx,
        "browser wall viewport restored",
        Duration::from_secs(5),
        |cx| {
            window
                .update(cx, |_, win, _| win.viewport_size() == target)
                .unwrap()
        },
    )
    .await;

    let fixture = LoginFixtureServer::start();
    let fixture_origin = fixture.origin();
    let wall_journey = Arc::new(Journey {
        root: make_temp_dir("af-c22-wall-journey"),
        server: Mutex::new(None),
    });
    *wall_journey_slot.lock().unwrap_or_else(|e| e.into_inner()) = Some(Arc::clone(&wall_journey));
    let wall_bin_dir = wall_journey.root.join("bin");
    fs::create_dir_all(&wall_bin_dir).expect("mkdir wall bin dir");
    write_fake_c22_claude(&wall_bin_dir);
    let wall_base_url = start_wall_server(&wall_journey, token, fixture.port);

    let prev_gen = backend.connection_generation();
    backend.connect_client(
        DeskClient::new(DeskConfig::new(&wall_base_url, token).expect("wall client cfg"))
            .expect("wall desk client"),
    );
    wait_for(
        cx,
        "connected to wall server with live websocket",
        Duration::from_secs(15),
        |cx| {
            backend.connection_generation() > prev_gen
                && app_entity
                    .read_with(cx, |app, _| {
                        app.quota_connection_generation.load(Ordering::Acquire)
                            == backend.connection_generation()
                            && app.surface_state.connection.connected
                    })
                    .unwrap_or(false)
        },
    )
    .await;

    let (bot_status, bot_json) = http_json(
        &wall_base_url,
        "POST",
        "/api/bots",
        token,
        Some(&json!({
            "slug": "wall-bot",
            "displayName": "로그인 봇",
            "kind": "specialist",
            "role": "ops"
        })),
    );
    assert!(
        matches!(bot_status, 200 | 201),
        "create browser wall bot failed: {bot_status} {bot_json}"
    );
    let bot_id = bot_json["bot"]["botId"]
        .as_str()
        .expect("browser wall botId")
        .to_string();

    let (read_cap_status, read_cap_json) = http_json(
        &wall_base_url,
        "PUT",
        &format!("/api/bots/{bot_id}/capabilities"),
        token,
        Some(&json!({
            "capability": "browser.read",
            "scope": {
                "enabled": true,
                "allowedOrigins": [fixture_origin]
            }
        })),
    );
    assert_eq!(
        read_cap_status, 200,
        "enable browser.read failed: {read_cap_status} {read_cap_json}"
    );
    let (interact_cap_status, interact_cap_json) = http_json(
        &wall_base_url,
        "PUT",
        &format!("/api/bots/{bot_id}/capabilities"),
        token,
        Some(&json!({
            "capability": "browser.interact",
            "scope": { "allowInteract": true }
        })),
    );
    assert_eq!(
        interact_cap_status, 200,
        "enable browser.interact failed: {interact_cap_status} {interact_cap_json}"
    );

    let (run_status, run_json) = http_json(
        &wall_base_url,
        "POST",
        &format!("/api/bots/{bot_id}/runs"),
        token,
        Some(&json!({ "domain": "browser_ops", "prompt": "로그인이 필요한 일" })),
    );
    assert!(
        matches!(run_status, 200 | 201),
        "create browser wall run failed: {run_status} {run_json}"
    );
    let run_id = run_json["runId"]
        .as_str()
        .expect("browser wall runId")
        .to_string();

    let probe: crate::bots_pane::LayoutProbe = Default::default();
    app_entity
        .update(cx, |app, cx| {
            app.bots_pane.update(cx, |pane, _| {
                pane.layout_probe = Some(probe.clone());
            });
        })
        .unwrap();

    backend.refresh_bots();
    wait_for(
        cx,
        "browser wall bot loaded in bots_pane",
        Duration::from_secs(10),
        |cx| {
            app_entity
                .read_with(cx, |app, cx| {
                    app.bots_pane
                        .read(cx)
                        .bots()
                        .iter()
                        .any(|bot| bot.bot_id == bot_id)
                })
                .unwrap_or(false)
        },
    )
    .await;

    ui_tx
        .try_send(BackendMsg::SelectBot(bot_id.clone()))
        .expect("select browser wall bot");
    wait_for(
        cx,
        "browser wall bot selected and idle in bots view",
        Duration::from_secs(10),
        |cx| {
            app_entity
                .read_with(cx, |app, cx| {
                    let pane = app.bots_pane.read(cx);
                    app.center_mode == CenterMode::Bots
                        && app.active_bot_id.as_deref() == Some(bot_id.as_str())
                        && pane.selected_bot_id() == Some(bot_id.as_str())
                        && !pane.is_busy()
                        && app.surface_state.connection.connected
                })
                .unwrap_or(false)
        },
    )
    .await;

    let action_url = wall_base_url.clone();
    let action_token = token.to_string();
    let action_bot = bot_id.clone();
    let action_run = run_id.clone();
    let login_url = format!("{fixture_origin}/login");
    let (action_tx, action_rx) = async_channel::bounded::<(u16, Value)>(1);
    std::thread::spawn(move || {
        let resp = http_json_with_timeout(
            &action_url,
            "POST",
            &format!("/api/bots/{action_bot}/browser/action"),
            &action_token,
            Some(&json!({
                "tool": "browser_open",
                "runId": action_run,
                "url": login_url
            })),
            Duration::from_secs(45),
        );
        let _ = action_tx.try_send(resp);
    });

    let mut action_result: Option<(u16, Value)> = None;
    wait_for(
        cx,
        "real server browser_open detects sign_in wall",
        Duration::from_secs(45),
        |_| {
            if action_result.is_none()
                && let Ok(res) = action_rx.try_recv()
            {
                action_result = Some(res);
            }
            action_result.is_some()
        },
    )
    .await;
    let (open_status, open_json) = action_result.expect("browser_open response");
    assert_eq!(
        open_status, 200,
        "browser_open failed: {open_status} {open_json}"
    );
    assert_eq!(open_json["ok"], json!(false), "{open_json}");
    assert_eq!(open_json["blockedByWall"], json!(true), "{open_json}");
    assert_eq!(open_json["wall"]["kind"], json!("sign_in"), "{open_json}");
    assert_eq!(
        open_json["runState"],
        json!("WAITING_HUMAN_WALL"),
        "{open_json}"
    );
    assert_eq!(
        read_sqlite_run_state(&wall_journey.root, &run_id),
        "WAITING_HUMAN_WALL"
    );

    let mut later_center: Option<Point<gpui::Pixels>> = None;
    wait_for(
        cx,
        "real websocket bot.browser.wall renders bots-browser-wall-card and later button",
        Duration::from_secs(10),
        |cx| {
            let wall_active = app_entity
                .read_with(cx, |app, cx| {
                    let pane = app.bots_pane.read(cx);
                    !pane.is_busy()
                        && pane.active_browser_wall(&bot_id).is_some_and(|wall| {
                            wall.run_id.as_deref() == Some(run_id.as_str())
                                && wall.wall_kind == "sign_in"
                        })
                })
                .unwrap_or(false);
            if !wall_active {
                return false;
            }
            probe.lock().unwrap().clear();
            let _ = window.update(cx, |_, win, cx| {
                win.draw(cx).clear();
            });
            if !probe.lock().unwrap().contains_key("bots-browser-wall-card") {
                return false;
            }
            later_center = observe_node_center(cx, window, "bots-browser-wall-later");
            later_center.is_some()
        },
    )
    .await;

    let later_pos = later_center.expect("bots-browser-wall-later center");
    window
        .update(cx, |_, win, cx| {
            dispatch_mouse_click(win, cx, later_pos);
        })
        .expect("click bots-browser-wall-later");

    let mut reopen_center: Option<Point<gpui::Pixels>> = None;
    wait_for(
        cx,
        "later collapses browser wall into bots-browser-wall-collapsed-card",
        Duration::from_secs(10),
        |cx| {
            probe.lock().unwrap().clear();
            let _ = window.update(cx, |_, win, cx| {
                win.draw(cx).clear();
            });
            let map = probe.lock().unwrap();
            if !map.contains_key("bots-browser-wall-collapsed-card")
                || map.contains_key("bots-browser-wall-card")
            {
                return false;
            }
            drop(map);
            reopen_center = observe_node_center(cx, window, "bots-browser-wall-reopen");
            reopen_center.is_some()
        },
    )
    .await;
    assert_eq!(
        read_sqlite_run_state(&wall_journey.root, &run_id),
        "WAITING_HUMAN_WALL"
    );
    assert_eq!(
        server_run_state(&wall_base_url, token, &bot_id, &run_id).as_deref(),
        Some("WAITING_HUMAN_WALL")
    );

    let reopen_pos = reopen_center.expect("bots-browser-wall-reopen center");
    window
        .update(cx, |_, win, cx| {
            dispatch_mouse_click(win, cx, reopen_pos);
        })
        .expect("click bots-browser-wall-reopen");

    let mut later_again_center: Option<Point<gpui::Pixels>> = None;
    wait_for(
        cx,
        "reopen restores bots-browser-wall-card",
        Duration::from_secs(10),
        |cx| {
            probe.lock().unwrap().clear();
            let _ = window.update(cx, |_, win, cx| {
                win.draw(cx).clear();
            });
            let map = probe.lock().unwrap();
            if !map.contains_key("bots-browser-wall-card")
                || map.contains_key("bots-browser-wall-collapsed-card")
            {
                return false;
            }
            drop(map);
            later_again_center = observe_node_center(cx, window, "bots-browser-wall-later");
            later_again_center.is_some()
        },
    )
    .await;

    let later_again_pos = later_again_center.expect("bots-browser-wall-later center 2");
    window
        .update(cx, |_, win, cx| {
            dispatch_mouse_click(win, cx, later_again_pos);
        })
        .expect("click bots-browser-wall-later before failure retry");
    let mut collapsed_ok = false;
    let deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < deadline {
        probe.lock().unwrap().clear();
        let _ = window.update(cx, |_, win, cx| {
            win.draw(cx).clear();
        });
        let has_collapsed = {
            let map = probe.lock().unwrap();
            map.contains_key("bots-browser-wall-collapsed-card")
                && !map.contains_key("bots-browser-wall-card")
        };
        if has_collapsed && observe_node_center(cx, window, "bots-browser-wall-reopen").is_some() {
            collapsed_ok = true;
            break;
        }
        cx.background_executor()
            .timer(Duration::from_millis(25))
            .await;
    }
    if !collapsed_ok {
        let probe_keys: Vec<_> = probe.lock().unwrap().keys().copied().collect();
        let active_wall = app_entity
            .read_with(cx, |app, cx| {
                let pane = app.bots_pane.read(cx);
                (pane.is_busy(), pane.active_browser_wall(&bot_id).cloned())
            })
            .ok();
        #[cfg(feature = "gallery-observe")]
        let observed: Vec<_> = window
            .update(cx, |_, win, cx| {
                win.observe_begin();
                win.draw(cx).clear();
                let nodes = win.observe_take();
                let vp = win.viewport_size();
                (
                    vp,
                    nodes
                        .into_iter()
                        .filter(|n| {
                            n.id.as_deref()
                                .is_some_and(|id| id.contains("browser-wall"))
                        })
                        .map(|n| (n.id, n.bounds, n.clip))
                        .collect::<Vec<_>>(),
                )
            })
            .ok()
            .into_iter()
            .collect();
        #[cfg(not(feature = "gallery-observe"))]
        let observed: Vec<()> = Vec::new();
        panic!(
            "timed out waiting for collapsed before real server resolve failure: probe_keys={probe_keys:?} active_wall={active_wall:?} later_again_pos={later_again_pos:?} observed={observed:?}"
        );
    }

    let started_fail = app_entity
        .update(cx, |app, cx| {
            app.bots_pane
                .update(cx, |pane, cx| pane.begin_browser_wall_resolve(&bot_id, cx))
        })
        .expect("begin failing browser wall resolve");
    assert!(started_fail, "begin_browser_wall_resolve must succeed");
    backend.resolve_bot_browser_wall(
        bot_id.clone(),
        "invalid_action".to_string(),
        Some(run_id.clone()),
    );

    let mut finish_center: Option<Point<gpui::Pixels>> = None;
    wait_for(
        cx,
        "failed resolve keeps wall card expanded and unlocks retry",
        Duration::from_secs(10),
        |cx| {
            let unlocked = app_entity
                .read_with(cx, |app, cx| {
                    let pane = app.bots_pane.read(cx);
                    !pane.is_busy()
                        && !pane.connection_requests_pending()
                        && pane
                            .active_browser_wall(&bot_id)
                            .is_some_and(|wall| wall.run_id.as_deref() == Some(run_id.as_str()))
                })
                .unwrap_or(false);
            if !unlocked {
                return false;
            }
            probe.lock().unwrap().clear();
            let _ = window.update(cx, |_, win, cx| {
                win.draw(cx).clear();
            });
            let map = probe.lock().unwrap();
            if !map.contains_key("bots-browser-wall-card")
                || map.contains_key("bots-browser-wall-collapsed-card")
            {
                return false;
            }
            drop(map);
            finish_center = observe_node_center(cx, window, "bots-browser-wall-finish");
            finish_center.is_some()
        },
    )
    .await;
    assert_eq!(
        server_run_state(&wall_base_url, token, &bot_id, &run_id).as_deref(),
        Some("WAITING_HUMAN_WALL")
    );

    let position = finish_center.expect("bots-browser-wall-finish center");
    window
        .update(cx, |_, win, cx| {
            dispatch_mouse_click(win, cx, position);
        })
        .expect("click bots-browser-wall-finish");

    wait_for(
        cx,
        "browser wall card cleared after real click resolution",
        Duration::from_secs(15),
        |cx| {
            app_entity
                .read_with(cx, |app, cx| {
                    let pane = app.bots_pane.read(cx);
                    !pane.is_busy() && pane.active_browser_wall(&bot_id).is_none()
                })
                .unwrap_or(false)
        },
    )
    .await;

    probe.lock().unwrap().clear();
    window
        .update(cx, |_, win, cx| {
            win.draw(cx).clear();
        })
        .expect("redraw after wall cleared");
    assert!(
        !probe.lock().unwrap().contains_key("bots-browser-wall-card"),
        "bots-browser-wall-card must disappear after resolve"
    );
    #[cfg(feature = "gallery-observe")]
    assert!(
        !observe_has_node(cx, window, "bots-browser-wall-card"),
        "bots-browser-wall-card must disappear from rendered observe tree"
    );

    wait_for(
        cx,
        "bot_runs state DONE via GET /api/bots/:id/runs and read-only sqlite",
        Duration::from_secs(10),
        |_| {
            read_sqlite_run_state(&wall_journey.root, &run_id) == "DONE"
                && server_run_state(&wall_base_url, token, &bot_id, &run_id).as_deref()
                    == Some("DONE")
        },
    )
    .await;

    let (run2_status, run2_json) = http_json(
        &wall_base_url,
        "POST",
        &format!("/api/bots/{bot_id}/runs"),
        token,
        Some(&json!({ "domain": "browser_ops", "prompt": "중단할 로그인 일" })),
    );
    assert!(
        matches!(run2_status, 200 | 201),
        "create second browser wall run failed: {run2_status} {run2_json}"
    );
    let run_id_2 = run2_json["runId"]
        .as_str()
        .expect("second browser wall runId")
        .to_string();

    let action_url_2 = wall_base_url.clone();
    let action_token_2 = token.to_string();
    let action_bot_2 = bot_id.clone();
    let action_run_2 = run_id_2.clone();
    let login_url_2 = format!("{fixture_origin}/login");
    let (action_tx_2, action_rx_2) = async_channel::bounded::<(u16, Value)>(1);
    std::thread::spawn(move || {
        let resp = http_json_with_timeout(
            &action_url_2,
            "POST",
            &format!("/api/bots/{action_bot_2}/browser/action"),
            &action_token_2,
            Some(&json!({
                "tool": "browser_open",
                "runId": action_run_2,
                "url": login_url_2
            })),
            Duration::from_secs(45),
        );
        let _ = action_tx_2.try_send(resp);
    });
    let mut action_result_2: Option<(u16, Value)> = None;
    wait_for(
        cx,
        "second real server browser_open detects sign_in wall",
        Duration::from_secs(45),
        |_| {
            if action_result_2.is_none()
                && let Ok(res) = action_rx_2.try_recv()
            {
                action_result_2 = Some(res);
            }
            action_result_2.is_some()
        },
    )
    .await;
    let (open2_status, open2_json) = action_result_2.expect("second browser_open response");
    assert_eq!(open2_status, 200, "{open2_json}");
    assert_eq!(open2_json["blockedByWall"], json!(true), "{open2_json}");

    let mut abort_center: Option<Point<gpui::Pixels>> = None;
    wait_for(
        cx,
        "second wall renders bots-browser-wall-abort",
        Duration::from_secs(10),
        |cx| {
            let wall_active = app_entity
                .read_with(cx, |app, cx| {
                    let pane = app.bots_pane.read(cx);
                    !pane.is_busy()
                        && pane
                            .active_browser_wall(&bot_id)
                            .is_some_and(|wall| wall.run_id.as_deref() == Some(run_id_2.as_str()))
                })
                .unwrap_or(false);
            if !wall_active {
                return false;
            }
            abort_center = observe_node_center(cx, window, "bots-browser-wall-abort");
            abort_center.is_some()
        },
    )
    .await;

    let abort_pos = abort_center.expect("bots-browser-wall-abort center");
    window
        .update(cx, |_, win, cx| {
            dispatch_mouse_click(win, cx, abort_pos);
        })
        .expect("click bots-browser-wall-abort");

    wait_for(
        cx,
        "second wall cleared and run CANCELLED after abort click",
        Duration::from_secs(15),
        |cx| {
            let cleared = app_entity
                .read_with(cx, |app, cx| {
                    let pane = app.bots_pane.read(cx);
                    !pane.is_busy() && pane.active_browser_wall(&bot_id).is_none()
                })
                .unwrap_or(false);
            cleared
                && read_sqlite_run_state(&wall_journey.root, &run_id_2) == "CANCELLED"
                && server_run_state(&wall_base_url, token, &bot_id, &run_id_2).as_deref()
                    == Some("CANCELLED")
        },
    )
    .await;

    if let Some(wall) = wall_journey_slot
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .take()
    {
        wall.cleanup();
    }
    drop(fixture);
}
