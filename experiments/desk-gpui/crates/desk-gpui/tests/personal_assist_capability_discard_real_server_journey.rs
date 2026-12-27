use std::cell::RefCell;
use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Shutdown, SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use desk_protocol::{
    CAPABILITIES_SCHEMA, Capabilities, CapabilityId, CapabilityState, CapabilityUnavailableReason,
    DeskClient, DeskConfig, DeskError, RealtimeNotice, WsServerMessage,
    classify_realtime_event_notices,
};
use gpui::{
    AnyWindowHandle, AppContext, Application, AvailableSpace, Bounds, Context, Entity, IntoElement,
    ParentElement, Render, Styled, Window, WindowBounds, WindowOptions, canvas, div, point, px,
    size,
};
use serde_json::{Value, json};

use crate::backend::{BackendMsg, map_realtime_notice_to_backend_msg};
use crate::settings_pane::{SettingsLayoutProbe, SettingsPane, SettingsPaneCallbacks, SettingsTab};
use crate::ui_components::factory_stop::FactoryStopControl;

struct TempDirGuard(PathBuf);

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

struct ChildGuard(Option<Child>);

impl ChildGuard {
    fn shutdown(&mut self) {
        if let Some(mut child) = self.0.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

impl Drop for ChildGuard {
    fn drop(&mut self) {
        self.shutdown();
    }
}

type RelayLog = Arc<Mutex<Vec<Vec<u8>>>>;

struct RecordingRelay {
    url: String,
    addr: SocketAddr,
    stop: Arc<AtomicBool>,
    log: RelayLog,
}

impl Drop for RecordingRelay {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        let _ = TcpStream::connect(self.addr);
    }
}

fn forward_recorded(mut client: TcpStream, mut server: TcpStream, index: usize, log: RelayLog) {
    let mut buf = [0_u8; 4096];
    loop {
        match client.read(&mut buf) {
            Ok(0) | Err(_) => break,
            Ok(n) => {
                if let Ok(mut connections) = log.lock()
                    && let Some(slot) = connections.get_mut(index)
                {
                    slot.extend_from_slice(&buf[..n]);
                }
                if server.write_all(&buf[..n]).is_err() {
                    break;
                }
            }
        }
    }
    let _ = server.shutdown(Shutdown::Write);
}

fn start_recording_relay(base_url: &str) -> Result<RecordingRelay, String> {
    let target = base_url
        .trim_start_matches("http://")
        .trim_end_matches('/')
        .to_string();
    let listener = TcpListener::bind("127.0.0.1:0").map_err(|e| format!("bind relay: {e}"))?;
    let addr = listener
        .local_addr()
        .map_err(|e| format!("relay addr: {e}"))?;
    let log: RelayLog = Arc::new(Mutex::new(Vec::new()));
    let stop = Arc::new(AtomicBool::new(false));
    let sink = Arc::clone(&log);
    let stop_flag = Arc::clone(&stop);
    std::thread::spawn(move || {
        for client in listener.incoming().flatten() {
            if stop_flag.load(Ordering::SeqCst) {
                break;
            }
            let Ok(server) = TcpStream::connect(&target) else {
                continue;
            };
            let (Ok(mut client_writer), Ok(mut server_reader)) =
                (client.try_clone(), server.try_clone())
            else {
                continue;
            };
            let connection = {
                let mut connections = sink.lock().expect("relay log");
                connections.push(Vec::new());
                connections.len() - 1
            };
            let log = Arc::clone(&sink);
            std::thread::spawn(move || forward_recorded(client, server, connection, log));
            std::thread::spawn(move || {
                let _ = std::io::copy(&mut server_reader, &mut client_writer);
                let _ = client_writer.shutdown(Shutdown::Write);
            });
        }
    });
    Ok(RecordingRelay {
        url: format!("http://{addr}"),
        addr,
        stop,
        log,
    })
}

fn relayed_request_lines(log: &RelayLog) -> Vec<String> {
    log.lock()
        .expect("relay log")
        .iter()
        .flat_map(|bytes| {
            String::from_utf8_lossy(bytes)
                .lines()
                .filter(|line| line.ends_with(" HTTP/1.1"))
                .map(str::to_string)
                .collect::<Vec<_>>()
        })
        .collect()
}

fn resolve_desk_server_bin() -> PathBuf {
    if let Some(bin) = std::env::var_os("AF_DESK_SERVER_BIN").filter(|v| !v.is_empty()) {
        let path = PathBuf::from(bin);
        assert!(
            path.is_file(),
            "AF_DESK_SERVER_BIN does not point to an existing file: {}",
            path.display()
        );
        return path;
    }
    crate::test_server_bin::af_desk_server_bin()
}

fn start_isolated_desk_server(
    root: &Path,
    data_dir: &Path,
    fake_home: &Path,
    token: &str,
) -> (String, ChildGuard) {
    let bin = resolve_desk_server_bin();
    let lock_dir = root.join("lock");
    fs::create_dir_all(&lock_dir).expect("create lock_dir");
    let migrations_dir = crate::test_server_bin::migrations_dir();
    let child = Command::new(bin)
        .args([
            "--host",
            "127.0.0.1",
            "--port",
            "0",
            "--lock-home",
            lock_dir.to_str().expect("lock_dir utf8"),
            "--data-dir",
            data_dir.to_str().expect("data_dir utf8"),
            "--migrations-dir",
            migrations_dir.to_str().expect("migrations_dir utf8"),
        ])
        .env("AFDESK_TOKEN", token)
        .env("AFDESK_HOME", root)
        .env("AF_DESK_HOME", root)
        .env("HOME", fake_home)
        .env_remove("AGY_HOME")
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()
        .expect("spawn af-desk-server");
    let mut guard = ChildGuard(Some(child));
    let stdout = guard
        .0
        .as_mut()
        .and_then(|c| c.stdout.take())
        .expect("capture af-desk-server stdout");
    let mut reader = BufReader::new(stdout);
    let mut line = String::new();
    let n = reader
        .read_line(&mut line)
        .expect("read af-desk-server ready line");
    assert!(
        n > 0,
        "af-desk-server exited before emitting ready JSON line"
    );
    let ready: Value = serde_json::from_str(line.trim()).expect("parse ready JSON line");
    assert_eq!(ready["ready"], true, "unexpected ready JSON: {ready}");
    let url = ready["url"]
        .as_str()
        .expect("ready url missing")
        .to_string();
    (url, guard)
}

fn available_reply_style_caps() -> Capabilities {
    let mut caps = Capabilities {
        schema: CAPABILITIES_SCHEMA,
        items: Default::default(),
        ..Default::default()
    };
    caps.items.insert(
        CapabilityId::PersonalAssistReplyStyle.id().to_string(),
        CapabilityState::Available,
    );
    caps
}

fn assert_no_personal_cards_rendered(probe: &SettingsLayoutProbe, label: &str) {
    let cards = probe.borrow();
    let above = cards
        .iter()
        .find(|(name, _)| name == "response-style-card[0]")
        .map(|(_, bounds)| *bounds)
        .unwrap_or_else(|| panic!("{label}: missing response-style-card[0]"));
    let below = cards
        .iter()
        .find(|(name, _)| name == "computer-control-card[0]")
        .map(|(_, bounds)| *bounds)
        .unwrap_or_else(|| panic!("{label}: missing computer-control-card[0]"));
    let gap = f32::from(below.top()) - f32::from(above.bottom());
    assert!(
        (gap - crate::theme::space::S3U).abs() <= 0.5,
        "{label}: personal assist card occupied General settings slot (gap={gap})"
    );
}

struct MeasureRoot {
    pane: Entity<SettingsPane>,
    probe: SettingsLayoutProbe,
    measure_requested: Arc<AtomicBool>,
    measure_done: Arc<AtomicBool>,
}

impl Render for MeasureRoot {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let pane = self.pane.clone();
        let probe = Rc::clone(&self.probe);
        let measure_requested = Arc::clone(&self.measure_requested);
        let measure_done = Arc::clone(&self.measure_done);
        canvas(
            move |_, window, cx| {
                if !measure_requested.swap(false, Ordering::AcqRel) {
                    return;
                }
                probe.borrow_mut().clear();
                let mut root = div()
                    .w(px(1280.0))
                    .h(px(800.0))
                    .child(pane.clone())
                    .into_any_element();
                root.prepaint_as_root(
                    point(px(0.0), px(0.0)),
                    size(
                        AvailableSpace::Definite(px(1280.0)),
                        AvailableSpace::Definite(px(800.0)),
                    ),
                    window,
                    cx,
                );
                measure_done.store(true, Ordering::Release);
            },
            |_, _, _, _| {},
        )
        .w(px(1280.0))
        .h(px(800.0))
    }
}

