#![forbid(unsafe_code)]

#[path = "../src/main.rs"]
mod desk_app_bin;

pub(crate) use desk_app_bin::{
    ConfirmedSessionModelPatch, EmptyProjectSessionFallback, PendingDeleteConfirm, ProjectOverview,
    ProjectSelectionTarget, ProjectTaskItem, SessionModelMeta, add_account_modal, add_bot_modal,
    add_project_modal, agent_config_pane, apply_session_model_patch_confirmed,
    apply_session_model_patch_failed, automations_pane, backend, banners, bench, bot_avatars,
    bot_genui_skills_view, bot_import_views, bots_pane, build_delete_confirm_copy,
    build_sidebar_project_items, channels_ops_view, cli, composer, connect_wizard_modal,
    connections_pane, diff_pane, evidence_decision_card, factory_incidents_pane, failover_toast,
    features, genui_view, global_search_modal, health_studio, home_start_fresh_button_label, icons,
    ime, inbox_pane, is_active_turn_status, mcp_install_modal, mcp_marketplace_pane, media_preview,
    mobile_pairing_view, model_picker, new_session_modal, next_session_for_project,
    normalize_session_provider_id, provider_accounts_view, remote_attach, reports_pane,
    resolve_active_session_selection, resolve_empty_project_session_fallback,
    resolve_project_selection_target, resolve_session_model_patch, routine_modal, schedule_pane,
    selectable_text, server_host, settings_pane, setup_view,
    should_enter_workspace_empty_on_project_remove, studios_think_pane, surface_state, task_pane,
    theme, thread_pane, ui_components, workbench_git_pane, working_card, workspace_empty_subtitle,
};

use std::collections::{BTreeMap, HashMap};
use std::io::{BufRead, BufReader};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use desk_protocol::{
    AfStartRefusalDiagnostic, AfStartRunOutcome, AfStartRunRequest, DeskClient, DeskConfig,
    HostMode, ProviderCapabilitiesDto, ProviderDescriptorDto, ProviderRegistry,
};
use gpui::{
    AnyWindowHandle, App, AppContext, Application, Bounds, Keystroke, WindowBounds, WindowOptions,
    point, px, size,
};
use serde_json::Value;

use desk_app_bin::backend::{BackendController, BackendMsg, ConnectionMode};
use desk_app_bin::bench::BenchTracker;
use desk_app_bin::bots_pane::LayoutProbe;
use desk_app_bin::cli::Args;
use desk_app_bin::features::workflows::af_start_modal::AfStartClickProbe;
use desk_app_bin::features::workflows::af_workflow_codec::StartRefusalActionKind;
use desk_app_bin::icons::DeskAssets;
use desk_app_bin::{CenterMode, DeskApp, ProjectTab, build_app_keybindings};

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
    if candidate.is_file() {
        return candidate;
    }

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

fn write_synthetic_af_cli(
    bin_dir: &Path,
    data_dir: &Path,
    repo_dir: &Path,
    start_marker: &Path,
) -> PathBuf {
    std::fs::create_dir_all(bin_dir).expect("create bin_dir");
    let af_bin = bin_dir.join("af");
    let claude_bin = bin_dir.join("claude");
    let data_dir_str = data_dir.display().to_string();
    let repo_dir_str = repo_dir.display().to_string();
    let start_marker_str = start_marker.display().to_string();
    let script = format!(
        r#"#!/bin/sh
if [ "$1" = "state-root" ]; then
  printf '{{"resolved":"{data_dir_str}"}}\n'
  exit 0
fi
if [ "$1" = "host" ] && [ "$2" = "id" ]; then
  printf '0190a1b2-c3d4-7e5f-8a9b-0000000000aa\n'
  exit 0
fi
if [ "$1" = "project" ] && [ "$2" = "add" ]; then
  sqlite3 "{data_dir_str}/projection.db" "CREATE TABLE IF NOT EXISTS projects (id TEXT PRIMARY KEY, path TEXT NOT NULL, kit_json TEXT); INSERT OR REPLACE INTO projects (id, path, kit_json) VALUES ('proj-nav-1', '{repo_dir_str}', NULL);"
  printf '{{"project":{{"id":"proj-nav-1","path":"{repo_dir_str}"}},"added":true,"kit":{{"action":"unchanged","version":"2.0.0","capabilities":[]}}}}\n'
  exit 0
fi
if [ "$1" = "install" ]; then
  printf 'af: kit_upgrade_blocked: non-start install route\n' >&2
  exit 78
fi
if [ "$1" = "start" ]; then
  printf '%s\n' "$*" > "{start_marker_str}"
  case "$*" in
    *case-composition-invalid*)
      printf '{{"refused":"composition_invalid","message":"missing deliverable","errors":[{{"code":"missing_deliverable","stage":"implement","message":"missing deliverable"}}]}}\n'
      printf 'af: composition_invalid: missing deliverable\n' >&2
      exit 2
      ;;
    *case-kit-too-old*)
      printf 'af: kit_too_old: kit v1 is too old\n' >&2
      exit 78
      ;;
    *case-secret-shaped*)
      printf '{{"refused":"secret_shaped","message":"secret detected"}}\n'
      printf 'af: secret_shaped: secret detected\n' >&2
      exit 2
      ;;
    *case-other-exit-78*)
      printf 'af: some_other_failure: relay offline\n' >&2
      exit 78
      ;;
    *case-other-exit-2*)
      printf 'af: missing_spec: spec path required\n' >&2
      exit 2
      ;;
    *)
      printf '{{"refused":"kit_upgrade_blocked","message":"project has 1 unfinished run(s) running an older kit (run-legacy-1)"}}\n'
      printf 'af: kit_upgrade_blocked: project has 1 unfinished run(s) running an older kit (run-legacy-1)\n' >&2
      exit 78
      ;;
  esac
