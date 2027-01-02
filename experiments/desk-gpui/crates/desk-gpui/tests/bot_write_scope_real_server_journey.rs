use std::collections::BTreeMap;
use std::io::{BufRead, BufReader};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use desk_protocol::{
    BotDirectWriteScope, BotSummary, BotWriteScopeReason, ConnectionState, CreateBotRequest,
    DeskClient, DeskConfig, DiffScope, HostMode, InboxItem, Snapshot, StartSessionOutcome,
    StartSessionRequest,
};
use gpui::{
    AnyWindowHandle, App, AppContext, Application, Bounds, Context, Entity, IntoElement,
    ParentElement, Pixels, Render, Styled, Window, WindowBounds, WindowOptions, div, point, px,
    size,
};
use serde_json::Value;

use crate::bots_pane::{
    BotListItemView, BotWriteMode, BotsInspectorTab, BotsPane, BotsPaneCallbacks, LayoutProbe,
    WRITE_SCOPE_NOTICE_REPO_TREE, WRITE_SCOPE_NOTICE_UNAVAILABLE,
    WRITE_SCOPE_NOTICE_UNAVAILABLE_REPO_TREE, effective_write_scope_line,
};
use crate::theme::ThemeMode;

const TEST_TOKEN: &str = "gpui-write-scope-token-0123456789abcdef0123456789abcdef0123";
const VIEWPORT_W: f32 = 960.0;
const VIEWPORT_H: f32 = 760.0;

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

struct JourneyRoot {
    pane: Entity<BotsPane>,
}

impl Render for JourneyRoot {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .w(px(VIEWPORT_W))
            .h(px(VIEWPORT_H))
            .overflow_hidden()
            .flex()
            .flex_col()
            .child(self.pane.clone())
    }
}

