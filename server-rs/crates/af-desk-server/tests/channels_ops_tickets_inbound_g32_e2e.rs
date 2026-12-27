#![forbid(unsafe_code)]

use std::fs;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use af_desk_db::DeskDb;
use af_desk_db::write::now_millis;
use af_desk_server::config::{Config, HostMode};
use af_desk_server::routes_batch3::channels_ops::hmac_sha256_lower_hex;
use af_desk_server::server::{RunningServer, spawn_server_with_isolated_discovery};
use af_desk_server::vault::{InMemoryKeyStore, MapEnvLookup, ServerVault};
use futures_util::StreamExt;
use http_body_util::{BodyExt, Full};
use hyper::body::Bytes;
use hyper::{Method, Request, Response, StatusCode};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::{TcpListener, TcpStream};
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;

const TOKEN: &str = "channels-ops-g32-token-0123456789abcdef";
static SEQ: AtomicU64 = AtomicU64::new(1);

fn temp_data_dir(label: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let seq = SEQ.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!(
        "af-g32-{label}-{}-{nanos}-{seq}",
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
    keep_dir: bool,
}

impl Harness {
    async fn start(label: &str) -> Self {
        let data_dir = temp_data_dir(label);
        Self::start_with_dir(data_dir, false).await
    }

    async fn start_with_dir(root: PathBuf, keep_dir: bool) -> Self {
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
            version: "0.7.14-g32".to_string(),
            instance_id: "g32-inst".to_string(),
            attach_port: None,
            headless_host: false,
            enable_ssh_attach: false,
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
        Self {
            server,
            data_dir,
            keep_dir,
        }
    }

    fn port(&self) -> u16 {
        self.server.local_addr.port()
    }

    fn db(&self) -> DeskDb {
        DeskDb::open(&self.data_dir.join("agentflow.db"), Some(&migrations_dir())).expect("open db")
    }

    async fn shutdown(self) {
        let data_dir = self.data_dir.clone();
        let keep = self.keep_dir;
        self.server.shutdown().await;
        if !keep {
            let _ = fs::remove_dir_all(&data_dir);
        }
    }
}

async fn send_raw(
    port: u16,
    method: &str,
    path: &str,
    bearer: Option<&str>,
    extra_headers: &[(&str, &str)],
    raw_body: Option<Vec<u8>>,
) -> (StatusCode, http::HeaderMap, Value) {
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
    let bytes = match raw_body {
        Some(b) => {
            if !extra_headers
                .iter()
                .any(|(k, _)| k.eq_ignore_ascii_case("content-type"))
            {
                builder = builder.header("content-type", "application/json");
            }
            Bytes::from(b)
        }
        None => Bytes::new(),
    };
    let req = builder.body(Full::new(bytes)).expect("build request");
    let resp = sender.send_request(req).await.expect("send request");
    let status = resp.status();
    let headers = resp.headers().clone();
    let body_bytes = resp
        .into_body()
        .collect()
        .await
        .expect("collect body")
        .to_bytes();
    let val = serde_json::from_slice(&body_bytes).unwrap_or(Value::Null);
    (status, headers, val)
}

async fn req_json(
    port: u16,
    method: &str,
    path: &str,
    body: Option<Value>,
) -> (StatusCode, http::HeaderMap, Value) {
    send_raw(
        port,
        method,
        path,
        Some(TOKEN),
        &[],
        body.map(|v| v.to_string().into_bytes()),
    )
    .await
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

    fn shutdown(mut self) {
        if let Some(tx) = self.shutdown_tx.take() {
            let _ = tx.send(());
        }
    }
}

async fn pair_slack_sender(port: u16, sender_id: &str, scopes: Value, projects: Value) -> String {
    let (st, _, req_body) = req_json(
        port,
        "POST",
        "/api/channels/pairings/request",
        Some(json!({
            "provider": "slack",
            "senderId": sender_id,
            "displayName": "Test Operator",
            "requestedScopes": scopes,
            "allowedProjects": projects,
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{req_body}");
    let pairing_id = req_body["pairingId"]
        .as_str()
        .expect("pairingId")
        .to_string();
    let code = req_body["confirmationCode"]
        .as_str()
        .expect("confirmationCode")
        .to_string();
    let (st, _, conf) = req_json(
        port,
        "POST",
        "/api/channels/pairings/confirm",
        Some(json!({
            "pairingId": pairing_id,
            "confirmationCode": code,
            "confirmedHuman": true,
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{conf}");
    conf["pairing"]["id"]
        .as_str()
        .unwrap_or(&pairing_id)
        .to_string()
}

#[tokio::test]
async fn g32_channel_tickets_crud_restart_persistence_and_negative_codes() {
    let data_dir = temp_data_dir("tickets-crud");
    let h = Harness::start_with_dir(data_dir.clone(), true).await;
    let p = h.port();

    let (st, _, empty) = req_json(p, "GET", "/api/channels/tickets", None).await;
    assert_eq!(st, StatusCode::OK, "{empty}");
    assert_eq!(empty["ok"], true);
    assert_eq!(empty["tickets"].as_array().map(Vec::len), Some(0));

    let record_id = pair_slack_sender(
        p,
        "U_TKT_1",
        json!(["action:approve"]),
        json!(["proj-alpha"]),
    )
    .await;

    let (st, hdrs, created) = req_json(
        p,
        "POST",
        "/api/channels/tickets",
        Some(json!({
            "recordId": record_id,
            "provider": "slack",
            "channelId": "C_OPS_1",
            "project": "proj-alpha",
            "run": "run-101",
            "actionKey": "deploy-prod",
            "op": "approve",
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{created}");
    assert_eq!(
        hdrs.get("cache-control").and_then(|v| v.to_str().ok()),
        Some("no-store")
    );
    let action_id = created["ticket"]["actionId"]
        .as_str()
        .expect("actionId")
        .to_string();
    assert_eq!(created["tickets"].as_array().map(Vec::len), Some(1));

    let (st, _, bad_verb) = req_json(p, "PUT", "/api/channels/tickets", Some(json!({}))).await;
    assert_eq!(st, StatusCode::METHOD_NOT_ALLOWED, "{bad_verb}");
    assert_eq!(bad_verb["error"]["code"], "method_not_allowed");

    let (st, _, bad_item_verb) = req_json(
        p,
        "GET",
        &format!("/api/channels/tickets/{action_id}"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::METHOD_NOT_ALLOWED, "{bad_item_verb}");
    assert_eq!(bad_item_verb["error"]["code"], "method_not_allowed");

    let (st, _, bad_prov) = req_json(
        p,
        "POST",
        "/api/channels/tickets",
        Some(json!({
            "recordId": "r1",
            "provider": "pigeon",
            "channelId": "C1",
            "project": "p1",
            "run": "r1",
            "actionKey": "k1",
            "op": "approve",
        })),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{bad_prov}");
    assert_eq!(bad_prov["error"]["code"], "invalid_provider");

    let (st, _, bad_op) = req_json(
        p,
        "POST",
        "/api/channels/tickets",
        Some(json!({
            "recordId": "r1",
            "provider": "slack",
            "channelId": "C1",
            "project": "p1",
            "run": "r1",
            "actionKey": "k1",
            "op": "nuke",
        })),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{bad_op}");
    assert_eq!(bad_op["error"]["code"], "invalid_ticket_op");

    let (st, _, bad_fields) = req_json(
        p,
        "POST",
        "/api/channels/tickets",
        Some(json!({
            "recordId": "",
            "provider": "slack",
            "channelId": "",
            "project": "",
            "run": "",
            "actionKey": "",
            "op": "approve",
        })),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{bad_fields}");
    assert_eq!(bad_fields["error"]["code"], "invalid_ticket_fields");

    h.shutdown().await;

    let h2 = Harness::start_with_dir(data_dir.clone(), false).await;
    let p2 = h2.port();

    let (st, _, persisted) = req_json(p2, "GET", "/api/channels/tickets", None).await;
    assert_eq!(st, StatusCode::OK, "{persisted}");
    assert_eq!(persisted["tickets"].as_array().map(Vec::len), Some(1));
    assert_eq!(persisted["tickets"][0]["actionId"], action_id);

    let (st, _, revoked) = req_json(
        p2,
        "DELETE",
        &format!("/api/channels/tickets/{action_id}"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{revoked}");
    assert_eq!(revoked["ok"], true);

    let (st, _, missing) = req_json(
        p2,
        "DELETE",
        &format!("/api/channels/tickets/{action_id}"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::NOT_FOUND, "{missing}");
    assert_eq!(missing["error"]["code"], "ticket_not_found");

    let (st, _, after_del) = req_json(p2, "GET", "/api/channels/tickets", None).await;
    assert_eq!(st, StatusCode::OK, "{after_del}");
    assert_eq!(after_del["tickets"].as_array().map(Vec::len), Some(0));

    h2.shutdown().await;
}

#[tokio::test]
async fn g32_bot_action_tickets_approve_deny_send_execute_and_needs_you_answer() {
    let h = Harness::start("bot-tickets").await;
    let p = h.port();
    let mock = MockUpstream::start().await;
    h.server
        .set_connector_egress_override("slack-g32.test:80", mock.addr);

    let (st, _, bot_resp) = req_json(
        p,
        "POST",
        "/api/bots",
        Some(json!({
            "name": "G32 Ops Bot",
            "domain": "inbox",
            "role": "ops",
            "provider": "claude",
            "model": "sonnet",
            "systemPrompt": "Handle approvals",
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{bot_resp}");
    let bot_id = bot_resp["bot"]["botId"]
        .as_str()
        .or_else(|| bot_resp["botId"].as_str())
        .expect("botId")
        .to_string();

    let (st, _, conn_resp) = req_json(
        p,
        "POST",
        "/api/connectors",
        Some(json!({
            "id": "slack-g32",
            "kind": "slack",
            "label": "Slack G32",
            "transportMode": "webhook",
            "config": { "apiBaseUrl": "http://slack-g32.test/api" },
            "secrets": { "botToken": "xoxb-g32-synthetic-token" },
            "persistenceMode": "memory_only",
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{conn_resp}");

    let (st, _, bind_resp) = req_json(
        p,
        "PUT",
        &format!("/api/connectors/bots/{bot_id}/bindings/slack-g32"),
        Some(json!({
            "mode": "send_with_approval",
            "allowedChannels": ["C_DEPLOY"],
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{bind_resp}");

    let send_preview = json!({
        "connectorId": "slack-g32",
        "kind": "slack",
        "accountLabel": "Slack G32",
        "recipientsOrTarget": ["C_DEPLOY"],
        "bodyPreview": "Release v2.0 approved via ActionTicket",
    });
    let (st, _, send_req) = req_json(
        p,
        "POST",
        "/api/connectors/slack-g32/send-request",
        Some(json!({
            "botId": bot_id,
            "runId": "run-g32-1",
            "preview": send_preview,
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{send_req}");
    let approval_id = send_req["approvalId"]
        .as_str()
        .expect("approvalId")
        .to_string();
    let payload_sha = send_req["preview"]["payloadSha256"]
        .as_str()
        .expect("payloadSha256")
        .to_string();
    let policy_epoch = send_req["policyEpoch"].as_i64().expect("policyEpoch");

    let (st, _, bad_act) = req_json(
        p,
        "POST",
        "/api/bots/tickets/issue",
        Some(json!({
            "approvalId": approval_id,
            "action": "destroy",
            "payloadSha256": payload_sha,
            "policyEpoch": policy_epoch,
        })),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{bad_act}");
    assert_eq!(bad_act["error"]["code"], "invalid_ticket_action");

    let (st, _, bad_sha) = req_json(
        p,
        "POST",
        "/api/bots/tickets/issue",
        Some(json!({
            "approvalId": approval_id,
            "action": "approve",
            "payloadSha256": "not-hex",
            "policyEpoch": policy_epoch,
        })),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{bad_sha}");
    assert_eq!(bad_sha["error"]["code"], "invalid_payload_sha256");

    let (st, _, bad_epoch) = req_json(
        p,
        "POST",
        "/api/bots/tickets/issue",
        Some(json!({
            "approvalId": approval_id,
            "action": "approve",
            "payloadSha256": payload_sha,
            "policyEpoch": 0,
        })),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{bad_epoch}");
    assert_eq!(bad_epoch["error"]["code"], "invalid_policy_epoch");

    let (st, _, missing_appr) = req_json(
        p,
        "POST",
        "/api/bots/tickets/issue",
        Some(json!({
            "approvalId": "appr-does-not-exist",
            "action": "approve",
            "payloadSha256": payload_sha,
            "policyEpoch": policy_epoch,
        })),
    )
    .await;
    assert_eq!(st, StatusCode::NOT_FOUND, "{missing_appr}");
    assert_eq!(missing_appr["error"]["code"], "approval_not_found");

    let (st, _, wrong_sha) = req_json(
        p,
        "POST",
        "/api/bots/tickets/issue",
        Some(json!({
            "approvalId": approval_id,
            "action": "approve",
            "payloadSha256": "0".repeat(64),
            "policyEpoch": policy_epoch,
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{wrong_sha}");
    assert_eq!(wrong_sha["error"]["code"], "payload_hash_mismatch");

    let (st, _, wrong_epoch) = req_json(
        p,
        "POST",
        "/api/bots/tickets/issue",
        Some(json!({
            "approvalId": approval_id,
            "action": "approve",
            "payloadSha256": payload_sha,
            "policyEpoch": policy_epoch + 9,
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{wrong_epoch}");
    assert_eq!(wrong_epoch["error"]["code"], "policy_epoch_mismatch");

    let (st, hdrs, issued) = req_json(
        p,
        "POST",
        "/api/bots/tickets/issue",
        Some(json!({
            "approvalId": approval_id,
            "action": "approve",
            "payloadSha256": payload_sha,
            "policyEpoch": policy_epoch,
            "channel": "desktop",
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{issued}");
    assert_eq!(
        hdrs.get("cache-control").and_then(|v| v.to_str().ok()),
        Some("no-store")
    );
    let ticket_id = issued["ticket"]["ticketId"]
        .as_str()
        .expect("ticketId")
        .to_string();
    let mac = issued["ticket"]["mac"].as_str().expect("mac").to_string();

    let (st, _, forged) = req_json(
        p,
        "POST",
        "/api/bots/tickets/dispatch",
        Some(json!({
            "kind": "ticket",
            "ticket": {
                "ticketId": ticket_id,
                "mac": "f".repeat(64),
            },
        })),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{forged}");
    assert_eq!(forged["error"]["code"], "invalid_ticket_mac");

    let (st, _, dispatched) = req_json(
        p,
        "POST",
        "/api/bots/tickets/dispatch",
        Some(json!({
            "kind": "ticket",
            "ticket": {
                "ticketId": ticket_id,
                "mac": mac,
            },
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{dispatched}");
    assert_eq!(dispatched["ok"], true);
    assert_eq!(dispatched["status"], "approved");

    let (st, _, replayed) = req_json(
        p,
        "POST",
        "/api/bots/tickets/dispatch",
        Some(json!({
            "kind": "ticket",
            "ticket": {
                "ticketId": ticket_id,
                "mac": mac,
            },
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{replayed}");
    assert_eq!(replayed["error"]["code"], "ticket_already_consumed");

    let (st, _, not_pending) = req_json(
        p,
        "POST",
        "/api/bots/tickets/issue",
        Some(json!({
            "approvalId": approval_id,
            "action": "approve",
            "payloadSha256": payload_sha,
            "policyEpoch": policy_epoch,
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{not_pending}");
    assert_eq!(not_pending["error"]["code"], "approval_not_pending");

    let (st, _, exec_resp) = req_json(
        p,
        "POST",
        "/api/connectors/slack-g32/send-execute",
        Some(json!({
            "botId": bot_id,
            "runId": "run-g32-1",
            "approvalId": approval_id,
            "policyEpoch": policy_epoch,
            "preview": send_preview,
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{exec_resp}");
    assert_eq!(mock.count(), 1);

    let (st, _, deny_req) = req_json(
        p,
        "POST",
        "/api/connectors/slack-g32/send-request",
        Some(json!({
            "botId": bot_id,
            "runId": "run-g32-2",
            "preview": {
                "connectorId": "slack-g32",
                "kind": "slack",
                "accountLabel": "Slack G32",
                "recipientsOrTarget": ["C_DEPLOY"],
                "bodyPreview": "Cancel this message",
            },
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{deny_req}");
    let deny_appr_id = deny_req["approvalId"].as_str().expect("deny approvalId");
    let deny_sha = deny_req["preview"]["payloadSha256"]
        .as_str()
        .expect("deny sha");
    let deny_epoch = deny_req["policyEpoch"].as_i64().expect("deny epoch");
    let (st, _, deny_tkt) = req_json(
        p,
        "POST",
        "/api/bots/tickets/issue",
        Some(json!({
            "approvalId": deny_appr_id,
            "action": "deny",
            "payloadSha256": deny_sha,
            "policyEpoch": deny_epoch,
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{deny_tkt}");
    let (st, _, deny_disp) = req_json(
        p,
        "POST",
        "/api/bots/tickets/dispatch",
        Some(json!({
            "kind": "ticket",
            "reason": "operator rejected",
            "ticket": {
                "ticketId": deny_tkt["ticket"]["ticketId"],
                "mac": deny_tkt["ticket"]["mac"],
            },
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{deny_disp}");
    assert_eq!(deny_disp["status"], "denied");

    let db = h.db();
    let outbound_status: String = db
        .with_conn(|conn| {
            conn.query_row(
                "SELECT status FROM outbound_send_approvals WHERE approval_id = ?1",
                [deny_appr_id],
                |r| r.get(0),
            )
            .map_err(Into::into)
        })
        .expect("query outbound status");
    assert_eq!(outbound_status, "rejected");

    let (st, _, exp_req) = req_json(
        p,
        "POST",
        "/api/connectors/slack-g32/send-request",
        Some(json!({
            "botId": bot_id,
            "runId": "run-g32-3",
            "preview": {
                "connectorId": "slack-g32",
                "kind": "slack",
                "accountLabel": "Slack G32",
                "recipientsOrTarget": ["C_DEPLOY"],
                "bodyPreview": "Expired approval test",
            },
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{exp_req}");
    let exp_appr_id = exp_req["approvalId"].as_str().expect("exp approvalId");
    let exp_sha = exp_req["preview"]["payloadSha256"]
        .as_str()
        .expect("exp sha");
    let exp_epoch = exp_req["policyEpoch"].as_i64().expect("exp epoch");
    let (st, _, exp_tkt) = req_json(
        p,
        "POST",
        "/api/bots/tickets/issue",
        Some(json!({
            "approvalId": exp_appr_id,
            "action": "approve",
            "payloadSha256": exp_sha,
            "policyEpoch": exp_epoch,
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{exp_tkt}");
    let exp_tid = exp_tkt["ticket"]["ticketId"].as_str().expect("exp tid");
    let exp_mac = exp_tkt["ticket"]["mac"].as_str().expect("exp mac");

    let actor_mismatch = db
        .consume_bot_action_ticket(exp_tid, exp_mac, "mobile:standard", None)
        .expect_err("cross-actor bot ticket dispatch must fail closed");
    assert!(
        matches!(
            actor_mismatch,
            af_desk_db::DbError::Forbidden {
                code: "ticket_actor_mismatch",
                ..
            }
        ),
        "expected ticket_actor_mismatch, got {actor_mismatch:?}"
    );

    db.with_conn(|conn| {
        conn.execute(
            "UPDATE bot_approvals SET created_at = 1, expires_at = 2 WHERE approval_id = ?1",
            [exp_appr_id],
        )?;
        Ok(())
    })
    .expect("expire approval while ticket still live");
    let (st, _, disp_exp_appr) = req_json(
        p,
        "POST",
        "/api/bots/tickets/dispatch",
        Some(json!({
            "kind": "ticket",
            "ticket": { "ticketId": exp_tid, "mac": exp_mac },
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{disp_exp_appr}");
    assert_eq!(disp_exp_appr["error"]["code"], "approval_expired");

    let (st, _, appr_exp_resp) = req_json(
        p,
        "POST",
        "/api/bots/tickets/issue",
        Some(json!({
            "approvalId": exp_appr_id,
            "action": "approve",
            "payloadSha256": exp_sha,
            "policyEpoch": exp_epoch,
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{appr_exp_resp}");
    assert_eq!(appr_exp_resp["error"]["code"], "approval_expired");

    db.with_conn(|conn| {
        conn.execute(
            "UPDATE action_tickets SET exp = 1 WHERE ticket_id = ?1",
            [exp_tid],
        )?;
        Ok(())
    })
    .expect("expire ticket");
    let (st, _, tkt_exp_resp) = req_json(
        p,
        "POST",
        "/api/bots/tickets/dispatch",
        Some(json!({
            "kind": "ticket",
            "ticket": { "ticketId": exp_tid, "mac": exp_mac },
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{tkt_exp_resp}");
    assert_eq!(tkt_exp_resp["error"]["code"], "ticket_expired");

    let now = now_millis();
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO bot_runs (run_id, bot_id, domain, chain_id, root_principal, taint, authority_ceiling, policy_epoch, state, token_budget, created_at, updated_at) \
             VALUES ('run-ny-1', ?1, 'inbox', 'chain-1', 'owner', 0, 2, 1, 'NEEDS_YOU', 1000, ?2, ?2)",
            af_desk_db::rusqlite::params![&bot_id, now],
        )?;
        conn.execute(
            "INSERT INTO bot_runs (run_id, bot_id, domain, chain_id, root_principal, taint, authority_ceiling, policy_epoch, state, token_budget, created_at, updated_at) \
             VALUES ('run-ny-2', ?1, 'inbox', 'chain-2', 'owner', 0, 2, 1, 'NEEDS_YOU', 1000, ?2, ?2)",
            af_desk_db::rusqlite::params![&bot_id, now],
        )?;
        Ok(())
    })
    .expect("seed NEEDS_YOU bot runs");

    let (st, _, bad_opt) = req_json(
        p,
        "POST",
        "/api/bots/tickets/dispatch",
        Some(json!({
            "kind": "answer",
            "botId": bot_id,
            "runId": "run-ny-1",
            "selectedOption": "maybe",
        })),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{bad_opt}");
    assert_eq!(bad_opt["error"]["code"], "invalid_answer_option");

    let (st, _, bad_tgt) = req_json(
        p,
        "POST",
        "/api/bots/tickets/dispatch",
        Some(json!({
            "kind": "answer",
            "botId": "",
            "runId": "",
            "selectedOption": "continue",
        })),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{bad_tgt}");
    assert_eq!(bad_tgt["error"]["code"], "invalid_answer_target");

    let (st, _, ans_no_appr) = req_json(
        p,
        "POST",
        "/api/bots/tickets/dispatch",
        Some(json!({
            "kind": "answer",
            "botId": bot_id,
            "runId": "run-ny-1",
            "selectedOption": "continue",
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{ans_no_appr}");
    assert_eq!(ans_no_appr["error"]["code"], "resume_approval_required");
    let st_after_reject: String = db
        .with_conn(|conn| {
            conn.query_row(
                "SELECT state FROM bot_runs WHERE run_id = 'run-ny-1'",
                [],
                |r| r.get(0),
            )
            .map_err(Into::into)
        })
        .expect("query run-ny-1 state");
    assert_eq!(st_after_reject, "NEEDS_YOU");

    let (st, _, resume_appr) = req_json(
        p,
        "POST",
        &format!("/api/bots/{bot_id}/approvals"),
        Some(json!({
            "runId": "run-ny-1",
            "stepId": "resume-ny-1",
            "actionClass": "resume_run",
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{resume_appr}");
    let resume_appr_id = resume_appr["approvalId"]
        .as_str()
        .expect("resume approvalId")
        .to_string();
    let resume_sha = resume_appr["payloadSha256"]
        .as_str()
        .expect("resume payloadSha256")
        .to_string();
    let resume_epoch = resume_appr["policyEpoch"]
        .as_i64()
        .expect("resume policyEpoch");

    let (st, _, ans_cont) = req_json(
        p,
        "POST",
        "/api/bots/tickets/dispatch",
        Some(json!({
            "kind": "answer",
            "botId": bot_id,
            "runId": "run-ny-1",
            "selectedOption": "continue",
            "approvalId": resume_appr_id,
            "payloadSha256": resume_sha,
            "policyEpoch": resume_epoch,
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{ans_cont}");
    assert_eq!(ans_cont["error"]["code"], "action_unavailable");
    let st_after_continue: String = db
        .with_conn(|conn| {
            conn.query_row(
                "SELECT state FROM bot_runs WHERE run_id = 'run-ny-1'",
                [],
                |r| r.get(0),
            )
            .map_err(Into::into)
        })
        .expect("query run-ny-1 state after continue");
    assert_eq!(st_after_continue, "NEEDS_YOU");

    let (st, _, ans_cancel) = req_json(
        p,
        "POST",
        "/api/bots/tickets/dispatch",
        Some(json!({
            "kind": "answer",
            "botId": bot_id,
            "runId": "run-ny-2",
            "selectedOption": "cancel",
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{ans_cancel}");
    assert_eq!(ans_cancel["status"], "CANCELLED");

    let (st, _, ans_missing) = req_json(
        p,
        "POST",
        "/api/bots/tickets/dispatch",
        Some(json!({
            "kind": "answer",
            "botId": bot_id,
            "runId": "run-ny-2",
            "selectedOption": "continue",
            "approvalId": resume_appr_id,
            "payloadSha256": resume_sha,
            "policyEpoch": resume_epoch,
        })),
    )
    .await;
    assert_eq!(st, StatusCode::NOT_FOUND, "{ans_missing}");
    assert_eq!(ans_missing["error"]["code"], "needs_you_run_not_found");

    let (st, _, bad_kind) = req_json(
        p,
        "POST",
        "/api/bots/tickets/dispatch",
        Some(json!({ "kind": "mystery" })),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{bad_kind}");
    assert_eq!(bad_kind["error"]["code"], "invalid_dispatch_kind");

    let (st, _, missing_tid) = req_json(
        p,
        "POST",
        "/api/bots/tickets/dispatch",
        Some(json!({ "kind": "ticket" })),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{missing_tid}");
    assert_eq!(missing_tid["error"]["code"], "missing_ticket_id");

    let (st, _, ch_tkt) = req_json(
        p,
        "POST",
        "/api/bots/tickets/issue",
        Some(json!({
            "recordId": "rec-fallback",
            "provider": "slack",
            "channelId": "C_FALLBACK",
            "project": "proj-1",
            "run": "run-1",
            "actionKey": "act-1",
            "op": "approve",
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{ch_tkt}");
    let ch_aid = ch_tkt["ticket"]["actionId"].as_str().expect("actionId");
    let (st, _, ch_disp) = req_json(
        p,
        "POST",
        "/api/bots/tickets/dispatch",
        Some(json!({ "kind": "ticket", "ticketId": ch_aid })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{ch_disp}");
    let (st, _, ch_replay) = req_json(
        p,
        "POST",
        "/api/bots/tickets/dispatch",
        Some(json!({ "kind": "ticket", "ticketId": ch_aid })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{ch_replay}");
    assert_eq!(ch_replay["error"]["code"], "ticket_already_consumed");

    mock.shutdown();
    h.shutdown().await;
}

#[tokio::test]
async fn g32_ingress_email_preview_inbound_delivery_and_signed_webhooks() {
    let h = Harness::start("channels-delivery").await;
    let p = h.port();
    let mock = MockUpstream::start().await;
    h.server
        .set_connector_egress_override("slack-delivery.test:80", mock.addr);

    for path in [
        "/api/channels/ingress",
        "/api/channels/status",
        "/api/webhooks/status",
    ] {
        let (st, _, body) = req_json(p, "GET", path, None).await;
        assert_eq!(st, StatusCode::OK, "{path}: {body}");
        assert_eq!(body["ok"], true);
        assert_eq!(body["emailApprovalEnabled"], false);
        assert!(body["channels"].is_array());
        assert!(body["webhookIngress"]["supportedProviders"].is_array());
        assert_eq!(body["inboundEmail"]["approvalAllowed"], false);
    }

    let (st, _, bad_email_verb) =
        req_json(p, "GET", "/api/channels/inbound/email/preview", None).await;
    assert_eq!(st, StatusCode::METHOD_NOT_ALLOWED, "{bad_email_verb}");
    assert_eq!(bad_email_verb["error"]["code"], "method_not_allowed");

    let (st, _, bad_email) = req_json(
        p,
        "POST",
        "/api/channels/inbound/email/preview",
        Some(json!({ "from": "", "subject": "" })),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{bad_email}");
    assert_eq!(bad_email["error"]["code"], "invalid_email_preview");

    let big_body = "x".repeat(300_000);
    let (st, _, too_big_email) = req_json(
        p,
        "POST",
        "/api/channels/inbound/email/preview",
        Some(json!({
            "from": "ops@example.com",
            "subject": "Huge email",
            "bodyText": big_body,
        })),
    )
    .await;
    assert_eq!(st, StatusCode::PAYLOAD_TOO_LARGE, "{too_big_email}");
    assert_eq!(too_big_email["error"]["code"], "inbound_body_too_large");

    let (st, _, email_ok) = req_json(
        p,
        "POST",
        "/api/channels/inbound/email/preview",
        Some(json!({
            "messageId": "m-1",
            "from": "alerts@example.com",
            "to": "desk@example.com",
            "subject": "Release alert",
            "bodyText": "Can we deploy?",
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{email_ok}");
    assert_eq!(email_ok["approvalAllowed"], false);
    assert_eq!(email_ok["trigger"]["canApprove"], false);
    assert_eq!(email_ok["trigger"]["canConsumeTickets"], false);
    assert_eq!(email_ok["trigger"]["canSendOutbound"], false);

    let (st, _, email_forbidden) = req_json(
        p,
        "POST",
        "/api/channels/inbound",
        Some(json!({
            "provider": "email",
            "senderId": "alerts@example.com",
            "channelId": "inbox",
            "text": "/approve run-1",
        })),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{email_forbidden}");
    assert_eq!(
        email_forbidden["error"]["code"],
        "email_approval_channel_forbidden"
    );

    let (st, _, bad_inb_verb) = req_json(p, "GET", "/api/channels/inbound", None).await;
    assert_eq!(st, StatusCode::METHOD_NOT_ALLOWED, "{bad_inb_verb}");

    let (st, _, bad_inb_prov) = req_json(
        p,
        "POST",
        "/api/channels/inbound",
        Some(json!({
            "provider": "smoke_signal",
            "senderId": "u1",
            "channelId": "c1",
            "text": "/board",
        })),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{bad_inb_prov}");
    assert_eq!(bad_inb_prov["error"]["code"], "invalid_provider");

    let (st, _, bad_inb_msg) = req_json(
        p,
        "POST",
        "/api/channels/inbound",
        Some(json!({
            "provider": "slack",
            "senderId": "",
            "channelId": "",
            "text": "/board",
        })),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{bad_inb_msg}");
    assert_eq!(bad_inb_msg["error"]["code"], "invalid_inbound_message");

    let (st, _, big_inb) = req_json(
        p,
        "POST",
        "/api/channels/inbound",
        Some(json!({
            "provider": "slack",
            "senderId": "U1",
            "channelId": "C1",
            "text": big_body,
        })),
    )
    .await;
    assert_eq!(st, StatusCode::PAYLOAD_TOO_LARGE, "{big_inb}");
    assert_eq!(big_inb["error"]["code"], "inbound_body_too_large");

    let (st, _, unpaired) = req_json(
        p,
        "POST",
        "/api/channels/inbound",
        Some(json!({
            "provider": "slack",
            "senderId": "U_UNPAIRED",
            "channelId": "C_OPS",
            "text": "/board",
        })),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{unpaired}");
    assert_eq!(unpaired["error"]["code"], "sender_not_paired");

    let record_id = pair_slack_sender(
        p,
        "U_PAIRED_READONLY",
        json!(["board:read"]),
        json!(["proj-a"]),
    )
    .await;

    let (st, _, bad_scope) = req_json(
        p,
        "POST",
        "/api/channels/inbound",
        Some(json!({
            "provider": "slack",
            "senderId": "U_PAIRED_READONLY",
            "channelId": "C_OPS",
            "text": "/approve run-1",
        })),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{bad_scope}");
    assert_eq!(bad_scope["error"]["code"], "insufficient_channel_scope");

    let (st, _, inb_ok) = req_json(
        p,
        "POST",
        "/api/channels/inbound",
        Some(json!({
            "provider": "slack",
            "senderId": "U_PAIRED_READONLY",
            "channelId": "C_OPS",
            "text": "/board proj-a",
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{inb_ok}");
    assert_eq!(inb_ok["senderPaired"], true);
    assert_eq!(inb_ok["wouldAllow"], true);

    let (st, _, inb_test) = req_json(
        p,
        "POST",
        "/api/channels/inbound/test",
        Some(json!({
            "provider": "slack",
            "senderId": "U_PAIRED_READONLY",
            "channelId": "C_OPS",
            "text": "/start proj-b",
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{inb_test}");
    assert_eq!(inb_test["senderPaired"], true);
    assert_eq!(inb_test["wouldAllow"], false);

    let (st, _, bad_dlv_prov) = req_json(
        p,
        "POST",
        "/api/channels/connectors/matrix/test",
        Some(json!({ "channelId": "C1" })),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{bad_dlv_prov}");
    assert_eq!(bad_dlv_prov["error"]["code"], "invalid_provider");

    let (st, _, bad_dlv_verb) =
        req_json(p, "GET", "/api/channels/connectors/slack/test", None).await;
    assert_eq!(st, StatusCode::METHOD_NOT_ALLOWED, "{bad_dlv_verb}");

    let (st, _, bad_ch) = req_json(
        p,
        "POST",
        "/api/channels/connectors/slack/test",
        Some(json!({ "channelId": "" })),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{bad_ch}");
    assert_eq!(bad_ch["error"]["code"], "invalid_channel_id");

    let (st, _, dry_ok) = req_json(
        p,
        "POST",
        "/api/channels/connectors/slack/test",
        Some(json!({ "channelId": "C_DRY", "dryRun": true, "text": "Dry run ping" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{dry_ok}");
    assert_eq!(dry_ok["dryRun"], true);
    assert_eq!(dry_ok["formattedPayload"]["channel"], "C_DRY");

    let (st, _, bad_tid) = req_json(
        p,
        "POST",
        "/api/channels/connectors/slack/send",
        Some(json!({ "ticketId": "" })),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{bad_tid}");
    assert_eq!(bad_tid["error"]["code"], "invalid_ticket_id");

    let (st, _, miss_tkt) = req_json(
        p,
        "POST",
        "/api/channels/connectors/slack/send",
        Some(json!({ "ticketId": "no-such-ticket" })),
    )
    .await;
    assert_eq!(st, StatusCode::NOT_FOUND, "{miss_tkt}");
    assert_eq!(miss_tkt["error"]["code"], "ticket_not_found");

    let (st, _, created_tkt) = req_json(
        p,
        "POST",
        "/api/channels/tickets",
        Some(json!({
            "recordId": record_id,
            "provider": "slack",
            "channelId": "C_SEND",
            "project": "proj-a",
            "run": "run-send",
            "actionKey": "ship-it",
            "op": "approve",
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{created_tkt}");
    let send_tid = created_tkt["ticket"]["actionId"]
        .as_str()
        .expect("actionId")
        .to_string();

    let (st, _, no_conn) = req_json(
        p,
        "POST",
        "/api/channels/connectors/slack/send",
        Some(json!({ "ticketId": send_tid })),
    )
    .await;
    assert_eq!(st, StatusCode::NOT_FOUND, "{no_conn}");
    assert_eq!(no_conn["error"]["code"], "connector_not_found");

    let (st, _, unconf_wh) = req_json(p, "POST", "/api/webhooks/slack", Some(json!({}))).await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{unconf_wh}");
    assert_eq!(unconf_wh["error"]["code"], "webhook_not_configured");

    let (st, _, bad_wh_route) = req_json(p, "POST", "/api/webhooks/a/b", Some(json!({}))).await;
    assert_eq!(st, StatusCode::NOT_FOUND, "{bad_wh_route}");
    assert_eq!(bad_wh_route["error"]["code"], "webhook_route_not_found");

    let (st, _, bad_wh_verb) = req_json(p, "GET", "/api/webhooks/slack", None).await;
    assert_eq!(st, StatusCode::METHOD_NOT_ALLOWED, "{bad_wh_verb}");

    let (st, _, bad_wh_prov) = req_json(p, "POST", "/api/webhooks/matrix", Some(json!({}))).await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{bad_wh_prov}");
    assert_eq!(bad_wh_prov["error"]["code"], "invalid_provider");

    let (st, _, no_creds_conn) = req_json(
        p,
        "POST",
        "/api/connectors",
        Some(json!({
            "id": "slack",
            "kind": "slack",
            "label": "Slack No Creds",
            "transportMode": "webhook",
            "config": { "apiBaseUrl": "http://slack-delivery.test/api" },
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{no_creds_conn}");

    let (st, _, miss_creds) = req_json(
        p,
        "POST",
        "/api/channels/connectors/slack/send",
        Some(json!({ "ticketId": send_tid })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{miss_creds}");
    assert_eq!(miss_creds["error"]["code"], "connector_credentials_missing");

    let wh_secret = "whsec-g32-synthetic-signing-secret";
    let (st, _, full_conn) = req_json(
        p,
        "PUT",
        "/api/channels/connectors/slack",
        Some(json!({
            "label": "Slack Delivery",
            "transportMode": "webhook",
            "config": { "apiBaseUrl": "http://slack-delivery.test/api" },
            "secrets": {
                "botToken": "xoxb-g32-delivery-token",
                "webhookSecret": wh_secret,
            },
            "persistenceMode": "memory_only",
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{full_conn}");

    let (st, _, sent_ok) = req_json(
        p,
        "POST",
        "/api/channels/connectors/slack/send",
        Some(json!({ "ticketId": send_tid, "title": "Deploy", "summary": "Approve release" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{sent_ok}");
    assert_eq!(sent_ok["delivery"]["ok"], true);
    assert_eq!(mock.count(), 1);

    let (st, _, consumed_resp) = req_json(
        p,
        "POST",
        "/api/bots/tickets/dispatch",
        Some(json!({ "kind": "ticket", "ticketId": send_tid })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{consumed_resp}");
    let (st, _, send_consumed) = req_json(
        p,
        "POST",
        "/api/channels/connectors/slack/send",
        Some(json!({ "ticketId": send_tid })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{send_consumed}");
    assert_eq!(send_consumed["error"]["code"], "ticket_already_consumed");

    let (st, _, rev_tkt) = req_json(
        p,
        "POST",
        "/api/channels/tickets",
        Some(json!({
            "recordId": record_id,
            "provider": "slack",
            "channelId": "C_SEND",
            "project": "proj-a",
            "run": "run-rev",
            "actionKey": "act-rev",
            "op": "approve",
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{rev_tkt}");
    let rev_tid = rev_tkt["ticket"]["actionId"].as_str().expect("rev tid");
    let (st, _, _) = req_json(
        p,
        "DELETE",
        &format!("/api/channels/tickets/{rev_tid}"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let (st, _, send_revoked) = req_json(
        p,
        "POST",
        "/api/channels/connectors/slack/send",
        Some(json!({ "ticketId": rev_tid })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{send_revoked}");
    assert_eq!(send_revoked["error"]["code"], "ticket_revoked");

    let (st, _, exp_ch_tkt) = req_json(
        p,
        "POST",
        "/api/channels/tickets",
        Some(json!({
            "recordId": record_id,
            "provider": "slack",
            "channelId": "C_SEND",
            "project": "proj-a",
            "run": "run-exp",
            "actionKey": "act-exp",
            "op": "approve",
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{exp_ch_tkt}");
    let exp_ch_tid = exp_ch_tkt["ticket"]["actionId"]
        .as_str()
        .expect("exp ch tid");
    h.db()
        .with_conn(|conn| {
            conn.execute(
                "UPDATE channel_action_tickets SET expires_at = '2000-01-01T00:00:00.000Z' WHERE action_id = ?1",
                [exp_ch_tid],
            )?;
            Ok(())
        })
        .expect("expire channel ticket");
    let (st, _, send_expired) = req_json(
        p,
        "POST",
        "/api/channels/connectors/slack/send",
        Some(json!({ "ticketId": exp_ch_tid })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{send_expired}");
    assert_eq!(send_expired["error"]["code"], "ticket_expired");

    let (st, _, tg_tkt) = req_json(
        p,
        "POST",
        "/api/channels/tickets",
        Some(json!({
            "recordId": record_id,
            "provider": "telegram",
            "channelId": "12345",
            "project": "proj-a",
            "run": "run-tg",
            "actionKey": "act-tg",
            "op": "approve",
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{tg_tkt}");
    let tg_tid = tg_tkt["ticket"]["actionId"].as_str().expect("tg tid");
    let (st, _, send_mismatch) = req_json(
        p,
        "POST",
        "/api/channels/connectors/slack/send",
        Some(json!({ "ticketId": tg_tid })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{send_mismatch}");
    assert_eq!(send_mismatch["error"]["code"], "ticket_provider_mismatch");
    assert_eq!(mock.count(), 1);

    let wh_payload = br#"{"event":"ping","challenge":"ok"}"#.to_vec();
    let raw_only_sig = format!(
        "sha256={}",
        hmac_sha256_lower_hex(wh_secret.as_bytes(), &wh_payload)
    );
    let (st, _, no_ts) = send_raw(
        p,
        "POST",
        "/api/webhooks/slack",
        Some(TOKEN),
        &[("x-agentflow-signature", &raw_only_sig)],
        Some(wh_payload.clone()),
    )
    .await;
    assert_eq!(st, StatusCode::UNAUTHORIZED, "{no_ts}");
    assert_eq!(no_ts["error"]["code"], "invalid_webhook_signature");
    let (st, _, bad_sig) = send_raw(
        p,
        "POST",
        "/api/webhooks/slack",
        Some(TOKEN),
        &[("x-agentflow-signature", "sha256=deadbeef")],
        Some(wh_payload.clone()),
    )
    .await;
    assert_eq!(st, StatusCode::UNAUTHORIZED, "{bad_sig}");
    assert_eq!(bad_sig["error"]["code"], "invalid_webhook_signature");

    let now_secs = now_millis() / 1_000;
    let stale_ts = (now_secs - 600).to_string();
    let stale_signed = format!("{stale_ts}.{}", String::from_utf8_lossy(&wh_payload));
    let stale_sig = format!(
        "sha256={}",
        hmac_sha256_lower_hex(wh_secret.as_bytes(), stale_signed.as_bytes())
    );
    let (st, _, stale_resp) = send_raw(
        p,
        "POST",
        "/api/webhooks/slack",
        Some(TOKEN),
        &[
            ("x-agentflow-timestamp", &stale_ts),
            ("x-agentflow-signature", &stale_sig),
        ],
        Some(wh_payload.clone()),
    )
    .await;
    assert_eq!(st, StatusCode::UNAUTHORIZED, "{stale_resp}");
    assert_eq!(stale_resp["error"]["code"], "invalid_webhook_signature");

    let fresh_ts = now_secs.to_string();
    let fresh_signed = format!("{fresh_ts}.{}", String::from_utf8_lossy(&wh_payload));
    let fresh_sig = format!(
        "sha256={}",
        hmac_sha256_lower_hex(wh_secret.as_bytes(), fresh_signed.as_bytes())
    );
    for (idx, wh_path) in [
        "/api/webhooks/slack",
        "/api/channels/connectors/slack/webhook",
    ]
    .into_iter()
    .enumerate()
    {
        let (st, _, ok_wh) = send_raw(
            p,
            "POST",
            wh_path,
            Some(TOKEN),
            &[
                ("x-agentflow-timestamp", &fresh_ts),
                ("x-agentflow-signature", &fresh_sig),
            ],
            Some(wh_payload.clone()),
        )
        .await;
        let expected_accepted = idx == 0;
        let expected_outcome = if expected_accepted {
            "accepted"
        } else {
            "duplicate"
        };
        assert_eq!(st, StatusCode::OK, "{wh_path}: {ok_wh}");
        assert_eq!(ok_wh["verified"], true);
        assert_eq!(ok_wh["accepted"], expected_accepted, "{wh_path}: {ok_wh}");
        assert_eq!(ok_wh["duplicate"], !expected_accepted, "{wh_path}: {ok_wh}");
        assert_eq!(ok_wh["outcome"], expected_outcome, "{wh_path}: {ok_wh}");
    }

    mock.shutdown();
    h.shutdown().await;
}

#[tokio::test]
async fn g32_local_confirmation_required_on_non_local_ticket_mutation() {
    let h = Harness::start("local-gate").await;
    let db = Arc::new(h.db());
    let b2 = Arc::new(af_desk_server::routes_batch2::Batch2State::default());
    let b3 = Arc::new(af_desk_server::routes_batch3::Batch3State::default());
    let b4 = Arc::new(af_desk_server::event_hub::Batch4State::default());
    let host_state = af_desk_server::routes_wave0::HostRuntimeState::new(HostMode::Normal);
    let discovery =
        af_desk_server::model_discovery::ModelDiscoveryCache::new_with_env(None, None, None);
    let ingress = af_desk_server::auth::IngressMode::TailscaleServe {
        host: "desk.example.ts.net".to_string(),
    };
    let body = json!({
        "recordId": "r1",
        "provider": "slack",
        "channelId": "C1",
        "project": "p1",
        "run": "r1",
        "actionKey": "k1",
        "op": "approve",
    })
    .to_string()
    .into_bytes();
    let ctx = af_desk_server::routes_batch3::Batch3Context {
        model_discovery: &discovery,
        db: &db,
        b2: &b2,
        state: &b3,
        realtime: &b4,
        data_dir: &h.data_dir,
        host_state: &host_state,
        ingress_mode: &ingress,
        actor: "mobile:standard",
        install_token: TOKEN,
        version: "0.0.0-test",
        port: h.port(),
        csp_host: None,
        skip_csp: true,
        bearer_token: None,
        raw_query: None,
        body: &body,
    };
    let resp = af_desk_server::routes_batch3::try_handle_batch3(
        &Method::POST,
        "/api/channels/tickets",
        &ctx,
    )
    .await
    .expect("handled");
    assert_eq!(resp.status(), StatusCode::FORBIDDEN);
    let bytes = resp.into_body().collect().await.expect("body").to_bytes();
    let val: Value = serde_json::from_slice(&bytes).expect("json");
    assert_eq!(val["error"]["code"], "local_confirmation_required");

    let resp2 = af_desk_server::routes_batch3::try_handle_batch3(
        &Method::POST,
        "/api/bots/tickets/issue",
        &ctx,
    )
    .await
    .expect("handled");
    assert_eq!(resp2.status(), StatusCode::FORBIDDEN);
    let bytes2 = resp2.into_body().collect().await.expect("body").to_bytes();
    let val2: Value = serde_json::from_slice(&bytes2).expect("json");
    assert_eq!(val2["error"]["code"], "local_confirmation_required");

    let dispatch_body = json!({
        "kind": "ticket",
        "ticketId": "act_non_local_test",
    })
    .to_string()
    .into_bytes();
    let dispatch_ctx = af_desk_server::routes_batch3::Batch3Context {
        model_discovery: &discovery,
        db: &db,
        b2: &b2,
        state: &b3,
        realtime: &b4,
        data_dir: &h.data_dir,
        host_state: &host_state,
        ingress_mode: &ingress,
        actor: "mobile:standard",
        install_token: TOKEN,
        version: "0.0.0-test",
        port: h.port(),
        csp_host: None,
        skip_csp: true,
        bearer_token: None,
        raw_query: None,
        body: &dispatch_body,
    };
    let resp3 = af_desk_server::routes_batch3::try_handle_batch3(
        &Method::POST,
        "/api/bots/tickets/dispatch",
        &dispatch_ctx,
    )
    .await
    .expect("handled");
    assert_eq!(resp3.status(), StatusCode::FORBIDDEN);
    let bytes3 = resp3.into_body().collect().await.expect("body").to_bytes();
    let val3: Value = serde_json::from_slice(&bytes3).expect("json");
    assert_eq!(val3["error"]["code"], "local_confirmation_required");

    let send_body = json!({ "ticketId": "act_non_local_send" })
        .to_string()
        .into_bytes();
    let send_ctx = af_desk_server::routes_batch3::Batch3Context {
        model_discovery: &discovery,
        db: &db,
        b2: &b2,
        state: &b3,
        realtime: &b4,
        data_dir: &h.data_dir,
        host_state: &host_state,
        ingress_mode: &ingress,
        actor: "mobile:standard",
        install_token: TOKEN,
        version: "0.0.0-test",
        port: h.port(),
        csp_host: None,
        skip_csp: true,
        bearer_token: None,
        raw_query: None,
        body: &send_body,
    };
    let resp4 = af_desk_server::routes_batch3::try_handle_batch3(
        &Method::POST,
        "/api/channels/connectors/slack/send",
        &send_ctx,
    )
    .await
    .expect("handled");
    assert_eq!(resp4.status(), StatusCode::FORBIDDEN);
    let bytes4 = resp4.into_body().collect().await.expect("body").to_bytes();
    let val4: Value = serde_json::from_slice(&bytes4).expect("json");
    assert_eq!(val4["error"]["code"], "local_confirmation_required");

    let test_live_body = json!({ "channelId": "C1", "dryRun": false })
        .to_string()
        .into_bytes();
    let test_live_ctx = af_desk_server::routes_batch3::Batch3Context {
        model_discovery: &discovery,
        db: &db,
        b2: &b2,
        state: &b3,
        realtime: &b4,
        data_dir: &h.data_dir,
        host_state: &host_state,
        ingress_mode: &ingress,
        actor: "mobile:standard",
        install_token: TOKEN,
        version: "0.0.0-test",
        port: h.port(),
        csp_host: None,
        skip_csp: true,
        bearer_token: None,
        raw_query: None,
        body: &test_live_body,
    };
    let resp5 = af_desk_server::routes_batch3::try_handle_batch3(
        &Method::POST,
        "/api/channels/connectors/slack/test",
        &test_live_ctx,
    )
    .await
    .expect("handled");
    assert_eq!(resp5.status(), StatusCode::FORBIDDEN);
    let bytes5 = resp5.into_body().collect().await.expect("body").to_bytes();
    let val5: Value = serde_json::from_slice(&bytes5).expect("json");
    assert_eq!(val5["error"]["code"], "local_confirmation_required");

    let del_ctx = af_desk_server::routes_batch3::Batch3Context {
        model_discovery: &discovery,
        db: &db,
        b2: &b2,
        state: &b3,
        realtime: &b4,
        data_dir: &h.data_dir,
        host_state: &host_state,
        ingress_mode: &ingress,
        actor: "mobile:standard",
        install_token: TOKEN,
        version: "0.0.0-test",
        port: h.port(),
        csp_host: None,
        skip_csp: true,
        bearer_token: None,
        raw_query: None,
        body: &[],
    };
    let resp6 = af_desk_server::routes_batch3::try_handle_batch3(
        &Method::DELETE,
        "/api/channels/connectors/slack",
        &del_ctx,
    )
    .await
    .expect("handled");
    assert_eq!(resp6.status(), StatusCode::FORBIDDEN);
    let bytes6 = resp6.into_body().collect().await.expect("body").to_bytes();
    let val6: Value = serde_json::from_slice(&bytes6).expect("json");
    assert_eq!(val6["error"]["code"], "local_confirmation_required");

    h.shutdown().await;
}

#[tokio::test]
async fn g32_needs_you_resume_approval_gate_fail_closed_and_recovery() {
    let h = Harness::start("needs-you-resume-gate").await;
    let p = h.port();
    let db = h.db();

    let (st, _, created_bot) = req_json(
        p,
        "POST",
        "/api/bots",
        Some(json!({
            "name": "Recovery Gate Bot",
            "role": "ops",
            "provider": "claude",
            "permissionTier": "T1",
            "domains": ["inbox"],
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{created_bot}");
    let bot_id = created_bot["bot"]["botId"]
        .as_str()
        .or_else(|| created_bot["botId"].as_str())
        .expect("botId")
        .to_string();

    let now = now_millis();
    let run_id = "run-recovered-ny-1";
    let void_appr_id = "apr-void-pre-recovery";
    let wrong_class_appr_id = "apr-wrong-class";
    let expired_appr_id = "apr-expired-resume";
    let valid_sha = "a".repeat(64);
    let wrong_sha = "b".repeat(64);
    db.with_conn(|conn| {
        conn.execute(
            "UPDATE bots SET policy_epoch = 2 WHERE bot_id = ?1",
            [&bot_id],
        )?;
        conn.execute(
            "INSERT INTO bot_runs (run_id, bot_id, domain, chain_id, root_principal, taint, authority_ceiling, policy_epoch, state, token_budget, created_at, updated_at) \
             VALUES (?1, ?2, 'inbox', 'chain-rec-1', 'owner', 0, 2, 1, 'NEEDS_YOU', 1000, ?3, ?3)",
            af_desk_db::rusqlite::params![run_id, &bot_id, now],
        )?;
        conn.execute(
            "INSERT INTO bot_approvals (approval_id, bot_id, run_id, action_id, action_class, reversible, tainted, payload_sha256, policy_epoch, status, created_at, expires_at) \
             VALUES (?1, ?2, ?3, 'resume', 'resume_run', 0, 1, ?4, 1, 'void', ?5, ?6)",
            af_desk_db::rusqlite::params![void_appr_id, &bot_id, run_id, &valid_sha, now, now + 600_000],
        )?;
        conn.execute(
            "INSERT INTO bot_approvals (approval_id, bot_id, run_id, action_id, action_class, reversible, tainted, payload_sha256, policy_epoch, status, created_at, expires_at) \
             VALUES (?1, ?2, ?3, 'act-write', 'write_external', 0, 1, ?4, 2, 'approved', ?5, ?6)",
            af_desk_db::rusqlite::params![wrong_class_appr_id, &bot_id, run_id, &valid_sha, now, now + 600_000],
        )?;
        conn.execute(
            "INSERT INTO bot_approvals (approval_id, bot_id, run_id, action_id, action_class, reversible, tainted, payload_sha256, policy_epoch, status, created_at, expires_at) \
             VALUES (?1, ?2, ?3, 'resume-exp', 'resume_run', 0, 1, ?4, 2, 'approved', ?5, ?6)",
            af_desk_db::rusqlite::params![expired_appr_id, &bot_id, run_id, &valid_sha, now - 10_000, now - 1_000],
        )?;
        Ok(())
    })
    .expect("seed recovered NEEDS_YOU run and approvals");

    let run_state = || -> String {
        db.with_conn(|conn| {
            conn.query_row(
                "SELECT state FROM bot_runs WHERE run_id = ?1",
                [run_id],
                |r| r.get(0),
            )
            .map_err(Into::into)
        })
        .expect("read bot_runs.state")
    };

    let (st, _, resp) = req_json(
        p,
        "POST",
        "/api/bots/tickets/dispatch",
        Some(json!({
            "kind": "answer",
            "botId": bot_id,
            "runId": run_id,
            "selectedOption": "continue",
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{resp}");
    assert_eq!(resp["error"]["code"], "resume_approval_required");
    assert_eq!(run_state(), "NEEDS_YOU");

    let (st, _, resp) = req_json(
        p,
        "POST",
        "/api/bots/tickets/dispatch",
        Some(json!({
            "kind": "answer",
            "botId": bot_id,
            "runId": run_id,
            "selectedOption": "continue",
            "approvalId": void_appr_id,
            "payloadSha256": valid_sha,
            "policyEpoch": 1,
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{resp}");
    assert_eq!(resp["error"]["code"], "resume_approval_not_usable");
    assert_eq!(run_state(), "NEEDS_YOU");

    let (st, _, resp) = req_json(
        p,
        "POST",
        "/api/bots/tickets/dispatch",
        Some(json!({
            "kind": "answer",
            "botId": bot_id,
            "runId": run_id,
            "selectedOption": "continue",
            "approvalId": wrong_class_appr_id,
            "payloadSha256": valid_sha,
            "policyEpoch": 2,
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{resp}");
    assert_eq!(resp["error"]["code"], "resume_approval_class_mismatch");
    assert_eq!(run_state(), "NEEDS_YOU");

    let (st, _, resp) = req_json(
        p,
        "POST",
        "/api/bots/tickets/dispatch",
        Some(json!({
            "kind": "answer",
            "botId": bot_id,
            "runId": run_id,
            "selectedOption": "continue",
            "approvalId": expired_appr_id,
            "payloadSha256": valid_sha,
            "policyEpoch": 2,
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{resp}");
    assert_eq!(resp["error"]["code"], "resume_approval_expired");
    assert_eq!(run_state(), "NEEDS_YOU");

    let (st, _, created_appr) = req_json(
        p,
        "POST",
        &format!("/api/bots/{bot_id}/approvals"),
        Some(json!({
            "runId": run_id,
            "stepId": "resume-recovered",
            "actionClass": "resume_run",
            "payloadSha256": valid_sha,
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{created_appr}");
    assert_eq!(run_state(), "NEEDS_YOU");
    let appr_id = created_appr["approvalId"]
        .as_str()
        .expect("approvalId")
        .to_string();
    assert_eq!(created_appr["policyEpoch"], 2);

    let (st, _, resp) = req_json(
        p,
        "POST",
        "/api/bots/tickets/dispatch",
        Some(json!({
            "kind": "answer",
            "botId": bot_id,
            "runId": run_id,
            "selectedOption": "continue",
            "approvalId": appr_id,
            "payloadSha256": wrong_sha,
            "policyEpoch": 2,
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{resp}");
    assert_eq!(resp["error"]["code"], "resume_approval_payload_mismatch");
    assert_eq!(run_state(), "NEEDS_YOU");

    let (st, _, resp) = req_json(
        p,
        "POST",
        "/api/bots/tickets/dispatch",
        Some(json!({
            "kind": "answer",
            "botId": bot_id,
            "runId": run_id,
            "selectedOption": "continue",
            "approvalId": appr_id,
            "payloadSha256": valid_sha,
            "policyEpoch": 1,
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{resp}");
    assert_eq!(resp["error"]["code"], "resume_approval_epoch_mismatch");
    assert_eq!(run_state(), "NEEDS_YOU");

    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO desk_flags (key, value, updated_at) VALUES ('estop', '1', ?1) \
             ON CONFLICT(key) DO UPDATE SET value = '1', updated_at = ?1",
            [now],
        )?;
        Ok(())
    })
    .expect("enable estop");
    let (st, _, resp) = req_json(
        p,
        "POST",
        "/api/bots/tickets/dispatch",
        Some(json!({
            "kind": "answer",
            "botId": bot_id,
            "runId": run_id,
            "selectedOption": "continue",
            "approvalId": appr_id,
            "payloadSha256": valid_sha,
            "policyEpoch": 2,
        })),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{resp}");
    assert_eq!(resp["error"]["code"], "estop_active");
    assert_eq!(run_state(), "NEEDS_YOU");

    db.with_conn(|conn| {
        conn.execute(
            "UPDATE desk_flags SET value = '0', updated_at = ?1 WHERE key = 'estop'",
            [now],
        )?;
        Ok(())
    })
    .expect("disable estop");

    let (st, _, refused_resp) = req_json(
        p,
        "POST",
        "/api/bots/tickets/dispatch",
        Some(json!({
            "kind": "answer",
            "botId": bot_id,
            "runId": run_id,
            "selectedOption": "continue",
            "approvalId": appr_id,
            "payloadSha256": valid_sha,
            "policyEpoch": 2,
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{refused_resp}");
    assert_eq!(refused_resp["error"]["code"], "action_unavailable");
    assert_eq!(run_state(), "NEEDS_YOU");

    let (appr_status, consumed_at): (String, Option<i64>) = db
        .with_conn(|conn| {
            conn.query_row(
                "SELECT status, consumed_at FROM bot_approvals WHERE approval_id = ?1",
                [&appr_id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .map_err(Into::into)
        })
        .expect("query unused resume approval");
    assert_eq!(appr_status, "pending");
    assert!(consumed_at.is_none());

    db.with_conn(|conn| {
        conn.execute(
            "UPDATE bot_approvals SET status = 'consumed', consumed_at = ?2 WHERE approval_id = ?1",
            af_desk_db::rusqlite::params![&appr_id, now + 1],
        )?;
        Ok(())
    })
    .expect("mark resume approval consumed");
    let (st, _, replay_resp) = req_json(
        p,
        "POST",
        "/api/bots/tickets/dispatch",
        Some(json!({
            "kind": "answer",
            "botId": bot_id,
            "runId": run_id,
            "selectedOption": "continue",
            "approvalId": appr_id,
            "payloadSha256": valid_sha,
            "policyEpoch": 2,
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{replay_resp}");
    assert_eq!(replay_resp["error"]["code"], "resume_approval_not_usable");
    assert_eq!(run_state(), "NEEDS_YOU");

    h.shutdown().await;
}

#[tokio::test]
async fn c16_webhook_dedup_post_disconnect_redelivery_test_gate_and_ticket_retry_side_effects() {
    let data_root = temp_data_dir("c16-channels-webhooks");
    let h = Harness::start_with_dir(data_root.clone(), true).await;
    let p = h.port();
    let mock = MockUpstream::start().await;
    h.server
        .set_connector_egress_override("slack-c16.test:80", mock.addr);

    let offline_listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind ephemeral offline port");
    let offline_addr = offline_listener.local_addr().expect("offline addr");
    drop(offline_listener);
    h.server
        .set_connector_egress_override("slack-offline-c16.test:80", offline_addr);

    let wh_secret = "whsec-c16-synthetic-signing-secret-0123";
    let (st, _, conn) = req_json(
        p,
        "PUT",
        "/api/channels/connectors/slack",
        Some(json!({
            "label": "Slack C16",
            "transportMode": "webhook",
            "config": { "apiBaseUrl": "http://slack-c16.test/api" },
            "secrets": {
                "botToken": "xoxb-c16-synthetic-token",
                "webhookSecret": wh_secret,
            },
            "persistenceMode": "memory_only",
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{conn}");

    let (st, _, dry_ok) = req_json(
        p,
        "POST",
        "/api/channels/connectors/slack/test",
        Some(json!({ "channelId": "C_C16", "dryRun": true, "text": "Dry check" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{dry_ok}");
    assert_eq!(dry_ok["dryRun"], true);
    assert_eq!(mock.count(), 0);

    let (st, _, bad_dry) = req_json(
        p,
        "POST",
        "/api/channels/connectors/slack/test",
        Some(json!({ "channelId": "C_C16", "dryRun": "false" })),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{bad_dry}");
    assert_eq!(bad_dry["error"]["code"], "invalid_dry_run");
    assert_eq!(mock.count(), 0);

    let (st, _, live_test_blocked) = req_json(
        p,
        "POST",
        "/api/channels/connectors/slack/test",
        Some(json!({
            "channelId": "C_C16",
            "dryRun": false,
            "text": "Unapproved publish bypass attempt",
        })),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{live_test_blocked}");
    assert_eq!(
        live_test_blocked["error"]["code"],
        "publish_approval_required"
    );
    assert_eq!(mock.count(), 0);

    let (st, _, pr) = req_json(
        p,
        "POST",
        "/api/channels/pairings/request",
        Some(json!({
            "provider": "slack",
            "senderId": "U_C16_OWNER",
            "displayName": "C16 Owner",
            "requestedScopes": ["board:read", "action:approve"],
            "allowedProjects": ["proj-c16"],
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{pr}");
    let (st, _, pc) = req_json(
        p,
        "POST",
        "/api/channels/pairings/confirm",
        Some(json!({
            "pairingId": pr["pairingId"],
            "confirmationCode": pr["confirmationCode"],
            "confirmedHuman": true,
            "isOwner": true,
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{pc}");
    let pairing_rec_id = pc["record"]["id"]
        .as_str()
        .expect("pairing record id")
        .to_string();

    let (st, _, tkt_dup) = req_json(
        p,
        "POST",
        "/api/channels/tickets",
        Some(json!({
            "recordId": pairing_rec_id,
            "provider": "slack",
            "channelId": "C_C16",
            "project": "proj-c16",
            "run": "run-c16-dup",
            "actionKey": "publish-once",
            "op": "approve",
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{tkt_dup}");
    let dup_tid = tkt_dup["ticket"]["actionId"]
        .as_str()
        .expect("dup_tid")
        .to_string();

    let (st, _, sent_once) = req_json(
        p,
        "POST",
        "/api/channels/connectors/slack/send",
        Some(json!({ "ticketId": dup_tid, "title": "Release", "summary": "Once only" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{sent_once}");
    assert_eq!(sent_once["delivery"]["ok"], true);
    assert_eq!(mock.count(), 1);

    let (st, _, sent_twice) = req_json(
        p,
        "POST",
        "/api/channels/connectors/slack/send",
        Some(json!({ "ticketId": dup_tid, "title": "Release", "summary": "Duplicate retry" })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{sent_twice}");
    assert_eq!(sent_twice["error"]["code"], "ticket_already_delivered");
    assert_eq!(mock.count(), 1);

    let (st, _, off_conn) = req_json(
        p,
        "PUT",
        "/api/channels/connectors/slack",
        Some(json!({
            "label": "Slack C16 Offline",
            "transportMode": "webhook",
            "config": { "apiBaseUrl": "http://slack-offline-c16.test/api" },
            "secrets": {
                "botToken": "xoxb-c16-synthetic-token",
                "webhookSecret": wh_secret,
            },
            "persistenceMode": "memory_only",
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{off_conn}");

    let (st, _, tkt_off) = req_json(
        p,
        "POST",
        "/api/channels/tickets",
        Some(json!({
            "recordId": pairing_rec_id,
            "provider": "slack",
            "channelId": "C_C16",
            "project": "proj-c16",
            "run": "run-c16-offline",
            "actionKey": "publish-offline",
            "op": "approve",
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{tkt_off}");
    let off_tid = tkt_off["ticket"]["actionId"]
        .as_str()
        .expect("off_tid")
        .to_string();

    let (st, _, off_send) = req_json(
        p,
        "POST",
        "/api/channels/connectors/slack/send",
        Some(json!({ "ticketId": off_tid })),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_GATEWAY, "{off_send}");
    assert_eq!(off_send["error"]["code"], "upstream_unreachable");
    assert_eq!(off_send["reconcileRequired"], true);
    assert_eq!(off_send["deliveryState"], "indeterminate");
    assert_eq!(off_send["receipt"]["state"], "indeterminate");
    assert_eq!(off_send["receipt"]["errorCode"], "upstream_unreachable");
    assert!(off_send["receipt"]["claimedAt"].is_i64());
    assert_eq!(mock.count(), 1);

    let (st, _, restored_conn) = req_json(
        p,
        "PUT",
        "/api/channels/connectors/slack",
        Some(json!({
            "label": "Slack C16 Restored",
            "transportMode": "webhook",
            "config": { "apiBaseUrl": "http://slack-c16.test/api" },
            "secrets": {
                "botToken": "xoxb-c16-synthetic-token",
                "webhookSecret": wh_secret,
            },
            "persistenceMode": "memory_only",
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{restored_conn}");

    let (st, _, retry_failed_tkt) = req_json(
        p,
        "POST",
        "/api/channels/connectors/slack/send",
        Some(json!({ "ticketId": off_tid })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{retry_failed_tkt}");
    assert_eq!(
        retry_failed_tkt["error"]["code"],
        "ticket_delivery_indeterminate"
    );
    assert_eq!(retry_failed_tkt["reconcileRequired"], true);
    assert_eq!(retry_failed_tkt["receipt"]["state"], "indeterminate");
    assert_eq!(
        retry_failed_tkt["receipt"]["errorCode"],
        "upstream_unreachable"
    );
    assert!(retry_failed_tkt["receipt"]["claimedAt"].is_i64());
    assert_eq!(mock.count(), 1);

    let count_webhook_events = |db: &DeskDb| -> i64 {
        db.with_conn(|c| {
            c.query_row(
                "SELECT COUNT(*) FROM events WHERE type = 'webhook.verified'",
                [],
                |r| r.get(0),
            )
            .map_err(Into::into)
        })
        .expect("count webhook events")
    };

    let wh_body = br#"{"event":"message","id":"evt-c16-1"}"#.to_vec();
    let ts1 = (now_millis() / 1_000).to_string();
    let sig1 = format!(
        "sha256={}",
        hmac_sha256_lower_hex(
            wh_secret.as_bytes(),
            format!("{ts1}.{}", String::from_utf8_lossy(&wh_body)).as_bytes(),
        )
    );
    let (st, _, wh_first) = send_raw(
        p,
        "POST",
        "/api/webhooks/slack",
        Some(TOKEN),
        &[
            ("x-agentflow-timestamp", &ts1),
            ("x-agentflow-signature", &sig1),
            ("x-agentflow-delivery-id", "deliv-c16-001"),
        ],
        Some(wh_body.clone()),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{wh_first}");
    assert_eq!(wh_first["verified"], true);
    assert_eq!(wh_first["accepted"], true);
    assert_eq!(wh_first["duplicate"], false);
    assert_eq!(wh_first["outcome"], "accepted");
    assert_eq!(wh_first["deliveryId"], "deliv-c16-001");
    assert_eq!(count_webhook_events(&h.db()), 1);

    let ts2 = (now_millis() / 1_000 + 1).to_string();
    let sig2 = format!(
        "sha256={}",
        hmac_sha256_lower_hex(
            wh_secret.as_bytes(),
            format!("{ts2}.{}", String::from_utf8_lossy(&wh_body)).as_bytes(),
        )
    );
    let (st, _, wh_dup_header) = send_raw(
        p,
        "POST",
        "/api/channels/connectors/slack/webhook",
        Some(TOKEN),
        &[
            ("x-agentflow-timestamp", &ts2),
            ("x-agentflow-signature", &sig2),
            ("x-agentflow-delivery-id", "deliv-c16-001"),
        ],
        Some(wh_body.clone()),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{wh_dup_header}");
    assert_eq!(wh_dup_header["verified"], true);
    assert_eq!(wh_dup_header["accepted"], false);
    assert_eq!(wh_dup_header["duplicate"], true);
    assert_eq!(wh_dup_header["outcome"], "duplicate");
    assert_eq!(count_webhook_events(&h.db()), 1);

    let (st, _, wh_no_id_same_ev_ts1) = send_raw(
        p,
        "POST",
        "/api/webhooks/slack",
        Some(TOKEN),
        &[
            ("x-agentflow-timestamp", &ts1),
            ("x-agentflow-signature", &sig1),
        ],
        Some(wh_body.clone()),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{wh_no_id_same_ev_ts1}");
    assert_eq!(wh_no_id_same_ev_ts1["accepted"], false);
    assert_eq!(wh_no_id_same_ev_ts1["duplicate"], true);
    assert_eq!(count_webhook_events(&h.db()), 1);

    let (st, _, wh_no_id_same_ev_ts2) = send_raw(
        p,
        "POST",
        "/api/webhooks/slack",
        Some(TOKEN),
        &[
            ("x-agentflow-timestamp", &ts2),
            ("x-agentflow-signature", &sig2),
        ],
        Some(wh_body.clone()),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{wh_no_id_same_ev_ts2}");
    assert_eq!(wh_no_id_same_ev_ts2["accepted"], false);
    assert_eq!(wh_no_id_same_ev_ts2["duplicate"], true);
    assert_eq!(count_webhook_events(&h.db()), 1);

    let wh_body_2 = br#"{"event":"message","id":"evt-c16-2"}"#.to_vec();
    let sig_ev2 = format!(
        "sha256={}",
        hmac_sha256_lower_hex(
            wh_secret.as_bytes(),
            format!("{ts1}.{}", String::from_utf8_lossy(&wh_body_2)).as_bytes(),
        )
    );
    let (st, _, wh_distinct_1) = send_raw(
        p,
        "POST",
        "/api/webhooks/slack",
        Some(TOKEN),
        &[
            ("x-agentflow-timestamp", &ts1),
            ("x-agentflow-signature", &sig_ev2),
        ],
        Some(wh_body_2.clone()),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{wh_distinct_1}");
    assert_eq!(wh_distinct_1["accepted"], true);
    assert_eq!(wh_distinct_1["duplicate"], false);
    assert_eq!(count_webhook_events(&h.db()), 2);

    let (st, _, wh_distinct_2) = send_raw(
        p,
        "POST",
        "/api/webhooks/slack",
        Some(TOKEN),
        &[
            ("x-agentflow-timestamp", &ts1),
            ("x-agentflow-signature", &sig_ev2),
            ("x-agentflow-delivery-id", "deliv-c16-ev2-added-hdr"),
        ],
        Some(wh_body_2.clone()),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{wh_distinct_2}");
    assert_eq!(wh_distinct_2["accepted"], false);
    assert_eq!(wh_distinct_2["duplicate"], true);
    assert_eq!(count_webhook_events(&h.db()), 2);

    let bad_sig_hdr = format!("sha256={}", "0".repeat(64));
    let (st, _, wh_bad_sig) = send_raw(
        p,
        "POST",
        "/api/webhooks/slack",
        Some(TOKEN),
        &[
            ("x-agentflow-timestamp", &ts1),
            ("x-agentflow-signature", &bad_sig_hdr),
            ("x-agentflow-delivery-id", "deliv-c16-bad"),
        ],
        Some(wh_body.clone()),
    )
    .await;
    assert_eq!(st, StatusCode::UNAUTHORIZED, "{wh_bad_sig}");
    assert_eq!(wh_bad_sig["error"]["code"], "invalid_webhook_signature");
    assert_eq!(count_webhook_events(&h.db()), 2);

    let (st, _, wh_bad_deliv_id) = send_raw(
        p,
        "POST",
        "/api/webhooks/slack",
        Some(TOKEN),
        &[
            ("x-agentflow-timestamp", &ts2),
            ("x-agentflow-signature", &sig2),
            ("x-agentflow-delivery-id", "   "),
        ],
        Some(wh_body.clone()),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{wh_bad_deliv_id}");
    assert_eq!(wh_bad_deliv_id["error"]["code"], "invalid_delivery_id");
    assert_eq!(count_webhook_events(&h.db()), 2);

    let (st, _, paused_conn) = req_json(
        p,
        "PUT",
        "/api/channels/connectors/slack",
        Some(json!({
            "label": "Slack C16 Paused",
            "state": "paused",
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{paused_conn}");

    let (st, _, wh_paused) = send_raw(
        p,
        "POST",
        "/api/webhooks/slack",
        Some(TOKEN),
        &[
            ("x-agentflow-timestamp", &ts2),
            ("x-agentflow-signature", &sig2),
            ("x-agentflow-delivery-id", "deliv-c16-paused"),
        ],
        Some(wh_body.clone()),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{wh_paused}");
    assert_eq!(wh_paused["error"]["code"], "webhook_connector_paused");
    assert_eq!(count_webhook_events(&h.db()), 2);

    let (st, _, tkt_pre_del) = req_json(
        p,
        "POST",
        "/api/channels/tickets",
        Some(json!({
            "recordId": pairing_rec_id,
            "provider": "slack",
            "channelId": "C_C16",
            "project": "proj-c16",
            "run": "run-c16-predel",
            "actionKey": "pre-disconnect",
            "op": "approve",
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{tkt_pre_del}");
    let pre_del_tid = tkt_pre_del["ticket"]["actionId"]
        .as_str()
        .expect("pre_del_tid")
        .to_string();

    let (st, _, send_paused) = req_json(
        p,
        "POST",
        "/api/channels/connectors/slack/send",
        Some(json!({ "ticketId": pre_del_tid })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{send_paused}");
    assert_eq!(send_paused["error"]["code"], "connector_paused");
    assert_eq!(mock.count(), 1);

    let (st, _, del_conn) = req_json(p, "DELETE", "/api/channels/connectors/slack", None).await;
    assert_eq!(st, StatusCode::OK, "{del_conn}");
    assert_eq!(del_conn["ok"], true);

    let (st, _, wh_after_del) = send_raw(
        p,
        "POST",
        "/api/webhooks/slack",
        Some(TOKEN),
        &[
            ("x-agentflow-timestamp", &ts2),
            ("x-agentflow-signature", &sig2),
            ("x-agentflow-delivery-id", "deliv-c16-after-del"),
        ],
        Some(wh_body.clone()),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{wh_after_del}");
    assert_eq!(wh_after_del["error"]["code"], "webhook_not_configured");
    assert_eq!(count_webhook_events(&h.db()), 2);

    let (st, _, disp_after_del) = req_json(
        p,
        "POST",
        "/api/bots/tickets/dispatch",
        Some(json!({ "kind": "ticket", "ticketId": pre_del_tid })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{disp_after_del}");
    assert_eq!(disp_after_del["error"]["code"], "ticket_revoked");

    let (st, _, tkt_rev_pair) = req_json(
        p,
        "POST",
        "/api/channels/tickets",
        Some(json!({
            "recordId": pairing_rec_id,
            "provider": "slack",
            "channelId": "C_C16",
            "project": "proj-c16",
            "run": "run-c16-revpair",
            "actionKey": "rev-pair-act",
            "op": "approve",
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{tkt_rev_pair}");
    let rev_pair_tid = tkt_rev_pair["ticket"]["actionId"]
        .as_str()
        .expect("rev_pair_tid")
        .to_string();

    let (st, _, rev_pair_resp) = req_json(
        p,
        "DELETE",
        &format!("/api/channels/pairings/{pairing_rec_id}"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{rev_pair_resp}");

    let (st, _, inb_revoked) = req_json(
        p,
        "POST",
        "/api/channels/inbound",
        Some(json!({
            "provider": "slack",
            "senderId": "U_C16_OWNER",
            "channelId": "C_C16",
            "text": "/board proj-c16",
        })),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{inb_revoked}");
    assert_eq!(inb_revoked["error"]["code"], "sender_not_paired");

    let (st, _, send_rev_pair) = req_json(
        p,
        "POST",
        "/api/channels/connectors/slack/send",
        Some(json!({ "ticketId": rev_pair_tid })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{send_rev_pair}");
    assert_eq!(send_rev_pair["error"]["code"], "ticket_revoked");
    assert_eq!(mock.count(), 1);

    let (st, _, new_tkt_rev_pair) = req_json(
        p,
        "POST",
        "/api/channels/tickets",
        Some(json!({
            "recordId": pairing_rec_id,
            "provider": "slack",
            "channelId": "C_C16",
            "project": "proj-c16",
            "run": "run-c16-after-rev",
            "actionKey": "blocked",
            "op": "approve",
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{new_tkt_rev_pair}");
    assert_eq!(new_tkt_rev_pair["error"]["code"], "pairing_revoked");

    h.shutdown().await;

    let h2 = Harness::start_with_dir(data_root, false).await;
    h2.server
        .set_connector_egress_override("slack-c16.test:80", mock.addr);
    let p2 = h2.port();
    let (st, _, reconnected) = req_json(
        p2,
        "PUT",
        "/api/channels/connectors/slack",
        Some(json!({
            "label": "Slack C16 Reconnected",
            "transportMode": "webhook",
            "config": { "apiBaseUrl": "http://slack-c16.test/api" },
            "secrets": {
                "botToken": "xoxb-c16-synthetic-token",
                "webhookSecret": wh_secret,
            },
            "persistenceMode": "memory_only",
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{reconnected}");

    let (st, _, wh_after_restart) = send_raw(
        p2,
        "POST",
        "/api/webhooks/slack",
        Some(TOKEN),
        &[
            ("x-agentflow-timestamp", &ts2),
            ("x-agentflow-signature", &sig2),
            ("x-agentflow-delivery-id", "deliv-c16-001"),
        ],
        Some(wh_body.clone()),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{wh_after_restart}");
    assert_eq!(wh_after_restart["accepted"], false);
    assert_eq!(wh_after_restart["duplicate"], true);
    assert_eq!(count_webhook_events(&h2.db()), 2);

    let (st, _, wh_after_restart_no_hdr) = send_raw(
        p2,
        "POST",
        "/api/webhooks/slack",
        Some(TOKEN),
        &[
            ("x-agentflow-timestamp", &ts1),
            ("x-agentflow-signature", &sig1),
        ],
        Some(wh_body),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{wh_after_restart_no_hdr}");
    assert_eq!(wh_after_restart_no_hdr["accepted"], false);
    assert_eq!(wh_after_restart_no_hdr["duplicate"], true);
    assert_eq!(count_webhook_events(&h2.db()), 2);

    mock.shutdown();
    h2.shutdown().await;
}

#[tokio::test]
async fn c16_r2_multi_connector_isolation_concurrent_disconnect_and_indeterminate_finalize() {
    let h = Harness::start("c16-r2-isolation").await;
    let p = h.port();
    let mock_a = MockUpstream::start().await;
    let mock_b = MockUpstream::start().await;
    h.server
        .set_connector_egress_override("slack-a.test:80", mock_a.addr);
    h.server
        .set_connector_egress_override("slack-b.test:80", mock_b.addr);

    let (st, _, c_a) = req_json(
        p,
        "POST",
        "/api/connectors",
        Some(json!({
            "id": "slack-a",
            "kind": "slack",
            "label": "Slack A",
            "transportMode": "webhook",
            "config": { "apiBaseUrl": "http://slack-a.test/api" },
            "secrets": {
                "botToken": "xoxb-slack-a-synthetic",
                "webhookSecret": "whsec-slack-a-synthetic-001",
            },
            "persistenceMode": "memory_only",
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{c_a}");

    let (st, _, c_b) = req_json(
        p,
        "POST",
        "/api/connectors",
        Some(json!({
            "id": "slack-b",
            "kind": "slack",
            "label": "Slack B",
            "transportMode": "webhook",
            "config": { "apiBaseUrl": "http://slack-b.test/api" },
            "secrets": {
                "botToken": "xoxb-slack-b-synthetic",
                "webhookSecret": "whsec-slack-b-synthetic-002",
            },
            "persistenceMode": "memory_only",
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{c_b}");

    let (st, _, missing_pair_tkt) = req_json(
        p,
        "POST",
        "/api/channels/tickets",
        Some(json!({
            "recordId": "pair-does-not-exist",
            "provider": "slack",
            "connectorId": "slack-a",
            "channelId": "C_MULTI",
            "project": "proj-multi",
            "run": "run-missing-pair",
            "actionKey": "act-missing-pair",
            "op": "approve",
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{missing_pair_tkt}");
    assert_eq!(missing_pair_tkt["error"]["code"], "pairing_not_found");

    let (st, _, manual_tkt) = req_json(
        p,
        "POST",
        "/api/bots/tickets/issue",
        Some(json!({
            "recordId": "rec-local-only-r2",
            "provider": "slack",
            "connectorId": "slack-a",
            "channelId": "C_MULTI",
            "project": "proj-multi",
            "run": "run-local-only",
            "actionKey": "act-local-only",
            "op": "approve",
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{manual_tkt}");
    let manual_tid = manual_tkt["ticket"]["actionId"]
        .as_str()
        .expect("manual_tid")
        .to_string();
    let (st, _, send_manual_denied) = req_json(
        p,
        "POST",
        "/api/channels/connectors/slack/send",
        Some(json!({ "ticketId": manual_tid })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{send_manual_denied}");
    assert_eq!(send_manual_denied["error"]["code"], "pairing_not_found");
    assert_eq!(mock_a.count(), 0);
    assert_eq!(mock_b.count(), 0);

    let (st, _, pr) = req_json(
        p,
        "POST",
        "/api/channels/pairings/request",
        Some(json!({
            "provider": "slack",
            "senderId": "U_MULTI_OWNER",
            "displayName": "Multi Owner",
            "requestedScopes": ["board:read", "action:approve"],
            "allowedProjects": ["proj-multi"],
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{pr}");
    let (st, _, pc) = req_json(
        p,
        "POST",
        "/api/channels/pairings/confirm",
        Some(json!({
            "pairingId": pr["pairingId"],
            "confirmationCode": pr["confirmationCode"],
            "confirmedHuman": true,
            "isOwner": true,
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{pc}");
    let pair_id = pc["record"]["id"].as_str().expect("pair_id").to_string();

    let (st, _, ambig_tkt) = req_json(
        p,
        "POST",
        "/api/channels/tickets",
        Some(json!({
            "recordId": pair_id,
            "provider": "slack",
            "channelId": "C_MULTI",
            "project": "proj-multi",
            "run": "run-ambig",
            "actionKey": "act-ambig",
            "op": "approve",
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{ambig_tkt}");
    assert_eq!(ambig_tkt["error"]["code"], "ambiguous_connector");

    let (st, _, tkt_a) = req_json(
        p,
        "POST",
        "/api/channels/tickets",
        Some(json!({
            "recordId": pair_id,
            "provider": "slack",
            "connectorId": "slack-a",
            "channelId": "C_MULTI",
            "project": "proj-multi",
            "run": "run-a",
            "actionKey": "act-a",
            "op": "approve",
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{tkt_a}");
    let tid_a = tkt_a["ticket"]["actionId"]
        .as_str()
        .expect("tid_a")
        .to_string();

    let (st, _, tkt_b) = req_json(
        p,
        "POST",
        "/api/channels/tickets",
        Some(json!({
            "recordId": pair_id,
            "provider": "slack",
            "connectorId": "slack-b",
            "channelId": "C_MULTI",
            "project": "proj-multi",
            "run": "run-b",
            "actionKey": "act-b",
            "op": "approve",
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{tkt_b}");
    let tid_b = tkt_b["ticket"]["actionId"]
        .as_str()
        .expect("tid_b")
        .to_string();

    let (st, _, mismatch_send) = req_json(
        p,
        "POST",
        "/api/channels/connectors/slack/send",
        Some(json!({ "ticketId": tid_a, "connectorId": "slack-b" })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{mismatch_send}");
    assert_eq!(mismatch_send["error"]["code"], "ticket_connector_mismatch");
    assert_eq!(mock_a.count(), 0);
    assert_eq!(mock_b.count(), 0);

    let (st, _, del_a) = req_json(p, "DELETE", "/api/connectors/slack-a", None).await;
    assert_eq!(st, StatusCode::OK, "{del_a}");
    assert_eq!(del_a["ok"], true);

    let (st, _, send_a_after_del) = req_json(
        p,
        "POST",
        "/api/channels/connectors/slack/send",
        Some(json!({ "ticketId": tid_a })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{send_a_after_del}");
    assert_eq!(send_a_after_del["error"]["code"], "ticket_revoked");
    assert_eq!(mock_a.count(), 0);
    assert_eq!(mock_b.count(), 0);

    let (st, _, send_b_ok) = req_json(
        p,
        "POST",
        "/api/channels/connectors/slack/send",
        Some(json!({ "ticketId": tid_b })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{send_b_ok}");
    assert_eq!(send_b_ok["connectorId"], "slack-b");
    assert_eq!(mock_a.count(), 0);
    assert_eq!(mock_b.count(), 1);

    let now_s = (now_millis() / 1_000).to_string();
    let multi_wh_body = br#"{"event":"ping","id":"multi-evt-1"}"#.to_vec();
    let sig_a = format!(
        "sha256={}",
        hmac_sha256_lower_hex(
            b"whsec-slack-a-synthetic-001",
            format!("{now_s}.{}", String::from_utf8_lossy(&multi_wh_body)).as_bytes(),
        )
    );
    let sig_b = format!(
        "sha256={}",
        hmac_sha256_lower_hex(
            b"whsec-slack-b-synthetic-002",
            format!("{now_s}.{}", String::from_utf8_lossy(&multi_wh_body)).as_bytes(),
        )
    );
    let (st, _, wh_a_denied) = send_raw(
        p,
        "POST",
        "/api/webhooks/slack",
        Some(TOKEN),
        &[
            ("x-agentflow-timestamp", &now_s),
            ("x-agentflow-signature", &sig_a),
        ],
        Some(multi_wh_body.clone()),
    )
    .await;
    assert_eq!(st, StatusCode::UNAUTHORIZED, "{wh_a_denied}");
    let (st, _, wh_b_ok) = send_raw(
        p,
        "POST",
        "/api/webhooks/slack",
        Some(TOKEN),
        &[
            ("x-agentflow-timestamp", &now_s),
            ("x-agentflow-signature", &sig_b),
        ],
        Some(multi_wh_body),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{wh_b_ok}");
    assert_eq!(wh_b_ok["connectorId"], "slack-b");
    assert_eq!(wh_b_ok["accepted"], true);

    let slow_listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind slow upstream");
    let slow_addr = slow_listener.local_addr().expect("slow addr");
    let slow_hits = Arc::new(AtomicU64::new(0));
    let slow_hits_srv = Arc::clone(&slow_hits);
    let slow_completed = Arc::new(AtomicBool::new(false));
    let slow_completed_srv = Arc::clone(&slow_completed);
    let entered_notify = Arc::new(tokio::sync::Notify::new());
    let entered_srv = Arc::clone(&entered_notify);
    let (slow_stop_tx, mut slow_stop_rx) = tokio::sync::oneshot::channel::<()>();
    tokio::spawn(async move {
        loop {
            tokio::select! {
                _ = &mut slow_stop_rx => break,
                acc = slow_listener.accept() => {
                    let Ok((stream, _)) = acc else { break; };
                    let hits = Arc::clone(&slow_hits_srv);
                    let completed = Arc::clone(&slow_completed_srv);
                    let entered = Arc::clone(&entered_srv);
                    tokio::spawn(async move {
                        let io = TokioIo::new(stream);
                        let svc = hyper::service::service_fn(move |req: Request<hyper::body::Incoming>| {
                            let hits_in = Arc::clone(&hits);
                            let completed_in = Arc::clone(&completed);
                            let entered_in = Arc::clone(&entered);
                            async move {
                                let _ = req.into_body().collect().await;
                                hits_in.fetch_add(1, Ordering::SeqCst);
                                entered_in.notify_waiters();
                                tokio::time::sleep(std::time::Duration::from_millis(180)).await;
                                completed_in.store(true, Ordering::SeqCst);
                                Ok::<_, hyper::Error>(
                                    Response::builder()
                                        .status(StatusCode::OK)
                                        .header("content-type", "application/json")
                                        .body(Full::new(Bytes::from(
                                            json!({ "ok": true, "ts": "1700000099.000100" }).to_string(),
                                        )))
                                        .expect("slow resp"),
                                )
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
    h.server
        .set_connector_egress_override("slack-race.test:80", slow_addr);

    let (st, _, c_race) = req_json(
        p,
        "POST",
        "/api/connectors",
        Some(json!({
            "id": "slack-race",
            "kind": "slack",
            "label": "Slack Race",
            "transportMode": "webhook",
            "config": { "apiBaseUrl": "http://slack-race.test/api" },
            "secrets": { "botToken": "xoxb-slack-race-synthetic" },
            "persistenceMode": "memory_only",
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{c_race}");

    let (st, _, t_inflight) = req_json(
        p,
        "POST",
        "/api/channels/tickets",
        Some(json!({
            "recordId": pair_id,
            "provider": "slack",
            "connectorId": "slack-race",
            "channelId": "C_RACE",
            "project": "proj-multi",
            "run": "run-race-1",
            "actionKey": "act-race-1",
            "op": "approve",
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{t_inflight}");
    let tid_inflight = t_inflight["ticket"]["actionId"]
        .as_str()
        .expect("tid_inflight")
        .to_string();

    let (st, _, t_after_del) = req_json(
        p,
        "POST",
        "/api/channels/tickets",
        Some(json!({
            "recordId": pair_id,
            "provider": "slack",
            "connectorId": "slack-race",
            "channelId": "C_RACE",
            "project": "proj-multi",
            "run": "run-race-2",
            "actionKey": "act-race-2",
            "op": "approve",
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{t_after_del}");
    let tid_after_del = t_after_del["ticket"]["actionId"]
        .as_str()
        .expect("tid_after_del")
        .to_string();

    let tid_inflight_req = tid_inflight.clone();
    let inflight_handle = tokio::spawn(async move {
        req_json(
            p,
            "POST",
            "/api/channels/connectors/slack/send",
            Some(json!({ "ticketId": tid_inflight_req })),
        )
        .await
    });
    entered_notify.notified().await;

    let slow_hits_del = Arc::clone(&slow_hits);
    let slow_completed_del = Arc::clone(&slow_completed);
    let del_handle = tokio::spawn(async move {
        let res = req_json(p, "DELETE", "/api/connectors/slack-race", None).await;
        let hits_at_del_done = slow_hits_del.load(Ordering::SeqCst);
        let upstream_done_at_del = slow_completed_del.load(Ordering::SeqCst);
        (res, hits_at_del_done, upstream_done_at_del)
    });

    tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    let tid_after_req = tid_after_del.clone();
    let after_handle = tokio::spawn(async move {
        req_json(
            p,
            "POST",
            "/api/channels/connectors/slack/send",
            Some(json!({ "ticketId": tid_after_req })),
        )
        .await
    });

    let ((del_st, _, del_body), hits_at_del_done, upstream_done_at_del) =
        del_handle.await.expect("del join");
    let (inf_st, _, inf_body) = inflight_handle.await.expect("inflight join");
    let (aft_st, _, aft_body) = after_handle.await.expect("after join");
    let hits_final = slow_hits.load(Ordering::SeqCst);

    assert_eq!(inf_st, StatusCode::OK, "{inf_body}");
    assert_eq!(del_st, StatusCode::OK, "{del_body}");
    assert_eq!(del_body["ok"], true);
    assert!(
        upstream_done_at_del,
        "DELETE must serialize behind in-flight send lock and not return before upstream finishes"
    );
    assert!(
        matches!(aft_st, StatusCode::CONFLICT | StatusCode::NOT_FOUND),
        "post-disconnect send must be blocked: {aft_st} {aft_body}"
    );
    assert_eq!(hits_at_del_done, 1);
    assert_eq!(
        hits_final, hits_at_del_done,
        "zero new upstream side effects permitted after disconnect completes"
    );
    let _ = slow_stop_tx.send(());

    let (st, _, t_fin_fail) = req_json(
        p,
        "POST",
        "/api/channels/tickets",
        Some(json!({
            "recordId": pair_id,
            "provider": "slack",
            "connectorId": "slack-b",
            "channelId": "C_MULTI",
            "project": "proj-multi",
            "run": "run-fin-fail",
            "actionKey": "act-fin-fail",
            "op": "approve",
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{t_fin_fail}");
    let tid_fin_fail = t_fin_fail["ticket"]["actionId"]
        .as_str()
        .expect("tid_fin_fail")
        .to_string();

    h.db()
        .with_conn(|conn| {
            conn.execute_batch(
                "CREATE TRIGGER fail_ticket_finalize BEFORE UPDATE ON desk_flags \
                 WHEN NEW.key LIKE 'channel_ticket_delivery:%' \
                 BEGIN SELECT RAISE(ABORT, 'injected_finalize_failure'); END;",
            )?;
            Ok(())
        })
        .expect("install finalize fail trigger");

    let (st, _, fin_fail_resp) = req_json(
        p,
        "POST",
        "/api/channels/connectors/slack/send",
        Some(json!({ "ticketId": tid_fin_fail })),
    )
    .await;
    assert_eq!(st, StatusCode::INTERNAL_SERVER_ERROR, "{fin_fail_resp}");
    assert_eq!(fin_fail_resp["error"]["code"], "delivery_finalize_failed");
    assert_eq!(fin_fail_resp["reconcileRequired"], true);
    assert_eq!(fin_fail_resp["upstreamOutcome"], "succeeded");
    assert_eq!(fin_fail_resp["receipt"]["state"], "claimed");
    assert_eq!(fin_fail_resp["receipt"]["connectorId"], "slack-b");
    assert!(fin_fail_resp["receipt"]["claimedAt"].is_i64());
    let attempt_id = fin_fail_resp["deliveryAttemptId"]
        .as_str()
        .expect("deliveryAttemptId")
        .to_string();
    assert_eq!(fin_fail_resp["receipt"]["deliveryAttemptId"], attempt_id);
    assert_eq!(mock_b.count(), 2);

    h.db()
        .with_conn(|conn| {
            conn.execute_batch("DROP TRIGGER fail_ticket_finalize;")?;
            Ok(())
        })
        .expect("drop finalize fail trigger");

    let receipt = h
        .db()
        .get_channel_ticket_delivery_receipt(&tid_fin_fail)
        .expect("read receipt")
        .expect("receipt present");
    assert_eq!(receipt["state"], "claimed");
    assert_eq!(receipt["deliveryAttemptId"], attempt_id);
    assert_eq!(receipt["connectorId"], "slack-b");

    let (st, _, indet_retry) = req_json(
        p,
        "POST",
        "/api/channels/connectors/slack/send",
        Some(json!({ "ticketId": tid_fin_fail })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{indet_retry}");
    assert_eq!(
        indet_retry["error"]["code"],
        "ticket_delivery_indeterminate"
    );
    assert_eq!(indet_retry["reconcileRequired"], true);
    assert_eq!(indet_retry["receipt"]["state"], "claimed");
    assert_eq!(indet_retry["receipt"]["deliveryAttemptId"], attempt_id);
    assert_eq!(indet_retry["receipt"]["connectorId"], "slack-b");
    assert!(indet_retry["receipt"]["claimedAt"].is_i64());
    assert!(
        !indet_retry["error"]["message"]
            .as_str()
            .unwrap_or("")
            .contains("issue a new ticket"),
        "indeterminate message must not suggest issuing a new ticket: {indet_retry}"
    );
    assert_eq!(mock_b.count(), 2);

    mock_a.shutdown();
    mock_b.shutdown();
    h.shutdown().await;
}

#[tokio::test]
async fn c16_r3_estop_lock_race_failure_classification_unbound_policy_and_webhook_namespaces() {
    use tokio::io::AsyncWriteExt;

    let h = Harness::start("c16-r3-hardening").await;
    let p = h.port();

    let (st, _, pr) = req_json(
        p,
        "POST",
        "/api/channels/pairings/request",
        Some(json!({
            "provider": "slack",
            "senderId": "U_R3_OWNER",
            "displayName": "R3 Owner",
            "requestedScopes": ["board:read", "action:approve"],
            "allowedProjects": ["proj-r3"],
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{pr}");
    let (st, _, pc) = req_json(
        p,
        "POST",
        "/api/channels/pairings/confirm",
        Some(json!({
            "pairingId": pr["pairingId"],
            "confirmationCode": pr["confirmationCode"],
            "confirmedHuman": true,
            "isOwner": true,
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{pc}");
    let pair_id = pc["record"]["id"].as_str().expect("pair_id").to_string();

    let (st, _, unbound_tkt) = req_json(
        p,
        "POST",
        "/api/channels/tickets",
        Some(json!({
            "recordId": pair_id,
            "provider": "slack",
            "channelId": "C_R3",
            "project": "proj-r3",
            "run": "run-unbound",
            "actionKey": "act-unbound",
            "op": "approve",
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{unbound_tkt}");
    let unbound_tid = unbound_tkt["ticket"]["actionId"]
        .as_str()
        .expect("unbound_tid")
        .to_string();

    let mock_custom = MockUpstream::start().await;
    h.server
        .set_connector_egress_override("slack-custom-r3.test:80", mock_custom.addr);
    let (st, _, c_custom) = req_json(
        p,
        "POST",
        "/api/connectors",
        Some(json!({
            "id": "slack-custom-later",
            "kind": "slack",
            "label": "Slack Custom Later",
            "transportMode": "webhook",
            "config": { "apiBaseUrl": "http://slack-custom-r3.test/api" },
            "secrets": {
                "botToken": "xoxb-custom-r3-synthetic",
                "webhookSecret": "whsec-r3-custom-001",
            },
            "persistenceMode": "memory_only",
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{c_custom}");

    let (st, _, send_unbound_custom) = req_json(
        p,
        "POST",
        "/api/channels/connectors/slack/send",
        Some(json!({ "ticketId": unbound_tid })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{send_unbound_custom}");
    assert_eq!(
        send_unbound_custom["error"]["code"],
        "ticket_connector_unbound"
    );
    assert_eq!(mock_custom.count(), 0);

    let (st, _, send_unbound_explicit) = req_json(
        p,
        "POST",
        "/api/channels/connectors/slack/send",
        Some(json!({ "ticketId": unbound_tid, "connectorId": "slack-custom-later" })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{send_unbound_explicit}");
    assert_eq!(
        send_unbound_explicit["error"]["code"],
        "ticket_connector_unbound"
    );
    assert_eq!(mock_custom.count(), 0);

    let (st, _, del_custom) =
        req_json(p, "DELETE", "/api/connectors/slack-custom-later", None).await;
    assert_eq!(st, StatusCode::OK, "{del_custom}");
    assert_eq!(del_custom["ok"], true);

    let (st, _, disp_unbound_after_del) = req_json(
        p,
        "POST",
        "/api/bots/tickets/dispatch",
        Some(json!({ "kind": "ticket", "ticketId": unbound_tid })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{disp_unbound_after_del}");
    assert_eq!(disp_unbound_after_del["error"]["code"], "ticket_revoked");
    mock_custom.shutdown();

    let slow_listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind estop race listener");
    let slow_addr = slow_listener.local_addr().expect("slow addr");
    let estop_hits = Arc::new(AtomicU64::new(0));
    let estop_hits_srv = Arc::clone(&estop_hits);
    let entered = Arc::new(tokio::sync::Notify::new());
    let entered_srv = Arc::clone(&entered);
    let (stop_tx, mut stop_rx) = tokio::sync::oneshot::channel::<()>();
    tokio::spawn(async move {
        loop {
            tokio::select! {
                _ = &mut stop_rx => break,
                acc = slow_listener.accept() => {
                    let Ok((stream, _)) = acc else { break; };
                    let hits = Arc::clone(&estop_hits_srv);
                    let notify = Arc::clone(&entered_srv);
                    tokio::spawn(async move {
                        let io = TokioIo::new(stream);
                        let svc = hyper::service::service_fn(move |req: Request<hyper::body::Incoming>| {
                            let hits_in = Arc::clone(&hits);
                            let notify_in = Arc::clone(&notify);
                            async move {
                                let _ = req.into_body().collect().await;
                                hits_in.fetch_add(1, Ordering::SeqCst);
                                notify_in.notify_waiters();
                                tokio::time::sleep(std::time::Duration::from_millis(200)).await;
                                Ok::<_, hyper::Error>(
                                    Response::builder()
                                        .status(StatusCode::OK)
                                        .header("content-type", "application/json")
                                        .body(Full::new(Bytes::from(
                                            json!({ "ok": true, "ts": "1700000111.000100" }).to_string(),
                                        )))
                                        .expect("resp"),
                                )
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
    h.server
        .set_connector_egress_override("slack-estop-r3.test:80", slow_addr);

    let (st, _, c_estop) = req_json(
        p,
        "POST",
        "/api/connectors",
        Some(json!({
            "id": "slack-estop-r3",
            "kind": "slack",
            "label": "Slack E-Stop R3",
            "transportMode": "webhook",
            "config": { "apiBaseUrl": "http://slack-estop-r3.test/api" },
            "secrets": {
                "botToken": "xoxb-estop-r3-synthetic",
                "webhookSecret": "whsec-r3-ns-001",
            },
            "persistenceMode": "memory_only",
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{c_estop}");

    let mut estop_tids = Vec::new();
    for idx in 1..=2 {
        let (st, _, tkt) = req_json(
            p,
            "POST",
            "/api/channels/tickets",
            Some(json!({
                "recordId": pair_id,
                "provider": "slack",
                "connectorId": "slack-estop-r3",
                "channelId": "C_R3",
                "project": "proj-r3",
                "run": format!("run-estop-{idx}"),
                "actionKey": format!("act-estop-{idx}"),
                "op": "approve",
            })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED, "{tkt}");
        estop_tids.push(
            tkt["ticket"]["actionId"]
                .as_str()
                .expect("estop_tid")
                .to_string(),
        );
    }

    let tid_first = estop_tids[0].clone();
    let tid_queued = estop_tids[1].clone();
    let h_first = tokio::spawn(async move {
        req_json(
            p,
            "POST",
            "/api/channels/connectors/slack/send",
            Some(json!({ "ticketId": tid_first })),
        )
        .await
    });
    entered.notified().await;

    let tid_queued_req = tid_queued.clone();
    let h_queued = tokio::spawn(async move {
        req_json(
            p,
            "POST",
            "/api/channels/connectors/slack/send",
            Some(json!({ "ticketId": tid_queued_req })),
        )
        .await
    });
    tokio::time::sleep(std::time::Duration::from_millis(30)).await;

    let (st_estop, _, estop_on) = req_json(
        p,
        "POST",
        "/api/bots/estop",
        Some(json!({ "reason": "r3_lock_race_test" })),
    )
    .await;
    assert_eq!(st_estop, StatusCode::OK, "{estop_on}");

    let (st_first, _, body_first) = h_first.await.expect("first join");
    let (st_queued, _, body_queued) = h_queued.await.expect("queued join");
    assert_eq!(st_first, StatusCode::OK, "{body_first}");
    assert_eq!(st_queued, StatusCode::CONFLICT, "{body_queued}");
    assert_eq!(body_queued["error"]["code"], "estop_active");
    assert_eq!(
        estop_hits.load(Ordering::SeqCst),
        1,
        "queued send must not hit upstream once E-Stop activates while waiting for connector lock"
    );
    assert!(
        h.db()
            .get_channel_ticket_delivery_receipt(&tid_queued)
            .expect("queued receipt")
            .is_none()
    );
    let _ = stop_tx.send(());

    let (st_estop_off, _, _) = req_json(
        p,
        "POST",
        "/api/bots/estop",
        Some(json!({ "active": false })),
    )
    .await;
    assert_eq!(st_estop_off, StatusCode::OK);

    let oversize_listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind oversize listener");
    let oversize_addr = oversize_listener.local_addr().expect("oversize addr");
    let oversize_hits = Arc::new(AtomicU64::new(0));
    let oversize_hits_srv = Arc::clone(&oversize_hits);
    let (ov_stop_tx, mut ov_stop_rx) = tokio::sync::oneshot::channel::<()>();
    tokio::spawn(async move {
        loop {
            tokio::select! {
                _ = &mut ov_stop_rx => break,
                acc = oversize_listener.accept() => {
                    let Ok((mut stream, _)) = acc else { break; };
                    let hits = Arc::clone(&oversize_hits_srv);
                    tokio::spawn(async move {
                        let mut buf = [0u8; 4096];
                        let _ = tokio::io::AsyncReadExt::read(&mut stream, &mut buf).await;
                        hits.fetch_add(1, Ordering::SeqCst);
                        let _ = stream
                            .write_all(b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nConnection: close\r\n\r\n")
                            .await;
                        let chunk = vec![b'x'; 65_536];
                        for _ in 0..34 {
                            if stream.write_all(&chunk).await.is_err() {
                                break;
                            }
                        }
                        let _ = stream.shutdown().await;
                    });
                }
            }
        }
    });
    h.server
        .set_connector_egress_override("slack-oversize-r3.test:80", oversize_addr);

    let (st, _, c_ov) = req_json(
        p,
        "POST",
        "/api/connectors",
        Some(json!({
            "id": "slack-oversize-r3",
            "kind": "slack",
            "label": "Slack Oversize R3",
            "transportMode": "webhook",
            "config": { "apiBaseUrl": "http://slack-oversize-r3.test/api" },
            "secrets": { "botToken": "xoxb-ov-r3-synthetic" },
            "persistenceMode": "memory_only",
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{c_ov}");

    let (st, _, t_ov) = req_json(
        p,
        "POST",
        "/api/channels/tickets",
        Some(json!({
            "recordId": pair_id,
            "provider": "slack",
            "connectorId": "slack-oversize-r3",
            "channelId": "C_R3",
            "project": "proj-r3",
            "run": "run-ov",
            "actionKey": "act-ov",
            "op": "approve",
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{t_ov}");
    let tid_ov = t_ov["ticket"]["actionId"]
        .as_str()
        .expect("tid_ov")
        .to_string();

    let (st, _, ov_send) = req_json(
        p,
        "POST",
        "/api/channels/connectors/slack/send",
        Some(json!({ "ticketId": tid_ov })),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_GATEWAY, "{ov_send}");
    let ov_err_code = ov_send["error"]["code"]
        .as_str()
        .expect("ov_send error code")
        .to_string();
    assert!(
        matches!(
            ov_err_code.as_str(),
            "upstream_response_too_large" | "upstream_unreachable"
        ),
        "unexpected post-send error code: {ov_send}"
    );
    assert_eq!(ov_send["reconcileRequired"], true);
    assert_eq!(ov_send["deliveryState"], "indeterminate");
    assert_eq!(ov_send["receipt"]["state"], "indeterminate");
    assert_eq!(ov_send["receipt"]["errorCode"], ov_err_code);
    assert!(ov_send["receipt"]["claimedAt"].is_i64());
    assert_eq!(oversize_hits.load(Ordering::SeqCst), 1);

    let (st, _, ov_retry) = req_json(
        p,
        "POST",
        "/api/channels/connectors/slack/send",
        Some(json!({ "ticketId": tid_ov })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{ov_retry}");
    assert_eq!(ov_retry["error"]["code"], "ticket_delivery_indeterminate");
    assert_eq!(ov_retry["reconcileRequired"], true);
    assert_eq!(ov_retry["receipt"]["state"], "indeterminate");
    assert_eq!(ov_retry["receipt"]["errorCode"], ov_err_code);
    assert!(ov_retry["receipt"]["claimedAt"].is_i64());
    assert!(
        !ov_retry["error"]["message"]
            .as_str()
            .unwrap_or("")
            .contains("issue a new ticket")
    );
    assert_eq!(oversize_hits.load(Ordering::SeqCst), 1);
    let _ = ov_stop_tx.send(());

    let reject_listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind reject listener");
    let reject_addr = reject_listener.local_addr().expect("reject addr");
    let reject_hits = Arc::new(AtomicU64::new(0));
    let reject_hits_srv = Arc::clone(&reject_hits);
    let (rej_stop_tx, mut rej_stop_rx) = tokio::sync::oneshot::channel::<()>();
    tokio::spawn(async move {
        loop {
            tokio::select! {
                _ = &mut rej_stop_rx => break,
                acc = reject_listener.accept() => {
                    let Ok((stream, _)) = acc else { break; };
                    let hits = Arc::clone(&reject_hits_srv);
                    tokio::spawn(async move {
                        let io = TokioIo::new(stream);
                        let svc = hyper::service::service_fn(move |req: Request<hyper::body::Incoming>| {
                            let hits_in = Arc::clone(&hits);
                            async move {
                                let _ = req.into_body().collect().await;
                                let n = hits_in.fetch_add(1, Ordering::SeqCst);
                                if n == 0 {
                                    Ok::<_, hyper::Error>(
                                        Response::builder()
                                            .status(StatusCode::OK)
                                            .header("content-type", "application/json")
                                            .body(Full::new(Bytes::from(
                                                json!({ "ok": false, "error": "channel_not_found" })
                                                    .to_string(),
                                            )))
                                            .expect("app reject resp"),
                                    )
                                } else {
                                    Ok::<_, hyper::Error>(
                                        Response::builder()
                                            .status(StatusCode::SERVICE_UNAVAILABLE)
                                            .header("content-type", "application/json")
                                            .body(Full::new(Bytes::from(
                                                json!({ "ok": false, "error": "upstream_503" })
                                                    .to_string(),
                                            )))
                                            .expect("503 resp"),
                                    )
                                }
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
    h.server
        .set_connector_egress_override("slack-reject-r3.test:80", reject_addr);

    let (st, _, c_rej) = req_json(
        p,
        "POST",
        "/api/connectors",
        Some(json!({
            "id": "slack-reject-r3",
            "kind": "slack",
            "label": "Slack Reject R3",
            "transportMode": "webhook",
            "config": { "apiBaseUrl": "http://slack-reject-r3.test/api" },
            "secrets": { "botToken": "xoxb-rej-r3-synthetic" },
            "persistenceMode": "memory_only",
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{c_rej}");

    let (st, _, t_rej_4xx) = req_json(
        p,
        "POST",
        "/api/channels/tickets",
        Some(json!({
            "recordId": pair_id,
            "provider": "slack",
            "connectorId": "slack-reject-r3",
            "channelId": "C_R3",
            "project": "proj-r3",
            "run": "run-rej-app",
            "actionKey": "act-rej-app",
            "op": "approve",
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{t_rej_4xx}");
    let tid_rej_app = t_rej_4xx["ticket"]["actionId"]
        .as_str()
        .expect("tid_rej_app")
        .to_string();

    let (st, _, rej_app_send) = req_json(
        p,
        "POST",
        "/api/channels/connectors/slack/send",
        Some(json!({ "ticketId": tid_rej_app })),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_GATEWAY, "{rej_app_send}");
    assert_eq!(rej_app_send["error"]["code"], "delivery_failed");
    assert_eq!(reject_hits.load(Ordering::SeqCst), 1);

    let (st, _, rej_app_retry) = req_json(
        p,
        "POST",
        "/api/channels/connectors/slack/send",
        Some(json!({ "ticketId": tid_rej_app })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{rej_app_retry}");
    assert_eq!(rej_app_retry["error"]["code"], "ticket_delivery_failed");
    assert_eq!(rej_app_retry["reconcileRequired"], false);
    assert_eq!(rej_app_retry["receipt"]["state"], "failed");
    assert_eq!(reject_hits.load(Ordering::SeqCst), 1);

    let (st, _, t_rej_503) = req_json(
        p,
        "POST",
        "/api/channels/tickets",
        Some(json!({
            "recordId": pair_id,
            "provider": "slack",
            "connectorId": "slack-reject-r3",
            "channelId": "C_R3",
            "project": "proj-r3",
            "run": "run-rej-503",
            "actionKey": "act-rej-503",
            "op": "approve",
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{t_rej_503}");
    let tid_rej_503 = t_rej_503["ticket"]["actionId"]
        .as_str()
        .expect("tid_rej_503")
        .to_string();

    let (st, _, rej_503_send) = req_json(
        p,
        "POST",
        "/api/channels/connectors/slack/send",
        Some(json!({ "ticketId": tid_rej_503 })),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_GATEWAY, "{rej_503_send}");
    assert_eq!(rej_503_send["error"]["code"], "delivery_failed");
    assert_eq!(rej_503_send["reconcileRequired"], true);
    assert_eq!(rej_503_send["deliveryState"], "indeterminate");
    assert_eq!(rej_503_send["receipt"]["state"], "indeterminate");
    assert_eq!(reject_hits.load(Ordering::SeqCst), 2);

    let (st, _, rej_503_retry) = req_json(
        p,
        "POST",
        "/api/channels/connectors/slack/send",
        Some(json!({ "ticketId": tid_rej_503 })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{rej_503_retry}");
    assert_eq!(
        rej_503_retry["error"]["code"],
        "ticket_delivery_indeterminate"
    );
    assert_eq!(rej_503_retry["reconcileRequired"], true);
    assert_eq!(rej_503_retry["receipt"]["state"], "indeterminate");
    assert_eq!(reject_hits.load(Ordering::SeqCst), 2);
    let _ = rej_stop_tx.send(());

    let (st, _, c_bad_hdr) = req_json(
        p,
        "POST",
        "/api/connectors",
        Some(json!({
            "id": "slack-badhdr-r3",
            "kind": "slack",
            "label": "Slack Bad Header R3",
            "transportMode": "webhook",
            "config": { "apiBaseUrl": "http://slack-estop-r3.test/api" },
            "secrets": { "botToken": "xoxb-bad\r\ninject" },
            "persistenceMode": "memory_only",
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{c_bad_hdr}");

    let (st, _, t_bad_hdr) = req_json(
        p,
        "POST",
        "/api/channels/tickets",
        Some(json!({
            "recordId": pair_id,
            "provider": "slack",
            "connectorId": "slack-badhdr-r3",
            "channelId": "C_R3",
            "project": "proj-r3",
            "run": "run-badhdr",
            "actionKey": "act-badhdr",
            "op": "approve",
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{t_bad_hdr}");
    let tid_bad_hdr = t_bad_hdr["ticket"]["actionId"]
        .as_str()
        .expect("tid_bad_hdr")
        .to_string();

    let (st, _, bad_hdr_send) = req_json(
        p,
        "POST",
        "/api/channels/connectors/slack/send",
        Some(json!({ "ticketId": tid_bad_hdr })),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{bad_hdr_send}");
    assert_eq!(bad_hdr_send["error"]["code"], "invalid_header_value");

    let (st, _, bad_hdr_retry) = req_json(
        p,
        "POST",
        "/api/channels/connectors/slack/send",
        Some(json!({ "ticketId": tid_bad_hdr })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{bad_hdr_retry}");
    assert_eq!(bad_hdr_retry["error"]["code"], "ticket_delivery_failed");
    assert_eq!(bad_hdr_retry["reconcileRequired"], false);
    assert_eq!(bad_hdr_retry["receipt"]["state"], "failed");
    assert_eq!(
        bad_hdr_retry["receipt"]["errorCode"],
        "invalid_header_value"
    );
    assert!(bad_hdr_retry["receipt"]["claimedAt"].is_i64());

    let wh_secret = "whsec-r3-ns-001";
    let now_s = now_millis() / 1_000;
    let open_body = br#"{"id":"ent-9","action":"opened"}"#.to_vec();
    let close_body = br#"{"id":"ent-9","action":"closed"}"#.to_vec();
    let ts_a = now_s.to_string();
    let ts_b = (now_s + 1).to_string();
    let sig_open = format!(
        "sha256={}",
        hmac_sha256_lower_hex(
            wh_secret.as_bytes(),
            format!("{ts_a}.{}", String::from_utf8_lossy(&open_body)).as_bytes(),
        )
    );
    let sig_close = format!(
        "sha256={}",
        hmac_sha256_lower_hex(
            wh_secret.as_bytes(),
            format!("{ts_b}.{}", String::from_utf8_lossy(&close_body)).as_bytes(),
        )
    );
    let (st, _, wh_open) = send_raw(
        p,
        "POST",
        "/api/webhooks/slack",
        Some(TOKEN),
        &[
            ("x-agentflow-timestamp", &ts_a),
            ("x-agentflow-signature", &sig_open),
            ("x-agentflow-delivery-id", "deliv-open-9"),
        ],
        Some(open_body),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{wh_open}");
    assert_eq!(wh_open["accepted"], true);
    assert_eq!(wh_open["duplicate"], false);

    let (st, _, wh_close) = send_raw(
        p,
        "POST",
        "/api/webhooks/slack",
        Some(TOKEN),
        &[
            ("x-agentflow-timestamp", &ts_b),
            ("x-agentflow-signature", &sig_close),
            ("x-agentflow-delivery-id", "deliv-close-9"),
        ],
        Some(close_body),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{wh_close}");
    assert_eq!(wh_close["accepted"], true);
    assert_eq!(wh_close["duplicate"], false);

    let ns_payloads = [
        br#"{"id":77}"#.to_vec(),
        br#"{"id":"77"}"#.to_vec(),
        br#"{"event_id":"77"}"#.to_vec(),
        br#"{"update_id":77}"#.to_vec(),
    ];
    for (idx, payload) in ns_payloads.into_iter().enumerate() {
        let ts_i = (now_s + 2 + idx as i64).to_string();
        let sig_i = format!(
            "sha256={}",
            hmac_sha256_lower_hex(
                wh_secret.as_bytes(),
                format!("{ts_i}.{}", String::from_utf8_lossy(&payload)).as_bytes(),
            )
        );
        let (st, _, first_ns) = send_raw(
            p,
            "POST",
            "/api/webhooks/slack",
            Some(TOKEN),
            &[
                ("x-agentflow-timestamp", &ts_i),
                ("x-agentflow-signature", &sig_i),
            ],
            Some(payload.clone()),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{first_ns}");
        assert_eq!(first_ns["accepted"], true, "payload idx={idx} {first_ns}");

        let (st, _, dup_ns) = send_raw(
            p,
            "POST",
            "/api/webhooks/slack",
            Some(TOKEN),
            &[
                ("x-agentflow-timestamp", &ts_i),
                ("x-agentflow-signature", &sig_i),
            ],
            Some(payload),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{dup_ns}");
        assert_eq!(dup_ns["duplicate"], true, "replay idx={idx} {dup_ns}");
    }

    h.shutdown().await;
}

#[tokio::test]
async fn channels_connectors_messenger_adapter_contract_e2e() {
    let data_root = temp_data_dir("channels-connectors-contract");
    let h = Harness::start_with_dir(data_root.clone(), true).await;
    let p = h.port();

    let (st, _, initial) = req_json(p, "GET", "/api/channels/connectors", None).await;
    assert_eq!(st, StatusCode::OK, "{initial}");
    let initial_list = initial["connectors"].as_array().expect("connectors array");
    assert_eq!(initial_list.len(), 4, "{initial}");
    let expected_defaults = [
        ("telegram", "polling"),
        ("slack", "socket"),
        ("discord", "socket"),
        ("whatsapp", "webhook"),
    ];
    for (entry, (provider, mode)) in initial_list.iter().zip(expected_defaults) {
        assert_eq!(entry["provider"], provider, "{entry}");
        assert!(entry["connectorId"].is_null(), "{entry}");
        assert_eq!(entry["configured"], false, "{entry}");
        assert_eq!(entry["enabled"], false, "{entry}");
        assert_eq!(entry["hasCredentials"], false, "{entry}");
        assert_eq!(entry["signatureVerified"], false, "{entry}");
        assert_eq!(entry["pollingActive"], false, "{entry}");
        assert_eq!(entry["mode"], mode, "{entry}");
        assert_eq!(
            entry["webhookPath"],
            format!("/api/channels/connectors/{provider}/webhook"),
            "{entry}"
        );
        assert_eq!(entry["signatureHeader"], "x-agentflow-signature", "{entry}");
        assert!(
            entry["signatureAlgorithm"]
                .as_str()
                .is_some_and(|s| !s.is_empty()),
            "{entry}"
        );
    }

    let (st, _, put_tg) = req_json(
        p,
        "PUT",
        "/api/channels/connectors/telegram",
        Some(json!({
            "botToken": "123456789:synthetic-e2e-telegram-token",
            "mode": "polling",
            "webhookSecretToken": "whsec_telegram_e2e_secret_0001",
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{put_tg}");
    assert_eq!(put_tg["connector"]["provider"], "telegram");
    assert_eq!(put_tg["connector"]["configured"], true);
    assert_eq!(put_tg["connector"]["enabled"], true);
    assert_eq!(put_tg["connector"]["hasCredentials"], true);
    assert_eq!(put_tg["connector"]["mode"], "polling");
    assert!(
        put_tg["connector"]["credentialFingerprint"]
            .as_str()
            .is_some_and(|s| !s.is_empty()),
        "{put_tg}"
    );
    let raw_put_tg = put_tg.to_string();
    assert!(!raw_put_tg.contains("synthetic-e2e-telegram-token"));
    assert!(!raw_put_tg.contains("whsec_telegram_e2e_secret_0001"));

    let (st, _, after_tg) = req_json(p, "GET", "/api/channels/connectors", None).await;
    assert_eq!(st, StatusCode::OK, "{after_tg}");
    let after_tg_list = after_tg["connectors"].as_array().expect("connectors array");
    assert_eq!(after_tg_list.len(), 4);
    assert_eq!(after_tg_list[0]["provider"], "telegram");
    assert_eq!(after_tg_list[0]["configured"], true);
    assert_eq!(after_tg_list[0]["enabled"], true);
    assert_eq!(after_tg_list[0]["hasCredentials"], true);
    assert_eq!(after_tg_list[0]["signatureVerified"], false);
    assert_eq!(after_tg_list[0]["pollingActive"], false);
    for other in &after_tg_list[1..] {
        assert_eq!(other["configured"], false, "{other}");
        assert_eq!(other["enabled"], false, "{other}");
    }

    let (st, _, bad_kind) = req_json(
        p,
        "PUT",
        "/api/channels/connectors/telegram",
        Some(json!({ "kind": "gmail", "botToken": "123:bad-kind" })),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{bad_kind}");
    assert_eq!(bad_kind["error"]["code"], "connector_provider_mismatch");

    let (st, _, bad_id) = req_json(
        p,
        "PUT",
        "/api/channels/connectors/telegram",
        Some(json!({ "id": "slack", "kind": "slack", "botToken": "123:bad-id" })),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{bad_id}");
    assert_eq!(bad_id["error"]["code"], "connector_provider_mismatch");

    let (st, _, blank_secret) = req_json(
        p,
        "PUT",
        "/api/channels/connectors/telegram",
        Some(json!({ "botToken": "   ", "mode": "polling" })),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{blank_secret}");
    assert_eq!(blank_secret["error"]["code"], "empty_secrets");

    let (st, _, non_str_secret) = req_json(
        p,
        "PUT",
        "/api/channels/connectors/telegram",
        Some(json!({ "botToken": 42 })),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{non_str_secret}");
    assert_eq!(non_str_secret["error"]["code"], "empty_secrets");

    let (st, _, paused_tg) = req_json(
        p,
        "PUT",
        "/api/channels/connectors/telegram",
        Some(json!({ "state": "paused" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{paused_tg}");
    assert_eq!(paused_tg["connector"]["provider"], "telegram");
    assert_eq!(paused_tg["connector"]["configured"], true);
    assert_eq!(paused_tg["connector"]["enabled"], false);
    assert_eq!(paused_tg["connector"]["hasCredentials"], true);

    let (st, _, resumed_tg) = req_json(
        p,
        "PUT",
        "/api/channels/connectors/telegram",
        Some(json!({
            "botToken": "123456789:synthetic-resumed-telegram-token",
            "mode": "polling",
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{resumed_tg}");
    assert_eq!(resumed_tg["connector"]["provider"], "telegram");
    assert_eq!(resumed_tg["connector"]["configured"], true);
    assert_eq!(resumed_tg["connector"]["enabled"], true);
    assert_eq!(resumed_tg["connector"]["state"], "disconnected");

    let (st, _, gmail_created) = req_json(
        p,
        "POST",
        "/api/connectors",
        Some(json!({
            "id": "gmail-ops",
            "kind": "gmail",
            "label": "Gmail Ops",
            "transportMode": "oauth_polling",
            "secrets": { "accessToken": "ya29-synthetic-gmail" },
            "persistenceMode": "memory_only",
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{gmail_created}");

    let slack_team_secret = "whsec-slack-team-ops-synthetic-001";
    let (st, _, slack_custom) = req_json(
        p,
        "POST",
        "/api/connectors",
        Some(json!({
            "id": "slack-team-ops",
            "kind": "slack",
            "label": "Slack Team Ops",
            "transportMode": "webhook",
            "secrets": {
                "botToken": "xoxb-synthetic-team",
                "webhookSecret": slack_team_secret,
            },
            "persistenceMode": "memory_only",
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{slack_custom}");

    let (st, _, with_unified) = req_json(p, "GET", "/api/channels/connectors", None).await;
    assert_eq!(st, StatusCode::OK, "{with_unified}");
    let with_unified_list = with_unified["connectors"]
        .as_array()
        .expect("connectors array");
    assert_eq!(with_unified_list.len(), 4, "{with_unified}");
    assert_eq!(with_unified_list[1]["provider"], "slack");
    assert_eq!(with_unified_list[1]["id"], "slack-team-ops");
    assert_eq!(with_unified_list[1]["connectorId"], "slack-team-ops");
    assert_eq!(with_unified_list[1]["configured"], true);
    assert_eq!(with_unified_list[1]["enabled"], true);
    assert_eq!(with_unified_list[1]["mode"], "webhook");
    assert!(
        with_unified_list
            .iter()
            .all(|entry| entry["provider"] != "gmail"),
        "{with_unified}"
    );

    let wh_now_s = (now_millis() / 1_000).to_string();
    let team_wh_body = br#"{"event":"ping","id":"team-ops-evt-1"}"#.to_vec();
    let team_sig = format!(
        "sha256={}",
        hmac_sha256_lower_hex(
            slack_team_secret.as_bytes(),
            format!("{wh_now_s}.{}", String::from_utf8_lossy(&team_wh_body)).as_bytes(),
        )
    );
    let (st, _, team_wh_ok) = send_raw(
        p,
        "POST",
        "/api/webhooks/slack",
        Some(TOKEN),
        &[
            ("x-agentflow-timestamp", &wh_now_s),
            ("x-agentflow-signature", &team_sig),
        ],
        Some(team_wh_body),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{team_wh_ok}");
    assert_eq!(team_wh_ok["connectorId"], "slack-team-ops");

    let (st, _, stale_del_custom) = req_json(
        p,
        "DELETE",
        "/api/channels/connectors/slack?connectorId=slack-wrong",
        None,
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{stale_del_custom}");
    assert_eq!(
        stale_del_custom["error"]["code"],
        "connector_target_mismatch"
    );

    let (st, _, del_slack_custom) = req_json(
        p,
        "DELETE",
        "/api/channels/connectors/slack?connectorId=slack-team-ops",
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{del_slack_custom}");
    assert_eq!(del_slack_custom["ok"], true);
    assert_eq!(del_slack_custom["connector"]["provider"], "slack");
    assert!(del_slack_custom["connector"]["connectorId"].is_null());
    assert_eq!(del_slack_custom["connector"]["configured"], false);
    assert_eq!(del_slack_custom["connector"]["enabled"], false);
    assert_eq!(del_slack_custom["connector"]["hasCredentials"], false);

    let (st, _, after_del_slack) = req_json(p, "GET", "/api/channels/connectors", None).await;
    assert_eq!(st, StatusCode::OK, "{after_del_slack}");
    assert_eq!(after_del_slack["connectors"][1]["provider"], "slack");
    assert!(after_del_slack["connectors"][1]["connectorId"].is_null());
    assert_eq!(after_del_slack["connectors"][1]["configured"], false);
    assert_eq!(after_del_slack["connectors"][1]["hasCredentials"], false);

    let post_del_body = br#"{"event":"ping","id":"team-ops-evt-after-del"}"#.to_vec();
    let post_del_sig = format!(
        "sha256={}",
        hmac_sha256_lower_hex(
            slack_team_secret.as_bytes(),
            format!("{wh_now_s}.{}", String::from_utf8_lossy(&post_del_body)).as_bytes(),
        )
    );
    let (st, _, team_wh_denied) = send_raw(
        p,
        "POST",
        "/api/webhooks/slack",
        Some(TOKEN),
        &[
            ("x-agentflow-timestamp", &wh_now_s),
            ("x-agentflow-signature", &post_del_sig),
        ],
        Some(post_del_body),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{team_wh_denied}");
    assert_eq!(team_wh_denied["error"]["code"], "webhook_not_configured");

    let (st, _, sibling_bot) = req_json(
        p,
        "POST",
        "/api/bots",
        Some(json!({
            "name": "Sibling Guard Bot",
            "domain": "inbox",
            "role": "ops",
            "provider": "claude",
            "model": "sonnet",
            "systemPrompt": "Guard sibling bindings",
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{sibling_bot}");
    let sibling_bot_id = sibling_bot["bot"]["botId"]
        .as_str()
        .or_else(|| sibling_bot["botId"].as_str())
        .expect("sibling_bot_id")
        .to_string();

    let slack_primary_secret = "whsec-slack-primary-old-001";
    let (st, _, slack_primary) = req_json(
        p,
        "POST",
        "/api/connectors",
        Some(json!({
            "id": "slack-primary",
            "kind": "slack",
            "label": "Slack Primary",
            "transportMode": "webhook",
            "secrets": {
                "botToken": "xoxb-primary-old",
                "webhookSecret": slack_primary_secret,
            },
            "persistenceMode": "memory_only",
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{slack_primary}");

    let slack_sibling_secret = "whsec-slack-sibling-keep-003";
    let (st, _, slack_sibling) = req_json(
        p,
        "POST",
        "/api/connectors",
        Some(json!({
            "id": "slack-sibling",
            "kind": "slack",
            "label": "Slack Sibling",
            "transportMode": "webhook",
            "secrets": {
                "botToken": "xoxb-sibling-keep",
                "webhookSecret": slack_sibling_secret,
            },
            "persistenceMode": "memory_only",
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{slack_sibling}");

    for cid in ["slack-primary", "slack-sibling"] {
        let (st, _, bind) = req_json(
            p,
            "PUT",
            &format!("/api/connectors/bots/{sibling_bot_id}/bindings/{cid}"),
            Some(json!({
                "mode": "send_with_approval",
                "allowedChannels": ["C_SIBLING"],
            })),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{bind}");
    }

    let (st, _, req_primary_appr) = req_json(
        p,
        "POST",
        "/api/connectors/slack-primary/send-request",
        Some(json!({
            "botId": sibling_bot_id,
            "runId": "run-primary-guard",
            "preview": {
                "connectorId": "slack-primary",
                "kind": "slack",
                "accountLabel": "Slack Primary",
                "recipientsOrTarget": ["C_SIBLING"],
                "bodyPreview": "Primary pending approval",
            },
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{req_primary_appr}");
    let primary_appr_id = req_primary_appr["approvalId"]
        .as_str()
        .expect("primary_appr_id")
        .to_string();

    let (st, _, req_sibling_appr) = req_json(
        p,
        "POST",
        "/api/connectors/slack-sibling/send-request",
        Some(json!({
            "botId": sibling_bot_id,
            "runId": "run-sibling-guard",
            "preview": {
                "connectorId": "slack-sibling",
                "kind": "slack",
                "accountLabel": "Slack Sibling",
                "recipientsOrTarget": ["C_SIBLING"],
                "bodyPreview": "Sibling pending approval",
            },
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{req_sibling_appr}");
    let sibling_appr_id = req_sibling_appr["approvalId"]
        .as_str()
        .expect("sibling_appr_id")
        .to_string();

    let (st, _, two_slack_view) = req_json(p, "GET", "/api/channels/connectors", None).await;
    assert_eq!(st, StatusCode::OK, "{two_slack_view}");
    let selected_slack_id = two_slack_view["connectors"][1]["connectorId"]
        .as_str()
        .expect("selected slack connectorId")
        .to_string();
    assert!(
        selected_slack_id == "slack-primary" || selected_slack_id == "slack-sibling",
        "{two_slack_view}"
    );
    let kept_sibling_id = if selected_slack_id == "slack-primary" {
        "slack-sibling"
    } else {
        "slack-primary"
    };
    let (selected_old_secret, kept_sibling_secret, selected_appr_id, kept_appr_id) =
        if selected_slack_id == "slack-primary" {
            (
                slack_primary_secret,
                slack_sibling_secret,
                primary_appr_id.as_str(),
                sibling_appr_id.as_str(),
            )
        } else {
            (
                slack_sibling_secret,
                slack_primary_secret,
                sibling_appr_id.as_str(),
                primary_appr_id.as_str(),
            )
        };

    let (st, _, stale_put_sibling) = req_json(
        p,
        "PUT",
        "/api/channels/connectors/slack",
        Some(json!({
            "connectorId": kept_sibling_id,
            "botToken": "xoxb-wrong-target",
            "mode": "webhook",
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{stale_put_sibling}");
    assert_eq!(
        stale_put_sibling["error"]["code"],
        "connector_target_mismatch"
    );

    let (st, _, stale_put_null) = req_json(
        p,
        "PUT",
        "/api/channels/connectors/slack",
        Some(json!({
            "connectorId": Value::Null,
            "botToken": "xoxb-null-target",
            "mode": "webhook",
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{stale_put_null}");
    assert_eq!(stale_put_null["error"]["code"], "connector_target_mismatch");

    let (st, _, cross_put_gmail) = req_json(
        p,
        "PUT",
        "/api/channels/connectors/slack",
        Some(json!({
            "connectorId": "gmail-ops",
            "botToken": "xoxb-cross-provider",
            "mode": "webhook",
        })),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{cross_put_gmail}");
    assert_eq!(
        cross_put_gmail["error"]["code"],
        "connector_provider_mismatch"
    );

    let slack_new_secret = "whsec-slack-reconfigured-002";
    let (st, _, slack_reconf) = req_json(
        p,
        "PUT",
        "/api/channels/connectors/slack",
        Some(json!({
            "connectorId": selected_slack_id,
            "botToken": "xoxb-reconfigured-new",
            "mode": "webhook",
            "signingSecret": slack_new_secret,
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{slack_reconf}");
    assert_eq!(slack_reconf["connector"]["provider"], "slack");
    assert_eq!(slack_reconf["connector"]["id"], selected_slack_id);
    assert_eq!(slack_reconf["connector"]["connectorId"], selected_slack_id);
    assert_eq!(slack_reconf["connector"]["configured"], true);
    assert_eq!(slack_reconf["connector"]["enabled"], true);

    let reconf_body = br#"{"event":"ping","id":"slack-reconf-check-1"}"#.to_vec();
    let old_sig = format!(
        "sha256={}",
        hmac_sha256_lower_hex(
            selected_old_secret.as_bytes(),
            format!("{wh_now_s}.{}", String::from_utf8_lossy(&reconf_body)).as_bytes(),
        )
    );
    let new_sig = format!(
        "sha256={}",
        hmac_sha256_lower_hex(
            slack_new_secret.as_bytes(),
            format!("{wh_now_s}.{}", String::from_utf8_lossy(&reconf_body)).as_bytes(),
        )
    );
    let sibling_sig = format!(
        "sha256={}",
        hmac_sha256_lower_hex(
            kept_sibling_secret.as_bytes(),
            format!("{wh_now_s}.{}", String::from_utf8_lossy(&reconf_body)).as_bytes(),
        )
    );
    let (st, _, old_sig_resp) = send_raw(
        p,
        "POST",
        "/api/webhooks/slack",
        Some(TOKEN),
        &[
            ("x-agentflow-timestamp", &wh_now_s),
            ("x-agentflow-signature", &old_sig),
        ],
        Some(reconf_body.clone()),
    )
    .await;
    assert_eq!(st, StatusCode::UNAUTHORIZED, "{old_sig_resp}");

    let (st, _, new_sig_resp) = send_raw(
        p,
        "POST",
        "/api/webhooks/slack",
        Some(TOKEN),
        &[
            ("x-agentflow-timestamp", &wh_now_s),
            ("x-agentflow-signature", &new_sig),
        ],
        Some(reconf_body.clone()),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{new_sig_resp}");
    assert_eq!(new_sig_resp["connectorId"], selected_slack_id);

    let sibling_body_after_put = br#"{"event":"ping","id":"slack-sibling-after-put"}"#.to_vec();
    let sibling_sig_after_put = format!(
        "sha256={}",
        hmac_sha256_lower_hex(
            kept_sibling_secret.as_bytes(),
            format!(
                "{wh_now_s}.{}",
                String::from_utf8_lossy(&sibling_body_after_put)
            )
            .as_bytes(),
        )
    );
    let (st, _, sib_wh_after_put) = send_raw(
        p,
        "POST",
        "/api/webhooks/slack",
        Some(TOKEN),
        &[
            ("x-agentflow-timestamp", &wh_now_s),
            ("x-agentflow-signature", &sibling_sig_after_put),
        ],
        Some(sibling_body_after_put),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{sib_wh_after_put}");
    assert_eq!(sib_wh_after_put["connectorId"], kept_sibling_id);

    let (st, _, stale_del_sibling) = req_json(
        p,
        "DELETE",
        &format!("/api/channels/connectors/slack?connectorId={kept_sibling_id}"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{stale_del_sibling}");
    assert_eq!(
        stale_del_sibling["error"]["code"],
        "connector_target_mismatch"
    );

    let (st, _, del_selected_slack) = req_json(
        p,
        "DELETE",
        &format!("/api/channels/connectors/slack?connectorId={selected_slack_id}"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{del_selected_slack}");
    assert_eq!(del_selected_slack["ok"], true);
    assert_eq!(del_selected_slack["connector"]["provider"], "slack");
    assert_eq!(
        del_selected_slack["connector"]["connectorId"],
        kept_sibling_id
    );
    assert_eq!(del_selected_slack["connector"]["configured"], true);
    assert_eq!(del_selected_slack["connector"]["hasCredentials"], true);

    let (st, _, stale_del_again) = req_json(
        p,
        "DELETE",
        &format!("/api/channels/connectors/slack?connectorId={selected_slack_id}"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{stale_del_again}");
    assert_eq!(
        stale_del_again["error"]["code"],
        "connector_target_mismatch"
    );

    let after_del_selected_body = br#"{"event":"ping","id":"slack-after-del-selected"}"#.to_vec();
    let deleted_sig = format!(
        "sha256={}",
        hmac_sha256_lower_hex(
            slack_new_secret.as_bytes(),
            format!(
                "{wh_now_s}.{}",
                String::from_utf8_lossy(&after_del_selected_body)
            )
            .as_bytes(),
        )
    );
    let kept_sig = format!(
        "sha256={}",
        hmac_sha256_lower_hex(
            kept_sibling_secret.as_bytes(),
            format!(
                "{wh_now_s}.{}",
                String::from_utf8_lossy(&after_del_selected_body)
            )
            .as_bytes(),
        )
    );
    let (st, _, del_wh_denied) = send_raw(
        p,
        "POST",
        "/api/webhooks/slack",
        Some(TOKEN),
        &[
            ("x-agentflow-timestamp", &wh_now_s),
            ("x-agentflow-signature", &deleted_sig),
        ],
        Some(after_del_selected_body.clone()),
    )
    .await;
    assert_eq!(st, StatusCode::UNAUTHORIZED, "{del_wh_denied}");

    let (st, _, kept_wh_ok) = send_raw(
        p,
        "POST",
        "/api/webhooks/slack",
        Some(TOKEN),
        &[
            ("x-agentflow-timestamp", &wh_now_s),
            ("x-agentflow-signature", &kept_sig),
        ],
        Some(after_del_selected_body),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{kept_wh_ok}");
    assert_eq!(kept_wh_ok["connectorId"], kept_sibling_id);

    let (st, _, unified_after_del) = req_json(p, "GET", "/api/connectors", None).await;
    assert_eq!(st, StatusCode::OK, "{unified_after_del}");
    let kept_row = unified_after_del["connectors"]
        .as_array()
        .expect("unified connectors")
        .iter()
        .find(|c| c["id"] == kept_sibling_id)
        .expect("sibling connector must remain after deleting selected connector");
    assert_eq!(kept_row["hasCredentials"], true);
    assert_eq!(kept_row["boundBotCount"], 1);
    assert!(
        unified_after_del["connectors"]
            .as_array()
            .expect("unified connectors")
            .iter()
            .all(|c| c["id"] != selected_slack_id),
        "{unified_after_del}"
    );

    let db_check = h.db();
    let (selected_appr_status, kept_appr_status, kept_binding_count): (String, String, i64) =
        db_check
            .with_conn(|conn| {
                let s1: String = conn.query_row(
                    "SELECT status FROM outbound_send_approvals WHERE approval_id = ?1",
                    [selected_appr_id],
                    |r| r.get(0),
                )?;
                let s2: String = conn.query_row(
                    "SELECT status FROM outbound_send_approvals WHERE approval_id = ?1",
                    [kept_appr_id],
                    |r| r.get(0),
                )?;
                let b_cnt: i64 = conn.query_row(
                    "SELECT COUNT(*) FROM bot_channel_bindings WHERE connector_id = ?1",
                    [kept_sibling_id],
                    |r| r.get(0),
                )?;
                Ok((s1, s2, b_cnt))
            })
            .expect("query sibling invariants");
    assert_eq!(selected_appr_status, "void");
    assert_eq!(kept_appr_status, "pending");
    assert_eq!(kept_binding_count, 1);

    let (st, _, del_kept_slack) = req_json(
        p,
        "DELETE",
        &format!("/api/channels/connectors/slack?connectorId={kept_sibling_id}"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{del_kept_slack}");
    assert_eq!(del_kept_slack["ok"], true);
    assert!(del_kept_slack["connector"]["connectorId"].is_null());
    assert_eq!(del_kept_slack["connector"]["configured"], false);
    assert_eq!(del_kept_slack["connector"]["hasCredentials"], false);

    let (st, _, stale_del_empty) = req_json(
        p,
        "DELETE",
        &format!("/api/channels/connectors/slack?connectorId={kept_sibling_id}"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{stale_del_empty}");
    assert_eq!(
        stale_del_empty["error"]["code"],
        "connector_target_mismatch"
    );

    let (st, _, sibling_wh_gone) = send_raw(
        p,
        "POST",
        "/api/webhooks/slack",
        Some(TOKEN),
        &[
            ("x-agentflow-timestamp", &wh_now_s),
            ("x-agentflow-signature", &sibling_sig),
        ],
        Some(reconf_body),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{sibling_wh_gone}");
    assert_eq!(sibling_wh_gone["error"]["code"], "webhook_not_configured");

    let (st, _, ro_pair) = req_json(
        p,
        "POST",
        "/api/network/mobile-pair",
        Some(json!({ "scope": "mobile:readonly", "allowLoopback": true })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{ro_pair}");
    let ro_code = ro_pair["code"].as_str().expect("mobile pair code");
    let (st, _, ro_ex) = send_raw(
        p,
        "POST",
        "/api/auth/pair/exchange",
        None,
        &[("content-type", "application/json")],
        Some(
            serde_json::to_vec(&json!({
                "code": ro_code,
                "deviceName": "Readonly Mobile",
                "host": format!("127.0.0.1:{p}"),
            }))
            .expect("json"),
        ),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{ro_ex}");
    let ro_tok = ro_ex["sessionToken"]
        .as_str()
        .expect("readonly session token");
    assert_eq!(ro_ex["scope"], "mobile:readonly");

    let (st, _, ro_get) = send_raw(
        p,
        "GET",
        "/api/channels/connectors",
        Some(ro_tok),
        &[],
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{ro_get}");
    assert_eq!(ro_get["connectors"].as_array().map(Vec::len), Some(4));

    let (st, _, ro_put) = send_raw(
        p,
        "PUT",
        "/api/channels/connectors/telegram",
        Some(ro_tok),
        &[("content-type", "application/json")],
        Some(serde_json::to_vec(&json!({ "botToken": "123:ro-blocked" })).expect("json")),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{ro_put}");

    let (st, _, ro_del) = send_raw(
        p,
        "DELETE",
        "/api/channels/connectors/telegram",
        Some(ro_tok),
        &[],
        None,
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{ro_del}");

    let (st, _, del_tg) = req_json(p, "DELETE", "/api/channels/connectors/telegram", None).await;
    assert_eq!(st, StatusCode::OK, "{del_tg}");
    assert_eq!(del_tg["ok"], true);
    assert_eq!(del_tg["connector"]["provider"], "telegram");
    assert_eq!(del_tg["connector"]["configured"], false);
    assert_eq!(del_tg["connector"]["enabled"], false);
    assert_eq!(del_tg["connector"]["hasCredentials"], false);

    h.shutdown().await;

    let h2 = Harness::start_with_dir(data_root, false).await;
    let p2 = h2.port();
    let (st, _, after_restart) = req_json(p2, "GET", "/api/channels/connectors", None).await;
    assert_eq!(st, StatusCode::OK, "{after_restart}");
    let restart_list = after_restart["connectors"]
        .as_array()
        .expect("connectors array");
    assert_eq!(restart_list.len(), 4);
    for entry in restart_list {
        assert_eq!(entry["configured"], false, "{entry}");
        assert_eq!(entry["enabled"], false, "{entry}");
        assert_eq!(entry["hasCredentials"], false, "{entry}");
    }

    h2.shutdown().await;
}

type WebhookWakeEntry = (String, i64, i64, String);

struct RecordingWebhookRunner {
    woken: Arc<std::sync::Mutex<Vec<WebhookWakeEntry>>>,
}

impl af_desk_server::workflow_runtime::WebhookWakeRunner for RecordingWebhookRunner {
    fn execute_wake<'a>(
        &'a self,
        job: &'a af_desk_db::WebhookBotWakeJobRecord,
    ) -> af_desk_server::workflow_runtime::webhook_wake::WebhookWakeFuture<'a> {
        let woken = Arc::clone(&self.woken);
        let entry = (
            job.bot_id.clone(),
            job.taint_level,
            job.authority_ceiling,
            job.delivery_key.clone(),
        );
        Box::pin(async move {
            woken.lock().unwrap_or_else(|p| p.into_inner()).push(entry);
            Ok(())
        })
    }
}

fn sign_wh_headers(secret: &str, body: &[u8]) -> (String, String) {
    let ts = (af_desk_db::write::now_millis() / 1_000).to_string();
    let mut signed = Vec::with_capacity(ts.len() + 1 + body.len());
    signed.extend_from_slice(ts.as_bytes());
    signed.push(b'.');
    signed.extend_from_slice(body);
    let sig = format!(
        "sha256={}",
        af_desk_server::routes_batch3::channels_ops::hmac_sha256_lower_hex(
            secret.as_bytes(),
            &signed,
        )
    );
    (ts, sig)
}

#[tokio::test]
async fn webhook_verified_delivery_wakes_only_bound_bot() {
    let data_root = temp_data_dir("wh-wake-bound");
    let h = Harness::start_with_dir(data_root, true).await;
    let p = h.port();
    let woken = Arc::new(std::sync::Mutex::new(Vec::new()));
    h.server
        .set_test_webhook_wake_runner(Some(Arc::new(RecordingWebhookRunner {
            woken: Arc::clone(&woken),
        })));
    let secret = "whsec-bound-synthetic-012345";
    let (st, _, conn) = req_json(
        p,
        "PUT",
        "/api/channels/connectors/slack",
        Some(json!({
            "label": "Slack Bound",
            "transportMode": "webhook",
            "secrets": { "webhookSecret": secret },
            "persistenceMode": "memory_only",
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{conn}");
    let db = h.db();
    let now = af_desk_db::write::now_millis();
    db.with_conn(|conn| {
        for bid in ["bot-bound", "bot-other"] {
            conn.execute(
                "INSERT INTO bots (bot_id, slug, display_name, kind, role, soul_sha256, state, policy_epoch, created_at, updated_at) \
                 VALUES (?1, ?1, ?1, 'specialist', 'assistant', ?2, 'active', 1, ?3, ?3)",
                af_desk_db::rusqlite::params![
                    bid,
                    af_desk_db::write::sha256_lower_hex(bid.as_bytes()),
                    now
                ],
            )?;
        }
        conn.execute(
            "INSERT INTO bot_channel_bindings (bot_id, connector_id, mode, owner_only_chat, allowlist_json, created_at, updated_at) \
             VALUES ('bot-bound', 'slack', 'owner_chat', 0, '{}', ?1, ?1)",
            [now],
        )?;
        Ok(())
    })
    .expect("seed bots and binding");

    let body = serde_json::to_vec(&json!({
        "event_id": "evt-bound-1",
        "botId": "bot-other",
        "senderId": "U_EXT",
        "text": "Ping",
    }))
    .expect("json");
    let (ts, sig) = sign_wh_headers(secret, &body);
    let (st, _, resp) = send_raw(
        p,
        "POST",
        "/api/webhooks/slack",
        Some(TOKEN),
        &[
            ("x-agentflow-timestamp", &ts),
            ("x-agentflow-signature", &sig),
            ("content-type", "application/json"),
        ],
        Some(body),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{resp}");
    assert_eq!(resp["accepted"], true);
    assert_eq!(resp["wokenBots"], json!(["bot-bound"]));
    h.server.notify_webhook_wake_worker();

    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while std::time::Instant::now() < deadline {
        if !woken.lock().unwrap_or_else(|p| p.into_inner()).is_empty() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(40)).await;
    }
    let captured = woken.lock().unwrap_or_else(|p| p.into_inner()).clone();
    assert_eq!(captured.len(), 1);
    assert_eq!(captured[0].0, "bot-bound");
    assert_eq!(captured[0].1, 1);
    assert!(captured[0].2 <= 1);
    h.shutdown().await;
}

#[tokio::test]
async fn webhook_replay_rate_estop_and_taint() {
    let data_root = temp_data_dir("wh-replay-rate-estop");
    let h = Harness::start_with_dir(data_root, true).await;
    let p = h.port();
    let woken = Arc::new(std::sync::Mutex::new(Vec::new()));
    h.server
        .set_test_webhook_wake_runner(Some(Arc::new(RecordingWebhookRunner {
            woken: Arc::clone(&woken),
        })));
    let secret = "whsec-rate-synthetic-012345";
    let (st, _, conn) = req_json(
        p,
        "PUT",
        "/api/channels/connectors/slack",
        Some(json!({
            "label": "Slack Rate",
            "transportMode": "webhook",
            "secrets": { "webhookSecret": secret },
            "persistenceMode": "memory_only",
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{conn}");
    let db = h.db();
    let now = af_desk_db::write::now_millis();
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO bots (bot_id, slug, display_name, kind, role, soul_sha256, state, policy_epoch, created_at, updated_at) \
             VALUES ('bot-rate', 'bot-rate', 'Bot Rate', 'specialist', 'assistant', ?1, 'active', 1, ?2, ?2)",
            af_desk_db::rusqlite::params![af_desk_db::write::sha256_lower_hex(b"bot-rate"), now],
        )?;
        conn.execute(
            "INSERT INTO bot_channel_bindings (bot_id, connector_id, mode, owner_only_chat, allowlist_json, created_at, updated_at) \
             VALUES ('bot-rate', 'slack', 'owner_chat', 1, '{\"senders\":[\"U_OWNER\"]}', ?1, ?1)",
            [now],
        )?;
        Ok(())
    })
    .expect("seed");

    let denied_body =
        serde_json::to_vec(&json!({ "event_id": "evt-deny", "senderId": "U_STRANGER" }))
            .expect("json");
    let (ts, sig) = sign_wh_headers(secret, &denied_body);
    let (st, _, deny_resp) = send_raw(
        p,
        "POST",
        "/api/webhooks/slack",
        Some(TOKEN),
        &[
            ("x-agentflow-timestamp", &ts),
            ("x-agentflow-signature", &sig),
        ],
        Some(denied_body),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{deny_resp}");
    assert_eq!(deny_resp["error"]["code"], "webhook_sender_forbidden");

    let first_body =
        serde_json::to_vec(&json!({ "event_id": "evt-r-0", "senderId": "U_OWNER" })).expect("json");
    let (ts, sig) = sign_wh_headers(secret, &first_body);
    let (st, _, ok1) = send_raw(
        p,
        "POST",
        "/api/webhooks/slack",
        Some(TOKEN),
        &[
            ("x-agentflow-timestamp", &ts),
            ("x-agentflow-signature", &sig),
        ],
        Some(first_body.clone()),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{ok1}");
    assert_eq!(ok1["accepted"], true);
    let (st, _, dup1) = send_raw(
        p,
        "POST",
        "/api/webhooks/slack",
        Some(TOKEN),
        &[
            ("x-agentflow-timestamp", &ts),
            ("x-agentflow-signature", &sig),
        ],
        Some(first_body),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{dup1}");
    assert_eq!(dup1["duplicate"], true);

    for i in 1..10 {
        let body =
            serde_json::to_vec(&json!({ "event_id": format!("evt-r-{i}"), "senderId": "U_OWNER" }))
                .expect("json");
        let (ts, sig) = sign_wh_headers(secret, &body);
        let (st, _, r) = send_raw(
            p,
            "POST",
            "/api/webhooks/slack",
            Some(TOKEN),
            &[
                ("x-agentflow-timestamp", &ts),
                ("x-agentflow-signature", &sig),
            ],
            Some(body),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{i}: {r}");
    }
    let over_body = serde_json::to_vec(&json!({ "event_id": "evt-r-over", "senderId": "U_OWNER" }))
        .expect("json");
    let (ts, sig) = sign_wh_headers(secret, &over_body);
    let (st, hdrs, over_resp) = send_raw(
        p,
        "POST",
        "/api/webhooks/slack",
        Some(TOKEN),
        &[
            ("x-agentflow-timestamp", &ts),
            ("x-agentflow-signature", &sig),
        ],
        Some(over_body),
    )
    .await;
    assert_eq!(st, StatusCode::TOO_MANY_REQUESTS, "{over_resp}");
    assert_eq!(over_resp["error"]["code"], "webhook_rate_limited");
    assert!(
        hdrs.contains_key("retry-after"),
        "expected Retry-After header: {hdrs:?}"
    );

    let bad_json = b"not-json".to_vec();
    let (ts, sig) = sign_wh_headers(secret, &bad_json);
    let (st, _, bad_resp) = send_raw(
        p,
        "POST",
        "/api/webhooks/slack",
        Some(TOKEN),
        &[
            ("x-agentflow-timestamp", &ts),
            ("x-agentflow-signature", &sig),
        ],
        Some(bad_json),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{bad_resp}");
    assert_eq!(bad_resp["error"]["code"], "invalid_webhook_payload");

    let resigned_body =
        serde_json::to_vec(&json!({ "event_id": "evt-r-0", "senderId": "U_OWNER" })).expect("json");
    let ts_resigned = ((af_desk_db::write::now_millis() / 1_000) + 1).to_string();
    let mut signed_resigned = Vec::with_capacity(ts_resigned.len() + 1 + resigned_body.len());
    signed_resigned.extend_from_slice(ts_resigned.as_bytes());
    signed_resigned.push(b'.');
    signed_resigned.extend_from_slice(&resigned_body);
    let sig_resigned = format!(
        "sha256={}",
        af_desk_server::routes_batch3::channels_ops::hmac_sha256_lower_hex(
            secret.as_bytes(),
            &signed_resigned
        )
    );
    let (st, _, dup_after_cap) = send_raw(
        p,
        "POST",
        "/api/webhooks/slack",
        Some(TOKEN),
        &[
            ("x-agentflow-timestamp", &ts_resigned),
            ("x-agentflow-signature", &sig_resigned),
        ],
        Some(resigned_body),
    )
    .await;
    assert_eq!(
        st,
        StatusCode::OK,
        "re-signed replay must return 200 duplicate even at rate limit: {dup_after_cap}"
    );
    assert_eq!(dup_after_cap["duplicate"], true);

    h.shutdown().await;

    let h_estop = Harness::start_with_dir(temp_data_dir("wh-estop-fresh"), true).await;
    let pe = h_estop.port();
    let sec_e = "whsec-estop-fresh-012345";
    let (st, _, _) = req_json(
        pe,
        "PUT",
        "/api/channels/connectors/slack",
        Some(json!({
            "label": "Slack Estop",
            "transportMode": "webhook",
            "secrets": { "webhookSecret": sec_e },
            "persistenceMode": "memory_only",
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let db_e = h_estop.db();
    let now_e = af_desk_db::write::now_millis();
    db_e.with_conn(|conn| {
        conn.execute(
            "INSERT INTO bots (bot_id, slug, display_name, kind, role, soul_sha256, state, policy_epoch, created_at, updated_at) \
             VALUES ('bot-estop-e', 'bot-estop-e', 'Bot Estop', 'specialist', 'assistant', ?1, 'active', 1, ?2, ?2)",
            af_desk_db::rusqlite::params![af_desk_db::write::sha256_lower_hex(b"bot-estop-e"), now_e],
        )?;
        conn.execute(
            "INSERT INTO bot_channel_bindings (bot_id, connector_id, mode, owner_only_chat, allowlist_json, created_at, updated_at) \
             VALUES ('bot-estop-e', 'slack', 'owner_chat', 0, '{}', ?1, ?1)",
            [now_e],
        )?;
        Ok(())
    })
    .expect("seed estop bot");
    let (st, _, _estop) = req_json(
        pe,
        "POST",
        "/api/bots/estop",
        Some(json!({ "active": true })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let estop_body = serde_json::to_vec(&json!({ "event_id": "evt-estop", "senderId": "U_OWNER" }))
        .expect("json");
    let (ts, sig) = sign_wh_headers(sec_e, &estop_body);
    let (st, _, estop_resp) = send_raw(
        pe,
        "POST",
        "/api/webhooks/slack",
        Some(TOKEN),
        &[
            ("x-agentflow-timestamp", &ts),
            ("x-agentflow-signature", &sig),
        ],
        Some(estop_body),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{estop_resp}");
    assert_eq!(estop_resp["error"]["code"], "estop_active");
    h_estop.shutdown().await;
}

#[tokio::test]
async fn webhook_crash_after_commit_recovers_once() {
    let data_root = temp_data_dir("wh-crash-recover");
    let h = Harness::start_with_dir(data_root.clone(), true).await;
    let db = Arc::new(h.db());
    let now = af_desk_db::write::now_millis();
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO external_connectors \
             (id, kind, label, transport_mode, state, vault_ref, config_json_nonsecret, cursor_json, allowlist_json, created_at, updated_at) \
             VALUES ('slack', 'slack', 'Slack Recover', 'webhook', 'connected', 'vault:connector.slack.rec', '{}', '{}', '{}', ?1, ?1)",
            [now],
        )?;
        conn.execute(
            "INSERT INTO bots (bot_id, slug, display_name, kind, role, soul_sha256, state, policy_epoch, created_at, updated_at) \
             VALUES ('bot-rec', 'bot-rec', 'Bot Rec', 'specialist', 'assistant', ?1, 'active', 1, ?2, ?2)",
            af_desk_db::rusqlite::params![af_desk_db::write::sha256_lower_hex(b"bot-rec"), now],
        )?;
        conn.execute(
            "INSERT INTO bot_channel_bindings (bot_id, connector_id, mode, owner_only_chat, allowlist_json, created_at, updated_at) \
             VALUES ('bot-rec', 'slack', 'owner_chat', 0, '{}', ?1, ?1)",
            [now],
        )?;
        Ok(())
    })
    .expect("seed connector and bot");
    use af_desk_db::WebhookBotWakeStore;
    let _ = db
        .record_signed_webhook_delivery_and_enqueue_wake(af_desk_db::WebhookDeliveryWakeInput {
            delivery: af_desk_db::channel_tickets::RecordSignedWebhookDeliveryInput {
                provider: "slack",
                connector_id: "slack",
                envelope_digest: &af_desk_db::write::sha256_lower_hex(b"env-rec"),
                body_digest: &af_desk_db::write::sha256_lower_hex(b"{}"),
                explicit_delivery_id: Some("dlv-rec-1"),
                body_event_id: None,
                ttl_ms: 660_000,
            },
            bot_id: "bot-rec",
            payload_json: "{\"text\":\"survive\"}",
            taint_level: 1,
            authority_ceiling: 1,
            now_ms: now,
        })
        .expect("enqueue pending wake");
    let db_path = h.data_dir.join("agentflow.db");
    h.shutdown().await;

    let woken = Arc::new(std::sync::Mutex::new(Vec::new()));
    let db_rec = Arc::new(
        af_desk_db::DeskDb::open(&db_path, Some(&af_desk_db::test_support::migrations_dir()))
            .expect("reopen db after crash"),
    );
    let _ = db_rec.with_conn(|conn| {
        conn.execute(
            "UPDATE webhook_bot_wake_jobs SET status = 'claimed', lease_owner = 'crashed-proc', error_code = NULL, claimed_at = ?1, completed_at = NULL WHERE bot_id = 'bot-rec'",
            [now],
        )?;
        Ok(())
    });
    let rt_rec = Arc::new(af_desk_server::event_hub::Batch4State::default());
    let worker = af_desk_server::workflow_runtime::WebhookWakeWorker::new(
        Arc::clone(&db_rec),
        Arc::clone(&rt_rec),
        Arc::new(RecordingWebhookRunner {
            woken: Arc::clone(&woken),
        }),
        "rec-worker",
    );
    let recovered = worker
        .recover_stale_wakes(
            af_desk_db::write::now_millis(),
            10,
            af_desk_db::write::now_millis(),
        )
        .await
        .expect("recover claimed wake");
    assert_eq!(recovered.len(), 1);
    assert_eq!(recovered[0].status, "failed");
    assert_eq!(
        recovered[0].error_code.as_deref(),
        Some("webhook_wake_recovered_stale")
    );
    let completed_again = worker
        .drain_pending(10, af_desk_db::write::now_millis())
        .await
        .expect("drain2");
    assert_eq!(completed_again, 0);
    assert_eq!(woken.lock().unwrap_or_else(|p| p.into_inner()).len(), 0);
    drop(db_rec);

    let h2 = Harness::start_with_dir(data_root, true).await;
    tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    let db2 = h2.db();
    let status: String = db2
        .with_conn(|conn| {
            conn.query_row(
                "SELECT status FROM webhook_bot_wake_jobs WHERE bot_id = 'bot-rec' LIMIT 1",
                [],
                |r| r.get(0),
            )
            .map_err(af_desk_db::migrate::DbError::from)
        })
        .expect("status");
    assert_eq!(status, "failed");
    assert_eq!(woken.lock().unwrap_or_else(|p| p.into_inner()).len(), 0);
    h2.shutdown().await;
}

#[tokio::test]
async fn webhook_real_runner_isolates_conversation_from_owner_default() {
    let data_root = temp_data_dir("wh-real-iso");
    let h = Harness::start_with_dir(data_root.clone(), true).await;
    let db = Arc::new(h.db());
    let now = af_desk_db::write::now_millis();
    let bot = db
        .create_bot(&json!({
            "displayName": "Bot Wh Iso",
            "role": "assistant",
            "agentHarness": "claude",
        }))
        .expect("create bot");
    let bot_id = bot["botId"].as_str().expect("botId").to_string();
    let fake_cli = h.data_dir.join("fake-claude-wh");
    fs::write(
        &fake_cli,
        "#!/bin/sh\nprintf '{\"type\":\"result\",\"subtype\":\"success\",\"result\":\"ack\"}\\n'\nexit 0\n",
    )
    .expect("write fake cli");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut perms = fs::metadata(&fake_cli).expect("meta").permissions();
        perms.set_mode(0o755);
        fs::set_permissions(&fake_cli, perms).expect("chmod");
    }
    let b3 = Arc::new(af_desk_server::routes_batch3::Batch3State::default());
    *b3.env.test_provider_bin.lock().expect("lock") = Some(fake_cli);
    let b4 = Arc::new(af_desk_server::event_hub::Batch4State::default());
    let runner = af_desk_server::workflow_runtime::RealBotWebhookWakeRunner::new(
        af_desk_server::bot_chat_runner::BotChatRuntime {
            db: Arc::clone(&db),
            state: Arc::clone(&b3.bot),
            realtime: b4,
            data_dir: h.data_dir.clone(),
        },
    );
    let job = af_desk_db::WebhookBotWakeJobRecord {
        delivery_key: format!("slack:slack:{bot_id}:dlv-iso-1"),
        connector_id: "slack".to_string(),
        bot_id: bot_id.clone(),
        payload_json: "{\"text\":\"WH_ISOLATION_MARKER_PAYLOAD\"}".to_string(),
        taint_level: 1,
        authority_ceiling: 1,
        status: "claimed".to_string(),
        lease_owner: Some("w-iso".to_string()),
        error_code: None,
        created_at: now,
        claimed_at: Some(now),
        completed_at: None,
    };
    use af_desk_server::workflow_runtime::WebhookWakeRunner;
    runner
        .execute_wake(&job)
        .await
        .expect("real webhook wake ok");
    let isolated_conv = format!("webhook-slack-{bot_id}");
    let owner_hits: i64 = db
        .with_conn(|conn| {
            conn.query_row(
                "SELECT COUNT(*) FROM bot_chat_messages WHERE bot_id = ?1 AND conversation_id != ?2 AND content LIKE '%WH_ISOLATION_MARKER_PAYLOAD%'",
                af_desk_db::rusqlite::params![bot_id, isolated_conv],
                |r| r.get(0),
            )
            .map_err(af_desk_db::migrate::DbError::from)
        })
        .expect("query owner conv");
    assert_eq!(owner_hits, 0);
    h.shutdown().await;
}

#[tokio::test]
async fn webhook_in_flight_job_survives_periodic_recovery() {
    let data_root = temp_data_dir("wh-inflight-keep");
    let db = Arc::new(
        DeskDb::open(&data_root.join("agentflow.db"), Some(&migrations_dir())).expect("open db"),
    );
    let now = af_desk_db::write::now_millis();
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO external_connectors \
             (id, kind, label, transport_mode, state, vault_ref, config_json_nonsecret, cursor_json, allowlist_json, created_at, updated_at) \
             VALUES ('slack', 'slack', 'Slack Inflight', 'webhook', 'connected', 'vault:connector.slack.if', '{}', '{}', '{}', ?1, ?1)",
            [now],
        )?;
        conn.execute(
            "INSERT INTO bots (bot_id, slug, display_name, kind, role, soul_sha256, state, policy_epoch, created_at, updated_at) \
             VALUES ('bot-if', 'bot-if', 'Bot If', 'specialist', 'assistant', ?1, 'active', 1, ?2, ?2)",
            af_desk_db::rusqlite::params![af_desk_db::write::sha256_lower_hex(b"bot-if"), now],
        )?;
        conn.execute(
            "INSERT INTO bot_channel_bindings (bot_id, connector_id, mode, owner_only_chat, allowlist_json, created_at, updated_at) \
             VALUES ('bot-if', 'slack', 'owner_chat', 0, '{}', ?1, ?1)",
            [now],
        )?;
        Ok(())
    })
    .expect("seed");
    let key = "slack:slack:bot-if:dlv-if-1";
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO webhook_bot_wake_jobs \
             (delivery_key, connector_id, bot_id, payload_json, taint_level, authority_ceiling, status, lease_owner, error_code, created_at, claimed_at, completed_at) \
             VALUES (?1, 'slack', 'bot-if', '{}', 1, 1, 'claimed', 'worker-live', NULL, ?2, ?2, NULL)",
            af_desk_db::rusqlite::params![key, now - 180_000],
        )?;
        Ok(())
    })
    .expect("insert claimed job");
    let rt = Arc::new(af_desk_server::event_hub::Batch4State::default());
    let worker = af_desk_server::workflow_runtime::WebhookWakeWorker::new(
        Arc::clone(&db),
        Arc::clone(&rt),
        Arc::new(RecordingWebhookRunner {
            woken: Arc::new(std::sync::Mutex::new(Vec::new())),
        }),
        "worker-live",
    );
    worker.mark_in_flight_for_test(key);
    let recovered = worker
        .recover_stale_wakes(now - 120_000, 10, now)
        .await
        .expect("recover check");
    assert!(
        recovered.is_empty(),
        "in-flight job must not be killed by periodic recovery"
    );
    let status: String = db
        .with_conn(|conn| {
            conn.query_row(
                "SELECT status FROM webhook_bot_wake_jobs WHERE delivery_key = ?1",
                [key],
                |r| r.get(0),
            )
            .map_err(af_desk_db::migrate::DbError::from)
        })
        .expect("status");
    assert_eq!(status, "claimed");
    drop(db);
    let _ = fs::remove_dir_all(&data_root);
}

type PollHook = Box<dyn Fn() -> StatusCode + Send>;

struct FakeMessenger {
    addr: SocketAddr,
    clock_ahead_secs: Arc<AtomicI64>,
    on_poll: Arc<Mutex<Option<PollHook>>>,
    updates: Arc<Mutex<Vec<Value>>>,
    offsets: Arc<Mutex<Vec<i64>>>,
    sent: Arc<Mutex<Vec<Value>>>,
    task: tokio::task::JoinHandle<()>,
}

fn http_date(clock_ahead_secs: &AtomicI64) -> String {
    (chrono::Utc::now() + chrono::Duration::seconds(clock_ahead_secs.load(Ordering::Relaxed)))
        .format("%a, %d %b %Y %H:%M:%S GMT")
        .to_string()
}

fn telegram_text(update_id: i64, sender: i64, message_id: i64, text: &str, date: i64) -> Value {
    json!({
        "update_id": update_id,
        "message": {
            "message_id": message_id,
            "from": { "id": sender, "is_bot": false, "username": format!("user{sender}") },
            "chat": { "id": sender, "type": "private" },
            "date": date,
            "text": text,
        }
    })
}

impl FakeMessenger {
    async fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind fake messenger");
        let addr = listener.local_addr().expect("fake messenger addr");
        let updates: Arc<Mutex<Vec<Value>>> = Arc::default();
        let offsets: Arc<Mutex<Vec<i64>>> = Arc::default();
        let sent: Arc<Mutex<Vec<Value>>> = Arc::default();
        let on_poll: Arc<Mutex<Option<PollHook>>> = Arc::default();
        let clock_ahead_secs: Arc<AtomicI64> = Arc::default();
        let seen = (
            Arc::clone(&updates),
            Arc::clone(&offsets),
            Arc::clone(&sent),
            Arc::clone(&on_poll),
            Arc::clone(&clock_ahead_secs),
        );
        let task = tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                let seen = seen.clone();
                tokio::spawn(async move {
                    let svc =
                        hyper::service::service_fn(move |req: Request<hyper::body::Incoming>| {
                            let (updates, offsets, sent, on_poll, clock_ahead_secs) = seen.clone();
                            async move {
                                let path = req.uri().path().to_string();
                                let query = req.uri().query().unwrap_or("").to_string();
                                let number = |name: &str| {
                                    query
                                        .split('&')
                                        .find_map(|pair| pair.strip_prefix(name))
                                        .and_then(|raw| raw.parse::<i64>().ok())
                                };
                                let offset = number("offset=").unwrap_or(0);
                                let limit = usize::try_from(number("limit=").unwrap_or(100))
                                    .expect("limit");
                                let body = req
                                    .into_body()
                                    .collect()
                                    .await
                                    .map(|c| c.to_bytes())
                                    .unwrap_or_default();
                                let mut status = StatusCode::OK;
                                let reply = if path.ends_with("/getUpdates") {
                                    offsets.lock().expect("offsets").push(offset);
                                    if let Some(hook) = on_poll.lock().expect("hook").as_ref() {
                                        status = hook();
                                    }
                                    let mut queue = updates.lock().expect("updates");
                                    if status.is_success() {
                                        if offset < 0 {
                                            let keep = usize::try_from(-offset).expect("offset");
                                            let forget = queue.len().saturating_sub(keep);
                                            queue.drain(..forget);
                                        } else {
                                            queue.retain(|u| {
                                                u["update_id"].as_i64().unwrap_or(0) >= offset
                                            });
                                        }
                                    }
                                    let pending: Vec<Value> =
                                        queue.iter().take(limit).cloned().collect();
                                    json!({ "ok": true, "result": pending })
                                } else {
                                    if path.ends_with("/sendMessage") {
                                        sent.lock().expect("sent").push(
                                            serde_json::from_slice(&body).expect("send body"),
                                        );
                                    }
                                    json!({ "ok": true, "result": { "message_id": 900 } })
                                };
                                Ok::<_, hyper::Error>(
                                    Response::builder()
                                        .status(status)
                                        .header("content-type", "application/json")
                                        .header("date", http_date(&clock_ahead_secs))
                                        .body(Full::new(Bytes::from(reply.to_string())))
                                        .expect("fake messenger response"),
                                )
                            }
                        });
                    let _ = hyper::server::conn::http1::Builder::new()
                        .serve_connection(TokioIo::new(stream), svc)
                        .await;
                });
            }
        });
        Self {
            addr,
            clock_ahead_secs,
            on_poll,
            updates,
            offsets,
            sent,
            task,
        }
    }

    fn push_text(&self, update_id: i64, sender: i64, message_id: i64, text: &str) {
        self.push_text_at(update_id, sender, message_id, text, now_millis() / 1_000);
    }

    fn push_text_at(&self, update_id: i64, sender: i64, message_id: i64, text: &str, date: i64) {
        let update = telegram_text(update_id, sender, message_id, text, date);
        self.updates.lock().expect("updates").push(update);
    }

    fn sent(&self) -> Vec<Value> {
        self.sent.lock().expect("sent").clone()
    }

    fn last_offset(&self) -> i64 {
        *self
            .offsets
            .lock()
            .expect("offsets")
            .last()
            .expect("polled")
    }
}

impl Drop for FakeMessenger {
    fn drop(&mut self) {
        self.task.abort();
    }
}

const CHANNEL_OWNER: i64 = 7001;
const CHANNEL_GUEST: i64 = 7002;

async fn put_telegram_connector(h: &Harness, messenger: &FakeMessenger) {
    put_telegram_token(h, messenger, "synthetic-telegram-token").await;
}

async fn put_telegram_token(h: &Harness, messenger: &FakeMessenger, token: &str) {
    let config = json!({
        "apiBaseUrl": "http://connector.test.example",
        "autoReceive": false,
    });
    put_telegram_config(h, messenger, token, config).await;
}

async fn put_telegram_config(h: &Harness, messenger: &FakeMessenger, token: &str, config: Value) {
    h.server
        .set_connector_egress_override("connector.test.example:80", messenger.addr);
    let (st, _, conn) = req_json(
        h.port(),
        "POST",
        "/api/connectors",
        Some(json!({
            "id": "telegram",
            "kind": "telegram",
            "label": "Telegram Fake",
            "transportMode": "polling",
            "config": config,
            "secrets": { "botToken": token },
            "persistenceMode": "memory_only",
        })),
    )
    .await;
    assert!(st.is_success(), "{conn}");
}

async fn pair_telegram_sender(
    port: u16,
    sender: i64,
    is_owner: bool,
    scopes: Value,
    projects: Value,
) -> String {
    let mut request = json!({
        "provider": "telegram",
        "senderId": sender.to_string(),
        "displayName": format!("Sender {sender}"),
        "requestedScopes": scopes,
    });
    if !projects.is_null() {
        request["allowedProjects"] = projects;
    }
    let (st, _, pending) = req_json(
        port,
        "POST",
        "/api/channels/pairings/request",
        Some(request),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{pending}");
    let (st, _, confirmed) = req_json(
        port,
        "POST",
        "/api/channels/pairings/confirm",
        Some(json!({
            "pairingId": pending["pairingId"],
            "confirmationCode": pending["confirmationCode"],
            "confirmedHuman": true,
            "isOwner": is_owner,
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{confirmed}");
    assert_eq!(confirmed["record"]["isOwner"], is_owner, "{confirmed}");
    confirmed["record"]["id"]
        .as_str()
        .expect("pairing id")
        .to_string()
}

async fn create_channel_bot(port: u16, bot_id: &str, provider: &str) {
    let mut body = json!({
        "botId": bot_id,
        "slug": bot_id,
        "displayName": bot_id,
        "role": "assistant",
        "agentHarness": provider,
    });
    if provider == "agy" {
        body["model"] = json!("gemini-4-neon");
    }
    let (st, _, bot) = req_json(port, "POST", "/api/bots", Some(body)).await;
    assert_eq!(st, StatusCode::CREATED, "{bot}");
}

async fn bind_channel_bot(port: u16, bot_id: &str, owner_only: bool) {
    bind_channel_bot_with(port, bot_id, owner_only, json!({})).await;
}

async fn bind_channel_bot_with(port: u16, bot_id: &str, owner_only: bool, allowlist: Value) {
    let (st, _, bound) = req_json(
        port,
        "PUT",
        &format!("/api/connectors/bots/{bot_id}/bindings/telegram"),
        Some(json!({
            "mode": "send_with_approval",
            "ownerOnlyChat": owner_only,
            "allowlist": allowlist,
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{bound}");
}

struct ChannelFixture {
    h: Harness,
    messenger: FakeMessenger,
    woken: Arc<Mutex<Vec<WebhookWakeEntry>>>,
}

impl ChannelFixture {
    async fn start(label: &str) -> Self {
        let h = Harness::start_with_dir(temp_data_dir(label), false).await;
        let messenger = FakeMessenger::start().await;
        put_telegram_connector(&h, &messenger).await;
        pair_telegram_sender(
            h.port(),
            CHANNEL_OWNER,
            true,
            json!(["board:read", "request:start", "run:abort", "action:approve"]),
            Value::Null,
        )
        .await;
        let woken = Arc::new(Mutex::new(Vec::new()));
        h.server
            .set_test_webhook_wake_runner(Some(Arc::new(RecordingWebhookRunner {
                woken: Arc::clone(&woken),
            })));
        Self {
            h,
            messenger,
            woken,
        }
    }

    async fn start_with_bot(label: &str) -> Self {
        let fx = Self::start(label).await;
        create_channel_bot(fx.h.port(), "bot-channel", "claude").await;
        bind_channel_bot(fx.h.port(), "bot-channel", true).await;
        fx
    }

    async fn inbound(
        &self,
        sender: i64,
        message_id: Option<&str>,
        text: &str,
    ) -> (StatusCode, http::HeaderMap, Value) {
        let mut body = json!({
            "provider": "telegram",
            "senderId": sender.to_string(),
            "channelId": sender.to_string(),
            "text": text,
        });
        if let Some(id) = message_id {
            body["messageId"] = json!(id);
        }
        req_json(self.h.port(), "POST", "/api/channels/inbound", Some(body)).await
    }

    async fn sync(&self) -> Value {
        let (st, _, synced) =
            req_json(self.h.port(), "POST", "/api/connectors/telegram/sync", None).await;
        assert_eq!(st, StatusCode::OK, "{synced}");
        synced
    }

    fn jobs(&self) -> Vec<(String, i64, i64)> {
        channel_jobs(&self.h.db())
    }

    async fn wait_runs(&self, expected: usize) {
        wait_until("channel runs", || {
            self.woken.lock().expect("woken").len() >= expected
        })
        .await;
        assert_eq!(self.woken.lock().expect("woken").len(), expected);
    }
}

fn telegram_state(db: &DeskDb) -> String {
    db.get_connector_runtime_record("telegram")
        .expect("read connector")
        .expect("connector")
        .state
}

fn set_telegram_state(db: &DeskDb, state: &str) {
    db.with_conn(|conn| {
        conn.execute(
            "UPDATE external_connectors SET state = ?1 WHERE id = 'telegram'",
            [state],
        )?;
        Ok(())
    })
    .expect("set connector state");
}

fn channel_jobs(db: &DeskDb) -> Vec<(String, i64, i64)> {
    db.with_conn(|conn| {
        let mut stmt = conn.prepare(
            "SELECT status, taint_level, authority_ceiling FROM webhook_bot_wake_jobs \
             WHERE delivery_key LIKE 'channel.%' ORDER BY created_at",
        )?;
        let rows = stmt
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    })
    .expect("channel jobs")
}

async fn wait_until(label: &str, mut ready: impl FnMut() -> bool) {
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(20);
    while !ready() {
        assert!(
            tokio::time::Instant::now() < deadline,
            "timed out waiting for {label}"
        );
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }
}

async fn wait_for_reply_card(h: &Harness) -> Value {
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(20);
    loop {
        let (st, _, list) = req_json(h.port(), "GET", "/api/bots/approvals", None).await;
        assert_eq!(st, StatusCode::OK, "{list}");
        let cards = list["cards"].as_array().expect("cards");
        if let Some(card) = cards.first() {
            assert_eq!(cards.len(), 1, "{list}");
            return card.clone();
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "no reply card; jobs={:?}",
            h.db()
                .with_conn(|conn| {
                    let mut stmt =
                        conn.prepare("SELECT status, error_code FROM webhook_bot_wake_jobs")?;
                    let rows = stmt
                        .query_map([], |r| {
                            Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?))
                        })?
                        .collect::<Result<Vec<_>, _>>()?;
                    Ok(rows)
                })
                .expect("job errors")
        );
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }
}

async fn approve_and_send_reply(h: &Harness, bot_id: &str, card: &Value) {
    let approval_id = card["approvalId"].as_str().expect("approvalId").to_string();
    let (run_id, policy_epoch): (String, i64) = h
        .db()
        .with_conn(|conn| {
            conn.query_row(
                "SELECT run_id, policy_epoch FROM bot_approvals WHERE approval_id = ?1",
                [&approval_id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .map_err(af_desk_db::migrate::DbError::from)
        })
        .expect("reply approval row");
    let execute = json!({
        "approvalId": approval_id,
        "botId": bot_id,
        "runId": run_id,
        "policyEpoch": policy_epoch,
        "preview": card["sendPreview"],
    });
    let (st, _, early) = req_json(
        h.port(),
        "POST",
        "/api/connectors/telegram/send-execute",
        Some(execute.clone()),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{early}");
    assert_eq!(early["error"]["code"], "approval_not_approved", "{early}");
    let (st, _, approved) = req_json(
        h.port(),
        "POST",
        &format!("/api/bots/{bot_id}/approvals/{approval_id}/approve"),
        Some(json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{approved}");
    let (st, _, sent) = req_json(
        h.port(),
        "POST",
        "/api/connectors/telegram/send-execute",
        Some(execute.clone()),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{sent}");
    let _ = req_json(
        h.port(),
        "POST",
        "/api/connectors/telegram/send-execute",
        Some(execute),
    )
    .await;
}

#[cfg(unix)]
fn write_fake_channel_provider(provider: &str, path: &std::path::Path) {
    use std::os::unix::fs::PermissionsExt;
    let script = match provider {
        "claude" => {
            r#"#!/bin/sh
printf '{"type":"result","subtype":"success","result":"reply from claude"}\n'
"#
        }
        "codex" => {
            r#"#!/bin/sh
printf '{"type":"thread.started","thread_id":"cx-channel-1"}\n'
printf '{"type":"item.completed","item":{"id":"m-1","type":"agent_message","text":"reply from codex"}}\n'
"#
        }
        "agy" => {
            r#"#!/bin/sh
while IFS= read -r line; do
  id=$(printf '%s' "$line" | sed -n 's/^{"jsonrpc":"2.0","id":\([0-9]*\),.*/\1/p')
  case "$line" in
    *'"method":"initialize"'*)
      printf '{"jsonrpc":"2.0","id":%s,"result":{"protocolVersion":1,"agentCapabilities":{"mcpCapabilities":{"http":true}}}}\n' "$id" ;;
    *'"method":"session/new"'*)
      printf '{"jsonrpc":"2.0","id":%s,"result":{"sessionId":"acp-channel-1","modes":{"availableModes":[{"id":"code","name":"Code"},{"id":"plan","name":"Plan"}]},"configOptions":[{"id":"mode","type":"select","options":[{"value":"code"},{"value":"plan"}]}]}}\n' "$id" ;;
    *'"method":"session/set_model"'*)
      printf '{"jsonrpc":"2.0","id":%s,"result":{}}\n' "$id" ;;
    *'"method":"session/set_mode"'*|*'"method":"session/set_config_option"'*)
      printf '{"jsonrpc":"2.0","id":%s,"result":{"configOptions":[{"id":"mode","type":"select","currentValue":"plan","options":[{"value":"code"},{"value":"plan"}]}]}}\n' "$id" ;;
    *'"method":"session/prompt"'*)
      printf '{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"acp-channel-1","update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"reply from agy"}}}}\n'
      printf '{"jsonrpc":"2.0","id":%s,"result":{"stopReason":"end_turn"}}\n' "$id" ;;
    *'"method":"session/close"'*)
      printf '{"jsonrpc":"2.0","id":%s,"result":{}}\n' "$id"
      exit 0 ;;
  esac
done
"#
        }
        other => panic!("no fake script for {other}"),
    };
    fs::write(path, script).expect("write fake provider");
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).expect("chmod fake provider");
}

#[cfg(unix)]
#[tokio::test]
async fn channel_text_gets_one_reply_card_and_one_send_for_every_provider() {
    for provider in ["claude", "codex", "agy"] {
        let fx = ChannelFixture::start(&format!("ch-reply-{provider}")).await;
        let p = fx.h.port();
        fx.h.server.set_test_webhook_wake_runner(None);
        let fake = fx.h.data_dir.with_extension(format!("fake-{provider}"));
        write_fake_channel_provider(provider, &fake);
        fx.h.server.set_test_provider_bin(Some(fake.clone()));
        create_channel_bot(p, "bot-channel", provider).await;
        bind_channel_bot(p, "bot-channel", true).await;
        fx.messenger
            .push_text(41, CHANNEL_OWNER, 11, "How is it going?");

        if provider == "agy" {
            let blocked = fx.sync().await;
            assert_eq!(
                blocked["delivery"]["waiting"], "provider_unavailable",
                "{blocked}"
            );
            assert!(blocked["cursor"]["offset"].is_null(), "{blocked}");
            assert!(fx.jobs().is_empty());
            let (st, _, settings) = req_json(
                p,
                "PATCH",
                "/api/settings",
                Some(json!({ "providers": { "agyReadOnlySandbox": true } })),
            )
            .await;
            assert_eq!(st, StatusCode::OK, "{settings}");
            if !cfg!(target_os = "macos") {
                let still_blocked = fx.sync().await;
                assert_eq!(still_blocked["delivery"]["queued"], 0, "{still_blocked}");
                fx.h.shutdown().await;
                fs::remove_file(&fake).expect("remove fake provider");
                continue;
            }
        }

        let synced = fx.sync().await;
        assert_eq!(synced["delivery"]["queued"], 1, "{provider}: {synced}");
        assert_eq!(synced["cursor"]["offset"], 42, "{provider}: {synced}");
        let card = wait_for_reply_card(&fx.h).await;
        assert_eq!(
            card["sendPreview"]["bodyPreview"],
            format!("reply from {provider}"),
            "{card}"
        );
        assert_eq!(
            card["sendPreview"]["recipientsOrTarget"],
            json!([CHANNEL_OWNER.to_string()]),
            "{card}"
        );
        assert!(
            fx.messenger.sent().is_empty(),
            "{provider}: nothing leaves before a person approves"
        );
        approve_and_send_reply(&fx.h, "bot-channel", &card).await;
        assert_eq!(
            fx.messenger.sent(),
            vec![json!({
                "chat_id": CHANNEL_OWNER.to_string(),
                "text": format!("reply from {provider}"),
            })],
            "{provider}"
        );
        assert_eq!(fx.jobs().len(), 1, "{provider}");
        fx.h.shutdown().await;
        fs::remove_file(&fake).expect("remove fake provider");
    }
}

#[cfg(unix)]
#[tokio::test]
async fn channel_text_that_cannot_be_saved_says_why_instead_of_vanishing() {
    let fx = ChannelFixture::start("ch-unsaved").await;
    let p = fx.h.port();
    fx.h.server.set_test_webhook_wake_runner(None);
    let fake = fx.h.data_dir.join("fake-claude");
    write_fake_channel_provider("claude", &fake);
    fx.h.server.set_test_provider_bin(Some(fake));
    create_channel_bot(p, "bot-channel", "claude").await;
    bind_channel_bot(p, "bot-channel", true).await;
    let last_error = || {
        let connector =
            fx.h.db()
                .get_connector_runtime_record("telegram")
                .expect("read connector")
                .expect("connector");
        assert_eq!(connector.state, "connected");
        connector.last_error
    };

    let key = format!("ghp_{}", "1234567890abcdef1234567890abcdef1234");
    let refused = [
        (
            r#"It said {"ok":true} just now, why?"#.to_string(),
            "secret_inspection_indeterminate",
        ),
        (
            "{hello there".to_string(),
            "secret_inspection_indeterminate",
        ),
        (format!("my key is {key}"), "secret_detected"),
    ];
    for (n, (text, reason)) in (0_i64..).zip(&refused) {
        let id = (90 + n).to_string();
        let (st, _, direct) = fx.inbound(CHANNEL_OWNER, Some(&id), text).await;
        assert_eq!(st, StatusCode::OK, "{direct}");
        assert_eq!(direct["delivery"]["outcome"], "not_run", "{direct}");
        assert_eq!(direct["delivery"]["reason"], *reason, "{direct}");
        fx.messenger.push_text(600 + n, CHANNEL_OWNER, 90 + n, text);
        let synced = fx.sync().await;
        assert_eq!(synced["delivery"]["skipped"], 1, "{synced}");
        assert_eq!(synced["delivery"]["notSaved"], *reason, "{synced}");
        assert_eq!(synced["cursor"]["offset"], 601 + n, "{synced}");
        let shown = last_error().expect("the owner is told");
        assert!(shown.contains(reason), "{shown}");
        assert!(!shown.contains(text.as_str()), "{shown}");
    }
    let too_long = "a".repeat(262_144);
    for _ in 0..11 {
        let (st, _, long) = fx.inbound(CHANNEL_OWNER, Some("95"), &too_long).await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(long["delivery"]["reason"], "webhook_payload_too_large");
    }
    assert!(fx.jobs().is_empty());

    fx.messenger
        .push_text(603, CHANNEL_OWNER, 96, r#"{"ok":true}"#);
    let synced = fx.sync().await;
    assert_eq!(synced["delivery"]["queued"], 1, "{synced}");
    assert!(synced["delivery"]["notSaved"].is_null(), "{synced}");
    assert_eq!(last_error(), None);
    let card = wait_for_reply_card(&fx.h).await;
    assert_eq!(
        card["sendPreview"]["bodyPreview"], "reply from claude",
        "{card}"
    );
    fx.h.shutdown().await;
}

#[tokio::test]
async fn channel_text_for_an_unseen_provider_waits_instead_of_being_lost() {
    let fx = ChannelFixture::start_with_bot("ch-unseen").await;
    fx.h.db()
        .with_conn(|conn| {
            let changed = conn.execute(
                "UPDATE desk_flags SET value = json_set(value, '$.harness', 'unseen-provider') \
                 WHERE key = 'bot_provider_pref:bot-channel'",
                [],
            )?;
            assert_eq!(changed, 1);
            Ok(())
        })
        .expect("set unseen provider");
    fx.messenger.push_text(51, CHANNEL_OWNER, 21, "hello");
    let synced = fx.sync().await;
    assert_eq!(
        synced["delivery"]["waiting"], "provider_unavailable",
        "{synced}"
    );
    assert!(synced["cursor"]["offset"].is_null(), "{synced}");
    let (st, _, direct) = fx.inbound(CHANNEL_OWNER, Some("21"), "hello").await;
    assert_eq!(st, StatusCode::OK, "{direct}");
    assert_eq!(
        direct["delivery"]["reason"], "provider_unavailable",
        "{direct}"
    );
    assert!(fx.jobs().is_empty());

    fx.messenger.push_text(52, CHANNEL_OWNER, 22, "/board");
    let behind = fx.sync().await;
    assert_eq!(behind["delivery"]["queued"], 1, "{behind}");
    assert_eq!(
        behind["delivery"]["waiting"], "provider_unavailable",
        "{behind}"
    );
    assert!(behind["cursor"]["offset"].is_null(), "{behind}");
    let again = fx.sync().await;
    assert_eq!(again["delivery"]["queued"], 0, "{again}");
    assert_eq!(again["delivery"]["duplicates"], 1, "{again}");
    fx.wait_runs(1).await;
    assert_eq!(fx.jobs().len(), 1);
    fx.h.shutdown().await;
}

#[tokio::test]
async fn channel_text_for_a_direct_api_bot_says_it_is_not_supported() {
    let fx = ChannelFixture::start("ch-direct").await;
    let db = fx.h.db();
    db.create_provider_account(&json!({
        "id": "acc-direct",
        "providerKind": "openai-responses",
        "label": "Direct",
        "authMode": "api_key",
        "vaultSecretRef": "vault:provider.acc-direct.apiKey"
    }))
    .expect("direct account");
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO provider_bindings \
             (binding_id, harness, model, auth_mode, vault_ref, account_id) \
             VALUES ('bind-direct', 'openai-responses', 'm1', 'vault_ref', \
             'vault:provider.acc-direct.apiKey', 'acc-direct')",
            [],
        )?;
        Ok(())
    })
    .expect("direct binding");
    db.create_bot(&json!({
        "botId": "bot-direct",
        "slug": "bot-direct",
        "displayName": "bot-direct",
        "bindingId": "bind-direct",
    }))
    .expect("direct bot");
    bind_channel_bot(fx.h.port(), "bot-direct", true).await;
    let (st, _, talk) = fx.inbound(CHANNEL_OWNER, Some("23"), "hello").await;
    assert_eq!(st, StatusCode::OK, "{talk}");
    assert_eq!(talk["delivery"]["outcome"], "not_run", "{talk}");
    assert_eq!(
        talk["delivery"]["reason"], "direct_api_channel_not_supported",
        "{talk}"
    );
    assert!(fx.jobs().is_empty());
    let (_, _, board) = fx.inbound(CHANNEL_OWNER, Some("24"), "/board").await;
    assert_eq!(board["delivery"]["outcome"], "queued", "{board}");
    fx.h.shutdown().await;
}

#[tokio::test]
async fn channel_text_rejects_strangers_phones_and_people_who_are_not_the_owner() {
    let fx = ChannelFixture::start_with_bot("ch-reject").await;
    let p = fx.h.port();
    let (st, _, stranger) = fx.inbound(9999, Some("1"), "hello").await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{stranger}");
    assert_eq!(stranger["error"]["code"], "sender_not_paired");

    pair_telegram_sender(
        p,
        CHANNEL_GUEST,
        false,
        json!(["board:read", "action:approve"]),
        Value::Null,
    )
    .await;
    let (st, _, guest) = fx.inbound(CHANNEL_GUEST, Some("2"), "hello").await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{guest}");
    assert_eq!(guest["error"]["code"], "webhook_sender_forbidden");
    for key in [
        "senders",
        "users",
        "allowedSenders",
        "ownerIds",
        "allowlistedSenders",
    ] {
        let listed = json!({ key: [CHANNEL_GUEST.to_string()] });
        bind_channel_bot_with(p, "bot-channel", true, listed).await;
        let (st, _, guest) = fx.inbound(CHANNEL_GUEST, Some("3"), "hello").await;
        assert_eq!(st, StatusCode::FORBIDDEN, "{key}: {guest}");
        assert_eq!(
            guest["error"]["code"], "webhook_sender_forbidden",
            "{key}: {guest}"
        );
    }

    let (st, _, pair) = req_json(
        p,
        "POST",
        "/api/network/mobile-pair",
        Some(json!({ "scope": "mobile:standard", "allowLoopback": true })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{pair}");
    let (st, _, phone) = send_raw(
        p,
        "POST",
        "/api/auth/pair/exchange",
        None,
        &[],
        Some(
            json!({
                "code": pair["code"],
                "deviceName": "Channel Phone",
                "host": format!("127.0.0.1:{p}"),
            })
            .to_string()
            .into_bytes(),
        ),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{phone}");
    let phone_token = phone["sessionToken"].as_str().expect("phone token");
    for (path, body) in [
        (
            "/api/channels/inbound",
            json!({
                "provider": "telegram",
                "senderId": CHANNEL_OWNER.to_string(),
                "channelId": CHANNEL_OWNER.to_string(),
                "text": "hello",
            }),
        ),
        ("/api/connectors/telegram/sync", json!({})),
    ] {
        let (st, _, denied) = send_raw(
            p,
            "POST",
            path,
            Some(phone_token),
            &[],
            Some(body.to_string().into_bytes()),
        )
        .await;
        assert_eq!(st, StatusCode::FORBIDDEN, "{path}: {denied}");
    }

    fx.messenger.push_text(61, 9999, 1, "from a stranger");
    fx.messenger.push_text(62, CHANNEL_GUEST, 2, "from a guest");
    let synced = fx.sync().await;
    assert_eq!(synced["delivery"]["queued"], 0, "{synced}");
    assert_eq!(synced["delivery"]["skipped"], 2, "{synced}");
    assert_eq!(synced["cursor"]["offset"], 63, "{synced}");
    assert!(fx.jobs().is_empty());
    assert!(fx.woken.lock().expect("woken").is_empty());
    fx.h.shutdown().await;
}

#[tokio::test]
async fn channel_text_obeys_the_connector_and_the_bot_allowlists_on_both_paths() {
    let fx = ChannelFixture::start_with_bot("ch-allowlist").await;
    let p = fx.h.port();
    let set_connector_allowlist = async |allowlist: Value| {
        let (st, _, saved) = req_json(
            p,
            "POST",
            "/api/connectors",
            Some(json!({ "id": "telegram", "kind": "telegram", "allowlist": allowlist })),
        )
        .await;
        assert!(st.is_success(), "{saved}");
    };
    let mut update_id = 400;
    for rule in [
        json!({ "allowlistedSenders": ["someone-else"] }),
        json!({ "allowlistedChannels": ["another-chat"] }),
    ] {
        for on_connector in [true, false] {
            let open = json!({ "allowlistedSenders": [], "allowlistedChannels": [] });
            let (connector_rule, bot_rule) = if on_connector {
                (rule.clone(), open)
            } else {
                (open, rule.clone())
            };
            set_connector_allowlist(connector_rule).await;
            bind_channel_bot_with(p, "bot-channel", true, bot_rule).await;
            let (st, _, denied) = fx.inbound(CHANNEL_OWNER, Some("81"), "hello").await;
            assert_eq!(st, StatusCode::FORBIDDEN, "{rule}: {denied}");
            assert_eq!(denied["error"]["code"], "webhook_sender_forbidden");
            fx.messenger
                .push_text(update_id, CHANNEL_OWNER, 81, "hello");
            let synced = fx.sync().await;
            assert_eq!(synced["delivery"]["skipped"], 1, "{rule}: {synced}");
            assert_eq!(
                synced["rejectedCount"],
                i32::from(on_connector),
                "{rule}: {synced}"
            );
            update_id += 1;
        }
    }
    assert!(fx.jobs().is_empty());

    bind_channel_bot(p, "bot-channel", true).await;
    set_connector_allowlist(json!({
        "allowlistedSenders": [format!("user{CHANNEL_OWNER}")],
        "allowlistedChannels": [CHANNEL_OWNER.to_string()],
    }))
    .await;
    fx.messenger
        .push_text(update_id, CHANNEL_OWNER, 82, "hello");
    let synced = fx.sync().await;
    assert_eq!(synced["delivery"]["queued"], 1, "{synced}");
    assert_eq!(synced["fetchedCount"], 1, "{synced}");

    set_connector_allowlist(json!({
        "allowlistedSenders": [CHANNEL_OWNER.to_string()],
        "allowlistedChannels": [],
    }))
    .await;
    fx.messenger
        .push_text(update_id + 1, CHANNEL_OWNER, 83, "hello");
    let by_number = fx.sync().await;
    assert_eq!(by_number["delivery"]["queued"], 1, "{by_number}");
    assert_eq!(by_number["fetchedCount"], 1, "{by_number}");
    assert_eq!(by_number["rejectedCount"], 0, "{by_number}");
    fx.h.shutdown().await;
}

#[tokio::test]
async fn channel_text_from_a_new_messenger_bot_is_not_taken_for_an_old_one() {
    let fx = ChannelFixture::start_with_bot("ch-new-token").await;
    put_telegram_token(&fx.h, &fx.messenger, "111:synthetic-first").await;
    fx.messenger.push_text(500, CHANNEL_OWNER, 11, "hello");
    let first = fx.sync().await;
    assert_eq!(first["delivery"]["queued"], 1, "{first}");
    assert_eq!(first["cursor"]["offset"], 501, "{first}");

    put_telegram_token(&fx.h, &fx.messenger, "222:synthetic-second").await;
    fx.messenger.updates.lock().expect("updates").clear();
    fx.messenger.push_text(7, CHANNEL_OWNER, 11, "hello");
    let second = fx.sync().await;
    assert_eq!(fx.messenger.last_offset(), 0);
    assert_eq!(second["delivery"]["queued"], 1, "{second}");
    assert_eq!(second["cursor"]["offset"], 8, "{second}");

    put_telegram_token(&fx.h, &fx.messenger, "222:synthetic-rotated").await;
    let rotated = fx.sync().await;
    assert_eq!(fx.messenger.last_offset(), 8);
    assert_eq!(rotated["delivery"]["queued"], 0, "{rotated}");
    let (_, _, again) = fx.inbound(CHANNEL_OWNER, Some("11"), "hello").await;
    assert_eq!(again["delivery"]["outcome"], "duplicate", "{again}");
    fx.wait_runs(2).await;
    fx.h.shutdown().await;
}

#[tokio::test]
async fn the_same_channel_message_runs_once_and_never_gains_owner_rights() {
    let fx = ChannelFixture::start_with_bot("ch-once").await;
    let (st, _, first) = fx.inbound(CHANNEL_OWNER, Some("31"), "hello").await;
    assert_eq!(st, StatusCode::OK, "{first}");
    assert_eq!(first["delivery"]["outcome"], "queued", "{first}");
    assert_eq!(first["delivery"]["bots"], json!(["bot-channel"]), "{first}");
    let (st, _, again) = fx.inbound(CHANNEL_OWNER, Some("31"), "hello").await;
    assert_eq!(st, StatusCode::OK, "{again}");
    assert_eq!(again["delivery"]["outcome"], "duplicate", "{again}");

    fx.messenger.push_text(71, CHANNEL_OWNER, 31, "hello");
    let synced = fx.sync().await;
    assert_eq!(synced["delivery"]["duplicates"], 1, "{synced}");
    assert_eq!(synced["delivery"]["queued"], 0, "{synced}");
    fx.wait_runs(1).await;

    let (_, _, same_words) = fx.inbound(CHANNEL_OWNER, Some("32"), "hello").await;
    assert_eq!(same_words["delivery"]["outcome"], "queued", "{same_words}");
    let (_, _, no_id) = fx.inbound(CHANNEL_OWNER, None, "without an id").await;
    assert_eq!(no_id["delivery"]["outcome"], "queued", "{no_id}");
    let (_, _, no_id_again) = fx.inbound(CHANNEL_OWNER, None, "without an id").await;
    assert_eq!(
        no_id_again["delivery"]["outcome"], "duplicate",
        "{no_id_again}"
    );
    fx.messenger
        .push_text(72, CHANNEL_OWNER, 33, "without an id");
    let numbered = fx.sync().await;
    assert_eq!(numbered["delivery"]["queued"], 1, "{numbered}");
    fx.wait_runs(4).await;
    for (_, taint, ceiling) in fx.jobs() {
        assert_eq!(taint, 1);
        assert!(ceiling <= 1);
    }
    fx.h.shutdown().await;
}

#[tokio::test]
async fn channel_text_waits_for_a_stopped_or_missing_bot_without_piling_up_runs() {
    let fx = ChannelFixture::start("ch-wait").await;
    let p = fx.h.port();
    fx.messenger.push_text(81, CHANNEL_OWNER, 41, "hello");
    for _ in 0..2 {
        let (st, _, resp) = fx.inbound(CHANNEL_OWNER, Some("41"), "hello").await;
        assert_eq!(st, StatusCode::OK, "{resp}");
        assert_eq!(resp["delivery"]["outcome"], "waiting", "{resp}");
        assert_eq!(resp["delivery"]["reason"], "no_bound_bot", "{resp}");
        let synced = fx.sync().await;
        assert_eq!(synced["delivery"]["waiting"], "no_bound_bot", "{synced}");
        assert!(synced["cursor"]["offset"].is_null(), "{synced}");
    }

    create_channel_bot(p, "bot-channel", "claude").await;
    bind_channel_bot(p, "bot-channel", true).await;
    fx.h.db()
        .update_bot("bot-channel", &json!({ "state": "paused" }))
        .expect("pause bot");
    for _ in 0..2 {
        let (st, _, resp) = fx.inbound(CHANNEL_OWNER, Some("41"), "hello").await;
        assert_eq!(st, StatusCode::OK, "{resp}");
        assert_eq!(resp["delivery"]["reason"], "scope_paused", "{resp}");
    }
    let synced = fx.sync().await;
    assert_eq!(synced["delivery"]["waiting"], "scope_paused", "{synced}");
    fx.h.db()
        .update_bot("bot-channel", &json!({ "state": "active" }))
        .expect("resume bot");

    let (st, _, estop) = req_json(
        p,
        "POST",
        "/api/bots/estop",
        Some(json!({ "active": true })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{estop}");
    let (st, _, resp) = fx.inbound(CHANNEL_OWNER, Some("41"), "hello").await;
    assert_eq!(st, StatusCode::OK, "{resp}");
    assert_eq!(resp["delivery"]["reason"], "estop_active", "{resp}");
    assert!(fx.jobs().is_empty());
    assert!(fx.woken.lock().expect("woken").is_empty());
    let (st, _, estop) = req_json(
        p,
        "POST",
        "/api/bots/estop",
        Some(json!({ "active": false })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{estop}");
    fx.h.db()
        .with_conn(|conn| {
            conn.execute(
                "UPDATE bots SET state = 'active' WHERE bot_id = 'bot-channel'",
                [],
            )?;
            Ok(())
        })
        .expect("bot active after estop");

    let synced = fx.sync().await;
    assert_eq!(synced["delivery"]["queued"], 1, "{synced}");
    assert_eq!(synced["cursor"]["offset"], 82, "{synced}");
    fx.wait_runs(1).await;
    let empty = fx.sync().await;
    assert_eq!(fx.messenger.last_offset(), 82);
    assert_eq!(empty["cursor"]["offset"], 82, "{empty}");
    fx.h.shutdown().await;
}

#[tokio::test]
async fn a_paused_connector_stays_paused_and_keeps_its_unread_texts() {
    let fx = ChannelFixture::start_with_bot("ch-paused").await;
    set_telegram_state(&fx.h.db(), "paused");
    fx.messenger.push_text(90, 9999, 50, "from a stranger");
    fx.messenger.push_text(91, CHANNEL_OWNER, 51, "hello");
    for _ in 0..2 {
        let synced = fx.sync().await;
        assert_eq!(
            synced["delivery"]["waiting"], "connector_paused",
            "{synced}"
        );
        assert!(synced["cursor"]["offset"].is_null(), "{synced}");
    }
    assert!(fx.messenger.offsets.lock().expect("offsets").is_empty());
    assert_eq!(telegram_state(&fx.h.db()), "paused");
    assert!(fx.jobs().is_empty());
    fx.h.shutdown().await;
}

#[tokio::test]
async fn a_paused_connector_is_not_reopened_by_a_sync_that_was_already_running() {
    let fx = ChannelFixture::start_with_bot("ch-paused-midway").await;
    fx.messenger.push_text(92, CHANNEL_OWNER, 52, "hello");
    for status in [StatusCode::OK, StatusCode::BAD_GATEWAY] {
        set_telegram_state(&fx.h.db(), "connected");
        let db = fx.h.db();
        *fx.messenger.on_poll.lock().expect("hook") = Some(Box::new(move || {
            set_telegram_state(&db, "paused");
            status
        }));
        let (st, _, synced) =
            req_json(fx.h.port(), "POST", "/api/connectors/telegram/sync", None).await;
        if status == StatusCode::OK {
            assert_eq!(st, StatusCode::OK, "{synced}");
            assert_eq!(
                synced["delivery"]["waiting"], "connector_paused",
                "{synced}"
            );
            assert!(synced["cursor"]["offset"].is_null(), "{synced}");
        } else {
            assert_eq!(st, StatusCode::BAD_GATEWAY, "{synced}");
        }
        assert_eq!(telegram_state(&fx.h.db()), "paused", "{status}");
        assert!(fx.jobs().is_empty(), "{status}");
    }
    fx.h.shutdown().await;
}

#[tokio::test]
async fn channel_rate_limit_is_not_spent_by_repeats_or_by_a_half_delivered_text() {
    let fx = ChannelFixture::start_with_bot("ch-rate-fair").await;
    let p = fx.h.port();
    let (_, _, first) = fx.inbound(CHANNEL_OWNER, None, "hello").await;
    assert_eq!(first["delivery"]["outcome"], "queued", "{first}");
    for _ in 0..11 {
        let (st, _, repeat) = fx.inbound(CHANNEL_OWNER, None, "hello").await;
        assert_eq!(st, StatusCode::OK, "{repeat}");
        assert_eq!(repeat["delivery"]["outcome"], "duplicate", "{repeat}");
    }
    for n in 1..10 {
        let (st, _, text) = fx.inbound(CHANNEL_OWNER, None, &format!("text {n}")).await;
        assert_eq!(st, StatusCode::OK, "{text}");
        assert_eq!(text["delivery"]["outcome"], "queued", "{text}");
    }

    create_channel_bot(p, "bot-second", "claude").await;
    bind_channel_bot(p, "bot-second", true).await;
    let (st, _, limited) = fx.inbound(CHANNEL_OWNER, Some("91"), "for both").await;
    assert_eq!(st, StatusCode::TOO_MANY_REQUESTS, "{limited}");
    assert_eq!(fx.jobs().len(), 10);
    fx.wait_runs(10).await;
    assert!(
        fx.woken
            .lock()
            .expect("woken")
            .iter()
            .all(|(bot, ..)| bot == "bot-channel")
    );
    fx.h.shutdown().await;
}

#[tokio::test]
async fn channel_rate_limit_keeps_the_texts_that_did_not_fit() {
    let fx = ChannelFixture::start_with_bot("ch-rate").await;
    for n in 0..11 {
        fx.messenger
            .push_text(100 + n, CHANNEL_OWNER, 200 + n, &format!("text {n}"));
    }
    let synced = fx.sync().await;
    assert_eq!(synced["delivery"]["queued"], 10, "{synced}");
    assert_eq!(
        synced["delivery"]["waiting"], "webhook_rate_limited",
        "{synced}"
    );
    assert_eq!(synced["cursor"]["offset"], 110, "{synced}");
    let (st, headers, limited) = fx.inbound(CHANNEL_OWNER, Some("210"), "text 10").await;
    assert_eq!(st, StatusCode::TOO_MANY_REQUESTS, "{limited}");
    assert_eq!(limited["error"]["code"], "webhook_rate_limited");
    assert!(headers.contains_key("retry-after"), "{headers:?}");
    let (st, _, repeated) = fx.inbound(CHANNEL_OWNER, Some("200"), "text 0").await;
    assert_eq!(st, StatusCode::OK, "{repeated}");
    assert_eq!(repeated["delivery"]["outcome"], "duplicate", "{repeated}");
    fx.wait_runs(10).await;
    fx.h.shutdown().await;
}

#[tokio::test]
async fn a_restart_before_the_cursor_is_saved_does_not_run_the_text_again() {
    let root = temp_data_dir("ch-restart");
    let messenger = FakeMessenger::start().await;
    messenger.push_text(301, CHANNEL_OWNER, 61, "hello");
    let h = Harness::start_with_dir(root.clone(), true).await;
    let woken = Arc::new(Mutex::new(Vec::new()));
    let runner = || {
        Arc::new(RecordingWebhookRunner {
            woken: Arc::clone(&woken),
        })
    };
    h.server.set_test_webhook_wake_runner(Some(runner()));
    put_telegram_connector(&h, &messenger).await;
    pair_telegram_sender(
        h.port(),
        CHANNEL_OWNER,
        true,
        json!(["board:read"]),
        Value::Null,
    )
    .await;
    create_channel_bot(h.port(), "bot-channel", "claude").await;
    bind_channel_bot(h.port(), "bot-channel", true).await;
    let (st, _, synced) = req_json(h.port(), "POST", "/api/connectors/telegram/sync", None).await;
    assert_eq!(st, StatusCode::OK, "{synced}");
    assert_eq!(synced["delivery"]["queued"], 1, "{synced}");
    wait_until("first run", || woken.lock().expect("woken").len() == 1).await;
    h.db()
        .with_conn(|conn| {
            conn.execute(
                "UPDATE external_connectors SET cursor_json = '{}' WHERE id = 'telegram'",
                [],
            )?;
            Ok(())
        })
        .expect("forget cursor");
    h.shutdown().await;

    let h2 = Harness::start_with_dir(root.clone(), true).await;
    h2.server.set_test_webhook_wake_runner(Some(runner()));
    put_telegram_connector(&h2, &messenger).await;
    let (st, _, resynced) =
        req_json(h2.port(), "POST", "/api/connectors/telegram/sync", None).await;
    assert_eq!(st, StatusCode::OK, "{resynced}");
    assert_eq!(messenger.last_offset(), 0);
    assert_eq!(resynced["delivery"]["queued"], 0, "{resynced}");
    assert_eq!(resynced["delivery"]["duplicates"], 1, "{resynced}");
    assert_eq!(resynced["cursor"]["offset"], 302, "{resynced}");
    assert_eq!(channel_jobs(&h2.db()).len(), 1);
    assert_eq!(woken.lock().expect("woken").len(), 1);
    h2.shutdown().await;
    let _ = fs::remove_dir_all(root);
}

fn seed_board(h: &Harness) {
    let root = h.data_dir.join("board-projects");
    let db = h.db();
    let projection =
        af_desk_db::rusqlite::Connection::open(h.data_dir.join("projection.db")).expect("open");
    projection
        .execute_batch(
            "CREATE TABLE IF NOT EXISTS projects (id TEXT PRIMARY KEY, path TEXT NOT NULL, kit_json TEXT);
             CREATE TABLE IF NOT EXISTS runs (origin TEXT NOT NULL, project TEXT NOT NULL, run TEXT NOT NULL, card_state TEXT NOT NULL, desired TEXT NOT NULL, row_json TEXT NOT NULL);
             CREATE TABLE IF NOT EXISTS cards (project TEXT NOT NULL, key TEXT NOT NULL, origin TEXT, title TEXT, provider TEXT, host TEXT, request_id TEXT, run TEXT, card_state TEXT, exec_args_json TEXT);
             CREATE TABLE IF NOT EXISTS meta (k TEXT PRIMARY KEY, v TEXT NOT NULL);",
        )
        .expect("projection schema");
    let now = af_desk_db::millis_to_iso_utc(now_millis());
    for (id, name, cards) in [
        (
            "proj-open",
            "Open Project",
            vec!["WORKING", "WORKING", "NEEDS_YOU"],
        ),
        ("proj-hidden", "Hidden Project", vec!["BLOCKED"]),
    ] {
        let path = root.join(id);
        fs::create_dir_all(&path).expect("project dir");
        let path = path.display().to_string();
        db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO projects (id, kind, name, slug, path, is_git_repo, created_at, updated_at) \
                 VALUES (?1, 'folder', ?2, ?1, ?3, 0, ?4, ?4)",
                af_desk_db::rusqlite::params![id, name, path, now],
            )?;
            Ok(())
        })
        .expect("desk project");
        projection
            .execute(
                "INSERT INTO projects (id, path, kit_json) VALUES (?1, ?2, NULL)",
                [id, path.as_str()],
            )
            .expect("board project");
        for (n, state) in cards.iter().enumerate() {
            projection
                .execute(
                    "INSERT INTO cards (project, key, title, card_state) VALUES (?1, ?2, 'PRIVATE CARD TITLE', ?3)",
                    af_desk_db::rusqlite::params![id, format!("{id}-{n}"), state],
                )
                .expect("board card");
        }
    }
}

#[tokio::test]
async fn board_command_answers_with_allowed_projects_and_other_commands_do_not_run() {
    let fx = ChannelFixture::start("ch-board").await;
    let p = fx.h.port();
    seed_board(&fx.h);
    fx.h.server.set_test_webhook_wake_runner(None);
    fx.h.server
        .set_test_provider_bin(Some(fx.h.data_dir.join("no-model-may-run")));
    create_channel_bot(p, "bot-channel", "claude").await;
    bind_channel_bot(p, "bot-channel", true).await;
    pair_telegram_sender(
        p,
        CHANNEL_GUEST,
        true,
        json!(["board:read"]),
        json!(["proj-open"]),
    )
    .await;

    for command in ["/start proj-open fix it", "/approve run-1", "/abort run-1"] {
        let (st, _, resp) = fx.inbound(CHANNEL_OWNER, None, command).await;
        assert_eq!(st, StatusCode::OK, "{command}: {resp}");
        assert_eq!(resp["delivery"]["outcome"], "not_run", "{command}: {resp}");
        assert_eq!(
            resp["delivery"]["reason"], "command_not_supported",
            "{command}: {resp}"
        );
    }
    let (st, _, other) = fx
        .inbound(CHANNEL_GUEST, Some("71"), "/board proj-hidden")
        .await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{other}");
    assert_eq!(other["error"]["code"], "insufficient_channel_scope");
    assert!(fx.jobs().is_empty());

    let (st, _, board) = fx
        .inbound(CHANNEL_GUEST, Some("72"), "/board@my_desk_bot")
        .await;
    assert_eq!(st, StatusCode::OK, "{board}");
    assert_eq!(board["delivery"]["outcome"], "queued", "{board}");
    let card = wait_for_reply_card(&fx.h).await;
    assert_eq!(
        card["sendPreview"]["bodyPreview"], "작업 현황\n- Open Project: 확인 필요 1, 실행 중 2",
        "{card}"
    );
    assert!(fx.messenger.sent().is_empty());
    approve_and_send_reply(&fx.h, "bot-channel", &card).await;
    assert_eq!(fx.messenger.sent().len(), 1);
    assert_eq!(fx.messenger.sent()[0]["chat_id"], CHANNEL_GUEST.to_string());
    fx.h.shutdown().await;
}

#[tokio::test]
async fn board_command_needs_the_board_scope() {
    let fx = ChannelFixture::start_with_bot("ch-board-scope").await;
    pair_telegram_sender(
        fx.h.port(),
        CHANNEL_GUEST,
        false,
        json!(["request:start"]),
        Value::Null,
    )
    .await;
    let (st, _, denied) = fx.inbound(CHANNEL_GUEST, Some("73"), "/board").await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{denied}");
    assert_eq!(denied["error"]["code"], "insufficient_channel_scope");
    assert!(fx.jobs().is_empty());
    fx.h.shutdown().await;
}

const FAST_RECEIVE: Option<std::time::Duration> = Some(std::time::Duration::from_millis(50));

struct ReceiveFixture {
    h: Harness,
    messenger: FakeMessenger,
    root: PathBuf,
    woken: Arc<Mutex<Vec<WebhookWakeEntry>>>,
}

impl ReceiveFixture {
    async fn start(label: &str) -> Self {
        let root = temp_data_dir(label);
        let messenger = FakeMessenger::start().await;
        let h = Harness::start_with_dir(root.clone(), true).await;
        let fx = Self {
            h,
            messenger,
            root,
            woken: Arc::new(Mutex::new(Vec::new())),
        };
        fx.connect().await;
        pair_telegram_sender(
            fx.h.port(),
            CHANNEL_OWNER,
            true,
            json!(["board:read"]),
            Value::Null,
        )
        .await;
        create_channel_bot(fx.h.port(), "bot-channel", "claude").await;
        fx
    }

    async fn connect(&self) {
        self.h
            .server
            .set_test_webhook_wake_runner(Some(Arc::new(RecordingWebhookRunner {
                woken: Arc::clone(&self.woken),
            })));
        let config = json!({ "apiBaseUrl": "http://connector.test.example" });
        put_telegram_config(&self.h, &self.messenger, "111:synthetic", config).await;
    }

    async fn restart(self) -> Self {
        let Self {
            h,
            messenger,
            root,
            woken,
        } = self;
        h.shutdown().await;
        let h = Harness::start_with_dir(root.clone(), true).await;
        let fx = Self {
            h,
            messenger,
            root,
            woken,
        };
        fx.connect().await;
        fx
    }

    fn push_old(&self, update_id: i64) {
        let date = now_millis() / 1_000 - 60;
        self.messenger
            .push_text_at(update_id, CHANNEL_OWNER, update_id, "old", date);
    }

    async fn stop_receiving(&self) {
        self.h.server.set_test_telegram_receive_interval(None);
        tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    }

    fn receive(&self) {
        self.h
            .server
            .set_test_telegram_receive_interval(FAST_RECEIVE);
    }

    async fn switch(&self, on: bool) -> Value {
        let (st, _, saved) = self.save_auto_receive(json!(on)).await;
        assert_eq!(st, StatusCode::OK, "{saved}");
        saved["connector"].clone()
    }

    async fn save_auto_receive(&self, value: Value) -> (StatusCode, http::HeaderMap, Value) {
        req_json(
            self.h.port(),
            "PUT",
            "/api/channels/connectors/telegram",
            Some(json!({ "config": { "autoReceive": value } })),
        )
        .await
    }

    fn connector(&self) -> af_desk_db::ConnectorRuntimeRecord {
        self.h
            .db()
            .get_connector_runtime_record("telegram")
            .expect("read connector")
            .expect("connector")
    }

    fn polls(&self) -> usize {
        self.messenger.offsets.lock().expect("offsets").len()
    }

    async fn wait_offset(&self, expected: i64) {
        wait_until(&format!("offset {expected}"), || {
            self.connector().cursor["offset"] == expected
        })
        .await;
    }

    async fn wait_more_polls(&self, more: usize) {
        let before = self.polls();
        wait_until("polls", || self.polls() >= before + more).await;
    }

    async fn wait_runs(&self, expected: usize) {
        wait_until("runs", || {
            self.woken.lock().expect("woken").len() >= expected
        })
        .await;
        self.wait_more_polls(2).await;
        assert_eq!(self.woken.lock().expect("woken").len(), expected);
        assert_eq!(channel_jobs(&self.h.db()).len(), expected);
    }

    async fn finish(self) {
        assert!(
            self.messenger.sent().is_empty(),
            "replies never leave without an approval"
        );
        self.h.shutdown().await;
        let _ = fs::remove_dir_all(self.root);
    }
}

#[tokio::test]
async fn auto_receive_starts_with_the_first_bound_bot_and_skips_what_was_waiting() {
    let fx = ReceiveFixture::start("rx-first").await;
    for n in 0..45 {
        fx.push_old(600 + n);
    }
    fx.receive();
    tokio::time::sleep(std::time::Duration::from_millis(400)).await;
    assert_eq!(fx.polls(), 0, "no bot is bound yet");
    let (_, _, list) = req_json(fx.h.port(), "GET", "/api/channels/connectors", None).await;
    let telegram = &list["connectors"][0];
    assert_eq!(telegram["autoReceive"], true, "{list}");
    assert_eq!(telegram["pollingActive"], false, "{list}");

    bind_channel_bot(fx.h.port(), "bot-channel", true).await;
    fx.wait_offset(645).await;
    let (_, _, list) = req_json(fx.h.port(), "GET", "/api/channels/connectors", None).await;
    assert_eq!(list["connectors"][0]["pollingActive"], true, "{list}");
    assert!(channel_jobs(&fx.h.db()).is_empty());

    fx.messenger
        .push_text(645, CHANNEL_OWNER, 345, "{not readable");
    fx.wait_offset(646).await;
    fx.wait_more_polls(3).await;
    let told = fx.connector().last_error.expect("the owner is told");
    assert!(told.contains("secret_inspection_indeterminate"), "{told}");
    fx.messenger
        .push_text(646, CHANNEL_OWNER, 346, "after the start");
    fx.wait_runs(1).await;
    assert_eq!(fx.connector().last_error, None);
    let events = || {
        fx.h.db()
            .with_conn(|conn| {
                conn.query_row(
                    "SELECT COUNT(*) FROM events WHERE type = 'connector.synced'",
                    [],
                    |r| r.get::<_, i64>(0),
                )
                .map_err(af_desk_db::migrate::DbError::from)
            })
            .expect("synced events")
    };
    let before = events();
    fx.wait_more_polls(4).await;
    assert_eq!(events(), before, "an empty answer leaves no record");
    fx.finish().await;
}

#[tokio::test]
async fn auto_receive_handles_every_text_that_came_while_the_server_was_off() {
    let fx = ReceiveFixture::start("rx-restart").await;
    bind_channel_bot(fx.h.port(), "bot-channel", true).await;
    fx.push_old(700);
    fx.receive();
    fx.wait_offset(701).await;
    fx.messenger.push_text(701, CHANNEL_OWNER, 401, "first");
    fx.wait_runs(1).await;

    let fx = fx.restart().await;
    fx.messenger.push_text(702, CHANNEL_OWNER, 402, "while off");
    fx.messenger
        .push_text(703, CHANNEL_OWNER, 403, "while off too");
    fx.receive();
    fx.wait_runs(3).await;
    assert_eq!(fx.connector().cursor["offset"], 704);
    fx.finish().await;
}

#[tokio::test]
async fn auto_receive_keeps_both_rules_when_the_first_start_is_interrupted() {
    let fx = ReceiveFixture::start("rx-interrupted").await;
    bind_channel_bot(fx.h.port(), "bot-channel", true).await;
    let now = now_millis() / 1_000;
    for n in 0..45 {
        fx.messenger
            .push_text_at(800 + n, CHANNEL_OWNER, 500 + n, "old", now - 3_600);
    }
    *fx.messenger.on_poll.lock().expect("hook") = Some(Box::new(|| StatusCode::BAD_GATEWAY));
    fx.receive();
    wait_until("failed first start", || {
        fx.connector().state == "error" && fx.polls() > 0
    })
    .await;
    assert_eq!(
        fx.connector().config_nonsecret["receiveStart"]["done"],
        false
    );

    let fx = fx.restart().await;
    *fx.messenger.on_poll.lock().expect("hook") = None;
    for n in 0..2 {
        fx.messenger
            .push_text(845 + n, CHANNEL_OWNER, 545 + n, "new");
    }
    fx.receive();
    fx.wait_runs(2).await;
    assert_eq!(fx.connector().cursor["offset"], 847);
    assert_eq!(
        fx.connector().config_nonsecret["receiveStart"]["done"],
        true
    );
    fx.finish().await;
}

#[tokio::test]
async fn auto_receive_turned_off_asks_nothing_and_skips_what_came_meanwhile() {
    let fx = ReceiveFixture::start("rx-switch").await;
    bind_channel_bot(fx.h.port(), "bot-channel", true).await;
    fx.receive();
    fx.wait_more_polls(2).await;
    for wrong in [json!("false"), Value::Null, json!(0)] {
        let (st, _, denied) = fx.save_auto_receive(wrong).await;
        assert_eq!(st, StatusCode::BAD_REQUEST, "{denied}");
        assert_eq!(denied["error"]["code"], "invalid_auto_receive", "{denied}");
    }
    let off = fx.switch(false).await;
    assert_eq!(off["autoReceive"], false, "{off}");
    assert_eq!(off["pollingActive"], false, "{off}");
    assert_eq!(off["label"], "Telegram Fake", "{off}");
    assert_eq!(off["hasCredentials"], true, "{off}");
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    let polls = fx.polls();
    fx.push_old(900);
    tokio::time::sleep(std::time::Duration::from_millis(400)).await;
    assert_eq!(fx.polls(), polls);

    fx.switch(true).await;
    fx.wait_offset(901).await;
    fx.messenger
        .push_text(901, CHANNEL_OWNER, 601, "switched on");
    fx.wait_runs(1).await;
    fx.finish().await;
}

#[tokio::test]
async fn auto_receive_stops_for_a_paused_connector_and_estop_but_loses_nothing() {
    let fx = ReceiveFixture::start("rx-stops").await;
    let p = fx.h.port();
    bind_channel_bot(p, "bot-channel", true).await;
    fx.receive();
    fx.wait_more_polls(2).await;
    let estop = async |active: bool| {
        let (st, _, resp) = req_json(
            p,
            "POST",
            "/api/bots/estop",
            Some(json!({ "active": active })),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{resp}");
    };
    set_telegram_state(&fx.h.db(), "paused");
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    let polls = fx.polls();
    fx.messenger
        .push_text(950, CHANNEL_OWNER, 650, "while paused");
    tokio::time::sleep(std::time::Duration::from_millis(400)).await;
    assert_eq!(fx.polls(), polls);
    set_telegram_state(&fx.h.db(), "connected");
    fx.wait_runs(1).await;

    estop(true).await;
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    let polls = fx.polls();
    fx.messenger
        .push_text(951, CHANNEL_OWNER, 651, "while stopped");
    tokio::time::sleep(std::time::Duration::from_millis(400)).await;
    assert_eq!(fx.polls(), polls);
    estop(false).await;
    fx.h.db()
        .with_conn(|conn| {
            conn.execute(
                "UPDATE bots SET state = 'active' WHERE bot_id = 'bot-channel'",
                [],
            )?;
            Ok(())
        })
        .expect("bot active after estop");
    fx.wait_runs(2).await;
    fx.finish().await;
}

#[tokio::test]
async fn auto_receive_takes_a_smaller_update_number_after_a_quiet_day() {
    let fx = ReceiveFixture::start("rx-quiet").await;
    bind_channel_bot(fx.h.port(), "bot-channel", true).await;
    fx.receive();
    fx.wait_more_polls(2).await;
    fx.messenger
        .push_text(5_000, CHANNEL_OWNER, 700, "before the quiet");
    fx.wait_runs(1).await;
    fx.h.db()
        .with_conn(|conn| {
            conn.execute(
                "UPDATE external_connectors \
                 SET cursor_json = json_set(cursor_json, '$.lastUpdateAt', ?1) \
                 WHERE id = 'telegram'",
                [now_millis() - 25 * 60 * 60_000],
            )?;
            Ok(())
        })
        .expect("quiet day");
    wait_until("offset forgotten", || {
        fx.connector().cursor["offset"].is_null()
    })
    .await;
    fx.messenger
        .push_text(12, CHANNEL_OWNER, 701, "after the quiet");
    fx.wait_runs(2).await;
    assert_eq!(fx.connector().cursor["offset"], 13);
    fx.finish().await;
}

#[tokio::test]
async fn auto_receive_starts_as_soon_as_a_bot_is_bound_or_the_switch_is_turned_on() {
    let fx = ReceiveFixture::start("rx-at-once").await;
    let a_minute = std::time::Duration::from_secs(60);
    fx.h.server
        .set_test_telegram_receive_interval(Some(a_minute));
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    fx.push_old(300);
    bind_channel_bot(fx.h.port(), "bot-channel", true).await;
    fx.wait_offset(301).await;

    fx.switch(false).await;
    fx.push_old(301);
    fx.switch(true).await;
    fx.wait_offset(302).await;
    assert!(channel_jobs(&fx.h.db()).is_empty());
    fx.finish().await;
}

#[tokio::test]
async fn auto_receive_turned_off_for_the_whole_server_leaves_the_manual_sync_as_it_was() {
    let fx = ReceiveFixture::start("rx-server-off").await;
    let p = fx.h.port();
    bind_channel_bot(p, "bot-channel", true).await;
    for n in 0..3 {
        fx.messenger
            .push_text(400 + n, CHANNEL_OWNER, 210 + n, "waiting");
    }
    let (_, _, list) = req_json(p, "GET", "/api/channels/connectors", None).await;
    assert_eq!(list["connectors"][0]["autoReceive"], true, "{list}");
    assert_eq!(list["connectors"][0]["pollingActive"], false, "{list}");
    assert_eq!(fx.polls(), 0);
    let (st, _, synced) = req_json(p, "POST", "/api/connectors/telegram/sync", None).await;
    assert_eq!(st, StatusCode::OK, "{synced}");
    assert_eq!(synced["delivery"]["queued"], 3, "{synced}");
    assert_eq!(synced["cursor"]["offset"], 403, "{synced}");
    fx.finish().await;
}

#[tokio::test]
async fn auto_receive_shows_why_a_text_is_waiting_until_it_is_taken() {
    let fx = ReceiveFixture::start("rx-waiting").await;
    bind_channel_bot(fx.h.port(), "bot-channel", true).await;
    fx.receive();
    wait_until("first start", || {
        fx.connector().config_nonsecret["receiveStart"]["done"] == true
    })
    .await;
    let set_bot_state = |state: &str| {
        fx.h.db()
            .with_conn(|conn| {
                conn.execute(
                    "UPDATE bots SET state = ?1 WHERE bot_id = 'bot-channel'",
                    [state],
                )?;
                Ok(())
            })
            .expect("bot state");
    };
    set_bot_state("paused");
    fx.messenger.push_text(500, CHANNEL_OWNER, 220, "hello");
    wait_until("the reason", || {
        fx.connector()
            .last_error
            .is_some_and(|told| told.contains("scope_paused"))
    })
    .await;
    assert_eq!(fx.connector().state, "connected");
    let told_at = fx.connector().updated_at;
    fx.wait_more_polls(3).await;
    assert_eq!(fx.connector().updated_at, told_at, "told only once");

    set_bot_state("active");
    fx.wait_runs(1).await;
    assert_eq!(fx.connector().last_error, None);
    fx.finish().await;
}

#[tokio::test]
async fn auto_receive_runs_what_came_after_turning_on_even_before_the_first_answer() {
    let fx = ReceiveFixture::start("rx-gap").await;
    fx.push_old(100);
    fx.push_old(101);
    bind_channel_bot(fx.h.port(), "bot-channel", true).await;
    for n in 102..104 {
        fx.messenger.push_text(n, CHANNEL_OWNER, n, "after binding");
    }
    let updates = Arc::clone(&fx.messenger.updates);
    let pushed = AtomicBool::new(false);
    *fx.messenger.on_poll.lock().expect("hook") = Some(Box::new(move || {
        if !pushed.swap(true, Ordering::Relaxed) {
            let date = now_millis() / 1_000;
            let update = telegram_text(104, CHANNEL_OWNER, 104, "during the request", date);
            updates.lock().expect("updates").push(update);
        }
        StatusCode::OK
    }));
    tokio::time::sleep(std::time::Duration::from_millis(1_200)).await;
    assert_eq!(fx.polls(), 0);
    fx.receive();
    fx.wait_runs(3).await;
    assert_eq!(fx.connector().cursor["offset"], 105);

    fx.stop_receiving().await;
    fx.switch(false).await;
    fx.push_old(105);
    fx.switch(true).await;
    fx.messenger
        .push_text(106, CHANNEL_OWNER, 106, "after switching on");
    tokio::time::sleep(std::time::Duration::from_millis(1_200)).await;
    fx.receive();
    fx.wait_runs(4).await;
    assert_eq!(fx.connector().cursor["offset"], 107);
    fx.finish().await;
}

#[tokio::test]
async fn auto_receive_tells_old_from_new_even_when_the_clocks_differ() {
    for ahead in [3_600, -3_600] {
        let fx = ReceiveFixture::start(&format!("rx-clock{ahead}")).await;
        fx.messenger
            .clock_ahead_secs
            .store(ahead, Ordering::Relaxed);
        let telegram_now = || now_millis() / 1_000 + ahead;
        fx.messenger
            .push_text_at(200, CHANNEL_OWNER, 200, "old", telegram_now() - 60);
        bind_channel_bot(fx.h.port(), "bot-channel", true).await;
        fx.messenger
            .push_text_at(201, CHANNEL_OWNER, 201, "new", telegram_now());
        fx.receive();
        fx.wait_runs(1).await;
        assert_eq!(fx.connector().cursor["offset"], 202, "{ahead}");
        fx.finish().await;
    }
}

#[cfg(unix)]
fn write_scope_checking_provider(path: &std::path::Path) {
    use std::os::unix::fs::PermissionsExt;
    let script = r#"#!/bin/sh
input=$(cat)
case "$input $*" in
  *scope-marker*) ;;
  *) exit 1 ;;
esac
pwd -P >> "$0.calls"
waited=0
while [ -e "$0.hold" ] && [ "$waited" -lt 400 ]; do
  waited=$((waited + 1))
  sleep 0.05
done
[ -e "$0.hold" ] && exit 1
printf '{"type":"result","subtype":"success","result":"reply from claude"}\n'
"#;
    fs::write(path, script).expect("write fake provider");
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).expect("chmod fake provider");
}

#[cfg(unix)]
async fn create_project_bot(fx: &ChannelFixture, bot_id: &str, project: Option<&str>) {
    create_channel_bot(fx.h.port(), bot_id, "claude").await;
    if let Some(project) = project {
        fx.h.db()
            .update_bot(bot_id, &json!({ "projectId": project }))
            .expect("bot project");
    }
    bind_channel_bot(fx.h.port(), bot_id, true).await;
}

#[cfg(unix)]
fn channel_job_outcomes(db: &DeskDb) -> Vec<(String, String, Option<String>)> {
    db.with_conn(|conn| {
        let mut stmt = conn.prepare(
            "SELECT bot_id, status, error_code FROM webhook_bot_wake_jobs \
             WHERE delivery_key LIKE 'channel.%' ORDER BY bot_id, created_at",
        )?;
        let rows = stmt
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    })
    .expect("channel job outcomes")
}

#[cfg(unix)]
async fn wait_for_settled_jobs(db: &DeskDb, expected: usize) {
    wait_until("settled channel jobs", || {
        let jobs = channel_job_outcomes(db);
        jobs.len() == expected
            && jobs
                .iter()
                .all(|(_, status, _)| status == "completed" || status == "failed")
    })
    .await;
}

#[cfg(unix)]
fn completed_job(bot_id: &str) -> (String, String, Option<String>) {
    (bot_id.to_string(), "completed".to_string(), None)
}

#[cfg(unix)]
fn refused_job(bot_id: &str, code: &str) -> (String, String, Option<String>) {
    (
        bot_id.to_string(),
        "failed".to_string(),
        Some(code.to_string()),
    )
}

#[cfg(unix)]
fn queue_again(db: &DeskDb, bot_id: &str) {
    db.with_conn(|conn| {
        conn.execute(
            "UPDATE webhook_bot_wake_jobs SET status = 'pending', lease_owner = NULL, \
             error_code = NULL, claimed_at = NULL, completed_at = NULL WHERE bot_id = ?1",
            [bot_id],
        )?;
        Ok(())
    })
    .expect("queue job again");
}

#[cfg(unix)]
fn reply_card_bots(db: &DeskDb) -> Vec<String> {
    db.with_conn(|conn| {
        let mut stmt = conn.prepare("SELECT bot_id FROM bot_approvals")?;
        let rows = stmt
            .query_map([], |r| r.get(0))?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    })
    .expect("reply cards")
}

#[cfg(unix)]
#[tokio::test]
async fn channel_text_reaches_only_bots_inside_the_sender_projects() {
    let fx = ChannelFixture::start("ch-bot-scope").await;
    let p = fx.h.port();
    seed_board(&fx.h);
    fx.h.server.set_test_webhook_wake_runner(None);
    let fake = fx.h.data_dir.join("fake-claude");
    write_scope_checking_provider(&fake);
    fx.h.server.set_test_provider_bin(Some(fake));
    pair_telegram_sender(
        p,
        CHANNEL_GUEST,
        true,
        json!(["board:read"]),
        json!(["proj-open"]),
    )
    .await;

    create_project_bot(&fx, "bot-hidden", Some("proj-hidden")).await;
    fx.h.db()
        .update_bot("bot-hidden", &json!({ "state": "paused" }))
        .expect("pause bot");
    for (id, text) in [("1", "scope-marker first"), ("2", "/board")] {
        let (st, _, denied) = fx.inbound(CHANNEL_GUEST, Some(id), text).await;
        assert_eq!(st, StatusCode::FORBIDDEN, "{text}: {denied}");
        assert_eq!(
            denied["error"]["code"], "insufficient_channel_scope",
            "{text}: {denied}"
        );
    }
    fx.messenger
        .push_text(701, CHANNEL_GUEST, 3, "scope-marker second");
    let synced = fx.sync().await;
    assert_eq!(synced["delivery"]["queued"], 0, "{synced}");
    assert_eq!(synced["delivery"]["skipped"], 1, "{synced}");
    assert!(channel_job_outcomes(&fx.h.db()).is_empty());

    fx.h.db()
        .update_bot("bot-hidden", &json!({ "state": "active" }))
        .expect("resume bot");
    create_project_bot(&fx, "bot-open", Some("proj-open")).await;
    create_project_bot(&fx, "bot-free", None).await;
    let (st, _, sent) = fx
        .inbound(CHANNEL_GUEST, Some("4"), "scope-marker third")
        .await;
    assert_eq!(st, StatusCode::OK, "{sent}");
    let mut queued: Vec<&str> = sent["delivery"]["bots"]
        .as_array()
        .expect("bots")
        .iter()
        .filter_map(Value::as_str)
        .collect();
    queued.sort_unstable();
    assert_eq!(queued, ["bot-free", "bot-open"], "{sent}");
    wait_for_settled_jobs(&fx.h.db(), 2).await;
    fx.messenger
        .push_text(702, CHANNEL_GUEST, 5, "scope-marker fourth");
    let synced = fx.sync().await;
    assert_eq!(synced["delivery"]["queued"], 1, "{synced}");
    wait_for_settled_jobs(&fx.h.db(), 4).await;
    assert_eq!(
        channel_job_outcomes(&fx.h.db()),
        [
            completed_job("bot-free"),
            completed_job("bot-free"),
            completed_job("bot-open"),
            completed_job("bot-open"),
        ]
    );
    fx.h.shutdown().await;
}

#[cfg(unix)]
#[tokio::test]
async fn queued_channel_text_is_checked_again_before_it_runs() {
    let fx = ChannelFixture::start("ch-recheck").await;
    let p = fx.h.port();
    seed_board(&fx.h);
    let guest = pair_telegram_sender(
        p,
        CHANNEL_GUEST,
        true,
        json!(["board:read"]),
        json!(["proj-open"]),
    )
    .await;
    create_project_bot(&fx, "bot-open", Some("proj-open")).await;
    create_project_bot(&fx, "bot-free", None).await;
    let (st, _, sent) = fx.inbound(CHANNEL_GUEST, Some("1"), "scope-marker").await;
    assert_eq!(st, StatusCode::OK, "{sent}");
    wait_for_settled_jobs(&fx.h.db(), 2).await;

    fx.h.server.set_test_webhook_wake_runner(None);
    let fake = fx.h.data_dir.join("fake-claude");
    write_scope_checking_provider(&fake);
    fx.h.server.set_test_provider_bin(Some(fake.clone()));
    fx.h.db()
        .update_bot("bot-open", &json!({ "projectId": "proj-hidden" }))
        .expect("move bot");
    queue_again(&fx.h.db(), "bot-free");
    queue_again(&fx.h.db(), "bot-open");
    fx.h.server.notify_webhook_wake_worker();
    wait_for_settled_jobs(&fx.h.db(), 2).await;
    assert_eq!(
        channel_job_outcomes(&fx.h.db()),
        [
            completed_job("bot-free"),
            refused_job("bot-open", "insufficient_channel_scope"),
        ]
    );

    assert!(fx.h.db().revoke_channel_pairing(&guest).expect("revoke"));
    queue_again(&fx.h.db(), "bot-free");
    fx.h.server.notify_webhook_wake_worker();
    wait_for_settled_jobs(&fx.h.db(), 2).await;
    assert_eq!(
        channel_job_outcomes(&fx.h.db()),
        [
            refused_job("bot-free", "sender_not_paired"),
            refused_job("bot-open", "insufficient_channel_scope"),
        ]
    );
    assert_eq!(reply_card_bots(&fx.h.db()), ["bot-free"]);
    let calls = fs::read_to_string(fake.with_extension("calls")).expect("model calls");
    assert!(!calls.contains("proj-hidden"), "{calls}");
    fx.h.shutdown().await;
}

#[cfg(unix)]
#[tokio::test]
async fn reply_card_is_not_created_when_the_pairing_ends_during_the_answer() {
    let fx = ChannelFixture::start("ch-midturn").await;
    let guest = pair_telegram_sender(
        fx.h.port(),
        CHANNEL_GUEST,
        true,
        json!(["board:read"]),
        Value::Null,
    )
    .await;
    create_project_bot(&fx, "bot-channel", None).await;
    fx.h.server.set_test_webhook_wake_runner(None);
    let fake = fx.h.data_dir.join("fake-claude");
    write_scope_checking_provider(&fake);
    fs::write(fake.with_extension("hold"), "").expect("hold the answer");
    fx.h.server.set_test_provider_bin(Some(fake.clone()));
    let (st, _, sent) = fx.inbound(CHANNEL_GUEST, Some("1"), "scope-marker").await;
    assert_eq!(st, StatusCode::OK, "{sent}");
    wait_until("the model call", || fake.with_extension("calls").exists()).await;
    assert!(fx.h.db().revoke_channel_pairing(&guest).expect("revoke"));
    fs::remove_file(fake.with_extension("hold")).expect("release the answer");
    wait_for_settled_jobs(&fx.h.db(), 1).await;
    assert_eq!(
        channel_job_outcomes(&fx.h.db()),
        [refused_job("bot-channel", "sender_not_paired")]
    );
    assert!(reply_card_bots(&fx.h.db()).is_empty());
    fx.h.shutdown().await;
}

#[tokio::test]
async fn resolving_a_script_by_ticket_emits_and_broadcasts_approval_events() {
    let h = Harness::start("script-ticket-events").await;
    let p = h.port();
    let db = h.db();

    let (st, _, bot_resp) = req_json(
        p,
        "POST",
        "/api/bots",
        Some(json!({
            "name": "Ticket Event Bot",
            "domain": "inbox",
            "role": "ops",
            "provider": "claude",
            "model": "sonnet",
            "systemPrompt": "Handle script approvals",
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{bot_resp}");
    let bot_id = bot_resp["bot"]["botId"]
        .as_str()
        .or_else(|| bot_resp["botId"].as_str())
        .expect("botId")
        .to_string();

    let deny_approval_id = "appr-evt-deny";
    let deny_run_id = "run-evt-deny";
    let approve_approval_id = "appr-evt-approve";
    let approve_run_id = "run-evt-approve";
    let action_id = "skill_script:sk-script";
    let payload_sha = "a".repeat(64);
    let now = now_millis();

    let policy_epoch: i64 = db
        .with_conn(|conn| {
            let epoch: i64 = conn.query_row(
                "SELECT policy_epoch FROM bots WHERE bot_id = ?1",
                [&bot_id],
                |r| r.get(0),
            )?;
            for (run_id, approval_id) in [
                (deny_run_id, deny_approval_id),
                (approve_run_id, approve_approval_id),
            ] {
                conn.execute(
                    "INSERT INTO bot_runs (run_id, bot_id, domain, chain_id, root_principal, taint, authority_ceiling, policy_epoch, state, token_budget, created_at, updated_at) \
                     VALUES (?1, ?2, 'inbox', ?3, 'owner', 0, 2, ?4, 'WAITING_APPROVAL', 1000, ?5, ?5)",
                    af_desk_db::rusqlite::params![run_id, &bot_id, format!("chain-{run_id}"), epoch, now],
                )?;
                conn.execute(
                    "INSERT INTO bot_approvals (approval_id, bot_id, run_id, action_id, action_class, reversible, tainted, payload_sha256, policy_epoch, status, created_at, expires_at) \
                     VALUES (?1, ?2, ?3, ?4, 'write_scoped', 0, 1, ?5, ?6, 'pending', ?7, ?8)",
                    af_desk_db::rusqlite::params![
                        approval_id,
                        &bot_id,
                        run_id,
                        action_id,
                        &payload_sha,
                        epoch,
                        now,
                        now + 600_000,
                    ],
                )?;
            }
            Ok(epoch)
        })
        .expect("seed script approval rows");

    let mut upgrade = format!("ws://127.0.0.1:{p}/ws")
        .into_client_request()
        .expect("ws request");
    upgrade.headers_mut().insert(
        "authorization",
        format!("Bearer {TOKEN}").parse().expect("auth header"),
    );
    let (mut screen, _) = tokio_tungstenite::connect_async(upgrade)
        .await
        .expect("connect ws");
    let wait = std::time::Duration::from_secs(10);
    tokio::time::timeout(wait, screen.next())
        .await
        .expect("first frame")
        .expect("open socket")
        .expect("readable frame");

    let (st, _, issued_deny) = req_json(
        p,
        "POST",
        "/api/bots/tickets/issue",
        Some(json!({
            "approvalId": deny_approval_id,
            "action": "deny",
            "payloadSha256": &payload_sha,
            "policyEpoch": policy_epoch,
            "channel": "mobile",
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{issued_deny}");
    let deny_ticket = issued_deny["ticket"].clone();

    let (st, _, deny_res) = req_json(
        p,
        "POST",
        "/api/bots/tickets/dispatch",
        Some(json!({
            "kind": "ticket",
            "ticket": deny_ticket.clone(),
            "reason": "  blocked by reviewer  ",
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{deny_res}");
    assert_eq!(deny_res["status"], "denied", "{deny_res}");

    let (reuse_st, _, reuse_body) = req_json(
        p,
        "POST",
        "/api/bots/tickets/dispatch",
        Some(json!({ "kind": "ticket", "ticket": deny_ticket })),
    )
    .await;
    assert_eq!(reuse_st, StatusCode::CONFLICT, "{reuse_body}");
    assert_eq!(reuse_body["error"]["code"], "ticket_already_consumed");

    let (st, _, issued_approve) = req_json(
        p,
        "POST",
        "/api/bots/tickets/issue",
        Some(json!({
            "approvalId": approve_approval_id,
            "action": "approve",
            "payloadSha256": &payload_sha,
            "policyEpoch": policy_epoch,
            "channel": "mobile",
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{issued_approve}");
    let approve_ticket = issued_approve["ticket"].clone();

    let (st, _, approve_res) = req_json(
        p,
        "POST",
        "/api/bots/tickets/dispatch",
        Some(json!({ "kind": "ticket", "ticket": approve_ticket.clone() })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{approve_res}");
    assert_eq!(approve_res["status"], "approved", "{approve_res}");

    let (reuse_ok_st, _, reuse_ok_body) = req_json(
        p,
        "POST",
        "/api/bots/tickets/dispatch",
        Some(json!({ "kind": "ticket", "ticket": approve_ticket })),
    )
    .await;
    assert_eq!(reuse_ok_st, StatusCode::CONFLICT, "{reuse_ok_body}");
    assert_eq!(reuse_ok_body["error"]["code"], "ticket_already_consumed");

    let mut events: Vec<Value> = Vec::new();
    while !events.iter().any(|ev| ev["type"] == "bot.approval.denied")
        || !events
            .iter()
            .any(|ev| ev["type"] == "bot.approval.approved")
    {
        let frame = tokio::time::timeout(wait, screen.next())
            .await
            .expect("approval events reach subscriber")
            .expect("open socket")
            .expect("readable frame");
        if let Message::Text(text) = frame {
            let frame: Value = serde_json::from_str(&text).expect("json frame");
            if frame["type"] == "events" {
                events.extend(frame["events"].as_array().expect("events").iter().cloned());
            }
        }
    }

    let ws_denied: Vec<&Value> = events
        .iter()
        .filter(|ev| ev["type"] == "bot.approval.denied")
        .collect();
    assert_eq!(ws_denied.len(), 1, "{events:?}");
    let ws_denied_payload = &ws_denied[0]["payload"];
    assert_eq!(ws_denied_payload["approvalId"], deny_approval_id);
    assert_eq!(ws_denied_payload["botId"], bot_id);
    assert_eq!(ws_denied_payload["runId"], deny_run_id);
    assert_eq!(ws_denied_payload["actionId"], action_id);
    assert_eq!(ws_denied_payload["reason"], "blocked by reviewer");
    let deny_actor = ws_denied_payload["actor"].as_str().expect("actor");
    assert!(!deny_actor.is_empty());

    let ws_approved: Vec<&Value> = events
        .iter()
        .filter(|ev| ev["type"] == "bot.approval.approved")
        .collect();
    assert_eq!(ws_approved.len(), 1, "{events:?}");
    let ws_approved_payload = &ws_approved[0]["payload"];
    assert_eq!(ws_approved_payload["approvalId"], approve_approval_id);
    assert_eq!(ws_approved_payload["botId"], bot_id);
    assert_eq!(ws_approved_payload["runId"], approve_run_id);
    assert_eq!(ws_approved_payload["actionId"], action_id);
    assert_eq!(ws_approved_payload["approvedBy"], deny_actor);

    let stored_denied: Vec<String> = db
        .with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT payload FROM events WHERE type = 'bot.approval.denied' ORDER BY seq",
            )?;
            let rows = stmt
                .query_map([], |r| r.get::<_, String>(0))?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(rows)
        })
        .expect("query bot.approval.denied events");
    assert_eq!(stored_denied.len(), 1, "{stored_denied:?}");
    let denied_payload: Value = serde_json::from_str(&stored_denied[0]).expect("parse payload");
    assert_eq!(denied_payload["approvalId"], deny_approval_id);
    assert_eq!(denied_payload["botId"], bot_id);
    assert_eq!(denied_payload["runId"], deny_run_id);
    assert_eq!(denied_payload["actionId"], action_id);
    assert_eq!(denied_payload["reason"], "blocked by reviewer");
    assert_eq!(denied_payload["actor"], deny_actor);

    let stored_approved: Vec<String> = db
        .with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT payload FROM events WHERE type = 'bot.approval.approved' ORDER BY seq",
            )?;
            let rows = stmt
                .query_map([], |r| r.get::<_, String>(0))?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(rows)
        })
        .expect("query bot.approval.approved events");
    assert_eq!(stored_approved.len(), 1, "{stored_approved:?}");
    let approved_payload: Value = serde_json::from_str(&stored_approved[0]).expect("parse payload");
    assert_eq!(approved_payload["approvalId"], approve_approval_id);
    assert_eq!(approved_payload["botId"], bot_id);
    assert_eq!(approved_payload["runId"], approve_run_id);
    assert_eq!(approved_payload["actionId"], action_id);
    assert_eq!(approved_payload["approvedBy"], deny_actor);

    drop(db);
    h.shutdown().await;
}
