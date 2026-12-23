use std::collections::BTreeMap;
use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use desk_protocol::{DeskClient, DeskConfig, DeskError, HostMode, ItemStatus};
use gpui::{
    AnyWindowHandle, App, AppContext, AsyncApp, Bounds, ElementId, Entity, FocusHandle, Keystroke,
    Modifiers, Pixels, Point, Window, WindowBounds, WindowOptions, px, size,
};
use serde_json::{Value, json};

use crate::backend::{BackendController, BackendMsg, ConnectionMode};
use crate::bench::BenchTracker;
use crate::cli::Args;
use crate::icons::DeskAssets;
use crate::session_question_card::{
    SessionQuestionDraftKey, SessionQuestionDraftStore, SessionQuestionMeta,
    SessionQuestionRespondError, session_question_cancel_id, session_question_card_id,
    session_question_custom_input_id, session_question_custom_toggle_id, session_question_error_id,
    session_question_option_id, session_question_submit_id,
};
use crate::{CenterMode, DeskApp, ProjectTab, build_app_keybindings, platform_titlebar_options};

#[path = "support/inbox_offline_journey.rs"]
mod inbox_offline_journey;
#[path = "support/tool_approval_journey.rs"]
mod tool_approval_journey;

static TEMP_SEQ: AtomicU64 = AtomicU64::new(1);

const HOST_TOKEN: &str = "session-question-journey-token-0123456789abcdef";
const BAD_RETRY_TOKEN: &str = "invalid-token-for-retry-check";
const WAIT_TIMEOUT: Duration = Duration::from_secs(20);

struct Journey {
    root: PathBuf,
    server: Mutex<Option<Child>>,
}

impl Journey {
    fn stop_server(&self) {
        if let Some(mut child) = self.server.lock().unwrap().take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }

    fn cleanup(&self) {
        self.stop_server();
        let _ = fs::remove_dir_all(&self.root);
    }
}

#[path = "support/waiting_messages_journey.rs"]
mod waiting_messages_journey;

fn make_temp_dir(prefix: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("{prefix}-{}-{nanos}-{seq}", std::process::id()));
    fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

fn write_fake_claude_question_script(bin_dir: &Path, logs_dir: &Path) -> PathBuf {
    fs::create_dir_all(bin_dir).expect("mkdir bin_dir");
    fs::create_dir_all(logs_dir).expect("mkdir logs_dir");
    let claude_path = bin_dir.join("claude");
    let script = r#"#!/usr/bin/env python3
import json, os, re, sys

argv = sys.argv[1:]
if len(argv) >= 2 and argv[0] == "auth" and argv[1] == "status":
    sys.stdout.write(json.dumps({
        "loggedIn": True,
        "authMethod": "claude.ai",
        "apiProvider": "firstParty",
        "apiKeySource": "none",
        "subscriptionType": "max",
        "accountId": "acct-sq-e2e-synthetic",
        "orgId": "org-sq-e2e-synthetic",
    }) + "\n")
    sys.stdout.flush()
    sys.exit(0)

if "--version" in argv:
    sys.stdout.write("claude 2.1.100 (Claude Code)\n")
    sys.stdout.flush()
    sys.exit(0)

if "--input-format" not in argv:
    sys.stdout.write('{"models":[{"value":"claude-sonnet-4-6","displayName":"Sonnet 4.6"}]}\n')
    sys.stdout.flush()
    sys.exit(0)

init_line = sys.stdin.readline()
logs_dir = __LOGS_DIR__

import re, time
queued = re.findall(r"QUEUE:(\w+):(\w+):(\w+)", init_line)
if queued:
    case, name, mode = queued[-1]
    with open(os.path.join(logs_dir, "queue-" + case), "a", encoding="utf-8") as f:
        f.write(name + "\n")
    release = os.path.join(logs_dir, "release-" + case)
    deadline = time.time() + 90
    while mode != "go" and not os.path.exists(release) and time.time() < deadline:
        time.sleep(0.05)
    if mode == "fail":
        sys.stdout.write(json.dumps({
            "type": "result",
            "subtype": "error_during_execution",
            "is_error": True,
            "result": "the fake run failed",
            "session_id": "cl-queue-" + case,
        }) + "\n")
        sys.stdout.flush()
        sys.exit(1)

scenarios = {
    "SCENARIO:KEEP": (
        "reply_keep.json",
        [
            {
                "request_id": "req-q-keep-1",
                "tool_name": "AskUserQuestion",
                "input": {
                    "questions": [
                        {
                            "header": "설정 변경",
                            "question": "기존 설정을 유지할까요?",
                            "options": [
                                {"label": "유지", "description": "현재 설정 유지"},
                                {"label": "변경", "description": "새 설정 적용"},
                            ],
                            "multiSelect": False,
                            "allowFreeText": False,
                        }
                    ]
                },
            }
        ],
    ),
    "SCENARIO:TWO_QUESTIONS": (
        "reply_two.json",
        [
            {
                "request_id": "req-q-change-1",
                "tool_name": "AskUserQuestion",
                "input": {
                    "questions": [
                        {
                            "header": "설정 변경",
                            "question": "기존 설정을 유지할까요?",
                            "options": [
                                {"label": "유지", "description": "현재 설정 유지"},
                                {"label": "변경", "description": "새 설정 적용"},
                            ],
                            "multiSelect": False,
                            "allowFreeText": False,
                        }
                    ]
                },
            },
            {
                "request_id": "req-q-second-2",
                "tool_name": "AskUserQuestion",
                "input": {
                    "questions": [
                        {
                            "header": "후속 확인",
                            "question": "재시작을 진행할까요?",
                            "options": [
                                {"label": "지금 재시작", "description": "즉시 반영"},
                                {"label": "나중에", "description": "보류"},
                            ],
                            "multiSelect": False,
                            "allowFreeText": False,
                        }
                    ]
                },
            },
        ],
    ),
    "SCENARIO:CUSTOM_RETRY": (
        "reply_custom.json",
        [
            {
                "request_id": "req-q-custom-1",
                "tool_name": "AskUserQuestion",
                "input": {
                    "questions": [
                        {
                            "header": "설정 변경",
                            "question": "기존 설정을 유지할까요?",
                            "options": [
                                {"label": "유지", "description": "현재 설정 유지"},
                                {"label": "변경", "description": "새 설정 적용"},
                            ],
                            "multiSelect": False,
                            "allowFreeText": False,
                        },
                        {
                            "header": "세부 요청",
                            "question": "추가 요청을 적어주세요",
                            "options": [
                                {"label": "없음", "description": "추가 없음"},
                            ],
                            "multiSelect": False,
                        },
                    ]
                },
            }
        ],
    ),
    "SCENARIO:CANCEL": (
        "reply_cancel.json",
        [
            {
                "request_id": "req-q-cancel-1",
                "tool_name": "AskUserQuestion",
                "input": {
                    "questions": [
                        {
                            "header": "설정 변경",
                            "question": "기존 설정을 유지할까요?",
                            "options": [
                                {"label": "유지", "description": "현재 설정 유지"},
                                {"label": "변경", "description": "새 설정 적용"},
                            ],
                            "multiSelect": False,
                        }
                    ]
                },
            }
        ],
    ),
}

tool_case = re.search(r"SCENARIO:TOOL:(\w+)", init_line)
if tool_case:
    case = tool_case.group(1)
    scenarios = {
        "SCENARIO:TOOL:": (
            "reply_tool_" + case + ".json",
            [
                {
                    "request_id": "req-tool-" + case,
                    "tool_name": "Bash",
                    "input": {"command": "touch done-" + case},
                    "marker": os.path.join(logs_dir, "ran-" + case),
                }
            ],
        ),
    }

log_name = "reply_unknown.json"
steps = []
for marker, pair in scenarios.items():
    if marker in init_line:
        log_name, steps = pair
        break

recorded = []
for step in steps:
    req = {
        "type": "control_request",
        "request_id": step["request_id"],
        "request": {
            "subtype": "can_use_tool",
            "tool_name": step["tool_name"],
            "input": step["input"],
        },
    }
    sys.stdout.write(json.dumps(req, ensure_ascii=False) + "\n")
    sys.stdout.flush()

    resp_line = sys.stdin.readline()
    if not resp_line:
        recorded.append({"request_id": step["request_id"], "behavior": "eof"})
        continue
    resp = json.loads(resp_line)
    inner = resp.get("response", {}).get("response", {})
    if step.get("marker") and inner.get("behavior") == "allow":
        with open(step["marker"], "a", encoding="utf-8") as f:
            f.write("ran\n")
    recorded.append({
        "request_id": step["request_id"],
        "behavior": inner.get("behavior"),
        "message": inner.get("message"),
        "updatedInput": inner.get("updatedInput"),
    })

with open(os.path.join(logs_dir, log_name), "w", encoding="utf-8") as f:
    json.dump(recorded, f, ensure_ascii=False)

summary = json.dumps(recorded, ensure_ascii=False)
sys.stdout.write(json.dumps({
    "type": "assistant",
    "message": {
        "id": "msg_uq_journey",
        "model": "claude-sonnet-4-6",
        "content": [{"type": "text", "text": summary}],
    },
}, ensure_ascii=False) + "\n")
sys.stdout.write(json.dumps({
    "type": "result",
    "subtype": "success",
    "result": summary,
    "session_id": "cl-uq-journey-1",
}, ensure_ascii=False) + "\n")
sys.stdout.flush()
"#
    .replace(
        "__LOGS_DIR__",
        &serde_json::to_string(&logs_dir.display().to_string()).expect("encode logs_dir"),
    );
    fs::write(&claude_path, script).expect("write fake claude");
    fs::set_permissions(&claude_path, fs::Permissions::from_mode(0o755)).expect("chmod claude");
    claude_path
}

fn write_fake_agy(bin_dir: &Path, logs_dir: &Path) -> PathBuf {
    let path = bin_dir.join("agy");
    let script = include_str!("support/fake_agy_tool_approval.py").replace(
        "__LOGS_DIR__",
        &serde_json::to_string(&logs_dir.display().to_string()).expect("encode logs_dir"),
    );
    fs::write(&path, script).expect("write fake agy");
    fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).expect("chmod agy");
    path
}

fn seed_settings(data_dir: &Path, claude_bin: &Path, agy_bin: &Path) {
    fs::create_dir_all(data_dir).expect("mkdir data_dir");
    let settings = json!({
        "setupCompleted": true,
        "setup": { "completed": true },
        "providers": {
            "claude": { "path": claude_bin.display().to_string() },
            "agy": { "path": agy_bin.display().to_string() },
            "allowlist": [
                { "provider": "claude", "model": "claude-sonnet-4-6", "account": "default" },
                { "provider": "agy", "model": "gemini-4-neon", "account": "default" }
            ]
        }
    });
    fs::write(
        data_dir.join("settings.json"),
        serde_json::to_string_pretty(&settings).expect("encode settings"),
    )
    .expect("write settings.json");
}

