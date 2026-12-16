use std::collections::BTreeMap;
use std::io::{BufRead, BufReader};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use desk_protocol::{
    ConnectionState, CreateBotRequest, CreateRoomRequest, DeskClient, DeskConfig, HostMode,
};
use gpui::{
    AnyWindowHandle, App, AppContext, Application, Bounds, Entity, WindowBounds, WindowOptions,
    point, px, size,
};
use serde_json::json;

use crate::backend::{BackendController, BackendMsg, ConnectionMode};
use crate::bench::BenchTracker;
use crate::cli::Args;
use crate::composer::{ComposerAttachment, ComposerAttachmentKind};
use crate::icons::DeskAssets;
use crate::project_home_confirm::{PreSendReadiness, PreSendTargetKind};
use crate::project_home_starters::{
    DraftTargetKey, StarterAction, StarterResolutionMode, home_starter_cards,
};
use crate::theme::ThemeMode;
use crate::thread_pane::can_interrupt_session;
use crate::ui_components::home_project_request::{HomeProjectRequestUiState, HomeProjectTarget};
use crate::{CenterMode, DeskApp, build_app_keybindings};

struct TempDirGuard(PathBuf);

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

struct ChildGuard(Option<Child>);

impl ChildGuard {
    fn shutdown(&mut self) {
        if let Some(mut child) = self.0.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

impl Drop for ChildGuard {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn write_turnless_claude_stub(home: &Path) -> PathBuf {
    let bin_dir = home.join("bin");
    std::fs::create_dir_all(&bin_dir).expect("create stub bin dir");
    let claude_bin = bin_dir.join("claude");
    let discovery = json!({
        "type": "control_response",
        "response": {
            "subtype": "success",
            "request_id": "req_1",
            "response": {
                "models": [{ "value": "claude-stub-1197", "displayName": "Stub" }]
            }
        }
    });
    std::fs::write(
        &claude_bin,
        format!("#!/bin/sh\nread -r line\nprintf '%s\\n' '{discovery}'\n"),
    )
    .expect("write turnless claude stub");
    std::fs::set_permissions(&claude_bin, std::fs::Permissions::from_mode(0o755))
        .expect("chmod claude stub");
    claude_bin
}

fn start_isolated_desk_server(root: &Path, token: &str, port: u16) -> (String, ChildGuard) {
    let bin = crate::test_server_bin::af_desk_server_bin();
    let migrations_dir = crate::test_server_bin::migrations_dir();
    assert!(
        migrations_dir.is_dir(),
        "migrations_dir missing: {}",
        migrations_dir.display()
    );
    let lock_dir = root.join("lock");
    let data_dir = root.join("data");
    let xdg_config = root.join(".config");
    let xdg_data = root.join(".local/share");
    let xdg_state = root.join(".local/state");
    let xdg_cache = root.join(".cache");
    let codeden_home = root.join(".codeden");
    for dir in [
        &lock_dir,
        &data_dir,
        &xdg_config,
        &xdg_data,
        &xdg_state,
        &xdg_cache,
        &codeden_home,
    ] {
        std::fs::create_dir_all(dir).expect("create isolated server dir");
    }
    let claude_stub = write_turnless_claude_stub(root);
    let mut child = Command::new(&bin)
        .env("HOME", root)
        .env("AFDESK_HOME", root)
        .env("AF_DESK_HOME", root)
        .env("XDG_CONFIG_HOME", &xdg_config)
        .env("XDG_DATA_HOME", &xdg_data)
        .env("XDG_STATE_HOME", &xdg_state)
        .env("XDG_CACHE_HOME", &xdg_cache)
        .env("CODEDEN_HOME", &codeden_home)
        .env(
            "AFDESK_TAILSCALE_BIN",
            "/nonexistent/af-privacy-guard-tailscale",
        )
        .env("AFDESK_TEST", "1")
        .env_remove("AF_BIN")
        .env("AGENT_FLOW_STATE_ROOT", &data_dir)
        .env("AFDESK_DISABLE_LIVE_MODEL_DISCOVERY", "1")
        .env("AFDESK_DISABLE_ROUTINE_SCHEDULER", "1")
        .env("AFDESK_DISABLE_STORAGE_MAINTENANCE", "1")
        .env("AFDESK_TEST_PROVIDER_BIN", &claude_stub)
        .env("AFDESK_TEST_DISCOVERY_BIN_CLAUDE", &claude_stub)
        .env("AFDESK_TEST_DISCOVERY_BIN_CODEX", root.join("absent-codex"))
        .env("AFDESK_TEST_DISCOVERY_BIN_AGY", root.join("absent-agy"))
        .env("NO_PROXY", "127.0.0.1,localhost,::1")
        .env("no_proxy", "127.0.0.1,localhost,::1")
        .env("AFDESK_TOKEN", token)
        .arg("--host")
        .arg("127.0.0.1")
        .arg("--port")
        .arg(port.to_string())
        .arg("--lock-home")
        .arg(&lock_dir)
        .arg("--data-dir")
        .arg(&data_dir)
        .arg("--migrations-dir")
        .arg(&migrations_dir)
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()
        .expect("spawn af-desk-server");

    let stdout = child.stdout.take().expect("server stdout");
    let mut reader = BufReader::new(stdout);
    let mut line = String::new();
    let mut bound_url = None;
    for _ in 0..40 {
        line.clear();
        let n = reader.read_line(&mut line).expect("read server ready line");
        if n == 0 {
            break;
        }
        if let Ok(val) = serde_json::from_str::<serde_json::Value>(line.trim())
            && val.get("ready").and_then(serde_json::Value::as_bool) == Some(true)
            && let Some(u) = val.get("url").and_then(serde_json::Value::as_str)
        {
            bound_url = Some(u.to_string());
            break;
        }
    }
    let url = bound_url.expect("af-desk-server did not emit ready JSON");
    (url, ChildGuard(Some(child)))
}

fn create_local_project(root: &Path, base_url: &str, token: &str, name: &str) -> String {
    let project_dir = root.join("gpui-owner-workspace");
    std::fs::create_dir_all(&project_dir).expect("create project_dir");
    let body = json!({
        "name": name,
        "source": { "type": "local", "path": project_dir.to_str().expect("project path utf8") }
    })
    .to_string();
    let out = Command::new("curl")
        .arg("-fsS")
        .arg("-X")
        .arg("POST")
        .arg("-H")
        .arg(format!("Authorization: Bearer {token}"))
        .arg("-H")
        .arg("Content-Type: application/json")
        .arg("-d")
        .arg(&body)
        .arg(format!("{base_url}/api/projects"))
        .output()
        .expect("POST /api/projects via curl");
    assert!(
        out.status.success(),
        "POST /api/projects failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let created: serde_json::Value =
        serde_json::from_slice(&out.stdout).expect("parse created project JSON");
    created
        .get("project")
        .and_then(|p| p.get("id"))
        .or_else(|| created.get("id"))
        .and_then(serde_json::Value::as_str)
        .map(str::to_string)
        .expect("created project id")
}

fn start_turnless_session(
    base_url: &str,
    token: &str,
    project_id: &str,
    title: &str,
    status: &str,
) -> String {
    let body = json!({
        "projectId": project_id,
        "role": "worker",
        "provider": "claude",
        "title": title,
        "purpose": title,
        "status": status,
        "createWorktree": false
    })
    .to_string();
    let out = Command::new("curl")
        .arg("-fsS")
        .arg("-X")
        .arg("POST")
        .arg("-H")
        .arg(format!("Authorization: Bearer {token}"))
        .arg("-H")
        .arg("Content-Type: application/json")
        .arg("-d")
        .arg(&body)
        .arg(format!("{base_url}/api/sessions"))
        .output()
        .expect("POST /api/sessions via curl");
    assert!(
        out.status.success(),
        "POST /api/sessions failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let created: serde_json::Value =
        serde_json::from_slice(&out.stdout).expect("parse created session JSON");
    created
        .get("sessionId")
        .or_else(|| created.get("session").and_then(|s| s.get("id")))
        .or_else(|| created.get("id"))
        .and_then(serde_json::Value::as_str)
        .map(str::to_string)
        .expect("created session id")
}

fn make_attachment(root: &Path, name: &str) -> ComposerAttachment {
    let path = root.join(name);
    std::fs::write(&path, format!("fixture:{name}\n")).expect("write attachment fixture");
    ComposerAttachment {
        path,
        name: name.to_string(),
        size_bytes: 32,
        kind: ComposerAttachmentKind::File,
        media_type: "text/plain".to_string(),
    }
}

async fn wait_for_ui(
    cx: &mut gpui::AsyncApp,
    app_entity: &Entity<DeskApp>,
    label: &str,
    mut predicate: impl FnMut(&mut gpui::AsyncApp) -> bool,
) {
    let start = Instant::now();
    while !predicate(cx) {
        if start.elapsed() >= Duration::from_secs(10) {
            let diag = app_entity
                .read_with(cx, |app, cx| {
                    let tp = app.task_pane.read(cx);
                    format!(
                        "request={:?} composer={:?} attachments={} readiness={:?} mode={:?} active={:?} orch={:?} active_proj={:?} task_sessions={:?}",
                        app.home_project_request_state,
                        app.thread_pane.read(cx).composer.text(),
                        app.thread_pane.read(cx).pending_attachments.len(),
                        *app.pre_send_readiness_slot.lock().expect("readiness"),
                        app.center_mode,
                        app.active_session_id,
                        app.orchestrator_session_id,
                        app.active_project_id,
                        tp.sessions
                            .iter()
                            .map(|s| (&s.id, &s.project_id))
                            .collect::<Vec<_>>()
                    )
                })
                .expect("read wait_for_ui diag");
            panic!("timed out waiting for GPUI state: {label} ({diag})");
        }
        cx.background_executor()
            .timer(Duration::from_millis(15))
            .await;
    }
}

async fn settle_and_draw(cx: &mut gpui::AsyncApp, any_win: AnyWindowHandle) {
    cx.background_executor()
        .timer(Duration::from_millis(25))
        .await;
    any_win
        .update(cx, |_, window, cx| {
            window.draw(cx).clear();
        })
        .expect("draw hidden DeskApp window");
    cx.background_executor()
        .timer(Duration::from_millis(25))
        .await;
}

#[cfg(feature = "gallery-observe")]
async fn capture_product(
    cx: &mut gpui::AsyncApp,
    app: &Entity<DeskApp>,
    window: AnyWindowHandle,
    stage: &str,
) {
    let Some(folder) = std::env::var_os("AF_GPUI_CAPTURE_DIR").map(PathBuf::from) else {
        return;
    };
    std::fs::create_dir_all(&folder).expect("create evidence directory");
    let original = window.update(cx, |_, w, _| w.viewport_size()).unwrap();
    let original_mode = app.read_with(cx, |app, _| app.theme_mode).unwrap();
    for (width, height) in [(1280, 800), (1440, 900), (900, 640)] {
        let wanted = size(px(width as f32), px(height as f32));
        window.update(cx, |_, w, _| w.resize(wanted)).unwrap();
        wait_for_ui(cx, app, "capture target resize", |cx| {
            window
                .update(cx, |_, w, _| w.viewport_size() == wanted)
                .unwrap()
        })
        .await;
        for (theme, mode) in [("dark", ThemeMode::Dark), ("light", ThemeMode::Light)] {
            app.update(cx, |app, cx| app.set_theme_mode(mode, cx))
                .unwrap();
            settle_and_draw(cx, window).await;
            let ((w,h,mut bytes),rows)=window.update(cx,|_,win,cx| {
                win.observe_begin(); win.draw(cx).clear(); let nodes=win.observe_take();
                let rect=|b: gpui::Bounds<gpui::Pixels>| [f32::from(b.origin.x),f32::from(b.origin.y),f32::from(b.size.width),f32::from(b.size.height)];
                let rows=nodes.into_iter().filter(|n| n.id.is_some() || n.text.is_some()).map(|n| json!({"id":n.id,"bounds":rect(n.bounds),"clip":rect(n.clip),"text_node":n.text.is_some()})).collect::<Vec<_>>();
                (win.observe_render_image().expect("actual Metal frame"),rows)
            }).expect("read Metal and accessibility geometry");
            for p in bytes.chunks_exact_mut(4) {
                p.swap(0, 2);
            }
            let name = format!("{stage}-{width}x{height}-{theme}");
            image::save_buffer(
                folder.join(format!("{name}.png")),
                &bytes,
                w,
                h,
                image::ColorType::Rgba8,
            )
            .unwrap();
            std::fs::write(
                folder.join(format!("{name}.json")),
                serde_json::to_vec(&rows).unwrap(),
            )
            .unwrap();
            println!("PRODUCT_FRAME {name} {w}x{h}");
        }
    }
    app.update(cx, |app, cx| app.set_theme_mode(original_mode, cx))
        .unwrap();
    window.update(cx, |_, w, _| w.resize(original)).unwrap();
    settle_and_draw(cx, window).await;
}

async fn assert_empty_project_layout(
    cx: &mut gpui::AsyncApp,
    app: &Entity<DeskApp>,
    window: AnyWindowHandle,
    session: &str,
) {
    let probe: crate::bots_pane::LayoutProbe = Default::default();
    wait_for_ui(cx, app, "empty project chat hydration", |cx| {
        app.read_with(cx, |app, cx| {
            let pane = app.thread_pane.read(cx);
            app.center_mode == CenterMode::Project
                && pane.session_id.as_deref() == Some(session)
                && !pane.loading
                && pane.items.is_empty()
        })
        .expect("read selected empty chat")
    })
    .await;
    app.update(cx, |app, cx| {
        app.thread_pane.update(cx, |pane, cx| {
            pane.layout_probe = Some(probe.clone());
            cx.notify();
        })
    })
    .expect("install project layout probe");
    #[cfg(feature = "gallery-observe")]
    capture_product(cx, app, window, "project").await;
    for (width, height) in [(1280.0, 800.0), (900.0, 640.0)] {
        let target = size(px(width), px(height));
        window
            .update(cx, |_, w, _| w.resize(target))
            .expect("resize project chat");
        wait_for_ui(cx, app, "project viewport resize", |cx| {
            window
                .update(cx, |_, w, _| w.viewport_size() == target)
                .expect("read viewport")
        })
        .await;
        probe.lock().expect("clear old geometry").clear();
        settle_and_draw(cx, window).await;
        let geometry = probe.lock().expect("read geometry");
        let visible = |key| {
            let b = *geometry
                .get(key)
                .unwrap_or_else(|| panic!("{width}x{height}: missing {key}"));
            assert!(
                b.size.width > px(0.)
                    && b.size.height > px(0.)
                    && b.left() >= px(0.)
                    && b.right() <= target.width
                    && b.top() >= px(0.)
                    && b.bottom() <= target.height,
                "{width}x{height}: clipped {key} {b:?}"
            );
            b
        };
        let tabs = visible("project-tabs");
        let problem = visible("project-starter-problem-session-row");
        let composer = visible("thread-composer-card");
        let send = visible("thread-send-btn");
        assert_eq!(send.size, size(px(38.), px(38.)), "D send hit area");
        assert!(
            (f32::from(composer.bottom() - send.bottom()) - 9.).abs() <= 1.,
            "D send bottom inset: {composer:?} / {send:?}"
        );
        assert!(
            (f32::from(composer.right() - send.right()) - 11.).abs() <= 1.,
            "D send right inset: {composer:?} / {send:?}"
        );
        for key in [
            "project-overview",
            "project-environment",
            "project-connections",
            "project-manager",
        ] {
            let pill = visible(key);
            assert!(
                tabs.bottom() <= pill.top() && pill.bottom() <= problem.top(),
                "{key} overlaps project navigation"
            );
        }
        assert!(
            problem.bottom() <= composer.top()
                && composer.bottom() >= target.height - px(100.)
                && send.top() >= composer.top()
                && send.bottom() <= composer.bottom(),
            "project composer not pinned: {composer:?} send={send:?}"
        );
        println!(
            "PROJECT_EMPTY_LAYOUT {width}x{height} tabs={tabs:?} problem={problem:?} composer={composer:?} send={send:?}"
        );
    }
    app.update(cx, |app, cx| {
        app.open_project_evidence_window(
            WindowOptions {
                show: false,
                focus: false,
                ..Default::default()
            },
            cx,
        );
        let detached = app
            .evidence_window
            .expect("narrow project evidence opens its own window");
        let status = desk_protocol::types::SessionGitStatusResponse {
            branch: Some("main".into()),
            base_branch: None,
            ahead: 0,
            behind: 0,
            files: vec![desk_protocol::types::SessionGitStatusFile {
                path: "edited-note.txt".into(),
                status: " M".into(),
            }],
        };
        app.handle_backend_msg(
            BackendMsg::SessionGitStatusLoaded {
                session_id: session.into(),
                generation: app
                    .git_status_gen
                    .load(std::sync::atomic::Ordering::Relaxed),
                result: Ok(status),
            },
            &app.session_slot.clone(),
            cx,
        );
        assert!(
            detached
                .read(cx)
                .expect("evidence window remains open")
                .changed_files()
                .iter()
                .any(|file| file.path == "edited-note.txt")
        );
        assert!(
            !app.right_panel.diff_open,
            "late changed files reopened an inline drawer under the evidence window"
        );
    })
    .expect("verify detached inspector receives changed files without opening inline drawer");
    #[cfg(feature = "gallery-observe")]
    {
        let detached = app
            .read_with(cx, |app, _| app.evidence_window.unwrap())
            .expect("evidence window");
        capture_product(cx, app, detached.into(), "evidence").await;
    }
    window
        .update(cx, |_, w, cx| {
            app.update(cx, |app, cx| {
                app.toggle_project_evidence(600., w, cx);
                assert!(
                    !app.project_evidence_open(cx),
                    "closing detached evidence left an inline drawer"
                );
            })
        })
        .expect("close narrow evidence window");
    window
        .update(cx, |_, w, _| w.resize(size(px(1280.), px(800.))))
        .expect("restore wide window");
    app.update(cx, |app, cx| {
        app.thread_pane
            .update(cx, |pane, _| pane.layout_probe = None)
    })
    .expect("remove layout probe");
}

fn read_thread_draft(
    cx: &mut gpui::AsyncApp,
    app_entity: &Entity<DeskApp>,
) -> (String, Vec<String>) {
    app_entity
        .read_with(cx, |app, cx| {
            let pane = app.thread_pane.read(cx);
            (
                pane.composer.text().to_string(),
                pane.pending_attachments
                    .iter()
                    .map(|a| a.name.clone())
                    .collect(),
            )
        })
        .expect("read thread draft")
}

fn set_thread_draft(
    cx: &mut gpui::AsyncApp,
    app_entity: &Entity<DeskApp>,
    text: &str,
    attachment: Option<ComposerAttachment>,
) {
    app_entity
        .update(cx, |app, cx| {
            app.thread_pane.update(cx, |pane, cx| {
                pane.composer.clear();
                if !text.is_empty() {
                    pane.composer.replace_text_in_range(None, text);
                }
                pane.pending_attachments = attachment.into_iter().collect();
                cx.notify();
            });
        })
        .expect("set thread draft");
}

fn read_bots_draft(cx: &mut gpui::AsyncApp, app_entity: &Entity<DeskApp>) -> (String, Vec<String>) {
    app_entity
        .read_with(cx, |app, cx| {
            let pane = app.bots_pane.read(cx);
            (
                pane.composer.text().to_string(),
                pane.pending_attachments
                    .iter()
                    .map(|a| a.name.clone())
                    .collect(),
            )
        })
        .expect("read bots draft")
}

fn set_bots_draft(
    cx: &mut gpui::AsyncApp,
    app_entity: &Entity<DeskApp>,
    text: &str,
    attachment: Option<ComposerAttachment>,
) {
    app_entity
        .update(cx, |app, cx| {
            app.bots_pane.update(cx, |pane, cx| {
                pane.composer.clear();
                if !text.is_empty() {
                    pane.composer.replace_text_in_range(None, text);
                }
                pane.pending_attachments = attachment.into_iter().collect();
                cx.notify();
            });
        })
        .expect("set bots draft");
}

pub fn run() {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let root = std::env::temp_dir().join(format!(
        "af-1197-gpui-owner-journey-{}-{nanos}",
        std::process::id()
    ));
    std::fs::create_dir_all(&root).expect("create temp root");
    let tmp_guard = Arc::new(Mutex::new(Some(TempDirGuard(root.clone()))));

    if !std::env::args().any(|arg| arg == "--isolated-client") {
        let result = Command::new(std::env::current_exe().expect("journey executable"))
            .arg("--isolated-client")
            .env("HOME", &root)
            .status()
            .expect("start isolated client journey");
        assert!(result.success(), "isolated client journey: {result}");
        return;
    }
    let token = format!("af-1242-gpui-token-s1-{nanos}");
    let (base_url, server_guard) = start_isolated_desk_server(&root, &token, 0);
    let server_guard = Arc::new(Mutex::new(Some(server_guard)));

    let root_s2 = root.join("server2");
    std::fs::create_dir_all(&root_s2).expect("create server2 root");
    let token_s2 = format!("af-1242-gpui-token-s2-{nanos}");
    let (base_url_s2, server2_guard) = start_isolated_desk_server(&root_s2, &token_s2, 0);
    let server2_guard = Arc::new(Mutex::new(Some(server2_guard)));

    let panic_server_guard = Arc::clone(&server_guard);
    let panic_server2_guard = Arc::clone(&server2_guard);
    let panic_tmp_guard = Arc::clone(&tmp_guard);
    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        if let Ok(mut guard) = panic_server_guard.lock() {
            drop(guard.take());
        }
        if let Ok(mut guard) = panic_server2_guard.lock() {
            drop(guard.take());
        }
        if let Ok(mut guard) = panic_tmp_guard.lock() {
            drop(guard.take());
        }
        default_hook(info);
        std::process::exit(1);
    }));

    let runtime = Arc::new(tokio::runtime::Runtime::new().expect("tokio runtime"));
    let config = DeskConfig::new(base_url.clone(), token.clone()).expect("desk config");
    let client = DeskClient::new(config).expect("desk client");
    let client_reconnect = DeskClient::new(
        DeskConfig::new(base_url.clone(), token.clone()).expect("desk reconnect config"),
    )
    .expect("desk reconnect client");
    let client_s2 = DeskClient::new(
        DeskConfig::new(base_url_s2.clone(), token_s2.clone()).expect("desk s2 config"),
    )
    .expect("desk s2 client");
    let project_id_s2 =
        create_local_project(&root_s2, &base_url_s2, &token_s2, "GPUI 타 서버 프로젝트");
    let bot_s2 = runtime
        .block_on(client_s2.create_bot(&CreateBotRequest {
            slug: "gpui-s2-bot".to_string(),
            display_name: "타 서버 확인 도우미".to_string(),
            kind: "specialist".to_string(),
            role: "coding".to_string(),
            autonomy_level: 1,
            write_mode: Some("read_only".to_string()),
            exec_host_id: Some("local".to_string()),
            ..Default::default()
        }))
        .expect("POST /api/bots bot_s2");

    let project_id = create_local_project(&root, &base_url, &token, "GPUI 초안 경계 프로젝트");
    let session_a = start_turnless_session(&base_url, &token, &project_id, "작업 A", "idle");
    let session_b = start_turnless_session(&base_url, &token, &project_id, "작업 B", "failed");
    assert_ne!(session_a, session_b);
    let seeded_snapshot = runtime
        .block_on(client.get_snapshot())
        .expect("GET /api/snapshot seeded");
    assert!(
        seeded_snapshot
            .sessions
            .iter()
            .any(|s| s.id == session_a && s.archived_at.is_none()),
        "session_a must be live before DeskApp connects"
    );
    assert!(
        seeded_snapshot.sessions.iter().any(|s| s.id == session_b
            && s.archived_at.is_none()
            && s.status == desk_protocol::SessionStatus::Failed),
        "session_b must be live before DeskApp connects"
    );
    let bot_a = runtime
        .block_on(client.create_bot(&CreateBotRequest {
            slug: "gpui-owner-bot-a".to_string(),
            display_name: "초안 확인 도우미".to_string(),
            kind: "specialist".to_string(),
            role: "coding".to_string(),
            autonomy_level: 1,
            write_mode: Some("read_only".to_string()),
            exec_host_id: Some("local".to_string()),
            ..Default::default()
        }))
        .expect("POST /api/bots bot_a");
    let bot_b = runtime
        .block_on(client.create_bot(&CreateBotRequest {
            slug: "gpui-owner-bot-b".to_string(),
            display_name: "보조 확인 도우미".to_string(),
            kind: "specialist".to_string(),
            role: "coding".to_string(),
            autonomy_level: 1,
            write_mode: Some("read_only".to_string()),
            exec_host_id: Some("local".to_string()),
            ..Default::default()
        }))
        .expect("POST /api/bots bot_b");
    let room = runtime
        .block_on(client.create_room(&CreateRoomRequest {
            room_id: None,
            name: "실앱 우회 확인 방".to_string(),
            mode: "pipeline".to_string(),
            coordinator_bot_id: Some(bot_a.bot_id.clone()),
            member_bot_ids: vec![bot_a.bot_id.clone(), bot_b.bot_id.clone()],
            max_hops: Some(4),
            starter_prompt: None,
        }))
        .expect("POST /api/bots/rooms");

    let (ui_tx, ui_rx) = async_channel::unbounded();
    let backend = Arc::new(BackendController::new(Arc::clone(&runtime), ui_tx.clone()));
    let bench = Arc::new(Mutex::new(BenchTracker::start_from(
        Instant::now(),
        None,
        None,
    )));
    let args = <Args as clap::Parser>::parse_from(["desk-gpui"]);

    Application::new()
        .with_assets(DeskAssets)
        .run(move |cx: &mut App| {
            cx.bind_keys(build_app_keybindings());
            let bounds = Bounds::new(point(px(0.0), px(0.0)), size(px(1280.0), px(800.0)));
            let backend_win = Arc::clone(&backend);
            let bench_win = Arc::clone(&bench);
            let args_win = args.clone();
            let ui_rx_win = ui_rx.clone();
            let app_slot = Arc::new(Mutex::new(None));
            let app_slot_init = Arc::clone(&app_slot);

            let win = cx
                .open_window(
                    WindowOptions {
                        window_bounds: Some(WindowBounds::Windowed(bounds)),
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
                                backend_win,
                                bench_win,
                                ui_rx_win,
                                None,
                                ConnectionMode::Local {
                                    is_standalone: true,
                                    identity: None,
                                },
                                Some(HostMode::Normal),
                                None,
                            )
                        });
                        *app_slot_init.lock().expect("app_slot") = Some(entity.clone());
                        entity
                    },
                )
                .expect("open hidden DeskApp window");

            let app_entity = app_slot
                .lock()
                .expect("app_slot")
                .take()
                .expect("DeskApp entity");
            let server_guard_exit = Arc::clone(&server_guard);
            let server2_guard_exit = Arc::clone(&server2_guard);
            let tmp_guard_exit = Arc::clone(&tmp_guard);
            let root_flow = root.clone();
            let ui_tx_flow = ui_tx.clone();
            let backend_flow = Arc::clone(&backend);
            let client_flow = client.clone();
            let client_reconnect_flow = client_reconnect.clone();
            let client_s2_flow = client_s2.clone();
            let runtime_flow = Arc::clone(&runtime);
            let project_id_flow = project_id.clone();
            let project_id_s2_flow = project_id_s2.clone();
            let session_a_flow = session_a.clone();
            let session_b_flow = session_b.clone();
            let bot_a_id = bot_a.bot_id.clone();
            let bot_b_id = bot_b.bot_id.clone();
            let bot_s2_id = bot_s2.bot_id.clone();
            let room_summary = room.clone();
            let room_id = room.room_id.clone();

            cx.spawn(async move |cx| {
                let any_win: AnyWindowHandle = win.into();

                set_thread_draft(
                    cx,
                    &app_entity,
                    "연결 전 홈 초안",
                    Some(make_attachment(&root_flow, "home-late.txt")),
                );
                settle_and_draw(cx, any_win).await;

                connect_like_production(&backend_flow, client_flow.clone());
                let hydrate_start = Instant::now();
                loop {
                    let ready = app_entity
                        .read_with(cx, |app, _| {
                            app.has_project(&project_id_flow)
                                && app.sessions_meta.contains_key(&session_a_flow)
                                && app.sessions_meta.contains_key(&session_b_flow)
                                && app.orchestrator_session_id.is_some()
                                && app.active_session_id == app.orchestrator_session_id
                        })
                        .expect("read hydration state");
                    if ready {
                        break;
                    }
                    if hydrate_start.elapsed() >= Duration::from_secs(10) {
                        let diag = app_entity
                            .read_with(cx, |app, cx| {
                                let tp = app.task_pane.read(cx);
                                format!(
                                    "projects={:?} meta_keys={:?} orch={:?} active={:?} ws_state={} err={:?}",
                                    app.projects.iter().map(|p| &p.id).collect::<Vec<_>>(),
                                    app.sessions_meta.keys().collect::<Vec<_>>(),
                                    app.orchestrator_session_id,
                                    app.active_session_id,
                                    tp.ws_state,
                                    tp.error_message,
                                )
                            })
                            .expect("read diag");
                        panic!("timed out waiting for GPUI hydration: {diag}");
                    }
                    cx.background_executor()
                        .timer(Duration::from_millis(15))
                        .await;
                }
                settle_and_draw(cx, any_win).await;
                let (l2_text, l2_files) = read_thread_draft(cx, &app_entity);
                assert_eq!(l2_text, "연결 전 홈 초안", "L2 late attach lost home draft");
                assert_eq!(
                    l2_files,
                    vec!["home-late.txt".to_string()],
                    "L2 late attach lost home attachment"
                );

                set_thread_draft(
                    cx,
                    &app_entity,
                    "최초 홈 초안",
                    Some(make_attachment(&root_flow, "home-first.txt")),
                );
                settle_and_draw(cx, any_win).await;

                let _ = ui_tx_flow.try_send(BackendMsg::SelectBot(bot_a_id.clone()));
                wait_for_ui(cx, &app_entity, "first Home -> Bot A transition", |cx| {
                    app_entity
                        .read_with(cx, |app, cx| {
                            app.center_mode == CenterMode::Bots
                                && app.bots_pane.read(cx).selected_bot_id()
                                    == Some(bot_a_id.as_str())
                        })
                        .expect("read bot A state")
                })
                .await;
                settle_and_draw(cx, any_win).await;
                let (bot_a_initial_text, bot_a_initial_files) = read_bots_draft(cx, &app_entity);
                #[cfg(feature = "gallery-observe")]
                capture_product(cx, &app_entity, any_win, "bot").await;
                assert_eq!(bot_a_initial_text, "", "Home draft leaked into Bot A");
                assert!(bot_a_initial_files.is_empty());

                set_bots_draft(
                    cx,
                    &app_entity,
                    "봇 A 초안",
                    Some(make_attachment(&root_flow, "bot-a.txt")),
                );
                settle_and_draw(cx, any_win).await;

                let _ = ui_tx_flow.try_send(BackendMsg::NavigateHome);
                wait_for_ui(cx, &app_entity, "Bot A -> Home return", |cx| {
                    app_entity
                        .read_with(cx, |app, _| app.center_mode == CenterMode::Home)
                        .expect("read Home return")
                })
                .await;
                settle_and_draw(cx, any_win).await;
                let (home_text, home_files) = read_thread_draft(cx, &app_entity);
                assert_eq!(home_text, "최초 홈 초안");
                assert_eq!(home_files, vec!["home-first.txt".to_string()]);
                let (bot_a_kept_text, bot_a_kept_files) = read_bots_draft(cx, &app_entity);
                assert_eq!(bot_a_kept_text, "봇 A 초안");
                assert_eq!(bot_a_kept_files, vec!["bot-a.txt".to_string()]);

                let _ = ui_tx_flow.try_send(BackendMsg::SelectSession(session_a_flow.clone()));
                wait_for_ui(cx, &app_entity, "select session A", |cx| {
                    app_entity
                        .read_with(cx, |app, _| {
                            app.center_mode == CenterMode::Project
                                && app.active_session_id.as_deref() == Some(session_a_flow.as_str())
                        })
                        .expect("read session A")
                })
                .await;
                settle_and_draw(cx, any_win).await;
                assert_empty_project_layout(cx, &app_entity, any_win, &session_a_flow).await;
                let (sess_a_init_text, sess_a_init_files) = read_thread_draft(cx, &app_entity);
                assert_eq!(sess_a_init_text, "");
                assert!(sess_a_init_files.is_empty());
                set_thread_draft(
                    cx,
                    &app_entity,
                    "세션 A 초안",
                    Some(make_attachment(&root_flow, "task-a.txt")),
                );
                settle_and_draw(cx, any_win).await;

                let _ = ui_tx_flow.try_send(BackendMsg::SelectSession(session_b_flow.clone()));
                wait_for_ui(cx, &app_entity, "select session B in same project", |cx| {
                    app_entity
                        .read_with(cx, |app, _| {
                            app.center_mode == CenterMode::Project
                                && app.active_session_id.as_deref() == Some(session_b_flow.as_str())
                        })
                        .expect("read session B")
                })
                .await;
                settle_and_draw(cx, any_win).await;
                let (sess_b_init_text, sess_b_init_files) = read_thread_draft(cx, &app_entity);
                assert_eq!(sess_b_init_text, "");
                assert!(sess_b_init_files.is_empty());
                set_thread_draft(
                    cx,
                    &app_entity,
                    "세션 B 초안",
                    Some(make_attachment(&root_flow, "task-b.txt")),
                );
                settle_and_draw(cx, any_win).await;

                let _ = ui_tx_flow.try_send(BackendMsg::SelectSession(session_a_flow.clone()));
                wait_for_ui(cx, &app_entity, "return to session A", |cx| {
                    app_entity
                        .read_with(cx, |app, _| {
                            app.active_session_id.as_deref() == Some(session_a_flow.as_str())
                        })
                        .expect("read session A return")
                })
                .await;
                settle_and_draw(cx, any_win).await;
                let (sess_a_text, sess_a_files) = read_thread_draft(cx, &app_entity);
                assert_eq!(sess_a_text, "세션 A 초안");
                assert_eq!(sess_a_files, vec!["task-a.txt".to_string()]);

                win.update(cx, |app, window, cx| app.focus_home(window, cx)).expect("invoke Home keyboard-navigator action");
                wait_for_ui(cx, &app_entity, "Home shortcut from session A", |cx| {
                    app_entity
                        .read_with(cx, |app, _| app.center_mode == CenterMode::Home)
                        .expect("read Home shortcut")
                })
                .await;
                settle_and_draw(cx, any_win).await;
                let (home_again_text, home_again_files) = read_thread_draft(cx, &app_entity);
                assert_eq!(home_again_text, "최초 홈 초안");
                assert_eq!(home_again_files, vec!["home-first.txt".to_string()]);

                win.update(cx, |_,w,cx| w.dispatch_action(Box::new(crate::FocusThread),cx)).expect("invoke project keyboard shortcut");
                wait_for_ui(cx, &app_entity, "project shortcut restores actual project session or draft, never home", |cx| app_entity.read_with(cx, |app,_| app.center_mode==CenterMode::Project && app.active_session_id != app.orchestrator_session_id && (app.new_task_draft_mode || app.active_session_id.is_some()) && *app.session_slot.lock().unwrap()==app.active_session_id).expect("actual project send target")).await;
                let _ = ui_tx_flow.try_send(BackendMsg::SelectSession(session_a_flow.clone()));
                wait_for_ui(cx, &app_entity, "re-enter session A before S1 archive", |cx| {
                    app_entity
                        .read_with(cx, |app, _| {
                            app.active_session_id.as_deref() == Some(session_a_flow.as_str())
                        })
                        .expect("read session A pre-archive")
                })
                .await;
                settle_and_draw(cx, any_win).await;
                let (pre_s1_text, pre_s1_files) = read_thread_draft(cx, &app_entity);
                assert_eq!(pre_s1_text, "세션 A 초안");
                assert_eq!(pre_s1_files, vec!["task-a.txt".to_string()]);

                runtime_flow
                    .block_on(client_flow.archive_session(&session_a_flow, false))
                    .expect("POST archive session A on real server");
                let after_archive = runtime_flow
                    .block_on(client_flow.get_snapshot())
                    .expect("GET /api/snapshot after archive");
                assert!(
                    after_archive
                        .sessions
                        .iter()
                        .find(|s| s.id == session_a_flow)
                        .is_none_or(|s| s.archived_at.is_some())
                );

                app_entity
                    .update(cx, |app, cx| {
                        app.active_session_id = Some(session_b_flow.clone());
                        app.load_session_surfaces(&session_b_flow, cx);
                        cx.notify();
                    })
                    .expect("S1 bypassed load_session_surfaces(session_b)");
                settle_and_draw(cx, any_win).await;
                let (s1_b_text, s1_b_files) = read_thread_draft(cx, &app_entity);
                assert_eq!(s1_b_text, "세션 B 초안", "S1 bypass corrupted session B draft");
                assert_eq!(
                    s1_b_files,
                    vec!["task-b.txt".to_string()],
                    "S1 bypass corrupted session B attachment"
                );

                app_entity
                    .update(cx, |app, cx| {
                        app.view_archived_session(&project_id_flow, &session_a_flow, cx);
                    })
                    .expect("open session A through the project archive");
                settle_and_draw(cx, any_win).await;
                assert!(app_entity.read_with(cx, |app, cx| app.active_session_id.as_deref() == Some(session_a_flow.as_str()) && app.thread_pane.read(cx).is_session_archived()).expect("archived A remains selected and read-only"));
                let (s1_a_text, s1_a_files) = read_thread_draft(cx, &app_entity);
                assert_eq!(s1_a_text, "세션 A 초안", "S1 bypass lost session A draft");
                assert_eq!(
                    s1_a_files,
                    vec!["task-a.txt".to_string()],
                    "S1 bypass lost session A attachment"
                );

                backend_flow.refresh_bots();
                let _ = ui_tx_flow.try_send(BackendMsg::SelectBot(bot_a_id.clone()));
                wait_for_ui(cx, &app_entity, "return to Bot A with hydrated bot roster", |cx| {
                    app_entity
                        .read_with(cx, |app, cx| {
                            let pane = app.bots_pane.read(cx);
                            app.center_mode == CenterMode::Bots
                                && pane.selected_bot_id() == Some(bot_a_id.as_str())
                                && pane.has_bot(&bot_a_id)
                                && pane.has_bot(&bot_b_id)
                        })
                        .expect("read Bot A return")
                })
                .await;
                settle_and_draw(cx, any_win).await;
                let (bot_a_text, bot_a_files) = read_bots_draft(cx, &app_entity);
                assert_eq!(bot_a_text, "봇 A 초안");
                assert_eq!(bot_a_files, vec!["bot-a.txt".to_string()]);

                app_entity
                    .update(cx, |app, cx| {
                        app.bots_pane.update(cx, |pane, cx| {
                            pane.select_bot_external(bot_b_id.clone(), cx);
                        });
                    })
                    .expect("bypassed select_bot_external(bot_b)");
                settle_and_draw(cx, any_win).await;
                let (bot_b_init_text, bot_b_init_files) = read_bots_draft(cx, &app_entity);
                assert_eq!(bot_b_init_text, "");
                assert!(bot_b_init_files.is_empty());
                set_bots_draft(
                    cx,
                    &app_entity,
                    "봇 B 기존 초안",
                    Some(make_attachment(&root_flow, "bot-b.txt")),
                );
                settle_and_draw(cx, any_win).await;

                let bot_a_msgs_before_room_guard = runtime_flow
                    .block_on(client_flow.list_bot_messages(&bot_a_id))
                    .expect("list Bot A messages before unloaded room guard")
                    .len();
                let bot_b_msgs_before_room_guard = runtime_flow
                    .block_on(client_flow.list_bot_messages(&bot_b_id))
                    .expect("list Bot B messages before unloaded room guard")
                    .len();
                let room_msgs_before_room_guard = runtime_flow
                    .block_on(client_flow.get_room(&room_id))
                    .expect("get room before unloaded room guard")
                    .messages
                    .len();

                app_entity
                    .update(cx, |app, cx| {
                        app.bots_pane.update(cx, |pane, cx| {
                            pane.set_rooms(Vec::new(), cx);
                            pane.select_room(Some(room_id.clone()), cx);
                        });
                    })
                    .expect("select unloaded room with a previously selected private bot");
                settle_and_draw(cx, any_win).await;
                let unloaded_summary = app_entity
                    .read_with(cx, |app, cx| app.current_bots_pre_send_target_summary(cx))
                    .expect("read unloaded room pre-send summary");
                assert_eq!(
                    unloaded_summary, None,
                    "unloaded room must never display stale rooms_snapshot or fall back to selected bot"
                );
                set_bots_draft(
                    cx,
                    &app_entity,
                    "미로딩 방 지연 제출 초안",
                    Some(make_attachment(&root_flow, "room-unloaded.txt")),
                );
                app_entity
                    .update(cx, |app, cx| {
                        app.bots_pane.update(cx, |pane, cx| {
                            pane.set_error(None, cx);
                            pane.trigger_submit(cx);
                        });
                    })
                    .expect("submit while room unloaded must block");
                settle_and_draw(cx, any_win).await;
                let unloaded_err = app_entity
                    .read_with(cx, |app, cx| {
                        app.bots_pane
                            .read(cx)
                            .error_message()
                            .map(str::to_string)
                    })
                    .expect("read unloaded block error");
                assert!(
                    unloaded_err.is_some(),
                    "unloaded room submit must surface explicit block message"
                );
                let (unloaded_kept_text, unloaded_kept_files) = read_bots_draft(cx, &app_entity);
                assert_eq!(unloaded_kept_text, "미로딩 방 지연 제출 초안");
                assert_eq!(unloaded_kept_files, vec!["room-unloaded.txt".to_string()]);
                assert_eq!(
                    runtime_flow
                        .block_on(client_flow.list_bot_messages(&bot_a_id))
                        .expect("Bot A count after unloaded block")
                        .len(),
                    bot_a_msgs_before_room_guard
                );
                assert_eq!(
                    runtime_flow
                        .block_on(client_flow.list_bot_messages(&bot_b_id))
                        .expect("Bot B count after unloaded block")
                        .len(),
                    bot_b_msgs_before_room_guard
                );

                app_entity
                    .update(cx, |app, cx| {
                        app.bots_pane.update(cx, |pane, cx| {
                            pane.set_rooms(vec![room_summary.clone()], cx);
                        });
                    })
                    .expect("hydrate room before remote archive check");
                settle_and_draw(cx, any_win).await;
                let (room_priority_summary, room_priority_draft_key) = app_entity
                    .read_with(cx, |app, cx| {
                        (
                            app.current_bots_pre_send_target_summary(cx),
                            app.current_bots_draft_target_key(cx),
                        )
                    })
                    .expect("read room priority pre-send target");
                assert_eq!(
                    room_priority_summary.map(|s| s.target),
                    Some(PreSendTargetKind::GroupRoom {
                        room_id: room_id.clone(),
                    }),
                    "Room must take priority over selected_bot_id and active_bot_id"
                );
                assert_eq!(
                    room_priority_draft_key,
                    Some(DraftTargetKey::Room(room_id.clone()))
                );

                app_entity
                    .update(cx, |app, cx| {
                        app.bots_pane.update(cx, |pane, cx| {
                            pane.set_rooms(Vec::new(), cx);
                            pane.set_error(None, cx);
                            pane.trigger_submit(cx);
                        });
                    })
                    .expect("delayed submit after set_rooms removes active room must block");
                settle_and_draw(cx, any_win).await;
                let removed_summary = app_entity
                    .read_with(cx, |app, cx| app.current_bots_pre_send_target_summary(cx))
                    .expect("read summary after set_rooms removal");
                assert_eq!(
                    removed_summary, None,
                    "removed active room must not fall back to selected bot"
                );
                let (removed_kept_text, removed_kept_files) = read_bots_draft(cx, &app_entity);
                assert_eq!(removed_kept_text, "미로딩 방 지연 제출 초안");
                assert_eq!(removed_kept_files, vec!["room-unloaded.txt".to_string()]);
                assert_eq!(
                    runtime_flow
                        .block_on(client_flow.list_bot_messages(&bot_a_id))
                        .expect("Bot A count after set_rooms removal block")
                        .len(),
                    bot_a_msgs_before_room_guard
                );
                assert_eq!(
                    runtime_flow
                        .block_on(client_flow.list_bot_messages(&bot_b_id))
                        .expect("Bot B count after set_rooms removal block")
                        .len(),
                    bot_b_msgs_before_room_guard
                );

                backend_flow.load_room(room_id.clone());
                wait_for_ui(cx, &app_entity, "hydrate room delivery scope", |cx| {
                    app_entity.read_with(cx, |app, cx| {
                        matches!(app.bots_pane.read(cx).resolved_composer_target(), crate::bots_pane::ResolvedBotsComposerTarget::Room(room) if room.room_id == room_id)
                    }).expect("read room after delivery load")
                }).await;
                app_entity.update(cx, |app, cx| {
                    app.bots_pane.update(cx, |pane, cx| pane.trigger_submit(cx));
                }).expect("submit to hydrated room");
                let room_send_deadline = Instant::now() + Duration::from_secs(10);
                let mut room_received = false;
                while Instant::now() < room_send_deadline {
                    let detail = runtime_flow
                        .block_on(client_flow.get_room(&room_id))
                        .expect("poll room messages after hydrated submit");
                    if detail.messages.len() > room_msgs_before_room_guard
                        && detail
                            .messages
                            .iter()
                            .any(|m| m.content.contains("미로딩 방 지연 제출 초안"))
                    {
                        room_received = true;
                        break;
                    }
                    cx.background_executor()
                        .timer(Duration::from_millis(50))
                        .await;
                }
                assert!(
                    room_received,
                    "hydrated room submit must deliver preserved draft to real server room"
                );
                assert_eq!(
                    runtime_flow
                        .block_on(client_flow.list_bot_messages(&bot_a_id))
                        .expect("Bot A count after hydrated room submit")
                        .len(),
                    bot_a_msgs_before_room_guard
                );
                assert_eq!(
                    runtime_flow
                        .block_on(client_flow.list_bot_messages(&bot_b_id))
                        .expect("Bot B count after hydrated room submit")
                        .len(),
                    bot_b_msgs_before_room_guard
                );
                println!(
                    "ROOM_UNLOADED_AND_STATE_INJECTION_REMOVAL_VERIFIED unloaded_blocked=true state_injection_set_rooms_removal_blocked=true bot_a_zero_sends=true bot_b_zero_sends=true draft_attachment_preserved=true hydrated_room_submit_ok=true"
                );

                let archived_room = runtime_flow
                    .block_on(client_flow.create_room(&CreateRoomRequest {
                        room_id: None,
                        name: "실서버 원격 보관 검증 방".to_string(),
                        mode: "pipeline".to_string(),
                        coordinator_bot_id: Some(bot_a_id.clone()),
                        member_bot_ids: vec![bot_a_id.clone(), bot_b_id.clone()],
                        max_hops: Some(4),
                        starter_prompt: None,
                    }))
                    .expect("create separate room for real server archive_room test");
                let archived_room_id = archived_room.room_id.clone();
                let pre_archive_detail = runtime_flow
                    .block_on(client_flow.get_room(&archived_room_id))
                    .expect("capture pre-archive RoomDetail from real server");
                let pre_archive_rooms = runtime_flow
                    .block_on(client_flow.list_rooms(None))
                    .expect("capture pre-archive RoomsLoaded list from real server");
                let archived_room_msgs_before = pre_archive_detail.messages.len();
                let bot_a_msgs_before_real_archive = runtime_flow
                    .block_on(client_flow.list_bot_messages(&bot_a_id))
                    .expect("list Bot A messages before real archive_room")
                    .len();
                let bot_b_msgs_before_real_archive = runtime_flow
                    .block_on(client_flow.list_bot_messages(&bot_b_id))
                    .expect("list Bot B messages before real archive_room")
                    .len();

                app_entity
                    .update(cx, |app, cx| {
                        app.bots_pane.update(cx, |pane, cx| {
                            pane.set_rooms(pre_archive_rooms.clone(), cx);
                            pane.select_room(Some(archived_room_id.clone()), cx);
                        });
                    })
                    .expect("select separate room before real server archive_room");
                settle_and_draw(cx, any_win).await;
                assert_eq!(
                    app_entity
                        .read_with(cx, |app, cx| app
                            .current_bots_pre_send_target_summary(cx)
                            .map(|s| s.target))
                        .expect("read active summary before real archive_room"),
                    Some(PreSendTargetKind::GroupRoom {
                        room_id: archived_room_id.clone(),
                    })
                );
                set_bots_draft(
                    cx,
                    &app_entity,
                    "실서버 원격 보관 방 보존 초안",
                    Some(make_attachment(&root_flow, "real-archived-room.txt")),
                );
                settle_and_draw(cx, any_win).await;

                runtime_flow
                    .block_on(client_flow.archive_room(&archived_room_id))
                    .expect("real server POST /api/bots/rooms/:id/archive");
                let post_archive_server_rooms = runtime_flow
                    .block_on(client_flow.list_rooms(None))
                    .expect("list_rooms after real server archive_room");
                assert!(
                    !post_archive_server_rooms
                        .iter()
                        .any(|r| r.room_id == archived_room_id),
                    "archived room must be omitted from real server list_rooms"
                );
                wait_for_ui(cx, &app_entity, "real server room.archived propagates to DeskApp", |cx| {
                    app_entity
                        .read_with(cx, |app, cx| {
                            app.bots_pane.read(cx).is_room_archived(&archived_room_id)
                        })
                        .expect("read real room archived state")
                })
                .await;
                settle_and_draw(cx, any_win).await;

                let _ = ui_tx_flow.try_send(BackendMsg::RoomDetailLoaded(Ok(
                    pre_archive_detail.clone(),
                )));
                let _ = ui_tx_flow.try_send(BackendMsg::RoomsLoaded(Ok(
                    pre_archive_rooms.clone(),
                )));
                settle_and_draw(cx, any_win).await;
                cx.background_executor()
                    .timer(Duration::from_millis(80))
                    .await;
                settle_and_draw(cx, any_win).await;

                let (
                    late_detail_archived_flag,
                    late_detail_summary,
                    late_detail_sidebar_has_archived,
                    late_detail_snapshot_has_archived,
                ) = app_entity
                    .read_with(cx, |app, cx| {
                        (
                            app.bots_pane.read(cx).is_room_archived(&archived_room_id),
                            app.current_bots_pre_send_target_summary(cx),
                            app.task_pane
                                .read(cx)
                                .rooms
                                .iter()
                                .any(|r| r.room_id == archived_room_id),
                            app.bots_pane.read(cx).room_summary_by_id(&archived_room_id).is_some(),
                        )
                    })
                    .expect("read state after late RoomDetailLoaded and stale RoomsLoaded");
                assert!(late_detail_archived_flag);
                assert_eq!(
                    late_detail_summary, None,
                    "late RoomDetailLoaded/RoomsLoaded must never re-enable archived room or fall back to personal bot"
                );
                assert!(
                    !late_detail_sidebar_has_archived,
                    "late RoomDetailLoaded/RoomsLoaded must not re-insert archived room into task_pane.rooms"
                );
                assert!(
                    !late_detail_snapshot_has_archived,
                    "late RoomsLoaded must not re-insert archived room into rooms_snapshot"
                );

                app_entity
                    .update(cx, |app, cx| {
                        app.bots_pane.update(cx, |pane, cx| {
                            pane.set_error(None, cx);
                            pane.trigger_submit(cx);
                        });
                    })
                    .expect("submit to real archived room after late detail/rooms must stay blocked");
                settle_and_draw(cx, any_win).await;
                let real_archive_block_err = app_entity
                    .read_with(cx, |app, cx| {
                        app.bots_pane
                            .read(cx)
                            .error_message()
                            .map(str::to_string)
                    })
                    .expect("read real archived room block error");
                assert!(
                    real_archive_block_err.is_some(),
                    "real archived room submit must stay explicitly blocked"
                );
                let (real_arch_kept_text, real_arch_kept_files) = read_bots_draft(cx, &app_entity);
                assert_eq!(real_arch_kept_text, "실서버 원격 보관 방 보존 초안");
                assert_eq!(
                    real_arch_kept_files,
                    vec!["real-archived-room.txt".to_string()]
                );
                assert_eq!(
                    runtime_flow
                        .block_on(client_flow.list_bot_messages(&bot_a_id))
                        .expect("Bot A count after real archive submit block")
                        .len(),
                    bot_a_msgs_before_real_archive
                );
                assert_eq!(
                    runtime_flow
                        .block_on(client_flow.list_bot_messages(&bot_b_id))
                        .expect("Bot B count after real archive submit block")
                        .len(),
                    bot_b_msgs_before_real_archive
                );
                let archived_room_msgs_after = runtime_flow
                    .block_on(client_flow.get_room(&archived_room_id))
                    .expect("get archived room after blocked submit")
                    .messages
                    .len();
                assert_eq!(
                    archived_room_msgs_after, archived_room_msgs_before,
                    "real archived room must receive 0 messages after blocked submit"
                );
                println!(
                    "REAL_REMOTE_ARCHIVE_AND_LATE_DETAIL_GUARD_VERIFIED room_id={archived_room_id} archived_via_api=true late_detail_blocked=true late_rooms_blocked=true bot_a_zero_sends=true bot_b_zero_sends=true room_zero_sends=true draft_attachment_preserved=true"
                );

                app_entity
                    .update(cx, |app, cx| {
                        app.bots_pane.update(cx, |pane, cx| {
                            pane.set_rooms(vec![room_summary.clone()], cx);
                            pane.select_room(Some(room_id.clone()), cx);
                        });
                    })
                    .expect("return to active room_id for draft isolation flow");
                settle_and_draw(cx, any_win).await;
                set_bots_draft(
                    cx,
                    &app_entity,
                    "방 초안",
                    Some(make_attachment(&root_flow, "room-1.txt")),
                );
                settle_and_draw(cx, any_win).await;

                app_entity
                    .update(cx, |app, cx| {
                        app.bots_pane.update(cx, |pane, cx| {
                            pane.select_bot_external(bot_b_id.clone(), cx);
                        });
                    })
                    .expect("explicit switch to Bot B preserves Bot B draft");
                settle_and_draw(cx, any_win).await;
                let (after_room_drop_text, after_room_drop_files) =
                    read_bots_draft(cx, &app_entity);
                assert_eq!(after_room_drop_text, "봇 B 기존 초안");
                assert_eq!(after_room_drop_files, vec!["bot-b.txt".to_string()]);

                app_entity
                    .update(cx, |app, cx| {
                        app.bots_pane.update(cx, |pane, cx| {
                            pane.select_room(Some(room_id.clone()), cx);
                        });
                    })
                    .expect("re-select room restores room draft");
                settle_and_draw(cx, any_win).await;
                let (room_restored_text, room_restored_files) = read_bots_draft(cx, &app_entity);
                #[cfg(feature = "gallery-observe")]
                capture_product(cx, &app_entity, any_win, "room").await;
                assert_eq!(room_restored_text, "방 초안");
                assert_eq!(room_restored_files, vec!["room-1.txt".to_string()]);

                app_entity
                    .update(cx, |app, cx| {
                        app.bots_pane.update(cx, |pane, cx| {
                            pane.select_bot_external(bot_a_id.clone(), cx);
                        });
                    })
                    .expect("return to Bot A before handoff");
                settle_and_draw(cx, any_win).await;
                let (bot_a_pre_handoff_text, bot_a_pre_handoff_files) =
                    read_bots_draft(cx, &app_entity);
                assert_eq!(bot_a_pre_handoff_text, "봇 A 초안");
                assert_eq!(bot_a_pre_handoff_files, vec!["bot-a.txt".to_string()]);

                any_win
                    .update(cx, |_, window, cx| {
                        app_entity.update(cx, |app, cx| {
                            app.bots_pane.update(cx, |pane, cx| {
                                pane.handoff_to_bot(
                                    bot_b_id.clone(),
                                    "초안 확인 도우미",
                                    "핵심 요약 본문",
                                    window,
                                    cx,
                                );
                            });
                        });
                    })
                    .expect("bypassed handoff_to_bot");
                settle_and_draw(cx, any_win).await;
                let (handoff_text, handoff_files) = read_bots_draft(cx, &app_entity);
                assert!(
                    handoff_text.starts_with("봇 B 기존 초안"),
                    "handoff_to_bot overwrote existing Bot B draft: {handoff_text:?}"
                );
                assert!(
                    handoff_text.contains("[초안 확인 도우미 전달]")
                        && handoff_text.contains("핵심 요약 본문"),
                    "handoff_to_bot did not append excerpt: {handoff_text:?}"
                );
                assert_eq!(
                    handoff_files,
                    vec!["bot-b.txt".to_string()],
                    "handoff_to_bot dropped Bot B attachment"
                );
                let (active_bot_after_handoff, pre_send_summary_after_handoff) = app_entity
                    .read_with(cx, |app, cx| {
                        (
                            app.active_bot_id.clone(),
                            app.current_bots_pre_send_target_summary(cx),
                        )
                    })
                    .expect("read pre-send target summary after handoff_to_bot");
                assert_eq!(
                    active_bot_after_handoff.as_deref(),
                    Some(bot_a_id.as_str()),
                    "test precondition: handoff_to_bot leaves DeskApp::active_bot_id on Bot A"
                );
                let summary_after_handoff = pre_send_summary_after_handoff
                    .expect("render_bots_pre_send_strip summary after handoff_to_bot");
                assert_eq!(
                    summary_after_handoff.target,
                    PreSendTargetKind::PersonalBot {
                        bot_id: bot_b_id.clone(),
                    },
                    "pre-send target strip must resolve selected Bot B after handoff_to_bot"
                );
                let bot_a_msgs_before_handoff_send = runtime_flow
                    .block_on(client_flow.list_bot_messages(&bot_a_id))
                    .expect("list Bot A messages before handoff send")
                    .len();
                let bot_b_msgs_before_handoff_send = runtime_flow
                    .block_on(client_flow.list_bot_messages(&bot_b_id))
                    .expect("list Bot B messages before handoff send")
                    .len();
                app_entity
                    .update(cx, |app, cx| {
                        app.bots_pane.update(cx, |pane, cx| {
                            pane.trigger_submit(cx);
                        });
                    })
                    .expect("submit handoff message to selected Bot B");
                let handoff_send_deadline = Instant::now() + Duration::from_secs(10);
                let mut handoff_received_on_b = false;
                while Instant::now() < handoff_send_deadline {
                    let b_msgs = runtime_flow
                        .block_on(client_flow.list_bot_messages(&bot_b_id))
                        .expect("poll Bot B messages after handoff send");
                    if b_msgs.len() > bot_b_msgs_before_handoff_send
                        && b_msgs
                            .iter()
                            .any(|m| m.content.contains("핵심 요약 본문"))
                    {
                        handoff_received_on_b = true;
                        break;
                    }
                    cx.background_executor()
                        .timer(Duration::from_millis(50))
                        .await;
                }
                assert!(
                    handoff_received_on_b,
                    "real server did not receive handoff message on displayed Bot B"
                );
                let bot_a_msgs_after_handoff_send = runtime_flow
                    .block_on(client_flow.list_bot_messages(&bot_a_id))
                    .expect("list Bot A messages after handoff send")
                    .len();
                assert_eq!(
                    bot_a_msgs_after_handoff_send, bot_a_msgs_before_handoff_send,
                    "handoff submit leaked to stale DeskApp::active_bot_id (Bot A)"
                );
                set_bots_draft(
                    cx,
                    &app_entity,
                    "봇 B 기존 초안",
                    Some(make_attachment(&root_flow, "bot-b.txt")),
                );
                settle_and_draw(cx, any_win).await;

                app_entity
                    .update(cx, |app, cx| {
                        app.bots_pane.update(cx, |pane, cx| {
                            pane.clear_selection(cx);
                        });
                    })
                    .expect("deselect bots_pane while bots exist and active_bot_id is Bot A");
                settle_and_draw(cx, any_win).await;
                let (
                    deselect_active_bot,
                    deselect_selected_bot,
                    deselect_room,
                    deselect_summary,
                    deselect_draft_key,
                    deselect_bots_len,
                ) = app_entity
                    .read_with(cx, |app, cx| {
                        let pane = app.bots_pane.read(cx);
                        (
                            app.active_bot_id.clone(),
                            pane.selected_bot_id().map(str::to_string),
                            pane.active_room_id().map(str::to_string),
                            app.current_bots_pre_send_target_summary(cx),
                            app.current_bots_draft_target_key(cx),
                            pane.bots().len(),
                        )
                    })
                    .expect("read deselected state");
                assert_eq!(deselect_active_bot.as_deref(), Some(bot_a_id.as_str()));
                assert!(deselect_bots_len >= 2);
                assert_eq!(deselect_selected_bot, None);
                assert_eq!(deselect_room, None);
                assert_eq!(
                    deselect_summary, None,
                    "deselected BotsPane must never fall back to stale active_bot_id"
                );
                assert_eq!(
                    deselect_draft_key, None,
                    "deselected BotsPane draft target must be None without active_bot_id fallback"
                );
                let (deselect_text, deselect_files) = read_bots_draft(cx, &app_entity);
                assert_eq!(deselect_text, "");
                assert!(deselect_files.is_empty());
                let bot_a_msgs_before_deselect_submit = runtime_flow
                    .block_on(client_flow.list_bot_messages(&bot_a_id))
                    .expect("list Bot A messages before deselected submit")
                    .len();
                let bot_b_msgs_before_deselect_submit = runtime_flow
                    .block_on(client_flow.list_bot_messages(&bot_b_id))
                    .expect("list Bot B messages before deselected submit")
                    .len();
                set_bots_draft(cx, &app_entity, "선택 해제 중 발송 금지", None);
                app_entity
                    .update(cx, |app, cx| {
                        app.bots_pane.update(cx, |pane, cx| {
                            pane.trigger_submit(cx);
                        });
                    })
                    .expect("trigger_submit while deselected must be a no-op");
                settle_and_draw(cx, any_win).await;
                let bot_a_msgs_after_deselect_submit = runtime_flow
                    .block_on(client_flow.list_bot_messages(&bot_a_id))
                    .expect("list Bot A messages after deselected submit")
                    .len();
                let bot_b_msgs_after_deselect_submit = runtime_flow
                    .block_on(client_flow.list_bot_messages(&bot_b_id))
                    .expect("list Bot B messages after deselected submit")
                    .len();
                assert_eq!(
                    bot_a_msgs_after_deselect_submit,
                    bot_a_msgs_before_deselect_submit
                );
                assert_eq!(
                    bot_b_msgs_after_deselect_submit,
                    bot_b_msgs_before_deselect_submit
                );
                println!(
                    "BOTS_PRE_SEND_SINGLE_SOURCE_VERIFIED room_priority=true handoff_target_bot_b=true server_received_bot_b=true deselect_no_active_bot_fallback=true"
                );

                app_entity
                    .update(cx, |app, cx| {
                        app.bots_pane.update(cx, |pane, cx| {
                            pane.select_bot_external(bot_a_id.clone(), cx);
                        });
                    })
                    .expect("verify Bot A after handoff");
                settle_and_draw(cx, any_win).await;
                let (bot_a_final_text, bot_a_final_files) = read_bots_draft(cx, &app_entity);
                assert_eq!(bot_a_final_text, "봇 A 초안");
                assert_eq!(bot_a_final_files, vec!["bot-a.txt".to_string()]);

                app_entity
                    .update(cx, |app, cx| {
                        app.bots_pane.update(cx, |pane, cx| {
                            pane.select_room(Some(room_id.clone()), cx);
                        });
                    })
                    .expect("A -> Room R");
                settle_and_draw(cx, any_win).await;
                let (r_text, r_files) = read_bots_draft(cx, &app_entity);
                assert_eq!(r_text, "방 초안");
                assert_eq!(r_files, vec!["room-1.txt".to_string()]);

                app_entity
                    .update(cx, |app, cx| {
                        app.bots_pane.update(cx, |pane, cx| {
                            pane.select_bot_external(bot_b_id.clone(), cx);
                        });
                    })
                    .expect("Room R -> Bot B");
                settle_and_draw(cx, any_win).await;
                let (b_round_text, b_round_files) = read_bots_draft(cx, &app_entity);
                assert!(b_round_text.starts_with("봇 B 기존 초안"));
                assert_eq!(b_round_files, vec!["bot-b.txt".to_string()]);

                app_entity
                    .update(cx, |app, cx| {
                        app.bots_pane.update(cx, |pane, cx| {
                            pane.select_bot_external(bot_a_id.clone(), cx);
                        });
                    })
                    .expect("Bot B -> Bot A round-trip");
                settle_and_draw(cx, any_win).await;
                let (a_round_text, a_round_files) = read_bots_draft(cx, &app_entity);
                assert_eq!(a_round_text, "봇 A 초안");
                assert_eq!(a_round_files, vec!["bot-a.txt".to_string()]);

                let _ = ui_tx_flow.try_send(BackendMsg::SelectSession(session_b_flow.clone()));
                wait_for_ui(cx, &app_entity, "select session B before reconnect", |cx| {
                    app_entity
                        .read_with(cx, |app, _| {
                            app.center_mode == CenterMode::Project
                                && app.active_session_id.as_deref() == Some(session_b_flow.as_str())
                        })
                        .expect("read session B pre-reconnect")
                })
                .await;
                settle_and_draw(cx, any_win).await;
                let (pre_recon_text, pre_recon_files) = read_thread_draft(cx, &app_entity);
                assert_eq!(pre_recon_text, "세션 B 초안");
                assert_eq!(pre_recon_files, vec!["task-b.txt".to_string()]);

                let gen_before_reconnect = backend_flow.connection_generation();
                app_entity
                    .update(cx, |app, cx| {
                        app.thread_pane.update(cx, |pane, cx| {
                            pane.trigger_send(cx);
                            assert!(
                                pane.sending(),
                                "trigger_send must start a real in-flight send request"
                            );
                            assert_eq!(pane.composer.text(), "");
                            assert!(pane.pending_attachments.is_empty());
                            pane.composer
                                .replace_text_in_range(None, "전송 중 작성한 2차 초안");
                            pane.pending_attachments
                                .push(make_attachment(&root_flow, "inflight-next.txt"));
                            cx.notify();
                        });
                    })
                    .expect("real in-flight send + next draft before server response");
                backend_flow.connect_client_with_mode(
                    client_reconnect_flow.clone(),
                    ConnectionMode::Local {
                        is_standalone: true,
                        identity: None,
                    },
                );
                println!("RECONNECT_SNAPSHOT_BEFORE_SERVER_READY gen_before={gen_before_reconnect}");
                wait_for_ui(cx, &app_entity, "same-server reconnect hydration", |cx| {
                    app_entity
                        .read_with(cx, |app, cx| {
                            app.backend.connection_generation() > gen_before_reconnect
                                && app.thread_pane.read(cx).send_connection()
                                    == Some(app.backend.connection_generation())
                                && app.has_project(&project_id_flow)
                        })
                        .expect("read reconnect hydration")
                })
                .await;
                let _ = ui_tx_flow.try_send(BackendMsg::ServerReady {
                    generation: backend_flow.connection_generation(),
                    auto_discovered: false,
                    connection_mode: ConnectionMode::Local {
                        is_standalone: true,
                        identity: None,
                    },
                    initial_host_mode: Some(HostMode::Normal),
                });
                wait_for_ui(cx, &app_entity, "Bot A selection after late ServerReady", |cx| {
                    app_entity
                        .read_with(cx, |app, cx| {
                            app.bots_pane.read(cx).selected_bot_id() == Some(bot_a_id.as_str())
                        })
                        .expect("read bot selection after late ServerReady")
                })
                .await;
                cx.background_executor()
                    .timer(Duration::from_millis(120))
                    .await;
                settle_and_draw(cx, any_win).await;
                let (recon_b_text, recon_b_files) = read_thread_draft(cx, &app_entity);
                assert_eq!(
                    recon_b_text, "전송 중 작성한 2차 초안",
                    "in-flight send + same-server reconnect lost or overwrote next draft"
                );
                assert_eq!(
                    recon_b_files,
                    vec!["inflight-next.txt".to_string()],
                    "in-flight send + same-server reconnect lost next draft attachment"
                );
                let (recon_bot_a_text, recon_bot_a_files) = read_bots_draft(cx, &app_entity);
                assert_eq!(
                    recon_bot_a_text, "봇 A 초안",
                    "same-server reconnect lost Bot A draft"
                );
                assert_eq!(recon_bot_a_files, vec!["bot-a.txt".to_string()]);

                let _ = ui_tx_flow.try_send(BackendMsg::NavigateHome);
                wait_for_ui(cx, &app_entity, "check Home after same-server reconnect", |cx| {
                    app_entity
                        .read_with(cx, |app, _| app.center_mode == CenterMode::Home)
                        .expect("read Home post-reconnect")
                })
                .await;
                settle_and_draw(cx, any_win).await;
                let (recon_home_text, recon_home_files) = read_thread_draft(cx, &app_entity);
                assert_eq!(
                    recon_home_text, "최초 홈 초안",
                    "session B draft misattributed to Home after same-server reconnect"
                );
                assert_eq!(recon_home_files, vec!["home-first.txt".to_string()]);

                let _ = ui_tx_flow.try_send(BackendMsg::SelectSession(session_b_flow.clone()));
                wait_for_ui(cx, &app_entity, "re-enter session B before host switch", |cx| {
                    app_entity
                        .read_with(cx, |app, _| {
                            app.center_mode == CenterMode::Project
                                && app.active_session_id.as_deref() == Some(session_b_flow.as_str())
                        })
                        .expect("read session B pre-host-switch")
                })
                .await;
                settle_and_draw(cx, any_win).await;

                let gen_before_s2 = backend_flow.connection_generation();
                connect_like_production(&backend_flow, client_s2_flow.clone());
                wait_for_ui(cx, &app_entity, "host switch to server 2 hydration", |cx| {
                    app_entity
                        .read_with(cx, |app, cx| {
                            app.backend.connection_generation() > gen_before_s2
                                && app.thread_pane.read(cx).send_connection()
                                    == Some(app.backend.connection_generation())
                                && app.has_project(&project_id_s2_flow)
                        })
                        .expect("read server 2 hydration")
                })
                .await;
                let s2_diag = app_entity
                    .read_with(cx, |app, cx| {
                        (
                            app.backend.connection_generation(),
                            app.thread_pane.read(cx).send_connection(),
                            app.has_project(&project_id_s2_flow),
                            app.center_mode,
                            app.bots_pane.read(cx).has_bot(&bot_s2_id),
                        )
                    })
                    .expect("read server 2 switch diagnostics");
                println!(
                    "SERVER2_SWITCH_OBSERVED gen={} send_connection={:?} has_project={} center_mode={:?} has_bot_before_refresh={}",
                    s2_diag.0, s2_diag.1, s2_diag.2, s2_diag.3, s2_diag.4
                );
                assert_eq!(s2_diag.3, CenterMode::WorkspaceEmpty);
                let (s2_kept_a_bot, s2_thread_locked) = app_entity
                    .read_with(cx, |app, cx| {
                        (
                            app.bots_pane.read(cx).has_bot(&bot_a_id),
                            app.thread_pane.read(cx).draft_scope_locked,
                        )
                    })
                    .expect("read server 2 roster reset");
                assert!(!s2_kept_a_bot, "server 1 bot roster stayed visible on server 2");
                assert!(!s2_thread_locked, "thread composer stayed locked after server 2 snapshot");
                println!("SERVER2_ROSTER_RESET_AND_THREAD_UNLOCKED");
                settle_and_draw(cx, any_win).await;
                let _ = ui_tx_flow.try_send(BackendMsg::NavigateHome);
                wait_for_ui(cx, &app_entity, "Home on server 2", |cx| {
                    app_entity
                        .read_with(cx, |app, _| app.center_mode == CenterMode::Home)
                        .expect("read server 2 Home")
                })
                .await;
                settle_and_draw(cx, any_win).await;
                let (s2_home_text, s2_home_files) = read_thread_draft(cx, &app_entity);
                assert_eq!(
                    s2_home_text, "",
                    "Server 1 draft leaked into Server 2 Home: {s2_home_text:?}"
                );
                assert!(
                    s2_home_files.is_empty(),
                    "Server 1 attachment leaked into Server 2 Home: {s2_home_files:?}"
                );

                backend_flow.refresh_bots();
                let _ = ui_tx_flow.try_send(BackendMsg::SelectBot(bot_s2_id.clone()));
                wait_for_ui(cx, &app_entity, "select Server 2 bot", |cx| {
                    app_entity
                        .read_with(cx, |app, cx| {
                            let pane = app.bots_pane.read(cx);
                            app.center_mode == CenterMode::Bots
                                && pane.has_bot(&bot_s2_id)
                                && pane.selected_bot_id() == Some(bot_s2_id.as_str())
                        })
                        .expect("read server 2 bot")
                })
                .await;
                settle_and_draw(cx, any_win).await;
                assert!(!app_entity.read_with(cx, |app, cx| app.bots_pane.read(cx).is_room_archived(&archived_room_id)).expect("read second host tombstones"), "an archive on server 1 must not hide the same room ID on server 2");
                let (s2_bot_text, s2_bot_files) = read_bots_draft(cx, &app_entity);
                assert_eq!(
                    s2_bot_text, "",
                    "Server 1 bot draft leaked into Server 2 bot: {s2_bot_text:?}"
                );
                assert!(
                    s2_bot_files.is_empty(),
                    "Server 1 bot attachment leaked into Server 2 bot: {s2_bot_files:?}"
                );

                let gen_before_s1_return = backend_flow.connection_generation();
                connect_like_production(&backend_flow, client_flow.clone());
                wait_for_ui(cx, &app_entity, "return to server 1 hydration", |cx| {
                    app_entity
                        .read_with(cx, |app, cx| {
                            app.backend.connection_generation() > gen_before_s1_return
                                && app.thread_pane.read(cx).send_connection()
                                    == Some(app.backend.connection_generation())
                                && app.has_project(&project_id_flow)
                        })
                        .expect("read server 1 return hydration")
                })
                .await;
                settle_and_draw(cx, any_win).await;
                let _ = ui_tx_flow.try_send(BackendMsg::SelectSession(session_b_flow.clone()));
                wait_for_ui(cx, &app_entity, "select session B after returning to server 1", |cx| {
                    app_entity
                        .read_with(cx, |app, _| {
                            app.center_mode == CenterMode::Project
                                && app.active_session_id.as_deref() == Some(session_b_flow.as_str())
                        })
                        .expect("read session B on server 1 return")
                })
                .await;
                settle_and_draw(cx, any_win).await;
                let (s1_return_b_text, s1_return_b_files) = read_thread_draft(cx, &app_entity);
                assert_eq!(
                    s1_return_b_text, "전송 중 작성한 2차 초안",
                    "Server 1 session B in-flight next draft not restored on exact target confirmation"
                );
                assert_eq!(s1_return_b_files, vec!["inflight-next.txt".to_string()]);

                app_entity
                    .update(cx, |app, cx| {
                        assert!(app.begin_new_project_task(Some(project_id_flow.clone()), None, cx));
                    })
                    .expect("open a new task draft to discard");
                wait_for_ui(cx, &app_entity, "new task draft before discard", |cx| {
                    app_entity
                        .read_with(cx, |app, _| app.new_task_draft_mode)
                        .expect("read new task draft mode")
                })
                .await;
                set_thread_draft(
                    cx,
                    &app_entity,
                    "버릴 새 작업 초안",
                    Some(make_attachment(&root_flow, "discarded.txt")),
                );
                let _ = ui_tx_flow.try_send(BackendMsg::DiscardProjectDraft(project_id_flow.clone()));
                wait_for_ui(cx, &app_entity, "discarded draft leaves the new task mode", |cx| {
                    app_entity
                        .read_with(cx, |app, _| !app.new_task_draft_mode)
                        .expect("read discard result")
                })
                .await;
                settle_and_draw(cx, any_win).await;
                app_entity
                    .update(cx, |app, cx| {
                        assert!(app.begin_new_project_task(Some(project_id_flow.clone()), None, cx));
                    })
                    .expect("reopen a new task draft after discard");
                wait_for_ui(cx, &app_entity, "reopened new task draft", |cx| {
                    app_entity
                        .read_with(cx, |app, _| app.new_task_draft_mode)
                        .expect("read reopened draft mode")
                })
                .await;
                settle_and_draw(cx, any_win).await;
                let (reopened_text, reopened_files) = read_thread_draft(cx, &app_entity);
                assert_eq!(reopened_text, "", "discarded project draft reappeared");
                assert!(reopened_files.is_empty(), "discarded project draft attachment reappeared: {reopened_files:?}");
                let _ = ui_tx_flow.try_send(BackendMsg::DiscardProjectDraft(project_id_flow.clone()));
                wait_for_ui(cx, &app_entity, "close the reopened empty draft", |cx| {
                    app_entity
                        .read_with(cx, |app, _| !app.new_task_draft_mode)
                        .expect("read second discard")
                })
                .await;
                println!("DISCARDED_PROJECT_DRAFT_STAYS_GONE");

                backend_flow.refresh_bots();
                let _ = ui_tx_flow.try_send(BackendMsg::SelectBot(bot_a_id.clone()));
                wait_for_ui(cx, &app_entity, "return to Server 1 Bot A before remove_bot", |cx| {
                    app_entity
                        .read_with(cx, |app, cx| {
                            let pane = app.bots_pane.read(cx);
                            app.center_mode == CenterMode::Bots
                                && pane.has_bot(&bot_a_id)
                                && pane.has_bot(&bot_b_id)
                                && pane.selected_bot_id() == Some(bot_a_id.as_str())
                        })
                        .expect("read Bot A pre-remove")
                })
                .await;
                settle_and_draw(cx, any_win).await;
                let _ = ui_tx_flow.try_send(BackendMsg::BotsLoaded {
                    connection: gen_before_s1_return,
                    estop: false,
                    bots: Vec::new(),
                    requested_at: Instant::now(),
                });
                let _ = ui_tx_flow.try_send(BackendMsg::BotDeleted {
                    connection: gen_before_s1_return,
                    bot_id: bot_a_id.clone(),
                    result: Ok(()),
                });
                settle_and_draw(cx, any_win).await;
                assert!(
                    app_entity
                        .read_with(cx, |app, cx| {
                            let pane = app.bots_pane.read(cx);
                            pane.has_bot(&bot_a_id)
                                && pane.has_bot(&bot_b_id)
                                && pane.selected_bot_id() == Some(bot_a_id.as_str())
                        })
                        .expect("read roster after stale results"),
                    "a roster or delete result from the previous connection changed this account's bots"
                );
                println!("STALE_BOT_RESULTS_IGNORED stale_gen={gen_before_s1_return}");
                let (bot_a_pre_rm_text, bot_a_pre_rm_files) = read_bots_draft(cx, &app_entity);
                assert_eq!(bot_a_pre_rm_text, "봇 A 초안");
                assert_eq!(bot_a_pre_rm_files, vec!["bot-a.txt".to_string()]);

                app_entity
                    .update(cx, |app, cx| {
                        app.bots_pane.update(cx, |pane, cx| {
                            assert!(pane.remove_bot(&bot_a_id, cx));
                        });
                    })
                    .expect("remove_bot(bot_a)");
                settle_and_draw(cx, any_win).await;
                let selected_after_rm_a = app_entity
                    .read_with(cx, |app, cx| {
                        app.bots_pane
                            .read(cx)
                            .selected_bot_id()
                            .map(str::to_string)
                    })
                    .expect("read selected after remove_bot(bot_a)");
                assert_eq!(selected_after_rm_a.as_deref(), Some(bot_b_id.as_str()));
                let (bot_b_after_rm_a_text, bot_b_after_rm_a_files) =
                    read_bots_draft(cx, &app_entity);
                assert!(
                    bot_b_after_rm_a_text.starts_with("봇 B 기존 초안"),
                    "remove_bot leaked deleted Bot A draft into Bot B: {bot_b_after_rm_a_text:?}"
                );
                assert_eq!(bot_b_after_rm_a_files, vec!["bot-b.txt".to_string()]);

                app_entity
                    .update(cx, |app, cx| {
                        app.bots_pane.update(cx, |pane, cx| {
                            assert!(pane.remove_bot(&bot_b_id, cx));
                        });
                    })
                    .expect("remove_bot(bot_b) last bot -> None owner");
                settle_and_draw(cx, any_win).await;
                let owner_after_rm_all = app_entity
                    .read_with(cx, |app, cx| {
                        let pane = app.bots_pane.read(cx);
                        (
                            pane.selected_bot_id().map(str::to_string),
                            pane.active_room_id().map(str::to_string),
                        )
                    })
                    .expect("read empty bots owner");
                assert_eq!(owner_after_rm_all, (None, None));
                let (none_owner_text, none_owner_files) = read_bots_draft(cx, &app_entity);
                assert_eq!(
                    none_owner_text, "",
                    "None owner left residual composer text: {none_owner_text:?}"
                );
                assert!(
                    none_owner_files.is_empty(),
                    "None owner left residual attachments: {none_owner_files:?}"
                );

                set_bots_draft(
                    cx,
                    &app_entity,
                    "강제 초기화 대상 봇 초안",
                    Some(make_attachment(&root_flow, "reset-bot.txt")),
                );
                app_entity
                    .update(cx, |app, cx| {
                        app.bots_pane.update(cx, |pane, _| {
                            pane.reset_composer_drafts();
                        });
                    })
                    .expect("reset_composer_drafts clears live composer and attachments");
                let (after_reset_text, after_reset_files) = read_bots_draft(cx, &app_entity);
                assert_eq!(after_reset_text, "");
                assert!(after_reset_files.is_empty());

                let _ = ui_tx_flow.try_send(BackendMsg::NavigateHome);
                wait_for_ui(cx, &app_entity, "Home for starter & readiness tests", |cx| {
                    app_entity
                        .read_with(cx, |app, _| app.center_mode == CenterMode::Home)
                        .expect("read Home for starters")
                })
                .await;
                settle_and_draw(cx, any_win).await;

                set_thread_draft(cx, &app_entity, "", None);
                settle_and_draw(cx, any_win).await;
                let starter = &home_starter_cards()[0];
                #[cfg(feature = "gallery-observe")]
                capture_product(cx, &app_entity, any_win, "home").await;
                let StarterAction::FillDraft {
                    prompt: starter_prompt,
                } = starter.action
                else {
                    panic!("expected FillDraft starter card");
                };
                app_entity
                    .update(cx, |app, cx| {
                        app.handle_project_home_starter_click(starter, cx);
                    })
                    .expect("starter tap on empty Home composer");
                settle_and_draw(cx, any_win).await;
                let (direct_starter_text, _) = read_thread_draft(cx, &app_entity);
                #[cfg(feature = "gallery-observe")]
                capture_product(cx, &app_entity, any_win, "starter").await;
                assert_eq!(direct_starter_text, starter_prompt);
                app_entity
                    .update(cx, |app, cx| {
                        app.undo_project_home_starter(cx);
                    })
                    .expect("undo direct starter apply");
                settle_and_draw(cx, any_win).await;
                let (undone_empty_text, _) = read_thread_draft(cx, &app_entity);
                assert_eq!(undone_empty_text, "");

                set_thread_draft(
                    cx,
                    &app_entity,
                    "기존 홈 작업 메모",
                    Some(make_attachment(&root_flow, "home-keep.txt")),
                );
                settle_and_draw(cx, any_win).await;
                app_entity
                    .update(cx, |app, cx| {
                        app.handle_project_home_starter_click(starter, cx);
                    })
                    .expect("starter tap with existing draft opens protection modal");
                settle_and_draw(cx, any_win).await;
                let modal_open = app_entity
                    .read_with(cx, |app, _| app.pending_starter_prompt.is_some())
                    .expect("read pending_starter_prompt");
                assert!(modal_open, "draft protection modal did not open");
                #[cfg(feature = "gallery-observe")]
                capture_product(cx, &app_entity, any_win, "confirm").await;

                let actions = app_entity.read_with(cx, |app, _| app.starter_action_focus.clone()).expect("draft protection controls");
                any_win.update(cx, |_, window, cx| {
                    for (key, index) in [("tab", 0), ("shift-tab", 2), ("tab", 0), ("tab", 1)] {
                        window.dispatch_keystroke(gpui::Keystroke::parse(key).expect("navigation shortcut"), cx);
                        assert!(actions[index].is_focused(window), "{key} failed to move within the modal");
                        window.draw(cx).clear();
                    }
                    window.dispatch_keystroke(gpui::Keystroke::parse("escape").unwrap(), cx);
                }).expect("cancel draft protection with keyboard");
                settle_and_draw(cx, any_win).await;
                let (cancel_text, cancel_files) = read_thread_draft(cx, &app_entity);
                assert_eq!(cancel_text, "기존 홈 작업 메모");
                assert_eq!(cancel_files, vec!["home-keep.txt".to_string()]);

                app_entity
                    .update(cx, |app, cx| {
                        app.handle_project_home_starter_click(starter, cx);
                        app.resolve_project_home_starter_modal(
                            Some(StarterResolutionMode::Append),
                            cx,
                        );
                    })
                    .expect("append via draft protection modal");
                settle_and_draw(cx, any_win).await;
                let (append_text, append_files) = read_thread_draft(cx, &app_entity);
                assert!(append_text.starts_with("기존 홈 작업 메모"));
                assert!(append_text.contains(starter_prompt));
                assert_eq!(append_files, vec!["home-keep.txt".to_string()]);
                app_entity
                    .update(cx, |app, cx| {
                        app.undo_project_home_starter(cx);
                    })
                    .expect("undo append starter");
                settle_and_draw(cx, any_win).await;
                let (append_undo_text, append_undo_files) = read_thread_draft(cx, &app_entity);
                assert_eq!(append_undo_text, "기존 홈 작업 메모");
                assert_eq!(append_undo_files, vec!["home-keep.txt".to_string()]);

                app_entity
                    .update(cx, |app, cx| {
                        app.handle_project_home_starter_click(starter, cx);
                        app.resolve_project_home_starter_modal(
                            Some(StarterResolutionMode::Overwrite),
                            cx,
                        );
                    })
                    .expect("overwrite via draft protection modal");
                settle_and_draw(cx, any_win).await;
                let (overwrite_text, overwrite_files) = read_thread_draft(cx, &app_entity);
                assert_eq!(overwrite_text, starter_prompt);
                assert_eq!(overwrite_files, vec!["home-keep.txt".to_string()]);
                app_entity
                    .update(cx, |app, cx| {
                        app.undo_project_home_starter(cx);
                    })
                    .expect("undo overwrite starter");
                settle_and_draw(cx, any_win).await;
                let (overwrite_undo_text, overwrite_undo_files) =
                    read_thread_draft(cx, &app_entity);
                assert_eq!(overwrite_undo_text, "기존 홈 작업 메모");
                assert_eq!(overwrite_undo_files, vec!["home-keep.txt".to_string()]);

                let (orch_sid_before_block, pre_send_precond) = app_entity
                    .read_with(cx, |app, cx| {
                        let pane = app.thread_pane.read(cx);
                        (
                            app.orchestrator_session_id.clone(),
                            (
                                pane.session_status.clone(),
                                can_interrupt_session(&pane.session_status),
                                pane.is_session_archived(),
                                pane.can_send(),
                                app.current_thread_pre_send_readiness(),
                            ),
                        )
                    })
                    .expect("read pre-send preconditions");
                println!(
                    "PRE_SEND_PRECONDITIONS session_status={} can_interrupt={} archived={} can_send={} readiness_before={:?}",
                    pre_send_precond.0,
                    pre_send_precond.1,
                    pre_send_precond.2,
                    pre_send_precond.3,
                    pre_send_precond.4
                );
                assert!(
                    !pre_send_precond.1,
                    "thread_pane must not be in interruptible state before stale-target block"
                );
                assert!(
                    !pre_send_precond.2,
                    "thread_pane must not be archived before stale-target block"
                );
                assert!(
                    pre_send_precond.3,
                    "thread_pane.can_send() must be true before stale-target block"
                );
                assert_eq!(
                    pre_send_precond.4,
                    PreSendReadiness::Ready,
                    "baseline PreSendReadiness must be Ready before stale target injection"
                );
                let snap_before_block = runtime_flow
                    .block_on(client_flow.get_snapshot())
                    .expect("GET /api/snapshot before stale-target block");
                let orch_sid_check = orch_sid_before_block.expect("orchestrator session id");
                let orch_before_block = runtime_flow
                    .block_on(client_flow.get_session_snapshot(&orch_sid_check, None))
                    .expect("GET /api/sessions/:orch before stale-target block");

                let expected_block_notice = app_entity
                    .update(cx, |app, cx| {
                        *app.home_project_target_slot
                            .lock()
                            .expect("home_project_target") = Some(HomeProjectTarget {
                            project_id: project_id_flow.clone(),
                            project_name: "GPUI 초안 경계 프로젝트".to_string(),
                            target_epoch: Some("stale-epoch-1242".to_string()),
                        });
                        app.sync_pre_send_readiness_slot();
                        let readiness = app.current_thread_pre_send_readiness();
                        assert_eq!(
                            readiness,
                            PreSendReadiness::BlockedStaleTarget,
                            "stale Home target must yield distinct BlockedStaleTarget readiness"
                        );
                        let notice = readiness
                            .notice_message()
                            .expect("BlockedStaleTarget notice")
                            .to_string();
                        assert_eq!(
                            notice,
                            "선택한 프로젝트 상태가 바뀌었어요. 대상을 다시 선택해 주세요."
                        );
                        app.action_notice = None;
                        app.thread_pane.update(cx, |pane, cx| {
                            pane.error_message = None;
                            pane.trigger_send(cx);
                        });
                        notice
                    })
                    .expect("trigger PreSendReadiness send-block");
                wait_for_ui(cx, &app_entity, "PreSendReadiness send-block notice", |cx| {
                    app_entity
                        .read_with(cx, |app, _| {
                            app.action_notice.as_ref().is_some_and(|(msg, is_err)| {
                                *is_err && msg == &expected_block_notice
                            })
                        })
                        .expect("read send-block action_notice")
                })
                .await;
                println!(
                    "PRE_SEND_BLOCKED_OBSERVED readiness=BlockedStaleTarget notice={expected_block_notice}"
                );
                settle_and_draw(cx, any_win).await;
                let (blocked_text, blocked_files) = read_thread_draft(cx, &app_entity);
                assert_eq!(
                    blocked_text, "기존 홈 작업 메모",
                    "PreSendReadiness send-block dropped draft text"
                );
                assert_eq!(
                    blocked_files,
                    vec!["home-keep.txt".to_string()],
                    "PreSendReadiness send-block dropped draft attachment"
                );

                let final_snapshot = runtime_flow
                    .block_on(client_flow.get_snapshot())
                    .expect("GET /api/snapshot final");
                let orch_after_block = runtime_flow
                    .block_on(client_flow.get_session_snapshot(&orch_sid_check, None))
                    .expect("GET /api/sessions/:orch after stale-target block");
                assert_eq!(
                    orch_after_block.turns.len(),
                    orch_before_block.turns.len(),
                    "blocked stale-target send must create 0 orchestrator turns on server"
                );
                assert_eq!(
                    orch_after_block.items.len(),
                    orch_before_block.items.len(),
                    "blocked stale-target send must create 0 orchestrator items on server"
                );
                assert_eq!(
                    final_snapshot.sessions.len(),
                    snap_before_block.sessions.len(),
                    "blocked stale-target send must create 0 sessions on server"
                );
                println!(
                    "PRE_SEND_SERVER_ZERO_SENDS_VERIFIED before_turns={} after_turns={} before_items={} after_items={} before_sessions={} after_sessions={}",
                    orch_before_block.turns.len(),
                    orch_after_block.turns.len(),
                    orch_before_block.items.len(),
                    orch_after_block.items.len(),
                    snap_before_block.sessions.len(),
                    final_snapshot.sessions.len()
                );
                let live_project_sessions: Vec<&str> = final_snapshot
                    .sessions
                    .iter()
                    .filter(|s| s.project_id.as_deref() == Some(project_id_flow.as_str()))
                    .filter(|s| s.archived_at.is_none())
                    .map(|s| s.id.as_str())
                    .collect();
                assert_eq!(live_project_sessions, vec![session_b_flow.as_str()]);

                app_entity
                    .update(cx, |app, cx| {
                        *app.home_project_target_slot
                            .lock()
                            .expect("home_project_target") = None;
                        app.pending_target_suggestion = None;
                        app.home_project_request_state.dismiss();
                        app.sync_pre_send_readiness_slot();
                        app.thread_pane.update(cx, |pane, cx| {
                            pane.composer.clear();
                            pane.pending_attachments.clear();
                            pane.composer
                                .replace_text_in_range(None, "/pm ambiguous-missing 배포 상태 확인해 줘");
                            pane.trigger_send(cx);
                        });
                    })
                    .expect("send real ambiguous home project request");
                wait_for_ui(cx, &app_entity, "real server AmbiguousProjectTarget", |cx| {
                    app_entity
                        .read_with(cx, |app, _| {
                            matches!(
                                app.home_project_request_state,
                                HomeProjectRequestUiState::Ambiguous { .. }
                            ) && app.pending_target_suggestion.is_some()
                        })
                        .expect("read ambiguous home project state")
                })
                .await;
                let (ambig_binding_id, ambig_content, ambig_cand_id, ambig_cand_epoch) = app_entity
                    .read_with(cx, |app, _| match &app.home_project_request_state {
                        HomeProjectRequestUiState::Ambiguous {
                            binding_id,
                            content,
                            candidates,
                            confirming_project_id,
                            ..
                        } => {
                            assert!(confirming_project_id.is_none());
                            let first = candidates.first().expect("ambiguous candidate");
                            (
                                binding_id.clone(),
                                content.clone(),
                                first.project_id.clone(),
                                first.target_epoch.clone(),
                            )
                        }
                        other => panic!("expected Ambiguous state, got {other:?}"),
                    })
                    .expect("read ambiguous details");
                assert_eq!(ambig_content, "배포 상태 확인해 줘");

                app_entity
                    .update(cx, |app, cx| {
                        app.apply_target_suggestion(cx);
                        app.apply_target_suggestion(cx);
                    })
                    .expect("apply target suggestion twice without auto-send");
                settle_and_draw(cx, any_win).await;
                app_entity
                    .read_with(cx, |app, _| {
                        assert!(app.pending_target_suggestion.is_none());
                        let target_slot = app
                            .home_project_target_slot
                            .lock()
                            .expect("home_project_target")
                            .clone()
                            .expect("suggested target applied");
                        assert_eq!(target_slot.project_id, ambig_cand_id);
                        assert_eq!(target_slot.target_epoch.as_deref(), Some(ambig_cand_epoch.as_str()));
                        match &app.home_project_request_state {
                            HomeProjectRequestUiState::Ambiguous {
                                binding_id,
                                content,
                                confirming_project_id,
                                ..
                            } => {
                                assert_eq!(binding_id, &ambig_binding_id);
                                assert_eq!(content, "배포 상태 확인해 줘");
                                assert!(
                                    confirming_project_id.is_none(),
                                    "apply_target_suggestion must never auto-send"
                                );
                            }
                            other => panic!("Ambiguous must be preserved until explicit confirm, got {other:?}"),
                        }
                    })
                    .expect("assert ambiguous preserved after apply_target_suggestion");
                #[cfg(feature = "gallery-observe")]
                capture_product(cx, &app_entity, any_win, "ambiguous").await;

                let _ = ui_tx_flow.try_send(BackendMsg::ConfirmHomeProjectCandidate(
                    ambig_cand_id.clone(),
                ));
                let _ = ui_tx_flow.try_send(BackendMsg::ConfirmHomeProjectCandidate(
                    ambig_cand_id.clone(),
                ));
                wait_for_ui(cx, &app_entity, "explicit confirm Delivered", |cx| {
                    app_entity
                        .read_with(cx, |app, _| {
                            matches!(
                                app.home_project_request_state,
                                HomeProjectRequestUiState::Delivered { .. }
                            )
                        })
                        .expect("read delivered state")
                })
                .await;
                app_entity
                    .read_with(cx, |app, _| match &app.home_project_request_state {
                        HomeProjectRequestUiState::Delivered {
                            binding_id,
                            project_id,
                            content,
                            ..
                        } => {
                            assert_eq!(binding_id, &ambig_binding_id);
                            assert_eq!(project_id, &ambig_cand_id);
                            assert_eq!(content, "배포 상태 확인해 줘");
                        }
                        other => panic!("expected Delivered after explicit confirm, got {other:?}"),
                    })
                    .expect("verify delivered payload");
                let _ = ui_tx_flow.try_send(BackendMsg::ConfirmHomeProjectCandidate(
                    ambig_cand_id.clone(),
                ));
                settle_and_draw(cx, any_win).await;

                app_entity
                    .update(cx, |app, cx| {
                        *app.home_project_target_slot
                            .lock()
                            .expect("home_project_target") = None;
                        app.sync_pre_send_readiness_slot();
                        app.thread_pane.update(cx, |pane, cx| {
                            pane.composer.clear();
                            pane.composer
                                .replace_text_in_range(None, "/pm ambiguous-detach 두 번째 요청 보존");
                            pane.trigger_send(cx);
                        });
                    })
                    .expect("send 2nd ambiguous request for detach restore");
                wait_for_ui(cx, &app_entity, "2nd Ambiguous before detach", |cx| {
                    app_entity
                        .read_with(cx, |app, _| {
                            matches!(
                                app.home_project_request_state,
                                HomeProjectRequestUiState::Ambiguous { .. }
                            )
                        })
                        .expect("read 2nd ambiguous")
                })
                .await;
                let _ = ui_tx_flow.try_send(BackendMsg::SelectHomeProjectTarget(None));
                wait_for_ui(cx, &app_entity, "detach restores content to empty composer", |cx| {
                    app_entity
                        .read_with(cx, |app, cx| {
                            app.home_project_request_state == HomeProjectRequestUiState::Idle
                                && app.thread_pane.read(cx).composer.text() == "두 번째 요청 보존"
                        })
                        .expect("read detach restore")
                })
                .await;

                app_entity
                    .update(cx, |app, cx| {
                        app.thread_pane.update(cx, |pane, cx| {
                            pane.composer.clear();
                            pane.composer
                                .replace_text_in_range(None, "/pm ambiguous-new-draft 세 번째 요청");
                            pane.trigger_send(cx);
                        });
                    })
                    .expect("send 3rd ambiguous request for new-draft protection");
                wait_for_ui(cx, &app_entity, "3rd Ambiguous before new draft", |cx| {
                    app_entity
                        .read_with(cx, |app, _| {
                            matches!(
                                app.home_project_request_state,
                                HomeProjectRequestUiState::Ambiguous { .. }
                            )
                        })
                        .expect("read 3rd ambiguous")
                })
                .await;
                app_entity
                    .update(cx, |app, cx| {
                        app.thread_pane.update(cx, |pane, _| {
                            pane.composer.replace_text_in_range(None, "사용자 새 초안");
                        });
                    })
                    .expect("type new draft before detach");
                let _ = ui_tx_flow.try_send(BackendMsg::SelectHomeProjectTarget(None));
                wait_for_ui(cx, &app_entity, "detach keeps user new draft intact", |cx| {
                    app_entity
                        .read_with(cx, |app, cx| {
                            matches!(&app.home_project_request_state, HomeProjectRequestUiState::Ambiguous { content, .. } if content == "세 번째 요청")
                                && app.thread_pane.read(cx).composer.text() == "사용자 새 초안"
                        })
                        .expect("read new draft preserved")
                })
                .await;
                app_entity.update(cx, |app,cx| app.thread_pane.update(cx,|pane,cx| pane.trigger_send(cx))).expect("try a new send while retained request is unresolved");
                wait_for_ui(cx, &app_entity, "old request and new draft both survive attempted replacement", |cx| app_entity.read_with(cx,|app,cx| matches!(&app.home_project_request_state, HomeProjectRequestUiState::Ambiguous { content, .. } if content == "세 번째 요청") && app.thread_pane.read(cx).composer.text()=="사용자 새 초안").expect("both requests intact")).await;
                ui_tx_flow.try_send(BackendMsg::DismissHomeProjectRequest).expect("dismiss the retained request");
                wait_for_ui(cx, &app_entity, "cancel retained request without touching new draft", |cx| {
                    app_entity.read_with(cx, |app,cx| app.home_project_request_state == HomeProjectRequestUiState::Idle && app.thread_pane.read(cx).composer.text() == "사용자 새 초안").expect("old request dismissed independently")
                }).await;

                app_entity
                    .update(cx, |app, cx| {
                        app.thread_pane.update(cx, |pane, cx| {
                            pane.composer.clear();
                            pane.composer
                                .replace_text_in_range(None, "/pm ambiguous-cancel 취소할 요청");
                            pane.trigger_send(cx);
                        });
                    })
                    .expect("send 4th ambiguous request for cancel");
                wait_for_ui(cx, &app_entity, "4th Ambiguous before cancel", |cx| {
                    app_entity
                        .read_with(cx, |app, _| {
                            matches!(
                                app.home_project_request_state,
                                HomeProjectRequestUiState::Ambiguous { .. }
                            )
                        })
                        .expect("read 4th ambiguous")
                })
                .await;
                let _ = ui_tx_flow.try_send(BackendMsg::DismissHomeProjectRequest);
                wait_for_ui(cx, &app_entity, "explicit cancel clears ambiguous", |cx| {
                    app_entity
                        .read_with(cx, |app, _| {
                            app.home_project_request_state == HomeProjectRequestUiState::Idle
                                && app.pending_target_suggestion.is_none()
                        })
                        .expect("read cancel cleared")
                })
                .await;

                app_entity
                    .update(cx, |app, cx| {
                        app.thread_pane.update(cx, |pane, cx| {
                            pane.composer.clear();
                            pane.composer
                                .replace_text_in_range(None, "/pm ambiguous-disconnect 연결 해제 확인");
                            pane.trigger_send(cx);
                        });
                    })
                    .expect("send 5th ambiguous request before disconnect");
                wait_for_ui(
                    cx,
                    &app_entity,
                    "5th Ambiguous + pending_target_suggestion before disconnect",
                    |cx| {
                        app_entity
                            .read_with(cx, |app, _| {
                                matches!(
                                    app.home_project_request_state,
                                    HomeProjectRequestUiState::Ambiguous { .. }
                                ) && app.pending_target_suggestion.is_some()
                            })
                            .expect("read 5th ambiguous before disconnect")
                    },
                )
                .await;
                let _ = ui_tx_flow.try_send(BackendMsg::RealtimeConnectionChanged(
                    ConnectionState::Disconnected,
                ));
                wait_for_ui(
                    cx,
                    &app_entity,
                    "ConnectionState::Disconnected clears ambiguous and pending_target_suggestion",
                    |cx| {
                        app_entity
                            .read_with(cx, |app, _| {
                                app.home_project_request_state == HomeProjectRequestUiState::Idle
                                    && app.pending_target_suggestion.is_none()
                            })
                            .expect("read disconnected cleared")
                    },
                )
                .await;
                println!(
                    "AMBIGUOUS_PROPOSAL_CONFIRM_E2E_VERIFIED binding_id={ambig_binding_id} project_id={ambig_cand_id} auto_send=false detach_restore=true new_draft_preserved=true cancel_cleared=true disconnect_cleared=true"
                );

                let narrow_probe: crate::bots_pane::LayoutProbe =
                    Arc::new(Mutex::new(BTreeMap::new()));
                let (narrow_ui_tx, narrow_ui_rx) = async_channel::unbounded();
                let narrow_backend = Arc::new(BackendController::new(
                    Arc::clone(&runtime_flow),
                    narrow_ui_tx.clone(),
                ));
                narrow_backend.connect_client(client_flow.clone());
                let narrow_bench = Arc::new(Mutex::new(BenchTracker::start_from(
                    Instant::now(),
                    None,
                    None,
                )));
                let narrow_args = <Args as clap::Parser>::parse_from(["desk-gpui"]);
                let narrow_entity_slot: Arc<Mutex<Option<Entity<DeskApp>>>> =
                    Arc::new(Mutex::new(None));
                let narrow_entity_init = Arc::clone(&narrow_entity_slot);
                let narrow_backend_win = Arc::clone(&narrow_backend);
                let narrow_probe_win = Arc::clone(&narrow_probe);
                let narrow_win = cx
                    .update(|cx| {
                        cx.open_window(
                            WindowOptions {
                                window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                                    point(px(-20000.0), px(-20000.0)),
                                    size(px(900.0), px(640.0)),
                                ))),
                                titlebar: Some(crate::platform_titlebar_options()),
                                show: false,
                                focus: false,
                                ..Default::default()
                            },
                            move |window, cx| {
                                let entity = cx.new(|cx| {
                                    let app = DeskApp::new(
                                        window,
                                        cx,
                                        &narrow_args,
                                        narrow_backend_win,
                                        narrow_bench,
                                        narrow_ui_rx,
                                        None,
                                        ConnectionMode::Local {
                                            is_standalone: true,
                                            identity: None,
                                        },
                                        Some(HostMode::Normal),
                                        None,
                                    );
                                    app.thread_pane.update(cx, |pane, _| {
                                        pane.layout_probe = Some(narrow_probe_win);
                                    });
                                    app
                                });
                                *narrow_entity_init.lock().expect("narrow entity") =
                                    Some(entity.clone());
                                entity
                            },
                        )
                        .expect("open 900x640 narrow hidden DeskApp window")
                    })
                    .expect("open narrow window on cx");
                let narrow_any_win: AnyWindowHandle = narrow_win.into();
                let narrow_app = narrow_entity_slot
                    .lock()
                    .expect("narrow entity")
                    .take()
                    .expect("narrow DeskApp entity");

