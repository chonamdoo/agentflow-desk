use std::io::{Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use desk_protocol::{DeskClient, DeskConfig, HostMode};
use gpui::{
    AnyWindowHandle, AppContext, AsyncApp, Bounds, Entity, Point, WindowBounds, WindowOptions, px,
    size,
};
use serde_json::{Value, json};

use crate::backend::{BackendController, ConnectionMode};
use crate::bench::BenchTracker;
use crate::cli::Args;
use crate::diff_pane::InspectorTab;
use crate::icons::DeskAssets;
use crate::scenarios::session_question_answer_real_server_journey::{
    HOST_TOKEN, Journey, draw_window, http_json, make_temp_dir, seed_settings,
    start_isolated_server, wait_for,
};
use crate::theme::work_panel_layout::SIDE_PANEL_MIN_WINDOW;
use crate::thread_pane::slash_commands::{SPLIT_NEEDS_TASK_KO, SPLIT_NOT_SUPPORTED_KO};
use crate::work_panel::WorkPanelEvent;
use crate::{CenterMode, DeskApp, build_app_keybindings, platform_titlebar_options};

const WAIT: Duration = Duration::from_secs(20);
const WINDOW_HEIGHT: f32 = 900.0;

#[derive(Default)]
struct ContractState {
    enabled: AtomicBool,
    boards: Mutex<Vec<(String, Value)>>,
    resumed: Mutex<Vec<String>>,
}

impl ContractState {
    fn board(&self, session: &str) -> Option<Value> {
        self.boards
            .lock()
            .expect("boards")
            .iter()
            .find(|(id, _)| id == session)
            .map(|(_, board)| board.clone())
    }

    fn set_board(&self, session: &str, revision: &str, answers: u64, tasks: Vec<Value>) {
        let mut boards = self.boards.lock().expect("boards");
        boards.retain(|(id, _)| id != session);
        boards.push((
            session.to_string(),
            json!({
                "schema": "desk-work-tasks/1", "sessionId": session, "projectId": "p",
                "revision": revision, "pm": {"answerCount": answers, "latestAnswerAt": null},
                "tasks": tasks
            }),
        ));
    }

    fn answer(&self, upstream: &str, method: &str, path: &str) -> Option<(u16, Value)> {
        if !self.enabled.load(Ordering::SeqCst) {
            return None;
        }
        if (method, path) == ("GET", "/api/snapshot") {
            let (status, mut snapshot) = http_json(upstream, "GET", path, HOST_TOKEN, None);
            snapshot["capabilities"]["items"]["sessions.pm_work_tasks"] =
                json!({"state": "available"});
            return Some((status, snapshot));
        }
        let rest = path.strip_prefix("/api/sessions/")?;
        let (session, rest) = rest.split_once("/work-tasks")?;
        match (method, rest.strip_prefix('/')) {
            ("GET", None) => Some(self.board(session).map_or_else(
                || {
                    (
                        404,
                        json!({"error": {"code": "work_tasks_not_found", "message": "none"}}),
                    )
                },
                |board| (200, board),
            )),
            ("POST", Some(action)) => {
                self.resumed
                    .lock()
                    .expect("resumed")
                    .push(action.to_string());
                Some((200, json!({})))
            }
            _ => None,
        }
    }
}

fn read_head(stream: &mut TcpStream) -> Option<Vec<u8>> {
    let mut head = Vec::new();
    let mut byte = [0u8; 1];
    while !head.ends_with(b"\r\n\r\n") {
        if stream.read(&mut byte).ok()? == 0 {
            return None;
        }
        head.push(byte[0]);
    }
    Some(head)
}

fn close_after_one_request(head: &str) -> String {
    if head.to_ascii_lowercase().contains("\r\nupgrade:") {
        return head.to_string();
    }
    let mut lines = head
        .trim_end()
        .split("\r\n")
        .filter(|line| !line.to_ascii_lowercase().starts_with("connection:"))
        .collect::<Vec<_>>();
    lines.push("Connection: close");
    format!("{}\r\n\r\n", lines.join("\r\n"))
}

fn copy(mut from: TcpStream, mut to: TcpStream) {
    std::thread::spawn(move || {
        let _ = std::io::copy(&mut from, &mut to);
        let _ = to.shutdown(Shutdown::Write);
    });
}

fn serve_connection(mut client: TcpStream, upstream: &str, contract: &ContractState) -> Option<()> {
    let head = String::from_utf8(read_head(&mut client)?).ok()?;
    let mut request = head.split_whitespace();
    let (method, target) = (request.next()?, request.next()?);
    let path = target.split('?').next().unwrap_or(target);
    if let Some((status, body)) = contract.answer(upstream, method, path) {
        let body = body.to_string();
        let response = format!(
            "HTTP/1.1 {status} OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        client.write_all(response.as_bytes()).ok()?;
        return client.shutdown(Shutdown::Write).ok();
    }
    let mut server = TcpStream::connect(upstream.trim_start_matches("http://")).ok()?;
    server
        .write_all(close_after_one_request(&head).as_bytes())
        .ok()?;
    copy(client.try_clone().ok()?, server.try_clone().ok()?);
    copy(server, client);
    Some(())
}

fn start_contract_front(upstream: String, contract: Arc<ContractState>) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind contract front");
    let url = format!("http://{}", listener.local_addr().expect("front address"));
    std::thread::spawn(move || {
        for client in listener.incoming().flatten() {
            let (upstream, contract) = (upstream.clone(), Arc::clone(&contract));
            std::thread::spawn(move || serve_connection(client, &upstream, &contract));
        }
    });
    url
}

fn write_fake_cli(dir: &Path) -> PathBuf {
    std::fs::create_dir_all(dir).expect("mkdir bin");
    let path = dir.join("claude");
    let script = r#"#!/bin/sh
case "$1" in
  --version) echo '2.1.300 (Claude Code)'; exit 0 ;;
  auth) echo '{"loggedIn":true,"authMethod":"claude.ai","subscriptionType":"max"}'; exit 0 ;;
