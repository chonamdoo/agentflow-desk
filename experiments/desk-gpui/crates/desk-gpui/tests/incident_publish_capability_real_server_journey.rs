use std::collections::BTreeMap;
use std::io::{BufRead, BufReader};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use desk_protocol::{
    CAPABILITIES_SCHEMA, Capabilities, CapabilityId, CapabilityState, ConnectionState, DeskClient,
    DeskConfig, DeskState, HostMode, IncidentsStoreResponse, is_capability_available,
};
use gpui::{AppContext, Application, Bounds, Pixels, Point, WindowBounds, WindowOptions, size};
use serde_json::{Value, json};

use crate::backend::{BackendController, BackendMsg, ConnectionMode};
use crate::bench::BenchTracker;
use crate::cli::Args;
use crate::factory_incidents_pane::{FactoryIncidentsPane, INCIDENT_PUBLISH_UNSUPPORTED_NOTICE};
use crate::icons::DeskAssets;
use crate::scenarios::af_start_nav_real_server_journey::incident_values;
use crate::ui_components::factory_stop::FactoryStopControl;
use crate::{CenterMode, DeskApp, build_app_keybindings};

const TEST_WINDOW_WIDTH: f32 = 1280.0;
const TEST_WINDOW_HEIGHT: f32 = 800.0;

fn test_window_bounds() -> Bounds<Pixels> {
    Bounds::new(
        Point::default(),
        size(
            Pixels::from(TEST_WINDOW_WIDTH),
            Pixels::from(TEST_WINDOW_HEIGHT),
        ),
    )
}

struct ChildGuard(Option<Child>);

impl Drop for ChildGuard {
    fn drop(&mut self) {
        if let Some(mut child) = self.0.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

struct TempDirGuard(PathBuf);

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn cleanup_guards(
    server_guard: &Arc<Mutex<Option<ChildGuard>>>,
    tmp_guard: &Arc<Mutex<Option<TempDirGuard>>>,
) {
    if let Ok(mut guard) = server_guard.lock() {
        guard.take();
    }
    if let Ok(mut guard) = tmp_guard.lock() {
        guard.take();
    }
}

fn setup_fake_git_repo(repo_dir: &Path) {
    std::fs::create_dir_all(repo_dir).expect("create repo_dir");
    for args in [
        vec!["init", "-b", "main"],
        vec!["config", "user.name", "Incident Journey"],
        vec!["config", "user.email", "incident@example.test"],
    ] {
        let status = Command::new("git")
            .current_dir(repo_dir)
            .args(&args)
            .status()
            .expect("run git setup");
        assert!(status.success(), "git setup failed: {args:?}");
    }
    std::fs::write(repo_dir.join("README.md"), "# incident journey\n").expect("write README");
    for args in [vec!["add", "README.md"], vec!["commit", "-m", "init"]] {
        let status = Command::new("git")
            .current_dir(repo_dir)
            .args(&args)
            .status()
            .expect("run git commit");
        assert!(status.success(), "git commit failed: {args:?}");
    }
}

fn write_fake_af(root: &Path, bin_dir: &Path, data_dir: &Path, repo_dir: &Path) -> PathBuf {
    std::fs::create_dir_all(bin_dir).expect("create bin_dir");
    let state_root = root.join("af-state-root");
    std::fs::create_dir_all(&state_root).expect("create state_root");
    let af_bin = bin_dir.join("af");
    let state_root_str = state_root.display();
    let repo_dir_str = repo_dir.display();
    let script = format!(
        r#"#!/bin/sh
if [ "$1" = "state-root" ]; then
  printf '{{"resolved":"{state_root_str}"}}\n'
  exit 0
fi
if [ "$1" = "host" ] && [ "$2" = "id" ]; then
  printf '0190a1b2-c3d4-7e5f-8a9b-0000000000aa\n'
  exit 0
fi
if [ "$1" = "project" ] && [ "$2" = "add" ]; then
  printf '{{"project":{{"id":"proj-nav-1","path":"{repo_dir_str}"}},"added":true,"kit":{{"action":"unchanged","version":"2.0.0","capabilities":[]}}}}\n'
  exit 0
fi
if [ "$1" = "status" ]; then
  case "$*" in
    *--all*) printf '{{"schema":"af-board/1","projects":[{{"id":"proj-nav-1","path":"{repo_dir_str}","board":{{"cards":[],"runs":[],"requests":[]}}}}]}}\n' ;;
    *) printf '{{"schema":"af-board/1","runs":[],"requests":[],"prs":[]}}\n' ;;
  esac
  exit 0
fi
if [ "$1" = "board" ]; then
  printf '{{"projects":[]}}\n'
  exit 0
fi
printf '{{"ok":true}}\n'
"#
    );
    std::fs::write(&af_bin, script).expect("write fake af");
    std::fs::set_permissions(&af_bin, std::fs::Permissions::from_mode(0o755))
        .expect("chmod fake af");
    std::fs::write(
        data_dir.join("tools.lock.json"),
        json!({
            "schema": 1,
            "af": { "path": af_bin.display().to_string() },
        })
        .to_string(),
    )
    .expect("write tools.lock.json");
    af_bin
}

