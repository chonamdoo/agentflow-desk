use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use af_desk_db::rusqlite::params;
use af_desk_db::write::new_uuid;
use af_desk_db::{
    DeskDb, DirectApiCallId, DirectApiCallLedger, DirectApiCallStatus, DirectApiReleaseReason,
    DirectApiReservation, DirectApiReserveOutcome,
};
use http::{Method, Request, StatusCode};
use http_body_util::{BodyExt, Full};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tokio::net::TcpStream;

use crate::agy_routing::redact_clean_text;
use crate::chat_attachments::prepare_room_uploads;
use crate::computer_use::test_helpers::{unique_temp_dir, write_mock_helper_script};
use crate::config::{Config, HostMode};
use crate::conversation_grounding::test_helpers::{
    insert_bot_message, insert_session_item, open_db_with_migrations, seed_bot_conversations,
};
use crate::conversation_grounding::{
    CODE_QUOTE_NOT_FOUND, ConversationRefVerifier, ConversationScope, RefVerdict,
};
use crate::decision_evidence::normalize_genui_block_agent_input;
use crate::decision_grounding::FileLineGrounder;
use crate::direct_api::test_helpers::{
    Fixture, SENTINEL_ANTHROPIC, SENTINEL_OPENAI, SENTINEL_PROMPT, StaticKeys, StubAction,
    StubServer,
};
use crate::direct_api::transport::{
    DirectApiHttpRequest, LoopbackDirectApiTransport, LoopbackTransportBuilder, build_auth_header,
    validate_target,
};
use crate::direct_api::{
    DirectApiCallOutcome, DirectApiErrorDetails, DirectApiExecutor, DirectApiRuntime,
    DirectApiSecret,
};
use crate::mcp_schema_compat::is_class_b_disabled_values;
use crate::server::spawn_server;
use crate::session_runner::capture_test_cli_stream;
use crate::turn_files::{MAX_FILES, MAX_PATCH, MAX_TURN_PATCH};

fn open_db() -> Arc<DeskDb> {
    open_db_with_migrations(&af_desk_db::test_support::migrations_dir())
}

fn migrations_dir() -> PathBuf {
    af_desk_db::test_support::migrations_dir()
}

fn insert_room_message(db: &DeskDb, seq: i64, row: &Value, text: &str) {
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO p4_room_messages
                (msg_id, room_id, chain_id, origin_class, author_ref, taint, body_ref, body_text, body_sha256, envelope_xml, created_at, seq_order)
             VALUES (?1, 'r1', NULL, ?2, 'a', ?3, 'ref', ?4, 'sha', NULL, 1, ?5)",
            params![
                row["id"].as_str().expect("id"),
                row["role"].as_str().expect("role"),
                row["taint"].as_i64().unwrap_or(0),
                text,
                seq
            ],
        )?;
        Ok(())
    })
    .expect("room message");
}

fn expand_corpus(rows: &[Value]) -> Vec<(Value, String)> {
    let mut out = Vec::new();
    for row in rows {
        if let Some(count) = row["repeat"].as_u64() {
            let prefix = row["idPrefix"].as_str().expect("idPrefix");
            for i in 1..=count {
                let mut expanded = row.clone();
                expanded["id"] = json!(format!("{prefix}{i}"));
                let text = row["text"]
                    .as_str()
                    .expect("text")
                    .replace("{i}", &i.to_string());
                out.push((expanded, text));
            }
        } else if let Some(rep) = row.get("textRepeat") {
            let text = format!(
                "{}{}",
                rep["prefix"].as_str().unwrap_or_default(),
                rep["unit"]
                    .as_str()
                    .expect("unit")
                    .repeat(rep["count"].as_u64().expect("count") as usize)
            );
            out.push((row.clone(), text));
        } else {
            out.push((row.clone(), row["text"].as_str().expect("text").to_string()));
        }
    }
    out
}