                wait_for_ui(cx, &narrow_app, "900x640 narrow Home hydration", |cx| {
                    narrow_app
                        .read_with(cx, |app, cx| {
                            app.center_mode == CenterMode::Home
                                && app.has_project(&project_id_flow)
                                && app.thread_pane.read(cx).send_connection().is_some()
                        })
                        .expect("read narrow hydration")
                })
                .await;

                let assert_composer_pinned_900x640 =
                    |stage: &str, probe: &crate::bots_pane::LayoutProbe| {
                        let map = probe.lock().expect("narrow probe");
                        let card = *map
                            .get("thread-composer-card")
                            .unwrap_or_else(|| panic!("{stage}: missing thread-composer-card bounds"));
                        let send_btn = *map
                            .get("thread-send-btn")
                            .unwrap_or_else(|| panic!("{stage}: missing thread-send-btn bounds"));
                        let card_top = f32::from(card.origin.y);
                        let card_bottom = f32::from(card.origin.y + card.size.height);
                        let btn_bottom = f32::from(send_btn.origin.y + send_btn.size.height);
                        assert!(
                            card_top >= 48.0 && card_bottom <= 610.0,
                            "{stage}: thread-composer-card escaped 900x640 content bounds (48..610): top={card_top:.1} bottom={card_bottom:.1} h={:.1}",
                            f32::from(card.size.height)
                        );
                        assert!(
                            btn_bottom <= 610.0,
                            "{stage}: thread-send-btn escaped 900x640 bottom (<=610): bottom={btn_bottom:.1}"
                        );
                        (card_top, card_bottom, btn_bottom)
                    };

