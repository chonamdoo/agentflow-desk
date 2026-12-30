use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use chrono::{Local, NaiveTime};
use desk_protocol::{DeskClient, DeskConfig, HostMode};
use gpui::{
    AnyWindowHandle, AppContext, AsyncApp, Bounds, Entity, Point, WindowBounds, WindowOptions, px,
    size,
};
use serde_json::{Value, json};

use crate::backend::{BackendController, ConnectionMode};
use crate::bench::BenchTracker;
use crate::cli::Args;
use crate::icons::DeskAssets;
use crate::{
    DeskApp, build_app_keybindings, platform_titlebar_options, status_bar_connection_copy,
};

const HOST_TOKEN: &str = "connection-status-journey-token-0123456789abcdef";
const WAIT: Duration = Duration::from_secs(60);

struct Journey {
    root: PathBuf,
    port: u16,
    server: Mutex<Option<Child>>,
}

impl Journey {
    fn start() -> Arc<Self> {
        let root = std::env::temp_dir().join(format!("af-connection-{}", std::process::id()));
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
        let journey = Arc::new(Self {
            root,
            port,
            server: Mutex::new(None),
        });
        journey.start_server().expect("start the server");
        journey
    }

    fn start_server(&self) -> Result<(), String> {
        let mut child = Command::new(crate::test_server_bin::af_desk_server_bin())
            .args([
                "--host",
                "127.0.0.1",
                "--port",
                &self.port.to_string(),
                "--instance-id",
                "conn-journey-instance",
            ])
            .arg("--data-dir")
            .arg(self.root.join("data"))
            .arg("--lock-home")
            .arg(self.root.join("lock"))
            .arg("--migrations-dir")
            .arg(crate::test_server_bin::migrations_dir())
            .env("AFDESK_TOKEN", HOST_TOKEN)
            .env("AFDESK_TEST", "1")
            .env("AFDESK_HOME", self.root.join("data"))
            .env("AF_DESK_HOME", self.root.join("data"))
            .env("AFDESK_ISOLATED_BIN_DIR", self.root.join("bin"))
            .env("AFDESK_DISABLE_LIVE_MODEL_DISCOVERY", "1")
            .env("AGENT_FLOW_STATE_ROOT", self.root.join("state"))
            .env("HOME", self.root.join("lock"))
            .env_remove("AF_BIN")
            .env_remove("AGY_HOME")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .map_err(|err| format!("spawn af-desk-server: {err}"))?;
        let stdout = child.stdout.take();
        *self.server.lock().map_err(|err| err.to_string())? = Some(child);
        let mut lines = BufReader::new(stdout.ok_or("server stdout")?);
        let mut line = String::new();
        lines
            .read_line(&mut line)
            .map_err(|err| format!("read the ready line: {err}"))?;
        let ready: Value =
            serde_json::from_str(line.trim()).map_err(|err| format!("{err}: {line}"))?;
        std::thread::spawn(move || std::io::copy(&mut lines, &mut std::io::sink()));
        same("the server is ready", &ready["ready"], &json!(true))
    }

    fn stop_server(&self) {
        let server = self.server.lock().ok().and_then(|mut slot| slot.take());
        if let Some(mut child) = server {
            let _ = child.kill();
            let _ = child.wait();
        }
    }

    fn cleanup(&self) {
        self.stop_server();
        let _ = std::fs::remove_dir_all(&self.root);
    }

    fn health_identity(&self) -> Option<Arc<str>> {
        let address = format!("127.0.0.1:{}", self.port);
        let mut stream = TcpStream::connect(&address).ok()?;
        stream.set_read_timeout(Some(WAIT)).ok()?;
        write!(
            stream,
            "GET /api/health HTTP/1.0\r\nHost: {address}\r\n\r\n"
        )
        .ok()?;
        let mut reply = String::new();
        stream.read_to_string(&mut reply).ok()?;
        let (_, body) = reply.split_once("\r\n\r\n")?;
        let json: Value = serde_json::from_str(body).ok()?;
        let id = json["instanceId"].as_str().filter(|s| !s.is_empty())?;
        Some(Arc::from(format!("local-instance:{id}")))
    }

    fn post(&self, path: &str, body: &Value) -> Value {
        let address = format!("127.0.0.1:{}", self.port);
        let payload = body.to_string();
        let mut stream = TcpStream::connect(&address).expect("connect to the server");
        stream
            .set_read_timeout(Some(WAIT))
            .expect("set the timeout");
        write!(
            stream,
            "POST {path} HTTP/1.0\r\nHost: {address}\r\nAuthorization: Bearer {HOST_TOKEN}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{payload}",
            payload.len()
        )
        .expect("send the request");
        let mut reply = String::new();
        stream.read_to_string(&mut reply).expect("read the reply");
        let (head, body) = reply.split_once("\r\n\r\n").expect("split the reply");
        assert!(head.contains(" 201 "), "POST {path}: {reply}");
        serde_json::from_str(body).expect("reply JSON")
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

#[derive(Debug, Clone, PartialEq, Eq)]
struct Shown {
    header: &'static str,
    band: Option<String>,
    bottom: &'static str,
}

struct Screen<'a> {
    cx: &'a mut AsyncApp,
    window: AnyWindowHandle,
    app: &'a Entity<DeskApp>,
}

impl Screen<'_> {
    fn shown(&self) -> Result<Shown, String> {
        self.app
            .read_with(self.cx, |app, cx| Shown {
                header: app.header_status(cx).spec().1,
                band: app.surface_state.connection.disconnect_banner_text(),
                bottom: status_bar_connection_copy(app.reconnecting()),
            })
            .map_err(|err| err.to_string())
    }

    fn draw(&mut self) -> Result<(), String> {
        self.window
            .update(self.cx, |_, window, cx| {
                window.refresh();
                window.draw(cx).clear();
            })
            .map_err(|err| format!("draw the window: {err}"))
    }

    async fn wait_for(
        &mut self,
        label: &str,
        done: impl Fn(&DeskApp, &gpui::App) -> bool,
    ) -> Result<(), String> {
        let started = Instant::now();
        loop {
            let ready = self
                .app
                .read_with(self.cx, |app, cx| done(app, cx))
                .map_err(|err| err.to_string())?;
            if ready {
                return self.draw();
            }
            if started.elapsed() >= WAIT {
                return Err(format!("timed out waiting for {label}: {:?}", self.shown()));
            }
            self.cx
                .background_executor()
                .timer(Duration::from_millis(25))
                .await;
        }
    }

    fn with_app<T>(&mut self, change: impl FnOnce(&mut DeskApp) -> T) -> Result<T, String> {
        self.app
            .update(self.cx, |app, cx| {
                cx.notify();
                change(app)
            })
            .map_err(|err| err.to_string())
    }
}

fn seconds_after(start: NaiveTime, end: NaiveTime) -> i64 {
    (end - start).num_seconds().rem_euclid(24 * 60 * 60)
}