esac
read -r line
case "$line" in
  *'"initialize"'*)
    echo '{"type":"control_response","response":{"subtype":"success","request_id":"req_1","response":{"models":[{"value":"claude-sonnet-4-6","displayName":"Sonnet 4.6","supportedEffortLevels":["low","medium","high"]}]}}}'
    ;;
  *)
    echo '{"type":"assistant","message":{"id":"m1","model":"claude-sonnet-4-6","content":[{"type":"text","text":"계획을 만들게요."}]}}'
    echo '{"type":"result","subtype":"success","result":"계획을 만들게요.","session_id":"cl-work-panel-1"}'
    ;;
esac
"#;
    std::fs::write(&path, script).expect("write fake cli");
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).expect("chmod cli");
    path
}

struct Sessions {
    pm: String,
    plain: String,
    poster: String,
    dev: String,
}

fn create_session(base_url: &str, project: &str, fields: Value) -> String {
    let mut body = json!({
        "projectId": project, "provider": "claude", "model": "claude-sonnet-4-6",
        "autonomy": "supervised"
    });
    for (key, value) in fields.as_object().expect("session fields") {
        body[key] = value.clone();
    }
    let (status, created) = http_json(base_url, "POST", "/api/sessions", HOST_TOKEN, Some(&body));
    assert!(
        matches!(status, 200 | 201),
        "create session: {status} {created}"
    );
    created["sessionId"]
        .as_str()
        .or_else(|| created["session"]["id"].as_str())
        .expect("session id")
        .to_string()
}

fn create_sessions(base_url: &str, project: &str) -> Sessions {
    let pm = create_session(
        base_url,
        project,
        json!({"role": "pm", "title": "봄 모집 준비"}),
    );
    let work = |title: &str| {
        create_session(
            base_url,
            project,
            json!({
                "role": "worker", "title": title, "purpose": "work_task", "parentSessionId": pm
            }),
        )
    };
    Sessions {
        poster: work("모집 포스터 시안 2장"),
        dev: work("신청 화면 고치기"),
        plain: create_session(
            base_url,
            project,
            json!({"role": "pm", "title": "나누지 않은 대화"}),
        ),
        pm,
    }
}

fn work_task(id: &str, status: &str, session: &str, can_resume: bool) -> Value {
    json!({
        "id": id, "ref": id, "batchId": "batch-1", "kind": "design", "title": format!("{id} 작업"),
        "status": status, "reason": null, "activity": null, "completion": "human_choice",
        "waitingFor": [], "todo": null, "provider": "someone-new", "model": "m-1",
        "sessionId": session, "runId": null, "startedAt": "2026-12-23T05:00:00.000Z",
        "endedAt": null, "elapsedMs": 0, "canPause": true, "canResume": can_resume
    })
}

