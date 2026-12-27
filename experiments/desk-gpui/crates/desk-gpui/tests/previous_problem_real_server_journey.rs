use std::ffi::OsString;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use desk_protocol::{DeskClient, DeskConfig, HostMode};
use gpui::{
    AnyWindowHandle, AppContext, AsyncApp, Bounds, Entity, Point, WindowBounds, WindowOptions, px,
    size,
};
#[cfg(feature = "gallery-observe")]
use gpui::{
    Modifiers, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, PlatformInput,
    point,
};
use serde_json::{Value, json};

use crate::backend::{BackendController, ConnectionMode};
use crate::bench::BenchTracker;
use crate::bots_pane::LayoutProbe;
use crate::cli::Args;
use crate::icons::DeskAssets;
#[cfg(feature = "gallery-observe")]
use crate::theme::{component_size, space};
use crate::{DeskApp, build_app_keybindings, platform_titlebar_options};

const HOST_TOKEN: &str = "previous-problem-journey-token-0123456789abcdef";
const WAIT: Duration = Duration::from_secs(30);
const CARD: &str = "project-starter-problem-session-row";
const FAKE_CLAUDE: &str = r#"#!/bin/sh
if [ "$1" = "--version" ]; then echo '2.1.300 (Claude Code)'; exit 0; fi
if [ "$1" = "auth" ]; then echo '{"loggedIn":true,"authMethod":"oauth","email":"claude@example.com"}'; exit 0; fi
read -r mode < "MODE_FILE"
case "$mode" in
login) echo '{"type":"result","subtype":"success","is_error":true,"result":"OAuth token has expired, please log in","session_id":"cl-1","api_error_status":401}'; exit 1;;
limit) echo '{"type":"result","subtype":"success","is_error":true,"result":"You have hit your usage limit","session_id":"cl-1","api_error_status":429}'; exit 1;;
crash) echo 'boom' >&2; exit 3;;
*) echo '{"type":"result","subtype":"success","is_error":false,"result":"done","session_id":"cl-1"}'; exit 0;;
esac
"#;

struct Journey {
    root: PathBuf,
    address: String,
    server: Mutex<Option<Child>>,
}

impl Journey {
    fn start() -> Arc<Self> {
        let root = std::env::temp_dir().join(format!("af-problem-{}", std::process::id()));
        for folder in ["data", "lock", "bin", "state", "home", "project"] {
            std::fs::create_dir_all(root.join(folder)).expect("create the test folders");
        }
        let claude = root.join("bin/claude");
        let mode_file = root.join("mode").display().to_string();
        std::fs::write(&claude, FAKE_CLAUDE.replace("MODE_FILE", &mode_file))
            .expect("write claude");
        std::fs::set_permissions(&claude, std::fs::Permissions::from_mode(0o755))
            .expect("chmod claude");
        std::fs::write(
            root.join("data/settings.json"),
            json!({
                "setupCompleted": true,
                "setup": {"completed": true},
                "sessions": {"autoRetry": false},
            })
            .to_string(),
        )
        .expect("write settings.json");
        let mut child = Command::new(crate::test_server_bin::af_desk_server_bin())
            .args(["--host", "127.0.0.1", "--port", "0", "--data-dir"])
            .arg(root.join("data"))
            .arg("--lock-home")
            .arg(root.join("lock"))
            .arg("--migrations-dir")
            .arg(crate::test_server_bin::migrations_dir())
            .env("AFDESK_TOKEN", HOST_TOKEN)
            .env("AFDESK_TEST", "1")
            .env("AFDESK_HOME", root.join("data"))
            .env("AF_DESK_HOME", root.join("data"))
            .env("AFDESK_ISOLATED_BIN_DIR", root.join("bin"))
            .env("AFDESK_DISABLE_LIVE_MODEL_DISCOVERY", "1")
            .env("AGENT_FLOW_STATE_ROOT", root.join("state"))
            .env("HOME", root.join("lock"))
            .env_remove("AF_BIN")
            .env_remove("AGY_HOME")
            .env_remove("ANTHROPIC_API_KEY")
            .env_remove("CLAUDE_CONFIG_DIR")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .expect("spawn af-desk-server");
        let mut lines = BufReader::new(child.stdout.take().expect("server stdout"));
        let server = Mutex::new(Some(child));
        let mut line = String::new();
        lines.read_line(&mut line).expect("read the ready line");
        let ready: Value = serde_json::from_str(line.trim()).expect("ready line");
        assert_eq!(ready["ready"], json!(true), "{ready}");
        std::thread::spawn(move || std::io::copy(&mut lines, &mut std::io::sink()));
        let address = ready["url"].as_str().expect("server url");
        let address = address.trim_start_matches("http://").trim_end_matches('/');
        Arc::new(Self {
            root,
            address: address.to_string(),
            server,
        })
    }

