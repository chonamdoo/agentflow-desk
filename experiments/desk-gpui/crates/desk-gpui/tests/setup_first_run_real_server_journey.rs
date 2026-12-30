use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use desk_protocol::{DeskClient, DeskConfig, HostMode};
use gpui::{
    AnyWindowHandle, App, AppContext, Application, AsyncApp, Bounds, Entity, KeyUpEvent, Keystroke,
    PlatformInput, WindowBounds, WindowOptions, point, px, size,
};

use super::model_defaults_source_real_server_journey::{
    ChildGuard, TempDirGuard, capture_stage_frame, start_isolated_desk_server, wait_for_ui,
    write_synthetic_clis,
};
use crate::backend::{BackendController, BackendMsg, ConnectionMode};
use crate::bench::BenchTracker;
use crate::cli::Args;
use crate::icons::DeskAssets;
use crate::setup_view::SetupStep;
use crate::{CenterMode, DeskApp, build_app_keybindings};

const TOKEN: &str = "setup-first-run-real-server-token-0123456789";
const SIZES: [(f32, f32); 4] = [
    (400.0, 380.0),
    (960.0, 720.0),
    (1440.0, 900.0),
    (1920.0, 1080.0),
];

struct Desk {
    app: Entity<DeskApp>,
    window: AnyWindowHandle,
}

impl Desk {
    fn open(
        cx: &mut AsyncApp,
        runtime: &Arc<tokio::runtime::Runtime>,
        url: &str,
        home: &Path,
    ) -> Self {
        let client =
            DeskClient::new(DeskConfig::new(url, TOKEN).expect("DeskConfig")).expect("DeskClient");
        let (ui_tx, ui_rx) = async_channel::unbounded();
        let backend = Arc::new(BackendController::new(Arc::clone(runtime), ui_tx));
        backend.connect_client(client);
        let bench = Arc::new(Mutex::new(BenchTracker::start_from(
            Instant::now(),
            None,
            None,
        )));
        let args = <Args as clap::Parser>::parse_from([
            "desk-gpui",
            "--home",
            home.to_str().expect("home utf8"),
        ]);
        let slot = Arc::new(Mutex::new(None));
        let opened = Arc::clone(&slot);
        let window = cx
            .open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                        point(px(0.0), px(0.0)),
                        size(px(1440.0), px(900.0)),
                    ))),
                    show: false,
                    focus: false,
                    ..Default::default()
                },
                move |window, cx| {
                    let app = cx.new(|cx| {
                        DeskApp::new(
                            window,
                            cx,
                            &args,
                            backend,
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
                    *opened.lock().expect("app slot") = Some(app.clone());
                    app
                },
            )
            .expect("open hidden DeskApp window");
        let app = slot.lock().expect("app slot").take().expect("DeskApp");
        Self {
            app,
            window: window.into(),
        }
    }

    fn read<R>(&self, cx: &mut AsyncApp, f: impl FnOnce(&DeskApp) -> R) -> R {
        self.app
            .read_with(cx, |app, _| f(app))
            .expect("read DeskApp")
    }

    async fn wait(&self, cx: &mut AsyncApp, label: &str, f: impl Fn(&DeskApp) -> bool) {
        wait_for_ui(cx, label, |cx| self.read(cx, &f)).await;
    }

    fn draw(&self, cx: &mut AsyncApp) {
        self.window
            .update(cx, |_, window, cx| window.draw(cx).clear())
            .expect("draw");
    }

    fn press(&self, cx: &mut AsyncApp, keys: &str) {
        self.window
            .update(cx, |_, window, cx| {
                for key in keys.split_whitespace() {
                    let keystroke = Keystroke::parse(key).expect("keystroke");
                    window.dispatch_keystroke(keystroke.clone(), cx);
                    window
                        .observe_dispatch_event(PlatformInput::KeyUp(KeyUpEvent { keystroke }), cx);
                    window.draw(cx).clear();
                }
            })
            .expect("press keys");
    }

    async fn go_to(&self, cx: &mut AsyncApp, keys: &str, step: SetupStep) {
        self.press(cx, keys);
        self.wait(cx, step.title(), |app| app.setup_state.step == step)
            .await;
        self.draw(cx);
    }

    async fn capture(&self, cx: &mut AsyncApp, stage: &str) {
        for theme in ["dark", "light"] {
            for (width, height) in SIZES {
                self.window
                    .update(cx, |_, window, cx| {
                        window.resize(size(px(width), px(height)));
                        window.draw(cx).clear();
                    })
                    .expect("resize");
                cx.background_executor()
                    .timer(Duration::from_millis(60))
                    .await;
                capture_stage_frame(
                    cx,
                    self.window,
                    &format!("mac-{width:.0}x{height:.0}-{stage}-{theme}"),
                )
                .await;
            }
            self.app
                .update(cx, |app, cx| {
                    app.toggle_theme(cx);
                    cx.notify();
                })
                .expect("toggle theme");
        }
    }
}

