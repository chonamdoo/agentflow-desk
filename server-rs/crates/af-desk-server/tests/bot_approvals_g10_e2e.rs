#![forbid(unsafe_code)]

use std::fs;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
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

fn action_ids(card: &Value) -> Vec<&str> {
    card["actions"]
        .as_array()
        .expect("card actions")
        .iter()
        .map(|action| action["action"].as_str().expect("action"))
        .collect()
}

#[tokio::test]
async fn a_stopped_run_offers_only_cancel_whatever_the_provider_while_other_cards_stay_answerable()
{
    let h = Harness::start("stopped-any-provider").await;
    let p = h.port();
    for (index, provider) in [Some("codex"), Some("provider-not-seen-before"), None]
        .into_iter()
        .enumerate()
    {
        let mut bot = json!({
            "slug": format!("stopped-{index}"),
            "displayName": format!("Stopped {index}"),
            "role": "ops"
        });
        if let Some(provider) = provider {
            bot["agentHarness"] = json!(provider);
        }
        let (st, created) = req_json(p, "POST", "/api/bots", Some(bot)).await;
        assert_eq!(st, StatusCode::CREATED, "{created}");
        let bot_id = created["bot"]["botId"]
            .as_str()
            .or_else(|| created["botId"].as_str())
            .expect("botId")
            .to_string();
        let stopped = format!("run-stopped-{index}");
        let unrecorded = format!("run-unrecorded-{index}");
        let waiting = format!("run-waiting-{index}");
        let now = now_millis();
        h.db()
            .with_conn(|conn| {
                for (run_id, state) in [
                    (&stopped, "NEEDS_YOU"),
                    (&unrecorded, "NEEDS_YOU"),
                    (&waiting, "WAITING_APPROVAL"),
                ] {
                    conn.execute(
                        "INSERT INTO bot_runs (run_id, bot_id, domain, chain_id, root_principal, taint, authority_ceiling, policy_epoch, state, token_budget, created_at, updated_at) \
                         VALUES (?1, ?2, 'inbox', ?1, 'owner', 0, 2, 1, ?3, 1000, ?4, ?4)",
                        af_desk_db::rusqlite::params![run_id, &bot_id, state, now],
                    )?;
                }
                Ok(())
            })
            .expect("seed runs");
        let mut approvals = Vec::new();
        for (run_id, action_class) in [(&stopped, "resume_run"), (&waiting, "write_scoped")] {
            let (st, approval) = req_json(
                p,
                "POST",
                &format!("/api/bots/{bot_id}/approvals"),
                Some(json!({
                    "runId": run_id,
                    "stepId": format!("step-{run_id}"),
                    "actionClass": action_class,
                    "tool": "schedule.pick",
                    "target": "weekly-digest",
                    "questionOptions": ["오전 9시", "오후 2시"]
                })),
            )
            .await;
            assert_eq!(st, StatusCode::CREATED, "{approval}");
            approvals.push(approval);
        }

        let (st, listed) = req_json(p, "GET", "/api/bots/approvals", None).await;
        assert_eq!(st, StatusCode::OK, "{listed}");
        let card = |run_id: &str| {
            listed["cards"]
                .as_array()
                .expect("cards")
                .iter()
                .find(|card| card["runId"] == run_id)
                .unwrap_or_else(|| panic!("card for {run_id}: {listed}"))
        };
        assert_eq!(action_ids(card(&stopped)), ["deny"], "{provider:?}");
        assert_eq!(action_ids(card(&unrecorded)), ["deny"], "{provider:?}");
        assert_eq!(
            action_ids(card(&waiting)),
            ["approve", "deny"],
            "{provider:?}"
        );

        let answer = |selected: &str| {
            json!({
                "kind": "answer",
                "botId": bot_id,
                "runId": stopped,
                "selectedOption": selected,
                "approvalId": approvals[0]["approvalId"],
                "payloadSha256": approvals[0]["payloadSha256"],
                "policyEpoch": approvals[0]["policyEpoch"]
            })
        };
        let dispatch = "/api/bots/tickets/dispatch";
        let (st, refused) = req_json(p, "POST", dispatch, Some(answer("오전 9시"))).await;
        assert_eq!(st, StatusCode::CONFLICT, "{provider:?}: {refused}");
        assert_eq!(refused["error"]["code"], "action_unavailable");
        let (st, cancelled) = req_json(p, "POST", dispatch, Some(answer("cancel"))).await;
        assert_eq!(st, StatusCode::OK, "{provider:?}: {cancelled}");
        assert_eq!(cancelled["status"], "CANCELLED");

        let waiting_id = approvals[1]["approvalId"].as_str().expect("approvalId");
        let (st, approved) = req_json(
            p,
            "POST",
            &format!("/api/bots/{bot_id}/approvals/{waiting_id}/approve"),
            Some(json!({})),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{provider:?}: {approved}");
    }
    h.shutdown().await;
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
    assert_eq!(st, StatusCode::CONFLICT, "{good_opt}");
    assert_eq!(good_opt["error"]["code"], "action_unavailable");

    let (st, still_waiting) = req_json(p, "GET", "/api/bots/approvals", None).await;
    assert_eq!(st, StatusCode::OK, "{still_waiting}");
    assert_eq!(still_waiting["cards"].as_array().unwrap().len(), 2);

    let (st, denied_q1) = req_json(
        p,
        "POST",
        &format!("/api/bots/{bot_id}/approvals/{ny_aid}/deny"),
        Some(json!({ "reason": "operator_cancelled" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{denied_q1}");
    assert_eq!(denied_q1["status"], "denied");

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

#[tokio::test]
async fn session_question_validation_isolation_and_rights_e2e() {
    let h = Harness::start("g10-session-q-val").await;
    let p = h.port();
    let db = h.db();

    let (st, sess_a_resp) = req_json(
        p,
        "POST",
        "/api/sessions",
        Some(json!({
            "title": "Question Validation Session A",
            "provider": "claude",
            "role": "agent"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{sess_a_resp}");
    let sid_a = sess_a_resp["session"]["id"].as_str().unwrap().to_string();

    let (st, sess_b_resp) = req_json(
        p,
        "POST",
        "/api/sessions",
        Some(json!({
            "title": "Question Validation Session B",
            "provider": "claude",
            "role": "agent"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{sess_b_resp}");
    let sid_b = sess_b_resp["session"]["id"].as_str().unwrap().to_string();

    let q1_data = json!({
        "id": "item-q-a1",
        "kind": "user_question",
        "requestId": "req-q-a1",
        "status": "in_progress",
        "questions": [
            {
                "id": "config_mode",
                "question": "기존 설정을 유지할까요?",
                "options": [
                    { "id": "keep", "label": "유지" },
                    { "id": "change", "label": "변경" }
                ],
                "allowCustom": true
            },
            {
                "id": "rollout_scope",
                "question": "적용 범위는?",
                "options": [
                    { "id": "local", "label": "로컬" },
                    { "id": "all", "label": "전체" }
                ],
                "allowCustom": false
            }
        ]
    })
    .to_string();

    let q2_data = json!({
        "id": "item-q-a2",
        "kind": "user_question",
        "requestId": "req-q-a2",
        "status": "in_progress",
        "questions": [
            {
                "id": "confirm_mode",
                "question": "두 번째 질문",
                "options": [
                    { "id": "keep", "label": "유지" },
                    { "id": "change", "label": "변경" }
                ],
                "allowCustom": false
            }
        ]
    })
    .to_string();

    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO threads (session_id, id, created_at) VALUES (?1, 'th-q-a', '2026-12-07T00:00:00Z')",
            [&sid_a],
        )?;
        conn.execute(
            "INSERT INTO turns (session_id, id, thread_id, status, started_at) VALUES (?1, 'tu-q-a', 'th-q-a', 'running', '2026-12-07T00:00:00Z')",
            [&sid_a],
        )?;
        conn.execute(
            "INSERT INTO items (session_id, id, thread_id, turn_id, position, kind, status, data, created_at, updated_at) \
             VALUES (?1, 'item-q-a1', 'th-q-a', 'tu-q-a', 1, 'user_question', 'in_progress', ?2, '2026-12-07T00:00:00Z', '2026-12-07T00:00:00Z')",
            af_desk_db::rusqlite::params![&sid_a, &q1_data],
        )?;
        conn.execute(
            "INSERT INTO items (session_id, id, thread_id, turn_id, position, kind, status, data, created_at, updated_at) \
             VALUES (?1, 'item-q-a2', 'th-q-a', 'tu-q-a', 2, 'user_question', 'in_progress', ?2, '2026-12-07T00:00:01Z', '2026-12-07T00:00:01Z')",
            af_desk_db::rusqlite::params![&sid_a, &q2_data],
        )?;
        conn.execute(
            "INSERT INTO inbox_items (id, kind, status, priority, notify, title, body, session_id, thread_id, item_id, request_id, created_at, updated_at) \
             VALUES ('inb-q-a1', 'question', 'open', 'high', 'needs_you', '설정 변경', '기존 설정을 유지할까요?', ?1, 'th-q-a', 'item-q-a1', 'req-q-a1', '2026-12-07T00:00:00Z', '2026-12-07T00:00:00Z')",
            [&sid_a],
        )?;
        conn.execute(
            "INSERT INTO inbox_items (id, kind, status, priority, notify, title, body, session_id, thread_id, item_id, request_id, created_at, updated_at) \
             VALUES ('inb-q-a2', 'question', 'open', 'high', 'needs_you', '두 번째 질문', '유지/변경', ?1, 'th-q-a', 'item-q-a2', 'req-q-a2', '2026-12-07T00:00:01Z', '2026-12-07T00:00:01Z')",
            [&sid_a],
        )?;
        conn.execute(
            "INSERT INTO inbox_items (id, kind, status, priority, notify, title, body, session_id, request_id, created_at, updated_at) \
             VALUES ('af:proj:card-1', 'question', 'open', 'high', 'needs_you', 'AF Managed', 'Managed by af', ?1, 'req-af-1', '2026-12-07T00:00:02Z', '2026-12-07T00:00:02Z')",
            [&sid_a],
        )?;
        conn.execute(
            "INSERT INTO inbox_items (id, kind, status, priority, notify, title, body, session_id, request_id, created_at, updated_at) \
             VALUES ('inb-appr-a1', 'approval', 'open', 'high', 'needs_you', 'Legacy Approval', 'Allow command', ?1, 'req-appr-a1', '2026-12-07T00:00:03Z', '2026-12-07T00:00:03Z')",
            [&sid_a],
        )?;
        conn.execute(
            "INSERT INTO inbox_items (id, kind, status, priority, notify, title, body, session_id, request_id, created_at, updated_at) \
             VALUES ('inb-triage-a1', 'triage', 'open', 'normal', 'automation', 'Triage', 'Not a request', ?1, 'req-triage-a1', '2026-12-07T00:00:04Z', '2026-12-07T00:00:04Z')",
            [&sid_a],
        )?;
        conn.execute(
            "INSERT INTO inbox_items (id, kind, status, priority, notify, title, body, session_id, request_id, created_at, updated_at) \
             VALUES ('inb-q-b1', 'question', 'open', 'high', 'needs_you', 'Other Session Q', 'Other session', ?1, 'req-q-b1', '2026-12-07T00:00:05Z', '2026-12-07T00:00:05Z')",
            [&sid_b],
        )?;
        Ok(())
    })
    .expect("seed questions");

    let respond_a = format!("/api/sessions/{sid_a}/respond");

    let invalid_cases = [
        (
            json!({ "requestId": "", "response": { "kind": "answer", "answers": { "config_mode": ["keep"], "rollout_scope": ["local"] } } }),
            StatusCode::BAD_REQUEST,
            "invalid_request",
        ),
        (
            json!({ "requestId": " req-q-a1", "response": { "kind": "answer", "answers": { "config_mode": ["keep"], "rollout_scope": ["local"] } } }),
            StatusCode::BAD_REQUEST,
            "invalid_request",
        ),
        (
            json!({ "requestId": "req\nq", "response": { "kind": "answer", "answers": { "config_mode": ["keep"], "rollout_scope": ["local"] } } }),
            StatusCode::BAD_REQUEST,
            "invalid_request",
        ),
        (
            json!({ "requestId": "req-q-a1", "response": "not-an-object" }),
            StatusCode::BAD_REQUEST,
            "invalid_request",
        ),
        (
            json!({ "requestId": "req-q-a1", "response": { "kind": "answer", "answers": {} } }),
            StatusCode::BAD_REQUEST,
            "invalid_question_answer",
        ),
        (
            json!({ "requestId": "req-q-a1", "response": { "kind": "answer", "answers": { "config_mode": [], "rollout_scope": ["local"] } } }),
            StatusCode::BAD_REQUEST,
            "invalid_question_answer",
        ),
        (
            json!({ "requestId": "req-q-a1", "response": { "kind": "answer", "answers": { "config_mode": ["   \n  "], "rollout_scope": ["local"] } } }),
            StatusCode::BAD_REQUEST,
            "invalid_question_answer",
        ),
        (
            json!({ "requestId": "req-q-a1", "response": { "kind": "answer", "answers": { "config_mode": ["keep"] } } }),
            StatusCode::BAD_REQUEST,
            "invalid_question_answer",
        ),
        (
            json!({ "requestId": "req-q-a1", "response": { "kind": "answer", "answers": { "config_mode": ["keep"], "rollout_scope": ["local"], "extra": ["x"] } } }),
            StatusCode::BAD_REQUEST,
            "invalid_question_answer",
        ),
        (
            json!({ "requestId": "req-q-a1", "response": { "kind": "answer", "answers": { "config_mode": ["keep"], "rollout_scope": ["직접 입력"] } } }),
            StatusCode::BAD_REQUEST,
            "invalid_question_answer",
        ),
        (
            json!({ "requestId": "req-q-a1", "response": { "kind": "answer", "answers": { "config_mode": ["keep"], "rollout_scope": ["로컬"] } } }),
            StatusCode::BAD_REQUEST,
            "invalid_question_answer",
        ),
        (
            json!({ "requestId": "req-q-a1", "response": { "kind": "answer", "answers": { "config_mode": ["keep"], "rollout_scope": ["staging"] } } }),
            StatusCode::BAD_REQUEST,
            "invalid_question_answer",
        ),
        (
            json!({ "requestId": "req-q-a1", "response": { "kind": "answer", "answers": { "config_mode": ["keep"], "rollout_scope": ["local", "all"] } } }),
            StatusCode::BAD_REQUEST,
            "invalid_question_answer",
        ),
        (
            json!({ "requestId": "req-q-a1", "response": { "kind": "approval", "decision": "allow_once" } }),
            StatusCode::BAD_REQUEST,
            "invalid_runtime_response",
        ),
        (
            json!({ "requestId": "req-appr-a1", "response": { "kind": "answer", "answers": { "default": ["approve"] } } }),
            StatusCode::BAD_REQUEST,
            "invalid_runtime_response",
        ),
        (
            json!({ "requestId": "req-q-b1", "response": { "kind": "answer", "answers": { "default": ["keep"] } } }),
            StatusCode::NOT_FOUND,
            "request_not_found",
        ),
        (
            json!({ "requestId": "req-missing", "response": { "kind": "answer", "answers": { "default": ["keep"] } } }),
            StatusCode::NOT_FOUND,
            "request_not_found",
        ),
        (
            json!({ "requestId": "req-af-1", "response": { "kind": "answer", "answers": { "default": ["keep"] } } }),
            StatusCode::CONFLICT,
            "af_inbox_read_only",
        ),
        (
            json!({ "requestId": "req-triage-a1", "response": { "kind": "cancel" } }),
            StatusCode::CONFLICT,
            "unsupported_inbox_kind",
        ),
    ];

    for (payload, expected_st, expected_code) in invalid_cases {
        let (st, resp) = req_json(p, "POST", &respond_a, Some(payload.clone())).await;
        assert_eq!(st, expected_st, "payload={payload} resp={resp}");
        assert_eq!(
            resp["error"]["code"], expected_code,
            "payload={payload} resp={resp}"
        );
    }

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
            "deviceId": "dev-ro-q-val",
            "deviceName": "dev-ro-q-val",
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

    let (st, ro_resp) = send_raw(
        p,
        "POST",
        &respond_a,
        Some(ro_token),
        &[],
        Some(json!({
            "requestId": "req-q-a1",
            "response": {
                "kind": "answer",
                "answers": {
                    "config_mode": ["keep"],
                    "rollout_scope": ["local"]
                }
            }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{ro_resp}");

    let responded_count_before: i64 = db
        .with_conn(|conn| {
            conn.query_row(
                "SELECT COUNT(*) FROM events WHERE type = 'session.request.responded'",
                [],
                |r| r.get(0),
            )
            .map_err(Into::into)
        })
        .expect("count events before");
    assert_eq!(responded_count_before, 0);

    let korean_multiline = "기존 설정 유지\n포트만 8080으로 변경";
    let (st, ok_q1) = req_json(
        p,
        "POST",
        &respond_a,
        Some(json!({
            "requestId": "req-q-a1",
            "response": {
                "kind": "answer",
                "answers": {
                    "config_mode": [korean_multiline],
                    "rollout_scope": ["local"]
                }
            }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{ok_q1}");
    assert_eq!(ok_q1["settledInboxCount"], 1);
    assert_eq!(ok_q1["idempotentReplay"], false);
    assert_eq!(ok_q1["runtimeResumed"], false);
    assert_eq!(ok_q1["status"], "resolved");

    db.with_conn(|conn| {
        let (st_a1, res_a1): (String, String) = conn.query_row(
            "SELECT status, resolution FROM inbox_items WHERE id = 'inb-q-a1'",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        assert_eq!(st_a1, "resolved");
        let parsed_res: Value = serde_json::from_str(&res_a1).expect("parse res");
        assert_eq!(
            parsed_res,
            json!({
                "kind": "answer",
                "answers": {
                    "config_mode": [korean_multiline],
                    "rollout_scope": ["local"]
                }
            })
        );

        let (item_st, item_data): (String, String) = conn.query_row(
            "SELECT status, data FROM items WHERE session_id = ?1 AND id = 'item-q-a1'",
            [&sid_a],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        assert_eq!(item_st, "completed");
        let parsed_item: Value = serde_json::from_str(&item_data).expect("parse item");
        assert_eq!(
            parsed_item["answers"],
            json!({
                "config_mode": [korean_multiline],
                "rollout_scope": ["local"]
            })
        );

        let st_a2: String = conn.query_row(
            "SELECT status FROM inbox_items WHERE id = 'inb-q-a2'",
            [],
            |r| r.get(0),
        )?;
        assert_eq!(st_a2, "open");

        let st_b1: String = conn.query_row(
            "SELECT status FROM inbox_items WHERE id = 'inb-q-b1'",
            [],
            |r| r.get(0),
        )?;
        assert_eq!(st_b1, "open");

        let st_af: String = conn.query_row(
            "SELECT status FROM inbox_items WHERE id = 'af:proj:card-1'",
            [],
            |r| r.get(0),
        )?;
        assert_eq!(st_af, "open");
        Ok(())
    })
    .expect("verify db state after q1");

    let (st, ok_appr) = req_json(
        p,
        "POST",
        &respond_a,
        Some(json!({
            "requestId": "req-appr-a1",
            "response": {
                "kind": "approval",
                "decision": "allow_once",
                "decidedBy": "user"
            }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{ok_appr}");
    assert_eq!(ok_appr["settledInboxCount"], 1);
    assert_eq!(ok_appr["status"], "resolved");

    let (st, ok_cancel) = req_json(
        p,
        "POST",
        &respond_a,
        Some(json!({
            "requestId": "req-q-a2",
            "response": { "kind": "cancel" }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{ok_cancel}");
    assert_eq!(ok_cancel["settledInboxCount"], 1);
    assert_eq!(ok_cancel["status"], "dismissed");

    let item_a2_status: String = db
        .with_conn(|conn| {
            conn.query_row(
                "SELECT status FROM items WHERE session_id = ?1 AND id = 'item-q-a2'",
                [&sid_a],
                |r| r.get(0),
            )
            .map_err(Into::into)
        })
        .expect("read item-q-a2");
    assert_eq!(item_a2_status, "cancelled");

    let responded_count_after: i64 = db
        .with_conn(|conn| {
            conn.query_row(
                "SELECT COUNT(*) FROM events WHERE type = 'session.request.responded'",
                [],
                |r| r.get(0),
            )
            .map_err(Into::into)
        })
        .expect("count events after");
    assert_eq!(responded_count_after, 3);
    check_plan_responses(&h).await;

    h.shutdown().await;
}

#[tokio::test]
async fn session_question_idempotent_replay_conflict_and_concurrency_e2e() {
    let h = Harness::start("g10-session-q-idem").await;
    let p = h.port();
    let db = h.db();

    let (st, sess_resp) = req_json(
        p,
        "POST",
        "/api/sessions",
        Some(json!({
            "title": "Question Idempotency Session",
            "provider": "claude",
            "role": "agent"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{sess_resp}");
    let sid = sess_resp["session"]["id"].as_str().unwrap().to_string();

    let keep_item = json!({
        "id": "item-keep",
        "kind": "user_question",
        "requestId": "req-keep",
        "status": "in_progress",
        "questions": [
            {
                "id": "config_mode",
                "question": "기존 설정을 유지할까요?",
                "options": [
                    { "id": "keep", "label": "유지" },
                    { "id": "change", "label": "변경" }
                ],
                "allowCustom": false
            }
        ]
    })
    .to_string();
    let change_item = json!({
        "id": "item-change",
        "kind": "user_question",
        "requestId": "req-change",
        "status": "in_progress",
        "questions": [
            {
                "id": "config_mode",
                "question": "기존 설정을 유지할까요?",
                "options": [
                    { "id": "keep", "label": "유지" },
                    { "id": "change", "label": "변경" }
                ],
                "allowCustom": false
            }
        ]
    })
    .to_string();

    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO threads (session_id, id, created_at) VALUES (?1, 'th-idem', '2026-12-07T00:00:00Z')",
            [&sid],
        )?;
        conn.execute(
            "INSERT INTO turns (session_id, id, thread_id, status, started_at) VALUES (?1, 'tu-idem', 'th-idem', 'running', '2026-12-07T00:00:00Z')",
            [&sid],
        )?;
        conn.execute(
            "INSERT INTO items (session_id, id, thread_id, turn_id, position, kind, status, data, created_at, updated_at) \
             VALUES (?1, 'item-keep', 'th-idem', 'tu-idem', 1, 'user_question', 'in_progress', ?2, '2026-12-07T00:00:00Z', '2026-12-07T00:00:00Z')",
            af_desk_db::rusqlite::params![&sid, &keep_item],
        )?;
        conn.execute(
            "INSERT INTO items (session_id, id, thread_id, turn_id, position, kind, status, data, created_at, updated_at) \
             VALUES (?1, 'item-change', 'th-idem', 'tu-idem', 2, 'user_question', 'in_progress', ?2, '2026-12-07T00:00:01Z', '2026-12-07T00:00:01Z')",
            af_desk_db::rusqlite::params![&sid, &change_item],
        )?;
        conn.execute(
            "INSERT INTO inbox_items (id, kind, status, priority, notify, title, body, session_id, thread_id, item_id, request_id, created_at, updated_at) \
             VALUES ('inb-keep', 'question', 'open', 'high', 'needs_you', '설정 유지', '유지/변경', ?1, 'th-idem', 'item-keep', 'req-keep', '2026-12-07T00:00:00Z', '2026-12-07T00:00:00Z')",
            [&sid],
        )?;
        conn.execute(
            "INSERT INTO inbox_items (id, kind, status, priority, notify, title, body, session_id, thread_id, item_id, request_id, created_at, updated_at) \
             VALUES ('inb-change', 'question', 'open', 'high', 'needs_you', '설정 변경', '유지/변경', ?1, 'th-idem', 'item-change', 'req-change', '2026-12-07T00:00:01Z', '2026-12-07T00:00:01Z')",
            [&sid],
        )?;
        Ok(())
    })
    .expect("seed idempotency questions");

    let respond_path = format!("/api/sessions/{sid}/respond");
    let keep_body = json!({
        "requestId": "req-keep",
        "response": {
            "kind": "answer",
            "answers": { "config_mode": ["keep"] }
        }
    });

    let ((st1, resp1), (st2, resp2)) = tokio::join!(
        req_json(p, "POST", &respond_path, Some(keep_body.clone())),
        req_json(p, "POST", &respond_path, Some(keep_body.clone())),
    );
    assert_eq!(st1, StatusCode::OK, "{resp1}");
    assert_eq!(st2, StatusCode::OK, "{resp2}");
    let settled_sum =
        resp1["settledInboxCount"].as_u64().unwrap() + resp2["settledInboxCount"].as_u64().unwrap();
    assert_eq!(settled_sum, 1, "resp1={resp1} resp2={resp2}");
    assert_ne!(
        resp1["idempotentReplay"], resp2["idempotentReplay"],
        "resp1={resp1} resp2={resp2}"
    );
    assert_eq!(resp1["seq"], resp2["seq"]);

    let (st3, replay_resp) = req_json(p, "POST", &respond_path, Some(keep_body)).await;
    assert_eq!(st3, StatusCode::OK, "{replay_resp}");
    assert_eq!(replay_resp["settledInboxCount"], 0);
    assert_eq!(replay_resp["idempotentReplay"], true);
    assert_eq!(replay_resp["seq"], resp1["seq"]);

    let (st_conflict, conflict_resp) = req_json(
        p,
        "POST",
        &respond_path,
        Some(json!({
            "requestId": "req-keep",
            "response": {
                "kind": "answer",
                "answers": { "config_mode": ["change"] }
            }
        })),
    )
    .await;
    assert_eq!(st_conflict, StatusCode::CONFLICT, "{conflict_resp}");
    assert_eq!(conflict_resp["error"]["code"], "request_already_settled");

    let (st_cancel_conflict, cancel_conflict) = req_json(
        p,
        "POST",
        &respond_path,
        Some(json!({
            "requestId": "req-keep",
            "response": { "kind": "cancel" }
        })),
    )
    .await;
    assert_eq!(
        st_cancel_conflict,
        StatusCode::CONFLICT,
        "{cancel_conflict}"
    );
    assert_eq!(cancel_conflict["error"]["code"], "request_already_settled");

    let keep_event_count: i64 = db
        .with_conn(|conn| {
            conn.query_row(
                "SELECT COUNT(*) FROM events \
                 WHERE session_id = ?1 AND type = 'session.request.responded' \
                   AND json_extract(payload, '$.requestId') = 'req-keep'",
                [&sid],
                |r| r.get(0),
            )
            .map_err(Into::into)
        })
        .expect("count req-keep events");
    assert_eq!(keep_event_count, 1);

    let (st_change, change_resp) = req_json(
        p,
        "POST",
        &respond_path,
        Some(json!({
            "requestId": "req-change",
            "response": {
                "kind": "answer",
                "answers": { "config_mode": ["change"] }
            }
        })),
    )
    .await;
    assert_eq!(st_change, StatusCode::OK, "{change_resp}");
    assert_eq!(change_resp["settledInboxCount"], 1);
    assert_eq!(change_resp["idempotentReplay"], false);

    db.with_conn(|conn| {
        let keep_res: String = conn.query_row(
            "SELECT resolution FROM inbox_items WHERE id = 'inb-keep'",
            [],
            |r| r.get(0),
        )?;
        let change_res: String = conn.query_row(
            "SELECT resolution FROM inbox_items WHERE id = 'inb-change'",
            [],
            |r| r.get(0),
        )?;
        assert_eq!(
            serde_json::from_str::<Value>(&keep_res).unwrap(),
            json!({ "kind": "answer", "answers": { "config_mode": ["keep"] } })
        );
        assert_eq!(
            serde_json::from_str::<Value>(&change_res).unwrap(),
            json!({ "kind": "answer", "answers": { "config_mode": ["change"] } })
        );
        Ok(())
    })
    .expect("verify preserved keep and change answers");

    h.shutdown().await;
}

#[tokio::test]
async fn session_question_allow_free_text_malformed_legacy_and_inbox_questions_e2e() {
    let h = Harness::start("g10-session-q-contract").await;
    let p = h.port();
    let db = h.db();

    let (st, sess_a_resp) = req_json(
        p,
        "POST",
        "/api/sessions",
        Some(json!({
            "title": "Question Contract A",
            "provider": "claude",
            "role": "agent"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{sess_a_resp}");
    let sid_a = sess_a_resp["session"]["id"].as_str().unwrap().to_string();

    let (st, sess_b_resp) = req_json(
        p,
        "POST",
        "/api/sessions",
        Some(json!({
            "title": "Question Contract B",
            "provider": "claude",
            "role": "agent"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{sess_b_resp}");
    let sid_b = sess_b_resp["session"]["id"].as_str().unwrap().to_string();

    let valid_contract_item = json!({
        "id": "item-contract-valid",
        "kind": "user_question",
        "requestId": "req-contract-valid",
        "status": "in_progress",
        "questions": [
            {
                "id": "q0",
                "header": "Mode",
                "question": "Keep existing config?",
                "options": [
                    { "id": "q0_o0", "label": "Keep", "description": "Keep current" },
                    { "id": "q0_o1", "label": "Change" }
                ],
                "multiSelect": false,
                "allowFreeText": false
            },
            {
                "id": "q1",
                "question": "Extra details?",
                "options": [
                    { "id": "q1_o0", "label": "None" }
                ],
                "multiSelect": false,
                "allowFreeText": true
            }
        ]
    })
    .to_string();

    let malformed_missing_qs = json!({
        "id": "item-malformed-1",
        "kind": "user_question",
        "requestId": "req-malformed-1",
        "status": "in_progress"
    })
    .to_string();

    let malformed_dup_opt = json!({
        "id": "item-malformed-2",
        "kind": "user_question",
        "requestId": "req-malformed-2",
        "status": "in_progress",
        "questions": [
            {
                "id": "q0",
                "question": "Dup opts",
                "options": [
                    { "id": "dup", "label": "One" },
                    { "id": "dup", "label": "Two" }
                ],
                "allowFreeText": false
            }
        ]
    })
    .to_string();

    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO threads (session_id, id, created_at) VALUES (?1, 'th-c-a', '2026-12-07T00:00:00Z')",
            [&sid_a],
        )?;
        conn.execute(
            "INSERT INTO turns (session_id, id, thread_id, status, started_at) VALUES (?1, 'tu-c-a', 'th-c-a', 'running', '2026-12-07T00:00:00Z')",
            [&sid_a],
        )?;
        conn.execute(
            "INSERT INTO items (session_id, id, thread_id, turn_id, position, kind, status, data, created_at, updated_at) \
             VALUES (?1, 'item-contract-valid', 'th-c-a', 'tu-c-a', 1, 'user_question', 'in_progress', ?2, '2026-12-07T00:00:00Z', '2026-12-07T00:00:00Z')",
            af_desk_db::rusqlite::params![&sid_a, &valid_contract_item],
        )?;
        conn.execute(
            "INSERT INTO items (session_id, id, thread_id, turn_id, position, kind, status, data, created_at, updated_at) \
             VALUES (?1, 'item-malformed-1', 'th-c-a', 'tu-c-a', 2, 'user_question', 'in_progress', ?2, '2026-12-07T00:00:01Z', '2026-12-07T00:00:01Z')",
            af_desk_db::rusqlite::params![&sid_a, &malformed_missing_qs],
        )?;
        conn.execute(
            "INSERT INTO items (session_id, id, thread_id, turn_id, position, kind, status, data, created_at, updated_at) \
             VALUES (?1, 'item-malformed-2', 'th-c-a', 'tu-c-a', 3, 'user_question', 'in_progress', ?2, '2026-12-07T00:00:02Z', '2026-12-07T00:00:02Z')",
            af_desk_db::rusqlite::params![&sid_a, &malformed_dup_opt],
        )?;
        conn.execute(
            "INSERT INTO inbox_items (id, kind, status, priority, notify, title, body, session_id, thread_id, item_id, request_id, created_at, updated_at) \
             VALUES ('inb-c-valid', 'question', 'open', 'high', 'needs_you', 'Mode', 'Keep existing config?', ?1, 'th-c-a', 'item-contract-valid', 'req-contract-valid', '2026-12-07T00:00:00Z', '2026-12-07T00:00:00Z')",
            [&sid_a],
        )?;
        conn.execute(
            "INSERT INTO inbox_items (id, kind, status, priority, notify, title, body, session_id, thread_id, item_id, request_id, created_at, updated_at) \
             VALUES ('inb-c-mal1', 'question', 'open', 'high', 'needs_you', 'Bad1', 'Missing schema', ?1, 'th-c-a', 'item-malformed-1', 'req-malformed-1', '2026-12-07T00:00:01Z', '2026-12-07T00:00:01Z')",
            [&sid_a],
        )?;
        conn.execute(
            "INSERT INTO inbox_items (id, kind, status, priority, notify, title, body, session_id, thread_id, item_id, request_id, created_at, updated_at) \
             VALUES ('inb-c-mal2', 'question', 'open', 'high', 'needs_you', 'Bad2', 'Dup opts', ?1, 'th-c-a', 'item-malformed-2', 'req-malformed-2', '2026-12-07T00:00:02Z', '2026-12-07T00:00:02Z')",
            [&sid_a],
        )?;
        conn.execute(
            "INSERT INTO inbox_items (id, kind, status, priority, notify, title, body, session_id, item_id, request_id, created_at, updated_at) \
             VALUES ('inb-c-cross', 'question', 'open', 'high', 'needs_you', 'Cross', 'Cross session item', ?1, 'item-contract-valid', 'req-contract-valid', '2026-12-07T00:00:03Z', '2026-12-07T00:00:03Z')",
            [&sid_b],
        )?;
        Ok(())
    })
    .expect("seed contract items");

    let (st_inbox, inbox_a) = req_json(
        p,
        "GET",
        &format!("/api/inbox?status=open&sessionId={sid_a}"),
        None,
    )
    .await;
    assert_eq!(st_inbox, StatusCode::OK, "{inbox_a}");
    let list_a = inbox_a.as_array().expect("inbox array");
    let valid_row = list_a
        .iter()
        .find(|r| r["id"] == "inb-c-valid")
        .expect("inb-c-valid");
    let qs = valid_row["questions"]
        .as_array()
        .expect("trusted questions on GET /api/inbox");
    assert_eq!(qs.len(), 2);
    assert_eq!(qs[0]["id"], "q0");
    assert_eq!(qs[0]["allowFreeText"], false);
    assert_eq!(qs[1]["id"], "q1");
    assert_eq!(qs[1]["allowFreeText"], true);

    let mal1_row = list_a
        .iter()
        .find(|r| r["id"] == "inb-c-mal1")
        .expect("inb-c-mal1");
    assert!(mal1_row.get("questions").is_none());
    let mal2_row = list_a
        .iter()
        .find(|r| r["id"] == "inb-c-mal2")
        .expect("inb-c-mal2");
    assert!(mal2_row.get("questions").is_none());

    let (st_inbox_b, inbox_b) = req_json(
        p,
        "GET",
        &format!("/api/inbox?status=open&sessionId={sid_b}"),
        None,
    )
    .await;
    assert_eq!(st_inbox_b, StatusCode::OK, "{inbox_b}");
    let cross_row = inbox_b
        .as_array()
        .expect("inbox b array")
        .iter()
        .find(|r| r["id"] == "inb-c-cross")
        .expect("inb-c-cross");
    assert!(cross_row.get("questions").is_none());

    let respond_a = format!("/api/sessions/{sid_a}/respond");

    let (st_m1, resp_m1) = req_json(
        p,
        "POST",
        &respond_a,
        Some(json!({
            "requestId": "req-malformed-1",
            "response": { "kind": "answer", "answers": { "q0": ["any"] } }
        })),
    )
    .await;
    assert_eq!(st_m1, StatusCode::BAD_REQUEST, "{resp_m1}");
    assert_eq!(resp_m1["error"]["code"], "invalid_question_schema");

    let (st_m2, resp_m2) = req_json(
        p,
        "POST",
        &respond_a,
        Some(json!({
            "requestId": "req-malformed-2",
            "response": { "kind": "answer", "answers": { "q0": ["dup"] } }
        })),
    )
    .await;
    assert_eq!(st_m2, StatusCode::BAD_REQUEST, "{resp_m2}");
    assert_eq!(resp_m2["error"]["code"], "invalid_question_schema");

    let (st_disallowed, resp_disallowed) = req_json(
        p,
        "POST",
        &respond_a,
        Some(json!({
            "requestId": "req-contract-valid",
            "response": {
                "kind": "answer",
                "answers": { "q0": ["free-text-not-allowed"], "q1": ["q1_o0"] }
            }
        })),
    )
    .await;
    assert_eq!(st_disallowed, StatusCode::BAD_REQUEST, "{resp_disallowed}");
    assert_eq!(resp_disallowed["error"]["code"], "invalid_question_answer");

    let (st_ok, resp_ok) = req_json(
        p,
        "POST",
        &respond_a,
        Some(json!({
            "requestId": "req-contract-valid",
            "response": {
                "kind": "answer",
                "answers": { "q0": ["q0_o1"], "q1": ["custom detail"] }
            }
        })),
    )
    .await;
    assert_eq!(st_ok, StatusCode::OK, "{resp_ok}");
    assert_eq!(resp_ok["settledInboxCount"], 1);
    assert_eq!(resp_ok["status"], "resolved");

    h.shutdown().await;
}

#[tokio::test]
async fn session_question_r1_hydration_liveness_retry_and_auth_e2e() {
    let h = Harness::start("g10-session-q-r1").await;
    let p = h.port();
    let db = h.db();

    let (st, sess_resp) = req_json(
        p,
        "POST",
        "/api/sessions",
        Some(json!({
            "title": "Question R1 Session",
            "provider": "claude",
            "role": "agent"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{sess_resp}");
    let sid = sess_resp["session"]["id"].as_str().unwrap().to_string();

    let legacy_shapes_item = json!({
        "id": "item-r1-legacy",
        "kind": "user_question",
        "requestId": "req-r1-legacy",
        "status": "in_progress",
        "questions": [
            {
                "id": "env",
                "options": ["staging", "prod"]
            },
            {
                "key": "target",
                "header": "Target",
                "options": [
                    { "id": "only_id" },
                    { "label": "only_label" }
                ]
            }
        ]
    })
    .to_string();

    let unsupported_label_item = json!({
        "id": "item-r1-unsup",
        "kind": "user_question",
        "requestId": "req-r1-unsup",
        "status": "in_progress",
        "questions": [
            {
                "id": "bad",
                "question": "Bad label-only option?",
                "options": [
                    { "label": "bad\nlabel" }
                ]
            }
        ]
    })
    .to_string();

    let stale_turn_item = json!({
        "id": "item-r1-stale-turn",
        "kind": "user_question",
        "requestId": "req-r1-stale-turn",
        "status": "in_progress",
        "questions": [
            {
                "id": "mode",
                "question": "Keep?",
                "options": [{ "id": "keep", "label": "Keep" }],
                "allowFreeText": false
            }
        ]
    })
    .to_string();

    let finished_item = json!({
        "id": "item-r1-finished",
        "kind": "user_question",
        "requestId": "req-r1-finished",
        "status": "completed",
        "questions": [
            {
                "id": "mode",
                "question": "Keep?",
                "options": [{ "id": "keep", "label": "Keep" }],
                "allowFreeText": false
            }
        ]
    })
    .to_string();

    let retry_item = json!({
        "id": "item-r1-retry",
        "kind": "user_question",
        "requestId": "req-r1-retry",
        "status": "in_progress",
        "questions": [
            {
                "id": "mode",
                "question": "Retry?",
                "options": [{ "id": "keep", "label": "Keep" }],
                "allowFreeText": false
            }
        ]
    })
    .to_string();

    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO threads (session_id, id, created_at) VALUES (?1, 'th-r1', '2026-12-07T00:00:00Z')",
            [&sid],
        )?;
        conn.execute(
            "INSERT INTO turns (session_id, id, thread_id, status, started_at) VALUES (?1, 'tu-r1-active', 'th-r1', 'running', '2026-12-07T00:00:00Z')",
            [&sid],
        )?;
        conn.execute(
            "INSERT INTO turns (session_id, id, thread_id, status, started_at, completed_at) VALUES (?1, 'tu-r1-done', 'th-r1', 'completed', '2026-12-07T00:00:00Z', '2026-12-07T00:01:00Z')",
            [&sid],
        )?;
        conn.execute(
            "INSERT INTO items (session_id, id, thread_id, turn_id, position, kind, status, data, created_at, updated_at) \
             VALUES (?1, 'item-r1-legacy', 'th-r1', 'tu-r1-active', 1, 'user_question', 'in_progress', ?2, '2026-12-07T00:00:00Z', '2026-12-07T00:00:00Z')",
            af_desk_db::rusqlite::params![&sid, &legacy_shapes_item],
        )?;
        conn.execute(
            "INSERT INTO items (session_id, id, thread_id, turn_id, position, kind, status, data, created_at, updated_at) \
             VALUES (?1, 'item-r1-unsup', 'th-r1', 'tu-r1-active', 2, 'user_question', 'in_progress', ?2, '2026-12-07T00:00:01Z', '2026-12-07T00:00:01Z')",
            af_desk_db::rusqlite::params![&sid, &unsupported_label_item],
        )?;
        conn.execute(
            "INSERT INTO items (session_id, id, thread_id, turn_id, position, kind, status, data, created_at, updated_at) \
             VALUES (?1, 'item-r1-stale-turn', 'th-r1', 'tu-r1-done', 3, 'user_question', 'in_progress', ?2, '2026-12-07T00:00:02Z', '2026-12-07T00:00:02Z')",
            af_desk_db::rusqlite::params![&sid, &stale_turn_item],
        )?;
        conn.execute(
            "INSERT INTO items (session_id, id, thread_id, turn_id, position, kind, status, data, created_at, updated_at) \
             VALUES (?1, 'item-r1-finished', 'th-r1', 'tu-r1-active', 4, 'user_question', 'completed', ?2, '2026-12-07T00:00:03Z', '2026-12-07T00:00:03Z')",
            af_desk_db::rusqlite::params![&sid, &finished_item],
        )?;
        conn.execute(
            "INSERT INTO items (session_id, id, thread_id, turn_id, position, kind, status, data, created_at, updated_at) \
             VALUES (?1, 'item-r1-retry', 'th-r1', 'tu-r1-active', 5, 'user_question', 'in_progress', ?2, '2026-12-07T00:00:04Z', '2026-12-07T00:00:04Z')",
            af_desk_db::rusqlite::params![&sid, &retry_item],
        )?;
        conn.execute(
            "INSERT INTO inbox_items (id, kind, status, priority, notify, title, body, session_id, thread_id, item_id, request_id, created_at, updated_at) \
             VALUES ('inb-r1-legacy', 'question', 'open', 'high', 'needs_you', 'Legacy', 'Legacy body', ?1, 'th-r1', 'item-r1-legacy', 'req-r1-legacy', '2026-12-07T00:00:00Z', '2026-12-07T00:00:00Z')",
            [&sid],
        )?;
        conn.execute(
            "INSERT INTO inbox_items (id, kind, status, priority, notify, title, body, session_id, thread_id, item_id, request_id, created_at, updated_at) \
             VALUES ('inb-r1-unsup', 'question', 'open', 'high', 'needs_you', 'Unsup', 'Unsup body', ?1, 'th-r1', 'item-r1-unsup', 'req-r1-unsup', '2026-12-07T00:00:01Z', '2026-12-07T00:00:01Z')",
            [&sid],
        )?;
        conn.execute(
            "INSERT INTO inbox_items (id, kind, status, priority, notify, title, body, session_id, thread_id, item_id, request_id, created_at, updated_at) \
             VALUES ('inb-r1-stale-turn', 'question', 'open', 'high', 'needs_you', 'Stale Turn', 'Stale', ?1, 'th-r1', 'item-r1-stale-turn', 'req-r1-stale-turn', '2026-12-07T00:00:02Z', '2026-12-07T00:00:02Z')",
            [&sid],
        )?;
        conn.execute(
            "INSERT INTO inbox_items (id, kind, status, priority, notify, title, body, session_id, thread_id, item_id, request_id, created_at, updated_at) \
             VALUES ('inb-r1-finished', 'question', 'open', 'high', 'needs_you', 'Finished Item', 'Finished', ?1, 'th-r1', 'item-r1-finished', 'req-r1-finished', '2026-12-07T00:00:03Z', '2026-12-07T00:00:03Z')",
            [&sid],
        )?;
        conn.execute(
            "INSERT INTO inbox_items (id, kind, status, priority, notify, title, body, session_id, thread_id, item_id, request_id, resolution, created_at, updated_at) \
             VALUES ('inb-r1-retry-old', 'question', 'dismissed', 'high', 'needs_you', 'Retry Old', 'Old', ?1, 'th-r1', 'item-r1-retry', 'req-r1-retry', '{\"kind\":\"expired\",\"reason\":\"expired\"}', '2026-12-07T00:00:04Z', '2026-12-07T00:00:04Z')",
            [&sid],
        )?;
        conn.execute(
            "INSERT INTO inbox_items (id, kind, status, priority, notify, title, body, session_id, thread_id, item_id, request_id, created_at, updated_at) \
             VALUES ('inb-r1-retry-open', 'question', 'open', 'high', 'needs_you', 'Retry Open', 'Open', ?1, 'th-r1', 'item-r1-retry', 'req-r1-retry', '2026-12-07T00:00:05Z', '2026-12-07T00:00:05Z')",
            [&sid],
        )?;
        conn.execute(
            "INSERT INTO inbox_items (id, kind, status, priority, notify, title, body, session_id, request_id, created_at, updated_at) \
             VALUES ('inb-r1-ambig-1', 'question', 'open', 'high', 'needs_you', 'Ambig 1', 'A1', ?1, 'req-r1-ambig', '2026-12-07T00:00:06Z', '2026-12-07T00:00:06Z')",
            [&sid],
        )?;
        conn.execute(
            "INSERT INTO inbox_items (id, kind, status, priority, notify, title, body, session_id, request_id, created_at, updated_at) \
             VALUES ('inb-r1-ambig-2', 'question', 'open', 'high', 'needs_you', 'Ambig 2', 'A2', ?1, 'req-r1-ambig', '2026-12-07T00:00:07Z', '2026-12-07T00:00:07Z')",
            [&sid],
        )?;
        Ok(())
    })
    .expect("seed r1 test rows");

    let (st_inbox, inbox_list) = req_json(
        p,
        "GET",
        &format!("/api/inbox?status=open&sessionId={sid}"),
        None,
    )
    .await;
    assert_eq!(st_inbox, StatusCode::OK, "{inbox_list}");
    let items = inbox_list.as_array().expect("inbox array");

    let legacy_row = items
        .iter()
        .find(|r| r["id"] == "inb-r1-legacy")
        .expect("inb-r1-legacy");
    let legacy_qs = legacy_row["questions"]
        .as_array()
        .expect("canonicalized legacy questions");
    assert_eq!(legacy_qs.len(), 2);
    assert_eq!(legacy_qs[0]["id"], "env");
    assert_eq!(legacy_qs[0]["question"], "env");
    assert_eq!(legacy_qs[0]["allowFreeText"], false);
    assert_eq!(legacy_qs[0]["options"][0]["id"], "staging");
    assert_eq!(legacy_qs[0]["options"][0]["label"], "staging");
    assert_eq!(legacy_qs[0]["options"][1]["id"], "prod");
    assert_eq!(legacy_qs[0]["options"][1]["label"], "prod");
    assert_eq!(legacy_qs[1]["id"], "target");
    assert_eq!(legacy_qs[1]["question"], "Target");
    assert_eq!(legacy_qs[1]["options"][0]["id"], "only_id");
    assert_eq!(legacy_qs[1]["options"][0]["label"], "only_id");
    assert_eq!(legacy_qs[1]["options"][1]["id"], "only_label");
    assert_eq!(legacy_qs[1]["options"][1]["label"], "only_label");

    for omitted_id in ["inb-r1-unsup", "inb-r1-stale-turn", "inb-r1-finished"] {
        let row = items
            .iter()
            .find(|r| r["id"] == omitted_id)
            .unwrap_or_else(|| panic!("missing {omitted_id}"));
        assert!(
            row.get("questions").is_none(),
            "{omitted_id} should omit questions: {row}"
        );
    }

    let respond_path = format!("/api/sessions/{sid}/respond");

    let (st_strict, strict_resp) = req_json(
        p,
        "POST",
        &respond_path,
        Some(json!({
            "requestId": "req-r1-legacy",
            "response": {
                "kind": "answer",
                "answers": { "env": ["free text"], "target": ["only_id"] }
            }
        })),
    )
    .await;
    assert_eq!(st_strict, StatusCode::BAD_REQUEST, "{strict_resp}");
    assert_eq!(strict_resp["error"]["code"], "invalid_question_answer");

    let (st_stale, stale_resp) = req_json(
        p,
        "POST",
        &respond_path,
        Some(json!({
            "requestId": "req-r1-stale-turn",
            "response": {
                "kind": "answer",
                "answers": { "mode": ["keep"] }
            }
        })),
    )
    .await;
    assert_eq!(st_stale, StatusCode::CONFLICT, "{stale_resp}");
    assert_eq!(stale_resp["error"]["code"], "turn_not_active");

    let (st_fin, fin_resp) = req_json(
        p,
        "POST",
        &respond_path,
        Some(json!({
            "requestId": "req-r1-finished",
            "response": {
                "kind": "answer",
                "answers": { "mode": ["keep"] }
            }
        })),
    )
    .await;
    assert_eq!(st_fin, StatusCode::CONFLICT, "{fin_resp}");
    assert_eq!(fin_resp["error"]["code"], "request_already_settled");

    let (st_ambig, ambig_resp) = req_json(
        p,
        "POST",
        &respond_path,
        Some(json!({
            "requestId": "req-r1-ambig",
            "response": {
                "kind": "answer",
                "answers": { "default": ["approve"] }
            }
        })),
    )
    .await;
    assert_eq!(st_ambig, StatusCode::CONFLICT, "{ambig_resp}");
    assert_eq!(ambig_resp["error"]["code"], "ambiguous_session_request");

    let responded_before: i64 = db
        .with_conn(|conn| {
            conn.query_row(
                "SELECT COUNT(*) FROM events WHERE type = 'session.request.responded'",
                [],
                |r| r.get(0),
            )
            .map_err(Into::into)
        })
        .expect("count events before retry");
    assert_eq!(responded_before, 0);

    let (st_retry, retry_resp) = req_json(
        p,
        "POST",
        &respond_path,
        Some(json!({
            "requestId": "req-r1-retry",
            "response": {
                "kind": "answer",
                "answers": { "mode": ["keep"] }
            }
        })),
    )
    .await;
    assert_eq!(st_retry, StatusCode::OK, "{retry_resp}");
    assert_eq!(retry_resp["settledInboxCount"], 1);
    assert_eq!(retry_resp["idempotentReplay"], false);

    let (st_retry_replay, retry_replay_resp) = req_json(
        p,
        "POST",
        &respond_path,
        Some(json!({
            "requestId": "req-r1-retry",
            "response": {
                "kind": "answer",
                "answers": { "mode": ["keep"] }
            }
        })),
    )
    .await;
    assert_eq!(st_retry_replay, StatusCode::OK, "{retry_replay_resp}");
    assert_eq!(retry_replay_resp["settledInboxCount"], 0);
    assert_eq!(retry_replay_resp["idempotentReplay"], true);

    h.shutdown().await;
}

#[tokio::test]
async fn bulk_dismiss_from_an_old_screen_keeps_a_finished_notice_finished_e2e() {
    let h = Harness::start("inbox-bulk").await;
    let p = h.port();
    let db = h.db();
    db.with_conn(|conn| {
        for id in ["inbox-bulk-open", "inbox-bulk-done"] {
            conn.execute(
                "INSERT INTO inbox_items (id, kind, status, priority, notify, title, created_at, updated_at) VALUES (?1, 'message', 'open', 'normal', 'needs_you', ?1, '2026-12-23T00:00:00Z', '2026-12-23T00:00:00Z')",
                [id],
            )?;
        }
        Ok(())
    })
    .expect("seed inbox items");
    let status_of = |id: &str| db.get_inbox_item(id).expect("inbox item").status;

    let (st, finished) = req_json(
        p,
        "POST",
        "/api/inbox/inbox-bulk-done/resolve",
        Some(json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{finished}");

    let ids = json!({ "ids": ["inbox-bulk-open", "inbox-bulk-done"] });
    let (st, dismissed) = req_json(p, "POST", "/api/inbox/dismiss", Some(ids.clone())).await;
    assert_eq!(st, StatusCode::OK, "{dismissed}");
    assert_eq!(dismissed["updated"], 1);
    assert_eq!(status_of("inbox-bulk-open"), "dismissed");
    assert_eq!(status_of("inbox-bulk-done"), "resolved");

    let (st, restored) = req_json(p, "POST", "/api/inbox/restore", Some(ids)).await;
    assert_eq!(st, StatusCode::OK, "{restored}");
    assert_eq!(restored["updated"], 1);
    assert_eq!(status_of("inbox-bulk-open"), "open");
    assert_eq!(status_of("inbox-bulk-done"), "resolved");
    h.shutdown().await;
}

fn approval_inserts_without_announcement(source: &str) -> (usize, Vec<usize>) {
    let lines: Vec<&str> = source.lines().collect();
    let inserts: Vec<usize> = (0..lines.len())
        .filter(|&i| {
            lines[i]
                .split("INTO bot_approvals")
                .skip(1)
                .any(|rest| !rest.starts_with(|c: char| c == '_' || c.is_alphanumeric()))
        })
        .collect();
    let mut checked = 0;
    let mut silent = Vec::new();
    for (n, &at) in inserts.iter().enumerate() {
        let item = (0..=at)
            .rev()
            .find(|&i| lines[i].starts_with(char::is_alphabetic))
            .unwrap_or(0);
        let in_test_module =
            item > 0 && lines[item].starts_with("mod ") && lines[item - 1] == "#[cfg(test)]";
        let values = (at..lines.len())
            .find(|&i| lines[i].contains("VALUES"))
            .map_or(at, |i| (i + 1).min(lines.len() - 1));
        let statement = lines[at..=values].join(" ");
        if in_test_module || (statement.contains("'approved'") && !statement.contains("'pending'"))
        {
            continue;
        }
        checked += 1;
        let indent = (0..=at)
            .rev()
            .map(|i| lines[i])
            .find(|line| {
                let code = line.trim_start();
                code.contains("fn ")
                    && ["fn ", "pub", "async ", "const ", "unsafe "]
                        .iter()
                        .any(|start| code.starts_with(start))
            })
            .map_or(0, |line| line.len() - line.trim_start().len());
        let close = format!("{}}}", " ".repeat(indent));
        let end = (at..lines.len())
            .find(|&i| lines[i] == close)
            .unwrap_or(lines.len());
        let end = inserts.get(n + 1).map_or(end, |&next| next.min(end));
        if !lines[at..end]
            .iter()
            .any(|line| line.contains("\"bot.approval.created\""))
        {
            silent.push(at + 1);
        }
    }
    (checked, silent)
}

fn product_sources(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(dir).expect("read source folder") {
        let path = entry.expect("source entry").path();
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        if path.is_dir() {
            if name != "tests" {
                product_sources(&path, out);
            }
        } else if name.ends_with(".rs") && name != "tests.rs" {
            out.push(path);
        }
    }
}

#[test]
fn every_new_waiting_approval_is_announced_where_it_is_saved() {
    let announced = "impl Db {\n    pub fn ask(&self) {\n        tx.execute(\n            \"INSERT INTO bot_approvals (status) \\\n             VALUES ('pending')\",\n        )?;\n        append(\"bot.approval.created\");\n    }\n}\n";
    let silent = announced.replace("bot.approval.created", "connector.send_requested");
    let elsewhere = format!("{silent}\nfn later() {{\n    append(\"bot.approval.created\");\n}}\n");
    let twice = announced.replace(
        "        append(",
        "        tx.execute(\"INSERT INTO bot_approvals VALUES (?1)\")?;\n        append(",
    );
    let already_approved = silent.replace("'pending'", "'approved'");
    let test_only = format!("#[cfg(test)]\nmod tests {{\n{silent}");
    let other_table = silent.replace("bot_approvals", "bot_approvals_archive");
    for (sample, expected) in [
        (announced, (1, vec![])),
        (silent.as_str(), (1, vec![4])),
        (elsewhere.as_str(), (1, vec![4])),
        (twice.as_str(), (2, vec![4])),
        (already_approved.as_str(), (0, vec![])),
        (other_table.as_str(), (0, vec![])),
    ] {
        assert_eq!(
            approval_inserts_without_announcement(sample),
            expected,
            "{sample}"
        );
    }
    let indented_test = test_only.replace("\nimpl Db {", "\n    impl Db {");
    assert_eq!(
        approval_inserts_without_announcement(&indented_test),
        (0, vec![])
    );

    let crates = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..");
    let mut files = Vec::new();
    for entry in fs::read_dir(&crates).expect("read crates") {
        let src = entry.expect("crate").path().join("src");
        if src.is_dir() {
            product_sources(&src, &mut files);
        }
    }
    let mut checked = 0;
    let mut silent = Vec::new();
    for file in &files {
        let (found, lines) =
            approval_inserts_without_announcement(&fs::read_to_string(file).expect("read source"));
        checked += found;
        silent.extend(
            lines
                .into_iter()
                .map(|line| format!("{}:{line}", file.display())),
        );
    }
    assert!(checked > 0, "no approval insert was found");
    assert!(
        silent.is_empty(),
        "send bot.approval.created in the same function as the new bot_approvals row:\n{}",
        silent.join("\n")
    );
}

async fn check_plan_responses(h: &Harness) {
    let p = h.port();
    let db = h.db();

    let (st, proj_resp) = req_json(
        p,
        "POST",
        "/api/projects",
        Some(json!({ "path": h.data_dir })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{proj_resp}");
    let project_id = proj_resp["project"]["id"].as_str().unwrap().to_string();

    let (st, sess_resp) = req_json(
        p,
        "POST",
        "/api/sessions",
        Some(json!({
            "projectId": project_id,
            "provider": "claude",
            "planMode": true,
            "title": "Plan approval guard",
            "cwd": h.data_dir,
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{sess_resp}");
    let sid = sess_resp["session"]["id"].as_str().unwrap().to_string();
    let thread_id = sess_resp["session"]["rootThreadId"]
        .as_str()
        .unwrap()
        .to_string();

    let (st, pol_before) = req_json(
        p,
        "POST",
        "/api/policy/evaluate",
        Some(json!({
            "surface": "session",
            "provider": "claude",
            "planMode": true,
            "projectId": project_id,
            "autonomy": "supervised",
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{pol_before}");
    assert_eq!(pol_before["effectiveAutonomy"], "read_only", "{pol_before}");
    assert!(
        pol_before["autonomyRestrictions"]
            .as_array()
            .is_some_and(|rs| rs.iter().any(|r| r["reason"] == "plan_mode")),
        "{pol_before}"
    );

    let now = "2027-01-02T12:00:00Z";
    let seed_turn = |turn_id: &str| {
        db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO turns (session_id, id, thread_id, status, started_at, completed_at) \
                 VALUES (?1, ?2, ?3, 'completed', ?4, ?4)",
                af_desk_db::rusqlite::params![&sid, turn_id, &thread_id, now],
            )?;
            Ok(())
        })
        .expect("seed turn");
    };
    let seed_item = |id: &str, turn_id: &str, pos: i64, kind: &str, data: Value| {
        db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO items (session_id, id, thread_id, turn_id, position, kind, status, data, created_at, updated_at) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?9, ?7, ?8, ?8)",
                af_desk_db::rusqlite::params![&sid, id, &thread_id, turn_id, pos, kind, data.to_string(), now, data["status"].as_str().unwrap_or("in_progress")],
            )?;
            Ok(())
        })
        .expect("seed item");
    };
    let seed_inbox = |inbox_id: &str, item_id: Option<&str>, req_id: &str, title: &str| {
        db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO inbox_items (id, kind, status, priority, notify, title, body, project_id, session_id, thread_id, item_id, request_id, attempts, created_at, updated_at) \
                 VALUES (?1, 'approval', 'open', 'high', 'needs_you', ?8, '', ?2, ?3, ?4, ?5, ?6, 1, ?7, ?7)",
                af_desk_db::rusqlite::params![inbox_id, &project_id, &sid, &thread_id, item_id, req_id, now, title],
            )?;
            Ok(())
        })
        .expect("seed inbox");
    };
    let read_inbox = |inbox_id: &str| -> (String, Option<String>) {
        db.with_conn(|conn| {
            conn.query_row(
                "SELECT status, resolution FROM inbox_items WHERE id = ?1",
                [inbox_id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .map_err(Into::into)
        })
        .expect("read inbox")
    };
    let pair_mobile = |scope: &str, device_id: &str| {
        let sid_dev = device_id.to_string();
        let sc = scope.to_string();
        async move {
            let (st, pair_code) = req_json(
                p,
                "POST",
                "/api/network/mobile-pair",
                Some(json!({ "allowLoopback": true, "scope": sc })),
            )
            .await;
            assert_eq!(st, StatusCode::OK, "{pair_code}");
            let (st, auth) = send_raw(
                p,
                "POST",
                "/api/auth/pair/exchange",
                None,
                &[],
                Some(json!({
                    "code": pair_code["code"],
                    "env": pair_code["environmentId"],
                    "deviceId": sid_dev,
                    "deviceName": sid_dev,
                    "platform": "ios",
                })),
            )
            .await;
            assert_eq!(st, StatusCode::OK, "{auth}");
            auth["sessionToken"]
                .as_str()
                .or_else(|| auth["accessToken"].as_str())
                .unwrap()
                .to_string()
        }
    };

    let seed_approval =
        |name: &str, req_id: &str, linked: Option<&str>, data: Value, plans: &[&str]| {
            seed_turn(name);
            for (pos, text) in plans.iter().enumerate() {
                seed_item(
                    &format!("p-{name}-{pos}"),
                    name,
                    pos as i64,
                    "plan",
                    json!({"text":text}),
                );
            }
            seed_item(name, name, plans.len() as i64, "approval_request", data);
            seed_inbox(&format!("inb-{name}"), linked, req_id, "Approval");
        };
    let respond = format!("/api/sessions/{sid}/respond");
    let approve = |id: &str, decision: &str| {
        req_json(
            p,
            "POST",
            &respond,
            Some(json!({"requestId":id, "response":{"kind":"approval","decision":decision}})),
        )
    };
    let check_empty = async |name: &str, req_id: &str| {
        let inbox_id = format!("inb-{name}");
        for decision in ["allow_once", "allow_session"] {
            let (st, body) = approve(req_id, decision).await;
            assert_eq!(st, StatusCode::BAD_REQUEST, "{name}/{decision}: {body}");
            assert_eq!(body["error"]["code"], "empty_plan_approval", "{body}");
            assert_eq!(read_inbox(&inbox_id), ("open".into(), None));
        }
        let (st, body) = req_json(p, "POST", &format!("/api/inbox/{inbox_id}/resolve"), None).await;
        assert_eq!(st, StatusCode::BAD_REQUEST, "{name}/resolve: {body}");
        assert_eq!(body["error"]["code"], "empty_plan_approval", "{body}");
        assert_eq!(read_inbox(&inbox_id), ("open".into(), None));
    };
    for (name, plans, input) in [
        (
            "line-separator",
            vec![],
            json!({"plan":"```json\u{2028}null\u{2028}```"}),
        ),
        (
            "paragraph-separator",
            vec![],
            json!({"plan":"```json\u{2029}null\u{2029}```"}),
        ),
        (
            "other-space",
            vec![],
            json!({"plan":"```json\u{000b}\u{000c}\u{0085}null\u{0085}```"}),
        ),
        ("nbsp", vec![], json!({"plan":"{\u{00A0}}"})),
        ("braces", vec!["{}"], Value::Null),
        ("whitespace", vec!["   \n\t  "], Value::Null),
        ("fenced", vec!["```json\n{}\n```"], Value::Null),
        ("invisible", vec!["\u{200B}\u{FEFF}  "], Value::Null),
        ("missing", vec![], Value::Null),
        ("title", vec![], json!({"title":"Exit"})),
        ("space", vec![], json!({"plan":"   \n  "})),
        ("json-plan", vec!["{\"plan\":\"  \"}"], Value::Null),
        ("joiner", vec!["\u{2060}"], Value::Null),
        ("bom", vec!["\u{FEFF}{}"], Value::Null),
        ("zwsp", vec!["\u{200B}{}"], Value::Null),
        ("fenced-bom", vec!["```json\n\u{FEFF}{}\n```"], Value::Null),
        ("nested", vec!["[{},[]]"], Value::Null),
        ("array-null", vec!["[null]"], Value::Null),
        ("array-str", vec!["[\"\"]"], Value::Null),
        ("nested-tool", vec![], json!({"plan":"[{},[]]"})),
        ("wj-tool", vec![], json!({"plan":"\u{2060}"})),
        ("title-only", vec!["{\"title\":\"Exit\"}"], Value::Null),
        ("title-str", vec![], json!("{\"title\":\"Exit\"}")),
        ("prompts", vec![], json!("{\"allowedPrompts\":[]}")),
        ("inner-wj", vec![], json!({"plan":"{\u{2060}}"})),
        (
            "inner-nested",
            vec![],
            json!({"plan":"[{\u{2060}},[\u{200B}]]"}),
        ),
        ("inner-bom", vec!["\u{FEFF}{\u{2060}}"], Value::Null),
        ("null-plan", vec![], json!({"plan":null})),
        ("latest", vec!["1. Old valid", "{}"], Value::Null),
    ] {
        let name = format!("empty-{name}");
        let req_id = format!("req-{name}");
        let data = json!({"requestId":req_id,"action":"plan","toolInput":input});
        seed_approval(&name, &req_id, Some(&name), data, &plans);
        check_empty(&name, &req_id).await;
    }
    seed_inbox("inb-lost", Some("lost"), "lost", "Approval");
    check_empty("lost", "lost").await;
    seed_inbox("inb-unlinked", None, "unlinked", "Plan approval (empty)");
    check_empty("unlinked", "unlinked").await;
    seed_approval(
        "incomplete",
        "incomplete",
        Some("incomplete"),
        json!({"requestId":"incomplete"}),
        &[],
    );
    check_empty("incomplete", "incomplete").await;
    for (name, stored_kind, link, text) in [
        ("mirror-empty", "approval_request", true, "{}"),
        ("mirror-deny", "approval_request", true, "1. 검증 실행"),
        ("data-empty", "tool_call", false, "{}"),
        ("data-valid", "tool_call", true, "1. 검증 실행"),
    ] {
        seed_turn(name);
        let plan_id = format!("plan-{name}");
        seed_item(
            &plan_id,
            name,
            0,
            if stored_kind == "approval_request" {
                "plan"
            } else {
                "assistant_message"
            },
            json!({"id":plan_id,"kind":"plan","status":"completed","text":text}),
        );
        seed_item(
            name,
            name,
            1,
            stored_kind,
            json!({
                "id":name,"kind":"approval_request","status":"in_progress","requestId":name,
                "action":"plan","title":"Plan approval","options":["allow_once","deny"]
            }),
        );
        seed_inbox(
            &format!("inb-{name}"),
            link.then_some(name),
            name,
            "Approval",
        );
        if text == "{}" {
            check_empty(name, name).await;
        }
    }
    seed_turn("live");
    seed_item(
        "live-call",
        "live",
        0,
        "tool_call",
        json!({
            "id":"live-call","kind":"tool_call","status":"in_progress","toolKind":"command","toolName":"Shell","title":"pwd"
        }),
    );
    seed_item(
        "live",
        "live",
        1,
        "approval_request",
        json!({
            "id":"live","kind":"approval_request","status":"in_progress","requestId":"live",
            "action":"command","toolName":"Shell","title":"Plan: run migration","toolCallItemId":"live-call","command":"pwd","options":["allow_once","deny"]
        }),
    );
    seed_inbox("inb-live", Some("live"), "live", "Plan: run migration");
    for (name, id, link, data) in [
        (
            "generic",
            "generic",
            Some("generic"),
            json!({"action":"tool","toolName":"Shell","title":"Plan: run migration"}),
        ),
        (
            "plan-tool",
            "plan-tool",
            Some("plan-tool"),
            json!({"action":"command","toolName":"ExitPlanMode"}),
        ),
        (
            "tab",
            "r",
            None,
            json!({"requestId":"\tr\t","action":"plan"}),
        ),
        (
            "unicode",
            "wide",
            None,
            json!({"request_id":"\n\u{3000}wide\u{00a0}","action":"plan"}),
        ),
        (
            "missing-link",
            "snake",
            Some("missing-item"),
            json!({"request_id":"snake","action":"plan"}),
        ),
        (
            "blank",
            "b",
            None,
            json!({"requestId":"","request_id":"b","toolName":null,"tool_name":"ExitPlanMode","toolInput":null,"tool_input":{}}),
        ),
        (
            "invalid",
            "i",
            None,
            json!({"requestId":42,"request_id":"i","toolKind":"  ","tool_kind":"plan"}),
        ),
        (
            "name",
            "n",
            None,
            json!({"requestId":"n","toolName":"","tool_name":"ExitPlanMode"}),
        ),
    ] {
        seed_approval(name, id, link, data, &[]);
        check_empty(name, id).await;
    }
    for (id, link, data) in [
        (
            "mixed",
            None,
            json!({"requestId":"other","request_id":"mixed","action":"plan"}),
        ),
        (
            "mismatch",
            Some("mismatch"),
            json!({"requestId":null,"request_id":"req-other","action":"plan"}),
        ),
    ] {
        seed_approval(id, id, link, data, &[]);
        let (st, body) = approve(id, "allow_once").await;
        assert_eq!(st, StatusCode::CONFLICT, "{id}: {body}");
        assert_eq!(body["error"]["code"], "request_id_mismatch", "{body}");
        assert_eq!(read_inbox(&format!("inb-{id}")), ("open".into(), None));
    }
    let mobile_std = pair_mobile("mobile:standard", "dev-plan-std").await;
    let mobile_ro = pair_mobile("mobile:readonly", "dev-plan-ro").await;
    let (st_std, body_std) = send_raw(
        p,
        "POST",
        &format!("/api/sessions/{sid}/respond"),
        Some(&mobile_std),
        &[],
        Some(json!({
            "requestId": "req-empty-braces",
            "response": { "kind": "approval", "decision": "allow_once" },
        })),
    )
    .await;
    assert_eq!(st_std, StatusCode::BAD_REQUEST, "{body_std}");
    assert_eq!(
        body_std["error"]["code"], "empty_plan_approval",
        "{body_std}"
    );
    assert_eq!(read_inbox("inb-empty-braces"), ("open".to_string(), None));

    let (st_ro, body_ro) = send_raw(
        p,
        "POST",
        &format!("/api/sessions/{sid}/respond"),
        Some(&mobile_ro),
        &[],
        Some(json!({
            "requestId": "req-empty-braces",
            "response": { "kind": "approval", "decision": "allow_once" },
        })),
    )
    .await;
    assert_eq!(st_ro, StatusCode::FORBIDDEN, "{body_ro}");
    assert_eq!(read_inbox("inb-empty-braces"), ("open".to_string(), None));

    let (st, rev_empty) = req_json(
        p,
        "POST",
        &format!("/api/sessions/{sid}/respond"),
        Some(json!({
            "requestId": "req-empty-braces",
            "response": { "kind": "approval", "decision": "deny", "message": "계획 본문을 채워 주세요" },
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{rev_empty}");
    assert_eq!(rev_empty["status"], "dismissed");
    let (rev_st, rev_res) = read_inbox("inb-empty-braces");
    assert_eq!(rev_st, "dismissed");
    let rev_json: Value = serde_json::from_str(rev_res.as_deref().unwrap()).unwrap();
    assert_eq!(rev_json["decision"], "deny");
    assert_eq!(rev_json["message"], "계획 본문을 채워 주세요");

    let (st, stop_empty) = req_json(
        p,
        "POST",
        &format!("/api/sessions/{sid}/respond"),
        Some(json!({
            "requestId": "req-empty-whitespace",
            "response": { "kind": "cancel" },
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{stop_empty}");
    assert_eq!(stop_empty["status"], "dismissed");
    let (stop_st, stop_res) = read_inbox("inb-empty-whitespace");
    assert_eq!(stop_st, "dismissed");
    let stop_json: Value = serde_json::from_str(stop_res.as_deref().unwrap()).unwrap();
    assert_eq!(stop_json["kind"], "cancel");

    for dismissed_id in ["inb-empty-braces", "inb-empty-whitespace"] {
        let (st_reopen, body_reopen) = req_json(
            p,
            "POST",
            &format!("/api/inbox/{dismissed_id}/resolve"),
            Some(json!({ "status": "resolved" })),
        )
        .await;
        assert_eq!(
            st_reopen,
            StatusCode::BAD_REQUEST,
            "{dismissed_id}: {body_reopen}"
        );
        assert_eq!(
            body_reopen["error"]["code"], "empty_plan_approval",
            "{body_reopen}"
        );
        assert_eq!(read_inbox(dismissed_id).0, "dismissed");
    }

    let plan_mode_flag: i64 = db
        .with_conn(|conn| {
            conn.query_row(
                "SELECT plan_mode FROM sessions WHERE id = ?1",
                [&sid],
                |r| r.get(0),
            )
            .map_err(Into::into)
        })
        .expect("read plan_mode");
    assert_eq!(plan_mode_flag, 1);

    seed_approval(
        "visible",
        "visible",
        Some("visible"),
        json!({"requestId":"visible","action":"plan"}),
        &["1. 파일 \u{202E}구조 정리"],
    );
    let ids = ["inb-visible".to_owned(), "inb-empty-braces".to_owned()];
    let (st, body) = req_json(
        p,
        "POST",
        "/api/inbox/batch",
        Some(json!({"ids":ids,"status":"resolved"})),
    )
    .await;
    assert_eq!(st, StatusCode::NOT_FOUND, "{body}");
    assert!(matches!(
        db.mutate_inbox_items(&ids, "resolved", None),
        Err(af_desk_db::DbError::InvalidInput {
            code: "empty_plan_approval",
            ..
        })
    ));
    assert_eq!(read_inbox(&ids[0]), ("open".into(), None));
    assert_eq!(read_inbox(&ids[1]).0, "dismissed");
    let (st, body) = approve("mirror-deny", "deny").await;
    assert_eq!(st, StatusCode::OK, "{body}");
    let denied = read_inbox("inb-mirror-deny");
    assert_eq!(denied.0, "dismissed");
    let (st, body) = req_json(
        p,
        "POST",
        "/api/inbox/inb-mirror-deny/resolve",
        Some(json!({"status":"resolved"})),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{body}");
    assert_eq!(body["error"]["code"], "request_already_settled");
    assert!(matches!(
        db.mutate_inbox_items(
            &["inb-visible".into(), "inb-mirror-deny".into()],
            "resolved",
            None
        ),
        Err(af_desk_db::DbError::Conflict {
            code: "request_already_settled",
            ..
        })
    ));
    assert_eq!(read_inbox("inb-mirror-deny"), denied);
    assert_eq!(read_inbox("inb-visible"), ("open".into(), None));
    for (id, input) in [
        ("null", Value::Null),
        ("blank-input", json!("")),
        ("spaces", json!("  \t")),
    ] {
        seed_approval(
            id,
            id,
            Some(id),
            json!({"requestId":id,"action":"plan","toolInput":input,"tool_input":{"plan":"1. 검증 실행"}}),
            &["{}"],
        );
    }
    for id in [
        "data-valid",
        "live",
        "visible",
        "null",
        "blank-input",
        "spaces",
    ] {
        let (st, body) = approve(id, "allow_once").await;
        assert_eq!(st, StatusCode::OK, "{id}: {body}");
        assert_eq!(body["status"], "resolved");
        let (status, resolution) = read_inbox(&format!("inb-{id}"));
        assert_eq!(status, "resolved");
        assert_eq!(
            serde_json::from_str::<Value>(&resolution.unwrap()).unwrap()["decision"],
            "allow_once"
        );
    }

    let (parent, _) = db
        .create_session(
            &json!({"projectId":project_id,"role":"pm","provider":"claude"}),
            af_desk_db::UsageInitiatorKind::Owner,
        )
        .unwrap();
    db.create_pm_work_plan(&af_desk_db::PmWorkPlanInput {
        parent_session_id: &parent.id,
        project_id: &project_id,
        plan_id: "rollout",
        plan_sha: "sha",
        body_json: "{}",
        tasks: &[af_desk_db::NewPmWorkTask {
            slice: af_desk_db::NewPmSwarmSlice {
                slice_id: "phase-one".into(),
                project_id: project_id.clone(),
                mode: af_desk_db::SliceMode::Plan,
                provenance: af_desk_db::SliceProvenance::User,
                declared_owned_paths_json: "[]".into(),
                plan_id: Some("rollout".into()),
                plan_sha: Some("sha".into()),
                authorized_estop_epoch: 0,
                request_id: af_desk_db::plan_slice_request_id("rollout", "phase-one", 0),
                pinned_provider: "claude".into(),
                pinned_model: "default".into(),
                pinned_effort: None,
            },
            completion: af_desk_db::WorkCompletion::HumanApproval,
            kind: None,
            title: None,
            depends_on: vec![],
        }],
    })
    .unwrap();
    db.decide_pm_batch(&project_id, "rollout", "sha", true, |_, _| Ok(()))
        .unwrap();
    let work_sid = db
        .start_pm_work_session("phase-one", &[], "배포안 검토")
        .unwrap()
        .session_id
        .unwrap();
    let request = db
        .open_pm_work_request(
            &work_sid,
            &af_desk_db::NewWorkRequest {
                request_type: af_desk_db::WorkRequestType::Result,
                title: "계획 승인: 1단계 배포안".into(),
                body: "1. 검증 실행".into(),
                content: json!({"content":"1. 검증 실행"}),
                options: vec![],
            },
        )
        .unwrap();
    let (st, body) = req_json(
        p,
        "POST",
        &format!("/api/inbox/{}/resolve", request.id),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{body}");
    assert_eq!(body["error"]["code"], "work_request_needs_answer");
    let (st, body) = req_json(
        p,
        "POST",
        &format!("/api/sessions/{work_sid}/respond"),
        Some(
            json!({"requestId":request.id,"response":{"kind":"approval","decision":"allow_once"}}),
        ),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "HumanApproval: {body}");
    assert_eq!(read_inbox(&request.id).0, "resolved");
    assert!(
        db.get_pm_work_task("phase-one")
            .unwrap()
            .unwrap()
            .is_accepted()
    );
}
