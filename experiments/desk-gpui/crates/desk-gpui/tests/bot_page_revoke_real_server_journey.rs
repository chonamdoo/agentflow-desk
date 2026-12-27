use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use desk_protocol::bot_pages::PageView;
use desk_protocol::{CreateBotRequest, DeskClient, DeskConfig, HostMode};
use gpui::{
    AnyWindowHandle, AppContext, AsyncApp, Bounds, Entity, Pixels, Point, WindowBounds,
    WindowOptions, size,
};
use serde_json::{Value, json};

use crate::backend::{BackendController, BackendMsg, ConnectionMode};
use crate::bench::BenchTracker;
use crate::bots_pane::BotsPane;
use crate::cli::Args;
use crate::icons::DeskAssets;
use crate::{DeskApp, build_app_keybindings, platform_titlebar_options};

const HOST_TOKEN: &str = "bot-page-revoke-journey-token-0123456789abcdef";
const WAIT: Duration = Duration::from_secs(60);
const SETTLE: Duration = Duration::from_secs(3);

struct Server {
    root: PathBuf,
    port: u16,
    child: Mutex<Option<Child>>,
}

impl Server {
    fn start() -> Arc<Self> {
        let root = std::env::temp_dir().join(format!("af-page-revoke-{}", std::process::id()));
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

    fn post(&self, path: &str, body: &Value) -> Result<(), String> {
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
        let head = reply.split("\r\n\r\n").next().unwrap_or_default();
        if head.contains(" 200 ") || head.contains(" 201 ") {
            Ok(())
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

const MAX_HTTP_HEAD_BYTES: usize = 16 * 1024;

fn find_header_end(buf: &[u8]) -> Option<usize> {
    buf.windows(4).position(|window| window == b"\r\n\r\n")
}

fn read_http_head(stream: &mut TcpStream) -> Option<(Vec<u8>, bool)> {
    let mut buf = Vec::new();
    let mut chunk = [0u8; 2048];
    loop {
        let remaining = MAX_HTTP_HEAD_BYTES.saturating_sub(buf.len());
        if remaining == 0 {
            return Some((buf, false));
        }
        let limit = remaining.min(chunk.len());
        let n = match stream.read(&mut chunk[..limit]) {
            Ok(0) => return (!buf.is_empty()).then_some((buf, false)),
            Ok(n) => n,
            Err(_) => return (!buf.is_empty()).then_some((buf, false)),
        };
        buf.extend_from_slice(&chunk[..n]);
        if find_header_end(&buf).is_some() {
            return Some((buf, true));
        }
    }
}

fn is_ws_upgrade_request(buf: &[u8]) -> bool {
    let Some(end) = find_header_end(buf) else {
        return false;
    };
    let head = String::from_utf8_lossy(&buf[..end]);
    let mut lines = head.lines();
    let Some(request_line) = lines.next() else {
        return false;
    };
    let is_ws_path = request_line
        .split_whitespace()
        .nth(1)
        .is_some_and(|target| target == "/ws" || target.starts_with("/ws?"));
    request_line.starts_with("GET ")
        && is_ws_path
        && lines.any(|line| {
            line.split_once(':').is_some_and(|(name, value)| {
                name.trim().eq_ignore_ascii_case("upgrade")
                    && value.trim().eq_ignore_ascii_case("websocket")
            })
        })
}

fn is_switching_protocols_response(buf: &[u8]) -> bool {
    let Some(end) = find_header_end(buf) else {
        return false;
    };
    let head = String::from_utf8_lossy(&buf[..end]);
    let Some(status_line) = head.lines().next() else {
        return false;
    };
    let mut parts = status_line.split_whitespace();
    parts.next().is_some_and(|ver| ver.starts_with("HTTP/1.")) && parts.next() == Some("101")
}

struct Relay {
    port: u16,
    stop: Arc<AtomicBool>,
    pause_ws: Arc<AtomicBool>,
    ws_connections: Arc<AtomicUsize>,
    active_ws: Arc<AtomicUsize>,
    ws_sockets: Arc<Mutex<Vec<(TcpStream, TcpStream)>>>,
}

impl Relay {
    fn start(target_port: u16) -> Arc<Self> {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind relay");
        let port = listener.local_addr().expect("relay addr").port();
        listener
            .set_nonblocking(true)
            .expect("nonblocking relay listener");
        let stop = Arc::new(AtomicBool::new(false));
        let pause_ws = Arc::new(AtomicBool::new(false));
        let ws_connections = Arc::new(AtomicUsize::new(0));
        let active_ws = Arc::new(AtomicUsize::new(0));
        let ws_sockets = Arc::new(Mutex::new(Vec::<(TcpStream, TcpStream)>::new()));
        let stop_loop = Arc::clone(&stop);
        let pause_loop = Arc::clone(&pause_ws);
        let ws_count_loop = Arc::clone(&ws_connections);
        let active_ws_loop = Arc::clone(&active_ws);
        let sockets_loop = Arc::clone(&ws_sockets);
        std::thread::spawn(move || {
            while !stop_loop.load(Ordering::Acquire) {
                let (mut client, _) = match listener.accept() {
                    Ok(pair) => pair,
                    Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {
                        std::thread::sleep(Duration::from_millis(10));
                        continue;
                    }
                    Err(_) => break,
                };
                let pause_conn = Arc::clone(&pause_loop);
                let ws_count = Arc::clone(&ws_count_loop);
                let active = Arc::clone(&active_ws_loop);
                let sockets = Arc::clone(&sockets_loop);
                std::thread::spawn(move || {
                    let _ = client.set_nonblocking(false);
                    let _ = client.set_read_timeout(Some(Duration::from_secs(5)));
                    let Some((req_buf, has_req_end)) = read_http_head(&mut client) else {
                        return;
                    };
                    let is_ws_req = has_req_end && is_ws_upgrade_request(&req_buf);
                    if is_ws_req && pause_conn.load(Ordering::Acquire) {
                        let _ = client.shutdown(Shutdown::Both);
                        return;
                    }
                    let Ok(mut upstream) = TcpStream::connect(("127.0.0.1", target_port)) else {
                        let _ = client.shutdown(Shutdown::Both);
                        return;
                    };
                    if upstream.write_all(&req_buf).is_err() {
                        let _ = client.shutdown(Shutdown::Both);
                        return;
                    }
                    let mut upgraded = false;
                    if is_ws_req {
                        let _ = upstream.set_read_timeout(Some(Duration::from_secs(5)));
                        let Some((resp_buf, has_resp_end)) = read_http_head(&mut upstream) else {
                            let _ = client.shutdown(Shutdown::Both);
                            let _ = upstream.shutdown(Shutdown::Both);
                            return;
                        };
                        if client.write_all(&resp_buf).is_err() {
                            let _ = client.shutdown(Shutdown::Both);
                            let _ = upstream.shutdown(Shutdown::Both);
                            return;
                        }
                        if has_resp_end && is_switching_protocols_response(&resp_buf) {
                            let registered = match (client.try_clone(), upstream.try_clone()) {
                                (Ok(c_dup), Ok(u_dup)) => {
                                    if let Ok(mut list) = sockets.lock() {
                                        if pause_conn.load(Ordering::Acquire) {
                                            false
                                        } else {
                                            list.push((c_dup, u_dup));
                                            ws_count.fetch_add(1, Ordering::AcqRel);
                                            active.fetch_add(1, Ordering::AcqRel);
                                            true
                                        }
                                    } else {
                                        false
                                    }
                                }
                                _ => false,
                            };
                            if !registered {
                                let _ = client.shutdown(Shutdown::Both);
                                let _ = upstream.shutdown(Shutdown::Both);
                                return;
                            }
                            upgraded = true;
                        }
                    }
                    let _ = client.set_read_timeout(None);
                    let _ = upstream.set_read_timeout(None);
                    let (Ok(mut c_read), Ok(mut u_write)) =
                        (client.try_clone(), upstream.try_clone())
                    else {
                        if upgraded {
                            active.fetch_sub(1, Ordering::AcqRel);
                        }
                        return;
                    };
                    let t1 = std::thread::spawn(move || {
                        let _ = std::io::copy(&mut c_read, &mut u_write);
                        let _ = u_write.shutdown(Shutdown::Write);
                    });
                    let _ = std::io::copy(&mut upstream, &mut client);
                    let _ = client.shutdown(Shutdown::Write);
                    let _ = t1.join();
                    if upgraded {
                        active.fetch_sub(1, Ordering::AcqRel);
                    }
                });
            }
        });
        Arc::new(Self {
            port,
            stop,
            pause_ws,
            ws_connections,
            active_ws,
            ws_sockets,
        })
    }

    fn url(&self) -> String {
        format!("http://127.0.0.1:{}", self.port)
    }

    fn pause_ws(&self, paused: bool) {
        self.pause_ws.store(paused, Ordering::Release);
    }

    fn ws_connections(&self) -> usize {
        self.ws_connections.load(Ordering::Acquire)
    }

    fn active_ws(&self) -> usize {
        self.active_ws.load(Ordering::Acquire)
    }

    fn drop_ws(&self) {
        let sockets = match self.ws_sockets.lock() {
            Ok(mut guard) => std::mem::take(&mut *guard),
            Err(_) => return,
        };
        for (client, upstream) in sockets {
            let _ = client.shutdown(Shutdown::Both);
            let _ = upstream.shutdown(Shutdown::Both);
        }
    }

    fn stop(&self) {
        self.stop.store(true, Ordering::Release);
        self.drop_ws();
    }
}

impl Drop for Relay {
    fn drop(&mut self) {
        self.stop();
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Shown {
    Closed,
    Loading,
    Page(String),
    List(Vec<String>),
    Refused(u16),
    Other(String),
}

fn shown(pane: &BotsPane) -> (u64, Shown) {
    let Some((serial, view)) = pane.page_state() else {
        return (0, Shown::Closed);
    };
    let shown = match view {
        None => Shown::Loading,
        Some(PageView::Preview(page)) => Shown::Page(
            page.cards
                .iter()
                .flat_map(|card| card.rows.iter().flatten().cloned())
                .collect::<Vec<_>>()
                .join(" "),
        ),
        Some(PageView::Library(items)) => {
            Shown::List(items.iter().map(|(_, label)| label.clone()).collect())
        }
        Some(PageView::Failed(Some(status))) => Shown::Refused(*status),
        Some(other) => Shown::Other(format!("{other:?}")),
    };
    (serial, shown)
}

struct Screen<'a> {
    cx: &'a mut AsyncApp,
    window: AnyWindowHandle,
    app: &'a Entity<DeskApp>,
    server: Arc<Server>,
    relay: Arc<Relay>,
    client: DeskClient,
    runtime: Arc<tokio::runtime::Runtime>,
    bot: String,
}

impl Screen<'_> {
    fn draw(&mut self) -> Result<(), String> {
        self.window
            .update(self.cx, |_, window, cx| {
                window.refresh();
                window.draw(cx).clear();
            })
            .map_err(|err| format!("draw the window: {err}"))
    }

    fn pane<T>(&mut self, read: impl Fn(&BotsPane) -> T) -> Result<T, String> {
        self.app
            .read_with(self.cx, |app, cx| read(app.bots_pane.read(cx)))
            .map_err(|err| err.to_string())
    }

    async fn pause(&mut self, time: Duration) {
        self.cx.background_executor().timer(time).await;
    }

    async fn wait_for(
        &mut self,
        label: &str,
        done: impl Fn(&BotsPane) -> bool,
    ) -> Result<(), String> {
        let started = Instant::now();
        loop {
            self.draw()?;
            if self.pane(&done)? {
                return Ok(());
            }
            if started.elapsed() >= WAIT {
                return Err(format!(
                    "timed out waiting for {label}: {:?}",
                    self.pane(shown)?
                ));
            }
            self.pause(Duration::from_millis(50)).await;
        }
    }

    fn open(&mut self, page: Option<&str>) -> Result<(), String> {
        let app = self.app.clone();
        let page = page.map(str::to_owned);
        self.window
            .update(self.cx, |_, window, cx| {
                app.update(cx, |app, cx| {
                    app.bots_pane
                        .update(cx, |pane, cx| pane.open_pages(page, window, cx))
                })
            })
            .map_err(|err| err.to_string())
    }

    fn publish(&self, page: &str, text: &str) -> Result<(), String> {
        self.server.post(
            &format!("/api/bots/{}/pages", self.bot),
            &json!({"pageId": page, "title": page, "sourceKind": "page_blocks_v1",
                "blocks": [{"kind": "Callout", "tone": "info", "title": "메모", "body": text}]}),
        )
    }

    fn revoke(&self, page: &str) -> Result<(), String> {
        self.runtime
            .block_on(self.client.revoke_bot_page(&self.bot, page))
            .map(|_| ())
            .map_err(|err| err.to_string())
    }

    async fn show(&mut self, page: &str, text: &str) -> Result<(), String> {
        self.publish(page, text)?;
        self.pause(Duration::from_millis(500)).await;
        self.open(Some(page))?;
        let want = Shown::Page(text.to_owned());
        self.wait_for("the page to open", move |pane| shown(pane).1 == want)
            .await
    }

    async fn gone(&mut self) -> Result<(), String> {
        self.wait_for("the revoked page to leave the screen", |pane| {
            shown(pane).1 == Shown::Refused(410)
        })
        .await
    }
}

async fn updated(screen: &mut Screen<'_>) -> Result<(), String> {
    screen.show("updated", "first words").await?;
    screen.publish("updated", "new words")?;
    screen
        .wait_for("the new words", |pane| {
            shown(pane).1 == Shown::Page("new words".to_owned())
        })
        .await
}

async fn other_page(screen: &mut Screen<'_>) -> Result<(), String> {
    screen.publish("neighbour", "another page")?;
    screen.show("kept", "stays here").await?;
    screen.revoke("neighbour")?;
    screen.pause(SETTLE).await;
    screen.draw()?;
    let now = screen.pane(shown)?.1;
    if now == Shown::Page("stays here".to_owned()) {
        Ok(())
    } else {
        Err(format!("revoking another page changed this one: {now:?}"))
    }
}

async fn revoked(screen: &mut Screen<'_>) -> Result<(), String> {
    screen.show("revoked", "secret words").await?;
    screen.revoke("revoked")?;
    screen.gone().await
}

async fn revoked_in_list(screen: &mut Screen<'_>) -> Result<(), String> {
    screen.publish("listed", "in the list")?;
    screen.open(None)?;
    screen
        .wait_for("the list", |pane| {
            matches!(&shown(pane).1, Shown::List(items) if items.iter().any(|i| i == "listed"))
        })
        .await?;
    screen.revoke("listed")?;
    screen
        .wait_for("the list to drop the title", |pane| {
            matches!(&shown(pane).1, Shown::List(items) if !items.iter().any(|i| i == "listed"))
        })
        .await
}

async fn revoked_here(screen: &mut Screen<'_>) -> Result<(), String> {
    screen.show("mine", "my words").await?;
    let serial = screen.pane(shown)?.0;
    let app = screen.app.clone();
    app.update(screen.cx, |app, cx| {
        app.bots_pane
            .update(cx, |pane, cx| pane.revoke_active_page(serial, cx))
    })
    .map_err(|err| err.to_string())?;
    screen.gone().await?;
    screen.pause(SETTLE).await;
    screen.draw()?;
    let now = screen.pane(shown)?.1;
    if now == Shown::Refused(410) {
        Ok(())
    } else {
        Err(format!("the reason changed afterwards: {now:?}"))
    }
}

async fn read_again(screen: &mut Screen<'_>) -> Result<(), String> {
    screen.show("resynced", "still valid").await?;
    let serial = screen.pane(shown)?.0;
    let active_started = Instant::now();
    while screen.relay.active_ws() < 1 {
        if active_started.elapsed() >= WAIT {
            return Err("timed out waiting for an active upgraded WebSocket".to_owned());
        }
        screen.pause(Duration::from_millis(20)).await;
    }
    let before = screen.relay.ws_connections();
    screen.relay.pause_ws(true);
    screen.relay.drop_ws();
    let started = Instant::now();
    while screen.relay.active_ws() > 0 {
        if started.elapsed() >= WAIT {
            screen.relay.pause_ws(false);
            return Err("timed out waiting for the active WebSocket to close".to_owned());
        }
        screen.pause(Duration::from_millis(20)).await;
    }
    screen.publish("resynced", "after resync")?;
    screen.relay.pause_ws(false);
    let reconnect_started = Instant::now();
    while screen.relay.ws_connections() <= before
        || screen.relay.active_ws() < 1
        || !screen
            .app
            .read_with(screen.cx, |app, _| app.is_connected_health())
            .map_err(|err| err.to_string())?
    {
        if reconnect_started.elapsed() >= WAIT {
            return Err("timed out waiting for the WebSocket to reconnect".to_owned());
        }
        screen.pause(Duration::from_millis(25)).await;
    }
    screen
        .wait_for(
            "the open page to reflect the update after a real resync",
            move |pane| {
                let (now, view) = shown(pane);
                now > serial && view == Shown::Page("after resync".to_owned())
            },
        )
        .await
}

async fn run_journey(screen: &mut Screen<'_>, backend: &BackendController) -> Result<(), String> {
    let bot = screen.bot.clone();
    let started = Instant::now();
    while screen
        .app
        .read_with(screen.cx, |app, cx| {
            !app.bots_pane
                .read(cx)
                .bots()
                .iter()
                .any(|item| item.bot_id == bot)
        })
        .map_err(|err| err.to_string())?
    {
        if started.elapsed() >= WAIT {
            return Err("the bot never reached the list".to_owned());
        }
        screen.pause(Duration::from_millis(50)).await;
    }
    backend
        .ui_tx
        .try_send(BackendMsg::SelectBot(bot.clone()))
        .map_err(|err| err.to_string())?;
    screen
        .wait_for("the bot chat", move |pane| {
            pane.selected_bot_id() == Some(bot.as_str()) && !pane.is_input_disabled()
        })
        .await?;
    let outcomes = [
        ("an updated page shows its new words", updated(screen).await),
        (
            "another page's revoke changes nothing",
            other_page(screen).await,
        ),
        (
            "a revoked page leaves the open viewer",
            revoked(screen).await,
        ),
        (
            "the open list drops a revoked title",
            revoked_in_list(screen).await,
        ),
        (
            "a revoke from this window says why",
            revoked_here(screen).await,
        ),
        (
            "an open page is read again after a resync",
            read_again(screen).await,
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
    if lost == 0 {
        Ok(())
    } else {
        Err(format!("{lost} promises were lost"))
    }
}

pub fn run() {
    let server = Server::start();
    let relay = Relay::start(server.port);
    let panic_server = Arc::clone(&server);
    let panic_relay = Arc::clone(&relay);
    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        default_hook(info);
        panic_relay.stop();
        panic_server.cleanup();
        std::process::exit(1);
    }));

    let runtime = Arc::new(
        tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .expect("tokio runtime"),
    );
    let client = DeskClient::new(DeskConfig::new(server.url(), HOST_TOKEN).expect("config"))
        .expect("client");
    let bot = runtime
        .block_on(client.create_bot(&CreateBotRequest {
            slug: "page-owner".to_owned(),
            display_name: "page-owner".to_owned(),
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
        DeskClient::new(DeskConfig::new(relay.url(), HOST_TOKEN).expect("config")).expect("client"),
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
    let relay_in_app = Arc::clone(&relay);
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
                let mut screen = Screen {
                    cx,
                    window: handle.into(),
                    app: &app,
                    server: Arc::clone(&server_in_app),
                    relay: Arc::clone(&relay_in_app),
                    client,
                    runtime,
                    bot,
                };
                let outcome = run_journey(&mut screen, &backend_in_app).await;
                relay_in_app.stop();
                server_in_app.cleanup();
                if let Err(err) = outcome {
                    eprintln!("bot_page_revoke_real_server_journey failed: {err}");
                    std::process::exit(1);
                }
                completed_in_app.store(true, Ordering::SeqCst);
                println!("bot_page_revoke_real_server_journey: PASSED");
                let _ = cx.update(|cx| cx.quit());
            })
            .detach();
        });

    if !completed.load(Ordering::SeqCst) {
        relay.stop();
        server.cleanup();
        eprintln!("the app exited before the bot page journey completed");
        std::process::exit(1);
    }
}