fn start_isolated_server(journey: &Journey, token: &str, port: u16) -> String {
    let root = &journey.root;
    let data_dir = root.join("data");
    let lock_home = root.join("lock-home");
    let claude_bin = root.join("bin/claude");
    let state_root = root.join("af-state-root");
    fs::create_dir_all(&lock_home).expect("mkdir lock_home");
    fs::create_dir_all(&state_root).expect("mkdir state_root");
    let base_path = std::env::var("PATH").unwrap_or_else(|_| "/usr/bin:/bin".to_string());
    let mut cmd = Command::new(crate::test_server_bin::af_desk_server_bin());
    cmd.arg("--host")
        .arg("127.0.0.1")
        .arg("--port")
        .arg(port.to_string())
        .arg("--data-dir")
        .arg(&data_dir)
        .arg("--lock-home")
        .arg(&lock_home)
        .arg("--migrations-dir")
        .arg(crate::test_server_bin::migrations_dir())
        .env("AFDESK_TOKEN", token)
        .env("AFDESK_HOME", &data_dir)
        .env("AF_DESK_HOME", &data_dir)
        .env("HOME", &lock_home)
        .env_remove("AF_BIN")
        .env("AFDESK_DISABLE_LIVE_MODEL_DISCOVERY", "1")
        .env("AFDESK_TEST_DISCOVERY_BIN_CLAUDE", &claude_bin)
        .env("AFDESK_TEST_DISCOVERY_BIN_CODEX", root.join("absent"))
        .env("AFDESK_TEST_DISCOVERY_BIN_AGY", root.join("bin/agy"))
        .env("AGENT_FLOW_STATE_ROOT", &state_root)
        .env("PATH", format!("{}:{base_path}", root.join("bin").display()))
        .env_remove("AGY_HOME")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit());

    let mut child = cmd.spawn().expect("spawn af-desk-server");
    let stdout = child.stdout.take().expect("server stdout");
    *journey.server.lock().unwrap() = Some(child);
    let mut reader = BufReader::new(stdout);
    let mut line = String::new();
    let n = reader.read_line(&mut line).expect("read ready line");
    assert!(n > 0, "af-desk-server exited before ready JSON");
    let ready: Value = serde_json::from_str(line.trim()).expect("parse ready JSON");
    assert_eq!(ready["ready"], json!(true), "unexpected ready: {ready}");
    let port = ready["port"].as_u64().expect("ready port");
    std::thread::spawn(move || {
        let mut sink = String::new();
        while reader.read_line(&mut sink).unwrap_or(0) > 0 {
            sink.clear();
        }
    });
    format!("http://127.0.0.1:{port}")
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

fn create_supervised_session(
    base_url: &str,
    project_id: &str,
    workspace_dir: &Path,
    title: &str,
) -> Result<String, String> {
    let claude = ("claude", "claude-sonnet-4-6");
    create_provider_session(base_url, project_id, workspace_dir, title, claude)
}

fn create_provider_session(
    base_url: &str,
    project_id: &str,
    workspace_dir: &Path,
    title: &str,
    (provider, model): (&str, &str),
) -> Result<String, String> {
    let (st, created) = http_json(
        base_url,
        "POST",
        "/api/sessions",
        HOST_TOKEN,
        Some(&json!({
            "projectId": project_id,
            "provider": provider,
            "model": model,
            "role": "worker",
            "autonomy": "supervised",
            "title": title,
            "cwd": workspace_dir.display().to_string(),
        })),
    );
    if !matches!(st, 200 | 201) {
        return Err(format!("create session {title} HTTP {st}: {created}"));
    }
    created["sessionId"]
        .as_str()
        .or_else(|| created["session"]["id"].as_str())
        .map(str::to_owned)
        .ok_or_else(|| format!("missing sessionId in {created}"))
}

fn send_session_message(base_url: &str, sid: &str, text: &str) -> Result<(), String> {
    let (st, resp) = http_json(
        base_url,
        "POST",
        &format!("/api/sessions/{sid}/messages"),
        HOST_TOKEN,
        Some(&json!({ "text": text })),
    );
    if st != 200 {
        return Err(format!("send message to {sid} HTTP {st}: {resp}"));
    }
    Ok(())
}

async fn wait_for(
    cx: &mut AsyncApp,
    label: &str,
    timeout: Duration,
    mut pred: impl FnMut(&mut AsyncApp) -> Result<bool, String>,
) -> Result<(), String> {
    let started = Instant::now();
    loop {
        if pred(cx)? {
            return Ok(());
        }
        if started.elapsed() >= timeout {
            return Err(format!("timed out waiting for {label}"));
        }
        cx.background_executor()
            .timer(Duration::from_millis(25))
            .await;
    }
}

struct QuestionSyncExpectation<'a> {
    sid: &'a str,
    request_id: &'a str,
    cleared_request_id: Option<&'a str>,
    label: &'a str,
}

struct UiQuestionSyncSnapshot {
    in_inbox: bool,
    in_thread: bool,
    cleared_in_inbox: bool,
    cleared_in_thread: bool,
    inbox_question_count: usize,
    thread_question_count: usize,
    active_session_matches: bool,
    thread_session_matches: bool,
    session_loaded: bool,
    inbox_has_error: bool,
    thread_has_error: bool,
}

fn sanitize_diag_code(raw: Option<&str>) -> String {
    let Some(value) = raw else {
        return "none".to_string();
    };
    let cleaned: String = value
        .chars()
        .filter(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '_' | '-' | '.'))
        .take(64)
        .collect();
    if cleaned.is_empty() {
        "redacted".to_string()
    } else {
        cleaned
    }
}

fn format_question_sync_diag(
    app_entity: &Entity<DeskApp>,
    base_url: &str,
    expected: &QuestionSyncExpectation<'_>,
    cx: &mut AsyncApp,
) -> Result<String, String> {
    let sid = expected.sid;
    let request_id = expected.request_id;
    let (session_http, snap) = http_json(
        base_url,
        "GET",
        &format!("/api/sessions/{sid}"),
        HOST_TOKEN,
        None,
    );
    let session_status = sanitize_diag_code(snap["session"]["status"].as_str());
    let turns = snap["turns"].as_array();
    let turn_count = turns.map_or(0, Vec::len);
    let last_turn = turns.and_then(|list| list.last());
    let last_turn_status = sanitize_diag_code(last_turn.and_then(|t| t["status"].as_str()));
    let turn_error_code = sanitize_diag_code(last_turn.and_then(|t| t["error"]["code"].as_str()));

    let (inbox_http, server_inbox) = http_json(
        base_url,
        "GET",
        &format!("/api/inbox?status=open&sessionId={sid}"),
        HOST_TOKEN,
        None,
    );
    let server_open_inbox_count = server_inbox.as_array().map_or(0, Vec::len);

    let ui = app_entity
        .read_with(cx, |app, cx| {
            let inbox = app.inbox_pane.read(cx);
            let thread = app.thread_pane.read(cx);
            UiQuestionSyncSnapshot {
                in_inbox: inbox
                    .question_metas
                    .values()
                    .any(|m| m.request_id == request_id),
                in_thread: app
                    .thread_pending_questions
                    .iter()
                    .any(|m| m.request_id == request_id),
                cleared_in_inbox: expected.cleared_request_id.is_some_and(|cid| {
                    inbox.question_metas.values().any(|m| m.request_id == cid)
                }),
                cleared_in_thread: expected.cleared_request_id.is_some_and(|cid| {
                    app.thread_pending_questions
                        .iter()
                        .any(|m| m.request_id == cid)
                }),
                inbox_question_count: inbox.question_metas.len(),
                thread_question_count: app.thread_pending_questions.len(),
                active_session_matches: app.active_session_id.as_deref() == Some(sid),
                thread_session_matches: thread.session_id.as_deref() == Some(sid),
                session_loaded: app.sessions_meta.contains_key(sid),
                inbox_has_error: inbox.error_message.is_some(),
                thread_has_error: thread.error_message.is_some(),
            }
        })
        .map_err(|e| format!("read question sync diag: {e}"))?;

    Ok(format!(
        "request_id={request_id} session_http={session_http} session_status={session_status} \
         turn_count={turn_count} last_turn_status={last_turn_status} \
         turn_error_code={turn_error_code} inbox_http={inbox_http} \
         server_open_inbox_count={server_open_inbox_count} \
         inbox_question_count={} thread_question_count={} \
         in_inbox={} in_thread={} cleared_in_inbox={} cleared_in_thread={} \
         active_session_matches={} thread_session_matches={} \
         session_loaded={} inbox_has_error={} thread_has_error={}",
        ui.inbox_question_count,
        ui.thread_question_count,
        ui.in_inbox,
        ui.in_thread,
        ui.cleared_in_inbox,
        ui.cleared_in_thread,
        ui.active_session_matches,
        ui.thread_session_matches,
        ui.session_loaded,
        ui.inbox_has_error,
        ui.thread_has_error,
    ))
}

async fn wait_for_question_sync(
    cx: &mut AsyncApp,
    app_entity: &Entity<DeskApp>,
    base_url: &str,
    expected: &QuestionSyncExpectation<'_>,
) -> Result<(), String> {
    let started = Instant::now();
    let mut next_server_check = Instant::now();
    loop {
        let in_inbox = find_inbox_question_meta(app_entity, expected.request_id, cx)?.is_some();
        let in_thread = find_thread_question_meta(app_entity, expected.request_id, cx)?.is_some();
        let cleared_ok = match expected.cleared_request_id {
            Some(cid) => {
                find_inbox_question_meta(app_entity, cid, cx)?.is_none()
                    && find_thread_question_meta(app_entity, cid, cx)?.is_none()
            }
            None => true,
        };
        if in_inbox && in_thread && cleared_ok {
            return Ok(());
        }
        let now = Instant::now();
        if now >= next_server_check {
            next_server_check = now + Duration::from_millis(250);
            let (st, snap) = http_json(
                base_url,
                "GET",
                &format!("/api/sessions/{}", expected.sid),
                HOST_TOKEN,
                None,
            );
            if st == 200 {
                let last_status = snap["turns"]
                    .as_array()
                    .and_then(|list| list.last())
                    .and_then(|t| t["status"].as_str());
                if matches!(last_status, Some("failed" | "cancelled" | "interrupted")) {
                    let diag = format_question_sync_diag(app_entity, base_url, expected, cx)?;
                    return Err(format!(
                        "terminal turn error while waiting for {}: {diag}",
                        expected.label
                    ));
                }
            }
        }
        if started.elapsed() >= WAIT_TIMEOUT {
            let diag = format_question_sync_diag(app_entity, base_url, expected, cx)?;
            return Err(format!("timed out waiting for {}: {diag}", expected.label));
        }
        cx.background_executor()
            .timer(Duration::from_millis(25))
            .await;
    }
}