async fn capture_connection_frames(
    screen: &mut Screen<'_>,
    stage: &str,
    expect_reconnect_btn: bool,
    expect_offline_hint: bool,
) -> Result<(), String> {
    #[cfg(not(feature = "gallery-observe"))]
    {
        let _ = (screen, stage, expect_reconnect_btn, expect_offline_hint);
        return Ok(());
    }
    #[cfg(feature = "gallery-observe")]
    {
        let Some(folder) = std::env::var_os("AF_GPUI_CAPTURE_DIR").map(PathBuf::from) else {
            return Ok(());
        };
        std::fs::create_dir_all(&folder).map_err(|err| err.to_string())?;
        let original = screen
            .window
            .update(screen.cx, |_, w, _| w.viewport_size())
            .map_err(|err| err.to_string())?;
        let original_mode = screen
            .app
            .read_with(screen.cx, |app, _| app.theme_mode)
            .map_err(|err| err.to_string())?;
        let saved_reconnecting = screen
            .app
            .read_with(screen.cx, |app, _| {
                app.surface_state.connection.reconnecting
            })
            .map_err(|err| err.to_string())?;
        let want_reconnecting = stage == "connecting";
        let mut capture_err: Option<String> = None;
        'sizes: for (width, height) in [(400, 380), (960, 720), (1440, 900), (1920, 1080)] {
            let wanted = size(px(width as f32), px(height as f32));
            if let Err(err) = screen
                .window
                .update(screen.cx, |_, w, _| w.resize(wanted))
                .map_err(|err| err.to_string())
            {
                capture_err = Some(err);
                break 'sizes;
            }
            if let Err(err) = screen.wait_for("capture resize", |_, _| true).await {
                capture_err = Some(err);
                break 'sizes;
            }
            for _ in 0..8 {
                let reached = match screen
                    .window
                    .update(screen.cx, |_, w, _| w.viewport_size() == wanted)
                    .map_err(|err| err.to_string())
                {
                    Ok(v) => v,
                    Err(err) => {
                        capture_err = Some(err);
                        break 'sizes;
                    }
                };
                if reached {
                    break;
                }
                screen
                    .cx
                    .background_executor()
                    .timer(Duration::from_millis(20))
                    .await;
            }
            for (theme, mode) in [
                ("dark", crate::theme::ThemeMode::Dark),
                ("light", crate::theme::ThemeMode::Light),
            ] {
                if let Err(err) = screen
                    .app
                    .update(screen.cx, |app, cx| {
                        app.set_theme_mode(mode, cx);
                    })
                    .map_err(|err| err.to_string())
                {
                    capture_err = Some(err);
                    break 'sizes;
                }
                screen
                    .cx
                    .background_executor()
                    .timer(Duration::from_millis(30))
                    .await;
                if want_reconnecting {
                    if let Err(err) = screen
                        .app
                        .update(screen.cx, |app, _| {
                            app.surface_state.connection.connected = false;
                            app.surface_state.connection.reconnecting = true;
                        })
                        .map_err(|err| err.to_string())
                    {
                        capture_err = Some(err);
                        break 'sizes;
                    }
                }
                let rect = |b: Bounds<gpui::Pixels>| {
                    [
                        f32::from(b.origin.x),
                        f32::from(b.origin.y),
                        f32::from(b.size.width),
                        f32::from(b.size.height),
                    ]
                };
                let (w, h, mut bytes, rows, has_btn, has_hint, has_dup, leaked_text) = match screen
                    .window
                    .update(screen.cx, |_, win, cx| {
                        win.refresh();
                        win.observe_begin();
                        win.draw(cx).clear();
                        let nodes = win.observe_take();
                        let in_viewport = |id: &str| {
                            nodes.iter().any(|n| {
                                n.id.as_deref() == Some(id)
                                    && n.bounds.size.width > px(0.)
                                    && n.bounds.size.height > px(0.)
                                    && f32::from(n.bounds.origin.x) >= -1.0
                                    && f32::from(n.bounds.origin.y) >= -1.0
                                    && f32::from(n.bounds.origin.x + n.bounds.size.width)
                                        <= width as f32 + 1.0
                                    && f32::from(n.bounds.origin.y + n.bounds.size.height)
                                        <= height as f32 + 1.0
                            })
                        };
                        let any_visible = |id: &str| {
                            nodes.iter().any(|n| {
                                n.id.as_deref() == Some(id)
                                    && n.bounds.size.width > px(0.)
                                    && n.bounds.size.height > px(0.)
                            })
                        };
                        let has_btn = in_viewport("disconnect-banner-reconnect-btn");
                        let has_hint = in_viewport("composer-offline-hint");
                        let has_dup = any_visible("retry-server-btn");
                        let leaked_text = nodes.iter().find_map(|n| {
                            let text = n.text.as_ref()?.text.as_str();
                            let lower = text.to_ascii_lowercase();
                            if lower.contains("transport error")
                                || lower.contains("/api/snapshot")
                                || lower.contains("/snapshot")
                                || text.contains("서버 연결에 문제가 생겼습니다. 서버 실행 상")
                            {
                                Some(text.to_string())
                            } else {
                                None
                            }
                        });
                        let rows = nodes
                            .into_iter()
                            .filter(|n| n.id.is_some() || n.text.is_some())
                            .map(|n| {
                                json!({
                                    "id": n.id,
                                    "bounds": rect(n.bounds),
                                    "clip": rect(n.clip),
                                    "text": n.text.as_ref().map(|t| t.text.clone()),
                                })
                            })
                            .collect::<Vec<_>>();
                        let (w, h, bytes) =
                            win.observe_render_image().expect("capture Metal frame");
                        (w, h, bytes, rows, has_btn, has_hint, has_dup, leaked_text)
                    })
                    .map_err(|err| err.to_string())
                {
                    Ok(v) => v,
                    Err(err) => {
                        capture_err = Some(err);
                        break 'sizes;
                    }
                };
                if let Some(leaked) = leaked_text {
                    capture_err = Some(format!(
                        "{stage} {width}x{height} {theme} leaked disconnect diagnostic text: {leaked:?}"
                    ));
                    break 'sizes;
                }
                if let Err(err) = same(
                    &format!("{stage} {width}x{height} {theme} reconnect btn"),
                    has_btn,
                    expect_reconnect_btn,
                ) {
                    capture_err = Some(err);
                    break 'sizes;
                }
                if let Err(err) = same(
                    &format!("{stage} {width}x{height} {theme} offline hint"),
                    has_hint,
                    expect_offline_hint,
                ) {
                    capture_err = Some(err);
                    break 'sizes;
                }
                if let Err(err) = same(
                    &format!("{stage} {width}x{height} {theme} no duplicate retry-server-btn"),
                    has_dup,
                    false,
                ) {
                    capture_err = Some(err);
                    break 'sizes;
                }
                for p in bytes.chunks_exact_mut(4) {
                    p.swap(0, 2);
                }
                let name = format!("conn-{stage}-{width}x{height}-{theme}");
                if let Err(err) = image::save_buffer(
                    folder.join(format!("{name}.png")),
                    &bytes,
                    w,
                    h,
                    image::ColorType::Rgba8,
                )
                .map_err(|err| err.to_string())
                {
                    capture_err = Some(err);
                    break 'sizes;
                }
                if let Err(err) = std::fs::write(
                    folder.join(format!("{name}.json")),
                    serde_json::to_vec(&rows).map_err(|err| err.to_string())?,
                )
                .map_err(|err| err.to_string())
                {
                    capture_err = Some(err);
                    break 'sizes;
                }
                println!("CONN_FRAME {name} {w}x{h}");
            }
        }
        screen
            .app
            .update(screen.cx, |app, cx| {
                app.set_theme_mode(original_mode, cx);
                if want_reconnecting {
                    app.surface_state.connection.reconnecting = saved_reconnecting;
                }
            })
            .map_err(|err| err.to_string())?;
        screen
            .window
            .update(screen.cx, |_, w, _| w.resize(original))
            .map_err(|err| err.to_string())?;
        screen.draw()?;
        if let Some(err) = capture_err {
            return Err(err);
        }
        Ok(())
    }
}

#[cfg(feature = "gallery-observe")]
fn click_observed_element(screen: &mut Screen<'_>, id: &str) -> Result<(), String> {
    use gpui::{
        Modifiers, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, PlatformInput,
    };

    screen
        .window
        .update(screen.cx, |_, win, cx| -> Result<(), String> {
            win.refresh();
            win.observe_begin();
            win.draw(cx).clear();
            let nodes = win.observe_take();
            let node = nodes
                .iter()
                .find(|n| {
                    n.id.as_deref() == Some(id)
                        && n.bounds.size.width > px(0.)
                        && n.bounds.size.height > px(0.)
                })
                .ok_or_else(|| format!("{id} not visible to click"))?;
            let center = node.bounds.center();
            let modifiers = Modifiers::default();
            win.observe_dispatch_event(
                PlatformInput::MouseMove(MouseMoveEvent {
                    position: center,
                    pressed_button: None,
                    modifiers,
                }),
                cx,
            );
            win.observe_dispatch_event(
                PlatformInput::MouseDown(MouseDownEvent {
                    button: MouseButton::Left,
                    position: center,
                    modifiers,
                    click_count: 1,
                    first_mouse: false,
                }),
                cx,
            );
            win.observe_dispatch_event(
                PlatformInput::MouseUp(MouseUpEvent {
                    button: MouseButton::Left,
                    position: center,
                    modifiers,
                    click_count: 1,
                }),
                cx,
            );
            Ok(())
        })
        .map_err(|err| err.to_string())?
}

