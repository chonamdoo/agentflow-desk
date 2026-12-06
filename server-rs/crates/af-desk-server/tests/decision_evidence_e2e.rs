#![forbid(unsafe_code)]

use std::fs;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use af_desk_db::DeskDb;
use af_desk_db::rooms::RoomActionProposalInsert;
use af_desk_server::config::{Config, HostMode};
use af_desk_server::server::spawn_server;
use http_body_util::{BodyExt, Full};
use hyper::{Method, Request, StatusCode};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::TcpStream;

fn unique_temp_dir(label: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let dir =
        std::env::temp_dir().join(format!("af-dc1-e2e-{label}-{}-{nanos}", std::process::id()));
    fs::create_dir_all(&dir).expect("create temp dir");
    dir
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
        .map(|v| serde_json::to_vec(&v).expect("serialize body"))
        .unwrap_or_default();
    let req = Request::builder()
        .method(method)
        .uri(path)
        .header("host", format!("127.0.0.1:{port}"))
        .header("authorization", format!("Bearer {token}"))
        .header("content-type", "application/json")
        .body(Full::new(bytes::Bytes::from(bytes)))
        .expect("build request");
    let resp = sender.send_request(req).await.expect("send request");
    let status = resp.status();
    let raw = resp
        .into_body()
        .collect()
        .await
        .expect("collect body")
        .to_bytes()
        .to_vec();
    let parsed = serde_json::from_slice(&raw).unwrap_or_else(|_| json!({}));
    (status, parsed)
}

