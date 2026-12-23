use std::fs;
use std::io::Write;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use desk_protocol::{DeskClient, DeskConfig, HostMode};
use gpui::{
    AnyWindowHandle, AppContext, AsyncApp, Bounds, Entity, EntityInputHandler, Keystroke, Point,
    WindowBounds, WindowOptions, px, size,
};
use serde_json::{Value, json};
use tokio::runtime::Runtime;

use super::c58_context_compaction_real_server_journey::{
    Journey, http_json, init_git_repo, make_temp_dir, seed_settings_with_fake_claude,
    start_isolated_server, wait_for, write_fake_c58_cli,
};
use crate::backend::{BackendController, BackendMsg, ConnectionMode};
use crate::bench::BenchTracker;
use crate::cli::Args;
use crate::icons::DeskAssets;
use crate::{
    CenterMode, DeskApp, PendingDeleteConfirm, build_app_keybindings, platform_titlebar_options,
};

pub(crate) const TOKEN: &str = "last-conversation-journey-token-0123456789";
pub(crate) const WAIT: Duration = Duration::from_secs(15);

fn created_id(status: u16, body: &Value, kind: &str) -> String {
    assert!(
        matches!(status, 200 | 201),
        "create {kind}: {status} {body}"
    );
    body[format!("{kind}Id")]
        .as_str()
        .or_else(|| body[kind]["id"].as_str())
        .or_else(|| body["id"].as_str())
        .unwrap_or_else(|| panic!("{kind} id: {body}"))
        .to_string()
}

fn create_project(base_url: &str, root: &Path, name: &str) -> String {
    let repo = root.join(name);
    init_git_repo(&repo);
    let body = json!({"name": name, "path": repo.display().to_string()});
    let (status, body) = http_json(base_url, "POST", "/api/projects", Some(TOKEN), Some(&body));
    created_id(status, &body, "project")
}

pub(crate) fn create_session(
    base_url: &str,
    root: &Path,
    project: (&str, &str),
    title: &str,
) -> String {
    std::thread::sleep(Duration::from_millis(20));
    let body = json!({
        "projectId": project.0,
        "provider": "claude",
        "model": "claude-sonnet-4-6",
        "role": "worker",
        "title": title,
        "cwd": root.join(project.1).display().to_string(),
    });
    let (status, body) = http_json(base_url, "POST", "/api/sessions", Some(TOKEN), Some(&body));
    created_id(status, &body, "session")
}

fn open_window(
    cx: &mut AsyncApp,
    runtime: &Arc<Runtime>,
    session_id: Option<&str>,
) -> (AnyWindowHandle, Entity<DeskApp>, Arc<BackendController>) {
    let (ui_tx, ui_rx) = async_channel::unbounded();
    let backend = Arc::new(BackendController::new(Arc::clone(runtime), ui_tx));
    let bench = Arc::new(Mutex::new(BenchTracker::start_from(
        Instant::now(),
        None,
        None,
    )));
    let mut args = <Args as clap::Parser>::parse_from(["desk-gpui"]);
    args.session_id = session_id.map(str::to_string);
    let slot: Arc<Mutex<Option<Entity<DeskApp>>>> = Arc::default();
    let slot_init = Arc::clone(&slot);
    let backend_win = Arc::clone(&backend);
    let bounds = Bounds::new(
        Point::new(px(-20000.0), px(-20000.0)),
        size(px(1440.0), px(900.0)),
    );
    let window = cx
        .open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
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
                        backend_win,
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
                *slot_init.lock().expect("slot") = Some(entity.clone());
                entity
            },
        )
        .expect("open window");
    let app = slot.lock().expect("slot").take().expect("app");
    app.read_with(cx, |app, _| {
        assert!(
            app.start_conversation.opening && app.center_mode == CenterMode::WorkspaceEmpty,
            "the app must not start on Home"
        );
    })
    .expect("read first frame");
    (window.into(), app, backend)
}

pub(crate) async fn open_app(
    cx: &mut AsyncApp,
    runtime: &Arc<Runtime>,
    base_url: &str,
    session_id: Option<&str>,
) -> (AnyWindowHandle, Entity<DeskApp>) {
    let client =
        DeskClient::new(DeskConfig::new(base_url, TOKEN).expect("config")).expect("client");
    let (window, app, backend) = open_window(cx, runtime, session_id);
    backend.connect_client(client);
    wait_for(cx, "startup conversation decided", WAIT, |cx| {
        app.read_with(cx, |app, _| !app.start_conversation.opening)
            .unwrap_or(false)
    })
    .await;
    (window, app)
}