    fn answer_with(&self, mode: &str) {
        std::fs::write(self.root.join("mode"), format!("{mode}\n")).expect("choose the answer");
    }

    fn cleanup(&self) {
        let server = self.server.lock().ok().and_then(|mut slot| slot.take());
        if let Some(mut child) = server {
            let _ = child.kill();
            let _ = child.wait();
        }
        let _ = std::fs::remove_dir_all(&self.root);
    }

    fn ask(&self, method: &str, path: &str, body: &Value) -> Result<Value, String> {
        let address = &self.address;
        let payload = body.to_string();
        let mut stream = TcpStream::connect(address).map_err(|err| err.to_string())?;
        stream
            .set_read_timeout(Some(WAIT))
            .map_err(|err| err.to_string())?;
        write!(
            stream,
            "{method} {path} HTTP/1.0\r\nHost: {address}\r\nAuthorization: Bearer {HOST_TOKEN}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{payload}",
            payload.len()
        )
        .map_err(|err| err.to_string())?;
        let mut reply = String::new();
        stream
            .read_to_string(&mut reply)
            .map_err(|err| err.to_string())?;
        let (head, body) = reply.split_once("\r\n\r\n").ok_or("split the reply")?;
        if !head.contains(" 200 ") && !head.contains(" 201 ") {
            return Err(format!("{method} {path}: {reply}"));
        }
        serde_json::from_str(body).map_err(|err| err.to_string())
    }

    fn conversation(&self, id: &str) -> Result<Value, String> {
        self.ask(
            "GET",
            &format!("/api/sessions/{id}/snapshot?turns=1"),
            &Value::Null,
        )
        .map(|reply| reply["session"].clone())
    }

    fn send(&self, id: &str, mode: &str) -> Result<(), String> {
        self.answer_with(mode);
        self.ask(
            "POST",
            &format!("/api/sessions/{id}/messages"),
            &json!({"text": "다시 해 줘"}),
        )
        .map(|_| ())
    }
}

impl Drop for Journey {
    fn drop(&mut self) {
        self.cleanup();
    }
}

fn same<T: PartialEq + std::fmt::Debug>(label: &str, left: T, right: T) -> Result<(), String> {
    if left == right {
        Ok(())
    } else {
        Err(format!("{label}: {left:?} is not {right:?}"))
    }
}

struct Screen<'a> {
    cx: &'a mut AsyncApp,
    window: AnyWindowHandle,
    app: &'a Entity<DeskApp>,
    probe: LayoutProbe,
    project: String,
}

