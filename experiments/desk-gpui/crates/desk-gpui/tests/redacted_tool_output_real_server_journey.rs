use std::io::{BufRead, BufReader};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use desk_protocol::{
    CapabilityId, CapabilityState, CapabilityUnavailableReason, DeskClient, DeskConfig, Item,
    StartSessionOutcome, StartSessionRequest, is_capability_available, resolve_capability_state,
};
use serde_json::{Value, json};

use crate::backend::{REDACTED_OUTPUT_NOTICE, build_thread_items};
use crate::thread_pane::{
    ThreadRoleKind, build_thread_working_card_data, format_transcript_items,
    visible_thread_item_count_for,
};
use crate::ui_components::nara::NaraDisplayLang;

const REDACTED_MARKER: &str = "[REDACTED sha256:0123456789ab]";

struct RealServer {
    child: Child,
    root: PathBuf,
    data_dir: PathBuf,
    url: String,
    token: String,
}

impl Drop for RealServer {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn write_fake_provider(path: &Path) {
    let script = r#"#!/bin/sh
set -eu
if [ "${1:-}" = "--version" ]; then echo '2.1.300 (Claude Code)'; exit 0; fi
if [ "${1:-}" = "auth" ]; then echo '{"loggedIn":true}'; exit 0; fi
cat >/dev/null 2>&1 || true
case "$*" in
  *--output-format*)
    printf '%s\n' '{"type":"system","subtype":"init","session_id":"redacted-3179-1"}'
    printf '%s\n' '{"type":"assistant","message":{"content":[{"type":"tool_use","id":"live-redact-1","name":"Bash","input":{"command":"cat .env"}}]}}'
    printf '%s\n' '{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"live-redact-1","is_error":false,"content":"token={\"a\":\"violet-harbor-one\",\"b\":\"violet-harbor-two\",\"c\":{"}]}}'
    printf '%s\n' '{"type":"result","subtype":"success","is_error":false,"result":"REDACTED_BASE_READY","session_id":"redacted-3179-1"}'
    ;;
  *)
    printf '{"models":[{"value":"claude-sonnet-4-6","displayName":"Sonnet 4.6"}]}\n'
    ;;
esac
"#;
    std::fs::write(path, script).expect("write fake provider");
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755))
        .expect("chmod fake provider");
}

fn start_server() -> RealServer {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("clock")
        .as_nanos();
    let root =
        std::env::temp_dir().join(format!("af-gpui-redacted-{}-{nanos}", std::process::id()));
    let (home, lock_dir, data_dir, bin_dir) = (
        root.join("home"),
        root.join("lock"),
        root.join("data"),
        root.join("fake-bin"),
    );
    for dir in [&home, &lock_dir, &data_dir, &bin_dir] {
        std::fs::create_dir_all(dir).expect("mkdir");
    }
    let provider = bin_dir.join("claude");
    write_fake_provider(&provider);
    let token = format!("gpui-redacted-token-{nanos}");
    let mut child = Command::new(crate::test_server_bin::af_desk_server_bin())
        .env("HOME", &home)
        .env("AFDESK_HOME", &home)
        .env("AFDESK_TEST", "1")
        .env("AFDESK_B_OFF", "1")
        .env("AFDESK_ISOLATED_BIN_DIR", &bin_dir)
        .env("AFDESK_TEST_PROVIDER_BIN", &provider)
        .env("AFDESK_DISABLE_LIVE_MODEL_DISCOVERY", "1")
        .env("AFDESK_TOKEN", &token)
        .args(["--host", "127.0.0.1", "--port", "0"])
        .arg("--lock-home")
        .arg(&lock_dir)
        .arg("--data-dir")
        .arg(&data_dir)
        .arg("--migrations-dir")
        .arg(crate::test_server_bin::migrations_dir())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn af-desk-server");
    let mut reader = BufReader::new(child.stdout.take().expect("server stdout"));
    let mut url = None;
    let mut line = String::new();
    for _ in 0..40 {
        line.clear();
        if reader.read_line(&mut line).expect("read ready line") == 0 {
            break;
        }
        if let Ok(value) = serde_json::from_str::<Value>(line.trim())
            && value["ready"] == true
            && let Some(found) = value["url"].as_str()
        {
            url = Some(found.to_string());
            break;
        }
    }
    RealServer {
        child,
        root,
        data_dir,
        url: url.expect("af-desk-server ready JSON"),
        token,
    }
}

