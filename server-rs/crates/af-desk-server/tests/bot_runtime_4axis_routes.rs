#![forbid(unsafe_code)]

use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use af_desk_db::bot_home_skills::{
    compute_skill_promote_binding_sha256, compute_skill_tree_sha256,
};
use af_desk_db::write::sha256_lower_hex;
use af_desk_server::config::{Config, HostMode};
use af_desk_server::routes_batch2::af_cli::{
    AfCallKind, AfInvokeOptions, default_af_timeout, invoke_af_with_env, invoke_af_with_options,
    resolve_af_executable, resolve_af_executable_with_env,
};
use af_desk_server::server::{RunningServer, spawn_server};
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
    af_desk_db::test_support::migrations_dir()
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
        attach_port: None,
        headless_host: false,
        enable_ssh_attach: false,
        host_mode: HostMode::Normal,
        resume_cmd: None,
    };

    let srv = spawn_server(config, None).await.expect("spawn server");
    let base = srv.port();

    for bad_harness in ["omp", "pi", "opencode"] {
        let (st, bad_bind) = http_req(
            base,
            token,
            Method::PUT,
            &format!("/api/bots/provider-bindings/b-{bad_harness}"),
            Some(json!({ "harness": bad_harness, "model": "x", "authMode": "none" })),
        )
        .await;
        assert_eq!(st, StatusCode::BAD_REQUEST);
        assert_eq!(bad_bind["error"]["code"], "unsupported_harness");
    }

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
        Some(json!({ "harness": "claude-code", "model": "sonnet", "authMode": "host_cli_login" })),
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
    let board_args = ["status".to_string(), "--board".to_string()];
    assert_eq!(
        default_af_timeout(AfCallKind::Read, &board_args),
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
        "status".to_string(),
        "--board".to_string(),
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
        publish_credential: None,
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
        publish_credential: None,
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
    write_executable_script(&slow_af, "#!/bin/sh\nexec sleep 10\n");
    fs::write(
        home.join("tools.lock.json"),
        json!({ "schema": 1, "af": { "path": slow_af.display().to_string() } }).to_string(),
    )
    .expect("write slow lock");

    let to_res = invoke_af_with_options(AfInvokeOptions {
        home_dir: &home,
        cwd: &cwd,
        argv: &board_args,
        kind: AfCallKind::Read,
        human: false,
        timeout_override: Some(Duration::from_millis(80)),
        kill_grace_override: Some(Duration::from_millis(80)),
        state_root_override: Some(&state_root),
        publish_credential: None,
    })
    .await
    .expect("timed out call returns timed_out=true");
    assert!(to_res.timed_out);

    let rel_state_err = resolve_af_executable_with_env(&home, None, None, Some("relative/state"))
        .expect_err("relative AGENT_FLOW_STATE_ROOT must fail closed");
    assert_eq!(rel_state_err.code, "state_root_resolution_failed");

    let empty_state_err = resolve_af_executable_with_env(&home, None, None, Some("  "))
        .expect_err("empty AGENT_FLOW_STATE_ROOT must fail closed");
    assert_eq!(empty_state_err.code, "state_root_resolution_failed");

    let rel_override_err = invoke_af_with_options(AfInvokeOptions {
        home_dir: &home,
        cwd: &cwd,
        argv: &board_args,
        kind: AfCallKind::Read,
        human: false,
        timeout_override: None,
        kill_grace_override: None,
        state_root_override: Some(Path::new("relative/override")),
        publish_credential: None,
    })
    .await
    .expect_err("relative state_root_override must fail closed");
    assert_eq!(rel_override_err.code, "state_root_resolution_failed");

    let empty_home = temp.join("home-empty");
    let root_with_lock = temp.join("root-with-lock");
    fs::create_dir_all(&empty_home).expect("empty_home");
    fs::create_dir_all(&root_with_lock).expect("root_with_lock");
    let probed_af = temp.join("bin/af-probed");
    write_executable_script(
        &probed_af,
        &format!(
            "#!/bin/sh\n\
             if [ \"$1\" = \"state-root\" ]; then\n\
               echo '{{\"resolved\":\"{}\"}}'\n\
               exit 0\n\
             fi\n\
             echo \"STATE_ROOT=$AGENT_FLOW_STATE_ROOT\"\n",
            root_with_lock.display()
        ),
    );
    fs::write(
        root_with_lock.join("tools.lock.json"),
        json!({ "schema": 1, "af": { "path": probed_af.display().to_string() } }).to_string(),
    )
    .expect("write state root tools.lock.json");

    let root_resolved = resolve_af_executable_with_env(
        &empty_home,
        None,
        None,
        Some(root_with_lock.to_str().unwrap()),
    )
    .expect("resolve tools.lock.json from AGENT_FLOW_STATE_ROOT");
    assert_eq!(root_resolved, probed_af);

    let af_bin_rel_err =
        resolve_af_executable_with_env(&empty_home, None, Some("relative/af"), None)
            .expect_err("relative AF_BIN must fail closed");
    assert_eq!(af_bin_rel_err.code, "tools_lock_invalid");

    let af_bin_sym_err =
        resolve_af_executable_with_env(&empty_home, None, Some(symlink_af.to_str().unwrap()), None)
            .expect_err("symlink AF_BIN must fail closed");
    assert_eq!(af_bin_sym_err.code, "tools_lock_invalid");

    let af_bin_mismatch_err = resolve_af_executable_with_env(
        &empty_home,
        Some(&root_with_lock),
        Some(real_af.to_str().unwrap()),
        None,
    )
    .expect_err("AF_BIN mismatching state root tools.lock.json must fail closed");
    assert_eq!(af_bin_mismatch_err.code, "tools_lock_invalid");

    let other_af = temp.join("bin/af-other-probe");
    write_executable_script(
        &other_af,
        &format!(
            "#!/bin/sh\n\
             if [ \"$1\" = \"state-root\" ]; then\n\
               echo '{{\"resolved\":\"{}\"}}'\n\
               exit 0\n\
             fi\n",
            root_with_lock.display()
        ),
    );
    let probed_mismatch_err = invoke_af_with_env(
        AfInvokeOptions {
            home_dir: &empty_home,
            cwd: &cwd,
            argv: &board_args,
            kind: AfCallKind::Read,
            human: false,
            timeout_override: None,
            kill_grace_override: None,
            state_root_override: None,
            publish_credential: None,
        },
        Some(other_af.to_str().unwrap()),
        None,
    )
    .await
    .expect_err("probed state_root tools.lock.json mismatching AF_BIN must fail closed");
    assert_eq!(probed_mismatch_err.code, "tools_lock_invalid");

    let probed_match = invoke_af_with_env(
        AfInvokeOptions {
            home_dir: &empty_home,
            cwd: &cwd,
            argv: &board_args,
            kind: AfCallKind::Read,
            human: false,
            timeout_override: None,
            kill_grace_override: None,
            state_root_override: None,
            publish_credential: None,
        },
        Some(probed_af.to_str().unwrap()),
        None,
    )
    .await
    .expect("probed state_root tools.lock.json matching AF_BIN succeeds");
    assert!(
        probed_match
            .stdout
            .contains(&format!("STATE_ROOT={}", root_with_lock.display()))
    );

    let broken_audit_home = temp.join("broken-audit-home");
    fs::create_dir_all(broken_audit_home.join("af-calls.jsonl")).expect("create dir blocking log");
    fs::write(
        broken_audit_home.join("tools.lock.json"),
        json!({ "schema": 1, "af": { "path": real_af.display().to_string() } }).to_string(),
    )
    .expect("write lockfile for audit err test");
    let audit_err = invoke_af_with_options(AfInvokeOptions {
        home_dir: &broken_audit_home,
        cwd: &cwd,
        argv: &board_args,
        kind: AfCallKind::Read,
        human: false,
        timeout_override: None,
        kill_grace_override: None,
        state_root_override: Some(&state_root),
        publish_credential: None,
    })
    .await
    .expect_err("af-calls.jsonl write failure must propagate");
    assert_eq!(audit_err.code, "af_audit_log_failed");

    let _ = fs::remove_dir_all(&temp);
}