async fn lost_connection(screen: &mut Screen<'_>, journey: &Journey) -> Result<(), String> {
    journey.stop_server();
    screen
        .wait_for("the app to notice the stopped server", |app, _| {
            !app.surface_state.connection.connected
        })
        .await?;
    let initial_reconnecting = screen
        .app
        .read_with(screen.cx, |app, _| {
            app.surface_state.connection.reconnecting
        })
        .map_err(|err| err.to_string())?;
    same(
        "first disconnect enters reconnecting phase before first auto-retry fails",
        initial_reconnecting,
        true,
    )?;
    #[cfg(feature = "gallery-observe")]
    screen
        .window
        .update(screen.cx, |_, win, cx| -> Result<(), String> {
            win.refresh();
            win.observe_begin();
            win.draw(cx).clear();
            let nodes = win.observe_take();
            let has_visible = |id: &str| {
                nodes.iter().any(|n| {
                    n.id.as_deref() == Some(id)
                        && n.bounds.size.width > px(0.)
                        && n.bounds.size.height > px(0.)
                })
            };
            if has_visible("disconnect-banner-reconnect-btn") {
                return Err(
                    "disconnect-banner-reconnect-btn shown while first auto-retry is connecting"
                        .to_string(),
                );
            }
            if !has_visible("composer-offline-hint") {
                return Err("composer-offline-hint missing while reconnecting".to_string());
            }
            Ok(())
        })
        .map_err(|err| err.to_string())??;
    let shown = screen.shown()?;
    same("the header", shown.header, "다시 연결 중…")?;
    same("the bottom bar", shown.bottom, "다시 연결 중…")?;
    if shown.band.is_none() {
        return Err("the red band is missing".to_string());
    }
    let settled_deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let (connected, reconnecting) = screen
            .app
            .read_with(screen.cx, |app, _| {
                (
                    app.surface_state.connection.connected,
                    app.surface_state.connection.reconnecting,
                )
            })
            .map_err(|err| err.to_string())?;
        if !connected && !reconnecting {
            break;
        }
        if Instant::now() >= settled_deadline {
            return Err(format!(
                "timed out waiting for first auto-retry failure: connected={connected} reconnecting={reconnecting}"
            ));
        }
        screen
            .cx
            .background_executor()
            .timer(Duration::from_millis(25))
            .await;
    }
    println!("FIRST_AUTO_RETRY_FAILED manual reconnect button active");
    for cycle in 0..3 {
        screen
            .app
            .update(screen.cx, |app, cx| {
                app.handle_backend_msg(
                    crate::backend::BackendMsg::RealtimeConnectionChanged(
                        desk_protocol::ConnectionState::Connecting,
                    ),
                    &Arc::new(Mutex::new(None)),
                    cx,
                );
                app.handle_backend_msg(
                    crate::backend::BackendMsg::RealtimeConnectionChanged(
                        desk_protocol::ConnectionState::Disconnected,
                    ),
                    &Arc::new(Mutex::new(None)),
                    cx,
                );
            })
            .map_err(|err| err.to_string())?;
        let reconnecting = screen
            .app
            .read_with(screen.cx, |app, _| {
                app.surface_state.connection.reconnecting
            })
            .map_err(|err| err.to_string())?;
        same(
            &format!("auto-retry cycle {cycle} keeps reconnecting=false"),
            reconnecting,
            false,
        )?;
    }
    let soak_deadline = Instant::now() + Duration::from_millis(1800);
    let mut samples = 0usize;
    while Instant::now() < soak_deadline {
        let reconnecting = screen
            .app
            .read_with(screen.cx, |app, _| {
                app.surface_state.connection.reconnecting
            })
            .map_err(|err| err.to_string())?;
        same(
            "background auto-retry keeps manual button without flicker",
            reconnecting,
            false,
        )?;
        #[cfg(feature = "gallery-observe")]
        screen
            .window
            .update(screen.cx, |_, win, cx| -> Result<(), String> {
                win.refresh();
                win.observe_begin();
                win.draw(cx).clear();
                let nodes = win.observe_take();
                let visible = |id: &str| {
                    nodes.iter().any(|n| {
                        n.id.as_deref() == Some(id)
                            && n.bounds.size.width > px(0.)
                            && n.bounds.size.height > px(0.)
                    })
                };
                if !visible("disconnect-banner-reconnect-btn") {
                    return Err(
                        "disconnect-banner-reconnect-btn flickered off during auto-retry"
                            .to_string(),
                    );
                }
                if !visible("composer-offline-hint") {
                    return Err("composer-offline-hint missing during auto-retry".to_string());
                }
                if visible("retry-server-btn") {
                    return Err(
                        "duplicate retry-server-btn rendered while disconnected".to_string()
                    );
                }
                Ok(())
            })
            .map_err(|err| err.to_string())??;
        samples += 1;
        screen
            .cx
            .background_executor()
            .timer(Duration::from_millis(60))
            .await;
    }
    println!("AUTO_RETRY_NO_FLICKER samples={samples}");
    capture_connection_frames(screen, "connecting", false, true).await?;
    capture_connection_frames(screen, "failed", true, true).await?;
    #[cfg(feature = "gallery-observe")]
    {
        click_observed_element(screen, "disconnect-banner-reconnect-btn")?;
        screen
            .wait_for("manual reconnect failure to restore button", |app, _| {
                !app.surface_state.connection.connected
                    && !app.surface_state.connection.reconnecting
                    && app.server_error.is_some()
            })
            .await?;
        let manual_retry_dup_banner = screen
            .app
            .read_with(screen.cx, |app, _| {
                let reason = app.surface_state.connection.disconnect_reason.as_deref();
                let cloud = app.cloud_hosts_load_error.as_deref();
                app.server_error.as_deref().is_some_and(|err| {
                    crate::should_render_server_error_banner(
                        !app.surface_state.connection.connected,
                        err,
                        reason,
                        cloud,
                    )
                })
            })
            .map_err(|err| err.to_string())?;
        same(
            "manual reconnect failure must not show duplicate server error banner",
            manual_retry_dup_banner,
            false,
        )?;
        screen
            .window
            .update(screen.cx, |_, win, cx| -> Result<(), String> {
                win.refresh();
                win.observe_begin();
                win.draw(cx).clear();
                let nodes = win.observe_take();
                let dup_btn = nodes.iter().any(|n| {
                    n.id.as_deref() == Some("retry-server-btn")
                        && n.bounds.size.width > px(0.)
                        && n.bounds.size.height > px(0.)
                });
                if dup_btn {
                    return Err(
                        "duplicate retry-server-btn rendered after manual reconnect failure"
                            .to_string(),
                    );
                }
                Ok(())
            })
            .map_err(|err| err.to_string())??;
        println!("MANUAL_RETRY_DOWN_RETURNED_TO_BUTTON");
    }
    let disconnect_line = screen
        .app
        .read_with(screen.cx, |app, _| {
            crate::banners::format_disconnect_header_line(&app.surface_state.connection)
        })
        .map_err(|err| err.to_string())?;
    let line = disconnect_line.ok_or("single-line disconnect header is missing")?;
    if line.contains('\n') {
        return Err(format!("disconnect header must be single line: {line:?}"));
    }
    let (thread_connected, thread_can_send_offline) = screen
        .app
        .read_with(screen.cx, |app, cx| {
            let pane = app.thread_pane.read(cx);
            (pane.connected, pane.can_send())
        })
        .map_err(|err| err.to_string())?;
    same(
        "thread pane connected flag synced on disconnect",
        thread_connected,
        false,
    )?;
    same(
        "thread pane can_send disabled while disconnected",
        thread_can_send_offline,
        false,
    )?;
    let sidebar_connected = screen
        .app
        .read_with(screen.cx, |app, cx| app.task_pane.read(cx).connected)
        .map_err(|err| err.to_string())?;
    same(
        "sidebar connected flag stops row motion when disconnected",
        sidebar_connected,
        false,
    )?;
    let started_new_work = screen
        .app
        .update(screen.cx, |app, cx| {
            app.begin_new_project_task(None, None, cx)
        })
        .map_err(|err| err.to_string())?;
    same("new work while disconnected", started_new_work, false)?;
    let (duplicate_server_error, unrelated_error_visible) = screen
        .app
        .read_with(screen.cx, |app, _| {
            let reason = app.surface_state.connection.disconnect_reason.as_deref();
            let cloud = app.cloud_hosts_load_error.as_deref();
            let dup = app.server_error.as_deref().is_some_and(|err| {
                crate::should_render_server_error_banner(
                    !app.surface_state.connection.connected,
                    err,
                    reason,
                    cloud,
                )
            });
            let unrelated = crate::should_render_server_error_banner(
                !app.surface_state.connection.connected,
                "로컬 브라우저 열기: 원격 VM 모드에서 비활성 (로컬 전용)",
                reason,
                cloud,
            );
            (dup, unrelated)
        })
        .map_err(|err| err.to_string())?;
    same(
        "duplicate server error banner while disconnected",
        duplicate_server_error,
        false,
    )?;
    same(
        "unrelated server error remains visible while disconnected",
        unrelated_error_visible,
        true,
    )?;
    let (blocked_report_loading, pending_reports_count) = screen
        .app
        .update(screen.cx, |app, _| {
            app.usage_overlay.open = true;
            app.usage_overlay.loading_report = true;
            app.usage_overlay.refresh_error = Some("stale refresh".to_string());
            app.usage_overlay.report_error = Some("stale report".to_string());
            app.dispatch_usage_overlay_reports(app.usage_overlay.active_range);
            (
                app.usage_overlay.loading_report,
                app.usage_overlay.pending_reports.len(),
            )
        })
        .map_err(|err| err.to_string())?;
    same(
        "usage report loading stopped while disconnected",
        blocked_report_loading,
        false,
    )?;
    same(
        "usage report request not queued while disconnected",
        pending_reports_count,
        0,
    )?;
    let stopped = screen.with_app(|app| std::mem::replace(&mut app.bots_estop, true))?;
    let during_stop = screen.shown()?.header;
    screen.with_app(|app| app.bots_estop = stopped)?;
    same(
        "the header during an emergency stop",
        during_stop,
        "전체 정지",
    )
}