fn seed_completion_check_item(db_path: &Path, session_id: &str) {
    let query = format!(
        "SELECT thread_id || '|' || turn_id || '|' || COALESCE(MAX(position), 0) FROM items WHERE session_id = {};",
        sql_quote(session_id)
    );
    let output = Command::new("sqlite3")
        .arg(db_path)
        .arg(&query)
        .output()
        .expect("sqlite3 query for completion_check");
    assert!(output.status.success(), "sqlite3 query failed");
    let meta = String::from_utf8_lossy(&output.stdout).trim().to_string();
    let mut parts = meta.split('|');
    let thread_id = parts.next().filter(|s| !s.is_empty()).expect("thread_id");
    let turn_id = parts.next().filter(|s| !s.is_empty()).expect("turn_id");
    let max_pos: i64 = parts.next().unwrap_or("0").parse().unwrap_or(0);
    let item = json!({
        "id": "seed-cc-1",
        "kind": "completion_check",
        "chainId": "cc-real-1",
        "sessionId": session_id,
        "originTurnId": turn_id,
        "state": "reported",
        "status": "failed",
        "reason": "limit_reached",
        "stoppedBy": null,
        "stopDetail": "detail --access-key ak_real_secret",
        "returnedCount": 3,
        "maxReturns": 3,
        "failures": [
            {
                "index": 0,
                "command": "deploy --password\nreal_pass_secret --author kim",
                "exitCode": 1,
                "timedOut": false
            }
        ],
        "autoTurnIds": ["t-auto-1"],
        "updatedAt": "2026-12-27T01:05:00.000Z"
    });
    let data = serde_json::to_string(&item).expect("serialize completion_check item");
    let now = "2026-12-27T01:05:00.000Z";
    let sql = format!(
        "INSERT OR REPLACE INTO items (session_id, id, thread_id, turn_id, position, kind, status, data, created_at, updated_at) VALUES ({}, {}, {}, {}, {}, {}, {}, {}, {}, {});\n",
        sql_quote(session_id),
        sql_quote("seed-cc-1"),
        sql_quote(thread_id),
        sql_quote(turn_id),
        max_pos + 1,
        sql_quote("completion_check"),
        sql_quote("reported"),
        sql_quote(&data),
        sql_quote(now),
        sql_quote(now),
    );
    let insert = Command::new("sqlite3")
        .arg(db_path)
        .arg(&sql)
        .output()
        .expect("sqlite3 insert completion_check");
    assert!(
        insert.status.success(),
        "sqlite3 insert completion_check failed: {}",
        String::from_utf8_lossy(&insert.stderr)
    );
}

fn verify_completion_check_capability_gate(
    rt: &tokio::runtime::Runtime,
    server: &RealServer,
    db_path: &Path,
    session_id: &str,
) {
    let top_snapshot = rt.block_on(async {
        let config = DeskConfig::new(&server.url, &server.token).expect("config");
        let client = DeskClient::new(config).expect("client");
        client
            .get_snapshot()
            .await
            .expect("fetch real server top snapshot")
    });
    let cc_state = resolve_capability_state(
        top_snapshot.capabilities.as_ref(),
        CapabilityId::SessionsCompletionChecks,
    );
    let cc_available = is_capability_available(
        top_snapshot.capabilities.as_ref(),
        CapabilityId::SessionsCompletionChecks,
    );
    assert_eq!(
        cc_state,
        Some(CapabilityState::Unavailable {
            reason: CapabilityUnavailableReason::Disabled,
        })
    );
    assert!(!cc_available);

    seed_completion_check_item(db_path, session_id);
    let session_snapshot = rt.block_on(async {
        let config = DeskConfig::new(&server.url, &server.token).expect("config");
        let client = DeskClient::new(config).expect("client");
        client
            .get_session_snapshot(session_id, None)
            .await
            .expect("re-fetch snapshot with completion_check")
    });
    let gated_items = build_thread_items(&session_snapshot);
    let cc_view = gated_items
        .iter()
        .find(|item| matches!(item.role_kind, ThreadRoleKind::CompletionCheck(_)))
        .expect("completion_check decoded from real server snapshot");
    assert!(!cc_view.body.contains("real_pass_secret"));
    assert!(!cc_view.body.contains("ak_real_secret"));
    assert!(cc_view.body.contains("--author kim"));

    let hidden_count = visible_thread_item_count_for(&gated_items, cc_available);
    let shown_count = visible_thread_item_count_for(&gated_items, true);
    assert_eq!(shown_count, hidden_count + 1);
    assert!(
        !format_transcript_items(&gated_items, cc_available, NaraDisplayLang::En)
            .contains("Checks failed")
    );
    assert!(
        format_transcript_items(&gated_items, true, NaraDisplayLang::En).contains("Checks failed")
    );
}