fn start_hermetic_server(root: &Path) -> (String, ChildGuard) {
    let data_dir = root.join("data");
    let lock_dir = root.join("lock");
    let home_dir = root.join("home");
    let xdg_state = root.join("xdg-state");
    let trap_bin = root.join("trap-bin");
    for dir in [&data_dir, &lock_dir, &home_dir, &xdg_state, &trap_bin] {
        std::fs::create_dir_all(dir).expect("mkdir");
    }
    let token_path = root.join("token.txt");
    std::fs::write(&token_path, format!("{TEST_TOKEN}\n")).expect("write token");
    std::fs::set_permissions(&token_path, std::fs::Permissions::from_mode(0o600))
        .expect("chmod token");
    for name in ["claude", "codex", "agy"] {
        let trap = trap_bin.join(name);
        std::fs::write(
            &trap,
            format!(
                "#!/bin/sh\n: > '{}'\nexit 1\n",
                root.join(format!("escape-{name}")).display()
            ),
        )
        .expect("write trap");
        std::fs::set_permissions(&trap, std::fs::Permissions::from_mode(0o755))
            .expect("chmod trap");
    }
    let migrations_dir = crate::test_server_bin::migrations_dir();
    assert!(migrations_dir.is_dir(), "missing migrations dir");
    let mut child = Command::new(crate::test_server_bin::af_desk_server_bin())
        .env("HOME", &home_dir)
        .env("PATH", &trap_bin)
        .env("AFDESK_DISABLE_LIVE_MODEL_DISCOVERY", "1")
        .env("XDG_STATE_HOME", &xdg_state)
        .env("AFDESK_MIGRATIONS_DIR", &migrations_dir)
        .env_remove("AF_BIN")
        .env_remove("AFDESK_B_OFF")
        .env_remove("AGY_HOME")
        .env_remove("AGENT_FLOW_STATE_ROOT")
        .args([
            "--host",
            "127.0.0.1",
            "--port",
            "0",
            "--token-file",
            token_path.to_str().expect("utf8 token"),
            "--lock-home",
            lock_dir.to_str().expect("utf8 lock"),
            "--data-dir",
            data_dir.to_str().expect("utf8 data"),
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn af-desk-server");
    let stdout = child.stdout.take().expect("stdout");
    let mut reader = BufReader::new(stdout);
    let mut line = String::new();
    let n = reader.read_line(&mut line).expect("ready line");
    assert!(n > 0, "server exited before ready");
    let ready: Value = serde_json::from_str(line.trim()).expect("parse ready json");
    let port = ready["port"].as_u64().expect("ready port");
    std::thread::spawn(move || {
        let mut sink = Vec::new();
        let _ = std::io::Read::read_to_end(&mut reader, &mut sink);
    });
    (format!("http://127.0.0.1:{port}"), ChildGuard(Some(child)))
}

fn raw_post(base_url: &str, path: &str, body: &Value) {
    use std::io::{Read, Write};
    let addr = base_url.trim_start_matches("http://");
    let payload = body.to_string();
    let mut stream = std::net::TcpStream::connect(addr).expect("connect");
    write!(
        stream,
        "POST {path} HTTP/1.1\r\nHost: {addr}\r\nAuthorization: Bearer {TEST_TOKEN}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{payload}",
        payload.len()
    )
    .expect("send request");
    let mut response = String::new();
    stream.read_to_string(&mut response).expect("read response");
    assert!(
        response.starts_with("HTTP/1.1 201"),
        "POST {path} must create: {response}"
    );
}

fn create_request(slug: &str, harness: &str) -> CreateBotRequest {
    CreateBotRequest {
        slug: slug.to_string(),
        display_name: slug.to_string(),
        kind: "worker".to_string(),
        role: "engineer".to_string(),
        autonomy_level: 1,
        write_mode: Some("read_only".to_string()),
        agent_harness: Some(harness.to_string()),
        ..Default::default()
    }
}

fn draw_permissions(
    any_win: AnyWindowHandle,
    pane: &Entity<BotsPane>,
    probe: &LayoutProbe,
    bot_id: &str,
    cx: &mut App,
) -> BTreeMap<&'static str, Bounds<Pixels>> {
    probe.lock().expect("clear probe").clear();
    let _ = any_win.update(cx, |_, window, cx| {
        pane.update(cx, |p, cx| {
            p.select_bot_external(bot_id.to_string(), cx);
            p.inspector_open = true;
            p.inspector_tab = BotsInspectorTab::Permissions;
        });
        window.draw(cx).clear();
        window.draw(cx).clear();
    });
    probe.lock().expect("read probe").clone()
}

pub(crate) fn test_callbacks() -> BotsPaneCallbacks {
    BotsPaneCallbacks {
        on_run_prompt: Arc::new(|_, _| {}),
        on_toggle_state: Arc::new(|_, _| {}),
        on_set_approval_mode: Arc::new(|_, _, _| {}),
        on_toggle_estop: Arc::new(|_| {}),
        on_refresh: Arc::new(|| {}),
        on_resync_bot: Arc::new(|_| {}),
        on_open_web_bots: Arc::new(|| {}),
        on_open_confirm: Arc::new(|| {}),
        on_open_new_session: Arc::new(|| {}),
        on_submit_genui: Arc::new(|_, _, _| {}),
        on_set_browser_capabilities: Arc::new(|_, _, _| {}),
        on_resolve_browser_wall: Arc::new(|_, _, _| {}),
        on_open_routine_modal: Arc::new(|_, _| {}),
        on_delete_routine: Arc::new(|_, _| {}),
        on_dry_run_routine: Arc::new(|_, _| {}),
        on_open_workflow_modal: Arc::new(|_, _| {}),
        on_dry_run_workflow: Arc::new(|_, _| {}),
        on_run_workflow: Arc::new(|_, _| {}),
        on_delete_workflow: Arc::new(|_, _| {}),
        on_inspect_workflow_run: Arc::new(|_| {}),
        on_cancel_workflow_run: Arc::new(|_, _| {}),
        on_complete_workflow_handoff: Arc::new(|_, _, _, _| {}),
        on_load_workflow_trial_tools: Arc::new(|_| {}),
        on_create_workflow_trial: Arc::new(|_, _, _| {}),
        on_confirm_workflow_trial: Arc::new(|_, _, _, _| {}),
        on_cancel_workflow_trial: Arc::new(|_, _, _| {}),
        on_adopt_workflow_trial: Arc::new(|_, _, _, _| {}),
        on_delete_workflow_trial: Arc::new(|_, _, _| {}),
        on_upsert_binding: Arc::new(|_, _, _, _| {}),
        on_delete_binding: Arc::new(|_, _| {}),
        on_approve_send_preview: Arc::new(|_| {}),
        on_decide_bot_approval: Arc::new(|_, _| {}),
        on_deny_bot_approval: Arc::new(|_| {}),
        on_update_execution_mode: Arc::new(|_, _| {}),
        on_edit_bot_instructions: Arc::new(|_, _| {}),
        on_update_bot_avatar: Arc::new(|_, _| {}),
        on_update_bot_model: Arc::new(|_, _, _| {}),
        on_delete_bot: Arc::new(|_| {}),
        on_open_connections: Arc::new(|| {}),
        on_approve_qa_request: Arc::new(|_, _| {}),
        on_discard_qa_request: Arc::new(|_| {}),
        on_rerun_qa_job: Arc::new(|_, _| {}),
        on_open_task_qa: Arc::new(|_| {}),
        on_send_room_message: Arc::new(|_, _, _| {}),
        on_advance_room: Arc::new(|_, _| {}),
        on_halt_room: Arc::new(|_| {}),
        on_update_room: Arc::new(|_, _, _| {}),
        on_archive_room: Arc::new(|_| {}),
        on_open_image_preview: Arc::new(|_, _| {}),
        on_open_loopback_url: Arc::new(|_| {}),
    }
}

fn verify_pane_crate_snapshots_from_server(
    snapshot: &Snapshot,
    bots: &[BotSummary],
    inbox: &[InboxItem],
    bots_estop: bool,
    created_session_id: &str,
    ro_ids: (&str, &str),
    repo_ids: (&str, &str),
) {
    let (claude_ro_id, agy_ro_id) = ro_ids;
    let (claude_repo_id, agy_repo_id) = repo_ids;
    let chat = desk_pane_chat::ChatSnapshot::from_protocol(
        ConnectionState::Open,
        snapshot,
        Some(created_session_id),
    );
    assert_eq!(chat.connection, ConnectionState::Open);
    assert_eq!(chat.session_count, 1);
    assert_eq!(chat.active_session_id.as_deref(), Some(created_session_id));
    assert_eq!(
        desk_pane_chat::chat_status_tone(&chat),
        desk_ui_kit::theme::StatusTone::Idle
    );
    assert!(desk_pane_chat::chat_surface_metrics().max_reading_width > px(0.0));
    assert_eq!(
        desk_pane_chat::chat_palette(ThemeMode::Dark).mode,
        ThemeMode::Dark
    );

    let claude_ro_snap = desk_pane_bots::BotsSnapshot::from_protocol(bots, &[], Some(claude_ro_id));
    assert_eq!(claude_ro_snap.bot_count, 4);
    assert_eq!(claude_ro_snap.active_bot_id.as_deref(), Some(claude_ro_id));
    assert_eq!(claude_ro_snap.running_count, 0);
    assert_eq!(claude_ro_snap.pending_approval_count, 0);
    assert_eq!(
        claude_ro_snap.write_scope,
        Some(BotDirectWriteScope::ReadOnly {
            reason: BotWriteScopeReason::AsConfigured,
        })
    );
    assert_eq!(
        desk_pane_bots::bots_status_tone(&claude_ro_snap),
        desk_ui_kit::theme::StatusTone::Idle
    );

    let claude_repo_snap =
        desk_pane_bots::BotsSnapshot::from_protocol(bots, &[], Some(claude_repo_id));
    assert_eq!(
        claude_repo_snap.write_scope,
        Some(BotDirectWriteScope::ReadOnly {
            reason: BotWriteScopeReason::RepoTree,
        })
    );

    let agy_ro_snap = desk_pane_bots::BotsSnapshot::from_protocol(bots, &[], Some(agy_ro_id));
    assert!(matches!(
        agy_ro_snap.write_scope,
        Some(BotDirectWriteScope::Unavailable {
            reason: BotWriteScopeReason::AsConfigured,
            ..
        })
    ));

    let agy_repo_snap = desk_pane_bots::BotsSnapshot::from_protocol(bots, &[], Some(agy_repo_id));
    assert!(matches!(
        agy_repo_snap.write_scope,
        Some(BotDirectWriteScope::Unavailable {
            reason: BotWriteScopeReason::RepoTree,
            ..
        })
    ));

    let bots_metrics = desk_pane_bots::bots_surface_metrics();
    assert!(bots_metrics.avatar_md >= bots_metrics.avatar_sm);
    assert_eq!(
        desk_pane_bots::bots_palette(ThemeMode::Light).mode,
        ThemeMode::Light
    );

    let ops = desk_pane_ops::OpsSnapshot::from_protocol(DiffScope::Uncommitted, inbox, bots_estop);
    assert_eq!(ops.open_inbox_count, 0);
    assert_eq!(ops.incident_count, 0);
    assert!(ops.healthy);
    assert_eq!(
        desk_pane_ops::ops_status_tone(&ops),
        desk_ui_kit::theme::StatusTone::Done
    );
    assert!(desk_pane_ops::ops_surface_metrics().hairline > px(0.0));
    assert_eq!(
        desk_pane_ops::ops_palette(ThemeMode::Dark).mode,
        ThemeMode::Dark
    );
}

pub fn run() {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let root = std::env::temp_dir().join(format!(
        "af-gpui-write-scope-{}-{nanos}",
        std::process::id()
    ));
    std::fs::create_dir_all(&root).expect("root");
    let tmp_guard = std::cell::RefCell::new(Some(TempDirGuard(root.clone())));
    let (base_url, server_guard) = start_hermetic_server(&root);
    let server_guard_slot = std::cell::RefCell::new(Some(server_guard));

    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("tokio rt");
    let repo_dir = root.join("repo-project");
    std::fs::create_dir_all(repo_dir.join(".git/objects")).expect("repo dir");
    raw_post(
        &base_url,
        "/api/projects",
        &serde_json::json!({
            "id": "proj-scope-repo",
            "name": "proj-scope-repo",
            "path": repo_dir.display().to_string()
        }),
    );
    for (bot_id, harness) in [("scope-claude-repo", "claude"), ("scope-agy-repo", "agy")] {
        raw_post(
            &base_url,
            "/api/bots",
            &serde_json::json!({
                "botId": bot_id,
                "slug": bot_id,
                "displayName": bot_id,
                "role": "engineer",
                "agentHarness": harness,
                "model": "offline-model",
                "writeMode": "workspace_write",
                "projectId": "proj-scope-repo"
            }),
        );
    }
    let (claude_ro, agy_ro, claude_repo, agy_repo) = rt.block_on(async {
        let client = DeskClient::new(DeskConfig::new(base_url.clone(), TEST_TOKEN).expect("cfg"))
            .expect("client");
        let claude = client
            .create_bot(&create_request("scope-claude-ro", "claude"))
            .await
            .expect("create claude bot");
        let agy = client
            .create_bot(&create_request("scope-agy-ro", "agy"))
            .await
            .expect("create agy bot");
        let created_session_id = match client
            .start_session(&StartSessionRequest {
                project_id: Some("proj-scope-repo".to_string()),
                provider: Some("claude".to_string()),
                title: Some("6-crate boundary session".to_string()),
                text: None,
                ..Default::default()
            })
            .await
            .expect("start_session")
        {
            StartSessionOutcome::Started { session_id, .. }
            | StartSessionOutcome::Queued { session_id, .. } => session_id,
            other => panic!("expected created session, got {other:?}"),
        };
        let listed = client.list_bots().await.expect("list_bots");
        let bots_status = client.get_bots_status().await.expect("get_bots_status");
        let snapshot = client.get_snapshot().await.expect("get_snapshot");
        let inbox = client.list_inbox().await.expect("list_inbox");
        let pick = |id: &str| {
            listed
                .iter()
                .find(|b| b.bot_id == id)
                .cloned()
                .unwrap_or_else(|| panic!("{id} missing from list"))
        };
        let claude_ro = pick(&claude.bot_id);
        let agy_ro = pick(&agy.bot_id);
        let claude_repo = pick("scope-claude-repo");
        let agy_repo = pick("scope-agy-repo");
        verify_pane_crate_snapshots_from_server(
            &snapshot,
            &listed,
            &inbox,
            bots_status.legacy_stop_active(),
            &created_session_id,
            (&claude_ro.bot_id, &agy_ro.bot_id),
            (&claude_repo.bot_id, &agy_repo.bot_id),
        );
        (claude_ro, agy_ro, claude_repo, agy_repo)
    });
    assert_eq!(claude_ro.write_mode, agy_ro.write_mode);

    let slot = std::cell::RefCell::new(Some((claude_ro, agy_ro, claude_repo, agy_repo)));
    let root_for_run = root.clone();

    Application::new().run(move |cx: &mut App| {
        let (claude_ro, agy_ro, claude_repo, agy_repo) =
            slot.borrow_mut().take().expect("bots slot");
        let claude_id = claude_ro.bot_id.clone();
        let agy_id = agy_ro.bot_id.clone();
        let claude_repo_id = claude_repo.bot_id.clone();
        let agy_repo_id = agy_repo.bot_id.clone();
        let claude_view = BotListItemView::from_summary(claude_ro);
        let agy_view = BotListItemView::from_summary(agy_ro);
        let claude_repo_view = BotListItemView::from_summary(claude_repo);
        let agy_repo_view = BotListItemView::from_summary(agy_repo);
        let views = vec![
            claude_view.clone(),
            agy_view.clone(),
            claude_repo_view.clone(),
            agy_repo_view.clone(),
        ];
        let probe: LayoutProbe = Arc::new(Mutex::new(BTreeMap::new()));
        let pane_probe = Arc::clone(&probe);
        let first_id = claude_id.clone();
        let pane = cx.new(|cx| {
            let mut p = BotsPane::new(cx, test_callbacks());
            p.set_theme(ThemeMode::Dark, cx);
            p.set_cloud_context(None, HostMode::Normal, true, cx);
            p.layout_probe = Some(pane_probe);
            p.set_bots(views, Some(first_id), cx);
            p
        });
        let win_bounds = Bounds::new(
            point(px(0.0), px(0.0)),
            size(px(VIEWPORT_W), px(VIEWPORT_H)),
        );
        let pane_win = pane.clone();
        let opened = cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(win_bounds)),
                show: false,
                focus: false,
                ..Default::default()
            },
            move |_, cx| cx.new(|_| JourneyRoot { pane: pane_win }),
        );
        let root_handle = match opened {
            Ok(handle) => handle,
            Err(err) => {
                eprintln!("FAIL: failed to open GPUI window: {err}");
                if let Some(mut sg) = server_guard_slot.borrow_mut().take() {
                    sg.shutdown();
                }
                drop(tmp_guard.borrow_mut().take());
                std::process::exit(1);
            }
        };
        let any_win: AnyWindowHandle = root_handle.into();

        let mut failures: Vec<String> = Vec::new();
        let claude_probe = draw_permissions(any_win, &pane, &probe, &claude_id, cx);
        let agy_probe = draw_permissions(any_win, &pane, &probe, &agy_id, cx);
        let claude_repo_probe = draw_permissions(any_win, &pane, &probe, &claude_repo_id, cx);
        let agy_repo_probe = draw_permissions(any_win, &pane, &probe, &agy_repo_id, cx);

        let notice_of = |view: &BotListItemView| {
            effective_write_scope_line(
                BotWriteMode::from_wire(view.write_mode.as_deref()),
                view.effective_write_scope.as_ref(),
            )
            .and_then(|line| line.notice)
        };
        if notice_of(&claude_view).is_some() {
            failures.push(format!(
                "claude read-only bot decoded a notice: {:?}",
                claude_view.effective_write_scope
            ));
        }
        if notice_of(&agy_view) != Some(WRITE_SCOPE_NOTICE_UNAVAILABLE) {
            failures.push(format!(
                "agy read-only bot must decode the unavailable notice, got {:?} from {:?}",
                notice_of(&agy_view),
                agy_view.effective_write_scope
            ));
        }

        if !claude_probe.contains_key("bots-write-scope-effective") {
            failures.push(format!(
                "claude bot must render the effective row: {claude_probe:?}"
            ));
        }
        if claude_probe.contains_key("bots-write-scope-notice") {
            failures.push(format!(
                "claude read-only bot must render no notice: {claude_probe:?}"
            ));
        }
        if !agy_probe.contains_key("bots-write-scope-effective") {
            failures.push(format!(
                "agy bot must render the effective row: {agy_probe:?}"
            ));
        }
        match (
            agy_probe.get("bots-write-scope-notice").copied(),
            agy_probe.get("bots-write-mode-seg").copied(),
        ) {
            (Some(notice), Some(seg)) => {
                let (nx, nw) = (f32::from(notice.origin.x), f32::from(notice.size.width));
                let (sx, sw) = (f32::from(seg.origin.x), f32::from(seg.size.width));
                if f32::from(notice.size.height) <= 1.0 || nw <= 1.0 {
                    failures.push(format!("agy notice collapsed: {notice:?}"));
                }
                if nx < sx - 1.5 || nx + nw > sx + sw + 1.5 {
                    failures.push(format!(
                        "agy notice {notice:?} sits outside the card content {seg:?}"
                    ));
                }
            }
            other => failures.push(format!(
                "agy bot must render the notice and card: {other:?}"
            )),
        }

        for (label, view, probe_map, expected) in [
            (
                "claude repo-bound write bot",
                &claude_repo_view,
                &claude_repo_probe,
                WRITE_SCOPE_NOTICE_REPO_TREE,
            ),
            (
                "agy repo-bound write bot",
                &agy_repo_view,
                &agy_repo_probe,
                WRITE_SCOPE_NOTICE_UNAVAILABLE_REPO_TREE,
            ),
        ] {
            if notice_of(view) != Some(expected) {
                failures.push(format!(
                    "{label} must decode the repo-tree notice, got {:?} from {:?}",
                    notice_of(view),
                    view.effective_write_scope
                ));
            }
            match (
                probe_map.get("bots-write-scope-notice").copied(),
                probe_map.get("bots-write-mode-seg").copied(),
            ) {
                (Some(notice), Some(seg)) => {
                    let (nx, nw) = (f32::from(notice.origin.x), f32::from(notice.size.width));
                    let (sx, sw) = (f32::from(seg.origin.x), f32::from(seg.size.width));
                    if f32::from(notice.size.height) <= 1.0 || nw <= 1.0 {
                        failures.push(format!("{label} notice collapsed: {notice:?}"));
                    }
                    if nx < sx - 1.5 || nx + nw > sx + sw + 1.5 {
                        failures.push(format!(
                            "{label} notice {notice:?} sits outside the card content {seg:?}"
                        ));
                    }
                }
                other => failures.push(format!(
                    "{label} must render the notice and card: {other:?}"
                )),
            }
        }

        for name in ["claude", "codex", "agy"] {
            if root_for_run.join(format!("escape-{name}")).exists() {
                failures.push(format!("{name} provider CLI ran from the isolated PATH"));
            }
        }

        if let Some(mut sg) = server_guard_slot.borrow_mut().take() {
            sg.shutdown();
        }
        drop(tmp_guard.borrow_mut().take());
        if failures.is_empty() {
            println!("BOT_WRITE_SCOPE_GPUI_REAL_SERVER_PASS");
            std::process::exit(0);
        }
        for failure in &failures {
            eprintln!("FAIL: {failure}");
        }
        std::process::exit(1);
    });
}
