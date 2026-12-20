#![forbid(unsafe_code)]

use std::fs;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use af_desk_db::DeskDb;
use af_desk_db::write::now_millis;
use af_desk_server::config::{Config, HostMode};
use af_desk_server::server::{RunningServer, spawn_server_with_isolated_discovery};
use af_desk_server::vault::{InMemoryKeyStore, MapEnvLookup, ServerVault};
use http_body_util::{BodyExt, Full};
use hyper::body::Bytes;
use hyper::{Method, Request, Response, StatusCode};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::{TcpListener, TcpStream};

const TOKEN: &str = "bot-approvals-g10-token-0123456789abcdef";
static SEQ: AtomicU64 = AtomicU64::new(1);

fn temp_data_dir(label: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let seq = SEQ.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!(
        "af-g10-{label}-{}-{nanos}-{seq}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).expect("mkdir temp data dir");
    dir
}

fn migrations_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../af-desk-db/migrations")
}

struct Harness {
    server: RunningServer,
    data_dir: PathBuf,
}

impl Harness {
    async fn start(label: &str) -> Self {
        let root = temp_data_dir(label);
        let lock_home = root.join("home");
        let data_dir = root.join("data");
        let discovery_home = root.join("discovery-home");
        let discovery_bin = root.join("discovery-bin");
        fs::create_dir_all(&lock_home).expect("lock home");
        fs::create_dir_all(&data_dir).expect("data dir");
        fs::create_dir_all(&discovery_home).expect("discovery home");
        fs::create_dir_all(&discovery_bin).expect("discovery bin");

        let config = Config {
            port: 0,
            host: "127.0.0.1".to_string(),
            token: TOKEN.to_string(),
            allowed_origins: Vec::new(),
            legacy_upstream: None,
            shadow_log: None,
            lock_home,
            data_dir: Some(data_dir.clone()),
            web_dir: None,
            migrations_dir: Some(migrations_dir()),
            version: "0.7.14-g10".to_string(),
            instance_id: "g10-inst".to_string(),
            attach_port: None,
            headless_host: false,
            host_mode: HostMode::Normal,
            resume_cmd: None,
        };
        let server =
            spawn_server_with_isolated_discovery(config, discovery_home, discovery_bin, true)
                .await
                .expect("spawn test server");
        let vault = Arc::new(ServerVault::with_backends(
            Some(data_dir.clone()),
            Arc::new(InMemoryKeyStore::new()),
            Arc::new(MapEnvLookup::empty()),
        ));
        let _ = vault.load_persisted();
        server.replace_test_vault(vault);
        Self { server, data_dir }
    }

    fn port(&self) -> u16 {
        self.server.local_addr.port()
    }

    fn db(&self) -> DeskDb {
        DeskDb::open(&self.data_dir.join("agentflow.db"), Some(&migrations_dir())).expect("open db")
    }

    async fn shutdown(self) {
        let data_dir = self.data_dir.clone();
        self.server.shutdown().await;
        if let Some(root) = data_dir.parent() {
            let _ = fs::remove_dir_all(root);
        }
    }
}

async fn send_raw(
    port: u16,
    method: &str,
    path: &str,
    bearer: Option<&str>,
    extra_headers: &[(&str, &str)],
    body: Option<Value>,
) -> (StatusCode, Value) {
    let stream = TcpStream::connect(("127.0.0.1", port))
        .await
        .expect("connect server");
    let io = TokioIo::new(stream);
    let (mut sender, conn) = hyper::client::conn::http1::handshake(io)
        .await
        .expect("http1 handshake");
    tokio::spawn(async move {
        let _ = conn.await;
    });
    let mut builder = Request::builder()
        .method(Method::from_bytes(method.as_bytes()).expect("valid method"))
        .uri(path)
        .header("host", format!("127.0.0.1:{port}"));
    if let Some(tok) = bearer {
        builder = builder.header("authorization", format!("Bearer {tok}"));
    }
    for (k, v) in extra_headers {
        builder = builder.header(*k, *v);
    }
    let bytes = match body {
        Some(v) => {
            builder = builder.header("content-type", "application/json");
            Bytes::from(v.to_string().into_bytes())
        }
        None => Bytes::new(),
    };
    let req = builder.body(Full::new(bytes)).expect("build request");
    let resp = sender.send_request(req).await.expect("send request");
    let status = resp.status();
    let body_bytes = resp
        .into_body()
        .collect()
        .await
        .expect("collect body")
        .to_bytes();
    let val = serde_json::from_slice(&body_bytes).unwrap_or(Value::Null);
    (status, val)
}

