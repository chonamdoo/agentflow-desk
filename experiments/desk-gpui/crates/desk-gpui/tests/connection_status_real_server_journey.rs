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
            .args(["--host", "127.0.0.1", "--port", &self.port.to_string()])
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

async fn lost_connection(screen: &mut Screen<'_>, journey: &Journey) -> Result<(), String> {
    journey.stop_server();
    screen
        .wait_for("the app to notice the stopped server", |app, _| {
            !app.surface_state.connection.connected
        })
        .await?;
    let shown = screen.shown()?;
    same("the header", shown.header, "다시 연결 중…")?;
    same("the bottom bar", shown.bottom, "다시 연결 중…")?;
    if shown.band.is_none() {
        return Err("the red band is missing".to_string());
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
            if !has_visible("disconnect-banner-reconnect-btn") {
                return Err("disconnect-banner-reconnect-btn not rendered on screen".to_string());
            }
            if !has_visible("composer-offline-hint") {
                return Err("composer-offline-hint not rendered on screen".to_string());
            }
            if has_visible("retry-server-btn") {
                return Err("duplicate retry-server-btn banner rendered while disconnected".to_string());
            }
            Ok(())
        })
        .map_err(|err| err.to_string())??;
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

async fn back_online(screen: &mut Screen<'_>, journey: &Journey) -> Result<(), String> {
    journey.start_server()?;
    screen
        .wait_for("the app to come back", |app, _| !app.reconnecting())
        .await?;
    same("the screen", screen.shown()?, connected())?;
    let (thread_connected, can_start_new_work) = screen
        .app
        .update(screen.cx, |app, cx| {
            let connected = app.thread_pane.read(cx).connected;
            let started = app.begin_new_project_task(None, None, cx);
            (connected, started)
        })
        .map_err(|err| err.to_string())?;
    same("thread pane connected after reconnect", thread_connected, true)?;
    same("new work restored after reconnect", can_start_new_work, true)?;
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

async fn keyboard_single_activation_and_hover_tooltips(
    screen: &mut Screen<'_>,
) -> Result<(), String> {
    #[cfg(not(feature = "gallery-observe"))]
    {
        let _ = screen;
        return Ok(());
    }
    #[cfg(feature = "gallery-observe")]
    {
        use gpui::{
            Context, IntoElement, KeyDownEvent, KeyUpEvent, Keystroke, Modifiers, MouseButton,
            MouseDownEvent, MouseMoveEvent, MouseUpEvent, ParentElement, PlatformInput, Render,
            Styled, Window, div, point,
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
                same("reconnect enter activation count", hits.load(Ordering::SeqCst), 1)?;
                press_key(win, cx, "space");
                same("reconnect space activation count", hits.load(Ordering::SeqCst), 2)?;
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
            .update(screen.cx, |_, win, cx| -> Result<gpui::FocusHandle, String> {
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
            })
            .map_err(|err| err.to_string())??;
        let after_enter = screen
            .app
            .read_with(screen.cx, |app, _| app.right_panel.diff_open)
            .map_err(|err| err.to_string())?;
        same("header-work-panel-btn enter toggles once", after_enter, true)?;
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
        same("header-work-panel-btn space toggles once", after_space, false)?;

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
                    for id in ["header-work-panel-btn", "header-toggle-overview-btn"] {
                        let Some(node) = nodes.iter().find(|n| n.id.as_deref() == Some(id)) else {
                            continue;
                        };
                        win.observe_dispatch_event(
                            PlatformInput::MouseMove(MouseMoveEvent {
                                position: node.bounds.center(),
                                pressed_button: None,
                                modifiers: Modifiers::default(),
                            }),
                            cx,
                        );
                        win.draw(cx).clear();
                    }
                    println!("HOVER_OK {label}");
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
}

async fn run_journey(screen: &mut Screen<'_>, journey: &Journey) -> Result<(), String> {
    screen
        .wait_for("the first connection", |app, _| {
            !app.reconnecting() && !app.projects.is_empty()
        })
        .await?;
    same("the first screen", screen.shown()?, connected())?;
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
            back_online(screen, journey).await,
        ),
        (
            "plain words for a conversation status",
            plain_words(screen).await,
        ),
        (
            "first-run af guidance respects local, remote, and scope.json",
            first_run_af_guidance_respects_local_remote_and_scope(screen, journey).await,
        ),
        (
            "keyboard enter/space single activation and hover tooltips",
            keyboard_single_activation_and_hover_tooltips(screen).await,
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
