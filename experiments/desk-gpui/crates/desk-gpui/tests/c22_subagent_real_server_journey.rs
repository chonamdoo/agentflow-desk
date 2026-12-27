use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use desk_protocol::{
    DeskClient, DeskConfig, HostMode, ItemStatus, LiveStreamSupport, WsServerMessage,
    classify_realtime_event_notices,
};
use gpui::{AppContext, AsyncApp, Bounds, Entity, Point, WindowBounds, WindowOptions, px, size};
use serde_json::{Value, json};

use crate::backend::{
    BackendController, BackendMsg, ConnectionMode, map_realtime_notice_to_backend_msg,
};
use crate::bench::BenchTracker;
use crate::cli::Args;
use crate::icons::DeskAssets;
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
    printf '%s\n' '{"type":"assistant","message":{"content":[{"type":"tool_use","id":"c22-child-a","name":"Agent","input":{"description":"테스트 실패 원인 조사","subagent_type":"research"}}]}}'
    printf '%s\n' '{"type":"system","subtype":"task_started","task_id":"task-c22-a","tool_use_id":"c22-child-a","task_type":"local_agent","description":"테스트 실패 원인 조사"}'
    printf '%s\n' '{"type":"assistant","message":{"content":[{"type":"tool_use","id":"c22-child-b","name":"Agent","input":{"description":"변경 파일 검토","subagent_type":"reviewer"}}]}}'
    printf '%s\n' '{"type":"system","subtype":"task_started","task_id":"task-c22-b","tool_use_id":"c22-child-b","task_type":"local_agent","description":"변경 파일 검토"}'
    case "$*" in
      *"[C22:hold]"*)
        sleep 600
        ;;
    esac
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

