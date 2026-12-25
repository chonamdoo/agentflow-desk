use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use desk_protocol::{CreateBotRequest, DeskClient, DeskConfig, HostMode};
use gpui::{AppContext, AsyncApp, Bounds, Entity, Point, WindowBounds, WindowOptions, px, size};
use serde_json::{Value, json};

use crate::backend::{BackendController, BackendMsg, ConnectionMode};
use crate::bench::BenchTracker;
use crate::cli::Args;
use crate::icons::DeskAssets;
use crate::{DeskApp, build_app_keybindings, platform_titlebar_options};

const HOST_TOKEN: &str = "new-task-text-journey-token-0123456789abcdef";
const WAIT: Duration = Duration::from_secs(30);
const FIRST: &str = "신청 화면에 모집 기간을 넣었어요.";
const SECOND: &str = "마감일이 지나면 신청 단추를 끄면 돼요.";
const TYPED: &str = "내가 쓰던 말";

struct Server {
    root: PathBuf,
    port: u16,
    child: Mutex<Option<Child>>,
}

impl Server {
    fn start() -> Arc<Self> {
        let root = std::env::temp_dir().join(format!("af-new-task-text-{}", std::process::id()));
        for folder in ["data", "lock", "bin", "state"] {
            std::fs::create_dir_all(root.join(folder)).expect("create the test folders");
        }
        std::fs::write(
            root.join("data/settings.json"),
            json!({"setupCompleted": true, "setup": {"completed": true}}).to_string(),
        )
        .expect("write settings.json");
        let port = TcpListener::bind("127.0.0.1:0")
            .and_then(|listener| listener.local_addr())
            .expect("pick a port")
            .port();
        let mut child = Command::new(crate::test_server_bin::af_desk_server_bin())
            .args(["--host", "127.0.0.1", "--port", &port.to_string()])
            .arg("--data-dir")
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
            .env("PATH", root.join("bin"))
            .env_remove("AF_BIN")
            .env_remove("AGY_HOME")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .expect("spawn af-desk-server");
        let mut lines = BufReader::new(child.stdout.take().expect("server stdout"));
        let mut line = String::new();
        lines.read_line(&mut line).expect("read the ready line");
        let ready: Value = serde_json::from_str(line.trim()).expect("ready JSON");
        assert_eq!(ready["ready"], json!(true), "{line}");
        std::thread::spawn(move || std::io::copy(&mut lines, &mut std::io::sink()));
        Arc::new(Self {
            root,
            port,
            child: Mutex::new(Some(child)),
        })
    }

    fn url(&self) -> String {
        format!("http://127.0.0.1:{}", self.port)
    }

    fn cleanup(&self) {
        let child = self.child.lock().ok().and_then(|mut slot| slot.take());
        if let Some(mut child) = child {
            let _ = child.kill();
            let _ = child.wait();
        }
        let _ = std::fs::remove_dir_all(&self.root);
    }

    fn post(&self, path: &str, body: &Value) -> Result<Value, String> {
        let address = format!("127.0.0.1:{}", self.port);
        let payload = body.to_string();
        let mut stream = TcpStream::connect(&address).map_err(|err| err.to_string())?;
        stream
            .set_read_timeout(Some(WAIT))
            .map_err(|err| err.to_string())?;
        write!(
            stream,
            "POST {path} HTTP/1.0\r\nHost: {address}\r\nAuthorization: Bearer {HOST_TOKEN}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{payload}",
            payload.len()
        )
        .map_err(|err| err.to_string())?;
        let mut reply = String::new();
        stream
            .read_to_string(&mut reply)
            .map_err(|err| err.to_string())?;
        let (head, body) = reply.split_once("\r\n\r\n").unwrap_or_default();
        if head.contains(" 200 ") || head.contains(" 201 ") {
            serde_json::from_str(body).map_err(|err| err.to_string())
        } else {
            Err(format!("POST {path}: {reply}"))
        }
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.cleanup();
    }
}

async fn wait_for(
    cx: &mut AsyncApp,
    app: &Entity<DeskApp>,
    label: &str,
    done: impl Fn(&DeskApp, &gpui::App) -> bool,
) -> Result<(), String> {
    let started = Instant::now();
    loop {
        if app
            .read_with(cx, |app, cx| done(app, cx))
            .map_err(|err| err.to_string())?
        {
            return Ok(());
        }
        if started.elapsed() >= WAIT {
            let seen = app
                .read_with(cx, |app, cx| {
                    format!(
                        "draft={} composer={:?} error={:?}",
                        app.new_task_draft_mode,
                        app.thread_pane.read(cx).composer.text(),
                        app.server_error
                    )
                })
                .map_err(|err| err.to_string())?;
            return Err(format!("timed out waiting for {label}: {seen}"));
        }
        cx.background_executor()
            .timer(Duration::from_millis(50))
            .await;
    }
}

fn drafted(app: &DeskApp, cx: &gpui::App, wanted: &[&str]) -> bool {
    let text = app.thread_pane.read(cx).composer.text();
    app.new_task_draft_mode && wanted.iter().all(|part| text.contains(part))
}

