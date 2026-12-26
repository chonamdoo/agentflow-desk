use std::io::{BufRead, BufReader};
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
    let mut args = Args::parse_from(["desk-gpui"]);
    args.home = Some(fake_home.clone());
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
        if !matches!(sp.app_update.phase(), MacAppUpdatePhase::Error { .. }) {
            return Err(format!(
                "real server without desktop feed must fail closed, got {:?}",
                sp.app_update.phase()
            ));
        }
        if a.task_pane.read(cx).update_notice_version.is_some() {
            return Err("sidebar notice must stay hidden for non-desktop source".to_string());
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
                },
                crate::task_pane::TaskSessionItem {
                    id: "s-other".into(),
                    title: "Other".into(),
                    status: "idle".into(),
                    project_id: None,
                    updated_at: "2026-12-26T10:00:00Z".into(),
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

    let repo_dir = root.join("nara-repo");
    std::fs::create_dir_all(&repo_dir).expect("create nara repo dir");
    let git_init = Command::new("git")
        .args(["init", "-q"])
        .arg(&repo_dir)
        .status()
        .expect("git init");
    assert!(git_init.success(), "git init failed");
    let curl_json = |path: &str, payload: &Value| -> Value {
        let out = Command::new("curl")
            .args(["--disable", "--noproxy", "*"])
            .arg("-fsS")
            .arg("-X")
            .arg("POST")
            .arg("-H")
            .arg(format!("Authorization: Bearer {token}"))
            .arg("-H")
            .arg("Content-Type: application/json")
            .arg("-d")
            .arg(payload.to_string())
            .arg(format!("{base_url}{path}"))
            .output()
            .expect("curl POST");
        assert!(
            out.status.success(),
            "POST {path} failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        serde_json::from_slice(&out.stdout).expect("parse JSON response")
    };
    let proj = curl_json(
        "/api/projects",
        &serde_json::json!({
            "name": "nara-restart",
            "path": repo_dir.display().to_string(),
        }),
    );
    let project_id = proj
        .get("projectId")
        .or_else(|| proj.get("project").and_then(|p| p.get("id")))
        .or_else(|| proj.get("id"))
        .and_then(Value::as_str)
        .expect("project id")
        .to_string();
    let create_sess = |title: &str| -> String {
        let created = curl_json(
            "/api/sessions",
            &serde_json::json!({
                "projectId": project_id,
                "role": "worker",
                "provider": "claude",
                "title": title,
                "purpose": title,
                "createWorktree": false,
            }),
        );
        created
            .get("sessionId")
            .or_else(|| created.get("session").and_then(|s| s.get("id")))
            .or_else(|| created.get("id"))
            .and_then(Value::as_str)
            .expect("session id")
            .to_string()
    };
    let session_a = create_sess("Session A");
    let session_b = create_sess("Session B");
    let last_file = fake_home.join("nara-last-session.txt");
    let client_snap = DeskClient::new(DeskConfig::new(&base_url, token).expect("DeskConfig"))
        .expect("DeskClient");
    let snapshot = rt
        .block_on(client_snap.get_snapshot())
        .expect("fetch real snapshot");
    let real_state = desk_protocol::DeskState {
        snapshot: Some(snapshot),
        connection: desk_protocol::ConnectionState::Open,
        ..Default::default()
    };
    app.update(cx, |a, cx| {
        a.apply_desk_state(real_state.clone(), &session_slot, cx);
        a.select_session(session_a.clone(), cx);
    });
    let persisted = std::fs::read_to_string(&last_file).expect("read nara-last-session");
    assert_eq!(persisted.trim(), session_a);

    let (ui_tx2, ui_rx2) = async_channel::unbounded();
    let backend2 = Arc::new(BackendController::new(rt.clone(), ui_tx2));
    let client2 = DeskClient::new(DeskConfig::new(&base_url, token).expect("DeskConfig"))
        .expect("DeskClient");
    *backend2.client_slot.lock().expect("client_slot2") = Some(client2);
    let bench2 = Arc::new(Mutex::new(BenchTracker::new(None, None)));
    let mut args2 = Args::parse_from(["desk-gpui"]);
    args2.home = Some(fake_home.clone());
    let app2 = cx.new(|cx| {
        DeskApp::new(
            window,
            cx,
            &args2,
            backend2.clone(),
            bench2,
            ui_rx2,
            None,
            ConnectionMode::Local {
                is_standalone: false,
                identity: None,
            },
            None,
            None,
        )
    });
    let slot2 = Arc::new(Mutex::new(None::<String>));
    app2.update(cx, |a2, cx| {
        a2.apply_desk_state(real_state.clone(), &slot2, cx);
        assert_eq!(a2.active_session_id.as_deref(), Some(session_a.as_str()));
        assert_eq!(a2.center_mode, crate::CenterMode::Project);
        a2.orchestrator_session_id = Some(session_b.clone());
        a2.apply_desk_state(real_state.clone(), &slot2, cx);
        assert_eq!(a2.active_session_id.as_deref(), Some(session_a.as_str()));
        assert_eq!(a2.center_mode, crate::CenterMode::Project);
    });
    assert_eq!(
        std::fs::read_to_string(&last_file)
            .expect("read persisted after tick 2")
            .trim(),
        session_a
    );
    drop(backend2);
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

    drop(backend);
    server.shutdown();
    println!(
        "verify_mac_app_update_real_server_journey: PASSED (real af-desk-server + DeskApp launch auto-check, fail-closed, sequencing, sidebar->settings draft preservation, defer/cancel, notes fetch, rollback sync, reconnect clear)"
    );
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
