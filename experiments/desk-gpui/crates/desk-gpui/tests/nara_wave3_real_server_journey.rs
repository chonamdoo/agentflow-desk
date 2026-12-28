use std::io::{BufRead, BufReader};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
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
use crate::{DeskApp, build_app_keybindings, platform_titlebar_options};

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
    let (home, lock_dir, data_dir) = (root.join("home"), root.join("lock"), root.join("data"));
    for dir in [&home, &lock_dir, &data_dir] {
        std::fs::create_dir_all(dir).expect("mkdir");
    }
    let token = format!("gpui-nara-w3-token-{nanos}");
    let mut child = Command::new(crate::test_server_bin::af_desk_server_bin())
        .env("HOME", &home)
        .env("AFDESK_HOME", &home)
        .env("AFDESK_TEST", "1")
        .env("AFDESK_DISABLE_LIVE_MODEL_DISCOVERY", "1")
        .env("AFDESK_TOKEN", &token)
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
    let started = Instant::now();
    loop {
        let met = app
            .read_with(cx, |app, _| pred(app))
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
                        Some(ActiveRightPanel::DiffOrBrowser)
                    );

                    app.sync_nara_fold(960.0, 375.0, cx);
                    assert_eq!(app.nara_fold.tier(), NaraDesktopTier::Narrow);
                    assert_eq!(
                        app.nara_fold.saved_right_panel(),
                        Some(ActiveRightPanel::DiffOrBrowser)
                    );

                    app.sync_nara_fold(1440.0, 375.0, cx);
                    assert_eq!(app.nara_fold.tier(), NaraDesktopTier::Narrow);
                    assert!(!app.right_panel.diff_open);

                    app.sync_nara_fold(1440.0, 900.0, cx);
                    assert_eq!(app.nara_fold.tier(), NaraDesktopTier::Wide);
                    assert!(app.right_panel.diff_open);
                    assert_eq!(app.nara_fold.saved_right_panel(), None);
                })
                .expect("verify 3->2->1 fold restore");

                app.update(cx, |app, cx| {
                    app.thread_pane.update(cx, |pane, cx| {
                        pane.session_id = Some("sess-w3".to_string());
                        pane.set_items(
                            "sess-w3".to_string(),
                            vec![sample_a2ui_express_item("sess-w3", "msg-w3")],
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
                        pane.question_dock
                            .mark_a2ui_submitted("msg-w3", "msg-w3:a2ui:0");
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

                cx.update_window(window, |_, window, cx| {
                    window.draw(cx).clear();
                })
                .expect("draw window");

                drop(server_slot.lock().ok().and_then(|mut slot| slot.take()));
                println!("PASS nara_wave3_real_server_journey");
                std::process::exit(0);
            })
            .detach();
        });
}