async fn from_conversation(cx: &mut AsyncApp, app: &Entity<DeskApp>) -> Result<(), String> {
    app.update(cx, |app, cx| {
        app.thread_pane
            .update(cx, |pane, cx| pane.delegate_as_new_task(FIRST, cx))
    })
    .map_err(|err| err.to_string())?;
    wait_for(cx, app, "the answer in the new task", |app, cx| {
        drafted(app, cx, &[FIRST])
    })
    .await
}

async fn from_bot(
    cx: &mut AsyncApp,
    app: &Entity<DeskApp>,
    backend: &BackendController,
    bot: &str,
) -> Result<(), String> {
    backend
        .ui_tx
        .try_send(BackendMsg::SelectBot(bot.to_owned()))
        .map_err(|err| err.to_string())?;
    let chosen = bot.to_owned();
    wait_for(cx, app, "the bot chat", move |app, cx| {
        app.bots_pane.read(cx).selected_bot_id() == Some(chosen.as_str())
            && app.center_mode == crate::CenterMode::Bots
    })
    .await?;
    app.update(cx, |app, cx| {
        app.bots_pane
            .update(cx, |pane, cx| pane.delegate_as_new_task(SECOND, cx))
    })
    .map_err(|err| err.to_string())?;
    wait_for(cx, app, "the bot answer in the new task", |app, cx| {
        app.center_mode != crate::CenterMode::Bots && drafted(app, cx, &[SECOND])
    })
    .await
}

async fn keeps_typed_words(cx: &mut AsyncApp, app: &Entity<DeskApp>) -> Result<(), String> {
    app.update(cx, |app, cx| {
        app.thread_pane.update(cx, |pane, cx| {
            pane.set_composer_prefill(TYPED, cx);
            pane.delegate_as_new_task(FIRST, cx);
        })
    })
    .map_err(|err| err.to_string())?;
    wait_for(
        cx,
        app,
        "the typed words and the answer together",
        |app, cx| drafted(app, cx, &[TYPED, FIRST]),
    )
    .await
}

async fn run_journey(
    cx: &mut AsyncApp,
    app: &Entity<DeskApp>,
    backend: &BackendController,
    bot: &str,
) -> Result<(), String> {
    let chosen = bot.to_owned();
    wait_for(cx, app, "the project and the bot", move |app, cx| {
        !app.projects.is_empty()
            && app
                .bots_pane
                .read(cx)
                .bots()
                .iter()
                .any(|item| item.bot_id == chosen)
    })
    .await?;
    let outcomes = [
        (
            "a conversation answer reaches the new task",
            from_conversation(cx, app).await,
        ),
        (
            "a bot answer reaches the new task",
            from_bot(cx, app, backend, bot).await,
        ),
        ("words already typed stay", keeps_typed_words(cx, app).await),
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
    if lost == 0 {
        Ok(())
    } else {
        Err(format!("{lost} promises were lost"))
    }
}

pub fn run() {
    let server = Server::start();
    let panic_server = Arc::clone(&server);
    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        default_hook(info);
        panic_server.cleanup();
        std::process::exit(1);
    }));

    let folder = server.root.join("project");
    std::fs::create_dir_all(&folder).expect("create the project folder");
    server
        .post("/api/projects", &json!({"name": "봄밤", "path": folder}))
        .expect("register the project");

    let runtime = Arc::new(
        tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .expect("tokio runtime"),
    );
    let client = DeskClient::new(DeskConfig::new(&server.url(), HOST_TOKEN).expect("config"))
        .expect("client");
    let bot = runtime
        .block_on(client.create_bot(&CreateBotRequest {
            slug: "helper".to_owned(),
            display_name: "helper".to_owned(),
            kind: "worker".to_owned(),
            role: "engineer".to_owned(),
            autonomy_level: 1,
            write_mode: Some("read_only".to_owned()),
            ..Default::default()
        }))
        .expect("create the bot")
        .bot_id;

    let (ui_tx, ui_rx) = async_channel::unbounded();
    let backend = Arc::new(BackendController::new(Arc::clone(&runtime), ui_tx));
    backend.connect_client(
        DeskClient::new(DeskConfig::new(&server.url(), HOST_TOKEN).expect("config"))
            .expect("client"),
    );
    let bench = Arc::new(Mutex::new(BenchTracker::start_from(
        Instant::now(),
        None,
        None,
    )));
    let args = <Args as clap::Parser>::parse_from(["desk-gpui"]);
    let completed = Arc::new(AtomicBool::new(false));
    let completed_in_app = Arc::clone(&completed);
    let server_in_app = Arc::clone(&server);
    let backend_in_app = Arc::clone(&backend);

    gpui::Application::new()
        .with_assets(DeskAssets)
        .run(move |cx: &mut gpui::App| {
            cx.bind_keys(build_app_keybindings());
            let window_backend = Arc::clone(&backend_in_app);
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
                                window_backend,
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
                let outcome = run_journey(cx, &app, &backend_in_app, &bot).await;
                server_in_app.cleanup();
                if let Err(err) = outcome {
                    eprintln!("new_task_text_real_server_journey failed: {err}");
                    std::process::exit(1);
                }
                completed_in_app.store(true, Ordering::SeqCst);
                println!("new_task_text_real_server_journey: PASSED");
                let _ = cx.update(|cx| cx.quit());
            })
            .detach();
        });

    if !completed.load(Ordering::SeqCst) {
        server.cleanup();
        eprintln!("the app exited before the new task journey completed");
        std::process::exit(1);
    }
}
