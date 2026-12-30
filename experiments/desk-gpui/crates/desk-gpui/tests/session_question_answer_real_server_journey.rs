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
    SessionQuestionDraftStore, SessionQuestionMeta, SessionQuestionRespondError,
    session_question_cancel_id, session_question_card_id, session_question_custom_input_id,
    session_question_custom_toggle_id, session_question_error_id, session_question_option_id,
    session_question_submit_id,
};
use crate::ui_components::nara::QuestionDockKey;
use crate::{CenterMode, DeskApp, ProjectTab, build_app_keybindings, platform_titlebar_options};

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
import json, os, sys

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

fn seed_settings(data_dir: &Path, claude_bin: &Path) {
    fs::create_dir_all(data_dir).expect("mkdir data_dir");
    let settings = json!({
        "setupCompleted": true,
        "setup": { "completed": true },
        "providers": {
            "claude": { "path": claude_bin.display().to_string() },
            "allowlist": [
                { "provider": "claude", "model": "claude-sonnet-4-6", "account": "default" }
            ]
        }
    });
    fs::write(
        data_dir.join("settings.json"),
        serde_json::to_string_pretty(&settings).expect("encode settings"),
    )
    .expect("write settings.json");
}

fn start_isolated_server(journey: &Journey, token: &str) -> String {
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
        .arg("0")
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
        .env("AFDESK_TEST_DISCOVERY_BIN_AGY", root.join("absent"))
        .env("AGENT_FLOW_STATE_ROOT", &state_root)
        .env(
            "PATH",
            format!("{}:{base_path}", root.join("bin").display()),
        )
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
    let (st, created) = http_json(
        base_url,
        "POST",
        "/api/sessions",
        HOST_TOKEN,
        Some(&json!({
            "projectId": project_id,
            "provider": "claude",
            "model": "claude-sonnet-4-6",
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
                cleared_in_inbox: expected
                    .cleared_request_id
                    .is_some_and(|cid| inbox.question_metas.values().any(|m| m.request_id == cid)),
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
        let (st, snap) = http_json(
            base_url,
            "GET",
            &format!("/api/sessions/{sid}"),
            HOST_TOKEN,
            None,
        );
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
            return Err(format!(
                "timed out waiting for turn completion on {sid}: {snap}"
            ));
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
    let expected_ids =
        expected_question_card_selectors(surface, meta, check.custom_open_qid, check.expect_error);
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
        let diag = format_surface_diag(window, app_entity, &meta.session_id, &meta.request_id, cx)?;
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
    indices: (usize, usize),
    trigger_key: &str,
    cx: &mut AsyncApp,
) -> Result<FocusHandle, String> {
    let (question_index, option_index) = indices;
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
    let has_user_guidance = ["초안", "유지", "다시", "확인", "연결", "로그인", "재설정"]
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

fn keystroke_with_shift(key: &str) -> Keystroke {
    Keystroke {
        modifiers: Modifiers {
            shift: true,
            ..Modifiers::default()
        },
        key: key.to_string(),
        key_char: None,
    }
}

fn dock_key_for(meta: &SessionQuestionMeta) -> QuestionDockKey {
    QuestionDockKey::Respond {
        session_id: meta.session_id.clone(),
        request_id: meta.request_id.clone(),
    }
}

fn dock_is_active_for(app: &DeskApp, request_id: &str, cx: &App) -> bool {
    matches!(
        &app.thread_pane.read(cx).question_dock.active_payload,
        Some(payload) if matches!(
            &payload.key,
            QuestionDockKey::Respond { request_id: rid, .. } if rid == request_id
        )
    )
}

async fn wait_for_dock_question_active(
    cx: &mut AsyncApp,
    app_entity: &Entity<DeskApp>,
    sid: &str,
    request_id: &str,
) -> Result<(), String> {
    wait_for(
        cx,
        &format!("question dock active for {sid}/{request_id}"),
        WAIT_TIMEOUT,
        |cx| {
            app_entity
                .read_with(cx, |app, cx| {
                    app.active_session_id.as_deref() == Some(sid)
                        && dock_is_active_for(app, request_id, cx)
                })
                .map_err(|e| e.to_string())
        },
    )
    .await
}

fn verify_question_dock_rendered(
    window: AnyWindowHandle,
    app_entity: &Entity<DeskApp>,
    meta: &SessionQuestionMeta,
    question_index: usize,
    expect_well: bool,
    expect_error: bool,
    cx: &mut AsyncApp,
) -> Result<(), String> {
    let q = meta.questions.get(question_index).ok_or_else(|| {
        format!(
            "missing question_index {question_index} for dock/{}",
            meta.request_id
        )
    })?;
    let slug = dock_key_for(meta).dom_slug();
    let active_ok = app_entity
        .read_with(cx, |app, cx| {
            let pane = app.thread_pane.read(cx);
            let draft = pane.question_dock.draft_for(&dock_key_for(meta));
            dock_is_active_for(app, &meta.request_id, cx)
                && draft.current_index == question_index
                && !draft.collapsed
                && draft.inline_error.is_some() == expect_error
        })
        .map_err(|e| format!("read dock render state: {e}"))?;
    if !active_ok {
        return Err(format!(
            "question dock state mismatch for {}/step={question_index}/expect_error={expect_error}",
            meta.request_id
        ));
    }
    #[cfg(feature = "gallery-observe")]
    {
        let mut expected_ids = vec![
            "qdock-slot".to_string(),
            format!("qdock-card-{slug}"),
            format!("qdock-header-{slug}"),
            format!("qdock-body-{slug}"),
            format!("qdock-footer-{slug}"),
            format!("qdock-submit-{slug}"),
        ];
        for opt_ix in 0..q.options.len() {
            expected_ids.push(format!("qdock-opt-{slug}-{opt_ix}"));
        }
        if question_index > 0 {
            expected_ids.push(format!("qdock-prev-{slug}"));
        }
        let well_id = format!("qdock-well-{slug}");
        if expect_well {
            expected_ids.push(well_id.clone());
            expected_ids.push("qdock-composer-well-hit".to_string());
        }
        let error_id = format!("qdock-error-{slug}");
        if expect_error {
            expected_ids.push(error_id.clone());
        }
        window
            .update(cx, |_, win, cx| -> Result<(), String> {
                win.refresh();
                win.observe_begin();
                win.draw(cx).clear();
                let nodes = win.observe_take();
                let missing: Vec<&str> = expected_ids
                    .iter()
                    .filter(|id| {
                        !nodes.iter().any(|n| {
                            n.id.as_deref() == Some(id.as_str())
                                && n.bounds.size.width > px(0.0)
                                && n.bounds.size.height > px(0.0)
                        })
                    })
                    .map(String::as_str)
                    .collect();
                if !missing.is_empty() {
                    return Err(format!(
                        "missing rendered question dock selectors for {}: {}",
                        meta.request_id,
                        missing.join(",")
                    ));
                }
                if !expect_well
                    && nodes
                        .iter()
                        .any(|n| n.id.as_deref() == Some(well_id.as_str()))
                {
                    return Err(format!(
                        "unexpected free-text well {well_id} rendered when allow_free_text=false"
                    ));
                }
                if !expect_error
                    && nodes
                        .iter()
                        .any(|n| n.id.as_deref() == Some(error_id.as_str()))
                {
                    return Err(format!(
                        "unexpected dock error {error_id} rendered when expect_error=false"
                    ));
                }
                Ok(())
            })
            .map_err(|e| format!("observe question dock: {e}"))?
    }
    #[cfg(not(feature = "gallery-observe"))]
    {
        let _ = (q, slug, expect_well, expect_error);
        draw_window(window, cx)
    }
}

fn select_dock_option_via_keyboard(
    window: AnyWindowHandle,
    app_entity: &Entity<DeskApp>,
    meta: &SessionQuestionMeta,
    question_index: usize,
    option_index: usize,
    cx: &mut AsyncApp,
) -> Result<(), String> {
    let q = meta.questions.get(question_index).ok_or_else(|| {
        format!(
            "missing question_index {question_index} for dock/{}",
            meta.request_id
        )
    })?;
    let opt = q.options.get(option_index).ok_or_else(|| {
        format!(
            "missing option_index {option_index} for dock/{}/{}",
            meta.request_id, q.id
        )
    })?;
    let shortcut = (option_index + 1).to_string();
    let dock_key = dock_key_for(meta);
    window
        .update(cx, |_, win, cx| -> Result<(), String> {
            win.refresh();
            win.draw(cx).clear();
            let target = app_entity
                .read(cx)
                .thread_pane
                .read(cx)
                .question_dock_focus_handle
                .clone();
            win.blur();
            focus_handle_via_tab(win, app_entity, &target, "qdock-card", cx)?;
            win.dispatch_keystroke(keystroke(&shortcut, false), cx);
            win.refresh();
            win.draw(cx).clear();

            let app = app_entity.read(cx);
            let pane = app.thread_pane.read(cx);
            if pane.question_dock.is_submitting()
                || app
                    .thread_question_drafts
                    .is_in_flight(&meta.session_id, &meta.request_id)
            {
                return Err(format!(
                    "dock option shortcut {shortcut} triggered unexpected submit on {}",
                    meta.request_id
                ));
            }
            let selected = pane.question_dock.draft_for(&dock_key);
            if !selected.selected_ids(&q.id).iter().any(|id| id == &opt.id) {
                return Err(format!(
                    "dock numeric shortcut ({shortcut}) did not select {}/{} on {}",
                    q.id, opt.id, meta.request_id
                ));
            }
            Ok(())
        })
        .map_err(|e| format!("select dock option via keyboard: {e}"))?
}

fn focus_dock_card_via_tab(
    window: AnyWindowHandle,
    app_entity: &Entity<DeskApp>,
    cx: &mut AsyncApp,
) -> Result<(), String> {
    window
        .update(cx, |_, win, cx| -> Result<(), String> {
            win.refresh();
            win.draw(cx).clear();
            let target = app_entity
                .read(cx)
                .thread_pane
                .read(cx)
                .question_dock_focus_handle
                .clone();
            win.blur();
            focus_handle_via_tab(win, app_entity, &target, "qdock-card", cx)
        })
        .map_err(|e| format!("focus dock card via tab: {e}"))?
}

fn focus_dock_input_via_tab(
    window: AnyWindowHandle,
    app_entity: &Entity<DeskApp>,
    cx: &mut AsyncApp,
) -> Result<(), String> {
    window
        .update(cx, |_, win, cx| -> Result<(), String> {
            win.refresh();
            win.draw(cx).clear();
            let target = app_entity
                .read(cx)
                .thread_pane
                .read(cx)
                .question_dock_input_focus_handle
                .clone();
            win.blur();
            focus_handle_via_tab(win, app_entity, &target, "qdock-input", cx)
        })
        .map_err(|e| format!("focus dock input via tab: {e}"))?
}

fn verify_normal_composer_draft(
    app_entity: &Entity<DeskApp>,
    expected: &str,
    stage: &str,
    cx: &mut AsyncApp,
) -> Result<(), String> {
    let (actual, inline_actual, qdock_focused, normal_focused, outbox_active) = app_entity
        .read_with(cx, |app, cx| {
            let pane = app.thread_pane.read(cx);
            (
                pane.composer.text().to_string(),
                pane.inline_composer.serialize_text(),
                pane.question_dock_composer.text().to_string(),
                pane.session_id.clone(),
                format!("{:?}", pane.draft_origin()),
            )
        })
        .map_err(|e| e.to_string())?;
    if actual != expected || inline_actual != expected {
        return Err(format!(
            "normal composer draft changed at {stage}: expected {expected:?}, got composer={actual:?} inline={inline_actual:?} \
             (qdock={qdock_focused:?}, sid={normal_focused:?}, origin={outbox_active})"
        ));
    }
    Ok(())
}

#[cfg(feature = "gallery-observe")]
fn write_min_window_fixture_png(path: &Path) {
    let img = image::RgbaImage::from_pixel(4, 4, image::Rgba([0x24, 0x80, 0xeb, 0xff]));
    img.save(path).expect("save min window fixture png");
}

#[cfg(feature = "gallery-observe")]
fn settle_min_window(window: AnyWindowHandle, cx: &mut AsyncApp) -> Result<(), String> {
    for _ in 0..3 {
        window
            .update(cx, |_, win, cx| {
                win.refresh();
                win.draw(cx).clear();
            })
            .map_err(|e| format!("settle min window: {e}"))?;
    }
    Ok(())
}

#[cfg(feature = "gallery-observe")]
async fn resize_min_window(
    window: AnyWindowHandle,
    app_entity: &Entity<DeskApp>,
    width: f32,
    height: f32,
    cx: &mut AsyncApp,
) -> Result<(), String> {
    let target = size(px(width), px(height));
    window
        .update(cx, |_, win, _| win.resize(target))
        .map_err(|e| format!("resize to {width}x{height}: {e}"))?;
    wait_for(
        cx,
        &format!("viewport resized to {width}x{height}"),
        WAIT_TIMEOUT,
        |cx| {
            let _ = app_entity.read_with(cx, |_, _| ());
            window
                .update(cx, |_, win, _| win.viewport_size() == target)
                .map_err(|e| e.to_string())
        },
    )
    .await?;
    settle_min_window(window, cx)
}

#[cfg(feature = "gallery-observe")]
struct MinFrameSnapshot {
    nodes: Vec<gpui::observe::ObservedNode>,
}

#[cfg(feature = "gallery-observe")]
impl MinFrameSnapshot {
    fn find(&self, id: &str) -> Option<&gpui::observe::ObservedNode> {
        self.nodes.iter().find(|n| n.id.as_deref() == Some(id))
    }

    fn require(&self, id: &str, label: &str) -> Result<&gpui::observe::ObservedNode, String> {
        self.find(id)
            .ok_or_else(|| format!("{label}: missing node {id}"))
    }

    fn assert_fully_visible(
        &self,
        id: &str,
        win_h: f32,
        label: &str,
    ) -> Result<(f32, f32, f32), String> {
        let node = self.require(id, label)?;
        let top = f32::from(node.bounds.top());
        let bottom = f32::from(node.bounds.bottom());
        let height = f32::from(node.bounds.size.height);
        let clip_top = f32::from(node.clip.top());
        let clip_bottom = f32::from(node.clip.bottom());
        if height <= 0.0
            || top < -0.5
            || bottom > win_h + 0.5
            || top < clip_top - 0.5
            || bottom > clip_bottom + 0.5
        {
            return Err(format!(
                "{label}: {id} clipped or offscreen (top={top:.1} bottom={bottom:.1} h={height:.1} clip={clip_top:.1}..{clip_bottom:.1} win_h={win_h:.1})"
            ));
        }
        Ok((top, bottom, height))
    }

    fn rect_summary(&self, id: &str) -> String {
        match self.find(id) {
            Some(n) => format!(
                "{:.1}..{:.1} (h={:.1})",
                f32::from(n.bounds.top()),
                f32::from(n.bounds.bottom()),
                f32::from(n.bounds.size.height)
            ),
            None => "none".to_string(),
        }
    }
}

#[cfg(feature = "gallery-observe")]
fn capture_min_frame(
    window: AnyWindowHandle,
    name: &str,
    capture_dir: Option<&Path>,
    cx: &mut AsyncApp,
) -> Result<MinFrameSnapshot, String> {
    window
        .update(cx, |_, win, cx| -> Result<MinFrameSnapshot, String> {
            win.refresh();
            win.observe_begin();
            win.draw(cx).clear();
            let nodes = win.observe_take();
            if let Some(dir) = capture_dir {
                fs::create_dir_all(dir).map_err(|e| format!("mkdir capture dir: {e}"))?;
                let (w, h, mut bytes) = win
                    .observe_render_image()
                    .ok_or_else(|| format!("observe_render_image {name} returned None"))?;
                for p in bytes.chunks_exact_mut(4) {
                    p.swap(0, 2);
                }
                image::save_buffer(
                    dir.join(format!("{name}.png")),
                    &bytes,
                    w,
                    h,
                    image::ColorType::Rgba8,
                )
                .map_err(|e| format!("save png {name}: {e}"))?;
                let rows: Vec<Value> = nodes
                    .iter()
                    .filter(|n| n.id.is_some())
                    .map(|n| {
                        json!({
                            "id": n.id,
                            "bounds": [
                                f32::from(n.bounds.origin.x),
                                f32::from(n.bounds.origin.y),
                                f32::from(n.bounds.size.width),
                                f32::from(n.bounds.size.height)
                            ],
                            "clip": [
                                f32::from(n.clip.origin.x),
                                f32::from(n.clip.origin.y),
                                f32::from(n.clip.size.width),
                                f32::from(n.clip.size.height)
                            ]
                        })
                    })
                    .collect();
                fs::write(
                    dir.join(format!("{name}.json")),
                    serde_json::to_vec(&rows).map_err(|e| e.to_string())?,
                )
                .map_err(|e| format!("write json {name}: {e}"))?;
            }
            Ok(MinFrameSnapshot { nodes })
        })
        .map_err(|e| format!("capture {name}: {e}"))?
}

#[cfg(feature = "gallery-observe")]
async fn verify_min_window_project_thread_frames(
    cx: &mut AsyncApp,
    window: AnyWindowHandle,
    app_entity: &Entity<DeskApp>,
    meta: &SessionQuestionMeta,
    workspace_dir: &Path,
) -> Result<(), String> {
    let capture_dir = std::env::var_os("AF_GPUI_CAPTURE_DIR").map(PathBuf::from);
    let slug = dock_key_for(meta).dom_slug();
    let card_id = format!("qdock-card-{slug}");
    let opt0_id = format!("qdock-opt-{slug}-0");
    let submit_id = format!("qdock-submit-{slug}");
    let multiline_draft =
        "첫째 줄 초안입니다.\n둘째 줄 초안입니다.\n셋째 줄 초안입니다.\n넷째 줄 초안입니다.";
    let sample_png = workspace_dir.join("min-window-attach.png");
    write_min_window_fixture_png(&sample_png);

    let orig_size = window
        .update(cx, |_, w, _| w.viewport_size())
        .unwrap_or(size(px(1440.0), px(900.0)));
    let (
        orig_mode,
        orig_conn,
        orig_thread_conn,
        orig_draft,
        orig_attachments,
        orig_approvals,
        orig_payload,
        orig_pending_questions,
        orig_project_tab,
        orig_center_mode,
    ) = app_entity
        .read_with(cx, |app, cx| {
            let pane = app.thread_pane.read(cx);
            (
                app.theme_mode,
                app.surface_state.connection.connected,
                pane.connected,
                pane.composer.text().to_string(),
                pane.pending_attachments.clone(),
                pane.pending_approvals.clone(),
                pane.question_dock.active_payload.clone(),
                app.thread_pending_questions.clone(),
                app.project_tab,
                app.center_mode,
            )
        })
        .map_err(|e| e.to_string())?;
    let sample_approval = crate::inbox_pane::InboxItemView {
        id: "min-window-approval-1".to_string(),
        kind: "approval".to_string(),
        status: "open".to_string(),
        priority: "normal".to_string(),
        title: "파일 수정 승인".to_string(),
        body: "설정 파일을 수정합니다.".to_string(),
        project_id: None,
        session_id: Some(meta.session_id.clone()),
        request_id: Some("min-window-approval-req-1".to_string()),
        is_factory_paused: false,
    };
    let dock_key = dock_key_for(meta);
    let q0_id = meta.questions[0].id.clone();
    let o0_id = meta.questions[0].options[0].id.clone();

    app_entity
        .update(cx, |app, cx| {
            app.center_mode = CenterMode::Project;
            app.project_tab = ProjectTab::Chat;
            app.project_overview = None;
            cx.notify();
        })
        .map_err(|e| e.to_string())?;

    let probe_slot: crate::bots_pane::LayoutProbe =
        std::sync::Arc::new(Mutex::new(BTreeMap::new()));
    let prev_probe = app_entity
        .update(cx, |app, cx| {
            app.thread_pane.update(cx, |pane, _| {
                std::mem::replace(&mut pane.layout_probe, Some(probe_slot.clone()))
            })
        })
        .map_err(|e| e.to_string())?;
    let assert_thread_list_one_line = |label: &str, win_h: f32| -> Result<String, String> {
        let map = probe_slot.lock().map_err(|_| "probe lock".to_string())?;
        let b = map
            .get("thread-list")
            .copied()
            .ok_or_else(|| format!("{label}: missing thread-list in layout_probe"))?;
        let top = f32::from(b.top());
        let bottom = f32::from(b.bottom());
        let h = f32::from(b.size.height);
        if top < -0.5 || bottom > win_h + 0.5 || h < crate::theme::type_scale::LH_MESSAGE - 0.5 {
            return Err(format!(
                "{label}: thread-list {top:.1}..{bottom:.1} (h={h:.1}) < 1 line ({:.1})",
                crate::theme::type_scale::LH_MESSAGE
            ));
        }
        Ok(format!("{top:.1}..{bottom:.1} (h={h:.1})"))
    };

    for (theme_name, mode) in [
        ("dark", crate::theme::ThemeMode::Dark),
        ("light", crate::theme::ThemeMode::Light),
    ] {
        app_entity
            .update(cx, |app, cx| {
                app.set_theme_mode(mode, cx);
                app.surface_state.connection.connected = false;
                app.thread_pane.update(cx, |pane, cx| {
                    pane.connected = false;
                    pane.pending_approvals.clear();
                    pane.question_dock.active_payload = orig_payload.clone();
                    pane.question_dock.draft_mut(&dock_key).collapsed = false;
                    pane.question_dock.draft_mut(&dock_key).current_index = 0;
                    pane.set_composer_prefill(multiline_draft, cx);
                    cx.notify();
                });
            })
            .map_err(|e| e.to_string())?;
        resize_min_window(window, app_entity, 400.0, 380.0, cx).await?;
        let snap = capture_min_frame(
            window,
            &format!("min-400x380-offline-qdock-multiline-{theme_name}"),
            capture_dir.as_deref(),
            cx,
        )?;
        let label = format!("400x380-offline-qdock-multiline-{theme_name}");
        snap.assert_fully_visible("project-chrome-scroll", 380.0, &label)?;
        snap.assert_fully_visible("project-tab-chat", 380.0, &label)?;
        snap.assert_fully_visible("project-header-delete-btn", 380.0, &label)?;
        snap.require("project-overview", &label)?;
        snap.require("project-switch", &label)?;
        snap.assert_fully_visible(&card_id, 380.0, &label)?;
        snap.require(&opt0_id, &label)?;
        snap.assert_fully_visible(&submit_id, 380.0, &label)?;
        snap.assert_fully_visible("thread-composer-card", 380.0, &label)?;
        snap.assert_fully_visible("thread-send-btn", 380.0, &label)?;
        println!(
            "MIN_FRAME {label} chrome={} card={} opt0={} submit={} composer={} send={}",
            snap.rect_summary("project-chrome-scroll"),
            snap.rect_summary(&card_id),
            snap.rect_summary(&opt0_id),
            snap.rect_summary(&submit_id),
            snap.rect_summary("thread-composer-card"),
            snap.rect_summary("thread-send-btn"),
        );

        app_entity
            .update(cx, |app, cx| {
                app.surface_state.connection.connected = true;
                app.thread_pending_questions.clear();
                app.thread_pane.update(cx, |pane, cx| {
                    pane.connected = true;
                    pane.pending_approvals = vec![sample_approval.clone()];
                    pane.question_dock.active_payload = None;
                    pane.set_composer_prefill("일반 한 줄 입력", cx);
                    cx.notify();
                });
            })
            .map_err(|e| e.to_string())?;
        settle_min_window(window, cx)?;
        let approval_label = format!("400x380-approval-{theme_name}");
        let approval_snap = capture_min_frame(
            window,
            &format!("min-{approval_label}"),
            capture_dir.as_deref(),
            cx,
        )?;
        let list_summary_a = assert_thread_list_one_line(&approval_label, 380.0)?;
        approval_snap.assert_fully_visible("thread-composer-card", 380.0, &approval_label)?;
        approval_snap.assert_fully_visible("thread-send-btn", 380.0, &approval_label)?;
        println!(
            "MIN_FRAME {approval_label} list={list_summary_a} approvals={} composer={} send={}",
            approval_snap.rect_summary("thread-pending-approvals-scroll"),
            approval_snap.rect_summary("thread-composer-card"),
            approval_snap.rect_summary("thread-send-btn"),
        );

        app_entity
            .update(cx, |app, cx| {
                app.thread_pending_questions = orig_pending_questions.clone();
                app.thread_pane.update(cx, |pane, cx| {
                    pane.pending_approvals.clear();
                    pane.question_dock.active_payload = orig_payload.clone();
                    cx.notify();
                });
            })
            .map_err(|e| e.to_string())?;
        settle_min_window(window, cx)?;
        let q_label = format!("400x380-qdock-{theme_name}");
        let q_snap = capture_min_frame(
            window,
            &format!("min-{q_label}"),
            capture_dir.as_deref(),
            cx,
        )?;
        let list_summary_q = assert_thread_list_one_line(&q_label, 380.0)?;
        q_snap.assert_fully_visible("thread-composer-card", 380.0, &q_label)?;
        q_snap.assert_fully_visible("thread-send-btn", 380.0, &q_label)?;
        println!(
            "MIN_FRAME {q_label} list={list_summary_q} card={} composer={} send={}",
            q_snap.rect_summary(&card_id),
            q_snap.rect_summary("thread-composer-card"),
            q_snap.rect_summary("thread-send-btn"),
        );

        app_entity
            .update(cx, |app, cx| {
                app.thread_pending_questions.clear();
                app.thread_pane.update(cx, |pane, cx| {
                    pane.pending_approvals.clear();
                    pane.question_dock.active_payload = None;
                    cx.notify();
                });
            })
            .map_err(|e| e.to_string())?;
        settle_min_window(window, cx)?;
        let n_label = format!("400x380-normal-{theme_name}");
        let n_snap = capture_min_frame(
            window,
            &format!("min-{n_label}"),
            capture_dir.as_deref(),
            cx,
        )?;
        let list_summary_n = assert_thread_list_one_line(&n_label, 380.0)?;
        n_snap.assert_fully_visible("thread-composer-card", 380.0, &n_label)?;
        n_snap.assert_fully_visible("thread-send-btn", 380.0, &n_label)?;
        println!(
            "MIN_FRAME {n_label} list={list_summary_n} composer={} send={}",
            n_snap.rect_summary("thread-composer-card"),
            n_snap.rect_summary("thread-send-btn"),
        );

        resize_min_window(window, app_entity, 960.0, 680.0, cx).await?;
        app_entity
            .update(cx, |app, cx| {
                app.thread_pending_questions = orig_pending_questions.clone();
                app.thread_pane.update(cx, |pane, cx| {
                    pane.pending_approvals = vec![sample_approval.clone()];
                    pane.question_dock.active_payload = orig_payload.clone();
                    pane.set_composer_prefill(multiline_draft, cx);
                    cx.notify();
                });
            })
            .map_err(|e| e.to_string())?;
        settle_min_window(window, cx)?;
        let r_label = format!("960x680-approval-and-qdock-{theme_name}");
        let r_snap = capture_min_frame(
            window,
            &format!("min-{r_label}"),
            capture_dir.as_deref(),
            cx,
        )?;
        r_snap.assert_fully_visible("thread-pending-approvals-scroll", 680.0, &r_label)?;
        r_snap.assert_fully_visible(&card_id, 680.0, &r_label)?;
        r_snap.assert_fully_visible(&opt0_id, 680.0, &r_label)?;
        r_snap.assert_fully_visible(&submit_id, 680.0, &r_label)?;
        r_snap.assert_fully_visible("thread-composer-card", 680.0, &r_label)?;
        r_snap.assert_fully_visible("thread-send-btn", 680.0, &r_label)?;
        println!(
            "MIN_FRAME {r_label} approvals={} card={} opt0={} submit={} composer={} send={}",
            r_snap.rect_summary("thread-pending-approvals-scroll"),
            r_snap.rect_summary(&card_id),
            r_snap.rect_summary(&opt0_id),
            r_snap.rect_summary(&submit_id),
            r_snap.rect_summary("thread-composer-card"),
            r_snap.rect_summary("thread-send-btn"),
        );

        for (ww, wh) in [(1920.0_f32, 1080.0_f32), (2560.0_f32, 1440.0_f32)] {
            app_entity
                .update(cx, |app, cx| {
                    app.thread_pane.update(cx, |pane, cx| {
                        pane.pending_approvals.clear();
                        pane.question_dock.active_payload = orig_payload.clone();
                        pane.set_composer_prefill(multiline_draft, cx);
                        cx.notify();
                    });
                })
                .map_err(|e| e.to_string())?;
            resize_min_window(window, app_entity, ww, wh, cx).await?;
            let w_label = format!("wide-{ww:.0}x{wh:.0}-{theme_name}");
            let w_snap = capture_min_frame(window, &w_label, capture_dir.as_deref(), cx)?;
            if w_snap.find("project-chrome-scroll").is_some() {
                return Err(format!("{w_label}: project-chrome-scroll must not appear"));
            }
            for wide_id in [
                "project-tab-chat",
                "project-overview",
                "project-environment",
                "project-connections",
                "project-manager",
                "project-archive",
                "project-switch",
            ] {
                w_snap.assert_fully_visible(wide_id, wh, &w_label)?;
            }
            w_snap.assert_fully_visible(&card_id, wh, &w_label)?;
            w_snap.assert_fully_visible("thread-composer-card", wh, &w_label)?;
            w_snap.assert_fully_visible("thread-send-btn", wh, &w_label)?;
            println!(
                "MIN_FRAME {w_label} tabs={} card={} composer={}",
                w_snap.rect_summary("project-tab-chat"),
                w_snap.rect_summary(&card_id),
                w_snap.rect_summary("thread-composer-card"),
            );
        }
    }

    let roundtrip_draft = "한글 초안 유지 테스트\n두 번째 줄입니다.";
    let mut expected_roundtrip_text = String::new();
    app_entity
        .update(cx, |app, cx| {
            app.surface_state.connection.connected = true;
            app.thread_pane.update(cx, |pane, cx| {
                pane.connected = true;
                pane.pending_approvals.clear();
                pane.question_dock.active_payload = orig_payload.clone();
                pane.set_composer_prefill(roundtrip_draft, cx);
                pane.pending_attachments.clear();
                pane.add_attachment_paths(&[sample_png.clone()], cx);
                expected_roundtrip_text = pane.composer.text().to_string();
                let draft = pane.question_dock.draft_mut(&dock_key);
                draft.current_index = 0;
                draft.collapsed = false;
                draft
                    .selected_by_question
                    .insert(q0_id.clone(), vec![o0_id.clone()]);
                cx.notify();
            });
        })
        .map_err(|e| e.to_string())?;
    if !expected_roundtrip_text.contains(roundtrip_draft) {
        return Err(format!(
            "roundtrip draft missing before resize: {expected_roundtrip_text:?}"
        ));
    }
    for (rw, rh, stage) in [
        (400.0_f32, 380.0_f32, "start-400x380"),
        (1440.0_f32, 900.0_f32, "grown-1440x900"),
        (400.0_f32, 380.0_f32, "shrunk-400x380"),
    ] {
        resize_min_window(window, app_entity, rw, rh, cx).await?;
        let (actual_text, att_count, selected) = app_entity
            .read_with(cx, |app, cx| {
                let pane = app.thread_pane.read(cx);
                (
                    pane.composer.text().to_string(),
                    pane.pending_attachments.len(),
                    pane.question_dock
                        .draft_for(&dock_key)
                        .selected_ids(&q0_id)
                        .to_vec(),
                )
            })
            .map_err(|e| e.to_string())?;
        if actual_text != expected_roundtrip_text
            || att_count != 1
            || selected != vec![o0_id.clone()]
        {
            return Err(format!(
                "resize roundtrip failed at {stage}: text={actual_text:?} att={att_count} selected={selected:?}"
            ));
        }
        if (rh - 380.0).abs() < 1.0 {
            let rt_snap = capture_min_frame(
                window,
                &format!("r1-{stage}-with-att"),
                capture_dir.as_deref(),
                cx,
            )?;
            rt_snap.assert_fully_visible("thread-composer-card", 380.0, stage)?;
            rt_snap.assert_fully_visible("thread-send-btn", 380.0, stage)?;
        }
    }

    let orig_error_message = app_entity
        .read_with(cx, |app, cx| app.thread_pane.read(cx).error_message.clone())
        .map_err(|e| e.to_string())?;
    let orig_items_saved = app_entity
        .read_with(cx, |app, cx| app.thread_pane.read(cx).items.clone())
        .map_err(|e| e.to_string())?;
    let orig_host_resources = app_entity
        .read_with(cx, |app, _| app.surface_state.host_resources.clone())
        .map_err(|e| e.to_string())?;
    let (orig_session_status, orig_working_started_at, orig_working_last_activity_at) = app_entity
        .read_with(cx, |app, cx| {
            let p = app.thread_pane.read(cx);
            (
                p.session_status.clone(),
                p.working_started_at,
                p.working_last_activity_at,
            )
        })
        .map_err(|e| e.to_string())?;
    let qa_dir = capture_dir.as_deref();
    let qa_reset = |app: &mut DeskApp, cx: &mut gpui::Context<DeskApp>| {
        app.surface_state.connection.connected = true;
        app.surface_state.host_resources = orig_host_resources.clone();
        app.surface_state.host_alert_menu_open = false;
        app.thread_pending_questions.clear();
        app.thread_pane.update(cx, |pane, cx| {
            pane.connected = true;
            pane.inline_composer.clear();
            pane.pending_attachments.clear();
            pane.error_message = None;
            pane.pending_approvals.clear();
            pane.folded_approvals.clear();
            pane.pending_approvals_collapsed = false;
            pane.session_status = "idle".to_string();
            pane.working_started_at = None;
            pane.working_last_activity_at = None;
            pane.question_dock.active_payload = None;
            let d = pane.question_dock.draft_mut(&dock_key);
            d.current_index = 0;
            d.collapsed = false;
            d.selected_by_question.clear();
            pane.question_dock
                .scroll_handle(&dock_key)
                .set_offset(gpui::point(px(0.0), px(0.0)));
            pane.stacked_cards_scroll_handle
                .set_offset(gpui::point(px(0.0), px(0.0)));
            pane.approvals_scroll_handle
                .set_offset(gpui::point(px(0.0), px(0.0)));
            pane.set_composer_prefill("", cx);
            cx.notify();
        });
    };

    let mut free_text_payload = orig_payload.clone();
    if let Some(p) = free_text_payload.as_mut()
        && let Some(first_q) = p.questions.first_mut()
    {
        first_q.allow_free_text = true;
    }
    let long_approvals: Vec<crate::inbox_pane::InboxItemView> = (0..4usize)
        .map(|ix| {
            let mut a = sample_approval.clone();
            a.id = format!("qa-long-approval-{ix}");
            a.request_id = Some(format!("qa-long-req-{ix}"));
            a.title = format!("긴 사유 승인 요청 #{}", ix + 1);
            a.body = (0..4)
                .map(|ln| {
                    format!(
                        "항목 {} 세부 줄 {}: 외부 경로 변경 전 전체 문장과 마지막 승인·거절 버튼 도달 여부를 확인합니다.",
                        ix + 1,
                        ln + 1
                    )
                })
                .collect::<Vec<_>>()
                .join("\n");
            a
        })
        .collect();

    for (both_mode, both_name) in [
        (crate::theme::ThemeMode::Dark, "dark"),
        (crate::theme::ThemeMode::Light, "light"),
    ] {
        app_entity
            .update(cx, |app, cx| {
                qa_reset(app, cx);
                app.project_chrome_scroll
                    .set_offset(gpui::point(px(0.0), px(0.0)));
                app.set_theme_mode(both_mode, cx);
                let dev_id = app.host_alert_device_id();
                app.surface_state.set_host_resources(
                    &dev_id,
                    Some(crate::ui_components::nara::HostResourcesSnapshot {
                        host_name: Some("QA MacBook".to_string()),
                        cpu_busy_ratio: Some(0.95),
                        overloaded: true,
                        pressure_kind: Some(crate::ui_components::nara::HostPressureKind::Cpu),
                        memory_total_bytes: None,
                        memory_used_bytes: None,
                        disk_free_bytes: None,
                        disk_low: false,
                        waiting_tasks_count: Some(2),
                    }),
                    chrono::Utc::now().timestamp_millis(),
                );
                app.thread_pane.update(cx, |pane, cx| {
                    pane.pending_approvals = long_approvals.clone();
                    pane.question_dock.active_payload = free_text_payload.clone();
                    pane.set_composer_prefill(multiline_draft, cx);
                    cx.notify();
                });
            })
            .map_err(|e| e.to_string())?;
        resize_min_window(window, app_entity, 400.0, 380.0, cx).await?;
        let both_lbl = format!("400x380-both-{both_name}");
        let host_snap = capture_min_frame(
            window,
            &format!("fix-400x380-host-alert-and-both-{both_name}"),
            qa_dir,
            cx,
        )?;
        host_snap.assert_fully_visible("project-tab-chat", 380.0, &both_lbl)?;
        host_snap.assert_fully_visible("project-header-delete-btn", 380.0, &both_lbl)?;
        host_snap.assert_fully_visible("thread-composer-card", 380.0, &both_lbl)?;
        host_snap.assert_fully_visible("thread-send-btn", 380.0, &both_lbl)?;
        let pane_h = host_snap
            .require("thread-pane", &both_lbl)
            .map(|n| f32::from(n.bounds.size.height))?;
        let approvals_h = host_snap
            .require("thread-pending-approvals-dock", &both_lbl)
            .map(|n| f32::from(n.bounds.size.height))?;
        let cap_45 = pane_h * crate::theme::spacing::THREAD_ACTIONS_FRACTION;
        if approvals_h > cap_45 + 1.0 {
            return Err(format!(
                "{both_lbl}: approvals dock {approvals_h:.1}px > 45% cap {cap_45:.1}px (pane_h={pane_h:.1})"
            ));
        }
        host_snap.require("thread-stacked-cards-scroll", &both_lbl)?;
        if both_mode == crate::theme::ThemeMode::Dark {
            let chrome_max = app_entity
                .read_with(cx, |app, _| app.project_chrome_scroll.max_offset())
                .map_err(|e| e.to_string())?;
            if f32::from(chrome_max.height) <= 0.0 {
                return Err("400x380 project-chrome-scroll must scroll to host alert".to_string());
            }
            let chrome_top = host_snap
                .require("project-chrome-scroll", &both_lbl)
                .map(|n| f32::from(n.bounds.top()))?;
            let alert_top = host_snap
                .require("host-alert-more", &both_lbl)
                .map(|n| f32::from(n.bounds.top()))?;
            let scroll_y =
                -((alert_top - chrome_top - 4.0).clamp(0.0, f32::from(chrome_max.height)));
            app_entity
                .update(cx, |app, cx| {
                    app.project_chrome_scroll
                        .set_offset(gpui::point(px(0.0), px(scroll_y)));
                    cx.notify();
                })
                .map_err(|e| e.to_string())?;
            settle_min_window(window, cx)?;
            let chrome_snap =
                capture_min_frame(window, "r1-400x380-chrome-host-alert-dark", qa_dir, cx)?;
            chrome_snap.assert_fully_visible(
                "host-alert-more",
                380.0,
                "400x380-chrome-host-alert",
            )?;
            app_entity
                .update(cx, |app, cx| {
                    app.project_chrome_scroll
                        .set_offset(gpui::point(px(0.0), px(0.0)));
                    cx.notify();
                })
                .map_err(|e| e.to_string())?;
            settle_min_window(window, cx)?;
        }
    }
    app_entity
        .update(cx, |app, cx| {
            app.set_theme_mode(crate::theme::ThemeMode::Dark, cx);
            app.thread_pane.update(cx, |pane, cx| {
                pane.pending_approvals = long_approvals.clone();
                pane.question_dock.active_payload = free_text_payload.clone();
                pane.set_composer_prefill(multiline_draft, cx);
                cx.notify();
            });
        })
        .map_err(|e| e.to_string())?;
    settle_min_window(window, cx)?;

    let (app_max_off, _) = app_entity
        .read_with(cx, |app, cx| {
            let p = app.thread_pane.read(cx);
            (
                p.approvals_scroll_handle.max_offset(),
                p.approvals_scroll_handle.bounds(),
            )
        })
        .map_err(|e| e.to_string())?;
    app_entity
        .update(cx, |app, cx| {
            app.thread_pane.update(cx, |pane, cx| {
                pane.approvals_scroll_handle
                    .set_offset(gpui::point(px(0.0), -app_max_off.height));
                cx.notify();
            });
        })
        .map_err(|e| e.to_string())?;
    settle_min_window(window, cx)?;
    let app_bot_snap = capture_min_frame(window, "fix-400x380-4approvals-bottom-dark", qa_dir, cx)?;
    if f32::from(app_max_off.height) <= 0.0 {
        return Err("400x380 4 approvals must scroll vertically".to_string());
    }
    app_bot_snap.assert_fully_visible(
        "thread-inline-approve-3",
        380.0,
        "400x380-4approvals-bottom-approve3",
    )?;
    app_bot_snap.assert_fully_visible(
        "thread-inline-reject-3",
        380.0,
        "400x380-4approvals-bottom-reject3",
    )?;

    let toggle_pt = app_bot_snap
        .find("thread-pending-approvals-toggle")
        .map(|n| gpui::point(n.bounds.center().x, n.bounds.center().y))
        .ok_or_else(|| "400x380 toggle missing".to_string())?;
    let click_at = |window: AnyWindowHandle,
                    pt: gpui::Point<gpui::Pixels>,
                    cx: &mut AsyncApp|
     -> Result<(), String> {
        window
            .update(cx, |_, win, cx| {
                win.observe_dispatch_event(
                    gpui::PlatformInput::MouseDown(gpui::MouseDownEvent {
                        button: gpui::MouseButton::Left,
                        position: pt,
                        modifiers: gpui::Modifiers::default(),
                        click_count: 1,
                        first_mouse: false,
                    }),
                    cx,
                );
                win.observe_dispatch_event(
                    gpui::PlatformInput::MouseUp(gpui::MouseUpEvent {
                        button: gpui::MouseButton::Left,
                        position: pt,
                        modifiers: gpui::Modifiers::default(),
                        click_count: 1,
                    }),
                    cx,
                );
                win.refresh();
                win.draw(cx).clear();
            })
            .map_err(|e| e.to_string())
    };
    click_at(window, toggle_pt, cx)?;
    let click1_col = app_entity
        .read_with(cx, |app, cx| {
            app.thread_pane.read(cx).pending_approvals_collapsed
        })
        .map_err(|e| e.to_string())?;
    click_at(window, toggle_pt, cx)?;
    let click2_col = app_entity
        .read_with(cx, |app, cx| {
            app.thread_pane.read(cx).pending_approvals_collapsed
        })
        .map_err(|e| e.to_string())?;
    if !click1_col || click2_col {
        return Err(format!(
            "approvals toggle click failed: c1={click1_col} c2={click2_col}"
        ));
    }
    let key_toggle = |window: AnyWindowHandle,
                      app_entity: &Entity<DeskApp>,
                      key: &str,
                      cx: &mut AsyncApp|
     -> Result<bool, String> {
        let focus = app_entity
            .read_with(cx, |app, cx| {
                app.thread_pane
                    .read(cx)
                    .pending_approvals_toggle_focus
                    .clone()
            })
            .map_err(|e| e.to_string())?;
        window
            .update(cx, |_, win, cx| {
                focus.focus(win);
                win.draw(cx).clear();
                win.dispatch_keystroke(gpui::Keystroke::parse(key).expect("toggle key"), cx);
                win.refresh();
                win.draw(cx).clear();
            })
            .map_err(|e| e.to_string())?;
        app_entity
            .read_with(cx, |app, cx| {
                app.thread_pane.read(cx).pending_approvals_collapsed
            })
            .map_err(|e| e.to_string())
    };
    let enter_col = key_toggle(window, app_entity, "enter", cx)?;
    let space_col = key_toggle(window, app_entity, "space", cx)?;
    if !enter_col || space_col {
        return Err(format!(
            "approvals toggle keyboard failed: enter={enter_col} space={space_col}"
        ));
    }

    let (q_max_off, stack_max_off) = app_entity
        .update(cx, |app, cx| {
            app.thread_pane.update(cx, |p, _| {
                let h = p.question_dock.scroll_handle(&dock_key);
                (h.max_offset(), p.stacked_cards_scroll_handle.max_offset())
            })
        })
        .map_err(|e| e.to_string())?;
    app_entity
        .update(cx, |app, cx| {
            app.thread_pane.update(cx, |pane, cx| {
                pane.stacked_cards_scroll_handle
                    .set_offset(gpui::point(px(0.0), -stack_max_off.height));
                pane.question_dock
                    .scroll_handle(&dock_key)
                    .set_offset(gpui::point(px(0.0), -q_max_off.height));
                cx.notify();
            });
        })
        .map_err(|e| e.to_string())?;
    settle_min_window(window, cx)?;
    let q_well_snap = capture_min_frame(window, "fix-400x380-qdock-well-bottom-dark", qa_dir, cx)?;
    let well_id = format!("qdock-well-{}", dock_key.dom_slug());
    if f32::from(q_max_off.height) <= 0.0 || f32::from(stack_max_off.height) <= 0.0 {
        return Err(format!(
            "400x380 stacked+qdock must scroll (stack_max={:.1} q_max={:.1})",
            f32::from(stack_max_off.height),
            f32::from(q_max_off.height)
        ));
    }
    q_well_snap.assert_fully_visible(&well_id, 380.0, "400x380-qdock-well-scrolled")?;
    q_well_snap.assert_fully_visible(&submit_id, 380.0, "400x380-qdock-submit-scrolled")?;

    app_entity
        .update(cx, |app, cx| {
            qa_reset(app, cx);
            app.thread_pane.update(cx, |pane, cx| {
                pane.pending_approvals = long_approvals.clone();
                pane.pending_scroll_into_send_check();
                pane.items.push(crate::thread_pane::ThreadItemView {
                    id: "qa-tall-sent-msg".to_string(),
                    badge: "나".to_string(),
                    role_kind: crate::thread_pane::ThreadRoleKind::User,
                    body: (0..10)
                        .map(|i| format!("전송 메시지 가림 확인 줄 #{}", i + 1))
                        .collect::<Vec<_>>()
                        .join("\n"),
                    meta: None,
                    error_summary: None,
                    file_evidence: None,
                    genui_blocks: None,
                });
                let count = pane.items.len();
                pane.list_state.reset(count);
                pane.list_state
                    .scroll_to_reveal_item(count.saturating_sub(1));
                cx.notify();
            });
        })
        .map_err(|e| e.to_string())?;
    settle_min_window(window, cx)?;
    let auto_col = app_entity
        .read_with(cx, |app, cx| {
            app.thread_pane.read(cx).pending_approvals_collapsed
        })
        .map_err(|e| e.to_string())?;
    if !auto_col {
        return Err(
            "400x380 send-check must auto-collapse approvals when tall user msg is obscured"
                .to_string(),
        );
    }
    let auto_snap = capture_min_frame(window, "fix-400x380-after-send-dark", qa_dir, cx)?;
    auto_snap.assert_fully_visible(
        "thread-pending-approvals-toggle",
        380.0,
        "400x380 auto-collapsed toggle",
    )?;
    app_entity
        .update(cx, |app, cx| {
            app.thread_pane.update(cx, |pane, cx| {
                pane.pending_approvals.clear();
                pane.pending_approvals_collapsed = false;
                cx.notify();
            });
        })
        .map_err(|e| e.to_string())?;
    settle_min_window(window, cx)?;
    let zero_snap = capture_min_frame(window, "fix-400x380-zero-dark", qa_dir, cx)?;
    if zero_snap.find("thread-pending-approvals-dock").is_some() {
        return Err("400x380 empty approvals dock must be removed".to_string());
    }

    let reset_ok = cx
        .new(|cx| {
            let mut pane = crate::thread_pane::ThreadPane::new(
                cx,
                Arc::new(|_| {}),
                Arc::new(|| {}),
                Arc::new(|| {}),
            );
            pane.pending_approvals_collapsed = true;
            pane.pending_approvals = long_approvals.clone();
            pane.pending_scroll_into_send_check();
            pane.begin_session_load("r1-session-b");
            pane
        })
        .map_err(|e| e.to_string())?
        .read_with(cx, |pane, _| !pane.pending_approvals_collapsed)
        .map_err(|e| e.to_string())?;
    if !reset_ok {
        return Err("begin_session_load must reset pending_approvals_collapsed".to_string());
    }

    resize_min_window(window, app_entity, 500.0, 500.0, cx).await?;
    app_entity
        .update(cx, |app, cx| {
            qa_reset(app, cx);
            app.set_theme_mode(crate::theme::ThemeMode::Dark, cx);
            app.thread_pane.update(cx, |pane, cx| {
                pane.question_dock.active_payload = free_text_payload.clone();
                pane.set_composer_prefill(multiline_draft, cx);
                pane.add_attachment_paths(&[sample_png.clone()], cx);
                pane.error_message = Some("긴 오류 확인 문구입니다. ".repeat(10));
                cx.notify();
            });
        })
        .map_err(|e| e.to_string())?;
    let att_500 = app_entity
        .read_with(cx, |app, cx| {
            app.thread_pane.read(cx).pending_attachments.len()
        })
        .map_err(|e| e.to_string())?;
    if att_500 != 1 {
        return Err(format!("500x500 expected 1 attachment, got {att_500}"));
    }
    settle_min_window(window, cx)?;
    let s500 = capture_min_frame(window, "r2-500x500-qdock-att-err-dark", qa_dir, cx)?;
    s500.assert_fully_visible("project-tab-chat", 500.0, "500x500-qdock-att-err")?;
    s500.assert_fully_visible("thread-attach-strip", 500.0, "500x500-qdock-att-err")?;
    s500.assert_fully_visible("thread-error-banner-scroll", 500.0, "500x500-qdock-att-err")?;
    s500.assert_fully_visible("thread-composer-card", 500.0, "500x500-qdock-att-err")?;
    s500.assert_fully_visible("thread-send-btn", 500.0, "500x500-qdock-att-err")?;

    let late_at = Some(
        std::time::Instant::now()
            - std::time::Duration::from_millis(
                crate::working_card::WORKING_LATE_THRESHOLD_MS + 1_000,
            ),
    );
    resize_min_window(window, app_entity, 400.0, 380.0, cx).await?;
    for (case_label, with_approval, with_qdock) in [
        ("r2-400x380-late-approval", true, false),
        ("r2-400x380-late-qdock", false, true),
    ] {
        app_entity
            .update(cx, |app, cx| {
                qa_reset(app, cx);
                app.set_theme_mode(crate::theme::ThemeMode::Dark, cx);
                app.thread_pane.update(cx, |pane, cx| {
                    pane.session_status = "running".to_string();
                    pane.working_started_at = late_at;
                    pane.working_last_activity_at = late_at;
                    if with_approval {
                        pane.pending_approvals = vec![sample_approval.clone()];
                    }
                    if with_qdock {
                        pane.question_dock.active_payload = free_text_payload.clone();
                    }
                    pane.set_composer_prefill(multiline_draft, cx);
                    cx.notify();
                });
            })
            .map_err(|e| e.to_string())?;
        settle_min_window(window, cx)?;
        let snap = capture_min_frame(window, case_label, qa_dir, cx)?;
        snap.assert_fully_visible("thread-composer-card", 380.0, case_label)?;
        snap.assert_fully_visible("thread-send-btn", 380.0, case_label)?;
        if with_qdock {
            snap.assert_fully_visible(&submit_id, 380.0, case_label)?;
        }
    }

    app_entity
        .update(cx, |app, cx| {
            qa_reset(app, cx);
            app.set_theme_mode(crate::theme::ThemeMode::Dark, cx);
            app.thread_pane.update(cx, |pane, cx| {
                pane.session_status = "failed".to_string();
                pane.items.push(crate::thread_pane::ThreadItemView {
                    id: "r2-failed-err".to_string(),
                    badge: "오류".to_string(),
                    role_kind: crate::thread_pane::ThreadRoleKind::Error,
                    body: "작업 실행이 실패했습니다. 다시 시도해 주세요.".to_string(),
                    meta: Some("E_TEST".to_string()),
                    error_summary: None,
                    file_evidence: None,
                    genui_blocks: None,
                });
                let count = pane.items.len();
                pane.list_state.reset(count);
                pane.pending_approvals = vec![sample_approval.clone()];
                pane.set_composer_prefill(multiline_draft, cx);
                cx.notify();
            });
        })
        .map_err(|e| e.to_string())?;
    settle_min_window(window, cx)?;
    let failed_snap = capture_min_frame(window, "r2-400x380-failed-approval-dark", qa_dir, cx)?;
    failed_snap.assert_fully_visible(
        "thread-failed-working-card-scroll",
        380.0,
        "r2-400x380-failed-approval",
    )?;
    failed_snap.assert_fully_visible("thread-send-btn", 380.0, "r2-400x380-failed-approval")?;

    app_entity
        .update(cx, |app, cx| {
            qa_reset(app, cx);
            app.set_theme_mode(crate::theme::ThemeMode::Dark, cx);
            app.thread_pane.update(cx, |pane, cx| {
                pane.pending_approvals = long_approvals.clone();
                pane.question_dock.active_payload = free_text_payload.clone();
                pane.set_composer_prefill(multiline_draft, cx);
                cx.notify();
            });
        })
        .map_err(|e| e.to_string())?;
    settle_min_window(window, cx)?;
    app_entity
        .update(cx, |app, cx| {
            app.surface_state.connection.connected = false;
            app.thread_pane.update(cx, |pane, cx| {
                pane.connected = false;
                cx.notify();
            });
        })
        .map_err(|e| e.to_string())?;
    settle_min_window(window, cx)?;
    let offline_both_snap = capture_min_frame(window, "r2-400x380-offline-both-dark", qa_dir, cx)?;
    let off_pane_h = offline_both_snap
        .require("thread-pane", "r2-400x380-offline-both")
        .map(|n| f32::from(n.bounds.size.height))?;
    let off_app_h = offline_both_snap
        .require("thread-pending-approvals-dock", "r2-400x380-offline-both")
        .map(|n| f32::from(n.bounds.size.height))?;
    if off_app_h > off_pane_h * crate::theme::spacing::THREAD_ACTIONS_FRACTION + 1.0 {
        return Err(format!(
            "r2-400x380-offline-both: approvals {off_app_h:.1}px > 45% of {off_pane_h:.1}px"
        ));
    }
    offline_both_snap.assert_fully_visible("thread-send-btn", 380.0, "r2-400x380-offline-both")?;

    let send_wheel = |window: AnyWindowHandle,
                      pt: gpui::Point<gpui::Pixels>,
                      dy_px: f32,
                      cx: &mut AsyncApp|
     -> Result<(), String> {
        window
            .update(cx, |_, win, cx| {
                win.observe_dispatch_event(
                    gpui::PlatformInput::ScrollWheel(gpui::ScrollWheelEvent {
                        position: pt,
                        delta: gpui::ScrollDelta::Pixels(gpui::point(px(0.0), px(dy_px))),
                        modifiers: gpui::Modifiers::default(),
                        touch_phase: gpui::TouchPhase::Moved,
                    }),
                    cx,
                );
                win.refresh();
                win.draw(cx).clear();
            })
            .map_err(|e| e.to_string())
    };
    app_entity
        .update(cx, |app, cx| {
            qa_reset(app, cx);
            app.set_theme_mode(crate::theme::ThemeMode::Dark, cx);
            app.thread_pane.update(cx, |pane, cx| {
                pane.pending_approvals = long_approvals.clone();
                pane.question_dock.active_payload = free_text_payload.clone();
                pane.set_composer_prefill(multiline_draft, cx);
                cx.notify();
            });
        })
        .map_err(|e| e.to_string())?;
    settle_min_window(window, cx)?;
    let (inner_app_max, stack_max_wheel) = app_entity
        .read_with(cx, |app, cx| {
            let p = app.thread_pane.read(cx);
            (
                f32::from(p.approvals_scroll_handle.max_offset().height),
                f32::from(p.stacked_cards_scroll_handle.max_offset().height),
            )
        })
        .map_err(|e| e.to_string())?;
    if inner_app_max <= 10.0 || stack_max_wheel <= 0.0 {
        return Err(format!(
            "r2-wheel setup invalid: inner={inner_app_max:.1} outer={stack_max_wheel:.1}"
        ));
    }
    let outer_start = -stack_max_wheel / 2.0;
    app_entity
        .update(cx, |app, cx| {
            app.thread_pane.update(cx, |pane, cx| {
                pane.approvals_scroll_handle
                    .set_offset(gpui::point(px(0.0), px(-10.0)));
                pane.stacked_cards_scroll_handle
                    .set_offset(gpui::point(px(0.0), px(outer_start)));
                cx.notify();
            });
        })
        .map_err(|e| e.to_string())?;
    settle_min_window(window, cx)?;
    let wheel_snap = capture_min_frame(window, "r2-400x380-wheel-check", qa_dir, cx)?;
    let app_center = wheel_snap
        .require("thread-pending-approvals-scroll", "r2-wheel")
        .map(|n| gpui::point(n.bounds.center().x, n.bounds.center().y))?;
    send_wheel(window, app_center, 30.0, cx)?;
    let (approvals_after_y, outer_after_app_wheel) = app_entity
        .read_with(cx, |app, cx| {
            let pane = app.thread_pane.read(cx);
            (
                f32::from(pane.approvals_scroll_handle.offset().y),
                f32::from(pane.stacked_cards_scroll_handle.offset().y),
            )
        })
        .map_err(|e| e.to_string())?;
    if approvals_after_y.abs() > 0.5 || (outer_after_app_wheel - outer_start).abs() > 0.5 {
        return Err(format!(
            "r2-wheel: expected isolated approvals scroll (inner={approvals_after_y:.1} outer={outer_after_app_wheel:.1} start={outer_start:.1})"
        ));
    }

    app_entity
        .update(cx, |app, cx| {
            app.thread_pane.update(cx, |pane, cx| {
                pane.stacked_cards_scroll_handle
                    .set_offset(gpui::point(px(0.0), px(outer_start)));
                pane.question_dock
                    .scroll_handle(&dock_key)
                    .set_offset(gpui::point(px(0.0), px(0.0)));
                cx.notify();
            });
        })
        .map_err(|e| e.to_string())?;
    settle_min_window(window, cx)?;
    let q_wheel_base = capture_min_frame(window, "r2-400x380-q-wheel-base", qa_dir, cx)?;
    let q_scroll_id = format!("qdock-scroll-{}", dock_key.dom_slug());
    let q_center = q_wheel_base
        .require(&q_scroll_id, "r2-q-wheel")
        .map(|n| gpui::point(n.bounds.center().x, n.bounds.center().y))?;
    send_wheel(window, q_center, -24.0, cx)?;
    let (q_after_y, outer_after_q_wheel) = app_entity
        .update(cx, |app, cx| {
            app.thread_pane.update(cx, |p, _| {
                (
                    f32::from(p.question_dock.scroll_handle(&dock_key).offset().y),
                    f32::from(p.stacked_cards_scroll_handle.offset().y),
                )
            })
        })
        .map_err(|e| e.to_string())?;
    if q_after_y >= -0.5 || (outer_after_q_wheel - outer_start).abs() > 0.5 {
        return Err(format!(
            "r2-q-wheel: expected isolated qdock scroll (q_y={q_after_y:.1} outer_y={outer_after_q_wheel:.1} outer_base={outer_start:.1})"
        ));
    }

    for (mode, mname) in [
        (crate::theme::ThemeMode::Dark, "dark"),
        (crate::theme::ThemeMode::Light, "light"),
    ] {
        app_entity
            .update(cx, |app, cx| {
                qa_reset(app, cx);
                app.set_theme_mode(mode, cx);
                app.thread_pane.update(cx, |pane, cx| {
                    pane.pending_approvals.clear();
                    pane.question_dock.active_payload = free_text_payload.clone();
                    pane.set_composer_prefill(multiline_draft, cx);
                    cx.notify();
                });
            })
            .map_err(|e| e.to_string())?;
        resize_min_window(window, app_entity, 640.0, 560.0, cx).await?;
        app_entity
            .update(cx, |app, cx| {
                app.thread_pane.update(cx, |pane, cx| {
                    pane.pending_approvals.clear();
                    pane.question_dock.active_payload = free_text_payload.clone();
                    pane.question_dock
                        .scroll_handle(&dock_key)
                        .set_offset(gpui::point(px(0.0), px(0.0)));
                    pane.set_composer_prefill(multiline_draft, cx);
                    cx.notify();
                });
            })
            .map_err(|e| e.to_string())?;
        settle_min_window(window, cx)?;
        let s640_q = capture_min_frame(window, &format!("fix-640x560-qdock-{mname}"), qa_dir, cx)?;
        s640_q.require(&well_id, &format!("640x560-q-{mname} free-text well"))?;
        let header_id = format!("qdock-header-{}", dock_key.dom_slug());
        s640_q.assert_fully_visible("project-tab-chat", 560.0, &format!("640x560-q-{mname}"))?;
        s640_q.assert_fully_visible(
            "project-header-delete-btn",
            560.0,
            &format!("640x560-q-{mname}"),
        )?;
        s640_q.assert_fully_visible(&header_id, 560.0, &format!("640x560-q-{mname}"))?;
        s640_q.assert_fully_visible(&submit_id, 560.0, &format!("640x560-q-{mname}"))?;
        s640_q.assert_fully_visible(
            "thread-composer-card",
            560.0,
            &format!("640x560-q-{mname}"),
        )?;
        s640_q.assert_fully_visible("thread-send-btn", 560.0, &format!("640x560-q-{mname}"))?;
        let card_h_q = s640_q
            .require(&card_id, &format!("640x560-q-{mname}"))
            .map(|n| f32::from(n.bounds.size.height))?;
        if card_h_q < 180.0 {
            return Err(format!(
                "640x560-q-{mname}: qdock card squished h={card_h_q:.1}"
            ));
        }
        let body_id = format!("qdock-body-{}", dock_key.dom_slug());
        let opt1_id = format!("qdock-opt-{}-1", dock_key.dom_slug());
        let body_top_q = s640_q
            .require(&body_id, &format!("640x560-q-{mname}"))
            .map(|n| f32::from(n.bounds.top()))?;
        let opt0_top_q = s640_q
            .require(&opt0_id, &format!("640x560-q-{mname}"))
            .map(|n| f32::from(n.bounds.top()))?;
        if opt0_top_q - body_top_q < 24.0 {
            return Err(format!(
                "640x560-q-{mname}: question title scrolled/clipped (opt0_top={opt0_top_q:.1} body_top={body_top_q:.1})"
            ));
        }
        let q640_max_off = app_entity
            .update(cx, |app, cx| {
                app.thread_pane.update(cx, |p, _| {
                    p.question_dock.scroll_handle(&dock_key).max_offset()
                })
            })
            .map_err(|e| e.to_string())?;
        if f32::from(q640_max_off.height) <= 0.0 {
            return Err(format!(
                "640x560-q-{mname}: body with free-text well must scroll"
            ));
        }
        app_entity
            .update(cx, |app, cx| {
                app.thread_pane.update(cx, |pane, cx| {
                    pane.question_dock
                        .scroll_handle(&dock_key)
                        .set_offset(gpui::point(px(0.0), -q640_max_off.height));
                    cx.notify();
                });
            })
            .map_err(|e| e.to_string())?;
        settle_min_window(window, cx)?;
        let s640_q_bot = capture_min_frame(
            window,
            &format!("fix-640x560-qdock-bottom-{mname}"),
            qa_dir,
            cx,
        )?;
        let body_bot_q = s640_q_bot
            .require(&body_id, &format!("640x560-q-bot-{mname}"))
            .map(|n| (f32::from(n.bounds.top()), f32::from(n.bounds.bottom())))?;
        let opt1_bot_q = s640_q_bot
            .require(&opt1_id, &format!("640x560-q-bot-{mname}"))
            .map(|n| (f32::from(n.bounds.top()), f32::from(n.bounds.bottom())))?;
        let well_bot_q = s640_q_bot
            .require(&well_id, &format!("640x560-q-bot-{mname}"))
            .map(|n| (f32::from(n.bounds.top()), f32::from(n.bounds.bottom())))?;
        if opt1_bot_q.0 >= body_bot_q.1 || opt1_bot_q.1 <= body_bot_q.0 {
            return Err(format!(
                "640x560-q-bot-{mname}: last option unreachable after scroll ({opt1_bot_q:?} vs {body_bot_q:?})"
            ));
        }
        if well_bot_q.1 > body_bot_q.1 + 1.0 || well_bot_q.0 < body_bot_q.0 - 1.0 {
            return Err(format!(
                "640x560-q-bot-{mname}: free-text well not visible after scroll ({well_bot_q:?} vs {body_bot_q:?})"
            ));
        }
        app_entity
            .update(cx, |app, cx| {
                app.thread_pane.update(cx, |pane, cx| {
                    pane.question_dock
                        .scroll_handle(&dock_key)
                        .set_offset(gpui::point(px(0.0), px(0.0)));
                    cx.notify();
                });
            })
            .map_err(|e| e.to_string())?;

        app_entity
            .update(cx, |app, cx| {
                app.thread_pane.update(cx, |pane, cx| {
                    pane.pending_approvals = vec![sample_approval.clone()];
                    pane.question_dock.active_payload = free_text_payload.clone();
                    pane.set_composer_prefill(multiline_draft, cx);
                    cx.notify();
                });
            })
            .map_err(|e| e.to_string())?;
        settle_min_window(window, cx)?;
        let s640 = capture_min_frame(window, &format!("fix-640x560-both-{mname}"), qa_dir, cx)?;
        s640.require(
            "thread-stacked-cards-scroll",
            &format!("640x560-both-{mname}"),
        )?;
        let s640_pane_h = s640
            .require("thread-pane", &format!("640x560-both-{mname}"))
            .map(|n| f32::from(n.bounds.size.height))?;
        let s640_app_h = s640
            .require(
                "thread-pending-approvals-dock",
                &format!("640x560-both-{mname}"),
            )
            .map(|n| f32::from(n.bounds.size.height))?;
        if s640_app_h > s640_pane_h * crate::theme::spacing::THREAD_ACTIONS_FRACTION + 1.0 {
            return Err(format!(
                "640x560-both-{mname}: approvals {s640_app_h:.1}px > 45% of {s640_pane_h:.1}px"
            ));
        }
        s640.assert_fully_visible("thread-composer-card", 560.0, &format!("640x560-{mname}"))?;
        s640.assert_fully_visible("thread-send-btn", 560.0, &format!("640x560-{mname}"))?;
        let card_h_640 = s640
            .require(&card_id, &format!("640x560-{mname}"))
            .map(|n| f32::from(n.bounds.size.height))?;
        if card_h_640 < 180.0 {
            return Err(format!(
                "640x560-{mname}: qdock card squished h={card_h_640:.1}"
            ));
        }
        let (q640_b_max, s640_b_max) = app_entity
            .update(cx, |app, cx| {
                app.thread_pane.update(cx, |p, _| {
                    (
                        p.question_dock.scroll_handle(&dock_key).max_offset(),
                        p.stacked_cards_scroll_handle.max_offset(),
                    )
                })
            })
            .map_err(|e| e.to_string())?;
        app_entity
            .update(cx, |app, cx| {
                app.thread_pane.update(cx, |pane, cx| {
                    pane.stacked_cards_scroll_handle
                        .set_offset(gpui::point(px(0.0), -s640_b_max.height));
                    pane.question_dock
                        .scroll_handle(&dock_key)
                        .set_offset(gpui::point(px(0.0), -q640_b_max.height));
                    cx.notify();
                });
            })
            .map_err(|e| e.to_string())?;
        settle_min_window(window, cx)?;
        let s640_bot = capture_min_frame(
            window,
            &format!("r2-640x560-both-bottom-{mname}"),
            qa_dir,
            cx,
        )?;
        s640_bot.assert_fully_visible(&well_id, 560.0, &format!("640x560-both-bot-{mname}"))?;
        s640_bot.assert_fully_visible(&submit_id, 560.0, &format!("640x560-both-bot-{mname}"))?;
        s640_bot.assert_fully_visible(
            "thread-send-btn",
            560.0,
            &format!("640x560-both-bot-{mname}"),
        )?;
    }

    resize_min_window(window, app_entity, 640.0, 560.0, cx).await?;
    app_entity
        .update(cx, |app, cx| {
            qa_reset(app, cx);
            app.set_theme_mode(crate::theme::ThemeMode::Dark, cx);
            app.thread_pane.update(cx, |pane, cx| {
                pane.session_status = "running".to_string();
                pane.working_started_at = late_at;
                pane.working_last_activity_at = late_at;
                pane.question_dock.active_payload = free_text_payload.clone();
                pane.set_composer_prefill(multiline_draft, cx);
                cx.notify();
            });
        })
        .map_err(|e| e.to_string())?;
    settle_min_window(window, cx)?;
    let s640_late = capture_min_frame(window, "r2-640x560-late-qdock-dark", qa_dir, cx)?;
    s640_late.assert_fully_visible(&submit_id, 560.0, "r2-640x560-late-qdock")?;
    s640_late.assert_fully_visible("thread-send-btn", 560.0, "r2-640x560-late-qdock")?;

    let _ = fs::remove_file(&sample_png);
    app_entity
        .update(cx, |app, cx| {
            app.set_theme_mode(orig_mode, cx);
            app.surface_state.connection.connected = orig_conn;
            app.surface_state.host_resources = orig_host_resources;
            app.surface_state.host_alert_menu_open = false;
            app.center_mode = orig_center_mode;
            app.project_tab = orig_project_tab;
            app.thread_pending_questions = orig_pending_questions;
            app.thread_pane.update(cx, |pane, cx| {
                pane.connected = orig_thread_conn;
                pane.error_message = orig_error_message;
                pane.session_status = orig_session_status;
                pane.working_started_at = orig_working_started_at;
                pane.working_last_activity_at = orig_working_last_activity_at;
                pane.items = orig_items_saved;
                pane.list_state.reset(pane.items.len());
                pane.pending_approvals = orig_approvals;
                pane.folded_approvals.clear();
                pane.pending_approvals_collapsed = false;
                pane.inline_composer.clear();
                pane.question_dock.active_payload = orig_payload;
                pane.question_dock
                    .draft_mut(&dock_key)
                    .selected_by_question
                    .remove(&q0_id);
                pane.pending_attachments = orig_attachments;
                pane.set_composer_prefill(&orig_draft, cx);
                pane.layout_probe = prev_probe;
                cx.notify();
            });
        })
        .map_err(|e| e.to_string())?;
    resize_min_window(
        window,
        app_entity,
        f32::from(orig_size.width),
        f32::from(orig_size.height),
        cx,
    )
    .await?;
    Ok(())
}

#[path = "support/mcp_install_names.rs"]
mod mcp_install_names;

async fn run_journey(
    cx: &mut AsyncApp,
    window: AnyWindowHandle,
    app_entity: &Entity<DeskApp>,
    backend: &Arc<BackendController>,
    ui_tx: &async_channel::Sender<BackendMsg>,
    endpoint: (&str, &str),
    dirs: (&Path, &Path),
) -> Result<(), String> {
    let (base_url, project_id) = endpoint;
    let (workspace_dir, logs_dir) = dirs;
    let sid_other =
        create_supervised_session(base_url, project_id, workspace_dir, "미접촉 대조 세션")?;
    let sid_keep =
        create_supervised_session(base_url, project_id, workspace_dir, "유지 선택 세션")?;

    wait_for(
        cx,
        "initial sessions loaded in DeskApp",
        WAIT_TIMEOUT,
        |cx| {
            app_entity
                .read_with(cx, |app, _| {
                    app.sessions_meta.contains_key(&sid_keep)
                        && app.sessions_meta.contains_key(&sid_other)
                })
                .map_err(|e| e.to_string())
        },
    )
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
        (0, 0),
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
            let settled = app_entity
                .read_with(cx, |app, cx| {
                    let p = app.inbox_pane.read(cx);
                    p.status_notice.is_some() || p.error_message.is_some()
                })
                .map_err(|e| e.to_string())?;
            Ok(!in_inbox && !in_thread && settled)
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

    let sid_two =
        create_supervised_session(base_url, project_id, workspace_dir, "변경 및 2문항 세션")?;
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
    wait_for_dock_question_active(cx, app_entity, &sid_two, "req-q-change-1").await?;

    let change_meta = find_thread_question_meta(app_entity, "req-q-change-1", cx)?
        .ok_or_else(|| "missing req-q-change-1 in thread_pane".to_string())?;
    verify_question_dock_rendered(window, app_entity, &change_meta, 0, false, false, cx)?;

    let two_normal_draft = "연속 질문 중 보존할 일반 초안";
    app_entity
        .update(cx, |app, cx| {
            app.thread_pane.update(cx, |pane, cx| {
                pane.set_composer_prefill(two_normal_draft, cx);
            });
        })
        .map_err(|e| e.to_string())?;
    verify_normal_composer_draft(
        app_entity,
        two_normal_draft,
        "before two-question submit",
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

    select_dock_option_via_keyboard(window, app_entity, &change_meta, 0, 1, cx)?;
    focus_dock_card_via_tab(window, app_entity, cx)?;
    let change_dispatched = window
        .update(cx, |_, win, cx| {
            win.dispatch_keystroke(keystroke("enter", false), cx);
            win.refresh();
            win.draw(cx).clear();
            let app = app_entity.read(cx);
            app.thread_pane.read(cx).question_dock.is_submitting()
                || app
                    .thread_question_drafts
                    .is_in_flight(&change_meta.session_id, &change_meta.request_id)
                || !dock_is_active_for(app, "req-q-change-1", cx)
        })
        .map_err(|e| format!("submit req-q-change-1 via dock keyboard: {e}"))?;
    if !change_dispatched {
        return Err("question dock Enter did not dispatch req-q-change-1".to_string());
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
    wait_for_dock_question_active(cx, app_entity, &sid_two, "req-q-second-2").await?;

    let second_meta = find_thread_question_meta(app_entity, "req-q-second-2", cx)?
        .ok_or_else(|| "missing req-q-second-2 in thread_pane".to_string())?;
    verify_question_dock_rendered(window, app_entity, &second_meta, 0, false, false, cx)?;
    select_dock_option_via_keyboard(window, app_entity, &second_meta, 0, 0, cx)?;
    focus_dock_card_via_tab(window, app_entity, cx)?;
    let second_dispatched = window
        .update(cx, |_, win, cx| {
            win.dispatch_keystroke(keystroke("enter", false), cx);
            win.refresh();
            win.draw(cx).clear();
            let app = app_entity.read(cx);
            app.thread_pane.read(cx).question_dock.is_submitting()
                || app
                    .thread_question_drafts
                    .is_in_flight(&second_meta.session_id, &second_meta.request_id)
                || !dock_is_active_for(app, "req-q-second-2", cx)
        })
        .map_err(|e| format!("submit req-q-second-2 via dock keyboard: {e}"))?;
    if !second_dispatched {
        return Err("question dock Enter did not dispatch req-q-second-2".to_string());
    }

    wait_for(
        cx,
        "req-q-second-2 cleared from both panes",
        WAIT_TIMEOUT,
        |cx| {
            let in_inbox = find_inbox_question_meta(app_entity, "req-q-second-2", cx)?.is_some();
            let in_thread = find_thread_question_meta(app_entity, "req-q-second-2", cx)?.is_some();
            let in_dock = app_entity
                .read_with(cx, |app, cx| dock_is_active_for(app, "req-q-second-2", cx))
                .map_err(|e| e.to_string())?;
            Ok(!in_inbox && !in_thread && !in_dock)
        },
    )
    .await?;
    verify_normal_composer_draft(
        app_entity,
        two_normal_draft,
        "after two-question answers completed",
        cx,
    )?;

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
        return Err(format!(
            "unexpected two-question provider reply log: {two_log:?}"
        ));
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
    wait_for_dock_question_active(cx, app_entity, &sid_custom, "req-q-custom-1").await?;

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
    let custom_dock_key = dock_key_for(&custom_meta);
    let normal_composer_draft = "질문과 분리된 일반 입력 초안";
    app_entity
        .update(cx, |app, cx| {
            app.thread_pane.update(cx, |pane, cx| {
                pane.set_composer_prefill(normal_composer_draft, cx);
            });
        })
        .map_err(|e| e.to_string())?;
    verify_normal_composer_draft(app_entity, normal_composer_draft, "before dock edit", cx)?;

    verify_question_dock_rendered(window, app_entity, &custom_meta, 0, false, false, cx)?;
    #[cfg(feature = "gallery-observe")]
    verify_min_window_project_thread_frames(cx, window, app_entity, &custom_meta, workspace_dir)
        .await?;
    select_dock_option_via_keyboard(window, app_entity, &custom_meta, 0, 0, cx)?;
    focus_dock_card_via_tab(window, app_entity, cx)?;
    window
        .update(cx, |_, win, cx| -> Result<(), String> {
            win.dispatch_keystroke(keystroke("enter", false), cx);
            win.refresh();
            win.draw(cx).clear();
            let app = app_entity.read(cx);
            let pane = app.thread_pane.read(cx);
            if pane.question_dock.draft_for(&custom_dock_key).current_index != 1 {
                return Err("Enter on step 0 did not advance question dock to step 1".to_string());
            }
            Ok(())
        })
        .map_err(|e| format!("advance dock to step 1: {e}"))??;

    verify_question_dock_rendered(window, app_entity, &custom_meta, 1, true, false, cx)?;
    focus_dock_card_via_tab(window, app_entity, cx)?;
    window
        .update(cx, |_, win, cx| -> Result<(), String> {
            win.dispatch_keystroke(keystroke("enter", false), cx);
            win.refresh();
            win.draw(cx).clear();
            let app = app_entity.read(cx);
            let pane = app.thread_pane.read(cx);
            if pane.question_dock.is_submitting()
                || app
                    .thread_question_drafts
                    .is_in_flight(&custom_meta.session_id, &custom_meta.request_id)
            {
                return Err("empty custom input must not submit".to_string());
            }
            if pane.question_dock.draft_for(&custom_dock_key).current_index != 1 {
                return Err("empty custom input submit must stay on step 1".to_string());
            }
            Ok(())
        })
        .map_err(|e| format!("verify empty dock step 1 blocked: {e}"))??;

    focus_dock_input_via_tab(window, app_entity, cx)?;
    window
        .update(cx, |_, win, cx| -> Result<(), String> {
            let pane_card = app_entity
                .read(cx)
                .thread_pane
                .read(cx)
                .question_dock_focus_handle
                .clone();
            let pane_input = app_entity
                .read(cx)
                .thread_pane
                .read(cx)
                .question_dock_input_focus_handle
                .clone();
            let pane_composer = app_entity
                .read(cx)
                .thread_pane
                .read(cx)
                .focus_handle
                .clone();
            if !pane_input.is_focused(win) {
                return Err("expected qdock-input focused before Shift+Tab exit".to_string());
            }
            win.dispatch_keystroke(keystroke_with_shift("tab"), cx);
            win.refresh();
            win.draw(cx).clear();
            if !pane_card.is_focused(win) {
                return Err("Shift+Tab from qdock-input must focus qdock-card".to_string());
            }
            if app_entity.read(cx).thread_pane.read(cx).in_question_dock_input() {
                return Err(
                    "Shift+Tab from qdock-input must clear question_dock_input_focused".to_string(),
                );
            }
            win.dispatch_keystroke(keystroke("1", false), cx);
            win.refresh();
            win.draw(cx).clear();
            let selected = app_entity
                .read(cx)
                .thread_pane
                .read(cx)
                .question_dock
                .draft_for(&custom_dock_key)
                .selected_ids("q1")
                .to_vec();
            if selected != vec!["q1_o0".to_string()] {
                return Err(format!(
                    "numeric shortcut 1 must work after Shift+Tab from qdock-input, got {selected:?}"
                ));
            }
            win.dispatch_keystroke(keystroke("tab", false), cx);
            win.refresh();
            win.draw(cx).clear();
            if !pane_input.is_focused(win) {
                return Err("Tab from qdock-card must return focus to qdock-input".to_string());
            }
            win.dispatch_keystroke(keystroke("tab", false), cx);
            win.refresh();
            win.draw(cx).clear();
            if pane_input.is_focused(win) {
                return Err("Tab from qdock-input must leave qdock-input".to_string());
            }
            if app_entity.read(cx).thread_pane.read(cx).in_question_dock_input() {
                return Err(
                    "Tab from qdock-input must clear question_dock_input_focused".to_string(),
                );
            }
            focus_handle_via_tab(win, app_entity, &pane_composer, "normal-composer", cx)?;
            if app_entity.read(cx).thread_pane.read(cx).in_question_dock_input() {
                return Err(
                    "normal composer focus must keep question_dock_input_focused false".to_string(),
                );
            }
            win.dispatch_keystroke(keystroke("a", true), cx);
            win.refresh();
            win.draw(cx).clear();
            let app = app_entity.read(cx);
            let pane = app.thread_pane.read(cx);
            if pane.composer.selected_text().as_deref() != Some(normal_composer_draft) {
                return Err(format!(
                    "Cmd+A after Tab to normal composer must select normal draft, got {:?}",
                    pane.composer.selected_text()
                ));
            }
            if pane.question_dock_composer.selected_text().is_some() {
                return Err(
                    "Cmd+A in normal composer must not select question dock composer".to_string(),
                );
            }
            Ok(())
        })
        .map_err(|e| format!("verify qdock-input Tab/Shift+Tab exit: {e}"))??;
    verify_normal_composer_draft(
        app_entity,
        normal_composer_draft,
        "after qdock-input Tab/Shift+Tab exit",
        cx,
    )?;

    let line_one = "포트만 8080 유지";
    let line_two = "로그 레벨은 유지";
    let expected_custom = format!("{line_one}\n{line_two}");

    focus_dock_input_via_tab(window, app_entity, cx)?;
    window
        .update(cx, |_, win, cx| {
            for ch in line_one.chars() {
                win.dispatch_keystroke(text_keystroke(ch), cx);
            }
            win.draw(cx).clear();
            win.dispatch_keystroke(keystroke_with_shift("enter"), cx);
            win.draw(cx).clear();
            for ch in line_two.chars() {
                win.dispatch_keystroke(text_keystroke(ch), cx);
            }
            win.draw(cx).clear();
        })
        .map_err(|e| format!("type multiline custom answer in dock: {e}"))?;

    let (drafted_custom, composer_custom) = app_entity
        .read_with(cx, |app, cx| {
            let pane = app.thread_pane.read(cx);
            (
                pane.question_dock
                    .draft_for(&custom_dock_key)
                    .free_text("q1")
                    .to_string(),
                pane.question_dock_composer.text().to_string(),
            )
        })
        .map_err(|e| e.to_string())?;
    if drafted_custom != expected_custom || composer_custom != expected_custom {
        return Err(format!(
            "multiline custom draft mismatch: expected {expected_custom:?}, draft={drafted_custom:?} composer={composer_custom:?}"
        ));
    }
    verify_normal_composer_draft(
        app_entity,
        normal_composer_draft,
        "after typing multiline dock answer",
        cx,
    )?;

    let valid_origin = app_entity
        .read_with(cx, |app, cx| app.thread_pane.read(cx).draft_origin())
        .map_err(|e| e.to_string())?;
    let valid_client = backend
        .client_slot
        .lock()
        .expect("client_slot")
        .clone()
        .ok_or_else(|| "missing connected DeskClient".to_string())?;
    let bad_client =
        DeskClient::new(DeskConfig::new(base_url, BAD_RETRY_TOKEN).map_err(|e| e.to_string())?)
            .map_err(|e| e.to_string())?;
    *backend.client_slot.lock().expect("client_slot") = Some(bad_client);

    window
        .update(cx, |_, win, cx| {
            win.dispatch_keystroke(keystroke("enter", false), cx);
            win.draw(cx).clear();
        })
        .map_err(|e| format!("dispatch failing dock Enter submit: {e}"))?;
    verify_normal_composer_draft(
        app_entity,
        normal_composer_draft,
        "immediately after failing dock Enter",
        cx,
    )?;

    wait_for(
        cx,
        "failed respond returns inline error while preserving multiline draft",
        WAIT_TIMEOUT,
        |cx| {
            app_entity
                .read_with(cx, |app, cx| {
                    let pane = app.thread_pane.read(cx);
                    !app.thread_question_drafts
                        .is_in_flight(&sid_custom, "req-q-custom-1")
                        && !pane.question_dock.is_submitting()
                        && pane
                            .question_dock
                            .draft_for(&custom_dock_key)
                            .inline_error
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
            let dock_draft = thread.question_dock.draft_for(&custom_dock_key);
            FailedDirectEntrySnapshot {
                still_in_thread: dock_is_active_for(app, "req-q-custom-1", cx),
                still_in_inbox: inbox
                    .question_metas
                    .values()
                    .any(|m| m.request_id == "req-q-custom-1"),
                preserved_text: (dock_draft.free_text("q1") == expected_custom
                    && thread.question_dock_composer.text() == expected_custom)
                    .then(|| thread.question_dock_composer.text().to_string()),
                thread_inline_error: dock_draft.inline_error.clone(),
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
            "error must preserve dock card and multiline draft: thread={} inbox={} text={:?}",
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
    let conflict_reference = SessionQuestionRespondError::from_desk_error(&DeskError::HttpStatus {
        status: 409,
        message: r#"{"error":{"code":"request_already_settled","message":"already settled"}}"#
            .to_string(),
    });
    let auth_retry_error = failed_snapshot
        .thread_inline_error
        .ok_or_else(|| "missing dock inline error after 401 submit".to_string())?;
    verify_failed_direct_entry_status(
        "dock_inline_error",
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
    verify_question_dock_rendered(window, app_entity, &custom_meta, 1, true, true, cx)?;
    backend.refresh_snapshot();
    wait_for(
        cx,
        "valid client draft origin restored before retry",
        WAIT_TIMEOUT,
        |cx| {
            app_entity
                .read_with(cx, |app, cx| {
                    app.thread_pane.read(cx).draft_origin() == valid_origin
                })
                .map_err(|e| e.to_string())
        },
    )
    .await?;
    let retry_normal_draft = "재시도 후에도 보존할 일반 초안";
    app_entity
        .update(cx, |app, cx| {
            app.thread_pane.update(cx, |pane, cx| {
                pane.set_composer_prefill(retry_normal_draft, cx);
            });
        })
        .map_err(|e| e.to_string())?;
    verify_normal_composer_draft(
        app_entity,
        retry_normal_draft,
        "before retry dock submit",
        cx,
    )?;
    focus_dock_input_via_tab(window, app_entity, cx)?;

    let retried_submit = window
        .update(cx, |_, win, cx| -> bool {
            win.dispatch_keystroke(keystroke("enter", false), cx);
            win.draw(cx).clear();
            let app = app_entity.read(cx);
            app.thread_pane.read(cx).question_dock.is_submitting()
                || app
                    .thread_question_drafts
                    .is_in_flight(&sid_custom, "req-q-custom-1")
                || !dock_is_active_for(app, "req-q-custom-1", cx)
        })
        .map_err(|e| format!("dispatch retry dock Enter submit: {e}"))?;
    if !retried_submit {
        let diag = format_surface_diag(window, app_entity, &sid_custom, "req-q-custom-1", cx)?;
        return Err(format!(
            "failed to trigger retry Enter on question dock input: {diag}"
        ));
    }

    wait_for(
        cx,
        "retried custom answer cleared from both panes",
        WAIT_TIMEOUT,
        |cx| {
            let in_inbox = find_inbox_question_meta(app_entity, "req-q-custom-1", cx)?.is_some();
            let in_thread = find_thread_question_meta(app_entity, "req-q-custom-1", cx)?.is_some();
            let in_dock = app_entity
                .read_with(cx, |app, cx| dock_is_active_for(app, "req-q-custom-1", cx))
                .map_err(|e| e.to_string())?;
            Ok(!in_inbox && !in_thread && !in_dock)
        },
    )
    .await?;
    verify_normal_composer_draft(
        app_entity,
        retry_normal_draft,
        "after retry dock submit success",
        cx,
    )?;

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

    let sid_cancel =
        create_supervised_session(base_url, project_id, workspace_dir, "취소 확인 세션")?;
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
        return Err(format!(
            "unexpected cancel status notice: {cancel_notice:?}"
        ));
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
    if st_other_snap != 200 || !other_snap["turns"].as_array().is_some_and(Vec::is_empty) {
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
    if st_other_inbox != 200 || !other_inbox.as_array().is_some_and(Vec::is_empty) {
        return Err(format!(
            "control session {sid_other} inbox not empty: {st_other_inbox} {other_inbox}"
        ));
    }

    Ok(())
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
    seed_settings(&data_dir, &claude_bin);

    let base_url = start_isolated_server(&journey, HOST_TOKEN);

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
                    (&base_url, &project_id),
                    (&workspace_dir, &logs_dir),
                )
                .await;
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
