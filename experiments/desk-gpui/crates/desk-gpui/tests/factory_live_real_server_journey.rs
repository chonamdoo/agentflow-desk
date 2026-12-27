use std::collections::BTreeSet;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use desk_protocol::{DeskClient, DeskConfig, HostMode};
use gpui::{
    AnyWindowHandle, AppContext, AsyncApp, Bounds, Entity, EntityInputHandler, Keystroke, Pixels,
    Point, WindowBounds, WindowOptions, size,
};
use serde_json::{Value, json};

use crate::backend::{BackendController, ConnectionMode};
use crate::bench::BenchTracker;
use crate::cli::Args;
use crate::icons::DeskAssets;
use crate::ui_components::factory_stop::StopState;
use crate::{CenterMode, DeskApp, ProjectPicker, build_app_keybindings, platform_titlebar_options};

const HOST_TOKEN: &str = "factory-live-journey-token-0123456789abcdef";
const WAIT: Duration = Duration::from_secs(20);

struct Journey {
    root: PathBuf,
    server: Mutex<Option<Child>>,
}

impl Journey {
    fn start() -> (Arc<Self>, String) {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let root =
            std::env::temp_dir().join(format!("af-factory-live-{}-{nanos}", std::process::id()));
        let journey = Arc::new(Self {
            root: root.clone(),
            server: Mutex::new(None),
        });
        for folder in ["data", "lock", "bin", "state", "alpha", "beta"] {
            std::fs::create_dir_all(root.join(folder)).expect("create the test folders");
        }
        let stub_cli = root.join("bin/stub-cli");
        std::fs::write(&stub_cli, "#!/bin/sh\necho '0.0.0'\n").expect("write stub cli");
        std::fs::set_permissions(&stub_cli, std::fs::Permissions::from_mode(0o755))
            .expect("chmod stub cli");
        std::fs::write(
            root.join("data/settings.json"),
            json!({"setupCompleted": true, "setup": {"completed": true}}).to_string(),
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
            .env("AFDESK_HOME", root.join("data"))
            .env("AF_DESK_HOME", root.join("data"))
            .env("HOME", root.join("lock"))
            .env_remove("AF_BIN")
            .env_remove("AGY_HOME")
            .env("AFDESK_DISABLE_LIVE_MODEL_DISCOVERY", "1")
            .env("AFDESK_TEST_DISCOVERY_BIN_CLAUDE", &stub_cli)
            .env("AFDESK_TEST_DISCOVERY_BIN_CODEX", root.join("absent"))
            .env("AFDESK_TEST_DISCOVERY_BIN_AGY", root.join("absent"))
            .env("AGENT_FLOW_STATE_ROOT", root.join("state"))
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .expect("spawn af-desk-server");
        let stdout = child.stdout.take().expect("server stdout");
        *journey.server.lock().expect("server slot") = Some(child);
        let mut lines = BufReader::new(stdout);
        let mut line = String::new();
        lines.read_line(&mut line).expect("read the ready line");
        let ready: Value = serde_json::from_str(line.trim()).expect("ready line");
        assert_eq!(ready["ready"], json!(true), "{ready}");
        std::thread::spawn(move || std::io::copy(&mut lines, &mut std::io::sink()));
        (journey, format!("127.0.0.1:{}", ready["port"]))
    }

    fn cleanup(&self) {
        let server = self.server.lock().ok().and_then(|mut slot| slot.take());
        if let Some(mut child) = server {
            let _ = child.kill();
            let _ = child.wait();
        }
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

impl Drop for Journey {
    fn drop(&mut self) {
        self.cleanup();
    }
}

fn http_json(address: &str, method: &str, path: &str, body: Option<&Value>) -> (u16, Value) {
    let payload = body.map(Value::to_string).unwrap_or_default();
    let mut stream = TcpStream::connect(address).expect("connect to the server");
    stream
        .set_read_timeout(Some(WAIT))
        .expect("set the timeout");
    write!(
        stream,
        "{method} {path} HTTP/1.0\r\nHost: {address}\r\nAuthorization: Bearer {HOST_TOKEN}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{payload}",
        payload.len()
    )
    .expect("send the request");
    let mut reply = String::new();
    stream.read_to_string(&mut reply).expect("read the reply");
    let (head, body) = reply.split_once("\r\n\r\n").expect("split the reply");
    let status = head.split_whitespace().nth(1).expect("status");
    (
        status.parse().expect("status number"),
        serde_json::from_str(body).unwrap_or(Value::Null),
    )
}

async fn wait_for(
    cx: &mut AsyncApp,
    label: &str,
    timeout: Duration,
    mut done: impl FnMut(&mut AsyncApp) -> Result<bool, String>,
) -> Result<(), String> {
    let started = Instant::now();
    while !done(cx)? {
        if started.elapsed() >= timeout {
            return Err(format!("timed out waiting for {label}"));
        }
        cx.background_executor()
            .timer(Duration::from_millis(25))
            .await;
    }
    Ok(())
}

fn draw_window(window: AnyWindowHandle, cx: &mut AsyncApp) -> Result<(), String> {
    window
        .update(cx, |_, window, cx| {
            window.refresh();
            window.draw(cx).clear();
        })
        .map_err(|err| format!("draw window: {err}"))
}

fn ok(address: &str, method: &str, path: &str, body: Value) -> Value {
    let (status, reply) = http_json(address, method, path, Some(&body));
    assert!(
        matches!(status, 200 | 201),
        "{method} {path}: {status} {reply}"
    );
    reply
}

const HELD: Duration = Duration::from_millis(1500);

#[derive(Default)]
struct Line {
    cut: AtomicBool,
    hold_reads: AtomicBool,
    reads: AtomicUsize,
    open: Mutex<Vec<TcpStream>>,
}

impl Line {
    fn start(server: String, watched: String) -> (Arc<Self>, String) {
        let line = Arc::new(Self::default());
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind the relay");
        let address = listener.local_addr().expect("relay address").to_string();
        let shared = Arc::clone(&line);
        std::thread::spawn(move || {
            for client in listener.incoming().flatten() {
                if shared.cut.load(Ordering::SeqCst) {
                    continue;
                }
                let Ok(server) = TcpStream::connect(&server) else {
                    continue;
                };
                shared.pass(client, server, watched.clone());
            }
        });
        (line, address)
    }

    fn pass(self: &Arc<Self>, client: TcpStream, server: TcpStream, watched: String) {
        let copies = [&client, &server].map(|stream| stream.try_clone().expect("copy stream"));
        self.open.lock().expect("relay streams").extend(copies);
        let held = Arc::new(AtomicBool::new(false));
        let asked = Arc::clone(&held);
        let line = Arc::clone(self);
        let (from, to) = (
            client.try_clone().expect("client"),
            server.try_clone().expect("server"),
        );
        std::thread::spawn(move || {
            pump(from, to, |bytes| {
                if String::from_utf8_lossy(bytes).contains(&watched) {
                    line.reads.fetch_add(1, Ordering::SeqCst);
                    asked.store(line.hold_reads.load(Ordering::SeqCst), Ordering::SeqCst);
                }
            });
        });
        std::thread::spawn(move || {
            pump(server, client, |_| {
                if held.swap(false, Ordering::SeqCst) {
                    std::thread::sleep(HELD);
                }
            });
        });
    }

    fn set_cut(&self, cut: bool) {
        self.cut.store(cut, Ordering::SeqCst);
        if cut {
            for stream in self.open.lock().expect("relay streams").drain(..) {
                let _ = stream.shutdown(Shutdown::Both);
            }
        }
    }
}

fn pump(mut from: TcpStream, mut to: TcpStream, mut seen: impl FnMut(&[u8])) {
    let mut buffer = [0_u8; 16 * 1024];
    while let Ok(read) = from.read(&mut buffer) {
        if read == 0 {
            break;
        }
        seen(&buffer[..read]);
        if to.write_all(&buffer[..read]).is_err() {
            break;
        }
    }
    let _ = to.shutdown(Shutdown::Both);
}

fn admit(address: &str, project: &str, work_key: &str) -> String {
    let reply = ok(
        address,
        "POST",
        &format!("/api/projects/{project}/factory/admit"),
        json!({"workKey": work_key, "stage": "queued"}),
    );
    reply["id"].as_str().expect("item id").to_string()
}

struct Screen<'a> {
    cx: &'a mut AsyncApp,
    window: AnyWindowHandle,
    app: &'a Entity<DeskApp>,
}

impl Screen<'_> {
    fn keys(app: &DeskApp, cx: &gpui::App) -> Option<Vec<String>> {
        app.factory_incidents_pane.read(cx).factory_work_keys()
    }

    async fn shows(&mut self, expected: &[&str]) -> Result<(), String> {
        let app = self.app.clone();
        let wanted: BTreeSet<String> = expected.iter().map(ToString::to_string).collect();
        let mut seen = None;
        let found = wait_for(self.cx, "the work on the factory screen", WAIT, |cx| {
            seen = app
                .read_with(cx, Self::keys)
                .map_err(|err| err.to_string())?
                .map(|keys| keys.into_iter().collect::<BTreeSet<_>>());
            Ok(seen.as_ref() == Some(&wanted))
        })
        .await;
        draw_window(self.window, self.cx)?;
        found.map_err(|err| format!("{err}: {seen:?}"))
    }

    async fn shows_item_stage(&mut self, work_key: &str, expected: &str) -> Result<(), String> {
        let app = self.app.clone();
        let key = work_key.to_string();
        let mut seen = None;
        let found = wait_for(
            self.cx,
            "the item stage on the factory screen",
            WAIT,
            |cx| {
                seen = app
                    .read_with(cx, |app, cx| {
                        app.factory_incidents_pane.read(cx).factory_item_stage(&key)
                    })
                    .map_err(|err| err.to_string())?;
                Ok(seen.as_deref() == Some(expected))
            },
        )
        .await;
        draw_window(self.window, self.cx)?;
        found.map_err(|err| format!("{err}: {seen:?}"))
    }

    async fn shows_loop_state(&mut self, expected: &str) -> Result<(), String> {
        let app = self.app.clone();
        let mut seen = None;
        let found = wait_for(
            self.cx,
            "the loop state on the factory screen",
            WAIT,
            |cx| {
                seen = app
                    .read_with(cx, |app, cx| {
                        app.factory_incidents_pane.read(cx).factory_loop_state()
                    })
                    .map_err(|err| err.to_string())?;
                Ok(seen.as_deref() == Some(expected))
            },
        )
        .await;
        draw_window(self.window, self.cx)?;
        found.map_err(|err| format!("{err}: {seen:?}"))
    }

    async fn shows_stop_state(&mut self, expected: StopState) -> Result<(), String> {
        let app = self.app.clone();
        let mut seen = None;
        let found = wait_for(self.cx, "the global stop state", WAIT, |cx| {
            seen = Some(
                app.read_with(cx, |app, cx| app.factory_stop.read(cx).state())
                    .map_err(|err| err.to_string())?,
            );
            Ok(seen == Some(expected))
        })
        .await;
        draw_window(self.window, self.cx)?;
        found.map_err(|err| format!("{err}: {seen:?}"))
    }

    async fn open(&mut self, project: &str) -> Result<(), String> {
        let app = self.app.clone();
        let id = project.to_string();
        wait_for(self.cx, "the project", WAIT, |cx| {
            app.read_with(cx, |app, cx| {
                app.settings_pane
                    .read(cx)
                    .projects
                    .iter()
                    .any(|row| row.id == id)
            })
            .map_err(|err| err.to_string())
        })
        .await?;
        self.window
            .update(self.cx, |_, window, cx| {
                app.update(cx, |app, cx| {
                    app.pick_project(ProjectPicker::Switch, cx);
                    app.global_search_modal.update(cx, |modal, cx| {
                        modal.focus_handle.focus(window);
                        modal.replace_text_in_range(None, &id, window, cx);
                    });
                });
            })
            .map_err(|err| err.to_string())?;
        draw_window(self.window, self.cx)?;
        self.window
            .update(self.cx, |_, window, cx| {
                window.dispatch_keystroke(Keystroke::parse("enter").expect("enter key"), cx);
            })
            .map_err(|err| err.to_string())?;
        wait_for(self.cx, "the selected project", WAIT, |cx| {
            app.read_with(cx, |app, _| {
                !app.show_global_search_modal
                    && app.active_project_id.as_deref() == Some(id.as_str())
            })
            .map_err(|err| err.to_string())
        })
        .await?;
        self.window
            .update(self.cx, |_, window, cx| {
                app.update(cx, |app, cx| {
                    app.switch_session_submode(CenterMode::FactoryIncidents, window, cx);
                });
            })
            .map_err(|err| err.to_string())?;
        draw_window(self.window, self.cx)
    }
}

async fn run_journey(screen: &mut Screen<'_>, server: &str, line: &Line) -> Result<(), String> {
    screen.open("alpha").await?;
    screen.shows(&[]).await?;
    let mut outcomes = Vec::new();

    let first_id = admit(server, "alpha", "first");
    outcomes.push((
        "new work without opening the screen again",
        screen.shows(&["first"]).await,
    ));

    let before = line.reads.load(Ordering::SeqCst);
    admit(server, "beta", "elsewhere");
    screen.cx.background_executor().timer(HELD).await;
    let after = line.reads.load(Ordering::SeqCst);
    let unchanged = screen.shows(&["first"]).await;
    outcomes.push((
        "no read for work in another project",
        unchanged.and(if before == after {
            Ok(())
        } else {
            Err(format!("{} reads", after - before))
        }),
    ));

    line.hold_reads.store(true, Ordering::SeqCst);
    let before = line.reads.load(Ordering::SeqCst);
    let batch_started = Instant::now();
    for work_key in ["second", "third", "fourth", "fifth", "sixth"] {
        admit(server, "alpha", work_key);
        screen
            .cx
            .background_executor()
            .timer(Duration::from_millis(150))
            .await;
    }
    let batch_elapsed = batch_started.elapsed();
    let all = ["first", "second", "third", "fourth", "fifth", "sixth"];
    let shown = screen.shows(&all).await;
    let reads = line.reads.load(Ordering::SeqCst) - before;
    line.hold_reads.store(false, Ordering::SeqCst);
    outcomes.push((
        "one read at a time when changes pile up",
        shown.and(if (1..=2).contains(&reads) {
            Ok(())
        } else {
            Err(format!(
                "{reads} reads for 5 changes (batch_ms={})",
                batch_elapsed.as_millis()
            ))
        }),
    ));

    line.set_cut(true);
    admit(server, "alpha", "missed");
    screen.cx.background_executor().timer(HELD).await;
    line.set_cut(false);
    let caught_up = [&all[..], &["missed"]].concat();
    outcomes.push((
        "work missed while the connection was down",
        screen.shows(&caught_up).await,
    ));

    ok(
        server,
        "POST",
        &format!("/api/projects/alpha/factory/items/{first_id}/dismiss"),
        json!({"reason": "journey check"}),
    );
    outcomes.push((
        "item stage change without reloading the screen",
        screen.shows_item_stage("first", "rejected").await,
    ));

    ok(
        server,
        "POST",
        "/api/projects/alpha/kill-switch",
        json!({"active": true}),
    );
    let stopped_loop = screen.shows_loop_state("stopped").await;
    ok(
        server,
        "POST",
        "/api/projects/alpha/factory/resume",
        json!({}),
    );
    outcomes.push((
        "project stop and resume without reloading the screen",
        stopped_loop.and(screen.shows_loop_state("idle").await),
    ));

    let stop_ready = screen.shows_stop_state(StopState::Off).await;
    let global_stop = match stop_ready {
        Ok(()) => {
            let stopped = ok(
                server,
                "POST",
                "/api/factory/kill-switch",
                json!({"active": true}),
            );
            let rev = stopped["revision"].as_u64().expect("global stop revision");
            let on = screen.shows_stop_state(StopState::On(rev)).await;
            ok(
                server,
                "POST",
                "/api/factory/kill-switch",
                json!({"active": false, "expectedRevision": rev}),
            );
            on.and(screen.shows_stop_state(StopState::Off).await)
        }
        Err(err) => Err(err),
    };
    outcomes.push((
        "global stop and resume without reloading the screen",
        global_stop,
    ));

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
        Err(format!("{lost} lost"))
    }
}