impl Screen<'_> {
    fn draw(&mut self) -> Result<(), String> {
        self.probe.lock().map_err(|err| err.to_string())?.clear();
        self.window
            .update(self.cx, |_, window, cx| {
                window.refresh();
                window.draw(cx).clear();
            })
            .map_err(|err| format!("draw the window: {err}"))
    }

    fn with_app<T>(
        &mut self,
        change: impl FnOnce(&mut DeskApp, &mut gpui::Context<DeskApp>) -> T,
    ) -> Result<T, String> {
        self.app
            .update(self.cx, |app, cx| {
                cx.notify();
                change(app, cx)
            })
            .map_err(|err| err.to_string())
    }

    fn card(&self) -> Result<Option<(String, String)>, String> {
        self.app
            .read_with(self.cx, |app, _| {
                app.previous_problem(&self.project)
                    .map(|problem| (problem.hint.title, problem.hint.subtitle))
            })
            .map_err(|err| err.to_string())
    }

    async fn pause(&self) {
        self.cx
            .background_executor()
            .timer(Duration::from_millis(50))
            .await;
    }

    async fn wait_loaded(&self) -> Result<(), String> {
        let started = Instant::now();
        loop {
            let loaded = self
                .app
                .read_with(self.cx, |app, _| app.previous_problems.is_loaded())
                .map_err(|err| err.to_string())?;
            if loaded {
                return Ok(());
            }
            if started.elapsed() >= WAIT {
                return Err("hidden problems never finished loading".to_string());
            }
            self.pause().await;
        }
    }

    async fn card_says(&mut self, reason: Option<&str>) -> Result<(), String> {
        let started = Instant::now();
        loop {
            self.draw()?;
            let card = self.card()?;
            let drawn = self
                .probe
                .lock()
                .map_err(|err| err.to_string())?
                .contains_key(CARD);
            let shown = card.as_ref().map(|(_, reason)| reason.as_str());
            if shown == reason && drawn == reason.is_some() {
                let title = card.map(|(title, _)| title);
                return same("the title", title, reason.map(|_| "책방 점검".to_string()));
            }
            if started.elapsed() >= WAIT {
                return Err(format!(
                    "{reason:?} never appeared: {card:?}, drawn {drawn}"
                ));
            }
            self.pause().await;
        }
    }

    #[cfg(feature = "gallery-observe")]
    fn card_bounds(&self) -> Result<Bounds<Pixels>, String> {
        self.probe
            .lock()
            .map_err(|err| err.to_string())?
            .get(CARD)
            .copied()
            .ok_or_else(|| "the card is not on the screen".to_string())
    }

    #[cfg(feature = "gallery-observe")]
    fn press(&mut self, position: Point<Pixels>) -> Result<(), String> {
        let modifiers = Modifiers::default();
        self.window
            .update(self.cx, |_, window, cx| {
                for event in [
                    PlatformInput::MouseMove(MouseMoveEvent {
                        position,
                        pressed_button: None,
                        modifiers,
                    }),
                    PlatformInput::MouseDown(MouseDownEvent {
                        button: MouseButton::Left,
                        position,
                        modifiers,
                        click_count: 1,
                        first_mouse: false,
                    }),
                    PlatformInput::MouseUp(MouseUpEvent {
                        button: MouseButton::Left,
                        position,
                        modifiers,
                        click_count: 1,
                    }),
                ] {
                    window.observe_dispatch_event(event, cx);
                }
            })
            .map_err(|err| err.to_string())
    }

    #[cfg(feature = "gallery-observe")]
    fn press_hide(&mut self) -> Result<(), String> {
        let card = self.card_bounds()?;
        self.press(point(
            card.right() - px(space::S2U + component_size::CONTROL_MD / 2.),
            card.center().y,
        ))
    }

    #[cfg(not(feature = "gallery-observe"))]
    fn press_hide(&mut self) -> Result<(), String> {
        let project = self.project.clone();
        self.with_app(|app, cx| {
            let problem = app.previous_problem(&project).ok_or("no card to hide")?;
            app.hide_previous_problem(problem.key, cx);
            Ok(())
        })?
    }

    #[cfg(feature = "gallery-observe")]
    fn press_card(&mut self) -> Result<(), String> {
        let card = self.card_bounds()?;
        self.press(point(card.left() + px(space::S5U), card.center().y))
    }

    #[cfg(not(feature = "gallery-observe"))]
    fn press_card(&mut self) -> Result<(), String> {
        let project = self.project.clone();
        self.with_app(|app, cx| {
            let problem = app.previous_problem(&project).ok_or("no card to open")?;
            app.select_session(problem.hint.session_id, cx);
            Ok(())
        })?
    }

    fn open_again(&mut self, home: &Path) -> Result<(), String> {
        self.with_app(|app, _| {
            app.reload_previous_problems(Some(home));
            app.backend.refresh_snapshot();
        })
    }

    fn new_conversation(&mut self) -> Result<(), String> {
        let project = self.project.clone();
        let started =
            self.with_app(|app, cx| app.begin_new_project_task(Some(project), None, cx))?;
        same("a new conversation screen", started, true)
    }
}

async fn reasons(screen: &mut Screen<'_>, journey: &Journey, id: &str) -> Result<(), String> {
    screen
        .card_says(Some("로그인이나 키를 확인해야 해서 작업이 멈췄어요"))
        .await?;
    journey.send(id, "limit")?;
    screen
        .card_says(Some("사용 한도에 도달해 작업이 멈췄어요"))
        .await?;
    journey.send(id, "crash")?;
    screen
        .card_says(Some("작업이 멈췄어요. 까닭은 이전 대화에서 확인해 주세요."))
        .await
}

async fn hidden(screen: &mut Screen<'_>, journey: &Journey, id: &str) -> Result<(), String> {
    let before = journey.conversation(id)?;
    screen.press_hide()?;
    screen.card_says(None).await?;
    let started = Instant::now();
    screen.open_again(&journey.root.join("state"))?;
    screen.wait_loaded().await?;
    screen
        .card_says(Some("작업이 멈췄어요. 까닭은 이전 대화에서 확인해 주세요."))
        .await?;
    let enough = started.elapsed() * 3 + Duration::from_secs(1);
    let started = Instant::now();
    screen.open_again(&journey.root.join("home"))?;
    screen.wait_loaded().await?;
    while started.elapsed() < enough {
        screen.draw()?;
        same("the card after opening the app again", screen.card()?, None)?;
        screen.pause().await;
    }
    same("the conversation", journey.conversation(id)?, before)?;
    journey.send(id, "login")?;
    screen
        .card_says(Some("로그인이나 키를 확인해야 해서 작업이 멈췄어요"))
        .await
}

