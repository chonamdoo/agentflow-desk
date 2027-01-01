use std::io::{BufRead, BufReader};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use desk_protocol::{DeskClient, DeskConfig, HostMode};
use gpui::{
    AnyWindowHandle, App, AppContext, Application, Bounds, Entity, WindowBounds, WindowOptions,
    point, px, size,
};
use serde_json::json;

use crate::add_project_modal::{AddProjectField, AddProjectTab};
use crate::backend::{BackendController, BackendMsg, ConnectionMode};
use crate::bench::BenchTracker;
use crate::cli::Args;
use crate::composer::{ComposerAttachment, ComposerAttachmentKind};
use crate::icons::DeskAssets;
#[cfg(feature = "gallery-observe")]
use crate::project_home_confirm::{PRE_SEND_ACTION_IDS, TargetSuggestion};
use crate::project_home_confirm::{PreSendReadiness, PreSendTargetKind};
use crate::project_home_starters::{StarterResolutionMode, project_neutral_starter_cards};
use crate::theme::ThemeMode;
use crate::thread_pane::can_interrupt_session;
use crate::ui_components::home_project_request::HomeProjectTarget;
use crate::{CenterMode, DeskApp, build_app_keybindings};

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

fn write_turnless_claude_stub(home: &Path) -> PathBuf {
    let bin_dir = home.join("bin");
    std::fs::create_dir_all(&bin_dir).expect("create stub bin dir");
    let claude_bin = bin_dir.join("claude");
    let discovery = json!({
        "type": "control_response",
        "response": {
            "subtype": "success",
            "request_id": "req_1",
            "response": {
                "models": [{ "value": "claude-stub-1197", "displayName": "Stub" }]
            }
        }
    });
    std::fs::write(
        &claude_bin,
        format!("#!/bin/sh\nread -r line\nprintf '%s\\n' '{discovery}'\n"),
    )
    .expect("write turnless claude stub");
    std::fs::set_permissions(&claude_bin, std::fs::Permissions::from_mode(0o755))
        .expect("chmod claude stub");
    claude_bin
}

fn write_project_add_af_stub(home: &Path) -> PathBuf {
    let bin_dir = home.join("bin");
    std::fs::create_dir_all(&bin_dir).expect("create stub bin dir");
    let af_bin = bin_dir.join("af");
    let seq_file = home.join("af-project-seq");
    let list_file = home.join("af-projects.tsv");
    let script = format!(
        r#"#!/bin/sh
seq_file="{seq}"
list_file="{list}"
if [ "$1" = "project" ] && [ "$2" = "add" ]; then
  n=0
  if [ -f "$seq_file" ]; then
    n=$(cat "$seq_file")
  fi
  n=$((n + 1))
  printf '%s' "$n" > "$seq_file"
  proj_id="proj-home-$n"
  proj_path="$3"
  printf '%s\t%s\n' "$proj_id" "$proj_path" >> "$list_file"
  printf '{{"project":{{"id":"%s","path":"%s"}},"added":true,"kit":{{"action":"unchanged","version":"2.0.0","capabilities":[]}}}}\n' "$proj_id" "$proj_path"
  exit 0
fi
if [ "$1" = "status" ]; then
  printf '{{"schema":"af-board/1","projects":['
  first=1
  if [ -f "$list_file" ]; then
    while IFS="$(printf '\t')" read -r pid ppath; do
      [ -n "$pid" ] || continue
      if [ "$first" -eq 0 ]; then
        printf ','
      fi
      first=0
      printf '{{"id":"%s","path":"%s","board":{{"cards":[],"runs":[],"requests":[]}}}}' "$pid" "$ppath"
    done < "$list_file"
  fi
  printf ']}}\n'
  exit 0
fi
exit 1
"#,
        seq = seq_file.display(),
        list = list_file.display(),
    );
    std::fs::write(&af_bin, script).expect("write af project add stub");
    std::fs::set_permissions(&af_bin, std::fs::Permissions::from_mode(0o755))
        .expect("chmod af stub");
    af_bin
}

fn start_isolated_desk_server(root: &Path, token: &str, port: u16) -> (String, ChildGuard) {
    let bin = crate::test_server_bin::af_desk_server_bin();
    let migrations_dir = crate::test_server_bin::migrations_dir();
    assert!(
        migrations_dir.is_dir(),
        "migrations_dir missing: {}",
        migrations_dir.display()
    );
    let lock_dir = root.join("lock");
    let data_dir = root.join("data");
    let xdg_config = root.join(".config");
    let xdg_data = root.join(".local/share");
    let xdg_state = root.join(".local/state");
    let xdg_cache = root.join(".cache");
    let codeden_home = root.join(".codeden");
    for dir in [
        &lock_dir,
        &data_dir,
        &xdg_config,
        &xdg_data,
        &xdg_state,
        &xdg_cache,
        &codeden_home,
    ] {
        std::fs::create_dir_all(dir).expect("create isolated server dir");
    }
    let claude_stub = write_turnless_claude_stub(root);
    let af_stub = write_project_add_af_stub(root);
    let isolated_bin = root.join("isolated-bin");
    std::fs::create_dir_all(&isolated_bin).expect("create isolated bin dir");
    let isolated_path = format!("{}:/usr/bin:/bin", root.join("bin").display());
    let child = Command::new(&bin)
        .env("PATH", &isolated_path)
        .env("AFDESK_ISOLATED_BIN_DIR", &isolated_bin)
        .env("HOME", root)
        .env("AFDESK_HOME", root)
        .env("AF_DESK_HOME", root)
        .env("XDG_CONFIG_HOME", &xdg_config)
        .env("XDG_DATA_HOME", &xdg_data)
        .env("XDG_STATE_HOME", &xdg_state)
        .env("XDG_CACHE_HOME", &xdg_cache)
        .env("CODEDEN_HOME", &codeden_home)
        .env(
            "AFDESK_TAILSCALE_BIN",
            "/nonexistent/af-privacy-guard-tailscale",
        )
        .env("AFDESK_TEST", "1")
        .env("AF_BIN", &af_stub)
        .env_remove("AGY_HOME")
        .env_remove("ANTIGRAVITY_AGENT")
        .env_remove("ANTIGRAVITY_AGENTAPI_EXE")
        .env_remove("ANTIGRAVITY_APP_DATA_DIR")
        .env_remove("ANTIGRAVITY_CSRF_TOKEN")
        .env_remove("ANTIGRAVITY_LS_ADDRESS")
        .env("AGENT_FLOW_STATE_ROOT", &data_dir)
        .env("AFDESK_DISABLE_LIVE_MODEL_DISCOVERY", "1")
        .env("AFDESK_DISABLE_ROUTINE_SCHEDULER", "1")
        .env("AFDESK_DISABLE_STORAGE_MAINTENANCE", "1")
        .env("AFDESK_TEST_PROVIDER_BIN", &claude_stub)
        .env("AFDESK_TEST_DISCOVERY_BIN_CLAUDE", &claude_stub)
        .env("AFDESK_TEST_DISCOVERY_BIN_CODEX", root.join("absent-codex"))
        .env("AFDESK_TEST_DISCOVERY_BIN_AGY", root.join("absent-agy"))
        .env("NO_PROXY", "127.0.0.1,localhost,::1")
        .env("no_proxy", "127.0.0.1,localhost,::1")
        .env("AFDESK_TOKEN", token)
        .arg("--host")
        .arg("127.0.0.1")
        .arg("--port")
        .arg(port.to_string())
        .arg("--lock-home")
        .arg(&lock_dir)
        .arg("--data-dir")
        .arg(&data_dir)
        .arg("--migrations-dir")
        .arg(&migrations_dir)
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()
        .expect("spawn af-desk-server");

    let mut server = ChildGuard(Some(child));
    let stdout = server
        .0
        .as_mut()
        .expect("spawned server")
        .stdout
        .take()
        .expect("server stdout");
    let mut reader = BufReader::new(stdout);
    let mut line = String::new();
    let mut bound_url = None;
    for _ in 0..40 {
        line.clear();
        let n = reader.read_line(&mut line).expect("read server ready line");
        if n == 0 {
            break;
        }
        if let Ok(val) = serde_json::from_str::<serde_json::Value>(line.trim())
            && val.get("ready").and_then(serde_json::Value::as_bool) == Some(true)
            && let Some(u) = val.get("url").and_then(serde_json::Value::as_str)
        {
            bound_url = Some(u.to_string());
            break;
        }
    }
    let url = bound_url.expect("af-desk-server did not emit ready JSON");
    (url, server)
}

fn seed_completed_onboarding(runtime: &tokio::runtime::Runtime, client: &DeskClient) {
    let completed = runtime
        .block_on(client.complete_setup())
        .expect("POST /api/setup/complete");
    assert!(
        completed.setup_completed == Some(true)
            && completed
                .setup
                .as_ref()
                .is_some_and(|setup| setup.completed && setup.completed_at.is_some()),
        "POST /api/setup/complete did not confirm completed onboarding: {completed:?}"
    );
}