fn run_fixture_case(case: &Value) {
    let id = case["id"].as_str().expect("id");
    let db = open_db();
    let scope = &case["scope"];
    let rows = expand_corpus(case["corpus"].as_array().expect("corpus"));
    let kind = scope["kind"].as_str().expect("kind");
    if kind == "bot" {
        seed_bot_conversations(&db);
    }
    if kind == "room" {
        af_desk_db::test_support::seed_room_bots(&db, &["bot-a"]);
        db.create_or_upsert_p4_room(&json!({
            "roomId": "r1", "name": "r1", "mode": "coordinator",
            "memberBotIds": ["bot-a"], "starterPrompt": "go"
        }))
        .expect("room");
    }
    for (n, (row, text)) in rows.iter().enumerate() {
        let seq = n as i64 + 1;
        match kind {
            "session" => {
                let marked = row["ownerMarker"].as_bool().unwrap_or(true);
                let item_kind = if row["role"] == "assistant" {
                    "assistant_message"
                } else {
                    "user_message"
                };
                insert_session_item(
                    &db,
                    row["id"].as_str().expect("id"),
                    seq,
                    item_kind,
                    text,
                    marked,
                );
            }
            "bot" => insert_bot_message(&db, seq, row, text),
            _ => insert_room_message(&db, seq, row, text),
        }
    }
    if scope["purging"] == true {
        match kind {
            "room" => db.enqueue_history_purge("room", "r1").expect("purge"),
            _ => db
                .enqueue_bot_conversation_purge("b1", "c1")
                .expect("purge"),
        }
    }
    let conversation = match kind {
        "session" => scope["sessionId"]
            .as_str()
            .map(|sid| ConversationScope::session(Arc::clone(&db), sid)),
        "bot" => Some(ConversationScope::bot(
            Arc::clone(&db),
            "b1",
            scope["conversationId"].as_str(),
        )),
        _ => Some(ConversationScope::room(Arc::clone(&db), "r1")),
    };
    let class_b_off = if case["classBOff"] == true {
        is_class_b_disabled_values(Some("1"), None)
    } else {
        is_class_b_disabled_values(None, None)
    };
    let mut grounder = FileLineGrounder::new(None).with_conversation(
        ConversationRefVerifier::with_class_b(conversation, class_b_off),
    );
    let mut block = case["card"].clone();
    let normalization = normalize_genui_block_agent_input(&mut block, &redact_clean_text);
    let grounding = grounder.ground_genui_block(&mut block);

    let expected = &case["expected"];
    if let Some(evidence) = expected.get("evidence") {
        assert_eq!(
            &block["options"][0]["impact"][0]["evidence"], evidence,
            "{id}: surviving evidence"
        );
    } else {
        assert!(
            block["options"][0].get("impact").is_none(),
            "{id}: claim must leave impact: {block}"
        );
    }
    match expected.get("unverified") {
        Some(unverified) => assert_eq!(&block["unverified"], unverified, "{id}: unverified"),
        None => assert!(
            block.get("unverified").is_none(),
            "{id}: no unverified: {block}"
        ),
    }
    if expected.get("recommendation") == Some(&Value::Null) {
        assert!(
            block.get("recommendation").is_none(),
            "{id}: recommendation removed"
        );
    }
    let metrics =
        crate::decision_metrics::CardMetrics::from_block(&block, &normalization, &grounding)
            .expect("decision block metrics");
    assert_eq!(
        json!({
            "claimsTotal": metrics.claims_total,
            "claimsGrounded": metrics.claims_grounded,
            "unverifiedCount": metrics.unverified_count,
            "codes": metrics.codes,
            "evidenceDropped": metrics.evidence_dropped,
            "kinds": metrics.kinds,
            "recommendationState": metrics.recommendation_state,
        }),
        expected["metrics"],
        "{id}: metrics"
    );
}

#[test]
fn t_ref_corpus_server_side_matches_shared_fixture_for_every_scope() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join(
        "../../../design/fixtures/decision-cards/conversation-ref/01-quote-verification.json",
    );
    let fixture: Value =
        serde_json::from_str(&std::fs::read_to_string(path).expect("read")).expect("parse");
    let cases = fixture["cases"].as_array().expect("cases");
    assert_eq!(cases.len(), 51);
    for case in cases {
        run_fixture_case(case);
    }
}