async fn wait_turn_completed(
    cx: &mut AsyncApp,
    base_url: &str,
    sid: &str,
) -> Result<Value, String> {
    let started = Instant::now();
    loop {
        let (st, snap) = http_json(base_url, "GET", &format!("/api/sessions/{sid}"), HOST_TOKEN, None);
        if st == 200 {
            let status = snap["turns"]
                .as_array()
                .and_then(|t| t.last())
                .and_then(|t| t["status"].as_str());
            if matches!(status, Some("completed" | "failed" | "cancelled")) {
                return Ok(snap);
            }
        }
        if started.elapsed() >= WAIT_TIMEOUT {
            return Err(format!("timed out waiting for turn completion on {sid}: {snap}"));
        }
        cx.background_executor()
            .timer(Duration::from_millis(30))
            .await;
    }
}

fn draw_window(window: AnyWindowHandle, cx: &mut AsyncApp) -> Result<(), String> {
    window
        .update(cx, |_, window, cx| {
            window.refresh();
            window.draw(cx).clear();
        })
        .map_err(|e| format!("draw window: {e}"))
}

fn element_id_name(id: ElementId) -> String {
    match id {
        ElementId::Name(name) => name.to_string(),
        other => format!("{other:?}"),
    }
}

fn expected_question_card_selectors(
    surface: &str,
    meta: &SessionQuestionMeta,
    custom_open_qid: Option<&str>,
    expect_error: bool,
) -> Vec<String> {
    let mut ids = vec![element_id_name(session_question_card_id(
        surface,
        &meta.request_id,
    ))];
    for q in &meta.questions {
        for opt in &q.options {
            ids.push(element_id_name(session_question_option_id(
                surface,
                &meta.request_id,
                &q.id,
                &opt.id,
            )));
        }
        if q.allow_free_text {
            ids.push(element_id_name(session_question_custom_toggle_id(
                surface,
                &meta.request_id,
                &q.id,
            )));
            if custom_open_qid == Some(q.id.as_str()) {
                ids.push(element_id_name(session_question_custom_input_id(
                    surface,
                    &meta.request_id,
                    &q.id,
                )));
            }
        }
    }
    if expect_error {
        ids.push(element_id_name(session_question_error_id(
            surface,
            &meta.request_id,
        )));
    }
    ids.push(element_id_name(session_question_cancel_id(
        surface,
        &meta.request_id,
    )));
    ids.push(element_id_name(session_question_submit_id(
        surface,
        &meta.request_id,
    )));
    ids
}

struct QuestionCardRenderCheck<'a> {
    surface: &'a str,
    meta: &'a SessionQuestionMeta,
    custom_open_qid: Option<&'a str>,
    expect_error: bool,
    bounds_target_id: Option<&'a str>,
}

fn verify_question_card_rendered(
    window: AnyWindowHandle,
    app_entity: &Entity<DeskApp>,
    check: &QuestionCardRenderCheck<'_>,
    cx: &mut AsyncApp,
) -> Result<Option<Bounds<Pixels>>, String> {
    let surface = check.surface;
    let meta = check.meta;
    let expected_ids = expected_question_card_selectors(
        surface,
        meta,
        check.custom_open_qid,
        check.expect_error,
    );
    if expected_ids.is_empty() {
        return Err(format!("no selectors for {surface}/{}", meta.request_id));
    }
    let surface_ok = app_entity
        .read_with(cx, |app, cx| match surface {
            "inbox-detail" => {
                app.center_mode == CenterMode::Confirm
                    && app.inbox_pane.read(cx).selected_item_id.as_deref()
                        == Some(meta.inbox_id.as_str())
            }
            "thread" => {
                matches!(app.center_mode, CenterMode::Project | CenterMode::Home)
                    && (app.center_mode != CenterMode::Project
                        || app.project_tab == ProjectTab::Chat)
                    && app.active_session_id.as_deref() == Some(meta.session_id.as_str())
                    && !app.starter_surface_visible(cx)
            }
            _ => false,
        })
        .map_err(|e| format!("read render surface state: {e}"))?;
    if !surface_ok {
        let diag =
            format_surface_diag(window, app_entity, &meta.session_id, &meta.request_id, cx)?;
        return Err(format!(
            "question card surface mismatch for {surface}/{}: {diag}",
            meta.request_id
        ));
    }
    #[cfg(feature = "gallery-observe")]
    {
        let target = check.bounds_target_id.map(str::to_owned);
        window
            .update(cx, |_, win, cx| -> Result<Option<Bounds<Pixels>>, String> {
                win.refresh();
                win.observe_begin();
                win.draw(cx).clear();
                let nodes = win.observe_take();
                let mut missing = Vec::new();
                for id in &expected_ids {
                    let rendered = nodes.iter().any(|n| {
                        n.id.as_deref() == Some(id.as_str())
                            && n.bounds.size.width > px(0.0)
                            && n.bounds.size.height > px(0.0)
                    });
                    if !rendered {
                        missing.push(id.as_str());
                    }
                }
                if !missing.is_empty() {
                    return Err(format!(
                        "missing rendered question selectors on {surface}/{}: {}",
                        meta.request_id,
                        missing.join(",")
                    ));
                }
                let found = target.as_deref().and_then(|tid| {
                    nodes
                        .iter()
                        .find(|n| {
                            n.id.as_deref() == Some(tid)
                                && n.bounds.size.width > px(0.0)
                                && n.bounds.size.height > px(0.0)
                        })
                        .map(|n| n.bounds)
                });
                Ok(found)
            })
            .map_err(|e| format!("observe question card: {e}"))?
    }
    #[cfg(not(feature = "gallery-observe"))]
    {
        let _ = check.bounds_target_id;
        draw_window(window, cx)?;
        Ok(None)
    }
}

fn format_surface_diag(
    window: AnyWindowHandle,
    app_entity: &Entity<DeskApp>,
    sid: &str,
    request_id: &str,
    cx: &mut AsyncApp,
) -> Result<String, String> {
    window
        .update(cx, |_, win, cx| {
            let app = app_entity.read(cx);
            let thread = app.thread_pane.read(cx);
            let vp = win.viewport_size();
            format!(
                "mode={:?} tab={:?} starter={} active_match={} thread_match={} thread_items={} \
                 thread_loading={} pending_q={} focused={} vp={:.0}x{:.0} req={request_id}",
                app.center_mode,
                app.project_tab,
                app.starter_surface_visible(cx),
                app.active_session_id.as_deref() == Some(sid),
                thread.session_id.as_deref() == Some(sid),
                thread.items.len(),
                thread.loading,
                app.thread_pending_questions.len(),
                win.focused(cx).is_some(),
                f32::from(vp.width),
                f32::from(vp.height),
            )
        })
        .map_err(|e| format!("read surface diag: {e}"))
}

async fn wait_for_thread_surface(
    cx: &mut AsyncApp,
    window: AnyWindowHandle,
    app_entity: &Entity<DeskApp>,
    sid: &str,
    request_id: &str,
) -> Result<(), String> {
    let started = Instant::now();
    loop {
        let ready = app_entity
            .read_with(cx, |app, cx| {
                matches!(app.center_mode, CenterMode::Project | CenterMode::Home)
                    && (app.center_mode != CenterMode::Project
                        || app.project_tab == ProjectTab::Chat)
                    && app.active_session_id.as_deref() == Some(sid)
                    && app.thread_pane.read(cx).session_id.as_deref() == Some(sid)
                    && !app.starter_surface_visible(cx)
            })
            .map_err(|e| format!("read thread surface readiness: {e}"))?;
        if ready {
            return Ok(());
        }
        if started.elapsed() >= WAIT_TIMEOUT {
            let diag = format_surface_diag(window, app_entity, sid, request_id, cx)?;
            return Err(format!("timed out waiting for thread surface: {diag}"));
        }
        cx.background_executor()
            .timer(Duration::from_millis(25))
            .await;
    }
}

fn question_store<'a>(
    app: &'a DeskApp,
    surface: &str,
    cx: &'a App,
) -> Result<&'a SessionQuestionDraftStore, String> {
    match surface {
        "thread" => Ok(&app.thread_question_drafts),
        "inbox-detail" => Ok(&app.inbox_pane.read(cx).question_drafts),
        other => Err(format!("unsupported question surface: {other}")),
    }
}

fn advance_tab_step(win: &mut Window, cx: &mut App) {
    win.dispatch_keystroke(keystroke("tab", false), cx);
    win.refresh();
    win.draw(cx).clear();
}

fn focus_handle_via_tab(
    win: &mut Window,
    app_entity: &Entity<DeskApp>,
    target: &FocusHandle,
    label: &str,
    cx: &mut App,
) -> Result<(), String> {
    const MAX_TAB_STEPS: usize = 256;
    if target.is_focused(win) && win.focused(cx).as_ref() == Some(target) {
        win.refresh();
        win.draw(cx).clear();
        if target.is_focused(win) && win.focused(cx).as_ref() == Some(target) {
            return Ok(());
        }
    }
    let mut visited: Vec<FocusHandle> = Vec::new();
    for _ in 0..MAX_TAB_STEPS {
        advance_tab_step(win, cx);
        if target.is_focused(win) && win.focused(cx).as_ref() == Some(target) {
            return Ok(());
        }
        if let Some(current) = win.focused(cx)
            && !visited.contains(&current)
        {
            visited.push(current);
        }
    }
    let app = app_entity.read(cx);
    Err(format!(
        "tab traversal did not reach {label} within {MAX_TAB_STEPS} steps \
         (unique_stops={}, focused={}, mode={:?}, tab={:?}, starter={})",
        visited.len(),
        win.focused(cx).is_some(),
        app.center_mode,
        app.project_tab,
        app.starter_surface_visible(cx),
    ))
}