fn band_clock(screen: &Screen<'_>, started: NaiveTime) -> Result<(), String> {
    let band = screen
        .shown()?
        .band
        .ok_or("the disconnect line is missing")?;
    let clock = band
        .strip_prefix("연결이 끊겼어요 · ")
        .and_then(|rest| rest.strip_suffix("까지 받음"))
        .ok_or_else(|| format!("the disconnect line says {band}"))?;
    let clock = NaiveTime::parse_from_str(clock, "%H:%M").map_err(|err| err.to_string())?;
    let ago = seconds_after(clock, Local::now().time());
    let limit = seconds_after(started, Local::now().time()) + WAIT.as_secs() as i64 + 60;
    if ago > limit {
        return Err(format!("{band}: {ago} seconds ago on this Mac's clock"));
    }
    Ok(())
}

async fn back_online(
    screen: &mut Screen<'_>,
    journey: &Journey,
    draft: &str,
) -> Result<(), String> {
    let scope_before = screen
        .app
        .read_with(screen.cx, |app, _| {
            format!("{:?}", app.project_home_drafts.current_scope())
        })
        .map_err(|err| err.to_string())?;
    journey.start_server()?;
    let id_after = journey.health_identity();
    #[cfg(feature = "gallery-observe")]
    click_observed_element(screen, "disconnect-banner-reconnect-btn")?;
    screen
        .wait_for("the app to come back", |app, _| {
            !app.reconnecting()
                && app.surface_state.connection.connected
                && !app.project_home_drafts.is_awaiting_scope_confirmation()
        })
        .await?;
    same("the screen", screen.shown()?, connected())?;
    let (thread_connected, can_start_new_work, composer_before_settle, kept_draft, scope_after) =
        screen
            .app
            .update(screen.cx, |app, cx| {
                let (connected, before) = {
                    let pane = app.thread_pane.read(cx);
                    (pane.connected, pane.composer.text().to_string())
                };
                app.settle_thread_draft_owner(None, cx);
                let after = app.thread_pane.read(cx).composer.text().to_string();
                let scope_after = format!("{:?}", app.project_home_drafts.current_scope());
                let started = app.begin_new_project_task(None, None, cx);
                (connected, started, before, after, scope_after)
            })
            .map_err(|err| err.to_string())?;
    println!(
        "DRAFT_CHECK composer_before_settle={composer_before_settle:?} after_settle={kept_draft:?} scope_before={scope_before} scope_after={scope_after} id_after={id_after:?}"
    );
    same(
        "thread pane connected after reconnect",
        thread_connected,
        true,
    )?;
    same(
        "new work restored after reconnect",
        can_start_new_work,
        true,
    )?;
    if kept_draft != draft {
        return Err(format!(
            "draft preserved without auto-send: {kept_draft:?} != {draft:?} (before_settle={composer_before_settle:?} scope_before={scope_before} scope_after={scope_after} id_after={id_after:?})"
        ));
    }
    capture_connection_frames(screen, "recovered", false, false).await?;
    let stale = screen.with_app(|app| app.server_error.clone())?;
    same("the message from the lost connection", stale, None)?;
    let (stale_usage_refresh, stale_usage_report) = screen.with_app(|app| {
        let errs = (
            app.usage_overlay.refresh_error.clone(),
            app.usage_overlay.report_error.clone(),
        );
        app.usage_overlay.open = false;
        errs
    })?;
    same(
        "usage overlay refresh error cleared on reconnect",
        stale_usage_refresh,
        None,
    )?;
    same(
        "usage overlay report error cleared on reconnect",
        stale_usage_report,
        None,
    )?;
    screen.with_app(|app| app.server_error = Some("another failure".to_string()))?;
    let beside_another_failure = screen.shown()?;
    screen.with_app(|app| app.server_error = None)?;
    same(
        "a failure that is not the connection",
        beside_another_failure,
        connected(),
    )
}

async fn plain_words(screen: &mut Screen<'_>) -> Result<(), String> {
    screen
        .wait_for("the conversation", |app, cx| {
            !app.task_pane.read(cx).sessions.is_empty()
        })
        .await?;
    for (status, word) in [
        ("failed", "오류"),
        ("waiting", "확인 필요"),
        ("a-new-status", "대기"),
    ] {
        let recent = screen
            .app
            .update(screen.cx, |app, cx| {
                app.orchestrator_session_id = None;
                app.task_pane.update(cx, |pane, _| {
                    for session in &mut pane.sessions {
                        session.status = status.to_string();
                    }
                });
                let pane = app.task_pane.read(cx);
                pane.sessions
                    .first()
                    .map(|session| crate::task_pane::session_status_label(&session.status))
            })
            .map_err(|err| err.to_string())?;
        same("the recent conversation", recent, Some(word))?;
    }
    Ok(())
}

fn connected() -> Shown {
    Shown {
        header: "준비됨",
        band: None,
        bottom: "",
    }
}

