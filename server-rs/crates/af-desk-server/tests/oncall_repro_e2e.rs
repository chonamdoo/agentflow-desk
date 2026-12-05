#![forbid(unsafe_code)]

use std::fs;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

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
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../app/apps/server/drizzle")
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

async fn spawn_server(
    label: &str,
    host_mode: HostMode,
) -> (PathBuf, u16, Arc<ServerState>, tokio::task::JoinHandle<()>) {
    let root = temp_dir(label);
    let data_dir = root.join("data");
    let lock_dir = root.join("lock");
    let repo_dir = root.join("repo");
    fs::create_dir_all(&data_dir).expect("mkdir data");
    fs::create_dir_all(&lock_dir).expect("mkdir lock");
    fs::create_dir_all(repo_dir.join(".git")).expect("mkdir git");

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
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

    let (st_post, _, post_body) = send_request_raw(
        port,
        "POST",
        "/api/bots/hill-climb-runs",
        Some(TEST_TOKEN),
        Some(&json!({})),
    )
    .await;
    assert_eq!(st_post, StatusCode::METHOD_NOT_ALLOWED);
    assert_eq!(post_body["error"]["code"], "method_not_allowed");

    task.abort();
    let _ = fs::remove_dir_all(&root);
}