#[tokio::test]
async fn af_state_root_probe_retries_once_on_failure_and_fails_closed() {
    let temp = unique_temp_dir("state-root-fail-closed");
    let empty_home = temp.join("home-empty");
    let cwd = temp.join("cwd");
    let count_file = temp.join("probe-count");
    let ran_marker = temp.join("command-ran");
    fs::create_dir_all(&empty_home).expect("empty_home");
    fs::create_dir_all(&cwd).expect("cwd");

    let failing_af = temp.join("bin/af-failing-probe");
    write_executable_script(
        &failing_af,
        &format!(
            "#!/bin/sh\n\
             if [ \"$1\" = \"state-root\" ]; then\n\
               n=0\n\
               if [ -f \"{count}\" ]; then n=$(cat \"{count}\"); fi\n\
               n=$((n + 1))\n\
               printf '%s' \"$n\" > \"{count}\"\n\
               exit 1\n\
             fi\n\
             printf 'ran\\n' > \"{ran}\"\n\
             exit 0\n",
            count = count_file.display(),
            ran = ran_marker.display(),
        ),
    );

    let board_args = ["status".to_string(), "--board".to_string()];
    let err = invoke_af_with_env(
        AfInvokeOptions {
            home_dir: &empty_home,
            cwd: &cwd,
            argv: &board_args,
            kind: AfCallKind::Read,
            human: false,
            timeout_override: None,
            kill_grace_override: None,
            state_root_override: None,
            publish_credential: None,
        },
        Some(failing_af.to_str().unwrap()),
        None,
    )
    .await
    .expect_err("state-root probe failure after retry must fail closed");

    assert_eq!(err.code, "state_root_resolution_failed");
    assert!(
        err.message.contains("잠시 뒤 다시 시도"),
        "unexpected message: {}",
        err.message
    );
    assert!(
        err.message.contains("종료 코드 1"),
        "unexpected message: {}",
        err.message
    );
    assert_eq!(fs::read_to_string(&count_file).expect("count"), "2");
    assert!(
        !ran_marker.exists(),
        "af must not execute after probe error"
    );

    let root_with_lock = temp.join("root-with-lock");
    let retry_count_file = temp.join("retry-ok-probe-count");
    fs::create_dir_all(&root_with_lock).expect("root_with_lock");
    let flaky_af = temp.join("bin/af-flaky-probe");
    write_executable_script(
        &flaky_af,
        &format!(
            "#!/bin/sh\n\
             if [ \"$1\" = \"state-root\" ]; then\n\
               n=0\n\
               if [ -f \"{count}\" ]; then n=$(cat \"{count}\"); fi\n\
               n=$((n + 1))\n\
               printf '%s' \"$n\" > \"{count}\"\n\
               if [ \"$n\" -eq 1 ]; then\n\
                 exit 1\n\
               fi\n\
               echo '{{\"resolved\":\"{root}\",\"source\":\"env\"}}'\n\
               exit 0\n\
             fi\n\
             echo \"STATE_ROOT=$AGENT_FLOW_STATE_ROOT\"\n",
            count = retry_count_file.display(),
            root = root_with_lock.display(),
        ),
    );
    fs::write(
        root_with_lock.join("tools.lock.json"),
        json!({ "schema": 1, "af": { "path": flaky_af.display().to_string() } }).to_string(),
    )
    .expect("write state root tools.lock.json");

    let res = invoke_af_with_env(
        AfInvokeOptions {
            home_dir: &empty_home,
            cwd: &cwd,
            argv: &board_args,
            kind: AfCallKind::Read,
            human: false,
            timeout_override: None,
            kill_grace_override: None,
            state_root_override: None,
            publish_credential: None,
        },
        Some(flaky_af.to_str().unwrap()),
        None,
    )
    .await
    .expect("probe retry with matching tools.lock.json succeeds");

    assert_eq!(res.code, Some(0));
    assert!(
        res.stdout
            .contains(&format!("STATE_ROOT={}", root_with_lock.display()))
    );
    assert_eq!(fs::read_to_string(&retry_count_file).expect("count"), "2");

    let _ = fs::remove_dir_all(&temp);
}

#[tokio::test]
async fn af_state_root_probe_timeout_retries_and_checks_tools_lock() {
    let temp = unique_temp_dir("state-root-timeout-retry");
    let empty_home = temp.join("home-empty");
    let cwd = temp.join("cwd");
    let root_with_lock = temp.join("root-with-lock");
    let count_file = temp.join("probe-count");
    let ran_marker = temp.join("command-ran");
    fs::create_dir_all(&empty_home).expect("empty_home");
    fs::create_dir_all(&cwd).expect("cwd");
    fs::create_dir_all(&root_with_lock).expect("root_with_lock");

    let expected_af = temp.join("bin/af-expected");
    write_executable_script(&expected_af, "#!/bin/sh\nexit 0\n");
    fs::write(
        root_with_lock.join("tools.lock.json"),
        json!({ "schema": 1, "af": { "path": expected_af.display().to_string() } }).to_string(),
    )
    .expect("write state root tools.lock.json");

    let slow_first_af = temp.join("bin/af-slow-first");
    write_executable_script(
        &slow_first_af,
        &format!(
            "#!/bin/sh\n\
             if [ \"$1\" = \"state-root\" ]; then\n\
               n=0\n\
               if [ -f \"{count}\" ]; then n=$(cat \"{count}\"); fi\n\
               n=$((n + 1))\n\
               printf '%s' \"$n\" > \"{count}\"\n\
               if [ \"$n\" -eq 1 ]; then\n\
                 exec sleep 30\n\
               fi\n\
               echo '{{\"resolved\":\"{root}\",\"source\":\"env\"}}'\n\
               exit 0\n\
             fi\n\
             printf 'ran\\n' > \"{ran}\"\n\
             exit 0\n",
            count = count_file.display(),
            root = root_with_lock.display(),
            ran = ran_marker.display(),
        ),
    );

    let board_args = ["status".to_string(), "--board".to_string()];
    let err = invoke_af_with_env(
        AfInvokeOptions {
            home_dir: &empty_home,
            cwd: &cwd,
            argv: &board_args,
            kind: AfCallKind::Read,
            human: false,
            timeout_override: None,
            kill_grace_override: None,
            state_root_override: None,
            publish_credential: None,
        },
        Some(slow_first_af.to_str().unwrap()),
        None,
    )
    .await
    .expect_err("slow first probe must retry and enforce tools.lock.json");

    assert_eq!(err.code, "tools_lock_invalid");
    assert_eq!(fs::read_to_string(&count_file).expect("count"), "2");
    assert!(
        !ran_marker.exists(),
        "mismatched af must not execute after timeout retry"
    );

    let _ = fs::remove_dir_all(&temp);
}