async fn first_run_af_guidance_respects_local_remote_and_scope(
    screen: &mut Screen<'_>,
    journey: &Journey,
) -> Result<(), String> {
    let state_root = journey.root.join("state");
    let current_dir = state_root.join("install/current");
    std::fs::create_dir_all(&current_dir).map_err(|err| err.to_string())?;
    let scope_path = state_root.join("scope.json");
    let _ = std::fs::remove_file(&scope_path);

    let report = crate::server_host::BundledAfSyncReport {
        state_root: Some(state_root.clone()),
        current_bin_dir: Some(current_dir.clone()),
        tools_resolve_error: Some("missing helper".to_string()),
    };
    let expected_export = crate::first_run_af::format_path_export_line(&current_dir);

    let (local_path, local_scope, local_err) = screen.with_app(|app| {
        app.first_run_af
            .set_notice(crate::first_run_af::notice_from_report(&report));
        let vis = app
            .first_run_af
            .visible_for_mode(app.is_cloud_target_selected());
        (
            vis.path_export_line.map(str::to_string),
            vis.show_scope_init,
            vis.tools_resolve_error.map(str::to_string),
        )
    })?;
    same(
        "local PATH export line",
        local_path,
        Some(expected_export.clone()),
    )?;
    same("local missing scope prompt", local_scope, true)?;
    same(
        "local tools resolve error",
        local_err,
        Some("missing helper".to_string()),
    )?;

    std::fs::write(
        &scope_path,
        r#"{"schema":1,"root":"/sys/fs/cgroup/afdesk","grade":"A"}"#,
    )
    .map_err(|err| err.to_string())?;
    let scope_after_init = screen.with_app(|app| {
        let is_remote = app.is_cloud_target_selected();
        app.first_run_af.observe_window_active(false, is_remote);
        app.first_run_af.observe_window_active(true, is_remote);
        app.first_run_af.visible_for_mode(is_remote).show_scope_init
    })?;
    same(
        "scope prompt after scope.json exists",
        scope_after_init,
        false,
    )?;

    std::fs::remove_file(&scope_path).map_err(|err| err.to_string())?;
    let scope_after_delete = screen.with_app(|app| {
        let is_remote = app.is_cloud_target_selected();
        app.first_run_af.observe_window_active(false, is_remote);
        app.first_run_af.observe_window_active(true, is_remote);
        app.first_run_af.visible_for_mode(is_remote).show_scope_init
    })?;
    same(
        "scope prompt reappears after scope.json deleted",
        scope_after_delete,
        true,
    )?;

    let remote_empty = screen.with_app(|app| {
        let prev = app.connection_mode.clone();
        app.connection_mode = ConnectionMode::Remote {
            destination: "vm.example".to_string(),
            instance_id: "inst-1".to_string(),
            local_port: 4317,
        };
        let empty = app
            .first_run_af
            .visible_for_mode(app.is_cloud_target_selected())
            .is_empty();
        app.connection_mode = prev;
        app.first_run_af.set_notice(None);
        empty
    })?;
    same(
        "remote mode hides local first-run notice",
        remote_empty,
        true,
    )
}

#[cfg(feature = "gallery-observe")]
async fn keyboard_single_activation_and_hover_tooltips(
    screen: &mut Screen<'_>,
) -> Result<(), String> {
    use gpui::{
        Context, IntoElement, KeyDownEvent, KeyUpEvent, Keystroke, Modifiers, MouseButton,
        MouseDownEvent, MouseMoveEvent, MouseUpEvent, ParentElement, PlatformInput, Render, Styled,
        Window, div, point,
    };
    use std::sync::atomic::AtomicUsize;

    struct ReconnectButtonHarness {
        hits: Arc<AtomicUsize>,
    }

    impl Render for ReconnectButtonHarness {
        fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
            let palette = crate::theme::ThemePalette::for_mode(crate::theme::ThemeMode::Dark);
            let state = crate::ui_components::nara::NaraConnectionLineState::Disconnected {
                received_until: Some("10:15:00".to_string()),
                reconnect_label: crate::ui_components::nara::UiCopyKey::ShellStatusReconnectAction
                    .ko()
                    .to_string(),
            };
            let hits = self.hits.clone();
            div().w_full().h_full().child(
                crate::ui_components::nara::nara_connection_line_for_lang(
                    &state,
                    crate::ui_components::nara::NaraDisplayLang::Ko,
                    palette,
                    Some(Arc::new(move || {
                        hits.fetch_add(1, Ordering::SeqCst);
                    })),
                ),
            )
        }
    }

    let focus_without_click = |win: &mut Window,
                               cx: &mut gpui::App,
                               target: Point<gpui::Pixels>|
     -> Option<gpui::FocusHandle> {
        let outside = point(px(1.0), px(1.0));
        let modifiers = Modifiers::default();
        win.observe_dispatch_event(
            PlatformInput::MouseMove(MouseMoveEvent {
                position: target,
                pressed_button: None,
                modifiers,
            }),
            cx,
        );
        win.observe_dispatch_event(
            PlatformInput::MouseDown(MouseDownEvent {
                button: MouseButton::Left,
                position: target,
                modifiers,
                click_count: 1,
                first_mouse: false,
            }),
            cx,
        );
        let handle = win.focused(cx);
        win.observe_dispatch_event(
            PlatformInput::MouseMove(MouseMoveEvent {
                position: outside,
                pressed_button: Some(MouseButton::Left),
                modifiers,
            }),
            cx,
        );
        win.observe_dispatch_event(
            PlatformInput::MouseUp(MouseUpEvent {
                button: MouseButton::Left,
                position: outside,
                modifiers,
                click_count: 1,
            }),
            cx,
        );
        handle
    };

    let press_key = |win: &mut Window, cx: &mut gpui::App, key: &str| {
        let keystroke = Keystroke::parse(key).expect("parse activation key");
        win.observe_dispatch_event(
            PlatformInput::KeyDown(KeyDownEvent {
                keystroke: keystroke.clone(),
                is_held: false,
            }),
            cx,
        );
        win.observe_dispatch_event(PlatformInput::KeyUp(KeyUpEvent { keystroke }), cx);
    };

    let hits = Arc::new(AtomicUsize::new(0));
    let hits_for_view = hits.clone();
    let harness_window = screen
        .cx
        .open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                    point(px(0.0), px(0.0)),
                    size(px(640.0), px(120.0)),
                ))),
                show: false,
                ..Default::default()
            },
            move |_, cx| {
                cx.new(|_| ReconnectButtonHarness {
                    hits: hits_for_view,
                })
            },
        )
        .map_err(|err| format!("open reconnect harness window: {err}"))?;
    let harness_any: AnyWindowHandle = harness_window.into();
    let reconnect_result = harness_any
        .update(screen.cx, |_, win, cx| -> Result<(), String> {
            win.observe_begin();
            win.draw(cx).clear();
            let nodes = win.observe_take();
            let node = nodes
                .iter()
                .find(|n| n.id.as_deref() == Some("disconnect-banner-reconnect-btn"))
                .ok_or("disconnect-banner-reconnect-btn missing in harness")?;
            let center = node.bounds.center();
            let handle = focus_without_click(win, cx, center)
                .ok_or("disconnect-banner-reconnect-btn did not accept focus")?;
            handle.focus(win);
            win.draw(cx).clear();
            press_key(win, cx, "enter");
            same(
                "reconnect enter activation count",
                hits.load(Ordering::SeqCst),
                1,
            )?;
            press_key(win, cx, "space");
            same(
                "reconnect space activation count",
                hits.load(Ordering::SeqCst),
                2,
            )?;
            Ok(())
        })
        .map_err(|err| format!("update reconnect harness: {err}"))?;
    reconnect_result?;
    let _ = harness_any.update(screen.cx, |_, win, _| win.remove_window());

    let saved = screen
        .app
        .read_with(screen.cx, |app, _| {
            (
                app.center_mode,
                app.active_project_id.clone(),
                app.active_session_id.clone(),
                app.settings_open,
                app.right_panel.diff_open,
                app.projects.first().map(|p| p.id.clone()),
                app.projects
                    .first()
                    .and_then(|p| app.project_modes_by_id.get(&p.id).cloned()),
            )
        })
        .map_err(|err| err.to_string())?;
    let project_id = saved.5.clone().ok_or("missing project for header checks")?;

    screen
        .app
        .update(screen.cx, |app, cx| {
            app.center_mode = crate::CenterMode::Project;
            app.active_session_id = None;
            app.active_project_id = Some(project_id.clone());
            app.project_modes_by_id
                .insert(project_id.clone(), "coding".to_string());
            app.settings_open = false;
            app.right_panel.set_diff_open(false);
            cx.notify();
        })
        .map_err(|err| err.to_string())?;
    let wp_handle = screen
        .window
        .update(
            screen.cx,
            |_, win, cx| -> Result<gpui::FocusHandle, String> {
                win.blur();
                win.refresh();
                win.observe_begin();
                win.draw(cx).clear();
                let nodes = win.observe_take();
                let node = nodes
                    .iter()
                    .find(|n| n.id.as_deref() == Some("header-work-panel-btn"))
                    .ok_or("header-work-panel-btn missing in project chat")?;
                let center = node.bounds.center();
                let handle = focus_without_click(win, cx, center)
                    .ok_or("header-work-panel-btn did not accept focus")?;
                handle.focus(win);
                win.draw(cx).clear();
                press_key(win, cx, "enter");
                Ok(handle)
            },
        )
        .map_err(|err| err.to_string())??;
    let after_enter = screen
        .app
        .read_with(screen.cx, |app, _| app.right_panel.diff_open)
        .map_err(|err| err.to_string())?;
    same(
        "header-work-panel-btn enter toggles once",
        after_enter,
        true,
    )?;
    screen
        .window
        .update(screen.cx, |_, win, cx| {
            wp_handle.focus(win);
            win.draw(cx).clear();
            press_key(win, cx, "space");
        })
        .map_err(|err| err.to_string())?;
    let after_space = screen
        .app
        .read_with(screen.cx, |app, _| app.right_panel.diff_open)
        .map_err(|err| err.to_string())?;
    same(
        "header-work-panel-btn space toggles once",
        after_space,
        false,
    )?;

    for (label, mode, settings_open, room_id) in [
        ("bots", crate::CenterMode::Bots, false, None),
        (
            "room",
            crate::CenterMode::Bots,
            false,
            Some("room-hover-check"),
        ),
        ("settings", crate::CenterMode::Project, true, None),
        ("project-closed", crate::CenterMode::Project, false, None),
    ] {
        screen
            .app
            .update(screen.cx, |app, cx| {
                app.center_mode = mode;
                app.settings_open = settings_open;
                app.right_panel.set_diff_open(false);
                app.bots_pane.update(cx, |bp, cx| {
                    if let Some(rid) = room_id {
                        bp.set_rooms(
                            vec![desk_protocol::rooms::RoomSummary {
                                room_id: rid.to_string(),
                                name: "Hover Check Room".to_string(),
                                mode: "pipeline".to_string(),
                                state: "IDLE".to_string(),
                                ..Default::default()
                            }],
                            cx,
                        );
                        bp.select_room(Some(rid.to_string()), cx);
                    } else {
                        bp.select_room(None, cx);
                    }
                });
                cx.notify();
            })
            .map_err(|err| err.to_string())?;
        screen
            .window
            .update(screen.cx, |_, win, cx| -> Result<(), String> {
                win.refresh();
                win.observe_begin();
                win.draw(cx).clear();
                let nodes = win.observe_take();
                let mut hovered = Vec::new();
                for id in ["header-work-panel-btn", "header-toggle-overview-btn"] {
                    let node = nodes
                        .iter()
                        .find(|n| {
                            n.id.as_deref() == Some(id)
                                && n.bounds.size.width > px(0.)
                                && n.bounds.size.height > px(0.)
                        })
                        .ok_or_else(|| format!("{id} missing while checking hover on {label}"))?;
                    win.observe_dispatch_event(
                        PlatformInput::MouseMove(MouseMoveEvent {
                            position: node.bounds.center(),
                            pressed_button: None,
                            modifiers: Modifiers::default(),
                        }),
                        cx,
                    );
                    win.draw(cx).clear();
                    hovered.push(id);
                }
                println!("HOVER_OK {label} hovered={hovered:?}");
                Ok(())
            })
            .map_err(|err| err.to_string())??;
    }

    screen
        .app
        .update(screen.cx, |app, cx| {
            app.center_mode = saved.0;
            app.active_project_id = saved.1;
            app.active_session_id = saved.2;
            app.settings_open = saved.3;
            app.right_panel.set_diff_open(saved.4);
            match saved.6 {
                Some(mode) => {
                    app.project_modes_by_id.insert(project_id, mode);
                }
                None => {
                    app.project_modes_by_id.remove(&project_id);
                }
            }
            app.bots_pane.update(cx, |bp, cx| bp.select_room(None, cx));
            cx.notify();
        })
        .map_err(|err| err.to_string())?;
    Ok(())
}