fn select_option_via_keyboard(
    window: AnyWindowHandle,
    app_entity: &Entity<DeskApp>,
    surface: &str,
    meta: &SessionQuestionMeta,
    question_index: usize,
    option_index: usize,
    trigger_key: &str,
    cx: &mut AsyncApp,
) -> Result<FocusHandle, String> {
    let q = meta.questions.get(question_index).ok_or_else(|| {
        format!(
            "missing question_index {question_index} for {surface}/{}",
            meta.request_id
        )
    })?;
    let opt = q.options.get(option_index).ok_or_else(|| {
        format!(
            "missing option_index {option_index} for {surface}/{}/{}",
            meta.request_id, q.id
        )
    })?;
    let q_id = q.id.clone();
    let opt_id = opt.id.clone();
    let draft_key = meta.draft_key();
    let label = format!("question-opt-{question_index}-{option_index}");
    let trigger = trigger_key.to_string();

    window
        .update(cx, |_, win, cx| -> Result<FocusHandle, String> {
            win.refresh();
            win.draw(cx).clear();
            let target = {
                let app = app_entity.read(cx);
                let store = question_store(app, surface, cx)?;
                store
                    .option_focus_handle(&draft_key, question_index, option_index)
                    .ok_or_else(|| {
                        format!(
                            "missing registered focus handle for {label} on {surface}/{}",
                            meta.request_id
                        )
                    })?
            };
            win.blur();
            focus_handle_via_tab(win, app_entity, &target, &label, cx)?;
            if !target.is_focused(win) {
                return Err(format!(
                    "{label} lost focus before {trigger} on {surface}/{}",
                    meta.request_id
                ));
            }
            win.dispatch_keystroke(keystroke(&trigger, false), cx);
            win.refresh();
            win.draw(cx).clear();

            let (in_flight, matched) = {
                let app = app_entity.read(cx);
                let store = question_store(app, surface, cx)?;
                let in_flight = store.is_in_flight(&meta.session_id, &meta.request_id);
                let matched = store
                    .draft_for(&draft_key)
                    .and_then(|d| d.per_question.get(&q_id))
                    .is_some_and(|qd| qd.selected_option_ids.iter().any(|id| id == &opt_id));
                (in_flight, matched)
            };
            if in_flight {
                return Err(format!(
                    "{label} triggered unexpected submit on {surface}/{}",
                    meta.request_id
                ));
            }
            if !matched {
                return Err(format!(
                    "keyboard dispatch ({trigger}) did not select {label} ({q_id}/{opt_id}) on {surface}/{}",
                    meta.request_id
                ));
            }
            Ok(target)
        })
        .map_err(|e| format!("select option via keyboard: {e}"))?
}

fn toggle_custom_via_keyboard(
    window: AnyWindowHandle,
    app_entity: &Entity<DeskApp>,
    surface: &str,
    meta: &SessionQuestionMeta,
    question_index: usize,
    trigger_key: &str,
    cx: &mut AsyncApp,
) -> Result<FocusHandle, String> {
    let q = meta.questions.get(question_index).ok_or_else(|| {
        format!(
            "missing question_index {question_index} for {surface}/{}",
            meta.request_id
        )
    })?;
    let q_id = q.id.clone();
    let draft_key = meta.draft_key();
    let label = format!("question-custom-toggle-{question_index}");
    let trigger = trigger_key.to_string();

    window
        .update(cx, |_, win, cx| -> Result<FocusHandle, String> {
            win.refresh();
            win.draw(cx).clear();
            let target = {
                let app = app_entity.read(cx);
                let store = question_store(app, surface, cx)?;
                store
                    .custom_toggle_focus_handle(&draft_key, question_index)
                    .ok_or_else(|| {
                        format!(
                            "missing registered focus handle for {label} on {surface}/{}",
                            meta.request_id
                        )
                    })?
            };
            win.blur();
            focus_handle_via_tab(win, app_entity, &target, &label, cx)?;
            if !target.is_focused(win) {
                return Err(format!(
                    "{label} lost focus before {trigger} on {surface}/{}",
                    meta.request_id
                ));
            }
            win.dispatch_keystroke(keystroke(&trigger, false), cx);
            win.refresh();
            win.draw(cx).clear();

            let (in_flight, opened) = {
                let app = app_entity.read(cx);
                let store = question_store(app, surface, cx)?;
                let in_flight = store.is_in_flight(&meta.session_id, &meta.request_id);
                let opened = store
                    .draft_for(&draft_key)
                    .and_then(|d| d.per_question.get(&q_id))
                    .is_some_and(|qd| qd.custom_open);
                (in_flight, opened)
            };
            if in_flight {
                return Err(format!(
                    "{label} triggered unexpected submit on {surface}/{}",
                    meta.request_id
                ));
            }
            if !opened {
                return Err(format!(
                    "keyboard dispatch ({trigger}) did not open custom input for {label} ({q_id}) on {surface}/{}",
                    meta.request_id
                ));
            }
            Ok(target)
        })
        .map_err(|e| format!("toggle custom via keyboard: {e}"))?
}

#[derive(Clone, Copy)]
enum QuestionCardAction {
    Cancel,
    Submit,
}

fn activate_card_action_via_keyboard(
    window: AnyWindowHandle,
    app_entity: &Entity<DeskApp>,
    surface: &str,
    meta: &SessionQuestionMeta,
    action: QuestionCardAction,
    trigger_key: &str,
    cx: &mut AsyncApp,
) -> Result<FocusHandle, String> {
    let draft_key = meta.draft_key();
    let trigger = trigger_key.to_string();
    window
        .update(cx, |_, win, cx| -> Result<FocusHandle, String> {
            let label = match action {
                QuestionCardAction::Cancel => "question-cancel",
                QuestionCardAction::Submit => "question-submit",
            };
            win.refresh();
            win.draw(cx).clear();
            let target = {
                let app = app_entity.read(cx);
                let store = question_store(app, surface, cx)?;
                match action {
                    QuestionCardAction::Cancel => store.cancel_focus_handle(&draft_key),
                    QuestionCardAction::Submit => store.submit_focus_handle(&draft_key),
                }
                .ok_or_else(|| {
                    format!(
                        "missing registered focus handle for {label} on {surface}/{}",
                        meta.request_id
                    )
                })?
            };
            win.blur();
            focus_handle_via_tab(win, app_entity, &target, label, cx)?;
            if !target.is_focused(win) {
                return Err(format!(
                    "{label} lost focus before {trigger} on {surface}/{}",
                    meta.request_id
                ));
            }
            win.dispatch_keystroke(keystroke(&trigger, false), cx);
            win.refresh();
            win.draw(cx).clear();
            Ok(target)
        })
        .map_err(|e| format!("activate card action via keyboard: {e}"))?
}

fn focus_custom_input_via_tab_traversal(
    window: AnyWindowHandle,
    app_entity: &Entity<DeskApp>,
    surface: &str,
    draft_key: &SessionQuestionDraftKey,
    question_id: &str,
    cx: &mut AsyncApp,
) -> Result<(), String> {
    window
        .update(cx, |_, win, cx| -> Result<(), String> {
            win.refresh();
            win.draw(cx).clear();
            let target_handle = {
                let app = app_entity.read(cx);
                let store = question_store(app, surface, cx)?;
                store
                    .custom_input_focus_handle(draft_key, question_id)
                    .cloned()
                    .ok_or_else(|| {
                        format!(
                            "missing registered custom input focus handle for {surface}/{}/{question_id}",
                            draft_key.request_id
                        )
                    })?
            };
            win.blur();
            let label = format!(
                "custom input for {surface}/{}/{question_id}",
                draft_key.request_id
            );
            focus_handle_via_tab(win, app_entity, &target_handle, &label, cx)
        })
        .map_err(|e| format!("focus custom input via tab traversal: {e}"))?
}

fn find_inbox_question_meta(
    app_entity: &Entity<DeskApp>,
    request_id: &str,
    cx: &mut AsyncApp,
) -> Result<Option<SessionQuestionMeta>, String> {
    app_entity
        .read_with(cx, |app, cx| {
            let pane = app.inbox_pane.read(cx);
            pane.question_metas
                .values()
                .find(|m| m.request_id == request_id)
                .cloned()
        })
        .map_err(|e| format!("read inbox question meta: {e}"))
}

fn find_thread_question_meta(
    app_entity: &Entity<DeskApp>,
    request_id: &str,
    cx: &mut AsyncApp,
) -> Result<Option<SessionQuestionMeta>, String> {
    app_entity
        .read_with(cx, |app, _| {
            app.thread_pending_questions
                .iter()
                .find(|m| m.request_id == request_id)
                .cloned()
        })
        .map_err(|e| format!("read thread question meta: {e}"))
}

fn read_reply_log(logs_dir: &Path, filename: &str) -> Result<Vec<Value>, String> {
    let path = logs_dir.join(filename);
    let raw = fs::read_to_string(&path)
        .map_err(|e| format!("read provider reply log {}: {e}", path.display()))?;
    let parsed: Value = serde_json::from_str(&raw)
        .map_err(|e| format!("parse provider reply log {}: {e}", path.display()))?;
    parsed
        .as_array()
        .cloned()
        .ok_or_else(|| format!("reply log {} is not a JSON array: {parsed}", path.display()))
}

fn keystroke(key: &str, platform: bool) -> Keystroke {
    Keystroke {
        modifiers: Modifiers {
            platform,
            ..Modifiers::default()
        },
        key: key.to_string(),
        key_char: None,
    }
}

struct FailedDirectEntrySnapshot {
    still_in_thread: bool,
    still_in_inbox: bool,
    preserved_text: Option<String>,
    thread_inline_error: Option<String>,
    inbox_inline_error: Option<String>,
    thread_pane_error: Option<String>,
    inbox_pane_error: Option<String>,
    thread_status_notice: Option<String>,
    inbox_status_notice: Option<String>,
}

fn verify_failed_direct_entry_status(
    surface_label: &str,
    message: &str,
    conflict_message: &str,
    bad_token: &str,
) -> Result<(), String> {
    let trimmed = message.trim();
    if trimmed.is_empty() {
        return Err(format!("{surface_label}: empty error status on 401 retry"));
    }
    if !trimmed
        .chars()
        .any(|ch| ('\u{AC00}'..='\u{D7A3}').contains(&ch))
    {
        return Err(format!(
            "{surface_label}: error status must be user-facing Korean text, got {message:?}"
        ));
    }
    let has_failure_context = [
        "실패",
        "인증",
        "권한",
        "만료",
        "거부",
        "저장",
        "오류",
        "처리하지 못",
        "전송하지 못",
        "유효하지",
    ]
    .iter()
    .any(|cue| trimmed.contains(cue));
    let has_user_guidance = [
        "초안",
        "유지",
        "다시",
        "확인",
        "연결",
        "로그인",
        "재설정",
    ]
    .iter()
    .any(|cue| trimmed.contains(cue));
    if !has_failure_context || !has_user_guidance {
        return Err(format!(
            "{surface_label}: error status is not helpful enough for failed direct entry: {message:?}"
        ));
    }
    let lower = trimmed.to_ascii_lowercase();
    if trimmed == conflict_message.trim()
        || [
            "이미 다른 응답",
            "이미 처리",
            "충돌",
            "request_already_settled",
            "already settled",
        ]
        .iter()
        .any(|marker| lower.contains(marker))
    {
        return Err(format!(
            "{surface_label}: failed direct entry status must be distinct from conflict ({conflict_message:?}), got {message:?}"
        ));
    }
    if trimmed.contains('{')
        || trimmed.contains('}')
        || trimmed.contains('"')
        || trimmed.contains(HOST_TOKEN)
        || trimmed.contains(bad_token)
        || [
            "http error",
            "unauthorized",
            "bearer",
            "authorization",
            "token",
        ]
        .iter()
        .any(|leak| lower.contains(leak))
    {
        return Err(format!(
            "{surface_label}: error status must not expose raw server JSON or token details, got {message:?}"
        ));
    }
    Ok(())
}