#[tokio::test]
async fn af_state_root_probe_revalidates_lock_before_retry() {
    let temp = unique_temp_dir("state-root-revalidate-retry");
    let home = temp.join("home");
    let cwd = temp.join("cwd");
    let count_file = temp.join("probe-count");
    let ran_marker = temp.join("command-ran");
    fs::create_dir_all(&home).expect("home");
    fs::create_dir_all(&cwd).expect("cwd");

    let target_af = temp.join("bin/af-target");
    let other_af = temp.join("bin/af-other");
    write_executable_script(&other_af, "#!/bin/sh\nexit 0\n");
    write_executable_script(
        &target_af,
        &format!(
            "#!/bin/sh\n\
             if [ \"$1\" = \"state-root\" ]; then\n\
               n=0\n\
               if [ -f \"{count}\" ]; then n=$(cat \"{count}\"); fi\n\
               n=$((n + 1))\n\
               printf '%s' \"$n\" > \"{count}\"\n\
               if [ \"$n\" -eq 1 ]; then\n\
                 printf '{{\"schema\":1,\"af\":{{\"path\":\"{other}\"}}}}\\n' > \"{lock}\"\n\
                 exit 1\n\
               fi\n\
               printf 'ran\\n' > \"{ran}\"\n\
               exit 0\n\
             fi\n\
             printf 'ran\\n' > \"{ran}\"\n\
             exit 0\n",
            count = count_file.display(),
            other = other_af.display(),
            lock = home.join("tools.lock.json").display(),
            ran = ran_marker.display(),
        ),
    );
    fs::write(
        home.join("tools.lock.json"),
        json!({ "schema": 1, "af": { "path": target_af.display().to_string() } }).to_string(),
    )
    .expect("write initial home tools.lock.json");

    let board_args = ["status".to_string(), "--board".to_string()];
    let err = invoke_af_with_env(
        AfInvokeOptions {
            home_dir: &home,
            cwd: &cwd,
            argv: &board_args,
            kind: AfCallKind::Read,
            human: false,
            timeout_override: None,
            kill_grace_override: None,
            state_root_override: None,
            publish_credential: None,
        },
        Some(target_af.to_str().unwrap()),
        None,
    )
    .await
    .expect_err("retry must revalidate lockfile before spawning second attempt");

    assert_eq!(err.code, "tools_lock_invalid");
    assert_eq!(fs::read_to_string(&count_file).expect("count"), "1");
    assert!(
        !ran_marker.exists(),
        "stale executable must not run after lockfile changed"
    );

    let _ = fs::remove_dir_all(&temp);
}