                for (theme_label, mode) in [("dark", ThemeMode::Dark), ("light", ThemeMode::Light)] {
                    narrow_app
                        .update(cx, |app, cx| {
                            app.set_theme_mode(mode, cx);
                        })
                        .expect("set narrow theme");
                    settle_and_draw(cx, narrow_any_win).await;
                    let (t, b, sb) = assert_composer_pinned_900x640(
                        &format!("900x640-home-starters-{theme_label}"),
                        &narrow_probe,
                    );
                    println!(
                        "NARROW_900X640_HOME_STARTERS_{} composer_top={t:.1} composer_bottom={b:.1} send_bottom={sb:.1}",
                        theme_label.to_ascii_uppercase()
                    );
                }

                let orch_sid_900 = narrow_app
                    .read_with(cx, |app, _| app.active_session_id.clone())
                    .expect("read orch sid");
                let count_orch_user_turns = |sid_opt: &Option<String>| -> usize {
                    let sid = sid_opt.as_deref().expect("live Home session id");
                    runtime_flow
                        .block_on(client_flow.get_session_snapshot(sid, None))
                        .expect("live session snapshot for turn count").turns.len()
                };
                let orch_turns_before = count_orch_user_turns(&orch_sid_900);

                narrow_app
                    .update(cx, |app, cx| {
                        app.handle_project_home_starter_click(&home_starter_cards()[0], cx);
                    })
                    .expect("click starter on 900x640");
                for (theme_label, mode) in [("dark", ThemeMode::Dark), ("light", ThemeMode::Light)] {
                    narrow_app
                        .update(cx, |app, cx| {
                            app.set_theme_mode(mode, cx);
                        })
                        .expect("set narrow theme undo");
                    settle_and_draw(cx, narrow_any_win).await;
                    let (t, b, sb) = assert_composer_pinned_900x640(
                        &format!("900x640-starter-undo-{theme_label}"),
                        &narrow_probe,
                    );
                    println!(
                        "NARROW_900X640_STARTER_UNDO_{} composer_top={t:.1} composer_bottom={b:.1} send_bottom={sb:.1}",
                        theme_label.to_ascii_uppercase()
                    );
                }
                assert_eq!(
                    count_orch_user_turns(&orch_sid_900),
                    orch_turns_before,
                    "starter tap must not send"
                );

