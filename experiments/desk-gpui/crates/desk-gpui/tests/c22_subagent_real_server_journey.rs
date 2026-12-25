use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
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

                verify_work_items_journey(
                    cx,
                    window,
                    &app_entity,
                    &base_url_after,
                    host_token,
                    &sid,
                )
                .await;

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

#[cfg(feature = "gallery-observe")]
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

#[cfg(feature = "gallery-observe")]
fn find_visible_node_center(
    nodes: &[gpui::observe::ObservedNode],
    id: &str,
) -> Option<Point<gpui::Pixels>> {
    let node = nodes.iter().find(|n| n.id.as_deref() == Some(id))?;
    let b = node.bounds;
    if b.size.width > px(0.0)
        && b.size.height > px(0.0)
        && b.left() >= node.clip.left()
        && b.right() <= node.clip.right()
        && b.top() >= node.clip.top()
        && b.bottom() <= node.clip.bottom()
    {
        Some(b.center())
    } else {
        None
    }
}

#[cfg(feature = "gallery-observe")]
async fn wait_for_visible_node_center(
    cx: &mut AsyncApp,
    window: gpui::AnyWindowHandle,
    id: &str,
    label: &str,
) -> Point<gpui::Pixels> {
    let started = Instant::now();
    loop {
        let nodes = observe_frame(cx, window);
        if let Some(center) = find_visible_node_center(&nodes, id) {
            return center;
        }
        assert!(
            started.elapsed() < Duration::from_secs(15),
            "timed out waiting for visible selector '{id}' ({label})"
        );
        cx.background_executor()
            .timer(Duration::from_millis(25))
            .await;
    }
}

#[cfg(feature = "gallery-observe")]
fn press_and_release(win: &mut gpui::Window, cx: &mut gpui::App, position: Point<gpui::Pixels>) {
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

#[cfg(feature = "gallery-observe")]
async fn click_selector(cx: &mut AsyncApp, window: gpui::AnyWindowHandle, id: &str, label: &str) {
    let center = wait_for_visible_node_center(cx, window, id, label).await;
    window
        .update(cx, |_, win, cx| {
            press_and_release(win, cx, center);
            win.draw(cx).clear();
        })
        .expect("dispatch click on selector");
}

#[cfg(feature = "gallery-observe")]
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

#[cfg(feature = "gallery-observe")]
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

#[cfg(feature = "gallery-observe")]
fn mcp_transition_work_item(
    base_url: &str,
    token: &str,
    sid: &str,
    item_id: &str,
    status: &str,
    expected_revision: i64,
) -> (u16, Value) {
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
                "name": "desk.session.work_items.transition",
                "arguments": {
                    "sessionId": sid,
                    "itemId": item_id,
                    "status": status,
                    "expectedRevision": expected_revision,
                }
            }
        })),
    )
}

#[cfg(feature = "gallery-observe")]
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

#[cfg(feature = "gallery-observe")]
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

#[cfg(feature = "gallery-observe")]
async fn prepare_work_items_surface(
    cx: &mut AsyncApp,
    window: gpui::AnyWindowHandle,
    app: &Entity<DeskApp>,
    sid: &str,
) {
    let target = size(px(1440.0), px(900.0));
    window.update(cx, |_, win, _| win.resize(target)).unwrap();
    wait_for(
        cx,
        "desktop window resized to 1440x900 for work items",
        Duration::from_secs(5),
        |cx| {
            window
                .update(cx, |_, win, _| win.viewport_size() == target)
                .unwrap()
        },
    )
    .await;
    app.update(cx, |app, cx| {
        app.thread_pane.update(cx, |pane, cx| {
            pane.pending_approvals.clear();
            pane.layout_probe = None;
            cx.notify();
        });
    })
    .expect("reset pane overlays for work items journey");
    wait_for(
        cx,
        "active writable session ready for work items",
        Duration::from_secs(10),
        |cx| {
            app.read_with(cx, |app, cx| {
                let pane = app.thread_pane.read(cx);
                pane.session_id.as_deref() == Some(sid)
                    && pane.can_mutate_work_items()
                    && !pane.loading
            })
            .unwrap_or(false)
        },
    )
    .await;
}

#[cfg(feature = "gallery-observe")]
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
            "idempotencyKey": "c22-wi-remote-1",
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
    let expanded = app
        .read_with(cx, |app, cx| app.thread_pane.read(cx).work_items_expanded)
        .unwrap_or(false);
    if !expanded {
        click_selector(cx, window, "work-items-toggle", "할 일 펼치기 단추").await;
    }
    let _ = wait_for_visible_node_center(cx, window, "work-item-row-0", "첫 할 일 줄").await;
    let _ = wait_for_visible_node_center(cx, window, "work-item-row-1", "둘째 할 일 줄").await;
    (human_item_id, remote_item_id)
}