fn first_run(app: &DeskApp) -> bool {
    app.center_mode == CenterMode::Setup && app.setup_state.status.is_some()
}

async fn shell_shortcuts_stay_blocked(desk: &Desk, cx: &mut AsyncApp) {
    desk.press(cx, "cmd-n cmd-k cmd-, cmd-p cmd-1 cmd-3 cmd-5 cmd-6");
    cx.background_executor()
        .timer(Duration::from_millis(300))
        .await;
    desk.read(cx, |app| {
        assert_eq!(app.center_mode, CenterMode::Setup);
        assert!(!app.non_settings_modal_open() && !app.settings_open);
    });
}

async fn journey(cx: &mut AsyncApp) {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let root: PathBuf =
        std::env::temp_dir().join(format!("setup-first-run-{}-{nanos}", std::process::id()));
    let _tmp = TempDirGuard(root.clone());
    let [data, home, repo, no_clis, desk_home] =
        ["data", "home", "repo", "no-clis", "desk"].map(|name| {
            let dir = root.join(name);
            std::fs::create_dir_all(&dir).expect("create journey folder");
            dir
        });
    let af_bin = write_synthetic_clis(
        &root.join("bin"),
        &data,
        &repo,
        &root.join("unused"),
        &root.join("af-start"),
    );
    let start_server =
        || start_isolated_desk_server(&root, &data, &home, &af_bin, TOKEN, Some(&no_clis));
    let (url, mut server): (String, ChildGuard) = start_server();
    cx.update(|cx| cx.bind_keys(build_app_keybindings()))
        .expect("bind keys");
    let runtime = Arc::new(tokio::runtime::Runtime::new().expect("tokio runtime"));

    let desk = Desk::open(cx, &runtime, &url, &desk_home);
    desk.wait(cx, "first run opens onboarding", first_run).await;
    desk.draw(cx);
    desk.read(cx, |app| {
        assert_eq!(app.setup_state.step, SetupStep::Tools);
        assert_eq!(app.setup_state.ready_provider_count(), 0);
        assert!(!app.setup_state.reopened);
    });
    shell_shortcuts_stay_blocked(&desk, cx).await;
    desk.capture(cx, "tools").await;

    desk.press(cx, "tab enter");
    desk.wait(cx, "keyboard opens the first tool", |app| {
        app.setup_state.expanded_details.len() == 1
    })
    .await;
    desk.capture(cx, "tools-open").await;
    desk.press(cx, "enter");
    desk.wait(cx, "keyboard closes the first tool", |app| {
        app.setup_state.expanded_details.is_empty()
    })
    .await;

    desk.go_to(cx, "shift-tab enter", SetupStep::Project).await;
    desk.go_to(cx, "shift-tab shift-tab shift-tab enter", SetupStep::Tools)
        .await;
    desk.go_to(cx, "shift-tab enter", SetupStep::Project).await;
    desk.capture(cx, "project").await;

    let settings = data.join("settings.json");
    let saved = std::fs::read(&settings).expect("read settings");
    std::fs::write(&settings, "{").expect("break settings");
    desk.press(cx, "shift-tab shift-tab enter");
    desk.wait(cx, "failed skip stays on onboarding", |app| {
        !app.setup_state.completing && app.setup_state.save_failure().is_some()
    })
    .await;
    desk.capture(cx, "save-failed").await;
    std::fs::write(&settings, &saved).expect("restore settings");
    cx.background_executor()
        .timer(Duration::from_millis(400))
        .await;
    assert_eq!(
        std::fs::read(&settings).expect("read settings"),
        saved,
        "a failed save must wait for the retry button"
    );
    desk.read(cx, |app| {
        assert_eq!(app.center_mode, CenterMode::Setup);
        assert!(!app.setup_state.settings_setup_completed);
    });

    desk.press(cx, "shift-tab shift-tab enter");
    desk.wait(cx, "retry finishes at home", |app| {
        app.setup_state.settings_setup_completed && app.center_mode == CenterMode::Home
    })
    .await;
    desk.draw(cx);
    desk.press(cx, "cmd-k");
    desk.wait(cx, "shell shortcuts work again", |app| {
        app.show_global_search_modal
    })
    .await;

    server.shutdown();
    let (url, _restarted) = start_server();
    let relaunched = Desk::open(cx, &runtime, &url, &desk_home);
    desk.window
        .update(cx, |_, window, _| window.remove_window())
        .expect("close first window");
    relaunched
        .wait(cx, "relaunch reads setup status", |app| {
            app.setup_state.status.is_some() && app.setup_state.auto_entry_evaluated
        })
        .await;
    relaunched.draw(cx);
    relaunched.read(cx, |app| assert_eq!(app.center_mode, CenterMode::Home));

    let reopen = |cx: &mut AsyncApp| {
        relaunched.read(cx, |app| {
            app.backend
                .ui_tx
                .try_send(BackendMsg::OpenSetupView)
                .expect("reopen setup")
        });
    };
    reopen(cx);
    relaunched
        .wait(cx, "settings reopens onboarding", |app| {
            app.center_mode == CenterMode::Setup && app.setup_state.reopened
        })
        .await;
    relaunched.capture(cx, "reopened").await;
    relaunched.press(cx, "escape");
    relaunched.read(cx, |app| assert_eq!(app.center_mode, CenterMode::Home));

    reopen(cx);
    relaunched
        .wait(cx, "onboarding opens once more", |app| {
            app.center_mode == CenterMode::Setup
        })
        .await;
    relaunched.draw(cx);
    relaunched
        .go_to(cx, "shift-tab enter", SetupStep::Project)
        .await;
    relaunched.press(cx, "shift-tab shift-tab shift-tab enter");
    relaunched
        .wait(cx, "keyboard opens project picker", |app| {
            app.show_add_project_modal
        })
        .await;
    relaunched
        .app
        .update(cx, |app, cx| {
            app.add_project_modal.update(cx, |modal, _| {
                modal
                    .state
                    .set_local_folder_path(repo.to_str().expect("repo utf8"));
            });
        })
        .expect("choose folder");
    relaunched.draw(cx);
    relaunched.press(cx, "enter");
    relaunched
        .wait(cx, "added project opens its new chat", |app| {
            app.center_mode == CenterMode::Project
                && app.active_project_id.as_deref() == Some("proj-alpha")
                && app.active_session_id.is_none()
        })
        .await;
    relaunched.draw(cx);

    println!("setup_first_run_real_server_journey: passed");
}

pub fn run() {
    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        default_hook(info);
        std::process::exit(1);
    }));
    Application::new()
        .with_assets(DeskAssets)
        .run(|cx: &mut App| {
            cx.spawn(async move |cx| {
                journey(cx).await;
                cx.update(|cx| cx.quit()).ok();
            })
            .detach();
        });
}