fn find_sqlite_db(data_dir: &Path) -> PathBuf {
    let entries = std::fs::read_dir(data_dir).expect("read data_dir");
    let mut candidates = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        let ext = path.extension().and_then(|s| s.to_str()).unwrap_or("");
        if matches!(ext, "db" | "sqlite" | "sqlite3") {
            candidates.push(path);
        }
    }
    candidates
        .iter()
        .find(|p| {
            let name = p.file_name().and_then(|s| s.to_str()).unwrap_or("");
            name.contains("desk")
        })
        .cloned()
        .or_else(|| candidates.into_iter().next())
        .expect("sqlite db in data_dir")
}

fn sql_quote(raw: &str) -> String {
    format!("'{}'", raw.replace('\'', "''"))
}

fn seed_redacted_edge_items(db_path: &Path, session_id: &str) {
    let query = format!(
        "SELECT thread_id || '|' || turn_id || '|' || COALESCE(MAX(position), 0) FROM items WHERE session_id = {};",
        sql_quote(session_id)
    );
    let output = Command::new("sqlite3")
        .arg(db_path)
        .arg(&query)
        .output()
        .expect("sqlite3 query");
    assert!(output.status.success(), "sqlite3 query failed");
    let meta = String::from_utf8_lossy(&output.stdout).trim().to_string();
    let mut parts = meta.split('|');
    let thread_id = parts.next().filter(|s| !s.is_empty()).expect("thread_id");
    let turn_id = parts.next().filter(|s| !s.is_empty()).expect("turn_id");
    let max_pos: i64 = parts.next().unwrap_or("0").parse().unwrap_or(0);

    let long_path = format!("/tmp/{}", "a".repeat(120));
    let items = [
        json!({
            "id": "seed-mcp-redacted",
            "kind": "tool_call",
            "status": "completed",
            "toolName": "mcp_tool_call",
            "toolKind": "mcp",
            "server": "vault",
            "tool": "read",
            "durationMs": 8,
            "output": { "text": REDACTED_MARKER, "truncated": false }
        }),
        json!({
            "id": "seed-cmd-err-only",
            "kind": "tool_call",
            "status": "failed",
            "toolName": "unknown-provider:shell",
            "toolKind": "command",
            "command": "printenv",
            "exitCode": 1,
            "error": { "code": "E_SECRET", "message": REDACTED_MARKER }
        }),
        json!({
            "id": "seed-file-long-redacted",
            "kind": "tool_call",
            "status": "completed",
            "toolName": "file_read",
            "toolKind": "file_read",
            "path": long_path,
            "durationMs": 5,
            "output": { "text": REDACTED_MARKER, "truncated": false }
        }),
        json!({
            "id": "seed-tr-unknown-marker",
            "kind": "tool_result",
            "type": "tool_result",
            "toolName": "unknown-provider:result",
            "isError": true,
            "summary": "[REDACTED]"
        }),
    ];

    let now = "2026-12-27T01:00:00.000Z";
    let mut sql = String::from("BEGIN;\n");
    for (idx, item) in items.iter().enumerate() {
        let id = item["id"].as_str().expect("item id");
        let kind = item["kind"].as_str().expect("item kind");
        let status = item["status"].as_str().unwrap_or("completed");
        let data = serde_json::to_string(item).expect("serialize item");
        let pos = max_pos + 1 + idx as i64;
        sql.push_str(&format!(
            "INSERT OR REPLACE INTO items (session_id, id, thread_id, turn_id, position, kind, status, data, created_at, updated_at) VALUES ({}, {}, {}, {}, {}, {}, {}, {}, {}, {});\n",
            sql_quote(session_id),
            sql_quote(id),
            sql_quote(thread_id),
            sql_quote(turn_id),
            pos,
            sql_quote(kind),
            sql_quote(status),
            sql_quote(&data),
            sql_quote(now),
            sql_quote(now),
        ));
    }
    sql.push_str("COMMIT;\n");

    let insert = Command::new("sqlite3")
        .arg(db_path)
        .arg(&sql)
        .output()
        .expect("sqlite3 insert");
    assert!(
        insert.status.success(),
        "sqlite3 insert failed: {}",
        String::from_utf8_lossy(&insert.stderr)
    );
}