pub fn run() {
    let frame = json!({
        "type": "events",
        "events": [{
            "seq": 0,
            "type": "personal_assist.capability_changed",
            "payload": {},
            "sessionId": null,
            "ts": 1_766_000_000_000_i64
        }]
    });
    let WsServerMessage::Events { events } =
        serde_json::from_value(frame).expect("parse capability_changed frame")
    else {
        panic!("expected events frame");
    };
    let notices = classify_realtime_event_notices(&events[0]);
    assert_eq!(notices, vec![RealtimeNotice::PersonalCapabilityChanged]);
    let mapped = map_realtime_notice_to_backend_msg(notices[0].clone(), 11)
        .expect("map PersonalCapabilityChanged");
    assert!(matches!(
        mapped,
        BackendMsg::PersonalCapabilityChanged { connection: 11 }
    ));
    assert!(!mapped.is_from_previous_quota_connection(11));
    assert!(mapped.is_from_previous_quota_connection(12));

    let unique = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("clock")
        .as_nanos();
    let root = std::env::temp_dir().join(format!(
        "af-gpui-personal-cap-discard-{}-{unique}",
        std::process::id()
    ));
    let data_dir = root.join("data");
    let fake_home = root.join("home");
    fs::create_dir_all(&data_dir).expect("create data_dir");
    fs::create_dir_all(&fake_home).expect("create fake_home");
    let tmp_guard = Arc::new(Mutex::new(Some(TempDirGuard(root.clone()))));
    let token = format!("tok-personal-cap-{unique}");

    let (base_url, server_guard) = start_isolated_desk_server(&root, &data_dir, &fake_home, &token);
    let server_guard = Arc::new(Mutex::new(Some(server_guard)));
    let relay = Arc::new(start_recording_relay(&base_url).expect("start relay"));
    let runtime = Arc::new(
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .expect("build runtime"),
    );
    let client = DeskClient::new(DeskConfig::new(&relay.url, &token).expect("desk config"))
        .expect("desk client");

    let initial_snapshot = runtime
        .block_on(client.get_snapshot())
        .expect("initial real-server snapshot");
    assert_eq!(
        desk_protocol::resolve_capability_state(
            initial_snapshot.capabilities.as_ref(),
            CapabilityId::PersonalAssistReplyStyle,
        ),
        Some(CapabilityState::Unavailable {
            reason: CapabilityUnavailableReason::Disabled,
        })
    );
    assert!(matches!(
        runtime.block_on(client.personal_style()),
        Err(DeskError::SessionRevoked)
    ));
    assert!(
        !client.is_session_revoked(),
        "HTTP 503 on personal_assist must not revoke the session"
    );

    let client_slot = Arc::new(Mutex::new(Some(client.clone())));
    let app = Application::new();
    app.run(move |cx| {
        let probe: SettingsLayoutProbe = Rc::new(RefCell::new(Vec::new()));
        let measure_requested = Arc::new(AtomicBool::new(false));
        let measure_done = Arc::new(AtomicBool::new(false));
        let factory_stop = cx.new(|_| FactoryStopControl::new(|_| false));
        let pane = cx.new(|cx| SettingsPane::new(cx, factory_stop, SettingsPaneCallbacks::default()));
        pane.update(cx, |p, cx| {
            p.set_backend_context(Arc::clone(&client_slot), Arc::clone(&runtime));
            p.sync_from_snapshot(
                &initial_snapshot.settings,
                &initial_snapshot.runner.providers,
                &initial_snapshot.projects,
                initial_snapshot.af.as_ref(),
                &initial_snapshot.server_version,
                cx,
            );
            p.layout_probe = Some(Rc::clone(&probe));
            p.active_tab = SettingsTab::General;
            p.refresh_active_tab_data(cx);
        });

        let pane_for_root = pane.clone();
        let probe_for_root = Rc::clone(&probe);
        let req_for_root = Arc::clone(&measure_requested);
        let done_for_root = Arc::clone(&measure_done);
        let win = cx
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
                |_, cx| {
                    cx.new(|_| MeasureRoot {
                        pane: pane_for_root,
                        probe: probe_for_root,
                        measure_requested: req_for_root,
                        measure_done: done_for_root,
                    })
                },
            )
            .expect("open hidden window");

        let any_win: AnyWindowHandle = win.into();
        let relay_for_task = Arc::clone(&relay);
        let server_for_task = Arc::clone(&server_guard);
        let tmp_for_task = Arc::clone(&tmp_guard);
        let runtime_for_task = Arc::clone(&runtime);
        let probe_for_task = Rc::clone(&probe);
        let req_for_task = Arc::clone(&measure_requested);
        let done_for_task = Arc::clone(&measure_done);

        cx.spawn(async move |cx| {
            let measure = |label: &str, cx: &mut gpui::AsyncApp| {
                done_for_task.store(false, Ordering::Release);
                req_for_task.store(true, Ordering::Release);
                any_win
                    .update(cx, |_, window, cx| {
                        window.draw(cx).clear();
                    })
                    .unwrap_or_else(|e| panic!("{label}: draw failed: {e}"));
                assert!(
                    done_for_task.load(Ordering::Acquire),
                    "{label}: prepaint did not run"
                );
                assert_no_personal_cards_rendered(&probe_for_task, label);
            };

            let snapshots_before = relayed_request_lines(&relay_for_task.log)
                .iter()
                .filter(|line| line.contains("/api/snapshot"))
                .count();
            let personal_before = relayed_request_lines(&relay_for_task.log)
                .iter()
                .filter(|line| line.contains("/api/personal-assist"))
                .count();

            pane.update(cx, |p, cx| {
                p.set_capabilities(Some(available_reply_style_caps()), cx);
                p.personal_seed_open_state_for_test("임시 예문", "임시 요청", "임시 초안");
                assert!(p.personal_has_live_state());
                p.personal_capability_changed(cx);
                assert!(
                    p.personal_capability_blocked(),
                    "capability_changed must immediately block before snapshot returns"
                );
                assert!(
                    !p.personal_has_live_state(),
                    "capability_changed must immediately discard open cards and draft state"
                );
                assert!(
                    p.active_field.is_none(),
                    "capability_changed must immediately blur personal fields"
                );
                p.set_capabilities(None, cx);
                assert!(
                    p.personal_capability_blocked(),
                    "missing capabilities snapshot must preserve capability_blocked"
                );
                assert!(
                    p.personal_capability_refetch_pending(),
                    "missing capabilities snapshot must not abort active capability refetch"
                );
                p.set_capabilities(Some(available_reply_style_caps()), cx);
                assert!(
                    p.personal_capability_blocked(),
                    "stale available capabilities must remain masked while blocked"
                );
                assert!(
                    !desk_protocol::is_capability_available(
                        p.capabilities.as_ref(),
                        CapabilityId::PersonalAssistReplyStyle,
                    ),
                    "stale available capability must be masked even after set_capabilities(None)"
                );
            })
            .expect("trigger personal_capability_changed");

            measure("immediate-after-capability-changed", cx);

            let wait_refetch = Instant::now();
            loop {
                let pending = pane
                    .read_with(cx, |p, _| p.personal_capability_refetch_pending())
                    .expect("read refetch pending");
                if !pending {
                    break;
                }
                assert!(
                    wait_refetch.elapsed() < Duration::from_secs(10),
                    "GET /api/snapshot refetch did not settle within 10s"
                );
                cx.background_executor()
                    .timer(Duration::from_millis(20))
                    .await;
            }

            let snapshots_after = relayed_request_lines(&relay_for_task.log)
                .iter()
                .filter(|line| line.contains("/api/snapshot"))
                .count();
            let personal_after = relayed_request_lines(&relay_for_task.log)
                .iter()
                .filter(|line| line.contains("/api/personal-assist"))
                .count();
            assert!(
                snapshots_after > snapshots_before,
                "capability_changed must refetch GET /api/snapshot against real server"
            );
            assert_eq!(
                personal_after, personal_before,
                "disabled snapshot refetch must not issue /api/personal-assist requests"
            );
            pane.read_with(cx, |p, _| {
                assert!(p.personal_capability_blocked());
                assert!(!p.personal_has_live_state());
            })
            .expect("verify post-refetch disabled state");
            measure("post-refetch-disabled", cx);

            let context_count = || {
                relayed_request_lines(&relay_for_task.log)
                    .iter()
                    .filter(|line| line.contains("/api/personal-assist/context"))
                    .count()
            };
            let before_503 = context_count();
            pane.update(cx, |p, cx| {
                p.reset_capabilities_for_connection(cx);
                p.set_capabilities(Some(available_reply_style_caps()), cx);
                assert!(!p.personal_style_task_pending());
            })
            .expect("enable reply style");
            req_for_task.store(true, Ordering::Release);
            any_win
                .update(cx, |_, window, cx| {
                    window.draw(cx).clear();
                })
                .expect("draw enabled personal cards");
            pane.update(cx, |p, _| {
                assert!(p.personal_style_task_pending());
                p.personal_seed_open_state_for_test("503 예문", "503 요청", "503 초안");
                assert!(p.active_field.is_some());
            })
            .expect("seed draft before real-server 503 settles");

            let wait_503 = Instant::now();
            loop {
                let busy = pane
                    .read_with(cx, |p, _| p.personal_style_task_pending())
                    .expect("read style task pending");
                if !busy {
                    break;
                }
                assert!(
                    wait_503.elapsed() < Duration::from_secs(10),
                    "real-server 503 load did not settle within 10s"
                );
                cx.background_executor()
                    .timer(Duration::from_millis(20))
                    .await;
            }
            assert_eq!(context_count(), before_503 + 1);
            pane.read_with(cx, |p, _| {
                assert!(
                    p.active_field.is_none(),
                    "HTTP 503 must blur personal fields"
                );
            })
            .expect("verify 503 field blur");
            measure("post-real-server-503", cx);

            pane.update(cx, |p, cx| {
                p.personal_seed_open_state_for_test("취소 예문", "취소 요청", "취소 초안");
                p.personal_access_changed(true, cx);
                assert!(!p.personal_has_live_state());
                assert!(p.active_field.is_none());
            })
            .expect("verify access_revoked discard");
            measure("post-access-revoked", cx);

            pane.update(cx, |p, cx| {
                p.personal_seed_open_state_for_test("단절 예문", "단절 요청", "단절 초안");
                p.personal_connection_lost(cx);
                assert!(p.personal_capability_blocked());
                assert!(!p.personal_has_live_state());
                assert!(p.active_field.is_none());
                p.set_capabilities(None, cx);
                assert!(
                    p.personal_capability_blocked(),
                    "set_capabilities(None) on disconnected state must preserve capability_blocked"
                );
                p.set_capabilities(Some(available_reply_style_caps()), cx);
                assert!(p.personal_capability_blocked());
                assert!(
                    !desk_protocol::is_capability_available(
                        p.capabilities.as_ref(),
                        CapabilityId::PersonalAssistReplyStyle,
                    ),
                    "stale available capability must stay masked after disconnect + None snapshot"
                );
            })
            .expect("verify disconnect discard");
            measure("post-disconnect", cx);

            let snapshots_before_reconnect = relayed_request_lines(&relay_for_task.log)
                .iter()
                .filter(|line| line.contains("/api/snapshot"))
                .count();
            pane.update(cx, |p, cx| {
                p.personal_capability_changed(cx);
            })
            .expect("trigger reconnect snapshot refetch");
            let wait_reconnect = Instant::now();
            loop {
                let pending = pane
                    .read_with(cx, |p, _| p.personal_capability_refetch_pending())
                    .expect("read reconnect refetch pending");
                if !pending {
                    break;
                }
                assert!(
                    wait_reconnect.elapsed() < Duration::from_secs(10),
                    "reconnect GET /api/snapshot did not settle within 10s"
                );
                cx.background_executor()
                    .timer(Duration::from_millis(20))
                    .await;
            }
            let snapshots_after_reconnect = relayed_request_lines(&relay_for_task.log)
                .iter()
                .filter(|line| line.contains("/api/snapshot"))
                .count();
            assert!(snapshots_after_reconnect > snapshots_before_reconnect);
            measure("post-reconnect-refetch", cx);

            if let Some(mut guard) = server_for_task.lock().expect("server guard").take() {
                guard.shutdown();
            }

            pane.update(cx, |p, cx| {
                p.personal_seed_open_state_for_test("실패 예문", "실패 요청", "실패 초안");
                p.personal_capability_changed(cx);
            })
            .expect("trigger failed refetch after server shutdown");
            let wait_fail = Instant::now();
            loop {
                let pending = pane
                    .read_with(cx, |p, _| p.personal_capability_refetch_pending())
                    .expect("read failed refetch pending");
                if !pending {
                    break;
                }
                assert!(
                    wait_fail.elapsed() < Duration::from_secs(10),
                    "failed GET /api/snapshot refetch did not settle within 10s"
                );
                cx.background_executor()
                    .timer(Duration::from_millis(20))
                    .await;
            }
            pane.read_with(cx, |p, _| {
                assert!(
                    p.personal_capability_blocked(),
                    "failed snapshot refetch must stay blocked"
                );
                assert!(!p.personal_has_live_state());
            })
            .expect("verify failed refetch stays blocked");
            measure("post-failed-refetch", cx);

            pane.update(cx, |p, _| {
                p.set_backend_context(Arc::new(Mutex::new(None)), Arc::clone(&runtime_for_task));
            })
            .expect("detach pane backend");
            let _ = tmp_for_task.lock().expect("tmp guard").take();
            println!(
                "personal_assist_capability_discard_real_server_journey: PASSED (ws capability_changed parse+epoch, immediate discard before snapshot, real-server snapshot refetch disabled, real-server HTTP 503 discard, access_revoked discard, disconnect+reconnect refetch, failed refetch stays blocked)"
            );
            let _ = cx.update(|cx| cx.quit());
        })
        .detach();
    });
}
