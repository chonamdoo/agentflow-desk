use std::cell::RefCell;
use std::collections::BTreeMap;
use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Shutdown, SocketAddr, TcpListener, TcpStream};
use std::os::unix::fs::PermissionsExt;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use desk_protocol::{
    CAPABILITIES_SCHEMA, Capabilities, CapabilityId, CapabilityState, CapabilityUnavailableReason,
    DeskClient, DeskConfig, DeskError, UpdateAfReviewPolicyRequest,
};
use gpui::{
    App, AppContext, Application, AvailableSpace, Bounds, Context, IntoElement, ParentElement,
    Render, Styled, Window, WindowBounds, WindowOptions, canvas, div, point, px, size,
};
use serde_json::{Value, json};

use crate::backend::{BackendController, BackendMsg};
use crate::settings_code_review::{CandidatePatch, RefreshDraftMode};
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

fn write_executable(dir: &Path, name: &str, body: &str) -> PathBuf {
    let path = dir.join(name);
    let next = dir.join(format!("{name}.next"));
    fs::write(&next, body).expect("write executable");
    fs::set_permissions(&next, fs::Permissions::from_mode(0o755)).expect("chmod executable");
    fs::rename(next, &path).expect("install executable");
    path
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
    fake_host_home: &Path,
    bin_dir: &Path,
    token: &str,
) -> (String, ChildGuard) {
    let bin = resolve_desk_server_bin();
    let lock_dir = root.join("lock");
    fs::create_dir_all(&lock_dir).expect("create lock_dir");
    let migrations_dir = crate::test_server_bin::migrations_dir();
    let path_env = format!("{}:/usr/bin:/bin", bin_dir.display());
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
        .env("PATH", path_env)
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

fn write_kit_json(repo_dir: &Path, capabilities: &[&str], pinned: &[&str]) {
    let kit_dir = repo_dir.join(".git").join("agent-flow").join("kit");
    fs::create_dir_all(&kit_dir).expect("create kit dir");
    fs::write(
        kit_dir.join("kit.json"),
        json!({
            "version": "2.9.0",
            "capabilities": capabilities,
            "pinned_providers": pinned,
        })
        .to_string(),
    )
    .expect("write kit.json");
}

fn build_stateful_af_script(
    log_path: &Path,
    state_root: &Path,
    show_path: &Path,
    rev_path: &Path,
    advertise_parallel_review_help: bool,
) -> String {
    let help_branch = if advertise_parallel_review_help {
        r#"if [ "$cmd" = "--help" ]; then
  echo 'usage: af review set --project <id> --policy-stdin'
  exit 0
fi
if [ "$cmd" = "review" ] && [ "$2" = "set" ] && [ "$3" = "--help" ]; then
  echo 'usage: af review set --project <id> --policy-stdin'
  exit 0
fi
"#
    } else {
        ""
    };
    format!(
        r#"#!/bin/sh
printf '%s\n' "$*" >> '{log}'
cmd="$1"
if [ "$cmd" = "--version" ]; then
  echo 'af 2.9.0'
  exit 0
fi
{help_branch}if [ "$cmd" = "state-root" ]; then
  echo '{{"resolved":"{state_root}"}}'
  exit 0
fi
if [ "$cmd" = "host" ] && [ "$2" = "id" ]; then
  echo '0190a1b2-c3d4-7e5f-8a9b-000000000961'
  exit 0
fi
if [ "$cmd" = "review" ] && [ "$2" = "show" ]; then
  cat '{show_file}'
  exit 0
fi
if [ "$cmd" = "review" ] && [ "$2" = "set" ]; then
  python3 -c '
import json, sys
show_path, rev_path = sys.argv[1], sys.argv[2]
incoming = json.loads(sys.stdin.read())
with open(show_path, "r", encoding="utf-8") as f:
    show = json.load(f)
with open(rev_path, "r", encoding="utf-8") as f:
    current_rev = f.read().strip()
req_rev = incoming.get("revision")
if req_rev and req_rev != current_rev:
    print(f"af: review_revision_conflict: expected {{req_rev}}, current {{current_rev}}", file=sys.stderr)
    sys.exit(2)
rev_num = int(current_rev.split("-")[-1]) + 1
next_rev = f"rev-{{rev_num}}"
incoming["revision"] = next_rev
show["revision"] = next_rev
show["policy"] = incoming
with open(rev_path, "w", encoding="utf-8") as f:
    f.write(next_rev)
with open(show_path, "w", encoding="utf-8") as f:
    json.dump(show, f)
print(json.dumps({{"ok": True, "revision": next_rev}}))
' '{show_file}' '{rev_file}'
  exit $?
fi
if [ "$cmd" = "project" ] && [ "$2" = "set" ]; then
  floor_val=""
  prev=""
  for arg in "$@"; do
    if [ "$prev" = "--review-floor" ]; then
      floor_val="$arg"
    fi
    prev="$arg"
  done
  python3 -c '
import json, sys
show_path, floor_val = sys.argv[1], sys.argv[2]
with open(show_path, "r", encoding="utf-8") as f:
    show = json.load(f)
show["floor"] = floor_val
show["required"] = 1 if floor_val == "single" else 2
with open(show_path, "w", encoding="utf-8") as f:
    json.dump(show, f)
print(json.dumps({{"ok": True, "floor": floor_val}}))
' '{show_file}' "$floor_val"
  exit $?
fi
echo '{{}}'
"#,
        log = log_path.display(),
        state_root = state_root.display(),
        show_file = show_path.display(),
        rev_file = rev_path.display(),
    )
}

fn post_json_sync(base_url: &str, path: &str, token: &str, body: &Value) -> Result<Value, String> {
    let addr = base_url.trim_start_matches("http://").trim_end_matches('/');
    let mut stream = TcpStream::connect(addr).map_err(|e| format!("connect {addr}: {e}"))?;
    let payload = serde_json::to_string(body).map_err(|e| format!("encode body: {e}"))?;
    let req = format!(
        "POST {path} HTTP/1.1\r\nHost: {addr}\r\nAuthorization: Bearer {token}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{payload}",
        payload.len()
    );
    stream
        .write_all(req.as_bytes())
        .map_err(|e| format!("write http request: {e}"))?;
    let mut raw = String::new();
    stream
        .read_to_string(&mut raw)
        .map_err(|e| format!("read http response: {e}"))?;
    let (head, body_part) = raw
        .split_once("\r\n\r\n")
        .ok_or_else(|| format!("malformed http response: {raw}"))?;
    let status_line = head.lines().next().unwrap_or("");
    if !status_line.contains(" 200 ") && !status_line.contains(" 201 ") {
        return Err(format!(
            "POST {path} failed: {status_line} body={body_part}"
        ));
    }
    serde_json::from_str(body_part.trim()).map_err(|e| format!("parse json response: {e}"))
}

fn wait_for_backend_msg<F, R>(
    rx: &async_channel::Receiver<BackendMsg>,
    timeout: Duration,
    mut accept: F,
) -> Result<R, String>
where
    F: FnMut(BackendMsg) -> Option<R>,
{
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        match rx.try_recv() {
            Ok(msg) => {
                if let Some(found) = accept(msg) {
                    return Ok(found);
                }
            }
            Err(async_channel::TryRecvError::Empty) => {
                std::thread::sleep(Duration::from_millis(15));
            }
            Err(async_channel::TryRecvError::Closed) => {
                return Err("backend channel closed before expected message".to_string());
            }
        }
    }
    Err("timed out waiting for expected BackendMsg".to_string())
}

