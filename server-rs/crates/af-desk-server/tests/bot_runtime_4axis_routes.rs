#![forbid(unsafe_code)]

use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use af_desk_db::write::sha256_lower_hex;
use af_desk_server::config::{Config, HostMode};
use af_desk_server::routes_batch2::af_cli::{
    AfCallKind, AfInvokeOptions, default_af_timeout, invoke_af_with_options, resolve_af_executable,
};
use af_desk_server::server::spawn_server;
use http_body_util::{BodyExt, Full};
use hyper::{Method, Request, StatusCode};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::TcpStream;

static ENV_LOCK: Mutex<()> = Mutex::new(());

fn unique_temp_dir(label: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "af-desk-4axis-rt-{label}-{}-{nanos}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

fn migrations_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../app/apps/server/drizzle")
}

fn write_executable_script(path: &Path, body: &str) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).expect("create script parent");
    }
    fs::write(path, body).expect("write script");
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).expect("chmod 755");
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
async fn bot_runtime_4axis_http_routes_enforced() {
    let temp = unique_temp_dir("http");
    let lock_home = temp.join("lock");
    let data_dir = temp.join("data");
    fs::create_dir_all(&lock_home).expect("lock home");
    fs::create_dir_all(&data_dir).expect("data dir");

    let token = "4axis-http-token-0123456789abcdef";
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
        instance_id: "4axis-inst".to_string(),
        headless_host: false,
        host_mode: HostMode::Normal,
        resume_cmd: None,
    };

    let srv = spawn_server(config, None).await.expect("spawn server");
    let base = srv.port();

    let (st, bad_bind) = http_req(
        base,
        token,
        Method::PUT,
        "/api/bots/provider-bindings/b-omp",
        Some(json!({ "harness": "omp", "model": "x", "authMode": "none" })),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
    assert_eq!(bad_bind["error"]["code"], "unsupported_harness");

    let (st, _) = http_req(
        base,
        token,
        Method::PUT,
        "/api/bots/provider-bindings/b-1",
        Some(json!({ "harness": "codex", "model": "gpt-5", "authMode": "host_cli_login" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    let (st, _) = http_req(
        base,
        token,
        Method::PUT,
        "/api/bots/provider-bindings/b-2",
        Some(json!({ "harness": "opencode", "model": "sonnet", "authMode": "host_cli_login" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    let (st, bot_resp) = http_req(
        base,
        token,
        Method::POST,
        "/api/bots",
        Some(json!({
            "botId": "bot-rt",
            "slug": "bot-rt",
            "displayName": "RT Bot",
            "kind": "specialist",
            "role": "ops",
            "bindingId": "b-1"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    assert_eq!(bot_resp["bot"]["bindingGeneration"], 1);

    let (st, stale_switch) = http_req(
        base,
        token,
        Method::PUT,
        "/api/bots/bot-rt/binding",
        Some(json!({ "bindingId": "b-2", "expectedBindingGeneration": 99 })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT);
    assert_eq!(stale_switch["error"]["code"], "binding_generation_conflict");

    let (st, ok_switch) = http_req(
        base,
        token,
        Method::PUT,
        "/api/bots/bot-rt/binding",
        Some(json!({ "bindingId": "b-2", "expectedBindingGeneration": 1 })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(ok_switch["bot"]["bindingId"], "b-2");
    assert_eq!(ok_switch["bot"]["bindingGeneration"], 2);

    let (st, mem_secret) = http_req(
        base,
        token,
        Method::POST,
        "/api/bots/bot-rt/memory",
        Some(
            json!({ "noteId": "n-sec", "title": "Sec", "body": "sk-proj-secretcanary1234567890" }),
        ),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
    assert_eq!(mem_secret["error"]["code"], "secret_detected");

    let (st, mem_ok) = http_req(
        base,
        token,
        Method::POST,
        "/api/bots/bot-rt/memory",
        Some(json!({ "noteId": "n-1", "title": "Rule", "body": "Always verify sha256", "pinned": true })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    assert_eq!(mem_ok["note"]["rev"], 1);

    let (st, pack) = http_req(
        base,
        token,
        Method::GET,
        "/api/bots/bot-rt/memory/pack",
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(pack["notes"].as_array().unwrap().len(), 1);

    let (st, mem_forget) = http_req(
        base,
        token,
        Method::DELETE,
        "/api/bots/bot-rt/memory/n-1?expectedRev=1",
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(mem_forget["tombstoneRev"], 2);

    let (st, mem_resurrect) = http_req(
        base,
        token,
        Method::POST,
        "/api/bots/bot-rt/memory",
        Some(json!({ "noteId": "n-1", "title": "Rule", "body": "Resurrect attempt" })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT);
    assert_eq!(mem_resurrect["error"]["code"], "note_forgotten");

    let (st, eval_read) = http_req(
        base,
        token,
        Method::POST,
        "/api/bots/bot-rt/tools/evaluate",
        Some(json!({
            "tool": "list_bots",
            "turnKey": "tk-1",
            "slot": 0,
            "actionClass": "destructive",
            "reversible": false,
            "target": { "kind": "path", "value": "bots" },
            "args": {}
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(eval_read["effect"], "allow");
    assert_eq!(eval_read["actionClass"], "read_local");
    let call_id = eval_read["callId"].as_str().unwrap().to_string();

    let r_sha = sha256_lower_hex(b"done");
    let (st, rcpt1) = http_req(
        base,
        token,
        Method::POST,
        "/api/bots/bot-rt/tools/receipts",
        Some(json!({ "callId": call_id, "outcome": "succeeded", "resultSha256": r_sha })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    assert_eq!(rcpt1["idempotent"], false);

    let (st, rcpt_dup) = http_req(
        base,
        token,
        Method::POST,
        "/api/bots/bot-rt/tools/receipts",
        Some(json!({ "callId": call_id, "outcome": "succeeded", "resultSha256": r_sha })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(rcpt_dup["idempotent"], true);

    let (st, rcpt_conflict) = http_req(
        base,
        token,
        Method::POST,
        "/api/bots/bot-rt/tools/receipts",
        Some(json!({ "callId": call_id, "outcome": "failed", "resultSha256": r_sha })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT);
    assert_eq!(rcpt_conflict["error"]["code"], "tool_receipt_conflict");

    let (st, run_resp) = http_req(
        base,
        token,
        Method::POST,
        "/api/bots/bot-rt/runs",
        Some(json!({ "domain": "custom" })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let run_id = run_resp["runId"].as_str().unwrap().to_string();

    let (st, verify_resp) = http_req(
        base,
        token,
        Method::GET,
        &format!("/api/bots/bot-rt/runs/{run_id}/events/verify"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(verify_resp["valid"], true);

    srv.shutdown().await;
    let _ = fs::remove_dir_all(&temp);
}

#[tokio::test]
async fn af_cli_section_7_1_tools_lock_human_surface_redaction_and_timeouts() {
    assert_eq!(
        default_af_timeout(AfCallKind::Read, &["board".to_string()]),
        Duration::from_secs(10)
    );
    assert_eq!(
        default_af_timeout(AfCallKind::Write, &["abort".to_string()]),
        Duration::from_secs(60)
    );
    assert_eq!(
        default_af_timeout(AfCallKind::Write, &["start".to_string()]),
        Duration::from_secs(600)
    );
    assert_eq!(
        default_af_timeout(
            AfCallKind::Write,
            &["hold".to_string(), "--global".to_string()]
        ),
        Duration::from_secs(600)
    );
    assert_eq!(
        default_af_timeout(AfCallKind::Write, &["hold-global".to_string()]),
        Duration::from_secs(600)
    );

    let temp = unique_temp_dir("af-cli");
    let home = temp.join("home");
    let cwd = temp.join("cwd");
    let state_root = temp.join("state-root");
    fs::create_dir_all(&home).expect("home");
    fs::create_dir_all(&cwd).expect("cwd");
    fs::create_dir_all(&state_root).expect("state_root");

    let missing_res = {
        let _guard = ENV_LOCK.lock().expect("env lock");
        resolve_af_executable(&home, None)
    };
    let missing_err = missing_res.expect_err("must fail closed without bare af fallback");
    assert_eq!(missing_err.code, "tools_lock_missing");

    let real_af = temp.join("bin/af-stub");
    write_executable_script(
        &real_af,
        "#!/bin/sh\n\
         echo \"STATE_ROOT=$AGENT_FLOW_STATE_ROOT\"\n\
         echo \"HUMAN=${AF_HUMAN_SURFACE:-unset}\"\n",
    );

    let symlink_af = temp.join("bin/af-link");
    symlink(&real_af, &symlink_af).expect("create symlink");
    fs::write(
        home.join("tools.lock.json"),
        json!({ "schema": 1, "af": { "path": symlink_af.display().to_string() } }).to_string(),
    )
    .expect("write symlink lock");

    let symlink_err = {
        let _guard = ENV_LOCK.lock().expect("env lock");
        resolve_af_executable(&home, None)
    }
    .expect_err("symlinked af.path must fail");
    assert_eq!(symlink_err.code, "tools_lock_invalid");

    fs::write(
        home.join("tools.lock.json"),
        json!({ "schema": 1, "af": { "path": real_af.display().to_string() } }).to_string(),
    )
    .expect("write valid tools.lock.json");

    let argv_bg = vec![
        "board".to_string(),
        "--token".to_string(),
        "super-secret-flag-token".to_string(),
        "--note=sk-proj-canarysecret1234567890".to_string(),
    ];
    let bg_res = invoke_af_with_options(AfInvokeOptions {
        home_dir: &home,
        cwd: &cwd,
        argv: &argv_bg,
        kind: AfCallKind::Read,
        human: false,
        timeout_override: None,
        kill_grace_override: None,
        state_root_override: Some(&state_root),
    })
    .await
    .expect("invoke background af");
    assert_eq!(bg_res.code, Some(0));
    assert!(
        bg_res
            .stdout
            .contains(&format!("STATE_ROOT={}", state_root.display()))
    );
    assert!(bg_res.stdout.contains("HUMAN=unset"));

    let argv_human = vec![
        "start".to_string(),
        "--reason".to_string(),
        "Bearer inline_bearer_secret_abc".to_string(),
    ];
    let human_res = invoke_af_with_options(AfInvokeOptions {
        home_dir: &home,
        cwd: &cwd,
        argv: &argv_human,
        kind: AfCallKind::Write,
        human: true,
        timeout_override: None,
        kill_grace_override: None,
        state_root_override: Some(&state_root),
    })
    .await
    .expect("invoke human af");
    assert_eq!(human_res.code, Some(0));
    assert!(human_res.stdout.contains("HUMAN=1"));

    let calls_raw = fs::read_to_string(home.join("af-calls.jsonl")).expect("read af-calls.jsonl");
    assert!(!calls_raw.contains("super-secret-flag-token"));
    assert!(!calls_raw.contains("sk-proj-canarysecret1234567890"));
    assert!(!calls_raw.contains("inline_bearer_secret_abc"));

    let lines: Vec<Value> = calls_raw
        .lines()
        .map(|l| serde_json::from_str::<Value>(l).expect("valid jsonl"))
        .collect();
    assert_eq!(lines.len(), 2);
    assert_eq!(lines[0]["seq"], 1);
    assert_eq!(lines[0]["kind"], "read");
    assert_eq!(lines[0]["human"], false);
    assert_eq!(lines[0]["exe"], real_af.display().to_string());
    assert_eq!(lines[1]["seq"], 2);
    assert_eq!(lines[1]["kind"], "write");
    assert_eq!(lines[1]["human"], true);

    let slow_af = temp.join("bin/af-slow");
    write_executable_script(&slow_af, "#!/bin/sh\nsleep 10\n");
    fs::write(
        home.join("tools.lock.json"),
        json!({ "schema": 1, "af": { "path": slow_af.display().to_string() } }).to_string(),
    )
    .expect("write slow lock");

    let to_res = invoke_af_with_options(AfInvokeOptions {
        home_dir: &home,
        cwd: &cwd,
        argv: &["board".to_string()],
        kind: AfCallKind::Read,
        human: false,
        timeout_override: Some(Duration::from_millis(80)),
        kill_grace_override: Some(Duration::from_millis(80)),
        state_root_override: Some(&state_root),
    })
    .await
    .expect("timed out call returns timed_out=true");
    assert!(to_res.timed_out);

    let _ = fs::remove_dir_all(&temp);
}