                narrow_app
                    .update(cx, |app, cx| {
                        app.undo_project_home_starter(cx);
                    })
                    .expect("undo starter on 900x640");
                settle_and_draw(cx, narrow_any_win).await;
                let (after_undo_text, _) = read_thread_draft(cx, &narrow_app);
                assert_eq!(after_undo_text, "", "undo must restore empty draft");
                assert_eq!(
                    count_orch_user_turns(&orch_sid_900),
                    orch_turns_before,
                    "undo must keep server sends at 0"
                );

                narrow_app
                    .update(cx, |app, cx| {
                        app.handle_project_home_starter_click(&home_starter_cards()[0], cx);
                        app.thread_pane.update(cx, |pane, cx| {
                            pane.composer.replace_text_in_range(None, " 한글 추가 입력");
                            cx.notify();
                        });
                    })
                    .expect("starter + Korean input");
                settle_and_draw(cx, narrow_any_win).await;
                let (ko_draft, _) = read_thread_draft(cx, &narrow_app);
                let StarterAction::FillDraft { prompt } = home_starter_cards()[0].action else {
                    panic!("writing starter must populate a draft");
                };
                assert_eq!(ko_draft, format!("{prompt} 한글 추가 입력"), "Korean typing must append to, not replace, the selected starter");
                assert_eq!(
                    count_orch_user_turns(&orch_sid_900),
                    orch_turns_before,
                    "editing starter + Korean text must keep sends at 0 before submit"
                );