#[cfg(feature = "gallery-observe")]
async fn context_menu_keyboard_and_scroll_regressions(
    screen: &mut Screen<'_>,
) -> Result<(), String> {
    use gpui::{
        Context, InteractiveElement, IntoElement, KeyDownEvent, KeyUpEvent, Keystroke,
        ParentElement, PlatformInput, Render, StatefulInteractiveElement, Styled, Window, div,
        point,
    };
    use std::sync::atomic::AtomicUsize;

    let press_key = |win: &mut Window, cx: &mut gpui::App, key: &str| {
        let keystroke = Keystroke::parse(key).expect("parse key");
        win.observe_dispatch_event(
            PlatformInput::KeyDown(KeyDownEvent {
                keystroke: keystroke.clone(),
                is_held: false,
            }),
            cx,
        );
        win.refresh();
        win.draw(cx).clear();
        win.observe_dispatch_event(PlatformInput::KeyUp(KeyUpEvent { keystroke }), cx);
    };

    let original_size = screen
        .window
        .update(screen.cx, |_, w, _| w.viewport_size())
        .map_err(|err| err.to_string())?;
    let wanted = size(px(400.0), px(380.0));
    screen
        .window
        .update(screen.cx, |_, w, _| w.resize(wanted))
        .map_err(|err| err.to_string())?;
    screen.wait_for("menu test resize", |_, _| true).await?;

    let saved_center = screen
        .app
        .read_with(screen.cx, |app, _| app.center_mode)
        .map_err(|err| err.to_string())?;

    let bot_check: Result<(), String> = (|| {
        let bots_entity = screen
            .app
            .read_with(screen.cx, |app, _| app.bots_pane.clone())
            .map_err(|err| err.to_string())?;
        screen
            .app
            .update(screen.cx, |app, cx| {
                app.center_mode = crate::CenterMode::Bots;
                cx.notify();
            })
            .map_err(|err| err.to_string())?;
        screen
            .window
            .update(screen.cx, |_, win, cx| -> Result<(), String> {
                bots_entity.update(cx, |pane, cx| {
                    pane.composer.clear();
                    pane.composer.replace_text_in_range(None, "keep-bot-draft");
                    pane.open_context_menu(
                        crate::selectable_text::ContextMenuTarget {
                            position: point(px(120.0), px(120.0)),
                            message_text: "봇 메시지".to_string(),
                            item_id: "bot-msg-1".to_string(),
                        },
                        win,
                        cx,
                    );
                });
                win.refresh();
                win.draw(cx).clear();

                let (open0, ix0, _) = bots_entity.read(cx).context_menu_nav_state();
                same("bot menu opened", open0, true)?;
                same("bot menu initial index", ix0, 0)?;

                press_key(win, cx, "down");
                win.draw(cx).clear();
                let (_, ix1, _) = bots_entity.read(cx).context_menu_nav_state();
                same("bot menu down moves selection", ix1, 1)?;

                press_key(win, cx, "end");
                win.draw(cx).clear();
                let (_, ix_end, _) = bots_entity.read(cx).context_menu_nav_state();
                if ix_end <= ix1 {
                    return Err(format!("bot menu end did not advance selection: {ix_end}"));
                }

                bots_entity.update(cx, |pane, _| pane.scroll_context_menu_for_test(-40.0));
                bots_entity.update(cx, |pane, cx| {
                    pane.open_context_menu(
                        crate::selectable_text::ContextMenuTarget {
                            position: point(px(120.0), px(120.0)),
                            message_text: "봇 메시지".to_string(),
                            item_id: "bot-msg-1".to_string(),
                        },
                        win,
                        cx,
                    );
                });
                win.draw(cx).clear();
                let (reopen_ok, reopen_ix, reopen_scroll) =
                    bots_entity.read(cx).context_menu_nav_state();
                same("bot menu reopened", reopen_ok, true)?;
                same("bot menu reopen resets index", reopen_ix, 0)?;
                if reopen_scroll.abs() > 0.5 {
                    return Err(format!(
                        "bot menu reopen did not reset scroll: {reopen_scroll}"
                    ));
                }

                press_key(win, cx, "down");
                press_key(win, cx, "down");
                win.draw(cx).clear();
                same(
                    "bot menu search index",
                    bots_entity.read(cx).context_menu_nav_state().1,
                    2,
                )?;
                press_key(win, cx, "enter");
                Ok(())
            })
            .map_err(|err| err.to_string())??;
        screen
            .window
            .update(screen.cx, |_, win, cx| -> Result<(), String> {
                win.draw(cx).clear();
                let (after_enter_open, _, _) = bots_entity.read(cx).context_menu_nav_state();
                same("bot menu enter closes menu", after_enter_open, false)?;
                let draft_after = bots_entity.read(cx).composer.text().to_string();
                same(
                    "bot menu enter must not send composer draft",
                    draft_after.as_str(),
                    "keep-bot-draft",
                )?;
                Ok(())
            })
            .map_err(|err| err.to_string())??;
        Ok(())
    })();

    let thread_check: Result<(), String> = (|| {
        let thread_entity = screen
            .app
            .read_with(screen.cx, |app, _| app.thread_pane.clone())
            .map_err(|err| err.to_string())?;
        screen
            .app
            .update(screen.cx, |app, cx| {
                app.center_mode = crate::CenterMode::Project;
                cx.notify();
            })
            .map_err(|err| err.to_string())?;
        screen
            .window
            .update(screen.cx, |_, win, cx| -> Result<(), String> {
                thread_entity.update(cx, |pane, cx| {
                    pane.composer.clear();
                    pane.composer
                        .replace_text_in_range(None, "keep-thread-draft");
                    pane.open_context_menu(
                        crate::selectable_text::ContextMenuTarget {
                            position: point(px(120.0), px(120.0)),
                            message_text: "대화 메시지".to_string(),
                            item_id: "thread-msg-1".to_string(),
                        },
                        win,
                        cx,
                    );
                });
                win.refresh();
                win.draw(cx).clear();
                press_key(win, cx, "end");
                win.draw(cx).clear();
                let (_, end_ix, _) = thread_entity.read(cx).context_menu_nav_state();
                if end_ix < 2 {
                    return Err(format!("thread menu end index too small: {end_ix}"));
                }

                thread_entity.update(cx, |pane, cx| {
                    pane.open_sample_work_item_menu_for_test(point(px(120.0), px(120.0)), win, cx);
                });
                win.draw(cx).clear();
                let (_, reset_ix, reset_scroll) = thread_entity.read(cx).context_menu_nav_state();
                same("work item menu open resets index", reset_ix, 0)?;
                if reset_scroll.abs() > 0.5 {
                    return Err(format!(
                        "work item menu open did not reset scroll: {reset_scroll}"
                    ));
                }

                thread_entity.update(cx, |pane, _| {
                    pane.set_context_menu_active_index_for_test(99)
                });
                press_key(win, cx, "enter");
                win.draw(cx).clear();
                let thread_draft = thread_entity.read(cx).composer.text().to_string();
                same(
                    "out-of-range menu enter must not send thread draft",
                    thread_draft.as_str(),
                    "keep-thread-draft",
                )?;
                press_key(win, cx, "escape");
                win.draw(cx).clear();
                Ok(())
            })
            .map_err(|err| err.to_string())??;
        Ok(())
    })();

    let _ = screen.app.update(screen.cx, |app, cx| {
        app.center_mode = saved_center;
        cx.notify();
    });
    let _ = screen
        .window
        .update(screen.cx, |_, w, _| w.resize(original_size));
    let _ = screen.draw();

    bot_check?;
    thread_check?;

    struct MenuSingleActivateHarness {
        bg_focus: gpui::FocusHandle,
        menu_focus: gpui::FocusHandle,
        bg_hits: Arc<AtomicUsize>,
        menu_hits: Arc<AtomicUsize>,
    }

    impl Render for MenuSingleActivateHarness {
        fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
            let palette = crate::theme::ThemePalette::for_mode(crate::theme::ThemeMode::Dark);
            let bg_hits = self.bg_hits.clone();
            let menu_hits = self.menu_hits.clone();
            let bg_focus = self.bg_focus.clone();
            let action: std::rc::Rc<dyn Fn(&mut Window, &mut gpui::App)> =
                std::rc::Rc::new(move |window, _| {
                    menu_hits.fetch_add(1, Ordering::SeqCst);
                    bg_focus.focus(window);
                });
            div()
                .w_full()
                .h_full()
                .child(
                    div()
                        .id("bg-row")
                        .track_focus(&self.bg_focus)
                        .tab_index(0)
                        .on_click(move |_, _, _| {
                            bg_hits.fetch_add(1, Ordering::SeqCst);
                        })
                        .child("row"),
                )
                .child(
                    crate::selectable_text::context_menu_item_styled(
                        "menu-pin-item",
                        "고정하기",
                        None,
                        true,
                        false,
                        palette,
                        action,
                    )
                    .track_focus(&self.menu_focus),
                )
        }
    }

    let bg_hits = Arc::new(AtomicUsize::new(0));
    let menu_hits = Arc::new(AtomicUsize::new(0));
    let bg_for_win = bg_hits.clone();
    let menu_for_win = menu_hits.clone();
    let test_win = screen
        .cx
        .open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                    point(px(0.0), px(0.0)),
                    size(px(400.0), px(380.0)),
                ))),
                show: false,
                ..Default::default()
            },
            |_, cx| {
                cx.new(|cx| MenuSingleActivateHarness {
                    bg_focus: cx.focus_handle(),
                    menu_focus: cx.focus_handle(),
                    bg_hits: bg_for_win,
                    menu_hits: menu_for_win,
                })
            },
        )
        .map_err(|err| err.to_string())?;
    let entity = test_win.entity(screen.cx).map_err(|err| err.to_string())?;
    let focus_menu = |win: &mut Window, cx: &mut gpui::App| {
        let fh = entity.read(cx).menu_focus.clone();
        fh.focus(win);
        win.refresh();
        win.draw(cx).clear();
    };
    let result = gpui::AnyWindowHandle::from(test_win)
        .update(screen.cx, |_, win, cx| -> Result<(), String> {
            focus_menu(win, cx);
            press_key(win, cx, "enter");
            win.draw(cx).clear();
            same(
                "menu enter activates menu once",
                menu_hits.load(Ordering::SeqCst),
                1,
            )?;
            same(
                "menu enter must not trigger restored row click on KeyUp",
                bg_hits.load(Ordering::SeqCst),
                0,
            )?;
            focus_menu(win, cx);
            press_key(win, cx, "space");
            win.draw(cx).clear();
            same(
                "menu space activates menu once",
                menu_hits.load(Ordering::SeqCst),
                2,
            )?;
            same(
                "menu space must not trigger restored row click on KeyUp",
                bg_hits.load(Ordering::SeqCst),
                0,
            )?;
            Ok(())
        })
        .map_err(|err| err.to_string());
    let _ = test_win.update(screen.cx, |_, win, _| win.remove_window());
    result?
}