pub fn run() {
    let server = start_server();
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("tokio runtime");

    let session_id = rt.block_on(async {
        let config = DeskConfig::new(&server.url, &server.token).expect("config");
        let client = DeskClient::new(config).expect("client");
        let req = StartSessionRequest {
            project_id: None,
            provider: Some("claude".to_string()),
            model: None,
            effort: None,
            service_tier: None,
            account_id: None,
            autonomy: None,
            purpose: None,
            title: Some("Redacted Tool Output Journey".to_string()),
            text: Some("가려진 도구 출력 확인".to_string()),
            attachments: Vec::new(),
            create_worktree: None,
            work_key: None,
            issue: None,
            pinned_skills: Vec::new(),
        };
        let started = client.start_session(&req).await.expect("start_session");
        let sid = match started {
            StartSessionOutcome::Started { session_id, .. }
            | StartSessionOutcome::Queued { session_id, .. }
            | StartSessionOutcome::Joined { session_id } => session_id,
            other => panic!("unexpected start_session outcome: {other:?}"),
        };
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            let snap = client
                .get_session_snapshot(&sid, None)
                .await
                .expect("snapshot");
            if matches!(snap.session.status, desk_protocol::SessionStatus::Idle)
                && snap
                    .items
                    .iter()
                    .any(|rec| matches!(rec.item, Item::AssistantMessage(_)))
            {
                break;
            }
            assert!(
                Instant::now() < deadline,
                "session never produced assistant message"
            );
            tokio::time::sleep(Duration::from_millis(150)).await;
        }
        sid
    });

    let db_path = find_sqlite_db(&server.data_dir);
    seed_redacted_edge_items(&db_path, &session_id);

    let snapshot = rt.block_on(async {
        let config = DeskConfig::new(&server.url, &server.token).expect("config");
        let client = DeskClient::new(config).expect("client");
        client
            .get_session_snapshot(&session_id, None)
            .await
            .expect("re-fetch snapshot with redacted tool items")
    });

    let live_tool = snapshot
        .items
        .iter()
        .find_map(|rec| match &rec.item {
            Item::ToolCall(tc) if tc.id.ends_with("live-redact-1") => Some(tc),
            _ => None,
        })
        .unwrap_or_else(|| {
            let ids: Vec<String> = snapshot
                .items
                .iter()
                .map(|r| format!("{}:{}", r.item.kind_name(), r.item.id().unwrap_or("?")))
                .collect();
            panic!("live tool_call persisted by af-desk-server missing; items={ids:?}");
        });
    let live_tool_id = live_tool.id.clone();
    let live_output = live_tool
        .output
        .as_ref()
        .map(|o| o.text.as_str())
        .unwrap_or("");
    assert!(
        !live_output.contains("violet-harbor-one"),
        "real server leaked raw secret value: {live_output}"
    );
    assert!(
        live_output.starts_with("[REDACTED sha256:") && live_output.ends_with(']'),
        "expected real server redaction marker, got: {live_output}"
    );

    let thread_items = build_thread_items(&snapshot);
    let find_view = |id: &str| {
        thread_items
            .iter()
            .find(|item| item.id == id)
            .unwrap_or_else(|| panic!("missing thread item view {id}"))
    };

    let live_view = find_view(&live_tool_id);
    assert_eq!(
        live_view.body,
        format!("Run cat .env · {REDACTED_OUTPUT_NOTICE}")
    );
    assert_eq!(live_view.error_summary, None);

    let mcp_view = find_view("seed-mcp-redacted");
    assert_eq!(
        mcp_view.body,
        format!("vault/read · {REDACTED_OUTPUT_NOTICE}")
    );
    assert_eq!(mcp_view.error_summary, None);

    let err_only_view = find_view("seed-cmd-err-only");
    assert_eq!(err_only_view.body, "printenv");
    assert_eq!(
        err_only_view.error_summary.as_deref(),
        Some("E_SECRET: 비밀 값이 있을 수 있어 출력을 가렸어요.")
    );

    let unknown_view = find_view("seed-tr-unknown-marker");
    assert_eq!(unknown_view.body, "결과 수신 완료");
    assert_eq!(unknown_view.error_summary, None);

    let now = Instant::now();
    let card = build_thread_working_card_data(
        &session_id,
        "working",
        false,
        &thread_items,
        None,
        Some(now),
        Some(now),
        None,
        false,
        false,
        now + Duration::from_secs(2),
    )
    .expect("working card should build");

    assert!(
        card.details
            .commands
            .iter()
            .any(|cmd| cmd == &format!("Run cat .env · {REDACTED_OUTPUT_NOTICE}")),
        "missing live redacted command on working card: {:?}",
        card.details.commands
    );
    assert!(
        card.details
            .commands
            .iter()
            .any(|cmd| cmd == &format!("printenv · {REDACTED_OUTPUT_NOTICE}")),
        "missing error-only redacted command on working card: {:?}",
        card.details.commands
    );
    let redacted_file = card
        .details
        .files
        .iter()
        .find(|f| f.path.starts_with("/tmp/"))
        .expect("missing long redacted file_read entry on working card");
    assert!(redacted_file.path.ends_with(REDACTED_OUTPUT_NOTICE));
    assert!(redacted_file.path.chars().count() <= 96);

    verify_completion_check_capability_gate(&rt, &server, &db_path, &session_id);

    drop(server);
    println!("redacted_tool_output_real_server_journey: PASS");
}