#[test]
fn empty_or_missing_quote_is_rejected_even_with_a_matching_corpus() {
    let db = open_db();
    insert_session_item(&db, "u1", 1, "user_message", "owner sentence here", true);
    let mut verifier = ConversationRefVerifier::with_class_b(
        Some(ConversationScope::session(Arc::clone(&db), "s1")),
        false,
    );
    assert_eq!(
        verifier.verify(None, ""),
        RefVerdict::Rejected(CODE_QUOTE_NOT_FOUND)
    );
    let mut grounder = FileLineGrounder::new(None).with_conversation(
        ConversationRefVerifier::with_class_b(Some(ConversationScope::session(db, "s1")), false),
    );
    let mut block = json!({
        "kind": "choice_list",
        "options": [{
            "id": "a",
            "title": "A",
            "pros": [{ "text": "claim", "evidence": [{ "kind": "conversation_ref" }] }]
        }]
    });
    grounder.ground_genui_block(&mut block);
    assert!(block["options"][0].get("pros").is_none(), "{block}");
    assert_eq!(block["unverified"][0]["code"], "quote_not_found");
}

#[test]
fn room_upload_metadata_follows_commit_even_if_response_receiver_is_gone() {
    let root = std::env::temp_dir().join(new_uuid());
    let migrations = af_desk_db::test_support::migrations_dir();
    let db = DeskDb::open_in_memory(Some(&migrations)).unwrap();
    db.create_or_upsert_p4_room(&json!({"roomId":"files"}))
        .unwrap();
    let flags = crate::policy_shadow::room_turn_grant_flags(
        "files",
        af_protocol::policy::ElevationGrant::Absent,
    );
    let body = json!({"content":"keep","attachments":[
        {"name":"note.txt","mimeType":"text/plain","dataBase64":"aGVsbG8="}
    ]});
    let (response, receiver) = tokio::sync::oneshot::channel();
    drop(receiver);
    let (sanitized, mut pending) = prepare_room_uploads(&root, "files", &body).unwrap();
    let path = pending.files()[0].path.clone();
    let sent = db
        .send_p4_room_request(
            "files",
            &sanitized,
            &flags,
            None,
            Some(&mut |tx| pending.publish_room(tx, "files")),
        )
        .unwrap();
    let _ = response.send((sent, pending.finish()));
    let before = db.get_p4_room("files").unwrap();
    let (sanitized, mut pending) = prepare_room_uploads(&root, "files", &body).unwrap();
    let rejected_path = pending.files()[0].path.clone();
    let result = db.send_p4_room_request(
        "files",
        &sanitized,
        &flags,
        None,
        Some(&mut |tx| {
            pending.publish_room(tx, "files")?;
            Err(std::io::Error::other("publication interrupted").into())
        }),
    );
    assert!(matches!(result, Err(af_desk_db::DbError::Io(_))));
    drop(pending);
    assert!(!rejected_path.exists());
    assert_eq!(fs::read(&path).unwrap(), b"hello");
    assert_eq!(
        db.get_p4_room("files").unwrap()["messages"],
        before["messages"]
    );
    let rows: i64 = db
        .with_conn(|conn| {
            Ok(conn.query_row(
        "SELECT COUNT(*) FROM artifacts a JOIN temp_blob t ON t.id=a.id AND t.relpath=a.path
         JOIN blob_pin p ON p.blob_id=t.id WHERE p.owner_id='files' AND a.sha256=?1",
        [format!("{:x}", Sha256::digest(b"hello"))], |row| row.get(0),
    )?)
        })
        .unwrap();
    assert_eq!(rows, 1);
    fs::remove_dir_all(root).unwrap();
}

#[cfg(unix)]
async fn http_req(
    port: u16,
    token: &str,
    method: Method,
    path: &str,
    body: Option<Value>,
) -> (StatusCode, Value, String) {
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
    let text = String::from_utf8_lossy(&raw).into_owned();
    let parsed = serde_json::from_slice::<Value>(&raw).unwrap_or(Value::Null);
    (status, parsed, text)
}