const PERSONAL_DRAFT_INPUT: &str = "목요일 일정 확인 답장 1912";
const PERSONAL_ROWS_SQL: &str = "SELECT (SELECT count(*) FROM personal_reply_drafts) \
     || '/' || (SELECT count(*) FROM personal_assist_style_examples)";

type RelayLog = Arc<Mutex<Vec<Vec<u8>>>>;

fn forward_recorded(
    mut client: TcpStream,
    mut server: TcpStream,
    connection: usize,
    log: RelayLog,
) {
    let mut chunk = [0_u8; 8192];
    while let Ok(read) = client.read(&mut chunk) {
        if read == 0 {
            break;
        }
        log.lock().expect("relay log")[connection].extend_from_slice(&chunk[..read]);
        if server.write_all(&chunk[..read]).is_err() {
            break;
        }
    }
    let _ = server.shutdown(Shutdown::Write);
}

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

fn request_json_sync(
    base_url: &str,
    method: &str,
    path: &str,
    token: &str,
    body: Option<&Value>,
) -> Result<(u16, Value), String> {
    let addr = base_url.trim_start_matches("http://").trim_end_matches('/');
    let mut stream = TcpStream::connect(addr).map_err(|e| format!("connect {addr}: {e}"))?;
    stream
        .set_read_timeout(Some(Duration::from_secs(10)))
        .map_err(|e| format!("read timeout: {e}"))?;
    let payload = body.map(Value::to_string).unwrap_or_default();
    let request = format!(
        "{method} {path} HTTP/1.1\r\nHost: {addr}\r\nAuthorization: Bearer {token}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{payload}",
        payload.len()
    );
    stream
        .write_all(request.as_bytes())
        .map_err(|e| format!("write {method} {path}: {e}"))?;
    let mut raw = String::new();
    stream
        .read_to_string(&mut raw)
        .map_err(|e| format!("read {method} {path}: {e}"))?;
    let (head, body) = raw
        .split_once("\r\n\r\n")
        .ok_or_else(|| format!("malformed response for {method} {path}: {raw}"))?;
    let status = head
        .split_whitespace()
        .nth(1)
        .and_then(|code| code.parse::<u16>().ok())
        .ok_or_else(|| format!("missing status for {method} {path}: {head}"))?;
    let value =
        serde_json::from_str(body.trim()).map_err(|e| format!("parse {method} {path}: {e}"))?;
    Ok((status, value))
}

fn verify_reply_style_setting_value(
    settings: &Value,
    expect_explicit_false: bool,
) -> Result<(), String> {
    let Some(settings_obj) = settings.as_object() else {
        return Err(format!("settings must be a JSON object: {settings}"));
    };
    match settings_obj.get("personalAssist") {
        None if !expect_explicit_false => Ok(()),
        Some(Value::Object(assist))
            if expect_explicit_false
                && assist.get("replyStyleEnabled") == Some(&Value::Bool(false)) =>
        {
            Ok(())
        }
        other => Err(format!(
            "unexpected personalAssist setting (expect_explicit_false={expect_explicit_false}): {other:?} in {settings}"
        )),
    }
}

fn verify_personal_routes_disabled(
    base_url: &str,
    token: &str,
    expect_explicit_false: bool,
) -> Result<(), String> {
    let (status, settings) = request_json_sync(base_url, "GET", "/api/settings", token, None)?;
    if status != 200 {
        return Err(format!("GET /api/settings failed: {status} {settings}"));
    }
    verify_reply_style_setting_value(&settings, expect_explicit_false)?;
    let enable_patch = json!({ "personalAssist": { "replyStyleEnabled": true } });
    let (patch_status, patch_reply) = request_json_sync(
        base_url,
        "PATCH",
        "/api/settings",
        token,
        Some(&enable_patch),
    )?;
    if patch_status != 409 || patch_reply["error"]["code"] != "reply_style_unavailable" {
        return Err(format!(
            "PATCH replyStyleEnabled=true must be refused with 409 reply_style_unavailable, got {patch_status} {patch_reply}"
        ));
    }
    if !expect_explicit_false {
        let disable_patch = json!({ "personalAssist": { "replyStyleEnabled": false } });
        let (off_status, off_reply) = request_json_sync(
            base_url,
            "PATCH",
            "/api/settings",
            token,
            Some(&disable_patch),
        )?;
        if off_status != 200 {
            return Err(format!(
                "PATCH replyStyleEnabled=false failed: {off_status} {off_reply}"
            ));
        }
        verify_reply_style_setting_value(&off_reply, true)?;
        let (recheck_status, recheck_settings) =
            request_json_sync(base_url, "GET", "/api/settings", token, None)?;
        if recheck_status != 200 {
            return Err(format!(
                "GET /api/settings after disable patch failed: {recheck_status} {recheck_settings}"
            ));
        }
        verify_reply_style_setting_value(&recheck_settings, true)?;
    }
    let example = json!({ "accountId": "acct-a", "text": PERSONAL_DRAFT_INPUT });
    let revoke = json!({ "accountId": "acct-a" });
    let create = json!({
        "clientRequestId": "9af75cb2-27d8-4ad0-aa22-cc3dbc418e72",
        "input": PERSONAL_DRAFT_INPUT
    });
    let apply = json!({});
    for (method, path, body) in [
        ("GET", "/api/personal-assist/context", None),
        ("GET", "/api/personal-assist/style?accountId=acct-a", None),
        (
            "POST",
            "/api/personal-assist/style/examples",
            Some(&example),
        ),
        ("POST", "/api/personal-assist/style/revoke", Some(&revoke)),
        ("POST", "/api/personal-assist/drafts", Some(&create)),
        (
            "POST",
            "/api/personal-assist/drafts/9af75cb2-27d8-4ad0-aa22-cc3dbc418e72/apply-style",
            Some(&apply),
        ),
    ] {
        let (status, reply) = request_json_sync(base_url, method, path, token, body)?;
        let error = &reply["error"];
        if status != 503
            || error["code"] != "capability_unavailable"
            || error["capability"] != "personal_assist.reply_style"
            || error["reason"] != "disabled"
        {
            return Err(format!(
                "{method} {path} must be refused as disabled, got {status} {reply}"
            ));
        }
    }
    Ok(())
}

