use std::os::unix::fs::PermissionsExt;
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
use crate::settings_pane::SettingsTab;
use crate::setup_recovery::RECOVERED;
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

    async fn add_project(&self, cx: &mut AsyncApp, keys: &str, repo: &Path) {
        self.press(cx, keys);
        self.wait(cx, "keyboard opens project picker", |app| {
            app.show_add_project_modal
        })
        .await;
        self.app
            .update(cx, |app, cx| {
                app.add_project_modal.update(cx, |modal, _| {
                    modal
                        .state
                        .set_local_folder_path(repo.to_str().expect("repo utf8"));
                });
            })
            .expect("choose folder");
        self.draw(cx);
        self.press(cx, "enter");
    }

    async fn reopen(&self, cx: &mut AsyncApp) {
        self.read(cx, |app| {
            app.backend
                .ui_tx
                .try_send(BackendMsg::OpenSetupView)
                .expect("reopen setup")
        });
        self.wait(cx, "onboarding reopens", |app| {
            app.center_mode == CenterMode::Setup
                && app.setup_state.reopened
                && !app.setup_state.loading
        })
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

fn projectless_chat(app: &DeskApp) -> bool {
    app.center_mode == CenterMode::Home
        && !app.settings_open
        && !app.new_task_draft_mode
        && app
            .draft_project_slot
            .lock()
            .expect("draft project")
            .is_none()
}

fn project_draft(app: &DeskApp) -> bool {
    app.center_mode == CenterMode::Project
        && app.active_project_id.as_deref() == Some("proj-alpha")
        && app.active_session_id.is_none()
}

fn save_failed(app: &DeskApp) -> bool {
    !app.setup_state.completing && app.setup_state.save_failure().is_some()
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
    let [data, home, repo, one_cli, desk_home] =
        ["data", "home", "repo", "one-cli", "desk"].map(|name| {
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
    let hold = root.join("hold-codex");
    let codex = one_cli.join("codex");
    let start_server =
        || start_isolated_desk_server(&root, &data, &home, &af_bin, TOKEN, Some(&one_cli));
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
    desk.capture(cx, "none").await;

    std::fs::write(
        &codex,
        format!(
            "#!/bin/sh\nwhile [ -e '{}' ]; do sleep 0.05; done\nexec '{}' \"$@\"\n",
            hold.display(),
            root.join("bin/codex").display()
        ),
    )
    .expect("install one ready CLI");
    std::fs::set_permissions(&codex, std::fs::Permissions::from_mode(0o755))
        .expect("make the CLI runnable");
    desk.press(cx, "shift-tab shift-tab shift-tab enter");
    desk.wait(cx, "check again finds the installed tool", |app| {
        !app.setup_state.loading && app.setup_state.ready_provider_count() > 0
    })
    .await;
    desk.draw(cx);
    shell_shortcuts_stay_blocked(&desk, cx).await;
    desk.capture(cx, "tools").await;

    desk.press(cx, "shift-tab shift-tab shift-tab enter");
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
    desk.wait(cx, "failed skip stays on onboarding", save_failed)
        .await;
    desk.capture(cx, "save-failed").await;

    std::fs::write(&settings, &saved).expect("restore settings");
    desk.read(cx, |app| {
        let client = app.backend.current_desk_client().expect("connected client");
        app.backend.connect_client(client);
    });
    desk.wait(cx, "reconnect clears the old status", |app| {
        app.setup_state.reconnecting
    })
    .await;
    desk.read(cx, |app| {
        app.backend
            .ui_tx
            .try_send(BackendMsg::ServerReady {
                generation: app.backend.connection_generation(),
                auto_discovered: false,
                connection_mode: app.connection_mode.clone(),
                initial_host_mode: None,
            })
            .expect("send ready");
    });
    desk.wait(cx, "same server reconnects", |app| {
        !app.setup_state.reconnecting && app.setup_state.status.is_some()
    })
    .await;
    desk.draw(cx);
    desk.read(cx, |app| {
        assert_eq!(app.center_mode, CenterMode::Setup);
        assert_eq!(app.setup_state.step, SetupStep::Project);
        assert!(save_failed(app) && app.setup_state.skipping);
    });

    std::fs::write(&settings, "{").expect("break settings");
    desk.add_project(cx, "shift-tab shift-tab shift-tab enter", &repo)
        .await;
    desk.wait(cx, "failed start keeps the added project", |app| {
        save_failed(app) && app.setup_state.project.is_some()
    })
    .await;
    desk.read(cx, |app| {
        let project = app.setup_state.project.as_ref().expect("added project");
        assert_eq!(project.id.as_deref(), Some("proj-alpha"));
        assert!(project.path.ends_with("/repo"), "{}", project.path);
    });
    server.shutdown();
    std::fs::write(&settings, &saved).expect("restore settings");

    let (url, mut server) = start_server();
    std::fs::write(&hold, "").expect("hold the tool check");
    let recovered = Desk::open(cx, &runtime, &url, &desk_home);
    recovered.draw(cx);
    recovered.press(cx, "cmd-k");
    recovered
        .wait(cx, "search opens before the first run", |app| {
            app.show_global_search_modal
        })
        .await;
    std::fs::remove_file(&hold).expect("release the tool check");
    desk.window
        .update(cx, |_, window, _| window.remove_window())
        .expect("close first window");
    recovered
        .wait(cx, "first run waits behind search", |app| {
            app.setup_state.entry_deferred
        })
        .await;
    recovered.read(cx, |app| {
        assert!(app.show_global_search_modal);
        assert_eq!(app.center_mode, CenterMode::Home);
    });
    recovered.press(cx, "escape");
    recovered
        .wait(cx, "search closes", |app| !app.show_global_search_modal)
        .await;
    recovered.draw(cx);
    recovered.read(cx, |app| {
        assert_eq!(app.center_mode, CenterMode::Setup);
        assert_eq!(app.setup_state.save_failure(), Some(RECOVERED));
    });
    cx.background_executor()
        .timer(Duration::from_millis(400))
        .await;
    assert_eq!(
        std::fs::read(&settings).expect("read settings"),
        saved,
        "a recovered refusal must wait for the retry button"
    );
    recovered.read(cx, |app| assert!(!app.setup_state.settings_setup_completed));

    recovered.draw(cx);
    recovered.press(cx, "shift-tab shift-tab shift-tab enter");
    recovered
        .wait(cx, "retry finishes in a projectless chat", |app| {
            app.setup_state.settings_setup_completed && projectless_chat(app)
        })
        .await;
    recovered.draw(cx);
    recovered.press(cx, "cmd-k");
    recovered
        .wait(cx, "shell shortcuts work again", |app| {
            app.show_global_search_modal
        })
        .await;

    server.shutdown();
    let (url, _restarted) = start_server();
    let relaunched = Desk::open(cx, &runtime, &url, &desk_home);
    recovered
        .window
        .update(cx, |_, window, _| window.remove_window())
        .expect("close second window");
    relaunched
        .wait(cx, "relaunch reads setup status", |app| {
            app.setup_state.status.is_some() && app.setup_state.auto_entry_evaluated
        })
        .await;
    relaunched.draw(cx);
    relaunched.read(cx, |app| assert_eq!(app.center_mode, CenterMode::Home));

    relaunched
        .app
        .update(cx, |app, cx| {
            app.navigate_to_settings(Some(SettingsTab::Models), cx)
        })
        .expect("open settings");
    relaunched.reopen(cx).await;
    relaunched.capture(cx, "reopened").await;
    relaunched.press(cx, "escape");
    relaunched.read(cx, |app| {
        assert_eq!(app.center_mode, CenterMode::Home);
        assert!(app.settings_open);
    });

    relaunched.reopen(cx).await;
    relaunched
        .go_to(cx, "shift-tab enter", SetupStep::Project)
        .await;
    std::fs::write(&settings, "{").expect("break settings");
    relaunched
        .add_project(cx, "shift-tab shift-tab shift-tab enter", &repo)
        .await;
    relaunched
        .wait(cx, "failed save keeps the added project", |app| {
            save_failed(app) && app.setup_state.project.is_some()
        })
        .await;
    std::fs::write(&settings, &saved).expect("restore settings");
    relaunched.draw(cx);
    relaunched.press(cx, "shift-tab shift-tab shift-tab enter");
    relaunched
        .wait(
            cx,
            "retry opens the added project's new chat",
            project_draft,
        )
        .await;
    relaunched.draw(cx);

    relaunched
        .app
        .update(cx, |app, cx| {
            app.thread_pane.update(cx, |pane, _| {
                pane.composer.replace_text_in_range(None, "이어서 쓸 내용")
            });
        })
        .expect("write a draft");
    relaunched.reopen(cx).await;
    relaunched.press(cx, "escape");
    relaunched.draw(cx);
    relaunched.read(cx, |app| assert!(project_draft(app)));
    let draft = |cx: &mut AsyncApp| {
        relaunched
            .app
            .read_with(cx, |app, cx| {
                app.thread_pane.read(cx).composer.text().to_string()
            })
            .expect("read draft")
    };
    assert_eq!(draft(cx), "이어서 쓸 내용");

    relaunched.reopen(cx).await;
    relaunched
        .go_to(cx, "shift-tab enter", SetupStep::Project)
        .await;
    relaunched.press(cx, "shift-tab enter");
    relaunched
        .wait(
            cx,
            "start without a pick leaves the project",
            projectless_chat,
        )
        .await;
    relaunched.draw(cx);
    assert_eq!(draft(cx), "");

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