#[cfg(unix)]
#[tokio::test]
async fn http_routes_sse_stream_and_mcp_tools_work_end_to_end() {
    let temp = unique_temp_dir("http-e2e");
    let lock_home = temp.join("home");
    let data_dir = temp.join("data");
    fs::create_dir_all(&lock_home).expect("lock home");
    fs::create_dir_all(&data_dir).expect("data dir");

    let pid_file = temp.join("server_helper.pid");
    let helper_bin = write_mock_helper_script(&temp, "normal", Some(&pid_file));

    let token = "cu-e2e-test-token-0123456789abcdef";
    let cfg = Config {
        port: 0,
        host: "127.0.0.1".to_string(),
        token: token.to_string(),
        allowed_origins: Vec::new(),
        legacy_upstream: None,
        shadow_log: None,
        lock_home,
        data_dir: Some(data_dir.clone()),
        web_dir: None,
        migrations_dir: Some(migrations_dir()),
        version: "0.2.0-cu".to_string(),
        instance_id: "cu-e2e".to_string(),
        attach_port: None,
        headless_host: false,
        enable_ssh_attach: false,
        host_mode: HostMode::Normal,
        resume_cmd: None,
    };

    let srv = spawn_server(cfg, None).await.expect("spawn server");
    srv.computer_use().set_test_helper(Some(helper_bin));
    srv.computer_use().set_dry_run_os_commands(true);
    let port = srv.port();

    let (st, created_bot, _) = http_req(
        port,
        token,
        Method::POST,
        "/api/bots",
        Some(json!({ "name": "CU Route Bot", "kind": "specialist", "autonomyLevel": 2 })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let bot_id = created_bot
        .get("botId")
        .or_else(|| created_bot.get("bot").and_then(|b| b.get("botId")))
        .and_then(Value::as_str)
        .expect("botId")
        .to_string();

    let (st, _, _) = http_req(
        port,
        token,
        Method::PUT,
        &format!("/api/bots/{bot_id}/capabilities"),
        Some(json!({
            "capability": "computer.app",
            "scope": { "bundleIds": ["com.apple.Safari"] }
        })),
    )
    .await;
    assert!(st.is_success());

    let (st, status_json, _) =
        http_req(port, token, Method::GET, "/api/computer/status", None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(status_json["platform"], "macos");
    assert_eq!(status_json["helperAvailable"], true);
    assert_eq!(status_json["accessibilityGranted"], true);
    assert_eq!(status_json["screenRecordingGranted"], true);
    assert_eq!(status_json["sessionLocked"], false);
    assert_eq!(status_json["estopActive"], false);
    assert_eq!(status_json["activeSessions"], json!([]));

    let (st, open_ok, _) = http_req(
        port,
        token,
        Method::POST,
        "/api/computer/permissions/open",
        Some(json!({ "pane": "accessibility" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(open_ok, json!({ "ok": true, "pane": "accessibility" }));

    let (st, bad_open, _) = http_req(
        port,
        token,
        Method::POST,
        "/api/computer/permissions/open",
        Some(json!({ "pane": "accessibility", "extraField": true })),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
    assert_eq!(bad_open["error"]["code"], "invalid_request_body");

    let (st, bad_reset, _) = http_req(
        port,
        token,
        Method::POST,
        "/api/computer/permissions/reset",
        Some(json!({ "scope": "invalid_scope" })),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
    assert_eq!(bad_reset["error"]["code"], "invalid_request_body");

    let (st, bad_action, _) = http_req(
        port,
        token,
        Method::POST,
        &format!("/api/bots/{bot_id}/computer/action"),
        Some(json!({ "method": "ping", "unknown": 1 })),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
    assert_eq!(bad_action["error"]["code"], "invalid_request_body");

    let (st, bad_takeover, _) = http_req(
        port,
        token,
        Method::POST,
        &format!("/api/bots/{bot_id}/computer/takeover"),
        Some(json!({ "mode": "bogus" })),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
    assert_eq!(bad_takeover["error"]["code"], "invalid_request_body");

    let (st, reset_ok, _) = http_req(
        port,
        token,
        Method::POST,
        "/api/computer/permissions/reset",
        Some(json!({ "scope": "all" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(reset_ok["ok"], true);
    assert_eq!(
        reset_ok["commands"],
        json!([
            "tccutil reset Accessibility com.agentflow.desk.computer-use",
            "tccutil reset ScreenCapture com.agentflow.desk.computer-use"
        ])
    );

    let (st, state1, _) = http_req(
        port,
        token,
        Method::POST,
        &format!("/api/bots/{bot_id}/computer/action"),
        Some(json!({
            "method": "get_app_state",
            "params": { "bundleId": "com.apple.Safari" }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(state1["status"], "executed");
    assert_eq!(state1["untrusted"], true);
    assert_eq!(state1["result"]["untrusted"], true);
    let diff1 = state1["treeDiff"].as_str().unwrap_or_default();
    assert!(diff1.contains("<computer_use_untrusted_output>"));
    assert!(diff1.contains("+ n1 AXButton"));

    let (st, state2, _) = http_req(
        port,
        token,
        Method::POST,
        &format!("/api/bots/{bot_id}/computer/action"),
        Some(json!({
            "method": "get_app_state",
            "params": { "bundleId": "com.apple.Safari" }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let diff2 = state2["treeDiff"].as_str().unwrap_or_default();
    assert!(diff2.contains("~ n1 AXButton"));
    assert!(diff2.contains("+ n3 AXTextField"));
    assert!(diff2.contains("- n2 AXStaticText"));

    let (st, _, sse_body) = http_req(
        port,
        token,
        Method::GET,
        &format!("/api/bots/{bot_id}/computer/stream?once=1"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let data_line = sse_body
        .lines()
        .find_map(|line| line.strip_prefix("data: "))
        .expect("sse status data line");
    let sse_json: Value = serde_json::from_str(data_line).expect("parse sse json");
    assert_eq!(sse_json["takeoverState"], "idle");
    assert_eq!(sse_json["arbiterOwner"], "none");
    assert_eq!(sse_json["activeApp"], "Safari");
    assert_eq!(sse_json["helperAvailable"], true);
    assert_eq!(sse_json["estopped"], false);
    assert!(sse_json["lastActionSummary"].as_str().is_some());

    let (st, tools_resp, _) = http_req(
        port,
        token,
        Method::POST,
        "/mcp",
        Some(json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let tool_names: Vec<&str> = tools_resp["result"]["tools"]
        .as_array()
        .expect("tools array")
        .iter()
        .filter_map(|t| t["name"].as_str())
        .collect();
    for expected in [
        "computer_list_apps",
        "computer_list_windows",
        "computer_get_app_state",
        "computer_click",
        "computer_set_value",
        "computer_type_text",
        "computer_press_key",
        "computer_scroll",
        "computer_activate_app",
    ] {
        assert!(
            tool_names.contains(&expected),
            "missing MCP tool {expected}"
        );
    }

    let (st, mcp_list, _) = http_req(
        port,
        token,
        Method::POST,
        "/mcp",
        Some(json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "tools/call",
            "params": {
                "name": "computer_list_apps",
                "arguments": { "botId": bot_id }
            }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(mcp_list["result"]["isError"], false);
    assert_eq!(
        mcp_list["result"]["structuredContent"]["status"],
        "executed"
    );

    let (st, mcp_blocked, _) = http_req(
        port,
        token,
        Method::POST,
        "/mcp",
        Some(json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "tools/call",
            "params": {
                "name": "computer_click",
                "arguments": {
                    "botId": bot_id,
                    "bundleId": "com.1password.1password",
                    "refId": "pw1"
                }
            }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(mcp_blocked["result"]["isError"], true);
    assert_eq!(
        mcp_blocked["result"]["structuredContent"]["status"],
        "denied"
    );

    let (st, mcp_estop, _) = http_req(
        port,
        token,
        Method::POST,
        "/mcp",
        Some(json!({
            "jsonrpc": "2.0",
            "id": 4,
            "method": "tools/call",
            "params": {
                "name": "desk.bots.estop",
                "arguments": { "enabled": true }
            }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(mcp_estop["result"]["structuredContent"]["estop"], true);
    assert_eq!(srv.computer_use().active_helper_count().await, 0);

    let (st, clear_estop, _) = http_req(
        port,
        token,
        Method::POST,
        "/mcp",
        Some(json!({
            "jsonrpc": "2.0",
            "id": 5,
            "method": "tools/call",
            "params": {
                "name": "desk.bots.estop",
                "arguments": { "enabled": false }
            }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(clear_estop["result"]["structuredContent"]["estop"], false);

    let (st, respawn_act, _) = http_req(
        port,
        token,
        Method::POST,
        &format!("/api/bots/{bot_id}/computer/action"),
        Some(json!({ "method": "ping", "params": {} })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(respawn_act["status"], "executed");
    assert_eq!(srv.computer_use().active_helper_count().await, 1);

    let (st, http_estop, _) = http_req(
        port,
        token,
        Method::POST,
        "/api/bots/estop",
        Some(json!({ "enabled": true })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(http_estop["estop"], true);
    assert_eq!(srv.computer_use().active_helper_count().await, 0);

    let (st, stop_resp, _) = http_req(
        port,
        token,
        Method::POST,
        &format!("/api/bots/{bot_id}/computer/stop"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(
        stop_resp,
        json!({
            "botId": bot_id,
            "stopped": true,
            "takeoverState": "idle",
            "arbiterOwner": "none"
        })
    );

    srv.shutdown().await;
    let _ = fs::remove_dir_all(&temp);
}

#[test]
fn policy_shadow_blocks_default_model_and_backups_for_direct_api() {
    let settings = json!({
        "providers": {
            "defaultModels": { "openai-responses": "gpt-5-mini" },
            "failover": { "openai-responses": { "autoSwitch": true } },
            "allowlist": [{ "provider": "openai-responses", "model": "gpt-5", "account": "acc-1" }]
        }
    });
    let input = crate::policy_shadow::build_model_resolution_input(
        &settings,
        "openai-responses",
        None,
        Some("acc-1"),
        false,
        vec![af_policy::AccountCandidate {
            account: "acc-backup".to_string(),
            ready: true,
        }],
    );
    assert_eq!(input.default_model, None);
    assert!(!input.backup_switch_enabled);
    assert!(input.backup_accounts.is_empty());
}

#[tokio::test]
async fn direct_api_pre_dispatch_release_overrun_lock_and_server_boot_reconcile() {
    let migrations = migrations_dir();
    let fixture = Fixture::new_with_migrations(
        "pre-rel",
        DirectApiRuntime::AnthropicMessages,
        10_000,
        &migrations,
    );
    let stub = StubServer::start(vec![]).await;
    let transport = Arc::new(
        LoopbackDirectApiTransport::for_loopback(
            stub.addr,
            Duration::from_secs(2),
            Duration::from_secs(2),
        )
        .expect("loopback"),
    );
    let keys = Arc::new(StaticKeys::new(&fixture.account_id, SENTINEL_ANTHROPIC));
    keys.clear(&fixture.account_id);
    let executor = fixture.executor(transport, keys);
    let err = executor
        .execute(&fixture.context("t-rel", 0), &fixture.request(200), None)
        .await
        .expect_err("missing key pre-dispatch");
    assert_eq!(err.code(), "account_unavailable");
    assert_eq!(stub.hits(), 0);
    let rec = fixture
        .db
        .direct_api_call(&DirectApiCallId {
            bot_id: fixture.bot_id.clone(),
            turn_id: "t-rel".to_string(),
            call_index: 0,
        })
        .expect("call lookup")
        .expect("record");
    assert_eq!(rec.status, DirectApiCallStatus::Released);
    assert_eq!(
        rec.release_reason,
        Some(DirectApiReleaseReason::NeverAttempted)
    );
    let budget = fixture
        .db
        .direct_api_budget(&fixture.bot_id)
        .expect("budget");
    assert_eq!(budget.remaining_micro_usd, 10_000);

    let fixture_ov = Fixture::new_with_migrations(
        "overrun",
        DirectApiRuntime::OpenaiResponses,
        10_000,
        &migrations,
    );
    let stub_ov = StubServer::start(vec![StubAction::Json {
        status: 200,
        body: json!({
            "status": "completed",
            "output": [{"type": "message", "content": [{"type": "output_text", "text": "huge"}]}],
            "usage": {"input_tokens": 50000, "output_tokens": 5000}
        }),
    }])
    .await;
    let transport_ov = Arc::new(
        LoopbackDirectApiTransport::for_loopback(
            stub_ov.addr,
            Duration::from_secs(2),
            Duration::from_secs(2),
        )
        .expect("loopback"),
    );
    let keys_ov = Arc::new(StaticKeys::new(&fixture_ov.account_id, SENTINEL_OPENAI));
    let executor_ov = fixture_ov.executor(transport_ov, keys_ov);
    let outcome = executor_ov
        .execute(
            &fixture_ov.context("t-over", 0),
            &fixture_ov.request(200),
            None,
        )
        .await
        .expect("overrun handled");
    assert!(matches!(outcome, DirectApiCallOutcome::OverrunLocked(_)));
    let budget_ov = fixture_ov
        .db
        .direct_api_budget(&fixture_ov.bot_id)
        .expect("budget");
    assert!(budget_ov.budget_locked);
    let blocked = executor_ov
        .execute(
            &fixture_ov.context("t-after-lock", 0),
            &fixture_ov.request(200),
            None,
        )
        .await
        .expect_err("locked budget must block");
    assert_eq!(blocked.code(), "direct_api_budget_unavailable");
    assert_eq!(stub_ov.hits(), 1);

    let pending_id = DirectApiCallId {
        bot_id: fixture.bot_id.clone(),
        turn_id: "t-boot".to_string(),
        call_index: 0,
    };
    let reserved = fixture
        .db
        .reserve_direct_api_call(&DirectApiReservation {
            id: pending_id.clone(),
            runtime: fixture.runtime.as_str().to_string(),
            model: fixture.model.clone(),
            account_id: fixture.account_id.clone(),
            binding_generation: 1,
            key_generation: 1,
            estop_epoch: 0,
            rate_revision: 1,
            reserved_micro_usd: 500,
        })
        .expect("reserve");
    assert!(matches!(reserved, DirectApiReserveOutcome::Fresh(_)));
    let lock_home = fixture.root.join("lock");
    let cfg = Config {
        host: "127.0.0.1".to_string(),
        port: 0,
        token: "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef".to_string(),
        version: "0.7.14-direct-api-boot".to_string(),
        host_mode: HostMode::Normal,
        attach_port: None,
        headless_host: true,
        enable_ssh_attach: false,
        instance_id: "inst-direct-api-boot".to_string(),
        legacy_upstream: None,
        shadow_log: None,
        allowed_origins: Vec::new(),
        resume_cmd: None,
        lock_home,
        data_dir: Some(fixture.data_dir.clone()),
        web_dir: None,
        migrations_dir: Some(af_desk_db::test_support::migrations_dir()),
    };
    let state = crate::server::ServerState::from_config(cfg, 0, None)
        .await
        .expect("server boot");
    state.release_lock();
    let reconciled = fixture
        .db
        .direct_api_call(&pending_id)
        .expect("lookup")
        .expect("exists");
    assert_eq!(reconciled.status, DirectApiCallStatus::UnknownOutcome);

    let secret = DirectApiSecret::new(SENTINEL_ANTHROPIC.to_string()).expect("secret");
    assert_eq!(format!("{secret}"), "[REDACTED]");
    assert_eq!(format!("{secret:?}"), "[REDACTED]");
    let auth = build_auth_header(DirectApiRuntime::AnthropicMessages, secret);
    assert!(!format!("{auth:?}").contains(SENTINEL_ANTHROPIC));
    let req_dbg = format!("{:?}", fixture.request(100));
    assert!(!req_dbg.contains(SENTINEL_PROMPT));
    let allowed_hosts = vec!["api.anthropic.com".to_string()];
    let target = validate_target(
        DirectApiRuntime::AnthropicMessages,
        "https://api.anthropic.com/v1/messages",
        &allowed_hosts,
    )
    .expect("target");
    let http_req = DirectApiHttpRequest {
        target,
        auth,
        body: b"secret-body".to_vec(),
        extra_headers: vec![],
    };
    assert!(!format!("{http_req:?}").contains(SENTINEL_ANTHROPIC));
}

#[test]
fn turn_diff_caps_file_count_and_patch_bytes_before_persistence() {
    let large = "한".repeat(MAX_PATCH);
    let changes = (0..MAX_FILES * 3).map(|n| {
        json!({"path": format!("src/file{n}"), "kind":"update", "diff": if n < 7 { large.as_str() } else { "" }})
    }).collect::<Vec<_>>();
    let line = json!({"type":"item.completed","item":{"type":"file_change","id":"i1","status":"completed","changes":changes}});
    let (out, files) = capture_test_cli_stream(
        "codex",
        &format!("{line}\n{{\"last_agent_message\":\"ok\"}}"),
    );
    assert_eq!(out.text, "ok");
    let evidence = files.unwrap();
    assert_eq!(evidence["truncated"], true);
    let files = evidence["files"].as_array().unwrap();
    assert_eq!(files.len(), MAX_FILES);
    assert_eq!(
        files.last().unwrap()["path"],
        format!("src/file{}", MAX_FILES - 1)
    );
    assert!(
        files
            .iter()
            .all(|f| f["patch"].as_str().is_none_or(|p| p.len() <= MAX_PATCH))
    );
    assert!(
        files
            .iter()
            .filter_map(|f| f["patch"].as_str())
            .map(str::len)
            .sum::<usize>()
            <= MAX_TURN_PATCH
    );
    assert_eq!(files[0]["patch"].as_str().unwrap().len(), 4095);
    assert_eq!(files[0]["patchTruncated"], true);
    assert!(files[6].get("patch").is_none());
    assert_eq!(files[6]["patchTruncated"], true);
    assert_eq!(files[7]["patch"], "");
    assert_eq!(files[7]["patchTruncated"], false);
}

#[test]
fn turn_diff_does_not_promote_a_proposal_patch_to_an_applied_patch() {
    let start = json!({"type":"item.started","item":{"type":"file_change","id":"f",
        "changes":[{"path":"app.rs","kind":"update","diff":"+proposal"}]}});
    let end = json!({"type":"item.completed","item":{"type":"file_change","id":"f","status":"completed",
        "changes":[{"path":"app.rs","kind":"update"}]}});
    let (output, files) = capture_test_cli_stream("codex", &format!("{start}\n{end}"));
    assert!(output.text.is_empty());
    let evidence = files.unwrap();
    assert_eq!(evidence["files"][0]["state"], "proposed");
    assert_eq!(evidence["files"][0]["patch"], "+proposal");
    assert_eq!(evidence["files"][1]["state"], "applied");
    assert!(evidence["files"][1].get("patch").is_none());
}

#[test]
fn turn_diff_claude_matches_tool_results_by_id_not_order() {
    let calls = json!({"type":"assistant","message":{"content":[
        {"type":"tool_use","id":"r","name":"Read","input":{"file_path":"a.rs"}},
        {"type":"tool_use","id":"w","name":"Edit","input":{"file_path":"b.rs"}},
        {"type":"tool_use","id":"p","name":"Write","input":{"file_path":"c.rs","content":"not a patch"}},
        {"type":"tool_use","id":"x","name":"Edit","input":{"file_path":"d.rs"}}
    ]}});
    let edit = json!({"type":"user","tool_use_result":{"filePath":"/repo/b.rs","structuredPatch":[
        {"oldStart":1,"oldLines":1,"newStart":1,"newLines":1,"lines":["-x","+y"]}
    ]},"message":{"content":[{"type":"tool_result","tool_use_id":"w"}]}});
    let results = json!({"type":"user","message":{"content":[
        {"type":"tool_result","tool_use_id":"x","is_error":true},
        {"type":"tool_result","tool_use_id":"r"}
    ]}});
    let (_, files) = capture_test_cli_stream("claude", &format!("{calls}\n{edit}\n{results}"));
    let evidence = files.unwrap();
    let files = evidence["files"].as_array().unwrap();
    assert_eq!(files.len(), 4);
    assert_eq!(files[0]["state"], "read");
    assert_eq!(files[1]["path"], "/repo/b.rs");
    assert_eq!(files[1]["state"], "applied");
    assert_eq!(files[1]["patch"], "@@ -1,1 +1,1 @@\n-x\n+y\n");
    assert_eq!(files[2]["state"], "proposed");
    assert!(files[2].get("patch").is_none());
    assert_eq!(files[3]["state"], "failed");
}

#[test]
fn turn_diff_does_not_treat_summaries_or_replayed_conversation_as_file_evidence() {
    let source = json!({"messages":[{"type":"assistant","message":{"content":[{"type":"tool_use","name":"Write","input":{"file_path":"earlier"}}]}}],
        "toolEvents":[{"name":"file_change","detail":"not an attributed path"}],"result":"I edited something"});
    let (output, files) = capture_test_cli_stream("claude", &source.to_string());
    assert_eq!(output.text, "I edited something");
    assert!(files.is_none());
}