fn tasks(sessions: &Sessions) -> Vec<Value> {
    vec![
        work_task("poster", "needs_review", &sessions.poster, false),
        work_task("dev", "paused", &sessions.dev, true),
    ]
}

struct Stage<'a> {
    cx: &'a mut AsyncApp,
    window: AnyWindowHandle,
    app: Entity<DeskApp>,
}

impl Stage<'_> {
    fn read<T>(&mut self, read: impl FnOnce(&DeskApp, &gpui::App) -> T) -> Result<T, String> {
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
        .await?;
        draw_window(window, self.cx)
    }

    async fn open(&mut self, session: &str) -> Result<(), String> {
        let target = session.to_string();
        self.update(|app, cx| {
            app.center_mode = CenterMode::Project;
            app.select_session(target.clone(), cx);
        })?;
        self.until("selected session", |app, cx| {
            app.active_session_id.as_deref() == Some(session)
                && app.thread_pane.read(cx).session_id.as_deref() == Some(session)
        })
        .await
    }

    async fn send_draft(&mut self, draft: &str) -> Result<Option<String>, String> {
        let ready = self
            .until("composer ready", |app, cx| {
                app.thread_pane.read(cx).can_send()
            })
            .await;
        if let Err(err) = ready {
            let state = self.read(|app, cx| {
                let pane = app.thread_pane.read(cx);
                format!(
                    "connected={} controls={} error={:?}",
                    pane.send_connection().is_some(),
                    pane.controls_ready(),
                    pane.error_message
                )
            })?;
            return Err(format!("{err}: {state}"));
        }
        self.update(|app, cx| {
            app.thread_pane.update(cx, |pane, cx| {
                pane.error_message = None;
                pane.composer.clear();
                pane.composer.replace_text_in_range(None, draft);
                pane.trigger_send(cx);
                pane.error_message.clone()
            })
        })
    }

    fn choose_pm_row(&mut self) -> Result<(), String> {
        let panel = self.read(|app, cx| app.diff_pane.read(cx).work_panel.clone())?;
        panel
            .update(self.cx, |panel, cx| panel.open_pm_conversation(cx))
            .map_err(|err| err.to_string())
    }
}

fn check(passed: bool, label: &str) -> Result<(), String> {
    passed.then_some(()).ok_or_else(|| label.to_string())
}

fn sent_messages(base_url: &str, session: &str) -> String {
    let path = format!("/api/sessions/{session}/snapshot");
    http_json(base_url, "GET", &path, HOST_TOKEN, None)
        .1
        .to_string()
}

async fn server_without_the_feature(
    stage: &mut Stage<'_>,
    sessions: &Sessions,
) -> Result<(), String> {
    stage
        .until("sessions from the real server", |app, _| {
            app.sessions_meta.contains_key(&sessions.pm)
                && app.sessions_meta.contains_key(&sessions.dev)
                && app.picker_catalog_loaded
                && app
                    .picker_providers
                    .iter()
                    .any(|provider| provider.id == "claude" && !provider.models.is_empty())
        })
        .await?;
    stage.open(&sessions.pm).await?;
    draw_window(stage.window, stage.cx)?;
    check(
        stage.read(|app, cx| {
            !app.work_tasks_enabled()
                && app.diff_pane.read(cx).active_tab != InspectorTab::Work
                && !app.right_panel_visible(cx)
        })?,
        "the panel must stay hidden while the server does not offer it",
    )?;
    let reason = stage.send_draft("/swarm 봄 모집 준비").await?;
    check(
        reason.as_deref() == Some(SPLIT_NOT_SUPPORTED_KO),
        "a server without the feature must explain why it cannot split",
    )
}