                narrow_app
                    .update(cx, |app, cx| {
                        app.thread_pane.update(cx, |pane, cx| {
                            pane.trigger_send(cx);
                        });
                    })
                    .expect("single submit starter + Korean");
                wait_for_ui(cx, &narrow_app, "single send turn delta == 1", |_| {
                    count_orch_user_turns(&orch_sid_900) == orch_turns_before + 1
                })
                .await;
                cx.background_executor()
                    .timer(Duration::from_millis(250))
                    .await;
                assert_eq!(
                    count_orch_user_turns(&orch_sid_900),
                    orch_turns_before + 1,
                    "single submit must produce exactly 1 server turn (0 duplicates)"
                );

                wait_for_ui(cx, &narrow_app, "narrow Home idle before /pm ambiguous", |cx| {
                    narrow_app
                        .read_with(cx, |app, cx| {
                            let pane = app.thread_pane.read(cx);
                            !can_interrupt_session(&pane.session_status) && pane.can_send()
                        })
                        .expect("read narrow idle state")
                })
                .await;

                narrow_app
                    .update(cx, |app, cx| {
                        *app.home_project_target_slot
                            .lock()
                            .expect("home_project_target") = None;
                        app.pending_target_suggestion = None;
                        app.home_project_request_state.dismiss();
                        app.sync_pre_send_readiness_slot();
                        app.thread_pane.update(cx, |pane, cx| {
                            pane.composer.clear();
                            pane.pending_attachments.clear();
                            pane.composer
                                .replace_text_in_range(None, "/pm ambiguous-narrow 좁은 화면 배너 검증");
                            pane.trigger_send(cx);
                        });
                    })
                    .expect("trigger ambiguous banner on 900x640");
                wait_for_ui(cx, &narrow_app, "ambiguous banner visible on 900x640", |cx| {
                    narrow_app
                        .read_with(cx, |app, _| {
                            matches!(
                                app.home_project_request_state,
                                HomeProjectRequestUiState::Ambiguous { .. }
                            ) && app.pending_target_suggestion.is_some()
                        })
                        .expect("read narrow ambiguous")
                })
                .await;
                for (theme_label, mode) in [("dark", ThemeMode::Dark), ("light", ThemeMode::Light)] {
                    narrow_app
                        .update(cx, |app, cx| {
                            app.set_theme_mode(mode, cx);
                        })
                        .expect("set narrow theme ambiguous");
                    settle_and_draw(cx, narrow_any_win).await;
                    let (t, b, sb) = assert_composer_pinned_900x640(
                        &format!("900x640-ambiguous-banner-{theme_label}"),
                        &narrow_probe,
                    );
                    println!(
                        "NARROW_900X640_AMBIGUOUS_BANNER_{} composer_top={t:.1} composer_bottom={b:.1} send_bottom={sb:.1}",
                        theme_label.to_ascii_uppercase()
                    );
                }
                assert_eq!(
                    count_orch_user_turns(&orch_sid_900),
                    orch_turns_before + 1,
                    "ambiguous /pm directive must not create extra orchestrator turn"
                );
                narrow_backend.shutdown();
                println!("NARROW_900X640_COMPOSER_AND_AMBIGUOUS_BANNER_VERIFIED");

