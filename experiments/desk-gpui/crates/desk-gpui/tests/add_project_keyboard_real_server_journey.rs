use std::fs;
use std::io::Write;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use gpui::{AnyWindowHandle, AsyncApp, Entity, EntityInputHandler, FocusHandle};
#[cfg(feature = "gallery-observe")]
use gpui::{KeyUpEvent, Keystroke, PlatformInput};
use serde_json::json;
use tokio::runtime::Runtime;

use super::c58_context_compaction_real_server_journey::{
    Journey, http_json, init_git_repo, make_temp_dir, seed_settings_with_fake_claude,
    start_isolated_server, wait_for, wait_server_session_idle, write_fake_c58_cli,
};
use super::last_conversation_real_server_journey::{
    TOKEN, WAIT, close, create_session, open_app, press,
};
use super::project_home_layout_real_server_journey::write_project_add_af_stub;
use crate::icons::DeskAssets;
use crate::{CenterMode, DeskApp, build_app_keybindings};

const MOST_TAB_STOPS: usize = 60;

#[cfg(feature = "gallery-observe")]
const KEY_ACTIVATION: &str = "observed";
#[cfg(not(feature = "gallery-observe"))]
const KEY_ACTIVATION: &str = "NOT_RUN";

#[cfg(feature = "gallery-observe")]
fn tap(cx: &mut AsyncApp, window: AnyWindowHandle, key: &str) {
    press(cx, window, key);
    let keystroke = Keystroke::parse(key).expect("keystroke");
    window
        .update(cx, |_, window, cx| {
            window.observe_dispatch_event(PlatformInput::KeyUp(KeyUpEvent { keystroke }), cx);
            window.draw(cx).clear();
        })
        .expect("release key");
}

#[cfg(not(feature = "gallery-observe"))]
fn tap(cx: &mut AsyncApp, window: AnyWindowHandle, key: &str) {
    press(cx, window, key);
}

#[cfg(feature = "gallery-observe")]
fn open_by_key(cx: &mut AsyncApp, _: &Entity<DeskApp>, window: AnyWindowHandle, key: &str) {
    tap(cx, window, key);
    eprintln!("ADD_PROJECT_KEYBOARD_OPENED key={key}");
}

#[cfg(not(feature = "gallery-observe"))]
fn open_by_key(cx: &mut AsyncApp, app: &Entity<DeskApp>, window: AnyWindowHandle, key: &str) {
    press(cx, window, key);
    eprintln!("ADD_PROJECT_KEYBOARD_ACTIVATION_NOT_RUN key={key}");
    app.read_with(cx, |app, _| {
        app.backend
            .ui_tx
            .try_send(crate::backend::BackendMsg::OpenAddProjectModal)
            .expect("ask for the add dialog");
    })
    .expect("read app");
}

fn focused(cx: &mut AsyncApp, window: AnyWindowHandle) -> Option<FocusHandle> {
    window
        .update(cx, |_, window, cx| {
            window.draw(cx).clear();
            window.focused(cx)
        })
        .expect("read focus")
}

fn walk_to(cx: &mut AsyncApp, window: AnyWindowHandle, key: &str, target: &FocusHandle) {
    for _ in 0..MOST_TAB_STOPS {
        tap(cx, window, key);
        if focused(cx, window).as_ref() == Some(target) {
            return;
        }
    }
    panic!("{key} never reached the add button");
}

async fn dialog_shown(cx: &mut AsyncApp, app: &Entity<DeskApp>, shown: bool, label: &str) {
    wait_for(cx, label, WAIT, |cx| {
        app.read_with(cx, |app, _| app.show_add_project_modal == shown)
            .unwrap_or(false)
    })
    .await;
}

async fn open_and_close(
    cx: &mut AsyncApp,
    app: &Entity<DeskApp>,
    window: AnyWindowHandle,
    key: &str,
) {
    let button = focused(cx, window).expect("a focused button");
    open_by_key(cx, app, window, key);
    dialog_shown(cx, app, true, "add dialog opened by the keyboard").await;
    assert_ne!(
        focused(cx, window).as_ref(),
        Some(&button),
        "the dialog must take the keyboard"
    );
    tap(cx, window, "escape");
    dialog_shown(cx, app, false, "add dialog closed by the keyboard").await;
    assert_eq!(
        focused(cx, window).as_ref(),
        Some(&button),
        "closing the dialog must return to the button that opened it"
    );
}