#[cfg(feature = "gallery-observe")]
async fn step_mcp_progress_complete_and_reject_revert(
    cx: &mut AsyncApp,
    window: gpui::AnyWindowHandle,
    app: &Entity<DeskApp>,
    base_url: &str,
    token: &str,
    sid: &str,
    human_item_id: &str,
) {
    let (st_mcp, mcp_ok) =
        mcp_transition_work_item(base_url, token, sid, human_item_id, "in_progress", 1);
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
        mcp_ok["result"]["structuredContent"]["workItem"]["revision"],
        2
    );
    wait_for(
        cx,
        "MCP in_progress status reflected on screen",
        Duration::from_secs(15),
        |cx| {
            let state_ok = app
                .read_with(cx, |app, cx| {
                    app.thread_pane.read(cx).work_items.iter().any(|w| {
                        w.id == human_item_id && w.status == "in_progress" && w.revision == 2
                    })
                })
                .unwrap_or(false);
            state_ok && work_items_bar_contains_text(&observe_frame(cx, window), "진행 중")
        },
    )
    .await;

    let human_idx = displayed_row_index(cx, app, human_item_id);
    click_selector(
        cx,
        window,
        &format!("work-item-confirm-{human_idx}"),
        "할 일 완료 처리 단추",
    )
    .await;
    wait_for(
        cx,
        "human completion verified_done on screen",
        Duration::from_secs(15),
        |cx| {
            app.read_with(cx, |app, cx| {
                app.thread_pane.read(cx).work_items.iter().any(|w| {
                    w.id == human_item_id
                        && w.status == "verified_done"
                        && w.evidence_ref.as_deref() == Some("user_confirmed")
                        && w.revision == 3
                })
            })
            .unwrap_or(false)
        },
    )
    .await;
    let server_done = find_server_work_item(base_url, token, sid, human_item_id)
        .expect("server item after completion");
    assert_eq!(server_done["status"], "verified_done");
    assert_eq!(server_done["evidenceRef"], "user_confirmed");
    assert_eq!(server_done["revision"], 3);

    let (st_revert, revert_resp) =
        mcp_transition_work_item(base_url, token, sid, human_item_id, "open", 3);
    assert_eq!(st_revert, 200, "MCP revert HTTP {st_revert}: {revert_resp}");
    assert_eq!(
        revert_resp["error"]["data"]["code"], "mcp_terminal_status_locked",
        "unexpected MCP revert response: {revert_resp}"
    );
    let server_still_done = find_server_work_item(base_url, token, sid, human_item_id)
        .expect("server item after rejected MCP revert");
    assert_eq!(server_still_done["status"], "verified_done");
    assert_eq!(server_still_done["revision"], 3);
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
    let done_idx = displayed_row_index(cx, app, human_item_id);
    let _ = wait_for_visible_node_center(
        cx,
        window,
        &format!("work-item-row-{done_idx}"),
        "완료된 할 일 줄",
    )
    .await;
    wait_for(
        cx,
        "completed item stays visible as 완료 after rejected MCP revert",
        Duration::from_secs(10),
        |cx| {
            let state_ok = app
                .read_with(cx, |app, cx| {
                    app.thread_pane.read(cx).work_items.iter().any(|w| {
                        w.id == human_item_id && w.status == "verified_done" && w.revision == 3
                    })
                })
                .unwrap_or(false);
            state_ok && work_items_bar_contains_text(&observe_frame(cx, window), "완료")
        },
    )
    .await;
}

#[cfg(feature = "gallery-observe")]
async fn step_stale_revision_conflict_refreshes_with_korean_notice(
    cx: &mut AsyncApp,
    window: gpui::AnyWindowHandle,
    app: &Entity<DeskApp>,
    base_url: &str,
    token: &str,
    sid: &str,
    remote_item_id: &str,
) {
    let remote_idx = displayed_row_index(cx, app, remote_item_id);
    click_selector(
        cx,
        window,
        &format!("work-item-more-{remote_idx}"),
        "할 일 더 보기 단추",
    )
    .await;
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

#[cfg(feature = "gallery-observe")]
async fn verify_work_items_journey(
    cx: &mut AsyncApp,
    window: gpui::AnyWindowHandle,
    app: &Entity<DeskApp>,
    base_url: &str,
    token: &str,
    sid: &str,
) {
    prepare_work_items_surface(cx, window, app, sid).await;
    let (human_item_id, remote_item_id) =
        step_add_and_sync_remote_work_items(cx, window, app, base_url, token, sid).await;
    step_mcp_progress_complete_and_reject_revert(
        cx,
        window,
        app,
        base_url,
        token,
        sid,
        &human_item_id,
    )
    .await;
    step_stale_revision_conflict_refreshes_with_korean_notice(
        cx,
        window,
        app,
        base_url,
        token,
        sid,
        &remote_item_id,
    )
    .await;
    eprintln!("C22_STEP6_WORK_ITEMS_REAL_SERVER_VERIFIED");
}

#[cfg(not(feature = "gallery-observe"))]
async fn verify_work_items_journey(
    _cx: &mut AsyncApp,
    _window: gpui::AnyWindowHandle,
    _app: &Entity<DeskApp>,
    _base_url: &str,
    _token: &str,
    _sid: &str,
) {
    eprintln!(
        "C22_STEP6_WORK_ITEMS_JOURNEY_SKIPPED: selector clicks require --features gallery-observe"
    );
}