#[tokio::test]
async fn af_state_root_probe_kills_grandchild_on_timeout_and_caps_stdout() {
    let temp = unique_temp_dir("state-root-pgid-and-cap");
    let empty_home = temp.join("home-empty");
    let cwd = temp.join("cwd");
    let count_file = temp.join("probe-count");
    let child_pid_file = temp.join("grandchild-pid");
    fs::create_dir_all(&empty_home).expect("empty_home");
    fs::create_dir_all(&cwd).expect("cwd");

    let pgid_af = temp.join("bin/af-grandchild-timeout");
    write_executable_script(
        &pgid_af,
        &format!(
            "#!/bin/sh\n\
             if [ \"$1\" = \"state-root\" ]; then\n\
               n=0\n\
               if [ -f \"{count}\" ]; then n=$(cat \"{count}\"); fi\n\
               n=$((n + 1))\n\
               printf '%s' \"$n\" > \"{count}\"\n\
               if [ \"$n\" -eq 1 ]; then\n\
                 sleep 30 &\n\
                 printf '%s' \"$!\" > \"{pid}\"\n\
                 wait\n\
               fi\n\
               exit 1\n\
             fi\n\
             exit 0\n",
            count = count_file.display(),
            pid = child_pid_file.display(),
        ),
    );

    let board_args = ["status".to_string(), "--board".to_string()];
    let timeout_err = invoke_af_with_env(
        AfInvokeOptions {
            home_dir: &empty_home,
            cwd: &cwd,
            argv: &board_args,
            kind: AfCallKind::Read,
            human: false,
            timeout_override: None,
            kill_grace_override: None,
            state_root_override: None,
            publish_credential: None,
        },
        Some(pgid_af.to_str().unwrap()),
        None,
    )
    .await
    .expect_err("timeout + failed retry must return error");
    assert_eq!(timeout_err.code, "state_root_resolution_failed");

    let grandchild_pid = fs::read_to_string(&child_pid_file)
        .expect("grandchild pid recorded")
        .trim()
        .to_string();
    assert!(!grandchild_pid.is_empty());

    let mut alive = true;
    for _ in 0..20 {
        let out = std::process::Command::new("/bin/ps")
            .args(["-o", "stat=", "-p", &grandchild_pid])
            .output()
            .expect("ps grandchild");
        let stat = String::from_utf8_lossy(&out.stdout).trim().to_string();
        if !out.status.success() || stat.is_empty() || stat.starts_with('Z') {
            alive = false;
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(
        !alive,
        "grandchild sleep pid {grandchild_pid} must be terminated on state-root timeout"
    );

    let noisy_af = temp.join("bin/af-noisy-stdout");
    write_executable_script(
        &noisy_af,
        "#!/bin/sh\nif [ \"$1\" = \"state-root\" ]; then\n  head -c 70000 /dev/zero | tr '\\0' 'a'\n  exit 0\nfi\nexit 0\n",
    );
    let cap_err = invoke_af_with_env(
        AfInvokeOptions {
            home_dir: &empty_home,
            cwd: &cwd,
            argv: &board_args,
            kind: AfCallKind::Read,
            human: false,
            timeout_override: None,
            kill_grace_override: None,
            state_root_override: None,
            publish_credential: None,
        },
        Some(noisy_af.to_str().unwrap()),
        None,
    )
    .await
    .expect_err("oversized state-root stdout must fail closed");
    assert_eq!(cap_err.code, "state_root_resolution_failed");
    assert!(
        cap_err.message.contains("상한"),
        "unexpected cap error message: {}",
        cap_err.message
    );

    let _ = fs::remove_dir_all(&temp);
}

#[tokio::test]
async fn phase2_turns_skills_and_materialize_http_end_to_end() {
    let temp = unique_temp_dir("phase2-e2e");
    let lock_home = temp.join("lock");
    let data_dir = temp.join("data");
    let outside_dir = temp.join("outside");
    fs::create_dir_all(&lock_home).expect("lock home");
    fs::create_dir_all(&data_dir).expect("data dir");
    fs::create_dir_all(&outside_dir).expect("outside dir");

    let token = "4axis-phase2-token-0123456789abcdef";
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
        instance_id: "4axis-p2".to_string(),
        attach_port: None,
        headless_host: false,
        enable_ssh_attach: false,
        host_mode: HostMode::Normal,
        resume_cmd: None,
    };

    let srv = spawn_server(config, None).await.expect("spawn server");
    let fake_cli = temp.join("fake-bot-chat.sh");
    write_executable_script(
        &fake_cli,
        r#"#!/bin/sh
printf '%s\n' '{"result":"Fixture bot reply"}'
"#,
    );
    srv.set_test_provider_bin(Some(fake_cli));
    let base = srv.port();

    let (st, _) = http_req(
        base,
        token,
        Method::PUT,
        "/api/bots/provider-bindings/bind-a",
        Some(json!({ "harness": "claude-code", "model": "claude-sonnet-4-5", "authMode": "host_cli_login" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    let (st, _) = http_req(
        base,
        token,
        Method::PUT,
        "/api/bots/provider-bindings/bind-b",
        Some(json!({ "harness": "codex", "model": "gpt-5", "authMode": "host_cli_login" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    let (st, bot_resp) = http_req(
        base,
        token,
        Method::POST,
        "/api/bots",
        Some(json!({
            "botId": "bot-p2",
            "slug": "bot-p2",
            "displayName": "Phase2 Bot",
            "kind": "specialist",
            "role": "ops",
            "agentHarness": "codex",
            "bindingId": "bind-a"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    assert_eq!(bot_resp["bot"]["bindingGeneration"], 1);
    assert_eq!(bot_resp["bot"]["policyEpoch"], 1);

    let (st, _) = http_req(
        base,
        token,
        Method::POST,
        "/api/bots/bot-p2/messages",
        Some(json!({
            "conversationId": "conv-p2",
            "clientMessageId": "cm-p2-1",
            "content": "Summarize release checklist"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);

    let (st, _) = http_req(
        base,
        token,
        Method::POST,
        "/api/bots/bot-p2/memory",
        Some(json!({
            "noteId": "n-p2-1",
            "title": "Checklist Rule",
            "body": "Always verify checksums before activation",
            "pinned": true
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);

    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let (status, messages) = http_req(
                base,
                token,
                Method::GET,
                "/api/bots/bot-p2/messages?conversationId=conv-p2",
                None,
            )
            .await;
            assert_eq!(status, StatusCode::OK);
            if messages["messages"][1]["content"] == "Fixture bot reply" {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("fake bot chat finished before preparing context");

    let tools_a = json!([
        { "tool": "read_project_file", "schemaSha256": sha256_lower_hex(b"read-schema") },
        { "tool": "list_bots", "schemaSha256": sha256_lower_hex(b"list-schema") }
    ]);
    let tools_b = json!([
        { "tool": "list_bots", "schemaSha256": sha256_lower_hex(b"list-schema") },
        { "tool": "read_project_file", "schemaSha256": sha256_lower_hex(b"read-schema") }
    ]);

    let (st, prep1) = http_req(
        base,
        token,
        Method::POST,
        "/api/bots/bot-p2/turns/prepare",
        Some(json!({
            "conversationId": "conv-p2",
            "turnKey": "tk-p2-1",
            "tools": tools_a
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(prep1["cacheHit"], false);
    assert_eq!(prep1["cacheMissReason"], "no_cached_key");
    assert_eq!(prep1["attempt"], 1);
    assert_eq!(prep1["binding"]["model"], "claude-sonnet-4-5");
    assert_eq!(prep1["reconstructedMessages"].as_array().unwrap().len(), 2);

    let (st, prep2) = http_req(
        base,
        token,
        Method::POST,
        "/api/bots/bot-p2/turns/prepare",
        Some(json!({
            "conversationId": "conv-p2",
            "turnKey": "tk-p2-1",
            "tools": tools_b,
            "cachedKey": prep1["cacheKey"]
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(prep2["cacheHit"], true);
    assert_eq!(prep2["attempt"], 2);
    assert!(
        prep2["reconstructedMessages"]
            .as_array()
            .unwrap()
            .is_empty()
    );

    let (st, _) = http_req(
        base,
        token,
        Method::PUT,
        "/api/bots/bot-p2/binding",
        Some(json!({ "bindingId": "bind-b", "expectedBindingGeneration": 1 })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    let (st, prep_swap) = http_req(
        base,
        token,
        Method::POST,
        "/api/bots/bot-p2/turns/prepare",
        Some(json!({
            "conversationId": "conv-p2",
            "turnKey": "tk-p2-2",
            "tools": tools_a,
            "cachedKey": prep1["cacheKey"]
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(prep_swap["cacheHit"], false);
    assert_eq!(prep_swap["cacheMissReason"], "binding_generation_changed");
    assert_eq!(prep_swap["binding"]["harness"], "codex");
    assert_eq!(prep_swap["binding"]["model"], "gpt-5");
    assert_eq!(prep_swap["bindingGeneration"], 2);
    assert_eq!(prep_swap["policyEpoch"], 2);
    assert_eq!(prep_swap["memoryPackSha256"], prep1["memoryPackSha256"]);
    assert_eq!(
        prep_swap["reconstructedMessages"].as_array().unwrap().len(),
        2
    );

    let (st, contexts_all) = http_req(
        base,
        token,
        Method::GET,
        "/api/bots/bot-p2/turns/contexts",
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(contexts_all["contexts"].as_array().unwrap().len(), 3);

    let (st, contexts_filtered) = http_req(
        base,
        token,
        Method::GET,
        "/api/bots/bot-p2/turns/contexts?turnKey=tk-p2-2",
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(contexts_filtered["contexts"].as_array().unwrap().len(), 1);
    assert_eq!(contexts_filtered["contexts"][0]["turnKey"], "tk-p2-2");

    let (st, stale_bg) = http_req(
        base,
        token,
        Method::POST,
        "/api/bots/bot-p2/turns/validate-generation",
        Some(json!({ "bindingGeneration": 1, "policyEpoch": 2 })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT);
    assert_eq!(stale_bg["error"]["code"], "stale_binding_generation");

    let (st, stale_ep) = http_req(
        base,
        token,
        Method::POST,
        "/api/bots/bot-p2/turns/validate-generation",
        Some(json!({ "bindingGeneration": 2, "policyEpoch": 1 })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT);
    assert_eq!(stale_ep["error"]["code"], "stale_policy_epoch");

    let (st, live_gen) = http_req(
        base,
        token,
        Method::POST,
        "/api/bots/bot-p2/turns/validate-generation",
        Some(json!({ "bindingGeneration": 2, "policyEpoch": 2 })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(live_gen["valid"], true);
    assert_eq!(live_gen["uncertain"], false);

    let mut run_ids = Vec::new();
    let tool_schema_sha = sha256_lower_hex(b"list-bots-schema");
    for idx in 1..=3 {
        let (st, run_resp) = http_req(
            base,
            token,
            Method::POST,
            "/api/bots/bot-p2/runs",
            Some(json!({ "domain": "custom" })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED);
        let run_id = run_resp["runId"].as_str().expect("runId").to_string();
        let step_id = run_resp["stepId"].as_str().expect("stepId").to_string();

        let (st, eval_resp) = http_req(
            base,
            token,
            Method::POST,
            "/api/bots/bot-p2/tools/evaluate",
            Some(json!({
                "runId": run_id,
                "stepId": step_id,
                "tool": "list_bots",
                "turnKey": format!("tk-promo-{idx}"),
                "slot": 0,
                "schemaSha256": tool_schema_sha,
                "target": { "kind": "path", "value": "bots" },
                "args": { "idx": idx }
            })),
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        let call_id = eval_resp["callId"].as_str().expect("callId").to_string();

        if idx == 1 {
            let (st, inflight_obs) = http_req(
                base,
                token,
                Method::POST,
                "/api/bots/bot-p2/turns/validate-generation",
                Some(json!({
                    "bindingGeneration": 2,
                    "policyEpoch": 2,
                    "inFlightCallId": call_id
                })),
            )
            .await;
            assert_eq!(st, StatusCode::OK);
            assert_eq!(inflight_obs["uncertain"], true);
            assert_eq!(inflight_obs["reconcileOnly"], true);
            assert_eq!(inflight_obs["redispatchAllowed"], false);
        }

        let (st, rcpt_resp) = http_req(
            base,
            token,
            Method::POST,
            "/api/bots/bot-p2/tools/receipts",
            Some(json!({
                "callId": call_id,
                "outcome": "succeeded",
                "resultSha256": sha256_lower_hex(b"ok")
            })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED);
        assert_eq!(rcpt_resp["outcome"], "succeeded");
        run_ids.push(run_id);
    }

    let (st, cands_resp) = http_req(
        base,
        token,
        Method::POST,
        "/api/bots/bot-p2/skills/detect-candidates",
        Some(json!({ "minDistinctRuns": 3 })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let cands = cands_resp["candidates"].as_array().expect("candidates");
    assert_eq!(cands.len(), 1);
    assert_eq!(cands[0]["distinctRunCount"], 3);
    assert_eq!(cands[0]["status"], "staged");
    let staging_id = cands[0]["stagingId"].as_str().unwrap().to_string();
    let manifest_sha = cands[0]["manifestSha256"].as_str().unwrap().to_string();
    let tree_sha = cands[0]["treeSha256"].as_str().unwrap().to_string();
    let git_commit = "0123456789abcdef0123456789abcdef01234567";
    let promoted_skill_id = "list-bots-procedure";

    let promo_binding_sha = compute_skill_promote_binding_sha256(
        "bot-p2",
        promoted_skill_id,
        &manifest_sha,
        &tree_sha,
        git_commit,
        2,
    );
    let (st, promo_apr) = http_req(
        base,
        token,
        Method::POST,
        "/api/bots/bot-p2/approvals",
        Some(json!({
            "runId": run_ids[2],
            "stepId": promoted_skill_id,
            "actionClass": "write_scoped",
            "reversible": false,
            "tainted": false,
            "payloadSha256": promo_binding_sha,
            "channel": "desktop",
            "ttlSec": 300
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let promo_apr_id = promo_apr["approvalId"].as_str().unwrap().to_string();

    let (st, promo_ok) = http_req(
        base,
        token,
        Method::POST,
        "/api/bots/bot-p2/skills/promote",
        Some(json!({
            "stagingId": staging_id,
            "skillId": promoted_skill_id,
            "gitCommit": git_commit,
            "treeSha256": tree_sha,
            "manifestSha256": manifest_sha,
            "approvalId": promo_apr_id,
            "expectedPolicyEpoch": 2,
            "name": "List Bots Procedure",
            "description": "Promoted across 3 runs"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(promo_ok["ok"], true);
    assert_eq!(promo_ok["pinnedBy"], "owner");

    let (st, promo_replay) = http_req(
        base,
        token,
        Method::POST,
        "/api/bots/bot-p2/skills/promote",
        Some(json!({
            "stagingId": staging_id,
            "skillId": promoted_skill_id,
            "gitCommit": git_commit,
            "treeSha256": tree_sha,
            "manifestSha256": manifest_sha,
            "approvalId": promo_apr_id,
            "expectedPolicyEpoch": 2
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT);
    assert_eq!(promo_replay["error"]["code"], "invalid_staging_status");

    let (st, approvals_after) =
        http_req(base, token, Method::GET, "/api/bots/bot-p2/approvals", None).await;
    assert_eq!(st, StatusCode::OK);
    let promo_apr_row = approvals_after["approvals"]
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["approvalId"] == promo_apr_id)
        .expect("approval row present");
    assert_eq!(promo_apr_row["status"], "consumed");

    let (st, listed_skills) =
        http_req(base, token, Method::GET, "/api/bots/bot-p2/skills", None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(listed_skills["skills"].as_array().unwrap().len(), 1);
    assert_eq!(listed_skills["skills"][0]["skillId"], promoted_skill_id);

    let (st, _) = http_req(
        base,
        token,
        Method::POST,
        "/api/bots",
        Some(json!({
            "botId": "bot-disk",
            "slug": "bot-disk",
            "displayName": "Disk Skill Bot",
            "kind": "specialist",
            "role": "ops",
            "bindingId": "bind-a"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);

    let (st, disk_run) = http_req(
        base,
        token,
        Method::POST,
        "/api/bots/bot-disk/runs",
        Some(json!({ "domain": "custom" })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let disk_run_id = disk_run["runId"].as_str().unwrap().to_string();

    let (st, _) = http_req(
        base,
        token,
        Method::POST,
        "/api/bots/bot-disk/memory",
        Some(json!({
            "noteId": "n-disk-1",
            "title": "Materialize Note",
            "body": "Keep projections read-only",
            "pinned": true
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);

    let skill_src = data_dir.join("skill-sources/ops-check");
    fs::create_dir_all(skill_src.join("references")).expect("create skill refs");
    fs::write(
        skill_src.join("SKILL.md"),
        "# Ops Check\n\nVerify readiness.\n",
    )
    .expect("SKILL.md");
    fs::write(skill_src.join("references/guide.md"), "Guide v1\n").expect("guide.md");
    let (disk_tree_sha, disk_files) = compute_skill_tree_sha256(&skill_src).expect("tree sha");

    let (st, _) = http_req(
        base,
        token,
        Method::POST,
        "/api/bots/bot-disk/skills",
        Some(json!({
            "skillId": "ops-check",
            "gitCommit": git_commit,
            "treeSha256": disk_tree_sha,
            "name": "Ops Check",
            "description": "Read-only ops checklist",
            "manifest": disk_files,
            "instructionsBytes": 32,
            "origin": "owner"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);

    let outside_skill = outside_dir.join("evil-skill");
    fs::create_dir_all(&outside_skill).expect("outside skill");
    fs::write(outside_skill.join("SKILL.md"), "# Evil\n").expect("evil skill md");
    let sym_skill_link = data_dir.join("skill-sources/sym-ops-check");
    symlink(&outside_skill, &sym_skill_link).expect("symlink skill");

    let installed_skill = data_dir.join("bots/bot-disk/skills/ops-check");
    fs::create_dir_all(installed_skill.join("references")).expect("installed skill refs");
    fs::copy(skill_src.join("SKILL.md"), installed_skill.join("SKILL.md"))
        .expect("copy installed SKILL.md");
    fs::copy(
        skill_src.join("references/guide.md"),
        installed_skill.join("references/guide.md"),
    )
    .expect("copy installed guide.md");

    let data_dir_str = data_dir.to_string_lossy().to_string();
    let outside_dir_str = outside_dir.to_string_lossy().to_string();

    let (st, outside_act) = http_req(
        base,
        token,
        Method::POST,
        "/api/bots/bot-disk/skills/activate",
        Some(json!({
            "skillId": "ops-check",
            "skillDir": outside_skill.to_string_lossy()
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{outside_act}");
    assert_eq!(outside_act["treeSha256"], disk_tree_sha);
    assert!(!outside_act.to_string().contains(&data_dir_str));
    assert!(!outside_act.to_string().contains(&outside_dir_str));

    let (st, traversal_act) = http_req(
        base,
        token,
        Method::POST,
        "/api/bots/bot-disk/skills/activate",
        Some(json!({
            "skillId": "ops-check",
            "skillDir": format!("{}/skill-sources/../outside/evil-skill", data_dir.display())
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{traversal_act}");
    assert_eq!(traversal_act["treeSha256"], disk_tree_sha);
    assert!(!traversal_act.to_string().contains(&data_dir_str));
    assert!(!traversal_act.to_string().contains(&outside_dir_str));

    let installed_backup = data_dir.join("bots/bot-disk/skills/.ops-check-backup");
    fs::rename(&installed_skill, &installed_backup).expect("backup installed skill");
    symlink(&outside_skill, &installed_skill).expect("symlink installed skill");
    let (st, sym_act) = http_req(
        base,
        token,
        Method::POST,
        "/api/bots/bot-disk/skills/activate",
        Some(json!({
            "runId": disk_run_id,
            "skillId": "ops-check"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN);
    assert_eq!(sym_act["error"]["code"], "symlink_rejected");
    assert!(!sym_act.to_string().contains(&data_dir_str));
    assert!(!sym_act.to_string().contains(&outside_dir_str));
    fs::remove_file(&installed_skill).expect("remove installed symlink");
    fs::rename(&installed_backup, &installed_skill).expect("restore installed skill");

    fs::write(installed_skill.join("references/guide.md"), "Guide v2\n").expect("1-byte tamper");
    let (st, tamper_act) = http_req(
        base,
        token,
        Method::POST,
        "/api/bots/bot-disk/skills/activate",
        Some(json!({
            "runId": disk_run_id,
            "skillId": "ops-check"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT);
    assert_eq!(tamper_act["error"]["code"], "skill_tree_tampered");
    assert!(!tamper_act.to_string().contains(&data_dir_str));
    fs::write(installed_skill.join("references/guide.md"), "Guide v1\n").expect("restore guide.md");

    let (st, act_ok) = http_req(
        base,
        token,
        Method::POST,
        "/api/bots/bot-disk/skills/activate",
        Some(json!({
            "runId": disk_run_id,
            "skillId": "ops-check"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(act_ok["ok"], true);
    assert_eq!(act_ok["alreadyActive"], false);
    assert_eq!(act_ok["seq"], 1);
    assert_eq!(act_ok["treeSha256"], disk_tree_sha);
    assert!(!act_ok.to_string().contains(&data_dir_str));

    let (st, bad_bots_root) = http_req(
        base,
        token,
        Method::POST,
        "/api/bots/bot-disk/home/materialize",
        Some(json!({
            "botsRoot": outside_dir.join("bots").to_string_lossy(),
            "approvedSkillSources": { "ops-check": skill_src.to_string_lossy() }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN);
    assert_eq!(bad_bots_root["error"]["code"], "path_escape");

    let (st, non_bots_subdir) = http_req(
        base,
        token,
        Method::POST,
        "/api/bots/bot-disk/home/materialize",
        Some(json!({
            "botsRoot": data_dir.join("not-bots").to_string_lossy(),
            "approvedSkillSources": { "ops-check": skill_src.to_string_lossy() }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN);
    assert_eq!(non_bots_subdir["error"]["code"], "path_escape");

    let (st, bad_session_dir) = http_req(
        base,
        token,
        Method::POST,
        "/api/bots/bot-disk/home/materialize",
        Some(json!({
            "sessionDir": format!("{}/sessions/../../escape", data_dir.display()),
            "approvedSkillSources": { "ops-check": skill_src.to_string_lossy() }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN);
    assert_eq!(bad_session_dir["error"]["code"], "path_escape");

    let (st, cross_bot_session_dir) = http_req(
        base,
        token,
        Method::POST,
        "/api/bots/bot-disk/home/materialize",
        Some(json!({
            "sessionDir": data_dir.join("bots/other-bot/session").to_string_lossy(),
            "approvedSkillSources": { "ops-check": skill_src.to_string_lossy() }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN);
    assert_eq!(cross_bot_session_dir["error"]["code"], "path_escape");

    let (st, bots_root_as_session) = http_req(
        base,
        token,
        Method::POST,
        "/api/bots/bot-disk/home/materialize",
        Some(json!({
            "sessionDir": data_dir.join("bots").to_string_lossy(),
            "approvedSkillSources": { "ops-check": skill_src.to_string_lossy() }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN);
    assert_eq!(bots_root_as_session["error"]["code"], "path_escape");

    let (st, bad_source_sym) = http_req(
        base,
        token,
        Method::POST,
        "/api/bots/bot-disk/home/materialize",
        Some(json!({
            "approvedSkillSources": { "ops-check": sym_skill_link.to_string_lossy() }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN);
    assert_eq!(bad_source_sym["error"]["code"], "symlink_rejected");

    let session_dir = data_dir.join("sessions/sess-p2");
    let (st, mat_ok) = http_req(
        base,
        token,
        Method::POST,
        "/api/bots/bot-disk/home/materialize",
        Some(json!({
            "botsRoot": data_dir.join("bots").to_string_lossy(),
            "sessionDir": session_dir.to_string_lossy(),
            "approvedSkillSources": { "ops-check": skill_src.to_string_lossy() }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(mat_ok["botId"], "bot-disk");
    assert_eq!(mat_ok["skills"][0]["skillId"], "ops-check");
    assert_eq!(mat_ok["skills"][0]["treeSha256"], disk_tree_sha);

    let _ = mat_ok["skills"][0]["botSkillDir"]
        .as_str()
        .expect("botSkillDir");
    let (st, act_materialized) = http_req(
        base,
        token,
        Method::POST,
        "/api/bots/bot-disk/skills/activate",
        Some(json!({
            "runId": disk_run_id,
            "skillId": "ops-check"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(act_materialized["alreadyActive"], true);
    assert_eq!(act_materialized["treeSha256"], disk_tree_sha);
    assert!(!act_materialized.to_string().contains(&data_dir_str));

    let home_guide = data_dir.join("bots/bot-disk/skills/ops-check/references/guide.md");
    let claude_guide = session_dir.join(".claude/skills/ops-check/references/guide.md");
    let agents_guide = session_dir.join(".agents/skills/ops-check/references/guide.md");
    assert_eq!(
        fs::read_to_string(&home_guide).expect("home guide"),
        "Guide v1\n"
    );
    assert_eq!(
        fs::read_to_string(&claude_guide).expect("claude guide"),
        "Guide v1\n"
    );
    assert_eq!(
        fs::read_to_string(&agents_guide).expect("agents guide"),
        "Guide v1\n"
    );
    assert!(
        fs::metadata(&home_guide)
            .expect("home guide meta")
            .permissions()
            .readonly()
    );
    assert!(
        fs::metadata(&claude_guide)
            .expect("claude guide meta")
            .permissions()
            .readonly()
    );
    assert!(
        fs::metadata(&agents_guide)
            .expect("agents guide meta")
            .permissions()
            .readonly()
    );

    srv.shutdown().await;
    let _ = fs::remove_dir_all(&temp);
}

const SCRIPT_TOKEN: &str = "4axis-script-token-0123456789abcdef";

struct ScriptRig {
    port: u16,
    data_dir: PathBuf,
    skill_dir: PathBuf,
    text_skill_dir: PathBuf,
}

impl ScriptRig {
    async fn start(temp: &Path) -> (RunningServer, Self) {
        let lock_home = temp.join("lock");
        let data_dir = temp.join("data");
        let skill_dir = data_dir.join("skill-sources/script-skill");
        fs::create_dir_all(&lock_home).expect("lock home");
        fs::create_dir_all(skill_dir.join("scripts")).expect("skill dir");
        fs::write(
            skill_dir.join("SKILL.md"),
            "# Script Skill\n\nRuns helper.\n",
        )
        .expect("SKILL.md");
        fs::write(skill_dir.join("scripts/run.sh"), "echo 1\n").expect("run.sh");
        let text_skill_dir = data_dir.join("skill-sources/text-skill");
        fs::create_dir_all(&text_skill_dir).expect("text skill dir");
        fs::write(
            text_skill_dir.join("SKILL.md"),
            "# Text Skill\n\nWords only.\n",
        )
        .expect("text SKILL.md");

        let config = Config {
            port: 0,
            host: "127.0.0.1".to_string(),
            token: SCRIPT_TOKEN.to_string(),
            allowed_origins: Vec::new(),
            legacy_upstream: None,
            shadow_log: None,
            lock_home,
            data_dir: Some(data_dir.clone()),
            web_dir: None,
            migrations_dir: Some(migrations_dir()),
            version: "0.2.0-test".to_string(),
            instance_id: "4axis-script".to_string(),
            attach_port: None,
            headless_host: false,
            enable_ssh_attach: false,
            host_mode: HostMode::Normal,
            resume_cmd: None,
        };
        let srv = spawn_server(config, None).await.expect("spawn server");
        let rig = Self {
            port: srv.port(),
            data_dir,
            skill_dir,
            text_skill_dir,
        };
        (srv, rig)
    }

    async fn bind(&self, binding: &str, harness: &str, auth_mode: &str) {
        self.ok(
            Method::PUT,
            &format!("/api/bots/provider-bindings/{binding}"),
            json!({ "harness": harness, "model": "test-model", "authMode": auth_mode }),
            StatusCode::OK,
        )
        .await;
    }

    async fn ok(&self, method: Method, path: &str, body: Value, expected: StatusCode) -> Value {
        let (st, payload) = http_req(self.port, SCRIPT_TOKEN, method, path, Some(body)).await;
        assert_eq!(st, expected, "{path}: {payload}");
        payload
    }

    async fn project(&self, repo: &Path) -> String {
        fs::create_dir_all(repo.join(".git")).expect("create repo");
        let created = self
            .ok(
                Method::POST,
                "/api/projects",
                json!({ "path": repo.to_string_lossy() }),
                StatusCode::CREATED,
            )
            .await;
        created["project"]["id"]
            .as_str()
            .expect("project id")
            .to_string()
    }

    async fn bot(&self, bot: &str, binding: &str, project_id: Option<&str>) {
        self.bot_answering(bot, binding, project_id, json!({}))
            .await;
    }

    async fn bot_answering(
        &self,
        bot: &str,
        binding: &str,
        project_id: Option<&str>,
        answering: Value,
    ) {
        let mut request = json!({
            "botId": bot, "slug": bot, "displayName": bot, "kind": "specialist",
            "role": "ops", "bindingId": binding, "projectId": project_id
        });
        request
            .as_object_mut()
            .expect("bot request")
            .extend(answering.as_object().expect("answering fields").clone());
        self.ok(Method::POST, "/api/bots", request, StatusCode::CREATED)
            .await;
        self.pin(bot, "sk-script", &self.skill_dir).await;
        self.pin(bot, "sk-text", &self.text_skill_dir).await;
    }

    async fn pin(&self, bot: &str, skill_id: &str, skill_dir: &Path) {
        let (tree_sha256, files) = compute_skill_tree_sha256(skill_dir).expect("tree sha");
        let dest = self
            .data_dir
            .join("bots")
            .join(bot)
            .join("skills")
            .join(skill_id);
        for file in &files {
            let target = dest.join(&file.rel_path);
            if let Some(parent) = target.parent() {
                fs::create_dir_all(parent).expect("create skill parent");
            }
            fs::copy(skill_dir.join(&file.rel_path), &target).expect("copy skill file");
        }
        self.ok(
            Method::POST,
            &format!("/api/bots/{bot}/skills"),
            json!({
                "skillId": skill_id,
                "gitCommit": "0123456789abcdef0123456789abcdef01234567",
                "treeSha256": tree_sha256,
                "name": "Script Skill",
                "description": "Runs helper",
                "manifest": files,
                "instructionsBytes": 32,
                "origin": "owner"
            }),
            StatusCode::CREATED,
        )
        .await;
    }

    async fn phone(&self, scope: &str, project_ids: Option<&[&str]>) -> String {
        let mut request = json!({ "scope": scope, "allowLoopback": true });
        if let Some(project_ids) = project_ids {
            request["projectIds"] = json!(project_ids);
        }
        let issued = self
            .ok(
                Method::POST,
                "/api/network/mobile-pair",
                request,
                StatusCode::OK,
            )
            .await;
        let (st, exchanged) = http_req(
            self.port,
            "",
            Method::POST,
            "/api/auth/pair/exchange",
            Some(json!({ "code": issued["code"], "deviceName": "test phone", "scope": scope })),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{exchanged}");
        exchanged["sessionToken"]
            .as_str()
            .expect("session token")
            .to_string()
    }

    async fn activate(&self, token: &str, bot: &str) -> (StatusCode, Value) {
        self.activate_skill(token, bot, "sk-script").await
    }

    async fn activate_skill(&self, token: &str, bot: &str, skill_id: &str) -> (StatusCode, Value) {
        let run = self
            .ok(
                Method::POST,
                &format!("/api/bots/{bot}/runs"),
                json!({ "domain": "custom" }),
                StatusCode::CREATED,
            )
            .await;
        http_req(
            self.port,
            token,
            Method::POST,
            &format!("/api/bots/{bot}/skills/activate"),
            Some(json!({
                "runId": run["runId"],
                "skillId": skill_id
            })),
        )
        .await
    }

    async fn asked(&self, token: &str, bot: &str) -> Value {
        let (st, body) = self.activate(token, bot).await;
        assert_eq!(st, StatusCode::FORBIDDEN, "{bot}: {body}");
        assert_eq!(
            body["error"]["code"], "script_execution_not_approved",
            "{bot}: {body}"
        );
        assert_eq!(body["approval"]["status"], "pending", "{bot}: {body}");
        body["approval"].clone()
    }

    async fn listed_bots(&self, token: &str, path: &str) -> Vec<String> {
        let (st, body) = http_req(self.port, token, Method::GET, path, None).await;
        assert_eq!(st, StatusCode::OK, "{path}: {body}");
        let mut bots: Vec<String> = body["approvals"]
            .as_array()
            .expect("approvals")
            .iter()
            .filter_map(|approval| approval["botId"].as_str().map(ToString::to_string))
            .collect();
        bots.sort();
        bots
    }

    async fn assert_refused(&self, token: &str, path: &str, body: Value, code: &str) {
        let (st, refused) = http_req(self.port, token, Method::POST, path, Some(body)).await;
        assert_eq!(st, StatusCode::FORBIDDEN, "{path}: {refused}");
        assert_eq!(refused["error"]["code"], code, "{path}: {refused}");
    }
}

fn ticket_request(approval: &Value, action: &str) -> Value {
    json!({
        "approvalId": approval["approvalId"],
        "action": action,
        "payloadSha256": approval["payloadSha256"],
        "policyEpoch": approval["policyEpoch"],
        "channel": "mobile"
    })
}

#[tokio::test]
async fn skill_script_approvals_follow_the_projects_of_the_phone() {
    let temp = unique_temp_dir("script-phone");
    let (srv, rig) = ScriptRig::start(&temp).await;
    for (binding, harness, auth_mode) in [
        ("bind-allowed", "claude-code", "host_cli_login"),
        ("bind-other", "codex", "host_cli_login"),
        ("bind-free", "agy", "host_cli_login"),
    ] {
        rig.bind(binding, harness, auth_mode).await;
    }
    let allowed_project = rig.project(&temp.join("repo-allowed")).await;
    let other_project = rig.project(&temp.join("repo-other")).await;
    rig.bot("bot-allowed", "bind-allowed", Some(&allowed_project))
        .await;
    rig.bot("bot-other", "bind-other", Some(&other_project))
        .await;
    rig.bot_answering(
        "bot-free",
        "bind-free",
        None,
        json!({ "agentHarness": "agy", "writeMode": "workspace_write" }),
    )
    .await;

    let standard = rig.phone("mobile:standard", None).await;
    let limited = rig
        .phone("mobile:standard", Some(&[allowed_project.as_str()]))
        .await;
    let readonly = rig.phone("mobile:readonly", None).await;

    let for_allowed = rig.asked(SCRIPT_TOKEN, "bot-allowed").await;
    let for_other = rig.asked(SCRIPT_TOKEN, "bot-other").await;
    let for_free = rig.asked(&standard, "bot-free").await;
    assert_eq!(
        for_allowed["skillScript"]["files"][0]["relPath"],
        "scripts/run.sh"
    );
    assert_eq!(
        rig.asked(&limited, "bot-allowed").await["approvalId"],
        for_allowed["approvalId"]
    );

    let everyone = ["bot-allowed", "bot-free", "bot-other"];
    for path in ["/api/bots/approvals", "/api/bots/board"] {
        assert_eq!(rig.listed_bots(SCRIPT_TOKEN, path).await, everyone);
        assert_eq!(rig.listed_bots(&standard, path).await, everyone);
        assert_eq!(rig.listed_bots(&limited, path).await, ["bot-allowed"]);
    }
    let (st, hidden) = http_req(
        rig.port,
        &limited,
        Method::GET,
        "/api/bots/bot-other/approvals",
        None,
    )
    .await;
    assert_eq!(st, StatusCode::NOT_FOUND, "{hidden}");
    assert_eq!(hidden["error"]["code"], "bot_not_found", "{hidden}");
    assert!(
        rig.listed_bots(&limited, "/api/bots/bot-free/approvals")
            .await
            .is_empty()
    );

    for (bot, approval, status, by_bot, by_approval, text_status, text_code) in [
        (
            "bot-other",
            &for_other,
            StatusCode::NOT_FOUND,
            "bot_not_found",
            "approval_not_found",
            StatusCode::NOT_FOUND,
            Some("bot_not_found"),
        ),
        (
            "bot-free",
            &for_free,
            StatusCode::FORBIDDEN,
            "project_forbidden",
            "project_forbidden",
            StatusCode::FORBIDDEN,
            Some("project_forbidden"),
        ),
    ] {
        let (st, refused) = rig.activate(&limited, bot).await;
        assert_eq!(st, status, "{refused}");
        assert_eq!(refused["error"]["code"], by_bot, "{refused}");
        let (st, text) = rig.activate_skill(&limited, bot, "sk-text").await;
        assert_eq!(st, text_status, "a skill without scripts: {text}");
        assert_eq!(text["error"]["code"].as_str(), text_code, "{text}");
        let id = approval["approvalId"].as_str().expect("approvalId");
        let on_bot = |route: &str| format!("/api/bots/{bot}/approvals/{id}/{route}");
        for (path, body, code) in [
            (on_bot("approve"), json!({}), by_bot),
            (on_bot("execute"), json!({}), by_bot),
            (on_bot("deny"), json!({}), by_bot),
            (
                format!("/api/bots/approvals/{id}/deny"),
                json!({}),
                by_approval,
            ),
            (
                "/api/bots/tickets/issue".to_string(),
                ticket_request(approval, "approve"),
                by_approval,
            ),
        ] {
            let (st, refused) = http_req(rig.port, &limited, Method::POST, &path, Some(body)).await;
            assert_eq!(st, status, "{path}: {refused}");
            assert_eq!(refused["error"]["code"], code, "{path}: {refused}");
        }
    }
    let allowed_id = for_allowed["approvalId"].as_str().expect("approvalId");
    let other_id = for_other["approvalId"].as_str().expect("approvalId");
    for route in ["approve", "execute"] {
        let path = format!("/api/bots/bot-allowed/approvals/{allowed_id}/{route}");
        rig.assert_refused(&readonly, &path, json!({}), "forbidden")
            .await;
    }
    for (bot, approval) in [
        ("bot-allowed", &for_allowed),
        ("bot-other", &for_other),
        ("bot-free", &for_free),
    ] {
        assert_eq!(
            rig.asked(SCRIPT_TOKEN, bot).await["approvalId"],
            approval["approvalId"],
            "a refused phone leaves the request waiting"
        );
    }

    let ticket = rig
        .ok(
            Method::POST,
            "/api/bots/tickets/issue",
            ticket_request(&for_free, "approve"),
            StatusCode::CREATED,
        )
        .await["ticket"]
        .clone();
    rig.assert_refused(
        &limited,
        "/api/bots/tickets/dispatch",
        json!({ "kind": "ticket", "ticket": ticket.clone() }),
        "project_forbidden",
    )
    .await;
    let dispatched = rig
        .ok(
            Method::POST,
            "/api/bots/tickets/dispatch",
            json!({ "kind": "ticket", "ticket": ticket }),
            StatusCode::OK,
        )
        .await;
    assert_eq!(dispatched["status"], "approved", "{dispatched}");
    for (token, path) in [
        (
            &limited,
            format!("/api/bots/bot-allowed/approvals/{allowed_id}/approve"),
        ),
        (
            &standard,
            format!("/api/bots/bot-other/approvals/{other_id}/execute"),
        ),
    ] {
        let (st, approved) = http_req(rig.port, token, Method::POST, &path, Some(json!({}))).await;
        assert_eq!(st, StatusCode::OK, "{path}: {approved}");
        assert_eq!(approved["status"], "approved", "{path}: {approved}");
    }

    for (bot, approval) in [
        ("bot-allowed", &for_allowed),
        ("bot-other", &for_other),
        ("bot-free", &for_free),
    ] {
        for _ in 0..2 {
            let (st, activated) = rig.activate(SCRIPT_TOKEN, bot).await;
            assert_eq!(st, StatusCode::OK, "{bot}: {activated}");
            assert_eq!(activated["scriptApprovalId"], approval["approvalId"]);
        }
    }

    srv.shutdown().await;
    let _ = fs::remove_dir_all(&temp);
}

#[tokio::test]
async fn skill_script_approvals_are_the_same_for_every_provider() {
    let temp = unique_temp_dir("script-providers");
    let (srv, rig) = ScriptRig::start(&temp).await;
    let providers = [
        (
            "claude",
            "claude-code",
            "host_cli_login",
            json!({ "agentHarness": "claude" }),
        ),
        (
            "codex",
            "codex",
            "host_cli_login",
            json!({ "agentHarness": "codex" }),
        ),
        (
            "agy",
            "agy",
            "host_cli_login",
            json!({ "agentHarness": "agy", "writeMode": "workspace_write" }),
        ),
        ("local", "ollama", "none", json!({ "model": "test-model" })),
        ("unseen", "ollama", "none", json!({ "model": "test-model" })),
    ];
    for &(bot, harness, auth_mode, ref answering) in &providers {
        let binding = format!("bind-{bot}");
        rig.bind(&binding, harness, auth_mode).await;
        rig.bot_answering(bot, &binding, None, answering.clone())
            .await;
    }
    af_desk_db::DeskDb::open(&temp.join("data/agentflow.db"), None)
        .expect("open db")
        .with_conn(|conn| {
            conn.execute_batch("PRAGMA ignore_check_constraints = ON;")?;
            let renamed = conn.execute(
                "UPDATE provider_bindings SET harness = 'unseen-provider' \
                 WHERE binding_id = 'bind-unseen'",
                [],
            )?;
            assert_eq!(renamed, 1);
            Ok(())
        })
        .expect("set unseen provider");

    for &(bot, ..) in &providers {
        let first = rig.asked(SCRIPT_TOKEN, bot).await;
        let id = first["approvalId"].as_str().expect("approvalId");
        assert_eq!(
            rig.asked(SCRIPT_TOKEN, bot).await["approvalId"],
            id,
            "{bot}"
        );
        rig.ok(
            Method::POST,
            &format!("/api/bots/{bot}/approvals/{id}/deny"),
            json!({}),
            StatusCode::OK,
        )
        .await;
        let again = rig.asked(SCRIPT_TOKEN, bot).await;
        let id = again["approvalId"].as_str().expect("approvalId");
        assert_ne!(again["approvalId"], first["approvalId"], "{bot}");
        rig.ok(
            Method::POST,
            &format!("/api/bots/{bot}/approvals/{id}/approve"),
            json!({}),
            StatusCode::OK,
        )
        .await;
        for _ in 0..2 {
            let (st, activated) = rig.activate(SCRIPT_TOKEN, bot).await;
            assert_eq!(st, StatusCode::OK, "{bot}: {activated}");
            assert_eq!(activated["scriptApprovalId"], id, "{bot}");
        }
    }

    srv.shutdown().await;
    let _ = fs::remove_dir_all(&temp);
}

#[tokio::test]
async fn denying_a_script_leaves_the_run_waiting_for_its_other_approval() {
    let temp = unique_temp_dir("script-deny");
    let (srv, rig) = ScriptRig::start(&temp).await;
    let db = af_desk_db::DeskDb::open(&temp.join("data/agentflow.db"), None).expect("open db");
    rig.bind("bind-deny", "codex", "host_cli_login").await;
    for route in ["deny", "ticket"] {
        let bot = format!("bot-{route}");
        rig.bot(&bot, "bind-deny", None).await;
        let asked = rig.asked(SCRIPT_TOKEN, &bot).await;
        let run_id = asked["runId"].as_str().expect("runId").to_string();
        db.with_conn(|conn| {
            let waiting = conn.execute(
                "UPDATE bot_runs SET state = 'WAITING_APPROVAL' WHERE run_id = ?1",
                [&run_id],
            )?;
            assert_eq!(waiting, 1);
            Ok(())
        })
        .expect("the run waits for another approval");
        if route == "ticket" {
            let ticket = rig
                .ok(
                    Method::POST,
                    "/api/bots/tickets/issue",
                    ticket_request(&asked, "deny"),
                    StatusCode::CREATED,
                )
                .await["ticket"]
                .clone();
            let dispatched = rig
                .ok(
                    Method::POST,
                    "/api/bots/tickets/dispatch",
                    json!({ "kind": "ticket", "ticket": ticket }),
                    StatusCode::OK,
                )
                .await;
            assert_eq!(dispatched["status"], "denied", "{dispatched}");
        } else {
            let id = asked["approvalId"].as_str().expect("approvalId");
            rig.ok(
                Method::POST,
                &format!("/api/bots/{bot}/approvals/{id}/deny"),
                json!({}),
                StatusCode::OK,
            )
            .await;
        }
        let (run, approval): (String, String) = db
            .with_conn(|conn| {
                Ok(conn.query_row(
                    "SELECT r.state, a.status FROM bot_runs r \
                     JOIN bot_approvals a ON a.run_id = r.run_id WHERE r.run_id = ?1",
                    [&run_id],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )?)
            })
            .expect("run and approval");
        assert_eq!(
            (run.as_str(), approval.as_str()),
            ("WAITING_APPROVAL", "denied"),
            "{route}"
        );
    }
    drop(db);
    srv.shutdown().await;
    let _ = fs::remove_dir_all(&temp);
}
