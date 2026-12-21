use std::collections::BTreeMap;
use std::io::{BufRead, BufReader};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use desk_protocol::{
    AfStartRunOutcome, CapabilityId, CapabilityState, DeskClient, DeskConfig, HostMode,
    ProjectSettingsPatch, SessionContextUsageSummary, SetupCheck, SetupCheckState,
    SetupStatusResponse,
};
use gpui::{
    AnyWindowHandle, App, AppContext, Application, Bounds, Entity, Keystroke, WindowBounds,
    WindowOptions, point, px, size,
};
use serde_json::{Value, json};

use crate::backend::{BackendController, BackendMsg, ConnectionMode};
use crate::bench::BenchTracker;
use crate::bots_pane::LayoutProbe;
use crate::cli::Args;
use crate::features::workflows::af_start_modal::{
    AfStartClickProbe, AfStartModelSource, AfStartProviderChoice,
};
use crate::icons::DeskAssets;
use crate::model_picker::{
    EffortClampReason, ModelApplyScope, ModelAvailabilityStatus, ModelSelection,
    ModelSelectionSource,
};
use crate::settings_pane::SettingsTab;
use crate::setup_view::SetupAction;
use crate::{CenterMode, DeskApp, SettingsPage, build_app_keybindings};

const CLAUDE_OPUS: &str = "claude-opus-4-journey";
const CLAUDE_FAST: &str = "claude-fast-4-journey";
const CLAUDE_LONG: &str =
    "claude-ultra-long-model-identifier-for-narrow-window-keyboard-check-v2026";
const CODEX_MODEL: &str = "gpt-5-journey-codex";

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

fn write_synthetic_clis(
    bin_dir: &Path,
    data_dir: &Path,
    repo_a: &Path,
    repo_b: &Path,
    start_marker: &Path,
) -> PathBuf {
    std::fs::create_dir_all(bin_dir).expect("create bin_dir");
    let af_bin = bin_dir.join("af");
    let claude_bin = bin_dir.join("claude");
    let codex_bin = bin_dir.join("codex");
    let data_dir_str = data_dir.display().to_string();
    let repo_a_str = repo_a.display().to_string();
    let repo_b_str = repo_b.display().to_string();
    let start_marker_str = start_marker.display().to_string();
    let af_script = format!(
        r#"#!/bin/sh
if [ "$1" = "--version" ]; then
  printf 'af 2.6.0\n'
  exit 0
fi
if [ "$1" = "state-root" ]; then
  printf '{{"resolved":"{data_dir_str}"}}\n'
  exit 0
fi
if [ "$1" = "host" ] && [ "$2" = "id" ]; then
  printf '0190a1b2-c3d4-7e5f-8a9b-000000002256\n'
  exit 0
fi
if [ "$1" = "project" ] && [ "$2" = "add" ]; then
  target="$3"
  if [ "$target" = "{repo_b_str}" ]; then
    pid="proj-beta"
  else
    pid="proj-alpha"
    target="{repo_a_str}"
  fi
  sqlite3 "{data_dir_str}/projection.db" "CREATE TABLE IF NOT EXISTS projects (id TEXT PRIMARY KEY, path TEXT NOT NULL, kit_json TEXT); INSERT OR REPLACE INTO projects (id, path, kit_json) VALUES ('$pid', '$target', NULL);"
  printf '{{"project":{{"id":"%s","path":"%s"}},"added":true,"kit":{{"action":"unchanged","version":"2.0.0","capabilities":[]}}}}\n' "$pid" "$target"
  exit 0
fi
if [ "$1" = "start" ]; then
  printf '%s\n' "$@" > "{start_marker_str}"
  request="req-default"
  origin="desk"
  while [ "$#" -gt 1 ]; do
    case "$1" in
      --request-id) request="$2" ;;
      --origin) origin="$2" ;;
    esac
    shift
  done
  printf '{{"requested":"%s","origin":"%s","run":"run-%s"}}\n' "$request" "$origin" "$request"
  exit 0
fi
if [ "$1" = "status" ]; then
  case "$*" in
    *--all*) printf '{{"schema":"af-board/1","projects":[{{"id":"proj-alpha","path":"{repo_a_str}","board":{{"cards":[],"runs":[],"requests":[]}}}},{{"id":"proj-beta","path":"{repo_b_str}","board":{{"cards":[],"runs":[],"requests":[]}}}}]}}\n' ;;
    *) printf '{{"schema":"af-board/1","runs":[],"requests":[],"prs":[]}}\n' ;;
  esac
  exit 0
fi
if [ "$1" = "board" ]; then
  printf '{{"projects":[]}}\n'
  exit 0