fn create_bare_git_repo(root: &Path, name: &str) -> PathBuf {
    let work = root.join(format!("{name}-seed"));
    let bare = root.join(format!("{name}.git"));
    std::fs::create_dir_all(&work).expect("create seed repo dir");
    std::fs::write(work.join("README.md"), "# clone fixture\n").expect("write seed README");
    let run_git = |dir: &Path, args: &[&str]| {
        let out = Command::new("git")
            .current_dir(dir)
            .args(args)
            .output()
            .expect("run git");
        assert!(
            out.status.success(),
            "git {:?} failed: {}",
            args,
            String::from_utf8_lossy(&out.stderr)
        );
    };
    run_git(&work, &["init", "-q"]);
    run_git(&work, &["config", "user.email", "test@agentflow.local"]);
    run_git(&work, &["config", "user.name", "AgentFlow Test"]);
    run_git(&work, &["add", "README.md"]);
    run_git(&work, &["commit", "-q", "-m", "initial commit"]);
    let out = Command::new("git")
        .args([
            "clone",
            "-q",
            "--bare",
            work.to_str().expect("seed path utf8"),
            bare.to_str().expect("bare path utf8"),
        ])
        .output()
        .expect("git clone --bare");
    assert!(
        out.status.success(),
        "git clone --bare failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    bare
}

fn assert_projects_persisted(
    runtime: &tokio::runtime::Runtime,
    client: &DeskClient,
    root: &Path,
    expected: &[&str],
    stage: &str,
) {
    let output = Command::new("sqlite3")
        .args(["-readonly", "-separator", "\t"])
        .arg(root.join("data/agentflow.db"))
        .arg("SELECT name, path FROM projects ORDER BY name")
        .output()
        .expect("read projects from the server database");
    assert!(
        output.status.success(),
        "sqlite3 projects read failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stored = String::from_utf8_lossy(&output.stdout).into_owned();
    let served = runtime
        .block_on(client.get_snapshot())
        .expect("GET /api/snapshot for saved projects")
        .projects;
    assert_eq!(served.len(), expected.len(), "served projects at {stage}");
    for name in expected {
        let project = served
            .iter()
            .find(|project| project.name == *name)
            .unwrap_or_else(|| panic!("{name} missing from snapshot at {stage}"));
        assert!(
            Path::new(&project.path).is_dir(),
            "{name} folder missing at {stage}: {}",
            project.path
        );
        assert!(
            stored
                .lines()
                .any(|row| row == format!("{name}\t{}", project.path)),
            "{name} missing from database at {stage}: {stored}"
        );
    }
    println!("PROJECTS_PERSISTED stage={stage} database=true snapshot=true names={expected:?}");
}

fn start_turnless_session(
    base_url: &str,
    token: &str,
    project_id: &str,
    title: &str,
    status: &str,
) -> String {
    let body = json!({
        "projectId": project_id,
        "role": "worker",
        "provider": "claude",
        "title": title,
        "purpose": title,
        "status": status,
        "createWorktree": false
    })
    .to_string();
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
        .arg(&body)
        .arg(format!("{base_url}/api/sessions"))
        .output()
        .expect("POST /api/sessions via curl");
    assert!(
        out.status.success(),
        "POST /api/sessions failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let created: serde_json::Value =
        serde_json::from_slice(&out.stdout).expect("parse created session JSON");
    created
        .get("sessionId")
        .or_else(|| created.get("session").and_then(|s| s.get("id")))
        .or_else(|| created.get("id"))
        .and_then(serde_json::Value::as_str)
        .map(str::to_string)
        .expect("created session id")
}

fn make_attachment(root: &Path, name: &str) -> ComposerAttachment {
    let path = root.join(name);
    std::fs::write(&path, format!("fixture:{name}\n")).expect("write attachment fixture");
    ComposerAttachment {
        path,
        name: name.to_string(),
        size_bytes: 32,
        kind: ComposerAttachmentKind::File,
        media_type: "text/plain".to_string(),
    }
}

async fn wait_for_ui(
    cx: &mut gpui::AsyncApp,
    app_entity: &Entity<DeskApp>,
    label: &str,
    mut predicate: impl FnMut(&mut gpui::AsyncApp) -> bool,
) {
    let start = Instant::now();
    while !predicate(cx) {
        if start.elapsed() >= Duration::from_secs(10) {
            let diag = app_entity
                .read_with(cx, |app, cx| {
                    let tp = app.task_pane.read(cx);
                    format!(
                        "request={:?} composer={:?} attachments={} readiness={:?} mode={:?} active={:?} orch={:?} active_proj={:?} task_sessions={:?}",
                        app.home_project_request_state,
                        app.thread_pane.read(cx).composer.text(),
                        app.thread_pane.read(cx).pending_attachments.len(),
                        *app.pre_send_readiness_slot.lock().expect("readiness"),
                        app.center_mode,
                        app.active_session_id,
                        app.orchestrator_session_id,
                        app.active_project_id,
                        tp.sessions
                            .iter()
                            .map(|s| (&s.id, &s.project_id))
                            .collect::<Vec<_>>()
                    )
                })
                .expect("read wait_for_ui diag");
            panic!("timed out waiting for GPUI state: {label} ({diag})");
        }
        cx.background_executor()
            .timer(Duration::from_millis(15))
            .await;
    }
}

async fn settle_and_draw(cx: &mut gpui::AsyncApp, any_win: AnyWindowHandle) {
    cx.background_executor()
        .timer(Duration::from_millis(25))
        .await;
    any_win
        .update(cx, |_, window, cx| {
            window.draw(cx).clear();
        })
        .expect("draw hidden DeskApp window");
    cx.background_executor()
        .timer(Duration::from_millis(25))
        .await;
}

#[cfg(feature = "gallery-observe")]
fn assert_product_header(nodes: &[gpui::observe::ObservedNode], stage: &str, width: u32) {
    let control = |id: &str| {
        let (index, node) = nodes
            .iter()
            .enumerate()
            .find(|(_, node)| node.id.as_deref() == Some(id))
            .unwrap_or_else(|| panic!("missing {id} in {stage} at {width}"));
        assert!(
            node.bounds.size.width > px(0.)
                && node.bounds.left() >= node.clip.left()
                && node.bounds.right() <= node.clip.right(),
            "{id} clipped in {stage} at {width}: {:?} in {:?}",
            node.bounds,
            node.clip,
        );
        index
    };
    let sidebar_toggle_id = if nodes
        .iter()
        .any(|node| node.id.as_deref() == Some("header-toggle-sidebar-btn"))
    {
        "header-toggle-sidebar-btn"
    } else {
        "sidebar-collapse-btn"
    };
    let mut edge = px(0.);
    if sidebar_toggle_id == "sidebar-collapse-btn" {
        let _ = control(sidebar_toggle_id);
    } else {
        let part = &nodes[control(sidebar_toggle_id)];
        assert!(
            edge <= part.bounds.left(),
            "overlap with {sidebar_toggle_id} in {stage} at {width}"
        );
        edge = part.bounds.right();
    }
    for id in [
        "header-title",
        "header-work-panel-btn",
        "header-toggle-overview-btn",
    ] {
        let part = &nodes[control(id)];
        assert!(
            edge <= part.bounds.left(),
            "overlap with {id} in {stage} at {width}"
        );
        edge = part.bounds.right();
    }
}

#[cfg(feature = "gallery-observe")]
fn observe_frame(
    cx: &mut gpui::AsyncApp,
    window: AnyWindowHandle,
) -> Vec<gpui::observe::ObservedNode> {
    window
        .update(cx, |_, win, cx| {
            win.observe_begin();
            win.draw(cx).clear();
            win.observe_take()
        })
        .expect("observe product frame")
}

#[cfg(feature = "gallery-observe")]
fn visible_center(nodes: &[gpui::observe::ObservedNode], id: &str) -> gpui::Point<gpui::Pixels> {
    let node = nodes
        .iter()
        .find(|node| node.id.as_deref() == Some(id))
        .unwrap_or_else(|| panic!("missing {id}"));
    let bounds = node.bounds;
    assert!(
        bounds.size.width > px(0.)
            && bounds.size.height > px(0.)
            && bounds.left() >= node.clip.left()
            && bounds.right() <= node.clip.right()
            && bounds.top() >= node.clip.top()
            && bounds.bottom() <= node.clip.bottom(),
        "{id} hidden: {bounds:?} in {:?}",
        node.clip
    );
    bounds.center()
}

#[cfg(feature = "gallery-observe")]
fn press_and_release(
    win: &mut gpui::Window,
    cx: &mut App,
    press: gpui::Point<gpui::Pixels>,
    release: gpui::Point<gpui::Pixels>,
) -> Option<gpui::FocusHandle> {
    use gpui::{
        Modifiers, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, PlatformInput,
    };
    let modifiers = Modifiers::default();
    win.observe_dispatch_event(
        PlatformInput::MouseMove(MouseMoveEvent {
            position: press,
            pressed_button: None,
            modifiers,
        }),
        cx,
    );
    win.observe_dispatch_event(
        PlatformInput::MouseDown(MouseDownEvent {
            button: MouseButton::Left,
            position: press,
            modifiers,
            click_count: 1,
            first_mouse: false,
        }),
        cx,
    );
    let focused = win.focused(cx);
    if press != release {
        win.observe_dispatch_event(
            PlatformInput::MouseMove(MouseMoveEvent {
                position: release,
                pressed_button: Some(MouseButton::Left),
                modifiers,
            }),
            cx,
        );
    }
    win.observe_dispatch_event(
        PlatformInput::MouseUp(MouseUpEvent {
            button: MouseButton::Left,
            position: release,
            modifiers,
            click_count: 1,
        }),
        cx,
    );
    focused
}

#[cfg(feature = "gallery-observe")]
fn click_node(cx: &mut gpui::AsyncApp, window: AnyWindowHandle, id: &str) {
    let position = visible_center(&observe_frame(cx, window), id);
    window
        .update(cx, |_, win, cx| {
            press_and_release(win, cx, position, position);
        })
        .expect("dispatch click through window handlers");
    println!("CLICKED id={id}");
}

#[cfg(feature = "gallery-observe")]
fn run_git_cmd(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .current_dir(dir)
        .args(args)
        .output()
        .expect("run git in journey repo");
    assert!(
        out.status.success(),
        "git {:?} in {} failed: {}",
        args,
        dir.display(),
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

#[cfg(feature = "gallery-observe")]
fn git_commit_count(dir: &Path) -> usize {
    run_git_cmd(dir, &["rev-list", "--count", "HEAD"])
        .parse::<usize>()
        .expect("parse git commit count")
}

#[cfg(feature = "gallery-observe")]
fn seed_diff_turn_evidence(db_path: &Path, session_id: &str, turn_id: &str) {
    let now = "2026-12-25T00:00:00Z";
    let data = json!({
        "text": "turn evidence",
        "fileEvidence": {
            "files": [{
                "state": "applied",
                "action": "add",
                "path": "recorded.txt",
                "patch": "diff --git a/recorded.txt b/recorded.txt\n--- /dev/null\n+++ b/recorded.txt\n@@ -0,0 +1 @@\n+recorded\n"
            }]
        }
    })
    .to_string()
    .replace('\'', "''");
    let sql = format!(
        "INSERT INTO threads (session_id, id, created_at) VALUES ('{session_id}', 'thread-1', '{now}');
         INSERT INTO turns (session_id, id, thread_id, status, started_at, completed_at) VALUES ('{session_id}', '{turn_id}', 'thread-1', 'completed', '{now}', '{now}');
         INSERT INTO items (session_id, id, thread_id, turn_id, position, kind, status, data, created_at, updated_at) VALUES ('{session_id}', 'item-1', 'thread-1', '{turn_id}', 0, 'assistant_message', 'completed', '{data}', '{now}', '{now}');"
    );
    let out = Command::new("sqlite3")
        .arg(db_path)
        .arg(&sql)
        .output()
        .expect("seed turn evidence in sqlite");
    assert!(
        out.status.success(),
        "sqlite3 seed turn evidence failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

#[cfg(feature = "gallery-observe")]
fn write_fixture_png(path: &Path, width: u32, height: u32) {
    use image::{ExtendedColorType, ImageEncoder, codecs::png::PngEncoder};

    let mut bytes = Vec::new();
    let pixels = vec![128u8; (width * height * 4) as usize];
    PngEncoder::new(&mut bytes)
        .write_image(&pixels, width, height, ExtendedColorType::Rgba8)
        .expect("encode fixture png");
    std::fs::write(path, bytes).expect("write fixture png");
}

#[cfg(feature = "gallery-observe")]
fn find_task_row_node(
    cx: &mut gpui::AsyncApp,
    window: AnyWindowHandle,
    title: &str,
) -> Option<(gpui::Bounds<gpui::Pixels>, gpui::Bounds<gpui::Pixels>)> {
    let nodes = observe_frame(cx, window);
    nodes.iter().enumerate().find_map(|(ix, row)| {
        let is_task_row = row.id.as_deref().is_some_and(|id| {
            id.strip_prefix("task-row-")
                .is_some_and(|suffix| suffix.parse::<usize>().is_ok())
                || (id.starts_with("sidebar-task-") && !id.starts_with("sidebar-task-delete-"))
        });
        if !is_task_row {
            return None;
        }
        let matches = nodes
            .iter()
            .skip(ix + 1)
            .take_while(|child| child.depth > row.depth)
            .any(|child| child.text.as_ref().is_some_and(|text| text.text == title));
        matches.then_some((row.bounds, row.clip))
    })
}

#[cfg(feature = "gallery-observe")]
async fn click_task_row_by_title(
    cx: &mut gpui::AsyncApp,
    app: &Entity<DeskApp>,
    window: AnyWindowHandle,
    title: &str,
) {
    let deadline = Instant::now() + Duration::from_secs(15);
    let mut target = None;
    while Instant::now() < deadline {
        settle_and_draw(cx, window).await;
        if let Some((bounds, clip)) = find_task_row_node(cx, window, title) {
            let visible = bounds.size.width > px(0.)
                && bounds.size.height > px(0.)
                && bounds.left() >= clip.left()
                && bounds.right() <= clip.right()
                && bounds.top() >= clip.top()
                && bounds.bottom() <= clip.bottom();
            if visible {
                target = Some(bounds.center());
                break;
            }
            let dy = if bounds.bottom() > clip.bottom() {
                gpui::Pixels::from(-120.0)
            } else {
                gpui::Pixels::from(120.0)
            };
            let wheel_pos = clip.center();
            let _ = window.update(cx, |_, win, cx| {
                win.observe_dispatch_event(
                    gpui::PlatformInput::ScrollWheel(gpui::ScrollWheelEvent {
                        position: wheel_pos,
                        delta: gpui::ScrollDelta::Pixels(gpui::point(px(0.), dy)),
                        modifiers: gpui::Modifiers::default(),
                        touch_phase: gpui::TouchPhase::Moved,
                    }),
                    cx,
                );
            });
            settle_and_draw(cx, window).await;
            continue;
        }
        cx.background_executor()
            .timer(Duration::from_millis(50))
            .await;
    }
    let position = target.unwrap_or_else(|| {
        let _ = app;
        panic!("timed out waiting for visible task row '{title}'")
    });
    window
        .update(cx, |_, win, cx| {
            press_and_release(win, cx, position, position);
        })
        .expect("click task row");
}

#[cfg(feature = "gallery-observe")]
fn has_observed_text_under(
    nodes: &[gpui::observe::ObservedNode],
    root_id: &str,
    needle: &str,
) -> bool {
    let Some((ix, root)) = nodes
        .iter()
        .enumerate()
        .find(|(_, node)| node.id.as_deref() == Some(root_id))
    else {
        return false;
    };
    nodes
        .iter()
        .skip(ix + 1)
        .take_while(|node| node.depth > root.depth)
        .any(|node| {
            node.text
                .as_ref()
                .is_some_and(|text| text.text.contains(needle))
        })
}

#[cfg(feature = "gallery-observe")]
async fn enter_commit_message(
    cx: &mut gpui::AsyncApp,
    app: &Entity<DeskApp>,
    window: AnyWindowHandle,
    text: &str,
) {
    use gpui::EntityInputHandler;

    wait_for_ui(cx, app, "wb-commit-msg selector visible", |cx| {
        observe_frame(cx, window)
            .iter()
            .any(|node| node.id.as_deref() == Some("wb-commit-msg"))
    })
    .await;
    click_node(cx, window, "wb-commit-msg");
    window
        .update(cx, |_, window, cx| {
            let wb = app.read(cx).diff_pane.read(cx).workbench_git.clone();
            wb.update(cx, |wb, cx| {
                let end = wb.commit_message_text().encode_utf16().count();
                wb.replace_text_in_range(Some(0..end), text, window, cx);
            });
        })
        .expect("enter commit message text");
    settle_and_draw(cx, window).await;
}

#[cfg(feature = "gallery-observe")]
async fn toggle_diff_from_header(cx: &mut gpui::AsyncApp, window: AnyWindowHandle) {
    let shown = observe_frame(cx, window)
        .iter()
        .any(|node| node.id.as_deref() == Some("overview-diff-btn"));
    if !shown {
        click_node(cx, window, "header-toggle-overview-btn");
        settle_and_draw(cx, window).await;
    }
    click_node(cx, window, "overview-diff-btn");
}

#[cfg(feature = "gallery-observe")]
async fn wait_for_hook_file(cx: &mut gpui::AsyncApp, path: &Path, label: &str) {
    let start = Instant::now();
    while !path.exists() {
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "timed out waiting for hook barrier file ({label}): {}",
            path.display()
        );
        cx.background_executor()
            .timer(Duration::from_millis(15))
            .await;
    }
}

#[cfg(feature = "gallery-observe")]
struct HookGuard(PathBuf);

#[cfg(feature = "gallery-observe")]
impl Drop for HookGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

#[cfg(feature = "gallery-observe")]
struct I3379FlowCtx<'a> {
    root: &'a Path,
    ui_tx: &'a async_channel::Sender<BackendMsg>,
    base_url: &'a str,
    token: &'a str,
    project_id: &'a str,
    repo_dir: &'a Path,
}

#[cfg(feature = "gallery-observe")]
async fn verify_code5_scope_persists_after_commit(
    cx: &mut gpui::AsyncApp,
    app: &Entity<DeskApp>,
    window: AnyWindowHandle,
    repo_dir: &Path,
    session_a: &str,
) {
    use crate::diff_pane::{DiffScopeChoice, InspectorTab};
    use desk_protocol::DiffScope;

    run_git_cmd(repo_dir, &["config", "user.email", "test@agentflow.local"]);
    run_git_cmd(repo_dir, &["config", "user.name", "AgentFlow Test"]);
    std::fs::write(repo_dir.join("change.txt"), "uncommitted\n").expect("write change.txt");

    click_task_row_by_title(cx, app, window, "Git 작업 A").await;
    wait_for_ui(cx, app, "Git 작업 A active", |cx| {
        app.read_with(cx, |app, _| {
            app.active_session_id.as_deref() == Some(session_a)
        })
        .expect("read active session A")
    })
    .await;
    settle_and_draw(cx, window).await;

    toggle_diff_from_header(cx, window).await;
    wait_for_ui(cx, app, "DiffPane open for session A", |cx| {
        app.read_with(cx, |app, cx| {
            let dp = app.diff_pane.read(cx);
            dp.session_id.as_deref() == Some(session_a) && !dp.turns.is_empty()
        })
        .expect("read diff pane initial load")
    })
    .await;
    settle_and_draw(cx, window).await;

    click_node(cx, window, "inspector-tab-changes");
    wait_for_ui(cx, app, "Changes tab active", |cx| {
        app.read_with(cx, |app, cx| {
            app.diff_pane.read(cx).active_tab == InspectorTab::Changes
        })
        .expect("read Changes tab")
    })
    .await;
    settle_and_draw(cx, window).await;

    click_node(cx, window, "scope-uncommitted");
    wait_for_ui(cx, app, "Uncommitted diff loaded", |cx| {
        app.read_with(cx, |app, cx| {
            let dp = app.diff_pane.read(cx);
            dp.scope == DiffScopeChoice::Uncommitted
                && dp.last_applied_diff_scope() == Some(&DiffScope::Uncommitted)
        })
        .expect("read uncommitted scope")
    })
    .await;

    let commits_before = git_commit_count(repo_dir);
    let applies_before_uncommitted = app
        .read_with(cx, |app, cx| app.diff_pane.read(cx).diff_apply_count())
        .expect("read diff apply count");
    click_node(cx, window, "inspector-tab-workbench");
    enter_commit_message(cx, app, window, "uncommitted commit").await;
    click_node(cx, window, "wb-git-commit-btn");
    wait_for_ui(cx, app, "post-commit refresh in Uncommitted scope", |cx| {
        let committed = git_commit_count(repo_dir) == commits_before + 1;
        let refreshed = app
            .read_with(cx, |app, cx| {
                app.diff_pane.read(cx).diff_apply_count() > applies_before_uncommitted
            })
            .expect("read post-commit apply count");
        committed && refreshed
    })
    .await;
    app.read_with(cx, |app, cx| {
        let dp = app.diff_pane.read(cx);
        assert_eq!(dp.scope, DiffScopeChoice::Uncommitted);
        assert_eq!(dp.last_applied_diff_scope(), Some(&DiffScope::Uncommitted));
        assert!(dp.files.is_empty());
    })
    .expect("assert uncommitted scope preserved after commit");

    click_node(cx, window, "inspector-tab-changes");
    wait_for_ui(cx, app, "diff-turn-1 pill visible", |cx| {
        observe_frame(cx, window)
            .iter()
            .any(|node| node.id.as_deref() == Some("diff-turn-1"))
    })
    .await;
    let applies_before_turn_select = app
        .read_with(cx, |app, cx| app.diff_pane.read(cx).diff_apply_count())
        .expect("read diff apply count before turn");
    click_node(cx, window, "diff-turn-1");
    wait_for_ui(cx, app, "Turn scope diff loaded", |cx| {
        app.read_with(cx, |app, cx| {
            let dp = app.diff_pane.read(cx);
            dp.diff_apply_count() > applies_before_turn_select
                && dp.scope == DiffScopeChoice::Turn
                && dp.selected_turn_id.as_deref() == Some("turn-1")
                && dp.last_applied_diff_scope()
                    == Some(&DiffScope::Turn {
                        turn_id: "turn-1".to_string(),
                    })
        })
        .expect("read turn scope")
    })
    .await;

    std::fs::write(repo_dir.join("turn-change.txt"), "turn\n").expect("write turn-change.txt");
    let applies_before_turn_commit = app
        .read_with(cx, |app, cx| app.diff_pane.read(cx).diff_apply_count())
        .expect("read diff apply count before turn commit");
    click_node(cx, window, "inspector-tab-workbench");
    enter_commit_message(cx, app, window, "turn commit").await;
    click_node(cx, window, "wb-git-commit-btn");
    wait_for_ui(cx, app, "post-commit refresh in Turn scope", |cx| {
        let committed = git_commit_count(repo_dir) == commits_before + 2;
        let refreshed = app
            .read_with(cx, |app, cx| {
                app.diff_pane.read(cx).diff_apply_count() > applies_before_turn_commit
            })
            .expect("read post-turn-commit apply count");
        committed && refreshed
    })
    .await;
    app.read_with(cx, |app, cx| {
        let dp = app.diff_pane.read(cx);
        assert_eq!(dp.scope, DiffScopeChoice::Turn);
        assert_eq!(dp.selected_turn_id.as_deref(), Some("turn-1"));
        assert_eq!(
            dp.last_applied_diff_scope(),
            Some(&DiffScope::Turn {
                turn_id: "turn-1".to_string(),
            })
        );
    })
    .expect("assert turn scope preserved after commit");
    println!("CODE5_SCOPE_PERSISTED uncommitted=true turn=true");
}

#[cfg(feature = "gallery-observe")]
async fn verify_code14_double_commit_and_session_switch(
    cx: &mut gpui::AsyncApp,
    app: &Entity<DeskApp>,
    window: AnyWindowHandle,
    root: &Path,
    repo_dir: &Path,
    session_b: &str,
) {
    let hooks_dir = repo_dir.join(".git/hooks");
    std::fs::create_dir_all(&hooks_dir).expect("create hooks dir");
    let hook_path = hooks_dir.join("pre-commit");
    let entered = root.join("code14-hook-entered");
    let attempts = root.join("code14-hook-attempts");
    let release = root.join("code14-hook-release");
    let _ = std::fs::remove_file(&entered);
    let _ = std::fs::remove_file(&attempts);
    let _ = std::fs::remove_file(&release);
    let script = format!(
        "#!/bin/sh\nprintf '1\\n' >> '{attempts}'\nprintf 'entered\\n' > '{entered}'\ni=0\nwhile [ ! -f '{release}' ] && [ \"$i\" -lt 2000 ]; do\n  sleep 0.01\n  i=$((i + 1))\ndone\nexit 0\n",
        attempts = attempts.display(),
        entered = entered.display(),
        release = release.display(),
    );
    std::fs::write(&hook_path, script).expect("write pre-commit hook");
    std::fs::set_permissions(&hook_path, std::fs::Permissions::from_mode(0o755))
        .expect("chmod pre-commit hook");
    let _hook_guard = HookGuard(hook_path);

    std::fs::write(repo_dir.join("double.txt"), "double\n").expect("write double.txt");
    let commits_before = git_commit_count(repo_dir);
    enter_commit_message(cx, app, window, "double click commit").await;
    click_node(cx, window, "wb-git-commit-btn");
    wait_for_hook_file(cx, &entered, "code14 pre-commit entered").await;
    assert!(
        app.read_with(cx, |app, cx| {
            app.diff_pane.read(cx).workbench_git.read(cx).is_busy()
        })
        .expect("read wb busy during commit")
    );
    click_node(cx, window, "wb-git-commit-btn");
    settle_and_draw(cx, window).await;

    click_task_row_by_title(cx, app, window, "Git 작업 B").await;
    wait_for_ui(cx, app, "switched to Git 작업 B mid-commit", |cx| {
        app.read_with(cx, |app, cx| {
            app.active_session_id.as_deref() == Some(session_b)
                && !app.diff_pane.read(cx).workbench_git.read(cx).is_busy()
        })
        .expect("read session B switch state")
    })
    .await;
    settle_and_draw(cx, window).await;
    let diff_open = app
        .read_with(cx, |app, _| app.right_panel.diff_open)
        .expect("read diff_open after switching to session B");
    if !diff_open {
        toggle_diff_from_header(cx, window).await;
        wait_for_ui(cx, app, "DiffPane reopened for session B", |cx| {
            app.read_with(cx, |app, _| app.right_panel.diff_open)
                .expect("read diff_open reopened")
        })
        .await;
        settle_and_draw(cx, window).await;
    }
    if !observe_frame(cx, window)
        .iter()
        .any(|node| node.id.as_deref() == Some("wb-commit-msg"))
    {
        click_node(cx, window, "inspector-tab-workbench");
        settle_and_draw(cx, window).await;
    }
    enter_commit_message(cx, app, window, "새 대화 커밋 초안").await;
    std::fs::write(&release, "go\n").expect("release pre-commit hook");
    wait_for_ui(cx, app, "single commit landed after release", |_cx| {
        git_commit_count(repo_dir) == commits_before + 1
    })
    .await;
    for _ in 0..4 {
        settle_and_draw(cx, window).await;
    }
    assert_eq!(git_commit_count(repo_dir), commits_before + 1);
    let attempt_count = std::fs::read_to_string(&attempts)
        .expect("read code14 hook attempts")
        .lines()
        .count();
    assert_eq!(
        attempt_count, 1,
        "double click must trigger pre-commit hook only once"
    );
    app.read_with(cx, |app, cx| {
        let wb = app.diff_pane.read(cx).workbench_git.read(cx);
        assert_eq!(wb.commit_message_text(), "새 대화 커밋 초안");
        assert!(wb.status_message().is_none());
    })
    .expect("assert session B draft survived late commit reply");
    println!("CODE14_DOUBLE_COMMIT_AND_SWITCH single_commit=true draft_preserved=true");
}

#[cfg(feature = "gallery-observe")]
async fn verify_code36_image_preview_reloads_on_overwrite(
    cx: &mut gpui::AsyncApp,
    app: &Entity<DeskApp>,
    window: AnyWindowHandle,
    root: &Path,
    ui_tx: &async_channel::Sender<BackendMsg>,
) {
    let png_path = root.join("i3379-chart.png");
    write_fixture_png(&png_path, 16, 12);
    let _ = ui_tx.try_send(BackendMsg::OpenImagePreview {
        items: vec![crate::media_preview::ChatImageRef {
            label: "chart".to_string(),
            raw_target: png_path.to_string_lossy().into_owned(),
            path: png_path.clone(),
        }],
        active_index: 0,
    });
    wait_for_ui(cx, app, "image preview shows 16x12", |cx| {
        has_observed_text_under(
            &observe_frame(cx, window),
            "right-image-preview-panel",
            "16 × 12 px",
        )
    })
    .await;

    write_fixture_png(&png_path, 32, 24);
    wait_for_ui(cx, app, "image preview reloads 32x24", |cx| {
        has_observed_text_under(
            &observe_frame(cx, window),
            "right-image-preview-panel",
            "32 × 24 px",
        )
    })
    .await;
    let decoded = crate::media_preview::load_cached_local_image(&png_path)
        .expect("load overwritten local png");
    assert_eq!((decoded.width, decoded.height), (32, 24));
    click_node(cx, window, "image-preview-close");
    println!("CODE36_IMAGE_PREVIEW_OVERWRITE reloaded=32x24");
}

#[cfg(feature = "gallery-observe")]
async fn verify_i3379_git_and_preview_flows(
    cx: &mut gpui::AsyncApp,
    app: &Entity<DeskApp>,
    window: AnyWindowHandle,
    flow: &I3379FlowCtx<'_>,
) {
    let session_a = start_turnless_session(
        flow.base_url,
        flow.token,
        flow.project_id,
        "Git 작업 A",
        "idle",
    );
    let session_b = start_turnless_session(
        flow.base_url,
        flow.token,
        flow.project_id,
        "Git 작업 B",
        "idle",
    );
    seed_diff_turn_evidence(&flow.root.join("data/agentflow.db"), &session_a, "turn-1");
    wait_for_ui(cx, app, "i3379 sessions hydrated", |cx| {
        app.read_with(cx, |app, _| {
            app.sessions_meta.contains_key(&session_a) && app.sessions_meta.contains_key(&session_b)
        })
        .expect("read i3379 sessions")
    })
    .await;
    settle_and_draw(cx, window).await;

    verify_code5_scope_persists_after_commit(cx, app, window, flow.repo_dir, &session_a).await;
    verify_code14_double_commit_and_session_switch(
        cx,
        app,
        window,
        flow.root,
        flow.repo_dir,
        &session_b,
    )
    .await;
    verify_code36_image_preview_reloads_on_overwrite(cx, app, window, flow.root, flow.ui_tx).await;
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline {
        settle_and_draw(cx, window).await;
        let nodes = observe_frame(cx, window);
        let Some(btn) = nodes
            .iter()
            .find(|n| n.id.as_deref() == Some("sidebar-add-project-btn"))
        else {
            break;
        };
        if btn.bounds.top() >= btn.clip.top() && btn.bounds.bottom() <= btn.clip.bottom() {
            break;
        }
        let wheel_pos = btn.clip.center();
        let _ = window.update(cx, |_, win, cx| {
            win.observe_dispatch_event(
                gpui::PlatformInput::ScrollWheel(gpui::ScrollWheelEvent {
                    position: wheel_pos,
                    delta: gpui::ScrollDelta::Pixels(gpui::point(
                        px(0.),
                        gpui::Pixels::from(160.0),
                    )),
                    modifiers: gpui::Modifiers::default(),
                    touch_phase: gpui::TouchPhase::Moved,
                }),
                cx,
            );
        });
    }
}

#[cfg(feature = "gallery-observe")]
fn trigger_sidebar_add_project(
    cx: &mut gpui::AsyncApp,
    window: AnyWindowHandle,
    _ui_tx: &async_channel::Sender<BackendMsg>,
) {
    click_node(cx, window, "sidebar-add-project-btn");
}

#[cfg(not(feature = "gallery-observe"))]
fn trigger_sidebar_add_project(
    _cx: &mut gpui::AsyncApp,
    _window: AnyWindowHandle,
    ui_tx: &async_channel::Sender<BackendMsg>,
) {
    let _ = ui_tx.try_send(BackendMsg::OpenAddProjectModal);
}

#[cfg(feature = "gallery-observe")]
async fn assert_click_opens_add_project(
    cx: &mut gpui::AsyncApp,
    app: &Entity<DeskApp>,
    window: AnyWindowHandle,
    id: &str,
) {
    assert!(
        !app.read_with(cx, |app, _| app.show_add_project_modal)
            .expect("read modal before click"),
        "add project modal already open before {id}"
    );
    click_node(cx, window, id);
    wait_for_ui(cx, app, "AddProjectModal open after click", |cx| {
        app.read_with(cx, |app, _| app.show_add_project_modal)
            .expect("read modal after click")
    })
    .await;
    settle_and_draw(cx, window).await;
    click_node(cx, window, "add-project-cancel");
    wait_for_ui(cx, app, "AddProjectModal closed after cancel", |cx| {
        app.read_with(cx, |app, _| !app.show_add_project_modal)
            .expect("read modal after cancel")
    })
    .await;
    settle_and_draw(cx, window).await;
    println!("ADD_PROJECT_MODAL_OPENED_BY_CLICK id={id}");
}

#[cfg(feature = "gallery-observe")]
async fn assert_other_add_project_entries(
    cx: &mut gpui::AsyncApp,
    app: &Entity<DeskApp>,
    window: AnyWindowHandle,
) {
    app.update(cx, |app, cx| {
        app.center_mode = CenterMode::WorkspaceEmpty;
        cx.notify();
    })
    .expect("show empty workspace");
    settle_and_draw(cx, window).await;
    assert_click_opens_add_project(cx, app, window, "empty-workspace-add-project-btn").await;
    app.update(cx, |app, cx| {
        app.center_mode = CenterMode::Home;
        cx.notify();
    })
    .expect("return to Home");

    let original = window
        .update(cx, |_, win, _| win.viewport_size())
        .expect("read original viewport");
    let narrow = size(px(640.0), px(640.0));
    for (target, stage) in [(narrow, "narrow Home"), (original, "original Home")] {
        window
            .update(cx, |_, win, _| win.resize(target))
            .expect("resize Home");
        wait_for_ui(cx, app, stage, |cx| {
            window
                .update(cx, |_, win, _| win.viewport_size() == target)
                .expect("read viewport")
        })
        .await;
        settle_and_draw(cx, window).await;
        if target == narrow {
            assert!(
                !observe_frame(cx, window)
                    .iter()
                    .any(|node| node.id.as_deref() == Some("sidebar-add-project-btn")),
                "narrow Home starts with the sidebar closed"
            );
            click_node(cx, window, "header-toggle-sidebar-btn");
            settle_and_draw(cx, window).await;
            assert_click_opens_add_project(cx, app, window, "sidebar-add-project-btn").await;
            click_node(cx, window, "header-toggle-sidebar-btn");
            settle_and_draw(cx, window).await;
        }
    }
}

#[cfg(feature = "gallery-observe")]
fn assert_home_bar_state(
    cx: &mut gpui::AsyncApp,
    window: AnyWindowHandle,
    projects: &[&str],
    label: &str,
) {
    let nodes = observe_frame(cx, window);
    let has = |id: &str| nodes.iter().any(|node| node.id.as_deref() == Some(id));
    let project_count = projects.len();
    assert!(
        !has("home-add-project"),
        "home-add-project must be absent on {label} (projects={project_count})"
    );
    let has_change_target = has("pre-send-change-target");
    assert_eq!(
        has_change_target,
        project_count > 0,
        "pre-send-change-target presence on {label} (projects={project_count})"
    );
    visible_center(&nodes, "sidebar-add-project-btn");
    let rows: Vec<Vec<&str>> = nodes
        .iter()
        .enumerate()
        .filter(|(_, node)| {
            node.id
                .as_deref()
                .and_then(|id| id.strip_prefix("sidebar-project-"))
                .is_some_and(|ix| ix.parse::<usize>().is_ok())
        })
        .map(|(index, row)| {
            nodes
                .iter()
                .skip(index + 1)
                .take_while(|child| child.depth > row.depth)
                .filter_map(|child| child.text.as_ref().map(|text| text.text.as_str()))
                .collect()
        })
        .collect();
    assert_eq!(
        rows.len(),
        project_count,
        "sidebar rows on {label}: {rows:?}"
    );
    for name in projects {
        assert!(
            rows.iter().any(|row| row.contains(name)),
            "{name} missing from sidebar on {label}: {rows:?}"
        );
    }
    println!(
        "HOME_BAR_VERIFIED label={label} projects={project_count} home_add_project=absent change_target={has_change_target} sidebar_plus=visible sidebar_rows={rows:?}"
    );
}

#[cfg(feature = "gallery-observe")]
fn assert_home_target_bar(
    cx: &mut gpui::AsyncApp,
    window: AnyWindowHandle,
    stage: &str,
    expected: &[&str],
) {
    let nodes = observe_frame(cx, window);
    visible_center(&nodes, PRE_SEND_ACTION_IDS[0]);
    let row = nodes
        .iter()
        .find(|node| node.id.as_deref() == Some(PRE_SEND_ACTION_IDS[0]))
        .and_then(|node| node.parent)
        .expect("row around the target button");
    let shown: Vec<&str> = nodes
        .iter()
        .skip(row + 1)
        .take_while(|child| child.depth > nodes[row].depth)
        .filter_map(|child| child.text.as_ref().map(|text| text.text.as_str()))
        .collect();
    assert_eq!(shown, expected, "Home target bar text at {stage}");
    println!("HOME_TARGET_BAR_VERIFIED stage={stage} text={shown:?}");
}

#[cfg(feature = "gallery-observe")]
async fn assert_home_target_selection(
    cx: &mut gpui::AsyncApp,
    app: &Entity<DeskApp>,
    window: AnyWindowHandle,
    project_id: &str,
    project_name: &str,
) {
    let selected = |cx: &mut gpui::AsyncApp| {
        app.read_with(cx, |app, cx| app.current_home_target_summary(cx).target)
            .expect("read Home target")
    };
    assert_eq!(selected(cx), PreSendTargetKind::HomeGeneral);
    assert_home_target_bar(cx, window, "unselected", &["프로젝트 선택"]);

    click_node(cx, window, PRE_SEND_ACTION_IDS[0]);
    wait_for_ui(cx, app, "project picker open after click", |cx| {
        app.read_with(cx, |app, _| app.show_global_search_modal)
            .expect("read project picker")
    })
    .await;
    settle_and_draw(cx, window).await;
    let nodes = observe_frame(cx, window);
    let row = nodes
        .iter()
        .enumerate()
        .filter(|(_, node)| {
            node.id
                .as_deref()
                .is_some_and(|id| id.starts_with("directory-row-"))
        })
        .find(|(index, row)| {
            nodes
                .iter()
                .skip(index + 1)
                .take_while(|child| child.depth > row.depth)
                .any(|child| {
                    child
                        .text
                        .as_ref()
                        .is_some_and(|text| text.text == project_name)
                })
        })
        .and_then(|(_, row)| row.id.clone())
        .expect("project row in the picker");
    click_node(cx, window, &row);
    wait_for_ui(cx, app, "project picked as Home target", |cx| {
        app.read_with(cx, |app, cx| {
            !app.show_global_search_modal
                && app.current_home_target_summary(cx).target != PreSendTargetKind::HomeGeneral
        })
        .expect("read picked Home target")
    })
    .await;
    settle_and_draw(cx, window).await;
    assert_eq!(
        selected(cx),
        PreSendTargetKind::ProjectPm {
            project_id: project_id.to_string(),
            stale_epoch: false,
        }
    );
    let label = format!("{project_name} · 답장: 프로젝트 담당자");
    assert_home_target_bar(cx, window, "selected", &[&label, "변경", "대상 해제"]);

    click_node(cx, window, PRE_SEND_ACTION_IDS[1]);
    settle_and_draw(cx, window).await;
    assert_eq!(selected(cx), PreSendTargetKind::HomeGeneral);
    assert_home_target_bar(cx, window, "cleared", &["프로젝트 선택"]);
}

#[cfg(feature = "gallery-observe")]
async fn assert_pre_send_keyboard_order(
    cx: &mut gpui::AsyncApp,
    app: &Entity<DeskApp>,
    window: AnyWindowHandle,
    project_id: &str,
    project_name: &str,
) {
    let prev_diff = app
        .read_with(cx, |app, _| app.right_panel.diff_open)
        .expect("read diff_open");
    app.update(cx, |app, cx| {
        let epoch = app.project_target_epochs.get(project_id).cloned();
        *app.home_project_target_slot
            .lock()
            .expect("home_project_target") = Some(HomeProjectTarget {
            project_id: project_id.to_string(),
            project_name: project_name.to_string(),
            target_epoch: epoch,
        });
        app.pending_target_suggestion = Some(TargetSuggestion::new(
            PreSendTargetKind::ProjectPm {
                project_id: project_id.to_string(),
                stale_epoch: false,
            },
            project_name.to_string(),
            "키보드 순서 점검".to_string(),
        ));
        app.right_panel.diff_open = true;
        app.right_panel.image_preview = None;
        app.sync_pre_send_readiness_slot(cx);
        cx.notify();
    })
    .expect("prepare pre-send action controls");
    settle_and_draw(cx, window).await;

    let nodes = observe_frame(cx, window);
    assert!(
        !nodes
            .iter()
            .any(|node| node.id.as_deref() == Some("home-add-project")),
        "home-add-project appeared in pre-send bar with active target and suggestion"
    );
    let centers = PRE_SEND_ACTION_IDS.map(|id| visible_center(&nodes, id));
    window
        .update(cx, |_, win, cx| {
            let outside = point(px(1.0), px(1.0));
            let handles = centers.map(|center| {
                win.blur();
                let handle = press_and_release(win, cx, center, outside)
                    .expect("pre-send action takes focus on press");
                win.draw(cx).clear();
                handle
            });
            for (index, handle) in handles.iter().enumerate() {
                assert!(
                    handles[index + 1..].iter().all(|other| other != handle),
                    "{} shares focus with another action",
                    PRE_SEND_ACTION_IDS[index]
                );
            }
            handles[0].focus(win);
            win.draw(cx).clear();
            for (key, order) in [("tab", [1, 2, 3, 4]), ("shift-tab", [3, 2, 1, 0])] {
                for index in order {
                    win.dispatch_keystroke(
                        gpui::Keystroke::parse(key).expect("navigation shortcut"),
                        cx,
                    );
                    assert!(
                        handles[index].is_focused(win),
                        "{key} did not reach {}",
                        PRE_SEND_ACTION_IDS[index]
                    );
                    win.draw(cx).clear();
                }
            }
            assert!(
                app.read(cx).pending_target_suggestion.is_some(),
                "moving focus must not run an action"
            );
            handles[4].focus(win);
            win.draw(cx).clear();
            win.observe_dispatch_event(
                gpui::PlatformInput::KeyUp(gpui::KeyUpEvent {
                    keystroke: gpui::Keystroke::parse("enter").expect("activation key"),
                }),
                cx,
            );
            assert!(
                !app.read(cx)
                    .pending_target_suggestion
                    .as_ref()
                    .is_some_and(TargetSuggestion::is_active),
                "enter on the focused last action did not dismiss the suggestion"
            );
            win.blur();
        })
        .expect("move keyboard focus across pre-send actions");
    println!(
        "PRE_SEND_KEYBOARD_ORDER_VERIFIED tab=true shift_tab=true enter=true ids={PRE_SEND_ACTION_IDS:?}"
    );

    app.update(cx, |app, cx| {
        *app.home_project_target_slot
            .lock()
            .expect("home_project_target") = None;
        app.pending_target_suggestion = None;
        app.right_panel.diff_open = prev_diff;
        app.sync_pre_send_readiness_slot(cx);
        cx.notify();
    })
    .expect("restore pre-send state");
    settle_and_draw(cx, window).await;
}

#[cfg(feature = "gallery-observe")]
async fn assert_compact_host_notice(
    cx: &mut gpui::AsyncApp,
    app: &Entity<DeskApp>,
    window: AnyWindowHandle,
) {
    use crate::ui_components::nara::{HostPressureKind, HostResourcesSnapshot};

    let original = window.update(cx, |_, w, _| w.viewport_size()).unwrap();
    let small = size(px(400.), px(380.));
    window.update(cx, |_, w, _| w.resize(small)).unwrap();
    wait_for_ui(cx, app, "compact host notice", |cx| {
        window
            .update(cx, |_, w, _| w.viewport_size() == small)
            .unwrap()
    })
    .await;
    let prior = app
        .update(cx, |app, cx| {
            let state = &mut app.surface_state;
            let prior = (state.host_resources.take(), state.host_alert_menu_open);
            state.host_alert_menu_open = false;
            cx.notify();
            prior
        })
        .unwrap();
    let absent = observe_frame(cx, window);
    assert!(
        !absent
            .iter()
            .any(|n| n.id.as_deref() == Some("host-notice-compact-scroll"))
    );
    visible_center(&absent, "thread-composer-card");
    let long_name = "사무실 디자인 작업용 공유 컴퓨터 ".repeat(5);
    let decomposed = "\u{1109}\u{1162}".repeat(60);
    let fits_two_lines = "가".repeat(33);
    for name in [
        "작업실",
        "Office-MacBook-Pro",
        "studio-mac-seoul-a.local",
        "studio-mac-seoul-b.local",
        "사무실 디자인 작업용 공유 \u{1109}\u{1162}맥북",
        "very-long-development-workstation-hostname-01",
        fits_two_lines.as_str(),
        decomposed.as_str(),
        long_name.as_str(),
    ] {
        app.update(cx, |app, cx| {
            app.surface_state.host_resources = Some(HostResourcesSnapshot {
                host_name: Some(name.into()),
                cpu_busy_ratio: Some(0.94),
                overloaded: true,
                pressure_kind: Some(HostPressureKind::Cpu),
                memory_total_bytes: None,
                memory_used_bytes: None,
                disk_free_bytes: None,
                disk_low: false,
                waiting_tasks_count: Some(2),
            });
            cx.notify();
        })
        .unwrap();
        let nodes = observe_frame(cx, window);
        let title = nodes
            .iter()
            .filter_map(|node| node.text.as_ref())
            .find(|t| t.shown.ends_with("바빠요"))
            .expect("visible host pressure title");
        assert!(title.shown.starts_with(name.chars().next().unwrap()));
        if name == decomposed {
            let (first, last) = title.shown.split_once('…').expect("shortened host name");
            assert!(first.replace("\u{1109}\u{1162}", "").is_empty());
            let tail = last.strip_suffix("가 바빠요").unwrap();
            assert!(!tail.is_empty() && tail.replace("\u{1109}\u{1162}", "").is_empty());
        } else if name == long_name {
            assert!(title.shown.contains('…'));
        } else if name != "very-long-development-workstation-hostname-01" {
            assert!(
                title.shown.starts_with(name),
                "unnecessary abbreviation: {}",
                title.shown
            );
        }
        let metrics = nodes
            .iter()
            .find(|n| n.text.as_ref().is_some_and(|t| t.shown.contains("CPU 94%")))
            .expect("host metrics");
        assert!(
            metrics.bounds.top() >= metrics.clip.top()
                && metrics.bounds.bottom() <= metrics.clip.bottom(),
            "host metrics clipped {:?} in {:?}",
            metrics.bounds,
            metrics.clip
        );
        visible_center(&nodes, "host-alert-more");
        visible_center(&nodes, "thread-composer-card");
        if name == long_name {
            capture_product(cx, app, window, "host-compact").await;
        }
        click_node(cx, window, "host-alert-more");
        let expanded = observe_frame(cx, window);
        let reason = expanded
            .iter()
            .find(|node| {
                node.text
                    .as_ref()
                    .is_some_and(|t| t.shown.contains("기다리고"))
            })
            .expect("host reason");
        assert!(
            reason.bounds.top() >= reason.clip.top()
                && reason.bounds.bottom() <= reason.clip.bottom()
        );
        visible_center(&expanded, "host-alert-snooze-hour");
        visible_center(&expanded, "thread-composer-card");
        if name == long_name {
            capture_product(cx, app, window, "host-expanded").await;
        }
        click_node(cx, window, "host-alert-more");
        let folded = observe_frame(cx, window);
        assert!(
            !folded
                .iter()
                .any(|n| n.id.as_deref() == Some("host-alert-snooze-hour"))
        );
        visible_center(&folded, "host-alert-more");
    }
    for (kind, text, metric) in [
        (
            HostPressureKind::Disk,
            "저장 공간이 부족해요",
            "남은 공간 3 GB",
        ),
        (
            HostPressureKind::Memory,
            "메모리가 거의 다 찼어요",
            "15 / 16 GB 사용 중",
        ),
        (HostPressureKind::Cpu, "바빠요", "CPU 94%"),
    ] {
        app.update(cx, |app, cx| {
            let snapshot = app.surface_state.host_resources.as_mut().unwrap();
            snapshot.pressure_kind = Some(kind);
            snapshot.disk_low = true;
            snapshot.disk_free_bytes = Some(3_000_000_000);
            snapshot.memory_total_bytes = Some(16 << 30);
            snapshot.memory_used_bytes = Some(15 << 30);
            cx.notify();
        })
        .unwrap();
        let nodes = observe_frame(cx, window);
        for expected in [text, metric, "남은 공간 3 GB"] {
            let n = nodes
                .iter()
                .find(|n| n.text.as_ref().is_some_and(|t| t.shown.contains(expected)))
                .unwrap_or_else(|| panic!("missing {expected}"));
            assert!(
                n.bounds.top() >= n.clip.top() && n.bounds.bottom() <= n.clip.bottom(),
                "clipped {expected} {:?} in {:?}",
                n.bounds,
                n.clip
            );
        }
        visible_center(&nodes, "thread-composer-card");
    }
    app.update(cx, |app, cx| {
        (
            app.surface_state.host_resources,
            app.surface_state.host_alert_menu_open,
        ) = prior;
        cx.notify();
    })
    .unwrap();
    window.update(cx, |_, w, _| w.resize(original)).unwrap();
    settle_and_draw(cx, window).await;
}

#[cfg(feature = "gallery-observe")]
async fn reveal_account_preview(
    cx: &mut gpui::AsyncApp,
    app: &Entity<DeskApp>,
    window: AnyWindowHandle,
) {
    let preview = observe_frame(cx, window)
        .into_iter()
        .find(|node| node.id.as_deref() == Some("account-impact-preview-box"))
        .expect("disconnect preview in account settings");
    app.update(cx, |app, cx| {
        let offset = app.settings_scroll.offset();
        let delta = preview.clip.center().y - preview.bounds.center().y;
        app.settings_scroll
            .set_offset(gpui::point(offset.x, offset.y + delta));
        cx.notify();
    })
    .expect("scroll account preview into view");
    settle_and_draw(cx, window).await;
    let nodes = observe_frame(cx, window);
    visible_center(&nodes, "account-impact-cancel");
    visible_center(&nodes, "account-impact-confirm");
}

#[cfg(feature = "gallery-observe")]
async fn capture_product(
    cx: &mut gpui::AsyncApp,
    app: &Entity<DeskApp>,
    window: AnyWindowHandle,
    stage: &str,
) {
    let Some(folder) = std::env::var_os("AF_GPUI_CAPTURE_DIR").map(PathBuf::from) else {
        return;
    };
    std::fs::create_dir_all(&folder).expect("create evidence directory");
    let original = window.update(cx, |_, w, _| w.viewport_size()).unwrap();
    let original_mode = app.read_with(cx, |app, _| app.theme_mode).unwrap();
    for (width, height) in [(400, 380), (960, 720), (1440, 900), (1920, 1080)] {
        let wanted = size(px(width as f32), px(height as f32));
        window.update(cx, |_, w, _| w.resize(wanted)).unwrap();
        wait_for_ui(cx, app, "capture target resize", |cx| {
            window
                .update(cx, |_, w, _| w.viewport_size() == wanted)
                .unwrap()
        })
        .await;
        for (theme, mode) in [("dark", ThemeMode::Dark), ("light", ThemeMode::Light)] {
            app.update(cx, |app, cx| app.set_theme_mode(mode, cx))
                .unwrap();
            settle_and_draw(cx, window).await;
            if stage == "disconnect" {
                reveal_account_preview(cx, app, window).await;
            }
            let ((w,h,mut bytes),rows)=window.update(cx,|_,win,cx| {
                win.observe_begin(); win.draw(cx).clear(); let nodes=win.observe_take();
                let rect=|b: gpui::Bounds<gpui::Pixels>| [f32::from(b.origin.x),f32::from(b.origin.y),f32::from(b.size.width),f32::from(b.size.height)];
                if matches!(stage, "home-zero" | "home" | "home-multi" | "project") {
                    assert_product_header(&nodes, stage, width);
                }
                if matches!(stage, "home-zero" | "home" | "home-multi" | "starter") {
                    let visible = |id: &str| {
                        let node = nodes.iter().find(|node| node.id.as_deref() == Some(id))
                            .unwrap_or_else(|| panic!("missing {id} in {stage} at {width}x{height}"));
                        assert!(
                            node.bounds.size.height > px(0.)
                                && node.bounds.size.width > px(0.)
                                && node.bounds.top() >= node.clip.top()
                                && node.bounds.bottom() <= node.clip.bottom()
                                && node.bounds.left() >= node.clip.left()
                                && node.bounds.right() <= node.clip.right(),
                            "{id} clipped in {stage} at {width}x{height}"
                        );
                    };
                    visible("thread-composer-card");
                }
                let rows=nodes.into_iter().filter(|n| n.id.is_some() || n.text.is_some()).map(|n| json!({"id":n.id,"bounds":rect(n.bounds),"clip":rect(n.clip),"text_node":n.text.is_some()})).collect::<Vec<_>>();
                (win.observe_render_image().expect("actual Metal frame"),rows)
            }).expect("read Metal and accessibility geometry");
            if matches!(stage, "home-zero" | "home" | "home-multi") {
                assert!(
                    !rows.iter().any(|row| row["id"] == "home-add-project"),
                    "unexpected home-add-project in {stage} at {width}"
                );
                let has_change_target =
                    rows.iter().any(|row| row["id"] == "pre-send-change-target");
                if stage == "home-zero" {
                    assert!(
                        !has_change_target,
                        "unexpected pre-send-change-target in {stage} at {width}"
                    );
                } else {
                    assert!(
                        has_change_target,
                        "missing pre-send-change-target in {stage} at {width}"
                    );
                }
                if width >= 970 {
                    assert!(
                        rows.iter()
                            .any(|row| row["id"] == "sidebar-add-project-btn"),
                        "missing sidebar-add-project-btn in {stage} at {width}"
                    );
                }
            }
            for p in bytes.chunks_exact_mut(4) {
                p.swap(0, 2);
            }
            let name = format!("{stage}-{width}x{height}-{theme}");
            image::save_buffer(
                folder.join(format!("{name}.png")),
                &bytes,
                w,
                h,
                image::ColorType::Rgba8,
            )
            .unwrap();
            std::fs::write(
                folder.join(format!("{name}.json")),
                serde_json::to_vec(&rows).unwrap(),
            )
            .unwrap();
            println!("PRODUCT_FRAME {name} {w}x{h}");
        }
    }
    app.update(cx, |app, cx| app.set_theme_mode(original_mode, cx))
        .unwrap();
    window.update(cx, |_, w, _| w.resize(original)).unwrap();
    settle_and_draw(cx, window).await;
}

#[cfg(feature = "gallery-observe")]
fn assert_review_outcomes_frame(
    cx: &mut gpui::AsyncApp,
    window: AnyWindowHandle,
    heading: &str,
) -> Vec<gpui::observe::ObservedNode> {
    let nodes = window
        .update(cx, |_, w, cx| {
            w.observe_begin();
            w.draw(cx).clear();
            w.observe_take()
        })
        .expect("observe review outcomes");
    let node = nodes
        .iter()
        .find(|node| {
            node.text
                .as_ref()
                .is_some_and(|text| text.text.chars().eq(heading.chars()))
        })
        .unwrap_or_else(|| panic!("missing {heading}"));
    let text = node.text.as_ref().expect("heading text");
    let end = node.bounds.left() + px(text.width);
    assert!(
        text.width > 0.
            && text.shown == text.text
            && node.bounds.size.height > px(0.)
            && node.bounds.left() >= node.clip.left()
            && end <= node.clip.right()
            && node.bounds.top() >= node.clip.top()
            && node.bounds.bottom() <= node.clip.bottom(),
        "{heading} clipped: {:?} in {:?}",
        node.bounds,
        node.clip,
    );
    let mut allowed = vec![
        "evaluation-project".to_string(),
        "evaluation-refresh".to_string(),
    ];
    allowed.extend((0..5).map(|i| format!("evaluation-tab-{i}")));
    let ids: Vec<&str> = nodes
        .iter()
        .filter_map(|node| node.id.as_deref())
        .filter(|id| id.starts_with("evaluation-"))
        .collect();
    for id in &allowed {
        assert!(ids.contains(&id.as_str()), "missing {id} with {heading}");
    }
    assert!(
        ids.iter().all(|id| allowed.iter().any(|a| a == id)),
        "unexpected review actions with {heading}: {ids:?}"
    );
    nodes
}

#[cfg(feature = "gallery-observe")]
fn click_review_daily_tab(
    cx: &mut gpui::AsyncApp,
    window: AnyWindowHandle,
    nodes: &[gpui::observe::ObservedNode],
) {
    let label = "일일 집계";
    let viewport = window
        .update(cx, |_, w, _| w.viewport_size())
        .expect("read daily tab viewport");
    let tab = nodes
        .iter()
        .enumerate()
        .find(|&(index, node)| {
            node.id
                .as_deref()
                .is_some_and(|id| id.starts_with("evaluation-tab-"))
                && nodes
                    .iter()
                    .skip(index + 1)
                    .take_while(|child| child.depth > node.depth)
                    .any(|child| {
                        child
                            .text
                            .as_ref()
                            .is_some_and(|text| text.text.chars().eq(label.chars()))
                    })
        })
        .map(|(_, node)| node)
        .unwrap_or_else(|| panic!("missing {label} tab"));
    let id = tab.id.as_deref().expect("daily tab id");
    assert_eq!(id, "evaluation-tab-4", "{label} tab id");
    let bounds = tab.bounds;
    assert!(
        bounds.size.width > px(0.)
            && bounds.size.height > px(0.)
            && bounds.left() >= tab.clip.left()
            && bounds.right() <= tab.clip.right()
            && bounds.top() >= tab.clip.top()
            && bounds.bottom() <= tab.clip.bottom()
            && bounds.left() >= px(0.)
            && bounds.top() >= px(0.)
            && bounds.right() <= viewport.width
            && bounds.bottom() <= viewport.height,
        "{label} tab hidden: {bounds:?} in {:?} at {viewport:?}",
        tab.clip,
    );
    let position = bounds.center();
    window
        .update(cx, |_, win, cx| {
            press_and_release(win, cx, position, position);
        })
        .expect("dispatch daily tab click through window handlers");
    println!("REVIEW_TAB_CLICKED id={id} label={label}");
}

fn footer_cells(
    geometry: &std::collections::BTreeMap<&'static str, gpui::Bounds<gpui::Pixels>>,
    footer: gpui::Bounds<gpui::Pixels>,
) -> Vec<gpui::Bounds<gpui::Pixels>> {
    let cells: Vec<_> = [
        "sidebar-footer-tools",
        "sidebar-footer-usage",
        "sidebar-footer-settings",
    ]
    .iter()
    .map(|key| *geometry.get(key).unwrap_or_else(|| panic!("missing {key}")))
    .collect();
    for (index, cell) in cells.iter().enumerate() {
        assert!(
            cell.size.width >= px(crate::theme::component_size::CONTROL_LG)
                && cell.size.height >= px(crate::theme::component_size::CONTROL_SM)
                && cell.left() >= footer.left()
                && cell.right() <= footer.right()
                && cell.top() >= footer.top()
                && cell.bottom() <= footer.bottom(),
            "footer cell {index} outside the footer: {cell:?} in {footer:?}"
        );
        assert!(
            cells[index + 1..]
                .iter()
                .all(|other| !cell.intersects(other)),
            "footer cell {index} overlaps another one: {cells:?}"
        );
    }
    cells
}

async fn assert_empty_project_layout(
    cx: &mut gpui::AsyncApp,
    app: &Entity<DeskApp>,
    window: AnyWindowHandle,
    session: &str,
) {
    let probe: crate::bots_pane::LayoutProbe = Default::default();
    wait_for_ui(cx, app, "empty project chat hydration", |cx| {
        app.read_with(cx, |app, cx| {
            let pane = app.thread_pane.read(cx);
            app.center_mode == CenterMode::Project
                && pane.session_id.as_deref() == Some(session)
                && !pane.loading
                && pane.items.is_empty()
        })
        .expect("read selected empty chat")
    })
    .await;
    app.update(cx, |app, cx| {
        app.thread_pane.update(cx, |pane, cx| {
            pane.layout_probe = Some(probe.clone());
            cx.notify();
        })
    })
    .expect("install project layout probe");
    app.update(cx, |app, cx| {
        app.task_pane.update(cx, |pane, cx| {
            pane.layout_probe = Some(probe.clone());
            cx.notify();
        });
    })
    .expect("install sidebar layout probe");
    #[cfg(feature = "gallery-observe")]
    capture_product(cx, app, window, "project").await;
    {
        use crate::theme::nara_layout::{
            SIDEBAR_NARROW_PX, SIDEBAR_WIDE_PX, sidebar_width_for_viewport,
        };
        for (viewport, height, expected) in [
            (640.0, 640.0, 0.0),
            (900.0, 640.0, SIDEBAR_NARROW_PX),
            (1024.0, 700.0, SIDEBAR_WIDE_PX),
            (1280.0, 800.0, SIDEBAR_WIDE_PX),
            (1440.0, 900.0, SIDEBAR_WIDE_PX),
            (1280.0, 420.0, 0.0),
        ] {
            assert_eq!(
                sidebar_width_for_viewport(viewport, height),
                expected,
                "nara rail width at {viewport}x{height}"
            );
        }
    }
    for (width, height) in [(1280.0, 800.0), (900.0, 640.0), (640.0, 640.0)] {
        let target = size(px(width), px(height));
        window
            .update(cx, |_, w, _| w.resize(target))
            .expect("resize project chat");
        wait_for_ui(cx, app, "project viewport resize", |cx| {
            window
                .update(cx, |_, w, _| w.viewport_size() == target)
                .expect("read viewport")
        })
        .await;
        probe.lock().expect("clear old geometry").clear();
        settle_and_draw(cx, window).await;
        let (rail, sidebar, narrow_open) = app
            .read_with(cx, |app, _| {
                (
                    app.workspace_rail_width_for_viewport(width, height),
                    app.show_sidebar,
                    app.narrow_start_rail_expanded,
                )
            })
            .expect("read workspace rail");
        let expected_rail = if crate::theme::nara_layout::resolve_shell_breakpoint(width, height)
            == crate::theme::nara_layout::ShellBreakpoint::Phone
        {
            if narrow_open {
                crate::theme::nara_layout::SIDEBAR_NARROW_PX
            } else {
                0.
            }
        } else if sidebar {
            crate::theme::nara_layout::sidebar_width_for_viewport(width, height)
        } else {
            0.
        };
        assert_eq!(
            rail, expected_rail,
            "{width}x{height}: workspace rail width"
        );
        let geometry = probe.lock().expect("read geometry");
        if rail > 0. {
            let footer = geometry
                .get("sidebar-footer")
                .expect("visible sidebar footer");
            assert!(
                (f32::from(footer.size.width) + crate::theme::border::HAIRLINE - rail).abs() < 1.
            );
            let cells = footer_cells(&geometry, *footer);
            println!("FOOTER_EMPTY {width}x{height} footer={footer:?} cells={cells:?}");
        }
        let visible = |key| {
            let b = *geometry
                .get(key)
                .unwrap_or_else(|| panic!("{width}x{height}: missing {key}"));
            assert!(
                b.size.width > px(0.)
                    && b.size.height > px(0.)
                    && b.left() >= px(0.)
                    && b.right() <= target.width
                    && b.top() >= px(0.)
                    && b.bottom() <= target.height,
                "{width}x{height}: clipped {key} {b:?}"
            );
            b
        };
        let tabs = visible("project-tabs");
        let problem = visible("project-starter-problem-session-row");
        let overview = if width > crate::theme::nara_layout::BREAKPOINT_OVERLAY_MAX_PX {
            crate::theme::nara_layout::thread_dock_width_px(width)
        } else {
            0.
        };
        let workspace = width - rail - overview;
        let composer = visible("thread-composer-card");
        let input = visible("thread-composer-input");
        let send = visible("thread-send-btn");
        let mic_reserve = if cfg!(target_os = "macos") {
            crate::theme::composer_layout::SEND + crate::theme::space::S2U
        } else {
            0.0
        };
        let effective_width = f32::from(input.size.width)
            + crate::theme::space::both_sides(crate::theme::composer_layout::FIELD_INSET)
            - mic_reserve;
        let composer_layout = crate::composer::ComposerLayout::for_width(effective_width);
        let button = composer_layout.button();
        assert_eq!(
            send.size,
            size(px(button), px(button)),
            "shared send hit area"
        );
        assert!(composer.size.width <= px(crate::theme::component_size::COMPOSER_MAX_WIDTH));
        assert!(composer.size.height >= px(crate::theme::component_size::COMPOSER_MIN_HEIGHT));
        let scroll = app
            .read_with(cx, |app, _| app.project_starter_scroll.clone())
            .expect("read project starter viewport");
        let viewport = scroll.bounds();
        assert!(viewport.bottom() <= composer.top());
        let last = geometry["project-starter-last"];
        assert!(
            last.bottom() <= viewport.bottom() + scroll.max_offset().height + px(1.),
            "last card must be reachable: {last:?} vs {viewport:?}"
        );
        let starter = visible("project-starter-card");
        assert_eq!(
            starter.top() < last.top(),
            workspace < crate::theme::project_home_layout::STARTER_GRID_MIN,
            "responsive starter layout"
        );
        assert!(
            starter.bottom() <= viewport.bottom() + px(1.),
            "first card must fit above composer: {starter:?} vs {viewport:?}"
        );
        let content = geometry
            .get("project-starter-content")
            .copied()
            .unwrap_or_else(|| panic!("{width}x{height}: missing project-starter-content"));
        assert!(
            content.top() >= viewport.top() - px(1.),
            "{width}x{height}: starter content top must stay reachable: {content:?} vs {viewport:?}"
        );
        if scroll.max_offset().height <= px(0.5) {
            let above = f32::from(content.top() - viewport.top());
            let below = f32::from(viewport.bottom() - content.bottom());
            assert!(
                (above - below).abs() <= 1.,
                "{width}x{height}: starter content must center in its viewport: above={above} below={below} {content:?} vs {viewport:?}"
            );
        } else {
            assert!(
                content.bottom() <= viewport.bottom() + scroll.max_offset().height + px(1.),
                "{width}x{height}: overflowing starter content must stay scrollable: {content:?} vs {viewport:?}"
            );
        }
        let arrow = visible("project-starter-arrow");
        let icon = px(crate::theme::component_size::ICON_LG);
        assert_eq!(arrow.size, size(icon, icon));
        assert!(
            (f32::from(starter.right() - arrow.right()) - crate::theme::space::S4U).abs() <= 1.,
            "starter arrow right inset: {starter:?} / {arrow:?}"
        );
        let inset = crate::theme::space::S4U;
        let near = |actual: gpui::Pixels, expected: f32| (f32::from(actual) - expected).abs() <= 1.;
        let tile = visible("project-starter-icon");
        let avatar = px(crate::theme::component_size::AVATAR_MD);
        assert_eq!(tile.size, size(avatar, avatar), "starter leading tile size");
        assert!(
            near(tile.left() - starter.left(), inset),
            "starter tile left inset: {starter:?} / {tile:?}"
        );
        assert!(
            near(tile.center().y - arrow.center().y, 0.),
            "starter tile and arrow share a row: {tile:?} / {arrow:?}"
        );
        if workspace < crate::theme::project_home_layout::STARTER_GRID_MIN {
            assert!(
                near(starter.center().y - tile.center().y, 0.),
                "single-column tile centered: {starter:?} / {tile:?}"
            );
        } else {
            let label = visible("project-starter-label");
            assert!(
                starter.size.height >= px(crate::theme::project_home_layout::STARTER_HEIGHT),
                "starter card height: {starter:?}"
            );
            assert!(
                near(tile.top() - starter.top(), inset),
                "starter tile top inset: {starter:?} / {tile:?}"
            );
            assert!(
                near(starter.bottom() - label.bottom(), inset)
                    && label.top() - tile.bottom() >= px(crate::theme::space::S3U),
                "starter title sits on the bottom inset: {starter:?} / {label:?}"
            );
        }
        let send_center = 0.0;
        let pad_bottom = if composer_layout.full {
            crate::theme::composer_layout::PAD_BOTTOM
        } else {
            crate::theme::composer_layout::PAD_BOTTOM_COMPACT
        };
        let send_bottom = pad_bottom + send_center;
        let send_right = crate::theme::composer_layout::INSET;
        assert!(
            near(composer.bottom() - send.bottom(), send_bottom),
            "send bottom inset: {composer:?} / {send:?}"
        );
        assert!(
            near(composer.right() - send.right(), send_right),
            "send right inset: {composer:?} / {send:?}"
        );
        for key in [
            "project-overview",
            "project-environment",
            "project-connections",
            "project-manager",
        ] {
            let pill = visible(key);
            assert!(
                tabs.bottom() <= pill.top() && pill.bottom() <= problem.top(),
                "{key} overlaps project navigation"
            );
        }
        assert!(
            problem.bottom() <= composer.top()
                && composer.bottom() >= target.height - px(100.)
                && send.top() >= composer.top()
                && send.bottom() <= composer.bottom(),
            "project composer not pinned: {composer:?} send={send:?}"
        );
        println!(
            "PROJECT_EMPTY_LAYOUT {width}x{height} starter={starter:?} arrow={arrow:?} tabs={tabs:?} problem={problem:?} composer={composer:?} send={send:?}"
        );
    }
    window
        .update(cx, |_, w, cx| {
            app.update(cx, |app, cx| {
                app.toggle_diff_pane(w, cx);
                assert!(app.right_panel.diff_open, "inline evidence did not open");
                app.toggle_diff_pane(w, cx);
                assert!(!app.right_panel.diff_open, "project panel did not close");
            })
        })
        .expect("close project panel");
    let wide = size(px(1280.), px(800.));
    window
        .update(cx, |_, w, _| w.resize(wide))
        .expect("restore wide window");
    wait_for_ui(
        cx,
        app,
        "wide window before sidebar filter nav check",
        |cx| {
            window
                .update(cx, |_, w, _| w.viewport_size() == wide)
                .expect("read viewport")
        },
    )
    .await;
    for filter in [
        crate::ui_components::nara::ConversationFilter::Running,
        crate::ui_components::nara::ConversationFilter::Waiting,
        crate::ui_components::nara::ConversationFilter::Unread,
    ] {
        app.update(cx, |app, cx| {
            app.show_sidebar = true;
            app.task_pane.update(cx, |pane, cx| {
                pane.set_conversation_filter(filter, cx);
            });
            cx.notify();
        })
        .expect("set sidebar filter");
        probe
            .lock()
            .expect("clear probe before filter draw")
            .clear();
        settle_and_draw(cx, window).await;
        let geometry = probe.lock().expect("read geometry after filter draw");
        let nav = geometry
            .get("sidebar-primary-nav")
            .copied()
            .unwrap_or_else(|| panic!("sidebar-primary-nav missing under filter {filter:?}"));
        assert!(
            nav.size.width > px(0.)
                && nav.size.height > px(0.)
                && nav.left() >= px(0.)
                && nav.right() <= wide.width
                && nav.top() >= px(0.)
                && nav.bottom() <= wide.height,
            "sidebar-primary-nav invalid bounds under filter {filter:?}: {nav:?}"
        );
    }
    app.update(cx, |app, cx| {
        app.task_pane.update(cx, |pane, cx| {
            pane.set_conversation_filter(crate::ui_components::nara::ConversationFilter::All, cx);
            pane.layout_probe = None;
        });
        app.thread_pane
            .update(cx, |pane, _| pane.layout_probe = None)
    })
    .expect("reset sidebar filter and remove layout probe");
}

async fn assert_subscription_layout(
    cx: &mut gpui::AsyncApp,
    app: &Entity<DeskApp>,
    window: AnyWindowHandle,
    runtime: &tokio::runtime::Runtime,
    client: &DeskClient,
) {
    let viewport = size(px(1280.), px(800.));
    window
        .update(cx, |_, w, _| w.resize(viewport))
        .expect("resize for subscription");
    wait_for_ui(cx, app, "subscription viewport", |cx| {
        window
            .update(cx, |_, w, _| w.viewport_size() == viewport)
            .expect("subscription viewport")
    })
    .await;
    let probe: crate::bots_pane::LayoutProbe = Default::default();
    app.update(cx, |app, cx| {
        app.task_pane.update(cx, |pane, cx| {
            pane.layout_probe = Some(probe.clone());
            cx.notify();
        });
        cx.notify();
    })
    .expect("track subscription footer");
    let mut empty_height = None;
    let mut registered_account_id = None;
    for registered in [false, true] {
        if registered {
            let account = runtime
                .block_on(client.create_provider_account(
                    &desk_protocol::CreateProviderAccountRequest {
                        provider_kind: "claude".into(),
                        label: Some("Journey".into()),
                        display_alias: None,
                        auth_mode: desk_protocol::ProviderAccountAuthMode::SubscriptionCli,
                        profile_isolation: Some("isolated_dir".into()),
                        api_key: None,
                        endpoint_url: None,
                        default_model: None,
                        default_effort: None,
                    },
                ))
                .expect("register isolated subscription");
            let limits = runtime
                .block_on(client.get_usage_limits())
                .expect("read isolated usage");
            let accounts = runtime
                .block_on(client.list_provider_accounts())
                .expect("read isolated accounts");
            assert!(
                accounts
                    .accounts
                    .iter()
                    .any(|a| a.account.id == account.account.id)
            );
            registered_account_id = Some(account.account.id.clone());
            app.update(cx, |app, cx| {
                let state = &mut app.provider_accounts_state;
                state.accounts = accounts.accounts;
                state.account_list_loaded = Some(true);
                state.apply_limits(Ok(limits), Instant::now());
                cx.notify();
            })
            .expect("render registered account");
        }
        for mode in [ThemeMode::Dark, ThemeMode::Light] {
            probe.lock().expect("reset footer").clear();
            app.update(cx, |app, cx| app.set_theme_mode(mode, cx))
                .expect("apply theme");
            settle_and_draw(cx, window).await;
            let geometry = probe.lock().expect("footer geometry");
            let footer = geometry["sidebar-footer"];
            footer_cells(&geometry, footer);
            let empty = *empty_height.get_or_insert(footer.size.height);
            assert_eq!(
                footer.size.height, empty,
                "sidebar footer height must stay invariant for registered={registered} theme={mode:?}"
            );
            if let Some(expected_id) = registered_account_id.as_deref() {
                let has_account = app
                    .read_with(cx, |app, _| {
                        app.provider_accounts_state
                            .accounts
                            .iter()
                            .any(|a| a.account.id == expected_id)
                    })
                    .expect("read registered provider account");
                assert!(
                    has_account,
                    "registered subscription account {expected_id} missing from app state"
                );
            }
            println!("FOOTER registered={registered} theme={mode:?} bounds={footer:?}");
        }
    }
    let probe_id = registered_account_id.expect("registered subscription");
    let account_id = app
        .read_with(cx, |app, _| {
            app.provider_accounts_state
                .accounts
                .iter()
                .find(|item| {
                    item.account.auth_mode == desk_protocol::ProviderAccountAuthMode::ApiKey
                })
                .expect("separate account for disconnect")
                .account
                .id
                .clone()
        })
        .expect("read isolated key account");
    app.update(cx, |app, cx| {
        app.open_settings_overlay(
            Some(crate::SettingsPage::Native(
                crate::settings_pane::SettingsTab::Models,
            )),
            cx,
        );
        app.provider_accounts_state.accounts_collapsed = true;
        app.probe_subscription_account(probe_id.clone(), cx);
        assert_eq!(
            app.provider_accounts_state.probing_account_id.as_ref(),
            Some(&probe_id)
        );
        let generation = app
            .quota_connection_generation
            .load(std::sync::atomic::Ordering::Acquire);
        app.backend.fetch_provider_account_impact(
            generation,
            account_id.clone(),
            crate::provider_accounts_view::AccountImpactActionMode::Disconnect,
        );
    })
    .expect("request disconnect preview in account settings");
    wait_for_drawn_app(cx, app, window, "disconnect preview", |app, _| {
        app.provider_accounts_state
            .pending_impact
            .as_ref()
            .is_some_and(|dialog| dialog.account_id == account_id && !dialog.loading)
    })
    .await;
    app.read_with(cx, |app, _| {
        let state = &app.provider_accounts_state;
        let dialog = state.pending_impact.as_ref().expect("active preview");
        assert_eq!(
            dialog.impact.as_ref().expect("server impact").account_id,
            account_id
        );
        assert!(state.accounts_collapsed && state.show_accounts());
    })
    .expect("impact keeps the collapsed account list visible");
    #[cfg(feature = "gallery-observe")]
    {
        capture_product(cx, app, window, "disconnect").await;
        reveal_account_preview(cx, app, window).await;
        click_node(cx, window, "account-impact-cancel");
    }
    #[cfg(not(feature = "gallery-observe"))]
    app.read_with(cx, |app, _| {
        app.backend
            .ui_tx
            .try_send(BackendMsg::DismissAccountImpactDialog)
            .expect("cancel disconnect");
    })
    .expect("dismiss account preview");
    wait_for_drawn_app(cx, app, window, "restore collapsed list", |app, _| {
        let state = &app.provider_accounts_state;
        state.pending_impact.is_none() && state.accounts_collapsed && !state.show_accounts()
    })
    .await;
    app.update(cx, |app, cx| app.close_settings_overlay(None, cx))
        .expect("close account settings");
}

async fn assert_settings_layout(
    cx: &mut gpui::AsyncApp,
    app: &Entity<DeskApp>,
    window: AnyWindowHandle,
    project: &str,
) {
    let key = |cx: &mut gpui::AsyncApp, shortcut: &str| {
        window
            .update(cx, |_, w, cx| {
                w.dispatch_keystroke(gpui::Keystroke::parse(shortcut).expect("settings key"), cx);
            })
            .expect("dispatch settings key");
    };
    app.read_with(cx, |app, _| {
        app.backend
            .ui_tx
            .try_send(BackendMsg::NavigateSettings)
            .expect("navigate from sidebar settings button");
    })
    .expect("send settings navigation");
    wait_for_ui(cx, app, "sidebar settings opened", |cx| {
        app.read_with(cx, |app, _| {
            app.settings_open && app.center_mode == CenterMode::Project
        })
        .expect("check settings navigation")
    })
    .await;
    settle_and_draw(cx, window).await;
    let settings_body: crate::settings_pane::SettingsLayoutProbe = Default::default();
    app.update(cx, |app, cx| {
        app.settings_pane.update(cx, |pane, cx| {
            pane.layout_probe = Some(settings_body.clone());
            cx.notify();
        });
    })
    .expect("install settings layout probes");
    let assert_nav_geometry =
        |cx: &mut gpui::AsyncApp, width: f32, height: f32, expected_nav: f32, label: &str| {
            let (nav, nav_max) = app
                .read_with(cx, |app, _| {
                    (
                        app.settings_navigation_scroll.bounds(),
                        app.settings_navigation_scroll.max_offset(),
                    )
                })
                .expect("read settings navigation viewport");
            assert!(
                (f32::from(nav.size.width) - expected_nav).abs() <= 2.0,
                "{label}: settings nav width {nav:?} expected {expected_nav}"
            );
            assert!(
                nav.left() >= px(0.)
                    && nav.size.height > px(0.)
                    && nav.top() > px(0.)
                    && nav.bottom() <= px(height)
                    && nav.right() <= px(width)
                    && nav.size.height + nav_max.height > px(0.),
                "{label}: settings nav geometry {nav:?} max={nav_max:?}"
            );
        };
    let assert_body_geometry =
        |cx: &mut gpui::AsyncApp, width: f32, height: f32, expected_body: f32, label: &str| {
            let (viewport, max_offset) = app
                .read_with(cx, |app, _| {
                    (
                        app.settings_scroll.bounds(),
                        app.settings_scroll.max_offset(),
                    )
                })
                .expect("read settings body viewport");
            assert!(
                (f32::from(viewport.size.width) - expected_body).abs() <= 2.0,
                "{label}: settings body width {viewport:?} expected {expected_body}"
            );
            assert!(
                viewport.left() >= px(0.)
                    && viewport.size.height > px(0.)
                    && viewport.top() > px(0.)
                    && viewport.bottom() <= px(height)
                    && viewport.right() <= px(width),
                "{label}: settings body viewport {viewport:?}"
            );
            let probed = settings_body.borrow();
            let body = probed
                .iter()
                .find(|(tag, _)| tag == "settings-body[0]")
                .map(|(_, bounds)| *bounds)
                .unwrap_or_else(|| panic!("{label}: missing settings-body[0]"));
            assert!(
                body.size.width > px(0.)
                    && body.size.height > px(0.)
                    && body.left() >= viewport.left()
                    && body.right() <= viewport.right()
                    && body.top() >= viewport.top()
                    && body.bottom() <= viewport.bottom() + max_offset.height + px(1.),
                "{label}: settings body unreachable {body:?} in {viewport:?} max={max_offset:?}"
            );
        };
    for (width, height, index) in [
        (900., 640., false),
        (860., 640., false),
        (859., 640., true),
        (900., 540., true),
        (640., 640., true),
    ] {
        let target = size(px(width), px(height));
        let label = format!("{width}x{height}");
        window
            .update(cx, |_, w, _| w.resize(target))
            .expect("resize settings");
        wait_for_ui(cx, app, "settings viewport resize", |cx| {
            window
                .update(cx, |_, w, _| w.viewport_size() == target)
                .expect("settings viewport")
        })
        .await;
        settings_body.borrow_mut().clear();
        settle_and_draw(cx, window).await;
        let overlay = crate::settings_overlay::compute_settings_overlay_layout(width, height);
        app.read_with(cx, |app, _| {
            assert!(app.settings_open, "{label}");
            assert_eq!(app.center_mode, CenterMode::Project, "{label}");
            assert_eq!(app.settings_single_column, index, "{label}");
            assert!(!app.settings_detail_open, "{label}");
            assert_eq!(app.show_settings_index(), index, "{label}");
        })
        .expect("check settings layout");
        assert_nav_geometry(cx, width, height, overlay.nav_width_px, &label);
        if index {
            assert!(
                settings_body.borrow().is_empty(),
                "{label}: settings body must stay hidden while index owns the overlay"
            );
        } else {
            assert_body_geometry(
                cx,
                width,
                height,
                overlay.width_px - overlay.nav_width_px,
                &label,
            );
        }
    }
    key(cx, "secondary-f");
    settle_and_draw(cx, window).await;
    let search_focused = window
        .update(cx, |_, w, cx| {
            app.read_with(cx, |app, cx| {
                app.settings_search_input
                    .read(cx)
                    .focus_handle
                    .is_focused(w)
            })
        })
        .unwrap_or(false);
    app.read_with(cx, |app, _| {
        assert!(app.settings_open);
        assert!(!app.show_global_search_modal);
        assert!(app.show_settings_index());
        assert!(search_focused);
    })
    .expect("check inline settings search focus");
    app.update(cx, |app, cx| {
        app.choose_settings_page(
            crate::SettingsPage::Native(crate::settings_pane::SettingsTab::General),
            cx,
        );
    })
    .expect("open general detail on narrow viewport");
    settle_and_draw(cx, window).await;
    let narrow_overlay = crate::settings_overlay::compute_settings_overlay_layout(640., 640.);
    app.read_with(cx, |app, _| {
        assert!(app.settings_open);
        assert!(!app.show_settings_index());
        assert!(app.settings_detail_open);
    })
    .expect("check narrow detail open");
    assert_body_geometry(cx, 640., 640., narrow_overlay.width_px, "narrow detail");
    key(cx, "escape");
    settle_and_draw(cx, window).await;
    app.read_with(cx, |app, _| {
        assert!(app.settings_open);
        assert!(app.show_settings_index());
        assert!(!app.settings_detail_open);
    })
    .expect("escape returns to narrow list");
    app.update(cx, |app, cx| {
        app.settings_pane.update(cx, |pane, cx| {
            pane.layout_probe = None;
            pane.app_update.guide_open = true;
            cx.notify();
        });
    })
    .expect("simulate a hidden installation guide");
    settle_and_draw(cx, window).await;
    key(cx, "escape");
    settle_and_draw(cx, window).await;
    app.read_with(cx, |app, cx| {
        assert!(!app.settings_open);
        assert_eq!(app.center_mode, CenterMode::Project);
        assert!(!app.settings_pane.read(cx).app_update.guide_open);
    })
    .expect("return to compact project");
    println!("SETTINGS_SPLIT_AND_INDEX search=true back=true");
    let original = window
        .update(cx, |_, w, _| w.viewport_size())
        .expect("read viewport before review outcomes");
    let wide = size(px(1280.), px(800.));
    window
        .update(cx, |_, w, _| w.resize(wide))
        .expect("resize for review outcomes");
    wait_for_ui(cx, app, "review outcomes viewport", |cx| {
        window
            .update(cx, |_, w, _| w.viewport_size() == wide)
            .expect("review outcomes viewport")
    })
    .await;
    app.read_with(cx, |app, _| {
        assert_eq!(app.active_project_id.as_deref(), Some(project));
        app.backend
            .ui_tx
            .try_send(BackendMsg::NavigateSettings)
            .expect("navigate to settings for review outcomes");
    })
    .expect("send review outcomes navigation");
    wait_for_ui(cx, app, "settings reopened for review outcomes", |cx| {
        app.read_with(cx, |app, _| app.settings_open)
            .expect("check settings reopened")
    })
    .await;
    app.update(cx, |app, cx| {
        app.choose_settings_page(crate::SettingsPage::ReviewOutcomes, cx)
    })
    .expect("open review outcomes page");
    wait_for_ui(cx, app, "review outcomes 404 from server", |cx| {
        window
            .update(cx, |_, w, cx| {
                w.draw(cx).clear();
            })
            .expect("draw review outcomes");
        app.read_with(cx, |app, _| {
            app.review_outcomes_missing_project() == Some(project)
        })
        .expect("read review outcomes state")
    })
    .await;
    settle_and_draw(cx, window).await;
    app.read_with(cx, |app, _| {
        assert!(app.settings_open);
        assert!(!app.show_settings_index());
        assert!(!app.review_outcomes_daily_open());
    })
    .expect("check review outcomes notice");
    #[cfg(feature = "gallery-observe")]
    let missing = assert_review_outcomes_frame(cx, window, "연결된 평가 결과 없음");
    #[cfg(feature = "gallery-observe")]
    click_review_daily_tab(cx, window, &missing);
    #[cfg(not(feature = "gallery-observe"))]
    app.update(cx, |app, cx| app.open_review_outcomes_daily(cx))
        .expect("open daily review collection");
    settle_and_draw(cx, window).await;
    app.read_with(cx, |app, _| {
        assert!(app.settings_open);
        assert!(app.review_outcomes_daily_open());
        assert_eq!(app.review_outcomes_missing_project(), Some(project));
    })
    .expect("check daily review collection");
    #[cfg(feature = "gallery-observe")]
    assert_review_outcomes_frame(cx, window, "일일 자동 수집");
    key(cx, "escape");
    wait_for_ui(cx, app, "leave review outcomes", |cx| {
        app.read_with(cx, |app, _| {
            !app.settings_open && app.center_mode == CenterMode::Project
        })
        .expect("check review outcomes exit")
    })
    .await;
    settle_and_draw(cx, window).await;
    window
        .update(cx, |_, w, _| w.resize(original))
        .expect("restore viewport after review outcomes");
    wait_for_ui(cx, app, "restore viewport after review outcomes", |cx| {
        window
            .update(cx, |_, w, _| w.viewport_size() == original)
            .expect("read restored viewport")
    })
    .await;
    settle_and_draw(cx, window).await;
    println!("REVIEW_OUTCOMES_NOT_CONNECTED project={project} daily=true");
}

fn read_thread_draft(
    cx: &mut gpui::AsyncApp,
    app_entity: &Entity<DeskApp>,
) -> (String, Vec<String>) {
    app_entity
        .read_with(cx, |app, cx| {
            let pane = app.thread_pane.read(cx);
            (
                pane.composer.text().to_string(),
                pane.pending_attachments
                    .iter()
                    .map(|a| a.name.clone())
                    .collect(),
            )
        })
        .expect("read thread draft")
}

fn set_thread_draft(
    cx: &mut gpui::AsyncApp,
    app_entity: &Entity<DeskApp>,
    text: &str,
    attachment: Option<ComposerAttachment>,
) {
    app_entity
        .update(cx, |app, cx| {
            app.thread_pane.update(cx, |pane, cx| {
                pane.composer.clear();
                if !text.is_empty() {
                    pane.composer.replace_text_in_range(None, text);
                }
                pane.pending_attachments = attachment.into_iter().collect();
                cx.notify();
            });
        })
        .expect("set thread draft");
}

struct FirstLoginCtx<'a> {
    root: &'a Path,
    runtime: &'a tokio::runtime::Runtime,
    client: &'a DeskClient,
}

fn write_login_cli(root: &Path, finished: &Path) {
    let cli = root.join("isolated-bin").join("claude");
    let turnless = write_turnless_claude_stub(root);
    let answers = root.join("turnless-claude");
    std::fs::rename(&turnless, &answers).expect("keep turnless stub");
    std::fs::write(
        &cli,
        format!(
            r#"#!/bin/sh
profile="${{CLAUDE_CONFIG_DIR:-$HOME/.claude}}"
case "$*" in
  *"auth login"*)
    echo 'https://claude.ai/oauth/authorize?client_id=test&state=flow-state&redirect_uri=http%3A%2F%2F127.0.0.1%3A54545%2Fcallback'
    tries=0
    while [ "$tries" -lt 300 ]; do
      if [ -f "{finished}" ]; then
        /bin/mkdir -p "$profile"
        echo 1 > "$profile/authenticated"
        exit 0
      fi
      /bin/sleep 0.1
      tries=$((tries + 1))
    done
    exit 1
    ;;
  *"auth status"*)
    if [ -f "$profile/authenticated" ]; then
      echo '{{"loggedIn":true,"email":"flow@example.com"}}'
      exit 0
    fi
    echo '{{"loggedIn":false}}'
    exit 1
    ;;
  *--version*) echo '2.1.300 (Claude Code)' ;;
  *) exec "{answers}" ;;
esac
"#,
            finished = finished.display(),
            answers = answers.display()
        ),
    )
    .expect("write login CLI");
    std::fs::set_permissions(&cli, std::fs::Permissions::from_mode(0o755))
        .expect("chmod login CLI");
    std::fs::copy(&cli, &turnless).expect("probe the same login CLI");
}