fn start_isolated_desk_server(
    root: &Path,
    data_dir: &Path,
    fake_host_home: &Path,
    af_bin: &Path,
    token: &str,
) -> (String, ChildGuard) {
    let bin = crate::test_server_bin::af_desk_server_bin();
    let lock_dir = root.join("lock");
    std::fs::create_dir_all(&lock_dir).expect("create lock_dir");
    let migrations_dir = crate::test_server_bin::migrations_dir();
    let mut child = Command::new(bin)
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
        .env("AFDESK_HOME", data_dir)
        .env("AF_DESK_HOME", data_dir)
        .env("AF_BIN", af_bin)
        .env("HOME", fake_host_home)
        .env("PATH", incident_values::path_with_fake_gh(root))
        .env("AFDESK_TEST_GH_BIN", incident_values::fake_gh())
        .env_remove("GH_TOKEN")
        .env_remove("GITHUB_TOKEN")
        .env_remove("AGY_HOME")
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()
        .expect("spawn af-desk-server");
    let stdout = child.stdout.take().expect("capture af-desk-server stdout");
    let mut reader = BufReader::new(stdout);
    let mut line = String::new();
    let n = reader
        .read_line(&mut line)
        .expect("read af-desk-server ready line");
    assert!(n > 0, "af-desk-server exited before emitting ready JSON");
    let ready: Value = serde_json::from_str(line.trim()).expect("parse ready JSON");
    assert_eq!(ready["ready"], true, "unexpected ready JSON: {ready}");
    let url = ready["url"]
        .as_str()
        .expect("ready url missing")
        .to_string();
    (url, ChildGuard(Some(child)))
}

struct StallingServer {
    url: String,
    seen_rx: std::sync::mpsc::Receiver<Result<String, String>>,
    release_tx: std::sync::mpsc::Sender<()>,
    done_rx: std::sync::mpsc::Receiver<Result<(), String>>,
    stop_tx: std::sync::mpsc::Sender<()>,
    handle: Option<std::thread::JoinHandle<()>>,
    post_handle: Arc<Mutex<Option<std::thread::JoinHandle<()>>>>,
}

impl StallingServer {
    fn shutdown(mut self) {
        let _ = self.stop_tx.send(());
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
        if let Ok(mut guard) = self.post_handle.lock()
            && let Some(post_handle) = guard.take()
        {
            let _ = post_handle.join();
        }
    }
}

fn read_http_request(stream: &mut std::net::TcpStream) -> Result<(String, String), String> {
    use std::io::Read;

    let cloned = stream
        .try_clone()
        .map_err(|err| format!("clone tcp stream failed: {err}"))?;
    let mut reader = BufReader::new(cloned);
    let mut req_line = String::new();
    reader
        .read_line(&mut req_line)
        .map_err(|err| format!("read request line failed: {err}"))?;
    let mut content_length = 0usize;
    let mut header = String::new();
    loop {
        header.clear();
        let n = reader
            .read_line(&mut header)
            .map_err(|err| format!("read header line failed: {err}"))?;
        if n == 0 || header == "\r\n" || header == "\n" {
            break;
        }
        if let Some((name, value)) = header.split_once(':')
            && name.trim().eq_ignore_ascii_case("content-length")
        {
            content_length = value
                .trim()
                .parse::<usize>()
                .map_err(|err| format!("invalid content-length: {err}"))?;
        }
    }
    let mut body_bytes = vec![0u8; content_length];
    if content_length > 0 {
        reader
            .read_exact(&mut body_bytes)
            .map_err(|err| format!("read request body failed: {err}"))?;
    }
    let body = String::from_utf8(body_bytes)
        .map_err(|err| format!("request body is not valid utf-8: {err}"))?;
    Ok((req_line.trim().to_string(), body))
}