async fn panel_opens_and_switches(
    stage: &mut Stage<'_>,
    sessions: &Sessions,
    contract: &ContractState,
) -> Result<(), String> {
    stage.open(&sessions.plain).await?;
    draw_window(stage.window, stage.cx)?;
    check(
        stage.read(|app, cx| !app.right_panel_visible(cx))?,
        "an undivided conversation must not open the panel by itself",
    )?;
    stage.open(&sessions.pm).await?;
    stage
        .until("work panel opened by started work", |app, cx| {
            app.right_panel_visible(cx) && app.needs_review_count() == 1
        })
        .await?;
    check(
        stage.read(|app, cx| app.diff_pane.read(cx).active_tab == InspectorTab::Work)?,
        "the panel must open on the work tab",
    )?;
    draw_window(stage.window, stage.cx)?;

    let panel = stage.read(|app, cx| app.diff_pane.read(cx).work_panel.clone())?;
    let poster = sessions.poster.clone();
    panel
        .update(stage.cx, |_, cx| {
            cx.emit(WorkPanelEvent::OpenSession(poster))
        })
        .map_err(|err| err.to_string())?;
    stage
        .until("work session in the center", |app, _| {
            app.active_session_id.as_deref() == Some(sessions.poster.as_str())
        })
        .await?;
    check(
        stage.read(|app, cx| app.right_panel_visible(cx) && app.needs_review_count() == 1)?,
        "the list must stay while the center changes",
    )?;

    contract.set_board(&sessions.pm, "r2", 5, tasks(sessions));
    stage.update(|app, _| app.refresh_work_board())?;
    stage
        .until("one unread PM answer", |app, _| {
            app.unread_pm_answers() == 1
        })
        .await?;
    stage.choose_pm_row()?;
    stage
        .until("PM conversation after choosing its row", |app, _| {
            app.active_session_id.as_deref() == Some(sessions.pm.as_str())
                && app.unread_pm_answers() == 0
        })
        .await
}

async fn narrow_window_folds_the_panel(stage: &mut Stage<'_>) -> Result<(), String> {
    stage.resize(SIDE_PANEL_MIN_WINDOW - 1.0).await?;
    check(
        stage.read(|app, cx| app.work_panel_folded(cx) && !app.right_panel_visible(cx))?,
        "a narrow window must close the panel",
    )?;
    stage.update(|app, cx| app.open_work_panel(cx))?;
    draw_window(stage.window, stage.cx)?;
    check(
        stage.read(|app, cx| app.folded_work_list_visible(cx))?,
        "the summary line must unfold the list in the conversation",
    )?;
    stage.choose_pm_row()?;
    let window = stage.window;
    let app = stage.app.clone();
    window
        .update(stage.cx, |_, window, cx| {
            app.update(cx, |app, cx| app.toggle_diff_pane(window, cx));
        })
        .map_err(|err| err.to_string())?;
    check(
        stage.read(|app, cx| !app.folded_work_list_visible(cx))?,
        "the header button must fold the list again",
    )?;
    stage.resize(SIDE_PANEL_MIN_WINDOW).await?;
    check(
        stage.read(|app, cx| app.right_panel_visible(cx) && !app.work_panel_folded(cx))?,
        "the panel must come back at the full width",
    )
}

async fn paused_work_resumes_once(
    stage: &mut Stage<'_>,
    sessions: &Sessions,
    contract: &ContractState,
) -> Result<(), String> {
    stage.open(&sessions.dev).await?;
    draw_window(stage.window, stage.cx)?;
    stage.update(|app, cx| app.resume_viewed_work(cx))?;
    stage.update(|app, cx| app.resume_viewed_work(cx))?;
    let started = Instant::now();
    while contract.resumed.lock().expect("resumed").is_empty() {
        check(
            started.elapsed() < WAIT,
            "the resume request never left the app",
        )?;
        stage
            .cx
            .background_executor()
            .timer(Duration::from_millis(25))
            .await;
    }
    check(
        *contract.resumed.lock().expect("resumed") == ["dev/resume"],
        "resume must be sent exactly once",
    )
}

async fn swarm_command_asks_the_pm(
    stage: &mut Stage<'_>,
    sessions: &Sessions,
    base_url: &str,
) -> Result<(), String> {
    stage.open(&sessions.pm).await?;
    check(
        stage.send_draft("/swarm").await?.as_deref() == Some(SPLIT_NEEDS_TASK_KO),
        "an empty command must ask what to split",
    )?;
    check(
        stage.send_draft("/swarm 가을 모집 준비").await?.is_none(),
        "a command with a task must be sent",
    )?;
    let started = Instant::now();
    loop {
        let messages = sent_messages(base_url, &sessions.pm);
        if messages.contains("가을 모집 준비") {
            return check(
                !messages.contains("/swarm") && messages.contains("나눠서 계획을 내 주세요"),
                "the PM must get a plan request, not the raw command",
            );
        }
        check(
            started.elapsed() < WAIT,
            "the PM never received the request",
        )?;
        stage
            .cx
            .background_executor()
            .timer(Duration::from_millis(100))
            .await;
    }
}