async fn verify_empty_screen(
    cx: &mut AsyncApp,
    app: &Entity<DeskApp>,
    window: AnyWindowHandle,
) -> FocusHandle {
    app.read_with(cx, |app, _| {
        assert_eq!(app.center_mode, CenterMode::WorkspaceEmpty);
        assert!(app.projects.is_empty());
    })
    .expect("read empty screen");
    let start = focused(cx, window);
    tap(cx, window, "tab");
    let empty_button = focused(cx, window).expect("Tab must reach a button on the empty screen");
    assert_ne!(
        start.as_ref(),
        Some(&empty_button),
        "Tab must move the focus on the empty screen"
    );
    open_and_close(cx, app, window, "enter").await;
    open_and_close(cx, app, window, "space").await;

    press(cx, window, "secondary-1");
    tap(cx, window, "tab");
    let sidebar_button = focused(cx, window).expect("Tab must reach a button in the sidebar");
    assert_ne!(sidebar_button, empty_button);
    open_and_close(cx, app, window, "enter").await;
    walk_to(cx, window, "tab", &empty_button);
    walk_to(cx, window, "shift-tab", &sidebar_button);
    walk_to(cx, window, "shift-tab", &empty_button);

    for mode in [CenterMode::Setup, CenterMode::WorkspaceEmpty] {
        window
            .update(cx, |_, window, cx| {
                app.update(cx, |app, cx| {
                    app.center_mode = mode;
                    cx.notify();
                });
                window.blur();
                window.draw(cx).clear();
            })
            .expect("finish setup without a project");
    }
    tap(cx, window, "tab");
    assert_eq!(
        focused(cx, window).as_ref(),
        Some(&empty_button),
        "Tab must reach the button after setup"
    );
    eprintln!("ADD_PROJECT_KEYBOARD_EMPTY_SCREEN_VERIFIED activation={KEY_ACTIVATION}");
    empty_button
}

async fn add_by_keyboard(
    cx: &mut AsyncApp,
    app: &Entity<DeskApp>,
    window: AnyWindowHandle,
    base_url: &str,
    folder: &Path,
) -> String {
    init_git_repo(folder);
    open_by_key(cx, app, window, "enter");
    dialog_shown(cx, app, true, "add dialog opened to add a project").await;
    let dialog = app
        .read_with(cx, |app, _| app.add_project_modal.clone())
        .expect("add dialog");
    let path = folder.display().to_string();
    window
        .update(cx, |_, window, cx| {
            dialog.update(cx, |dialog, cx| {
                dialog.replace_text_in_range(None, &path, window, cx);
            });
        })
        .expect("type the folder");
    tap(cx, window, "enter");
    dialog_shown(cx, app, false, "project added").await;
    wait_for(cx, "added project opened", WAIT, |cx| {
        app.read_with(cx, |app, _| {
            app.center_mode == CenterMode::Project && app.active_project_id.is_some()
        })
        .unwrap_or(false)
    })
    .await;
    let (status, saved) = http_json(base_url, "GET", "/api/projects", Some(TOKEN), None);
    assert_eq!(status, 200, "projects: {saved}");
    let id = app
        .read_with(cx, |app, _| app.active_project_id.clone())
        .expect("read added project")
        .expect("added project");
    assert!(
        saved.to_string().contains(&id),
        "the server must keep {id}: {saved}"
    );
    let composer = app
        .read_with(cx, |app, cx| app.thread_pane.read(cx).focus_handle.clone())
        .expect("composer");
    wait_for(cx, "the cursor moves to the new conversation", WAIT, |cx| {
        focused(cx, window).as_ref() == Some(&composer)
    })
    .await;
    eprintln!("ADD_PROJECT_KEYBOARD_SAVED_VERIFIED activation={KEY_ACTIVATION}");
    id
}

async fn verify_sidebar_button(
    cx: &mut AsyncApp,
    app: &Entity<DeskApp>,
    window: AnyWindowHandle,
    viewed: &str,
    other: &str,
) {
    app.update(cx, |app, cx| {
        assert_eq!(app.active_session_id.as_deref(), Some(viewed));
        app.task_pane.update(cx, |pane, _| {
            pane.selected_index = pane
                .sessions
                .iter()
                .position(|session| session.id == other)
                .expect("the other conversation is listed")
                + pane.runs.len();
        });
    })
    .expect("select another conversation in the sidebar");
    let composer = focused(cx, window).expect("the composer has the cursor");
    press(cx, window, "secondary-1");
    tap(cx, window, "tab");
    let button = focused(cx, window).expect("Tab must reach a button in the sidebar");
    open_and_close(cx, app, window, "enter").await;
    app.read_with(cx, |app, _| {
        assert_eq!(
            app.active_session_id.as_deref(),
            Some(viewed),
            "Enter on the add button must not open the selected conversation"
        );
    })
    .expect("read viewed conversation");
    walk_to(cx, window, "tab", &composer);
    walk_to(cx, window, "shift-tab", &button);
    walk_to(cx, window, "shift-tab", &composer);
    walk_to(cx, window, "tab", &button);

    open_by_key(cx, app, window, "enter");
    dialog_shown(cx, app, true, "add dialog opened before settings").await;
    press(cx, window, "secondary-,");
    app.read_with(cx, |app, _| {
        assert_eq!(app.center_mode, CenterMode::Settings)
    })
    .expect("read settings");
    tap(cx, window, "escape");
    dialog_shown(cx, app, false, "add dialog closed over settings").await;
    assert_ne!(
        focused(cx, window).as_ref(),
        Some(&button),
        "a button that settings hides must not take the keyboard"
    );
    window
        .update(cx, |_, window, cx| {
            app.update(cx, |app, cx| {
                app.center_mode = CenterMode::Project;
                cx.notify();
            });
            window.draw(cx).clear();
            composer.focus(window);
        })
        .expect("leave settings");
    walk_to(cx, window, "tab", &button);

    open_by_key(cx, app, window, "enter");
    dialog_shown(cx, app, true, "add dialog opened before the sidebar hides").await;
    app.update(cx, |app, cx| {
        app.show_sidebar = false;
        cx.notify();
    })
    .expect("hide the sidebar");
    tap(cx, window, "escape");
    dialog_shown(cx, app, false, "add dialog closed without the sidebar").await;
    wait_for(cx, "the cursor goes back to the composer", WAIT, |cx| {
        focused(cx, window).as_ref() == Some(&composer)
    })
    .await;
    eprintln!("ADD_PROJECT_KEYBOARD_SIDEBAR_VERIFIED activation={KEY_ACTIVATION}");
}

