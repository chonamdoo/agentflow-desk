#![forbid(unsafe_code)]

use std::fs;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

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
    let dir = std::env::temp_dir().join(format!("af-desk-b3-{label}-{nanos}"));
    fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

fn migrations_dir() -> PathBuf {
    af_desk_db::test_support::migrations_dir()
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
        .to_bytes();
    let parsed = serde_json::from_slice::<Value>(&raw).unwrap_or(Value::Null);
    (status, parsed)
}

#[tokio::test]
async fn batch3_sessions_bots_channels_studios_factory_and_negative_guards() {
    let temp = unique_temp_dir("all");
    let lock_home = temp.join("home");
    let data_dir = temp.join("data");
    fs::create_dir_all(&lock_home).expect("lock home");
    fs::create_dir_all(&data_dir).expect("data dir");

    let token = "batch3-test-token-0123456789abcdef";
    let config = Config {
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
        version: "0.2.0-test".to_string(),
        instance_id: "batch3-inst".to_string(),
        attach_port: None,
        headless_host: false,
        enable_ssh_attach: false,
        host_mode: HostMode::Normal,
        resume_cmd: None,
    };

    let srv = spawn_server(config, None).await.expect("spawn server");
    let base = srv.port();

    let (st, s_resp) = http_req(
        base,
        token,
        Method::POST,
        "/api/sessions",
        Some(json!({ "role": "orchestrator", "title": "Orch", "cwd": temp.display().to_string() })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    assert_eq!(s_resp["status"], "started");
    let sid = s_resp["session"]["id"].as_str().expect("sid").to_string();
    assert_eq!(s_resp["sessionId"], sid);

    let (st, patched_session) = http_req(
        base,
        token,
        Method::PATCH,
        &format!("/api/sessions/{sid}"),
        Some(json!({ "title": "Orch Updated" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(patched_session["id"], sid);
    assert_eq!(patched_session["title"], "Orch Updated");

    let (st, q_resp) = http_req(
        base,
        token,
        Method::POST,
        &format!("/api/sessions/{sid}/queue"),
        Some(json!({ "input": { "text": "step 1" }, "sender": "human" })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let qid = q_resp["message"]["id"].as_str().expect("qid").to_string();

    let queue = format!("/api/sessions/{sid}/queue");
    let (st, second) = http_req(
        base,
        token,
        Method::POST,
        &queue,
        Some(json!({ "input": { "text": "second" }, "sender": "pm" })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let second_id = second["message"]["id"].as_str().expect("second id");
    let second_path = format!("{queue}/{second_id}");
    let (st, edited) = http_req(
        base,
        token,
        Method::PATCH,
        &second_path,
        Some(json!({ "text": "edited second" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(edited["id"], second_id);
    assert_eq!(edited["sessionId"], sid);
    assert_eq!(edited["from"], "pm");
    assert_eq!(edited["input"]["text"], "edited second");
    assert_eq!(edited["createdAt"], second["message"]["createdAt"]);
    assert_eq!(edited["messages"].as_array().unwrap().len(), 2);
    let (st, deleted) = http_req(base, token, Method::DELETE, &second_path, None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(deleted["ok"], true);
    assert_eq!(deleted["messages"][0]["id"], qid);
    let (st, sent) = http_req(
        base,
        token,
        Method::POST,
        &format!("{queue}/{qid}/send-now"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(sent["ok"], true);
    assert_eq!(sent["status"], "steered");
    assert_eq!(sent["sent"]["id"], qid);
    assert_eq!(sent["messages"], json!([]));

    let (st, arch_resp) = http_req(
        base,
        token,
        Method::POST,
        &format!("/api/sessions/{sid}/archive"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(arch_resp["worktree"]["status"], "none");

    let (st, err_resp) = http_req(
        base,
        token,
        Method::POST,
        &format!("/api/sessions/{sid}/steer"),
        Some(json!({ "text": "late" })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT);
    assert_eq!(err_resp["error"]["code"], "role_session_archived");

    let (st, bot_resp) = http_req(
        base,
        token,
        Method::POST,
        "/api/bots",
        Some(json!({ "slug": "sec-bot", "displayName": "Sec Bot", "kind": "specialist", "role": "ops" })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let bot_id = bot_resp["bot"]["botId"]
        .as_str()
        .expect("botId")
        .to_string();

    let (st, run_resp) = http_req(
        base,
        token,
        Method::POST,
        &format!("/api/bots/{bot_id}/runs"),
        Some(json!({ "domain": "custom" })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let run_id = run_resp["runId"].as_str().expect("runId").to_string();
    let step_id = run_resp["stepId"].as_str().expect("stepId").to_string();

    let (st, email_create_err) = http_req(
        base,
        token,
        Method::POST,
        &format!("/api/bots/{bot_id}/approvals"),
        Some(json!({ "runId": run_id, "stepId": step_id, "channel": "email" })),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN);
    assert_eq!(
        email_create_err["error"]["code"],
        "email_approval_channel_forbidden"
    );

    let (st, app_resp) = http_req(
        base,
        token,
        Method::POST,
        &format!("/api/bots/{bot_id}/approvals"),
        Some(json!({ "runId": run_id, "stepId": step_id, "channel": "desktop" })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let aid = app_resp["approvalId"].as_str().expect("aid").to_string();

    let (st, email_exec_err) = http_req(
        base,
        token,
        Method::POST,
        &format!("/api/bots/{bot_id}/approvals/{aid}/execute"),
        Some(json!({ "decision": "approve", "runId": run_id, "stepId": step_id, "channel": "email" })),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN);
    assert_eq!(
        email_exec_err["error"]["code"],
        "email_approval_channel_forbidden"
    );

    let (st, wrong_step_err) = http_req(
        base,
        token,
        Method::POST,
        &format!("/api/bots/{bot_id}/approvals/{aid}/execute"),
        Some(json!({ "decision": "approve", "runId": run_id, "stepId": "other-step" })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT);
    assert_eq!(
        wrong_step_err["error"]["code"],
        "approval_already_consumed_or_mismatched"
    );

    let (st, exec_ok) = http_req(
        base,
        token,
        Method::POST,
        &format!("/api/bots/{bot_id}/approvals/{aid}/execute"),
        Some(json!({ "decision": "approve", "runId": run_id, "stepId": step_id })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(exec_ok["status"], "consumed");

    let (st, replay_err) = http_req(
        base,
        token,
        Method::POST,
        &format!("/api/bots/{bot_id}/approvals/{aid}/execute"),
        Some(json!({ "decision": "approve", "runId": run_id, "stepId": step_id })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT);
    assert_eq!(
        replay_err["error"]["code"],
        "approval_already_consumed_or_mismatched"
    );

    let (st, _) = http_req(
        base,
        token,
        Method::POST,
        "/api/bots/estop",
        Some(json!({ "enabled": true })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    let (st, estop_err) = http_req(
        base,
        token,
        Method::POST,
        &format!("/api/bots/{bot_id}/runs"),
        Some(json!({ "domain": "custom" })),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN);
    assert_eq!(estop_err["error"]["code"], "estop_active");

    let (st, estop_off) = http_req(
        base,
        token,
        Method::POST,
        "/api/bots/estop",
        Some(json!({ "active": false })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(estop_off["active"], false);

    let (st, resumed_run) = http_req(
        base,
        token,
        Method::POST,
        &format!("/api/bots/{bot_id}/runs"),
        Some(json!({ "domain": "custom", "prompt": "after estop" })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    assert_eq!(resumed_run["run"]["prompt"], "after estop");

    let (st, _) = http_req(
        base,
        token,
        Method::GET,
        "/api/studios/studio-1/unknown-endpoint",
        None,
    )
    .await;
    assert_eq!(st, StatusCode::NOT_FOUND);

    let (st, _) = http_req(base, token, Method::POST, "/api/voice/unknown", None).await;
    assert_eq!(st, StatusCode::NOT_FOUND);

    for bad_url in [
        "http://127.0.0.1:8080/hook",
        "http://169.254.169.254/latest/meta-data/",
        "http://10.0.0.5/internal",
        "http://[::1]/loopback",
    ] {
        let (st, ssrf_err) = http_req(
            base,
            token,
            Method::POST,
            "/api/connectors",
            Some(json!({ "kind": "slack", "label": "bad", "webhookUrl": bad_url })),
        )
        .await;
        assert_eq!(st, StatusCode::FORBIDDEN);
        assert_eq!(ssrf_err["error"]["code"], "ssrf_blocked");
    }

    let (st, studio_resp) = http_req(
        base,
        token,
        Method::POST,
        "/api/studios",
        Some(json!({ "name": "Main Studio" })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    assert!(studio_resp["id"].as_str().is_some());

    let proj_dir = temp.join("proj-b3");
    fs::create_dir_all(proj_dir.join(".git")).expect("proj git dir");
    let (st, created_proj) = http_req(
        base,
        token,
        Method::POST,
        "/api/projects",
        Some(json!({ "id": "proj-b3", "name": "Batch3 Factory", "path": proj_dir })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    assert_eq!(created_proj["project"]["id"], "proj-b3");

    let (st, wf_disabled) = http_req(
        base,
        token,
        Method::POST,
        "/api/projects/proj-b3/factory/admit",
        Some(json!({ "workKey": "issue-1", "stage": "queued" })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT);
    assert_eq!(wf_disabled["error"]["code"], "factory_disabled");

    let (st, _) = http_req(
        base,
        token,
        Method::PATCH,
        "/api/settings",
        Some(json!({ "factory": { "enabled": true } })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    let (st, wf_resp) = http_req(
        base,
        token,
        Method::POST,
        "/api/projects/proj-b3/factory/admit",
        Some(json!({ "workKey": "issue-1", "stage": "queued" })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    assert_eq!(wf_resp["projectId"], "proj-b3");

    srv.shutdown().await;
    let _ = fs::remove_dir_all(&temp);
}

#[tokio::test]
async fn c02_3_archived_worker_rejects_writes_with_409_distinguished_from_pm_409_and_agy_503() {
    let temp = unique_temp_dir("c02-archived-worker");
    let lock_home = temp.join("home");
    let data_dir = temp.join("data");
    let work_dir = temp.join("workspace");
    fs::create_dir_all(&lock_home).expect("lock home");
    fs::create_dir_all(&data_dir).expect("data dir");
    fs::create_dir_all(&work_dir).expect("work dir");

    let token = "c02-archived-worker-token-0123456789abcdef";
    let config = Config {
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
        version: "0.2.0-test".to_string(),
        instance_id: "c02-archived-worker-inst".to_string(),
        attach_port: None,
        headless_host: true,
        enable_ssh_attach: false,
        host_mode: HostMode::Normal,
        resume_cmd: None,
    };

    let srv = spawn_server(config, None).await.expect("spawn server");
    let base = srv.port();

    for provider in ["claude", "codex", "agy"] {
        let (st_create, created) = http_req(
            base,
            token,
            Method::POST,
            "/api/sessions",
            Some(json!({
                "provider": provider,
                "role": "worker",
                "cwd": work_dir.to_string_lossy(),
                "title": format!("C02 worker {provider}")
            })),
        )
        .await;
        assert_eq!(st_create, StatusCode::CREATED, "{provider}: {created}");
        let sid = created["session"]["id"]
            .as_str()
            .expect("worker session id")
            .to_string();

        let (st_arch, arch) = http_req(
            base,
            token,
            Method::POST,
            &format!("/api/sessions/{sid}/archive"),
            None,
        )
        .await;
        assert_eq!(st_arch, StatusCode::OK, "{provider}: {arch}");

        for (path, body) in [
            (
                format!("/api/sessions/{sid}/messages"),
                json!({ "text": "blocked archived worker message" }),
            ),
            (
                format!("/api/sessions/{sid}/steer"),
                json!({ "text": "blocked archived worker steer" }),
            ),
            (format!("/api/sessions/{sid}/compact"), json!({})),
            (
                format!("/api/sessions/{sid}/queue"),
                json!({ "input": { "text": "blocked archived worker queue" } }),
            ),
        ] {
            let (st_err, err_body) = http_req(base, token, Method::POST, &path, Some(body)).await;
            assert_eq!(
                st_err,
                StatusCode::CONFLICT,
                "{provider} {path}: {err_body}"
            );
            assert_eq!(
                err_body["error"]["code"],
                json!("session_archived"),
                "{provider} {path}: {err_body}"
            );
        }

        let (st_snap, snap) = http_req(
            base,
            token,
            Method::GET,
            &format!("/api/sessions/{sid}/snapshot"),
            None,
        )
        .await;
        assert_eq!(st_snap, StatusCode::OK, "{provider}: {snap}");
        assert_eq!(snap["turns"].as_array().map(Vec::len), Some(0));
        assert_eq!(snap["items"].as_array().map(Vec::len), Some(0));

        let (st_int, int_body) = http_req(
            base,
            token,
            Method::POST,
            &format!("/api/sessions/{sid}/interrupt"),
            Some(json!({})),
        )
        .await;
        assert_eq!(st_int, StatusCode::OK, "{provider}: {int_body}");

        let (st_stop, stop_body) = http_req(
            base,
            token,
            Method::POST,
            &format!("/api/sessions/{sid}/stop"),
            Some(json!({})),
        )
        .await;
        assert_eq!(st_stop, StatusCode::OK, "{provider}: {stop_body}");

        let (st_patch, patched) = http_req(
            base,
            token,
            Method::PATCH,
            &format!("/api/sessions/{sid}"),
            Some(json!({ "title": format!("Renamed archived {provider}") })),
        )
        .await;
        assert_eq!(st_patch, StatusCode::OK, "{provider}: {patched}");

        let (st_unarch, unarch) = http_req(
            base,
            token,
            Method::POST,
            &format!("/api/sessions/{sid}/unarchive"),
            None,
        )
        .await;
        assert_eq!(st_unarch, StatusCode::OK, "{provider}: {unarch}");

        let (st_q_after, q_after) = http_req(
            base,
            token,
            Method::POST,
            &format!("/api/sessions/{sid}/queue"),
            Some(json!({ "input": { "text": "allowed after unarchive" } })),
        )
        .await;
        assert_eq!(st_q_after, StatusCode::CREATED, "{provider}: {q_after}");
    }

    for provider in ["claude", "codex"] {
        let (st_pm, pm_created) = http_req(
            base,
            token,
            Method::POST,
            "/api/sessions",
            Some(json!({
                "provider": provider,
                "role": "pm",
                "cwd": work_dir.to_string_lossy(),
                "title": format!("C02 pm {provider}")
            })),
        )
        .await;
        assert_eq!(st_pm, StatusCode::CREATED, "{provider}: {pm_created}");
        let pm_sid = pm_created["session"]["id"]
            .as_str()
            .expect("pm session id")
            .to_string();

        let (st_pm_arch, _) = http_req(
            base,
            token,
            Method::POST,
            &format!("/api/sessions/{pm_sid}/archive"),
            None,
        )
        .await;
        assert_eq!(st_pm_arch, StatusCode::OK);

        let (st_pm_msg, pm_err) = http_req(
            base,
            token,
            Method::POST,
            &format!("/api/sessions/{pm_sid}/messages"),
            Some(json!({ "text": "blocked archived pm" })),
        )
        .await;
        assert_eq!(st_pm_msg, StatusCode::CONFLICT, "{provider}: {pm_err}");
        assert_eq!(pm_err["error"]["code"], json!("role_session_archived"));
    }

    let (st_agy_pm, agy_pm_err) = http_req(
        base,
        token,
        Method::POST,
        "/api/sessions",
        Some(json!({
            "provider": "agy",
            "role": "pm",
            "cwd": work_dir.to_string_lossy(),
            "title": "C02 agy pm readonly refusal"
        })),
    )
    .await;
    assert_eq!(
        st_agy_pm,
        StatusCode::SERVICE_UNAVAILABLE,
        "agy pm read-only refusal must remain 503: {agy_pm_err}"
    );
    assert_eq!(agy_pm_err["error"]["code"], json!("capability_unavailable"));

    srv.shutdown().await;
    let _ = fs::remove_dir_all(&temp);
}

#[tokio::test]
async fn i1_session_mixed_attachments_and_send_now_conflict_preserve_active_turn() {
    let temp = unique_temp_dir("i1-mixed");
    let lock_home = temp.join("home");
    let data_dir = temp.join("data");
    let work_dir = temp.join("work");
    fs::create_dir_all(&lock_home).expect("lock home");
    fs::create_dir_all(&data_dir).expect("data dir");
    fs::create_dir_all(&work_dir).expect("work dir");

    let token = "i1-mixed-test-token-0123456789abcdef";
    let config = Config {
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
        version: "0.2.0-test".to_string(),
        instance_id: "i1-mixed-inst".to_string(),
        attach_port: None,
        headless_host: false,
        enable_ssh_attach: false,
        host_mode: HostMode::Normal,
        resume_cmd: None,
    };

    let srv = spawn_server(config, None).await.expect("spawn server");
    let base = srv.port();

    let png_bytes = |v: u8| -> Vec<u8> {
        let mut out = vec![0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a];
        out.extend_from_slice(&[0, 0, 0, 13, b'I', b'H', b'D', b'R']);
        out.extend_from_slice(&[0, 0, 0, 1, 0, 0, 0, 1, 8, 2, 0, 0, 0]);
        out.extend_from_slice(&[0, 0, 0, v]);
        out.extend_from_slice(&[0, 0, 0, 0, b'I', b'E', b'N', b'D', 0xae, 0x42, 0x60, 0x82]);
        out
    };
    let png_a_b64 = af_desk_server::chat_attachments::encode_base64(&png_bytes(1));
    let png_c_b64 = af_desk_server::chat_attachments::encode_base64(&png_bytes(2));
    let png_d_b64 = af_desk_server::chat_attachments::encode_base64(&png_bytes(3));

    let (st_create, created) = http_req(
        base,
        token,
        Method::POST,
        "/api/sessions",
        Some(json!({
            "provider": "codex",
            "role": "worker",
            "cwd": work_dir.to_string_lossy(),
            "title": "I1 Mixed",
            "text": "initial with A",
            "attachments": [
                {
                    "name": "A.png",
                    "mimeType": "image/png",
                    "imageNumber": 99,
                    "dataBase64": png_a_b64,
                }
            ]
        })),
    )
    .await;
    assert_eq!(st_create, StatusCode::CREATED, "create: {created}");
    let sid = created["session"]["id"].as_str().expect("sid").to_string();

    let (st_snap1, snap1) = http_req(
        base,
        token,
        Method::GET,
        &format!("/api/sessions/{sid}/snapshot"),
        None,
    )
    .await;
    assert_eq!(st_snap1, StatusCode::OK, "snap1: {snap1}");
    let db = af_desk_db::DeskDb::open(&data_dir.join("agentflow.db"), Some(&migrations_dir()))
        .expect("open db");
    let active_turn_id = created["turnId"]
        .as_str()
        .or_else(|| snap1["turns"][0]["id"].as_str())
        .expect("turn1 id")
        .to_string();
    let turn1_atts = db
        .with_conn(|conn| {
            let raw: String = conn.query_row(
                "SELECT data FROM items WHERE turn_id = ?1 AND kind = 'user_message' ORDER BY position, rowid LIMIT 1",
                [&active_turn_id],
                |r| r.get(0),
            )?;
            let val: Value = serde_json::from_str(&raw)?;
            Ok(val["input"]["attachments"]
                .as_array()
                .cloned()
                .unwrap_or_default())
        })
        .expect("turn1 attachments");
    assert_eq!(turn1_atts.len(), 1, "turn1 must have A: {turn1_atts:?}");
    let a_id = turn1_atts[0]["id"].as_str().expect("A id").to_string();
    assert_eq!(
        turn1_atts[0]["imageNumber"],
        json!(1),
        "A must be #1: {turn1_atts:?}"
    );
    assert!(
        turn1_atts[0].get("sha256").is_some(),
        "A must record sha256: {turn1_atts:?}"
    );

    db.with_write_tx(|tx| {
        tx.execute(
            "UPDATE turns SET status = 'running', completed_at = NULL WHERE id = ?1",
            [&active_turn_id],
        )?;
        Ok(())
    })
    .expect("keep turn 1 running");

    let (st_msg, msg_resp) = http_req(
        base,
        token,
        Method::POST,
        &format!("/api/sessions/{sid}/messages"),
        Some(json!({
            "text": "mixed follow up",
            "attachments": [
                {
                    "id": a_id,
                    "source": { "type": "artifact", "artifactId": a_id },
                    "imageNumber": 99,
                },
                {
                    "name": "C.png",
                    "mimeType": "image/png",
                    "imageNumber": 55,
                    "dataBase64": png_c_b64,
                }
            ]
        })),
    )
    .await;
    assert_eq!(st_msg, StatusCode::OK, "follow-up: {msg_resp}");
    let queued_turn_id = msg_resp["turnId"].as_str().expect("turn2 id").to_string();

    let mixed_atts = db
        .with_conn(|conn| {
            let raw: String = conn.query_row(
                "SELECT data FROM items WHERE turn_id = ?1 AND kind = 'user_message' ORDER BY position, rowid LIMIT 1",
                [&queued_turn_id],
                |r| r.get(0),
            )?;
            let val: Value = serde_json::from_str(&raw)?;
            Ok(val["input"]["attachments"]
                .as_array()
                .cloned()
                .unwrap_or_default())
        })
        .expect("turn2 attachments");
    assert_eq!(
        mixed_atts.len(),
        2,
        "both A and C must persist: {mixed_atts:?}"
    );
    assert_eq!(mixed_atts[0]["id"], json!(a_id));
    assert_eq!(mixed_atts[0]["imageNumber"], json!(1));
    assert_eq!(mixed_atts[1]["name"], json!("C.png"));
    assert_eq!(mixed_atts[1]["imageNumber"], json!(2));

    let (st_q3, q3_resp) = http_req(
        base,
        token,
        Method::POST,
        &format!("/api/sessions/{sid}/messages"),
        Some(json!({
            "text": "corrupted queued turn",
            "attachments": [
                {
                    "name": "D.png",
                    "mimeType": "image/png",
                    "dataBase64": png_d_b64,
                }
            ]
        })),
    )
    .await;
    assert_eq!(st_q3, StatusCode::OK, "q3: {q3_resp}");
    let q3_turn_id = q3_resp["turnId"].as_str().expect("turn3 id").to_string();
    let d_path = db
        .with_conn(|conn| {
            let raw: String = conn.query_row(
                "SELECT data FROM items WHERE turn_id = ?1 AND kind = 'user_message' ORDER BY position, rowid LIMIT 1",
                [&q3_turn_id],
                |r| r.get(0),
            )?;
            let val: Value = serde_json::from_str(&raw)?;
            Ok(val["input"]["attachments"][0]["path"]
                .as_str()
                .expect("D path")
                .to_string())
        })
        .expect("D path query");
    fs::remove_file(&d_path).expect("delete D");

    let (st_sn, sn_body) = http_req(
        base,
        token,
        Method::POST,
        &format!("/api/sessions/{sid}/queue/turn-{q3_turn_id}/send-now"),
        None,
    )
    .await;
    assert_eq!(st_sn, StatusCode::CONFLICT, "send_now must 409: {sn_body}");
    assert_eq!(sn_body["error"]["code"], json!("attachment_unavailable"));

    let turn1_status: String = db
        .with_conn(|conn| {
            conn.query_row(
                "SELECT status FROM turns WHERE id = ?1",
                [&active_turn_id],
                |r| r.get(0),
            )
            .map_err(Into::into)
        })
        .expect("turn1 status");
    assert_eq!(
        turn1_status, "running",
        "active turn must NOT be aborted when send_now attachment is unavailable"
    );

    srv.shutdown().await;
    let _ = fs::remove_dir_all(&temp);
}

#[tokio::test]
async fn r2_create_session_rejects_duplicate_and_oversized_refs_without_orphan_session() {
    let temp = unique_temp_dir("r2-precheck");
    let lock_home = temp.join("home");
    let data_dir = temp.join("data");
    let work_dir = temp.join("work");
    fs::create_dir_all(&lock_home).expect("lock home");
    fs::create_dir_all(&data_dir).expect("data dir");
    fs::create_dir_all(&work_dir).expect("work dir");

    let token = "r2-precheck-test-token-0123456789abcdef";
    let config = Config {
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
        version: "0.2.0-test".to_string(),
        instance_id: "r2-precheck-inst".to_string(),
        attach_port: None,
        headless_host: false,
        enable_ssh_attach: false,
        host_mode: HostMode::Normal,
        resume_cmd: None,
    };

    let srv = spawn_server(config, None).await.expect("spawn server");
    let base = srv.port();

    let png_bytes = vec![
        0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a, 0, 0, 0, 13, b'I', b'H', b'D', b'R', 0, 0,
        0, 1, 0, 0, 0, 1, 8, 2, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0, b'I', b'E', b'N', b'D', 0xae,
        0x42, 0x60, 0x82,
    ];
    let png_b64 = af_desk_server::chat_attachments::encode_base64(&png_bytes);
    let (st_seed, seed_resp) = http_req(
        base,
        token,
        Method::POST,
        "/api/sessions",
        Some(json!({
            "provider": "codex",
            "role": "worker",
            "cwd": work_dir.to_string_lossy(),
            "title": "R2 Seed",
            "text": "seed",
            "attachments": [{
                "name": "seed.png",
                "mimeType": "image/png",
                "dataBase64": png_b64,
            }]
        })),
    )
    .await;
    assert_eq!(st_seed, StatusCode::CREATED, "seed: {seed_resp}");
    let seed_sid = seed_resp["session"]["id"]
        .as_str()
        .expect("sid")
        .to_string();
    let db = af_desk_db::DeskDb::open(&data_dir.join("agentflow.db"), Some(&migrations_dir()))
        .expect("open db");
    let seed_art_id: String = db
        .with_conn(|conn| {
            conn.query_row(
                "SELECT id FROM artifacts WHERE session_id = ?1 LIMIT 1",
                [&seed_sid],
                |r| r.get(0),
            )
            .map_err(Into::into)
        })
        .expect("seed artifact id");

    let (st_dup, dup_resp) = http_req(
        base,
        token,
        Method::POST,
        "/api/sessions",
        Some(json!({
            "provider": "codex",
            "role": "worker",
            "cwd": work_dir.to_string_lossy(),
            "title": "R2 Dup",
            "text": "dup",
            "attachments": [
                { "id": seed_art_id, "source": { "type": "artifact", "artifactId": seed_art_id } },
                { "id": seed_art_id, "source": { "type": "artifact", "artifactId": seed_art_id } }
            ]
        })),
    )
    .await;
    assert_eq!(st_dup, StatusCode::BAD_REQUEST, "dup: {dup_resp}");
    assert_eq!(dup_resp["error"]["code"], json!("duplicate_attachment"));

    let big_dir = data_dir.join("chat-attachments/sessions/r2-big");
    fs::create_dir_all(&big_dir).expect("mkdir big");
    let big_path = big_dir.join("big.png");
    let big_len = af_desk_server::chat_attachments::MAX_SINGLE_ATTACHMENT_BYTES + 1;
    fs::File::create(&big_path)
        .expect("create big")
        .set_len(big_len as u64)
        .expect("set_len big");
    let big_id = format!("big-{}", af_desk_db::write::new_uuid());
    db.with_write_tx(|tx| {
        af_desk_db::write_sessions::register_artifact_tx(
            tx,
            &af_desk_db::write_sessions::RegisterArtifactParams {
                id: &big_id,
                kind: "image",
                name: "big.png",
                media_type: "image/png",
                rel_path: "chat-attachments/sessions/r2-big/big.png",
                size_bytes: big_len as i64,
                sha256: Some("0000"),
                project_id: None,
                session_id: Some(&seed_sid),
                thread_id: None,
                item_id: None,
            },
        )
    })
    .expect("register big artifact");

    let (st_big, big_resp) = http_req(
        base,
        token,
        Method::POST,
        "/api/sessions",
        Some(json!({
            "provider": "codex",
            "role": "worker",
            "cwd": work_dir.to_string_lossy(),
            "title": "R2 Big",
            "text": "big",
            "attachments": [
                { "id": big_id, "source": { "type": "artifact", "artifactId": big_id } }
            ]
        })),
    )
    .await;
    assert_eq!(st_big, StatusCode::PAYLOAD_TOO_LARGE, "big: {big_resp}");
    assert_eq!(big_resp["error"]["code"], json!("attachment_too_large"));

    let session_count: i64 = db
        .with_conn(|conn| {
            conn.query_row("SELECT COUNT(*) FROM sessions", [], |r| r.get(0))
                .map_err(Into::into)
        })
        .expect("count sessions");
    assert_eq!(session_count, 1);

    srv.shutdown().await;
    let _ = fs::remove_dir_all(&temp);
}
