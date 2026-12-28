use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use clap::Parser;
use desk_protocol::{DeskClient, DeskConfig, UpdateMode, UpdateStatusResponse};
use gpui::{
    App, AppContext, Application, Bounds, Context, IntoElement, Render, Styled, Window,
    WindowBounds, WindowOptions, canvas, point, px, size,
};
use serde_json::Value;

use crate::DeskApp;
use crate::app_updates::{InstalledBuildSource, InstalledMacAppBuild, MacAppUpdatePhase};
use crate::backend::{BackendController, BackendMsg, ConnectionMode};
use crate::bench::BenchTracker;
use crate::cli::Args;
use crate::settings_pane::SettingsTab;

struct TempDirGuard(PathBuf);

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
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

    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let server_manifest = manifest_dir.join("../../../../server-rs/Cargo.toml");
    let target_dir = std::env::var_os("CARGO_TARGET_DIR")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| manifest_dir.join("../../../../server-rs/target"));
    let candidate = target_dir.join("debug/af-desk-server");

    let status = Command::new("cargo")
        .args(["build", "--locked", "--manifest-path"])
        .arg(&server_manifest)
        .args(["-p", "af-desk-server", "--bin", "af-desk-server"])
        .env("CARGO_TARGET_DIR", &target_dir)
        .status()
        .expect("invoke cargo build for af-desk-server");
    assert!(status.success(), "cargo build af-desk-server failed");
    assert!(
        candidate.is_file(),
        "af-desk-server binary missing after build: {}",
        candidate.display()
    );
    candidate
}