fi
if [ "$1" = "board" ]; then
  printf '{{"projects":[]}}\n'
  exit 0
fi
exit 0
"#,
    );
    std::fs::write(&af_bin, script).expect("write synthetic af script");
    std::fs::set_permissions(&af_bin, std::fs::Permissions::from_mode(0o755)).expect("chmod af");
    std::fs::write(&claude_bin, "#!/bin/sh\nexit 0\n").expect("write synthetic claude");
    std::fs::set_permissions(&claude_bin, std::fs::Permissions::from_mode(0o755))
        .expect("chmod claude");
    std::fs::write(
        data_dir.join("tools.lock.json"),
        serde_json::json!({
            "schema": 1,
            "af": { "path": af_bin.display().to_string() },
            "providers": {
                "claude": { "path": claude_bin.display().to_string() }
            }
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
    (url, ChildGuard(Some(child)))
}

fn seed_project_and_verify_server_refusal(
    rt: &tokio::runtime::Runtime,
    base_url: &str,
    token: &str,
    repo_dir: &Path,
) -> DeskClient {
    rt.block_on(async {
        let health = DeskClient::probe_health(base_url)
            .await
            .expect("probe_health");
        assert!(health.ok, "af-desk-server health not ok: {health:?}");

        let client = DeskClient::new(DeskConfig::new(base_url, token).expect("DeskConfig"))
            .expect("DeskClient");
        let repo_str = repo_dir.to_str().expect("repo_dir utf8");
        client
            .add_project_by_path_detailed(repo_str)
            .await
            .expect("register project via /api/af/project-add");

        let start_req = |task: &str| AfStartRunRequest {
            project: "proj-nav-1".to_string(),
            title: "preflight refusal check".to_string(),
            provider: "claude".to_string(),
            task: task.to_string(),
            composition: Some("core-stage1".to_string()),
            model: None,
            effort: None,
            managed: None,
            allow_dirty: None,
            reuse_existing_worktree: None,
            no_approval: None,
        };

        let install_res = client
            .install_project_kit("proj-nav-1")
            .await
            .expect("non-start /api/af/install must remain HTTP 200");
        assert_eq!(install_res.code, 78);

        let comp_invalid = client
            .start_af_run(&start_req("case-composition-invalid"))
            .await
            .expect("composition_invalid outcome");
        assert!(
            matches!(
                comp_invalid,
                AfStartRunOutcome::Refused {
                    status: 422,
                    diagnostic: AfStartRefusalDiagnostic::CompositionInvalid { exit_code: 2, .. },
                    ..
                }
            ),
            "expected 422 CompositionInvalid, got {comp_invalid:?}"
        );

        let kit_too_old = client
            .start_af_run(&start_req("case-kit-too-old"))
            .await
            .expect("kit_too_old outcome");
        assert!(
            matches!(
                kit_too_old,
                AfStartRunOutcome::Refused {
                    status: 409,
                    diagnostic: AfStartRefusalDiagnostic::KitTooOld { exit_code: 78, .. },
                    ..
                }
            ),
            "expected 409 KitTooOld, got {kit_too_old:?}"
        );

        let secret_shaped = client
            .start_af_run(&start_req("case-secret-shaped"))
            .await
            .expect("secret_shaped outcome must remain 200 envelope");
        assert!(
            matches!(
                secret_shaped,
                AfStartRunOutcome::Started(ref op)
                    if op.code == 2 && op.stdout.contains("\"secret_shaped\"")
            ),
            "expected 200 Started(op) for secret_shaped, got {secret_shaped:?}"
        );

        let other_78 = client
            .start_af_run(&start_req("case-other-exit-78"))
            .await
            .expect("other exit 78 must remain 200 envelope");
        assert!(
            matches!(
                other_78,
                AfStartRunOutcome::Started(ref op)
                    if op.code == 78 && op.stderr.contains("some_other_failure")
            ),
            "expected 200 Started(op) for non-matching exit 78, got {other_78:?}"
        );

        let other_2 = client
            .start_af_run(&start_req("case-other-exit-2"))
            .await
            .expect("other exit 2 must remain 200 envelope");
        assert!(
            matches!(
                other_2,
                AfStartRunOutcome::Started(ref op)
                    if op.code == 2 && op.stderr.contains("missing_spec")
            ),
            "expected 200 Started(op) for non-matching exit 2, got {other_2:?}"
        );

        let direct = client
            .start_af_run(&start_req("verify 409 kit_upgrade_blocked"))
            .await
            .expect("start_af_run refusal outcome");
        assert!(
            matches!(
                direct,
                AfStartRunOutcome::Refused {
                    status: 409,
                    diagnostic: AfStartRefusalDiagnostic::KitUpgradeBlocked { exit_code: 78, .. },
                    ..
                }
            ),
            "expected 409 KitUpgradeBlocked from real af-desk-server, got {direct:?}"
        );
        client
    })
}

fn trigger_rendered_click(
    win: AnyWindowHandle,
    layout_probe: &LayoutProbe,
    click_probe: &AfStartClickProbe,
    element_id: &'static str,
    cx: &mut App,
) {
    let bounds = *layout_probe
        .lock()
        .expect("layout probe")
        .get(element_id)
        .unwrap_or_else(|| panic!("{element_id} bounds not captured during render"));
    assert!(
        f32::from(bounds.size.width) > 0.0
            && f32::from(bounds.size.height) > 0.0
            && f32::from(bounds.right()) <= 1280.0
            && f32::from(bounds.bottom()) <= 800.0,
        "invalid bounds for {element_id}: {bounds:?}"
    );
    let handler = click_probe
        .lock()
        .expect("click probe")
        .get(element_id)
        .cloned()
        .unwrap_or_else(|| panic!("{element_id} on_click handler not captured during render"));
    win.update(cx, |_, window, cx| {
        handler(window, cx);
    })
    .unwrap_or_else(|err| panic!("invoke on_click handler for {element_id}: {err:?}"));
}

fn sample_claude_registry() -> ProviderRegistry {
    ProviderRegistry::new(vec![ProviderDescriptorDto {
        id: "claude".to_string(),
        display_name: "Claude".to_string(),
        aliases: Vec::new(),
        enabled: true,
        setup_label: "Claude".to_string(),
        setup_subtitle: String::new(),
        login_command: None,
        login_deferred_to_session: false,
        manual_refresh_only: false,
        model_refresh: desk_protocol::ModelRefreshDto::Background,
        capabilities: ProviderCapabilitiesDto {
            reasoning_effort: true,
            routing_tools: false,
            auto_fallback: true,
            af_coding_delegation: true,
            read_only: true,
        },
        cli_sync_supported: false,
        cli_sync_path: None,
        config_root: None,
    }])
}

fn main() {
    let _main_fn: fn() -> anyhow::Result<()> = desk_app_bin::main;
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let root = std::env::temp_dir().join(format!(
        "af-start-nav-journey-{}-{nanos}",
        std::process::id()
    ));
    let data_dir = root.join("data");
    let fake_host_home = root.join("fake-host-home");
    let repo_dir = root.join("repo");
    let bin_dir = root.join("bin");
    let start_marker = root.join("af-start-called.txt");
    std::fs::create_dir_all(&data_dir).expect("create data_dir");
    std::fs::create_dir_all(&fake_host_home).expect("create fake_host_home");
    std::fs::create_dir_all(&repo_dir).expect("create repo_dir");

    let tmp_guard = Arc::new(Mutex::new(Some(TempDirGuard(root.clone()))));
    let af_bin = write_synthetic_af_cli(&bin_dir, &data_dir, &repo_dir, &start_marker);
    let token = "af-start-nav-real-server-token-0123456789abcdef";
    let (base_url, server_guard) =
        start_isolated_desk_server(&root, &data_dir, &fake_host_home, &af_bin, token);
    let server_guard = Arc::new(Mutex::new(Some(server_guard)));
    let panic_server_guard = Arc::clone(&server_guard);
    let panic_tmp_guard = Arc::clone(&tmp_guard);
    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        if let Ok(mut guard) = panic_server_guard.lock() {
            drop(guard.take());
        }
        if let Ok(mut guard) = panic_tmp_guard.lock() {
            drop(guard.take());
        }
        default_hook(info);
        std::process::exit(1);
    }));

    let runtime = Arc::new(tokio::runtime::Runtime::new().expect("tokio runtime"));
    let client = seed_project_and_verify_server_refusal(&runtime, &base_url, token, &repo_dir);
    let _ = std::fs::remove_file(&start_marker);

    let (ui_tx, ui_rx) = async_channel::unbounded();
    let backend = Arc::new(BackendController::new(Arc::clone(&runtime), ui_tx.clone()));
    backend.connect_client(client);
    let bench = Arc::new(Mutex::new(BenchTracker::start_from(
        Instant::now(),
        None,
        None,
    )));
    let args = <Args as clap::Parser>::parse_from(["desk-gpui"]);

    Application::new()
        .with_assets(DeskAssets)
        .run(move |cx: &mut App| {
            cx.bind_keys(build_app_keybindings());
            let bounds = Bounds::new(point(px(0.0), px(0.0)), size(px(1280.0), px(800.0)));
            let probe: LayoutProbe = Arc::new(Mutex::new(BTreeMap::new()));
            let click_probe: AfStartClickProbe = Arc::new(Mutex::new(HashMap::new()));
            let backend_win = Arc::clone(&backend);
            let bench_win = Arc::clone(&bench);
            let args_win = args.clone();
            let ui_rx_win = ui_rx.clone();
            let probe_win = Arc::clone(&probe);
            let click_probe_win = Arc::clone(&click_probe);

            let app_entity_slot = Arc::new(Mutex::new(None));
            let app_slot_init = Arc::clone(&app_entity_slot);

            let win = cx
                .open_window(
                    WindowOptions {
                        window_bounds: Some(WindowBounds::Windowed(bounds)),
                        show: false,
                        focus: false,
                        ..Default::default()
                    },
                    move |window, cx| {
                        let entity = cx.new(|cx| {
                            let app = DeskApp::new(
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
                            );
                            app.af_start_modal.update(cx, |modal, _| {
                                modal.layout_probe = Some(probe_win);
                                modal.click_probe = Some(click_probe_win);
                            });
                            app
                        });
                        *app_slot_init.lock().expect("app_slot") = Some(entity.clone());
                        entity
                    },
                )
                .expect("open hidden DeskApp window");

            let app_entity = app_entity_slot
                .lock()
                .expect("app_slot")
                .take()
                .expect("DeskApp entity");
            let server_guard_exit = Arc::clone(&server_guard);
            let tmp_guard_exit = Arc::clone(&tmp_guard);
            let marker_path = start_marker.clone();
            let ui_tx_flow = ui_tx.clone();

            cx.spawn(async move |cx| {
                let any_win: AnyWindowHandle = win.into();

                let hydrate_deadline = Instant::now();
                loop {
                    let has_proj = app_entity
                        .read_with(cx, |app, _| app.has_project("proj-nav-1"))
                        .expect("read projects");
                    if has_proj {
                        break;
                    }
                    assert!(
                        hydrate_deadline.elapsed() < Duration::from_secs(10),
                        "DeskApp did not hydrate proj-nav-1 from isolated af-desk-server within 10s"
                    );
                    cx.background_executor().timer(Duration::from_millis(20)).await;
                }

                let _ = ui_tx_flow.try_send(BackendMsg::SelectProject("proj-nav-1".to_string()));
                let select_deadline = Instant::now();
                loop {
                    let ready = app_entity
                        .read_with(cx, |app, _| {
                            app.center_mode == CenterMode::Project
                                && app.project_tab == ProjectTab::Chat
                                && app.active_project_id.as_deref() == Some("proj-nav-1")
                        })
                        .expect("read selected project");
                    if ready {
                        break;
                    }
                    assert!(
                        select_deadline.elapsed() < Duration::from_secs(5),
                        "SelectProject did not switch DeskApp to Project/Chat"
                    );
                    cx.background_executor().timer(Duration::from_millis(15)).await;
                }

                let _ = ui_tx_flow.try_send(BackendMsg::OpenAfStartModal {
                    project_id: "proj-nav-1".to_string(),
                });
                let open1_deadline = Instant::now();
                loop {
                    let open = app_entity
                        .read_with(cx, |app, _| app.show_af_start_modal)
                        .expect("read modal open 1");
                    if open {
                        break;
                    }
                    assert!(open1_deadline.elapsed() < Duration::from_secs(5));
                    cx.background_executor().timer(Duration::from_millis(15)).await;
                }

                probe.lock().expect("probe").clear();
                click_probe.lock().expect("click probe").clear();
                any_win
                    .update(cx, |_, window, cx| {
                        window.draw(cx).clear();
                    })
                    .expect("draw open modal 1");
                cx.update(|cx| {
                    trigger_rendered_click(
                        any_win,
                        &probe,
                        &click_probe,
                        "af-start-cancel",
                        cx,
                    );
                })
                .expect("click af-start-cancel");

                let close1_deadline = Instant::now();
                loop {
                    let closed = app_entity
                        .read_with(cx, |app, _| !app.show_af_start_modal)
                        .expect("read modal close 1");
                    if closed {
                        break;
                    }
                    assert!(
                        close1_deadline.elapsed() < Duration::from_secs(5),
                        "clicking af-start-cancel did not close modal"
                    );
                    cx.background_executor().timer(Duration::from_millis(15)).await;
                }
                app_entity
                    .read_with(cx, |app, _| {
                        assert!(!app.show_af_start_modal);
                        assert_eq!(app.center_mode, CenterMode::Project);
                        assert_eq!(app.project_tab, ProjectTab::Chat);
                    })
                    .expect("verify cancel preserves Chat tab");

                let _ = ui_tx_flow.try_send(BackendMsg::OpenAfStartModal {
                    project_id: "proj-nav-1".to_string(),
                });
                let open2_deadline = Instant::now();
                loop {
                    let open = app_entity
                        .read_with(cx, |app, _| app.show_af_start_modal)
                        .expect("read modal open 2");
                    if open {
                        break;
                    }
                    assert!(open2_deadline.elapsed() < Duration::from_secs(5));
                    cx.background_executor().timer(Duration::from_millis(15)).await;
                }

                app_entity
                    .update(cx, |app, cx| {
                        app.af_start_modal.update(cx, |modal, cx| {
                            if modal.state.default_provider.trim().is_empty() {
                                modal.state.set_registry(sample_claude_registry());
                                modal.state.default_provider = "claude".to_string();
                            }
                            modal
                                .state
                                .title_composer
                                .replace_text_in_range(None, "실서버 거절 전환 검증");
                            cx.notify();
                        });
                    })
                    .expect("populate AfStartTaskModal title");

                probe.lock().expect("probe").clear();
                click_probe.lock().expect("click probe").clear();
                any_win
                    .update(cx, |_, window, cx| {
                        window.draw(cx).clear();
                    })
                    .expect("draw open modal 2");
                cx.update(|cx| {
                    trigger_rendered_click(
                        any_win,
                        &probe,
                        &click_probe,
                        "af-start-submit",
                        cx,
                    );
                })
                .expect("click af-start-submit");

                let refusal_deadline = Instant::now();
                loop {
                    let got_refusal = app_entity
                        .read_with(cx, |app, cx| {
                            let st = &app.af_start_modal.read(cx).state;
                            !st.submitting && st.refusal_banner.is_some()
                        })
                        .expect("read refusal banner");
                    if got_refusal {
                        break;
                    }
                    assert!(
                        refusal_deadline.elapsed() < Duration::from_secs(10),
                        "real af-desk-server did not return refusal banner within 10s"
                    );
                    cx.background_executor().timer(Duration::from_millis(20)).await;
                }

                assert!(
                    marker_path.is_file(),
                    "synthetic af start was not actually invoked by af-desk-server"
                );
                app_entity
                    .read_with(cx, |app, cx| {
                        assert!(
                            app.show_af_start_modal,
                            "modal must stay open when 409 KitUpgradeBlocked is returned"
                        );
                        assert_eq!(
                            app.project_tab,
                            ProjectTab::Chat,
                            "before clicking refusal CTA, active tab must still be Chat"
                        );
                        let banner = app
                            .af_start_modal
                            .read(cx)
                            .state
                            .refusal_banner
                            .as_ref()
                            .expect("refusal banner present");
                        assert_eq!(banner.action_kind, StartRefusalActionKind::OpenTasksPr);
                        assert_eq!(banner.action_label_ko, Some("작업 · PR 보기"));
                    })
                    .expect("assert pre-click refusal state");

                probe.lock().expect("probe").clear();
                click_probe.lock().expect("click probe").clear();
                any_win
                    .update(cx, |_, window, cx| {
                        window.draw(cx).clear();
                    })
                    .expect("draw refusal banner with CTA");
                cx.update(|cx| {
                    trigger_rendered_click(
                        any_win,
                        &probe,
                        &click_probe,
                        "af-start-refusal-action",
                        cx,
                    );
                })
                .expect("click real GPUI #af-start-refusal-action button");

                let nav_deadline = Instant::now();
                loop {
                    let closed = app_entity
                        .read_with(cx, |app, _| !app.show_af_start_modal)
                        .expect("read modal close after CTA click");
                    if closed {
                        break;
                    }
                    assert!(
                        nav_deadline.elapsed() < Duration::from_secs(5),
                        "clicking #af-start-refusal-action did not close AfStartTaskModal"
                    );
                    cx.background_executor().timer(Duration::from_millis(15)).await;
                }

                any_win
                    .update(cx, |_, window, cx| {
                        window.draw(cx).clear();
                    })
                    .expect("draw TasksPr tab after refusal CTA");
                app_entity
                    .read_with(cx, |app, _| {
                        assert!(!app.show_af_start_modal);
                        assert_eq!(app.center_mode, CenterMode::Project);
                        assert_eq!(
                            app.project_tab,
                            ProjectTab::TasksPr,
                            "clicking #af-start-refusal-action must switch active tab to TasksPr"
                        );
                        assert_eq!(app.active_project_id.as_deref(), Some("proj-nav-1"));
                    })
                    .expect("assert TasksPr tab after refusal CTA click");

                app_entity
                    .update(cx, |app, cx| {
                        app.project_tab = ProjectTab::Qa;
                        cx.notify();
                    })
                    .expect("switch to Qa tab before Escape test");
                let _ = ui_tx_flow.try_send(BackendMsg::OpenAfStartModal {
                    project_id: "proj-nav-1".to_string(),
                });
                let open3_deadline = Instant::now();
                loop {
                    let open = app_entity
                        .read_with(cx, |app, _| app.show_af_start_modal)
                        .expect("read modal open 3");
                    if open {
                        break;
                    }
                    assert!(open3_deadline.elapsed() < Duration::from_secs(5));
                    cx.background_executor().timer(Duration::from_millis(15)).await;
                }
                any_win
                    .update(cx, |_, window, cx| {
                        window.draw(cx).clear();
                        app_entity.read(cx).af_start_modal.read(cx).focus(window);
                        window.dispatch_keystroke(
                            Keystroke::parse("escape").expect("parse escape"),
                            cx,
                        );
                    })
                    .expect("dispatch Escape on AfStartTaskModal");

                let esc_deadline = Instant::now();
                loop {
                    let closed = app_entity
                        .read_with(cx, |app, _| !app.show_af_start_modal)
                        .expect("read modal close after Escape");
                    if closed {
                        break;
                    }
                    assert!(
                        esc_deadline.elapsed() < Duration::from_secs(5),
                        "Escape did not close AfStartTaskModal"
                    );
                    cx.background_executor().timer(Duration::from_millis(15)).await;
                }
                app_entity
                    .read_with(cx, |app, _| {
                        assert!(!app.show_af_start_modal);
                        assert_eq!(
                            app.project_tab,
                            ProjectTab::Qa,
                            "Escape close must preserve prior Qa tab"
                        );
                    })
                    .expect("verify Escape preserves prior Qa tab");

                backend.shutdown();
                if let Ok(mut guard) = server_guard_exit.lock() {
                    drop(guard.take());
                }
                if let Ok(mut guard) = tmp_guard_exit.lock() {
                    drop(guard.take());
                }
                println!(
                    "af_start_nav_real_server_journey: PASSED project=proj-nav-1 cta_clicked=true tasks_pr_active=true normal_close_preserved=true"
                );
                std::process::exit(0);
            })
            .detach();
        });
}
