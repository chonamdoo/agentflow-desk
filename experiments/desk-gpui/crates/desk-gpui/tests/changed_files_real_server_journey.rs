use std::path::Path;
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use desk_protocol::{DeskClient, DeskConfig, DiffChange, HostMode};
use gpui::{
    AnyWindowHandle, AppContext, AsyncApp, Bounds, Context, Entity, Point, WindowBounds,
    WindowOptions, px, size,
};
use serde_json::{Value, json};

use crate::backend::{BackendController, ConnectionMode};
use crate::bench::BenchTracker;
use crate::cli::Args;
use crate::diff_pane::{DiffPane, DiffScopeChoice, DiffViewMode, InspectorTab};
use crate::icons::DeskAssets;
use crate::scenarios::session_question_answer_real_server_journey::{
    HOST_TOKEN, Journey, draw_window, http_json, make_temp_dir, seed_settings,
    start_isolated_server, wait_for,
};
use crate::{CenterMode, DIFF_PANE_WIDTH_PX, DeskApp, build_app_keybindings};

const WAIT: Duration = Duration::from_secs(20);
const WINDOW_WIDTH: f32 = 1440.0;
const NARROW_WIDTH: f32 = 760.0;
const WINDOW_HEIGHT: f32 = 900.0;

fn git(dir: &Path, args: &[&str]) {
    let done = Command::new("git")
        .args(args)
        .current_dir(dir)
        .output()
        .expect("run git");
    assert!(
        done.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&done.stderr)
    );
}

fn write_workspace(dir: &Path) {
    std::fs::create_dir_all(dir.join("src")).expect("mkdir workspace");
    std::fs::write(dir.join("src/form.rs"), "fn form() {}\n").expect("write form");
    std::fs::write(dir.join("src/seats.rs"), "fn seats() {}\n").expect("write seats");
    for args in [
        &["init", "-q", "-b", "main"][..],
        &["config", "user.name", "changed-files"],
        &["config", "user.email", "changed-files@example.com"],
        &["add", "-A"],
        &["commit", "-q", "-m", "seed"],
    ] {
        git(dir, args);
    }
    std::fs::write(
        dir.join("src/form.rs"),
        "fn form() {}\nfn deadline() {}\nfn open() {}\n",
    )
    .expect("change form");
    std::fs::write(dir.join("src/seats.rs"), "fn seats() -> u8 {\n    3\n}\n")
        .expect("change seats");
    std::fs::write(dir.join("src/notice.rs"), "fn notice() {}\n").expect("add notice");
    git(dir, &["add", "-N", "src/notice.rs"]);
}

fn call(base_url: &str, path: &str, body: Value) -> Value {
    let (status, value) = http_json(base_url, "POST", path, HOST_TOKEN, Some(&body));
    assert!((200..300).contains(&status), "{path}: {status} {value}");
    value
}

fn create_session(base_url: &str, workspace: &Path) -> String {
    let place = workspace.display().to_string();
    let created = call(
        base_url,
        "/api/projects",
        json!({"name": "reading-club", "path": place}),
    );
    let project = created["project"]["id"].as_str().expect("project id");
    let created = call(
        base_url,
        "/api/sessions",
        json!({
            "projectId": project, "provider": "claude", "model": "claude-sonnet-4-6",
            "autonomy": "supervised", "title": "신청 화면", "createWorktree": false
        }),
    );
    created["sessionId"]
        .as_str()
        .or_else(|| created["session"]["id"].as_str())
        .expect("session id")
        .to_string()
}

struct Stage<'a> {
    cx: &'a mut AsyncApp,
    window: AnyWindowHandle,
    app: Entity<DeskApp>,
}

impl Stage<'_> {
    fn pane<T>(
        &mut self,
        act: impl FnOnce(&mut DiffPane, &mut Context<DiffPane>) -> T,
    ) -> Result<T, String> {
        self.app
            .update(self.cx, |app, cx| app.diff_pane.update(cx, act))
            .map_err(|err| err.to_string())
    }

    async fn until(
        &mut self,
        label: &str,
        reached: impl Fn(&DeskApp, &gpui::App) -> bool,
    ) -> Result<(), String> {
        let app = self.app.clone();
        wait_for(self.cx, label, WAIT, |cx| {
            app.read_with(cx, &reached).map_err(|err| err.to_string())
        })
        .await
    }

    async fn resize(&mut self, width: f32) -> Result<(), String> {
        let target = size(px(width), px(WINDOW_HEIGHT));
        let window = self.window;
        window
            .update(self.cx, |_, window, _| window.resize(target))
            .map_err(|err| err.to_string())?;
        wait_for(self.cx, "window resize", WAIT, |cx| {
            window
                .update(cx, |_, window, _| window.viewport_size() == target)
                .map_err(|err| err.to_string())
        })
        .await
    }

    fn drawn_width(&mut self) -> Result<f32, String> {
        let probe = crate::bots_pane::LayoutProbe::default();
        self.pane(|pane, cx| {
            pane.layout_probe = Some(probe.clone());
            cx.notify();
        })?;
        draw_window(self.window, self.cx)?;
        let drawn = probe
            .lock()
            .map_err(|err| err.to_string())?
            .get("diff-header")
            .map(|bounds| bounds.size.width / px(1.0));
        drawn.ok_or_else(|| "the changed files panel was not drawn".to_string())
    }
}