async fn verify_beside_messages(
    cx: &mut AsyncApp,
    app: &Entity<DeskApp>,
    window: AnyWindowHandle,
    viewed: &str,
) {
    let (composer, sidebar) = app
        .read_with(cx, |app, _| {
            (app.thread_pane.clone(), app.task_pane.clone())
        })
        .expect("read panes");
    let composer = composer
        .read_with(cx, |pane, _| pane.focus_handle.clone())
        .expect("composer");
    wait_for(cx, "the conversation shows its messages", WAIT, |cx| {
        let shown = app
            .read_with(cx, |app, cx| {
                app.active_session_id.as_deref() == Some(viewed)
                    && !app.thread_pane.read(cx).items.is_empty()
                    && !app.starter_surface_visible(cx)
            })
            .unwrap_or(false);
        shown && focused(cx, window).as_ref() == Some(&composer)
    })
    .await;
    press(cx, window, "secondary-1");
    tap(cx, window, "tab");
    let button = focused(cx, window).expect("Tab must reach a button beside messages");
    assert_ne!(button, composer);
    open_and_close(cx, app, window, "enter").await;
    walk_to(cx, window, "tab", &composer);

    window
        .update(cx, |_, window, cx| {
            sidebar.update(cx, |pane, cx| {
                pane.focus_filter(window, cx);
                pane.replace_text_in_range(None, "마지막", window, cx);
            });
        })
        .expect("type in the sidebar search");
    tap(cx, window, "tab");
    assert_eq!(
        focused(cx, window).as_ref(),
        Some(&button),
        "Tab must leave the sidebar search for the add button"
    );
    tap(cx, window, "backspace");
    let searched = sidebar
        .read_with(cx, |pane, _| pane.filter_composer.text().to_string())
        .expect("read sidebar search");
    assert_eq!(
        searched, "마지막",
        "a key on the add button must not edit the search"
    );
    window
        .update(cx, |_, window, _| composer.focus(window))
        .expect("go back to the composer");
    walk_to(cx, window, "tab", &button);
    walk_to(cx, window, "tab", &composer);
    walk_to(cx, window, "shift-tab", &button);
    walk_to(cx, window, "shift-tab", &composer);
    eprintln!("ADD_PROJECT_KEYBOARD_BESIDE_MESSAGES_VERIFIED activation={KEY_ACTIVATION}");
}

async fn verify(cx: &mut AsyncApp, runtime: &Arc<Runtime>, base_url: &str, root: &Path) {
    let (window, app) = open_app(cx, runtime, base_url, None).await;
    let empty_button = verify_empty_screen(cx, &app, window).await;
    assert_eq!(focused(cx, window), Some(empty_button));
    let project = add_by_keyboard(cx, &app, window, base_url, &root.join("alpha")).await;
    close(cx, window);

    let other = create_session(base_url, root, (&project, "alpha"), "예전 대화");
    let viewed = create_session(base_url, root, (&project, "alpha"), "마지막 대화");
    let (window, app) = open_app(cx, runtime, base_url, None).await;
    verify_sidebar_button(cx, &app, window, &viewed, &other).await;
    close(cx, window);

    let (status, sent) = http_json(
        base_url,
        "POST",
        &format!("/api/sessions/{viewed}/messages"),
        Some(TOKEN),
        Some(&json!({"text": "안녕"})),
    );
    assert_eq!(status, 200, "send a message: {sent}");
    wait_server_session_idle(base_url, TOKEN, &viewed, 1);
    let (window, app) = open_app(cx, runtime, base_url, None).await;
    verify_beside_messages(cx, &app, window, &viewed).await;
    close(cx, window);
}

pub fn run() {
    let journey = Arc::new(Journey {
        root: make_temp_dir("af-add-project-keyboard"),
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
    let data = journey.root.join("data");
    seed_settings_with_fake_claude(&data, &claude);
    let tools = json!({
        "schema": 1,
        "af": {"path": write_project_add_af_stub(&journey.root)},
        "providers": {"claude": {"path": claude}},
    });
    fs::write(data.join("tools.lock.json"), tools.to_string()).expect("write tools.lock.json");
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
                eprintln!("ADD_PROJECT_KEYBOARD_REAL_SERVER_JOURNEY: PASSED");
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
