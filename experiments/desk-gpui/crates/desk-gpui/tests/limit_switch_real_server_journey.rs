use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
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
use crate::bots_pane::BotsPane;
use crate::cli::Args;
use crate::icons::DeskAssets;
use crate::{CenterMode, DeskApp, build_app_keybindings, platform_titlebar_options};

const HOST_TOKEN: &str = "limit-switch-journey-token-0123456789abcdef";
const WAIT: Duration = Duration::from_secs(20);

struct Journey {
    root: PathBuf,
    server: Mutex<Option<Child>>,
}

impl Journey {
    fn start() -> (Arc<Self>, String) {
        let root = std::env::temp_dir().join(format!("af-limit-switch-{}", std::process::id()));
        for folder in ["data", "lock", "bin", "state"] {
            std::fs::create_dir_all(root.join(folder)).expect("create the test folders");
        }
        let claude = root.join("bin/claude");
        std::fs::write(&claude, "#!/bin/sh\necho '2.1.300 (Claude Code)'\n").expect("write claude");
        std::fs::set_permissions(&claude, std::fs::Permissions::from_mode(0o755))
            .expect("chmod claude");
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
            .env("AFDESK_TEST_DISCOVERY_BIN_CLAUDE", &claude)
            .env("AFDESK_TEST_DISCOVERY_BIN_CODEX", root.join("absent"))
            .env("AFDESK_TEST_DISCOVERY_BIN_AGY", root.join("absent"))
            .env("AGENT_FLOW_STATE_ROOT", root.join("state"))
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .expect("spawn af-desk-server");
        let mut lines = BufReader::new(child.stdout.take().expect("server stdout"));
        let journey = Arc::new(Self {
            root,
            server: Mutex::new(Some(child)),
        });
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

const KINDS: [(&str, bool); 2] = [("switched-on", true), ("switched-off", false)];

struct Bots {
    address: String,
    ids: [String; 2],
}

impl Bots {
    fn create(address: String) -> Self {
        let ids = KINDS.map(|(slug, on)| {
            let body = json!({
                "slug": slug, "displayName": slug, "kind": "specialist", "role": "review",
                "autonomyLevel": 1, "agentHarness": "a-new-provider",
                "subagentConfig": {
                    "mode": "manual", "maxConcurrency": 1, "failoverOnLimit": on,
                    "subAgents": [{"harness": "claude", "role": "점검"}],
                },
            });
            let reply = ok(&address, "POST", "/api/bots", body);
            let bot = reply.get("bot").unwrap_or(&reply);
            bot["botId"].as_str().expect("botId").to_string()
        });
        Self { address, ids }
    }

    fn saved(&self, id: &str) -> (u64, bool) {
        let (status, reply) = http_json(&self.address, "GET", &format!("/api/bots/{id}"), None);
        assert_eq!(status, 200, "{reply}");
        let config = &reply.get("bot").unwrap_or(&reply)["subagentConfig"];
        (
            config["maxConcurrency"].as_u64().expect("maxConcurrency"),
            config["failoverOnLimit"]
                .as_bool()
                .expect("failoverOnLimit"),
        )
    }
}

struct Screen<'a> {
    cx: &'a mut AsyncApp,
    window: AnyWindowHandle,
    app: &'a Entity<DeskApp>,
}

impl Screen<'_> {
    async fn open_helpers(&mut self, id: &str) -> Result<(), String> {
        let bot_id = id.to_string();
        self.app
            .update(self.cx, |app, cx| {
                app.active_bot_id = Some(bot_id.clone());
                app.center_mode = CenterMode::Bots;
                app.bots_pane.update(cx, |pane, cx| {
                    pane.select_bot_external(bot_id.clone(), cx);
                });
                app.backend.load_bot_scope(bot_id);
                cx.notify();
            })
            .map_err(|err| err.to_string())?;
        let app = self.app.clone();
        wait_for(self.cx, "the helper settings of the bot", WAIT, |cx| {
            app.read_with(cx, |app, cx| {
                let pane = app.bots_pane.read(cx);
                pane.has_bot(id) && pane.bot_subagent_config(id).is_some()
            })
            .map_err(|err| err.to_string())
        })
        .await?;
        self.app
            .update(self.cx, |app, cx| {
                app.bots_pane
                    .update(cx, |pane, cx| pane.open_subagent_config_inspector(id, cx));
            })
            .map_err(|err| err.to_string())?;
        draw_window(self.window, self.cx)
    }