async fn run_journey(
    stage: &mut Stage<'_>,
    backend: &Arc<BackendController>,
    base_url: &str,
    front_url: &str,
    contract: &ContractState,
    project: &str,
) -> Result<(), String> {
    let sessions = create_sessions(base_url, project);
    server_without_the_feature(stage, &sessions).await?;
    println!("work_panel_journey: real server without the feature PASSED");

    contract.set_board(&sessions.pm, "r1", 4, tasks(&sessions));
    contract.set_board(&sessions.plain, "r1", 1, Vec::new());
    contract.enabled.store(true, Ordering::SeqCst);
    let config = DeskConfig::new(front_url, HOST_TOKEN).map_err(|err| err.to_string())?;
    backend.connect_client(DeskClient::new(config).map_err(|err| err.to_string())?);
    stage
        .until("contract capability", |app, _| app.work_tasks_enabled())
        .await?;
    panel_opens_and_switches(stage, &sessions, contract).await?;
    narrow_window_folds_the_panel(stage).await?;
    paused_work_resumes_once(stage, &sessions, contract).await?;
    swarm_command_asks_the_pm(stage, &sessions, base_url).await?;
    println!("work_panel_journey: contract fixture PASSED");
    Ok(())
}

pub fn run() {
    let journey = Arc::new(Journey {
        root: make_temp_dir("af-work-panel-journey"),
        server: Mutex::new(None),
    });
    let panic_journey = Arc::clone(&journey);
    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        default_hook(info);
        panic_journey.cleanup();
        std::process::exit(1);
    }));

    let workspace = journey.root.join("workspace");
    std::fs::create_dir_all(&workspace).expect("mkdir workspace");
    let claude = write_fake_cli(&journey.root.join("bin"));
    seed_settings(&journey.root.join("data"), &claude);
    let base_url = start_isolated_server(&journey, HOST_TOKEN, true);
    let (status, models) = http_json(
        &base_url,
        "POST",
        "/api/providers/claude/refresh-models",
        HOST_TOKEN,
        Some(&json!({})),
    );
    assert!(
        status == 200 && models.to_string().contains("claude-sonnet-4-6"),
        "refresh models: {status} {models}"
    );
    let contract = Arc::new(ContractState::default());
    let front_url = start_contract_front(base_url.clone(), Arc::clone(&contract));
    let (status, project) = http_json(
        &base_url,
        "POST",
        "/api/projects",
        HOST_TOKEN,
        Some(&json!({"name": "work-panel", "path": workspace.display().to_string()})),
    );
    assert!(
        matches!(status, 200 | 201),
        "create project: {status} {project}"
    );
    let project = project["project"]["id"]
        .as_str()
        .or_else(|| project["id"].as_str())
        .expect("project id")
        .to_string();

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
            let app_backend = Arc::clone(&backend);
            let handle = cx
                .open_window(
                    WindowOptions {
                        window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                            Point::new(px(-20000.0), px(-20000.0)),
                            size(px(1440.0), px(WINDOW_HEIGHT)),
                        ))),
                        titlebar: Some(platform_titlebar_options()),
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
                                app_backend,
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
                let outcome = run_journey(
                    &mut stage, &backend, &base_url, &front_url, &contract, &project,
                )
                .await;
                journey_in_app.cleanup();
                if let Err(err) = outcome {
                    eprintln!("work_panel_journey failed: {err}");
                    std::process::exit(1);
                }
                completed_in_app.store(true, Ordering::SeqCst);
                println!("work_panel_journey: PASSED");
                let _ = stage.cx.update(|cx| cx.quit());
            })
            .detach();
        });

    if !completed.load(Ordering::SeqCst) {
        journey.cleanup();
        eprintln!("the app exited before the work panel journey completed");
        std::process::exit(1);
    }
}