                ui_tx_flow.try_send(BackendMsg::SelectRoom(room_id.clone())).expect("select room for transport outage");
                wait_for_ui(cx, &app_entity, "live sendable room before outage", |cx| app_entity.read_with(cx, |app,cx| {
                    let pane = app.bots_pane.read(cx);
                    pane.active_room_id() == Some(room_id.as_str()) && !pane.is_input_disabled()
                }).expect("room selection")).await;
                drop(server_guard_exit.lock().expect("server process").take().expect("running server"));
                assert!(runtime_flow.block_on(client_flow.get_room(&room_id)).is_err(), "server must really be offline");
                wait_for_ui(cx, &app_entity, "actual transport closes before queueing", |cx| app_entity.read_with(cx, |app,_| !app.surface_state.connection.connected).expect("offline surface")).await;
                let queued_text = "실제 전송 중단 후 한 번만 도착할 요청";
                set_bots_draft(cx, &app_entity, queued_text, None);
                app_entity.update(cx, |app,cx| app.bots_pane.update(cx, |pane,cx| pane.trigger_submit(cx))).expect("send during actual outage");
                wait_for_ui(cx, &app_entity, "durable offline request", |cx| app_entity.read_with(cx, |app,cx| app.bots_pane.read(cx).pending_room_request(&room_id).is_some()).expect("pending room request")).await;
                let port = client_flow.config().base_url().port().expect("explicit loopback port");
                let (_, restarted) = start_isolated_desk_server(&root_flow, client_flow.config().token(), port);
                *server_guard_exit.lock().expect("server process") = Some(restarted);
                let retry_probe: crate::bots_pane::LayoutProbe = Default::default();
                app_entity.update(cx, |app,cx| app.bots_pane.update(cx, |pane,cx| { pane.layout_probe=Some(retry_probe.clone()); cx.notify(); })).expect("observe actual room retry button");
                wait_for_ui(cx, &app_entity, "online room with persisted request", |cx| app_entity.read_with(cx, |app,cx| {
                    let pane = app.bots_pane.read(cx);
                    app.surface_state.connection.connected && pane.active_room_id() == Some(room_id.as_str()) && pane.pending_room_request(&room_id).is_some()
                }).expect("reconnected room")).await;
                let delivered_count = || runtime_flow.block_on(client_flow.get_room(&room_id)).expect("room after server restart").messages.iter().filter(|m| m.content == queued_text).count();
                assert_eq!(delivered_count(), 0, "reconnect must not send without confirmation");
                settle_and_draw(cx,any_win).await;
                let retry = retry_probe.lock().expect("actual retry button bounds")["room-send-retry"];
                assert!(retry.size.width > px(0.) && retry.size.height > px(0.));
                let focus = app_entity.read_with(cx, |app, cx| app.bots_pane.read(cx).room_retry_focus.clone()).expect("retry button focus");
                any_win.update(cx, |_, window, _| focus.focus(window)).expect("focus visible retry button");
                settle_and_draw(cx, any_win).await;
                any_win.update(cx, |_, window, cx| {
                    assert!(focus.is_focused(window));
                    for _ in 0..2 {
                        window.dispatch_keystroke(gpui::Keystroke::parse("cmd-enter").expect("retry shortcut"), cx);
                    }
                }).expect("activate the visible retry button twice");
                wait_for_ui(cx, &app_entity, "deduplicated retry reaches server", |cx| delivered_count() == 1 && app_entity.read_with(cx, |app,cx| app.bots_pane.read(cx).pending_room_request(&room_id).is_none()).expect("saved request consumed")).await;
                assert_eq!(delivered_count(), 1);
                println!("REAL_ROOM_OUTAGE_RETRY verified: no auto-send; double retry delivered once");
                backend_flow.shutdown();
                if let Ok(mut guard) = server_guard_exit.lock() {
                    drop(guard.take());
                }
                if let Ok(mut guard) = server2_guard_exit.lock() {
                    drop(guard.take());
                }
                if let Ok(mut guard) = tmp_guard_exit.lock() {
                    drop(guard.take());
                }
                println!(
                    "project_home_owner_transitions_real_server_journey: PASSED l2_late_attach=true home_bot_home=true same_project_ab=true s1_archive_bypass=true bots_panel_bypasses=true handoff_preserved=true bot_room_bot_roundtrip=true inflight_send_next_draft_reconnect=true cross_server_isolation=true remove_bot_and_none_owner=true reset_composer_drafts=true starter_protection_undo=true pre_send_readiness_block=true ambiguous_proposal_confirm=true"
                );
                std::process::exit(0);
            })
            .detach();
        });
}

fn connect_like_production(backend: &BackendController, client: DeskClient) {
    backend.connect_client_with_mode(
        client,
        ConnectionMode::Local {
            is_standalone: true,
            identity: None,
        },
    );
    let _ = backend.ui_tx.try_send(BackendMsg::ServerReady {
        generation: backend.connection_generation(),
        auto_discovered: false,
        connection_mode: ConnectionMode::Local {
            is_standalone: true,
            identity: None,
        },
        initial_host_mode: Some(HostMode::Normal),
    });
}