fi
exit 0
"#,
    );
    std::fs::write(&af_bin, af_script).expect("write synthetic af");
    std::fs::set_permissions(&af_bin, std::fs::Permissions::from_mode(0o755)).expect("chmod af");

    let claude_discovery = json!({
        "type": "control_response",
        "response": {
            "subtype": "success",
            "request_id": "req_1",
            "response": {
                "models": [
                    {
                        "value": CLAUDE_OPUS,
                        "displayName": "Journey Opus",
                        "supportedEffortLevels": ["low", "medium", "high"]
                    },
                    {
                        "value": CLAUDE_FAST,
                        "displayName": "Journey Fast",
                        "supportedEffortLevels": ["low", "medium"]
                    },
                    {
                        "value": CLAUDE_LONG,
                        "displayName": "Journey Ultra Long Model Name For Narrow Window Keyboard Check v2026",
                        "supportedEffortLevels": ["medium", "high"]
                    }
                ]
            }
        }
    });
    std::fs::write(
        &claude_bin,
        format!(
            "#!/bin/sh\nif [ \"$1\" = \"--version\" ]; then\n  printf '2.1.300 (Claude Code)\\n'\n  exit 0\nfi\nif [ \"$1\" = \"auth\" ]; then\n  printf '{{\"loggedIn\":true,\"authMethod\":\"oauth\"}}\\n'\n  exit 0\nfi\nread -r line\nprintf '%s\\n' '{claude_discovery}'\n"
        ),
    )
    .expect("write synthetic claude");
    std::fs::set_permissions(&claude_bin, std::fs::Permissions::from_mode(0o755))
        .expect("chmod claude");

    let codex_discovery = json!({
        "jsonrpc": "2.0",
        "id": 2,
        "result": {
            "data": [
                {
                    "model": CODEX_MODEL,
                    "displayName": "Journey Codex",
                    "supportedReasoningEfforts": [
                        { "reasoningEffort": "low" },
                        { "reasoningEffort": "medium" },
                        { "reasoningEffort": "high" }
                    ],
                    "defaultReasoningEffort": "medium",
                    "isDefault": true
                }
            ],
            "nextCursor": null
        }
    });
    std::fs::write(
        &codex_bin,
        format!(
            "#!/bin/sh\nif [ \"$1\" = \"--version\" ]; then\n  printf 'codex-cli 0.160.0\\n'\n  exit 0\nfi\nif [ \"$1\" = \"login\" ]; then\n  printf 'Logged in using ChatGPT\\n'\n  exit 0\nfi\nwhile IFS= read -r line; do\n  case \"$line\" in\n    *'\"method\":\"initialize\"'*) printf '%s\\n' '{{\"jsonrpc\":\"2.0\",\"id\":1,\"result\":{{\"serverInfo\":{{\"name\":\"journey-codex\",\"version\":\"1.0\"}}}}}}' ;;\n    *'\"method\":\"model/list\"'*) printf '%s\\n' '{codex_discovery}'; break ;;\n  esac\ndone\n"
        ),
    )
    .expect("write synthetic codex");
    std::fs::set_permissions(&codex_bin, std::fs::Permissions::from_mode(0o755))
        .expect("chmod codex");

    std::fs::write(
        data_dir.join("tools.lock.json"),
        json!({
            "schema": 1,
            "af": { "path": af_bin.display().to_string() },
            "providers": {
                "claude": { "path": claude_bin.display().to_string() },
                "codex": { "path": codex_bin.display().to_string() }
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
    let bin = crate::test_server_bin::af_desk_server_bin();
    let lock_dir = root.join("lock");
    std::fs::create_dir_all(&lock_dir).expect("create lock_dir");
    let migrations_dir = crate::test_server_bin::migrations_dir();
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
        .env(
            "AFDESK_TEST_DISCOVERY_BIN_CLAUDE",
            af_bin.with_file_name("claude"),
        )
        .env(
            "AFDESK_TEST_DISCOVERY_BIN_CODEX",
            af_bin.with_file_name("codex"),
        )
        .env("AFDESK_TEST_DISCOVERY_BIN_AGY", root.join("absent"))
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
    assert!(n > 0, "af-desk-server exited before emitting ready JSON");
    let ready: Value = serde_json::from_str(line.trim()).expect("parse ready JSON");
    assert_eq!(ready["ready"], true, "unexpected ready JSON: {ready}");
    let url = ready["url"]
        .as_str()
        .expect("ready url missing")
        .to_string();
    (url, ChildGuard(Some(child)))
}

async fn wait_for_ui<F>(cx: &mut gpui::AsyncApp, label: &str, mut predicate: F)
where
    F: FnMut(&mut gpui::AsyncApp) -> bool,
{
    let deadline = Instant::now();
    loop {
        if predicate(cx) {
            return;
        }
        assert!(
            deadline.elapsed() < Duration::from_secs(10),
            "timed out waiting for {label}"
        );
        cx.background_executor().timer(Duration::from_millis(15)).await;
    }
}

fn make_setup_check(id: &str, label: &str, ready: bool) -> SetupCheck {
    SetupCheck {
        id: id.to_string(),
        label: label.to_string(),
        state: if ready {
            SetupCheckState::Ok
        } else {
            SetupCheckState::Missing
        },
        installed: ready,
        version: None,
        executable_path: ready.then(|| format!("/fake/bin/{id}")),
        logged_in: Some(ready),
        auth_method: None,
        account: None,
        login_expires_at: None,
        message: if ready {
            "준비됨".to_string()
        } else {
            "로그인 필요".to_string()
        },
        detail: None,
        broken: Vec::new(),
        fix: None,
        login_deferred_to_session: false,
        duration_ms: 5,
    }
}

#[cfg(feature = "gallery-observe")]
async fn capture_stage_frame(
    cx: &mut gpui::AsyncApp,
    window: AnyWindowHandle,
    stage: &str,
) {
    let Some(folder) = std::env::var_os("AF_GPUI_CAPTURE_DIR").map(PathBuf::from) else {
        return;
    };
    let _ = std::fs::create_dir_all(&folder);
    let _ = window.update(cx, |_, win, cx| {
        win.observe_begin();
        win.draw(cx).clear();
        let _ = win.observe_take();
        if let Ok((w, h, mut bytes)) = win.observe_render_image() {
            for p in bytes.chunks_exact_mut(4) {
                p.swap(0, 2);
            }
            let _ = image::save_buffer(
                folder.join(format!("{stage}.png")),
                &bytes,
                w,
                h,
                image::ColorType::Rgba8,
            );
        }
    });
}

#[cfg(not(feature = "gallery-observe"))]
async fn capture_stage_frame(
    _cx: &mut gpui::AsyncApp,
    _window: AnyWindowHandle,
    _stage: &str,
) {
}

pub fn run() {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let root = std::env::temp_dir().join(format!(
        "model-defaults-source-journey-{}-{nanos}",
        std::process::id()
    ));
    let data_dir = root.join("data");
    let fake_host_home = root.join("fake-host-home");
    let repo_a = root.join("repo-alpha");
    let repo_b = root.join("repo-beta");
    let bin_dir = root.join("bin");
    let start_marker = root.join("af-start-args.txt");
    std::fs::create_dir_all(&data_dir).expect("create data_dir");
    std::fs::create_dir_all(&fake_host_home).expect("create fake_host_home");
    std::fs::create_dir_all(&repo_a).expect("create repo_a");
    std::fs::create_dir_all(&repo_b).expect("create repo_b");

    let tmp_guard = Arc::new(Mutex::new(Some(TempDirGuard(root.clone()))));
    let af_bin = write_synthetic_clis(&bin_dir, &data_dir, &repo_a, &repo_b, &start_marker);
    let token = "model-defaults-source-real-server-token-0123456789";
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
    let client = runtime.block_on(async {
        let health = DeskClient::probe_health(&base_url)
            .await
            .expect("probe_health");
        assert!(health.ok, "server health not ok: {health:?}");
        let client = DeskClient::new(DeskConfig::new(&base_url, token).expect("DeskConfig"))
            .expect("DeskClient");
        client
            .add_project_by_path_detailed(repo_a.to_str().expect("repo_a utf8"))
            .await
            .expect("add proj-alpha");
        client
            .add_project_by_path_detailed(repo_b.to_str().expect("repo_b utf8"))
            .await
            .expect("add proj-beta");
        client
            .refresh_provider_models("claude")
            .await
            .expect("refresh claude models");
        client
            .refresh_provider_models("codex")
            .await
            .expect("refresh codex models");
        client
            .patch_settings(&json!({
                "providers": {
                    "allowlist": [
                        { "provider": "claude", "model": CLAUDE_OPUS, "account": "default" },
                        { "provider": "claude", "model": CLAUDE_FAST, "account": "default" },
                        { "provider": "claude", "model": CLAUDE_LONG, "account": "default" },
                        { "provider": "codex", "model": CODEX_MODEL, "account": "default" }
                    ],
                    "orchestrator": {
                        "provider": "claude",
                        "model": CLAUDE_OPUS,
                        "effort": "medium"
                    },
                    "pm": {
                        "provider": "claude",
                        "model": CLAUDE_OPUS,
                        "effort": "high"
                    },
                    "agent": {
                        "provider": "claude",
                        "model": CLAUDE_OPUS,
                        "effort": "high"
                    }
                },
                "af": {
                    "workflowDefaults": {
                        "core-stage1": {
                            "provider": "claude",
                            "model": CLAUDE_OPUS,
                            "effort": "high",
                            "steps": {
                                "work": {
                                    "model": CLAUDE_FAST,
                                    "effort": "medium"
                                }
                            }
                        }
                    }
                }
            }))
            .await
            .expect("seed role and workflow defaults");
        client
            .patch_project_settings(
                "proj-alpha",
                &ProjectSettingsPatch {
                    default_provider: Some(Some("claude".to_string())),
                    default_model: Some(Some(CLAUDE_OPUS.to_string())),
                    default_effort: Some(Some("high".to_string())),
                    ..Default::default()
                },
            )
            .await
            .expect("seed proj-alpha defaults");
        client
            .patch_project_settings(
                "proj-beta",
                &ProjectSettingsPatch {
                    default_provider: Some(Some("codex".to_string())),
                    default_model: Some(Some(CODEX_MODEL.to_string())),
                    default_effort: Some(Some("low".to_string())),
                    ..Default::default()
                },
            )
            .await
            .expect("seed proj-beta defaults");
        client
    });

    let (ui_tx, ui_rx) = async_channel::unbounded();
    let backend = Arc::new(BackendController::new(Arc::clone(&runtime), ui_tx.clone()));
    backend.connect_client(client.clone());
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
            let click_probe: AfStartClickProbe = Default::default();
            let backend_win = Arc::clone(&backend);
            let bench_win = Arc::clone(&bench);
            let args_win = args.clone();
            let ui_rx_win = ui_rx.clone();
            let probe_win = Arc::clone(&probe);
            let click_probe_win = click_probe.clone();

            let app_entity_slot: Arc<Mutex<Option<Entity<DeskApp>>>> = Arc::new(Mutex::new(None));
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
            let rt_flow = Arc::clone(&runtime);
            let client_flow = client.clone();

            cx.spawn(async move |cx| {
                let any_win: AnyWindowHandle = win.into();

                wait_for_ui(cx, "both projects hydrated", |cx| {
                    app_entity
                        .read_with(cx, |app, _| {
                            app.has_project("proj-alpha")
                                && app.has_project("proj-beta")
                                && app.picker_catalog_loaded
                                && app
                                    .picker_providers
                                    .iter()
                                    .any(|p| p.id == "claude" && !p.models.is_empty())
                                && app
                                    .picker_providers
                                    .iter()
                                    .any(|p| p.id == "codex" && !p.models.is_empty())
                        })
                        .unwrap_or(false)
                })
                .await;

                let settings_before_setup = rt_flow
                    .block_on(client_flow.get_snapshot())
                    .expect("snapshot before setup")
                    .settings;

                app_entity
                    .update(cx, |app, cx| {
                        app.center_mode = CenterMode::Setup;
                        app.setup_state.status = Some(SetupStatusResponse {
                            checked_at: None,
                            setup_completed: false,
                            setup: None,
                            ready: false,
                            checks: vec![
                                make_setup_check("claude", "Claude", false),
                                make_setup_check("codex", "Codex", false),
                            ],
                            warnings: Vec::new(),
                        });
                        app.sync_setup_model_preview();
                        assert!(app.setup_state.ready_provider_names.is_empty());
                        assert!(app.setup_state.role_model_previews.is_empty());

                        app.setup_state.status = Some(SetupStatusResponse {
                            checked_at: None,
                            setup_completed: false,
                            setup: None,
                            ready: true,
                            checks: vec![
                                make_setup_check("claude", "Claude", true),
                                make_setup_check("codex", "Codex", false),
                            ],
                            warnings: Vec::new(),
                        });
                        app.sync_setup_model_preview();
                        assert_eq!(app.setup_state.ready_provider_names.len(), 1);
                        assert_eq!(app.setup_state.role_model_previews.len(), 3);
                        assert!(
                            app.setup_state.role_model_previews[0]
                                .value_summary
                                .contains("Journey Opus")
                        );

                        app.setup_state.status = Some(SetupStatusResponse {
                            checked_at: None,
                            setup_completed: false,
                            setup: None,
                            ready: true,
                            checks: vec![
                                make_setup_check("claude", "Claude", true),
                                make_setup_check("codex", "Codex", true),
                            ],
                            warnings: Vec::new(),
                        });
                        app.sync_setup_model_preview();
                        assert_eq!(app.setup_state.ready_provider_names.len(), 2);
                        assert_eq!(app.setup_state.role_model_previews.len(), 3);
                        cx.notify();
                    })
                    .expect("verify setup 0/1/multi providers");
                capture_stage_frame(cx, any_win, "setup-role-preview").await;

                let _ = ui_tx_flow.try_send(BackendMsg::SetupUiAction(
                    SetupAction::ToggleModelPreview,
                ));
                let _ = ui_tx_flow.try_send(BackendMsg::SetupUiAction(
                    SetupAction::ToggleModelPreview,
                ));
                let _ = ui_tx_flow.try_send(BackendMsg::SetupUiAction(
                    SetupAction::OpenModelSettings,
                ));
                wait_for_ui(cx, "setup navigates to native model settings", |cx| {
                    app_entity
                        .read_with(cx, |app, _| {
                            app.center_mode == CenterMode::Settings
                                && app.settings_page == SettingsPage::Native(SettingsTab::Models)
                        })
                        .unwrap_or(false)
                })
                .await;

                let settings_after_setup = rt_flow
                    .block_on(client_flow.get_snapshot())
                    .expect("snapshot after setup")
                    .settings;
                assert_eq!(
                    settings_before_setup, settings_after_setup,
                    "opening/toggling/closing setup must not write settings"
                );
                assert!(
                    !marker_path.exists(),
                    "opening/closing setup must not trigger execution"
                );

                let _ = ui_tx_flow.try_send(BackendMsg::SelectProject("proj-alpha".to_string()));
                wait_for_ui(cx, "select proj-alpha", |cx| {
                    app_entity
                        .read_with(cx, |app, _| {
                            app.center_mode == CenterMode::Project
                                && app.active_project_id.as_deref() == Some("proj-alpha")
                        })
                        .unwrap_or(false)
                })
                .await;

                app_entity
                    .read_with(cx, |app, cx| {
                        let resolved = app
                            .thread_pane
                            .read(cx)
                            .effective_resolved_model()
                            .expect("proj-alpha resolved");
                        assert_eq!(resolved.apply_scope, ModelApplyScope::ProjectDraft);
                        assert_eq!(
                            resolved.model_source,
                            Some(ModelSelectionSource::ProjectDefault)
                        );
                        assert_eq!(
                            resolved.effort_source,
                            Some(ModelSelectionSource::ProjectDefault)
                        );
                        assert_eq!(resolved.effort_clamp, Some(EffortClampReason::Exact));
                        assert_eq!(
                            resolved.selection.as_ref().and_then(|s| s.model.as_deref()),
                            Some(CLAUDE_OPUS)
                        );
                        assert_eq!(
                            resolved.selection.as_ref().and_then(|s| s.effort.as_deref()),
                            Some("high")
                        );
                    })
                    .expect("assert proj-alpha default");

                app_entity
                    .update(cx, |app, cx| {
                        app.thread_pane.update(cx, |pane, cx| {
                            pane.select_model_option(
                                ModelSelection {
                                    provider: "claude".into(),
                                    model: Some(CLAUDE_FAST.into()),
                                    effort: Some("low".into()),
                                },
                                cx,
                            );
                        });
                    })
                    .expect("select proj-alpha draft");

                wait_for_ui(cx, "proj-alpha saved draft source", |cx| {
                    app_entity
                        .read_with(cx, |app, cx| {
                            app.thread_pane
                                .read(cx)
                                .effective_resolved_model()
                                .is_some_and(|r| {
                                    r.model_source == Some(ModelSelectionSource::SavedDraft)
                                        && r.can_reset_to_default()
                                })
                        })
                        .unwrap_or(false)
                })
                .await;

                let _ = ui_tx_flow.try_send(BackendMsg::SelectProject("proj-beta".to_string()));
                wait_for_ui(cx, "select proj-beta", |cx| {
                    app_entity
                        .read_with(cx, |app, _| {
                            app.center_mode == CenterMode::Project
                                && app.active_project_id.as_deref() == Some("proj-beta")
                        })
                        .unwrap_or(false)
                })
                .await;

                app_entity
                    .read_with(cx, |app, cx| {
                        let resolved = app
                            .thread_pane
                            .read(cx)
                            .effective_resolved_model()
                            .expect("proj-beta resolved");
                        assert_eq!(resolved.apply_scope, ModelApplyScope::ProjectDraft);
                        assert_eq!(
                            resolved.model_source,
                            Some(ModelSelectionSource::ProjectDefault)
                        );
                        assert_eq!(
                            resolved.effort_source,
                            Some(ModelSelectionSource::ProjectDefault)
                        );
                        assert_eq!(resolved.effort_clamp, Some(EffortClampReason::Exact));
                        assert_eq!(
                            resolved.selection.as_ref().map(|s| s.provider.as_str()),
                            Some("codex")
                        );
                        assert_eq!(
                            resolved.selection.as_ref().and_then(|s| s.model.as_deref()),
                            Some(CODEX_MODEL)
                        );
                        assert_eq!(
                            resolved.selection.as_ref().and_then(|s| s.effort.as_deref()),
                            Some("low")
                        );
                    })
                    .expect("assert proj-beta isolated from proj-alpha");

                app_entity
                    .update(cx, |app, cx| {
                        let slot = Arc::clone(&app.session_slot);
                        app.navigate_home(&slot, cx);
                        app.active_session_id = None;
                        app.center_mode = CenterMode::Home;
                        app.sync_thread_model_picker(cx);
                    })
                    .expect("switch to Home");

                app_entity
                    .read_with(cx, |app, cx| {
                        let resolved = app
                            .thread_pane
                            .read(cx)
                            .effective_resolved_model()
                            .expect("home resolved");
                        assert_eq!(resolved.apply_scope, ModelApplyScope::HomeRoleDefault);
                        assert_eq!(resolved.model_source, Some(ModelSelectionSource::RoleDefault));
                        assert_eq!(
                            resolved.selection.as_ref().map(|s| s.provider.as_str()),
                            Some("claude")
                        );
                        assert_eq!(
                            resolved.selection.as_ref().and_then(|s| s.model.as_deref()),
                            Some(CLAUDE_OPUS)
                        );
                        assert_eq!(
                            resolved.selection.as_ref().and_then(|s| s.effort.as_deref()),
                            Some("medium")
                        );
                    })
                    .expect("assert Home has no project leakage");

                let _ = ui_tx_flow.try_send(BackendMsg::SelectProject("proj-alpha".to_string()));
                wait_for_ui(cx, "return to proj-alpha", |cx| {
                    app_entity
                        .read_with(cx, |app, _| {
                            app.center_mode == CenterMode::Project
                                && app.active_project_id.as_deref() == Some("proj-alpha")
                        })
                        .unwrap_or(false)
                })
                .await;

                app_entity
                    .update(cx, |app, cx| {
                        app.thread_pane.update(cx, |pane, cx| {
                            pane.reset_model_to_default(cx);
                        });
                    })
                    .expect("reset proj-alpha draft to default");

                wait_for_ui(cx, "proj-alpha reverted to ProjectDefault", |cx| {
                    app_entity
                        .read_with(cx, |app, cx| {
                            app.thread_pane
                                .read(cx)
                                .effective_resolved_model()
                                .is_some_and(|r| {
                                    r.model_source == Some(ModelSelectionSource::ProjectDefault)
                                        && !r.can_reset_to_default()
                                })
                        })
                        .unwrap_or(false)
                })
                .await;

                rt_flow
                    .block_on(client_flow.patch_project_settings(
                        "proj-alpha",
                        &ProjectSettingsPatch {
                            default_provider: Some(None),
                            default_model: Some(Some(CLAUDE_FAST.to_string())),
                            default_effort: Some(None),
                            ..Default::default()
                        },
                    ))
                    .expect("patch proj-alpha to model-only override");

                wait_for_ui(cx, "mixed source model=ProjectDefault effort=RoleDefault clamped", |cx| {
                    app_entity
                        .read_with(cx, |app, cx| {
                            app.thread_pane
                                .read(cx)
                                .effective_resolved_model()
                                .is_some_and(|r| {
                                    r.model_source == Some(ModelSelectionSource::ProjectDefault)
                                        && r.effort_source == Some(ModelSelectionSource::RoleDefault)
                                        && r.selection.as_ref().and_then(|s| s.model.as_deref())
                                            == Some(CLAUDE_FAST)
                                        && r.selection.as_ref().and_then(|s| s.effort.as_deref())
                                            == Some("medium")
                                })
                        })
                        .unwrap_or(false)
                })
                .await;

                app_entity
                    .read_with(cx, |app, cx| {
                        let resolved = app
                            .thread_pane
                            .read(cx)
                            .effective_resolved_model()
                            .expect("mixed source resolved");
                        assert_eq!(
                            resolved.effort_clamp,
                            Some(EffortClampReason::UnsupportedTierClamped {
                                requested: "high".to_string(),
                                resolved: "medium".to_string(),
                            })
                        );
                        let summary = resolved.source_summary_ko();
                        assert!(summary.contains("프로젝트 기본값"), "{summary}");
                        assert!(summary.contains("역할 기본값"), "{summary}");
                        let draft_wire = app
                            .draft_model_slot
                            .lock()
                            .expect("draft_model")
                            .clone()
                            .expect("draft_model set");
                        assert_eq!(draft_wire.model.as_deref(), Some(CLAUDE_FAST));
                        assert_eq!(draft_wire.effort.as_deref(), Some("medium"));
                    })
                    .expect("assert mixed source and clamped wire effort");

                app_entity
                    .update(cx, |app, cx| {
                        app.thread_pane.update(cx, |pane, cx| {
                            pane.set_session_context_usage(
                                Some(1200),
                                Some(SessionContextUsageSummary {
                                    model: Some("claude-observed-after-turn".to_string()),
                                    usage_status: "observed".to_string(),
                                    used_tokens: Some(1200),
                                    ..Default::default()
                                }),
                                false,
                                cx,
                            );
                            let resolved = pane
                                .effective_resolved_model()
                                .expect("resolved with observed");
                            assert_eq!(
                                resolved.selection.as_ref().and_then(|s| s.model.as_deref()),
                                Some(CLAUDE_FAST)
                            );
                            assert_eq!(
                                resolved.observed_model.as_deref(),
                                Some("claude-observed-after-turn")
                            );
                            pane.set_session_context_usage(None, None, false, cx);
                        });
                    })
                    .expect("assert pre-run configured vs post-run observed model");

                let _ = ui_tx_flow.try_send(BackendMsg::OpenAfStartModal {
                    project_id: "proj-alpha".to_string(),
                });
                wait_for_ui(cx, "open af start modal", |cx| {
                    app_entity
                        .read_with(cx, |app, _| app.show_af_start_modal)
                        .unwrap_or(false)
                })
                .await;

                let (manual_req, reset_req) = app_entity
                    .update(cx, |app, cx| {
                        app.af_start_modal.update(cx, |modal, cx| {
                            assert_eq!(
                                modal
                                    .state
                                    .workflow_defaults
                                    .get("core-stage1")
                                    .and_then(|d| d.model.as_deref()),
                                Some(CLAUDE_OPUS)
                            );
                            let mut caps = modal
                                .state
                                .capabilities
                                .clone()
                                .expect("server capabilities hydrated");
                            caps.items.insert(
                                CapabilityId::AfStageModels.id().to_string(),
                                CapabilityState::Available,
                            );
                            modal.state.set_capabilities(Some(caps));

                            let preview = modal.state.resolve_execution_preview();
                            assert_eq!(preview.apply_scope, ModelApplyScope::ThisRun);
                            assert_eq!(preview.model.as_deref(), Some(CLAUDE_OPUS));
                            assert_eq!(preview.effort.as_deref(), Some("high"));
                            assert_eq!(
                                preview.model_source,
                                Some(ModelSelectionSource::WorkflowDefault)
                            );
                            assert!(
                                preview.step_overrides.iter().any(|(k, _)| k == "work"),
                                "{:?}",
                                preview.step_overrides
                            );
                            assert!(!preview.can_reset_to_default);

                            modal.state.select_model(Some(CLAUDE_FAST.to_string()));
                            modal.state.select_effort(Some("low".to_string()));
                            let manual_preview = modal.state.resolve_execution_preview();
                            assert_eq!(
                                manual_preview.model_source,
                                Some(ModelSelectionSource::RunManualOverride)
                            );
                            assert!(manual_preview.can_reset_to_default);
                            modal
                                .state
                                .title_composer
                                .replace_text_in_range(None, "journey-manual-override");
                            let manual_req = modal
                                .state
                                .build_request()
                                .expect("build manual override request");
                            assert_eq!(manual_req.model.as_deref(), Some(CLAUDE_FAST));
                            assert_eq!(manual_req.effort.as_deref(), Some("worker=low"));

                            modal.state.reset_to_workflow_default();
                            let reset_preview = modal.state.resolve_execution_preview();
                            assert_eq!(
                                modal.state.model_source,
                                AfStartModelSource::WorkflowDefault
                            );
                            assert_eq!(reset_preview.model.as_deref(), Some(CLAUDE_OPUS));
                            assert_eq!(reset_preview.effort.as_deref(), Some("high"));
                            assert!(!reset_preview.can_reset_to_default);
                            modal
                                .state
                                .title_composer
                                .replace_text_in_range(None, "journey-reset-default");
                            let reset_req = modal
                                .state
                                .build_request()
                                .expect("build reset default request");
                            assert_eq!(reset_req.model.as_deref(), Some(CLAUDE_OPUS));
                            assert_eq!(reset_req.effort.as_deref(), Some("worker=high"));

                            let settings_snapshot_before_errors = modal.state.workflow_defaults.clone();
                            modal
                                .state
                                .select_provider(AfStartProviderChoice::Provider("codex".into()));
                            let hidden_preview = modal.state.resolve_execution_preview();
                            assert_eq!(
                                hidden_preview.availability,
                                ModelAvailabilityStatus::ExplicitModelNotApplied
                            );
                            assert_eq!(hidden_preview.model, None);

                            modal.state.reset_to_workflow_default();
                            let orig_catalog = modal.state.picker_providers.clone();
                            modal
                                .state
                                .set_runner_catalog(orig_catalog.clone(), |id| id == "claude");
                            let disabled_preview = modal.state.resolve_execution_preview();
                            assert_eq!(
                                disabled_preview.availability,
                                ModelAvailabilityStatus::ProviderDisabled
                            );
                            assert!(modal.state.build_request().is_err());

                            let mut missing_model_catalog = orig_catalog.clone();
                            if let Some(p) = missing_model_catalog
                                .iter_mut()
                                .find(|p| p.id == "claude")
                            {
                                p.models.retain(|m| m.id != CLAUDE_OPUS);
                            }
                            modal
                                .state
                                .set_runner_catalog(missing_model_catalog, |_| false);
                            let unsupported_preview = modal.state.resolve_execution_preview();
                            assert!(matches!(
                                unsupported_preview.availability,
                                ModelAvailabilityStatus::UnsupportedModel { .. }
                            ));
                            assert!(modal.state.build_request().is_err());

                            let mut failed_catalog = orig_catalog.clone();
                            if let Some(p) = failed_catalog.iter_mut().find(|p| p.id == "claude") {
                                p.models.clear();
                                p.discovery_status = Some("failed".into());
                                p.discovery_error = Some("cli offline".into());
                            }
                            modal.state.set_runner_catalog(failed_catalog, |_| false);
                            modal.state.reset_to_workflow_default();
                            let failed_preview = modal.state.resolve_execution_preview();
                            assert!(matches!(
                                failed_preview.availability,
                                ModelAvailabilityStatus::DiscoveryFailed { .. }
                            ));

                            modal.state.set_runner_catalog(orig_catalog, |_| false);
                            modal.state.reset_to_workflow_default();
                            assert_eq!(
                                modal.state.workflow_defaults,
                                settings_snapshot_before_errors
                            );
                            cx.notify();
                            (manual_req, reset_req)
                        })
                    })
                    .expect("verify workflow defaults, manual override, reset, and error guards");
                capture_stage_frame(cx, any_win, "af-start-modal-source").await;

                let _ = std::fs::remove_file(&marker_path);
                let manual_outcome = rt_flow
                    .block_on(client_flow.start_af_run(&manual_req))
                    .expect("start manual override run");
                assert!(
                    matches!(manual_outcome, AfStartRunOutcome::Started(ref op) if op.code == 0),
                    "expected manual override run to start cleanly, got {manual_outcome:?}"
                );
                let manual_log =
                    std::fs::read_to_string(&marker_path).expect("read manual start args");
                let manual_argv: Vec<&str> = manual_log.lines().collect();
                assert!(
                    manual_argv
                        .windows(2)
                        .any(|p| p == ["--provider", "claude"]),
                    "{manual_argv:?}"
                );
                assert!(
                    manual_argv
                        .windows(2)
                        .any(|p| p == ["--model", &format!("worker=claude:{CLAUDE_FAST}")]),
                    "{manual_argv:?}"
                );
                assert!(
                    manual_argv
                        .windows(2)
                        .any(|p| p == ["--effort", "worker=low"]),
                    "{manual_argv:?}"
                );
                assert!(manual_argv.contains(&"--managed"), "{manual_argv:?}");

                let _ = std::fs::remove_file(&marker_path);
                let reset_outcome = rt_flow
                    .block_on(client_flow.start_af_run(&reset_req))
                    .expect("start reset default run");
                assert!(
                    matches!(reset_outcome, AfStartRunOutcome::Started(ref op) if op.code == 0),
                    "expected reset default run to start cleanly, got {reset_outcome:?}"
                );
                let reset_log =
                    std::fs::read_to_string(&marker_path).expect("read reset start args");
                let reset_argv: Vec<&str> = reset_log.lines().collect();
                assert!(
                    reset_argv.windows(2).any(|p| p == ["--provider", "claude"]),
                    "{reset_argv:?}"
                );
                assert!(
                    reset_argv
                        .windows(2)
                        .any(|p| p == ["--model", &format!("worker=claude:{CLAUDE_OPUS}")]),
                    "{reset_argv:?}"
                );
                assert!(
                    reset_argv
                        .windows(2)
                        .any(|p| p == ["--effort", "worker=high"]),
                    "{reset_argv:?}"
                );
                assert!(reset_argv.contains(&"--managed"), "{reset_argv:?}");

                app_entity
                    .update(cx, |app, cx| {
                        app.show_af_start_modal = false;
                        cx.notify();
                    })
                    .expect("close start modal");

                let persisted_snap = rt_flow
                    .block_on(client_flow.get_snapshot())
                    .expect("persisted snapshot");
                assert_eq!(
                    persisted_snap.settings["providers"]["orchestrator"]["model"].as_str(),
                    Some(CLAUDE_OPUS)
                );
                assert_eq!(
                    persisted_snap.settings["af"]["workflowDefaults"]["core-stage1"]["model"]
                        .as_str(),
                    Some(CLAUDE_OPUS)
                );
                let alpha_persisted = persisted_snap
                    .projects
                    .iter()
                    .find(|p| p.id == "proj-alpha")
                    .expect("proj-alpha persisted");
                assert_eq!(alpha_persisted.default_model.as_deref(), Some(CLAUDE_FAST));
                let beta_persisted = persisted_snap
                    .projects
                    .iter()
                    .find(|p| p.id == "proj-beta")
                    .expect("proj-beta persisted");
                assert_eq!(beta_persisted.default_model.as_deref(), Some(CODEX_MODEL));

                any_win
                    .update(cx, |_, window, cx| {
                        window.resize(size(px(520.0), px(700.0)));
                        window.draw(cx).clear();
                    })
                    .expect("resize to narrow window");

                app_entity
                    .update(cx, |app, cx| {
                        app.thread_pane.update(cx, |pane, cx| {
                            pane.select_model_option(
                                ModelSelection {
                                    provider: "claude".into(),
                                    model: Some(CLAUDE_LONG.into()),
                                    effort: Some("high".into()),
                                },
                                cx,
                            );
                        });
                    })
                    .expect("select long model name in narrow window");

                any_win
                    .update(cx, |_, window, cx| {
                        let focus = app_entity
                            .read(cx)
                            .thread_pane
                            .read(cx)
                            .model_picker_focus_handle()
                            .clone();
                        focus.focus(window);
                        window.draw(cx).clear();
                        window.dispatch_keystroke(Keystroke::parse("enter").unwrap(), cx);
                        window.draw(cx).clear();
                    })
                    .expect("open model picker with keyboard enter");

                app_entity
                    .read_with(cx, |app, cx| {
                        let pane = app.thread_pane.read(cx);
                        assert!(
                            pane.is_model_picker_open(),
                            "keyboard Enter must open model picker in narrow window"
                        );
                        let resolved = pane
                            .effective_resolved_model()
                            .expect("resolved in narrow window");
                        assert_eq!(
                            resolved.selection.as_ref().and_then(|s| s.model.as_deref()),
                            Some(CLAUDE_LONG)
                        );
                        assert!(
                            resolved
                                .scope_and_source_tooltip_ko(CLAUDE_LONG)
                                .contains("적용 범위:")
                        );
                    })
                    .expect("verify keyboard popover open and scope/source visible");
                capture_stage_frame(cx, any_win, "narrow-long-model-popover").await;

                any_win
                    .update(cx, |_, window, cx| {
                        window.dispatch_keystroke(Keystroke::parse("escape").unwrap(), cx);
                        window.draw(cx).clear();
                    })
                    .expect("close model picker with keyboard escape");

                app_entity
                    .read_with(cx, |app, cx| {
                        assert!(
                            !app.thread_pane.read(cx).is_model_picker_open(),
                            "keyboard Escape must close model picker"
                        );
                    })
                    .expect("verify keyboard escape closed popover");

                println!(
                    "model_defaults_source_real_server_journey: PASSED setup_0_1_multi=true no_leakage=true mixed_source_clamp=true workflow_and_reset_args=true error_guards=true narrow_keyboard=true"
                );
                if let Ok(mut guard) = server_guard_exit.lock() {
                    drop(guard.take());
                }
                if let Ok(mut guard) = tmp_guard_exit.lock() {
                    drop(guard.take());
                }
                cx.update(|cx| cx.quit()).ok();
            })
            .detach();
        });
}