fn send_http_response(
    stream: &mut std::net::TcpStream,
    body: &str,
    wait_for_client_eof: bool,
) -> Result<(), String> {
    use std::io::{Read, Write};

    let resp = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
        body.len(),
        body
    );
    stream
        .write_all(resp.as_bytes())
        .map_err(|err| format!("write_all failed: {err}"))?;
    stream
        .flush()
        .map_err(|err| format!("flush failed: {err}"))?;
    if wait_for_client_eof {
        stream
            .shutdown(std::net::Shutdown::Write)
            .map_err(|err| format!("shutdown(Write) failed: {err}"))?;
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .map_err(|err| format!("set_read_timeout failed: {err}"))?;
        let mut buf = [0u8; 64];
        loop {
            match stream.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => {
                    return Err(format!("unexpected trailing {n} byte(s) after POST body"));
                }
                Err(err) if err.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(err) => {
                    return Err(format!("waiting for client close failed: {err}"));
                }
            }
        }
    }
    Ok(())
}

async fn wait_for_stale_incident_drop(
    cx: &mut gpui::AsyncApp,
    pane: gpui::WindowHandle<FactoryIncidentsPane>,
    before: usize,
    what: &str,
) {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let dropped = pane
            .read_with(cx, |p, _| p.stale_incident_responses_dropped())
            .expect("read stale_incident_responses_dropped");
        if dropped > before {
            assert_eq!(
                dropped,
                before + 1,
                "{what}: expected exactly one dropped stale response"
            );
            return;
        }
        assert!(
            Instant::now() < deadline,
            "timed out waiting for {what} UI callback to drop stale response"
        );
        cx.background_executor()
            .timer(Duration::from_millis(10))
            .await;
    }
}

fn spawn_stalling_server() -> StallingServer {
    use std::net::TcpListener;

    let listener = TcpListener::bind("127.0.0.1:0").expect("bind stalling listener");
    listener
        .set_nonblocking(true)
        .expect("set stalling listener nonblocking");
    let addr = listener.local_addr().expect("stalling local_addr");
    let (seen_tx, seen_rx) = std::sync::mpsc::channel::<Result<String, String>>();
    let (release_tx, release_rx) = std::sync::mpsc::channel::<()>();
    let release_rx = Arc::new(Mutex::new(release_rx));
    let (done_tx, done_rx) = std::sync::mpsc::channel::<Result<(), String>>();
    let (stop_tx, stop_rx) = std::sync::mpsc::channel::<()>();
    let post_handle: Arc<Mutex<Option<std::thread::JoinHandle<()>>>> = Arc::new(Mutex::new(None));
    let post_handle_slot = Arc::clone(&post_handle);
    let mut stalled_once = false;

    let handle = std::thread::spawn(move || {
        loop {
            if stop_rx.try_recv().is_ok() {
                break;
            }
            match listener.accept() {
                Ok((mut stream, _)) => {
                    let _ = stream.set_nonblocking(false);
                    let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
                    let Ok((trimmed, req_body)) = read_http_request(&mut stream) else {
                        continue;
                    };
                    if !stalled_once && trimmed.starts_with("POST /api/af/incidents/report") {
                        stalled_once = true;
                        let seen_tx = seen_tx.clone();
                        let release_rx = Arc::clone(&release_rx);
                        let done_tx = done_tx.clone();
                        let worker = std::thread::spawn(move || {
                            if seen_tx.send(Ok(req_body)).is_err() {
                                let _ = done_tx.send(Err("seen_rx dropped".to_string()));
                                return;
                            }
                            let send_res = (|| -> Result<(), String> {
                                let rx = release_rx
                                    .lock()
                                    .map_err(|_| "release_rx lock poisoned".to_string())?;
                                rx.recv_timeout(Duration::from_secs(5))
                                    .map_err(|err| format!("release_rx wait failed: {err}"))?;
                                let body = r#"{"ok":true,"id":"stale-inc","record":{"id":"stale-inc","action":"report"}}"#;
                                send_http_response(&mut stream, body, true)
                            })();
                            let _ = done_tx.send(send_res);
                        });
                        if let Ok(mut guard) = post_handle_slot.lock() {
                            *guard = Some(worker);
                        }
                    } else if trimmed.starts_with("GET /api/af/incidents") {
                        let body = r#"{"incidents":[],"drafts":{},"publishSupported":true}"#;
                        let _ = send_http_response(&mut stream, body, false);
                    } else {
                        let _ = send_http_response(&mut stream, "{}", false);
                    }
                }
                Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {
                    std::thread::sleep(Duration::from_millis(10));
                }
                Err(_) => break,
            }
        }
    });
    StallingServer {
        url: format!("http://{addr}"),
        seen_rx,
        release_tx,
        done_rx,
        stop_tx,
        handle: Some(handle),
        post_handle,
    }
}