fn check(passed: bool, why: &str) -> Result<(), String> {
    passed.then_some(()).ok_or_else(|| why.to_string())
}

fn open_files(pane: &DiffPane) -> Vec<bool> {
    (0..pane.files.len())
        .map(|file| pane.is_file_open(file))
        .collect()
}

async fn the_first_file_is_open_and_the_rest_are_folded(
    stage: &mut Stage<'_>,
    session: &str,
) -> Result<(), String> {
    let target = session.to_string();
    stage
        .app
        .update(stage.cx, |app, cx| {
            app.center_mode = CenterMode::Project;
            app.select_session(target.clone(), cx);
            app.right_panel.set_diff_open(true);
            app.hydrate_diff_if_needed(cx);
        })
        .map_err(|err| err.to_string())?;
    stage
        .until("the selected conversation", |app, cx| {
            let pane = app.diff_pane.read(cx);
            pane.session_id.as_deref() == Some(session) && !pane.loading && !pane.files_loading
        })
        .await?;
    stage.pane(|pane, cx| {
        pane.set_tab(InspectorTab::Changes, cx);
        pane.switch_scope(DiffScopeChoice::Uncommitted, None, cx);
    })?;
    stage
        .until("three changed files", |app, cx| {
            let pane = app.diff_pane.read(cx);
            !pane.loading && pane.files.len() == 3
        })
        .await?;
    let (paths, changes, opened, total, first) = stage.pane(|pane, _| {
        (
            pane.files
                .iter()
                .map(|file| file.path.clone())
                .collect::<Vec<_>>(),
            pane.files
                .iter()
                .map(|file| file.change)
                .collect::<Vec<_>>(),
            open_files(pane),
            pane.rows.len(),
            pane.visible_row_count(),
        )
    })?;
    check(
        paths == ["src/form.rs", "src/notice.rs", "src/seats.rs"]
            && changes == [DiffChange::Modify, DiffChange::Add, DiffChange::Modify],
        &format!("the changed files are wrong: {paths:?} {changes:?}"),
    )?;
    check(
        opened == [true, false, false] && first < total,
        &format!("only the first file must be open: {opened:?} {first}/{total}"),
    )
}

async fn a_file_opens_and_folds(stage: &mut Stage<'_>) -> Result<(), String> {
    let (one, two) = stage.pane(|pane, cx| {
        let one = pane.visible_row_count();
        pane.toggle_diff_file(2, cx);
        (one, pane.visible_row_count())
    })?;
    check(
        one < two,
        &format!("opening a file must add its lines: {one} {two}"),
    )?;
    let split = stage.pane(|pane, cx| {
        pane.set_diff_view_mode(DiffViewMode::Split, cx);
        open_files(pane)
    })?;
    check(
        split == [true, false, true],
        &format!("the side by side view must keep the open files: {split:?}"),
    )?;
    stage.pane(|pane, cx| {
        pane.set_diff_view_mode(DiffViewMode::Unified, cx);
        pane.toggle_diff_file(0, cx);
        pane.trigger_refresh_all(cx);
    })?;
    stage
        .until("the refreshed files", |app, cx| {
            let pane = app.diff_pane.read(cx);
            !pane.loading && pane.files.len() == 3
        })
        .await?;
    let kept = stage.pane(|pane, _| open_files(pane))?;
    check(
        kept == [false, false, true],
        &format!("a refresh must keep what the person opened: {kept:?}"),
    )?;
    let picked = stage.pane(|pane, cx| {
        pane.select_file(1, cx);
        open_files(pane)
    })?;
    check(
        picked == [false, true, true],
        &format!("picking a file must open it: {picked:?}"),
    )
}

async fn the_panel_grows_only_for_changes(stage: &mut Stage<'_>) -> Result<(), String> {
    let normal = stage.drawn_width()?;
    stage.pane(|pane, cx| pane.toggle_wide(cx))?;
    let wide = stage.drawn_width()?;
    check(
        (normal - DIFF_PANE_WIDTH_PX).abs() < 4.0 && wide > DIFF_PANE_WIDTH_PX * 1.5,
        &format!("the panel must grow: {normal} -> {wide}"),
    )?;
    stage.pane(|pane, cx| pane.set_tab(InspectorTab::Files, cx))?;
    let files = stage.drawn_width()?;
    check(
        (files - normal).abs() < 1.0,
        &format!("the file list must keep the normal width: {files}"),
    )?;
    stage.pane(|pane, cx| {
        pane.set_tab(InspectorTab::Changes, cx);
        pane.toggle_wide(cx);
    })?;
    let back = stage.drawn_width()?;
    check(
        (back - normal).abs() < 1.0,
        &format!("the panel must return to its width: {back}"),
    )?;
    stage.resize(NARROW_WIDTH).await?;
    stage.drawn_width()?;
    check(
        !stage.pane(|pane, _| pane.can_widen())?,
        "a narrow window has no room to grow, so the button must be gone",
    )?;
    stage.resize(WINDOW_WIDTH).await?;
    stage.drawn_width()?;
    check(
        stage.pane(|pane, _| pane.can_widen())?,
        "the button must come back at the full width",
    )
}

