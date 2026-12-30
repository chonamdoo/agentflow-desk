use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use desk_protocol::{
    AfStartRunOutcome, CapabilityId, DeskClient, DeskConfig, DeskError, HostMode,
    ProjectSettingsPatch, SessionContextUsageSummary, SetupCheck, SetupCheckState,
    SetupStatusResponse, is_capability_available,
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
    AfStartClickProbe, AfStartModalState, AfStartModelSource, AfStartProviderChoice,
    AfStartResolvedModelPreview,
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

pub(super) struct TempDirGuard(pub(super) PathBuf);

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

pub(super) struct ChildGuard(Option<Child>);

impl ChildGuard {
    pub(super) fn shutdown(&mut self) {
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

pub(super) fn write_synthetic_clis(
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
if [ "$1" = "capabilities" ] && [ "$2" = "--json" ]; then
  printf '{{"schema":1,"version":"2.6.0","capabilities":{{"stage_models":{{"supported":true,"syntax":"model_role_prefix"}}}}}}\n'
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

pub(super) fn start_isolated_desk_server(
    root: &Path,
    data_dir: &Path,
    fake_host_home: &Path,
    af_bin: &Path,
    token: &str,
    isolated_bin_dir: Option<&Path>,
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
        .envs(isolated_bin_dir.into_iter().flat_map(|dir| {
            [
                ("AFDESK_TEST", Path::new("1")),
                ("AFDESK_ISOLATED_BIN_DIR", dir),
            ]
        }))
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

fn http_json(
    base_url: &str,
    method: &str,
    path: &str,
    token: &str,
    body: Option<&Value>,
) -> (u16, Value) {
    let addr = base_url.strip_prefix("http://").expect("http:// base_url");
    let mut stream = TcpStream::connect(addr).expect("connect server");
    stream
        .set_read_timeout(Some(Duration::from_secs(15)))
        .expect("set timeout");
    let payload = body
        .map(|v| serde_json::to_vec(v).expect("encode body"))
        .unwrap_or_default();
    let mut req = format!(
        "{method} {path} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\nAuthorization: Bearer {token}\r\n"
    );
    if !payload.is_empty() {
        req.push_str("Content-Type: application/json\r\n");
        req.push_str(&format!("Content-Length: {}\r\n", payload.len()));
    }
    req.push_str("\r\n");
    stream.write_all(req.as_bytes()).expect("write headers");
    if !payload.is_empty() {
        stream.write_all(&payload).expect("write payload");
    }
    let mut raw = Vec::new();
    stream.read_to_end(&mut raw).expect("read response");
    let text = String::from_utf8_lossy(&raw);
    let (head, body_raw) = text.split_once("\r\n\r\n").expect("split HTTP response");
    let status = head
        .lines()
        .next()
        .and_then(|l| l.split_whitespace().nth(1))
        .and_then(|s| s.parse::<u16>().ok())
        .expect("parse HTTP status");
    let trimmed = body_raw.trim();
    let parsed = if head
        .to_ascii_lowercase()
        .contains("transfer-encoding: chunked")
    {
        let mut decoded = String::new();
        let mut rest = body_raw;
        while let Some((size_hex, after)) = rest.split_once("\r\n") {
            let chunk_len = usize::from_str_radix(size_hex.trim(), 16).unwrap_or(0);
            if chunk_len == 0 || after.len() < chunk_len {
                break;
            }
            decoded.push_str(&after[..chunk_len]);
            rest = after[chunk_len..]
                .strip_prefix("\r\n")
                .unwrap_or(&after[chunk_len..]);
        }
        serde_json::from_str(&decoded).unwrap_or(Value::Null)
    } else {
        serde_json::from_str(trimmed).unwrap_or(Value::Null)
    };
    (status, parsed)
}

pub(super) async fn wait_for_ui<F>(cx: &mut gpui::AsyncApp, label: &str, mut predicate: F)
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
        cx.background_executor()
            .timer(Duration::from_millis(15))
            .await;
    }
}

async fn wait_for_ui_diag<F, D>(cx: &mut gpui::AsyncApp, label: &str, mut predicate: F, mut diag: D)
where
    F: FnMut(&mut gpui::AsyncApp) -> bool,
    D: FnMut(&mut gpui::AsyncApp) -> String,
{
    let deadline = Instant::now();
    loop {
        if predicate(cx) {
            return;
        }
        if deadline.elapsed() >= Duration::from_secs(10) {
            let detail = diag(cx);
            panic!("timed out waiting for {label}: {detail}");
        }
        cx.background_executor()
            .timer(Duration::from_millis(15))
            .await;
    }
}

fn af_start_diag(state: &AfStartModalState, preview: &AfStartResolvedModelPreview) -> String {
    format!(
        "selector={:?} caps=(present={}, stage_models={}, effort_max={}, unverified_start={}) state=(provider_choice={:?}, selected_model={:?}, selected_effort={:?}, model_source={:?}, needs_reselection={}, wf_defaults_keys={}) preview=(scope={:?}, wire_provider={:?}, model={:?}, effort={:?}, provider_source={:?}, model_source={:?}, effort_source={:?}, availability={:?}, step_overrides={:?}, can_reset={})",
        state.selected_selector,
        state.capabilities.is_some(),
        state.stage_models_available(),
        state.effort_max_available(),
        state.unverified_start_models_available(),
        state.provider_choice,
        state.selected_model.as_deref(),
        state.selected_effort.as_deref(),
        state.model_source,
        state.needs_reselection,
        state.workflow_defaults.len(),
        preview.apply_scope,
        preview.wire_provider,
        preview.model.as_deref(),
        preview.effort.as_deref(),
        preview.provider_source,
        preview.model_source,
        preview.effort_source,
        preview.availability,
        preview.step_overrides,
        preview.can_reset_to_default,
    )
}

fn app_thread_diag(cx: &mut gpui::AsyncApp, app_entity: &Entity<DeskApp>) -> String {
    app_entity
        .read_with(cx, |app, cx| {
            let pane = app.thread_pane.read(cx);
            let resolved = pane.effective_resolved_model().map(|r| {
                let selection = r
                    .selection
                    .as_ref()
                    .map(|s| (s.provider.clone(), s.model.clone(), s.effort.clone()));
                (
                    r.apply_scope,
                    r.provider_source,
                    r.model_source,
                    r.effort_source,
                    r.effort_clamp,
                    r.availability,
                    selection,
                )
            });
            format!(
                "center={:?} session_active={} project={:?} can_start_work={} catalog_loaded={} picker_open={} resolved={:?}",
                app.center_mode,
                app.active_session_id.is_some(),
                app.active_project_id.as_deref(),
                app.surface_state.can_start_work(),
                app.picker_catalog_loaded,
                pane.is_model_picker_open(),
                resolved,
            )
        })
        .unwrap_or_else(|_| "app_entity unavailable".to_string())
}

fn open_project_draft(
    cx: &mut gpui::AsyncApp,
    app_entity: &Entity<DeskApp>,
    ui_tx: &async_channel::Sender<BackendMsg>,
    project_id: &str,
) {
    app_entity
        .read_with(cx, |app, _| {
            *app.pending_new_task_project_slot
                .lock()
                .expect("new_task_proj") = Some(project_id.to_string());
        })
        .expect("set pending_new_task_project_slot");
    let _ = ui_tx.try_send(BackendMsg::OpenNewSessionModal);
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
pub(super) async fn capture_stage_frame(
    cx: &mut gpui::AsyncApp,
    window: AnyWindowHandle,
    stage: &str,
) {
    let Some(folder) = std::env::var_os("AF_GPUI_CAPTURE_DIR").map(PathBuf::from) else {
        return;
    };
    std::fs::create_dir_all(&folder).unwrap_or_else(|err| {
        panic!(
            "capture_stage_frame({stage}): failed to create capture directory {}: {err}",
            folder.display()
        )
    });
    let (w, h, mut bytes, node_count) = window
        .update(cx, |_, win, cx| {
            win.draw(cx).clear();
            win.observe_begin();
            win.draw(cx).clear();
            let nodes = win.observe_take();
            let (w, h, bytes) = win.observe_render_image().unwrap_or_else(|| {
                panic!(
                    "capture_stage_frame({stage}): observe_render_image returned None (Metal render failed)"
                )
            });
            (w, h, bytes, nodes.len())
        })
        .unwrap_or_else(|err| {
            panic!("capture_stage_frame({stage}): window update failed: {err}")
        });
    assert!(
        node_count > 0,
        "capture_stage_frame({stage}): observed 0 layout nodes before capture"
    );
    assert!(
        w > 0 && h > 0,
        "capture_stage_frame({stage}): invalid captured dimensions {w}x{h}"
    );
    let expected_bytes = (w as usize)
        .checked_mul(h as usize)
        .and_then(|pixels| pixels.checked_mul(4))
        .unwrap_or_else(|| {
            panic!("capture_stage_frame({stage}): pixel buffer size overflow for {w}x{h}")
        });
    assert_eq!(
        bytes.len(),
        expected_bytes,
        "capture_stage_frame({stage}): expected {expected_bytes} BGRA bytes for {w}x{h}, got {}",
        bytes.len()
    );
    let mut first_rgb: Option<[u8; 3]> = None;
    let mut has_distinct_rgb = false;
    for pixel in bytes.chunks_exact_mut(4) {
        pixel.swap(0, 2);
        if !has_distinct_rgb && pixel[3] != 0 {
            let rgb = [pixel[0], pixel[1], pixel[2]];
            match first_rgb {
                None => first_rgb = Some(rgb),
                Some(first) if first != rgb => has_distinct_rgb = true,
                Some(_) => {}
            }
        }
    }
    assert!(
        has_distinct_rgb,
        "capture_stage_frame({stage}): captured {w}x{h} frame has fewer than two distinct nontransparent RGB pixels"
    );
    let out_path = folder.join(format!("{stage}.png"));
    image::save_buffer(&out_path, &bytes, w, h, image::ColorType::Rgba8).unwrap_or_else(|err| {
        panic!(
            "capture_stage_frame({stage}): failed to save {} ({w}x{h}): {err}",
            out_path.display()
        )
    });
}

#[cfg(not(feature = "gallery-observe"))]
pub(super) async fn capture_stage_frame(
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
        start_isolated_desk_server(&root, &data_dir, &fake_host_home, &af_bin, token, None);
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
    let (client, pm_sid) = runtime.block_on(async {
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
                    ]
                }
            }))
            .await
            .expect("seed allowlist");
        let (pm_st, pm_body) = http_json(
            &base_url,
            "POST",
            "/api/sessions",
            token,
            Some(&json!({
                "projectId": "proj-alpha",
                "role": "pm",
                "provider": "claude",
                "purpose": "pm model source journey",
                "title": "Journey PM Session"
            })),
        );
        assert!(
            matches!(pm_st, 200 | 201),
            "create pm session: {pm_st} {pm_body}"
        );
        let pm_sid = pm_body["sessionId"]
            .as_str()
            .or_else(|| pm_body["session"]["id"].as_str())
            .expect("pm session id")
            .to_string();
        (client, pm_sid)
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
            let backend_flow = Arc::clone(&backend);
            let base_url_flow = base_url.clone();
            let root_flow = root.clone();
            let data_dir_flow = data_dir.clone();
            let fake_host_home_flow = fake_host_home.clone();
            let af_bin_flow = af_bin.clone();
            let pm_sid_flow = pm_sid.clone();

            cx.spawn(async move |cx| {
                let any_win: AnyWindowHandle = win.into();

                wait_for_ui(cx, "both projects and pm session hydrated", |cx| {
                    app_entity
                        .read_with(cx, |app, _| {
                            app.has_project("proj-alpha")
                                && app.has_project("proj-beta")
                                && app.sessions_meta.contains_key(&pm_sid_flow)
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
                        app.navigate_to_settings(Some(SettingsTab::Models), cx);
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
                        for preview in &app.setup_state.role_model_previews {
                            assert_eq!(
                                preview.resolved.provider_source,
                                Some(ModelSelectionSource::ProviderDefault)
                            );
                            assert_eq!(
                                preview.resolved.model_source,
                                Some(ModelSelectionSource::ProviderDefault)
                            );
                            assert_eq!(
                                preview.resolved.availability,
                                ModelAvailabilityStatus::Ready
                            );
                            let sel = preview
                                .resolved
                                .selection
                                .as_ref()
                                .expect("unseeded 1-provider selection");
                            assert_eq!(sel.provider, "claude");
                            assert!(
                                matches!(
                                    sel.model.as_deref(),
                                    Some(CLAUDE_OPUS | CLAUDE_FAST | CLAUDE_LONG)
                                ),
                                "unexpected unseeded model: {:?}",
                                sel.model
                            );
                        }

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
                        assert_eq!(
                            app.setup_state.role_model_previews[0]
                                .resolved
                                .provider_source,
                            Some(ModelSelectionSource::ProviderDefault)
                        );
                        cx.notify();
                    })
                    .expect("verify unseeded setup 0/1/multi providers");
                capture_stage_frame(cx, any_win, "settings-role-preview").await;

                let _ = ui_tx_flow.try_send(BackendMsg::SetupUiAction(
                    SetupAction::ToggleModelPreview,
                ));
                let _ = ui_tx_flow.try_send(BackendMsg::SetupUiAction(
                    SetupAction::ToggleModelPreview,
                ));
                wait_for_ui(cx, "model settings show the role preview", |cx| {
                    app_entity
                        .read_with(cx, |app, _| {
                            app.settings_open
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
                    "opening the model preview must not write settings"
                );
                assert!(
                    !marker_path.exists(),
                    "opening the model preview must not trigger execution"
                );

                app_entity
                    .update(cx, |app, cx| {
                        let slot = Arc::clone(&app.session_slot);
                        app.navigate_home(&slot, cx);
                        app.active_session_id = None;
                        app.center_mode = CenterMode::Home;
                        app.sync_thread_model_picker(cx);
                    })
                    .expect("switch to unseeded Home");

                app_entity
                    .read_with(cx, |app, cx| {
                        let resolved = app
                            .thread_pane
                            .read(cx)
                            .effective_resolved_model()
                            .expect("unseeded home resolved");
                        assert_eq!(resolved.apply_scope, ModelApplyScope::HomeRoleDefault);
                        assert_eq!(
                            resolved.provider_source,
                            Some(ModelSelectionSource::ProviderDefault)
                        );
                        assert_eq!(
                            resolved.model_source,
                            Some(ModelSelectionSource::ProviderDefault)
                        );
                        assert!(!resolved.can_reset_to_default());
                    })
                    .expect("assert unseeded Home uses ProviderDefault");

                let _ = ui_tx_flow.try_send(BackendMsg::SelectSession(pm_sid_flow.clone()));
                wait_for_ui(cx, "select unseeded pm session", |cx| {
                    app_entity
                        .read_with(cx, |app, cx| {
                            app.active_session_id.as_deref() == Some(pm_sid_flow.as_str())
                                && app
                                    .thread_pane
                                    .read(cx)
                                    .effective_resolved_model()
                                    .is_some_and(|r| {
                                        r.apply_scope == ModelApplyScope::CurrentSession
                                            && r.model_source
                                                == Some(ModelSelectionSource::ProviderDefault)
                                    })
                        })
                        .unwrap_or(false)
                })
                .await;

                let gen_sid = rt_flow.block_on(async {
                    client_flow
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
                    client_flow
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
                    client_flow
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
                    let (gen_st, gen_body) = http_json(
                        &base_url_flow,
                        "POST",
                        "/api/sessions",
                        token,
                        Some(&json!({
                            "projectId": "proj-beta",
                            "role": "worker",
                            "provider": "codex",
                            "model": CODEX_MODEL,
                            "effort": "low",
                            "purpose": "general model source journey",
                            "title": "Journey General Session"
                        })),
                    );
                    assert!(
                        matches!(gen_st, 200 | 201),
                        "create general session: {gen_st} {gen_body}"
                    );
                    gen_body["sessionId"]
                        .as_str()
                        .or_else(|| gen_body["session"]["id"].as_str())
                        .expect("general session id")
                        .to_string()
                });

                wait_for_ui(cx, "seeded role defaults and general session hydrated", |cx| {
                    app_entity
                        .read_with(cx, |app, cx| {
                            app.sessions_meta.contains_key(&gen_sid)
                                && app
                                    .thread_pane
                                    .read(cx)
                                    .effective_resolved_model()
                                    .is_some_and(|r| {
                                        r.apply_scope == ModelApplyScope::CurrentSession
                                            && r.model_source
                                                == Some(ModelSelectionSource::RoleDefault)
                                            && r.effort_source
                                                == Some(ModelSelectionSource::RoleDefault)
                                    })
                        })
                        .unwrap_or(false)
                })
                .await;

                app_entity
                    .update(cx, |app, cx| {
                        app.thread_pane.update(cx, |pane, cx| {
                            let resolved = pane
                                .effective_resolved_model()
                                .expect("pm session resolved");
                            assert_eq!(resolved.apply_scope, ModelApplyScope::CurrentSession);
                            assert_eq!(
                                resolved.provider_source,
                                Some(ModelSelectionSource::Session)
                            );
                            assert_eq!(
                                resolved.model_source,
                                Some(ModelSelectionSource::RoleDefault)
                            );
                            assert_eq!(
                                resolved.effort_source,
                                Some(ModelSelectionSource::RoleDefault)
                            );
                            assert_eq!(resolved.availability, ModelAvailabilityStatus::Ready);
                            assert_eq!(
                                resolved.selection.as_ref().and_then(|s| s.model.as_deref()),
                                Some(CLAUDE_OPUS)
                            );
                            assert_eq!(
                                resolved.selection.as_ref().and_then(|s| s.effort.as_deref()),
                                Some("high")
                            );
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
                            let observed_resolved = pane
                                .effective_resolved_model()
                                .expect("active session resolved with observed");
                            assert_eq!(
                                observed_resolved
                                    .selection
                                    .as_ref()
                                    .and_then(|s| s.model.as_deref()),
                                Some(CLAUDE_OPUS)
                            );
                            assert_eq!(
                                observed_resolved.observed_model.as_deref(),
                                Some("claude-observed-after-turn")
                            );
                            pane.set_session_context_usage(None, None, false, cx);
                        });
                    })
                    .expect("assert active PM session inheritance and observed model");

                let _ = ui_tx_flow.try_send(BackendMsg::SelectSession(gen_sid.clone()));
                wait_for_ui(cx, "select general active session", |cx| {
                    app_entity
                        .read_with(cx, |app, cx| {
                            app.active_session_id.as_deref() == Some(gen_sid.as_str())
                                && app
                                    .thread_pane
                                    .read(cx)
                                    .effective_resolved_model()
                                    .is_some_and(|r| {
                                        r.apply_scope == ModelApplyScope::CurrentSession
                                            && r.selection
                                                .as_ref()
                                                .map(|s| s.provider.as_str())
                                                == Some("codex")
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
                            .expect("general session resolved");
                        assert_eq!(resolved.apply_scope, ModelApplyScope::CurrentSession);
                        assert_eq!(
                            resolved.provider_source,
                            Some(ModelSelectionSource::Session)
                        );
                        assert_eq!(resolved.model_source, Some(ModelSelectionSource::Session));
                        assert_eq!(resolved.effort_source, Some(ModelSelectionSource::Session));
                        assert_eq!(resolved.availability, ModelAvailabilityStatus::Ready);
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
                    .expect("assert general active session isolated from PM session");

                open_project_draft(cx, &app_entity, &ui_tx_flow, "proj-alpha");
                wait_for_ui(cx, "select proj-alpha", |cx| {
                    app_entity
                        .read_with(cx, |app, _| {
                            app.center_mode == CenterMode::Project
                                && app.active_session_id.is_none()
                                && app.active_project_id.as_deref() == Some("proj-alpha")
                        })
                        .unwrap_or(false)
                })
                .await;

                app_entity
                    .update(cx, |app, cx| {
                        app.thread_pane.update(cx, |pane, cx| {
                            let resolved = pane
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
                            pane.set_session_context_usage(
                                Some(1200),
                                Some(SessionContextUsageSummary {
                                    model: Some("claude-stale-draft-observed".to_string()),
                                    usage_status: "observed".to_string(),
                                    used_tokens: Some(1200),
                                    ..Default::default()
                                }),
                                false,
                                cx,
                            );
                            let draft_with_stale = pane
                                .effective_resolved_model()
                                .expect("proj-alpha draft with stale usage");
                            assert_eq!(
                                draft_with_stale.observed_model, None,
                                "draft mode must not show stale observed model from previous session"
                            );
                            pane.set_session_context_usage(None, None, false, cx);
                        });
                    })
                    .expect("assert proj-alpha default and draft observed-model guard");

                app_entity
                    .update(cx, |app, cx| {
                        app.thread_pane.update(cx, |pane, cx| {
                            pane.select_model_option(
                                ModelSelection {
                                    provider: "claude".into(),
                                    model: Some(CLAUDE_FAST.into()),
                                    effort: Some("high".into()),
                                    service_tier: None,
                                },
                                cx,
                            );
                        });
                    })
                    .expect("select proj-alpha draft with unsupported effort tier");

                wait_for_ui(cx, "proj-alpha saved draft source and clamped effort", |cx| {
                    app_entity
                        .read_with(cx, |app, cx| {
                            app.thread_pane
                                .read(cx)
                                .effective_resolved_model()
                                .is_some_and(|r| {
                                    r.model_source == Some(ModelSelectionSource::SavedDraft)
                                        && r.can_reset_to_default()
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
                            .expect("clamped saved draft resolved");
                        assert_eq!(resolved.effort_clamp, Some(EffortClampReason::Exact));
                        let draft_wire = app
                            .draft_model_slot
                            .lock()
                            .expect("draft_model")
                            .clone()
                            .expect("draft_model set");
                        assert_eq!(draft_wire.model.as_deref(), Some(CLAUDE_FAST));
                        assert_eq!(draft_wire.effort.as_deref(), Some("medium"));
                    })
                    .expect("assert saved draft clamped wire effort");

                open_project_draft(cx, &app_entity, &ui_tx_flow, "proj-beta");
                wait_for_ui(cx, "select proj-beta", |cx| {
                    app_entity
                        .read_with(cx, |app, _| {
                            app.center_mode == CenterMode::Project
                                && app.active_session_id.is_none()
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
                        assert!(!resolved.can_reset_to_default());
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

                open_project_draft(cx, &app_entity, &ui_tx_flow, "proj-alpha");
                wait_for_ui(cx, "return to proj-alpha", |cx| {
                    app_entity
                        .read_with(cx, |app, _| {
                            app.center_mode == CenterMode::Project
                                && app.active_session_id.is_none()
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

                wait_for_ui(
                    cx,
                    "mixed source model=ProjectDefault effort=RoleDefault clamped",
                    |cx| {
                        app_entity
                            .read_with(cx, |app, cx| {
                                app.thread_pane
                                    .read(cx)
                                    .effective_resolved_model()
                                    .is_some_and(|r| {
                                        r.model_source
                                            == Some(ModelSelectionSource::ProjectDefault)
                                            && r.effort_source
                                                == Some(ModelSelectionSource::RoleDefault)
                                            && r.selection
                                                .as_ref()
                                                .and_then(|s| s.model.as_deref())
                                                == Some(CLAUDE_FAST)
                                            && r.selection
                                                .as_ref()
                                                .and_then(|s| s.effort.as_deref())
                                                == Some("medium")
                                    })
                            })
                            .unwrap_or(false)
                    },
                )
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

                let snap_before_disable = rt_flow
                    .block_on(client_flow.get_snapshot())
                    .expect("snapshot before disable");
                rt_flow
                    .block_on(client_flow.patch_settings(&json!({
                        "providers": { "disabled": ["claude"] }
                    })))
                    .expect("disable only claude while codex remains enabled");

                wait_for_ui(cx, "claude-only disabled settings received", |cx| {
                    app_entity
                        .read_with(cx, |app, _| {
                            app.center_mode == CenterMode::Project
                                && app.active_session_id.is_none()
                                && app.active_project_id.as_deref() == Some("proj-alpha")
                                && app.is_provider_disabled("claude")
                                && !app.is_provider_disabled("codex")
                        })
                        .unwrap_or(false)
                })
                .await;

                app_entity
                    .update(cx, |app, cx| {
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
                        assert_eq!(app.setup_state.ready_provider_names, vec!["Codex".to_string()]);
                        assert_eq!(app.setup_state.role_model_previews.len(), 3);
                        for preview in &app.setup_state.role_model_previews {
                            assert_eq!(
                                preview
                                    .resolved
                                    .selection
                                    .as_ref()
                                    .map(|s| s.provider.as_str()),
                                Some("claude"),
                                "disabled explicit primary must not swap to codex in setup: {preview:?}"
                            );
                            assert_eq!(
                                preview.resolved.provider_source,
                                Some(ModelSelectionSource::RoleDefault),
                                "disabled explicit primary must preserve RoleDefault source in setup: {preview:?}"
                            );
                            assert_eq!(
                                preview.resolved.availability,
                                ModelAvailabilityStatus::ProviderDisabled,
                                "disabled explicit primary must report ProviderDisabled in setup: {preview:?}"
                            );
                            assert!(!preview.value_summary.to_ascii_lowercase().contains("codex"));
                        }
                        cx.notify();
                    })
                    .expect("assert Setup keeps disabled explicit primary when alternative is ready");

                rt_flow
                    .block_on(client_flow.patch_settings(&json!({
                        "providers": { "disabled": ["claude", "codex"] }
                    })))
                    .expect("disable claude and codex");

                wait_for_ui(cx, "disabled providers settings received", |cx| {
                    app_entity
                        .read_with(cx, |app, _| {
                            app.center_mode == CenterMode::Project
                                && app.active_session_id.is_none()
                                && app.active_project_id.as_deref() == Some("proj-alpha")
                                && app.is_provider_disabled("claude")
                                && app.is_provider_disabled("codex")
                        })
                        .unwrap_or(false)
                })
                .await;

                app_entity
                    .update(cx, |app, cx| {
                        let resolved = app
                            .thread_pane
                            .read(cx)
                            .effective_resolved_model()
                            .expect("disabled inherited resolved");
                        let enabled_provider_ids: Vec<&str> = app
                            .picker_providers
                            .iter()
                            .filter(|p| !app.is_provider_disabled(&p.id))
                            .map(|p| p.id.as_str())
                            .collect();
                        let provider_statuses: Vec<(&str, bool, Option<&str>, usize)> = app
                            .picker_providers
                            .iter()
                            .map(|p| {
                                (
                                    p.id.as_str(),
                                    app.is_provider_disabled(&p.id),
                                    p.discovery_status.as_deref(),
                                    p.models.len(),
                                )
                            })
                            .collect();
                        let observed_state = format!(
                            "scope=({:?}, session_active={}, project={:?}, apply_scope={:?}) flags=(catalog_loaded={}, claude_disabled={}, codex_disabled={}, can_reset={}) sources=(provider={:?}, model={:?}, effort={:?}, clamp={:?}) status=(availability={:?}, selected_provider={:?}, selected_model={:?}, selected_effort={:?}, enabled_providers={:?}, providers={:?})",
                            app.center_mode,
                            app.active_session_id.is_some(),
                            app.active_project_id.as_deref(),
                            resolved.apply_scope,
                            app.picker_catalog_loaded,
                            app.is_provider_disabled("claude"),
                            app.is_provider_disabled("codex"),
                            resolved.can_reset_to_default(),
                            resolved.provider_source,
                            resolved.model_source,
                            resolved.effort_source,
                            resolved.effort_clamp,
                            resolved.availability,
                            resolved.selection.as_ref().map(|s| s.provider.as_str()),
                            resolved.selection.as_ref().and_then(|s| s.model.as_deref()),
                            resolved.selection.as_ref().and_then(|s| s.effort.as_deref()),
                            enabled_provider_ids,
                            provider_statuses,
                        );
                        assert_eq!(
                            resolved.apply_scope,
                            ModelApplyScope::ProjectDraft,
                            "proj-alpha disabled resolution scope mismatch: {observed_state}"
                        );
                        assert_eq!(
                            resolved.availability,
                            ModelAvailabilityStatus::ProviderDisabled,
                            "proj-alpha inherited disabled role provider did not resolve to ProviderDisabled: {observed_state}"
                        );
                        assert!(
                            resolved.availability.is_unverified_or_blocked(),
                            "proj-alpha disabled availability must be blocked: {observed_state}"
                        );
                        assert_ne!(
                            resolved.provider_source,
                            Some(ModelSelectionSource::ProviderDefault),
                            "disabled role provider must not silently fall back to another enabled provider: {observed_state}"
                        );
                        assert!(
                            resolved
                                .selection
                                .as_ref()
                                .is_none_or(|s| s.provider.eq_ignore_ascii_case("claude")),
                            "disabled role provider must not silently substitute another provider: {observed_state}"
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
                        assert!(app.setup_state.ready_provider_names.is_empty());
                        assert!(app.setup_state.role_model_previews.is_empty());
                        cx.notify();
                    })
                    .expect("assert ThreadPane disabled inheritance and Setup all-disabled guard");

                rt_flow
                    .block_on(client_flow.patch_settings(&json!({
                        "providers": { "disabled": [] }
                    })))
                    .expect("re-enable claude and codex");

                wait_for_ui(cx, "re-enabled providers settings received", |cx| {
                    app_entity
                        .read_with(cx, |app, _| {
                            app.center_mode == CenterMode::Project
                                && app.active_session_id.is_none()
                                && app.active_project_id.as_deref() == Some("proj-alpha")
                                && !app.is_provider_disabled("claude")
                                && !app.is_provider_disabled("codex")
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
                            .expect("re-enabled proj-alpha resolved");
                        assert_eq!(resolved.apply_scope, ModelApplyScope::ProjectDraft);
                        assert_eq!(resolved.availability, ModelAvailabilityStatus::Ready);
                        assert_eq!(
                            resolved.provider_source,
                            Some(ModelSelectionSource::RoleDefault)
                        );
                        assert_eq!(
                            resolved.model_source,
                            Some(ModelSelectionSource::ProjectDefault)
                        );
                        assert_eq!(
                            resolved.effort_source,
                            Some(ModelSelectionSource::RoleDefault)
                        );
                        assert_eq!(
                            resolved.selection.as_ref().map(|s| s.provider.as_str()),
                            Some("claude")
                        );
                        assert_eq!(
                            resolved.selection.as_ref().and_then(|s| s.model.as_deref()),
                            Some(CLAUDE_FAST)
                        );
                        assert_eq!(
                            resolved.selection.as_ref().and_then(|s| s.effort.as_deref()),
                            Some("medium")
                        );
                    })
                    .expect("assert proj-alpha restored after re-enabling providers");

                let snap_after_reenable = rt_flow
                    .block_on(client_flow.get_snapshot())
                    .expect("snapshot after re-enable");
                assert_eq!(
                    snap_before_disable.settings["providers"]["pm"],
                    snap_after_reenable.settings["providers"]["pm"],
                    "disabling provider must not substitute role defaults"
                );

                app_entity
                    .update(cx, |app, cx| {
                        app.setup_state.status = Some(SetupStatusResponse {
                            checked_at: None,
                            setup_completed: false,
                            setup: None,
                            ready: true,
                            checks: vec![
                                make_setup_check("claude", "Claude", false),
                                make_setup_check("codex", "Codex", true),
                            ],
                            warnings: Vec::new(),
                        });
                        app.sync_setup_model_preview();
                        assert_eq!(app.setup_state.ready_provider_names, vec!["Codex".to_string()]);
                        assert_eq!(app.setup_state.role_model_previews.len(), 3);
                        for preview in &app.setup_state.role_model_previews {
                            assert_eq!(
                                preview
                                    .resolved
                                    .selection
                                    .as_ref()
                                    .map(|s| s.provider.as_str()),
                                Some("claude"),
                                "unready explicit primary must not swap to codex in setup: {preview:?}"
                            );
                            assert_eq!(
                                preview.resolved.provider_source,
                                Some(ModelSelectionSource::RoleDefault),
                                "unready explicit primary must preserve RoleDefault source in setup: {preview:?}"
                            );
                            assert_eq!(
                                preview.resolved.availability,
                                ModelAvailabilityStatus::ProviderNotReady,
                                "unready explicit primary must report ProviderNotReady in setup: {preview:?}"
                            );
                            assert!(preview.resolved.availability.is_unverified_or_blocked());
                            assert!(!preview.value_summary.to_ascii_lowercase().contains("codex"));
                            let runtime_role = app.resolve_role_default_with_source(preview.role_key);
                            assert_eq!(
                                runtime_role.selection.as_ref().map(|s| s.provider.as_str()),
                                Some("claude"),
                                "runtime and setup preview provider must align for {}",
                                preview.role_key
                            );
                        }

                        let orig_providers = app.picker_providers.clone();
                        app.picker_providers.retain(|p| p.id != "claude");
                        app.sync_thread_model_picker(cx);
                        let missing_runtime = app
                            .thread_pane
                            .read(cx)
                            .effective_resolved_model()
                            .expect("thread pane missing primary");
                        assert_eq!(
                            missing_runtime.selection.as_ref().map(|s| s.provider.as_str()),
                            Some("claude"),
                            "missing explicit primary must not swap to codex at runtime: {missing_runtime:?}"
                        );
                        assert_eq!(
                            missing_runtime.provider_source,
                            Some(ModelSelectionSource::RoleDefault),
                            "missing explicit primary must keep RoleDefault at runtime: {missing_runtime:?}"
                        );
                        assert_eq!(
                            missing_runtime.availability,
                            ModelAvailabilityStatus::ProviderNotReady,
                            "missing non-disabled primary must report ProviderNotReady at runtime: {missing_runtime:?}"
                        );
                        app.picker_providers = orig_providers.clone();
                        app.sync_thread_model_picker(cx);

                        if let Some(p) = app.picker_providers.iter_mut().find(|p| p.id == "claude")
                        {
                            p.models.retain(|m| m.id != CLAUDE_FAST);
                        }
                        app.sync_thread_model_picker(cx);
                        let unsupported = app
                            .thread_pane
                            .read(cx)
                            .effective_resolved_model()
                            .expect("thread pane unsupported model");
                        assert!(
                            matches!(
                                unsupported.availability,
                                ModelAvailabilityStatus::UnsupportedModel { .. }
                            ),
                            "{:?}",
                            unsupported.availability
                        );
                        assert!(unsupported.availability.is_unverified_or_blocked());

                        if let Some(p) = app.picker_providers.iter_mut().find(|p| p.id == "claude")
                        {
                            p.models.clear();
                            p.discovery_status = Some("failed".into());
                            p.discovery_error = Some("cli offline".into());
                        }
                        app.sync_thread_model_picker(cx);
                        let failed = app
                            .thread_pane
                            .read(cx)
                            .effective_resolved_model()
                            .expect("thread pane discovery failed");
                        assert!(
                            matches!(
                                failed.availability,
                                ModelAvailabilityStatus::DiscoveryFailed { .. }
                            ),
                            "{:?}",
                            failed.availability
                        );
                        assert!(failed.availability.is_unverified_or_blocked());

                        app.picker_providers = orig_providers;
                        app.sync_thread_model_picker(cx);
                        let restored = app
                            .thread_pane
                            .read(cx)
                            .effective_resolved_model()
                            .expect("thread pane restored");
                        assert_eq!(restored.availability, ModelAvailabilityStatus::Ready);
                    })
                    .expect("assert ThreadPane unsupported and discovery-failed guards");

                rt_flow.block_on(async {
                    let deadline = Instant::now() + Duration::from_secs(10);
                    loop {
                        let snap = client_flow
                            .get_snapshot()
                            .await
                            .expect("snapshot while waiting for af.stage_models");
                        if is_capability_available(
                            snap.capabilities.as_ref(),
                            CapabilityId::AfStageModels,
                        ) {
                            break;
                        }
                        assert!(
                            Instant::now() < deadline,
                            "timed out waiting for af.stage_models capability: {:?}",
                            snap.capabilities
                        );
                        tokio::time::sleep(Duration::from_millis(50)).await;
                    }
                });
                backend_flow.refresh_snapshot();
                wait_for_ui_diag(
                    cx,
                    "app capabilities include af.stage_models",
                    |cx| {
                        app_entity
                            .read_with(cx, |app, _| {
                                is_capability_available(
                                    app.capabilities.as_ref(),
                                    CapabilityId::AfStageModels,
                                )
                            })
                            .unwrap_or(false)
                    },
                    |cx| {
                        app_entity
                            .read_with(cx, |app, _| format!("{:?}", app.capabilities))
                            .unwrap_or_else(|_| "app_entity unavailable".to_string())
                    },
                )
                .await;

                let _ = ui_tx_flow.try_send(BackendMsg::OpenAfStartModal {
                    project_id: "proj-alpha".to_string(),
                });
                wait_for_ui_diag(
                    cx,
                    "open af start modal with real server capabilities",
                    |cx| {
                        app_entity
                            .read_with(cx, |app, cx| {
                                app.show_af_start_modal
                                    && app.af_start_modal.read(cx).state.capabilities.is_some()
                            })
                            .unwrap_or(false)
                    },
                    |cx| {
                        app_entity
                            .read_with(cx, |app, cx| {
                                let state = &app.af_start_modal.read(cx).state;
                                let preview = state.resolve_execution_preview();
                                format!(
                                    "show_af_start_modal={} {}",
                                    app.show_af_start_modal,
                                    af_start_diag(state, &preview)
                                )
                            })
                            .unwrap_or_else(|_| "app_entity unavailable".to_string())
                    },
                )
                .await;

                let (stage_models_available, high_req, manual_req, reset_req) = app_entity
                    .update(cx, |app, cx| {
                        let stage_models_available = is_capability_available(
                            app.capabilities.as_ref(),
                            CapabilityId::AfStageModels,
                        );
                        app.af_start_modal.update(cx, |modal, cx| {
                            let core_default = modal
                                .state
                                .workflow_defaults
                                .get("core-stage1")
                                .expect("core-stage1 workflow default synced");
                            assert_eq!(core_default.provider.as_deref(), Some("claude"));
                            assert_eq!(core_default.model.as_deref(), Some(CLAUDE_OPUS));
                            assert_eq!(core_default.effort.as_deref(), Some("high"));
                            let work_step = core_default
                                .steps
                                .get("work")
                                .expect("core-stage1 work step override synced");
                            assert_eq!(work_step.model.as_deref(), Some(CLAUDE_FAST));
                            assert_eq!(work_step.effort.as_deref(), Some("medium"));

                            modal.state.select_composition("core-stage1".to_string());
                            assert_eq!(
                                modal.state.stage_models_available(),
                                stage_models_available,
                                "start modal and app disagree on af.stage_models"
                            );
                            let preview = modal.state.resolve_execution_preview();
                            let preview_diag = af_start_diag(&modal.state, &preview);
                            assert_eq!(
                                preview.apply_scope,
                                ModelApplyScope::ThisRun,
                                "initial af start scope mismatch: {preview_diag}"
                            );
                            assert_eq!(
                                preview.wire_provider,
                                "claude",
                                "initial af start wire provider mismatch: {preview_diag}"
                            );
                            assert!(
                                !preview.can_reset_to_default,
                                "initial af start must not offer reset: {preview_diag}"
                            );
                            if stage_models_available {
                                assert_eq!(
                                    preview.model.as_deref(),
                                    Some(CLAUDE_OPUS),
                                    "stage-models enabled preview model mismatch: {preview_diag}"
                                );
                                assert_eq!(
                                    preview.effort.as_deref(),
                                    Some("high"),
                                    "stage-models enabled preview effort mismatch: {preview_diag}"
                                );
                                assert_eq!(
                                    preview.model_source,
                                    Some(ModelSelectionSource::WorkflowDefault),
                                    "stage-models enabled preview model_source mismatch: {preview_diag}"
                                );
                                assert_eq!(
                                    preview.effort_source,
                                    Some(ModelSelectionSource::WorkflowDefault),
                                    "stage-models enabled preview effort_source mismatch: {preview_diag}"
                                );
                                assert_eq!(
                                    preview.availability,
                                    ModelAvailabilityStatus::Ready,
                                    "stage-models enabled preview availability mismatch: {preview_diag}"
                                );
                                assert!(
                                    preview.step_overrides.iter().any(|(k, _)| k == "work"),
                                    "stage-models enabled step_overrides missing work: {preview_diag}"
                                );
                            } else {
                                assert_eq!(
                                    modal.state.model_source,
                                    AfStartModelSource::None,
                                    "gated server must not auto-apply workflow default: {preview_diag}"
                                );
                                assert_eq!(
                                    preview.model,
                                    None,
                                    "gated server preview model must stay None: {preview_diag}"
                                );
                                assert_eq!(
                                    preview.effort,
                                    None,
                                    "gated server preview effort must stay None: {preview_diag}"
                                );
                                assert_eq!(
                                    preview.provider_source,
                                    ModelSelectionSource::ProviderDefault,
                                    "gated server preview provider_source mismatch: {preview_diag}"
                                );
                                assert_eq!(
                                    preview.model_source,
                                    None,
                                    "gated server preview model_source must stay None: {preview_diag}"
                                );
                                assert_eq!(
                                    preview.effort_source,
                                    None,
                                    "gated server preview effort_source must stay None: {preview_diag}"
                                );
                                assert_eq!(
                                    preview.availability,
                                    ModelAvailabilityStatus::UseProviderDefault,
                                    "gated server preview availability mismatch: {preview_diag}"
                                );
                                assert!(
                                    preview.step_overrides.is_empty(),
                                    "step overrides must stay hidden when real server lacks AfStageModels: {preview_diag}"
                                );
                            }

                            modal.state.select_model(Some(CLAUDE_OPUS.to_string()));
                            modal.state.select_effort(Some("high".to_string()));
                            let high_preview = modal.state.resolve_execution_preview();
                            let high_diag = af_start_diag(&modal.state, &high_preview);
                            assert_eq!(
                                high_preview.model.as_deref(),
                                Some(CLAUDE_OPUS),
                                "explicit opus preview model mismatch: {high_diag}"
                            );
                            assert_eq!(
                                high_preview.effort.as_deref(),
                                Some("high"),
                                "explicit high preview effort mismatch: {high_diag}"
                            );
                            assert_eq!(
                                high_preview.model_source,
                                Some(ModelSelectionSource::RunManualOverride),
                                "explicit opus preview model_source mismatch: {high_diag}"
                            );
                            assert_eq!(
                                high_preview.effort_source,
                                Some(ModelSelectionSource::RunManualOverride),
                                "explicit high preview effort_source mismatch: {high_diag}"
                            );
                            assert_eq!(
                                high_preview.availability,
                                ModelAvailabilityStatus::Ready,
                                "explicit opus preview availability mismatch: {high_diag}"
                            );
                            assert!(
                                high_preview.can_reset_to_default,
                                "explicit opus preview must allow reset: {high_diag}"
                            );
                            modal
                                .state
                                .title_composer
                                .replace_text_in_range(None, "journey-high-explicit");
                            let high_req = modal
                                .state
                                .build_request()
                                .expect("build explicit high effort request");
                            assert_eq!(high_req.provider, "claude");
                            assert_eq!(high_req.model.as_deref(), Some(CLAUDE_OPUS));
                            assert_eq!(high_req.effort.as_deref(), Some("worker=high"));
                            assert_eq!(high_req.managed, Some(true));

                            modal.state.select_model(Some(CLAUDE_FAST.to_string()));
                            modal.state.select_effort(Some("low".to_string()));
                            let manual_preview = modal.state.resolve_execution_preview();
                            let manual_diag = af_start_diag(&modal.state, &manual_preview);
                            assert_eq!(
                                manual_preview.model.as_deref(),
                                Some(CLAUDE_FAST),
                                "manual override preview model mismatch: {manual_diag}"
                            );
                            assert_eq!(
                                manual_preview.effort.as_deref(),
                                Some("low"),
                                "manual override preview effort mismatch: {manual_diag}"
                            );
                            assert_eq!(
                                manual_preview.model_source,
                                Some(ModelSelectionSource::RunManualOverride),
                                "manual override preview model_source mismatch: {manual_diag}"
                            );
                            assert!(
                                manual_preview.can_reset_to_default,
                                "manual override preview must allow reset: {manual_diag}"
                            );
                            modal
                                .state
                                .title_composer
                                .replace_text_in_range(None, "journey-manual-override");
                            let manual_req = modal
                                .state
                                .build_request()
                                .expect("build manual override request");
                            assert_eq!(manual_req.provider, "claude");
                            assert_eq!(manual_req.model.as_deref(), Some(CLAUDE_FAST));
                            assert_eq!(manual_req.effort.as_deref(), Some("worker=low"));
                            assert_eq!(manual_req.managed, Some(true));

                            modal.state.reset_to_workflow_default();
                            let reset_preview = modal.state.resolve_execution_preview();
                            let reset_diag = af_start_diag(&modal.state, &reset_preview);
                            assert!(
                                !reset_preview.can_reset_to_default,
                                "reset preview must clear can_reset_to_default: {reset_diag}"
                            );
                            modal
                                .state
                                .title_composer
                                .replace_text_in_range(None, "journey-reset-default");
                            let reset_req = modal
                                .state
                                .build_request()
                                .expect("build reset default request");
                            if stage_models_available {
                                assert_eq!(
                                    modal.state.model_source,
                                    AfStartModelSource::WorkflowDefault,
                                    "reset model_source mismatch: {reset_diag}"
                                );
                                assert_eq!(
                                    reset_preview.model.as_deref(),
                                    Some(CLAUDE_OPUS),
                                    "reset preview model mismatch: {reset_diag}"
                                );
                                assert_eq!(
                                    reset_preview.effort.as_deref(),
                                    Some("high"),
                                    "reset preview effort mismatch: {reset_diag}"
                                );
                                assert_eq!(reset_req.model.as_deref(), Some(CLAUDE_OPUS));
                                assert_eq!(reset_req.effort.as_deref(), Some("worker=high"));
                                assert_eq!(reset_req.managed, Some(true));
                            } else {
                                assert_eq!(
                                    modal.state.model_source,
                                    AfStartModelSource::None,
                                    "gated reset model_source mismatch: {reset_diag}"
                                );
                                assert_eq!(
                                    reset_preview.model,
                                    None,
                                    "gated reset preview model mismatch: {reset_diag}"
                                );
                                assert_eq!(
                                    reset_preview.effort,
                                    None,
                                    "gated reset preview effort mismatch: {reset_diag}"
                                );
                                assert_eq!(
                                    reset_preview.provider_source,
                                    ModelSelectionSource::ProviderDefault,
                                    "gated reset preview provider_source mismatch: {reset_diag}"
                                );
                                assert_eq!(
                                    reset_preview.model_source,
                                    None,
                                    "gated reset preview model_source mismatch: {reset_diag}"
                                );
                                assert_eq!(
                                    reset_preview.availability,
                                    ModelAvailabilityStatus::UseProviderDefault,
                                    "gated reset preview availability mismatch: {reset_diag}"
                                );
                                assert_eq!(reset_req.provider, "claude");
                                assert_eq!(reset_req.model, None);
                                assert_eq!(reset_req.effort, None);
                                assert_eq!(reset_req.managed, None);
                            }

                            let settings_snapshot_before_errors =
                                modal.state.workflow_defaults.clone();
                            let orig_catalog = modal.state.picker_providers.clone();
                            modal
                                .state
                                .select_provider(AfStartProviderChoice::Provider("codex".into()));
                            let hidden_preview = modal.state.resolve_execution_preview();
                            let hidden_diag = af_start_diag(&modal.state, &hidden_preview);
                            assert_eq!(
                                hidden_preview.availability,
                                ModelAvailabilityStatus::ExplicitModelNotApplied,
                                "codex explicit-model-not-applied mismatch: {hidden_diag}"
                            );
                            assert_eq!(
                                hidden_preview.model,
                                None,
                                "codex hidden model mismatch: {hidden_diag}"
                            );

                            modal
                                .state
                                .set_runner_catalog(orig_catalog.clone(), |id| id == "codex");
                            let disabled_hidden_preview = modal.state.resolve_execution_preview();
                            let disabled_hidden_diag =
                                af_start_diag(&modal.state, &disabled_hidden_preview);
                            assert_eq!(
                                disabled_hidden_preview.availability,
                                ModelAvailabilityStatus::ProviderDisabled,
                                "codex disabled preview mismatch: {disabled_hidden_diag}"
                            );
                            assert!(
                                modal.state.build_request().is_err(),
                                "codex disabled request must fail: {disabled_hidden_diag}"
                            );

                            modal.state.set_runner_catalog(orig_catalog.clone(), |_| false);
                            modal.state.reset_to_workflow_default();
                            modal
                                .state
                                .set_runner_catalog(orig_catalog.clone(), |id| id == "claude");
                            let disabled_preview = modal.state.resolve_execution_preview();
                            let disabled_diag = af_start_diag(&modal.state, &disabled_preview);
                            assert_eq!(
                                disabled_preview.availability,
                                ModelAvailabilityStatus::ProviderDisabled,
                                "claude disabled preview mismatch: {disabled_diag}"
                            );
                            assert!(
                                modal.state.build_request().is_err(),
                                "claude disabled request must fail: {disabled_diag}"
                            );

                            modal.state.set_runner_catalog(orig_catalog.clone(), |_| false);
                            if modal.state.selected_model.is_none() {
                                modal.state.select_model(Some(CLAUDE_OPUS.to_string()));
                            }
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
                            let unsupported_diag =
                                af_start_diag(&modal.state, &unsupported_preview);
                            assert!(
                                matches!(
                                    unsupported_preview.availability,
                                    ModelAvailabilityStatus::UnsupportedModel { .. }
                                ),
                                "missing model must surface UnsupportedModel: {unsupported_diag}"
                            );
                            assert!(
                                modal.state.build_request().is_err(),
                                "missing model request must fail: {unsupported_diag}"
                            );

                            let mut failed_catalog = orig_catalog.clone();
                            if let Some(p) = failed_catalog.iter_mut().find(|p| p.id == "claude") {
                                p.models.clear();
                                p.discovery_status = Some("failed".into());
                                p.discovery_error = Some("cli offline".into());
                            }
                            modal.state.set_runner_catalog(failed_catalog, |_| false);
                            let failed_preview = modal.state.resolve_execution_preview();
                            let failed_diag = af_start_diag(&modal.state, &failed_preview);
                            assert!(
                                matches!(
                                    failed_preview.availability,
                                    ModelAvailabilityStatus::DiscoveryFailed { .. }
                                ),
                                "DiscoveryFailed must take precedence without manual reset: {failed_diag}"
                            );

                            modal.state.set_runner_catalog(orig_catalog, |_| false);
                            modal.state.reset_to_workflow_default();
                            assert_eq!(
                                modal.state.workflow_defaults,
                                settings_snapshot_before_errors
                            );
                            cx.notify();
                            (stage_models_available, high_req, manual_req, reset_req)
                        })
                    })
                    .expect("verify workflow defaults, manual override, reset, and error guards");
                capture_stage_frame(cx, any_win, "af-start-modal-source").await;

                let _ = std::fs::remove_file(&marker_path);
                let high_outcome = rt_flow
                    .block_on(client_flow.start_af_run(&high_req))
                    .expect("start explicit high effort run");
                assert!(
                    matches!(high_outcome, AfStartRunOutcome::Started(ref op) if op.code == 0),
                    "expected explicit high effort run to start cleanly, got {high_outcome:?}"
                );
                let high_log =
                    std::fs::read_to_string(&marker_path).expect("read explicit high start args");
                let high_argv: Vec<&str> = high_log.lines().collect();
                assert!(
                    high_argv
                        .windows(2)
                        .any(|p| p == ["--provider", "claude"]),
                    "high_req missing --provider claude: {high_argv:?}"
                );
                assert!(
                    high_argv
                        .windows(2)
                        .any(|p| p == ["--model", &format!("worker=claude:{CLAUDE_OPUS}")]),
                    "high_req missing opus worker model: {high_argv:?}"
                );
                assert!(
                    high_argv
                        .windows(2)
                        .any(|p| p == ["--effort", "worker=high"]),
                    "high_req missing worker=high effort: {high_argv:?}"
                );
                assert!(
                    high_argv.contains(&"--managed"),
                    "high_req missing --managed: {high_argv:?}"
                );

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
                    "manual_req missing --provider claude: {manual_argv:?}"
                );
                assert!(
                    manual_argv
                        .windows(2)
                        .any(|p| p == ["--model", &format!("worker=claude:{CLAUDE_FAST}")]),
                    "manual_req missing fast worker model: {manual_argv:?}"
                );
                assert!(
                    manual_argv
                        .windows(2)
                        .any(|p| p == ["--effort", "worker=low"]),
                    "manual_req missing worker=low effort: {manual_argv:?}"
                );
                assert!(
                    manual_argv.contains(&"--managed"),
                    "manual_req missing --managed: {manual_argv:?}"
                );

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
                    "reset_req missing --provider claude: {reset_argv:?}"
                );
                if stage_models_available {
                    assert!(
                        reset_argv
                            .windows(2)
                            .any(|p| p == ["--model", &format!("worker=claude:{CLAUDE_OPUS}")]),
                        "reset_req missing opus worker model: {reset_argv:?}"
                    );
                    assert!(
                        reset_argv
                            .windows(2)
                            .any(|p| p == ["--effort", "worker=high"]),
                        "reset_req missing worker=high effort: {reset_argv:?}"
                    );
                    assert!(
                        reset_argv
                            .windows(2)
                            .any(|p| p == ["--model", &format!("work=claude:{CLAUDE_FAST}")]),
                        "reset_req missing work step model: {reset_argv:?}"
                    );
                    assert!(
                        reset_argv
                            .windows(2)
                            .any(|p| p == ["--effort", "work=medium"]),
                        "reset_req missing work step effort: {reset_argv:?}"
                    );
                    assert!(
                        reset_argv.contains(&"--managed"),
                        "reset_req missing --managed: {reset_argv:?}"
                    );
                } else {
                    assert!(
                        !reset_argv.contains(&"--model"),
                        "gated reset_req must not pass explicit --model: {reset_argv:?}"
                    );
                    assert!(
                        !reset_argv.contains(&"--effort"),
                        "gated reset_req must not pass explicit --effort: {reset_argv:?}"
                    );
                    assert!(
                        !reset_argv.contains(&"--managed"),
                        "gated reset_req must not pass --managed without explicit model: {reset_argv:?}"
                    );
                    assert!(
                        !reset_argv.iter().any(|arg| arg.contains("work=")),
                        "unexpected step override arg without AfStageModels capability: {reset_argv:?}"
                    );
                }

                let _ = std::fs::remove_file(&marker_path);
                let bad_model = "claude-unsupported-journey-model";
                let mut unsupported_req = high_req.clone();
                assert_eq!(
                    unsupported_req.managed,
                    Some(true),
                    "unsupported_req must preserve managed=Some(true) from positive control high_req"
                );
                assert_eq!(
                    unsupported_req.effort.as_deref(),
                    Some("worker=high"),
                    "unsupported_req must preserve valid effort from positive control high_req"
                );
                unsupported_req.model = Some(bad_model.to_string());
                let unsupported_result = rt_flow.block_on(client_flow.start_af_run(&unsupported_req));
                match unsupported_result {
                    Ok(AfStartRunOutcome::Refused {
                        diagnostic,
                        stdout,
                        stderr,
                        ..
                    }) => {
                        let refusal_text = format!("{diagnostic:?}\n{stdout}\n{stderr}");
                        assert!(
                            refusal_text.contains(bad_model),
                            "refusal must name unsupported explicit model '{bad_model}', got: {refusal_text}"
                        );
                    }
                    Err(DeskError::HttpStatus {
                        status: 409,
                        message,
                    }) => {
                        let body: Value =
                            serde_json::from_str(&message).expect("parse 409 error json");
                        assert_eq!(
                            body["error"]["code"].as_str(),
                            Some("model_not_allowed"),
                            "expected model_not_allowed for unsupported explicit model '{bad_model}', got: {message}"
                        );
                    }
                    Err(DeskError::HttpStatus {
                        status: 400 | 422,
                        message,
                    }) => {
                        assert!(
                            message.contains(bad_model),
                            "error body must name unsupported explicit model '{bad_model}', got: {message}"
                        );
                    }
                    other => panic!(
                        "server must reject unsupported explicit model '{bad_model}' on managed request, got {other:?}"
                    ),
                }
                assert!(
                    !marker_path.exists(),
                    "unsupported explicit model must not execute fake af"
                );

                app_entity
                    .update(cx, |app, cx| {
                        app.show_af_start_modal = false;
                        cx.notify();
                    })
                    .expect("close start modal");

                if let Ok(mut guard) = server_guard_exit.lock()
                    && let Some(mut running) = guard.take()
                {
                    running.shutdown();
                }
                let (restarted_url, restarted_guard) = start_isolated_desk_server(
                    &root_flow,
                    &data_dir_flow,
                    &fake_host_home_flow,
                    &af_bin_flow,
                    token,
                    None,
                );
                if let Ok(mut guard) = server_guard_exit.lock() {
                    *guard = Some(restarted_guard);
                }
                let restarted_client = rt_flow.block_on(async {
                    let health = DeskClient::probe_health(&restarted_url)
                        .await
                        .expect("probe_health after restart");
                    assert!(health.ok, "restarted server health not ok: {health:?}");
                    DeskClient::new(DeskConfig::new(&restarted_url, token).expect("DeskConfig"))
                        .expect("restarted DeskClient")
                });
                let gen_before = backend_flow.connection_generation();
                backend_flow.connect_client(restarted_client.clone());

                wait_for_ui_diag(
                    cx,
                    "reconnected after server restart",
                    |cx| {
                        backend_flow.connection_generation() > gen_before
                            && app_entity
                                .read_with(cx, |app, _| {
                                    app.quota_connection_generation.load(Ordering::Acquire)
                                        == backend_flow.connection_generation()
                                        && app.surface_state.can_start_work()
                                        && app.has_project("proj-alpha")
                                        && app.has_project("proj-beta")
                                        && app.sessions_meta.contains_key(&pm_sid_flow)
                                        && app.sessions_meta.contains_key(&gen_sid)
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
                    },
                    |cx| {
                        let backend_gen = backend_flow.connection_generation();
                        app_entity
                            .read_with(cx, |app, _| {
                                let claude_models = app
                                    .picker_providers
                                    .iter()
                                    .find(|p| p.id == "claude")
                                    .map(|p| p.models.len())
                                    .unwrap_or(0);
                                let codex_models = app
                                    .picker_providers
                                    .iter()
                                    .find(|p| p.id == "codex")
                                    .map(|p| p.models.len())
                                    .unwrap_or(0);
                                format!(
                                    "gen=(before={}, backend={}, quota={}) can_start_work={} projects=(alpha={}, beta={}) sessions=(pm={}, gen={}) catalog_loaded={} models=(claude={}, codex={})",
                                    gen_before,
                                    backend_gen,
                                    app.quota_connection_generation.load(Ordering::Acquire),
                                    app.surface_state.can_start_work(),
                                    app.has_project("proj-alpha"),
                                    app.has_project("proj-beta"),
                                    app.sessions_meta.contains_key(&pm_sid_flow),
                                    app.sessions_meta.contains_key(&gen_sid),
                                    app.picker_catalog_loaded,
                                    claude_models,
                                    codex_models,
                                )
                            })
                            .unwrap_or_else(|_| "app_entity unavailable".to_string())
                    },
                )
                .await;

                let persisted_snap = rt_flow
                    .block_on(restarted_client.get_snapshot())
                    .expect("persisted snapshot after restart");
                assert_eq!(
                    persisted_snap.settings["providers"]["orchestrator"]["model"].as_str(),
                    Some(CLAUDE_OPUS),
                    "persisted orchestrator model mismatch: {:?}",
                    persisted_snap.settings["providers"]["orchestrator"]
                );
                assert_eq!(
                    persisted_snap.settings["af"]["workflowDefaults"]["core-stage1"]["model"]
                        .as_str(),
                    Some(CLAUDE_OPUS),
                    "persisted workflowDefault model mismatch: {:?}",
                    persisted_snap.settings["af"]["workflowDefaults"]["core-stage1"]
                );
                let alpha_persisted = persisted_snap
                    .projects
                    .iter()
                    .find(|p| p.id == "proj-alpha")
                    .expect("proj-alpha persisted");
                assert_eq!(
                    alpha_persisted.default_provider,
                    None,
                    "proj-alpha default_provider changed across restart"
                );
                assert_eq!(
                    alpha_persisted.default_model.as_deref(),
                    Some(CLAUDE_FAST),
                    "proj-alpha default_model changed across restart"
                );
                assert_eq!(
                    alpha_persisted.default_effort,
                    None,
                    "proj-alpha default_effort changed across restart"
                );
                let beta_persisted = persisted_snap
                    .projects
                    .iter()
                    .find(|p| p.id == "proj-beta")
                    .expect("proj-beta persisted");
                assert_eq!(
                    beta_persisted.default_provider.as_deref(),
                    Some("codex"),
                    "proj-beta default_provider changed across restart"
                );
                assert_eq!(
                    beta_persisted.default_model.as_deref(),
                    Some(CODEX_MODEL),
                    "proj-beta default_model changed across restart"
                );
                assert_eq!(
                    beta_persisted.default_effort.as_deref(),
                    Some("low"),
                    "proj-beta default_effort changed across restart"
                );

                open_project_draft(cx, &app_entity, &ui_tx_flow, "proj-beta");
                wait_for_ui_diag(
                    cx,
                    "proj-beta hydrated after restart",
                    |cx| {
                        app_entity
                            .read_with(cx, |app, cx| {
                                app.center_mode == CenterMode::Project
                                    && app.active_session_id.is_none()
                                    && app.active_project_id.as_deref() == Some("proj-beta")
                                    && app
                                        .thread_pane
                                        .read(cx)
                                        .effective_resolved_model()
                                        .is_some_and(|r| {
                                            r.model_source
                                                == Some(ModelSelectionSource::ProjectDefault)
                                                && r.selection
                                                    .as_ref()
                                                    .and_then(|s| s.model.as_deref())
                                                    == Some(CODEX_MODEL)
                                        })
                            })
                            .unwrap_or(false)
                    },
                    |cx| app_thread_diag(cx, &app_entity),
                )
                .await;

                open_project_draft(cx, &app_entity, &ui_tx_flow, "proj-alpha");
                wait_for_ui_diag(
                    cx,
                    "proj-alpha hydrated after restart",
                    |cx| {
                        app_entity
                            .read_with(cx, |app, cx| {
                                app.center_mode == CenterMode::Project
                                    && app.active_session_id.is_none()
                                    && app.active_project_id.as_deref() == Some("proj-alpha")
                                    && app
                                        .thread_pane
                                        .read(cx)
                                        .effective_resolved_model()
                                        .is_some_and(|r| {
                                            r.model_source
                                                == Some(ModelSelectionSource::ProjectDefault)
                                                && r.effort_source
                                                    == Some(ModelSelectionSource::RoleDefault)
                                                && r.selection
                                                    .as_ref()
                                                    .and_then(|s| s.model.as_deref())
                                                    == Some(CLAUDE_FAST)
                                                && r.selection
                                                    .as_ref()
                                                    .and_then(|s| s.effort.as_deref())
                                                    == Some("medium")
                                        })
                            })
                            .unwrap_or(false)
                    },
                    |cx| app_thread_diag(cx, &app_entity),
                )
                .await;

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
                                    service_tier: None,
                                },
                                cx,
                            );
                        });
                    })
                    .expect("select long model name in narrow window");

                any_win
                    .update(cx, |_, window, cx| {
                        let thread_focus =
                            app_entity.read(cx).thread_pane.read(cx).focus_handle.clone();
                        let picker_focus = app_entity
                            .read(cx)
                            .thread_pane
                            .read(cx)
                            .model_picker_focus_handle()
                            .clone();
                        thread_focus.focus(window);
                        window.draw(cx).clear();
                        window.draw(cx).clear();
                        assert!(
                            !picker_focus.is_focused(window),
                            "model picker trigger must not be focused before Tab navigation"
                        );
                        let mut reached_via_tab = false;
                        let mut tab_steps = 0usize;
                        for step in 1..=64 {
                            tab_steps = step;
                            window.dispatch_keystroke(Keystroke::parse("tab").unwrap(), cx);
                            window.draw(cx).clear();
                            if picker_focus.is_focused(window) {
                                reached_via_tab = true;
                                break;
                            }
                        }
                        assert!(
                            reached_via_tab,
                            "Tab keystrokes must reach model picker trigger in narrow window (steps={tab_steps}, picker_open={})",
                            app_entity.read(cx).thread_pane.read(cx).is_model_picker_open()
                        );
                        window.dispatch_keystroke(Keystroke::parse("enter").unwrap(), cx);
                        window.draw(cx).clear();
                    })
                    .expect("reach model picker via Tab and open with keyboard enter");

                app_entity
                    .read_with(cx, |app, cx| {
                        let pane = app.thread_pane.read(cx);
                        let resolved = pane
                            .effective_resolved_model()
                            .expect("resolved in narrow window");
                        let tooltip = resolved.scope_and_source_tooltip_ko(CLAUDE_LONG);
                        assert!(
                            pane.is_model_picker_open(),
                            "keyboard Enter must open model picker in narrow window (model={:?}, availability={:?})",
                            resolved.selection.as_ref().and_then(|s| s.model.as_deref()),
                            resolved.availability
                        );
                        assert_eq!(
                            resolved.selection.as_ref().and_then(|s| s.model.as_deref()),
                            Some(CLAUDE_LONG),
                            "narrow window selected model mismatch (availability={:?})",
                            resolved.availability
                        );
                        assert!(
                            tooltip.contains("적용 범위:"),
                            "narrow window tooltip missing scope label: {tooltip:?}"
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
                    "model_defaults_source_real_server_journey: PASSED setup_0_1_multi=true no_leakage=true mixed_source_clamp=true workflow_and_reset_args=true error_guards=true restart_persistence=true narrow_keyboard=true"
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