fn verify_personal_pane_stays_closed(
    base_url: &str,
    token: &str,
    rt: &Arc<tokio::runtime::Runtime>,
    window: &mut Window,
    cx: &mut App,
) -> Result<(), String> {
    let relay = start_recording_relay(base_url)?;
    let config = DeskConfig::new(&relay.url, token).map_err(|e| format!("relay config: {e}"))?;
    let client = DeskClient::new(config).map_err(|e| format!("relay client: {e}"))?;
    let snapshot = rt
        .block_on(client.get_snapshot())
        .map_err(|e| format!("snapshot through relay: {e}"))?;
    let state = desk_protocol::resolve_capability_state(
        snapshot.capabilities.as_ref(),
        CapabilityId::PersonalAssistReplyStyle,
    );
    if state
        != Some(CapabilityState::Unavailable {
            reason: CapabilityUnavailableReason::Disabled,
        })
    {
        return Err(format!(
            "reply style must be published as disabled, got {state:?}"
        ));
    }

    let pane_rt = Arc::new(
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .map_err(|e| format!("pane runtime: {e}"))?,
    );
    let probe: SettingsLayoutProbe = Rc::new(RefCell::new(Vec::new()));
    let factory_stop = cx.new(|_| FactoryStopControl::new(|_| false));
    let pane = cx.new(|cx| SettingsPane::new(cx, factory_stop, SettingsPaneCallbacks::default()));
    pane.update(cx, |p, cx| {
        p.set_backend_context(
            Arc::new(Mutex::new(Some(client.clone()))),
            Arc::clone(&pane_rt),
        );
        p.set_capabilities(snapshot.capabilities.clone(), cx);
        p.sync_from_snapshot(
            &snapshot.settings,
            &snapshot.runner.providers,
            &snapshot.projects,
            snapshot.af.as_ref(),
            &snapshot.server_version,
            cx,
        );
        p.layout_probe = Some(Rc::clone(&probe));
        p.active_tab = SettingsTab::General;
        p.refresh_active_tab_data(cx);
        p.personal_access_changed(false, cx);
        p.personal_access_changed(true, cx);
    });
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
    let card = |tag: &str| {
        probe
            .borrow()
            .iter()
            .find(|(name, _)| name == tag)
            .map(|(_, bounds)| *bounds)
            .ok_or_else(|| format!("General settings did not render {tag}"))
    };
    let above = card("response-style-card[0]")?;
    let below = card("computer-control-card[0]")?;
    let max_w = crate::theme::settings_layout::CARD_MAX_WIDTH_PX;
    let below_w = f32::from(below.size.width);
    if below_w > max_w + 0.5 {
        return Err(format!(
            "computer-control-card[0] overflowed CARD_MAX_WIDTH_PX: width={below_w:.1} max={max_w:.1}"
        ));
    }
    let gap = f32::from(below.top()) - f32::from(above.bottom());
    if (gap - crate::theme::space::S3U).abs() > 0.5 {
        return Err(format!(
            "a personal reply card occupies the General settings slot: gap={gap}"
        ));
    }

    let alive_tasks = pane_rt.metrics().num_alive_tasks();
    if alive_tasks != 0 {
        return Err(format!(
            "disabled settings pane spawned {alive_tasks} background task(s)"
        ));
    }
    pane.update(cx, |p, cx| {
        p.personal_access_changed(false, cx);
    });
    let mut second_pass = div()
        .w(px(1280.0))
        .h(px(800.0))
        .child(pane.clone())
        .into_any_element();
    second_pass.prepaint_as_root(
        point(px(0.0), px(0.0)),
        size(
            AvailableSpace::Definite(px(1280.0)),
            AvailableSpace::Definite(px(800.0)),
        ),
        window,
        cx,
    );
    let alive_after_notice = pane_rt.metrics().num_alive_tasks();
    if alive_after_notice != 0 {
        return Err(format!(
            "disabled settings pane spawned {alive_after_notice} task(s) after personal access notice"
        ));
    }
    pane.update(cx, |p, _| {
        p.set_backend_context(Arc::new(Mutex::new(None)), Arc::clone(rt));
    });
    Arc::try_unwrap(pane_rt)
        .map_err(|_| "pane runtime still held after detach".to_string())?
        .shutdown_timeout(Duration::from_secs(5));
    let lines = relayed_request_lines(&relay.log);
    if !lines.iter().any(|line| line.contains("/api/snapshot")) {
        return Err(format!(
            "relay did not record the snapshot request: {lines:?}"
        ));
    }
    if lines
        .iter()
        .any(|line| line.contains("/api/personal-assist"))
    {
        return Err(format!(
            "disabled settings pane issued personal requests: {lines:?}"
        ));
    }

    match rt.block_on(client.personal_style()) {
        Err(DeskError::SessionRevoked) => {}
        Err(err) => return Err(format!("unexpected native style refusal: {err}")),
        Ok(_) => return Err("native client read the style while disabled".to_string()),
    }
    if client.is_session_revoked() {
        return Err("a disabled feature must not revoke the whole session".to_string());
    }
    let personal: Vec<_> = relayed_request_lines(&relay.log)
        .into_iter()
        .filter(|line| line.contains("/api/personal-assist"))
        .collect();
    if personal != ["GET /api/personal-assist/context HTTP/1.1"] {
        return Err(format!(
            "native client must stop at the refused context read: {personal:?}"
        ));
    }
    Ok(())
}

const ALLOWED_PROVIDER_PROBES: &[&str] = &[
    "claude --version",
    "claude auth status",
    "claude --print --verbose --input-format stream-json --output-format stream-json --setting-sources  --no-session-persistence --tools  --strict-mcp-config",
    "codex --version",
    "codex login status",
    "codex app-server",
];

