#![forbid(unsafe_code)]

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use af_desk_db::DeskDb;
use af_desk_db::rusqlite::params;
use af_desk_server::agy_acp::{extract_executor_error_frame, guard_non_user_slash_commands};
use af_desk_server::bot_chat_runner::resolve_mentioned_bot;
use af_desk_server::chat_attachments::{stage_session_uploads, validate_chat_attachments};
use af_desk_server::config::{Config, HostMode};
use af_desk_server::readonly_brief_mcp::{DeskProjectBriefBackend, ReadOnlyBriefMcpServer};
use af_desk_server::room_runner::resolve_room_mentioned_bots;
use af_desk_server::server::spawn_server;
use http::{Method, Request, StatusCode};
use http_body_util::{BodyExt, Full};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::TcpStream;

static TEMP_SEQ: AtomicU64 = AtomicU64::new(1);

fn temp_dir(label: &str) -> PathBuf {
    let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!(
        "af-desk-audit-{label}-{}-{seq}-{nanos}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

fn migrations_dir() -> PathBuf {
    af_desk_db::test_support::migrations_dir()
}

fn encode_base64(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = chunk.get(1).copied().unwrap_or(0) as u32;
        let b2 = chunk.get(2).copied().unwrap_or(0) as u32;
        let triple = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((triple >> 18) & 0x3F) as usize] as char);
        out.push(TABLE[((triple >> 12) & 0x3F) as usize] as char);
        if chunk.len() > 1 {
            out.push(TABLE[((triple >> 6) & 0x3F) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(TABLE[(triple & 0x3F) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}

fn encode_utf16_le_with_bom(text: &str) -> Vec<u8> {
    let mut bytes = vec![0xFF, 0xFE];
    for unit in text.encode_utf16() {
        bytes.extend_from_slice(&unit.to_le_bytes());
    }
    bytes
}

fn encode_utf16_be_with_bom(text: &str) -> Vec<u8> {
    let mut bytes = vec![0xFE, 0xFF];
    for unit in text.encode_utf16() {
        bytes.extend_from_slice(&unit.to_be_bytes());
    }
    bytes
}

async fn http_req(
    port: u16,
    token: &str,
    method: Method,
    path: &str,
    body: Option<Value>,
) -> (StatusCode, Value) {
    let stream = TcpStream::connect(("127.0.0.1", port))
        .await
        .expect("connect");
    let io = TokioIo::new(stream);
    let (mut sender, conn) = hyper::client::conn::http1::handshake(io)
        .await
        .expect("handshake");
    tokio::spawn(async move {
        let _ = conn.await;
    });
    let bytes = body
        .map(|v| serde_json::to_vec(&v).expect("encode"))
        .unwrap_or_default();
    let req = Request::builder()
        .method(method)
        .uri(path)
        .header("host", format!("127.0.0.1:{port}"))
        .header("content-type", "application/json")
        .header("authorization", format!("Bearer {token}"))
        .body(Full::new(bytes::Bytes::from(bytes)))
        .expect("build req");
    let resp = sender.send_request(req).await.expect("send req");
    let status = resp.status();
    let raw = resp
        .into_body()
        .collect()
        .await
        .expect("collect")
        .to_bytes();
    let parsed = serde_json::from_slice::<Value>(&raw).unwrap_or(Value::Null);
    (status, parsed)
}

async fn mcp_rpc(server: &ReadOnlyBriefMcpServer, id: u64, method: &str, params: Value) -> Value {
    let stream = TcpStream::connect(("127.0.0.1", server.port()))
        .await
        .expect("connect mcp");
    let io = TokioIo::new(stream);
    let (mut sender, conn) = hyper::client::conn::http1::handshake(io)
        .await
        .expect("handshake mcp");
    tokio::spawn(async move {
        let _ = conn.await;
    });
    let payload = json!({
        "jsonrpc": "2.0",
        "id": id,
        "method": method,
        "params": params,
    });
    let req = Request::builder()
        .method(Method::POST)
        .uri("/mcp")
        .header("host", format!("127.0.0.1:{}", server.port()))
        .header("content-type", "application/json")
        .header("authorization", format!("Bearer {}", server.token()))
        .body(Full::new(bytes::Bytes::from(
            serde_json::to_vec(&payload).expect("encode mcp"),
        )))
        .expect("build mcp req");
    let resp = sender.send_request(req).await.expect("send mcp req");
    assert_eq!(resp.status(), StatusCode::OK);
    let raw = resp
        .into_body()
        .collect()
        .await
        .expect("collect mcp")
        .to_bytes();
    serde_json::from_slice::<Value>(&raw).expect("parse mcp json")
}

fn test_server_config(root: &Path, token: &str) -> Config {
    let lock_home = root.join("home");
    let data_dir = root.join("data");
    fs::create_dir_all(&lock_home).expect("mkdir home");
    fs::create_dir_all(&data_dir).expect("mkdir data");
    Config {
        port: 0,
        host: "127.0.0.1".to_string(),
        token: token.to_string(),
        allowed_origins: Vec::new(),
        legacy_upstream: None,
        shadow_log: None,
        lock_home,
        data_dir: Some(data_dir),
        web_dir: None,
        migrations_dir: Some(migrations_dir()),
        version: "0.7.10-audit".to_string(),
        instance_id: "inst-audit".to_string(),
        attach_port: None,
        headless_host: true,
        enable_ssh_attach: false,
        host_mode: HostMode::Normal,
        resume_cmd: None,
    }
}

#[test]
fn p1_1_triage_accept_conflict_actions_skip_join_queue_force() {
    let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("open db");

    let (report_bypass, _) = db
        .report_triage_ready(
            "proj-1",
            100,
            "Bypass check",
            &json!({ "summary": "B" }),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .expect("report bypass");
    let bypass_item_id = report_bypass["item"]["id"]
        .as_str()
        .expect("bypass item id")
        .to_string();
    let _ = db
        .create_session(
            &json!({
                "projectId": "proj-1",
                "role": "agent",
                "workKey": "issue:100",
                "status": "running",
                "title": "#100 Active"
            }),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .expect("create active 100");
    let sessions_before_bypass = db
        .list_sessions(Some("proj-1"), None, None, true)
        .expect("list")
        .len();
    for malformed in [json!({ "conflict": {} }), json!({ "conflict": true })] {
        let err = db
            .accept_triage_inbox_item(
                &bypass_item_id,
                &malformed,
                af_desk_db::UsageInitiatorKind::Unknown,
            )
            .expect_err("malformed conflict override must be rejected");
        assert!(matches!(
            err,
            af_desk_db::DbError::InvalidInput {
                code: "invalid_conflict_action",
                ..
            }
        ));
    }
    assert_eq!(
        db.list_sessions(Some("proj-1"), None, None, true)
            .expect("list")
            .len(),
        sessions_before_bypass
    );

    let (report_skip, _) = db
        .report_triage_ready(
            "proj-1",
            101,
            "Skip issue",
            &json!({ "summary": "S" }),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .expect("report skip");
    let skip_item_id = report_skip["item"]["id"]
        .as_str()
        .expect("skip item id")
        .to_string();
    let (active_101, _) = db
        .create_session(
            &json!({
                "projectId": "proj-1",
                "role": "agent",
                "workKey": "issue:101",
                "status": "running",
                "title": "#101 Active"
            }),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .expect("create active 101");

    let (conflict_res, _) = db
        .accept_triage_inbox_item(
            &skip_item_id,
            &json!({}),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .expect("initial conflict");
    assert_eq!(conflict_res["item"]["status"], "resolved");
    assert_eq!(conflict_res["start"]["status"], "conflict");
    assert_eq!(conflict_res["start"]["existing"]["id"], active_101.id);

    db.update_session(&active_101.id, &json!({ "status": "completed" }))
        .expect("complete active 101 before skip click");

    let sessions_before_skip = db
        .list_sessions(Some("proj-1"), None, None, true)
        .expect("list")
        .len();
    let (skip_res, _) = db
        .accept_triage_inbox_item(
            &skip_item_id,
            &json!({ "conflict": { "action": "skip" } }),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .expect("skip after conflict");
    assert_eq!(skip_res["item"]["status"], "resolved");
    assert_eq!(skip_res["item"]["resolution"]["decision"], "skip");
    assert_eq!(skip_res["start"]["status"], "skipped");
    assert_eq!(
        db.list_sessions(Some("proj-1"), None, None, true)
            .expect("list")
            .len(),
        sessions_before_skip
    );
    assert!(
        db.accept_triage_inbox_item(
            &skip_item_id,
            &json!({ "conflict": { "action": "force" } }),
            af_desk_db::UsageInitiatorKind::Unknown
        )
        .is_err()
    );

    let (report_join, _) = db
        .report_triage_ready(
            "proj-1",
            102,
            "Join issue",
            &json!({ "summary": "J" }),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .expect("report join");
    let join_item_id = report_join["item"]["id"]
        .as_str()
        .expect("join item id")
        .to_string();
    let (active_102, _) = db
        .create_session(
            &json!({
                "projectId": "proj-1",
                "role": "agent",
                "workKey": "issue:102",
                "status": "running",
                "title": "#102 Active"
            }),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .expect("create active 102");
    let sessions_before_join = db
        .list_sessions(Some("proj-1"), None, None, true)
        .expect("list")
        .len();
    let bad_sid_err = db
        .accept_triage_inbox_item(
            &join_item_id,
            &json!({ "conflict": { "action": "join", "sessionId": "nonexistent-session-id" } }),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .expect_err("join with mismatched sessionId must fail 409");
    assert!(matches!(
        bad_sid_err,
        af_desk_db::DbError::Conflict {
            code: "no_active_session",
            ..
        }
    ));
    assert_eq!(
        db.list_sessions(Some("proj-1"), None, None, true)
            .expect("list")
            .len(),
        sessions_before_join
    );
    let (join_res, _) = db
        .accept_triage_inbox_item(
            &join_item_id,
            &json!({ "conflict": { "action": "join", "sessionId": active_102.id } }),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .expect("join active session");
    assert_eq!(join_res["item"]["status"], "resolved");
    assert_eq!(join_res["item"]["resolution"]["decision"], "join");
    assert_eq!(join_res["start"]["status"], "joined");
    assert_eq!(join_res["start"]["sessionId"], active_102.id);
    assert_eq!(join_res["start"]["session"]["id"], active_102.id);
    assert_eq!(
        db.list_sessions(Some("proj-1"), None, None, true)
            .expect("list")
            .len(),
        sessions_before_join
    );

    let (report_join_missing, _) = db
        .report_triage_ready(
            "proj-1",
            103,
            "Join missing",
            &json!({ "summary": "M" }),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .expect("report join missing");
    let join_missing_id = report_join_missing["item"]["id"]
        .as_str()
        .expect("join missing id")
        .to_string();
    let sessions_before_missing = db
        .list_sessions(Some("proj-1"), None, None, true)
        .expect("list")
        .len();
    let join_missing_err = db
        .accept_triage_inbox_item(
            &join_missing_id,
            &json!({ "conflict": { "action": "join" } }),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .expect_err("join with no active session must fail cleanly");
    assert!(matches!(
        join_missing_err,
        af_desk_db::DbError::Conflict {
            code: "no_active_session",
            ..
        }
    ));
    assert_eq!(
        db.list_sessions(Some("proj-1"), None, None, true)
            .expect("list")
            .len(),
        sessions_before_missing
    );

    let (report_wait, _) = db
        .report_triage_ready(
            "proj-1",
            104,
            "Wait issue",
            &json!({ "summary": "W" }),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .expect("report wait");
    let wait_item_id = report_wait["item"]["id"]
        .as_str()
        .expect("wait item id")
        .to_string();
    let (wait_res, _) = db
        .accept_triage_inbox_item(
            &wait_item_id,
            &json!({ "conflict": { "resolution": "wait" } }),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .expect("wait resolution queues session");
    assert_eq!(wait_res["start"]["status"], "queued");
    assert_eq!(wait_res["start"]["session"]["status"], "queued");

    let (report_force, _) = db
        .report_triage_ready(
            "proj-1",
            105,
            "Force issue",
            &json!({ "summary": "F" }),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .expect("report force");
    let force_item_id = report_force["item"]["id"]
        .as_str()
        .expect("force item id")
        .to_string();
    let sessions_before_force = db
        .list_sessions(Some("proj-1"), None, None, true)
        .expect("list")
        .len();
    for bad_force in [
        json!({ "conflict": { "action": "force" } }),
        json!({ "conflict": { "action": "force", "reason": "   " } }),
    ] {
        let err = db
            .accept_triage_inbox_item(
                &force_item_id,
                &bad_force,
                af_desk_db::UsageInitiatorKind::Unknown,
            )
            .expect_err("force without reason must fail 400");
        assert!(matches!(
            err,
            af_desk_db::DbError::InvalidInput {
                code: "missing_force_reason",
                ..
            }
        ));
    }
    assert_eq!(
        db.list_sessions(Some("proj-1"), None, None, true)
            .expect("list")
            .len(),
        sessions_before_force
    );
    let (force_res, _) = db
        .accept_triage_inbox_item(
            &force_item_id,
            &json!({ "conflict": { "action": "force", "reason": "Urgent hotfix" } }),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .expect("force starts session");
    assert_eq!(force_res["item"]["resolution"]["decision"], "force");
    assert_eq!(force_res["item"]["resolution"]["reason"], "Urgent hotfix");
    assert_eq!(force_res["start"]["status"], "started");
    assert_eq!(force_res["start"]["session"]["status"], "running");
}

#[test]
fn p2_2_bot_mentions_support_korean_honorifics_and_opening_punctuation() {
    let bots = vec![json!({
        "botId": "bot-1",
        "slug": "research",
        "displayName": "리서치",
        "state": "active",
    })];

    for prompt in [
        "@research님에게 전달해줘",
        "@research님께 확인 부탁",
        "@research님은 어떻게 생각해?",
        "@research님이 맡아줘",
        "@research님 요약해줘",
        "@research씨 확인해줘",
        "@리서치야 알려줘",
        "@리서치아 도와줘",
        "(@research) 검토해줘",
        "[@research] 확인",
        "\"@research\" 이거 봐줘",
        "'@research' 검토",
        "“@research” 부탁해",
        "‘@research’ 확인",
        "「@research」 정리해줘",
        "『@research』 확인",
    ] {
        let matched = resolve_mentioned_bot(prompt, &bots);
        assert!(
            matched.is_some_and(|(bot, _)| bot["botId"] == "bot-1"),
            "expected mention match for {prompt}"
        );
    }

    for non_mention in [
        "user@research.com 으로 보내줘",
        "a.b@research 테스트",
        "a_b@research 테스트",
        "a-b@research 테스트",
    ] {
        assert!(
            resolve_mentioned_bot(non_mention, &bots).is_none(),
            "expected email-like token not to match: {non_mention}"
        );
    }

    for prompt in [
        "@RESEARCH님에게 전달해줘",
        "@Research님께 확인 부탁",
        "@RESEARCH님은 어때?",
        "@research님이 확인",
        "@research님 요약해줘",
        "@research씨 확인해줘",
        "@리서치야 알려줘",
        "@리서치아 도와줘",
        "(@RESEARCH) 검토해줘",
        "[@Research] 확인",
        "\"@research\" 검토",
        "'@RESEARCH' 검토",
        "“@research” 부탁해",
        "‘@research’ 확인",
        "「@research」 정리해줘",
        "『@RESEARCH』 확인",
    ] {
        let (matched, _) = resolve_room_mentioned_bots(prompt, &bots);
        assert_eq!(matched.len(), 1, "expected room mention match for {prompt}");
        assert_eq!(matched[0]["botId"], "bot-1", "{prompt}");
    }

    for non_mention in [
        "user@research.com 으로 보내줘",
        "a.b@RESEARCH 테스트",
        "a_b@research 테스트",
        "a-b@research 테스트",
    ] {
        let (matched, _) = resolve_room_mentioned_bots(non_mention, &bots);
        assert!(
            matched.is_empty(),
            "expected room email-like token not to match: {non_mention}"
        );
    }
}

#[test]
fn b1_and_b2_agy_acp_error_frames_and_conversation_summary_guard() {
    for frame in [
        "⚠ NOT_FOUND (code 404): model missing",
        "⚠ INVALID_ARGUMENT (code 400): bad payload",
        "⚠ UNAUTHENTICATED (code 401): token expired",
        "⚠ PERMISSION_DENIED (code 403): denied",
        "⚠ RESOURCE_EXHAUSTED (code 429): quota exceeded",
        "⚠ INTERNAL (code 500): server error",
        "⚠ UNAVAILABLE (code 503): overloaded",
        "⚠ DEADLINE_EXCEEDED (code 504): timeout",
        "⚠ request failed (code 503): gateway error",
        "⚠ request failed with status 502",
        "⚠ request failed with empty body (code 500)",
        "request failed with status 504",
        "request failed with empty body (code 503)",
    ] {
        assert!(
            extract_executor_error_frame(frame).is_some(),
            "expected match for {frame}"
        );
    }

    for safe in [
        "```\n⚠ UNAVAILABLE (code 503)\n```\n정상 응답입니다.",
        "예시 `⚠ NOT_FOUND (code 404)` 참고",
        "문단1 ⚠ INTERNAL (code 500)\n\n문단2 정상 완료",
        "```\nrequest failed with status 500\n```\n정상 응답",
        "Request failed with status 404 because the route was wrong; I fixed it.",
        "Here is what happened.\n\nRequest failed with status 502",
    ] {
        assert!(
            extract_executor_error_frame(safe).is_none(),
            "expected safe text not to match: {safe}"
        );
    }

    let summary_prompt =
        "[Conversation Summary]\nEarlier /plan and /review notes.\n\n[User Message]\nRun /review.";
    let guarded = guard_non_user_slash_commands(summary_prompt);
    assert!(guarded.contains("`/plan`"));
    assert!(guarded.contains("`/review` notes."));
    assert!(guarded.ends_with("[User Message]\nRun /review."));
}

#[test]
fn p3_1_utf16_bom_text_attachments_transcode_to_utf8_and_reject_invalid() {
    let root = temp_dir("utf16");

    let sample_text = "Hello UTF-16!\n안녕하세요 🚀";
    for (name, bytes) in [
        ("note-le.txt", encode_utf16_le_with_bom(sample_text)),
        ("note-be.txt", encode_utf16_be_with_bom(sample_text)),
    ] {
        let body = json!({
            "attachments": [{
                "name": name,
                "mimeType": "text/plain",
                "dataBase64": encode_base64(&bytes),
            }]
        });
        validate_chat_attachments(&body).expect("utf16 bom text should validate");
        let (_, mut pending) = stage_session_uploads(&root, "s-utf16", &body).expect("stage utf16");
        pending.publish().expect("publish utf16");
        let saved = pending.finish();
        assert_eq!(saved.len(), 1);
        let persisted = fs::read_to_string(&saved[0].path).expect("persisted utf8");
        assert_eq!(persisted, sample_text);
        assert_eq!(saved[0].size_bytes, sample_text.len());
    }

    let invalid_surrogate_le = vec![0xFF, 0xFE, 0x00, 0xD8];
    let invalid_surrogate_be = vec![0xFE, 0xFF, 0xD8, 0x00];
    let odd_len_le = vec![0xFF, 0xFE, 0x41, 0x00, 0x42];
    let embedded_nul_le = vec![0xFF, 0xFE, 0x41, 0x00, 0x00, 0x00];
    let utf32_le_bom = vec![0xFF, 0xFE, 0x00, 0x00, 0x41, 0x00, 0x00, 0x00];
    let raw_binary_nul = vec![0x41, 0x00, 0x42, 0x00];

    for (label, bad_bytes) in [
        ("unpaired-le", invalid_surrogate_le),
        ("unpaired-be", invalid_surrogate_be),
        ("odd-len", odd_len_le),
        ("embedded-nul", embedded_nul_le),
        ("utf32-bom", utf32_le_bom),
        ("no-bom-nul", raw_binary_nul),
    ] {
        let body = json!({
            "attachments": [{
                "name": format!("{label}.txt"),
                "mimeType": "text/plain",
                "dataBase64": encode_base64(&bad_bytes),
            }]
        });
        let err = validate_chat_attachments(&body).expect_err(&format!("expected 415 for {label}"));
        assert_eq!(err.status, StatusCode::UNSUPPORTED_MEDIA_TYPE, "{label}");
    }

    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn p2_4_project_detail_and_readonly_mcp_surface_project_config_diagnostics() {
    let root = temp_dir("p2-4");
    let repo_dir = root.join("repo");
    fs::create_dir_all(repo_dir.join(".git")).expect("mkdir git");
    let token = "audit-p2-4-token-0123456789abcdef";
    let srv = spawn_server(test_server_config(&root, token), None)
        .await
        .expect("spawn server");
    let port = srv.port();

    let (st, created) = http_req(
        port,
        token,
        Method::POST,
        "/api/projects",
        Some(json!({ "name": "ConfigProj", "path": repo_dir.display().to_string() })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let pid = created["project"]["id"].as_str().expect("pid").to_string();

    let (st, clean_detail) = http_req(
        port,
        token,
        Method::GET,
        &format!("/api/projects/{pid}"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert!(clean_detail.get("projectConfigDiagnostics").is_none());

    let codeden_dir = repo_dir.join(".codeden");
    fs::create_dir_all(&codeden_dir).expect("mkdir .codeden");
    fs::write(
        codeden_dir.join("project.json"),
        r#"{ "check": ["cargo test"], "checks": "invalid-string" }"#,
    )
    .expect("write broken project.json");

    let (st, warn_detail) = http_req(
        port,
        token,
        Method::GET,
        &format!("/api/projects/{pid}"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let diag = &warn_detail["projectConfigDiagnostics"];
    assert_eq!(diag["exists"], true);
    assert_eq!(diag["valid"], false);
    assert!(
        diag["errors"]
            .as_array()
            .is_some_and(|arr| arr.iter().any(|e| e["path"] == "checks"))
    );
    assert!(
        diag["warnings"]
            .as_array()
            .is_some_and(|arr| arr.iter().any(|w| w["suggestion"] == "checks"))
    );

    fs::write(
        codeden_dir.join("project.json"),
        r#"{ "defaultProvider": "claude", "checks": ["cargo test"] }"#,
    )
    .expect("write valid project.json");
    let (st, valid_detail) = http_req(
        port,
        token,
        Method::GET,
        &format!("/api/projects/{pid}"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert!(valid_detail.get("projectConfigDiagnostics").is_none());

    let mcp_root = temp_dir("p2-4-mcp");
    let mcp_data = mcp_root.join("data");
    let p1_repo = mcp_root.join("p1");
    let p2_repo = mcp_root.join("p2");
    fs::create_dir_all(&mcp_data).expect("mkdir data");
    fs::create_dir_all(p1_repo.join(".codeden")).expect("mkdir p1 .codeden");
    fs::create_dir_all(&p2_repo).expect("mkdir p2");
    fs::write(
        p1_repo.join(".codeden/project.json"),
        r#"{ "check": ["cargo test"] }"#,
    )
    .expect("write p1 warning config");

    let db = Arc::new(
        DeskDb::open(&mcp_data.join("desk.db"), Some(&migrations_dir())).expect("open mcp db"),
    );
    let now = chrono::Utc::now().to_rfc3339();
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO projects (id, kind, name, slug, path, is_git_repo, created_at, updated_at, archived_at) \
             VALUES ('p1', 'repo', 'P1', 'p1', ?1, 1, ?2, ?2, NULL)",
            params![p1_repo.display().to_string(), now],
        )?;
        conn.execute(
            "INSERT INTO projects (id, kind, name, slug, path, is_git_repo, created_at, updated_at, archived_at) \
             VALUES ('p2', 'repo', 'P2', 'p2', ?1, 1, ?2, ?2, NULL)",
            params![p2_repo.display().to_string(), now],
        )?;
        conn.execute(
            "INSERT INTO bots (bot_id, slug, display_name, kind, role, soul_sha256, state, autonomy_level, exec_tier, policy_epoch, created_at, updated_at) \
             VALUES ('bot-pm', 'pm', 'PM', 'specialist', 'pm', 'aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa', 'active', 0, 1, 1, 1700000000000, 1700000000000)",
            [],
        )?;
        conn.execute(
            "INSERT INTO bot_capabilities (bot_id, capability, scope_json) \
             VALUES ('bot-pm', 'project.read', ?1)",
            params![json!({ "projectIds": ["p1"] }).to_string()],
        )?;
        Ok(())
    })
    .expect("seed mcp db");

    let backend = Arc::new(DeskProjectBriefBackend::new(db, mcp_data));
    let server = ReadOnlyBriefMcpServer::start("bot-pm".to_string(), backend)
        .await
        .expect("start mcp");
    server.open();

    let list_res = mcp_rpc(&server, 1, "resources/list", json!({})).await;
    assert!(
        list_res["result"]["resources"]
            .as_array()
            .is_some_and(|arr| arr
                .iter()
                .any(|r| r["uri"] == "afdesk://projects/config-schema")),
        "{list_res}"
    );

    let tpl_res = mcp_rpc(&server, 2, "resources/templates/list", json!({})).await;
    assert!(
        tpl_res["result"]["resourceTemplates"]
            .as_array()
            .is_some_and(|arr| arr
                .iter()
                .any(|t| t["uriTemplate"] == "afdesk://projects/{projectId}/config-diagnostics")),
        "{tpl_res}"
    );

    let schema_res = mcp_rpc(
        &server,
        3,
        "resources/read",
        json!({ "uri": "afdesk://projects/config-schema" }),
    )
    .await;
    let schema_text = schema_res["result"]["contents"][0]["text"]
        .as_str()
        .expect("schema text");
    let schema_json: Value = serde_json::from_str(schema_text).expect("parse schema");
    assert_eq!(schema_json["file"], ".codeden/project.json");
    assert!(schema_json["fields"]["checks"].is_object());

    let diag_res = mcp_rpc(
        &server,
        4,
        "resources/read",
        json!({ "uri": "afdesk://projects/p1/config-diagnostics" }),
    )
    .await;
    let diag_text = diag_res["result"]["contents"][0]["text"]
        .as_str()
        .expect("diag text");
    let diag_json: Value = serde_json::from_str(diag_text).expect("parse diag");
    assert_eq!(diag_json["projectId"], "p1");
    assert_eq!(diag_json["exists"], true);
    assert!(
        diag_json["warnings"]
            .as_array()
            .is_some_and(|arr| arr.iter().any(|w| w["suggestion"] == "checks"))
    );
    assert!(diag_json["schema"]["fields"].is_object());

    let forbidden_res = mcp_rpc(
        &server,
        5,
        "resources/read",
        json!({ "uri": "afdesk://projects/p2/config-diagnostics" }),
    )
    .await;
    assert!(forbidden_res["error"].is_object(), "{forbidden_res}");

    let unknown_res = mcp_rpc(
        &server,
        6,
        "resources/read",
        json!({ "uri": "afdesk://projects/unknown-resource" }),
    )
    .await;
    assert!(unknown_res["error"].is_object(), "{unknown_res}");
    assert!(
        server
            .audit_snapshot()
            .iter()
            .any(|rec| rec.tool_name == "resources/read" && rec.outcome == "unknown_resource")
    );

    drop(srv);
    let _ = fs::remove_dir_all(&root);
    let _ = fs::remove_dir_all(&mcp_root);
}
