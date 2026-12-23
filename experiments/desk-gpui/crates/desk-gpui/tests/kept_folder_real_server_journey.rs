use std::io::{BufRead, BufReader};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use clap::Parser;
use desk_protocol::{DeskClient, DeskConfig, HostMode};
use gpui::{
    AnyWindowHandle, App, AppContext, Application, AsyncApp, Bounds, Entity, WindowBounds,
    WindowOptions, point, px, size,
};
use serde_json::json;

use super::composer_real_server_journey::http_post_json;
use crate::backend::{BackendController, ConnectionMode};
use crate::bench::BenchTracker;
use crate::cli::Args;
use crate::icons::DeskAssets;
use crate::{DeskApp, build_app_keybindings, platform_titlebar_options};

const KEPT_EXTERNAL: &str = "대화를 보관했어요. 외부에서 등록한 폴더를 보존했습니다.";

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

fn git(root: &Path, repo: &Path, args: &[&str]) {
    let done = Command::new("git")
        .env("HOME", root)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .arg("-C")
        .arg(repo)
        .args([
            "-c",
            "user.email=journey@example.invalid",
            "-c",
            "user.name=journey",
        ])
        .args(args)
        .status()
        .unwrap_or_else(|err| panic!("git {args:?}: {err}"));
    assert!(done.success(), "git {args:?} failed");
}

fn start_server(root: PathBuf, token: String) -> RealServer {
    let (home, lock_dir, data_dir, bin_dir) = (
        root.join("home"),
        root.join("lock"),
        root.join("data"),
        root.join("fake-bin"),
    );
    for dir in [&home, &lock_dir, &data_dir, &bin_dir] {
        std::fs::create_dir_all(dir).unwrap_or_else(|err| panic!("mkdir: {err}"));
    }
    let provider = bin_dir.join("claude");
    std::fs::write(
        &provider,
        "#!/bin/sh\n\
         if [ \"$1\" = \"--version\" ]; then echo '2.1.300 (Claude Code)'; exit 0; fi\n\
         if [ \"$1\" = \"auth\" ]; then echo '{\"loggedIn\":true}'; exit 0; fi\n\
         echo '{\"type\":\"result\",\"subtype\":\"success\",\"result\":\"ok\",\"session_id\":\"kept-1\"}'\n",
    )
    .unwrap_or_else(|err| panic!("write fake provider: {err}"));
    std::fs::set_permissions(&provider, std::fs::Permissions::from_mode(0o755))
        .unwrap_or_else(|err| panic!("chmod fake provider: {err}"));
    let mut child = Command::new(crate::test_server_bin::af_desk_server_bin())
        .env("HOME", &home)
        .env("AFDESK_HOME", &home)
        .env("AFDESK_TEST", "1")
        .env("AFDESK_ISOLATED_BIN_DIR", &bin_dir)
        .env("AFDESK_TEST_PROVIDER_BIN", &provider)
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
        .unwrap_or_else(|err| panic!("spawn af-desk-server: {err}"));
    let Some(stdout) = child.stdout.take() else {
        panic!("server stdout");
    };
    let mut reader = BufReader::new(stdout);
    let mut url = None;
    let mut line = String::new();
    for _ in 0..40 {
        line.clear();
        if reader.read_line(&mut line).unwrap_or(0) == 0 {
            break;
        }
        if let Ok(value) = serde_json::from_str::<serde_json::Value>(line.trim())
            && value["ready"] == true
            && let Some(found) = value["url"].as_str()
        {
            url = Some(found.to_string());
            break;
        }
    }
    let Some(url) = url else {
        let _ = child.kill();
        panic!("af-desk-server never became ready");
    };
    RealServer {
        child,
        root,
        url,
        token,
    }
}

fn start_conversation(
    server: &RealServer,
    project_id: &str,
    title: &str,
    folder: Option<&Path>,
) -> String {
    let mut body = json!({
        "projectId": project_id,
        "role": "agent",
        "provider": "claude",
        "title": title,
    });
    if let Some(folder) = folder {
        body["worktreePath"] = json!(folder.display().to_string());
    }
    let started = http_post_json(&server.url, &server.token, "/api/sessions", &body);
    started["sessionId"]
        .as_str()
        .unwrap_or_else(|| panic!("no sessionId: {started}"))
        .to_string()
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
            started.elapsed() < Duration::from_secs(20),
            "timed out waiting for {label}"
        );
        cx.background_executor()
            .timer(Duration::from_millis(25))
            .await;
    }
}