    async fn run_at_once(&mut self, bots: &Bots, id: &str, count: u8) -> Result<(), String> {
        let app = self.app.clone();
        wait_for(self.cx, "the new number on the screen", WAIT, |cx| {
            app.update(cx, |app, cx| {
                app.bots_pane.update(cx, |pane, cx| {
                    let shown = |pane: &BotsPane| {
                        pane.bot_subagent_config(id)
                            .is_some_and(|config| config.max_concurrency == count)
                    };
                    if !shown(pane) {
                        pane.mutate_bot_subagent_config(id, cx, |config, _| {
                            config.max_concurrency = count;
                        });
                    }
                    shown(pane)
                })
            })
            .map_err(|err| err.to_string())
        })
        .await?;
        wait_for(self.cx, "the new number on the server", WAIT, |_| {
            Ok(bots.saved(id).0 == u64::from(count))
        })
        .await?;
        draw_window(self.window, self.cx)
    }
}

fn same<T: PartialEq + std::fmt::Debug>(label: &str, left: T, right: T) -> Result<(), String> {
    if left == right {
        Ok(())
    } else {
        Err(format!("{label}: {left:?} is not {right:?}"))
    }
}

async fn another_change(screen: &mut Screen<'_>, bots: &Bots) -> Result<(), String> {
    for (id, (kind, on)) in bots.ids.iter().zip(KINDS) {
        screen.open_helpers(id).await?;
        screen.run_at_once(bots, id, 3).await?;
        same(kind, bots.saved(id), (3, on))?;
    }
    Ok(())
}

#[cfg(feature = "gallery-observe")]
async fn a_press(screen: &mut Screen<'_>, bots: &Bots) -> Result<(), String> {
    for (id, (kind, on)) in bots.ids.iter().zip(KINDS) {
        screen.open_helpers(id).await?;
        let nodes = super::project_home_layout_real_server_journey::observe_frame(
            screen.cx,
            screen.window,
        );
        let switch_index = nodes
            .iter()
            .position(|node| node.id.as_deref() == Some("bots-insp-subagent-failover"))
            .ok_or_else(|| format!("{kind}: missing bots-insp-subagent-failover"))?;
        let switch_node = &nodes[switch_index];
        let switch_has_check = switch_node
            .text
            .as_ref()
            .is_some_and(|t| t.text.contains('✓'))
            || nodes
                .iter()
                .skip(switch_index + 1)
                .take_while(|node| node.depth > switch_node.depth)
                .any(|node| node.text.as_ref().is_some_and(|t| t.text.contains('✓')));
        if switch_has_check {
            return Err(format!("{kind}: limit switch showed a check mark"));
        }
        let reason = crate::ui_components::LIMIT_SWITCH_REASON;
        if !nodes.iter().any(|node| {
            node.text
                .as_ref()
                .is_some_and(|t| t.text.contains(reason) && t.shown == t.text)
        }) {
            return Err(format!("{kind}: missing or truncated reason text"));
        }
        super::project_home_layout_real_server_journey::click_node(
            screen.cx,
            screen.window,
            "bots-insp-subagent-failover",
        );
        screen.run_at_once(bots, id, 2).await?;
        same(kind, bots.saved(id), (2, on))?;
    }
    Ok(())
}

async fn run_journey(screen: &mut Screen<'_>, bots: &Bots) -> Result<(), String> {
    let outcomes = [
        (
            "the saved switch after another change",
            another_change(screen, bots).await,
        ),
        #[cfg(feature = "gallery-observe")]
        (
            "the saved switch after a press",
            a_press(screen, bots).await,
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
    let (journey, address) = Journey::start();
    let panic_journey = Arc::clone(&journey);
    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        default_hook(info);
        panic_journey.cleanup();
        std::process::exit(1);
    }));

    let base_url = format!("http://{address}");
    let bots = Bots::create(address);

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
                            size(px(1440.0), px(2400.0)),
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
                let outcome = run_journey(&mut screen, &bots).await;
                journey_in_app.cleanup();
                if let Err(err) = outcome {
                    eprintln!("limit_switch_real_server_journey failed: {err}");
                    std::process::exit(1);
                }
                completed_in_app.store(true, Ordering::SeqCst);
                println!("limit_switch_real_server_journey: PASSED");
                let _ = cx.update(|cx| cx.quit());
            })
            .detach();
        });

    if !completed.load(Ordering::SeqCst) {
        journey.cleanup();
        eprintln!("the app exited before the limit switch journey completed");
        std::process::exit(1);
    }
}