fn start_isolated_desk_server(
    root: &Path,
    data_dir: &Path,
    fake_host_home: &Path,
    token: &str,
) -> (String, ChildGuard) {
    let bin = resolve_desk_server_bin();
    let lock_dir = root.join("lock");
    std::fs::create_dir_all(&lock_dir).expect("create lock_dir");
    let migrations_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../../../server-rs/crates/af-desk-db/migrations");
    assert!(
        migrations_dir.is_dir(),
        "migrations_dir missing: {}",
        migrations_dir.display()
    );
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
        .env("HOME", fake_host_home)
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

fn verify_mac_app_update_real_server_journey(
    window: &mut Window,
    cx: &mut App,
) -> Result<(), String> {
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("clock")
        .as_nanos();
    let root = PathBuf::from(format!("/tmp/af-1046-e2e-{}-{nonce}", std::process::id()));
    let _guard = TempDirGuard(root.clone());
    let data_dir = root.join("data");
    let fake_home = root.join("home");
    std::fs::create_dir_all(&data_dir).map_err(|e| format!("create data_dir: {e}"))?;
    std::fs::create_dir_all(&fake_home).map_err(|e| format!("create fake_home: {e}"))?;
    let token = "tok-1046-e2e-update-journey-token-01";
    let (base_url, mut server) = start_isolated_desk_server(&root, &data_dir, &fake_home, token);

    let rt = Arc::new(
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .map_err(|e| format!("tokio runtime: {e}"))?,
    );
    let (ui_tx, ui_rx) = async_channel::unbounded();
    let backend = Arc::new(BackendController::new(rt.clone(), ui_tx));
    let client = DeskClient::new(DeskConfig::new(&base_url, token).expect("DeskConfig"))
        .expect("DeskClient");
    *backend.client_slot.lock().expect("client_slot") = Some(client);

    let bench = Arc::new(Mutex::new(BenchTracker::new(None, None)));
    let args = Args::parse_from([
        "desk-gpui",
        "--home",
        fake_home.to_str().expect("fake_home utf8"),
    ]);
    let app = cx.new(|cx| {
        DeskApp::new(
            window,
            cx,
            &args,
            backend.clone(),
            bench,
            ui_rx.clone(),
            None,
            ConnectionMode::Local {
                is_standalone: false,
                identity: None,
            },
            None,
            None,
        )
    });
    let session_slot = Arc::new(Mutex::new(None::<String>));
    let gen0 = backend.connection_generation();

    app.update(cx, |a, cx| {
        a.settings_pane.update(cx, |p, _| {
            p.app_update.reverify_installed_build(InstalledMacAppBuild {
                version: "1.0.0".to_string(),
                build_number: Some("20261213".to_string()),
                source: InstalledBuildSource::MacAppBundle,
            });
        });
        a.thread_pane.update(cx, |tp, _| {
            tp.composer
                .replace_text_in_range(None, "실서버 업데이트 전환 중 보존할 초안");
        });
        a.handle_backend_msg(
            BackendMsg::ServerReady {
                generation: gen0,
                auto_discovered: false,
                connection_mode: ConnectionMode::Local {
                    is_standalone: false,
                    identity: None,
                },
                initial_host_mode: None,
            },
            &session_slot,
            cx,
        );
    });

    let pump_until = |cx: &mut App,
                      timeout: Duration,
                      pred: &dyn Fn(&DeskApp, &App) -> bool|
     -> Result<(), String> {
        let deadline = Instant::now() + timeout;
        loop {
            while let Ok(msg) = ui_rx.try_recv() {
                app.update(cx, |a, cx| {
                    a.handle_backend_msg(msg, &session_slot, cx);
                });
            }
            if pred(app.read(cx), cx) {
                return Ok(());
            }
            if Instant::now() >= deadline {
                return Err("timed out waiting for real-server DeskApp update state".to_string());
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    };

    pump_until(cx, Duration::from_secs(10), &|a, cx| {
        let sp = a.settings_pane.read(cx);
        sp.updates.is_some() && !sp.app_update.checking
    })?;
    {
        let a = app.read(cx);
        let sp = a.settings_pane.read(cx);
        if !matches!(sp.app_update.phase(), MacAppUpdatePhase::Unconfigured) {
            return Err(format!(
                "real server without AFDESK_UPDATE_CHECK_URL must report Unconfigured, got {:?}",
                sp.app_update.phase()
            ));
        }
        if a.task_pane.read(cx).update_notice_version.is_some() {
            return Err("sidebar notice must stay hidden for unconfigured feed".to_string());
        }
    }

    let next_seq = app.update(cx, |a, cx| {
        a.settings_pane.update(cx, |p, cx| {
            let started = p.trigger_app_update_check(true, cx);
            assert!(started, "manual check should start");
            assert!(
                !p.trigger_app_update_check(true, cx),
                "duplicate manual check while checking must be blocked"
            );
            p.app_update.request_seq
        })
    });
    app.update(cx, |a, cx| {
        a.handle_backend_msg(
            BackendMsg::UpdatesStatusLoaded(Err("unsequenced stale".to_string())),
            &session_slot,
            cx,
        );
        assert!(
            a.settings_pane.read(cx).app_update.checking,
            "unsequenced UpdatesStatusLoaded must be ignored while sequenced check is active"
        );
        a.handle_backend_msg(
            BackendMsg::UpdatesStatusLoadedWithSeq {
                connection: gen0,
                seq: next_seq.saturating_sub(1),
                result: Err("older seq".to_string()),
            },
            &session_slot,
            cx,
        );
        assert!(
            a.settings_pane.read(cx).app_update.checking,
            "older seq must be dropped"
        );
    });
    pump_until(cx, Duration::from_secs(10), &|a, cx| {
        !a.settings_pane.read(cx).app_update.checking
    })?;
    {
        let a = app.read(cx);
        let sp = a.settings_pane.read(cx);
        if !matches!(sp.app_update.phase(), MacAppUpdatePhase::Unconfigured) {
            return Err(format!(
                "real server refresh without AFDESK_UPDATE_CHECK_URL must report Unconfigured, got {:?}",
                sp.app_update.phase()
            ));
        }
    }

    let settings_client = backend
        .client_slot
        .lock()
        .expect("client_slot")
        .clone()
        .expect("connected client");
    rt.block_on(
        settings_client.patch_settings(&serde_json::json!({ "updates": { "mode": "off" } })),
    )
    .map_err(|e| format!("turn update checks off: {e}"))?;
    app.update(cx, |a, cx| {
        a.settings_pane.update(cx, |p, cx| {
            assert!(p.trigger_app_update_check(true, cx));
        });
    });
    pump_until(cx, Duration::from_secs(10), &|a, cx| {
        !a.settings_pane.read(cx).app_update.checking
    })?;
    {
        let a = app.read(cx);
        let sp = a.settings_pane.read(cx);
        let enabled = sp.updates.as_ref().and_then(|status| status.enabled);
        if enabled != Some(false) || sp.app_update.phase() != MacAppUpdatePhase::Unconfigured {
            return Err(format!(
                "disabled checks without AFDESK_UPDATE_CHECK_URL must stay Unconfigured, got enabled={enabled:?} phase={:?}",
                sp.app_update.phase()
            ));
        }
    }
    rt.block_on(
        settings_client.patch_settings(&serde_json::json!({ "updates": { "mode": "notify" } })),
    )
    .map_err(|e| format!("restore update checks: {e}"))?;

    let seq_net_err = app.update(cx, |a, cx| {
        a.settings_pane.update(cx, |p, _| {
            p.app_update.begin_check(gen0).expect("seq_net_err")
        })
    });
    app.update(cx, |a, cx| {
        a.handle_backend_msg(
            BackendMsg::UpdatesStatusLoadedWithSeq {
                connection: gen0,
                seq: seq_net_err,
                result: Err("network unreachable".to_string()),
            },
            &session_slot,
            cx,
        );
    });
    {
        let a = app.read(cx);
        let sp = a.settings_pane.read(cx);
        if !matches!(sp.app_update.phase(), MacAppUpdatePhase::Error { .. }) {
            return Err(format!(
                "real network error must remain Error phase, got {:?}",
                sp.app_update.phase()
            ));
        }
    }

    let desktop_status = UpdateStatusResponse {
        current: Some("1.0.0".to_string()),
        latest: Some("9.9.0".to_string()),
        update_available: Some(true),
        enabled: Some(true),
        checked_at: Some("2026-12-13T05:00:00Z".to_string()),
        source: Some("desktop".to_string()),
        ..Default::default()
    };
    let seq_avail = app.update(cx, |a, cx| {
        a.settings_pane.update(cx, |p, _| {
            p.app_update.begin_check(gen0).expect("seq_avail")
        })
    });
    app.update(cx, |a, cx| {
        a.handle_backend_msg(
            BackendMsg::UpdatesStatusLoadedWithSeq {
                connection: gen0,
                seq: seq_avail,
                result: Ok(desktop_status.clone()),
            },
            &session_slot,
            cx,
        );
    });
    pump_until(cx, Duration::from_secs(5), &|a, cx| {
        a.task_pane.read(cx).update_notice_version.as_deref() == Some("9.9.0")
    })?;

    app.update(cx, |a, cx| {
        a.handle_backend_msg(BackendMsg::NavigateSettingsUpdates, &session_slot, cx);
    });
    pump_until(cx, Duration::from_secs(10), &|a, cx| {
        !a.settings_pane.read(cx).app_update.checking
    })?;
    {
        let a = app.read(cx);
        if a.settings_pane.read(cx).active_tab != SettingsTab::UpdatesNetwork {
            return Err("NavigateSettingsUpdates did not select UpdatesNetwork tab".to_string());
        }
        if a.thread_pane.read(cx).composer.text() != "실서버 업데이트 전환 중 보존할 초안"
        {
            return Err("NavigateSettingsUpdates lost thread composer draft".to_string());
        }
    }

    let seq_after_nav = app.update(cx, |a, cx| {
        a.settings_pane.update(cx, |p, _| {
            p.app_update.begin_check(gen0).expect("seq_after_nav")
        })
    });
    app.update(cx, |a, cx| {
        a.handle_backend_msg(
            BackendMsg::UpdatesStatusLoadedWithSeq {
                connection: gen0,
                seq: seq_after_nav,
                result: Ok(desktop_status.clone()),
            },
            &session_slot,
            cx,
        );
    });
    pump_until(cx, Duration::from_secs(5), &|a, cx| {
        a.task_pane.read(cx).update_notice_version.as_deref() == Some("9.9.0")
    })?;

    app.update(cx, |a, cx| {
        a.settings_pane.update(cx, |p, cx| {
            assert!(p.app_update.toggle_defer_notice());
            p.notify_sidebar_update_notice();
            cx.notify();
        });
    });
    pump_until(cx, Duration::from_secs(5), &|a, cx| {
        a.task_pane.read(cx).update_notice_version.is_none()
    })?;

    app.update(cx, |a, cx| {
        a.settings_pane.update(cx, |p, cx| {
            assert!(!p.app_update.toggle_defer_notice());
            p.notify_sidebar_update_notice();
            assert!(p.app_update.open_install_guide());
            cx.notify();
        });
        a.backend.fetch_update_notes(Some("9.9.0".to_string()));
    });
    pump_until(cx, Duration::from_secs(10), &|a, cx| {
        a.task_pane.read(cx).update_notice_version.as_deref() == Some("9.9.0")
            && a.settings_pane.read(cx).update_notes.is_some()
            && a.settings_pane.read(cx).app_update.guide_open
    })?;

    app.update(cx, |a, cx| {
        a.handle_backend_msg(BackendMsg::NavigateSettingsGeneral, &session_slot, cx);
    });
    if app.read(cx).settings_pane.read(cx).app_update.guide_open {
        return Err(
            "NavigateSettingsGeneral / choose_settings_page must close guide_open".to_string(),
        );
    }

    app.update(cx, |a, cx| {
        a.settings_pane.update(cx, |p, cx| {
            p.settings.updates.mode = UpdateMode::Off;
            p.notify_sidebar_update_notice();
            p.apply_settings_error("patch failed".to_string(), true, cx);
        });
    });
    pump_until(cx, Duration::from_secs(5), &|a, cx| {
        a.task_pane.read(cx).update_notice_version.as_deref() == Some("9.9.0")
    })?;

    let _gen1 = backend.realtime_gen.fetch_add(1, Ordering::AcqRel) + 1;
    app.update(cx, |a, cx| {
        a.handle_backend_msg(BackendMsg::ConnectionGenerationChanged, &session_slot, cx);
    });
    if app
        .read(cx)
        .task_pane
        .read(cx)
        .update_notice_version
        .is_some()
    {
        return Err(
            "reconnect generation change must clear stale sidebar update notice".to_string(),
        );
    }

    let (home_wide, home_narrow, home_landscape, project_wide, project_narrow) =
        app.update(cx, |a, cx| {
            a.show_sidebar = true;
            a.narrow_start_rail_expanded = false;
            let initial_sessions = vec![
                crate::task_pane::TaskSessionItem {
                    id: "s-active".into(),
                    title: "Active".into(),
                    status: "running".into(),
                    project_id: None,
                    updated_at: "2026-12-26T10:00:00Z".into(),
                    pinned_at: None,
                },
                crate::task_pane::TaskSessionItem {
                    id: "s-other".into(),
                    title: "Other".into(),
                    status: "idle".into(),
                    project_id: None,
                    updated_at: "2026-12-26T10:00:00Z".into(),
                    pinned_at: None,
                },
            ];
            a.task_pane.update(cx, |pane, cx| {
                pane.sync_sessions(initial_sessions.clone(), Some("s-active".into()));
                let mut updated = initial_sessions;
                updated[1].updated_at = "2026-12-26T10:05:00Z".into();
                pane.sync_sessions(updated.clone(), Some("s-active".into()));
                assert_eq!(pane.filter_capsule_counts().unread, 1);
                pane.set_conversation_filter(
                    crate::ui_components::nara::ConversationFilter::Unread,
                    cx,
                );
                assert_eq!(pane.filtered_entries().len(), 1);
                pane.sync_sessions(updated, Some("s-other".into()));
                assert_eq!(pane.filter_capsule_counts().unread, 0);
                pane.set_conversation_filter(
                    crate::ui_components::nara::ConversationFilter::All,
                    cx,
                );
            });
            a.center_mode = crate::CenterMode::Home;
            let hw = a.workspace_rail_width_for_viewport(1440.0, 900.0);
            let hn = a.workspace_rail_width_for_viewport(900.0, 700.0);
            let hl = a.workspace_rail_width_for_viewport(1280.0, 420.0);
            a.center_mode = crate::CenterMode::Project;
            let pw = a.workspace_rail_width_for_viewport(1440.0, 900.0);
            let pn = a.workspace_rail_width_for_viewport(900.0, 700.0);
            (hw, hn, hl, pw, pn)
        });

    if home_wide != crate::theme::nara_layout::SIDEBAR_WIDE_PX
        || home_narrow != crate::theme::nara_layout::SIDEBAR_NARROW_PX
        || home_landscape != 0.0
        || project_wide != crate::theme::nara_layout::SIDEBAR_WIDE_PX
        || project_narrow != crate::theme::nara_layout::SIDEBAR_NARROW_PX
    {
        return Err(format!(
            "expected Nara rail widths (248, 216, 0, 248, 216), got ({home_wide}, {home_narrow}, {home_landscape}, {project_wide}, {project_narrow})"
        ));
    }

    verify_last_session_restart_journey(window, cx, &root, &fake_home, &base_url, token, &rt)?;

    drop(backend);
    server.shutdown();
    println!(
        "verify_mac_app_update_real_server_journey: PASSED (real af-desk-server + DeskApp launch auto-check, fail-closed, sequencing, sidebar->settings draft preservation, defer/cancel, notes fetch, rollback sync, reconnect clear, #2703 restart restore)"
    );
    Ok(())
}

fn build_journey_app(
    window: &mut Window,
    cx: &mut App,
    rt: &Arc<tokio::runtime::Runtime>,
    base_url: &str,
    token: &str,
    isolated_home: &Path,
) -> (gpui::Entity<DeskApp>, Arc<Mutex<Option<String>>>) {
    let (_ui_tx, ui_rx) = async_channel::unbounded();
    let backend = Arc::new(BackendController::new(rt.clone(), _ui_tx));
    let client =
        DeskClient::new(DeskConfig::new(base_url, token).expect("DeskConfig")).expect("DeskClient");
    *backend.client_slot.lock().expect("client_slot") = Some(client);
    let bench = Arc::new(Mutex::new(BenchTracker::new(None, None)));
    let args = Args::parse_from([
        "desk-gpui",
        "--home",
        isolated_home.to_str().expect("isolated_home utf8"),
    ]);
    let app = cx.new(|cx| {
        DeskApp::new(
            window,
            cx,
            &args,
            backend,
            bench,
            ui_rx,
            None,
            ConnectionMode::Local {
                is_standalone: false,
                identity: None,
            },
            None,
            None,
        )
    });
    let session_slot = Arc::new(Mutex::new(None::<String>));
    (app, session_slot)
}

fn make_desk_state(snapshot: desk_protocol::Snapshot, seq: u64) -> desk_protocol::DeskState {
    desk_protocol::DeskState {
        connection: desk_protocol::ConnectionState::Open,
        last_seq: seq,
        resync_count: 0,
        last_error: None,
        snapshot: Some(snapshot),
        inbox: Vec::new(),
    }
}

fn create_project_via_http(
    base_url: &str,
    token: &str,
    name: &str,
    path: &Path,
) -> Result<String, String> {
    let addr = base_url
        .strip_prefix("http://")
        .ok_or_else(|| format!("unexpected base_url scheme: {base_url}"))?
        .trim_end_matches('/');
    let body = serde_json::json!({
        "name": name,
        "path": path.to_str().ok_or_else(|| "project path utf8".to_string())?,
    })
    .to_string();
    let mut stream = TcpStream::connect(addr).map_err(|e| format!("connect {addr}: {e}"))?;
    let req = format!(
        "POST /api/projects HTTP/1.1\r\nHost: {addr}\r\nAuthorization: Bearer {token}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    stream
        .write_all(req.as_bytes())
        .map_err(|e| format!("write POST /api/projects: {e}"))?;
    let mut raw = String::new();
    stream
        .read_to_string(&mut raw)
        .map_err(|e| format!("read POST /api/projects: {e}"))?;
    let (head, resp_body) = raw
        .split_once("\r\n\r\n")
        .ok_or_else(|| format!("malformed HTTP response: {raw}"))?;
    let status_line = head.lines().next().unwrap_or_default();
    if !status_line.contains(" 200 ") && !status_line.contains(" 201 ") {
        return Err(format!(
            "POST /api/projects failed ({status_line}): {resp_body}"
        ));
    }
    let parsed: Value = serde_json::from_str(resp_body)
        .map_err(|e| format!("parse POST /api/projects json: {e}: {resp_body}"))?;
    parsed["project"]["id"]
        .as_str()
        .map(str::to_string)
        .ok_or_else(|| format!("missing project.id in response: {parsed}"))
}

fn verify_last_session_restart_journey(
    window: &mut Window,
    cx: &mut App,
    root: &Path,
    fake_home: &Path,
    base_url: &str,
    token: &str,
    rt: &Arc<tokio::runtime::Runtime>,
) -> Result<(), String> {
    let client =
        DeskClient::new(DeskConfig::new(base_url, token).expect("DeskConfig")).expect("DeskClient");
    let proj_active_dir = root.join("proj-active");
    let proj_arch_dir = root.join("proj-archived");
    std::fs::create_dir_all(&proj_active_dir).map_err(|e| format!("proj_active_dir: {e}"))?;
    std::fs::create_dir_all(&proj_arch_dir).map_err(|e| format!("proj_arch_dir: {e}"))?;
    let proj_active_id =
        create_project_via_http(base_url, token, "Restore Active", &proj_active_dir)?;
    let proj_arch_id =
        create_project_via_http(base_url, token, "Restore Archived", &proj_arch_dir)?;

    let (orch_sid, sid_active, sid_standalone, sid_in_arch_proj, base_snap) =
        rt.block_on(async {
            let orch_sid = client
                .ensure_orchestrator()
                .await
                .map_err(|e| format!("ensure_orchestrator: {e}"))?
                .ok_or_else(|| "ensure_orchestrator returned None".to_string())?;

            let start_one = |project_id: Option<String>, title: &str| {
                let c = client.clone();
                let t = title.to_string();
                async move {
                    match c
                        .start_session(&desk_protocol::StartSessionRequest {
                            project_id,
                            provider: Some("claude".into()),
                            title: Some(t),
                            create_worktree: Some(false),
                            ..Default::default()
                        })
                        .await
                        .map_err(|e| format!("start_session: {e}"))?
                    {
                        desk_protocol::StartSessionOutcome::Started { session_id, .. } => {
                            Ok(session_id)
                        }
                        other => Err(format!("expected Started outcome, got {other:?}")),
                    }
                }
            };

            let sid_active =
                start_one(Some(proj_active_id.clone()), "restore-target-active").await?;
            let sid_standalone = start_one(None, "restore-target-standalone").await?;
            let sid_in_arch_proj =
                start_one(Some(proj_arch_id.clone()), "restore-target-archived-proj").await?;
            let snap = client
                .get_snapshot()
                .await
                .map_err(|e| format!("get_snapshot: {e}"))?;
            Ok::<_, String>((orch_sid, sid_active, sid_standalone, sid_in_arch_proj, snap))
        })?;

    let state_home = fake_home.join("restore-state");
    let persisted_file = state_home.join("last-active-session.json");

    let (app1, slot1) = build_journey_app(window, cx, rt, base_url, token, &state_home);
    app1.update(cx, |a, cx| {
        a.apply_desk_state(make_desk_state(base_snap.clone(), 1), None, &slot1, cx);
        a.select_session(sid_active.clone(), cx);
    });
    if crate::load_last_active_session(&persisted_file).as_deref() != Some(sid_active.as_str()) {
        return Err(format!(
            "expected persisted session {sid_active} at {}, got {:?}",
            persisted_file.display(),
            crate::load_last_active_session(&persisted_file)
        ));
    }

    let (app2, slot2) = build_journey_app(window, cx, rt, base_url, token, &state_home);
    app2.update(cx, |a, cx| {
        a.apply_desk_state(make_desk_state(base_snap.clone(), 1), None, &slot2, cx);
    });
    {
        let a2 = app2.read(cx);
        if a2.active_session_id.as_deref() != Some(sid_active.as_str())
            || a2.active_project_id.as_deref() != Some(proj_active_id.as_str())
            || a2.center_mode != crate::CenterMode::Project
        {
            return Err(format!(
                "restart did not restore project session: sid={:?} pid={:?} mode={:?}",
                a2.active_session_id, a2.active_project_id, a2.center_mode
            ));
        }
    }
    app2.update(cx, |a, cx| {
        a.apply_desk_state(make_desk_state(base_snap.clone(), 2), None, &slot2, cx);
        a.apply_desk_state(make_desk_state(base_snap.clone(), 3), None, &slot2, cx);
    });
    {
        let a2 = app2.read(cx);
        if a2.active_session_id.as_deref() != Some(sid_active.as_str())
            || a2.center_mode != crate::CenterMode::Project
        {
            return Err(format!(
                "subsequent apply_desk_state overwrote restored project session: sid={:?} mode={:?}",
                a2.active_session_id, a2.center_mode
            ));
        }
    }

    app2.update(cx, |a, cx| {
        a.select_session(sid_standalone.clone(), cx);
    });
    if crate::load_last_active_session(&persisted_file).as_deref() != Some(sid_standalone.as_str())
    {
        return Err("selecting standalone session did not persist it".to_string());
    }
    let (app3, slot3) = build_journey_app(window, cx, rt, base_url, token, &state_home);
    app3.update(cx, |a, cx| {
        a.apply_desk_state(make_desk_state(base_snap.clone(), 1), None, &slot3, cx);
        a.apply_desk_state(make_desk_state(base_snap.clone(), 2), None, &slot3, cx);
    });
    {
        let a3 = app3.read(cx);
        if a3.active_session_id.as_deref() != Some(sid_standalone.as_str()) {
            return Err(format!(
                "standalone restored session snapped back: expected {sid_standalone}, got {:?} (orch={orch_sid})",
                a3.active_session_id
            ));
        }
    }

    let mut archived_proj_snap = base_snap.clone();
    for proj in &mut archived_proj_snap.projects {
        if proj.id == proj_arch_id {
            proj.archived_at = Some("2026-12-26T09:00:00Z".to_string());
        }
    }
    crate::save_last_active_session_atomic(&persisted_file, Some(&sid_in_arch_proj))
        .map_err(|e| format!("seed archived-project session: {e}"))?;
    let (app4, slot4) = build_journey_app(window, cx, rt, base_url, token, &state_home);
    app4.update(cx, |a, cx| {
        a.apply_desk_state(make_desk_state(archived_proj_snap, 1), None, &slot4, cx);
    });
    {
        let a4 = app4.read(cx);
        if a4.active_session_id.as_deref() == Some(sid_in_arch_proj.as_str())
            || a4.center_mode != crate::CenterMode::Home
        {
            return Err(format!(
                "restart restored session from archived project: sid={:?} mode={:?}",
                a4.active_session_id, a4.center_mode
            ));
        }
        if persisted_file.exists() {
            return Err("stale persisted session for archived project was not cleared".to_string());
        }
    }

    rt.block_on(client.archive_session(&sid_active, false))
        .map_err(|e| format!("archive_session: {e}"))?;
    let post_archive_snap = rt
        .block_on(client.get_snapshot())
        .map_err(|e| format!("get_snapshot after archive: {e}"))?;
    crate::save_last_active_session_atomic(&persisted_file, Some(&sid_active))
        .map_err(|e| format!("seed archived session: {e}"))?;
    let (app5, slot5) = build_journey_app(window, cx, rt, base_url, token, &state_home);
    app5.update(cx, |a, cx| {
        a.apply_desk_state(make_desk_state(post_archive_snap, 1), None, &slot5, cx);
    });
    {
        let a5 = app5.read(cx);
        if a5.active_session_id.as_deref() == Some(sid_active.as_str())
            || a5.center_mode != crate::CenterMode::Home
        {
            return Err(format!(
                "restart restored archived session: sid={:?} mode={:?}",
                a5.active_session_id, a5.center_mode
            ));
        }
        if persisted_file.exists() {
            return Err("stale persisted archived session was not cleared".to_string());
        }
    }

    let mut archived_in_snap = base_snap.clone();
    for s in &mut archived_in_snap.sessions {
        if s.id == sid_active {
            s.archived_at = Some("2026-12-26T09:30:00Z".to_string());
        }
    }
    crate::save_last_active_session_atomic(&persisted_file, Some(&sid_standalone))
        .map_err(|e| format!("seed valid session before archived select: {e}"))?;
    let (app6, slot6) = build_journey_app(window, cx, rt, base_url, token, &state_home);
    app6.update(cx, |a, cx| {
        a.apply_desk_state(make_desk_state(archived_in_snap, 1), None, &slot6, cx);
        a.select_session(sid_active.clone(), cx);
    });
    if crate::load_last_active_session(&persisted_file).as_deref() != Some(sid_standalone.as_str())
    {
        return Err(format!(
            "selecting archived session overwrote persisted session: got {:?}",
            crate::load_last_active_session(&persisted_file)
        ));
    }
    if app6.read(cx).preserved_session_id.is_some() {
        return Err("selecting archived session must not set preserved_session_id".to_string());
    }

    Ok(())
}

struct JourneyRoot;

impl Render for JourneyRoot {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        canvas(
            move |_, window, cx| {
                let outcome = catch_unwind(AssertUnwindSafe(|| {
                    verify_mac_app_update_real_server_journey(window, cx)
                }));
                match outcome {
                    Ok(Ok(())) => std::process::exit(0),
                    Ok(Err(err)) => {
                        eprintln!("FAIL: {err}");
                        std::process::exit(1);
                    }
                    Err(_) => {
                        eprintln!(
                            "FAIL: unexpected panic during mac_app_update_real_server_journey"
                        );
                        std::process::exit(1);
                    }
                }
            },
            |_, _, _, _| {},
        )
        .size_full()
    }
}

pub fn run() {
    Application::new().run(move |cx: &mut App| {
        let win_bounds = Bounds::new(point(px(0.0), px(0.0)), size(px(1280.0), px(800.0)));
        if let Err(err) = cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(win_bounds)),
                show: false,
                focus: false,
                ..Default::default()
            },
            |_, cx| cx.new(|_| JourneyRoot),
        ) {
            eprintln!("FAIL: failed to open hidden journey window: {err}");
            std::process::exit(1);
        }
    });
}