async fn wait_for_drawn_app(
    cx: &mut gpui::AsyncApp,
    app: &Entity<DeskApp>,
    window: AnyWindowHandle,
    label: &str,
    mut ready: impl FnMut(&DeskApp, &App) -> bool,
) {
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        settle_and_draw(cx, window).await;
        if app.read_with(cx, |app, cx| ready(app, cx)).expect(label) {
            return;
        }
        if Instant::now() >= deadline {
            let seen = app
                .read_with(cx, |app, cx| {
                    let pane = app.thread_pane.read(cx);
                    format!(
                        "start={:?} can_send={} login={:?} notice={:?} loaded={:?} accounts={:?} live={:?}",
                        pane.start,
                        pane.can_send(),
                        app.remote_access.login.read(cx).view(),
                        app.action_notice,
                        app.provider_accounts_state.account_list_loaded,
                        app.provider_accounts_state.accounts,
                        app.enabled_picker_providers()
                            .iter()
                            .map(|provider| (&provider.id, &provider.discovery_status))
                            .collect::<Vec<_>>(),
                    )
                })
                .expect("read timed out app");
            panic!("timed out waiting for {label}: {seen}");
        }
    }
}

async fn assert_home_fits_the_login_banner(
    cx: &mut gpui::AsyncApp,
    app: &Entity<DeskApp>,
    window: AnyWindowHandle,
) {
    app.update(cx, |app, cx| {
        assert!(app.begin_new_project_task(None, None, cx));
        let _ = app.backend.ui_tx.try_send(BackendMsg::NavigateHome);
    })
    .expect("go Home");
    wait_for_drawn_app(cx, app, window, "Home login banner", |app, cx| {
        app.center_mode == CenterMode::Home
            && app.active_session_id == app.orchestrator_session_id
            && app.thread_pane.read(cx).shows_login_banner()
    })
    .await;
    assert_home_login_banner_geometry(cx, app, window).await;
}