async fn req_json(port: u16, method: &str, path: &str, body: Option<Value>) -> (StatusCode, Value) {
    send_raw(port, method, path, Some(TOKEN), &[], body).await
}

struct MockUpstream {
    addr: SocketAddr,
    seen: Arc<Mutex<Vec<(String, String, String)>>>,
    shutdown_tx: Option<tokio::sync::oneshot::Sender<()>>,
}

impl MockUpstream {
    async fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind mock upstream");
        let addr = listener.local_addr().expect("mock addr");
        let seen: Arc<Mutex<Vec<(String, String, String)>>> = Arc::new(Mutex::new(Vec::new()));
        let seen_clone = Arc::clone(&seen);
        let (tx, mut rx) = tokio::sync::oneshot::channel::<()>();

        tokio::spawn(async move {
            loop {
                tokio::select! {
                    _ = &mut rx => break,
                    accept = listener.accept() => {
                        let Ok((stream, _)) = accept else { break; };
                        let seen_req = Arc::clone(&seen_clone);
                        tokio::spawn(async move {
                            let io = TokioIo::new(stream);
                            let svc = hyper::service::service_fn(move |req: Request<hyper::body::Incoming>| {
                                let seen_inner = Arc::clone(&seen_req);
                                async move {
                                    let method = req.method().as_str().to_string();
                                    let path = req.uri().path().to_string();
                                    let bytes = req
                                        .into_body()
                                        .collect()
                                        .await
                                        .map(|c| c.to_bytes())
                                        .unwrap_or_default();
                                    let body_str = String::from_utf8_lossy(&bytes).to_string();
                                    if let Ok(mut g) = seen_inner.lock() {
                                        g.push((method, path, body_str));
                                    }
                                    let resp = Response::builder()
                                        .status(StatusCode::OK)
                                        .header("content-type", "application/json")
                                        .body(Full::new(Bytes::from(
                                            json!({ "ok": true, "ts": "1700000001.000100" }).to_string(),
                                        )))
                                        .expect("mock resp");
                                    Ok::<_, hyper::Error>(resp)
                                }
                            });
                            let _ = hyper::server::conn::http1::Builder::new()
                                .serve_connection(io, svc)
                                .await;
                        });
                    }
                }
            }
        });

        Self {
            addr,
            seen,
            shutdown_tx: Some(tx),
        }
    }

    fn count(&self) -> usize {
        self.seen.lock().map(|g| g.len()).unwrap_or(0)
    }
}

impl Drop for MockUpstream {
    fn drop(&mut self) {
        if let Some(tx) = self.shutdown_tx.take() {
            let _ = tx.send(());
        }
    }
}

