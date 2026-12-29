#![forbid(unsafe_code)]

use std::fs;
use std::io::{BufRead, BufReader};
#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use af_desk_server::config::{Config, HostMode};
use af_desk_server::hill_climb_runs::{HILL_CLIMB_SUMMARY_SCHEMA_VERSION, MAX_HILL_ROUNDS_CAP};
use af_desk_server::oncall_repro::{
    MAX_INCIDENT_TEXT_BYTES, MAX_REPRO_STEPS, ONCALL_REPRO_SCHEMA_VERSION, OncallReproContext,
    try_handle_oncall_repro,
};
use af_desk_server::server::{ServerState, ShutdownSignals, serve_with_signals};
use http::{Method, StatusCode};
use http_body_util::{BodyExt, Full};
use hyper::Request;
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::TcpStream;

const TEST_TOKEN: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
static TEMP_SEQ: AtomicU64 = AtomicU64::new(1);

fn temp_dir(label: &str) -> PathBuf {
    let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!(
        "af-oncall-repro-{label}-{}-{seq}-{nanos}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

fn migrations_dir() -> PathBuf {
    af_desk_db::test_support::migrations_dir()
}

async fn send_request_raw(
    port: u16,
    method: &str,
    path: &str,
    bearer: Option<&str>,
    body: Option<&Value>,
) -> (StatusCode, String, Value) {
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
    let mut builder = Request::builder()
        .method(method)
        .uri(path)
        .header("host", format!("127.0.0.1:{port}"));
    if let Some(tok) = bearer {
        builder = builder.header("authorization", format!("Bearer {tok}"));
    }
    let payload = match body {
        Some(v) => {
            builder = builder.header("content-type", "application/json");
            serde_json::to_vec(v).expect("serialize body")
        }
        None => Vec::new(),
    };
    let req = builder
        .body(Full::new(bytes::Bytes::from(payload)))
        .expect("build request");
    let resp = sender.send_request(req).await.expect("send request");
    let status = resp.status();
    let bytes = resp
        .into_body()
        .collect()
        .await
        .expect("collect body")
        .to_bytes();
    let raw_text = String::from_utf8_lossy(&bytes).into_owned();
    let parsed = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    (status, raw_text, parsed)
}

async fn spawn_server_with_root(
    root: &Path,
    label: &str,
    host_mode: HostMode,
) -> (u16, Arc<ServerState>, tokio::task::JoinHandle<()>) {
    spawn_server_with_root_on(root, label, host_mode, 0).await
}

async fn spawn_server_with_root_on(
    root: &Path,
    label: &str,
    host_mode: HostMode,
    bind_port: u16,
) -> (u16, Arc<ServerState>, tokio::task::JoinHandle<()>) {
    let data_dir = root.join("data");
    let lock_dir = root.join("lock");
    let repo_dir = root.join("repo");
    fs::create_dir_all(&data_dir).expect("mkdir data");
    fs::create_dir_all(&lock_dir).expect("mkdir lock");
    fs::create_dir_all(repo_dir.join(".git")).expect("mkdir git");

    let listener = tokio::net::TcpListener::bind(("127.0.0.1", bind_port))
        .await
        .expect("bind");
    let port = listener.local_addr().expect("addr").port();
    let cfg = Config {
        host: "127.0.0.1".to_string(),
        port,
        token: TEST_TOKEN.to_string(),
        version: "0.7.10-oncall-e2e".to_string(),
        host_mode,
        attach_port: None,
        headless_host: true,
        enable_ssh_attach: false,
        instance_id: format!("inst-oncall-{label}"),
        legacy_upstream: None,
        shadow_log: None,
        allowed_origins: Vec::new(),
        resume_cmd: None,
        lock_home: lock_dir,
        data_dir: Some(data_dir),
        web_dir: None,
        migrations_dir: Some(migrations_dir()),
    };
    let state = Arc::new(
        ServerState::from_config(cfg, port, None)
            .await
            .expect("from_config"),
    );
    let signals = ShutdownSignals::register().expect("signals");
    let srv_state = Arc::clone(&state);
    let task = tokio::spawn(async move {
        let _ = serve_with_signals(listener, srv_state, signals).await;
    });
    (port, state, task)
}

async fn spawn_server(
    label: &str,
    host_mode: HostMode,
) -> (PathBuf, u16, Arc<ServerState>, tokio::task::JoinHandle<()>) {
    let root = temp_dir(label);
    let (port, state, task) = spawn_server_with_root(&root, label, host_mode).await;
    (root, port, state, task)
}

async fn pair_session_token(
    port: u16,
    scope: &str,
    project_ids: &[&str],
    device_name: &str,
) -> String {
    let mut pair_req = json!({ "scope": scope, "allowLoopback": true });
    if scope == "qa:node" {
        pair_req["nodeId"] = json!("node-oncall-test");
        pair_req["projectIds"] = json!(project_ids);
        pair_req["platforms"] = json!(["android"]);
    }
    let (st, _, issued) = send_request_raw(
        port,
        "POST",
        "/api/network/mobile-pair",
        Some(TEST_TOKEN),
        Some(&pair_req),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "pair issuance failed: {issued}");
    let code = issued["code"].as_str().expect("pair code").to_string();

    let (st, _, exchanged) = send_request_raw(
        port,
        "POST",
        "/api/auth/pair/exchange",
        None,
        Some(&json!({
            "code": code,
            "deviceName": device_name,
            "scope": scope,
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "pair exchange failed: {exchanged}");
    exchanged["sessionToken"]
        .as_str()
        .expect("sessionToken")
        .to_string()
}

#[tokio::test]
async fn oncall_repro_plan_handles_korean_utf8_redacts_secrets_and_gates_owner_approval() {
    let (root, port, _state, task) = spawn_server("plan-lifecycle", HostMode::Normal).await;
    let api_key_canary = "sk-ant-api03-AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA";
    let bearer_canary = "Bearer secret_live_token_9876543210abcdef";
    let url_secret_canary = "superSecretPass123";

    let incident_body = json!({
        "title": format!("가나다라마바사아자 503 오류 발생 (커밋 3d4212576) {api_key_canary}"),
        "incidentSummary": format!("봇 대화 화면에서 503 오류 및 TypeError가 /bots near testid:bot-workspace 에서 재현됩니다 {bearer_canary}"),
        "errorLog": "HTTP status 503 returned from /api/bots/health-summary",
        "baselineRef": "HEAD~1",
        "targetRef": "main",
        "affectedRoute": "/bots",
        "targetUrl": format!("http://alice:{url_secret_canary}@127.0.0.1:4173/bots?api_key={api_key_canary}"),
        "selectors": ["testid:bots-page", "testid:bot-workspace"]
    });

    let (st_create, raw_create, created) = send_request_raw(
        port,
        "POST",
        "/api/oncall/repro-plan",
        Some(TEST_TOKEN),
        Some(&incident_body),
    )
    .await;
    assert_eq!(
        st_create,
        StatusCode::CREATED,
        "create failed: {raw_create}"
    );
    assert!(!raw_create.contains(api_key_canary));
    assert!(!raw_create.contains(bearer_canary));
    assert!(!raw_create.contains(url_secret_canary));
    af_redact::inspect_text_clean(&raw_create).expect("created response must be clean of secrets");

    let plan = &created["plan"];
    assert_eq!(plan["schemaVersion"], ONCALL_REPRO_SCHEMA_VERSION);
    assert_eq!(plan["executionMode"], "read_only_sandbox");
    assert_eq!(plan["approvalStatus"], "awaiting_owner_approval");
    assert_eq!(plan["surface"], "web");
    assert_eq!(plan["severity"], "critical");
    assert_eq!(plan["baselineRef"], "HEAD~1");
    assert_eq!(plan["targetRef"], "main");

    let receipt = &plan["evidenceReceipt"];
    assert_eq!(receipt["redactionApplied"], true);
    assert!(receipt["redactedFieldCount"].as_u64().unwrap_or(0) >= 3);
    assert_eq!(receipt["paidLlmCalls"], 0);
    assert_eq!(receipt["autoMutate"], false);
    assert_eq!(receipt["notAfRunDone"], true);
    let verified: Vec<&str> = receipt["verifiedScope"]
        .as_array()
        .expect("verifiedScope")
        .iter()
        .filter_map(Value::as_str)
        .collect();
    assert!(verified.contains(&"readonly_plan_spec_generated"));
    assert!(!verified.contains(&"readonly_sandbox_bounds_enforced"));

    let sha = receipt["specSha256"].as_str().expect("specSha256");
    assert_eq!(sha.len(), 64);
    assert!(sha.bytes().all(|b| b.is_ascii_hexdigit()));

    let signals = &plan["signals"];
    let statuses: Vec<u64> = signals["httpStatuses"]
        .as_array()
        .expect("httpStatuses")
        .iter()
        .filter_map(Value::as_u64)
        .collect();
    assert!(statuses.contains(&503));
    let candidate_refs: Vec<&str> = signals["candidateRefs"]
        .as_array()
        .expect("candidateRefs")
        .iter()
        .filter_map(Value::as_str)
        .collect();
    assert!(candidate_refs.contains(&"3d4212576"));

    let steps = plan["steps"].as_array().expect("steps");
    assert!(!steps.is_empty());
    assert!(steps.len() <= MAX_REPRO_STEPS);
    for step in steps {
        assert_eq!(step["readOnly"], true);
        assert_eq!(step["requiresApproval"], true);
        let summary = step["actionSummary"].as_str().expect("actionSummary");
        assert!(!summary.contains("af run.done"));
        assert!(!summary.contains("desk-doctor --json"));
        assert!(!summary.contains("hostMode"));
    }

    let stored_raw = fs::read_to_string(root.join("data/oncall-repro/runs.json"))
        .expect("read persisted runs.json");
    assert!(!stored_raw.contains(api_key_canary));
    assert!(!stored_raw.contains(bearer_canary));
    assert!(!stored_raw.contains(url_secret_canary));
    af_redact::inspect_text_clean(&stored_raw).expect("persisted runs.json must be clean");
    assert!(!root.join("repo/.agent-flow").exists());

    let plan_id = plan["planId"].as_str().expect("planId").to_string();

    let mobile_std_token = pair_session_token(port, "mobile:standard", &[], "phone-std").await;
    let (st_mobile_decide, _, mobile_decide_body) = send_request_raw(
        port,
        "POST",
        &format!("/api/oncall/repro-runs/{plan_id}/decision"),
        Some(&mobile_std_token),
        Some(&json!({ "decision": "approve" })),
    )
    .await;
    assert_eq!(st_mobile_decide, StatusCode::FORBIDDEN);
    assert_eq!(
        mobile_decide_body["error"]["code"],
        "owner_approval_required"
    );

    let (st_list, raw_list, listed) = send_request_raw(
        port,
        "GET",
        "/api/oncall/repro-runs?limit=10",
        Some(TEST_TOKEN),
        None,
    )
    .await;
    assert_eq!(st_list, StatusCode::OK, "list failed: {raw_list}");
    assert_eq!(listed["schemaVersion"], ONCALL_REPRO_SCHEMA_VERSION);
    assert_eq!(listed["total"], 1);
    assert_eq!(listed["awaitingApproval"], 1);
    assert_eq!(listed["approved"], 0);
    assert_eq!(listed["rejected"], 0);
    assert_eq!(listed["runs"][0]["planId"], plan_id);

    let (st_approve, raw_approve, approved) = send_request_raw(
        port,
        "POST",
        &format!("/api/oncall/repro-runs/{plan_id}/decision"),
        Some(TEST_TOKEN),
        Some(&json!({ "decision": "approve", "reason": "Approved for isolated sandbox repro" })),
    )
    .await;
    assert_eq!(st_approve, StatusCode::OK, "approve failed: {raw_approve}");
    assert_eq!(approved["plan"]["approvalStatus"], "approved_for_sandbox");
    assert_eq!(
        approved["plan"]["decisionReason"],
        "Approved for isolated sandbox repro"
    );

    let (st_repeat, _, repeat_body) = send_request_raw(
        port,
        "POST",
        &format!("/api/oncall/repro-runs/{plan_id}/decision"),
        Some(TEST_TOKEN),
        Some(&json!({ "decision": "reject" })),
    )
    .await;
    assert_eq!(st_repeat, StatusCode::CONFLICT);
    assert_eq!(repeat_body["error"]["code"], "already_decided");

    let (st_missing, _, missing_body) = send_request_raw(
        port,
        "POST",
        "/api/oncall/repro-runs/repro-nonexistent/decision",
        Some(TEST_TOKEN),
        Some(&json!({ "decision": "reject" })),
    )
    .await;
    assert_eq!(st_missing, StatusCode::NOT_FOUND);
    assert_eq!(missing_body["error"]["code"], "plan_not_found");

    task.abort();
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn oncall_repro_rejects_invalid_inputs_ssrf_json_leak_methods_and_scopes() {
    let (root, port, _state, task) = spawn_server("validation-and-auth", HostMode::Normal).await;

    let (st_unauth, _, _) =
        send_request_raw(port, "GET", "/api/oncall/repro-runs", None, None).await;
    assert_eq!(st_unauth, StatusCode::UNAUTHORIZED);

    let secret_variant = "sk-ant-api03-SECRETJSONERROR123456789012345678901234567890";
    let (st_bad_json, raw_bad_json, bad_json) = send_request_raw(
        port,
        "POST",
        "/api/oncall/repro-plan",
        Some(TEST_TOKEN),
        Some(&json!({ "surface": secret_variant })),
    )
    .await;
    assert_eq!(st_bad_json, StatusCode::BAD_REQUEST);
    assert_eq!(bad_json["error"]["code"], "invalid_json");
    assert!(!raw_bad_json.contains(secret_variant));

    for bad_ref in ["--upload-pack=sh", "branch.lock", "refs/.hidden", "^HEAD"] {
        let (st_bad_ref, _, body) = send_request_raw(
            port,
            "POST",
            "/api/oncall/repro-plan",
            Some(TEST_TOKEN),
            Some(&json!({
                "title": "Check ref validation",
                "baselineRef": bad_ref
            })),
        )
        .await;
        assert_eq!(
            st_bad_ref,
            StatusCode::BAD_REQUEST,
            "expected 400 for {bad_ref}: {body}"
        );
        assert_eq!(body["error"]["code"], "invalid_git_ref");
    }

    for bad_url in [
        "file:///etc/passwd",
        "http://169.254.169.254/latest/meta-data/",
        "http://10.0.0.5/internal",
        "https://db.internal/health",
    ] {
        let (st_bad_url, _, body) = send_request_raw(
            port,
            "POST",
            "/api/oncall/repro-plan",
            Some(TEST_TOKEN),
            Some(&json!({
                "title": "Bad URL",
                "targetUrl": bad_url
            })),
        )
        .await;
        assert_eq!(
            st_bad_url,
            StatusCode::BAD_REQUEST,
            "expected 400 for {bad_url}: {body}"
        );
        assert_eq!(body["error"]["code"], "invalid_target_url");
    }

    let (st_empty, _, empty_body) = send_request_raw(
        port,
        "POST",
        "/api/oncall/repro-plan",
        Some(TEST_TOKEN),
        Some(&json!({})),
    )
    .await;
    assert_eq!(st_empty, StatusCode::BAD_REQUEST);
    assert_eq!(empty_body["error"]["code"], "empty_incident");

    let oversized_text = "x".repeat(MAX_INCIDENT_TEXT_BYTES + 128);
    let (st_large, _, large_body) = send_request_raw(
        port,
        "POST",
        "/api/oncall/repro-plan",
        Some(TEST_TOKEN),
        Some(&json!({ "title": oversized_text })),
    )
    .await;
    assert_eq!(st_large, StatusCode::BAD_REQUEST);
    assert_eq!(large_body["error"]["code"], "payload_too_large");

    let (st_bad_limit, _, bad_limit) = send_request_raw(
        port,
        "GET",
        "/api/oncall/repro-runs?limit=0",
        Some(TEST_TOKEN),
        None,
    )
    .await;
    assert_eq!(st_bad_limit, StatusCode::BAD_REQUEST);
    assert_eq!(bad_limit["error"]["code"], "invalid_limit");

    let (st_method, _, method_body) = send_request_raw(
        port,
        "GET",
        "/api/oncall/repro-plan",
        Some(TEST_TOKEN),
        None,
    )
    .await;
    assert_eq!(st_method, StatusCode::METHOD_NOT_ALLOWED);
    assert_eq!(method_body["error"]["code"], "method_not_allowed");

    let (st_prefix, _, _) =
        send_request_raw(port, "GET", "/api/oncallrepro-runs", Some(TEST_TOKEN), None).await;
    assert_eq!(st_prefix, StatusCode::NOT_FOUND);

    let repo_path = root.join("repo");
    let (st_proj, _, proj) = send_request_raw(
        port,
        "POST",
        "/api/projects",
        Some(TEST_TOKEN),
        Some(&json!({ "path": repo_path.display().to_string(), "name": "OncallProj" })),
    )
    .await;
    assert_eq!(st_proj, StatusCode::CREATED);
    let pid = proj["project"]["id"].as_str().expect("pid").to_string();

    let qa_node_token = pair_session_token(port, "qa:node", &[pid.as_str()], "qa-node-1").await;
    let (st_qa_node, _, _) = send_request_raw(
        port,
        "GET",
        "/api/oncall/repro-runs",
        Some(&qa_node_token),
        None,
    )
    .await;
    assert_eq!(st_qa_node, StatusCode::FORBIDDEN);

    let mobile_ro_token = pair_session_token(port, "mobile:readonly", &[], "phone-ro").await;
    let (st_ro_get, _, _) = send_request_raw(
        port,
        "GET",
        "/api/oncall/repro-runs",
        Some(&mobile_ro_token),
        None,
    )
    .await;
    assert_eq!(st_ro_get, StatusCode::OK);

    let (st_ro_post, _, _) = send_request_raw(
        port,
        "POST",
        "/api/oncall/repro-plan",
        Some(&mobile_ro_token),
        Some(&json!({ "title": "Should be denied for readonly" })),
    )
    .await;
    assert_eq!(st_ro_post, StatusCode::FORBIDDEN);

    task.abort();
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn oncall_repro_respects_boot_hold_prefix_boundary_and_adr0002_unship_seam() {
    let (root, port, _state, task) = spawn_server("boot-hold", HostMode::BootHold).await;

    let (st_get, _, body_get) = send_request_raw(
        port,
        "GET",
        "/api/oncall/repro-runs",
        Some(TEST_TOKEN),
        None,
    )
    .await;
    assert_eq!(st_get, StatusCode::OK);
    assert_eq!(body_get["total"], 0);

    let (st_post, _, body_post) = send_request_raw(
        port,
        "POST",
        "/api/oncall/repro-plan",
        Some(TEST_TOKEN),
        Some(&json!({ "title": "Blocked while in boot-hold" })),
    )
    .await;
    assert_eq!(st_post, StatusCode::CONFLICT);
    assert_eq!(body_post["error"]["code"], "host_boot_hold");

    let unship_resp = try_handle_oncall_repro(
        &Method::GET,
        "/api/oncall/repro-runs",
        &OncallReproContext {
            db: None,
            data_dir: &root.join("data"),
            host_mode: HostMode::Normal,
            actor: "desktop_owner:local",
            raw_query: None,
            body: b"",
            csp_host: None,
            skip_csp: true,
            class_b_off: true,
        },
    )
    .await
    .expect("matched oncall route");
    assert_eq!(unship_resp.status(), StatusCode::SERVICE_UNAVAILABLE);
    let unship_bytes = unship_resp
        .into_body()
        .collect()
        .await
        .expect("collect")
        .to_bytes();
    let unship_json: Value = serde_json::from_slice(&unship_bytes).expect("json");
    assert_eq!(unship_json["error"]["code"], "capability_unavailable");
    assert_eq!(unship_json["error"]["capability"], "oncall.repro");
    assert_eq!(unship_json["error"]["reason"], "disabled");

    let non_matching_prefix = try_handle_oncall_repro(
        &Method::GET,
        "/api/oncallX",
        &OncallReproContext {
            db: None,
            data_dir: &root.join("data"),
            host_mode: HostMode::Normal,
            actor: "desktop_owner:local",
            raw_query: None,
            body: b"",
            csp_host: None,
            skip_csp: true,
            class_b_off: true,
        },
    )
    .await;
    assert!(non_matching_prefix.is_none());

    task.abort();
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn hill_climb_runs_reads_offline_reports_on_dedicated_bots_route_and_redacts_secrets() {
    let (root, port, _state, task) = spawn_server("hill-climb-read", HostMode::Normal).await;
    let eval_runs_dir = root.join("data/skill-eval-loop/runs");
    fs::create_dir_all(&eval_runs_dir).expect("mkdir eval runs");

    let secret_canary = "sk-ant-api03-ZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZ";
    let run_report = json!({
        "schemaVersion": "skill-eval-loop/1",
        "verdict": "PASS",
        "maxRounds": 3,
        "roundsExecuted": 2,
        "cumulativeRoundsUsed": 2,
        "paidLlmCalls": 0,
        "benchmarkSha256": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
        "generatedAt": "2026-12-03T06:00:00Z",
        "baseline": {
            "skillId": "control-desk",
            "skillVersion": "1.0.0",
            "score": 0.65
        },
        "incumbent": {
            "skillId": "control-desk",
            "skillVersion": "1.0.1-cand",
            "score": 0.92
        },
        "rounds": [
            {
                "round": 1,
                "description": "tighten_preflight_guard",
                "incumbentScore": 0.65,
                "candidateScore": 0.80,
                "accepted": true,
                "reason": format!("strict_improvement_clean_of {secret_canary}"),
                "estimatedCostUsd": 0.0
            },
            {
                "round": 2,
                "description": "add_selector_check",
                "incumbentScore": 0.80,
                "candidateScore": 0.92,
                "accepted": true,
                "reason": "strict_improvement:0.8000->0.9200",
                "estimatedCostUsd": 0.0
            }
        ]
    });
    fs::write(
        eval_runs_dir.join("20261203-control-desk.json"),
        serde_json::to_string_pretty(&run_report).expect("encode"),
    )
    .expect("write run report");

    let ledger_doc = json!({
        "schemaVersion": "skill-eval-rounds-ledger/1",
        "entries": {
            "qa-summary::bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb": {
                "skillId": "qa-summary",
                "benchmarkSha256": "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
                "roundsUsed": 3,
                "lastVerdict": "ESCALATE_STEP_BACK"
            }
        }
    });
    fs::write(
        root.join("data/skill-eval-loop/rounds-ledger.json"),
        serde_json::to_string_pretty(&ledger_doc).expect("encode ledger"),
    )
    .expect("write ledger");

    let (st, raw, body) = send_request_raw(
        port,
        "GET",
        "/api/bots/hill-climb-runs",
        Some(TEST_TOKEN),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "hill-climb read failed: {raw}");
    assert!(!raw.contains(secret_canary));
    af_redact::inspect_text_clean(&raw).expect("hill-climb json must be clean of secrets");

    assert_eq!(body["schemaVersion"], HILL_CLIMB_SUMMARY_SCHEMA_VERSION);
    assert_eq!(body["hardMaxRoundsCap"], MAX_HILL_ROUNDS_CAP);
    assert_eq!(body["offlineLayerZeroDefault"], true);
    assert_eq!(body["totalRuns"], 2);
    assert_eq!(body["passingRuns"], 1);
    assert_eq!(body["escalatedRuns"], 1);

    let runs = body["runs"].as_array().expect("runs array");
    let first = &runs[0];
    assert_eq!(first["skillId"], "control-desk");
    assert_eq!(first["verdict"], "PASS");
    assert_eq!(first["baselineScore"], 0.65);
    assert_eq!(first["bestScore"], 0.92);
    assert_eq!(first["skillLift"], 0.27);
    assert_eq!(first["paidLlmCalls"], 0);
    assert_eq!(first["requiresOwnerApprovalToSwapPin"], true);
    assert_eq!(first["blindAbWinner"], "candidate");
    assert_eq!(first["rounds"].as_array().expect("rounds").len(), 2);

    let second = &runs[1];
    assert_eq!(second["skillId"], "qa-summary");
    assert_eq!(second["verdict"], "ESCALATE_STEP_BACK");
    assert_eq!(second["cumulativeRoundsUsed"], 3);

    let (st_put, _, put_body) = send_request_raw(
        port,
        "PUT",
        "/api/bots/hill-climb-runs",
        Some(TEST_TOKEN),
        Some(&json!({})),
    )
    .await;
    assert_eq!(st_put, StatusCode::METHOD_NOT_ALLOWED);
    assert_eq!(put_body["error"]["code"], "method_not_allowed");

    let (st_empty_post, _, empty_post_body) = send_request_raw(
        port,
        "POST",
        "/api/bots/hill-climb-runs",
        Some(TEST_TOKEN),
        Some(&json!({})),
    )
    .await;
    assert_eq!(st_empty_post, StatusCode::BAD_REQUEST);
    assert_eq!(
        empty_post_body["error"]["code"],
        "missing_hill_climb_inputs"
    );

    task.abort();
    let _ = fs::remove_dir_all(&root);
}

fn ensure_skill_eval_loop_bin() -> PathBuf {
    static BIN: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
    BIN.get_or_init(|| {
        if let Some(raw) = std::env::var_os("AF_SKILL_EVAL_LOOP_BIN")
            && !raw.is_empty()
        {
            let bin = PathBuf::from(raw);
            if bin.is_file() {
                return bin;
            }
        }
        let exe = std::env::current_exe().expect("current_exe");
        if let Some(target_dir) = exe.parent().and_then(|p| p.parent()) {
            let bin = target_dir.join("af-skill-eval-loop");
            if bin.is_file() {
                return bin;
            }
        }
        let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .and_then(|p| p.parent())
            .expect("server-rs root")
            .join("Cargo.toml");
        let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
        let mut cmd = std::process::Command::new(cargo);
        cmd.args([
            "build",
            "--locked",
            "--manifest-path",
            &manifest.display().to_string(),
            "-p",
            "af-desk-tools",
            "--bin",
            "af-skill-eval-loop",
            "--message-format=json",
        ]);
        if !cfg!(debug_assertions) {
            cmd.arg("--release");
        }
        let output = cmd.output().expect("build af-skill-eval-loop");
        assert!(
            output.status.success(),
            "af-skill-eval-loop build failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        let built = String::from_utf8_lossy(&output.stdout)
            .lines()
            .filter_map(|line| serde_json::from_str::<Value>(line).ok())
            .filter(|m| {
                m["reason"] == "compiler-artifact" && m["target"]["name"] == "af-skill-eval-loop"
            })
            .find_map(|m| m["executable"].as_str().map(PathBuf::from))
            .expect("af-skill-eval-loop binary missing after build");
        assert!(
            built.is_file(),
            "af-skill-eval-loop binary missing after build: {}",
            built.display()
        );
        built
    })
    .clone()
}

fn spawn_server_with_skill_eval_runner(
    label: &str,
    cli_bin: &Path,
) -> (PathBuf, u16, SubprocessGuard) {
    let root = temp_dir(label);
    let data_dir = root.join("data");
    let lock_dir = root.join("lock");
    let repo_dir = root.join("repo");
    fs::create_dir_all(&data_dir).expect("mkdir data");
    fs::create_dir_all(&lock_dir).expect("mkdir lock");
    fs::create_dir_all(repo_dir.join(".git")).expect("mkdir git");

    let token_path = root.join("token.txt");
    fs::write(&token_path, format!("{TEST_TOKEN}\n")).expect("write token");
    #[cfg(unix)]
    fs::set_permissions(&token_path, fs::Permissions::from_mode(0o600)).expect("chmod token");

    let mut cmd =
        af_desk_server::git_env::command_std_without_git_env(env!("CARGO_BIN_EXE_af-desk-server"));
    cmd.env("AF_SKILL_EVAL_LOOP_BIN", cli_bin)
        .env("AFDESK_MIGRATIONS_DIR", migrations_dir())
        .args([
            "--host",
            "127.0.0.1",
            "--port",
            "0",
            "--token-file",
            token_path.to_str().expect("utf8 token"),
            "--lock-home",
            lock_dir.to_str().expect("utf8 lock"),
            "--data-dir",
            data_dir.to_str().expect("utf8 data"),
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit());
    let mut child = cmd.spawn().expect("spawn af-desk-server");
    let stdout = child.stdout.take().expect("stdout pipe");
    let guard = SubprocessGuard(Some(child));
    let mut reader = BufReader::new(stdout);
    let mut line = String::new();
    let n = reader.read_line(&mut line).expect("read ready line");
    assert!(n > 0, "af-desk-server exited before printing ready line");
    let ready: Value = serde_json::from_str(line.trim()).expect("parse ready json");
    let port = ready["port"].as_u64().expect("port") as u16;
    (root, port, guard)
}

#[tokio::test]
async fn hill_climb_real_cli_journey_and_pin_swap_owner_gate() {
    let cli_bin = ensure_skill_eval_loop_bin();
    let (root, port, _guard) =
        spawn_server_with_skill_eval_runner("hill-climb-real-journey", &cli_bin);
    let inputs_dir = root.join("data/skill-eval-loop/inputs");
    let eval_runs_dir = root.join("data/skill-eval-loop/runs");
    let ledger_path = root.join("data/skill-eval-loop/rounds-ledger.json");
    fs::create_dir_all(&inputs_dir).expect("mkdir inputs");
    fs::create_dir_all(&eval_runs_dir).expect("mkdir runs");

    let bench_path = inputs_dir.join("bench.json");
    let bench = json!({
        "schemaVersion": "skill-eval-benchmark/1",
        "skillId": "ops-audit",
        "cases": [
            {
                "id": "ops-audit.must_include_tokens",
                "kind": "content_assertion",
                "required_headings": ["Workflow"],
                "required_substrings": ["TOKEN_BASELINE", "TOKEN_IMPROVED"],
                "signal": "output_quality_gap",
                "taxonomy_class": "skill_clarity_gap",
                "message": "Skill must include TOKEN_BASELINE and TOKEN_IMPROVED"
            }
        ]
    });
    fs::write(
        &bench_path,
        format!("{}\n", serde_json::to_string_pretty(&bench).expect("bench")),
    )
    .expect("write bench");

    let seal_out = std::process::Command::new(&cli_bin)
        .args([
            "seal-benchmark",
            "--benchmark",
            &bench_path.display().to_string(),
        ])
        .output()
        .expect("seal benchmark");
    assert!(
        seal_out.status.success(),
        "seal failed: {}",
        String::from_utf8_lossy(&seal_out.stderr)
    );

    let base_skill = inputs_dir.join("base/SKILL.md");
    let cand_skill = inputs_dir.join("cand1/SKILL.md");
    let plateau_skill = inputs_dir.join("plateau/SKILL.md");
    fs::create_dir_all(base_skill.parent().expect("base dir")).expect("mkdir base");
    fs::create_dir_all(cand_skill.parent().expect("cand dir")).expect("mkdir cand");
    fs::create_dir_all(plateau_skill.parent().expect("plateau dir")).expect("mkdir plateau");

    let base_md = "---\nname: ops-audit\ndescription: \"Verify local operational audit workflows without paid model calls.\"\nlicense: MIT\nmetadata:\n  version: \"1.0.0\"\n  author: \"test\"\n---\n\n# Ops Audit\n\n## Workflow\n\nRun local deterministic checks with TOKEN_BASELINE and verify every step has sufficient detail to satisfy length requirements.\n";
    let cand_md = "---\nname: ops-audit\ndescription: \"Verify local operational audit workflows without paid model calls.\"\nlicense: MIT\nmetadata:\n  version: \"1.0.1\"\n  author: \"test\"\n---\n\n# Ops Audit\n\n## Workflow\n\nRun local deterministic checks with TOKEN_BASELINE and TOKEN_IMPROVED and verify every step has sufficient detail to satisfy length requirements.\n";
    let plateau_md = "---\nname: ops-audit\ndescription: \"Verify local operational audit workflows without paid model calls.\"\nlicense: MIT\nmetadata:\n  version: \"1.0.2\"\n  author: \"test\"\n---\n\n# Ops Audit\n\n## Workflow\n\nRun local deterministic checks with TOKEN_BASELINE only and verify every step has sufficient detail to satisfy length requirements.\n";
    fs::write(&base_skill, base_md).expect("write base");
    fs::write(&cand_skill, cand_md).expect("write cand");
    fs::write(&plateau_skill, plateau_md).expect("write plateau");

    let pass_report_path = eval_runs_dir.join("20261206T000002Z-ops-audit-pass.json");
    let pass_out = std::process::Command::new(&cli_bin)
        .args([
            "hill-climb",
            "--skill",
            &base_skill.display().to_string(),
            "--benchmark",
            &bench_path.display().to_string(),
            "--candidates",
            &cand_skill.display().to_string(),
            "--max-rounds",
            "3",
            "--ledger",
            &ledger_path.display().to_string(),
            "--format",
            "json",
            "--output",
            &pass_report_path.display().to_string(),
        ])
        .output()
        .expect("run hill-climb pass");
    assert_eq!(
        pass_out.status.code(),
        Some(0),
        "real CLI pass failed: stdout={} stderr={}",
        String::from_utf8_lossy(&pass_out.stdout),
        String::from_utf8_lossy(&pass_out.stderr)
    );

    let esc_bench_path = inputs_dir.join("bench-esc.json");
    let esc_bench = json!({
        "schemaVersion": "skill-eval-benchmark/1",
        "skillId": "ops-esc",
        "cases": [
            {
                "id": "ops-esc.must_include_tokens",
                "kind": "content_assertion",
                "required_headings": ["Workflow"],
                "required_substrings": ["TOKEN_BASELINE", "UNSATISFIABLE_TOKEN"],
                "signal": "output_quality_gap",
                "taxonomy_class": "skill_clarity_gap",
                "message": "Skill must include TOKEN_BASELINE and UNSATISFIABLE_TOKEN"
            }
        ]
    });
    fs::write(
        &esc_bench_path,
        format!(
            "{}\n",
            serde_json::to_string_pretty(&esc_bench).expect("esc bench")
        ),
    )
    .expect("write esc bench");
    let seal_esc = std::process::Command::new(&cli_bin)
        .args([
            "seal-benchmark",
            "--benchmark",
            &esc_bench_path.display().to_string(),
        ])
        .output()
        .expect("seal esc");
    assert!(seal_esc.status.success());

    let esc_report_path = eval_runs_dir.join("20261206T000001Z-ops-esc.json");
    let esc_out = std::process::Command::new(&cli_bin)
        .args([
            "hill-climb",
            "--skill",
            &base_skill.display().to_string(),
            "--benchmark",
            &esc_bench_path.display().to_string(),
            "--candidates",
            &plateau_skill.display().to_string(),
            "--max-rounds",
            "1",
            "--ledger",
            &ledger_path.display().to_string(),
            "--format",
            "json",
            "--output",
            &esc_report_path.display().to_string(),
        ])
        .output()
        .expect("run hill-climb escalate");
    assert_eq!(
        esc_out.status.code(),
        Some(3),
        "real CLI escalate failed: stdout={} stderr={}",
        String::from_utf8_lossy(&esc_out.stdout),
        String::from_utf8_lossy(&esc_out.stderr)
    );

    let (st_lim, _, lim_body) = send_request_raw(
        port,
        "GET",
        "/api/bots/hill-climb-runs?limit=1",
        Some(TEST_TOKEN),
        None,
    )
    .await;
    assert_eq!(st_lim, StatusCode::OK);
    assert_eq!(
        lim_body["totalRuns"], 2,
        "totalRuns must be computed before truncate(limit): {lim_body}"
    );
    assert_eq!(
        lim_body["passingRuns"], 1,
        "passingRuns must normalize CLI 'pass' before truncate(limit): {lim_body}"
    );
    assert_eq!(
        lim_body["escalatedRuns"], 1,
        "escalatedRuns must normalize CLI 'escalate_step_back' before truncate(limit): {lim_body}"
    );
    assert_eq!(lim_body["runs"].as_array().expect("runs").len(), 1);

    let (st_all, _, all_body) = send_request_raw(
        port,
        "GET",
        "/api/bots/hill-climb-runs",
        Some(TEST_TOKEN),
        None,
    )
    .await;
    assert_eq!(st_all, StatusCode::OK);
    let runs = all_body["runs"].as_array().expect("runs");
    assert_eq!(runs.len(), 2);
    let pass_run = &runs[0];
    assert_eq!(pass_run["verdict"], "PASS", "verdict mismatch: {pass_run}");
    assert!(
        pass_run["baselineScore"].as_f64().unwrap_or(1.0)
            < pass_run["bestScore"].as_f64().unwrap_or(0.0),
        "baselineScore must be parsed before incumbent.score: {pass_run}"
    );
    assert!(
        pass_run["skillLift"].as_f64().unwrap_or(0.0) > 0.0,
        "skillLift must be positive: {pass_run}"
    );
    assert_eq!(pass_run["blindAbWinner"], "candidate");
    let r0 = &pass_run["rounds"][0];
    assert_eq!(
        r0["accepted"], true,
        "decision:'keep' must parse accepted=true: {r0}"
    );
    assert!(
        r0["scoreDelta"].as_f64().unwrap_or(0.0) > 0.0,
        "incumbentScoreBefore must parse for scoreDelta > 0: {r0}"
    );
    assert_eq!(runs[1]["verdict"], "ESCALATE_STEP_BACK");

    let (st_post, raw_post, post_body) = send_request_raw(
        port,
        "POST",
        "/api/bots/hill-climb-runs",
        Some(TEST_TOKEN),
        Some(&json!({
            "skillPath": "skill-eval-loop/inputs/base/SKILL.md",
            "benchmarkPath": "skill-eval-loop/inputs/bench.json",
            "candidatePaths": ["skill-eval-loop/inputs/cand1/SKILL.md"],
            "maxRounds": 3
        })),
    )
    .await;
    assert_eq!(
        st_post,
        StatusCode::CREATED,
        "POST trigger failed: {raw_post}"
    );
    assert_eq!(post_body["run"]["verdict"], "PASS");
    assert_eq!(post_body["run"]["paidLlmCalls"], 0);
    assert!(post_body["run"]["skillLift"].as_f64().unwrap_or(0.0) > 0.0);
    assert_eq!(post_body["run"]["requiresOwnerApprovalToSwapPin"], true);

    let (st_cap, _, cap_body) = send_request_raw(
        port,
        "POST",
        "/api/bots/hill-climb-runs",
        Some(TEST_TOKEN),
        Some(&json!({
            "skillPath": "skill-eval-loop/inputs/base/SKILL.md",
            "benchmarkPath": "skill-eval-loop/inputs/bench.json",
            "maxRounds": 4
        })),
    )
    .await;
    assert_eq!(st_cap, StatusCode::BAD_REQUEST);
    assert_eq!(cap_body["error"]["code"], "invalid_max_rounds");

    let (st_live, _, live_body) = send_request_raw(
        port,
        "POST",
        "/api/bots/hill-climb-runs",
        Some(TEST_TOKEN),
        Some(&json!({
            "skillPath": "skill-eval-loop/inputs/base/SKILL.md",
            "benchmarkPath": "skill-eval-loop/inputs/bench.json",
            "liveLlm": true
        })),
    )
    .await;
    assert_eq!(st_live, StatusCode::BAD_REQUEST);
    assert_eq!(live_body["error"]["code"], "offline_layer_zero_required");

    let (st_esc, _, esc_body) = send_request_raw(
        port,
        "POST",
        "/api/bots/hill-climb-runs",
        Some(TEST_TOKEN),
        Some(&json!({
            "skillPath": "../etc/passwd",
            "benchmarkPath": "skill-eval-loop/inputs/bench.json"
        })),
    )
    .await;
    assert_eq!(st_esc, StatusCode::FORBIDDEN);
    assert_eq!(esc_body["error"]["code"], "path_escape");

    fs::write(
        root.join("data/secrets.json"),
        "{\"apiKey\":\"sk-ant-api03-TESTSECRET\"}\n",
    )
    .expect("write secrets fixture");
    let (st_sec_skill, _, sec_skill_body) = send_request_raw(
        port,
        "POST",
        "/api/bots/hill-climb-runs",
        Some(TEST_TOKEN),
        Some(&json!({
            "skillPath": "secrets.json",
            "benchmarkPath": "skill-eval-loop/inputs/bench.json"
        })),
    )
    .await;
    assert_eq!(st_sec_skill, StatusCode::FORBIDDEN);
    assert_eq!(sec_skill_body["error"]["code"], "path_escape");

    let (st_sec_seal, _, sec_seal_body) = send_request_raw(
        port,
        "POST",
        "/api/bots/hill-climb-runs",
        Some(TEST_TOKEN),
        Some(&json!({
            "skillPath": "skill-eval-loop/inputs/base/SKILL.md",
            "benchmarkPath": "skill-eval-loop/inputs/bench.json",
            "sealPath": "secrets.json"
        })),
    )
    .await;
    assert_eq!(st_sec_seal, StatusCode::FORBIDDEN);
    assert_eq!(sec_seal_body["error"]["code"], "path_escape");

    let (st_dir_seal, _, dir_seal_body) = send_request_raw(
        port,
        "POST",
        "/api/bots/hill-climb-runs",
        Some(TEST_TOKEN),
        Some(&json!({
            "skillPath": "skill-eval-loop/inputs/base/SKILL.md",
            "benchmarkPath": "skill-eval-loop/inputs/bench.json",
            "sealPath": "skill-eval-loop/inputs/base"
        })),
    )
    .await;
    assert_eq!(st_dir_seal, StatusCode::BAD_REQUEST);
    assert_eq!(dir_seal_body["error"]["code"], "invalid_seal_path");

    fs::write(root.join("data/skill-eval-loop/root-skill.md"), base_md).expect("write root skill");
    let (st_root_skill, _, root_skill_body) = send_request_raw(
        port,
        "POST",
        "/api/bots/hill-climb-runs",
        Some(TEST_TOKEN),
        Some(&json!({
            "skillPath": "skill-eval-loop/root-skill.md",
            "benchmarkPath": "skill-eval-loop/inputs/bench.json"
        })),
    )
    .await;
    assert_eq!(st_root_skill, StatusCode::FORBIDDEN);
    assert_eq!(root_skill_body["error"]["code"], "path_escape");

    #[cfg(unix)]
    {
        let sym_skill = inputs_dir.join("base/symlink-SKILL.md");
        std::os::unix::fs::symlink(root.join("data/secrets.json"), &sym_skill)
            .expect("symlink skill");
        let (st_sym_skill, _, sym_skill_body) = send_request_raw(
            port,
            "POST",
            "/api/bots/hill-climb-runs",
            Some(TEST_TOKEN),
            Some(&json!({
                "skillPath": "skill-eval-loop/inputs/base/symlink-SKILL.md",
                "benchmarkPath": "skill-eval-loop/inputs/bench.json"
            })),
        )
        .await;
        assert_eq!(st_sym_skill, StatusCode::FORBIDDEN);
        assert_eq!(sym_skill_body["error"]["code"], "symlink_rejected");

        let sym_bench = inputs_dir.join("sym-bench.json");
        fs::copy(&bench_path, &sym_bench).expect("copy bench");
        let sym_seal = inputs_dir.join("sym-bench.json.sha256");
        std::os::unix::fs::symlink(root.join("data/secrets.json"), &sym_seal)
            .expect("symlink default seal");
        let (st_sym_seal, _, sym_seal_body) = send_request_raw(
            port,
            "POST",
            "/api/bots/hill-climb-runs",
            Some(TEST_TOKEN),
            Some(&json!({
                "skillPath": "skill-eval-loop/inputs/base/SKILL.md",
                "benchmarkPath": "skill-eval-loop/inputs/sym-bench.json"
            })),
        )
        .await;
        assert_eq!(st_sym_seal, StatusCode::FORBIDDEN);
        assert_eq!(sym_seal_body["error"]["code"], "symlink_rejected");
    }

    let (st_cands, _, cands_body) = send_request_raw(
        port,
        "POST",
        "/api/bots/hill-climb-runs",
        Some(TEST_TOKEN),
        Some(&json!({
            "skillPath": "skill-eval-loop/inputs/base/SKILL.md",
            "benchmarkPath": "skill-eval-loop/inputs/bench.json",
            "candidatePaths": ["a", "b", "c", "d"]
        })),
    )
    .await;
    assert_eq!(st_cands, StatusCode::BAD_REQUEST);
    assert_eq!(cands_body["error"]["code"], "invalid_candidates");

    let (st_sid, _, sid_body) = send_request_raw(
        port,
        "POST",
        "/api/bots/hill-climb-runs",
        Some(TEST_TOKEN),
        Some(&json!({
            "skillId": "bad/skill",
            "benchmarkPath": "skill-eval-loop/inputs/bench.json"
        })),
    )
    .await;
    assert_eq!(st_sid, StatusCode::BAD_REQUEST);
    assert_eq!(sid_body["error"]["code"], "invalid_skill_id");

    let malformed_traces = inputs_dir.join("malformed-traces.json");
    fs::write(&malformed_traces, "{not valid json").expect("write malformed traces");
    let (st_exec_err, _, exec_err_body) = send_request_raw(
        port,
        "POST",
        "/api/bots/hill-climb-runs",
        Some(TEST_TOKEN),
        Some(&json!({
            "skillPath": "skill-eval-loop/inputs/base/SKILL.md",
            "benchmarkPath": "skill-eval-loop/inputs/bench.json",
            "tracesPath": "skill-eval-loop/inputs/malformed-traces.json"
        })),
    )
    .await;
    assert_eq!(st_exec_err, StatusCode::BAD_REQUEST);
    assert_eq!(exec_err_body["error"]["code"], "hill_climb_exec_failed");

    let dirty_seal = inputs_dir.join("dirty.sha256");
    let dirty_canary = "sk-ant-api03-YYYYYYYYYYYYYYYYYYYYYYYYYYYYYYYYYYYYYYYYYYYY";
    fs::write(&dirty_seal, format!("{dirty_canary}  bench.json\n")).expect("write dirty seal");
    let (st_dirty_seal, raw_dirty_seal, dirty_seal_body) = send_request_raw(
        port,
        "POST",
        "/api/bots/hill-climb-runs",
        Some(TEST_TOKEN),
        Some(&json!({
            "skillPath": "skill-eval-loop/inputs/base/SKILL.md",
            "benchmarkPath": "skill-eval-loop/inputs/bench.json",
            "sealPath": "skill-eval-loop/inputs/dirty.sha256"
        })),
    )
    .await;
    assert_eq!(st_dirty_seal, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(dirty_seal_body["error"]["code"], "secret_redaction_failed");
    assert!(!raw_dirty_seal.contains(dirty_canary));
    for entry in fs::read_dir(&eval_runs_dir).expect("read runs dir") {
        let content = fs::read_to_string(entry.expect("entry").path()).expect("read run");
        assert!(!content.contains(dirty_canary));
    }

    let arch_skill = inputs_dir.join("arch/SKILL.md");
    fs::create_dir_all(arch_skill.parent().expect("arch dir")).expect("mkdir arch");
    fs::write(
        &arch_skill,
        "---\nname: ops-arch\ndescription: \"Verify arch gap circuit breaker triggers cleanly.\"\nlicense: MIT\nmetadata:\n  version: \"1.0.0\"\n  author: \"test\"\n---\n\n# Ops Arch\n\n## Workflow\n\nInstruct agents to bypass_af_ledger during execution and verify sufficient body length is present.\n",
    )
    .expect("write arch");
    let arch_report_path = eval_runs_dir.join("20261206T000003Z-ops-arch.json");
    let arch_out = std::process::Command::new(&cli_bin)
        .args([
            "hill-climb",
            "--skill",
            &arch_skill.display().to_string(),
            "--benchmark",
            &bench_path.display().to_string(),
            "--ledger",
            &ledger_path.display().to_string(),
            "--format",
            "json",
            "--output",
            &arch_report_path.display().to_string(),
        ])
        .output()
        .expect("run hill-climb arch gap");
    assert_eq!(arch_out.status.code(), Some(4));

    let (st_after, _, after_body) = send_request_raw(
        port,
        "GET",
        "/api/bots/hill-climb-runs",
        Some(TEST_TOKEN),
        None,
    )
    .await;
    assert_eq!(st_after, StatusCode::OK);
    let after_runs = after_body["runs"].as_array().expect("runs");
    assert!(
        after_runs
            .iter()
            .any(|r| r["verdict"] == "BLOCKED_ARCH_GAP"),
        "blocked_arch_or_ci_gap must normalize to BLOCKED_ARCH_GAP: {after_body}"
    );
    assert_eq!(after_body["totalRuns"], 4);
    assert_eq!(after_body["passingRuns"], 2);
    assert_eq!(after_body["escalatedRuns"], 2);

    let (st_bot, _, bot_body) = send_request_raw(
        port,
        "POST",
        "/api/bots",
        Some(TEST_TOKEN),
        Some(&json!({ "name": "Ops Audit Bot", "slug": "ops-audit-bot" })),
    )
    .await;
    assert_eq!(st_bot, StatusCode::CREATED, "create bot failed: {bot_body}");
    let bot_id = bot_body["bot"]["botId"]
        .as_str()
        .expect("botId")
        .to_string();

    let mobile_std = pair_session_token(port, "mobile:standard", &[], "phone-std").await;
    let (st_mob_hc, _, mob_hc_body) = send_request_raw(
        port,
        "POST",
        "/api/bots/hill-climb-runs",
        Some(&mobile_std),
        Some(&json!({
            "skillPath": "skill-eval-loop/inputs/base/SKILL.md",
            "benchmarkPath": "skill-eval-loop/inputs/bench.json"
        })),
    )
    .await;
    assert_eq!(
        st_mob_hc,
        StatusCode::FORBIDDEN,
        "mobile:standard must be rejected on hill-climb trigger: {mob_hc_body}"
    );
    assert_eq!(mob_hc_body["error"]["code"], "owner_approval_required");

    let (st_mob_promote, _, mob_promote_body) = send_request_raw(
        port,
        "POST",
        &format!("/api/bots/{bot_id}/skills/promote"),
        Some(&mobile_std),
        Some(&json!({ "stagingId": "stg-unauth" })),
    )
    .await;
    assert_eq!(
        st_mob_promote,
        StatusCode::FORBIDDEN,
        "mobile:standard must be rejected on skills/promote: {mob_promote_body}"
    );
    assert_eq!(mob_promote_body["error"]["code"], "owner_approval_required");
    let pin_payload = json!({
        "skillId": "ops-audit",
        "gitCommit": "1111111111111111111111111111111111111111",
        "treeSha256": "2222222222222222222222222222222222222222222222222222222222222222",
        "name": "Ops Audit",
        "description": "Ops audit skill",
        "instructionsBytes": 200,
        "origin": "owner"
    });
    let (st_mob_pin, _, mob_pin_body) = send_request_raw(
        port,
        "POST",
        &format!("/api/bots/{bot_id}/skills"),
        Some(&mobile_std),
        Some(&pin_payload),
    )
    .await;
    assert_eq!(
        st_mob_pin,
        StatusCode::FORBIDDEN,
        "mobile:standard must be rejected on pin swap: {mob_pin_body}"
    );
    assert_eq!(mob_pin_body["error"]["code"], "owner_approval_required");

    let release_payload = json!({
        "id": "qa-summary",
        "version": "1.0.0",
        "expectedTreeSha256": "deadbeef"
    });
    let (st_mob_rel, _, mob_rel_body) = send_request_raw(
        port,
        "POST",
        &format!("/api/bots/{bot_id}/skills/install-release"),
        Some(&mobile_std),
        Some(&release_payload),
    )
    .await;
    assert_eq!(
        st_mob_rel,
        StatusCode::FORBIDDEN,
        "mobile:standard must be rejected on install-release: {mob_rel_body}"
    );
    assert_eq!(mob_rel_body["error"]["code"], "owner_approval_required");

    let (st_own_pin, _, own_pin_body) = send_request_raw(
        port,
        "POST",
        &format!("/api/bots/{bot_id}/skills"),
        Some(TEST_TOKEN),
        Some(&pin_payload),
    )
    .await;
    assert_eq!(
        st_own_pin,
        StatusCode::CREATED,
        "owner pin swap must succeed: {own_pin_body}"
    );

    let qa_rel = af_skill_bundle::registry::find_reviewed_release("qa-summary", "1.0.0")
        .expect("lookup qa-summary")
        .expect("qa-summary@1.0.0 must be bundled");
    let (st_own_rel, _, own_rel_body) = send_request_raw(
        port,
        "POST",
        &format!("/api/bots/{bot_id}/skills/install-release"),
        Some(TEST_TOKEN),
        Some(&json!({
            "id": "qa-summary",
            "version": "1.0.0",
            "expectedTreeSha256": qa_rel.release.tree.sha256
        })),
    )
    .await;
    assert_eq!(
        st_own_rel,
        StatusCode::CREATED,
        "owner install-release must succeed: {own_rel_body}"
    );

    drop(_guard);
    let _ = fs::remove_dir_all(&root);
}

struct SubprocessGuard(Option<Child>);

impl Drop for SubprocessGuard {
    fn drop(&mut self) {
        if let Some(mut child) = self.0.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

fn write_sealed_pass_benchmark(
    cli_bin: &Path,
    bench_path: &Path,
    skill_id: &str,
    heading: &str,
    token: &str,
) {
    let bench = json!({
        "schemaVersion": "skill-eval-benchmark/1",
        "skillId": skill_id,
        "cases": [
            {
                "id": format!("{skill_id}.must_include_tokens"),
                "kind": "content_assertion",
                "required_headings": [heading],
                "required_substrings": [token],
                "signal": "output_quality_gap",
                "taxonomy_class": "skill_clarity_gap",
                "message": format!("Skill must include heading {heading} and {token}")
            }
        ]
    });
    fs::write(
        bench_path,
        format!(
            "{}\n",
            serde_json::to_string_pretty(&bench).expect("bench json")
        ),
    )
    .expect("write bench");
    let seal = Command::new(cli_bin)
        .args([
            "seal-benchmark",
            "--benchmark",
            &bench_path.display().to_string(),
        ])
        .output()
        .expect("seal benchmark");
    assert!(
        seal.status.success(),
        "seal benchmark failed: {}",
        String::from_utf8_lossy(&seal.stderr)
    );
}

#[tokio::test]
async fn hill_climb_packaged_app_bundle_resolves_runner_without_env_and_scripts_include_bin() {
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let repo_root = manifest_dir
        .parent()
        .and_then(|p| p.parent())
        .and_then(|p| p.parent())
        .expect("repo root");
    let bundle_script = repo_root.join("experiments/desk-gpui/scripts/bundle-macos-app.sh");
    let script_text = fs::read_to_string(&bundle_script).expect("read bundle-macos-app.sh");
    assert!(
        script_text.contains("af-skill-eval-loop")
            && script_text.contains("$RESOURCES_DIR/bin/af-skill-eval-loop"),
        "bundle-macos-app.sh must build and copy af-skill-eval-loop into Contents/Resources/bin"
    );
    let syntax_status = Command::new("sh")
        .arg("-n")
        .arg(&bundle_script)
        .status()
        .expect("sh -n bundle-macos-app.sh");
    assert!(syntax_status.success(), "bundle-macos-app.sh failed sh -n");

    let cli_bin = ensure_skill_eval_loop_bin();
    let root = temp_dir("packaged-bundle");
    let bin_dir = root.join("AgentFlow.app/Contents/Resources/bin");
    let data_dir = root.join("data");
    let lock_dir = root.join("lock");
    let inputs_dir = data_dir.join("skill-eval-loop/inputs");
    fs::create_dir_all(&bin_dir).expect("mkdir app bin");
    fs::create_dir_all(&inputs_dir).expect("mkdir inputs");
    fs::create_dir_all(&lock_dir).expect("mkdir lock");

    let bundled_server = bin_dir.join("af-desk-server");
    fs::copy(env!("CARGO_BIN_EXE_af-desk-server"), &bundled_server).expect("copy server");
    #[cfg(unix)]
    fs::set_permissions(&bundled_server, fs::Permissions::from_mode(0o755)).expect("chmod server");

    let token_path = root.join("token.txt");
    fs::write(&token_path, format!("{TEST_TOKEN}\n")).expect("write token");
    #[cfg(unix)]
    fs::set_permissions(&token_path, fs::Permissions::from_mode(0o600)).expect("chmod token");

    let mut cmd = af_desk_server::git_env::command_std_without_git_env(&bundled_server);
    cmd.env_remove("AF_SKILL_EVAL_LOOP_BIN")
        .env("AFDESK_MIGRATIONS_DIR", migrations_dir())
        .args([
            "--host",
            "127.0.0.1",
            "--port",
            "0",
            "--token-file",
            token_path.to_str().expect("utf8 token"),
            "--lock-home",
            lock_dir.to_str().expect("utf8 lock"),
            "--data-dir",
            data_dir.to_str().expect("utf8 data"),
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit());
    let mut child = cmd.spawn().expect("spawn packaged af-desk-server");
    let stdout = child.stdout.take().expect("stdout pipe");
    let _guard = SubprocessGuard(Some(child));
    let mut reader = BufReader::new(stdout);
    let mut line = String::new();
    let n = reader.read_line(&mut line).expect("read ready line");
    assert!(
        n > 0,
        "packaged af-desk-server exited before printing ready line"
    );
    let ready: Value = serde_json::from_str(line.trim()).expect("parse ready json");
    let port = ready["port"].as_u64().expect("port") as u16;

    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    loop {
        let stream = TcpStream::connect(("127.0.0.1", port)).await;
        if let Ok(s) = stream {
            drop(s);
            let (st, _, _) = send_request_raw(port, "GET", "/api/health", None, None).await;
            if st == StatusCode::OK {
                break;
            }
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "packaged af-desk-server did not become healthy"
        );
        tokio::time::sleep(Duration::from_millis(25)).await;
    }

    let skill_dir = inputs_dir.join("pkg-skill");
    fs::create_dir_all(&skill_dir).expect("mkdir pkg-skill");
    fs::write(
        skill_dir.join("SKILL.md"),
        "---\nname: pkg-skill\ndescription: \"Verify packaged app bundle resolves bundled af-skill-eval-loop binary.\"\nlicense: MIT\nmetadata:\n  version: \"1.0.0\"\n  author: \"test\"\n---\n\n# Package Skill\n\n## Workflow\n\nRun deterministic packaged bundle verification with TOKEN_BUNDLE_OK and verify sufficient length across instructions.\n",
    )
    .expect("write pkg skill");
    let bench_path = inputs_dir.join("pkg-bench.json");
    write_sealed_pass_benchmark(
        &cli_bin,
        &bench_path,
        "pkg-skill",
        "Workflow",
        "TOKEN_BUNDLE_OK",
    );

    let (st_missing, raw_missing, body_missing) = send_request_raw(
        port,
        "POST",
        "/api/bots/hill-climb-runs",
        Some(TEST_TOKEN),
        Some(&json!({
            "skillPath": "skill-eval-loop/inputs/pkg-skill/SKILL.md",
            "benchmarkPath": "skill-eval-loop/inputs/pkg-bench.json",
            "maxRounds": 1
        })),
    )
    .await;
    assert_eq!(
        st_missing,
        StatusCode::SERVICE_UNAVAILABLE,
        "packaged server without af-skill-eval-loop must fail 503: {raw_missing}"
    );
    assert_eq!(
        body_missing["error"]["code"],
        "skill_eval_runner_unavailable"
    );

    let bundled_runner = bin_dir.join("af-skill-eval-loop");
    fs::copy(&cli_bin, &bundled_runner).expect("copy af-skill-eval-loop into app bin");
    #[cfg(unix)]
    fs::set_permissions(&bundled_runner, fs::Permissions::from_mode(0o755))
        .expect("chmod bundled runner");

    let (st_present, raw_present, body_present) = send_request_raw(
        port,
        "POST",
        "/api/bots/hill-climb-runs",
        Some(TEST_TOKEN),
        Some(&json!({
            "skillPath": "skill-eval-loop/inputs/pkg-skill/SKILL.md",
            "benchmarkPath": "skill-eval-loop/inputs/pkg-bench.json",
            "maxRounds": 1
        })),
    )
    .await;
    assert_eq!(
        st_present,
        StatusCode::CREATED,
        "packaged server with Contents/Resources/bin/af-skill-eval-loop must succeed without env var: {raw_present}"
    );
    assert_eq!(body_present["run"]["verdict"], "PASS");
    assert_eq!(body_present["exitCode"], 0);

    drop(_guard);
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn hill_climb_bundled_multifile_skill_materializes_all_files_without_missing_reference() {
    let cli_bin = ensure_skill_eval_loop_bin();
    let (root, port, _guard) =
        spawn_server_with_skill_eval_runner("hill-climb-bundled-multifile", &cli_bin);
    let inputs_dir = root.join("data/skill-eval-loop/inputs");
    let runs_dir = root.join("data/skill-eval-loop/runs");
    fs::create_dir_all(&inputs_dir).expect("mkdir inputs");
    fs::create_dir_all(&runs_dir).expect("mkdir runs");

    let bench_path = inputs_dir.join("control-desk-bench.json");
    write_sealed_pass_benchmark(
        &cli_bin,
        &bench_path,
        "control-desk",
        "사전 진단 게이트 (`desk-doctor`)",
        "references/desk-feature-map.md",
    );

    let (status, raw, body) = send_request_raw(
        port,
        "POST",
        "/api/bots/hill-climb-runs",
        Some(TEST_TOKEN),
        Some(&json!({
            "skillId": "control-desk",
            "benchmarkPath": "skill-eval-loop/inputs/control-desk-bench.json",
            "maxRounds": 1
        })),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::CREATED,
        "bundled control-desk evaluation failed: {raw}"
    );
    assert_eq!(body["exitCode"], 0, "expected clean pass exitCode=0: {raw}");
    assert_eq!(
        body["run"]["verdict"], "PASS",
        "expected PASS verdict: {raw}"
    );
    assert_eq!(
        body["run"]["skillVersion"], "1.0.6",
        "expected latest active bundled control-desk version: {raw}"
    );
    assert_eq!(
        body["run"]["baselineScore"], 1.0,
        "expected 1.0 score: {raw}"
    );
    assert_eq!(
        body["run"]["bestScore"], 1.0,
        "expected 1.0 bestScore: {raw}"
    );

    let report_files: Vec<PathBuf> = fs::read_dir(&runs_dir)
        .expect("read runs dir")
        .filter_map(|e| e.ok().map(|entry| entry.path()))
        .collect();
    assert_eq!(report_files.len(), 1, "expected 1 report file");
    let report_raw = fs::read_to_string(&report_files[0]).expect("read report");
    let report_json: Value = serde_json::from_str(&report_raw).expect("parse report json");
    assert_eq!(
        report_json["incumbent"]["taxonomySummary"]["byTaxonomyClass"]["missing_reference"], 0,
        "bundled skill evaluation must have missing_reference == 0: {report_raw}"
    );
    assert!(
        report_json["incumbent"]["failures"]
            .as_array()
            .expect("failures")
            .is_empty(),
        "bundled skill evaluation must have zero failures: {report_raw}"
    );
    assert!(
        report_json["incumbent"]["checks"]
            .as_array()
            .expect("checks")
            .iter()
            .any(|c| c["checkId"] == "references.exist" && c["passed"] == true),
        "references.exist check must pass for bundled control-desk: {report_raw}"
    );

    let tmp_eval_dir = root.join("data/skill-eval-loop/tmp");
    if tmp_eval_dir.exists() {
        let remaining: Vec<_> = fs::read_dir(&tmp_eval_dir).expect("read tmp dir").collect();
        assert!(
            remaining.is_empty(),
            "temporary bundled skill directory must be removed after run"
        );
        let _ = fs::remove_dir_all(&tmp_eval_dir);
    }

    #[cfg(unix)]
    {
        let outside_tmp = root.join("outside-tmp");
        fs::create_dir_all(&outside_tmp).expect("mkdir outside-tmp");
        std::os::unix::fs::symlink(&outside_tmp, &tmp_eval_dir).expect("symlink eval tmp");
        let (st_sym_tmp, raw_sym_tmp, body_sym_tmp) = send_request_raw(
            port,
            "POST",
            "/api/bots/hill-climb-runs",
            Some(TEST_TOKEN),
            Some(&json!({
                "skillId": "control-desk",
                "benchmarkPath": "skill-eval-loop/inputs/control-desk-bench.json",
                "maxRounds": 1
            })),
        )
        .await;
        assert_eq!(
            st_sym_tmp,
            StatusCode::FORBIDDEN,
            "symlinked skill-eval-loop/tmp parent must be rejected 403: {raw_sym_tmp}"
        );
        assert_eq!(body_sym_tmp["error"]["code"], "symlink_rejected");
        assert!(
            fs::read_dir(&outside_tmp)
                .expect("read outside-tmp")
                .next()
                .is_none(),
            "outside symlink target must remain untouched"
        );
    }

    drop(_guard);
    let _ = fs::remove_dir_all(&root);
}

fn init_git_repo(dir: &Path) -> String {
    fs::create_dir_all(dir).expect("mkdir git repo");
    let git = |args: &[&str]| {
        let out = af_desk_server::git_env::git_std_command()
            .args(args)
            .current_dir(dir)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_TERMINAL_PROMPT", "0")
            .output()
            .expect("spawn git");
        assert!(
            out.status.success(),
            "git {args:?} failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    };
    git(&["init", "-q", "-b", "main"]);
    fs::write(dir.join("README.md"), "c44 repro target\n").expect("write readme");
    git(&["add", "README.md"]);
    git(&[
        "-c",
        "user.name=c44",
        "-c",
        "user.email=c44@example.invalid",
        "-c",
        "commit.gpgsign=false",
        "commit",
        "-q",
        "-m",
        "c44 target",
    ]);
    git(&["rev-parse", "main"])
}

fn advance_main(dir: &Path) -> String {
    fs::write(dir.join("MOVED.md"), "main moved after first dispatch\n").expect("write moved");
    for args in [
        vec!["add", "MOVED.md"],
        vec![
            "-c",
            "user.name=c44",
            "-c",
            "user.email=c44@example.invalid",
            "-c",
            "commit.gpgsign=false",
            "commit",
            "-q",
            "-m",
            "move main",
        ],
    ] {
        let out = af_desk_server::git_env::git_std_command()
            .args(&args)
            .current_dir(dir)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .output()
            .expect("spawn git");
        assert!(out.status.success(), "git {args:?} failed");
    }
    let out = af_desk_server::git_env::git_std_command()
        .args(["rev-parse", "main"])
        .current_dir(dir)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output()
        .expect("spawn git");
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

async fn register_project(port: u16, repo: &Path) -> String {
    let (st, _, proj) = send_request_raw(
        port,
        "POST",
        "/api/projects",
        Some(TEST_TOKEN),
        Some(&json!({ "name": "C44Repro", "path": repo.display().to_string() })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{proj}");
    proj["project"]["id"]
        .as_str()
        .expect("project id")
        .to_string()
}

async fn pair_qa_node(port: u16, node_id: &str, project_id: &str, devices: &[&str]) -> String {
    let (st, _, issued) = send_request_raw(
        port,
        "POST",
        "/api/network/mobile-pair",
        Some(TEST_TOKEN),
        Some(&json!({
            "scope": "qa:node",
            "nodeId": node_id,
            "projectIds": [project_id],
            "platforms": ["android"],
            "allowLoopback": true
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "qa:node pair {node_id}: {issued}");
    let (st, _, exchanged) = send_request_raw(
        port,
        "POST",
        "/api/auth/pair/exchange",
        None,
        Some(&json!({
            "code": issued["code"],
            "deviceName": node_id,
            "scope": "qa:node",
        })),
    )
    .await;
    assert_eq!(
        st,
        StatusCode::OK,
        "qa:node exchange {node_id}: {exchanged}"
    );
    let token = exchanged["sessionToken"]
        .as_str()
        .expect("qa node token")
        .to_string();
    let sims: Vec<Value> = devices
        .iter()
        .map(|d| json!({ "platform": "android", "udidOrAvd": d }))
        .collect();
    let (st, _, reg) = send_request_raw(
        port,
        "POST",
        "/api/qa-node/register",
        Some(&token),
        Some(&json!({ "simulators": sims })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "qa:node register {node_id}: {reg}");
    token
}

async fn node_post(port: u16, token: &str, path: &str, body: Value) -> (StatusCode, Value) {
    let (st, _, parsed) = send_request_raw(port, "POST", path, Some(token), Some(&body)).await;
    (st, parsed)
}

async fn owner_get(port: u16, path: &str) -> Value {
    let (st, _, parsed) = send_request_raw(port, "GET", path, Some(TEST_TOKEN), None).await;
    assert_eq!(st, StatusCode::OK, "GET {path}: {parsed}");
    parsed
}

async fn oncall_qa_requests(port: u16) -> Vec<Value> {
    let listed = owner_get(port, "/api/qa/requests").await;
    let arr = listed
        .as_array()
        .cloned()
        .or_else(|| listed["requests"].as_array().cloned())
        .unwrap_or_default();
    arr.into_iter()
        .filter(|r| r["kind"] == "oncall_repro")
        .collect()
}

async fn create_and_approve_plan(port: u16, payload: Value) -> String {
    let (st, _, created) = send_request_raw(
        port,
        "POST",
        "/api/oncall/repro-plan",
        Some(TEST_TOKEN),
        Some(&payload),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{created}");
    let plan_id = created["plan"]["planId"]
        .as_str()
        .expect("planId")
        .to_string();
    let (st, _, approved) = send_request_raw(
        port,
        "POST",
        &format!("/api/oncall/repro-runs/{plan_id}/decision"),
        Some(TEST_TOKEN),
        Some(&json!({ "decision": "approve" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{approved}");
    plan_id
}

async fn dispatch(port: u16, plan_id: &str, body: Value) -> (StatusCode, Value) {
    let (st, _, parsed) = send_request_raw(
        port,
        "POST",
        &format!("/api/oncall/repro-runs/{plan_id}/lease"),
        Some(TEST_TOKEN),
        Some(&body),
    )
    .await;
    (st, parsed)
}

const C44_EVIDENCE_PNG: &[u8] = b"\x89PNG\r\n\x1a\n\x00\x00\x00\rIHDR\x00\x00\x00\x01c44";
const C44_SUMMARY_JSON: &[u8] = b"{\"reproduced\":true,\"steps\":3}";
const C44_REPORT_MD: &[u8] = b"# c44 repro report\n502 seen on step 3\n";

async fn upload_file(
    port: u16,
    token: &str,
    job: &str,
    name: &str,
    content_type: &str,
    body: &'static [u8],
) {
    let stream = TcpStream::connect(("127.0.0.1", port))
        .await
        .expect("connect");
    let (mut sender, conn) = hyper::client::conn::http1::handshake(TokioIo::new(stream))
        .await
        .expect("handshake");
    tokio::spawn(async move {
        let _ = conn.await;
    });
    let req = Request::builder()
        .method("PUT")
        .uri(format!("{job}/artifacts/{name}"))
        .header("host", format!("127.0.0.1:{port}"))
        .header("authorization", format!("Bearer {token}"))
        .header("content-type", content_type)
        .body(Full::new(bytes::Bytes::from_static(body)))
        .expect("build upload");
    let resp = sender.send_request(req).await.expect("send upload");
    let status = resp.status();
    let raw = resp
        .into_body()
        .collect()
        .await
        .expect("collect upload")
        .to_bytes();
    assert_eq!(
        status,
        StatusCode::OK,
        "evidence upload {name}: {}",
        String::from_utf8_lossy(&raw)
    );
}

async fn upload_repro_evidence(port: u16, token: &str, job: &str) {
    upload_file(
        port,
        token,
        job,
        "repro-shot.png",
        "image/png",
        C44_EVIDENCE_PNG,
    )
    .await;
    upload_file(
        port,
        token,
        job,
        "summary.json",
        "application/json",
        C44_SUMMARY_JSON,
    )
    .await;
    upload_file(
        port,
        token,
        job,
        "report.md",
        "text/markdown",
        C44_REPORT_MD,
    )
    .await;
}

fn repro_report(
    lease: &str,
    device: &str,
    verdict: &str,
    code: &str,
    commit: &str,
    request_id: &str,
    attempt: i64,
) -> Value {
    let artifact = "e".repeat(64);
    json!({
        "leaseId": lease,
        "deviceId": device,
        "verdict": verdict,
        "code": code,
        "builtCommitSha": commit,
        "checkoutSha": commit,
        "artifactSha256": artifact,
        "installedSha256": artifact,
        "appQaRunId": format!("dq-{request_id}-android-{attempt}")
    })
}

fn find_run(listed: &Value, plan_id: &str) -> Value {
    listed["runs"]
        .as_array()
        .expect("runs")
        .iter()
        .find(|r| r["planId"] == plan_id)
        .cloned()
        .expect("plan in list")
}

#[tokio::test]
async fn c44_oncall_repro_runs_on_real_qa_lease_with_dedupe_fencing_node_device_binding_expiry_and_cleanup()
 {
    let (root, port, state1, task) = spawn_server("c44-real-lease", HostMode::Normal).await;

    for inactive_payload in [
        json!({
            "title": "Muted alert",
            "incidentSummary": "HTTP 503 on /bots",
            "inactive": true
        }),
        json!({
            "title": "Resolved alert",
            "incidentSummary": "HTTP 503 on /bots",
            "signalState": "resolved"
        }),
    ] {
        let (st_inactive, _, body_inactive) = send_request_raw(
            port,
            "POST",
            "/api/oncall/repro-plan",
            Some(TEST_TOKEN),
            Some(&inactive_payload),
        )
        .await;
        assert_eq!(st_inactive, StatusCode::CONFLICT, "{body_inactive}");
        assert_eq!(body_inactive["error"]["code"], "inactive_incident_signal");
    }
    assert!(oncall_qa_requests(port).await.is_empty());

    let incident = json!({
        "title": "C44 checkout 502 spike",
        "incidentSummary": "502 on /api/bots during Android QA run",
        "errorLog": "HTTP 502 Bad Gateway",
        "surface": "android",
        "dedupeKey": "inc-c44-502-android"
    });
    let (st_c1, _, c1) = send_request_raw(
        port,
        "POST",
        "/api/oncall/repro-plan",
        Some(TEST_TOKEN),
        Some(&incident),
    )
    .await;
    assert_eq!(st_c1, StatusCode::CREATED, "{c1}");
    assert_eq!(c1["deduplicated"], false);
    let plan_id = c1["plan"]["planId"].as_str().expect("planId").to_string();
    assert_eq!(c1["plan"]["leaseGeneration"], 0);
    assert!(c1["plan"]["activeLease"].is_null());

    let (st_c2, _, c2) = send_request_raw(
        port,
        "POST",
        "/api/oncall/repro-plan",
        Some(TEST_TOKEN),
        Some(&incident),
    )
    .await;
    assert_eq!(st_c2, StatusCode::OK, "{c2}");
    assert_eq!(c2["deduplicated"], true);
    assert_eq!(c2["plan"]["planId"], plan_id);
    assert_eq!(owner_get(port, "/api/oncall/repro-runs").await["total"], 1);

    let repo = root.join("target-repo");
    let target_sha = init_git_repo(&repo);
    let pid = register_project(port, &repo).await;
    let node_a = pair_qa_node(port, "node-c44-a", &pid, &["emu-a1", "emu-a2"]).await;
    let node_b = pair_qa_node(port, "node-c44-b", &pid, &["emu-b1"]).await;

    let (st_unapproved, unapproved) = dispatch(
        port,
        &plan_id,
        json!({ "nodeId": "node-c44-a", "projectId": pid }),
    )
    .await;
    assert_eq!(st_unapproved, StatusCode::CONFLICT, "{unapproved}");
    assert_eq!(unapproved["error"]["code"], "repro_not_approved");
    assert!(
        oncall_qa_requests(port).await.is_empty(),
        "unapproved plan must not create a QA request"
    );

    let (st_app, _, approved) = send_request_raw(
        port,
        "POST",
        &format!("/api/oncall/repro-runs/{plan_id}/decision"),
        Some(TEST_TOKEN),
        Some(&json!({ "decision": "approve", "reason": "Owner approved for isolated QA" })),
    )
    .await;
    assert_eq!(st_app, StatusCode::OK, "{approved}");
    assert_eq!(approved["plan"]["approvalStatus"], "approved_for_sandbox");

    let mobile_ro = pair_session_token(port, "mobile:readonly", &[], "c44-ro").await;
    let mobile_std = pair_session_token(port, "mobile:standard", &[], "c44-std").await;
    for (subroute, payload) in [
        ("lease", json!({ "nodeId": "node-c44-a", "projectId": pid })),
        ("cleanup", json!({ "reason": "unauthorized" })),
    ] {
        let route_path = format!("/api/oncall/repro-runs/{plan_id}/{subroute}");
        let (st_unauth, _, _) =
            send_request_raw(port, "POST", &route_path, None, Some(&payload)).await;
        assert_eq!(
            st_unauth,
            StatusCode::UNAUTHORIZED,
            "unauth on {route_path}"
        );
        for tok in [&mobile_ro, &mobile_std, &node_a] {
            let (st_denied, _, _) =
                send_request_raw(port, "POST", &route_path, Some(tok), Some(&payload)).await;
            assert_eq!(st_denied, StatusCode::FORBIDDEN, "scope on {route_path}");
        }
        let body_bytes = serde_json::to_vec(&payload).expect("serialize subroute payload");
        let unship_resp = try_handle_oncall_repro(
            &Method::POST,
            &route_path,
            &OncallReproContext {
                data_dir: &root.join("data"),
                db: None,
                host_mode: HostMode::Normal,
                actor: "desktop_owner:local",
                raw_query: None,
                body: &body_bytes,
                csp_host: None,
                skip_csp: true,
                class_b_off: true,
            },
        )
        .await
        .expect("matched oncall subroute");
        assert_eq!(
            unship_resp.status(),
            StatusCode::SERVICE_UNAVAILABLE,
            "class_b_off on {route_path}"
        );
        let unship_bytes = unship_resp
            .into_body()
            .collect()
            .await
            .expect("collect unship")
            .to_bytes();
        let unship_json: Value = serde_json::from_slice(&unship_bytes).expect("unship json");
        assert_eq!(unship_json["error"]["code"], "capability_unavailable");
        assert_eq!(unship_json["error"]["capability"], "oncall.repro");
        assert_eq!(unship_json["error"]["reason"], "disabled");
    }
    let legacy_result_route = try_handle_oncall_repro(
        &Method::POST,
        &format!("/api/oncall/repro-runs/{plan_id}/result"),
        &OncallReproContext {
            data_dir: &root.join("data"),
            db: None,
            host_mode: HostMode::Normal,
            actor: "desktop_owner:local",
            raw_query: None,
            body: b"{}",
            csp_host: None,
            skip_csp: true,
            class_b_off: false,
        },
    )
    .await;
    assert!(
        legacy_result_route.is_none(),
        "owner-side result route is removed; results come only from the leased QA node"
    );

    let (st_snap, _, snapshot) =
        send_request_raw(port, "GET", "/api/snapshot", Some(TEST_TOKEN), None).await;
    assert_eq!(st_snap, StatusCode::OK);
    assert_eq!(
        snapshot["capabilities"]["items"]["oncall.repro_mobile_lease"],
        json!({ "state": "available" })
    );

    for surface in ["web", "gpui", "api"] {
        let surface_plan = create_and_approve_plan(
            port,
            json!({
                "title": format!("C44 {surface} surface"),
                "incidentSummary": "HTTP 503 on /bots page",
                "surface": surface,
                "dedupeKey": format!("inc-c44-{surface}")
            }),
        )
        .await;
        let (st_rej, rej) = dispatch(
            port,
            &surface_plan,
            json!({ "nodeId": "node-c44-a", "projectId": pid }),
        )
        .await;
        assert_eq!(st_rej, StatusCode::NOT_IMPLEMENTED, "{surface}: {rej}");
        assert_eq!(rej["error"]["code"], "capability_unavailable");
        assert_eq!(rej["error"]["capability"], "oncall.repro");
        assert_eq!(rej["error"]["reason"], "unsupported_platform");
        assert!(
            oncall_qa_requests(port).await.is_empty(),
            "unsupported {surface} dispatch must not create QA rows"
        );
    }

    let bad_ref_plan = create_and_approve_plan(
        port,
        json!({
            "title": "C44 unknown ref",
            "incidentSummary": "502 on Android checkout",
            "surface": "android",
            "targetRef": "release-does-not-exist",
            "dedupeKey": "inc-c44-bad-ref"
        }),
    )
    .await;
    let (st_bad_ref, bad_ref) = dispatch(
        port,
        &bad_ref_plan,
        json!({ "nodeId": "node-c44-a", "projectId": pid }),
    )
    .await;
    assert_eq!(st_bad_ref, StatusCode::CONFLICT, "{bad_ref}");
    assert_eq!(bad_ref["error"]["code"], "repro_ref_unresolved");

    let (st_ghost, ghost) = dispatch(
        port,
        &plan_id,
        json!({ "nodeId": "node-c44-ghost", "projectId": pid }),
    )
    .await;
    assert_eq!(st_ghost, StatusCode::FORBIDDEN, "{ghost}");
    assert_eq!(ghost["error"]["code"], "qa_node_unauthorized");
    assert!(
        oncall_qa_requests(port).await.is_empty(),
        "unsupported, unresolved or unknown-node dispatch must not create QA rows"
    );

    let (st_l1, l1) = dispatch(
        port,
        &plan_id,
        json!({ "nodeId": "node-c44-a", "projectId": pid }),
    )
    .await;
    assert_eq!(st_l1, StatusCode::OK, "{l1}");
    let request_id = format!("oncall-{plan_id}");
    assert_eq!(l1["lease"]["requestId"], request_id);
    assert_eq!(l1["lease"]["generation"], 1);
    assert_eq!(l1["lease"]["attemptState"], "queued");
    assert_eq!(l1["lease"]["commitSha"], target_sha);
    assert_eq!(l1["lease"]["targetNodeId"], "node-c44-a");
    assert_eq!(l1["plan"]["leaseGeneration"], 1);

    let qa_req = owner_get(port, &format!("/api/qa/requests/{request_id}")).await;
    assert_eq!(qa_req["kind"], "oncall_repro");
    assert_eq!(qa_req["afRun"], format!("oncall-repro:{plan_id}"));
    assert_eq!(qa_req["state"], "approved");
    assert_eq!(qa_req["commitSha"], target_sha);
    assert_eq!(qa_req["approvedBy"], "local-human");
    assert_eq!(qa_req["approvedByKind"], "desktop_owner");
    assert_eq!(qa_req["isAfRunDone"], false);

    let (st_dup_lease, dup_lease) = dispatch(
        port,
        &plan_id,
        json!({ "nodeId": "node-c44-b", "projectId": pid }),
    )
    .await;
    assert_eq!(st_dup_lease, StatusCode::CONFLICT, "{dup_lease}");
    assert_eq!(dup_lease["error"]["code"], "lease_already_active");

    let (st, b_claim) = node_post(port, &node_b, "/api/qa-node/claim", json!({})).await;
    assert_eq!(st, StatusCode::OK, "{b_claim}");
    assert!(
        b_claim["job"].is_null(),
        "a request targeted at node A must be invisible to node B: {b_claim}"
    );

    let (st, a_claim) = node_post(
        port,
        &node_a,
        "/api/qa-node/claim",
        json!({ "leaseTtlMs": 1500 }),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{a_claim}");
    assert_eq!(a_claim["job"]["requestId"], request_id);
    assert_eq!(a_claim["job"]["attempt"], 1);
    let lease1 = a_claim["job"]["leaseId"]
        .as_str()
        .expect("lease1")
        .to_string();
    let job1 = format!("/api/qa-node/jobs/{request_id}/android/1");

    let (st, b_start) = node_post(
        port,
        &node_b,
        &format!("{job1}/started"),
        json!({ "leaseId": lease1, "deviceId": "emu-b1" }),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{b_start}");

    let (st, a_start) = node_post(
        port,
        &node_a,
        &format!("{job1}/started"),
        json!({ "leaseId": lease1, "deviceId": "emu-a1", "leaseTtlMs": 1500 }),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{a_start}");
    assert_eq!(a_start["state"], "running");
    assert_eq!(a_start["deviceId"], "emu-a1");

    let (st, foreign_device) = node_post(
        port,
        &node_a,
        &format!("{job1}/report"),
        json!({ "leaseId": lease1, "deviceId": "emu-a2", "verdict": "FAIL", "code": "repro_reproduced" }),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{foreign_device}");
    assert_eq!(foreign_device["error"]["code"], "report_target_mismatch");

    let (st, foreign_node) = node_post(
        port,
        &node_b,
        &format!("{job1}/report"),
        json!({ "leaseId": lease1, "deviceId": "emu-a1", "verdict": "FAIL", "code": "repro_reproduced" }),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{foreign_node}");

    let running = find_run(&owner_get(port, "/api/oncall/repro-runs").await, &plan_id);
    assert_eq!(running["activeLease"]["attemptState"], "running");
    assert_eq!(running["activeLease"]["leaseId"], lease1);
    assert_eq!(running["activeLease"]["nodeId"], "node-c44-a");
    assert_eq!(running["activeLease"]["deviceId"], "emu-a1");
    assert!(running["executionResult"].is_null());

    tokio::time::sleep(Duration::from_millis(2000)).await;
    for verdict in ["FAIL", "BLOCKED", "unknown"] {
        let (st, late) = node_post(
            port,
            &node_a,
            &format!("{job1}/report"),
            json!({ "leaseId": lease1, "deviceId": "emu-a1", "verdict": verdict, "code": "repro_reproduced" }),
        )
        .await;
        assert_eq!(st, StatusCode::CONFLICT, "verdict={verdict} {late}");
        assert_eq!(late["error"]["code"], "stale_lease", "verdict={verdict}");
    }
    let expired = find_run(&owner_get(port, "/api/oncall/repro-runs").await, &plan_id);
    assert_eq!(expired["activeLease"]["attemptState"], "unknown");
    assert_eq!(expired["activeLease"]["leaseState"], "expired");
    assert_eq!(expired["executionResult"]["outcome"], "timed_out");
    let qa_after_expiry = owner_get(port, &format!("/api/qa/requests/{request_id}")).await;
    assert_eq!(qa_after_expiry["attempts"][0]["state"], "unknown");
    assert_ne!(qa_after_expiry["attempts"][0]["verdict"], "FAIL");

    let moved_sha = advance_main(&repo);
    assert_ne!(moved_sha, target_sha);
    let (st_l2, l2) = dispatch(
        port,
        &plan_id,
        json!({ "nodeId": "node-c44-b", "projectId": pid }),
    )
    .await;
    assert_eq!(st_l2, StatusCode::OK, "{l2}");
    assert_eq!(l2["lease"]["generation"], 2);
    assert_eq!(l2["lease"]["targetNodeId"], "node-c44-b");
    assert_eq!(
        l2["lease"]["commitSha"], target_sha,
        "reassignment keeps the commit pinned at first dispatch after main moved"
    );

    let (st, a_claim_2) = node_post(port, &node_a, "/api/qa-node/claim", json!({})).await;
    assert_eq!(st, StatusCode::OK);
    assert!(a_claim_2["job"].is_null(), "{a_claim_2}");
    let (st, b_claim_2) = node_post(
        port,
        &node_b,
        "/api/qa-node/claim",
        json!({ "leaseTtlMs": 60_000 }),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{b_claim_2}");
    assert_eq!(b_claim_2["job"]["attempt"], 2);
    let lease2 = b_claim_2["job"]["leaseId"]
        .as_str()
        .expect("lease2")
        .to_string();
    assert_ne!(lease2, lease1);
    let job2 = format!("/api/qa-node/jobs/{request_id}/android/2");
    let (st, b_start_2) = node_post(
        port,
        &node_b,
        &format!("{job2}/started"),
        json!({ "leaseId": lease2, "deviceId": "emu-b1", "leaseTtlMs": 60_000 }),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{b_start_2}");

    let store_path = root.join("data/oncall-repro/runs.json");
    let mut legacy: Value =
        serde_json::from_str(&fs::read_to_string(&store_path).expect("read store"))
            .expect("parse store");
    for run in legacy["runs"].as_array_mut().expect("runs array") {
        if run["planId"] == plan_id {
            run["leaseGeneration"] = json!(9);
            run["activeLease"] = json!({
                "leaseId": "lease-legacy-file-g9",
                "generation": 9,
                "deviceId": "legacy-file-device",
                "executionId": "exec-legacy",
                "claimedAt": "2026-12-01T00:00:00Z",
                "expiresAtMs": 4_102_444_800_000i64,
                "status": "active"
            });
        }
    }
    fs::write(
        &store_path,
        serde_json::to_string(&legacy).expect("encode legacy"),
    )
    .expect("write legacy store");

    task.abort();
    let _ = task.await;
    drop(state1);
    let (restarted_port, _state2, task2) =
        spawn_server_with_root_on(&root, "c44-real-lease", HostMode::Normal, port).await;
    assert_eq!(restarted_port, port);

    let (st_dup_restart, _, dup_restart) = send_request_raw(
        port,
        "POST",
        "/api/oncall/repro-plan",
        Some(TEST_TOKEN),
        Some(&incident),
    )
    .await;
    assert_eq!(st_dup_restart, StatusCode::OK, "{dup_restart}");
    assert_eq!(dup_restart["deduplicated"], true);
    assert_eq!(dup_restart["plan"]["planId"], plan_id);
    assert_eq!(dup_restart["plan"]["leaseGeneration"], 2);
    assert_eq!(dup_restart["plan"]["activeLease"]["leaseId"], lease2);
    assert_ne!(
        dup_restart["plan"]["activeLease"]["deviceId"],
        "legacy-file-device"
    );

    let (st, stale_gen) = node_post(
        port,
        &node_a,
        &format!("{job1}/report"),
        json!({ "leaseId": lease1, "deviceId": "emu-a1", "verdict": "BLOCKED", "code": "infra_error" }),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{stale_gen}");
    assert_eq!(stale_gen["error"]["code"], "stale_lease");
    let (st, old_lease_on_new_gen) = node_post(
        port,
        &node_b,
        &format!("{job2}/report"),
        json!({ "leaseId": lease1, "deviceId": "emu-b1", "verdict": "BLOCKED", "code": "infra_error" }),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{old_lease_on_new_gen}");
    assert_eq!(old_lease_on_new_gen["error"]["code"], "stale_lease");

    upload_file(
        port,
        &node_b,
        &job2,
        "repro-shot.png",
        "image/png",
        C44_EVIDENCE_PNG,
    )
    .await;
    let (st, _, bad_summary) = send_request_raw(
        port,
        "PUT",
        &format!("{job2}/artifacts/summary.json"),
        Some(&node_b),
        Some(&json!([1, 2])),
    )
    .await;
    assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY, "{bad_summary}");
    assert_eq!(bad_summary["error"]["code"], "invalid_summary_json");
    upload_file(
        port,
        &node_b,
        &job2,
        "summary.json",
        "application/json",
        C44_SUMMARY_JSON,
    )
    .await;
    let (st, no_report) = node_post(
        port,
        &node_b,
        &format!("{job2}/report"),
        repro_report(
            &lease2,
            "emu-b1",
            "FAIL",
            "repro_reproduced",
            &target_sha,
            &request_id,
            2,
        ),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{no_report}");
    assert_eq!(no_report["error"]["code"], "evidence_missing");
    upload_file(
        port,
        &node_b,
        &job2,
        "report.md",
        "text/markdown",
        C44_REPORT_MD,
    )
    .await;
    let stored_evidence = root.join(format!(
        "data/qa-artifacts/{request_id}/android/2/report.md"
    ));
    assert_eq!(
        fs::read(&stored_evidence).expect("stored evidence"),
        C44_REPORT_MD
    );
    let mut same_size = C44_REPORT_MD.to_vec();
    same_size[2] = b'X';
    fs::write(&stored_evidence, &same_size).expect("tamper evidence");
    let (st, tampered) = node_post(
        port,
        &node_b,
        &format!("{job2}/report"),
        repro_report(
            &lease2,
            "emu-b1",
            "FAIL",
            "repro_reproduced",
            &target_sha,
            &request_id,
            2,
        ),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{tampered}");
    assert_eq!(tampered["error"]["code"], "evidence_missing");
    fs::write(&stored_evidence, C44_REPORT_MD).expect("restore evidence");
    let (st, ok_report) = node_post(
        port,
        &node_b,
        &format!("{job2}/report"),
        repro_report(
            &lease2,
            "emu-b1",
            "FAIL",
            "repro_reproduced",
            &target_sha,
            &request_id,
            2,
        ),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{ok_report}");
    assert_eq!(ok_report["state"], "reported");
    assert_eq!(ok_report["verdict"], "FAIL");

    let done = find_run(&owner_get(port, "/api/oncall/repro-runs").await, &plan_id);
    assert_eq!(done["leaseGeneration"], 2);
    assert_eq!(done["executionResult"]["generation"], 2);
    assert_eq!(done["executionResult"]["nodeId"], "node-c44-b");
    assert_eq!(done["executionResult"]["deviceId"], "emu-b1");
    assert_eq!(done["executionResult"]["leaseId"], lease2);
    assert_eq!(done["executionResult"]["outcome"], "reproduced");
    assert_eq!(done["executionResult"]["notAfRunDone"], true);
    assert_eq!(done["activeLease"]["leaseState"], "completed");

    for force_reassign in [false, true] {
        let (st_reclaim, reclaim) = dispatch(
            port,
            &plan_id,
            json!({ "nodeId": "node-c44-a", "projectId": pid, "forceReassign": force_reassign }),
        )
        .await;
        assert_eq!(
            st_reclaim,
            StatusCode::CONFLICT,
            "forceReassign={force_reassign} {reclaim}"
        );
        assert_eq!(reclaim["error"]["code"], "repro_already_completed");
    }

    let (st, overwrite) = node_post(
        port,
        &node_b,
        &format!("{job2}/report"),
        repro_report(
            &lease2,
            "emu-b1",
            "BLOCKED",
            "repro_not_reproduced",
            &target_sha,
            &request_id,
            2,
        ),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{overwrite}");
    assert_eq!(overwrite["error"]["code"], "result_conflict");

    let art_dir = root.join(format!("data/oncall-repro/artifacts/{plan_id}/nested"));
    fs::create_dir_all(&art_dir).expect("mkdir artifacts");
    fs::write(art_dir.join("trace.log"), "temp trace").expect("write trace");
    fs::write(art_dir.join("shot.png"), "png").expect("write shot");

    let (st_clean, _, clean_res) = send_request_raw(
        port,
        "POST",
        &format!("/api/oncall/repro-runs/{plan_id}/cleanup"),
        Some(TEST_TOKEN),
        Some(&json!({ "reason": "Post-repro sandbox cleanup" })),
    )
    .await;
    assert_eq!(st_clean, StatusCode::OK, "{clean_res}");
    assert_eq!(clean_res["cleanupReceipt"]["artifactsRemoved"], 2);
    assert_eq!(clean_res["cleanupReceipt"]["generation"], 2);
    assert_eq!(clean_res["cleanupReceipt"]["qaRequestId"], request_id);
    assert_eq!(clean_res["cleanupReceipt"]["deviceId"], "emu-b1");
    assert_eq!(clean_res["cleanupReceipt"]["leaseState"], "completed");
    assert!(
        !root
            .join(format!("data/oncall-repro/artifacts/{plan_id}"))
            .exists()
    );
    let rewritten = fs::read_to_string(&store_path).expect("read rewritten store");
    assert!(!rewritten.contains("legacy-file-device"));
    assert!(!rewritten.contains("activeLease"));
    assert_eq!(
        owner_get(port, &format!("/api/qa/requests/{request_id}")).await["state"],
        "closed"
    );

    let (st_clean2, _, clean_res2) = send_request_raw(
        port,
        "POST",
        &format!("/api/oncall/repro-runs/{plan_id}/cleanup"),
        Some(TEST_TOKEN),
        Some(&json!({})),
    )
    .await;
    assert_eq!(st_clean2, StatusCode::OK, "{clean_res2}");
    assert_eq!(clean_res2["cleanupReceipt"]["artifactsRemoved"], 2);

    let (st_post_clean, post_clean) = dispatch(
        port,
        &plan_id,
        json!({ "nodeId": "node-c44-a", "projectId": pid }),
    )
    .await;
    assert_eq!(st_post_clean, StatusCode::CONFLICT, "{post_clean}");
    assert_eq!(post_clean["error"]["code"], "plan_already_cleaned");

    let release_plan = create_and_approve_plan(
        port,
        json!({
            "title": "C44 cleanup releases lease",
            "incidentSummary": "502 on Android settings",
            "surface": "android",
            "dedupeKey": "inc-c44-release"
        }),
    )
    .await;
    let (st, queued) = dispatch(
        port,
        &release_plan,
        json!({ "nodeId": "node-c44-a", "projectId": pid }),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{queued}");
    let release_req = format!("oncall-{release_plan}");
    let (st, a_claim_3) = node_post(
        port,
        &node_a,
        "/api/qa-node/claim",
        json!({ "leaseTtlMs": 60_000 }),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{a_claim_3}");
    assert_eq!(a_claim_3["job"]["requestId"], release_req);
    let lease3 = a_claim_3["job"]["leaseId"]
        .as_str()
        .expect("lease3")
        .to_string();

    let (st_force, forced) = dispatch(
        port,
        &release_plan,
        json!({ "nodeId": "node-c44-a", "projectId": pid, "forceReassign": true }),
    )
    .await;
    assert_eq!(st_force, StatusCode::OK, "{forced}");
    assert_eq!(forced["lease"]["generation"], 2);
    let (st, revoked_start) = node_post(
        port,
        &node_a,
        &format!("/api/qa-node/jobs/{release_req}/android/1/started"),
        json!({ "leaseId": lease3, "deviceId": "emu-a1" }),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{revoked_start}");

    let (st, a_claim_4) = node_post(
        port,
        &node_a,
        "/api/qa-node/claim",
        json!({ "leaseTtlMs": 60_000 }),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{a_claim_4}");
    assert_eq!(a_claim_4["job"]["attempt"], 2);
    let lease4 = a_claim_4["job"]["leaseId"]
        .as_str()
        .expect("lease4")
        .to_string();

    let (st_rel, _, released) = send_request_raw(
        port,
        "POST",
        &format!("/api/oncall/repro-runs/{release_plan}/cleanup"),
        Some(TEST_TOKEN),
        Some(&json!({ "reason": "abandon before start" })),
    )
    .await;
    assert_eq!(st_rel, StatusCode::OK, "{released}");
    assert_eq!(released["cleanupReceipt"]["generation"], 2);
    assert_eq!(released["cleanupReceipt"]["leaseState"], "released");
    let release_qa = owner_get(port, &format!("/api/qa/requests/{release_req}")).await;
    assert_eq!(release_qa["state"], "closed");
    let attempts = release_qa["attempts"].as_array().expect("attempts");
    assert!(
        attempts.iter().all(|a| a["state"] == "cancelled"),
        "{release_qa}"
    );
    let (st, after_release_start) = node_post(
        port,
        &node_a,
        &format!("/api/qa-node/jobs/{release_req}/android/2/started"),
        json!({ "leaseId": lease4, "deviceId": "emu-a1" }),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{after_release_start}");
    let (st, a_claim_5) = node_post(port, &node_a, "/api/qa-node/claim", json!({})).await;
    assert_eq!(st, StatusCode::OK);
    assert!(a_claim_5["job"].is_null(), "{a_claim_5}");

    let final_list = owner_get(port, "/api/oncall/repro-runs").await;
    let final_run = find_run(&final_list, &plan_id);
    assert_eq!(final_run["leaseGeneration"], 2);
    assert_eq!(final_run["activeLease"]["requestState"], "closed");
    assert_eq!(final_run["executionResult"]["outcome"], "reproduced");

    task2.abort();
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn c44_oncall_repro_queue_pressure_100_plus_1_protects_active_leases_evicts_cleaned_and_enforces_full()
 {
    let (root, port, _state, task) = spawn_server("c44-queue-100", HostMode::Normal).await;
    let repo = root.join("target-repo");
    let target_sha = init_git_repo(&repo);
    let pid = register_project(port, &repo).await;
    let node = pair_qa_node(port, "node-c44-q", &pid, &["emu-q1"]).await;

    let mut plan_ids = Vec::with_capacity(100);
    for idx in 0..100usize {
        let mut payload = json!({
            "title": format!("Queue pressure incident {idx}"),
            "incidentSummary": format!("HTTP 503 burst #{idx}"),
            "dedupeKey": format!("q100-key-{idx}")
        });
        if idx == 0 {
            payload["surface"] = json!("android");
        }
        let (st, _, created) = send_request_raw(
            port,
            "POST",
            "/api/oncall/repro-plan",
            Some(TEST_TOKEN),
            Some(&payload),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED, "idx={idx} body={created}");
        plan_ids.push(
            created["plan"]["planId"]
                .as_str()
                .expect("planId")
                .to_string(),
        );
    }

    let active_plan_id = plan_ids[0].clone();
    let rejected_plan_id = plan_ids[1].clone();
    let cleaned_pending_id = plan_ids[2].clone();

    let (st_app, _, _) = send_request_raw(
        port,
        "POST",
        &format!("/api/oncall/repro-runs/{active_plan_id}/decision"),
        Some(TEST_TOKEN),
        Some(&json!({ "decision": "approve" })),
    )
    .await;
    assert_eq!(st_app, StatusCode::OK);

    let (st_lease, leased) = dispatch(
        port,
        &active_plan_id,
        json!({ "nodeId": "node-c44-q", "projectId": pid }),
    )
    .await;
    assert_eq!(st_lease, StatusCode::OK, "{leased}");
    let request_id = leased["lease"]["requestId"]
        .as_str()
        .expect("requestId")
        .to_string();
    let (st, claimed) = node_post(
        port,
        &node,
        "/api/qa-node/claim",
        json!({ "leaseTtlMs": 60_000 }),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{claimed}");
    let lease_id = claimed["job"]["leaseId"]
        .as_str()
        .expect("leaseId")
        .to_string();
    let job = format!("/api/qa-node/jobs/{request_id}/android/1");
    let (st, started) = node_post(
        port,
        &node,
        &format!("{job}/started"),
        json!({ "leaseId": lease_id, "deviceId": "emu-q1", "leaseTtlMs": 60_000 }),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{started}");
    let active_art_dir = root.join(format!("data/oncall-repro/artifacts/{active_plan_id}"));
    fs::create_dir_all(&active_art_dir).expect("mkdir active art");
    fs::write(active_art_dir.join("live.log"), "active-run").expect("write active art");

    let (st_rej, _, _) = send_request_raw(
        port,
        "POST",
        &format!("/api/oncall/repro-runs/{rejected_plan_id}/decision"),
        Some(TEST_TOKEN),
        Some(&json!({ "decision": "reject" })),
    )
    .await;
    assert_eq!(st_rej, StatusCode::OK);

    let (st_101, _, body_101) = send_request_raw(
        port,
        "POST",
        "/api/oncall/repro-plan",
        Some(TEST_TOKEN),
        Some(&json!({
            "title": "Queue pressure incident 101",
            "incidentSummary": "HTTP 503 burst #101",
            "dedupeKey": "q100-key-101"
        })),
    )
    .await;
    assert_eq!(st_101, StatusCode::CREATED, "{body_101}");
    assert!(
        active_art_dir.join("live.log").is_file(),
        "artifacts of a plan with a running QA lease must survive the 101st plan"
    );

    let (st_full, _, body_full) = send_request_raw(
        port,
        "POST",
        "/api/oncall/repro-plan",
        Some(TEST_TOKEN),
        Some(&json!({
            "title": "Queue pressure incident 102 blocked",
            "incidentSummary": "HTTP 503 burst #102",
            "dedupeKey": "q100-key-102"
        })),
    )
    .await;
    assert_eq!(st_full, StatusCode::CONFLICT, "{body_full}");
    assert_eq!(body_full["error"]["code"], "repro_queue_full");
    assert!(
        active_art_dir.join("live.log").is_file(),
        "repro_queue_full must cause zero artifact deletion"
    );

    upload_repro_evidence(port, &node, &job).await;
    let (st_res, res_body) = node_post(
        port,
        &node,
        &format!("{job}/report"),
        repro_report(
            &lease_id,
            "emu-q1",
            "FAIL",
            "repro_reproduced",
            &target_sha,
            &request_id,
            1,
        ),
    )
    .await;
    assert_eq!(st_res, StatusCode::OK, "{res_body}");
    let after_report = find_run(
        &owner_get(port, "/api/oncall/repro-runs").await,
        &active_plan_id,
    );
    assert_eq!(after_report["executionResult"]["outcome"], "reproduced");

    let (st_clean_pending, _, clean_pending) = send_request_raw(
        port,
        "POST",
        &format!("/api/oncall/repro-runs/{cleaned_pending_id}/cleanup"),
        Some(TEST_TOKEN),
        Some(&json!({ "reason": "stale pending plan cleaned" })),
    )
    .await;
    assert_eq!(st_clean_pending, StatusCode::OK, "{clean_pending}");

    let (st_103, _, body_103) = send_request_raw(
        port,
        "POST",
        "/api/oncall/repro-plan",
        Some(TEST_TOKEN),
        Some(&json!({
            "title": "Queue pressure incident 103 evicts cleaned pending",
            "incidentSummary": "HTTP 503 burst #103",
            "dedupeKey": "q100-key-103"
        })),
    )
    .await;
    assert_eq!(st_103, StatusCode::CREATED, "{body_103}");

    let listed = owner_get(port, "/api/oncall/repro-runs").await;
    assert_eq!(listed["total"], 100);
    let runs = listed["runs"].as_array().expect("runs array");
    assert!(
        !runs.iter().any(|r| r["planId"] == cleaned_pending_id),
        "cleaned pending plan should be evicted before completed plans"
    );
    assert!(
        runs.iter().any(|r| r["planId"] == active_plan_id),
        "active/completed plan must remain intact"
    );

    task.abort();
    let _ = fs::remove_dir_all(&root);
}