#[tokio::test]
async fn s26_s27_s28_room_commit_and_genui_post_evidence_normalization_e2e() {
    let root = unique_temp_dir("srv");
    let data_dir = root.join("data");
    let lock_home = root.join("home");
    fs::create_dir_all(&data_dir).expect("data_dir");
    fs::create_dir_all(&lock_home).expect("lock_home");
    let token = "dc1-e2e-test-token-0123456789abcdef";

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
        migrations_dir: Some(af_desk_db::test_support::migrations_dir()),
        version: "0.7.10-test".to_string(),
        instance_id: "dc1-e2e".to_string(),
        attach_port: None,
        headless_host: false,
        host_mode: HostMode::Normal,
        resume_cmd: None,
    };
    let srv = spawn_server(cfg, None).await.expect("spawn server");
    let port = srv.local_addr.port();

    let (st, bot_created) = http_req(
        port,
        token,
        Method::POST,
        "/api/bots",
        Some(json!({
            "slug": "dc1-bot",
            "displayName": "DC1 Bot",
            "role": "researcher"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{bot_created}");
    let bot_id = bot_created["bot"]["botId"]
        .as_str()
        .expect("botId")
        .to_string();

    let (st, room_created) = http_req(
        port,
        token,
        Method::POST,
        "/api/bots/rooms",
        Some(json!({
            "roomId": "room-dc1-s26",
            "name": "DC1 Room",
            "mode": "coordinator",
            "coordinatorBotId": bot_id,
            "memberBotIds": [bot_id]
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{room_created}");

    let db_path = data_dir.join("agentflow.db");
    let db =
        DeskDb::open(&db_path, Some(&af_desk_db::test_support::migrations_dir())).expect("open db");
    let options_with_claims = serde_json::to_string(&json!([
        {
            "optionId": "opt-save",
            "actionKind": "save_research_artifact",
            "label": "Save artifact",
            "params": {
                "title": "DC1 Verified Findings",
                "content": "# DC1 Report\nBacked by evidence."
            },
            "impact": [{
                "text": "Writes markdown report",
                "evidence": [{ "kind": "file_line", "path": "server-rs/crates/af-desk-server/src/routes_batch3/bots_platform.rs", "line": 1521 }]
            }],
            "pros": [{
                "text": "Preserves array optionsJson",
                "evidence": [{ "kind": "measured_value", "metric": "columns", "value": "15" }]
            }]
        }
    ]))
    .expect("options_json");
    let evidence_json = serde_json::to_string(&json!({
        "recommendation": {
            "optionId": "opt-save",
            "reason": "Direct evidence present",
            "evidence": [{ "kind": "measured_value", "metric": "columns", "value": "15" }]
        }
    }))
    .expect("evidence_json");
    let card = db
        .create_p4_room_action_proposal_card(
            "room-dc1-s26",
            None,
            Some(&bot_id),
            &RoomActionProposalInsert {
                reason: "S26 commit with claims".to_string(),
                prompt: Some("Select option".to_string()),
                options_json: options_with_claims,
                evidence_json: Some(evidence_json.clone()),
                expires_at: Some(af_desk_db::write::now_millis() + 60_000),
            },
        )
        .expect("create proposal card");
    let card_id = card["cardId"].as_str().expect("cardId").to_string();

    let (st, committed) = http_req(
        port,
        token,
        Method::POST,
        &format!("/api/bots/rooms/room-dc1-s26/cards/{card_id}/commit"),
        Some(json!({
            "actionKind": "save_research_artifact",
            "optionId": "opt-save"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{committed}");
    assert_eq!(committed["card"]["status"], "committed");
    assert_eq!(committed["card"]["evidenceJson"], evidence_json);
    let artifact_rel = committed["execution"]["artifactPath"]
        .as_str()
        .expect("artifactPath");
    let saved_artifact = fs::read_to_string(data_dir.join(artifact_rel)).expect("read artifact");
    assert!(saved_artifact.contains("DC1 Verified Findings"));

    let secret = "sk-ant-api03-abcdefghijklmnopqrstuvwxyz0123456789ABCDEF";
    let (st, s27_post) = http_req(
        port,
        token,
        Method::POST,
        &format!("/api/bots/{bot_id}/genui"),
        Some(json!({
            "blockId": "blk-s27",
            "kind": "choice_list",
            "title": "Choose implementation",
            "content": {
                "options": [
                    {
                        "id": "a",
                        "title": "Option A",
                        "impact": [{
                            "text": "Runs check",
                            "evidence": [{
                                "kind": "command_output",
                                "command": "env",
                                "output": format!("key={secret}")
                            }]
                        }],
                        "pros": [{ "text": "Unbacked pro on S27" }]
                    }
                ]
            }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{s27_post}");
    assert!(s27_post["content"]["options"][0].get("pros").is_none());
    assert_eq!(s27_post["content"]["unverified"][0]["origin"], "host");
    assert_eq!(s27_post["content"]["unverified"][0]["code"], "no_evidence");
    assert_eq!(s27_post["content"]["unverified"][0]["optionId"], "a");
    let s27_str = s27_post.to_string();
    assert!(!s27_str.contains("sk-ant-api03"), "{s27_str}");

    let (st, s27_get) = http_req(
        port,
        token,
        Method::GET,
        &format!("/api/bots/{bot_id}/genui/blk-s27"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{s27_get}");
    assert_eq!(s27_get["content"]["unverified"][0]["code"], "no_evidence");

    let (st, s28_post) = http_req(
        port,
        token,
        Method::POST,
        &format!("/api/bots/{bot_id}/genui"),
        Some(json!({
            "blockId": "blk-s28",
            "kind": "choice_list",
            "title": "Bad evidence shape",
            "content": {
                "options": [
                    {
                        "id": "a",
                        "title": "Option A",
                        "pros": [{
                            "text": "Has unknown key",
                            "evidence": [{ "kind": "link", "url": "https://example.com", "unknownField": true }]
                        }]
                    }
                ]
            }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{s28_post}");
    assert_eq!(s28_post["blockId"], "blk-s28");
    assert!(s28_post["content"]["options"][0].get("pros").is_none());
    assert_eq!(
        s28_post["content"]["unverified"].as_array().map(Vec::len),
        Some(1)
    );
    assert_eq!(s28_post["content"]["unverified"][0]["origin"], "host");
    assert_eq!(
        s28_post["content"]["unverified"][0]["code"],
        "evidence_rejected"
    );

    let (st, nested_secret_post) = http_req(
        port,
        token,
        Method::POST,
        &format!("/api/bots/{bot_id}/genui"),
        Some(json!({
            "blockId": "blk-nested-payload-secret",
            "kind": "choice_list",
            "title": "Nested payload redaction and outer root strip",
            "triangulation": { "outcome": "agree" },
            "recommendation": { "optionId": "a", "reason": "Outer smuggled rec", "evidence": [] },
            "unverified": [{ "text": "Outer spoof", "origin": "host", "code": "no_evidence" }],
            "impact": [{ "text": "Outer impact" }],
            "content": {
                "payload": {
                    "options": [
                        {
                            "id": "a",
                            "title": "Option A",
                            "impact": [{
                                "text": "Runs check in nested payload",
                                "evidence": [{
                                    "kind": "command_output",
                                    "command": "env",
                                    "output": format!("key={secret}")
                                }]
                            }],
                            "pros": [{ "text": "Unbacked in nested payload" }]
                        }
                    ]
                }
            }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{nested_secret_post}");
    assert!(nested_secret_post.get("triangulation").is_none());
    assert!(nested_secret_post.get("recommendation").is_none());
    assert!(nested_secret_post.get("unverified").is_none());
    assert!(nested_secret_post.get("impact").is_none());
    assert!(
        nested_secret_post["content"]["payload"]["options"][0]
            .get("pros")
            .is_none()
    );
    assert_eq!(
        nested_secret_post["content"]["payload"]["unverified"][0]["origin"],
        "host"
    );
    assert_eq!(
        nested_secret_post["content"]["payload"]["unverified"][0]["code"],
        "no_evidence"
    );
    assert!(!nested_secret_post.to_string().contains("sk-ant-api03"));

    let (st, nested_host_post) = http_req(
        port,
        token,
        Method::POST,
        &format!("/api/bots/{bot_id}/genui"),
        Some(json!({
            "blockId": "blk-nested-payload-host-keys",
            "kind": "choice_list",
            "title": "Nested payload host-only spoof",
            "content": {
                "payload": {
                    "options": [
                        {
                            "id": "a",
                            "title": "Option A",
                            "pros": [{
                                "text": "Backed",
                                "evidence": [{ "kind": "measured_value", "metric": "m", "value": "1" }]
                            }]
                        }
                    ],
                    "triangulation": { "outcome": "agree" },
                    "unverified": [{ "text": "Spoof", "origin": "host", "code": "no_evidence" }]
                }
            }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{nested_host_post}");
    assert!(
        nested_host_post["content"]["payload"]
            .get("triangulation")
            .is_none()
    );
    assert!(
        nested_host_post["content"]["payload"]["options"][0]
            .get("pros")
            .is_none()
    );
    assert_eq!(
        nested_host_post["content"]["payload"]["unverified"]
            .as_array()
            .map(Vec::len),
        Some(1)
    );
    assert_eq!(
        nested_host_post["content"]["payload"]["unverified"][0]["code"],
        "evidence_rejected"
    );

    let (st, nested_host_get) = http_req(
        port,
        token,
        Method::GET,
        &format!("/api/bots/{bot_id}/genui/blk-nested-payload-host-keys"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{nested_host_get}");
    assert!(
        nested_host_get["content"]["payload"]
            .get("triangulation")
            .is_none()
    );
    assert_eq!(
        nested_host_get["content"]["payload"]["unverified"][0]["code"],
        "evidence_rejected"
    );

    let (st, nested_cap_post) = http_req(
        port,
        token,
        Method::POST,
        &format!("/api/bots/{bot_id}/genui"),
        Some(json!({
            "blockId": "blk-nested-payload-caps",
            "kind": "choice_list",
            "title": "Nested payload cap violation",
            "content": {
                "payload": {
                    "options": (0..20).map(|i| json!({
                        "id": format!("o{i}"),
                        "title": format!("O{i}"),
                        "impact": [{ "text": "1" }, { "text": "2" }, { "text": "3" }]
                    })).collect::<Vec<_>>()
                }
            }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{nested_cap_post}");
    assert_eq!(
        nested_cap_post["content"]["payload"]["unverified"][0]["code"],
        "evidence_rejected"
    );

    let (st, form_empty_kind_post) = http_req(
        port,
        token,
        Method::POST,
        &format!("/api/bots/{bot_id}/genui"),
        Some(json!({
            "blockId": "blk-form-empty-kind-fallback",
            "kind": "",
            "componentType": "form",
            "title": "Empty kind form fallback",
            "content": {
                "fields": [{ "id": "f1", "label": "Field 1" }],
                "options": [{ "id": "opt-1", "title": "Smuggled option" }],
                "recommendation": {
                    "optionId": "opt-1",
                    "reason": "Smuggled recommendation",
                    "evidence": [{ "kind": "measured_value", "metric": "m", "value": "1" }]
                }
            }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{form_empty_kind_post}");
    assert!(form_empty_kind_post["content"].get("options").is_none());
    assert!(
        form_empty_kind_post["content"]
            .get("recommendation")
            .is_none()
    );
    assert_eq!(
        form_empty_kind_post["content"]["unverified"][0]["code"],
        "option_mismatch"
    );

    let (st, form_null_content_kind_post) = http_req(
        port,
        token,
        Method::POST,
        &format!("/api/bots/{bot_id}/genui"),
        Some(json!({
            "blockId": "blk-form-null-content-kind-fallback",
            "title": "Content null kind form fallback",
            "content": {
                "kind": Value::Null,
                "componentType": "form",
                "fields": [{ "id": "f1", "label": "Field 1" }],
                "options": [{ "id": "opt-1", "title": "Smuggled option" }],
                "recommendation": {
                    "optionId": "opt-1",
                    "reason": "Smuggled recommendation",
                    "evidence": [{ "kind": "measured_value", "metric": "m", "value": "1" }]
                }
            }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{form_null_content_kind_post}");
    assert!(
        form_null_content_kind_post["content"]
            .get("options")
            .is_none()
    );
    assert!(
        form_null_content_kind_post["content"]
            .get("recommendation")
            .is_none()
    );
    assert_eq!(
        form_null_content_kind_post["content"]["unverified"][0]["code"],
        "option_mismatch"
    );

    srv.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}
