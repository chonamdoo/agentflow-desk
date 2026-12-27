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
        enable_ssh_attach: false,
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

mod c18_grounding_and_replay {

    use std::fs;
    use std::io::{BufRead, BufReader, Read};
    #[cfg(unix)]
    use std::os::unix::fs::PermissionsExt;
    use std::path::{Path, PathBuf};
    use std::process::{Child, Stdio};
    use std::sync::Arc;
    use std::time::{Duration, SystemTime, UNIX_EPOCH};

    use af_desk_db::DeskDb;
    use af_desk_db::rooms::RoomActionProposalInsert;
    use af_desk_db::rusqlite::params;
    use af_desk_server::config::{Config, HostMode};
    use af_desk_server::conversation_grounding::{ConversationRefVerifier, ConversationScope};
    use af_desk_server::decision_evidence::{
        CardEvidence, EvidenceClaim, EvidenceItem, OptionClaims,
    };
    use af_desk_server::decision_grounding::FileLineGrounder;
    use af_desk_server::server::spawn_server;
    use af_desk_server::session_genui::build_session_genui_blocks_in;
    use af_desk_server::triangulation::run_evidence_check;
    use http_body_util::{BodyExt, Full};
    use hyper::{Method, Request, StatusCode};
    use hyper_util::rt::TokioIo;
    use serde_json::{Value, json};
    use tokio::net::TcpStream;
    use tokio::task::JoinSet;

    const OWNER_TOKEN: &str = "c18-owner-test-token-0123456789abcdef";

    struct TempDirGuard(PathBuf);

    impl TempDirGuard {
        fn new(label: &str) -> Self {
            let nanos = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos();
            let dir = std::env::temp_dir()
                .join(format!("af-c18-e2e-{label}-{}-{nanos}", std::process::id()));
            fs::create_dir_all(&dir).expect("create temp dir");
            Self(dir)
        }

        fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for TempDirGuard {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    async fn http_req(
        port: u16,
        token: Option<&str>,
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
        let mut builder = Request::builder()
            .method(method)
            .uri(path)
            .header("host", format!("127.0.0.1:{port}"))
            .header("content-type", "application/json");
        if let Some(tok) = token {
            builder = builder.header("authorization", format!("Bearer {tok}"));
        }
        let req = builder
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

    async fn spawn_test_server(
        root: &Path,
    ) -> (u16, PathBuf, af_desk_server::server::RunningServer) {
        let data_dir = root.join("data");
        let lock_home = root.join("home");
        fs::create_dir_all(&data_dir).expect("data_dir");
        fs::create_dir_all(&lock_home).expect("lock_home");
        let cfg = Config {
            port: 0,
            host: "127.0.0.1".to_string(),
            token: OWNER_TOKEN.to_string(),
            allowed_origins: Vec::new(),
            legacy_upstream: None,
            shadow_log: None,
            lock_home,
            data_dir: Some(data_dir.clone()),
            web_dir: None,
            migrations_dir: Some(af_desk_db::test_support::migrations_dir()),
            version: "0.7.10-test".to_string(),
            instance_id: "c18-e2e".to_string(),
            attach_port: None,
            headless_host: false,
            enable_ssh_attach: false,
            host_mode: HostMode::Normal,
            resume_cmd: None,
        };
        let srv = spawn_server(cfg, None).await.expect("spawn server");
        let port = srv.local_addr.port();
        (port, data_dir, srv)
    }

    async fn pair_mobile_session(port: u16, scope: &str, device_name: &str) -> (String, String) {
        let (st, pair_res) = http_req(
            port,
            Some(OWNER_TOKEN),
            Method::POST,
            "/api/network/mobile-pair",
            Some(json!({
                "scope": scope,
                "allowLoopback": true
            })),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "issue pair code: {pair_res}");
        let code = pair_res["code"].as_str().expect("pair code").to_string();

        let (st, exchange_res) = http_req(
            port,
            None,
            Method::POST,
            "/api/auth/pair/exchange",
            Some(json!({
                "code": code,
                "deviceName": device_name,
                "scope": scope
            })),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "pair exchange: {exchange_res}");
        let session_id = exchange_res["sessionId"]
            .as_str()
            .expect("sessionId")
            .to_string();
        let token = exchange_res["sessionToken"]
            .as_str()
            .expect("sessionToken")
            .to_string();
        (session_id, token)
    }

    fn count_files_in_dir(dir: &Path) -> usize {
        fs::read_dir(dir)
            .map(|rd| {
                rd.filter_map(Result::ok)
                    .filter(|entry| entry.file_type().is_ok_and(|ft| ft.is_file()))
                    .count()
            })
            .unwrap_or(0)
    }

    #[tokio::test]
    async fn c18_workspace_grounding_rejects_fabricated_out_of_range_traversal_quotes_and_rechecks_after_edit()
     {
        let root = TempDirGuard::new("grounding");
        let repo_dir = root.path().join("workspace");
        let outside_dir = root.path().join("outside");
        fs::create_dir_all(repo_dir.join("src")).expect("workspace src");
        fs::create_dir_all(&outside_dir).expect("outside dir");
        fs::write(repo_dir.join("src/real.rs"), "line1\nline2\nline3\n").expect("write real.rs");
        fs::write(repo_dir.join(".env"), "SECRET=1\n").expect("write .env");
        fs::write(outside_dir.join("secret.txt"), "top-secret\n").expect("write outside");
        #[cfg(unix)]
        std::os::unix::fs::symlink(
            outside_dir.join("secret.txt"),
            repo_dir.join("escape-link.txt"),
        )
        .expect("create escaping symlink");

        let (port, data_dir, srv) = spawn_test_server(root.path()).await;

        let (st, proj_created) = http_req(
            port,
            Some(OWNER_TOKEN),
            Method::POST,
            "/api/projects",
            Some(json!({
                "name": "C18 Workspace",
                "path": repo_dir.to_string_lossy()
            })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED, "{proj_created}");
        let project_id = proj_created["project"]["id"]
            .as_str()
            .or_else(|| proj_created["id"].as_str())
            .expect("project id")
            .to_string();

        let (st, bot_created) = http_req(
            port,
            Some(OWNER_TOKEN),
            Method::POST,
            "/api/bots",
            Some(json!({
                "slug": "c18-ground-bot",
                "displayName": "C18 Grounding Bot",
                "role": "reviewer",
                "projectId": project_id
            })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED, "{bot_created}");
        let bot_id = bot_created["bot"]["botId"]
            .as_str()
            .expect("botId")
            .to_string();

        let db = Arc::new(
            DeskDb::open(
                &data_dir.join("agentflow.db"),
                Some(&af_desk_db::test_support::migrations_dir()),
            )
            .expect("open db"),
        );
        db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO bot_conversations (conversation_id, bot_id, title, created_at, updated_at)
                 VALUES ('conv-c18', ?1, 'C18 Conv', 1, 1)",
                params![bot_id],
            )?;
            conn.execute(
                "INSERT INTO bot_chat_messages
                    (message_id, conversation_id, bot_id, seq, role, content, linked_approval_id, linked_run_id, created_at)
                 VALUES
                    ('msg-owner-1', 'conv-c18', ?1, 1, 'user', 'Please keep canary rollout under ten percent first', NULL, NULL, 1),
                    ('msg-assistant-1', 'conv-c18', ?1, 2, 'assistant', 'Assistant fabricated quote should never verify', NULL, NULL, 2)",
                params![bot_id],
            )?;
            Ok(())
        })
        .expect("seed bot conversation");

        let build_draft_payload = |block_id: &str| {
            let mut cons = vec![
                json!({
                    "text": "Missing file citation",
                    "evidence": [{ "kind": "file_line", "path": "src/missing.rs", "line": 1 }]
                }),
                json!({
                    "text": "Out of range line citation",
                    "evidence": [{ "kind": "file_line", "path": "src/real.rs", "line": 4 }]
                }),
                json!({
                    "text": "Path traversal parent escape",
                    "evidence": [{ "kind": "file_line", "path": "../outside/secret.txt", "line": 1 }]
                }),
            ];
            let mut impact = vec![
                json!({
                    "text": "Valid workspace file citation",
                    "evidence": [{ "kind": "file_line", "path": "src/real.rs", "line": 1, "lineEnd": 3 }]
                }),
                json!({
                    "text": "Valid owner conversation quote",
                    "evidence": [{ "kind": "conversation_ref", "quote": "keep canary rollout under ten percent" }]
                }),
                json!({
                    "text": "Forbidden env path citation",
                    "evidence": [{ "kind": "file_line", "path": ".env", "line": 1 }]
                }),
            ];
            #[cfg(unix)]
            {
                impact[2] = json!({
                    "text": "Symlink escape citation",
                    "evidence": [{ "kind": "file_line", "path": "escape-link.txt", "line": 1 }]
                });
                cons[2] = json!({
                    "text": "Path traversal and forbidden file",
                    "evidence": [
                        { "kind": "file_line", "path": "../outside/secret.txt", "line": 1 },
                        { "kind": "file_line", "path": ".env", "line": 1 }
                    ]
                });
            }
            json!({
                "blockId": block_id,
                "kind": "choice_list",
                "title": "C18 Grounding Draft",
                "projectId": project_id,
                "conversationId": "conv-c18",
                "status": "submitted",
                "approvalId": "apr-spoofed",
                "deliveredAt": 999999,
                "submittedValues": { "choice": "opt-a" },
                "content": {
                    "options": [
                        {
                            "id": "opt-a",
                            "title": "Canary Deploy",
                            "impact": impact,
                            "pros": [
                                {
                                    "text": "Fabricated conversation quote",
                                    "evidence": [{ "kind": "conversation_ref", "quote": "this quote was never written by the owner" }]
                                },
                                {
                                    "text": "Assistant message quote must not count",
                                    "evidence": [{ "kind": "conversation_ref", "quote": "Assistant fabricated quote should never verify" }]
                                },
                                {
                                    "text": "Absolute path escape",
                                    "evidence": [{ "kind": "file_line", "path": "/etc/passwd", "line": 1 }]
                                }
                            ],
                            "cons": cons
                        }
                    ],
                    "recommendation": {
                        "optionId": "opt-a",
                        "reason": "Backed only by fabricated line",
                        "evidence": [{ "kind": "file_line", "path": "src/real.rs", "line": 99 }]
                    }
                }
            })
        };

        for attempt in 0..2 {
            let (st, created) = http_req(
                port,
                Some(OWNER_TOKEN),
                Method::POST,
                &format!("/api/bots/{bot_id}/genui"),
                Some(build_draft_payload("blk-c18-draft")),
            )
            .await;
            assert_eq!(st, StatusCode::CREATED, "attempt {attempt}: {created}");
            assert_eq!(created["status"], "open");
            assert!(created.get("approvalId").is_none());
            assert!(created.get("deliveredAt").is_none());
            assert!(created.get("submittedValues").is_none());
            assert!(created["content"].get("recommendation").is_none());

            let opt = &created["content"]["options"][0];
            let surviving_impact = opt["impact"].as_array().expect("surviving impact");
            assert_eq!(surviving_impact.len(), 2, "{created}");
            assert_eq!(surviving_impact[0]["evidence"][0]["path"], "src/real.rs");
            assert_eq!(
                surviving_impact[1]["evidence"][0]["messageId"],
                "msg-owner-1"
            );
            assert!(opt.get("pros").is_none(), "all fake pros must move: {opt}");
            assert!(opt.get("cons").is_none(), "all bad cons must move: {opt}");

            let unverified = created["content"]["unverified"]
                .as_array()
                .expect("unverified items");
            assert!(
                unverified.iter().all(|u| u["origin"] == "host"),
                "{unverified:?}"
            );
            let code_for = |text: &str| {
                unverified
                    .iter()
                    .find(|u| u["text"].as_str() == Some(text))
                    .and_then(|u| u["code"].as_str())
            };
            assert_eq!(code_for("Missing file citation"), Some("file_not_found"));
            assert_eq!(
                code_for("Out of range line citation"),
                Some("line_out_of_range")
            );
            assert_eq!(
                code_for("Fabricated conversation quote"),
                Some("quote_not_found")
            );
            assert_eq!(
                code_for("Assistant message quote must not count"),
                Some("quote_not_found")
            );
            assert_eq!(code_for("Absolute path escape"), Some("invalid_evidence"));
            #[cfg(unix)]
            {
                assert_eq!(code_for("Symlink escape citation"), Some("file_not_found"));
                assert_eq!(
                    code_for("Path traversal and forbidden file"),
                    Some("file_not_found")
                );
            }
            #[cfg(not(unix))]
            {
                assert_eq!(
                    code_for("Forbidden env path citation"),
                    Some("file_not_found")
                );
                assert_eq!(
                    code_for("Path traversal parent escape"),
                    Some("invalid_evidence")
                );
            }
            assert!(
                unverified
                    .iter()
                    .any(|u| u["field"] == "recommendation" && u["code"] == "invalid_evidence"),
                "{unverified:?}"
            );
        }

        let approvals_count: i64 = db
            .with_conn(|conn| {
                Ok(conn.query_row(
                    "SELECT COUNT(*) FROM bot_approvals WHERE bot_id = ?1",
                    params![bot_id],
                    |r| r.get(0),
                )?)
            })
            .expect("count approvals");
        assert_eq!(approvals_count, 0);

        let (st, initial_ok) = http_req(
            port,
            Some(OWNER_TOKEN),
            Method::POST,
            &format!("/api/bots/{bot_id}/genui"),
            Some(json!({
                "blockId": "blk-c18-recheck",
                "kind": "choice_list",
                "title": "Re-verify after source mutation",
                "projectId": project_id,
                "content": {
                    "options": [{
                        "id": "opt-1",
                        "title": "Use line 3",
                        "impact": [{
                            "text": "Line 3 currently exists",
                            "evidence": [{ "kind": "file_line", "path": "src/real.rs", "line": 3 }]
                        }]
                    }],
                    "recommendation": {
                        "optionId": "opt-1",
                        "reason": "Line 3 verified before edit",
                        "evidence": [{ "kind": "file_line", "path": "src/real.rs", "line": 3 }]
                    }
                }
            })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED, "{initial_ok}");
        assert_eq!(
            initial_ok["content"]["options"][0]["impact"]
                .as_array()
                .map(Vec::len),
            Some(1)
        );
        assert!(initial_ok["content"].get("recommendation").is_some());

        fs::write(repo_dir.join("src/real.rs"), "only-line-1\n").expect("shrink real.rs");

        let (st, rechecked) = http_req(
            port,
            Some(OWNER_TOKEN),
            Method::POST,
            &format!("/api/bots/{bot_id}/genui"),
            Some(json!({
                "blockId": "blk-c18-recheck",
                "kind": "choice_list",
                "title": "Re-verify after source mutation",
                "projectId": project_id,
                "content": {
                    "options": [{
                        "id": "opt-1",
                        "title": "Use line 3",
                        "impact": [{
                            "text": "Line 3 currently exists",
                            "evidence": [{ "kind": "file_line", "path": "src/real.rs", "line": 3 }]
                        }]
                    }],
                    "recommendation": {
                        "optionId": "opt-1",
                        "reason": "Line 3 verified before edit",
                        "evidence": [{ "kind": "file_line", "path": "src/real.rs", "line": 3 }]
                    }
                }
            })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED, "{rechecked}");
        assert!(rechecked["content"]["options"][0].get("impact").is_none());
        assert!(rechecked["content"].get("recommendation").is_none());
        let rechecked_unv = rechecked["content"]["unverified"]
            .as_array()
            .expect("rechecked unverified");
        assert!(
            rechecked_unv.iter().any(|u| {
                u["text"] == "Line 3 currently exists" && u["code"] == "line_out_of_range"
            }),
            "{rechecked_unv:?}"
        );

        let ev_check_after_shrink = run_evidence_check(
            &[
                EvidenceItem {
                    kind: "file_line".to_string(),
                    path: Some("src/real.rs".to_string()),
                    line: Some(1),
                    ..Default::default()
                },
                EvidenceItem {
                    kind: "file_line".to_string(),
                    path: Some("src/real.rs".to_string()),
                    line: Some(3),
                    ..Default::default()
                },
            ],
            &[],
            Some(&repo_dir),
        );
        assert_eq!(ev_check_after_shrink.verified, vec!["file:src/real.rs:1"]);
        assert_eq!(
            ev_check_after_shrink.failed,
            vec!["file:src/real.rs:3 (line_out_of_range)"]
        );

        fs::remove_file(repo_dir.join("src/real.rs")).expect("delete real.rs");
        let ev_check_after_delete = run_evidence_check(
            &[EvidenceItem {
                kind: "file_line".to_string(),
                path: Some("src/real.rs".to_string()),
                line: Some(1),
                ..Default::default()
            }],
            &[],
            Some(&repo_dir),
        );
        assert!(ev_check_after_delete.verified.is_empty());
        assert_eq!(
            ev_check_after_delete.failed,
            vec!["file:src/real.rs:1 (not_found)"]
        );

        let (st, room_created) = http_req(
            port,
            Some(OWNER_TOKEN),
            Method::POST,
            "/api/bots/rooms",
            Some(json!({
                "roomId": "room-c18-ground",
                "name": "C18 Room Grounding",
                "mode": "coordinator",
                "coordinatorBotId": bot_id,
                "memberBotIds": [bot_id]
            })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED, "{room_created}");
        let mut room_options = vec![(
            Some("opt-r1".to_string()),
            OptionClaims {
                impact: vec![
                    EvidenceClaim {
                        text: "Deleted file in room proposal".to_string(),
                        evidence: vec![EvidenceItem {
                            kind: "file_line".to_string(),
                            path: Some("src/real.rs".to_string()),
                            line: Some(1),
                            ..Default::default()
                        }],
                    },
                    EvidenceClaim {
                        text: "Fabricated room quote".to_string(),
                        evidence: vec![EvidenceItem {
                            kind: "conversation_ref".to_string(),
                            quote: Some("nonexistent room owner quote".to_string()),
                            ..Default::default()
                        }],
                    },
                ],
                ..Default::default()
            },
        )];
        let mut room_ev = CardEvidence::default();
        let mut room_grounder =
            FileLineGrounder::new(Some(&repo_dir)).with_conversation(ConversationRefVerifier::new(
                ConversationScope::room(Arc::clone(&db), "room-c18-ground"),
            ));
        room_grounder.ground_card(
            &mut room_options,
            &mut OptionClaims::default(),
            &mut room_ev,
        );
        assert!(room_options[0].1.impact.is_empty());
        assert_eq!(room_ev.unverified.len(), 2);
        assert_eq!(
            room_ev.unverified[0].code.as_deref(),
            Some("file_not_found")
        );
        assert_eq!(
            room_ev.unverified[1].code.as_deref(),
            Some("quote_not_found")
        );

        let session_text = format!(
            "```a2ui\n{}\n```",
            json!({
                "kind": "choice_list",
                "title": "Session inline check",
                "options": [{
                    "id": "s1",
                    "title": "Option S1",
                    "impact": [{
                        "text": "Deleted file in session inline",
                        "evidence": [{ "kind": "file_line", "path": "src/real.rs", "line": 1 }]
                    }]
                }]
            })
        );
        let session_blocks = build_session_genui_blocks_in(
            &session_text,
            Some(repo_dir.clone()),
            ConversationScope::session(Arc::clone(&db), "sess-c18-none"),
        )
        .await;
        assert_eq!(session_blocks.entries.len(), 1);
        assert!(
            session_blocks.entries[0]["block"]["options"][0]
                .get("impact")
                .is_none()
        );
        assert_eq!(
            session_blocks.entries[0]["block"]["unverified"][0]["code"],
            "file_not_found"
        );

        srv.shutdown().await;
    }

    #[tokio::test]
    async fn c18_concurrent_and_replay_approvals_blocked_with_409_and_zero_duplicate_side_effects()
    {
        let root = TempDirGuard::new("replay");
        let (port, data_dir, srv) = spawn_test_server(root.path()).await;

        let (st, bot_created) = http_req(
            port,
            Some(OWNER_TOKEN),
            Method::POST,
            "/api/bots",
            Some(json!({
                "slug": "c18-replay-bot",
                "displayName": "C18 Replay Bot",
                "role": "ops"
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
            Some(OWNER_TOKEN),
            Method::POST,
            "/api/bots/rooms",
            Some(json!({
                "roomId": "room-c18-race",
                "name": "C18 Race Room",
                "mode": "coordinator",
                "coordinatorBotId": bot_id,
                "memberBotIds": [bot_id]
            })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED, "{room_created}");

        let db = DeskDb::open(
            &data_dir.join("agentflow.db"),
            Some(&af_desk_db::test_support::migrations_dir()),
        )
        .expect("open db");

        let card = db
            .create_p4_room_action_proposal_card(
                "room-c18-race",
                None,
                Some(&bot_id),
                &RoomActionProposalInsert {
                    reason: "Concurrent commit test".to_string(),
                    prompt: Some("Commit once".to_string()),
                    options_json: serde_json::to_string(&json!([{
                        "optionId": "opt-artifact",
                        "actionKind": "save_research_artifact",
                        "label": "Save once",
                        "params": {
                            "title": "Single Artifact",
                            "content": "Must be written exactly once."
                        }
                    }]))
                    .expect("options_json"),
                    evidence_json: Some("{}".to_string()),
                    expires_at: Some(af_desk_db::write::now_millis() + 60_000),
                },
            )
            .expect("create room card");
        let card_id = card["cardId"].as_str().expect("cardId").to_string();

        let mut commit_tasks = JoinSet::new();
        for _ in 0..6 {
            let path = format!("/api/bots/rooms/room-c18-race/cards/{card_id}/commit");
            commit_tasks.spawn(async move {
                http_req(
                    port,
                    Some(OWNER_TOKEN),
                    Method::POST,
                    &path,
                    Some(json!({
                        "actionKind": "save_research_artifact",
                        "optionId": "opt-artifact"
                    })),
                )
                .await
            });
        }
        let mut ok_commits = 0usize;
        let mut conflict_commits = 0usize;
        while let Some(res) = commit_tasks.join_next().await {
            let (st, body) = res.expect("join commit");
            match st {
                StatusCode::OK => ok_commits += 1,
                StatusCode::CONFLICT => {
                    assert_eq!(body["error"]["code"], "card_already_settled", "{body}");
                    conflict_commits += 1;
                }
                other => panic!("unexpected room commit status {other}: {body}"),
            }
        }
        assert_eq!(ok_commits, 1);
        assert_eq!(conflict_commits, 5);

        let (st, replay_commit) = http_req(
            port,
            Some(OWNER_TOKEN),
            Method::POST,
            &format!("/api/bots/rooms/room-c18-race/cards/{card_id}/commit"),
            Some(json!({
                "actionKind": "save_research_artifact",
                "optionId": "opt-artifact"
            })),
        )
        .await;
        assert_eq!(st, StatusCode::CONFLICT, "{replay_commit}");
        assert_eq!(replay_commit["error"]["code"], "card_already_settled");

        let artifacts_dir = data_dir.join("rooms/room-c18-race/artifacts");
        assert_eq!(count_files_in_dir(&artifacts_dir), 1);

        let expired_card = db
            .create_p4_room_action_proposal_card(
                "room-c18-race",
                None,
                Some(&bot_id),
                &RoomActionProposalInsert {
                    reason: "Expired commit test".to_string(),
                    prompt: None,
                    options_json: serde_json::to_string(&json!([{
                        "optionId": "opt-exp",
                        "actionKind": "save_research_artifact",
                        "label": "Expired",
                        "params": { "title": "Never Written", "content": "Expired" }
                    }]))
                    .expect("options_json"),
                    evidence_json: Some("{}".to_string()),
                    expires_at: Some(af_desk_db::write::now_millis() - 1_000),
                },
            )
            .expect("create expired card");
        let expired_card_id = expired_card["cardId"].as_str().expect("expired cardId");
        let (st, expired_resp) = http_req(
            port,
            Some(OWNER_TOKEN),
            Method::POST,
            &format!("/api/bots/rooms/room-c18-race/cards/{expired_card_id}/commit"),
            Some(json!({
                "actionKind": "save_research_artifact",
                "optionId": "opt-exp"
            })),
        )
        .await;
        assert_eq!(st, StatusCode::GONE, "{expired_resp}");
        assert_eq!(expired_resp["error"]["code"], "card_expired");
        assert_eq!(count_files_in_dir(&artifacts_dir), 1);

        let (st, genui_created) = http_req(
            port,
            Some(OWNER_TOKEN),
            Method::POST,
            &format!("/api/bots/{bot_id}/genui"),
            Some(json!({
                "blockId": "blk-c18-race",
                "kind": "choice_list",
                "title": "Race Submit",
                "conversationId": "conv-race-1",
                "content": {
                    "options": [{ "id": "opt-1", "title": "Proceed" }]
                }
            })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED, "{genui_created}");

        let mut submit_tasks = JoinSet::new();
        for _ in 0..6 {
            let path = format!("/api/bots/{bot_id}/genui/blk-c18-race/submit");
            submit_tasks.spawn(async move {
                http_req(
                    port,
                    Some(OWNER_TOKEN),
                    Method::POST,
                    &path,
                    Some(json!({ "values": { "selected": "opt-1" } })),
                )
                .await
            });
        }
        let mut approval_id = None;
        let mut conflict_submits = 0usize;
        while let Some(res) = submit_tasks.join_next().await {
            let (st, body) = res.expect("join submit");
            match st {
                StatusCode::CREATED => {
                    assert!(approval_id.is_none());
                    approval_id = body["approvalId"].as_str().map(ToString::to_string);
                }
                StatusCode::CONFLICT => {
                    assert_eq!(body["error"]["code"], "block_already_submitted", "{body}");
                    conflict_submits += 1;
                }
                other => panic!("unexpected genui submit status {other}: {body}"),
            }
        }
        let approval_id = approval_id.expect("single approval created");
        assert_eq!(conflict_submits, 5);

        let approval_rows: i64 = db
            .with_conn(|conn| {
                Ok(conn.query_row(
                    "SELECT COUNT(*) FROM bot_approvals WHERE bot_id = ?1 AND action_id = 'genui:blk-c18-race'",
                    params![bot_id],
                    |r| r.get(0),
                )?)
            })
            .expect("count genui approvals");
        assert_eq!(approval_rows, 1);

        for bad_decision in [
            json!("reject"),
            json!(" approve "),
            json!(" deny "),
            json!(false),
            json!(null),
            json!(0),
            json!(["deny"]),
        ] {
            let (st, bad_decision_resp) = http_req(
                port,
                Some(OWNER_TOKEN),
                Method::POST,
                &format!("/api/bots/{bot_id}/approvals/{approval_id}/execute"),
                Some(json!({ "decision": bad_decision })),
            )
            .await;
            assert_eq!(
                st,
                StatusCode::BAD_REQUEST,
                "bad decision {bad_decision}: {bad_decision_resp}"
            );
            assert_eq!(
                bad_decision_resp["error"]["code"], "invalid_decision",
                "bad decision {bad_decision}: {bad_decision_resp}"
            );
        }
        let status_after_bad_decisions: String = db
            .with_conn(|conn| {
                Ok(conn.query_row(
                    "SELECT status FROM bot_approvals WHERE approval_id = ?1",
                    params![approval_id],
                    |r| r.get(0),
                )?)
            })
            .expect("read approval status after bad decisions");
        assert_eq!(status_after_bad_decisions, "pending");

        let mut exec_tasks = JoinSet::new();
        for _ in 0..6 {
            let path = format!("/api/bots/{bot_id}/approvals/{approval_id}/execute");
            exec_tasks.spawn(async move {
                http_req(
                    port,
                    Some(OWNER_TOKEN),
                    Method::POST,
                    &path,
                    Some(json!({ "decision": "approve" })),
                )
                .await
            });
        }
        let mut ok_execs = 0usize;
        let mut conflict_execs = 0usize;
        while let Some(res) = exec_tasks.join_next().await {
            let (st, body) = res.expect("join exec");
            match st {
                StatusCode::OK => {
                    assert_eq!(body["genuiDelivered"], true, "{body}");
                    ok_execs += 1;
                }
                StatusCode::CONFLICT => {
                    conflict_execs += 1;
                }
                other => panic!("unexpected approval execute status {other}: {body}"),
            }
        }
        assert_eq!(ok_execs, 1);
        assert_eq!(conflict_execs, 5);

        let (st, replay_exec) = http_req(
            port,
            Some(OWNER_TOKEN),
            Method::POST,
            &format!("/api/bots/{bot_id}/approvals/{approval_id}/execute"),
            Some(json!({ "decision": "approve" })),
        )
        .await;
        assert_eq!(st, StatusCode::CONFLICT, "{replay_exec}");

        let delivered_msgs: i64 = db
            .with_conn(|conn| {
                Ok(conn.query_row(
                    "SELECT COUNT(*) FROM bot_chat_messages WHERE bot_id = ?1 AND client_message_id = ?2",
                    params![bot_id, format!("genui-submit:{approval_id}")],
                    |r| r.get(0),
                )?)
            })
            .expect("count delivered messages");
        assert_eq!(delivered_msgs, 1);

        let (st, _) = http_req(
            port,
            Some(OWNER_TOKEN),
            Method::POST,
            &format!("/api/bots/{bot_id}/genui"),
            Some(json!({
                "blockId": "blk-c18-deny",
                "kind": "choice_list",
                "title": "Deny and block late replay",
                "conversationId": "conv-deny-1",
                "content": { "options": [{ "id": "opt-1", "title": "Proceed" }] }
            })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED);

        let (st, deny_sub) = http_req(
            port,
            Some(OWNER_TOKEN),
            Method::POST,
            &format!("/api/bots/{bot_id}/genui/blk-c18-deny/submit"),
            Some(json!({ "values": { "selected": "opt-1" } })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED, "{deny_sub}");
        let deny_aid = deny_sub["approvalId"].as_str().expect("deny approvalId");

        let (st, denied_resp) = http_req(
            port,
            Some(OWNER_TOKEN),
            Method::POST,
            &format!("/api/bots/{bot_id}/approvals/{deny_aid}/execute"),
            Some(json!({ "decision": "deny" })),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{denied_resp}");

        let (st, late_approve) = http_req(
            port,
            Some(OWNER_TOKEN),
            Method::POST,
            &format!("/api/bots/{bot_id}/approvals/{deny_aid}/approve"),
            Some(json!({})),
        )
        .await;
        assert_eq!(st, StatusCode::CONFLICT, "{late_approve}");

        let (st, late_exec) = http_req(
            port,
            Some(OWNER_TOKEN),
            Method::POST,
            &format!("/api/bots/{bot_id}/approvals/{deny_aid}/execute"),
            Some(json!({ "decision": "approve" })),
        )
        .await;
        assert_eq!(st, StatusCode::CONFLICT, "{late_exec}");

        let (st, resurrect_resp) = http_req(
            port,
            Some(OWNER_TOKEN),
            Method::POST,
            &format!("/api/bots/{bot_id}/genui"),
            Some(json!({
                "blockId": "blk-c18-deny",
                "kind": "choice_list",
                "title": "Resurrect cancelled card",
                "status": "open",
                "content": { "options": [{ "id": "opt-1", "title": "Proceed" }] }
            })),
        )
        .await;
        assert_eq!(st, StatusCode::CONFLICT, "{resurrect_resp}");
        assert_eq!(resurrect_resp["error"]["code"], "block_already_settled");

        let denied_deliveries: i64 = db
            .with_conn(|conn| {
                Ok(conn.query_row(
                    "SELECT COUNT(*) FROM bot_chat_messages WHERE bot_id = ?1 AND client_message_id = ?2",
                    params![bot_id, format!("genui-submit:{deny_aid}")],
                    |r| r.get(0),
                )?)
            })
            .expect("count denied deliveries");
        assert_eq!(denied_deliveries, 0);

        srv.shutdown().await;
    }

    #[tokio::test]
    async fn c18_mobile_readonly_and_revoked_auth_fail_closed_with_zero_side_effects() {
        let root = TempDirGuard::new("auth");
        let (port, data_dir, srv) = spawn_test_server(root.path()).await;

        let (st, bot_created) = http_req(
            port,
            Some(OWNER_TOKEN),
            Method::POST,
            "/api/bots",
            Some(json!({
                "slug": "c18-auth-bot",
                "displayName": "C18 Auth Bot",
                "role": "ops"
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
            Some(OWNER_TOKEN),
            Method::POST,
            "/api/bots/rooms",
            Some(json!({
                "roomId": "room-c18-auth",
                "name": "C18 Auth Room",
                "mode": "coordinator",
                "coordinatorBotId": bot_id,
                "memberBotIds": [bot_id]
            })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED, "{room_created}");

        let (st, _) = http_req(
            port,
            Some(OWNER_TOKEN),
            Method::POST,
            &format!("/api/bots/{bot_id}/genui"),
            Some(json!({
                "blockId": "blk-auth-open",
                "kind": "choice_list",
                "title": "Auth Open Block",
                "content": { "options": [{ "id": "opt-1", "title": "Go" }] }
            })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED);

        let (st, _) = http_req(
            port,
            Some(OWNER_TOKEN),
            Method::POST,
            &format!("/api/bots/{bot_id}/genui"),
            Some(json!({
                "blockId": "blk-auth-pending",
                "kind": "choice_list",
                "title": "Auth Pending Approval Block",
                "conversationId": "conv-auth-1",
                "content": { "options": [{ "id": "opt-1", "title": "Go" }] }
            })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED);

        let (st, sub_pending) = http_req(
            port,
            Some(OWNER_TOKEN),
            Method::POST,
            &format!("/api/bots/{bot_id}/genui/blk-auth-pending/submit"),
            Some(json!({ "values": { "selected": "opt-1" } })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED, "{sub_pending}");
        let pending_aid = sub_pending["approvalId"]
            .as_str()
            .expect("pending approvalId")
            .to_string();

        let db = DeskDb::open(
            &data_dir.join("agentflow.db"),
            Some(&af_desk_db::test_support::migrations_dir()),
        )
        .expect("open db");
        let room_card = db
            .create_p4_room_action_proposal_card(
                "room-c18-auth",
                None,
                Some(&bot_id),
                &RoomActionProposalInsert {
                    reason: "Auth room card".to_string(),
                    prompt: Some("Select".to_string()),
                    options_json: serde_json::to_string(&json!([{
                        "optionId": "opt-auth-save",
                        "actionKind": "save_research_artifact",
                        "label": "Save",
                        "params": { "title": "Auth Artifact", "content": "Must not be written" }
                    }]))
                    .expect("options_json"),
                    evidence_json: Some("{}".to_string()),
                    expires_at: Some(af_desk_db::write::now_millis() + 60_000),
                },
            )
            .expect("create auth room card");
        let card_id = room_card["cardId"].as_str().expect("cardId").to_string();

        let (_ro_sid, ro_token) =
            pair_mobile_session(port, "mobile:readonly", "ReadOnlyPhone").await;
        let (std_sid, std_token) = pair_mobile_session(port, "mobile:standard", "OwnerPhone").await;
        let (_std_sid2, std_token2) =
            pair_mobile_session(port, "mobile:standard", "OwnerPhoneActive").await;

        let (st, ro_list) = http_req(
            port,
            Some(&ro_token),
            Method::GET,
            &format!("/api/bots/{bot_id}/genui"),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{ro_list}");

        let mutating_calls = vec![
            (
                format!("/api/bots/{bot_id}/genui"),
                json!({ "blockId": "blk-ro-create", "kind": "choice_list", "title": "Denied" }),
            ),
            (
                format!("/api/bots/{bot_id}/genui/blk-auth-open/submit"),
                json!({ "values": { "selected": "opt-1" } }),
            ),
            (
                format!("/api/bots/{bot_id}/genui/blk-auth-open/triangulate"),
                json!({}),
            ),
            (
                format!("/api/bots/{bot_id}/approvals/{pending_aid}/approve"),
                json!({}),
            ),
            (
                format!("/api/bots/{bot_id}/approvals/{pending_aid}/execute"),
                json!({ "decision": "approve" }),
            ),
            (
                format!("/api/bots/rooms/room-c18-auth/cards/{card_id}/commit"),
                json!({ "actionKind": "save_research_artifact", "optionId": "opt-auth-save" }),
            ),
            (
                format!("/api/bots/rooms/room-c18-auth/cards/{card_id}/triangulate"),
                json!({}),
            ),
        ];

        for (path, payload) in &mutating_calls {
            let (st, body) = http_req(
                port,
                Some(&ro_token),
                Method::POST,
                path,
                Some(payload.clone()),
            )
            .await;
            assert_eq!(
                st,
                StatusCode::FORBIDDEN,
                "mobile:readonly must be 403 on {path}: {body}"
            );
        }

        let (st, revoke_resp) = http_req(
            port,
            Some(OWNER_TOKEN),
            Method::DELETE,
            &format!("/api/network/devices/{std_sid}"),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK, "revoke mobile session: {revoke_resp}");

        let (st, revoked_get) = http_req(
            port,
            Some(&std_token),
            Method::GET,
            &format!("/api/bots/{bot_id}/genui"),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::UNAUTHORIZED, "{revoked_get}");

        for (path, payload) in &mutating_calls {
            let (st, body) = http_req(
                port,
                Some(&std_token),
                Method::POST,
                path,
                Some(payload.clone()),
            )
            .await;
            assert_eq!(
                st,
                StatusCode::UNAUTHORIZED,
                "revoked token must be 401 on {path}: {body}"
            );
        }

        let open_block = db
            .get_bot_genui_block(&bot_id, "blk-auth-open")
            .expect("get open block")
            .expect("present");
        assert_eq!(open_block["status"], "open");
        assert!(
            db.get_bot_genui_block(&bot_id, "blk-ro-create")
                .expect("get ro block")
                .is_none()
        );
        let card_after = db
            .get_p4_room_owner_card("room-c18-auth", &card_id)
            .expect("get card");
        assert_eq!(card_after["status"], "pending");
        assert_eq!(
            count_files_in_dir(&data_dir.join("rooms/room-c18-auth/artifacts")),
            0
        );

        let (approval_status, delivered_count): (String, i64) = db
            .with_conn(|conn| {
                let st: String = conn.query_row(
                    "SELECT status FROM bot_approvals WHERE approval_id = ?1",
                    params![pending_aid],
                    |r| r.get(0),
                )?;
                let cnt: i64 = conn.query_row(
                    "SELECT COUNT(*) FROM bot_chat_messages WHERE bot_id = ?1 AND client_message_id = ?2",
                    params![bot_id, format!("genui-submit:{pending_aid}")],
                    |r| r.get(0),
                )?;
                Ok((st, cnt))
            })
            .expect("check zero side effects");
        assert_eq!(approval_status, "pending");
        assert_eq!(delivered_count, 0);

        let (st, mobile_exec) = http_req(
            port,
            Some(&std_token2),
            Method::POST,
            &format!("/api/bots/{bot_id}/approvals/{pending_aid}/execute"),
            Some(json!({ "decision": "approve" })),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{mobile_exec}");
        assert_eq!(mobile_exec["genuiDelivered"], true);
        let recorded_actor: Option<String> = db
            .with_conn(|conn| {
                Ok(conn.query_row(
                    "SELECT approved_by FROM bot_approvals WHERE approval_id = ?1",
                    params![pending_aid],
                    |r| r.get(0),
                )?)
            })
            .expect("read approved_by");
        assert_eq!(recorded_actor.as_deref(), Some("mobile:standard"));

        srv.shutdown().await;
    }

    struct RealServerProcess {
        child: Option<Child>,
        port: u16,
        pid: u32,
    }

    impl RealServerProcess {
        fn spawn(
            root: &Path,
            data_dir: &Path,
            lock_home: &Path,
            token_path: &Path,
            label: &str,
        ) -> Self {
            let home_dir = root.join("proc-home");
            let xdg_state = root.join("xdg-state");
            fs::create_dir_all(&home_dir).expect("proc home");
            fs::create_dir_all(&xdg_state).expect("xdg state");
            let migrations_dir = af_desk_db::test_support::migrations_dir();
            let stderr_path = root.join(format!("server-{label}.stderr"));
            let stderr_file = fs::File::create(&stderr_path).expect("create stderr file");

            let mut cmd = af_desk_server::git_env::command_std_without_git_env(env!(
                "CARGO_BIN_EXE_af-desk-server"
            ));
            cmd.env("HOME", &home_dir)
                .env("XDG_STATE_HOME", &xdg_state)
                .env("AFDESK_MIGRATIONS_DIR", &migrations_dir)
                .env("PATH", "/usr/bin:/bin")
                .env_remove("AGENT_FLOW_STATE_ROOT")
                .env_remove("AF_BIN")
                .env_remove("AFDESK_TEST_PROVIDER_BIN")
                .args([
                    "--host",
                    "127.0.0.1",
                    "--port",
                    "0",
                    "--token-file",
                    token_path.to_str().expect("token path"),
                    "--lock-home",
                    lock_home.to_str().expect("lock path"),
                    "--data-dir",
                    data_dir.to_str().expect("data path"),
                    "--migrations-dir",
                    migrations_dir.to_str().expect("migrations path"),
                ])
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::from(stderr_file));

            let mut child = cmd.spawn().expect("spawn real af-desk-server");
            let pid = child.id();
            let mut reader = BufReader::new(child.stdout.take().expect("stdout pipe"));
            let port = loop {
                let mut line = String::new();
                let n = reader.read_line(&mut line).expect("read ready line");
                if n == 0 {
                    let _ = child.wait();
                    let err_log = fs::read_to_string(&stderr_path).unwrap_or_default();
                    panic!("af-desk-server ({label}) exited before ready:\n{err_log}");
                }
                if let Ok(v) = serde_json::from_str::<Value>(line.trim())
                    && v["ready"] == true
                    && let Some(p) = v["port"].as_u64().and_then(|num| u16::try_from(num).ok())
                    && p > 0
                {
                    break p;
                }
            };
            std::thread::spawn(move || {
                let mut sink = Vec::new();
                let _ = reader.read_to_end(&mut sink);
            });
            Self {
                child: Some(child),
                port,
                pid,
            }
        }

        async fn wait_healthy(&self) {
            tokio::time::timeout(Duration::from_secs(15), async {
                loop {
                    if let Ok(stream) = TcpStream::connect(("127.0.0.1", self.port)).await {
                        drop(stream);
                        let (st, _) = http_req(
                            self.port,
                            Some(OWNER_TOKEN),
                            Method::GET,
                            "/api/health",
                            None,
                        )
                        .await;
                        if st == StatusCode::OK {
                            return;
                        }
                    }
                    tokio::time::sleep(Duration::from_millis(30)).await;
                }
            })
            .await
            .expect("real af-desk-server healthy");
        }

        fn stop(&mut self) {
            if let Some(mut child) = self.child.take() {
                let _ = child.kill();
                let _ = child.wait();
            }
        }
    }

    impl Drop for RealServerProcess {
        fn drop(&mut self) {
            self.stop();
        }
    }

    #[tokio::test]
    async fn c18_real_server_process_restart_blocks_same_payload_replay_with_409_and_zero_side_effects()
     {
        let root = TempDirGuard::new("real-restart");
        let data_dir = root.path().join("data");
        let lock_home = root.path().join("lock");
        fs::create_dir_all(&data_dir).expect("data_dir");
        fs::create_dir_all(&lock_home).expect("lock_home");
        let token_path = root.path().join("owner.token");
        fs::write(&token_path, format!("{OWNER_TOKEN}\n")).expect("write token");
        #[cfg(unix)]
        fs::set_permissions(&token_path, fs::Permissions::from_mode(0o600)).expect("chmod token");

        let mut proc1 =
            RealServerProcess::spawn(root.path(), &data_dir, &lock_home, &token_path, "run1");
        proc1.wait_healthy().await;
        let port1 = proc1.port;
        let pid1 = proc1.pid;

        let (st, bot_created) = http_req(
            port1,
            Some(OWNER_TOKEN),
            Method::POST,
            "/api/bots",
            Some(json!({
                "slug": "c18-restart-bot",
                "displayName": "C18 Restart Bot",
                "role": "ops"
            })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED, "{bot_created}");
        let bot_id = bot_created["bot"]["botId"]
            .as_str()
            .expect("botId")
            .to_string();

        let (st, room_created) = http_req(
            port1,
            Some(OWNER_TOKEN),
            Method::POST,
            "/api/bots/rooms",
            Some(json!({
                "roomId": "room-c18-restart",
                "name": "C18 Restart Room",
                "mode": "coordinator",
                "coordinatorBotId": bot_id,
                "memberBotIds": [bot_id]
            })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED, "{room_created}");

        let db_path = data_dir.join("agentflow.db");
        let db1 = DeskDb::open(&db_path, Some(&af_desk_db::test_support::migrations_dir()))
            .expect("open db before restart");
        let card = db1
            .create_p4_room_action_proposal_card(
                "room-c18-restart",
                None,
                Some(&bot_id),
                &RoomActionProposalInsert {
                    reason: "Real process restart commit test".to_string(),
                    prompt: Some("Commit once across restart".to_string()),
                    options_json: serde_json::to_string(&json!([{
                        "optionId": "opt-restart-artifact",
                        "actionKind": "save_research_artifact",
                        "label": "Save once",
                        "params": {
                            "title": "Restart Persisted Artifact",
                            "content": "Written once before process restart."
                        }
                    }]))
                    .expect("options_json"),
                    evidence_json: Some("{}".to_string()),
                    expires_at: Some(af_desk_db::write::now_millis() + 60_000),
                },
            )
            .expect("create room card");
        let card_id = card["cardId"].as_str().expect("cardId").to_string();

        let commit_payload = json!({
            "actionKind": "save_research_artifact",
            "optionId": "opt-restart-artifact"
        });
        let (st, first_commit) = http_req(
            port1,
            Some(OWNER_TOKEN),
            Method::POST,
            &format!("/api/bots/rooms/room-c18-restart/cards/{card_id}/commit"),
            Some(commit_payload.clone()),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{first_commit}");

        let artifacts_dir = data_dir.join("rooms/room-c18-restart/artifacts");
        assert_eq!(count_files_in_dir(&artifacts_dir), 1);

        let (st, genui_created) = http_req(
            port1,
            Some(OWNER_TOKEN),
            Method::POST,
            &format!("/api/bots/{bot_id}/genui"),
            Some(json!({
                "blockId": "blk-c18-restart",
                "kind": "choice_list",
                "title": "Restart Persisted Decision",
                "conversationId": "conv-restart-1",
                "content": {
                    "options": [{ "id": "opt-1", "title": "Proceed" }]
                }
            })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED, "{genui_created}");

        let submit_payload = json!({ "values": { "selected": "opt-1" } });
        let (st, genui_submitted) = http_req(
            port1,
            Some(OWNER_TOKEN),
            Method::POST,
            &format!("/api/bots/{bot_id}/genui/blk-c18-restart/submit"),
            Some(submit_payload.clone()),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED, "{genui_submitted}");
        let approval_id = genui_submitted["approvalId"]
            .as_str()
            .expect("approvalId")
            .to_string();

        let approve_payload = json!({ "decision": "approve" });
        let (st, first_exec) = http_req(
            port1,
            Some(OWNER_TOKEN),
            Method::POST,
            &format!("/api/bots/{bot_id}/approvals/{approval_id}/execute"),
            Some(approve_payload.clone()),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{first_exec}");
        assert_eq!(first_exec["genuiDelivered"], true, "{first_exec}");

        let delivered_before: i64 = db1
            .with_conn(|conn| {
                Ok(conn.query_row(
                    "SELECT COUNT(*) FROM bot_chat_messages WHERE bot_id = ?1 AND client_message_id = ?2",
                    params![bot_id, format!("genui-submit:{approval_id}")],
                    |r| r.get(0),
                )?)
            })
            .expect("count delivered before restart");
        assert_eq!(delivered_before, 1);

        drop(db1);
        proc1.stop();

        let mut proc2 =
            RealServerProcess::spawn(root.path(), &data_dir, &lock_home, &token_path, "run2");
        assert_ne!(proc2.pid, pid1);
        proc2.wait_healthy().await;
        let port2 = proc2.port;

        let (st, block_after) = http_req(
            port2,
            Some(OWNER_TOKEN),
            Method::GET,
            &format!("/api/bots/{bot_id}/genui/blk-c18-restart"),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{block_after}");
        assert_eq!(block_after["status"], "submitted", "{block_after}");
        assert_eq!(block_after["approvalId"], approval_id, "{block_after}");
        assert!(block_after["deliveredAt"].is_i64(), "{block_after}");

        let (st, approvals_after) = http_req(
            port2,
            Some(OWNER_TOKEN),
            Method::GET,
            &format!("/api/bots/{bot_id}/approvals"),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{approvals_after}");
        let persisted_approval = approvals_after["approvals"]
            .as_array()
            .expect("approvals array")
            .iter()
            .find(|item| item["approvalId"] == approval_id)
            .expect("persisted approval after restart");
        assert_eq!(
            persisted_approval["status"], "consumed",
            "{persisted_approval}"
        );
        assert!(
            persisted_approval["consumedAt"].is_i64(),
            "{persisted_approval}"
        );

        let (st, replay_commit) = http_req(
            port2,
            Some(OWNER_TOKEN),
            Method::POST,
            &format!("/api/bots/rooms/room-c18-restart/cards/{card_id}/commit"),
            Some(commit_payload),
        )
        .await;
        assert_eq!(st, StatusCode::CONFLICT, "{replay_commit}");
        assert_eq!(replay_commit["error"]["code"], "card_already_settled");

        let (st, replay_submit) = http_req(
            port2,
            Some(OWNER_TOKEN),
            Method::POST,
            &format!("/api/bots/{bot_id}/genui/blk-c18-restart/submit"),
            Some(submit_payload),
        )
        .await;
        assert_eq!(st, StatusCode::CONFLICT, "{replay_submit}");
        assert_eq!(replay_submit["error"]["code"], "block_already_submitted");

        let (st, replay_exec) = http_req(
            port2,
            Some(OWNER_TOKEN),
            Method::POST,
            &format!("/api/bots/{bot_id}/approvals/{approval_id}/execute"),
            Some(approve_payload),
        )
        .await;
        assert_eq!(st, StatusCode::CONFLICT, "{replay_exec}");

        assert_eq!(count_files_in_dir(&artifacts_dir), 1);

        let db2 = DeskDb::open(&db_path, Some(&af_desk_db::test_support::migrations_dir()))
            .expect("open db after restart");
        let card_after = db2
            .get_p4_room_owner_card("room-c18-restart", &card_id)
            .expect("get room card after restart");
        assert_eq!(card_after["status"], "committed");

        let (approval_rows, approval_status, delivered_after): (i64, String, i64) = db2
            .with_conn(|conn| {
                let rows: i64 = conn.query_row(
                    "SELECT COUNT(*) FROM bot_approvals WHERE bot_id = ?1 AND action_id = 'genui:blk-c18-restart'",
                    params![bot_id],
                    |r| r.get(0),
                )?;
                let status: String = conn.query_row(
                    "SELECT status FROM bot_approvals WHERE approval_id = ?1",
                    params![approval_id],
                    |r| r.get(0),
                )?;
                let delivered: i64 = conn.query_row(
                    "SELECT COUNT(*) FROM bot_chat_messages WHERE bot_id = ?1 AND client_message_id = ?2",
                    params![bot_id, format!("genui-submit:{approval_id}")],
                    |r| r.get(0),
                )?;
                Ok((rows, status, delivered))
            })
            .expect("verify side effects after restart");
        assert_eq!(approval_rows, 1);
        assert_eq!(approval_status, "consumed");
        assert_eq!(delivered_after, 1);

        drop(db2);
        proc2.stop();
    }

    #[tokio::test]
    async fn express_session_journey_persists_replays_read_only_and_rejects_invalid_blocks() {
        let root = TempDirGuard::new("express-journey");
        let repo_dir = root.path().join("workspace");
        fs::create_dir_all(&repo_dir).expect("workspace dir");

        let (port, data_dir, srv) = spawn_test_server(root.path()).await;

        let (st, proj_created) = http_req(
            port,
            Some(OWNER_TOKEN),
            Method::POST,
            "/api/projects",
            Some(json!({
                "name": "Express Journey Workspace",
                "path": repo_dir.to_string_lossy()
            })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED, "{proj_created}");
        let project_id = proj_created["project"]["id"]
            .as_str()
            .or_else(|| proj_created["id"].as_str())
            .expect("project id")
            .to_string();

        let (st, sess_created) = http_req(
            port,
            Some(OWNER_TOKEN),
            Method::POST,
            "/api/sessions",
            Some(json!({
                "projectId": project_id,
                "role": "worker",
                "provider": "claude",
                "cwd": repo_dir.to_string_lossy()
            })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED, "{sess_created}");
        let session_id = sess_created["sessionId"]
            .as_str()
            .expect("sessionId")
            .to_string();

        let db = Arc::new(
            DeskDb::open(
                &data_dir.join("agentflow.db"),
                Some(&af_desk_db::test_support::migrations_dir()),
            )
            .expect("open db"),
        );

        let express_assistant_text = concat!(
            "후보를 정리했습니다.\n",
            "```rust\n",
            "let ignored = \"<a2ui>root = Card(Text(\\\"fenced\\\"))</a2ui>\";\n",
            "```\n",
            "<a2ui>\n",
            "$/selected = \"\"\n",
            "root = Card(Column([\n",
            "  Text(\"배포 전략 선택\", \"h2\"),\n",
            "  ChoicePicker([{ id: \"canary\", label: \"카나리 배포\" }, { id: \"bluegreen\", label: \"블루그린 배포\" }], $/selected),\n",
            "  Button(Text(\"계속\"), action=Event(\"choice.submit\", { selected: $/selected }), enabled=?required($/selected))\n",
            "]))\n",
            "</a2ui>"
        );
        let built_valid = build_session_genui_blocks_in(
            express_assistant_text,
            Some(repo_dir.clone()),
            ConversationScope::session(Arc::clone(&db), &session_id),
        )
        .await;
        assert_eq!(built_valid.entries.len(), 1);
        assert_eq!(built_valid.entries[0]["fenceIndex"], 0);

        let turn1 = db
            .append_session_turn_message(
                &session_id,
                "messages",
                &json!({ "text": "배포 방식 제안해줘" }),
                af_desk_db::write_sessions::TurnOrigin::Host,
            )
            .expect("append turn 1");
        let thread1 = turn1["threadId"].as_str().expect("thread1").to_string();
        let turn1_id = turn1["turnId"].as_str().expect("turn1_id").to_string();
        db.complete_session_turn_with_params(
            af_desk_db::write_sessions::CompleteSessionTurnParams {
                session_id: &session_id,
                thread_id: &thread1,
                turn_id: &turn1_id,
                assistant_text: express_assistant_text,
                resume_token: None,
                file_evidence: None,
                genui_blocks: built_valid.entries,
                expected_provider: None,
                expected_account_id: None,
            },
        )
        .expect("complete turn 1");

        let (st, first_fetch) = http_req(
            port,
            Some(OWNER_TOKEN),
            Method::GET,
            &format!("/api/sessions/{session_id}"),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{first_fetch}");
        let items1 = first_fetch["items"].as_array().expect("items array");
        let assistant1 = items1
            .iter()
            .find(|rec| {
                rec["turnId"].as_str() == Some(turn1_id.as_str())
                    && rec["item"]["kind"].as_str() == Some("assistant_message")
            })
            .expect("turn 1 assistant item");
        let blocks1 = assistant1["item"]["genuiBlocks"]
            .as_array()
            .expect("genuiBlocks on turn 1");
        assert_eq!(blocks1.len(), 1);
        assert_eq!(blocks1[0]["fenceIndex"], 0);
        assert_eq!(blocks1[0]["a2ui"]["version"], "1.0");
        assert_eq!(blocks1[0]["a2ui"]["root"], "root");
        assert!(
            blocks1[0]["blockId"]
                .as_str()
                .is_some_and(|id| id.ends_with(":0"))
        );

        let (st, reconnect_fetch) = http_req(
            port,
            Some(OWNER_TOKEN),
            Method::GET,
            &format!("/api/sessions/{session_id}"),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{reconnect_fetch}");
        let assistant1_reconnect = reconnect_fetch["items"]
            .as_array()
            .expect("reconnect items")
            .iter()
            .find(|rec| {
                rec["turnId"].as_str() == Some(turn1_id.as_str())
                    && rec["item"]["kind"].as_str() == Some("assistant_message")
            })
            .expect("turn 1 assistant on reconnect");
        assert_eq!(
            assistant1_reconnect["item"]["genuiBlocks"], assistant1["item"]["genuiBlocks"],
            "reconnect/reload must return identical stored genuiBlocks"
        );
        let replayed = af_protocol::a2ui_express::validate_stored_record(
            &assistant1_reconnect["item"]["genuiBlocks"][0]["block"],
            &af_protocol::a2ui_express::A2UiCompileOptions::for_untrusted_model("replay-e2e"),
        )
        .expect("replayed Express surface validates read-only");
        assert_eq!(
            replayed.surface.replay_mode,
            af_protocol::a2ui_express::A2UiReplayMode::ReadOnlyReplay
        );
        assert!(!replayed.auto_dispatch_actions);

        let rejected_assistant_text = concat!(
            "<a2ui>\n",
            "root = Card(Modal(Text(\"blocked\")))\n",
            "</a2ui>\n",
            "<a2ui-json>\n",
            "{\"kind\":\"choice_list\",\"title\":\"bypass\",\"content\":{\"options\":[{\"id\":\"a\",\"title\":\"A\"}]}}\n",
            "</a2ui-json>"
        );
        let built_rejected = build_session_genui_blocks_in(
            rejected_assistant_text,
            Some(repo_dir.clone()),
            ConversationScope::session(Arc::clone(&db), &session_id),
        )
        .await;
        assert_eq!(built_rejected.entries.len(), 2);
        assert!(
            built_rejected
                .entries
                .iter()
                .all(|e| e.get("a2ui").is_none())
        );
        assert_eq!(built_rejected.entries[0]["fallback"]["kind"], "refused");
        assert_eq!(
            built_rejected.entries[0]["fallback"]["rejectionCode"],
            "rejected_catalog_component"
        );
        assert_eq!(
            built_rejected.entries[0]["fallback"]["actionsDropped"],
            true
        );
        assert_eq!(
            built_rejected.entries[1]["fallback"]["kind"],
            "malformed_plain_text"
        );
        assert_eq!(
            built_rejected.entries[1]["fallback"]["rejectionCode"],
            "invalid_legacy_record"
        );
        assert_eq!(
            built_rejected.entries[1]["fallback"]["actionsDropped"],
            true
        );

        let turn2 = db
            .append_session_turn_message(
                &session_id,
                "messages",
                &json!({ "text": "차단 테스트" }),
                af_desk_db::write_sessions::TurnOrigin::Host,
            )
            .expect("append turn 2");
        let thread2 = turn2["threadId"].as_str().expect("thread2").to_string();
        let turn2_id = turn2["turnId"].as_str().expect("turn2_id").to_string();
        db.complete_session_turn_with_params(
            af_desk_db::write_sessions::CompleteSessionTurnParams {
                session_id: &session_id,
                thread_id: &thread2,
                turn_id: &turn2_id,
                assistant_text: rejected_assistant_text,
                resume_token: None,
                file_evidence: None,
                genui_blocks: built_rejected.entries,
                expected_provider: None,
                expected_account_id: None,
            },
        )
        .expect("complete turn 2");

        let (st, after_rejected) = http_req(
            port,
            Some(OWNER_TOKEN),
            Method::GET,
            &format!("/api/sessions/{session_id}"),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{after_rejected}");
        let assistant2 = after_rejected["items"]
            .as_array()
            .expect("items after turn 2")
            .iter()
            .find(|rec| {
                rec["turnId"].as_str() == Some(turn2_id.as_str())
                    && rec["item"]["kind"].as_str() == Some("assistant_message")
            })
            .expect("turn 2 assistant item");
        let stored_blocks = assistant2["item"]["genuiBlocks"]
            .as_array()
            .expect("turn 2 fallback blocks");
        assert_eq!(stored_blocks.len(), 2);
        assert!(stored_blocks.iter().all(|b| b.get("a2ui").is_none()));
        assert_eq!(stored_blocks[0]["fallback"]["kind"], "refused");
        assert_eq!(stored_blocks[1]["fallback"]["kind"], "malformed_plain_text");

        drop(db);
        srv.shutdown().await;
    }
}