pub(crate) fn close(cx: &mut AsyncApp, window: AnyWindowHandle) {
    window
        .update(cx, |_, window, _| window.remove_window())
        .expect("close window");
}

fn assert_viewing(cx: &mut AsyncApp, app: &Entity<DeskApp>, project: &str, session: Option<&str>) {
    app.read_with(cx, |app, _| {
        assert_eq!(app.center_mode, CenterMode::Project);
        assert_eq!(app.active_project_id.as_deref(), Some(project));
        assert_eq!(app.active_session_id.as_deref(), session);
        assert_eq!(app.new_task_draft_mode, session.is_none());
    })
    .expect("read opened conversation");
}

fn open_late(
    cx: &mut AsyncApp,
    app: &Entity<DeskApp>,
    look: impl FnOnce(&mut DeskApp, &mut gpui::Context<DeskApp>),
) -> CenterMode {
    app.update(cx, |app, cx| {
        look(app, cx);
        app.pending_thread_focus = false;
        app.start_conversation.opening = true;
        app.open_startup_conversation(true, cx);
        assert!(
            !app.start_conversation.opening && !app.pending_thread_focus,
            "a conversation that opens late must not take the cursor"
        );
        app.center_mode
    })
    .expect("open the first conversation late")
}

fn archive_then_open_last(cx: &mut AsyncApp, app: &Entity<DeskApp>, project: &str, session: &str) {
    app.update(cx, |app, cx| {
        app.pending_delete_confirm = Some(PendingDeleteConfirm::Task {
            project_id: project.to_string(),
            session_id: session.to_string(),
            task_title: session.to_string(),
        });
        app.confirm_pending_delete(cx);
        app.open_last_conversation(cx);
    })
    .expect("archive a conversation and open the last one at once");
}

pub(crate) fn press(cx: &mut AsyncApp, window: AnyWindowHandle, key: &str) {
    let key = Keystroke::parse(key).expect("keystroke");
    window
        .update(cx, |_, window, cx| {
            window.draw(cx).clear();
            window.dispatch_keystroke(key, cx);
            window.draw(cx).clear();
        })
        .expect("press key");
}