async fn state_error_and_realtime_start_failed_separation(
    screen: &mut Screen<'_>,
) -> Result<(), String> {
    let generation = screen
        .app
        .read_with(screen.cx, |app, _| app.backend.connection_generation())
        .map_err(|err| err.to_string())?;
    let (connected_after_req_err, reconnecting_after_req_err, sidebar_err) = screen
        .app
        .update(screen.cx, |app, cx| {
            let slot = Arc::new(Mutex::new(app.active_session_id.clone()));
            app.handle_backend_msg(
                crate::backend::BackendMsg::StateError(
                    "transport error: request timed out".to_string(),
                ),
                &slot,
                cx,
            );
            (
                app.surface_state.connection.connected,
                app.surface_state.connection.reconnecting,
                app.task_pane.read(cx).error_message.clone(),
            )
        })
        .map_err(|err| err.to_string())?;
    same(
        "connected StateError keeps connection alive",
        connected_after_req_err,
        true,
    )?;
    same(
        "connected StateError keeps reconnecting false",
        reconnecting_after_req_err,
        false,
    )?;
    let msg = sidebar_err.ok_or("connected StateError must remain visible in sidebar")?;
    if msg.to_ascii_lowercase().contains("transport error") {
        return Err(format!("StateError leaked transport error: {msg:?}"));
    }

    let stale_stays_connected = screen
        .app
        .update(screen.cx, |app, cx| {
            let slot = Arc::new(Mutex::new(app.active_session_id.clone()));
            app.handle_backend_msg(
                crate::backend::BackendMsg::RealtimeStartFailed {
                    connection: generation.saturating_add(99),
                    error: "transport error: error sending request for url (http://127.0.0.1:1/api/snapshot)".to_string(),
                },
                &slot,
                cx,
            );
            app.surface_state.connection.connected
        })
        .map_err(|err| err.to_string())?;
    same(
        "stale RealtimeStartFailed ignored",
        stale_stays_connected,
        true,
    )?;

    let (conn_after_start_fail, qa_conn, mcp_conn, task_err_after_fail, dup_banner) = screen
        .app
        .update(screen.cx, |app, cx| {
            let slot = Arc::new(Mutex::new(app.active_session_id.clone()));
            app.handle_backend_msg(
                crate::backend::BackendMsg::RealtimeStartFailed {
                    connection: generation,
                    error: "transport error: error sending request for url (http://127.0.0.1:1/api/snapshot)".to_string(),
                },
                &slot,
                cx,
            );
            let reason = app.surface_state.connection.disconnect_reason.as_deref();
            let cloud = app.cloud_hosts_load_error.as_deref();
            let dup = app.server_error.as_deref().is_some_and(|err| {
                crate::should_render_server_error_banner(
                    !app.surface_state.connection.connected,
                    err,
                    reason,
                    cloud,
                )
            });
            (
                app.surface_state.connection.connected,
                app.qa_pane.read(cx).connected,
                app.mcp_marketplace_pane.read(cx).connected,
                app.task_pane.read(cx).error_message.clone(),
                dup,
            )
        })
        .map_err(|err| err.to_string())?;
    same(
        "RealtimeStartFailed transitions to disconnected",
        conn_after_start_fail,
        false,
    )?;
    same("RealtimeStartFailed syncs qa_pane guard", qa_conn, false)?;
    same(
        "RealtimeStartFailed syncs mcp_marketplace_pane guard",
        mcp_conn,
        false,
    )?;
    same(
        "RealtimeStartFailed clears duplicate sidebar error",
        task_err_after_fail,
        None,
    )?;
    same(
        "RealtimeStartFailed shows no duplicate server error banner",
        dup_banner,
        false,
    )?;

    screen
        .app
        .update(screen.cx, |app, cx| {
            let slot = Arc::new(Mutex::new(app.active_session_id.clone()));
            app.handle_backend_msg(
                crate::backend::BackendMsg::RealtimeConnectionChanged(
                    desk_protocol::ConnectionState::Open,
                ),
                &slot,
                cx,
            );
            app.task_pane.update(cx, |pane, cx| {
                pane.error_message = None;
                cx.notify();
            });
        })
        .map_err(|err| err.to_string())?;
    Ok(())
}