async fn opened(screen: &mut Screen<'_>, id: &str) -> Result<(), String> {
    screen.press_card()?;
    screen.draw()?;
    let open = screen.with_app(|app, _| app.active_session_id.clone())?;
    same("the open conversation", open.as_deref(), Some(id))?;
    screen.new_conversation()
}

async fn solved(screen: &mut Screen<'_>, journey: &Journey, id: &str) -> Result<(), String> {
    journey.send(id, "fine")?;
    screen.card_says(None).await
}

async fn run_journey(
    screen: &mut Screen<'_>,
    journey: &Journey,
    session_id: &str,
) -> Result<(), String> {
    let started = Instant::now();
    while screen.with_app(|app, _| app.projects.is_empty())? {
        if started.elapsed() >= WAIT {
            return Err("the project never appeared".to_string());
        }
        screen.pause().await;
    }
    let probe = LayoutProbe::clone(&screen.probe);
    screen.with_app(|app, cx| {
        app.thread_pane
            .update(cx, |pane, _| pane.layout_probe = Some(probe));
    })?;
    screen.new_conversation()?;
    let outcomes = [
        (
            "the reason on the earlier problem card",
            reasons(screen, journey, session_id).await,
        ),
        (
            "a hidden problem after opening the app again",
            hidden(screen, journey, session_id).await,
        ),
        (
            "the conversation behind the card",
            opened(screen, session_id).await,
        ),
        (
            "no card after the problem is solved",
            solved(screen, journey, session_id).await,
        ),
    ];
    let mut lost = 0;
    for (what, outcome) in outcomes {
        match outcome {
            Ok(()) => println!("KEPT {what}"),
            Err(reason) => {
                println!("LOST {what}\n  {reason}");
                lost += 1;
            }
        }
    }
    same("lost", lost, 0)
}

pub fn run() {
    let journey = Journey::start();
    let panic_journey = Arc::clone(&journey);
    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        default_hook(info);
        panic_journey.cleanup();
        std::process::exit(1);
    }));

    let project = journey
        .ask(
            "POST",
            "/api/projects",
            &json!({"name": "봄밤", "path": journey.root.join("project")}),
        )
        .expect("add the project");
    let project_id = project["project"]["id"]
        .as_str()
        .or_else(|| project["id"].as_str())
        .expect("project id")
        .to_string();
    journey.answer_with("login");
    let session = journey
        .ask(
            "POST",
            "/api/sessions",
            &json!({
                "provider": "claude",
                "projectId": project_id,
                "title": "책방 점검",
                "text": "책방을 점검해 줘",
            }),
        )
        .expect("start the conversation");
    let session_id = session["session"]["id"]
        .as_str()
        .or_else(|| session["id"].as_str())
        .expect("session id")
        .to_string();

    let runtime = Arc::new(
        tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .expect("tokio runtime"),
    );
    let (ui_tx, ui_rx) = async_channel::unbounded();
    let backend = Arc::new(BackendController::new(runtime, ui_tx));
    let base_url = format!("http://{}", journey.address);
    backend.connect_client(
        DeskClient::new(DeskConfig::new(&base_url, HOST_TOKEN).expect("config")).expect("client"),
    );
    let bench = Arc::new(Mutex::new(BenchTracker::start_from(
        Instant::now(),
        None,
        None,
    )));
    let args = <Args as clap::Parser>::parse_from([
        OsString::from("desk-gpui"),
        OsString::from("--home"),
        journey.root.join("home").into_os_string(),
    ]);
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
                            size(px(1440.0), px(900.0)),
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
                .expect("open hidden DeskApp window");
            let app = handle.entity(cx).expect("DeskApp entity");
            cx.spawn(async move |cx: &mut AsyncApp| {
                let mut screen = Screen {
                    cx,
                    window: handle.into(),
                    app: &app,
                    probe: LayoutProbe::default(),
                    project: project_id,
                };
                let outcome = run_journey(&mut screen, &journey_in_app, &session_id).await;
                journey_in_app.cleanup();
                if let Err(err) = outcome {
                    eprintln!("previous_problem_real_server_journey failed: {err}");
                    std::process::exit(1);
                }
                completed_in_app.store(true, Ordering::SeqCst);
                println!("previous_problem_real_server_journey: PASSED");
                let _ = cx.update(|cx| cx.quit());
            })
            .detach();
        });

    if !completed.load(Ordering::SeqCst) {
        journey.cleanup();
        eprintln!("the app exited before the previous problem journey completed");
        std::process::exit(1);
    }
}