async fn verify(cx: &mut AsyncApp, runtime: &Arc<Runtime>, base_url: &str, root: &Path) {
    let (window, app, _backend) = open_window(cx, runtime, None);
    press(cx, window, "secondary-,");
    let shortcut_worked = app
        .read_with(cx, |app, _| app.center_mode == CenterMode::Settings)
        .expect("read the shortcut result");
    if !shortcut_worked {
        eprintln!("LOST a shortcut on the first screen");
    }
    close(cx, window);

    let (window, app) = open_app(cx, runtime, base_url, None).await;
    app.update(cx, |app, cx| {
        assert_eq!(app.center_mode, CenterMode::WorkspaceEmpty);
        assert!(app.projects.is_empty());
        assert!(app.begin_new_project_task(None, None, cx));
        assert_eq!(app.center_mode, CenterMode::Home);
        assert_eq!(app.active_project_id, None);
        assert!(app.new_task_draft_mode && !app.show_add_project_modal);
    })
    .expect("start a task without a project");
    close(cx, window);
    eprintln!("LAST_CONVERSATION_NO_PROJECT_VERIFIED");

    let alpha = create_project(base_url, root, "alpha");
    let (window, app) = open_app(cx, runtime, base_url, None).await;
    assert_viewing(cx, &app, &alpha, None);
    close(cx, window);
    eprintln!("LAST_CONVERSATION_NEW_DRAFT_VERIFIED");

    let beta = create_project(base_url, root, "beta");
    let older = create_session(base_url, root, (&alpha, "alpha"), "예전 대화");
    let latest = create_session(base_url, root, (&beta, "beta"), "마지막 대화");
    let archived = create_session(base_url, root, (&alpha, "alpha"), "보관한 대화");
    let (status, body) = http_json(
        base_url,
        "POST",
        &format!("/api/sessions/{archived}/archive"),
        Some(TOKEN),
        Some(&json!({})),
    );
    assert_eq!(status, 200, "archive: {body}");
    let (window, app) = open_app(cx, runtime, base_url, None).await;
    assert_viewing(cx, &app, &beta, Some(&latest));
    eprintln!("LAST_CONVERSATION_LATEST_VERIFIED");
    window
        .update(cx, |_, window, cx| {
            window.draw(cx).clear();
            assert!(
                window.focused(cx).is_some(),
                "a conversation that opens on time takes the cursor"
            );
        })
        .expect("draw the opened conversation");
    let mode = open_late(cx, &app, |app, _| {
        app.center_mode = CenterMode::WorkspaceEmpty;
        app.show_global_search_modal = true;
    });
    assert_eq!(mode, CenterMode::Project);
    app.update(cx, |app, _| app.show_global_search_modal = false)
        .expect("close the search");
    assert_viewing(cx, &app, &beta, Some(&latest));
    eprintln!("LAST_CONVERSATION_KEEPS_THE_CURSOR_VERIFIED");

    press(cx, window, "secondary-shift-p");
    let picker = app
        .read_with(cx, |app, cx| {
            assert!(app.show_global_search_modal, "the project picker must open");
            assert_eq!(app.center_mode, CenterMode::Project);
            assert_eq!(
                app.global_search_modal.read(cx).directory_count(),
                Some(2),
                "only projects are listed outside Home"
            );
            app.global_search_modal.clone()
        })
        .expect("read project picker");
    window
        .update(cx, |_, window, cx| {
            picker.update(cx, |modal, cx| {
                modal.replace_text_in_range(None, "alpha", window, cx);
            });
        })
        .expect("filter projects");
    press(cx, window, "enter");
    wait_for(cx, "picked project", WAIT, |cx| {
        app.read_with(cx, |app, _| {
            app.active_project_id.as_deref() == Some(&alpha)
        })
        .unwrap_or(false)
    })
    .await;
    assert_viewing(cx, &app, &alpha, Some(&older));
    close(cx, window);
    eprintln!("LAST_CONVERSATION_PROJECT_PICKER_SHORTCUT_VERIFIED");

    let (window, app) = open_app(cx, runtime, base_url, Some(&older)).await;
    assert_viewing(cx, &app, &alpha, Some(&older));
    close(cx, window);
    eprintln!("LAST_CONVERSATION_REQUESTED_SESSION_VERIFIED");

    let (window, app) = open_app(cx, runtime, base_url, None).await;
    assert_viewing(cx, &app, &beta, Some(&latest));
    archive_then_open_last(cx, &app, &beta, &latest);
    assert_viewing(cx, &app, &alpha, Some(&older));
    eprintln!("LAST_CONVERSATION_AFTER_ARCHIVE_VERIFIED");

    archive_then_open_last(cx, &app, &alpha, &older);
    let mode = open_late(cx, &app, |app, cx| app.navigate_to_settings(None, cx));
    assert_eq!(mode, CenterMode::Settings);
    app.update(cx, |app, cx| {
        app.center_mode = CenterMode::Project;
        assert!(app.active_session_id.is_none() && app.shows_auto_opened_conversation());
        let opened = app.active_project_id.clone();
        let other = [&alpha, &beta]
            .into_iter()
            .find(|id| opened.as_deref() != Some(id.as_str()))
            .expect("the other empty project")
            .clone();
        let slot = app.session_slot.clone();
        app.handle_backend_msg(BackendMsg::SelectProject(other), &slot, cx);
        assert!(
            app.active_session_id.is_none() && !app.shows_auto_opened_conversation(),
            "another empty project is the person's own choice"
        );
    })
    .expect("choose another empty project");
    close(cx, window);
    eprintln!("LAST_CONVERSATION_OWN_CHOICE_VERIFIED");
    assert!(
        shortcut_worked,
        "a shortcut works on the first screen before anything is clicked"
    );
}

pub fn run() {
    let journey = Arc::new(Journey {
        root: make_temp_dir("af-last-conversation"),
        server: Mutex::new(None),
    });
    let panic_journey = Arc::clone(&journey);
    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        default_hook(info);
        panic_journey.cleanup();
        std::process::exit(1);
    }));
    let bin_dir = journey.root.join("bin");
    fs::create_dir_all(&bin_dir).expect("mkdir bin");
    let claude = write_fake_c58_cli(&bin_dir);
    seed_settings_with_fake_claude(&journey.root.join("data"), &claude);
    let base_url = start_isolated_server(&journey, TOKEN);
    let runtime = Arc::new(
        tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .expect("tokio runtime"),
    );
    let completed = Arc::new(AtomicBool::new(false));
    let completed_app = Arc::clone(&completed);
    gpui::Application::new()
        .with_assets(DeskAssets)
        .run(move |cx: &mut gpui::App| {
            cx.bind_keys(build_app_keybindings());
            cx.spawn(async move |cx: &mut AsyncApp| {
                verify(cx, &runtime, &base_url, &journey.root).await;
                journey.cleanup();
                completed_app.store(true, Ordering::SeqCst);
                eprintln!("LAST_CONVERSATION_REAL_SERVER_JOURNEY: PASSED");
                let _ = std::io::stderr().flush();
                let _ = cx.update(|cx| cx.quit());
            })
            .detach();
        });
    assert!(
        completed.load(Ordering::SeqCst),
        "the app exited before the journey completed"
    );
}