pub fn run() {
    let (journey, address) = Journey::start();
    let panic_journey = Arc::clone(&journey);
    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        default_hook(info);
        panic_journey.cleanup();
        std::process::exit(1);
    }));

    ok(
        &address,
        "PATCH",
        "/api/settings",
        json!({"factory": {"enabled": true}}),
    );
    for name in ["alpha", "beta"] {
        ok(
            &address,
            "POST",
            "/api/projects",
            json!({"id": name, "name": name, "path": journey.root.join(name)}),
        );
    }
    let (line, relay) = Line::start(
        address.clone(),
        "GET /api/projects/alpha/factory ".to_string(),
    );
    let base_url = format!("http://{relay}");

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
                            Point::default(),
                            size(Pixels::from(1440.0), Pixels::from(900.0)),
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
                };
                let outcome = run_journey(&mut screen, &address, &line).await;
                journey_in_app.cleanup();
                if let Err(err) = outcome {
                    eprintln!("factory_live_real_server_journey failed: {err}");
                    std::process::exit(1);
                }
                completed_in_app.store(true, Ordering::SeqCst);
                println!("factory_live_real_server_journey: PASSED");
                let _ = cx.update(|cx| cx.quit());
            })
            .detach();
        });

    if !completed.load(Ordering::SeqCst) {
        journey.cleanup();
        eprintln!("the app exited before the factory journey completed");
        std::process::exit(1);
    }
}