async fn assert_home_login_banner_geometry(
    cx: &mut gpui::AsyncApp,
    app: &Entity<DeskApp>,
    window: AnyWindowHandle,
) {
    let mode = app.read_with(cx, |app, _| app.theme_mode).expect("theme");
    let probe: crate::bots_pane::LayoutProbe = Default::default();
    app.update(cx, |app, cx| {
        app.thread_pane.update(cx, |pane, cx| {
            pane.layout_probe = Some(probe.clone());
            cx.notify();
        });
    })
    .expect("watch the projectless chat");
    for (width, height) in [(1280.0, 800.0), (900.0, 640.0), (640.0, 640.0)] {
        window
            .update(cx, |_, w, _| w.resize(size(px(width), px(height))))
            .expect("resize Home");
        for _ in 0..4 {
            probe.lock().expect("clear geometry").clear();
            settle_and_draw(cx, window).await;
        }
        let geometry = probe.lock().expect("read geometry");
        let banner = geometry["composer-login-banner"];
        let composer = geometry["thread-composer-card"];
        println!(
            "LOGIN_BANNER_HOME {width}x{height} theme={mode:?} banner={banner:?} composer={composer:?}"
        );
        assert!(
            banner.size.height > px(0.)
                && banner.bottom() <= composer.top()
                && composer.bottom() <= px(height),
            "{width}x{height}: {banner:?} / {composer:?}"
        );
    }
    app.update(cx, |app, cx| {
        app.thread_pane
            .update(cx, |pane, _| pane.layout_probe = None);
    })
    .expect("stop watching the projectless chat");
}