fn lists(app: &DeskApp, session_id: &str) -> bool {
    app.projects.iter().any(|project| {
        project
            .tasks
            .iter()
            .any(|task| task.session_id.as_deref() == Some(session_id))
    })
}

fn archive_from_the_list(
    cx: &mut AsyncApp,
    app: &Entity<DeskApp>,
    project_id: &str,
    session_id: &str,
) {
    app.update(cx, |app, cx| {
        app.open_task_delete_confirm(project_id, session_id, cx);
        assert!(app.pending_delete_confirm.is_some(), "no confirm dialog");
        app.confirm_pending_delete(cx);
    })
    .unwrap_or_else(|err| panic!("confirm archive: {err}"));
}

pub fn run() {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_nanos())
        .unwrap_or_default();
    let root = std::env::temp_dir().join(format!(
        "af-gpui-kept-folder-{}-{nanos}",
        std::process::id()
    ));
    let repo = root.join("repo");
    let outside = root.join("outside");
    std::fs::create_dir_all(&repo).unwrap_or_else(|err| panic!("mkdir repo: {err}"));
    git(&root, &repo, &["init", "-q", "-b", "main"]);
    git(
        &root,
        &repo,
        &["commit", "-q", "--allow-empty", "-m", "init"],
    );
    let server = start_server(root.clone(), format!("gpui-kept-folder-token-{nanos}"));
    let folder = outside.display().to_string();
    git(
        &root,
        &repo,
        &["worktree", "add", "-q", "-b", "kept-journey", &folder],
    );

    let runtime = Arc::new(
        tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .unwrap_or_else(|err| panic!("tokio runtime: {err}")),
    );
    let config = DeskConfig::new(server.url.clone(), server.token.clone())
        .unwrap_or_else(|err| panic!("DeskConfig: {err}"));
    let client = DeskClient::new(config).unwrap_or_else(|err| panic!("DeskClient: {err}"));
    runtime
        .block_on(client.complete_setup())
        .unwrap_or_else(|err| panic!("complete setup: {err}"));
    let project = http_post_json(
        &server.url,
        &server.token,
        "/api/projects",
        &json!({ "name": "kept-folder", "path": repo.display().to_string() }),
    );
    let project_id = project["project"]["id"]
        .as_str()
        .unwrap_or_else(|| panic!("no project id: {project}"))
        .to_string();
    let in_folder = start_conversation(&server, &project_id, "바깥 폴더 대화", Some(&outside));
    let in_project = start_conversation(&server, &project_id, "프로젝트 폴더 대화", None);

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
    let report = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        report(info);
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
                        size(px(1280.0), px(800.0)),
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
            let window: AnyWindowHandle = window
                .unwrap_or_else(|err| panic!("open hidden window: {err}"))
                .into();
            let Some(app) = app_slot.lock().ok().and_then(|mut slot| slot.take()) else {
                panic!("DeskApp entity");
            };
            backend.refresh_snapshot();

            cx.spawn(async move |cx: &mut AsyncApp| {
                wait_until(cx, &app, "both conversations", |app| {
                    lists(app, &in_folder) && lists(app, &in_project)
                })
                .await;

                archive_from_the_list(cx, &app, &project_id, &in_project);
                wait_until(cx, &app, "the first archive answer", |app| {
                    app.pending_archiving_session_ids.is_empty()
                })
                .await;
                app.read_with(cx, |app, _| {
                    assert_eq!(app.action_notice, None, "nothing was kept");
                })
                .unwrap_or_else(|err| panic!("read app: {err}"));

                archive_from_the_list(cx, &app, &project_id, &in_folder);
                wait_until(cx, &app, "the kept folder notice", |app| {
                    app.action_notice.is_some()
                })
                .await;
                app.read_with(cx, |app, _| {
                    assert_eq!(app.action_notice, Some((KEPT_EXTERNAL.to_string(), false)));
                })
                .unwrap_or_else(|err| panic!("read app: {err}"));
                cx.update_window(window, |_, window, cx| window.draw(cx).clear())
                    .unwrap_or_else(|err| panic!("draw the notice: {err}"));
                assert!(outside.join(".git").exists(), "the folder must stay");

                drop(server_slot.lock().ok().and_then(|mut slot| slot.take()));
                println!("kept_folder_real_server_journey: PASSED");
                std::process::exit(0);
            })
            .detach();
        });
}