fn verify_no_personal_side_effects(
    data_dir: &Path,
    provider_log: &Path,
    require_observed_probe: bool,
) -> Result<(), String> {
    let output = Command::new("sqlite3")
        .arg("-readonly")
        .arg(data_dir.join("agentflow.db"))
        .arg(PERSONAL_ROWS_SQL)
        .output()
        .map_err(|e| format!("spawn sqlite3: {e}"))?;
    let rows = String::from_utf8_lossy(&output.stdout).trim().to_string();
    if !output.status.success() || rows != "0/0" {
        return Err(format!(
            "refused requests must store nothing: rows={rows} stderr={}",
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    let calls = match fs::read_to_string(provider_log) {
        Ok(contents) => contents,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound && !require_observed_probe => {
            String::new()
        }
        Err(err) => return Err(format!("read provider log: {err}")),
    };
    let unexpected: Vec<&str> = calls
        .lines()
        .filter(|line| !line.is_empty() && !ALLOWED_PROVIDER_PROBES.contains(line))
        .collect();
    if !unexpected.is_empty() || calls.contains(PERSONAL_DRAFT_INPUT) {
        return Err(format!(
            "unexpected provider invocation recorded: {unexpected:?} (full log: {calls})"
        ));
    }
    if require_observed_probe
        && !calls
            .lines()
            .any(|line| ALLOWED_PROVIDER_PROBES.contains(&line))
    {
        return Err(format!(
            "provider log recorded no server probe invocation: {calls:?}"
        ));
    }
    Ok(())
}

fn verify_code_review_settings_real_server_journey(
    window: &mut Window,
    cx: &mut App,
) -> Result<(), String> {
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let temp = TempDirGuard(
        std::env::temp_dir().join(format!("af-gpui-cr-961-{}-{nonce}", std::process::id())),
    );
    let root = temp.0.clone();
    let data_dir = root.join("data");
    let fake_home = root.join("home");
    let bin_dir = root.join("bin");
    let repo_dir = root.join("repo");
    let state_root = root.join("state-root");
    fs::create_dir_all(&data_dir).map_err(|e| format!("data_dir: {e}"))?;
    fs::create_dir_all(&fake_home).map_err(|e| format!("fake_home: {e}"))?;
    fs::create_dir_all(&bin_dir).map_err(|e| format!("bin_dir: {e}"))?;
    fs::create_dir_all(&repo_dir).map_err(|e| format!("repo_dir: {e}"))?;
    fs::create_dir_all(&state_root).map_err(|e| format!("state_root: {e}"))?;

    let af_log_path = root.join("af-invocations.log");
    let af_show_path = root.join("af-review-show.json");
    let af_rev_path = root.join("af-review.rev");
    fs::write(&af_rev_path, "rev-1").map_err(|e| format!("write rev: {e}"))?;

    let provider_log = root.join("provider-invocations.log");
    let provider_script = |name: &str, body: &str| {
        format!(
            "#!/bin/sh\nprintf '%s\\n' \"{name} $*\" >> '{}'\n{body}",
            provider_log.display()
        )
    };
    write_executable(
        &bin_dir,
        "claude",
        &provider_script(
            "claude",
            "if [ \"$1\" = \"--version\" ]; then\n  echo '2.1.300 (Claude Code)'\n  exit 0\nfi\necho '{\"loggedIn\":true,\"authMethod\":\"oauth\",\"email\":\"reviewer@example.com\"}'\n",
        ),
    );
    write_executable(
        &bin_dir,
        "codex",
        &provider_script(
            "codex",
            "if [ \"$1\" = \"--version\" ]; then\n  echo 'codex-cli 0.160.0'\n  exit 0\nfi\necho 'Logged in using ChatGPT'\n",
        ),
    );
    let af_bin = write_executable(
        &bin_dir,
        "af",
        &build_stateful_af_script(
            &af_log_path,
            &state_root,
            &af_show_path,
            &af_rev_path,
            false,
        ),
    );
    fs::write(
        data_dir.join("tools.lock.json"),
        json!({ "schema": 1, "af": { "path": af_bin.display().to_string() } }).to_string(),
    )
    .map_err(|e| format!("write tools.lock.json: {e}"))?;

    write_kit_json(
        &repo_dir,
        &["afdesk/1", "afdesk/6", "afdesk/9"],
        &["claude", "codex"],
    );
    fs::write(
        &af_show_path,
        json!({
            "units": [
                {
                    "provider": "claude",
                    "pinned": true,
                    "version": "2.1.300",
                    "launcher": "/usr/local/bin/claude",
                    "credential": "seeded_login",
                    "accounts": [
                        { "id": "acc-c1", "label": "Claude Work" },
                        { "id": "acc-c2", "label": "Claude Personal" }
                    ],
                    "models": [
                        { "id": "claude-opus-5-5", "efforts": ["low", "medium", "high"] }
                    ]
                },
                {
                    "provider": "codex",
                    "pinned": true,
                    "version": "0.160.0",
                    "launcher": "/usr/local/bin/codex",
                    "credential": "seeded_login",
                    "accounts": [
                        { "id": "acc-x1", "label": "Codex Main" }
                    ],
                    "models": [
                        { "id": "gpt-6-3-astra", "efforts": ["medium", "high"] }
                    ]
                }
            ],
            "backend": "sandbox",
            "floor": "cross_provider",
            "required": 2,
            "profile": "default",
            "revision": "rev-1",
            "policy": {
                "revision": "rev-1",
                "parallel": false,
                "max_rounds": 3,
                "slots": [
                    {
                        "id": "slot-1",
                        "primary": {
                            "provider": "claude",
                            "account_id": "acc-c1",
                            "model": "claude-opus-5-5",
                            "effort": "high"
                        },
                        "backups": []
                    }
                ]
            }
        })
        .to_string(),
    )
    .map_err(|e| format!("write show json: {e}"))?;

    let token = "gpui-issue-961-real-server-token-0123456789abcdef0123456789";
    let (url1, mut server1) =
        start_isolated_desk_server(&root, &data_dir, &fake_home, &bin_dir, token);

    let rt = Arc::new(
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .map_err(|e| format!("tokio runtime: {e}"))?,
    );
    let client1 =
        DeskClient::new(DeskConfig::new(&url1, token).map_err(|e| format!("DeskConfig 1: {e}"))?)
            .map_err(|e| format!("DeskClient 1: {e}"))?;

    let created_body = post_json_sync(
        &url1,
        "/api/projects",
        token,
        &json!({
            "path": repo_dir.display().to_string(),
            "name": "Review961"
        }),
    )?;
    let project_id = created_body["project"]["id"]
        .as_str()
        .map(ToString::to_string)
        .ok_or_else(|| format!("missing project id in {created_body}"))?;

    let live_snapshot = rt
        .block_on(client1.get_snapshot())
        .map_err(|e| format!("get_snapshot: {e}"))?;

    verify_personal_pane_stays_closed(&url1, token, &rt, window, cx)?;
    verify_personal_routes_disabled(&url1, token, false)?;
    verify_no_personal_side_effects(&data_dir, &provider_log, false)?;

    let (ui_tx, ui_rx) = async_channel::unbounded();
    let backend = Arc::new(BackendController::new(Arc::clone(&rt), ui_tx));
    let conn_gen = backend.connection_generation();
    *backend.client_slot.lock().expect("client slot") = Some(client1.clone());

    let factory_stop = cx.new(|_| FactoryStopControl::new(|_| false));
    let b_load = Arc::clone(&backend);
    let b_save = Arc::clone(&backend);
    let b_floor = Arc::clone(&backend);
    let pane = cx.new(|cx| {
        SettingsPane::new(
            cx,
            factory_stop,
            SettingsPaneCallbacks {
                on_load_code_review_status: Arc::new(move |caps, pid, refresh, seq| {
                    let _ = b_load.load_af_review_status_gated(
                        caps.as_ref(),
                        conn_gen,
                        pid,
                        refresh,
                        Some(seq),
                    );
                }),
                on_save_code_review_policy: Arc::new(move |caps, req, seq| {
                    let _ = b_save.update_af_review_policy(caps.as_ref(), conn_gen, req, Some(seq));
                }),
                on_set_code_review_floor: Arc::new(move |caps, req, seq| {
                    let _ =
                        b_floor.set_af_review_floor_gated(caps.as_ref(), conn_gen, req, Some(seq));
                }),
                ..SettingsPaneCallbacks::default()
            },
        )
    });

    pane.update(cx, |p, cx| {
        p.set_capabilities(live_snapshot.capabilities.clone(), cx);
        p.sync_from_snapshot(
            &live_snapshot.settings,
            &live_snapshot.runner.providers,
            &live_snapshot.projects,
            live_snapshot.af.as_ref(),
            &live_snapshot.server_version,
            cx,
        );
        p.active_tab = SettingsTab::CodeReview;
        p.refresh_active_tab_data(cx);
    });
    if ui_rx.try_recv().is_ok() {
        return Err(
            "af.parallel_review disabled by live server must not dispatch any review HTTP load"
                .to_string(),
        );
    }

    write_executable(
        &bin_dir,
        "af",
        &build_stateful_af_script(&af_log_path, &state_root, &af_show_path, &af_rev_path, true),
    );

    let enabled_caps = Capabilities {
        schema: CAPABILITIES_SCHEMA,
        items: BTreeMap::from([(
            CapabilityId::AfParallelReview.id().to_string(),
            CapabilityState::Available,
        )]),
        ..Default::default()
    };
    pane.update(cx, |p, cx| {
        p.set_capabilities(Some(enabled_caps.clone()), cx);
    });

    let (loaded_seq, loaded_status) =
        wait_for_backend_msg(&ui_rx, Duration::from_secs(10), |msg| match msg {
            BackendMsg::AfReviewStatusLoaded {
                project_id: pid,
                request_seq,
                result,
                ..
            } if pid == project_id => Some((request_seq, result)),
            _ => None,
        })?;
    let loaded_status =
        loaded_status.map_err(|err| format!("initial review status load failed: {err}"))?;

    if !loaded_status.supports_policy_config || loaded_status.revision.as_deref() != Some("rev-1") {
        return Err(format!(
            "unexpected initial afdesk/9 status: supports_policy={}, rev={:?}",
            loaded_status.supports_policy_config, loaded_status.revision
        ));
    }

    let save_req = pane.update(cx, |p, cx| {
        p.apply_code_review_status_result(&project_id, loaded_seq, Ok(*loaded_status), cx);
        assert!(p.code_review.set_parallel(true));
        assert!(p.code_review.set_max_rounds(2));
        assert!(p.code_review.add_slot());
        assert!(p.code_review.add_backup(0));
        assert!(p.code_review.update_backup(
            0,
            0,
            CandidatePatch {
                provider: Some("codex".to_string()),
                account_id: Some("acc-x1".to_string()),
                model: Some(Some("gpt-6-3-astra".to_string())),
                effort: Some(Some("high".to_string())),
            },
        ));
        p.code_review.begin_save_policy()
    });
    let (save_req, save_seq) =
        save_req.ok_or_else(|| "expected save policy request".to_string())?;
    if !backend.update_af_review_policy(Some(&enabled_caps), conn_gen, save_req, Some(save_seq)) {
        return Err("update_af_review_policy unexpectedly blocked when Available".to_string());
    }

    let (saved_seq, saved_res) =
        wait_for_backend_msg(&ui_rx, Duration::from_secs(10), |msg| match msg {
            BackendMsg::AfReviewPolicySaved {
                project_id: pid,
                request_seq,
                result,
                ..
            } if pid == project_id => Some((request_seq, result)),
            _ => None,
        })?;
    let saved_res = saved_res.map_err(|err| format!("save policy failed: {:?}", err))?;

    if saved_res.status.revision.as_deref() != Some("rev-2") {
        return Err(format!(
            "expected rev-2 after save, got {:?}",
            saved_res.status.revision
        ));
    }
    pane.update(cx, |p, cx| {
        p.apply_code_review_policy_saved(&project_id, saved_seq, Ok(*saved_res), cx);
    });

    server1.shutdown();
    let (url2, mut server2) =
        start_isolated_desk_server(&root, &data_dir, &fake_home, &bin_dir, token);
    let client2 =
        DeskClient::new(DeskConfig::new(&url2, token).map_err(|e| format!("DeskConfig 2: {e}"))?)
            .map_err(|e| format!("DeskClient 2: {e}"))?;
    verify_personal_pane_stays_closed(&url2, token, &rt, window, cx)?;
    verify_personal_routes_disabled(&url2, token, true)?;

    let remote_device_status = rt
        .block_on(client2.get_af_review_status(&project_id, true))
        .map_err(|e| format!("second client status after restart: {e}"))?;
    let persisted_policy = remote_device_status
        .policy
        .as_ref()
        .ok_or_else(|| "missing persisted policy after server restart".to_string())?;
    if !persisted_policy.parallel
        || persisted_policy.max_rounds != 2
        || persisted_policy.slots.len() != 2
        || persisted_policy.slots[0].backups.len() != 1
        || remote_device_status.revision.as_deref() != Some("rev-2")
    {
        return Err(format!(
            "persisted policy mismatch after restart: {:?}",
            persisted_policy
        ));
    }

    let af_log = fs::read_to_string(&af_log_path).unwrap_or_default();
    if !af_log.contains("--policy-stdin") {
        return Err(format!(
            "af invocation log missing --policy-stdin: {af_log}"
        ));
    }

    *backend.client_slot.lock().expect("client slot 2") = Some(client2.clone());
    fs::write(&af_rev_path, "rev-3").map_err(|e| format!("bump rev-3: {e}"))?;
    let mut show_val: Value =
        serde_json::from_str(&fs::read_to_string(&af_show_path).expect("read show"))
            .expect("parse show");
    show_val["revision"] = json!("rev-3");
    show_val["policy"]["revision"] = json!("rev-3");
    fs::write(&af_show_path, show_val.to_string()).expect("write rev-3 show");

    pane.update(cx, |p, _| {
        assert!(p.code_review.set_max_rounds(1));
        let (pid, refresh, seq) = p
            .code_review
            .begin_refresh(RefreshDraftMode::KeepRevision)
            .expect("routine refresh");
        backend.load_af_review_status_gated(Some(&enabled_caps), conn_gen, pid, refresh, Some(seq));
    });
    let (routine_seq, routine_reloaded) =
        wait_for_backend_msg(&ui_rx, Duration::from_secs(10), |msg| match msg {
            BackendMsg::AfReviewStatusLoaded {
                project_id: pid,
                request_seq,
                result: Ok(st),
                ..
            } if pid == project_id => Some((request_seq, *st)),
            _ => None,
        })?;
    let (conflict_req, conflict_seq) = pane
        .update(cx, |p, cx| {
            p.apply_code_review_status_result(&project_id, routine_seq, Ok(routine_reloaded), cx);
            assert_eq!(
                p.code_review.active_draft().unwrap().revision.as_deref(),
                Some("rev-2")
            );
            p.code_review.begin_save_policy()
        })
        .ok_or_else(|| "expected conflict save request".to_string())?;
    backend.update_af_review_policy(
        Some(&enabled_caps),
        conn_gen,
        conflict_req,
        Some(conflict_seq),
    );
    let (conflict_res_seq, conflict_err) =
        wait_for_backend_msg(&ui_rx, Duration::from_secs(10), |msg| match msg {
            BackendMsg::AfReviewPolicySaved {
                project_id: pid,
                request_seq,
                result: Err(err),
                ..
            } if pid == project_id => Some((request_seq, err)),
            _ => None,
        })?;
    if conflict_err.code_str() != "review_revision_conflict" {
        return Err(format!(
            "expected review_revision_conflict, got {:?}",
            conflict_err
        ));
    }

    pane.update(cx, |p, cx| {
        p.apply_code_review_policy_saved(&project_id, conflict_res_seq, Err(conflict_err), cx);
        let kept = p
            .code_review
            .active_draft()
            .expect("draft preserved on conflict");
        assert_eq!(kept.max_rounds, 1);
        let (pid, refresh, seq) = p
            .code_review
            .begin_refresh(RefreshDraftMode::RebaseRevision)
            .expect("conflict keep-draft reload");
        backend.load_af_review_status_gated(Some(&enabled_caps), conn_gen, pid, refresh, Some(seq));
    });
    let (reloaded_seq, reloaded) =
        wait_for_backend_msg(&ui_rx, Duration::from_secs(10), |msg| match msg {
            BackendMsg::AfReviewStatusLoaded {
                project_id: pid,
                request_seq,
                result: Ok(st),
                ..
            } if pid == project_id => Some((request_seq, *st)),
            _ => None,
        })?;
    let (retry_req, retry_seq) = pane
        .update(cx, |p, cx| {
            p.apply_code_review_status_result(&project_id, reloaded_seq, Ok(reloaded), cx);
            let kept = p
                .code_review
                .active_draft()
                .expect("draft still kept after reload");
            assert_eq!(kept.max_rounds, 1);
            assert_eq!(kept.revision.as_deref(), Some("rev-3"));
            p.code_review.begin_save_policy()
        })
        .ok_or_else(|| "expected retry save request after conflict reload".to_string())?;
    backend.update_af_review_policy(Some(&enabled_caps), conn_gen, retry_req, Some(retry_seq));
    let (retry_saved_seq, retry_saved) =
        wait_for_backend_msg(&ui_rx, Duration::from_secs(10), |msg| match msg {
            BackendMsg::AfReviewPolicySaved {
                project_id: pid,
                request_seq,
                result: Ok(res),
                ..
            } if pid == project_id => Some((request_seq, *res)),
            _ => None,
        })?;
    if retry_saved.status.revision.as_deref() != Some("rev-4") {
        return Err(format!(
            "expected rev-4 after conflict retry save, got {:?}",
            retry_saved.status.revision
        ));
    }
    pane.update(cx, |p, cx| {
        p.apply_code_review_policy_saved(&project_id, retry_saved_seq, Ok(retry_saved), cx);
    });

    let (floor_req, floor_seq) = pane
        .update(cx, |p, _| {
            assert!(p.code_review.begin_confirm_floor().is_none());
            assert!(p.code_review.request_floor_toggle());
            p.code_review.begin_confirm_floor()
        })
        .ok_or_else(|| "expected confirmed floor request".to_string())?;
    backend.set_af_review_floor_gated(Some(&enabled_caps), conn_gen, floor_req, Some(floor_seq));
    let (floor_res_seq, floor_res) =
        wait_for_backend_msg(&ui_rx, Duration::from_secs(10), |msg| match msg {
            BackendMsg::AfReviewFloorSaved {
                project_id: pid,
                request_seq,
                result: Ok(res),
                ..
            } if pid == project_id => Some((request_seq, *res)),
            _ => None,
        })?;
    if floor_res.status.floor != "single" {
        return Err(format!(
            "expected floor single after confirm, got {}",
            floor_res.status.floor
        ));
    }
    pane.update(cx, |p, cx| {
        p.apply_code_review_floor_saved(&project_id, floor_res_seq, Ok(floor_res), cx);
    });

    write_kit_json(&repo_dir, &["afdesk/1", "afdesk/6"], &["claude", "codex"]);
    pane.update(cx, |p, _| {
        let (pid, refresh, seq) = p
            .code_review
            .begin_refresh(RefreshDraftMode::KeepRevision)
            .expect("old kit refresh");
        backend.load_af_review_status_gated(Some(&enabled_caps), conn_gen, pid, refresh, Some(seq));
    });
    let (old_kit_seq, old_kit_status) =
        wait_for_backend_msg(&ui_rx, Duration::from_secs(10), |msg| match msg {
            BackendMsg::AfReviewStatusLoaded {
                project_id: pid,
                request_seq,
                result: Ok(st),
                ..
            } if pid == project_id => Some((request_seq, *st)),
            _ => None,
        })?;
    if old_kit_status.supports_policy_config {
        return Err(
            "old kit without afdesk/9 must report supports_policy_config=false".to_string(),
        );
    }
    pane.update(cx, |p, cx| {
        p.apply_code_review_status_result(&project_id, old_kit_seq, Ok(old_kit_status), cx);
        assert!(!p.code_review.can_edit_policy());
        assert!(!p.code_review.can_save());
        assert!(p.code_review.begin_save_policy().is_none());
    });
    let old_kit_direct = rt.block_on(client2.update_af_review_policy(
        &UpdateAfReviewPolicyRequest {
            project_id: project_id.clone(),
            revision: Some("rev-4".to_string()),
            policy: persisted_policy.clone(),
        },
    ));
    match old_kit_direct {
        Err(err) => {
            let api_err = desk_protocol::AfReviewApiError::from_desk_error(&err);
            if api_err.code_str() != "kit_too_old" {
                return Err(format!(
                    "expected kit_too_old from old kit, got {api_err:?}"
                ));
            }
        }
        Ok(_) => {
            return Err("old kit without afdesk/9 must refuse extended policy save".to_string());
        }
    }

    verify_no_personal_side_effects(&data_dir, &provider_log, true)?;

    server2.shutdown();
    println!(
        "personal_assist_disabled_real_server: PASSED (disabled snapshot, closed General settings pane, native style refusal, style and draft routes refused before and after restart, no rows, no provider turn)"
    );
    println!(
        "code_review_settings_real_server_journey: PASSED (capability gate, real save->restart->second device read, conflict keep-draft reload, floor confirm, old-kit refusal)"
    );
    Ok(())
}

fn verify_idle_compaction_real_server_journey(cx: &mut App) -> Result<(), String> {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|e| format!("clock: {e}"))?
        .as_nanos();
    let root = std::env::temp_dir().join(format!("af-gpui-idle-compact-{stamp}"));
    let data_dir = root.join("data");
    let fake_home = root.join("home");
    let empty_bin = root.join("empty-bin");
    fs::create_dir_all(&data_dir).map_err(|e| format!("mkdir data: {e}"))?;
    fs::create_dir_all(&fake_home).map_err(|e| format!("mkdir home: {e}"))?;
    fs::create_dir_all(&empty_bin).map_err(|e| format!("mkdir empty-bin: {e}"))?;
    let _dir_guard = TempDirGuard(root.clone());
    let token = "idle-compact-journey-token-0123456789abcdef";
    let (url, mut server) =
        start_isolated_desk_server(&root, &data_dir, &fake_home, &empty_bin, token);
    let cfg = DeskConfig::new(&url, token).map_err(|e| format!("config: {e}"))?;
    let client = DeskClient::new(cfg).map_err(|e| format!("client: {e}"))?;
    let rt = Arc::new(
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|e| format!("rt: {e}"))?,
    );
    let initial = rt
        .block_on(client.get_settings_document())
        .map_err(|e| format!("initial GET /api/settings: {e}"))?;
    if !initial.supports_idle_compaction() {
        return Err("real server must expose compaction.idleCompactEnabled".to_string());
    }

    let invalid_cfg = DeskConfig::new(&url, "invalid-token-0123456789abcdef0123456789")
        .map_err(|e| format!("invalid config: {e}"))?;
    let invalid_client =
        DeskClient::new(invalid_cfg).map_err(|e| format!("invalid client: {e}"))?;
    let use_invalid_client = Arc::new(AtomicBool::new(false));
    let use_invalid_cb = Arc::clone(&use_invalid_client);

    type DispatchedSettingsPatches =
        Arc<Mutex<Vec<(Value, Result<desk_protocol::SettingsDocument, DeskError>)>>>;
    let dispatched: DispatchedSettingsPatches = Arc::new(Mutex::new(Vec::new()));
    let dispatched_cb = Arc::clone(&dispatched);
    let client_cb = client.clone();
    let rt_cb = Arc::clone(&rt);
    let factory_stop = cx.new(|_| FactoryStopControl::new(|_| false));
    let pane = cx.new(|cx| {
        let mut p = SettingsPane::new(
            cx,
            factory_stop,
            SettingsPaneCallbacks {
                on_patch_settings: Arc::new(move |patch| {
                    let active_client = if use_invalid_cb.load(Ordering::Acquire) {
                        &invalid_client
                    } else {
                        &client_cb
                    };
                    let result = rt_cb.block_on(active_client.patch_settings_document(&patch));
                    if let Ok(mut guard) = dispatched_cb.lock() {
                        guard.push((patch, result));
                    }
                    true
                }),
                ..SettingsPaneCallbacks::default()
            },
        );
        p.apply_settings_document(initial.clone(), false, cx);
        p
    });

    pane.update(cx, |p, cx| p.apply_idle_compaction_enabled(true, cx));
    let (enable_patch, enable_res) = dispatched.lock().expect("dispatched").remove(0);
    if enable_patch != json!({ "compaction": { "idleCompactEnabled": true } }) {
        return Err(format!(
            "expected only idleCompactEnabled patch, got {enable_patch}"
        ));
    }
    let enable_doc = enable_res.map_err(|e| format!("PATCH idleCompactEnabled failed: {e}"))?;
    pane.update(cx, |p, cx| p.apply_settings_document(enable_doc, true, cx));

    pane.update(cx, |p, cx| {
        let mut buf = crate::composer::ComposerBuffer::new();
        buf.replace_text_in_range(None, "70");
        p.idle_compaction_min_used_input = buf;
        p.submit_idle_compaction_min_used(cx);
    });
    let (pct_patch, pct_res) = dispatched.lock().expect("dispatched").remove(0);
    if pct_patch != json!({ "compaction": { "idleCompactMinUsedPercent": 70 } }) {
        return Err(format!(
            "expected only idleCompactMinUsedPercent patch, got {pct_patch}"
        ));
    }
    let pct_doc = pct_res.map_err(|e| format!("PATCH idleCompactMinUsedPercent failed: {e}"))?;
    pane.update(cx, |p, cx| p.apply_settings_document(pct_doc, true, cx));

    let refetched = rt
        .block_on(client.get_settings_document())
        .map_err(|e| format!("re-fetch GET /api/settings: {e}"))?;
    if refetched.effective_idle_compaction_enabled() != Some(true)
        || refetched.effective_idle_compaction_min_used_percent() != Some(70)
    {
        return Err(format!(
            "idle compaction did not persist across GET: {:?}",
            refetched.compaction
        ));
    }

    match rt.block_on(client.patch_settings_document(&json!({
        "compaction": { "idleCompactMinUsedPercent": 91 }
    }))) {
        Ok(_) => return Err("server must reject idleCompactMinUsedPercent=91".to_string()),
        Err(DeskError::HttpStatus { status, message }) => {
            if status != 400 || !message.contains("invalid_compaction_threshold") {
                return Err(format!(
                    "expected HTTP 400 invalid_compaction_threshold, got status={status} message={message}"
                ));
            }
        }
        Err(other) => {
            return Err(format!("expected HTTP 400 rejection for 91, got {other:?}"));
        }
    };

    use_invalid_client.store(true, Ordering::Release);
    pane.update(cx, |p, cx| p.apply_idle_compaction_min_used(85, cx));
    use_invalid_client.store(false, Ordering::Release);
    let (rejected_patch, rejected_res) = dispatched.lock().expect("dispatched").remove(0);
    if rejected_patch != json!({ "compaction": { "idleCompactMinUsedPercent": 85 } }) {
        return Err(format!(
            "expected rejected idleCompactMinUsedPercent=85 patch, got {rejected_patch}"
        ));
    }
    let rejected_err = match rejected_res {
        Ok(_) => return Err("unauthorized PATCH must be rejected by real server".to_string()),
        Err(DeskError::HttpStatus { status, message }) => {
            if status != 401 && status != 403 {
                return Err(format!(
                    "expected HTTP 401/403 from rejected PATCH, got status={status} message={message}"
                ));
            }
            message
        }
        Err(other) => {
            return Err(format!(
                "expected HTTP 401/403 error from rejected PATCH, got {other:?}"
            ));
        }
    };
    pane.update(cx, |p, cx| {
        p.apply_settings_error(rejected_err.clone(), true, cx)
    });
    {
        let p = pane.read(cx);
        if p.settings.effective_idle_compaction_enabled() != Some(true)
            || p.settings.effective_idle_compaction_min_used_percent() != Some(70)
            || p.idle_compaction_min_used_input.text() != "70"
            || p.idle_compaction_error.as_deref() != Some(rejected_err.as_str())
        {
            return Err(
                "real-server PATCH rejection failed to roll back SettingsPane state".to_string(),
            );
        }
    }

    let after_rollback = rt
        .block_on(client.get_settings_document())
        .map_err(|e| format!("post-rollback GET /api/settings: {e}"))?;
    if after_rollback.effective_idle_compaction_enabled() != Some(true)
        || after_rollback.effective_idle_compaction_min_used_percent() != Some(70)
    {
        return Err(format!(
            "real server state drifted after rejected PATCH: {:?}",
            after_rollback.compaction
        ));
    }

    server.shutdown();
    println!("verify_idle_compaction_real_server_journey: PASSED");
    Ok(())
}

fn verify_live_language_real_server_journey(cx: &mut App) -> Result<(), String> {
    use crate::ui_components::nara::NaraDisplayLang;

    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|e| format!("clock: {e}"))?
        .as_nanos();
    let root = std::env::temp_dir().join(format!("af-gpui-live-lang-{stamp}"));
    let data_dir = root.join("data");
    let fake_home = root.join("home");
    let empty_bin = root.join("empty-bin");
    fs::create_dir_all(&data_dir).map_err(|e| format!("mkdir data: {e}"))?;
    fs::create_dir_all(&fake_home).map_err(|e| format!("mkdir home: {e}"))?;
    fs::create_dir_all(&empty_bin).map_err(|e| format!("mkdir empty-bin: {e}"))?;
    let _dir_guard = TempDirGuard(root.clone());
    let token = "live-lang-journey-token-0123456789abcdef";
    let (url, mut server) =
        start_isolated_desk_server(&root, &data_dir, &fake_home, &empty_bin, token);
    let cfg = DeskConfig::new(&url, token).map_err(|e| format!("config: {e}"))?;
    let client = DeskClient::new(cfg).map_err(|e| format!("client: {e}"))?;
    let invalid_cfg = DeskConfig::new(&url, "invalid-token-0123456789abcdef0123456789")
        .map_err(|e| format!("invalid config: {e}"))?;
    let invalid_client =
        DeskClient::new(invalid_cfg).map_err(|e| format!("invalid client: {e}"))?;
    let rt = Arc::new(
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|e| format!("rt: {e}"))?,
    );

    let use_invalid_client = Arc::new(AtomicBool::new(false));
    let use_invalid_cb = Arc::clone(&use_invalid_client);
    type DispatchedSettingsPatches =
        Arc<Mutex<Vec<(Value, Result<desk_protocol::SettingsDocument, DeskError>)>>>;
    let dispatched: DispatchedSettingsPatches = Arc::new(Mutex::new(Vec::new()));
    let dispatched_cb = Arc::clone(&dispatched);
    let client_cb = client.clone();
    let rt_cb = Arc::clone(&rt);

    let initial = rt
        .block_on(client.get_settings_document())
        .map_err(|e| format!("initial GET /api/settings: {e}"))?;
    let factory_stop = cx.new(|_| FactoryStopControl::new(|_| false));
    let pane = cx.new(|cx| {
        let mut p = SettingsPane::new(
            cx,
            factory_stop,
            SettingsPaneCallbacks {
                on_patch_settings: Arc::new(move |patch| {
                    let active_client = if use_invalid_cb.load(Ordering::Acquire) {
                        &invalid_client
                    } else {
                        &client_cb
                    };
                    let res = rt_cb.block_on(active_client.patch_settings_document(&patch));
                    if let Ok(mut guard) = dispatched_cb.lock() {
                        guard.push((patch, res));
                    }
                    true
                }),
                ..SettingsPaneCallbacks::default()
            },
        );
        p.apply_settings_document(initial.clone(), false, cx);
        p
    });
    if pane.read(cx).display_lang != NaraDisplayLang::Ko {
        return Err(format!(
            "expected initial server language Ko, got {:?}",
            pane.read(cx).display_lang
        ));
    }

    let en_seq = pane.update(cx, |p, cx| p.set_language_with_seq("en", cx));
    let (en_patch, en_res) = dispatched.lock().expect("dispatched").remove(0);
    if en_patch != json!({ "appearance": { "language": "en" }, "locale": "en" }) {
        return Err(format!("unexpected emitted en patch: {en_patch}"));
    }
    let en_doc = en_res.map_err(|e| format!("emitted PATCH en failed: {e}"))?;
    pane.update(cx, |p, cx| {
        p.apply_settings_document_for_language_seq(en_doc, true, en_seq, cx)
    });
    if pane.read(cx).display_lang != NaraDisplayLang::En
        || pane.read(cx).settings.effective_language() != "en"
    {
        return Err("live switch to English did not update SettingsPane".to_string());
    }

    let reloaded_en = rt
        .block_on(client.get_settings_document())
        .map_err(|e| format!("reload GET en failed: {e}"))?;
    if reloaded_en.effective_language() != "en" {
        return Err(format!(
            "English setting did not persist on server: {}",
            reloaded_en.effective_language()
        ));
    }
    let restart_stop = cx.new(|_| FactoryStopControl::new(|_| false));
    let restarted_dispatched: DispatchedSettingsPatches = Arc::new(Mutex::new(Vec::new()));
    let restarted_dispatched_cb = Arc::clone(&restarted_dispatched);
    let restarted_client_cb = client.clone();
    let restarted_rt_cb = Arc::clone(&rt);
    let restarted_pane = cx.new(|cx| {
        let mut p = SettingsPane::new(
            cx,
            restart_stop,
            SettingsPaneCallbacks {
                on_patch_settings: Arc::new(move |patch| {
                    let res = restarted_rt_cb
                        .block_on(restarted_client_cb.patch_settings_document(&patch));
                    if let Ok(mut guard) = restarted_dispatched_cb.lock() {
                        guard.push((patch, res));
                    }
                    true
                }),
                ..SettingsPaneCallbacks::default()
            },
        );
        p.apply_settings_document(reloaded_en, false, cx);
        p
    });
    if restarted_pane.read(cx).display_lang != NaraDisplayLang::En {
        return Err("restarted SettingsPane did not boot into persisted En language".to_string());
    }

    let ko_seq = restarted_pane.update(cx, |p, cx| p.set_language_with_seq("ko", cx));
    let (ko_patch, ko_res) = restarted_dispatched
        .lock()
        .expect("restarted_dispatched")
        .remove(0);
    if ko_patch != json!({ "appearance": { "language": "ko" }, "locale": "ko" }) {
        return Err(format!("unexpected emitted ko patch: {ko_patch}"));
    }
    let ko_doc = ko_res.map_err(|e| format!("emitted PATCH ko failed: {e}"))?;
    restarted_pane.update(cx, |p, cx| {
        p.apply_settings_document_for_language_seq(ko_doc, true, ko_seq, cx)
    });
    if restarted_pane.read(cx).display_lang != NaraDisplayLang::Ko
        || restarted_pane.read(cx).settings.effective_language() != "ko"
    {
        return Err("live switch back to Korean did not restore SettingsPane".to_string());
    }

    let ko_refetched = rt
        .block_on(client.get_settings_document())
        .map_err(|e| format!("re-fetch ko failed: {e}"))?;
    if ko_refetched.effective_language() != "ko" {
        return Err(format!(
            "Korean setting did not persist on server: {}",
            ko_refetched.effective_language()
        ));
    }

    pane.update(cx, |p, cx| {
        p.apply_settings_document(ko_refetched, false, cx)
    });
    use_invalid_client.store(true, Ordering::Release);
    let reject_seq = pane.update(cx, |p, cx| {
        let seq = p.set_language_with_seq("en", cx);
        if p.display_lang != NaraDisplayLang::En {
            return Err("optimistic set_language(en) did not switch display_lang".to_string());
        }
        Ok::<_, String>(seq)
    })?;
    use_invalid_client.store(false, Ordering::Release);
    let (rejected_patch, rejected_res) = dispatched.lock().expect("dispatched").remove(0);
    if rejected_patch != json!({ "appearance": { "language": "en" }, "locale": "en" }) {
        return Err(format!("unexpected rejected patch: {rejected_patch}"));
    }
    let err = match rejected_res {
        Ok(_) => return Err("unauthorized language PATCH must fail".to_string()),
        Err(DeskError::HttpStatus { status, message }) if status == 401 || status == 403 => message,
        Err(other) => return Err(format!("unexpected unauthorized PATCH error: {other:?}")),
    };
    pane.update(cx, |p, cx| {
        p.apply_settings_error_for_language_seq(err, true, reject_seq, cx);
    });
    if pane.read(cx).display_lang != NaraDisplayLang::Ko
        || pane.read(cx).settings.effective_language() != "ko"
    {
        return Err("rejected language PATCH did not roll back display_lang".to_string());
    }
    let after_reject = rt
        .block_on(client.get_settings_document())
        .map_err(|e| format!("post-reject GET failed: {e}"))?;
    if after_reject.effective_language() != "ko" {
        return Err(format!(
            "server drifted after rejected language PATCH: {}",
            after_reject.effective_language()
        ));
    }

    server.shutdown();
    println!("verify_live_language_real_server_journey: PASSED");
    Ok(())
}

struct JourneyRoot;

impl Render for JourneyRoot {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let ran = Mutex::new(false);
        canvas(
            move |_, window, cx| {
                let mut ran = ran.lock().expect("ran");
                if *ran {
                    return;
                }
                *ran = true;
                let outcome = catch_unwind(AssertUnwindSafe(|| {
                    verify_idle_compaction_real_server_journey(cx)?;
                    verify_live_language_real_server_journey(cx)?;
                    verify_code_review_settings_real_server_journey(window, cx)
                }));
                match outcome {
                    Ok(Ok(())) => std::process::exit(0),
                    Ok(Err(err)) => {
                        eprintln!("FAIL: {err}");
                        std::process::exit(1);
                    }
                    Err(_) => {
                        eprintln!(
                            "FAIL: unexpected panic during code_review_settings_real_server_journey"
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