async fn assert_starters_clear_the_login_banner(
    cx: &mut gpui::AsyncApp,
    app: &Entity<DeskApp>,
    window: AnyWindowHandle,
    project: &str,
) {
    let probe: crate::bots_pane::LayoutProbe = Default::default();
    app.update(cx, |app, cx| {
        app.thread_pane.update(cx, |pane, cx| {
            pane.layout_probe = Some(probe.clone());
            cx.notify();
        });
    })
    .expect("watch new conversation layout");
    for (width, height) in [(1280.0, 800.0), (900.0, 640.0), (640.0, 640.0)] {
        let target = size(px(width), px(height));
        window
            .update(cx, |_, w, _| w.resize(target))
            .expect("resize new conversation");
        wait_for_ui(cx, app, "new conversation resize", |cx| {
            window
                .update(cx, |_, w, _| w.viewport_size() == target)
                .expect("read viewport")
        })
        .await;
        for _ in 0..3 {
            probe.lock().expect("clear geometry").clear();
            settle_and_draw(cx, window).await;
        }
        let scroll = app
            .read_with(cx, |app, _| app.project_starter_scroll.clone())
            .expect("read starter viewport");
        let viewport = scroll.bounds();
        let geometry = probe.lock().expect("read geometry");
        let banner = geometry["composer-login-banner"];
        let first = geometry["project-starter-card"];
        let last = geometry["project-starter-last"];
        println!(
            "LOGIN_BANNER_LAYOUT {project} {width}x{height} viewport={viewport:?} first={first:?} last={last:?} banner={banner:?} overflow={:?}",
            scroll.max_offset().height
        );
        assert!(banner.size.height > px(0.) && viewport.bottom() <= banner.top());
        assert!(
            first.top() >= viewport.top() && first.bottom() <= viewport.bottom(),
            "{project} {width}x{height}: first card clipped by the login banner: {first:?} vs {viewport:?}"
        );
        assert!(
            last.bottom() <= viewport.bottom() && last.right() <= viewport.right(),
            "{project} {width}x{height}: last card clipped: {last:?} vs {viewport:?}"
        );
    }
    app.update(cx, |app, cx| {
        app.thread_pane
            .update(cx, |pane, _| pane.layout_probe = None);
    })
    .expect("stop watching layout");
}