async fn a_listed_file_can_be_read(stage: &mut Stage<'_>) -> Result<(), String> {
    let badge = stage.pane(|pane, cx| {
        pane.set_tab(InspectorTab::Files, cx);
        pane.expanded_dirs.insert("src".to_string());
        pane.tree_rows()
            .into_iter()
            .find(|row| row.path == "src/notice.rs")
            .and_then(|row| row.change)
    })?;
    check(
        badge == Some(DiffChange::Add),
        &format!("a new file must be marked in the list: {badge:?}"),
    )?;
    stage.pane(|pane, cx| pane.open_file("src/notice.rs".to_string(), cx))?;
    stage
        .until("the file text", |app, cx| {
            app.diff_pane
                .read(cx)
                .loaded_file
                .as_ref()
                .is_some_and(|file| file.content == "fn notice() {}\n")
        })
        .await?;
    draw_window(stage.window, stage.cx)
}

async fn run_journey(stage: &mut Stage<'_>, session: &str) -> Result<(), String> {
    stage
        .until("the connected app", |app, _| !app.projects.is_empty())
        .await?;
    the_first_file_is_open_and_the_rest_are_folded(stage, session).await?;
    println!("changed_files_real_server_journey: first file open PASSED");
    a_file_opens_and_folds(stage).await?;
    println!("changed_files_real_server_journey: open and fold PASSED");
    the_panel_grows_only_for_changes(stage).await?;
    println!("changed_files_real_server_journey: larger view PASSED");
    a_listed_file_can_be_read(stage).await?;
    println!("changed_files_real_server_journey: file list PASSED");
    stage.pane(|pane, cx| {
        pane.set_tab(InspectorTab::Workbench, cx);
    })?;
    draw_window(stage.window, stage.cx)
}

pub fn run() {
    let journey = Arc::new(Journey {
        root: make_temp_dir("af-changed-files-journey"),
        server: Mutex::new(None),
    });
    let panic_journey = Arc::clone(&journey);
    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        default_hook(info);
        panic_journey.cleanup();
        std::process::exit(1);
    }));

    std::fs::create_dir_all(journey.root.join("bin")).expect("mkdir bin");
    seed_settings(
        &journey.root.join("data"),
        &journey.root.join("bin/absent-claude"),
    );
    let base_url = start_isolated_server(&journey, HOST_TOKEN);
    let workspace = journey.root.join("workspace");
    write_workspace(&workspace);
    let session = create_session(&base_url, &workspace);

    let runtime = Arc::new(
        tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .expect("tokio runtime"),
    );
    let (ui_tx, ui_rx) = async_channel::unbounded();
    let backend = Arc::new(BackendController::new(runtime, ui_tx));
    backend.connect_client(
        DeskClient::new(DeskConfig::new(&base_url, HOST_TOKEN).expect("config")).expect("client"),
    );
    let bench = Arc::new(Mutex::new(BenchTracker::start_from(
        Instant::now(),
        None,
        None,
    )));
    let args = <Args as clap::Parser>::parse_from(["desk-gpui"]);
    let completed = Arc::new(AtomicBool::new(false));
    let completed_in_app = Arc::clone(&completed);
    let journey_in_app = Arc::clone(&journey);

    gpui::Application::new()
        .with_assets(DeskAssets)
        .run(move |cx: &mut gpui::App| {
            cx.bind_keys(build_app_keybindings());
            let handle = cx
                .open_window(
                    WindowOptions {
                        window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                            Point::new(px(-20000.0), px(-20000.0)),
                            size(px(WINDOW_WIDTH), px(WINDOW_HEIGHT)),
                        ))),
                        show: false,
                        focus: false,
                        ..Default::default()
                    },
                    move |window, cx| {
                        cx.new(|cx| {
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
                        })
                    },
                )
                .expect("open hidden window");
            let app = handle.entity(cx).expect("app entity");
            cx.spawn(async move |cx: &mut AsyncApp| {
                let mut stage = Stage {
                    cx,
                    window: handle.into(),
                    app,
                };
                let outcome = run_journey(&mut stage, &session).await;
                journey_in_app.cleanup();
                if let Err(err) = outcome {
                    eprintln!("changed_files_real_server_journey failed: {err}");
                    std::process::exit(1);
                }
                completed_in_app.store(true, Ordering::SeqCst);
                println!("changed_files_real_server_journey: PASSED");
                let _ = stage.cx.update(|cx| cx.quit());
            })
            .detach();
        });

    if !completed.load(Ordering::SeqCst) {
        journey.cleanup();
        eprintln!("the app exited before the changed files journey completed");
        std::process::exit(1);
    }
}
