use std::cell::RefCell;
use std::collections::HashMap;
use std::io::{BufRead, BufReader};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use desk_protocol::{DeskClient, DeskConfig, HostMode, SessionStatus};
use gpui::{
    AnyWindowHandle, App, AppContext, Application, AsyncApp, Bounds, Entity, Keystroke, Pixels,
    WindowBounds, WindowOptions, point, px, size,
};
use serde_json::{Value, json};

use super::composer_real_server_journey::http_post_json;
use crate::backend::{BackendController, BackendMsg, ConnectionMode};
use crate::bench::BenchTracker;
use crate::cli::Args;
use crate::global_search_modal::GlobalSearchClickProbe;
use crate::icons::DeskAssets;
use crate::ui_components::LayoutProbe;
use crate::{CenterMode, DeskApp, build_app_keybindings};

const NAME: &str = "archive_restore_real_server_journey";
const CLIENT_ARG: &str = "--isolated-client";
const WAIT: Duration = Duration::from_secs(20);
const TICK: Duration = Duration::from_millis(20);
const OPEN: &str = "directory-open";
const RESTORE: &str = "directory-restore";
const SPRING: &str = "봄 모집 안내";
const UNSEEN: &str = "처음 보는 도우미와 나눈 대화";
const UNSEEN_PROVIDER: &str = "later-provider";
const REPLACED: &str = "폴더가 바뀐 대화";
const READING: &str = "읽다가 이어 쓸 대화";
const CLEANED: &str = "폴더가 정리된 대화";
const FOLDER_REPLACED: &str = "작업 폴더가 다른 것으로 바뀌어서 되돌릴 수 없어요.";
const VIEW_ONLY: &str = "보기 전용으로 연결돼 있어서 되돌릴 수 없어요.";

struct Server(Mutex<Option<Child>>);