fn open_only_claude_login(app: &mut DeskApp, cx: &mut gpui::Context<DeskApp>) {
    app.provider_accounts_state
        .account_capabilities_by_provider
        .retain(|provider, _| provider == "claude");
    app.open_composer_login(cx);
}

async fn submit_login_name(
    cx: &mut gpui::AsyncApp,
    app: &Entity<DeskApp>,
    window: AnyWindowHandle,
) {
    wait_for_drawn_app(cx, app, window, "account name", |app, cx| {
        app.show_add_account_modal && app.add_account_modal.read(cx).state.login_mode
    })
    .await;
    app.update(cx, |app, cx| {
        app.add_account_modal.update(cx, |modal, cx| {
            modal
                .state
                .label_composer
                .replace_text_in_range(None, "첫 계정");
            cx.notify();
        });
    })
    .expect("name the first account");
    window
        .update(cx, |_, window, cx| {
            window.dispatch_keystroke(gpui::Keystroke::parse("enter").expect("confirm name"), cx);
        })
        .expect("submit the account name");
}

async fn assert_first_login_unlocks_new_conversation(
    cx: &mut gpui::AsyncApp,
    app: &Entity<DeskApp>,
    window: AnyWindowHandle,
    ctx: FirstLoginCtx<'_>,
    projects: [&str; 2],
) {
    use crate::remote_login_modal::{LoginAction, LoginView};
    const DRAFT: &str = "로그인 전에 쓰던 글";

    let finished = ctx.root.join("login-finished");
    write_login_cli(ctx.root, &finished);
    let accounts = ctx
        .runtime
        .block_on(ctx.client.list_provider_accounts())
        .expect("accounts before the first login")
        .accounts;
    for item in accounts {
        ctx.runtime
            .block_on(ctx.client.delete_provider_account(&item.account.id))
            .expect("delete account");
    }
    let sent = || {
        let snapshot = ctx
            .runtime
            .block_on(ctx.client.get_snapshot())
            .expect("GET /api/snapshot around login");
        let turns: usize = snapshot
            .sessions
            .iter()
            .map(|session| {
                ctx.runtime
                    .block_on(ctx.client.get_session_snapshot(&session.id, None))
                    .expect("session around login")
                    .turns
                    .len()
            })
            .sum();
        (snapshot.sessions.len(), turns)
    };
    let before = sent();
    app.update(cx, |app, _| app.refresh_login_state())
        .expect("read zero accounts");

    for project in projects {
        app.update(cx, |app, cx| {
            assert!(app.begin_new_project_task(Some(project.to_string()), None, cx));
        })
        .expect("begin new conversation");
        wait_for_drawn_app(cx, app, window, "login banner", |app, cx| {
            let pane = app.thread_pane.read(cx);
            app.active_session_id.is_none()
                && pane
                    .start
                    .as_ref()
                    .is_some_and(|start| start.shows_banner() && start.locks_send())
        })
        .await;
        assert_starters_clear_the_login_banner(cx, app, window, project).await;
    }

    assert_home_fits_the_login_banner(cx, app, window).await;

    set_thread_draft(cx, app, DRAFT, None);
    settle_and_draw(cx, window).await;
    app.update(cx, |app, cx| {
        assert!(!app.thread_pane.read(cx).can_send());
        app.thread_pane.update(cx, |pane, cx| pane.trigger_send(cx));
        open_only_claude_login(app, cx);
    })
    .expect("send without an account, then open login");
    let local = app
        .update(cx, |app, _| {
            std::mem::replace(
                &mut app.connection_mode,
                ConnectionMode::Remote {
                    destination: "fixture.invalid".to_string(),
                    instance_id: "terms".to_string(),
                    local_port: 1,
                },
            )
        })
        .expect("show remote terms with the isolated client");
    submit_login_name(cx, app, window).await;
    wait_for_drawn_app(
        cx,
        app,
        window,
        "terms before account creation",
        |app, cx| app.remote_access.login.read(cx).view() == Some(LoginView::Terms),
    )
    .await;
    app.update(cx, |app, cx| {
        app.remote_access
            .login
            .update(cx, |modal, cx| modal.run_action(LoginAction::Cancel, cx));
        app.connection_mode = local;
    })
    .expect("cancel before accepting terms");
    settle_and_draw(cx, window).await;
    assert!(
        ctx.runtime
            .block_on(ctx.client.list_provider_accounts())
            .expect("cancelled before creation")
            .accounts
            .is_empty()
    );
    assert_eq!(read_thread_draft(cx, app).0, DRAFT);
    app.update(cx, |app, cx| {
        assert!(!app.thread_pane.read(cx).can_send());
        open_only_claude_login(app, cx);
    })
    .expect("return to local login");
    submit_login_name(cx, app, window).await;
    wait_for_drawn_app(cx, app, window, "login page", |app, cx| {
        app.remote_access.login.read(cx).view() == Some(LoginView::Authorize)
    })
    .await;
    assert_eq!(read_thread_draft(cx, app).0, DRAFT);
    let login = app
        .read_with(cx, |app, _| app.remote_access.login.clone())
        .expect("login modal");
    login
        .update(cx, |modal, cx| modal.run_action(LoginAction::Cancel, cx))
        .expect("cancel login");
    let after_cancel = ctx
        .runtime
        .block_on(ctx.client.list_provider_accounts())
        .expect("accounts after cancel")
        .accounts;
    assert_eq!(after_cancel.len(), 1);
    let created = &after_cancel[0];
    assert_eq!(created.account.display_alias.as_deref(), Some("첫 계정"));
    assert_eq!(
        created.status.auth_state,
        desk_protocol::AccountAuthState::NeedsLogin
    );
    let account_id = created.account.id.clone();
    assert!(account_id.starts_with("acct_"));
    wait_for_drawn_app(cx, app, window, "still locked after cancel", |app, cx| {
        let pane = app.thread_pane.read(cx);
        app.provider_accounts_state.accounts.iter().any(|item| {
            item.account.id == account_id
                && item.status.auth_state == desk_protocol::AccountAuthState::NeedsLogin
        }) && app.remote_access.login.read(cx).view().is_none()
            && pane.start.as_ref().is_some_and(|start| start.locks_send())
    })
    .await;
    let original_mode = app.read_with(cx, |app, _| app.theme_mode).expect("theme");
    for mode in [ThemeMode::Dark, ThemeMode::Light] {
        app.update(cx, |app, cx| app.set_theme_mode(mode, cx))
            .expect("switch theme after cancelling login");
        assert_home_login_banner_geometry(cx, app, window).await;
        assert_eq!(read_thread_draft(cx, app).0, DRAFT);
        app.read_with(cx, |app, cx| {
            assert!(!app.thread_pane.read(cx).can_send());
        })
        .expect("first login remains unconfirmed");
    }
    let external = ctx
        .root
        .join("data")
        .join("profiles")
        .join(&account_id)
        .join("authenticated");
    for signed_in in [true, false] {
        if signed_in {
            std::fs::write(&external, "1").expect("sign in elsewhere");
        } else {
            std::fs::remove_file(&external).expect("sign out elsewhere");
        }
        let status = ctx
            .runtime
            .block_on(ctx.client.probe_provider_account_manual(&account_id))
            .expect("external account check")
            .status
            .auth_state;
        assert_eq!(
            status,
            if signed_in {
                desk_protocol::AccountAuthState::Ready
            } else {
                desk_protocol::AccountAuthState::NeedsLogin
            }
        );
        app.update(cx, |app, _| app.backend.refresh_provider_accounts())
            .expect("refresh only the account list");
        wait_for_drawn_app(cx, app, window, "external change", |app, cx| {
            app.provider_accounts_state
                .accounts
                .iter()
                .any(|item| item.account.id == account_id && item.status.auth_state == status)
                && app.thread_pane.read(cx).can_send() == signed_in
        })
        .await;
        assert_eq!(read_thread_draft(cx, app).0, DRAFT);
        assert_eq!(sent(), before, "refresh must not send the draft");
    }
    app.update(cx, |app, cx| {
        app.set_theme_mode(original_mode, cx);
        app.provider_accounts_state
            .mark_account_auth_expired(&account_id);
        open_only_claude_login(app, cx);
    })
    .expect("open login again");
    wait_for_drawn_app(cx, app, window, "second login page", |app, cx| {
        app.remote_access.login.read(cx).view() == Some(LoginView::Authorize)
    })
    .await;
    std::fs::write(&finished, "1").expect("finish login in the browser");
    wait_for_drawn_app(cx, app, window, "unlocked after login", |app, cx| {
        let pane = app.thread_pane.read(cx);
        app.remote_access.login.read(cx).view() == Some(LoginView::Connected)
            && pane
                .start
                .as_ref()
                .is_some_and(|start| !start.shows_banner() && !start.locks_send())
            && pane.can_send()
            && app.pending_account_reauth_recheck.is_none()
            && !app
                .provider_accounts_state
                .is_account_auth_expired(&account_id)
    })
    .await;
    login
        .update(cx, |modal, cx| modal.run_action(LoginAction::Close, cx))
        .expect("return to the conversation");
    settle_and_draw(cx, window).await;
    assert_eq!(read_thread_draft(cx, app).0, DRAFT);
    assert_eq!(sent(), before, "login must not send the draft");
    println!(
        "FIRST_LOGIN_UNLOCKS_DRAFT sessions={} turns={}",
        before.0, before.1
    );
}