fn text_keystroke(ch: char) -> Keystroke {
    let s = ch.to_string();
    Keystroke {
        modifiers: Modifiers::default(),
        key: s.clone(),
        key_char: Some(s),
    }
}

#[path = "support/mcp_install_names.rs"]
mod mcp_install_names;

async fn run_journey(
    cx: &mut AsyncApp,
    window: AnyWindowHandle,
    app_entity: &Entity<DeskApp>,
    backend: &Arc<BackendController>,
    ui_tx: &async_channel::Sender<BackendMsg>,
    base_url: &str,
    project_id: &str,
    workspace_dir: &Path,
    logs_dir: &Path,
) -> Result<(), String> {
    let sid_other = create_supervised_session(base_url, project_id, workspace_dir, "미접촉 대조 세션")?;
    let sid_keep = create_supervised_session(base_url, project_id, workspace_dir, "유지 선택 세션")?;

    wait_for(cx, "initial sessions loaded in DeskApp", WAIT_TIMEOUT, |cx| {
        app_entity
            .read_with(cx, |app, _| {
                app.sessions_meta.contains_key(&sid_keep)
                    && app.sessions_meta.contains_key(&sid_other)
            })
            .map_err(|e| e.to_string())
    })
    .await?;

    mcp_install_names::verify(cx, window, app_entity, ui_tx, base_url).await?;

    send_session_message(base_url, &sid_keep, "SCENARIO:KEEP 설정 변경 확인")?;
    ui_tx
        .try_send(BackendMsg::SelectSession(sid_keep.clone()))
        .map_err(|e| e.to_string())?;

    wait_for_question_sync(
        cx,
        app_entity,
        base_url,
        &QuestionSyncExpectation {
            sid: &sid_keep,
            request_id: "req-q-keep-1",
            cleared_request_id: None,
            label: "keep question synced to both InboxPane and ThreadPane",
        },
    )
    .await?;

    draw_window(window, cx)?;

    let keep_meta = find_inbox_question_meta(app_entity, "req-q-keep-1", cx)?
        .ok_or_else(|| "missing req-q-keep-1 in inbox_pane".to_string())?;
    if keep_meta.questions.len() != 1 || keep_meta.questions[0].allow_free_text {
        return Err(format!("unexpected keep question schema: {keep_meta:?}"));
    }

    let (st_cross, cross_resp) = http_json(
        base_url,
        "POST",
        &format!("/api/sessions/{sid_other}/respond"),
        HOST_TOKEN,
        Some(&json!({
            "requestId": "req-q-keep-1",
            "response": {
                "kind": "answer",
                "answers": { "q0": ["q0_o0"] }
            }
        })),
    );
    if st_cross != 404 || cross_resp["error"]["code"] != "request_not_found" {
        return Err(format!(
            "cross-session respond must fail closed: {st_cross} {cross_resp}"
        ));
    }

    let (st_missing, missing_resp) = http_json(
        base_url,
        "POST",
        &format!("/api/sessions/{sid_other}/respond"),
        HOST_TOKEN,
        Some(&json!({
            "requestId": "req-q-does-not-exist",
            "response": {
                "kind": "answer",
                "answers": { "q0": ["q0_o0"] }
            }
        })),
    );
    if st_missing != 404 || missing_resp["error"]["code"] != "request_not_found" {
        return Err(format!(
            "missing request respond must fail closed: {st_missing} {missing_resp}"
        ));
    }

    ui_tx
        .try_send(BackendMsg::NavigateConfirm)
        .map_err(|e| e.to_string())?;
    wait_for(cx, "Confirm mode active", WAIT_TIMEOUT, |cx| {
        app_entity
            .read_with(cx, |app, _| app.center_mode == CenterMode::Confirm)
            .map_err(|e| e.to_string())
    })
    .await?;

    app_entity
        .update(cx, |app, cx| {
            app.inbox_pane.update(cx, |pane, cx| {
                pane.selected_item_id = Some(keep_meta.inbox_id.clone());
                cx.notify();
            });
        })
        .map_err(|e| e.to_string())?;

    verify_question_card_rendered(
        window,
        app_entity,
        &QuestionCardRenderCheck {
            surface: "inbox-detail",
            meta: &keep_meta,
            custom_open_qid: None,
            expect_error: false,
            bounds_target_id: None,
        },
        cx,
    )?;

    let _ = activate_card_action_via_keyboard(
        window,
        app_entity,
        "inbox-detail",
        &keep_meta,
        QuestionCardAction::Submit,
        "enter",
        cx,
    )?;

    app_entity
        .update(cx, |app, cx| -> Result<(), String> {
            app.inbox_pane.update(cx, |pane, cx| {
                let key = keep_meta.draft_key();
                let q0 = &keep_meta.questions[0];

                if pane
                    .question_drafts
                    .is_in_flight(&keep_meta.session_id, &keep_meta.request_id)
                {
                    return Err("empty selection must not mark in_flight".to_string());
                }
                if pane
                    .question_drafts
                    .inline_error(&keep_meta.session_id, &keep_meta.request_id)
                    .is_none()
                {
                    return Err("empty selection must record inline error".to_string());
                }

                pane.question_drafts.toggle_custom(&key, q0);
                pane.question_drafts
                    .set_custom_text(&key, q0, "허용되지 않은 입력".to_string());
                if pane.question_drafts.draft_for(&key).is_some() {
                    return Err("disallowed custom input must be ignored".to_string());
                }

                pane.question_drafts.toggle_option(&key, q0, "유지");
                if pane.question_drafts.draft_for(&key).is_some() {
                    return Err("unregistered option label must be ignored".to_string());
                }
                cx.notify();
                Ok(())
            })
        })
        .map_err(|e| e.to_string())??;

    let keep_opt0_handle = select_option_via_keyboard(
        window,
        app_entity,
        "inbox-detail",
        &keep_meta,
        0,
        0,
        "space",
        cx,
    )?;

    window
        .update(cx, |_, win, cx| -> Result<(), String> {
            if !keep_opt0_handle.is_focused(win) {
                return Err("question-opt-0-0 not focused before arrow cycling".to_string());
            }
            win.dispatch_keystroke(keystroke("down", false), cx);
            win.refresh();
            win.draw(cx).clear();
            let after_down = app_entity
                .read(cx)
                .inbox_pane
                .read(cx)
                .question_drafts
                .draft_for(&keep_meta.draft_key())
                .and_then(|d| d.per_question.get("q0"))
                .map(|q| q.selected_option_ids.clone())
                .unwrap_or_default();
            if after_down != vec!["q0_o1".to_string()] {
                return Err(format!(
                    "down arrow keystroke must select q0_o1, got {after_down:?}"
                ));
            }
            if win.focused(cx).is_none() {
                return Err("focus lost after down arrow keystroke".to_string());
            }
            win.dispatch_keystroke(keystroke("up", false), cx);
            win.refresh();
            win.draw(cx).clear();
            let after_up = app_entity
                .read(cx)
                .inbox_pane
                .read(cx)
                .question_drafts
                .draft_for(&keep_meta.draft_key())
                .and_then(|d| d.per_question.get("q0"))
                .map(|q| q.selected_option_ids.clone())
                .unwrap_or_default();
            if after_up != vec!["q0_o0".to_string()] {
                return Err(format!(
                    "up arrow keystroke must return to q0_o0, got {after_up:?}"
                ));
            }
            Ok(())
        })
        .map_err(|e| format!("arrow cycle keep options: {e}"))??;

    verify_question_card_rendered(
        window,
        app_entity,
        &QuestionCardRenderCheck {
            surface: "inbox-detail",
            meta: &keep_meta,
            custom_open_qid: None,
            expect_error: false,
            bounds_target_id: None,
        },
        cx,
    )?;

    let _ = activate_card_action_via_keyboard(
        window,
        app_entity,
        "inbox-detail",
        &keep_meta,
        QuestionCardAction::Submit,
        "enter",
        cx,
    )?;

    app_entity
        .update(cx, |app, cx| -> Result<(), String> {
            app.inbox_pane.update(cx, |pane, _| {
                let in_flight = pane
                    .question_drafts
                    .is_in_flight(&keep_meta.session_id, &keep_meta.request_id);
                let still_open = pane
                    .question_metas
                    .values()
                    .any(|m| m.request_id == "req-q-keep-1");
                if !in_flight && still_open {
                    return Err("question-submit did not dispatch keep response".to_string());
                }
                if in_flight
                    && pane
                        .question_drafts
                        .begin_submit(&keep_meta, None, None, false)
                        .is_ok()
                {
                    return Err("duplicate submit while in-flight must be blocked".to_string());
                }
                Ok(())
            })
        })
        .map_err(|e| e.to_string())??;

    wait_for(
        cx,
        "keep question cleared from both InboxPane and ThreadPane",
        WAIT_TIMEOUT,
        |cx| {
            let in_inbox = find_inbox_question_meta(app_entity, "req-q-keep-1", cx)?.is_some();
            let in_thread = find_thread_question_meta(app_entity, "req-q-keep-1", cx)?.is_some();
            Ok(!in_inbox && !in_thread)
        },
    )
    .await?;

    let keep_notice = app_entity
        .read_with(cx, |app, cx| app.inbox_pane.read(cx).status_notice.clone())
        .map_err(|e| e.to_string())?;
    let keep_notice_text = keep_notice.as_deref().unwrap_or("");
    if !keep_notice_text.contains("저장되었습니다") {
        return Err(format!("unexpected keep status notice: {keep_notice:?}"));
    }

    let keep_snap = wait_turn_completed(cx, base_url, &sid_keep).await?;
    let keep_turns = keep_snap["turns"]
        .as_array()
        .ok_or_else(|| format!("missing turns on {sid_keep}"))?;
    if keep_turns.len() != 1 || keep_turns[0]["status"] != "completed" {
        return Err(format!("unexpected keep turns: {keep_turns:?}"));
    }

    let keep_log = read_reply_log(logs_dir, "reply_keep.json")?;
    if keep_log.len() != 1
        || keep_log[0]["request_id"] != "req-q-keep-1"
        || keep_log[0]["behavior"] != "allow"
        || keep_log[0]["updatedInput"]["answers"]["기존 설정을 유지할까요?"] != "유지"
    {
        return Err(format!("unexpected keep provider reply log: {keep_log:?}"));
    }

    let sid_two = create_supervised_session(base_url, project_id, workspace_dir, "변경 및 2문항 세션")?;
    wait_for(cx, "sid_two loaded in DeskApp", WAIT_TIMEOUT, |cx| {
        app_entity
            .read_with(cx, |app, _| app.sessions_meta.contains_key(&sid_two))
            .map_err(|e| e.to_string())
    })
    .await?;

    send_session_message(base_url, &sid_two, "SCENARIO:TWO_QUESTIONS 연속 질문")?;
    ui_tx
        .try_send(BackendMsg::SelectSession(sid_two.clone()))
        .map_err(|e| e.to_string())?;

    wait_for_question_sync(
        cx,
        app_entity,
        base_url,
        &QuestionSyncExpectation {
            sid: &sid_two,
            request_id: "req-q-change-1",
            cleared_request_id: None,
            label: "first question of two-question session synced to ThreadPane and InboxPane",
        },
    )
    .await?;
    wait_for_thread_surface(cx, window, app_entity, &sid_two, "req-q-change-1").await?;

    let change_meta = find_thread_question_meta(app_entity, "req-q-change-1", cx)?
        .ok_or_else(|| "missing req-q-change-1 in thread_pane".to_string())?;
    verify_question_card_rendered(
        window,
        app_entity,
        &QuestionCardRenderCheck {
            surface: "thread",
            meta: &change_meta,
            custom_open_qid: None,
            expect_error: false,
            bounds_target_id: None,
        },
        cx,
    )?;

    app_entity
        .read_with(cx, |app, _| -> Result<(), String> {
            let transcript_item = app
                .thread_transcript_user_questions
                .iter()
                .find(|t| t.id == change_meta.item_id);
            if let Some(t) = transcript_item
                && t.status != ItemStatus::InProgress
            {
                return Err(format!(
                    "expected InProgress transcript item, got {:?}",
                    t.status
                ));
            }
            Ok(())
        })
        .map_err(|e| e.to_string())??;

    let _ = select_option_via_keyboard(
        window,
        app_entity,
        "thread",
        &change_meta,
        0,
        1,
        "enter",
        cx,
    )?;
    let _ = activate_card_action_via_keyboard(
        window,
        app_entity,
        "thread",
        &change_meta,
        QuestionCardAction::Submit,
        "enter",
        cx,
    )?;
    let change_dispatched = app_entity
        .read_with(cx, |app, _| {
            app.thread_question_drafts
                .is_in_flight(&change_meta.session_id, &change_meta.request_id)
                || !app
                    .thread_pending_questions
                    .iter()
                    .any(|m| m.request_id == "req-q-change-1")
        })
        .map_err(|e| e.to_string())?;
    if !change_dispatched {
        return Err("question-submit did not dispatch req-q-change-1".to_string());
    }

    wait_for_question_sync(
        cx,
        app_entity,
        base_url,
        &QuestionSyncExpectation {
            sid: &sid_two,
            request_id: "req-q-second-2",
            cleared_request_id: Some("req-q-change-1"),
            label: "req-q-change-1 cleared and req-q-second-2 surfaced in both panes",
        },
    )
    .await?;
    wait_for_thread_surface(cx, window, app_entity, &sid_two, "req-q-second-2").await?;

    let second_meta = find_thread_question_meta(app_entity, "req-q-second-2", cx)?
        .ok_or_else(|| "missing req-q-second-2 in thread_pane".to_string())?;
    verify_question_card_rendered(
        window,
        app_entity,
        &QuestionCardRenderCheck {
            surface: "thread",
            meta: &second_meta,
            custom_open_qid: None,
            expect_error: false,
            bounds_target_id: None,
        },
        cx,
    )?;
    let _ = select_option_via_keyboard(
        window,
        app_entity,
        "thread",
        &second_meta,
        0,
        0,
        "space",
        cx,
    )?;
    let _ = activate_card_action_via_keyboard(
        window,
        app_entity,
        "thread",
        &second_meta,
        QuestionCardAction::Submit,
        "space",
        cx,
    )?;
    let second_dispatched = app_entity
        .read_with(cx, |app, _| {
            app.thread_question_drafts
                .is_in_flight(&second_meta.session_id, &second_meta.request_id)
                || !app
                    .thread_pending_questions
                    .iter()
                    .any(|m| m.request_id == "req-q-second-2")
        })
        .map_err(|e| e.to_string())?;
    if !second_dispatched {
        return Err("question-submit did not dispatch req-q-second-2".to_string());
    }

    wait_for(
        cx,
        "req-q-second-2 cleared from both panes",
        WAIT_TIMEOUT,
        |cx| {
            let in_inbox = find_inbox_question_meta(app_entity, "req-q-second-2", cx)?.is_some();
            let in_thread = find_thread_question_meta(app_entity, "req-q-second-2", cx)?.is_some();
            Ok(!in_inbox && !in_thread)
        },
    )
    .await?;

    let two_snap = wait_turn_completed(cx, base_url, &sid_two).await?;
    let two_turns = two_snap["turns"]
        .as_array()
        .ok_or_else(|| format!("missing turns on {sid_two}"))?;
    if two_turns.len() != 1 || two_turns[0]["status"] != "completed" {
        return Err(format!("unexpected two-question turns: {two_turns:?}"));
    }
    let two_log = read_reply_log(logs_dir, "reply_two.json")?;
    if two_log.len() != 2
        || two_log[0]["request_id"] != "req-q-change-1"
        || two_log[0]["behavior"] != "allow"
        || two_log[0]["updatedInput"]["answers"]["기존 설정을 유지할까요?"] != "변경"
        || two_log[1]["request_id"] != "req-q-second-2"
        || two_log[1]["behavior"] != "allow"
        || two_log[1]["updatedInput"]["answers"]["재시작을 진행할까요?"] != "지금 재시작"
    {
        return Err(format!("unexpected two-question provider reply log: {two_log:?}"));
    }

    let sid_custom =
        create_supervised_session(base_url, project_id, workspace_dir, "직접 답변 재시도 세션")?;
    wait_for(cx, "sid_custom loaded in DeskApp", WAIT_TIMEOUT, |cx| {
        app_entity
            .read_with(cx, |app, _| app.sessions_meta.contains_key(&sid_custom))
            .map_err(|e| e.to_string())
    })
    .await?;

    send_session_message(base_url, &sid_custom, "SCENARIO:CUSTOM_RETRY 직접 입력")?;
    ui_tx
        .try_send(BackendMsg::SelectSession(sid_custom.clone()))
        .map_err(|e| e.to_string())?;

    wait_for_question_sync(
        cx,
        app_entity,
        base_url,
        &QuestionSyncExpectation {
            sid: &sid_custom,
            request_id: "req-q-custom-1",
            cleared_request_id: None,
            label: "req-q-custom-1 synced to both panes",
        },
    )
    .await?;
    wait_for_thread_surface(cx, window, app_entity, &sid_custom, "req-q-custom-1").await?;

    let (st_bad_free, bad_free_resp) = http_json(
        base_url,
        "POST",
        &format!("/api/sessions/{sid_custom}/respond"),
        HOST_TOKEN,
        Some(&json!({
            "requestId": "req-q-custom-1",
            "response": {
                "kind": "answer",
                "answers": {
                    "q0": ["임의 텍스트"],
                    "q1": ["q1_o0"]
                }
            }
        })),
    );
    if st_bad_free != 400 || bad_free_resp["error"]["code"] != "invalid_question_answer" {
        return Err(format!(
            "disallowed free text on q0 must fail with 400: {st_bad_free} {bad_free_resp}"
        ));
    }

    let custom_meta = find_thread_question_meta(app_entity, "req-q-custom-1", cx)?
        .ok_or_else(|| "missing req-q-custom-1 in thread_pane".to_string())?;
    if custom_meta.questions.len() != 2
        || custom_meta.questions[0].allow_free_text
        || !custom_meta.questions[1].allow_free_text
    {
        return Err(format!(
            "unexpected custom question allow_free_text schema: {custom_meta:?}"
        ));
    }
    let custom_key = custom_meta.draft_key();

    let _ = toggle_custom_via_keyboard(
        window,
        app_entity,
        "thread",
        &custom_meta,
        1,
        "space",
        cx,
    )?;
    let _ = select_option_via_keyboard(
        window,
        app_entity,
        "thread",
        &custom_meta,
        0,
        0,
        "space",
        cx,
    )?;
    let _ = activate_card_action_via_keyboard(
        window,
        app_entity,
        "thread",
        &custom_meta,
        QuestionCardAction::Submit,
        "enter",
        cx,
    )?;

    app_entity
        .read_with(cx, |app, _| -> Result<(), String> {
            if app
                .thread_question_drafts
                .is_in_flight(&custom_meta.session_id, &custom_meta.request_id)
            {
                return Err("empty custom input must not submit".to_string());
            }
            if app
                .thread_question_drafts
                .inline_error(&custom_meta.session_id, &custom_meta.request_id)
                .is_none()
            {
                return Err("empty custom input must record inline error".to_string());
            }
            Ok(())
        })
        .map_err(|e| e.to_string())??;

    let custom_input_selector = element_id_name(session_question_custom_input_id(
        "thread",
        &custom_meta.request_id,
        "q1",
    ));
    let custom_input_bounds = verify_question_card_rendered(
        window,
        app_entity,
        &QuestionCardRenderCheck {
            surface: "thread",
            meta: &custom_meta,
            custom_open_qid: Some("q1"),
            expect_error: true,
            bounds_target_id: Some(&custom_input_selector),
        },
        cx,
    )?;
    #[cfg(feature = "gallery-observe")]
    if custom_input_bounds.is_none() {
        return Err(format!(
            "missing rendered bounds for {custom_input_selector}"
        ));
    }
    #[cfg(not(feature = "gallery-observe"))]
    let _ = custom_input_bounds;

    let line_one = "포트만 8080 유지";
    let line_two = "로그 레벨은 유지";
    let expected_custom = format!("{line_one}\n{line_two}");

    if let Err(err) = focus_custom_input_via_tab_traversal(
        window,
        app_entity,
        "thread",
        &custom_key,
        "q1",
        cx,
    ) {
        let diag = format_surface_diag(window, app_entity, &sid_custom, "req-q-custom-1", cx)
            .unwrap_or_else(|e| format!("diag_err={e}"));
        return Err(format!("{err}: {diag}"));
    }

    window
        .update(cx, |_, win, cx| {
            for ch in line_one.chars() {
                win.dispatch_keystroke(text_keystroke(ch), cx);
            }
            win.draw(cx).clear();
            win.dispatch_keystroke(keystroke("enter", false), cx);
            win.draw(cx).clear();
            for ch in line_two.chars() {
                win.dispatch_keystroke(text_keystroke(ch), cx);
            }
            win.draw(cx).clear();
        })
        .map_err(|e| format!("type multiline custom answer: {e}"))?;

    let drafted_custom = app_entity
        .read_with(cx, |app, _| {
            app.thread_question_drafts
                .draft_for(&custom_key)
                .and_then(|d| d.per_question.get("q1"))
                .map(|q| q.custom_text.clone())
        })
        .map_err(|e| e.to_string())?;
    if drafted_custom.as_deref() != Some(expected_custom.as_str()) {
        return Err(format!(
            "multiline custom draft mismatch: expected {expected_custom:?}, got {drafted_custom:?}"
        ));
    }

    let valid_client = backend
        .client_slot
        .lock()
        .expect("client_slot")
        .clone()
        .ok_or_else(|| "missing connected DeskClient".to_string())?;
    let bad_client = DeskClient::new(
        DeskConfig::new(base_url, BAD_RETRY_TOKEN).map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())?;
    *backend.client_slot.lock().expect("client_slot") = Some(bad_client);

    window
        .update(cx, |_, win, cx| {
            win.dispatch_keystroke(keystroke("enter", true), cx);
            win.draw(cx).clear();
        })
        .map_err(|e| format!("dispatch failing Cmd+Enter submit: {e}"))?;

    wait_for(
        cx,
        "failed respond returns inline error while preserving multiline draft",
        WAIT_TIMEOUT,
        |cx| {
            app_entity
                .read_with(cx, |app, _| {
                    !app.thread_question_drafts
                        .is_in_flight(&sid_custom, "req-q-custom-1")
                        && app
                            .thread_question_drafts
                            .inline_error(&sid_custom, "req-q-custom-1")
                            .is_some()
                })
                .map_err(|e| e.to_string())
        },
    )
    .await?;

    let failed_snapshot = app_entity
        .read_with(cx, |app, cx| {
            let inbox = app.inbox_pane.read(cx);
            let thread = app.thread_pane.read(cx);
            FailedDirectEntrySnapshot {
                still_in_thread: app
                    .thread_pending_questions
                    .iter()
                    .any(|m| m.request_id == "req-q-custom-1"),
                still_in_inbox: inbox
                    .question_metas
                    .values()
                    .any(|m| m.request_id == "req-q-custom-1"),
                preserved_text: app
                    .thread_question_drafts
                    .draft_for(&custom_key)
                    .and_then(|d| d.per_question.get("q1"))
                    .map(|q| q.custom_text.clone()),
                thread_inline_error: app
                    .thread_question_drafts
                    .inline_error(&sid_custom, "req-q-custom-1")
                    .map(str::to_owned),
                inbox_inline_error: inbox
                    .question_drafts
                    .inline_error(&sid_custom, "req-q-custom-1")
                    .map(str::to_owned),
                thread_pane_error: thread.error_message.clone(),
                inbox_pane_error: inbox.error_message.clone(),
                thread_status_notice: app.thread_question_drafts.status_notice.clone(),
                inbox_status_notice: inbox.status_notice.clone(),
            }
        })
        .map_err(|e| e.to_string())?;
    if !failed_snapshot.still_in_thread
        || !failed_snapshot.still_in_inbox
        || failed_snapshot.preserved_text.as_deref() != Some(expected_custom.as_str())
    {
        return Err(format!(
            "error must preserve card and multiline draft: thread={} inbox={} text={:?}",
            failed_snapshot.still_in_thread,
            failed_snapshot.still_in_inbox,
            failed_snapshot.preserved_text
        ));
    }
    if failed_snapshot.thread_status_notice.is_some()
        || failed_snapshot.inbox_status_notice.is_some()
    {
        return Err(format!(
            "failed direct entry must not report saved status notice: thread={:?} inbox={:?}",
            failed_snapshot.thread_status_notice, failed_snapshot.inbox_status_notice
        ));
    }
    let conflict_reference =
        SessionQuestionRespondError::from_desk_error(&DeskError::HttpStatus {
            status: 409,
            message: r#"{"error":{"code":"request_already_settled","message":"already settled"}}"#
                .to_string(),
        });
    let auth_retry_error = failed_snapshot
        .thread_inline_error
        .ok_or_else(|| "missing thread inline error after 401 submit".to_string())?;
    verify_failed_direct_entry_status(
        "thread_inline_error",
        &auth_retry_error,
        &conflict_reference.message,
        BAD_RETRY_TOKEN,
    )?;
    for (surface_label, maybe_error) in [
        (
            "inbox_inline_error",
            failed_snapshot.inbox_inline_error.as_deref(),
        ),
        (
            "thread_pane.error_message",
            failed_snapshot.thread_pane_error.as_deref(),
        ),
        (
            "inbox_pane.error_message",
            failed_snapshot.inbox_pane_error.as_deref(),
        ),
    ] {
        if let Some(err_msg) = maybe_error {
            verify_failed_direct_entry_status(
                surface_label,
                err_msg,
                &conflict_reference.message,
                BAD_RETRY_TOKEN,
            )?;
        }
    }

    *backend.client_slot.lock().expect("client_slot") = Some(valid_client);
    let retry_input_bounds = verify_question_card_rendered(
        window,
        app_entity,
        &QuestionCardRenderCheck {
            surface: "thread",
            meta: &custom_meta,
            custom_open_qid: Some("q1"),
            expect_error: true,
            bounds_target_id: Some(&custom_input_selector),
        },
        cx,
    )?;
    #[cfg(feature = "gallery-observe")]
    if retry_input_bounds.is_none() {
        return Err(format!(
            "missing rendered bounds for retry {custom_input_selector}"
        ));
    }
    #[cfg(not(feature = "gallery-observe"))]
    let _ = retry_input_bounds;
    if let Err(err) = focus_custom_input_via_tab_traversal(
        window,
        app_entity,
        "thread",
        &custom_key,
        "q1",
        cx,
    ) {
        let diag = format_surface_diag(window, app_entity, &sid_custom, "req-q-custom-1", cx)
            .unwrap_or_else(|e| format!("diag_err={e}"));
        return Err(format!("retry {err}: {diag}"));
    }

    let retried_submit = window
        .update(cx, |_, win, cx| -> bool {
            win.dispatch_keystroke(keystroke("enter", true), cx);
            win.draw(cx).clear();
            let app = app_entity.read(cx);
            app.thread_question_drafts
                .is_in_flight(&sid_custom, "req-q-custom-1")
                || !app
                    .thread_pending_questions
                    .iter()
                    .any(|m| m.request_id == "req-q-custom-1")
        })
        .map_err(|e| format!("dispatch retry Cmd+Enter submit: {e}"))?;
    if !retried_submit {
        let diag = format_surface_diag(window, app_entity, &sid_custom, "req-q-custom-1", cx)?;
        return Err(format!(
            "failed to trigger retry Cmd+Enter on SessionQuestionTextInput: {diag}"
        ));
    }

    wait_for(
        cx,
        "retried custom answer cleared from both panes",
        WAIT_TIMEOUT,
        |cx| {
            let in_inbox = find_inbox_question_meta(app_entity, "req-q-custom-1", cx)?.is_some();
            let in_thread = find_thread_question_meta(app_entity, "req-q-custom-1", cx)?.is_some();
            Ok(!in_inbox && !in_thread)
        },
    )
    .await?;

    let custom_snap = wait_turn_completed(cx, base_url, &sid_custom).await?;
    let custom_turns = custom_snap["turns"]
        .as_array()
        .ok_or_else(|| format!("missing turns on {sid_custom}"))?;
    if custom_turns.len() != 1 || custom_turns[0]["status"] != "completed" {
        return Err(format!("unexpected custom turns: {custom_turns:?}"));
    }

    let custom_log = read_reply_log(logs_dir, "reply_custom.json")?;
    if custom_log.len() != 1
        || custom_log[0]["request_id"] != "req-q-custom-1"
        || custom_log[0]["behavior"] != "allow"
        || custom_log[0]["updatedInput"]["answers"]["기존 설정을 유지할까요?"] != "유지"
        || custom_log[0]["updatedInput"]["answers"]["추가 요청을 적어주세요"] != expected_custom
    {
        return Err(format!(
            "unexpected custom provider reply log: {custom_log:?}"
        ));
    }

    let exact_custom_payload = json!({
        "requestId": "req-q-custom-1",
        "response": {
            "kind": "answer",
            "answers": BTreeMap::from([
                ("q0", vec!["q0_o0"]),
                ("q1", vec![expected_custom.as_str()]),
            ])
        }
    });
    let (st_replay, replay_resp) = http_json(
        base_url,
        "POST",
        &format!("/api/sessions/{sid_custom}/respond"),
        HOST_TOKEN,
        Some(&exact_custom_payload),
    );
    if st_replay != 200
        || replay_resp["idempotentReplay"] != true
        || replay_resp["settledInboxCount"] != 0
    {
        return Err(format!(
            "idempotent replay mismatch: {st_replay} {replay_resp}"
        ));
    }

    let (st_conflict, conflict_resp) = http_json(
        base_url,
        "POST",
        &format!("/api/sessions/{sid_custom}/respond"),
        HOST_TOKEN,
        Some(&json!({
            "requestId": "req-q-custom-1",
            "response": {
                "kind": "answer",
                "answers": {
                    "q0": ["q0_o1"],
                    "q1": ["q1_o0"]
                }
            }
        })),
    );
    if st_conflict != 409 || conflict_resp["error"]["code"] != "request_already_settled" {
        return Err(format!(
            "conflicting answer must return 409: {st_conflict} {conflict_resp}"
        ));
    }
    let real_conflict_error =
        SessionQuestionRespondError::from_desk_error(&DeskError::HttpStatus {
            status: st_conflict,
            message: conflict_resp.to_string(),
        });
    if auth_retry_error.trim() == real_conflict_error.message.trim() {
        return Err(format!(
            "401 failed direct entry status must differ from real-server 409 conflict status: {auth_retry_error:?}"
        ));
    }

    let sid_cancel = create_supervised_session(base_url, project_id, workspace_dir, "취소 확인 세션")?;
    wait_for(cx, "sid_cancel loaded in DeskApp", WAIT_TIMEOUT, |cx| {
        app_entity
            .read_with(cx, |app, _| app.sessions_meta.contains_key(&sid_cancel))
            .map_err(|e| e.to_string())
    })
    .await?;

    send_session_message(base_url, &sid_cancel, "SCENARIO:CANCEL 취소 흐름")?;
    ui_tx
        .try_send(BackendMsg::SelectSession(sid_cancel.clone()))
        .map_err(|e| e.to_string())?;

    wait_for_question_sync(
        cx,
        app_entity,
        base_url,
        &QuestionSyncExpectation {
            sid: &sid_cancel,
            request_id: "req-q-cancel-1",
            cleared_request_id: None,
            label: "req-q-cancel-1 synced to both panes",
        },
    )
    .await?;

    ui_tx
        .try_send(BackendMsg::NavigateConfirm)
        .map_err(|e| e.to_string())?;
    wait_for(cx, "Confirm mode active for cancel", WAIT_TIMEOUT, |cx| {
        app_entity
            .read_with(cx, |app, _| app.center_mode == CenterMode::Confirm)
            .map_err(|e| e.to_string())
    })
    .await?;

    let cancel_meta = find_inbox_question_meta(app_entity, "req-q-cancel-1", cx)?
        .ok_or_else(|| "missing req-q-cancel-1 in inbox_pane".to_string())?;
    if cancel_meta.questions.len() != 1 || !cancel_meta.questions[0].allow_free_text {
        return Err(format!(
            "unexpected cancel question allow_free_text schema: {cancel_meta:?}"
        ));
    }

    app_entity
        .update(cx, |app, cx| {
            app.inbox_pane.update(cx, |pane, cx| {
                pane.selected_item_id = Some(cancel_meta.inbox_id.clone());
                cx.notify();
            });
        })
        .map_err(|e| e.to_string())?;

    verify_question_card_rendered(
        window,
        app_entity,
        &QuestionCardRenderCheck {
            surface: "inbox-detail",
            meta: &cancel_meta,
            custom_open_qid: None,
            expect_error: false,
            bounds_target_id: None,
        },
        cx,
    )?;

    app_entity
        .update(cx, |app, cx| -> Result<(), String> {
            app.inbox_pane.update(cx, |pane, cx| {
                if pane
                    .question_drafts
                    .begin_cancel(&cancel_meta, None, None, true)
                    .is_ok()
                {
                    return Err("gate_blocked cancel must be rejected".to_string());
                }
                cx.notify();
                Ok(())
            })
        })
        .map_err(|e| e.to_string())??;

    let _ = activate_card_action_via_keyboard(
        window,
        app_entity,
        "inbox-detail",
        &cancel_meta,
        QuestionCardAction::Cancel,
        "enter",
        cx,
    )?;

    let cancel_dispatched = app_entity
        .read_with(cx, |app, cx| {
            let pane = app.inbox_pane.read(cx);
            pane.question_drafts
                .is_in_flight(&cancel_meta.session_id, &cancel_meta.request_id)
                || !pane
                    .question_metas
                    .values()
                    .any(|m| m.request_id == "req-q-cancel-1")
        })
        .map_err(|e| e.to_string())?;
    if !cancel_dispatched {
        return Err("question-cancel did not dispatch cancel response".to_string());
    }

    wait_for(
        cx,
        "req-q-cancel-1 cleared from both panes",
        WAIT_TIMEOUT,
        |cx| {
            let in_inbox = find_inbox_question_meta(app_entity, "req-q-cancel-1", cx)?.is_some();
            let in_thread = find_thread_question_meta(app_entity, "req-q-cancel-1", cx)?.is_some();
            Ok(!in_inbox && !in_thread)
        },
    )
    .await?;

    let cancel_notice = app_entity
        .read_with(cx, |app, cx| app.inbox_pane.read(cx).status_notice.clone())
        .map_err(|e| e.to_string())?;
    let cancel_notice_text = cancel_notice.as_deref().unwrap_or("");
    if !cancel_notice_text.contains("취소가 저장되었습니다") {
        return Err(format!("unexpected cancel status notice: {cancel_notice:?}"));
    }

    let cancel_snap = wait_turn_completed(cx, base_url, &sid_cancel).await?;
    let cancel_turns = cancel_snap["turns"]
        .as_array()
        .ok_or_else(|| format!("missing turns on {sid_cancel}"))?;
    if cancel_turns.len() != 1 || cancel_turns[0]["status"] != "completed" {
        return Err(format!("unexpected cancel turns: {cancel_turns:?}"));
    }

    let cancel_log = read_reply_log(logs_dir, "reply_cancel.json")?;
    if cancel_log.len() != 1
        || cancel_log[0]["request_id"] != "req-q-cancel-1"
        || cancel_log[0]["behavior"] != "deny"
    {
        return Err(format!(
            "unexpected cancel provider reply log: {cancel_log:?}"
        ));
    }

    let (st_other_snap, other_snap) = http_json(
        base_url,
        "GET",
        &format!("/api/sessions/{sid_other}"),
        HOST_TOKEN,
        None,
    );
    if st_other_snap != 200
        || !other_snap["turns"]
            .as_array()
            .is_some_and(Vec::is_empty)
    {
        return Err(format!(
            "control session {sid_other} was modified: {st_other_snap} {other_snap}"
        ));
    }

    let (st_other_inbox, other_inbox) = http_json(
        base_url,
        "GET",
        &format!("/api/inbox?status=open&sessionId={sid_other}"),
        HOST_TOKEN,
        None,
    );
    if st_other_inbox != 200
        || !other_inbox.as_array().is_some_and(Vec::is_empty)
    {
        return Err(format!(
            "control session {sid_other} inbox not empty: {st_other_inbox} {other_inbox}"
        ));
    }

    waiting_messages_journey::verify(waiting_messages_journey::Screen {
        cx,
        window,
        app: app_entity,
        backend,
        base_url,
        project_id,
        workspace_dir,
        logs_dir,
    })
    .await
}