async fn verify_connection_reset_and_server_switch(
    cx: &mut gpui::AsyncApp,
    pane: gpui::WindowHandle<FactoryIncidentsPane>,
    real_client: DeskClient,
    live_caps: Option<Capabilities>,
) {
    let stall1 = spawn_stalling_server();
    let stall_client =
        DeskClient::new(DeskConfig::new(&stall1.url, "stall-token").expect("stall DeskConfig"))
            .expect("stall DeskClient");
    let optimistic_caps = Capabilities {
        schema: CAPABILITIES_SCHEMA,
        items: BTreeMap::from([(
            CapabilityId::AfIncidentPublish.id().to_string(),
            CapabilityState::Available,
        )]),
        ..Default::default()
    };

    pane.update(cx, |p, _, cx| {
        p.set_context(
            Some(stall_client.clone()),
            Some("proj-nav-1".into()),
            Some("Stall".into()),
            Some("manual"),
            cx,
        );
        p.seed_fixtures(
            None,
            None,
            "",
            Some(IncidentsStoreResponse {
                publish_supported: true,
                ..IncidentsStoreResponse::default()
            }),
        );
        p.set_capabilities(Some(optimistic_caps.clone()), cx);
        assert!(p.incident_publish_supported());
        p.type_incident("stale in-flight report", "");
        p.submit_incident_action("report", None, cx);
        assert!(p.is_busy(), "in-flight action must set busy=true");
    })
    .expect("start stalled report on server 1");

    let seen1 = stall1
        .seen_rx
        .recv_timeout(Duration::from_secs(5))
        .expect("server 1 must receive POST /api/af/incidents/report")
        .expect("server 1 failed reading POST /api/af/incidents/report");
    let seen1_json: Value =
        serde_json::from_str(&seen1).expect("server 1 report payload must be valid JSON");
    assert_eq!(
        seen1_json.get("summary").and_then(Value::as_str),
        Some("stale in-flight report"),
        "server 1 received unexpected report payload: {seen1_json}"
    );
    assert_eq!(
        seen1_json.get("projectId").and_then(Value::as_str),
        Some("proj-nav-1"),
        "server 1 received unexpected projectId: {seen1_json}"
    );
    let dropped_before1 = pane
        .read_with(cx, |p, _| p.stale_incident_responses_dropped())
        .expect("read stale drop counter before reset");

    pane.update(cx, |p, _, cx| {
        p.reset_for_connection_change(cx);
        assert!(!p.has_client(), "connection reset must clear client");
        assert!(!p.is_busy(), "connection reset must release busy");
        assert!(
            p.incident_entries().is_empty(),
            "connection reset must clear incidents_store"
        );
        assert!(p.selected_incident_id().is_none());
        assert!(!p.incident_publish_supported());
        p.set_capabilities(Some(optimistic_caps.clone()), cx);
        assert!(
            !p.incident_publish_supported(),
            "available capability without new server store must stay blocked"
        );
        p.submit_incident_action("approve", Some("stale-inc".into()), cx);
        assert!(
            p.error_banner()
                .map(|e| e.message.as_str())
                .is_some_and(|m| m.contains("연결되지 않았습니다"))
        );
    })
    .expect("verify reset_for_connection_change");

    stall1
        .release_tx
        .send(())
        .expect("release server 1 delayed report response");
    let send_res1 = stall1
        .done_rx
        .recv_timeout(Duration::from_secs(5))
        .expect("server 1 delayed report response must finish sending");
    assert_eq!(
        send_res1,
        Ok(()),
        "server 1 delayed report response failed to deliver cleanly"
    );
    wait_for_stale_incident_drop(cx, pane, dropped_before1, "reset").await;
    pane.read_with(cx, |p, _| {
        assert!(!p.is_busy(), "late reset response must not leave busy=true");
        assert!(
            !p.incident_entries().iter().any(|e| e.id == "stale-inc"),
            "late reset response must be ignored"
        );
        assert!(
            p.status_message().is_none(),
            "late reset response must not set status_message"
        );
    })
    .expect("verify late reset response ignored");
    stall1.shutdown();

    let stall2 = spawn_stalling_server();
    let stall_client2 =
        DeskClient::new(DeskConfig::new(&stall2.url, "stall-token-2").expect("stall DeskConfig 2"))
            .expect("stall DeskClient 2");
    pane.update(cx, |p, _, cx| {
        p.clear_error(cx);
        p.set_context(
            Some(stall_client2),
            Some("proj-nav-1".into()),
            Some("Same Project".into()),
            Some("manual"),
            cx,
        );
        p.seed_fixtures(
            None,
            None,
            "",
            Some(IncidentsStoreResponse {
                publish_supported: true,
                ..IncidentsStoreResponse::default()
            }),
        );
        p.set_capabilities(Some(optimistic_caps), cx);
        p.type_incident("old server report", "");
        p.submit_incident_action("report", None, cx);
        assert!(
            p.is_busy(),
            "in-flight action on server A must set busy=true"
        );
    })
    .expect("start stalled report on server 2");

    let seen2 = stall2
        .seen_rx
        .recv_timeout(Duration::from_secs(5))
        .expect("server 2 must receive POST /api/af/incidents/report")
        .expect("server 2 failed reading POST /api/af/incidents/report");
    let seen2_json: Value =
        serde_json::from_str(&seen2).expect("server 2 report payload must be valid JSON");
    assert_eq!(
        seen2_json.get("summary").and_then(Value::as_str),
        Some("old server report"),
        "server 2 received unexpected report payload: {seen2_json}"
    );
    assert_eq!(
        seen2_json.get("projectId").and_then(Value::as_str),
        Some("proj-nav-1"),
        "server 2 received unexpected projectId: {seen2_json}"
    );
    let dropped_before2 = pane
        .read_with(cx, |p, _| p.stale_incident_responses_dropped())
        .expect("read stale drop counter before server switch");

    pane.update(cx, |p, _, cx| {
        p.set_context(
            Some(real_client),
            Some("proj-nav-1".into()),
            Some("Same Project".into()),
            Some("manual"),
            cx,
        );
        assert!(
            !p.is_busy(),
            "server switch on same project_id must release busy"
        );
        assert!(
            p.incident_entries().is_empty(),
            "server switch on same project_id must clear stale incidents_store"
        );
        assert!(!p.incident_publish_supported());
        p.set_capabilities(live_caps, cx);
        assert!(!p.incident_publish_supported());
        p.clear_error(cx);
        p.submit_incident_action("approve", Some("stale-inc".into()), cx);
        assert_eq!(
            p.error_banner().map(|e| e.message.as_str()),
            Some(INCIDENT_PUBLISH_UNSUPPORTED_NOTICE)
        );
    })
    .expect("verify same-project server switch releases busy");

    stall2
        .release_tx
        .send(())
        .expect("release server 2 delayed report response");
    let send_res2 = stall2
        .done_rx
        .recv_timeout(Duration::from_secs(5))
        .expect("server 2 delayed report response must finish sending");
    assert_eq!(
        send_res2,
        Ok(()),
        "server 2 delayed report response failed to deliver cleanly"
    );
    wait_for_stale_incident_drop(cx, pane, dropped_before2, "server switch").await;
    pane.read_with(cx, |p, _| {
        assert!(!p.is_busy(), "late stale response must not leave busy=true");
        assert!(
            !p.incident_entries().iter().any(|e| e.id == "stale-inc"),
            "late stale response must be ignored after generation bump"
        );
        assert!(
            p.status_message().is_none(),
            "late stale response must not set status_message"
        );
    })
    .expect("verify stale in-flight response ignored");
    stall2.shutdown();
}