#[tokio::test]
async fn g10_bot_approvals_cards_send_preview_deny_and_needs_you_question_options_e2e() {
    let h = Harness::start("g10-full").await;
    let p = h.port();
    let mock = MockUpstream::start().await;
    h.server
        .set_connector_egress_override("slack-g10.test:80", mock.addr);

    let (st, bot_resp) = req_json(
        p,
        "POST",
        "/api/bots",
        Some(json!({
            "slug": "g10-bot",
            "displayName": "G10 Ops Bot",
            "kind": "specialist",
            "role": "ops",
            "autonomyLevel": 1
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{bot_resp}");
    let bot_id = bot_resp["bot"]["botId"]
        .as_str()
        .or_else(|| bot_resp["botId"].as_str())
        .expect("botId")
        .to_string();

    let (st, conn_resp) = req_json(
        p,
        "POST",
        "/api/connectors",
        Some(json!({
            "id": "slack-g10",
            "kind": "slack",
            "label": "Slack G10",
            "transportMode": "webhook",
            "config": { "apiBaseUrl": "http://slack-g10.test/api" },
            "secrets": { "botToken": "xoxb-g10-synthetic-token" },
            "persistenceMode": "memory_only"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{conn_resp}");

    let (st, bind_resp) = req_json(
        p,
        "PUT",
        &format!("/api/connectors/bots/{bot_id}/bindings/slack-g10"),
        Some(json!({
            "mode": "send_with_approval",
            "allowedChannels": ["C_ALERTS"]
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{bind_resp}");

    let send_preview = json!({
        "connectorId": "slack-g10",
        "kind": "slack",
        "accountLabel": "Slack G10",
        "recipientsOrTarget": ["C_ALERTS"],
        "bodyPreview": "Deploy v3.1 ready for approval"
    });
    let (st, send_req_1) = req_json(
        p,
        "POST",
        "/api/connectors/slack-g10/send-request",
        Some(json!({
            "botId": bot_id,
            "runId": "run-send-1",
            "preview": send_preview
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{send_req_1}");
    let appr_send_1 = send_req_1["approvalId"].as_str().unwrap().to_string();
    let sha_send_1 = send_req_1["preview"]["payloadSha256"]
        .as_str()
        .unwrap()
        .to_string();
    let epoch_send_1 = send_req_1["policyEpoch"].as_u64().unwrap();

    let (st, list_before) = req_json(p, "GET", "/api/bots/approvals", None).await;
    assert_eq!(st, StatusCode::OK, "{list_before}");
    let cards = list_before["cards"].as_array().expect("cards array");
    assert_eq!(cards.len(), 1);
    assert_eq!(cards[0]["approvalId"], appr_send_1);
    assert_eq!(
        cards[0]["sendPreview"]["bodyPreview"],
        "Deploy v3.1 ready for approval"
    );
    assert_eq!(cards[0]["sendPreview"]["connectorId"], "slack-g10");
    assert_eq!(cards[0]["descriptor"]["recipientCount"], 1);

    let (st, issued) = req_json(
        p,
        "POST",
        "/api/bots/tickets/issue",
        Some(json!({
            "approvalId": appr_send_1,
            "action": "approve",
            "payloadSha256": sha_send_1,
            "policyEpoch": epoch_send_1
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{issued}");
    let (st, dispatched) = req_json(
        p,
        "POST",
        "/api/bots/tickets/dispatch",
        Some(json!({
            "kind": "ticket",
            "ticket": issued["ticket"]
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{dispatched}");
    assert_eq!(dispatched["status"], "approved");

    let (st, exec_resp) = req_json(
        p,
        "POST",
        "/api/connectors/slack-g10/send-execute",
        Some(json!({
            "approvalId": appr_send_1,
            "botId": bot_id,
            "runId": "run-send-1",
            "policyEpoch": epoch_send_1,
            "preview": send_preview
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{exec_resp}");
    assert_eq!(mock.count(), 1);

    let (st, after_send) = req_json(p, "GET", "/api/bots/approvals", None).await;
    assert_eq!(st, StatusCode::OK);
    assert!(
        after_send["cards"].as_array().unwrap().is_empty(),
        "consumed send-preview card must not linger in GET /api/bots/approvals: {after_send}"
    );

    let (st, scoped_hist) =
        req_json(p, "GET", &format!("/api/bots/{bot_id}/approvals"), None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(scoped_hist["approvals"][0]["status"], "consumed");
    assert!(scoped_hist["cards"].as_array().unwrap().is_empty());

    let (st, send_req_2) = req_json(
        p,
        "POST",
        "/api/connectors/slack-g10/send-request",
        Some(json!({
            "botId": bot_id,
            "runId": "run-send-2",
            "preview": {
                "connectorId": "slack-g10",
                "kind": "slack",
                "accountLabel": "Slack G10",
                "recipientsOrTarget": ["C_ALERTS"],
                "bodyPreview": "Reject me directly"
            }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{send_req_2}");
    let appr_send_2 = send_req_2["approvalId"].as_str().unwrap().to_string();
    let sha_send_2 = send_req_2["preview"]["payloadSha256"]
        .as_str()
        .unwrap()
        .to_string();

    let (st, wrong_bot_deny) = req_json(
        p,
        "POST",
        &format!("/api/bots/wrong-bot/approvals/{appr_send_2}/deny"),
        Some(json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::NOT_FOUND, "{wrong_bot_deny}");

    let (st, bad_sha_deny) = req_json(
        p,
        "POST",
        &format!("/api/bots/{bot_id}/approvals/{appr_send_2}/deny"),
        Some(json!({ "expectedPayloadSha256": "f".repeat(64) })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{bad_sha_deny}");
    assert_eq!(bad_sha_deny["error"]["code"], "payload_hash_mismatch");

    let (st, deny_ok) = req_json(
        p,
        "POST",
        &format!("/api/bots/{bot_id}/approvals/{appr_send_2}/deny"),
        Some(json!({
            "expectedPayloadSha256": sha_send_2,
            "expectedPolicyEpoch": 1,
            "reason": "operator_denied"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{deny_ok}");
    assert_eq!(deny_ok["status"], "denied");

    let (st, after_deny) = req_json(p, "GET", "/api/bots/approvals", None).await;
    assert_eq!(st, StatusCode::OK);
    assert!(after_deny["cards"].as_array().unwrap().is_empty());

    let db = h.db();
    let outbound_state: String = db
        .with_conn(|conn| {
            conn.query_row(
                "SELECT status FROM outbound_send_approvals WHERE approval_id = ?1",
                [&appr_send_2],
                |r| r.get(0),
            )
            .map_err(Into::into)
        })
        .expect("outbound status");
    assert_eq!(outbound_state, "rejected");

    let now = now_millis();
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO bot_runs (run_id, bot_id, domain, chain_id, root_principal, taint, authority_ceiling, policy_epoch, state, token_budget, created_at, updated_at) \
             VALUES ('run-ny-q1', ?1, 'inbox', 'chain-q1', 'owner', 0, 2, 1, 'NEEDS_YOU', 1000, ?2, ?2)",
            af_desk_db::rusqlite::params![&bot_id, now],
        )?;
        conn.execute(
            "INSERT INTO bot_runs (run_id, bot_id, domain, chain_id, root_principal, taint, authority_ceiling, policy_epoch, state, token_budget, created_at, updated_at) \
             VALUES ('run-ny-q2', ?1, 'inbox', 'chain-q2', 'owner', 0, 2, 1, 'NEEDS_YOU', 1000, ?2, ?2)",
            af_desk_db::rusqlite::params![&bot_id, now],
        )?;
        Ok(())
    })
    .expect("seed NEEDS_YOU runs");

    let (st, ny_appr) = req_json(
        p,
        "POST",
        &format!("/api/bots/{bot_id}/approvals"),
        Some(json!({
            "runId": "run-ny-q1",
            "stepId": "resume-q1",
            "actionClass": "resume_run",
            "tool": "schedule.pick",
            "target": "weekly-digest",
            "botExplanation": "실행 시간을 선택하세요.",
            "questionOptions": ["오전 9시", "오후 2시"]
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{ny_appr}");
    let ny_aid = ny_appr["approvalId"].as_str().unwrap().to_string();
    let ny_sha = ny_appr["payloadSha256"].as_str().unwrap().to_string();
    let ny_epoch = ny_appr["policyEpoch"].as_i64().unwrap();

    let (st, ny_cards_resp) = req_json(p, "GET", "/api/bots/approvals", None).await;
    assert_eq!(st, StatusCode::OK, "{ny_cards_resp}");
    let ny_cards = ny_cards_resp["cards"].as_array().unwrap();
    assert_eq!(ny_cards.len(), 2);
    let q1_card = ny_cards
        .iter()
        .find(|c| c["runId"] == "run-ny-q1")
        .expect("run-ny-q1 card");
    assert_eq!(q1_card["kind"], "question");
    assert_eq!(q1_card["source"], "needs_you_run");
    assert_eq!(q1_card["approvalId"], ny_aid);
    assert_eq!(q1_card["questionOptions"], json!(["오전 9시", "오후 2시"]));
    assert_eq!(q1_card["botExplanation"], "실행 시간을 선택하세요.");

    let (st, bad_opt) = req_json(
        p,
        "POST",
        "/api/bots/tickets/dispatch",
        Some(json!({
            "kind": "answer",
            "botId": bot_id,
            "runId": "run-ny-q1",
            "selectedOption": "unlisted-option",
            "approvalId": ny_aid,
            "payloadSha256": ny_sha,
            "policyEpoch": ny_epoch
        })),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{bad_opt}");
    assert_eq!(bad_opt["error"]["code"], "invalid_answer_option");

    let (st, good_opt) = req_json(
        p,
        "POST",
        "/api/bots/tickets/dispatch",
        Some(json!({
            "kind": "answer",
            "botId": bot_id,
            "runId": "run-ny-q1",
            "selectedOption": "오전 9시",
            "approvalId": ny_aid,
            "payloadSha256": ny_sha,
            "policyEpoch": ny_epoch
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{good_opt}");
    assert_eq!(good_opt["status"], "RUNNING");
    assert_eq!(good_opt["selectedOption"], "오전 9시");

    let (st, cancel_via_answer_route) = req_json(
        p,
        "POST",
        &format!("/api/bots/{bot_id}/approvals/needs_you:run-ny-q2/answer"),
        Some(json!({
            "selectedOption": "cancel"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{cancel_via_answer_route}");
    assert_eq!(cancel_via_answer_route["status"], "CANCELLED");

    let (st, final_cards) = req_json(p, "GET", "/api/bots/approvals", None).await;
    assert_eq!(st, StatusCode::OK);
    assert!(
        final_cards["cards"].as_array().unwrap().is_empty(),
        "all answered/cancelled cards must clear: {final_cards}"
    );

    let (st, sess_resp) = req_json(
        p,
        "POST",
        "/api/sessions",
        Some(json!({
            "title": "Inbox Respond Session",
            "provider": "claude",
            "role": "agent"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{sess_resp}");
    let sid = sess_resp["session"]["id"].as_str().unwrap().to_string();

    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO inbox_items (id, kind, status, priority, notify, title, body, session_id, request_id, created_at, updated_at) \
             VALUES ('inb-q-1', 'question', 'open', 'high', 'needs_you', 'Pick env', 'Select target env', ?1, 'req-q-1', '2026-12-07T00:00:00Z', '2026-12-07T00:00:00Z')",
            [&sid],
        )?;
        conn.execute(
            "INSERT INTO inbox_items (id, kind, status, priority, notify, title, body, session_id, request_id, created_at, updated_at) \
             VALUES ('inb-a-1', 'approval', 'open', 'high', 'needs_you', 'Run check', 'Allow test command', ?1, 'req-a-1', '2026-12-07T00:00:00Z', '2026-12-07T00:00:00Z')",
            [&sid],
        )?;
        Ok(())
    })
    .expect("seed session inbox items");

    let (st, respond_q) = req_json(
        p,
        "POST",
        &format!("/api/sessions/{sid}/respond"),
        Some(json!({
            "requestId": "req-q-1",
            "response": { "kind": "answer", "answers": { "default": ["approve"] } }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{respond_q}");
    assert_eq!(respond_q["settledInboxCount"], 1);
    assert_eq!(respond_q["status"], "resolved");

    let (st, respond_a) = req_json(
        p,
        "POST",
        &format!("/api/sessions/{sid}/respond"),
        Some(json!({
            "requestId": "req-a-1",
            "response": { "kind": "approval", "decision": "deny" }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{respond_a}");
    assert_eq!(respond_a["settledInboxCount"], 1);
    assert_eq!(respond_a["status"], "dismissed");

    let (st, blank_still_400) = req_json(
        p,
        "POST",
        &format!("/api/sessions/{sid}/respond"),
        Some(json!({ "input": { "text": "   ", "attachments": [] } })),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{blank_still_400}");
    assert_eq!(blank_still_400["error"]["code"], "empty_message");

    let (st, pair_code) = req_json(
        p,
        "POST",
        "/api/network/mobile-pair",
        Some(json!({ "allowLoopback": true, "scope": "mobile:readonly" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{pair_code}");
    let (st, ro_auth) = send_raw(
        p,
        "POST",
        "/api/auth/pair/exchange",
        None,
        &[],
        Some(json!({
            "code": pair_code["code"],
            "env": pair_code["environmentId"],
            "deviceId": "dev-ro-g10",
            "deviceName": "dev-ro-g10",
            "platform": "ios"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{ro_auth}");
    let ro_token = ro_auth["sessionToken"]
        .as_str()
        .or_else(|| ro_auth["accessToken"].as_str())
        .or_else(|| ro_auth["token"].as_str())
        .expect("ro token");
    let (st, ro_denied) = send_raw(
        p,
        "POST",
        &format!("/api/bots/{bot_id}/approvals/any-aid/deny"),
        Some(ro_token),
        &[],
        Some(json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{ro_denied}");
    assert_eq!(ro_denied["error"]["code"], "forbidden");

    h.shutdown().await;
}

#[tokio::test]
async fn g10_outbound_send_execute_blocks_revoked_binding_and_estop() {
    let h = Harness::start("g10-hardened").await;
    let p = h.port();
    let mock = MockUpstream::start().await;
    h.server
        .set_connector_egress_override("slack-g10h.test:80", mock.addr);

    let (st, bot_resp) = req_json(
        p,
        "POST",
        "/api/bots",
        Some(json!({
            "slug": "g10-hardened-bot",
            "displayName": "G10 Hardened Bot",
            "kind": "specialist",
            "role": "ops",
            "autonomyLevel": 1
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{bot_resp}");
    let bot_id = bot_resp["bot"]["botId"]
        .as_str()
        .or_else(|| bot_resp["botId"].as_str())
        .expect("botId")
        .to_string();

    let (st, conn_resp) = req_json(
        p,
        "POST",
        "/api/connectors",
        Some(json!({
            "id": "slack-g10h",
            "kind": "slack",
            "label": "Slack G10 Hardened",
            "transportMode": "webhook",
            "config": { "apiBaseUrl": "http://slack-g10h.test/api" },
            "secrets": { "botToken": "synthetic-g10h-token" },
            "persistenceMode": "memory_only"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{conn_resp}");

    let (st, bind_resp) = req_json(
        p,
        "PUT",
        &format!("/api/connectors/bots/{bot_id}/bindings/slack-g10h"),
        Some(json!({
            "mode": "send_with_approval",
            "allowedChannels": ["C_ALERTS"]
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{bind_resp}");

    let preview = json!({
        "connectorId": "slack-g10h",
        "kind": "slack",
        "accountLabel": "Slack G10 Hardened",
        "recipientsOrTarget": ["C_ALERTS"],
        "bodyPreview": "Must be blocked when binding is downgraded"
    });
    let (st, send_req) = req_json(
        p,
        "POST",
        "/api/connectors/slack-g10h/send-request",
        Some(json!({
            "botId": bot_id,
            "runId": "run-g10h-1",
            "preview": preview
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{send_req}");
    let aid = send_req["approvalId"].as_str().unwrap().to_string();
    let sha = send_req["preview"]["payloadSha256"]
        .as_str()
        .unwrap()
        .to_string();
    let epoch = send_req["policyEpoch"].as_u64().unwrap();

    let (st, issued) = req_json(
        p,
        "POST",
        "/api/bots/tickets/issue",
        Some(json!({
            "approvalId": aid,
            "action": "approve",
            "payloadSha256": sha,
            "policyEpoch": epoch
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{issued}");
    let (st, _) = req_json(
        p,
        "POST",
        "/api/bots/tickets/dispatch",
        Some(json!({ "kind": "ticket", "ticket": issued["ticket"] })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    let (st, _) = req_json(
        p,
        "PUT",
        &format!("/api/connectors/bots/{bot_id}/bindings/slack-g10h"),
        Some(json!({
            "mode": "read_only",
            "allowedChannels": ["C_ALERTS"]
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    let (st, blocked_resp) = req_json(
        p,
        "POST",
        "/api/connectors/slack-g10h/send-execute",
        Some(json!({
            "approvalId": aid,
            "botId": bot_id,
            "runId": "run-g10h-1",
            "policyEpoch": epoch,
            "preview": preview
        })),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{blocked_resp}");
    assert_eq!(mock.count(), 0);

    let db = h.db();
    db.set_estop_with_expired_approvals(true)
        .expect("enable estop");
    let (st, estop_resp) = req_json(
        p,
        "POST",
        "/api/connectors/slack-g10h/send-execute",
        Some(json!({
            "approvalId": aid,
            "botId": bot_id,
            "runId": "run-g10h-1",
            "policyEpoch": epoch,
            "preview": preview
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{estop_resp}");
    assert_eq!(estop_resp["error"]["code"], "estop_active");
    assert_eq!(mock.count(), 0);

    h.shutdown().await;
}

#[tokio::test]
async fn g10_personal_connector_send_converges_to_pa13_and_rejects_attachments() {
    let h = Harness::start("g10-pa15-converge").await;
    let p = h.port();
    let mock = MockUpstream::start().await;
    h.server
        .set_connector_egress_override("slack-g10p.test:80", mock.addr);

    let (st, bot_resp) = req_json(
        p,
        "POST",
        "/api/bots",
        Some(json!({
            "slug": "g10-pa15-bot",
            "displayName": "G10 PA15 Bot",
            "kind": "specialist",
            "role": "ops",
            "autonomyLevel": 1
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{bot_resp}");
    let bot_id = bot_resp["bot"]["botId"]
        .as_str()
        .or_else(|| bot_resp["botId"].as_str())
        .expect("botId")
        .to_string();

    let (st, conn_resp) = req_json(
        p,
        "POST",
        "/api/connectors",
        Some(json!({
            "id": "slack-g10p",
            "kind": "slack",
            "label": "Slack G10 PA15",
            "transportMode": "webhook",
            "config": { "apiBaseUrl": "http://slack-g10p.test/api" },
            "secrets": { "botToken": "synthetic-g10p-token" },
            "persistenceMode": "memory_only"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{conn_resp}");

    let (st, att_err) = req_json(
        p,
        "POST",
        "/api/connectors/slack-g10p/send-request",
        Some(json!({
            "botId": bot_id,
            "runId": "run-g10p-att",
            "preview": {
                "connectorId": "slack-g10p",
                "kind": "slack",
                "accountLabel": "Slack G10 PA15",
                "recipientsOrTarget": ["C_ALERTS"],
                "bodyPreview": "Attachment not supported",
                "attachmentCount": 1
            }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY, "{att_err}");
    assert_eq!(att_err["error"]["code"], "attachments_unsupported");

    let db = h.db();
    let (owner, _) = db
        .personal_install_owner(true)
        .expect("provision owner")
        .expect("owner tuple");
    db.with_conn(|conn| {
        conn.execute(
            "UPDATE external_connectors SET state = 'connected' WHERE id = 'slack-g10p'",
            [],
        )?;
        Ok(())
    })
    .expect("mark connector connected");
    let _personal_conn_id = db
        .link_verified_personal_account(&owner, "slack-g10p", "T_G10P")
        .expect("link personal slack");

    let (st, conv_req) = req_json(
        p,
        "POST",
        "/api/connectors/slack-g10p/send-request",
        Some(json!({
            "botId": bot_id,
            "runId": "run-g10p-personal",
            "preview": {
                "connectorId": "slack-g10p",
                "kind": "slack",
                "accountLabel": "Slack G10 PA15",
                "recipientsOrTarget": ["C_ALERTS"],
                "bodyPreview": "Must use PA13"
            }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{conv_req}");
    assert_eq!(
        conv_req["error"]["code"],
        "personal_action_approval_required"
    );

    let (st, conv_exec) = req_json(
        p,
        "POST",
        "/api/connectors/slack-g10p/send-execute",
        Some(json!({
            "approvalId": "pa_appr_fake_g10p",
            "botId": bot_id,
            "runId": "run-g10p-personal",
            "policyEpoch": 1,
            "preview": {
                "connectorId": "slack-g10p",
                "kind": "slack",
                "accountLabel": "Slack G10 PA15",
                "recipientsOrTarget": ["C_ALERTS"],
                "bodyPreview": "Must use PA13"
            }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{conv_exec}");
    assert_eq!(
        conv_exec["error"]["code"],
        "personal_action_approval_required"
    );
    assert_eq!(mock.count(), 0);

    h.shutdown().await;
}

#[tokio::test]
async fn personal_calendar_write_consent_and_management_e2e() {
    let h = Harness::start("g10-cal-write").await;
    let p = h.port();

    let (st, mgmt) = req_json(p, "GET", "/api/personal-connections/management", None).await;
    assert_eq!(st, StatusCode::OK, "{mgmt}");
    let gcal = mgmt["services"]
        .as_array()
        .expect("services array")
        .iter()
        .find(|s| s["kind"] == "google_calendar")
        .expect("google_calendar service");
    assert_eq!(gcal["operations"], json!(["calendar.availability"]));
    assert_eq!(gcal["writeOperations"], json!(["calendar.create"]));
    let write_scopes = gcal["writeScopes"].as_array().expect("writeScopes");
    assert!(write_scopes.contains(&json!("https://www.googleapis.com/auth/calendar.events")));

    let (st, flow) = req_json(
        p,
        "POST",
        "/api/connectors/gcal-e2e-write/oauth/start",
        Some(json!({
            "personal": true,
            "kind": "google_calendar",
            "clientId": "e2e-cal-client",
            "writeScope": true
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{flow}");
    assert!(
        flow["scopes"]
            .as_array()
            .expect("scopes")
            .contains(&json!("https://www.googleapis.com/auth/calendar.events"))
    );

    let (st, _) = req_json(
        p,
        "POST",
        "/api/connectors/gcal-e2e-write/oauth/cancel",
        Some(json!({
            "personal": true,
            "state": flow["state"],
            "session": flow["session"]
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    h.shutdown().await;
}