impl Server {
    fn stop(&self) {
        if let Ok(mut slot) = self.0.lock()
            && let Some(mut child) = slot.take()
        {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

struct World {
    runtime: Arc<tokio::runtime::Runtime>,
    backend: Arc<BackendController>,
    server: Arc<Server>,
    owner: DeskClient,
    base_url: String,
    token: String,
    database: PathBuf,
    project: String,
    spring: String,
    unseen: String,
    replaced: String,
    reading: String,
    cleaned: String,
    current: String,
}

impl World {
    fn archived(&self, session: &str) -> Result<bool, String> {
        self.runtime
            .block_on(self.owner.get_session_snapshot(session, None))
            .map(|snapshot| snapshot.session.archived_at.is_some())
            .map_err(|err| err.to_string())
    }

    fn restores_recorded(&self, session: &str) -> Result<String, String> {
        sqlite(
            &self.database,
            &format!(
                "SELECT count(*) FROM events WHERE session_id = '{session}' \
                 AND type = 'session.updated' AND json_extract(payload, '$.archived') = 0"
            ),
        )
    }

    fn client(&self, token: &str) -> Result<DeskClient, String> {
        DeskConfig::new(&self.base_url, token)
            .and_then(DeskClient::new)
            .map_err(|err| err.to_string())
    }
}

fn check(passed: bool, label: &str) -> Result<(), String> {
    passed.then_some(()).ok_or_else(|| label.to_string())
}

fn output_of(command: &mut Command) -> Result<String, String> {
    let output = command
        .output()
        .map_err(|err| format!("{command:?}: {err}"))?;
    if !output.status.success() {
        return Err(format!(
            "{command:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
}

fn git(folder: &Path, args: &[&str]) -> Result<String, String> {
    output_of(
        Command::new("git")
            .current_dir(folder)
            .args([
                "-c",
                "user.name=fixture",
                "-c",
                "user.email=fixture@example.invalid",
            ])
            .args(args),
    )
}

fn sqlite(database: &Path, sql: &str) -> Result<String, String> {
    output_of(
        Command::new("sqlite3")
            .args(["-cmd", ".timeout 5000"])
            .arg(database)
            .arg(sql),
    )
}

fn write_provider_stub(root: &Path) -> PathBuf {
    let folder = root.join("bin");
    std::fs::create_dir_all(&folder).expect("create stub folder");
    let stub = folder.join("provider");
    let discovery = json!({
        "type": "control_response",
        "response": {
            "subtype": "success",
            "request_id": "req_1",
            "response": { "models": [{ "value": "stub-model", "displayName": "Stub" }] }
        }
    });
    std::fs::write(
        &stub,
        format!("#!/bin/sh\nread -r line\nprintf '%s\\n' '{discovery}'\n"),
    )
    .expect("write provider stub");
    std::fs::set_permissions(&stub, std::fs::Permissions::from_mode(0o755)).expect("chmod stub");
    stub
}

fn start_server(root: &Path, token: &str) -> (String, Arc<Server>) {
    let lock = root.join("lock");
    let data = root.join("data");
    for folder in [&lock, &data] {
        std::fs::create_dir_all(folder).expect("create server folder");
    }
    let stub = write_provider_stub(root);
    let mut child = Command::new(crate::test_server_bin::af_desk_server_bin())
        .env("HOME", root)
        .env("AFDESK_HOME", root)
        .env("AF_DESK_HOME", root)
        .env("XDG_CONFIG_HOME", root.join(".config"))
        .env("XDG_DATA_HOME", root.join(".local/share"))
        .env("XDG_STATE_HOME", root.join(".local/state"))
        .env("XDG_CACHE_HOME", root.join(".cache"))
        .env("AF_DESK_TEST_HOME", root.join(".af-desk-test"))
        .env(
            "AFDESK_TAILSCALE_BIN",
            "/nonexistent/af-privacy-guard-tailscale",
        )
        .env("AFDESK_TEST", "1")
        .env_remove("AF_BIN")
        .env("AGENT_FLOW_STATE_ROOT", &data)
        .env("AFDESK_DISABLE_LIVE_MODEL_DISCOVERY", "1")
        .env("AFDESK_DISABLE_ROUTINE_SCHEDULER", "1")
        .env("AFDESK_DISABLE_STORAGE_MAINTENANCE", "1")
        .env("AFDESK_TEST_PROVIDER_BIN", &stub)
        .env("AFDESK_TEST_DISCOVERY_BIN_CLAUDE", &stub)
        .env("AFDESK_TEST_DISCOVERY_BIN_CODEX", root.join("absent-codex"))
        .env("AFDESK_TEST_DISCOVERY_BIN_AGY", root.join("absent-agy"))
        .env("AFDESK_TOKEN", token)
        .args(["--host", "127.0.0.1", "--port", "0"])
        .arg("--lock-home")
        .arg(&lock)
        .arg("--data-dir")
        .arg(&data)
        .arg("--migrations-dir")
        .arg(crate::test_server_bin::migrations_dir())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()
        .expect("spawn af-desk-server");
    let stdout = child.stdout.take().expect("server stdout");
    let server = Arc::new(Server(Mutex::new(Some(child))));
    let on_panic = Arc::clone(&server);
    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        on_panic.stop();
        default_hook(info);
        std::process::exit(1);
    }));
    let url = BufReader::new(stdout)
        .lines()
        .take(40)
        .map_while(Result::ok)
        .filter_map(|line| serde_json::from_str::<Value>(line.trim()).ok())
        .find(|line| line["ready"] == true)
        .and_then(|line| line["url"].as_str().map(str::to_string))
        .expect("af-desk-server did not report a url");
    (url, server)
}

fn created_id(created: &Value) -> String {
    created["sessionId"]
        .as_str()
        .or_else(|| created["session"]["id"].as_str())
        .or_else(|| created["project"]["id"].as_str())
        .or_else(|| created["id"].as_str())
        .unwrap_or_else(|| panic!("no id in {created}"))
        .to_string()
}

fn view_only_token(base_url: &str, owner_token: &str) -> String {
    let issued = http_post_json(
        base_url,
        owner_token,
        "/api/network/mobile-pair",
        &json!({ "allowLoopback": true, "scope": "mobile:readonly" }),
    );
    let exchanged = http_post_json(
        base_url,
        "",
        "/api/auth/pair/exchange",
        &json!({
            "code": issued["code"],
            "deviceName": "view-only",
            "platform": "ios",
            "scope": "mobile:readonly",
            "env": issued["environmentId"]
        }),
    );
    exchanged["sessionToken"]
        .as_str()
        .unwrap_or_else(|| panic!("no view-only token in {exchanged}"))
        .to_string()
}

fn build_world(root: &Path, ui_tx: async_channel::Sender<BackendMsg>) -> Result<World, String> {
    let token = "archive-restore-owner-token-0123456789abcdef".to_string();
    let (base_url, server) = start_server(root, &token);
    let runtime = Arc::new(tokio::runtime::Runtime::new().map_err(|err| err.to_string())?);
    let owner = DeskConfig::new(&base_url, &token)
        .and_then(DeskClient::new)
        .map_err(|err| err.to_string())?;
    runtime
        .block_on(owner.complete_setup())
        .map_err(|err| err.to_string())?;

    let workspace = root.join("workspace");
    std::fs::create_dir_all(&workspace).map_err(|err| err.to_string())?;
    git(&workspace, &["init", "-q"])?;
    git(
        &workspace,
        &["commit", "-q", "--allow-empty", "-m", "start"],
    )?;
    let project = created_id(&http_post_json(
        &base_url,
        &token,
        "/api/projects",
        &json!({ "name": "모집 준비", "source": { "type": "local", "path": workspace } }),
    ));
    let conversation = |title: &str, folder: Option<&Path>| {
        let mut body = json!({
            "projectId": project, "provider": "claude", "role": "agent",
            "title": title, "purpose": title, "createWorktree": false
        });
        if let Some(folder) = folder {
            body["cwd"] = json!(folder);
            body["worktreePath"] = json!(folder);
        }
        created_id(&http_post_json(&base_url, &token, "/api/sessions", &body))
    };
    let folder = root.join("work-folder");
    let folder_arg = folder.to_string_lossy().into_owned();
    git(
        &workspace,
        &["worktree", "add", "-q", "--detach", &folder_arg, "HEAD"],
    )?;
    let spring = conversation(SPRING, None);
    let unseen = conversation(UNSEEN, None);
    let replaced = conversation(REPLACED, Some(&folder));
    let reading = conversation(READING, None);
    let rested = |id: &str| -> Result<PathBuf, String> {
        let started = Instant::now();
        loop {
            let session = runtime
                .block_on(owner.get_session_snapshot(id, None))
                .map_err(|err| err.to_string())?
                .session;
            if !matches!(
                session.status,
                SessionStatus::Created
                    | SessionStatus::Queued
                    | SessionStatus::Starting
                    | SessionStatus::Running
            ) {
                return Ok(PathBuf::from(session.worktree_path.unwrap_or_default()));
            }
            check(started.elapsed() < WAIT, "a turn did not end")?;
            std::thread::sleep(TICK);
        }
    };
    let source = conversation("이어 줄 대화", None);
    http_post_json(
        &base_url,
        &token,
        &format!("/api/sessions/{source}/messages"),
        &json!({ "text": "모집 문구를 봐 주세요" }),
    );
    rested(&source)?;
    let cleaned = created_id(&http_post_json(
        &base_url,
        &token,
        &format!("/api/sessions/{source}/handoff"),
        &json!({ "provider": "claude", "title": CLEANED, "note": "이어서 봐 주세요" }),
    ));
    let cleaned_folder = rested(&cleaned)?;
    check(
        cleaned_folder.is_dir(),
        "the server must make a folder for the conversation that goes on",
    )?;
    for id in [&spring, &unseen, &replaced, &reading, &cleaned] {
        runtime
            .block_on(owner.archive_session(id, false))
            .map_err(|err| err.to_string())?;
    }
    let mut current = String::new();
    for number in 1..=crate::task_pane::SIDEBAR_TASK_PREVIEW_LIMIT {
        current = conversation(&format!("요즘 대화 {number}"), None);
    }
    check(
        folder.exists() && !cleaned_folder.exists(),
        "the server must clean only the folder it made",
    )?;
    std::fs::rename(&folder, root.join("moved-work-folder")).map_err(|err| err.to_string())?;
    std::fs::create_dir(&folder).map_err(|err| err.to_string())?;
    let database = root.join("data/agentflow.db");
    sqlite(
        &database,
        &format!("UPDATE sessions SET provider = '{UNSEEN_PROVIDER}' WHERE id = '{unseen}'"),
    )?;
    Ok(World {
        backend: Arc::new(BackendController::new(Arc::clone(&runtime), ui_tx)),
        runtime,
        server,
        owner,
        base_url,
        token,
        database,
        project,
        spring,
        unseen,
        replaced,
        reading,
        cleaned,
        current,
    })
}

struct Stage<'a> {
    cx: &'a mut AsyncApp,
    window: AnyWindowHandle,
    app: Entity<DeskApp>,
    clicks: GlobalSearchClickProbe,
    sidebar: LayoutProbe,
    thread: LayoutProbe,
}

impl Stage<'_> {
    fn read<T>(&mut self, read: impl FnOnce(&DeskApp, &App) -> T) -> Result<T, String> {
        self.app
            .read_with(self.cx, read)
            .map_err(|err| err.to_string())
    }

    fn update<T>(
        &mut self,
        update: impl FnOnce(&mut DeskApp, &mut gpui::Context<DeskApp>) -> T,
    ) -> Result<T, String> {
        self.app
            .update(self.cx, update)
            .map_err(|err| err.to_string())
    }

    fn draw(&mut self) -> Result<(), String> {
        for probe in [&self.sidebar, &self.thread] {
            probe.lock().map_err(|err| err.to_string())?.clear();
        }
        self.window
            .update(self.cx, |_, window, cx| window.draw(cx).clear())
            .map_err(|err| err.to_string())
    }

    async fn until(
        &mut self,
        label: &str,
        reached: impl Fn(&DeskApp, &App) -> bool,
    ) -> Result<(), String> {
        let started = Instant::now();
        loop {
            self.draw()?;
            if self.read(&reached)? {
                return Ok(());
            }
            if started.elapsed() >= WAIT {
                let seen = self.read(|app, cx| {
                    format!(
                        "open={} rows={:?} current={:?} notice={:?}",
                        app.show_global_search_modal,
                        app.global_search_modal.read(cx).directory_lines(),
                        app.active_session_id,
                        app.action_notice
                    )
                })?;
                return Err(format!("timed out waiting for {label}: {seen}"));
            }
            self.cx.background_executor().timer(TICK).await;
        }
    }

    fn key(&mut self, name: &str) -> Result<(), String> {
        let stroke = Keystroke::parse(name).map_err(|err| err.to_string())?;
        self.draw()?;
        self.window
            .update(self.cx, |_, window, cx| {
                window.dispatch_keystroke(stroke, cx);
            })
            .map_err(|err| err.to_string())
    }

    fn lines(&mut self) -> Result<Vec<String>, String> {
        self.read(|app, cx| app.global_search_modal.read(cx).directory_lines())
    }

    fn choose(&mut self, title: &str) -> Result<String, String> {
        let lines = self.lines()?;
        let at = lines
            .iter()
            .position(|line| line.starts_with(&format!("{title} | ")))
            .ok_or_else(|| format!("{title} is not in the archive: {lines:?}"))?;
        self.key("home")?;
        for _ in 0..at {
            self.key("down")?;
        }
        let selected = self.read(|app, cx| app.global_search_modal.read(cx).selected_index())?;
        check(
            selected == at,
            &format!("the keyboard chose row {selected}, not {at}"),
        )?;
        self.draw()?;
        Ok(lines[at].clone())
    }

    fn press(&mut self, button: &str, times: usize) -> Result<(), String> {
        let handler = self
            .clicks
            .borrow()
            .get(button)
            .cloned()
            .ok_or_else(|| format!("the chosen row has no {button} button"))?;
        self.window
            .update(self.cx, |_, window, cx| {
                for _ in 0..times {
                    handler(window, cx);
                }
            })
            .map_err(|err| err.to_string())
    }

    fn placed(&self, probe: &LayoutProbe, id: &'static str) -> Option<Bounds<Pixels>> {
        probe.lock().ok()?.get(id).copied()
    }

    async fn connect(&mut self, world: &World, token: &str) -> Result<(), String> {
        let mode = ConnectionMode::Local {
            is_standalone: true,
            identity: None,
        };
        world
            .backend
            .connect_client_with_mode(world.client(token)?, mode.clone());
        let generation = world.backend.connection_generation();
        world
            .backend
            .ui_tx
            .try_send(BackendMsg::ServerReady {
                generation,
                auto_discovered: false,
                connection_mode: mode,
                initial_host_mode: Some(HostMode::Normal),
            })
            .map_err(|err| err.to_string())?;
        self.until("the project from the real server", |app, cx| {
            app.surface_state.connection.connected
                && app.thread_pane.read(cx).send_connection() == Some(generation)
                && app.has_project(&world.project)
                && app.sessions_meta.contains_key(&world.current)
        })
        .await?;
        world
            .backend
            .ui_tx
            .try_send(BackendMsg::SelectSession(world.current.clone()))
            .map_err(|err| err.to_string())?;
        self.until("the current conversation", |app, cx| {
            app.center_mode == CenterMode::Project
                && app.active_project_id.as_deref() == Some(world.project.as_str())
                && app.active_session_id.as_deref() == Some(world.current.as_str())
                && app.thread_pane.read(cx).displayed_session_id.as_deref()
                    == Some(world.current.as_str())
        })
        .await
    }

    async fn open_archive(&mut self, count: usize) -> Result<(), String> {
        self.update(|app, cx| {
            app.action_notice = None;
            app.open_project_archive(cx);
        })?;
        self.until("the archive list", |app, cx| {
            app.show_global_search_modal
                && app.global_search_modal.read(cx).directory_count() == Some(count)
        })
        .await
    }

    async fn close_archive(&mut self) -> Result<(), String> {
        self.key("escape")?;
        self.until("the archive list to close", |app, _| {
            !app.show_global_search_modal
        })
        .await
    }
}

fn row_says(app: &DeskApp, cx: &App, title: &str, reason: &str) -> bool {
    let line = format!("{title} | {reason}");
    app.global_search_modal
        .read(cx)
        .directory_lines()
        .contains(&line)
}

fn listed(app: &DeskApp, cx: &App, session: &str) -> bool {
    app.task_pane.read(cx).projects.iter().any(|project| {
        project
            .tasks
            .iter()
            .any(|task| task.session_id.as_deref() == Some(session))
    })
}

async fn a_restored_conversation_shows_in_the_list_at_once(
    stage: &mut Stage<'_>,
    world: &World,
) -> Result<(), String> {
    stage.open_archive(5).await?;
    stage.update(|app, cx| {
        app.task_pane.update(cx, |pane, cx| {
            pane.toggle_project_collapse(&world.project, cx);
        });
    })?;
    check(
        stage.read(|app, cx| {
            let pane = app.task_pane.read(cx);
            pane.collapsed_projects.contains(&world.project)
                && !pane.expanded_overflow_projects.contains(&world.project)
        })?,
        "the project must start folded",
    )?;
    stage.choose(SPRING)?;
    stage.press(RESTORE, 2)?;
    stage
        .until("the restored conversation in the list", |app, cx| {
            app.global_search_modal.read(cx).directory_count() == Some(4)
                && listed(app, cx, &world.spring)
        })
        .await?;
    check(
        !world.archived(&world.spring)?,
        "the server must restore it",
    )?;
    check(
        stage.read(|app, cx| {
            let pane = app.task_pane.read(cx);
            let place = pane.projects.iter().find_map(|project| {
                project
                    .tasks
                    .iter()
                    .position(|task| task.session_id.as_deref() == Some(world.spring.as_str()))
            });
            place.is_some_and(|place| place >= crate::task_pane::SIDEBAR_TASK_PREVIEW_LIMIT)
                && !pane.collapsed_projects.contains(&world.project)
                && pane.expanded_overflow_projects.contains(&world.project)
                && app.active_session_id.as_deref() == Some(world.current.as_str())
        })?,
        "the project and its hidden rows must open and the current conversation must stay",
    )?;
    let started = Instant::now();
    loop {
        stage.draw()?;
        let row = stage.placed(&stage.sidebar, "sidebar-shown-task");
        let region = stage.placed(&stage.sidebar, "sidebar-scroll-region");
        if let (Some(row), Some(region)) = (row, region)
            && row.size.width > px(0.0)
            && row.size.height > px(0.0)
            && row.left() >= region.left() - px(1.0)
            && row.right() <= region.right() + px(1.0)
            && row.top() >= region.top() - px(1.0)
            && row.bottom() <= region.bottom() + px(1.0)
        {
            break;
        }
        check(
            started.elapsed() < WAIT,
            &format!("the restored row is not in view: {row:?} in {region:?}"),
        )?;
        stage.cx.background_executor().timer(TICK).await;
    }
    let note = format!("{SPRING} 대화를 되돌렸어요. 대화 목록에서 열 수 있어요.");
    let lines = stage.lines()?;
    check(
        lines.contains(&note),
        &format!("the archive must say what happened: {lines:?}"),
    )?;
    stage
        .cx
        .background_executor()
        .timer(Duration::from_millis(500))
        .await;
    let recorded = world.restores_recorded(&world.spring)?;
    check(
        recorded == "1",
        &format!("two presses must send one request, the server recorded {recorded}"),
    )
}

async fn a_provider_the_app_has_not_seen_restores_the_same_way(
    stage: &mut Stage<'_>,
    world: &World,
) -> Result<(), String> {
    let line = stage.choose(UNSEEN)?;
    check(
        line.contains(UNSEEN_PROVIDER),
        &format!("the provider name must stay as it is: {line}"),
    )?;
    stage.press(RESTORE, 1)?;
    stage
        .until("the conversation of the unseen provider", |app, cx| {
            app.global_search_modal.read(cx).directory_count() == Some(3)
                && listed(app, cx, &world.unseen)
        })
        .await?;
    check(
        !world.archived(&world.unseen)?,
        "the server must restore it",
    )
}

async fn a_conversation_whose_folder_was_cleaned_can_be_restored(
    stage: &mut Stage<'_>,
    world: &World,
) -> Result<(), String> {
    let line = stage.choose(CLEANED)?;
    check(
        line.contains("작업 폴더는 정리됨"),
        &format!("the row must say that the folder is gone: {line}"),
    )?;
    stage.press(RESTORE, 1)?;
    stage
        .until("the conversation whose folder was cleaned", |app, cx| {
            app.global_search_modal.read(cx).directory_count() == Some(2)
                && listed(app, cx, &world.cleaned)
        })
        .await?;
    check(
        !world.archived(&world.cleaned)?,
        "the server must restore it",
    )
}

async fn a_refused_restore_keeps_the_row_and_says_why(
    stage: &mut Stage<'_>,
    world: &World,
) -> Result<(), String> {
    stage.choose(REPLACED)?;
    stage.press(RESTORE, 1)?;
    stage
        .until("the reason in the row", |app, cx| {
            row_says(app, cx, REPLACED, FOLDER_REPLACED)
                && app.global_search_modal.read(cx).directory_count() == Some(2)
        })
        .await?;
    check(world.archived(&world.replaced)?, "it must stay archived")?;

    stage.update(|app, _| app.action_notice = None)?;
    stage.choose(REPLACED)?;
    stage.press(RESTORE, 1)?;
    stage.key("escape")?;
    stage
        .until("the reason after the archive closed", |app, _| {
            !app.show_global_search_modal
                && app.action_notice == Some((FOLDER_REPLACED.to_string(), true))
        })
        .await?;
    check(world.archived(&world.replaced)?, "it must stay archived")
}

async fn an_opened_conversation_is_read_only_until_it_is_restored(
    stage: &mut Stage<'_>,
    world: &World,
) -> Result<(), String> {
    stage.open_archive(2).await?;
    stage.choose(READING)?;
    stage.press(OPEN, 1)?;
    stage
        .until("the archived conversation to read", |app, cx| {
            let pane = app.thread_pane.read(cx);
            !app.show_global_search_modal
                && app.active_session_id.as_deref() == Some(world.reading.as_str())
                && pane.displayed_session_id.as_deref() == Some(world.reading.as_str())
                && pane.is_session_archived()
                && !pane.controls_ready()
        })
        .await?;
    check(
        stage
            .placed(&stage.thread, "thread-archive-notice")
            .is_some()
            && stage.placed(&stage.thread, "thread-send-btn").is_none(),
        "an archived conversation must show the notice and no send button",
    )?;
    check(
        stage.read(|app, cx| {
            app.thread_pane
                .read(cx)
                .archive_notice()
                .contains("보관을 해제")
        })?,
        "the notice must say how to use the conversation again",
    )?;
    check(
        world.archived(&world.reading)?,
        "reading must not restore it",
    )?;

    stage.open_archive(2).await?;
    stage.choose(READING)?;
    stage.press(RESTORE, 1)?;
    stage
        .until("the open conversation to become usable", |app, cx| {
            let pane = app.thread_pane.read(cx);
            app.global_search_modal.read(cx).directory_count() == Some(1)
                && app.active_session_id.as_deref() == Some(world.reading.as_str())
                && !pane.is_session_archived()
                && pane.controls_ready()
        })
        .await?;
    stage.close_archive().await?;
    check(
        stage
            .placed(&stage.thread, "thread-archive-notice")
            .is_none()
            && stage.placed(&stage.thread, "thread-send-btn").is_some(),
        "a restored conversation must show the send button and no notice",
    )?;
    let project_only = stage.update(|app, cx| {
        app.thread_pane.update(cx, |pane, _| {
            pane.session_archived = true;
            let notice = pane.archive_notice();
            pane.session_archived = false;
            notice
        })
    })?;
    check(
        project_only.contains("프로젝트가 보관돼") && !project_only.contains("해제"),
        &format!("an archived project has nothing to restore here: {project_only}"),
    )?;
    check(
        !world.archived(&world.reading)?,
        "the server must restore it",
    )
}

async fn a_view_only_connection_says_why(
    stage: &mut Stage<'_>,
    world: &World,
) -> Result<(), String> {
    let token = view_only_token(&world.base_url, &world.token);
    stage.connect(world, &token).await?;
    stage.open_archive(1).await?;
    stage.choose(REPLACED)?;
    stage.press(RESTORE, 1)?;
    stage
        .until("the view-only reason in the row", |app, cx| {
            row_says(app, cx, REPLACED, VIEW_ONLY)
        })
        .await?;
    check(world.archived(&world.replaced)?, "it must stay archived")?;
    stage.close_archive().await
}

async fn a_restored_session_with_held_queue_shows_guidance_without_auto_send(
    stage: &mut Stage<'_>,
    world: &World,
) -> Result<(), String> {
    let held_title = "대기 말 보관 대화";
    let held_session = created_id(&http_post_json(
        &world.base_url,
        &world.token,
        "/api/sessions",
        &json!({
            "projectId": world.project,
            "provider": "claude",
            "role": "agent",
            "title": held_title,
            "purpose": held_title,
            "createWorktree": false
        }),
    ));
    sqlite(
        &world.database,
        &format!(
            "INSERT INTO queued_messages (id, session_id, input, created_at) VALUES \
             ('qm-archive-held-1', '{held_session}', '{{\"text\":\"보관 전 남겨둔 말\"}}', '2026-12-20T00:00:00.000Z')"
        ),
    )?;
    world
        .runtime
        .block_on(world.owner.archive_session(&held_session, false))
        .map_err(|err| err.to_string())?;
    let parked_db_state = sqlite(
        &world.database,
        "SELECT held_state FROM queued_messages WHERE id = 'qm-archive-held-1'",
    )?;
    check(
        parked_db_state == "archived_leftover",
        &format!("archive must park queued message as archived_leftover: {parked_db_state:?}"),
    )?;
    let parked = world
        .runtime
        .block_on(world.owner.list_session_queue(&held_session))
        .map_err(|err| err.to_string())?;
    check(
        parked.len() == 1 && !parked[0].is_held(),
        &format!("server shapes archived_leftover without wire held state: {parked:?}"),
    )?;

    stage.connect(world, &world.token).await?;
    stage.open_archive(2).await?;
    stage.choose(held_title)?;
    stage.press(RESTORE, 1)?;
    stage
        .until("the idle-queue restore notice", |app, cx| {
            app.global_search_modal
                .read(cx)
                .directory_lines()
                .iter()
                .any(|line| {
                    line.contains(held_title)
                        && line.contains("대기 중인 말 1건")
                        && line.contains("진행 중인 답이 없어 자동 전송되지 않아요")
                })
        })
        .await?;
    let after_unarchive_db_state = sqlite(
        &world.database,
        "SELECT held_state FROM queued_messages WHERE id = 'qm-archive-held-1'",
    )?;
    let after_unarchive = world
        .runtime
        .block_on(world.owner.list_session_queue(&held_session))
        .map_err(|err| err.to_string())?;
    check(
        after_unarchive_db_state == "archived_leftover" && after_unarchive.len() == 1,
        &format!(
            "unarchive must preserve queued message without auto-dispatch: db={after_unarchive_db_state:?} wire={after_unarchive:?}"
        ),
    )?;
    stage.close_archive().await?;
    world
        .backend
        .ui_tx
        .try_send(BackendMsg::SelectSession(held_session.clone()))
        .map_err(|err| err.to_string())?;
    stage
        .until(
            "the idle queued message loaded in thread pane",
            |app, cx| {
                let pane = app.thread_pane.read(cx);
                pane.displayed_session_id.as_deref() == Some(held_session.as_str())
                    && pane.queued_messages.len() == 1
            },
        )
        .await?;
    let (is_running, has_held) = stage.read(|app, cx| {
        let pane = app.thread_pane.read(cx);
        (
            crate::thread_pane::can_interrupt_session(&pane.session_status),
            pane.queued_messages.iter().any(|m| m.is_held()),
        )
    })?;
    check(
        !is_running && !has_held,
        "unarchived leftover-queue session must be idle without wire held state",
    )?;
    check(
        !crate::ui_components::nara::should_show_queued_after_turn(is_running),
        "after-turn action must be hidden when idle",
    )?;
    stage.draw()?;
    check(
        stage
            .placed(&stage.thread, "thread-queue-idle-guide")
            .is_some()
            && stage
                .placed(&stage.thread, "thread-queue-send-now-warning")
                .is_none(),
        "idle queued-message session must render idle guidance and no send-now warning",
    )?;
    check(
        crate::thread_pane::queue_tray_guidance_lines(
            true,
            has_held,
            is_running,
            true,
            crate::ui_components::nara::NaraDisplayLang::Ko,
        ) == vec![(
            "thread-queue-idle-guide",
            crate::thread_pane::QUEUE_IDLE_GUIDE_KO,
        )],
        "idle queued-message session must expose idle guidance copy",
    )?;
    check(
        crate::thread_pane::queue_tray_guidance_lines(
            true,
            true,
            true,
            true,
            crate::ui_components::nara::NaraDisplayLang::Ko,
        ) == vec![
            (
                "thread-queue-send-now-warning",
                crate::thread_pane::QUEUE_SEND_NOW_WARNING_KO,
            ),
            (
                "thread-queue-idle-guide",
                crate::thread_pane::QUEUE_HELD_GUIDE_KO,
            ),
        ],
        "running held-queue session must expose both interrupt warning and held guidance",
    )?;
    Ok(())
}

async fn a_side_chat_delivery_preserves_draft_and_blocks_archived_parent(
    stage: &mut Stage<'_>,
    world: &World,
) -> Result<(), String> {
    let parent_id = created_id(&http_post_json(
        &world.base_url,
        &world.token,
        "/api/sessions",
        &json!({
            "projectId": world.project,
            "provider": "claude",
            "role": "agent",
            "title": "본 대화 테스트",
            "purpose": "본 대화 테스트",
            "createWorktree": false
        }),
    ));
    let started = world
        .runtime
        .block_on(world.owner.start_side_chat(
            &parent_id,
            &desk_protocol::StartSideChatRequest {
                question: None,
                turn_id: None,
            },
        ))
        .map_err(|err| err.to_string())?;
    let side_id = started.session_id;
    let side_snap = world
        .runtime
        .block_on(world.owner.get_session_snapshot(&side_id, None))
        .map_err(|err| err.to_string())?;
    let root_thread_id = side_snap
        .threads
        .iter()
        .find(|t| t.parent_thread_id.is_none())
        .map(|t| t.id.clone())
        .ok_or_else(|| "side chat root thread missing".to_string())?;
    sqlite(
        &world.database,
        &format!(
            "INSERT INTO turns (session_id, id, thread_id, status, started_at, completed_at) VALUES \
             ('{side_id}', 'turn-sc-done', '{root_thread_id}', 'completed', '2026-12-20T00:00:00.000Z', '2026-12-20T00:00:01.000Z'); \
             INSERT INTO items (session_id, id, thread_id, turn_id, position, kind, status, data, created_at, updated_at) VALUES \
             ('{side_id}', 'item-sc-answer', '{root_thread_id}', 'turn-sc-done', 1, 'assistant_message', 'completed', \
              '{{\"id\":\"item-sc-answer\",\"kind\":\"assistant_message\",\"status\":\"completed\",\"text\":\"사이드 핵심 결론\"}}', \
              '2026-12-20T00:00:01.000Z', '2026-12-20T00:00:01.000Z');"
        ),
    )?;
    check(
        side_snap
            .session
            .forked_from
            .as_ref()
            .and_then(|f| f.kind.as_deref())
            == Some("side_chat")
            && side_snap
                .session
                .forked_from
                .as_ref()
                .map(|f| f.session_id.as_str())
                == Some(parent_id.as_str()),
        "server side-chat snapshot must preserve forkedFrom parent linkage",
    )?;

    stage.connect(world, &world.token).await?;
    stage
        .until("side chat metadata synced", |app, _| {
            app.sessions_meta.contains_key(&parent_id) && app.sessions_meta.contains_key(&side_id)
        })
        .await?;
    world
        .backend
        .ui_tx
        .try_send(BackendMsg::SelectSession(parent_id.clone()))
        .map_err(|err| err.to_string())?;
    stage
        .until("parent session active", |app, cx| {
            app.active_session_id.as_deref() == Some(parent_id.as_str())
                && app.thread_pane.read(cx).displayed_session_id.as_deref()
                    == Some(parent_id.as_str())
        })
        .await?;
    stage.update(|app, cx| {
        app.thread_pane.update(cx, |pane, _| {
            crate::project_home_starters::set_composer_text_cursor_end(
                &mut pane.composer,
                "기존 초안",
            );
        });
        app.checkpoint_thread_draft(cx);
    })?;
    world
        .backend
        .ui_tx
        .try_send(BackendMsg::SelectSession(side_id.clone()))
        .map_err(|err| err.to_string())?;
    stage
        .until("side chat session active", |app, cx| {
            let pane = app.thread_pane.read(cx);
            app.active_session_id.as_deref() == Some(side_id.as_str())
                && pane.displayed_session_id.as_deref() == Some(side_id.as_str())
                && !pane.show_header
                && pane.side_chat_completed_answer.as_deref() == Some("사이드 핵심 결론")
                && app.side_chat_sessions.contains(&side_id)
                && app.side_chat_parents.get(&side_id).map(String::as_str)
                    == Some(parent_id.as_str())
        })
        .await?;
    stage.draw()?;
    check(
        stage
            .placed(&stage.thread, "thread-side-chat-readonly-badge")
            .is_some()
            && stage
                .placed(&stage.thread, "thread-side-chat-add-to-parent")
                .is_some(),
        "side chat bar and add-to-parent button must render with show_header disabled",
    )?;
    let clicked =
        stage.read(|app, cx| app.thread_pane.read(cx).trigger_side_chat_add_to_parent())?;
    check(clicked, "add-to-parent button handler must be enabled")?;
    stage
        .until("side chat answer added to parent draft", |app, cx| {
            app.active_session_id.as_deref() == Some(parent_id.as_str())
                && app.thread_pane.read(cx).composer.text() == "기존 초안\n\n사이드 핵심 결론"
                && app.action_notice == Some(("본 대화 입력창에 넣었어요".to_string(), false))
        })
        .await?;

    world
        .runtime
        .block_on(world.owner.archive_session(&parent_id, false))
        .map_err(|err| err.to_string())?;
    world.backend.refresh_snapshot();
    stage
        .until("archived parent synced from real server", |app, _| {
            app.sessions_meta
                .get(&parent_id)
                .is_some_and(|meta| meta.archived)
                || !app.sessions_meta.contains_key(&parent_id)
        })
        .await?;
    world
        .backend
        .ui_tx
        .try_send(BackendMsg::SelectSession(side_id.clone()))
        .map_err(|err| err.to_string())?;
    stage
        .until("side chat active again with blocked parent", |app, cx| {
            let pane = app.thread_pane.read(cx);
            app.active_session_id.as_deref() == Some(side_id.as_str())
                && pane.displayed_session_id.as_deref() == Some(side_id.as_str())
                && pane.side_chat_parent_blocked_reason
                    == Some("본 대화를 보관해서 넣을 수 없어요.")
        })
        .await?;
    stage.draw()?;
    check(
        stage
            .placed(&stage.thread, "thread-side-chat-blocked-reason")
            .is_some(),
        "archived parent must render blocked reason bar below side chat bar",
    )?;
    let blocked_reason =
        stage.read(|app, cx| app.thread_pane.read(cx).side_chat_parent_blocked_reason)?;
    check(
        blocked_reason == Some("본 대화를 보관해서 넣을 수 없어요."),
        &format!(
            "archived parent must show exact archived reason, not unknown: {blocked_reason:?}"
        ),
    )?;
    let blocked_click =
        stage.read(|app, cx| app.thread_pane.read(cx).trigger_side_chat_add_to_parent())?;
    check(
        !blocked_click,
        "add-to-parent button must refuse when parent is archived",
    )?;
    let _ = world
        .runtime
        .block_on(world.owner.unarchive_session(&parent_id));
    Ok(())
}

async fn a_lost_connection_says_why(stage: &mut Stage<'_>, world: &World) -> Result<(), String> {
    stage.connect(world, &world.token).await?;
    stage.open_archive(1).await?;
    stage.choose(REPLACED)?;
    world.server.stop();
    stage.press(RESTORE, 1)?;
    stage
        .until("the connection reason", |app, cx| {
            let reasons = [
                "서버에 연결하지 못했어요. 연결을 확인하고 다시 눌러 주세요.",
                "서버에 연결한 뒤 다시 눌러 주세요.",
            ];
            reasons.iter().any(|reason| {
                row_says(app, cx, REPLACED, reason)
                    || app.action_notice == Some((reason.to_string(), true))
            })
        })
        .await
}

async fn walk(stage: &mut Stage<'_>, world: &World) -> Result<(), String> {
    let (clicks, sidebar, thread) = (
        Rc::clone(&stage.clicks),
        stage.sidebar.clone(),
        stage.thread.clone(),
    );
    stage.update(|app, cx| {
        app.global_search_modal
            .update(cx, |modal, _| modal.click_probe = Some(clicks));
        app.task_pane
            .update(cx, |pane, _| pane.layout_probe = Some(sidebar));
        app.thread_pane
            .update(cx, |pane, _| pane.layout_probe = Some(thread));
    })?;
    stage.connect(world, &world.token).await?;
    a_restored_conversation_shows_in_the_list_at_once(stage, world).await?;
    a_provider_the_app_has_not_seen_restores_the_same_way(stage, world).await?;
    a_conversation_whose_folder_was_cleaned_can_be_restored(stage, world).await?;
    a_refused_restore_keeps_the_row_and_says_why(stage, world).await?;
    an_opened_conversation_is_read_only_until_it_is_restored(stage, world).await?;
    a_view_only_connection_says_why(stage, world).await?;
    a_restored_session_with_held_queue_shows_guidance_without_auto_send(stage, world).await?;
    a_side_chat_delivery_preserves_draft_and_blocks_archived_parent(stage, world).await?;
    a_lost_connection_says_why(stage, world).await
}

fn run_client(root: &Path) {
    let (ui_tx, ui_rx) = async_channel::unbounded();
    let world = build_world(root, ui_tx).unwrap_or_else(|err| panic!("prepare: {err}"));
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
            let backend = Arc::clone(&world.backend);
            let handle = cx
                .open_window(
                    WindowOptions {
                        window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                            point(px(0.0), px(0.0)),
                            size(px(1280.0), px(800.0)),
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
                    clicks: Rc::new(RefCell::new(HashMap::new())),
                    sidebar: LayoutProbe::default(),
                    thread: LayoutProbe::default(),
                };
                let outcome = walk(&mut stage, &world).await;
                world.server.stop();
                if let Err(err) = &outcome {
                    eprintln!("{NAME}: {err}");
                }
                std::process::exit(i32::from(outcome.is_err()));
            })
            .detach();
        });
}