async fn verify_desk_app_rebinds_without_resync(
    cx: &mut gpui::AsyncApp,
    app_entity: gpui::Entity<DeskApp>,
    ui_tx: async_channel::Sender<BackendMsg>,
) {
    app_entity
        .update(cx, |app, cx| {
            app.center_mode = CenterMode::FactoryIncidents;
            app.factory_incidents_pane
                .update(cx, |pane, cx| pane.reset_for_connection_change(cx));
            assert!(
                !app.factory_incidents_pane.read(cx).has_client(),
                "reset must drop client before ServerReady"
            );
        })
        .expect("prepare DeskApp for ServerReady recovery");

    ui_tx
        .send(BackendMsg::ServerReady {
            generation: 1,
            auto_discovered: false,
            connection_mode: ConnectionMode::Local {
                is_standalone: true,
                identity: None,
            },
            initial_host_mode: Some(HostMode::Normal),
        })
        .await
        .expect("send BackendMsg::ServerReady");

    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let rebound = app_entity
            .read_with(cx, |app, cx| {
                app.factory_incidents_pane.read(cx).has_client()
            })
            .expect("poll ServerReady client recovery");
        if rebound {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "ServerReady without RealtimeResynced must rebind factory_incidents_pane client"
        );
        cx.background_executor()
            .timer(Duration::from_millis(20))
            .await;
    }

    let session_slot = Arc::new(Mutex::new(None));
    app_entity
        .update(cx, |app, cx| {
            app.factory_incidents_pane
                .update(cx, |pane, cx| pane.reset_for_connection_change(cx));
            assert!(
                !app.factory_incidents_pane.read(cx).has_client(),
                "reset must drop client before apply_desk_state"
            );
            app.apply_desk_state(
                DeskState {
                    connection: ConnectionState::Open,
                    last_seq: 1,
                    ..DeskState::default()
                },
                None,
                &session_slot,
                cx,
            );
            assert!(
                app.factory_incidents_pane.read(cx).has_client(),
                "apply_desk_state without RealtimeResynced must recover factory_incidents_pane client"
            );
        })
        .expect("verify apply_desk_state client recovery");
}