async fn run_journey(screen: &mut Screen<'_>, journey: &Journey) -> Result<(), String> {
    screen
        .wait_for("the first connection", |app, _| {
            !app.reconnecting() && !app.projects.is_empty()
        })
        .await?;
    same("the first screen", screen.shown()?, connected())?;
    let draft = "keep-this-draft-after-reconnect";
    screen
        .app
        .update(screen.cx, |app, cx| {
            let connection_gen = app.backend.connection_generation();
            app.apply_verified_draft_scope(connection_gen, true, cx);
            app.thread_pane.update(cx, |pane, cx| {
                pane.composer.clear();
                pane.composer.restore_if_empty(draft);
                cx.notify();
            });
            app.settle_thread_draft_owner(None, cx);
        })
        .map_err(|err| err.to_string())?;
    let started = Local::now().time();
    let outcomes = [
        (
            "the lost connection in the header",
            lost_connection(screen, journey).await,
        ),
        (
            "the clock of the red band on this Mac",
            band_clock(screen, started),
        ),
        (
            "the restored connection on every place",
            back_online(screen, journey, draft).await,
        ),
        (
            "plain words for a conversation status",
            plain_words(screen).await,
        ),
        (
            "first-run af guidance respects local, remote, and scope.json",
            first_run_af_guidance_respects_local_remote_and_scope(screen, journey).await,
        ),
        #[cfg(feature = "gallery-observe")]
        (
            "keyboard enter/space single activation and hover tooltips",
            keyboard_single_activation_and_hover_tooltips(screen).await,
        ),
        #[cfg(feature = "gallery-observe")]
        (
            "context menu keyboard nav, scroll reset, and single enter activation",
            context_menu_keyboard_and_scroll_regressions(screen).await,
        ),
        (
            "StateError stays connected while RealtimeStartFailed disconnects with guards",
            state_error_and_realtime_start_failed_separation(screen).await,
        ),
    ];
    #[cfg(not(feature = "gallery-observe"))]
    println!(
        "SKIP keyboard enter/space single activation and hover tooltips (requires --features gallery-observe)"
    );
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

    let project_dir = journey.root.join("project");
    std::fs::create_dir_all(&project_dir).expect("create the project folder");
    let project = journey.post(
        "/api/projects",
        &json!({"name": "봄밤", "path": project_dir}),
    );
    let project_id = project["project"]["id"]
        .as_str()
        .or_else(|| project["id"].as_str())
        .expect("project id")
        .to_string();
    journey.post(
        "/api/sessions",
        &json!({"provider": "claude", "projectId": project_id, "purpose": "봄밤 대화"}),
    );

    let runtime = Arc::new(
        tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .expect("tokio runtime"),
    );
    let (ui_tx, ui_rx) = async_channel::unbounded();
    let backend = Arc::new(BackendController::new(runtime, ui_tx));
    let base_url = format!("http://127.0.0.1:{}", journey.port);
    let initial_identity = journey.health_identity();
    let initial_mode = ConnectionMode::Local {
        is_standalone: true,
        identity: initial_identity,
    };
    backend.connect_client_with_mode(
        DeskClient::new(DeskConfig::new(&base_url, HOST_TOKEN).expect("config")).expect("client"),
        initial_mode.clone(),
    );
    let bench = Arc::new(Mutex::new(BenchTracker::start_from(
        Instant::now(),
        None,
        None,
    )));
    let args = <Args as clap::Parser>::parse_from([
        "desk-gpui",
        "--url",
        &base_url,
        "--token",
        HOST_TOKEN,
        "--no-autostart",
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
                                initial_mode.clone(),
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
                let outcome = run_journey(&mut screen, &journey_in_app).await;
                journey_in_app.cleanup();
                if let Err(err) = outcome {
                    eprintln!("connection_status_real_server_journey failed: {err}");
                    std::process::exit(1);
                }
                completed_in_app.store(true, Ordering::SeqCst);
                println!("connection_status_real_server_journey: PASSED");
                let _ = cx.update(|cx| cx.quit());
            })
            .detach();
        });

    if !completed.load(Ordering::SeqCst) {
        journey.cleanup();
        eprintln!("the app exited before the connection status journey completed");
        std::process::exit(1);
    }
}
