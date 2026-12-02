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
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../app/apps/server/drizzle")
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

    let (st, _) = http_req(
        base,
        token,
        Method::POST,
        &format!("/api/sessions/{sid}/queue/{qid}/send-now"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);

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