pub fn run() {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let root = std::env::temp_dir().join(format!(
        "af-incident-cap-journey-{}-{nanos}",
        std::process::id()
    ));
    let data_dir = root.join("data");
    let fake_host_home = root.join("fake-host-home");
    let repo_dir = root.join("repo");
    let bin_dir = root.join("bin");
    std::fs::create_dir_all(&data_dir).expect("create data_dir");
    std::fs::create_dir_all(&fake_host_home).expect("create fake_host_home");
    setup_fake_git_repo(&repo_dir);
    let af_bin = write_fake_af(&root, &bin_dir, &data_dir, &repo_dir);
    let tmp_guard = Arc::new(Mutex::new(Some(TempDirGuard(root.clone()))));
    let token = "incident-cap-journey-token-0123456789abcdef";
    let (base_url, server_guard) =
        start_isolated_desk_server(&root, &data_dir, &fake_host_home, &af_bin, token);
    let server_guard = Arc::new(Mutex::new(Some(server_guard)));
    let panic_server_guard = Arc::clone(&server_guard);
    let panic_tmp_guard = Arc::clone(&tmp_guard);
    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        cleanup_guards(&panic_server_guard, &panic_tmp_guard);
        default_hook(info);
        std::process::exit(1);
    }));

    let runtime = Arc::new(tokio::runtime::Runtime::new().expect("tokio runtime"));
    let client = DeskClient::new(DeskConfig::new(&base_url, token).expect("DeskConfig"))
        .expect("DeskClient");
    let (live_caps, live_store) = runtime.block_on(async {
        let health = DeskClient::probe_health(&base_url)
            .await
            .expect("probe_health");
        assert!(health.ok, "server health not ok: {health:?}");
        client
            .add_project_by_path_detailed(repo_dir.to_str().expect("repo_dir utf8"))
            .await
            .expect("add project");
        let snapshot = client.get_snapshot().await.expect("get_snapshot");
        let store = client
            .get_incidents_store()
            .await
            .expect("get_incidents_store");
        (snapshot.capabilities, store)
    });
    assert!(
        live_caps.is_some(),
        "real af-desk-server snapshot must include capabilities"
    );
    assert!(
        !is_capability_available(live_caps.as_ref(), CapabilityId::AfIncidentPublish),
        "real af-desk-server must report af.incident_publish unavailable"
    );
    assert!(
        !live_store.publish_supported,
        "real af-desk-server /api/af/incidents must report publishSupported=false"
    );

    let server_for_app = incident_values::Server {
        client: client.clone(),
        runtime: Arc::clone(&runtime),
    };
    let (ui_tx, ui_rx) = async_channel::unbounded();
    let backend = Arc::new(BackendController::new(Arc::clone(&runtime), ui_tx.clone()));
    backend.connect_client(client.clone());
    let bench = Arc::new(Mutex::new(BenchTracker::start_from(
        Instant::now(),
        None,
        None,
    )));
    let args = <Args as clap::Parser>::parse_from(["desk-gpui"]);
    let app_server_guard = Arc::clone(&server_guard);
    let app_tmp_guard = Arc::clone(&tmp_guard);
    Application::new().with_assets(DeskAssets).run(move |cx| {
        cx.bind_keys(build_app_keybindings());
        let bounds = test_window_bounds();
        let pane_win = cx
            .open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(bounds)),
                    show: false,
                    focus: false,
                    ..Default::default()
                },
                |_, cx| {
                    let stop = cx.new(|_| FactoryStopControl::new(|_| true));
                    cx.new(|cx| {
                        let mut pane =
                            FactoryIncidentsPane::new(cx, Arc::clone(&runtime), stop);
                        pane.set_capabilities(None, cx);
                        assert!(!pane.incident_publish_supported());
                        pane.set_capabilities(live_caps.clone(), cx);
                        assert!(!pane.incident_publish_supported());
                        pane
                    })
                },
            )
            .expect("open FactoryIncidentsPane window");
        let app_slot = Arc::new(Mutex::new(None));
        let app_slot_init = Arc::clone(&app_slot);
        let backend_win = Arc::clone(&backend);
        let bench_win = Arc::clone(&bench);
        let args_win = args.clone();
        let ui_rx_win = ui_rx.clone();
        let _app_win = cx
            .open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(bounds)),
                    show: false,
                    focus: false,
                    ..Default::default()
                },
                move |window, cx| {
                    let entity = cx.new(|cx| {
                        DeskApp::new(
                            window,
                            cx,
                            &args_win,
                            backend_win,
                            bench_win,
                            ui_rx_win,
                            None,
                            ConnectionMode::Local {
                                is_standalone: true,
                                identity: None,
                            },
                            Some(HostMode::Normal),
                            None,
                        )
                    });
                    *app_slot_init.lock().expect("app_slot") = Some(entity.clone());
                    entity
                },
            )
            .expect("open hidden DeskApp window");
        let app_entity = app_slot
            .lock()
            .expect("app_slot")
            .take()
            .expect("DeskApp entity");
        cx.spawn(async move |cx| {
            verify_connection_reset_and_server_switch(cx, pane_win, client, live_caps).await;
            verify_desk_app_rebinds_without_resync(cx, app_entity, ui_tx).await;
            incident_values::verify(cx, pane_win, &server_for_app).await;
            cleanup_guards(&app_server_guard, &app_tmp_guard);
            println!(
                "incident_publish_capability_real_server_journey: PASSED af_incident_publish=unavailable publishSupported=false reset_and_server_switch=ok rebind_without_resync=ok"
            );
            let _ = cx.update(|cx| cx.quit());
        })
        .detach();
    });
    cleanup_guards(&server_guard, &tmp_guard);
}