pub fn run() {
    let journey = Arc::new(Journey {
        root: make_temp_dir("af-session-question-gpui-journey"),
        server: Mutex::new(None),
    });
    let panic_journey = Arc::clone(&journey);
    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        default_hook(info);
        panic_journey.cleanup();
        std::process::exit(1);
    }));

    let root = &journey.root;
    let data_dir = root.join("data");
    let bin_dir = root.join("bin");
    let logs_dir = root.join("logs");
    let workspace_dir = root.join("workspace");
    fs::create_dir_all(&workspace_dir).expect("mkdir workspace");
    let claude_bin = write_fake_claude_question_script(&bin_dir, &logs_dir);
    let agy_bin = write_fake_agy(&bin_dir, &logs_dir);
    seed_settings(&data_dir, &claude_bin, &agy_bin);

    let base_url = start_isolated_server(&journey, HOST_TOKEN, 0);

    let (st_proj, proj_json) = http_json(
        &base_url,
        "POST",
        "/api/projects",
        HOST_TOKEN,
        Some(&json!({
            "name": "session-question-workspace",
            "path": workspace_dir.display().to_string(),
        })),
    );
    assert!(
        matches!(st_proj, 200 | 201),
        "create project: {st_proj} {proj_json}"
    );
    let project_id = proj_json["project"]["id"]
        .as_str()
        .or_else(|| proj_json["id"].as_str())
        .expect("project_id")
        .to_string();

    let runtime = Arc::new(
        tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .expect("tokio runtime"),
    );
    let (ui_tx, ui_rx) = async_channel::unbounded();
    let backend = Arc::new(BackendController::new(Arc::clone(&runtime), ui_tx.clone()));
    let client =
        DeskClient::new(DeskConfig::new(&base_url, HOST_TOKEN).expect("cfg")).expect("client");
    backend.connect_client(client);
    let bench = Arc::new(Mutex::new(BenchTracker::start_from(
        Instant::now(),
        None,
        None,
    )));
    let args = <Args as clap::Parser>::parse_from(["desk-gpui"]);
    let journey_completed = Arc::new(AtomicBool::new(false));
    let journey_completed_app = Arc::clone(&journey_completed);
    let journey_app = Arc::clone(&journey);

    gpui::Application::new()
        .with_assets(DeskAssets)
        .run(move |cx: &mut gpui::App| {
            cx.bind_keys(build_app_keybindings());
            let backend_for_win = Arc::clone(&backend);
            let args_win = args.clone();
            let window_bounds = WindowBounds::Windowed(Bounds::new(
                Point::new(px(-20000.0), px(-20000.0)),
                size(px(1440.0), px(900.0)),
            ));
            let entity_slot: Arc<Mutex<Option<Entity<DeskApp>>>> = Arc::new(Mutex::new(None));
            let entity_slot_init = Arc::clone(&entity_slot);
            let app_handle = cx
                .open_window(
                    WindowOptions {
                        window_bounds: Some(window_bounds),
                        titlebar: Some(platform_titlebar_options()),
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
                                backend_for_win,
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
                        });
                        *entity_slot_init.lock().expect("entity_slot") = Some(entity.clone());
                        entity
                    },
                )
                .expect("open hidden DeskApp window");
            let window: AnyWindowHandle = app_handle.into();
            let app_entity = entity_slot
                .lock()
                .expect("entity_slot")
                .take()
                .expect("DeskApp entity");
            let backend_task = Arc::clone(&backend);

            cx.spawn(async move |cx: &mut AsyncApp| {
                let outcome = run_journey(
                    cx,
                    window,
                    &app_entity,
                    &backend_task,
                    &ui_tx,
                    &base_url,
                    &project_id,
                    &workspace_dir,
                    &logs_dir,
                )
                .await;
                let outcome = match outcome {
                    Ok(()) => {
                        let mut screen = tool_approval_journey::Screen {
                            cx,
                            window,
                            app: &app_entity,
                            backend: &backend_task,
                            base_url: &base_url,
                            project_id: &project_id,
                            workspace_dir: &workspace_dir,
                            logs_dir: &logs_dir,
                            journey: &journey_app,
                        };
                        match inbox_offline_journey::verify(&mut screen).await {
                            Ok(()) => tool_approval_journey::verify(screen).await,
                            failed => failed,
                        }
                    }
                    failed => failed,
                };
                if let Err(err) = outcome {
                    eprintln!("session_question_answer_real_server_journey failed: {err}");
                    journey_app.cleanup();
                    std::process::exit(1);
                }
                journey_completed_app.store(true, Ordering::SeqCst);
                journey_app.cleanup();
                println!("session_question_answer_real_server_journey: PASSED");
                let _ = cx.update(|cx| cx.quit());
            })
            .detach();
        });

    if !journey_completed.load(Ordering::SeqCst) {
        journey.cleanup();
        eprintln!("GPUI Application::run exited before session question journey completed");
        std::process::exit(1);
    }
}