pub fn run() {
    if std::env::args().any(|arg| arg == CLIENT_ARG) {
        let root = std::env::var_os("AFDESK_HOME").expect("isolated home");
        return run_client(&PathBuf::from(root).join("server"));
    }
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let root = std::env::temp_dir().join(format!("af-archive-{}-{stamp}", std::process::id()));
    std::fs::create_dir_all(root.join("server")).expect("create isolated home");
    let status = Command::new(std::env::current_exe().expect("journey executable"))
        .arg(CLIENT_ARG)
        .env("HOME", &root)
        .env("AFDESK_HOME", &root)
        .env("AF_DESK_HOME", &root)
        .env("AF_DESK_TEST_HOME", root.join(".af-desk-test"))
        .env("XDG_CONFIG_HOME", root.join(".config"))
        .env("XDG_DATA_HOME", root.join(".local/share"))
        .env("XDG_STATE_HOME", root.join(".local/state"))
        .env("XDG_CACHE_HOME", root.join(".cache"))
        .env("NO_PROXY", "127.0.0.1,localhost,::1")
        .env("no_proxy", "127.0.0.1,localhost,::1")
        .status();
    let _ = std::fs::remove_dir_all(&root);
    let passed = status.as_ref().is_ok_and(|status| status.success());
    println!("test {NAME} ... {}", if passed { "ok" } else { "FAILED" });
    if !passed {
        eprintln!("{NAME} ended with {status:?}");
        std::process::exit(1);
    }
}