pub fn run() {
    let journey = Arc::new(Journey {
        root: make_temp_dir("af-c22-gpui-journey"),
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
    let claude_bin = write_fake_c22_claude(&bin_dir);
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

                let wall_env = BrowserWallEnv {
                    journey: &journey,
                    base_url: &base_url_after,
                    token: host_token,
                    backend: &backend,
                    ui_tx: &ui_tx,
                };
                verify_browser_wall_journey(cx, window, &app_entity, &wall_env).await;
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

struct BrowserWallEnv<'a> {
    journey: &'a Journey,
    base_url: &'a str,
    token: &'a str,
    backend: &'a BackendController,
    ui_tx: &'a async_channel::Sender<BackendMsg>,
}

fn run_sqlite(root: &Path, sql: &str) -> String {
    let db_path = root.join("data/agentflow.db");
    let mut child = Command::new("sqlite3")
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
        .write_all(format!(".timeout 10000\n{sql}\n").as_bytes())
        .expect("write sqlite3 sql");
    let output = child.wait_with_output().expect("wait sqlite3");
    assert!(
        output.status.success(),
        "sqlite3 failed ({}): {}",
        output.status,
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).trim().to_string()
}

fn seed_browser_wall_run(base_url: &str, token: &str, root: &Path) -> (String, String) {
    let (bot_status, bot_json) = http_json(
        base_url,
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
    let (run_status, run_json) = http_json(
        base_url,
        "POST",
        &format!("/api/bots/{bot_id}/runs"),
        token,
        Some(&json!({ "prompt": "로그인이 필요한 일" })),
    );
    assert!(
        matches!(run_status, 200 | 201),
        "create browser wall run failed: {run_status} {run_json}"
    );
    let run_id = run_json["runId"]
        .as_str()
        .expect("browser wall runId")
        .to_string();
    assert!(
        run_id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_'),
        "unexpected browser wall runId: {run_id}"
    );
    run_sqlite(
        root,
        &format!("UPDATE bot_runs SET state = 'WAITING_HUMAN_WALL' WHERE run_id = '{run_id}';"),
    );
    let seeded_state = run_sqlite(
        root,
        &format!("SELECT state FROM bot_runs WHERE run_id = '{run_id}';"),
    );
    assert_eq!(
        seeded_state, "WAITING_HUMAN_WALL",
        "expected WAITING_HUMAN_WALL after seeding run {run_id}"
    );
    (bot_id, run_id)
}

fn build_browser_wall_msg(bot_id: &str, run_id: &str, connection: u64) -> BackendMsg {
    let ts = "2026-12-22T00:00:00.000000+00:00";
    let frame = json!({
        "type": "events",
        "events": [{
            "seq": 0,
            "sessionId": null,
            "type": "bot.browser.wall",
            "payload": {
                "botId": bot_id,
                "runId": run_id,
                "wallKind": "sign_in",
                "url": "https://example.com/login",
                "origin": "https://example.com",
                "siteEtld1": "example.com",
                "signal": "url:login",
                "message": "Sign-in gate detected; run paused in WAITING_HUMAN_WALL",
                "at": ts
            },
            "ts": ts
        }]
    });
    let WsServerMessage::Events { events } =
        serde_json::from_value(frame).expect("decode server bot.browser.wall frame")
    else {
        panic!("expected events frame for bot.browser.wall");
    };
    let notices = classify_realtime_event_notices(&events[0]);
    assert_eq!(
        notices.len(),
        1,
        "expected one notice for bot.browser.wall, got {notices:?}"
    );
    map_realtime_notice_to_backend_msg(notices.into_iter().next().expect("wall notice"), connection)
        .expect("map bot.browser.wall notice to BackendMsg")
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
fn observe_nodes(
    cx: &mut AsyncApp,
    window: gpui::AnyWindowHandle,
) -> Vec<gpui::observe::ObservedNode> {
    window
        .update(cx, |_, win, cx| {
            win.observe_begin();
            win.draw(cx).clear();
            win.observe_take()
        })
        .expect("observe browser wall frame")
}

#[cfg(feature = "gallery-observe")]
fn visible_node_center(
    nodes: &[gpui::observe::ObservedNode],
    id: &str,
) -> Option<Point<gpui::Pixels>> {
    let node = nodes.iter().find(|n| n.id.as_deref() == Some(id))?;
    let b = node.bounds;
    let visible = b.size.width > px(0.0)
        && b.size.height > px(0.0)
        && b.left() >= node.clip.left()
        && b.right() <= node.clip.right()
        && b.top() >= node.clip.top()
        && b.bottom() <= node.clip.bottom();
    visible.then(|| b.center())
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

async fn finish_browser_wall(
    cx: &mut AsyncApp,
    window: gpui::AnyWindowHandle,
    backend: &BackendController,
    bot_id: &str,
    run_id: &str,
) {
    #[cfg(feature = "gallery-observe")]
    {
        let _ = (backend, bot_id, run_id);
        let mut finish_center: Option<Point<gpui::Pixels>> = None;
        wait_for(
            cx,
            "bots-browser-wall-card and bots-browser-wall-finish rendered and unclipped",
            Duration::from_secs(10),
            |cx| {
                let nodes = observe_nodes(cx, window);
                let has_card = visible_node_center(&nodes, "bots-browser-wall-card").is_some();
                let finish = visible_node_center(&nodes, "bots-browser-wall-finish");
                if has_card && finish.is_some() {
                    finish_center = finish;
                    true
                } else {
                    false
                }
            },
        )
        .await;
        let position = finish_center.expect("bots-browser-wall-finish center");
        window
            .update(cx, |_, win, cx| {
                dispatch_mouse_click(win, cx, position);
            })
            .expect("click bots-browser-wall-finish");
    }
    #[cfg(not(feature = "gallery-observe"))]
    {
        window
            .update(cx, |_, win, cx| {
                win.draw(cx).clear();
            })
            .expect("draw browser wall card");
        backend.resolve_bot_browser_wall(
            bot_id.to_string(),
            "finish".to_string(),
            Some(run_id.to_string()),
        );
    }
}

async fn verify_browser_wall_journey(
    cx: &mut AsyncApp,
    window: gpui::AnyWindowHandle,
    app_entity: &Entity<DeskApp>,
    env: &BrowserWallEnv<'_>,
) {
    let target = size(px(1440.0), px(900.0));
    window.update(cx, |_, win, _| win.resize(target)).unwrap();
    wait_for(
        cx,
        "browser wall viewport restored to 1440x900",
        Duration::from_secs(5),
        |cx| {
            window
                .update(cx, |_, win, _| win.viewport_size() == target)
                .unwrap()
        },
    )
    .await;

    let (bot_id, run_id) = seed_browser_wall_run(env.base_url, env.token, &env.journey.root);
    env.backend.refresh_bots();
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

    env.ui_tx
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
                })
                .unwrap_or(false)
        },
    )
    .await;

    let wall_msg = build_browser_wall_msg(&bot_id, &run_id, env.backend.connection_generation());
    env.ui_tx
        .try_send(wall_msg)
        .expect("enqueue bot.browser.wall message");
    wait_for(
        cx,
        "browser wall card state active on bot",
        Duration::from_secs(10),
        |cx| {
            app_entity
                .read_with(cx, |app, cx| {
                    let pane = app.bots_pane.read(cx);
                    !pane.is_busy()
                        && pane.active_browser_wall(&bot_id).is_some_and(|wall| {
                            wall.run_id.as_deref() == Some(run_id.as_str())
                                && wall.wall_kind == "sign_in"
                        })
                })
                .unwrap_or(false)
        },
    )
    .await;

    finish_browser_wall(cx, window, env.backend, &bot_id, &run_id).await;

    wait_for(
        cx,
        "browser wall card cleared after finishing",
        Duration::from_secs(10),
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
    #[cfg(feature = "gallery-observe")]
    wait_for(
        cx,
        "bots-browser-wall-card removed from rendered frame",
        Duration::from_secs(10),
        |cx| {
            !observe_nodes(cx, window)
                .iter()
                .any(|n| n.id.as_deref() == Some("bots-browser-wall-card"))
        },
    )
    .await;

    wait_for(
        cx,
        "bot_runs state DONE in sqlite and GET /api/bots/:id/runs",
        Duration::from_secs(10),
        |_| {
            let db_state = run_sqlite(
                &env.journey.root,
                &format!("SELECT state FROM bot_runs WHERE run_id = '{run_id}';"),
            );
            db_state == "DONE"
                && server_run_state(env.base_url, env.token, &bot_id, &run_id).as_deref()
                    == Some("DONE")
        },
    )
    .await;
}