pub fn run() {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let root = std::env::temp_dir().join(format!(
        "af-1242-gpui-project-home-{}-{nanos}",
        std::process::id()
    ));
    std::fs::create_dir_all(&root).expect("create temp root");
    let tmp_guard = Arc::new(Mutex::new(Some(TempDirGuard(root.clone()))));

    if !std::env::args().any(|arg| arg == "--isolated-client") {
        let result = Command::new(std::env::current_exe().expect("journey executable"))
            .arg("--isolated-client")
            .env("HOME", &root)
            .env("AFDESK_HOME", &root)
            .env("AF_DESK_HOME", &root)
            .env("CODEDEN_HOME", root.join(".codeden"))
            .env("XDG_CONFIG_HOME", root.join(".config"))
            .env("XDG_DATA_HOME", root.join(".local/share"))
            .env("XDG_STATE_HOME", root.join(".local/state"))
            .env("XDG_CACHE_HOME", root.join(".cache"))
            .env("NO_PROXY", "127.0.0.1,localhost,::1")
            .env("no_proxy", "127.0.0.1,localhost,::1")
            .env_remove("AGY_HOME")
            .env_remove("ANTIGRAVITY_AGENT")
            .env_remove("ANTIGRAVITY_AGENTAPI_EXE")
            .env_remove("ANTIGRAVITY_APP_DATA_DIR")
            .env_remove("ANTIGRAVITY_CSRF_TOKEN")
            .env_remove("ANTIGRAVITY_LS_ADDRESS")
            .status()
            .expect("start isolated client journey");
        assert!(result.success(), "isolated client journey: {result}");
        return;
    }
    let token = format!("af-1242-gpui-token-{nanos}");
    let (base_url, server_guard) = start_isolated_desk_server(&root, &token, 0);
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
    let config = DeskConfig::new(base_url.clone(), token.clone()).expect("desk config");
    let client = DeskClient::new(config).expect("desk client");
    seed_completed_onboarding(&runtime, &client);
    let key_account = runtime
        .block_on(
            client.create_provider_account(&desk_protocol::CreateProviderAccountRequest {
                provider_kind: "claude".into(),
                label: Some("API 키".into()),
                display_alias: None,
                auth_mode: desk_protocol::ProviderAccountAuthMode::ApiKey,
                profile_isolation: None,
                api_key: Some("sk-ant-isolated-journey".into()),
                endpoint_url: None,
                default_model: None,
                default_effort: None,
            }),
        )
        .expect("register isolated api key");
    assert!(
        crate::provider_accounts_view::ProviderAccountsViewState::is_account_usable(&key_account)
    );
    let local_project_dir = root.join("GPUI 초안 경계 프로젝트");
    std::fs::create_dir_all(&local_project_dir).expect("create local project dir");
    let bare_git_repo = create_bare_git_repo(&root, "cloned-project");

    let (ui_tx, ui_rx) = async_channel::unbounded();
    let backend = Arc::new(BackendController::new(Arc::clone(&runtime), ui_tx.clone()));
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
            let backend_win = Arc::clone(&backend);
            let bench_win = Arc::clone(&bench);
            let args_win = args.clone();
            let ui_rx_win = ui_rx.clone();
            let app_slot = Arc::new(Mutex::new(None));
            let app_slot_init = Arc::clone(&app_slot);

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
            let server_guard_exit = Arc::clone(&server_guard);
            let tmp_guard_exit = Arc::clone(&tmp_guard);
            let root_flow = root.clone();
            let ui_tx_flow = ui_tx.clone();
            let backend_flow = Arc::clone(&backend);
            let client_flow = client.clone();
            let runtime_flow = Arc::clone(&runtime);
            let base_url_flow = base_url.clone();
            let token_flow = token.clone();
            let local_project_dir_flow = local_project_dir.clone();
            let bare_git_repo_flow = bare_git_repo.clone();

            cx.spawn(async move |cx| {
                let any_win: AnyWindowHandle = win.into();
                backend_flow.connect_client(client_flow.clone());
                let _ = backend_flow.ui_tx.try_send(BackendMsg::ServerReady {
                    generation: backend_flow.connection_generation(),
                    auto_discovered: false,
                    connection_mode: ConnectionMode::Local {
                        is_standalone: true,
                        identity: None,
                    },
                    initial_host_mode: Some(HostMode::Normal),
                });
                wait_for_ui(cx, &app_entity, "GPUI hydration (0 projects)", |cx| {
                    app_entity
                        .read_with(cx, |app, _| {
                            app.orchestrator_session_id.is_some()
                                && app.setup_state.auto_entry_evaluated
                        })
                        .expect("read hydration state")
                })
                .await;
                let _ = ui_tx_flow.try_send(BackendMsg::NavigateHome);
                wait_for_ui(cx, &app_entity, "Home with 0 projects", |cx| {
                    app_entity
                        .read_with(cx, |app, _| {
                            app.center_mode == CenterMode::Home && app.projects.is_empty()
                        })
                        .expect("read 0-project Home")
                })
                .await;
                settle_and_draw(cx, any_win).await;
                #[cfg(feature = "gallery-observe")]
                {
                    assert_home_bar_state(cx, any_win, &[], "home-zero");
                    assert_other_add_project_entries(cx, &app_entity, any_win).await;
                    capture_product(cx, &app_entity, any_win, "home-zero").await;
                    assert_compact_host_notice(cx, &app_entity, any_win).await;
                }

                trigger_sidebar_add_project(cx, any_win, &ui_tx_flow);
                wait_for_ui(cx, &app_entity, "AddProjectModal open (local folder)", |cx| {
                    app_entity
                        .read_with(cx, |app, _| app.show_add_project_modal)
                        .expect("read show_add_project_modal")
                })
                .await;
                let local_path_str = local_project_dir_flow
                    .to_str()
                    .expect("local project path utf8")
                    .to_string();
                app_entity
                    .update(cx, |app, cx| {
                        app.add_project_modal.update(cx, |modal, cx| {
                            modal.state.set_local_folder_path(&local_path_str);
                            cx.notify();
                        });
                    })
                    .expect("fill local folder path");
                settle_and_draw(cx, any_win).await;
                any_win
                    .update(cx, |_, window, cx| {
                        let focus = app_entity
                            .read(cx)
                            .add_project_modal
                            .read(cx)
                            .focus_handle
                            .clone();
                        focus.focus(window);
                        window.draw(cx).clear();
                        window.draw(cx).clear();
                        window.dispatch_keystroke(gpui::Keystroke::parse("enter").unwrap(), cx);
                    })
                    .expect("submit local folder via AddProjectModal");
                wait_for_ui(cx, &app_entity, "first project added via sidebar +", |cx| {
                    app_entity
                        .read_with(cx, |app, _| {
                            !app.show_add_project_modal && app.projects.len() == 1
                        })
                        .expect("read added local project")
                })
                .await;
                let project_id_flow = app_entity
                    .read_with(cx, |app, _| {
                        assert_eq!(app.projects[0].name, "GPUI 초안 경계 프로젝트");
                        app.projects[0].id.clone()
                    })
                    .expect("read added project id");
                println!("SIDEBAR_PLUS_LOCAL_FOLDER_ADDED project={project_id_flow}");
                assert_projects_persisted(
                    &runtime_flow,
                    &client_flow,
                    &root_flow,
                    &["GPUI 초안 경계 프로젝트"],
                    "local-folder",
                );
                let session_a_flow = start_turnless_session(
                    &base_url_flow,
                    &token_flow,
                    &project_id_flow,
                    "작업 A",
                    "idle",
                );
                let session_b_flow = start_turnless_session(
                    &base_url_flow,
                    &token_flow,
                    &project_id_flow,
                    "작업 B",
                    "failed",
                );
                assert_ne!(session_a_flow, session_b_flow);
                wait_for_ui(cx, &app_entity, "GPUI session hydration", |cx| {
                    app_entity
                        .read_with(cx, |app, _| {
                            app.has_project(&project_id_flow)
                                && app.sessions_meta.contains_key(&session_a_flow)
                                && app.sessions_meta.contains_key(&session_b_flow)
                                && app.orchestrator_session_id.is_some()
                        })
                        .expect("read hydration state")
                })
                .await;
                settle_and_draw(cx, any_win).await;

                let _ = ui_tx_flow.try_send(BackendMsg::NavigateHome);
                wait_for_ui(cx, &app_entity, "Home for starter & readiness tests", |cx| {
                    app_entity
                        .read_with(cx, |app, _| app.center_mode == CenterMode::Home)
                        .expect("read Home for starters")
                })
                .await;
                settle_and_draw(cx, any_win).await;

                for command in ["/pm", "/project"] {
                set_thread_draft(
                    cx,
                    &app_entity,
                    &format!("{command} \"GPUI 초안 경계 프로젝트\" 결제 흐름 점검"),
                    Some(make_attachment(&root_flow, "directive-keep.txt")),
                );
                settle_and_draw(cx, any_win).await;
                let directive_target = app_entity
                    .read_with(cx, |app, cx| app.current_home_target_summary(cx).target)
                    .expect("read directive target summary");
                assert_eq!(
                    directive_target,
                    PreSendTargetKind::ProjectPm {
                        project_id: project_id_flow.clone(),
                        stale_epoch: false,
                    },
                    "Home bar must name the project a /pm directive is routed to"
                );
                println!("HOME_DIRECTIVE_TARGET_SHOWN project={project_id_flow}");
                app_entity
                    .update(cx, |app, cx| app.clear_home_directive_prefix(cx))
                    .expect("clear the directive target");
                let (cleared_text, cleared_files) = read_thread_draft(cx, &app_entity);
                assert_eq!(cleared_text, "결제 흐름 점검");
                assert_eq!(cleared_files, vec!["directive-keep.txt".to_string()]);
                let cleared_target = app_entity
                    .read_with(cx, |app, cx| app.current_home_target_summary(cx).target)
                    .expect("read cleared target summary");
                assert_eq!(cleared_target, PreSendTargetKind::HomeGeneral);
                println!("HOME_DIRECTIVE_TARGET_CLEARED_KEEPS_BODY {command}");
                }

                set_thread_draft(cx, &app_entity, "", None);
                settle_and_draw(cx, any_win).await;
                let starter = &project_neutral_starter_cards()[0];
                #[cfg(feature = "gallery-observe")]
                {
                    assert_home_bar_state(cx, any_win, &["GPUI 초안 경계 프로젝트"], "home");
                    assert_home_target_selection(
                        cx,
                        &app_entity,
                        any_win,
                        &project_id_flow,
                        "GPUI 초안 경계 프로젝트",
                    )
                    .await;
                    assert_pre_send_keyboard_order(
                        cx,
                        &app_entity,
                        any_win,
                        &project_id_flow,
                        "GPUI 초안 경계 프로젝트",
                    )
                    .await;
                    capture_product(cx, &app_entity, any_win, "home").await;
                }
                let starter_prompt = starter.prompt;
                app_entity
                    .update(cx, |app, cx| {
                        app.handle_project_home_starter_click(starter, cx);
                    })
                    .expect("starter tap on empty Home composer");
                settle_and_draw(cx, any_win).await;
                let (direct_starter_text, _) = read_thread_draft(cx, &app_entity);
                #[cfg(feature = "gallery-observe")]
                capture_product(cx, &app_entity, any_win, "starter").await;
                assert_eq!(direct_starter_text, starter_prompt);
                app_entity
                    .update(cx, |app, cx| {
                        app.undo_project_home_starter(cx);
                    })
                    .expect("undo direct starter apply");
                settle_and_draw(cx, any_win).await;
                let (undone_empty_text, _) = read_thread_draft(cx, &app_entity);
                assert_eq!(undone_empty_text, "");

                set_thread_draft(
                    cx,
                    &app_entity,
                    "기존 홈 작업 메모",
                    Some(make_attachment(&root_flow, "home-keep.txt")),
                );
                settle_and_draw(cx, any_win).await;
                app_entity
                    .update(cx, |app, cx| {
                        app.handle_project_home_starter_click(starter, cx);
                    })
                    .expect("starter tap with existing draft opens protection modal");
                settle_and_draw(cx, any_win).await;
                let modal_open = app_entity
                    .read_with(cx, |app, _| app.pending_starter_prompt.is_some())
                    .expect("read pending_starter_prompt");
                assert!(modal_open, "draft protection modal did not open");
                app_entity
                    .update(cx, |app, cx| {
                        app.thread_pane.update(cx, |pane, cx| pane.trigger_send(cx));
                    })
                    .expect("send attempt behind draft protection modal");
                settle_and_draw(cx, any_win).await;
                let modal_session = app_entity
                    .read_with(cx, |app, _| app.orchestrator_session_id.clone())
                    .expect("read modal Home session")
                    .expect("orchestrator session in Home");
                let modal_snapshot = runtime_flow
                    .block_on(client_flow.get_session_snapshot(&modal_session, None))
                    .expect("GET Home snapshot after send behind modal");
                assert!(modal_snapshot.turns.is_empty(), "send behind modal reached the server");
                let (held_text, held_files) = read_thread_draft(cx, &app_entity);
                assert_eq!(held_text, "기존 홈 작업 메모", "send escaped the protection modal");
                assert_eq!(held_files, vec!["home-keep.txt".to_string()]);
                any_win
                    .update(cx, |_, window, cx| {
                        let thread_focus = app_entity.read(cx).thread_pane.read(cx).focus_handle.clone();
                        thread_focus.focus(window);
                        window.draw(cx).clear();
                        window.draw(cx).clear();
                        assert!(
                            app_entity
                                .read(cx)
                                .pending_starter_focus_handle
                                .contains_focused(window, cx),
                            "focus escaped the draft protection modal"
                        );
                    })
                    .expect("keep focus inside draft protection modal");
                println!("STARTER_MODAL_HOLDS_FOCUS_AND_SEND");
                #[cfg(feature = "gallery-observe")]
                capture_product(cx, &app_entity, any_win, "confirm").await;

                let actions = app_entity.read_with(cx, |app, _| app.starter_action_focus.clone()).expect("draft protection controls");
                any_win.update(cx, |_, window, cx| {
                    for (key, index) in [("tab", 0), ("shift-tab", 2), ("tab", 0), ("tab", 1)] {
                        window.dispatch_keystroke(gpui::Keystroke::parse(key).expect("navigation shortcut"), cx);
                        assert!(actions[index].is_focused(window), "{key} failed to move within the modal");
                        window.draw(cx).clear();
                    }
                    window.dispatch_keystroke(gpui::Keystroke::parse("escape").unwrap(), cx);
                }).expect("cancel draft protection with keyboard");
                settle_and_draw(cx, any_win).await;
                let (cancel_text, cancel_files) = read_thread_draft(cx, &app_entity);
                assert_eq!(cancel_text, "기존 홈 작업 메모");
                assert_eq!(cancel_files, vec!["home-keep.txt".to_string()]);

                app_entity
                    .update(cx, |app, cx| {
                        app.handle_project_home_starter_click(starter, cx);
                        app.resolve_project_home_starter_modal(
                            Some(StarterResolutionMode::Append),
                            cx,
                        );
                    })
                    .expect("append via draft protection modal");
                settle_and_draw(cx, any_win).await;
                let (append_text, append_files) = read_thread_draft(cx, &app_entity);
                assert!(append_text.starts_with("기존 홈 작업 메모"));
                assert!(append_text.contains(starter_prompt));
                assert_eq!(append_files, vec!["home-keep.txt".to_string()]);
                app_entity
                    .update(cx, |app, cx| {
                        app.undo_project_home_starter(cx);
                    })
                    .expect("undo append starter");
                settle_and_draw(cx, any_win).await;
                let (append_undo_text, append_undo_files) = read_thread_draft(cx, &app_entity);
                assert_eq!(append_undo_text, "기존 홈 작업 메모");
                assert_eq!(append_undo_files, vec!["home-keep.txt".to_string()]);

                app_entity
                    .update(cx, |app, cx| {
                        app.handle_project_home_starter_click(starter, cx);
                        app.resolve_project_home_starter_modal(
                            Some(StarterResolutionMode::Overwrite),
                            cx,
                        );
                    })
                    .expect("overwrite via draft protection modal");
                settle_and_draw(cx, any_win).await;
                let (overwrite_text, overwrite_files) = read_thread_draft(cx, &app_entity);
                assert_eq!(overwrite_text, starter_prompt);
                assert_eq!(overwrite_files, vec!["home-keep.txt".to_string()]);
                app_entity
                    .update(cx, |app, cx| {
                        app.undo_project_home_starter(cx);
                    })
                    .expect("undo overwrite starter");
                settle_and_draw(cx, any_win).await;
                let (overwrite_undo_text, overwrite_undo_files) =
                    read_thread_draft(cx, &app_entity);
                assert_eq!(overwrite_undo_text, "기존 홈 작업 메모");
                assert_eq!(overwrite_undo_files, vec!["home-keep.txt".to_string()]);

                let (orch_sid_before_block, pre_send_precond) = app_entity
                    .read_with(cx, |app, cx| {
                        let pane = app.thread_pane.read(cx);
                        (
                            app.orchestrator_session_id.clone(),
                            (
                                pane.session_status.clone(),
                                can_interrupt_session(&pane.session_status),
                                pane.is_session_archived(),
                                pane.can_send(),
                                app.current_thread_pre_send_readiness(cx),
                            ),
                        )
                    })
                    .expect("read pre-send preconditions");
                println!(
                    "PRE_SEND_PRECONDITIONS session_status={} can_interrupt={} archived={} can_send={} readiness_before={:?}",
                    pre_send_precond.0,
                    pre_send_precond.1,
                    pre_send_precond.2,
                    pre_send_precond.3,
                    pre_send_precond.4
                );
                assert!(
                    !pre_send_precond.1,
                    "thread_pane must not be in interruptible state before stale-target block"
                );
                assert!(
                    !pre_send_precond.2,
                    "thread_pane must not be archived before stale-target block"
                );
                assert!(
                    pre_send_precond.3,
                    "thread_pane.can_send() must be true before stale-target block"
                );
                assert_eq!(
                    pre_send_precond.4,
                    PreSendReadiness::Ready,
                    "baseline PreSendReadiness must be Ready before stale target injection"
                );
                let snap_before_block = runtime_flow
                    .block_on(client_flow.get_snapshot())
                    .expect("GET /api/snapshot before stale-target block");
                let orch_sid_check = orch_sid_before_block.expect("orchestrator session id");
                let orch_before_block = runtime_flow
                    .block_on(client_flow.get_session_snapshot(&orch_sid_check, None))
                    .expect("GET /api/sessions/:orch before stale-target block");
                assert!(orch_before_block.turns.is_empty(), "modal must not enqueue a delayed send");
                let project_counts = || {
                    [&session_a_flow, &session_b_flow].map(|session_id| {
                        let snapshot = runtime_flow
                            .block_on(client_flow.get_session_snapshot(session_id, None))
                            .expect("GET /api/sessions/:project-session around stale-target block");
                        (snapshot.turns.len(), snapshot.items.len())
                    })
                };
                let projects_before_block = project_counts();

                let clipboard_dir = crate::composer::clipboard_attachments_dir();
                std::fs::create_dir_all(&clipboard_dir).expect("create clipboard dir");
                let clipboard_path = clipboard_dir.join(format!("clipboard-1242-{}.png", std::process::id()));
                std::fs::write(&clipboard_path, b"clipboard-image").expect("write clipboard image");
                app_entity
                    .update(cx, |app, cx| {
                        app.thread_pane.update(cx, |pane, _| {
                            pane.pending_attachments.push(ComposerAttachment {
                                path: clipboard_path.clone(),
                                name: "clipboard-image.png".to_string(),
                                size_bytes: 15,
                                kind: ComposerAttachmentKind::Image,
                                media_type: "image/png".to_string(),
                            });
                        });
                    })
                    .expect("add pasted image before blocked send");
                let expected_block_notice = app_entity
                    .update(cx, |app, cx| {
                        *app.home_project_target_slot
                            .lock()
                            .expect("home_project_target") = Some(HomeProjectTarget {
                            project_id: project_id_flow.clone(),
                            project_name: "GPUI 초안 경계 프로젝트".to_string(),
                            target_epoch: Some("stale-epoch-1242".to_string()),
                        });
                        app.sync_pre_send_readiness_slot(cx);
                        let readiness = app.current_thread_pre_send_readiness(cx);
                        assert_eq!(
                            readiness,
                            PreSendReadiness::BlockedStaleTarget,
                            "stale Home target must yield distinct BlockedStaleTarget"
                        );
                        let notice = readiness
                            .notice_message()
                            .expect("BlockedStaleTarget notice")
                            .to_string();
                        assert_eq!(
                            notice,
                            "선택한 프로젝트 상태가 바뀌었어요. 대상을 다시 선택해 주세요."
                        );
                        app.action_notice = None;
                        app.thread_pane.update(cx, |pane, _| {
                            pane.error_message = None;
                        });
                        notice
                    })
                    .expect("set PreSendReadiness send-block");
                any_win.update(cx, |_, window, cx| {
                    let thread_focus = app_entity.read(cx).thread_pane.read(cx).focus_handle.clone();
                    thread_focus.focus(window);
                    window.draw(cx).clear();
                    window.dispatch_keystroke(gpui::Keystroke::parse("enter").unwrap(), cx);
                }).expect("trigger PreSendReadiness send-block with Enter");
                wait_for_ui(cx, &app_entity, "PreSendReadiness send-block notice", |cx| {
                    app_entity
                        .read_with(cx, |app, _| {
                            app.action_notice.as_ref().is_some_and(|(msg, is_err)| {
                                *is_err && msg == &expected_block_notice
                            })
                        })
                        .expect("read send-block action_notice")
                })
                .await;
                println!(
                    "PRE_SEND_BLOCKED_OBSERVED readiness=BlockedStaleTarget notice={expected_block_notice}"
                );
                settle_and_draw(cx, any_win).await;
                #[cfg(feature = "gallery-observe")]
                assert_home_target_bar(
                    cx,
                    any_win,
                    "stale",
                    &[
                        "다시 선택하세요 · GPUI 초안 경계 프로젝트 · 답장: 프로젝트 담당자",
                        "변경",
                        "대상 해제",
                    ],
                );
                let (blocked_text, blocked_files) = read_thread_draft(cx, &app_entity);
                assert_eq!(
                    blocked_text, "기존 홈 작업 메모",
                    "PreSendReadiness send-block dropped draft text"
                );
                assert_eq!(
                    blocked_files,
                    vec!["home-keep.txt".to_string(), "clipboard-image.png".to_string()],
                    "PreSendReadiness send-block dropped draft attachment"
                );
                assert_eq!(
                    std::fs::read(&clipboard_path).expect("pasted image survives a held send"),
                    b"clipboard-image"
                );
                let _ = std::fs::remove_file(&clipboard_path);
                println!("PRE_SEND_HELD_IMAGE_PRESERVED");

                let final_snapshot = runtime_flow
                    .block_on(client_flow.get_snapshot())
                    .expect("GET /api/snapshot final");
                let orch_after_block = runtime_flow
                    .block_on(client_flow.get_session_snapshot(&orch_sid_check, None))
                    .expect("GET /api/sessions/:orch after stale-target block");
                assert_eq!(
                    orch_after_block.turns.len(),
                    orch_before_block.turns.len(),
                    "blocked stale-target send must create 0 orchestrator turns on server"
                );
                assert_eq!(
                    orch_after_block.items.len(),
                    orch_before_block.items.len(),
                    "blocked stale-target send must create 0 orchestrator items on server"
                );
                assert_eq!(
                    project_counts(),
                    projects_before_block,
                    "blocked stale-target send must leave project sessions A and B unchanged"
                );
                assert_eq!(
                    final_snapshot.sessions.len(),
                    snap_before_block.sessions.len(),
                    "blocked stale-target send must create 0 sessions on server"
                );
                println!(
                    "PRE_SEND_SERVER_ZERO_SENDS_VERIFIED before_turns={} after_turns={} before_items={} after_items={} before_sessions={} after_sessions={}",
                    orch_before_block.turns.len(),
                    orch_after_block.turns.len(),
                    orch_before_block.items.len(),
                    orch_after_block.items.len(),
                    snap_before_block.sessions.len(),
                    final_snapshot.sessions.len()
                );
                app_entity
                    .update(cx, |app, cx| {
                        *app.home_project_target_slot
                            .lock()
                            .expect("home_project_target") = None;
                        app.sync_pre_send_readiness_slot(cx);
                    })
                    .expect("clear stale Home target");

                let _ = ui_tx_flow.try_send(BackendMsg::SelectSession(session_a_flow.clone()));
                wait_for_ui(cx, &app_entity, "select session A", |cx| {
                    app_entity
                        .read_with(cx, |app, _| {
                            app.center_mode == CenterMode::Project
                                && app.active_session_id.as_deref() == Some(session_a_flow.as_str())
                        })
                        .expect("read session A")
                })
                .await;
                settle_and_draw(cx, any_win).await;
                app_entity.read_with(cx, |app, _| {
                    assert!(!app.action_notice.as_ref().is_some_and(|(msg, _)| msg == &expected_block_notice),
                        "stale Home warning leaked into the selected project");
                }).expect("inspect selected project notices");
                assert_empty_project_layout(cx, &app_entity, any_win, &session_a_flow).await;
                assert_settings_layout(cx, &app_entity, any_win, &project_id_flow).await;
                assert_subscription_layout(cx, &app_entity, any_win, &runtime_flow, &client_flow).await;

                let desktop = size(px(1280.0), px(800.0));
                any_win
                    .update(cx, |_, window, _| window.resize(desktop))
                    .expect("resize window to desktop before Git clone");
                wait_for_ui(cx, &app_entity, "desktop resize before Git clone", |cx| {
                    any_win
                        .update(cx, |_, window, _| window.viewport_size() == desktop)
                        .expect("read viewport size")
                })
                .await;
                app_entity
                    .update(cx, |app, cx| {
                        app.show_sidebar = true;
                        cx.notify();
                    })
                    .expect("ensure sidebar open before Git clone");
                let _ = ui_tx_flow.try_send(BackendMsg::NavigateHome);
                wait_for_ui(cx, &app_entity, "Home before Git clone", |cx| {
                    app_entity
                        .read_with(cx, |app, _| app.center_mode == CenterMode::Home)
                        .expect("read Home before Git clone")
                })
                .await;
                settle_and_draw(cx, any_win).await;

                trigger_sidebar_add_project(cx, any_win, &ui_tx_flow);
                wait_for_ui(cx, &app_entity, "AddProjectModal open (Git clone)", |cx| {
                    app_entity
                        .read_with(cx, |app, _| app.show_add_project_modal)
                        .expect("read show_add_project_modal for clone")
                })
                .await;
                let clone_url = format!(
                    "file://{}",
                    bare_git_repo_flow.to_str().expect("bare repo path utf8")
                );
                app_entity
                    .update(cx, |app, cx| {
                        app.add_project_modal.update(cx, |modal, cx| {
                            modal.state.switch_tab(AddProjectTab::GitClone);
                            modal.state.url_composer.clear();
                            modal
                                .state
                                .url_composer
                                .replace_text_in_range(None, &clone_url);
                            cx.notify();
                        });
                    })
                    .expect("fill Git clone URL");
                settle_and_draw(cx, any_win).await;
                any_win
                    .update(cx, |_, window, cx| {
                        let focus = app_entity
                            .read(cx)
                            .add_project_modal
                            .read(cx)
                            .focus_handle
                            .clone();
                        focus.focus(window);
                        window.draw(cx).clear();
                        window.draw(cx).clear();
                        window.dispatch_keystroke(gpui::Keystroke::parse("enter").unwrap(), cx);
                    })
                    .expect("submit Git clone via AddProjectModal");
                wait_for_ui(cx, &app_entity, "second project cloned via sidebar +", |cx| {
                    app_entity
                        .read_with(cx, |app, _| {
                            !app.show_add_project_modal && app.projects.len() == 2
                        })
                        .expect("read cloned project")
                })
                .await;
                println!("SIDEBAR_PLUS_GIT_CLONE_ADDED projects=2");
                let cloned_id = app_entity
                    .read_with(cx, |app, _| {
                        app.projects
                            .iter()
                            .map(|project| project.id.clone())
                            .find(|id| id != &project_id_flow)
                            .expect("cloned project in the client list")
                    })
                    .expect("read cloned project id");
                let cloned = runtime_flow
                    .block_on(client_flow.get_snapshot())
                    .expect("GET /api/snapshot for the cloned project")
                    .projects
                    .into_iter()
                    .find(|project| project.id == cloned_id)
                    .expect("cloned project served by the server");
                assert_eq!(
                    std::fs::read_to_string(Path::new(&cloned.path).join("README.md"))
                        .expect("cloned README"),
                    "# clone fixture\n"
                );
                let both_projects = ["GPUI 초안 경계 프로젝트", cloned.name.as_str()];
                assert_projects_persisted(
                    &runtime_flow,
                    &client_flow,
                    &root_flow,
                    &both_projects,
                    "git-clone",
                );
                #[cfg(feature = "gallery-observe")]
                verify_i3379_git_and_preview_flows(
                    cx,
                    &app_entity,
                    any_win,
                    &I3379FlowCtx {
                        root: &root_flow,
                        ui_tx: &ui_tx_flow,
                        base_url: &base_url_flow,
                        token: &token_flow,
                        project_id: &cloned_id,
                        repo_dir: Path::new(&cloned.path),
                    },
                )
                .await;

                let _ = ui_tx_flow.try_send(BackendMsg::NavigateHome);
                wait_for_ui(cx, &app_entity, "Home with multiple projects", |cx| {
                    app_entity
                        .read_with(cx, |app, _| {
                            app.center_mode == CenterMode::Home && app.projects.len() == 2
                        })
                        .expect("read multi-project Home")
                })
                .await;
                set_thread_draft(cx, &app_entity, "", None);
                settle_and_draw(cx, any_win).await;
                #[cfg(feature = "gallery-observe")]
                {
                    assert_home_bar_state(cx, any_win, &both_projects, "home-multi");
                    capture_product(cx, &app_entity, any_win, "home-multi").await;
                }

                trigger_sidebar_add_project(cx, any_win, &ui_tx_flow);
                wait_for_ui(cx, &app_entity, "AddProjectModal open (empty project)", |cx| {
                    app_entity
                        .read_with(cx, |app, _| app.show_add_project_modal)
                        .expect("read show_add_project_modal for empty project")
                })
                .await;
                let empty_project_name = "우리 동네 지도";
                app_entity
                    .update(cx, |app, cx| {
                        app.add_project_modal.update(cx, |modal, cx| {
                            assert_eq!(modal.state.active_field, AddProjectField::EmptyName);
                            modal.state.empty_name_composer.clear();
                            modal
                                .state
                                .empty_name_composer
                                .replace_text_in_range(None, empty_project_name);
                            cx.notify();
                        });
                    })
                    .expect("fill empty project name");
                settle_and_draw(cx, any_win).await;
                any_win
                    .update(cx, |_, window, cx| {
                        let focus = app_entity
                            .read(cx)
                            .add_project_modal
                            .read(cx)
                            .focus_handle
                            .clone();
                        focus.focus(window);
                        window.draw(cx).clear();
                        window.draw(cx).clear();
                        window.dispatch_keystroke(gpui::Keystroke::parse("enter").unwrap(), cx);
                    })
                    .expect("submit empty project via AddProjectModal");
                wait_for_ui(cx, &app_entity, "third empty project added via sidebar +", |cx| {
                    app_entity
                        .read_with(cx, |app, _| {
                            !app.show_add_project_modal && app.projects.len() == 3
                        })
                        .expect("read empty project added")
                })
                .await;
                let empty_id = app_entity
                    .read_with(cx, |app, _| {
                        app.projects
                            .iter()
                            .map(|project| project.id.clone())
                            .find(|id| id != &project_id_flow && id != &cloned_id)
                            .expect("empty project in the client list")
                    })
                    .expect("read empty project id");
                wait_for_ui(cx, &app_entity, "newly created empty project opened", |cx| {
                    app_entity
                        .read_with(cx, |app, _| {
                            app.active_project_id.as_deref() == Some(empty_id.as_str())
                        })
                        .expect("read active empty project")
                })
                .await;
                let empty_proj = runtime_flow
                    .block_on(client_flow.get_snapshot())
                    .expect("GET /api/snapshot for the empty project")
                    .projects
                    .into_iter()
                    .find(|project| project.id == empty_id)
                    .expect("empty project served by the server");
                assert!(
                    empty_proj
                        .path
                        .ends_with(&format!("/AgentFlow/{empty_project_name}")),
                    "unexpected empty project path: {}",
                    empty_proj.path
                );
                assert!(Path::new(&empty_proj.path).join(".git").is_dir());
                app_entity
                    .read_with(cx, |app, _| {
                        let (notice, is_error) = app
                            .action_notice
                            .as_ref()
                            .expect("created empty project path notice");
                        assert!(!is_error);
                        assert!(
                            notice.contains(&empty_proj.path),
                            "notice missing created path: {notice}"
                        );
                    })
                    .expect("assert empty project notice");
                let three_projects = [
                    "GPUI 초안 경계 프로젝트",
                    cloned.name.as_str(),
                    empty_proj.name.as_str(),
                ];
                assert_projects_persisted(
                    &runtime_flow,
                    &client_flow,
                    &root_flow,
                    &three_projects,
                    "empty-project",
                );

                trigger_sidebar_add_project(cx, any_win, &ui_tx_flow);
                wait_for_ui(
                    cx,
                    &app_entity,
                    "AddProjectModal open (duplicate empty project)",
                    |cx| {
                        app_entity
                            .read_with(cx, |app, _| app.show_add_project_modal)
                            .expect("read show_add_project_modal for duplicate empty project")
                    },
                )
                .await;
                app_entity
                    .update(cx, |app, cx| {
                        app.add_project_modal.update(cx, |modal, cx| {
                            modal.state.empty_name_composer.clear();
                            modal
                                .state
                                .empty_name_composer
                                .replace_text_in_range(None, empty_project_name);
                            cx.notify();
                        });
                    })
                    .expect("fill duplicate empty project name");
                settle_and_draw(cx, any_win).await;
                any_win
                    .update(cx, |_, window, cx| {
                        let focus = app_entity
                            .read(cx)
                            .add_project_modal
                            .read(cx)
                            .focus_handle
                            .clone();
                        focus.focus(window);
                        window.draw(cx).clear();
                        window.draw(cx).clear();
                        window.dispatch_keystroke(gpui::Keystroke::parse("enter").unwrap(), cx);
                    })
                    .expect("submit duplicate empty project");
                wait_for_ui(
                    cx,
                    &app_entity,
                    "duplicate empty project reports already in list",
                    |cx| {
                        app_entity
                            .read_with(cx, |app, cx| {
                                let modal = app.add_project_modal.read(cx);
                                !modal.state.submitting && modal.state.error.is_some()
                            })
                            .expect("read duplicate empty project error")
                    },
                )
                .await;
                app_entity
                    .read_with(cx, |app, cx| {
                        assert!(app.show_add_project_modal);
                        let modal = app.add_project_modal.read(cx);
                        assert_eq!(modal.state.empty_name_composer.text(), empty_project_name);
                        let err = modal.state.error.as_ref().expect("duplicate error");
                        assert_eq!(err.summary_ko, "이 이름의 프로젝트가 이미 목록에 있어요.");
                        assert!(
                            err.guidance_ko
                                .as_deref()
                                .is_some_and(|g| g.contains(&empty_proj.path))
                        );
                    })
                    .expect("assert duplicate empty project preserves name");
                let _ = ui_tx_flow.try_send(BackendMsg::CloseAddProjectModal);
                wait_for_ui(cx, &app_entity, "AddProjectModal closed after duplicate", |cx| {
                    app_entity
                        .read_with(cx, |app, _| !app.show_add_project_modal)
                        .expect("read modal closed after duplicate")
                })
                .await;
                assert_first_login_unlocks_new_conversation(
                    cx,
                    &app_entity,
                    any_win,
                    FirstLoginCtx {
                        root: &root_flow,
                        runtime: &runtime_flow,
                        client: &client_flow,
                    },
                    [&empty_id, &project_id_flow],
                )
                .await;

                backend_flow.shutdown();
                if let Ok(mut guard) = server_guard_exit.lock() {
                    drop(guard.take());
                }
                let (reopened_url, reopened_server) =
                    start_isolated_desk_server(&root_flow, &token_flow, 0);
                *server_guard_exit.lock().expect("reopened server guard") = Some(reopened_server);
                let reopened_client = DeskClient::new(
                    DeskConfig::new(reopened_url, token_flow.clone()).expect("reopened config"),
                )
                .expect("reopened client");
                assert_projects_persisted(
                    &runtime_flow,
                    &reopened_client,
                    &root_flow,
                    &three_projects,
                    "server-restart",
                );
                if let Ok(mut guard) = server_guard_exit.lock() {
                    drop(guard.take());
                }
                if let Ok(mut guard) = tmp_guard_exit.lock() {
                    drop(guard.take());
                }
                println!(
                    "project_home_layout_real_server_journey: PASSED starter_protection_undo=true pre_send_readiness_block=true project_empty_layout=true project_panel=true"
                );
                std::process::exit(0);
            })
            .detach();
        });
}
