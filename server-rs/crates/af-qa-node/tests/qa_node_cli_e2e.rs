#![forbid(unsafe_code)]

use std::collections::VecDeque;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command as StdCommand, Stdio};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use af_qa_node::client::{ClaimedJob, ClientError, QaNodeClient};
use af_qa_node::config::{NodeConfig, load_config, save_config_atomic};
use af_qa_node::executor::{
    AppQaCliExecutor, ExecutionHandle, ExecutionOutput, ProducedArtifact, QaExecutor, QaJobContext,
    QaVerdict, is_process_group_alive, map_closed_world_verdict, parse_app_qa_summary_v2,
};
use af_qa_node::journal::{JobJournal, JournalEntry, JournalState};
use af_qa_node::probe::{
    DeviceProbeResult, FakeDeviceProbe, HygieneFinding, HygieneReport, ProbedDevice,
    is_ssh_private_key_filename, parse_adb_devices_output, parse_simctl_booted_json,
};
use af_qa_node::runner::{
    ArtifactUploadFailure, QaNodeRunner, RunOnceOutcome, RunOptions, RunnerError, run_status,
};
use bytes::Bytes;
use http::{Request, Response, StatusCode};
use http_body_util::{BodyExt, Full};
use hyper::body::Incoming;
use hyper::server::conn::http1;
use hyper::service::service_fn;
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::TcpListener;

#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;
#[cfg(unix)]
use std::os::unix::process::CommandExt;

const VALID_PNG: &[u8] = b"\x89PNG\r\n\x1a\n\x00\x00\x00\rIHDR\x00\x00\x00\x01test";
static TEMP_SEQ: AtomicU64 = AtomicU64::new(1);

fn temp_dir(label: &str) -> PathBuf {
    let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!(
        "af-qa-node-test-{label}-{}-{seq}-{nanos}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

#[derive(Debug, Clone)]
struct RecordedRequest {
    method: String,
    path: String,
    authorization: Option<String>,
    content_type: Option<String>,
    body: Vec<u8>,
}

impl RecordedRequest {
    fn json(&self) -> Value {
        serde_json::from_slice(&self.body).unwrap_or(Value::Null)
    }
}

#[derive(Debug, Clone)]
enum ArtifactMode {
    Ok,
    StorageFull507,
    Conflict409,
    WrongDigest,
}

struct MockDeskState {
    requests: Vec<RecordedRequest>,
    expected_pair_code: String,
    issued_token: String,
    issued_session_id: String,
    pair_fail_status: Option<StatusCode>,
    claimed_jobs: VecDeque<ClaimedJob>,
    cancel_on_heartbeat: bool,
    artifact_mode: ArtifactMode,
    observed_pgid_alive_on_report: Option<(u32, bool)>,
    watch_pgid_on_report: Option<u32>,
}

impl MockDeskState {
    fn new(token: &str) -> Self {
        Self {
            requests: Vec::new(),
            expected_pair_code: "afp_secret_pair_code_12345".to_string(),
            issued_token: token.to_string(),
            issued_session_id: "sess-qa-01".to_string(),
            pair_fail_status: None,
            claimed_jobs: VecDeque::new(),
            cancel_on_heartbeat: false,
            artifact_mode: ArtifactMode::Ok,
            observed_pgid_alive_on_report: None,
            watch_pgid_on_report: None,
        }
    }
}

async fn spawn_mock_desk(
    state: Arc<Mutex<MockDeskState>>,
) -> (String, tokio::task::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let port = listener.local_addr().expect("local addr").port();
    let base_url = format!("http://127.0.0.1:{port}");
    let handle = tokio::spawn(async move {
        loop {
            let Ok((stream, _)) = listener.accept().await else {
                break;
            };
            let st = Arc::clone(&state);
            tokio::spawn(async move {
                let io = TokioIo::new(stream);
                let svc = service_fn(move |req: Request<Incoming>| {
                    let st_inner = Arc::clone(&st);
                    async move { handle_mock_request(req, st_inner).await }
                });
                let _ = http1::Builder::new().serve_connection(io, svc).await;
            });
        }
    });
    (base_url, handle)
}

async fn handle_mock_request(
    req: Request<Incoming>,
    state: Arc<Mutex<MockDeskState>>,
) -> Result<Response<Full<Bytes>>, hyper::Error> {
    let method = req.method().as_str().to_string();
    let path = req.uri().path().to_string();
    let authorization = req
        .headers()
        .get("authorization")
        .and_then(|v| v.to_str().ok())
        .map(ToString::to_string);
    let content_type = req
        .headers()
        .get("content-type")
        .and_then(|v| v.to_str().ok())
        .map(ToString::to_string);
    let body = req.into_body().collect().await?.to_bytes().to_vec();

    let recorded = RecordedRequest {
        method: method.clone(),
        path: path.clone(),
        authorization: authorization.clone(),
        content_type,
        body: body.clone(),
    };

    let (status, payload) = {
        let mut st = state.lock().expect("lock mock state");
        st.requests.push(recorded);

        if method == "GET" && path == "/api/health" {
            (
                StatusCode::OK,
                json!({
                    "status": "ok",
                    "ok": true,
                    "version": "0.8.0-mock",
                    "instanceId": "inst-mock-1",
                    "hostMode": "normal"
                }),
            )
        } else if method == "POST" && path == "/api/auth/pair/exchange" {
            let parsed: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
            let supplied_code = parsed["code"].as_str().unwrap_or_default();
            if let Some(fail_st) = st.pair_fail_status {
                (
                    fail_st,
                    json!({
                        "error": {
                            "code": "invalid_pair_code",
                            "message": format!("rejected pair code {supplied_code}")
                        }
                    }),
                )
            } else if supplied_code != st.expected_pair_code {
                (
                    StatusCode::UNAUTHORIZED,
                    json!({
                        "error": {
                            "code": "invalid_pair_code",
                            "message": "Invalid pair code"
                        }
                    }),
                )
            } else if parsed["scope"].as_str() != Some("qa:node") {
                (
                    StatusCode::FORBIDDEN,
                    json!({
                        "error": {
                            "code": "forbidden",
                            "message": "Expected qa:node scope"
                        }
                    }),
                )
            } else {
                (
                    StatusCode::OK,
                    json!({
                        "scope": "qa:node",
                        "sessionId": st.issued_session_id,
                        "sessionToken": st.issued_token,
                        "nodeId": parsed["nodeId"].as_str().unwrap_or("mac-node"),
                        "platforms": ["android", "ios"],
                        "projectIds": ["proj-1"]
                    }),
                )
            }
        } else if method == "POST" && path == "/api/qa-node/register" {
            let parsed: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
            (
                StatusCode::OK,
                json!({
                    "ok": true,
                    "nodeId": parsed["nodeId"],
                    "sessionId": st.issued_session_id,
                    "state": "active",
                    "online": true
                }),
            )
        } else if method == "POST" && path == "/api/qa-node/claim" {
            if let Some(job) = st.claimed_jobs.pop_front() {
                (StatusCode::OK, json!({ "job": job }))
            } else {
                (StatusCode::OK, json!({ "job": Value::Null }))
            }
        } else if method == "POST" && path.ends_with("/started") {
            (
                StatusCode::OK,
                json!({
                    "ok": true,
                    "state": "running",
                    "cancelRequested": false,
                    "leaseExpiresInMs": 60000
                }),
            )
        } else if method == "POST" && path.ends_with("/heartbeat") {
            (
                StatusCode::OK,
                json!({
                    "ok": true,
                    "state": "running",
                    "cancelRequested": st.cancel_on_heartbeat,
                    "leaseExpiresInMs": 60000
                }),
            )
        } else if method == "POST" && path.ends_with("/cancel-ack") {
            (StatusCode::OK, json!({ "ok": true, "state": "cancelled" }))
        } else if method == "POST" && path.ends_with("/release") {
            (StatusCode::OK, json!({ "ok": true, "state": "queued" }))
        } else if method == "PUT" && path.contains("/artifacts/") {
            let rel = path.rsplit('/').next().unwrap_or("artifact");
            match st.artifact_mode {
                ArtifactMode::Ok => (
                    StatusCode::OK,
                    json!({
                        "artifactId": rel,
                        "relativePath": format!("req/android/1/{rel}"),
                        "sha256": af_redact::sha256_hex(&body),
                        "bytes": body.len() as i64,
                        "idempotent": false
                    }),
                ),
                ArtifactMode::StorageFull507 => (
                    StatusCode::INSUFFICIENT_STORAGE,
                    json!({
                        "error": {
                            "code": "insufficient_disk_space",
                            "message": "Server free disk space below 2 GiB floor"
                        }
                    }),
                ),
                ArtifactMode::Conflict409 => (
                    StatusCode::CONFLICT,
                    json!({
                        "error": {
                            "code": "artifact_conflict",
                            "message": "Artifact already exists with different digest"
                        }
                    }),
                ),
                ArtifactMode::WrongDigest => (
                    StatusCode::OK,
                    json!({
                        "artifactId": rel,
                        "relativePath": format!("req/android/1/{rel}"),
                        "sha256": "0".repeat(64),
                        "bytes": body.len() as i64,
                        "idempotent": false
                    }),
                ),
            }
        } else if method == "POST" && path.ends_with("/report") {
            if let Some(pgid) = st.watch_pgid_on_report {
                st.observed_pgid_alive_on_report = Some((pgid, is_process_group_alive(pgid)));
            }
            let parsed: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
            (
                StatusCode::OK,
                json!({
                    "ok": true,
                    "verdict": parsed["verdict"],
                    "state": "reported"
                }),
            )
        } else {
            (
                StatusCode::NOT_FOUND,
                json!({ "error": { "code": "not_found", "message": "not found" } }),
            )
        }
    };

    let resp_bytes = serde_json::to_vec(&payload).expect("serialize mock response");
    Ok(Response::builder()
        .status(status)
        .header("content-type", "application/json")
        .body(Full::new(Bytes::from(resp_bytes)))
        .expect("build response"))
}

fn make_config(url: &str, token: &str) -> NodeConfig {
    NodeConfig {
        url: url.to_string(),
        node_id: "mac-qa-01".to_string(),
        session_id: "sess-qa-01".to_string(),
        bearer_token: token.to_string(),
        device_name: "Mac QA Node".to_string(),
        platforms: vec!["android".to_string(), "ios".to_string()],
        project_ids: vec!["proj-1".to_string()],
        paired_at: "2026-12-03T00:00:00.000Z".to_string(),
    }
}

fn make_claimed_job(req_id: &str, lease_id: &str) -> ClaimedJob {
    ClaimedJob {
        request_id: req_id.to_string(),
        platform: "android".to_string(),
        attempt: 1,
        lease_id: lease_id.to_string(),
        node_id: Some("mac-qa-01".to_string()),
        project_id: "proj-1".to_string(),
        af_run: "run-1".to_string(),
        commit_sha: "abc123456789".to_string(),
        suite_id: "smoke".to_string(),
        suite_version: "v1".to_string(),
        lease_expires_in_ms: Some(60_000),
        expected_artifact_sha256: None,
        required_test_ids: vec!["smoke.login".to_string()],
    }
}

fn make_android_probe() -> FakeDeviceProbe {
    FakeDeviceProbe::with_devices(DeviceProbeResult {
        android: vec![ProbedDevice {
            platform: "android".to_string(),
            id: "emulator-5554".to_string(),
            name: "Pixel_8".to_string(),
            state: "device".to_string(),
            os_version: Some("14".to_string()),
        }],
        ios: vec![ProbedDevice {
            platform: "ios".to_string(),
            id: "SIM-UDID-1".to_string(),
            name: "iPhone 16".to_string(),
            state: "booted".to_string(),
            os_version: Some("18.1".to_string()),
        }],
        warnings: Vec::new(),
    })
}

fn write_executable_script(path: &Path, body: &str) {
    fs::write(path, body).expect("write script");
    #[cfg(unix)]
    {
        fs::set_permissions(path, fs::Permissions::from_mode(0o755)).expect("chmod +x");
    }
}

struct CountingExecutor {
    calls: Arc<AtomicUsize>,
    output: ExecutionOutput,
}

impl QaExecutor for CountingExecutor {
    fn start(&self, _job: QaJobContext) -> ExecutionHandle {
        self.calls.fetch_add(1, Ordering::SeqCst);
        let out = self.output.clone();
        ExecutionHandle::new(None, || Box::pin(async {}), Box::pin(async move { out }))
    }
}

#[tokio::test]
async fn pair_saves_0o600_config_and_never_leaks_token_or_code() {
    let root = temp_dir("pair");
    let config_path = root.join("nested").join("config.json");
    let secret_token = "cds_top_secret_qa_node_token_never_print_778899";
    let state = Arc::new(Mutex::new(MockDeskState::new(secret_token)));
    let (base_url, srv) = spawn_mock_desk(Arc::clone(&state)).await;

    let bin = env!("CARGO_BIN_EXE_qa-node");
    let out = tokio::process::Command::new(bin)
        .args([
            "pair",
            "--url",
            &base_url,
            "--code",
            "afp_secret_pair_code_12345",
            "--node-id",
            "mac-qa-01",
            "--config",
            config_path.to_str().expect("path str"),
            "--json",
        ])
        .output()
        .await
        .expect("run qa-node pair");

    assert!(
        out.status.success(),
        "pair should succeed: stdout={} stderr={}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(!stdout.contains(secret_token), "stdout leaked bearer token");
    assert!(!stderr.contains(secret_token), "stderr leaked bearer token");
    assert!(
        !stdout.contains("afp_secret_pair_code_12345"),
        "stdout leaked pair code"
    );
    assert!(
        !stderr.contains("afp_secret_pair_code_12345"),
        "stderr leaked pair code"
    );

    let parsed: Value = serde_json::from_str(&stdout).expect("json pair output");
    assert_eq!(parsed["ok"], true);
    assert_eq!(parsed["config"]["nodeId"], "mac-qa-01");
    assert_eq!(parsed["config"]["tokenConfigured"], true);
    assert!(parsed["config"].get("bearerToken").is_none());

    #[cfg(unix)]
    {
        let meta = fs::metadata(&config_path).expect("config metadata");
        let mode = meta.permissions().mode() & 0o777;
        assert_eq!(mode, 0o600, "config file must have 0o600 permissions");
    }

    let loaded = load_config(&config_path).expect("load saved config");
    assert_eq!(loaded.bearer_token, secret_token);
    assert_eq!(loaded.node_id, "mac-qa-01");
    assert_eq!(loaded.session_id, "sess-qa-01");
    let debug_str = format!("{loaded:?}");
    assert!(
        !debug_str.contains(secret_token),
        "Debug formatting leaked bearer token"
    );

    {
        let mut st = state.lock().expect("lock");
        st.pair_fail_status = Some(StatusCode::UNAUTHORIZED);
    }
    let err_out = tokio::process::Command::new(bin)
        .args([
            "pair",
            "--url",
            &base_url,
            "--code",
            "afp_secret_pair_code_12345",
            "--node-id",
            "mac-qa-01",
            "--config",
            root.join("fail-config.json").to_str().expect("path"),
        ])
        .output()
        .await
        .expect("run failing pair");
    assert_eq!(err_out.status.code(), Some(4));
    let err_stderr = String::from_utf8_lossy(&err_out.stderr);
    assert!(
        !err_stderr.contains("afp_secret_pair_code_12345"),
        "stderr leaked pair code on error: {err_stderr}"
    );

    srv.abort();
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn status_json_reports_node_status_with_zero_token_leakage() {
    let root = temp_dir("status");
    let config_path = root.join("config.json");
    let secret_token = "cds_status_secret_token_do_not_leak_445566";
    let state = Arc::new(Mutex::new(MockDeskState::new(secret_token)));
    let (base_url, srv) = spawn_mock_desk(Arc::clone(&state)).await;

    let cfg = make_config(&base_url, secret_token);
    save_config_atomic(&config_path, &cfg).expect("save config");

    let probe = make_android_probe();
    let report = run_status(&config_path, &probe).await.expect("run status");
    assert!(report.configured);
    assert_eq!(report.devices.android.len(), 1);
    assert_eq!(report.devices.ios.len(), 1);
    assert!(report.hygiene.clean);
    let health = report.desk_health.as_ref().expect("desk health");
    assert!(health.reachable);
    assert_eq!(
        health.health.as_ref().and_then(|h| h.host_mode.as_deref()),
        Some("normal")
    );
    let report_json = serde_json::to_string(&report).expect("serialize status");
    assert!(
        !report_json.contains(secret_token),
        "status JSON leaked bearer token"
    );

    let bin = env!("CARGO_BIN_EXE_qa-node");
    let cli_out = tokio::process::Command::new(bin)
        .args([
            "status",
            "--config",
            config_path.to_str().expect("path"),
            "--json",
        ])
        .output()
        .await
        .expect("run qa-node status");
    assert!(cli_out.status.success());
    let stdout = String::from_utf8_lossy(&cli_out.stdout);
    let stderr = String::from_utf8_lossy(&cli_out.stderr);
    assert!(!stdout.contains(secret_token), "cli stdout leaked token");
    assert!(!stderr.contains(secret_token), "cli stderr leaked token");
    let parsed: Value = serde_json::from_str(&stdout).expect("parse cli status json");
    assert_eq!(parsed["configured"], true);
    assert_eq!(parsed["config"]["nodeId"], "mac-qa-01");
    assert_eq!(parsed["config"]["tokenConfigured"], true);
    assert!(parsed["config"].get("bearerToken").is_none());
    assert_eq!(parsed["deskHealth"]["reachable"], true);

    srv.abort();
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn run_once_happy_path_sends_lease_id_and_verifies_artifacts_sha256() {
    let root = temp_dir("happy");
    let secret_token = "cds_happy_path_token_112233";
    let state = Arc::new(Mutex::new(MockDeskState::new(secret_token)));
    state
        .lock()
        .expect("lock")
        .claimed_jobs
        .push_back(make_claimed_job("req-happy-1", "lease-happy-99"));
    let (base_url, srv) = spawn_mock_desk(Arc::clone(&state)).await;

    let fake_app_qa = root.join("fake-app-qa.sh");
    let args_log = root.join("captured-args.txt");
    let png_path = root.join("png-source.bin");
    fs::write(&png_path, VALID_PNG).expect("write png fixture");

    let script = format!(
        "#!/bin/sh\nset -eu\nprintf '%s\\n' \"$@\" > \"{}\"\nresult_json=\"\"\nwhile [ $# -gt 0 ]; do\n  if [ \"$1\" = \"--result-json\" ]; then\n    result_json=\"$2\"\n    shift 2\n  else\n    shift\n  fi\ndone\nsleep 0.14\nresult_dir=$(dirname \"$result_json\")\ncp \"{}\" \"$result_dir/shot-1.png\"\ncat <<'EOF' > \"$result_json\"\n{{\n  \"$schema\": \"app-qa/summary/v2\",\n  \"runId\": \"dq-req-happy-1-android-1\",\n  \"qaStatus\": \"PASS\",\n  \"builtCommitSha\": \"abc123456789\",\n  \"checkoutSha\": \"abc123456789\",\n  \"artifactSha256\": \"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa\",\n  \"installedSha256\": \"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa\",\n  \"tests\": [{{\"id\": \"smoke.login\", \"qaStatus\": \"PASS\", \"durationMs\": 42}}],\n  \"artifacts\": [{{\"relPath\": \"shot-1.png\", \"path\": \"shot-1.png\", \"contentType\": \"image/png\"}}]\n}}\nEOF\n",
        args_log.display(),
        png_path.display()
    );
    write_executable_script(&fake_app_qa, &script);

    let cfg = make_config(&base_url, secret_token);
    let mut opts = RunOptions::from_config_path(&root.join("config.json"));
    opts.once = true;
    opts.heartbeat_interval = Duration::from_millis(50);

    let runner = QaNodeRunner::new(
        cfg,
        Arc::new(make_android_probe()),
        Arc::new(AppQaCliExecutor::new(&fake_app_qa)),
        opts,
    )
    .expect("create runner");

    let outcome = runner.run_once().await.expect("run_once");
    assert_eq!(
        outcome,
        RunOnceOutcome::Reported {
            request_id: "req-happy-1".to_string(),
            platform: "android".to_string(),
            attempt: 1,
            lease_id: "lease-happy-99".to_string(),
            verdict: "PASS".to_string(),
            artifacts_uploaded: 2,
        }
    );

    let captured_args = fs::read_to_string(&args_log).expect("read captured args");
    assert!(captured_args.contains("--platform\nandroid\n"));
    assert!(captured_args.contains("--device\nandroid:emulator-5554\n"));
    assert!(captured_args.contains("--run-id\ndq-req-happy-1-android-1\n"));
    assert!(captured_args.contains("--result-json\n"));

    let st = state.lock().expect("lock");
    let expected_auth = format!("Bearer {secret_token}");
    let paths: Vec<(&str, &str)> = st
        .requests
        .iter()
        .map(|r| (r.method.as_str(), r.path.as_str()))
        .collect();
    assert_eq!(paths[0], ("POST", "/api/qa-node/register"));
    assert_eq!(paths[1], ("POST", "/api/qa-node/claim"));
    assert_eq!(
        paths[2],
        ("POST", "/api/qa-node/jobs/req-happy-1/android/1/started")
    );

    let hb_count = st
        .requests
        .iter()
        .filter(|r| r.path == "/api/qa-node/jobs/req-happy-1/android/1/heartbeat")
        .count();
    assert!(hb_count >= 1, "expected at least one heartbeat during run");

    let mut summary_put_ok = false;
    let mut png_put_ok = false;
    let mut report_ok = false;

    for req in &st.requests {
        assert_eq!(req.authorization.as_deref(), Some(expected_auth.as_str()));
        if req.path.ends_with("/started")
            || req.path.ends_with("/heartbeat")
            || req.path.ends_with("/report")
        {
            assert_eq!(
                req.json()["leaseId"].as_str(),
                Some("lease-happy-99"),
                "every lease mutation must include leaseId: {} {}",
                req.method,
                req.path
            );
        }
        if req.method == "PUT"
            && req.path == "/api/qa-node/jobs/req-happy-1/android/1/artifacts/summary.json"
        {
            summary_put_ok = true;
            assert_eq!(req.content_type.as_deref(), Some("application/json"));
        }
        if req.method == "PUT"
            && req.path == "/api/qa-node/jobs/req-happy-1/android/1/artifacts/shot-1.png"
        {
            png_put_ok = true;
            assert_eq!(req.content_type.as_deref(), Some("image/png"));
            assert_eq!(req.body, VALID_PNG);
        }
        if req.path == "/api/qa-node/jobs/req-happy-1/android/1/report" {
            report_ok = true;
            let body = req.json();
            assert_eq!(body["verdict"], "PASS");
            assert_eq!(body["appQaRunId"], "dq-req-happy-1-android-1");
            assert_eq!(body["tests"][0]["id"], "smoke.login");
            assert_eq!(body["tests"][0]["status"], "PASS");
        }
    }
    assert!(summary_put_ok, "summary.json artifact must be uploaded");
    assert!(png_put_ok, "shot-1.png artifact must be uploaded");
    assert!(report_ok, "report must be posted");

    srv.abort();
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn server_cancel_during_heartbeat_kills_child_process_group_and_sends_cancel_ack() {
    let root = temp_dir("cancel");
    let secret_token = "cds_cancel_token_998877";
    let state = Arc::new(Mutex::new(MockDeskState::new(secret_token)));
    {
        let mut st = state.lock().expect("lock");
        st.claimed_jobs
            .push_back(make_claimed_job("req-cancel-1", "lease-cancel-77"));
        st.cancel_on_heartbeat = true;
    }
    let (base_url, srv) = spawn_mock_desk(Arc::clone(&state)).await;

    let pid_file = root.join("child.pid");
    let slow_script = root.join("slow-app-qa.sh");
    let script = format!(
        "#!/bin/sh\necho $$ > \"{}\"\nsleep 30 &\nwait\n",
        pid_file.display()
    );
    write_executable_script(&slow_script, &script);

    let cfg = make_config(&base_url, secret_token);
    let mut opts = RunOptions::from_config_path(&root.join("config.json"));
    opts.once = true;
    opts.heartbeat_interval = Duration::from_millis(75);

    let runner = QaNodeRunner::new(
        cfg,
        Arc::new(make_android_probe()),
        Arc::new(AppQaCliExecutor::new(&slow_script)),
        opts,
    )
    .expect("create runner");

    let outcome = tokio::time::timeout(Duration::from_secs(5), runner.run_once())
        .await
        .expect("cancel must complete promptly")
        .expect("run_once cancel");
    assert_eq!(
        outcome,
        RunOnceOutcome::Cancelled {
            request_id: "req-cancel-1".to_string(),
            platform: "android".to_string(),
            attempt: 1,
            lease_id: "lease-cancel-77".to_string(),
        }
    );

    if let Ok(pid_raw) = fs::read_to_string(&pid_file)
        && let Ok(pgid) = pid_raw.trim().parse::<u32>()
    {
        assert!(
            !is_process_group_alive(pgid),
            "cancelled child process group {pgid} must be dead"
        );
    }

    let st = state.lock().expect("lock");
    let cancel_ack = st
        .requests
        .iter()
        .find(|r| r.path == "/api/qa-node/jobs/req-cancel-1/android/1/cancel-ack")
        .expect("cancel-ack must be posted");
    assert_eq!(cancel_ack.json()["leaseId"], "lease-cancel-77");
    assert!(
        !st.requests.iter().any(|r| r.path.ends_with("/report")),
        "cancelled attempt must not post report"
    );

    srv.abort();
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn closed_world_verdict_mapping_rejects_malformed_and_non_pass_summaries() {
    assert_eq!(map_closed_world_verdict("PASS"), QaVerdict::Pass);
    assert_eq!(map_closed_world_verdict("FAIL"), QaVerdict::Fail);
    assert_eq!(map_closed_world_verdict("SKIPPED"), QaVerdict::Blocked);
    assert_eq!(map_closed_world_verdict("FLAKY"), QaVerdict::Blocked);
    assert_eq!(map_closed_world_verdict("INCONCLUSIVE"), QaVerdict::Blocked);
    assert_eq!(map_closed_world_verdict("OK"), QaVerdict::Blocked);
    assert_eq!(map_closed_world_verdict(""), QaVerdict::Blocked);

    let root = temp_dir("verdict");
    let job = QaJobContext {
        request_id: "req-v1".to_string(),
        project_id: "proj-1".to_string(),
        af_run: "run-1".to_string(),
        platform: "android".to_string(),
        attempt: 1,
        lease_id: "lease-v1".to_string(),
        commit_sha: "deadbeef".to_string(),
        suite_id: "smoke".to_string(),
        suite_version: "v1".to_string(),
        app_qa_run_id: "dq-req-v1-android-1".to_string(),
        device_id: "emulator-5554".to_string(),
        device_name: "Pixel".to_string(),
        os_version: Some("14".to_string()),
        required_test_ids: vec!["t1".to_string()],
        result_json_path: root.join("summary.json"),
    };

    let malformed = parse_app_qa_summary_v2("{not valid json", &job);
    assert_eq!(malformed.verdict, QaVerdict::Blocked);
    assert_eq!(malformed.code.as_deref(), Some("report_parse_error"));

    let bad_schema = parse_app_qa_summary_v2(
        r#"{"$schema":"app-qa/summary/v1","qaStatus":"PASS","tests":[{"id":"t1","qaStatus":"PASS"}]}"#,
        &job,
    );
    assert_eq!(bad_schema.verdict, QaVerdict::Blocked);
    assert_eq!(
        bad_schema.code.as_deref(),
        Some("unsupported_summary_schema")
    );

    let empty_tests = parse_app_qa_summary_v2(
        r#"{"$schema":"app-qa/summary/v2","qaStatus":"PASS","tests":[]}"#,
        &job,
    );
    assert_eq!(empty_tests.verdict, QaVerdict::Blocked);

    let flaky_test = parse_app_qa_summary_v2(
        r#"{"$schema":"app-qa/summary/v2","qaStatus":"PASS","tests":[{"id":"t1","qaStatus":"FLAKY"}]}"#,
        &job,
    );
    assert_eq!(flaky_test.verdict, QaVerdict::Blocked);

    let missing_required = parse_app_qa_summary_v2(
        r#"{"$schema":"app-qa/summary/v2","qaStatus":"PASS","tests":[{"id":"other","qaStatus":"PASS"}]}"#,
        &job,
    );
    assert_eq!(missing_required.verdict, QaVerdict::Blocked);

    let fail_test = parse_app_qa_summary_v2(
        r#"{"$schema":"app-qa/summary/v2","qaStatus":"PASS","tests":[{"id":"t1","qaStatus":"FAIL"}]}"#,
        &job,
    );
    assert_eq!(fail_test.verdict, QaVerdict::Fail);

    let valid_pass = parse_app_qa_summary_v2(
        r#"{"$schema":"app-qa/summary/v2","qaStatus":"PASS","tests":[{"id":"t1","qaStatus":"PASS"}]}"#,
        &job,
    );
    assert_eq!(valid_pass.verdict, QaVerdict::Pass);

    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn artifact_507_409_and_digest_mismatch_report_structured_error_without_silent_swallow() {
    for (label, mode, expected_status, expected_code) in [
        (
            "art507",
            ArtifactMode::StorageFull507,
            507u16,
            "insufficient_disk_space",
        ),
        (
            "art409",
            ArtifactMode::Conflict409,
            409u16,
            "artifact_conflict",
        ),
        (
            "artsha",
            ArtifactMode::WrongDigest,
            502u16,
            "artifact_digest_mismatch",
        ),
    ] {
        let root = temp_dir(label);
        let secret_token = "cds_art_err_token_556677";
        let state = Arc::new(Mutex::new(MockDeskState::new(secret_token)));
        {
            let mut st = state.lock().expect("lock");
            st.artifact_mode = mode;
            st.claimed_jobs
                .push_back(make_claimed_job("req-art-err", "lease-art-1"));
        }
        let (base_url, srv) = spawn_mock_desk(Arc::clone(&state)).await;

        let calls = Arc::new(AtomicUsize::new(0));
        let fake_exec = Arc::new(CountingExecutor {
            calls: Arc::clone(&calls),
            output: ExecutionOutput {
                verdict: QaVerdict::Pass,
                code: None,
                built_commit_sha: Some("abc123456789".to_string()),
                checkout_sha: Some("abc123456789".to_string()),
                artifact_sha256: None,
                installed_sha256: None,
                app_qa_run_id: "dq-req-art-err-android-1".to_string(),
                device_id: Some("emulator-5554".to_string()),
                device_name: Some("Pixel_8".to_string()),
                os_version: Some("14".to_string()),
                required_test_ids: vec!["smoke.login".to_string()],
                tests: Vec::new(),
                failed_step: None,
                artifacts: vec![ProducedArtifact {
                    rel_path: "shot-1.png".to_string(),
                    content_type: "image/png".to_string(),
                    bytes: VALID_PNG.to_vec(),
                }],
            },
        });

        let cfg = make_config(&base_url, secret_token);
        let mut opts = RunOptions::from_config_path(&root.join("config.json"));
        opts.once = true;

        let runner = QaNodeRunner::new(cfg, Arc::new(make_android_probe()), fake_exec, opts)
            .expect("create runner");
        let outcome = runner.run_once().await.expect("run_once");
        match outcome {
            RunOnceOutcome::ArtifactUploadFailed {
                lease_id,
                failure:
                    ArtifactUploadFailure {
                        artifact_id,
                        status_code,
                        code,
                        ..
                    },
                reported_blocked,
                ..
            } => {
                assert_eq!(lease_id, "lease-art-1");
                assert_eq!(artifact_id, "shot-1.png");
                assert_eq!(status_code, expected_status);
                assert_eq!(code, expected_code);
                assert!(reported_blocked);
            }
            other => panic!("expected ArtifactUploadFailed for {label}, got {other:?}"),
        }

        {
            let st = state.lock().expect("lock");
            let report_req = st
                .requests
                .iter()
                .find(|r| r.path == "/api/qa-node/jobs/req-art-err/android/1/report")
                .expect("blocked report must be sent");
            assert_eq!(report_req.json()["leaseId"], "lease-art-1");
            assert_eq!(
                report_req.json()["verdict"],
                "BLOCKED",
                "artifact upload failure must never report PASS"
            );
            assert_eq!(report_req.json()["code"], expected_code);
        }

        if label == "artsha" {
            let client =
                QaNodeClient::new(&base_url, Some(secret_token.to_string())).expect("client");
            let direct_err = client
                .upload_artifact(
                    "req-art-err",
                    "android",
                    1,
                    "shot-1.png",
                    "image/png",
                    VALID_PNG.to_vec(),
                )
                .await
                .expect_err("digest mismatch must fail");
            assert!(matches!(
                direct_err,
                ClientError::ArtifactDigestMismatch { .. }
            ));
        }

        srv.abort();
        let _ = fs::remove_dir_all(&root);
    }
}

#[tokio::test]
async fn hygiene_finding_prevents_register_and_claim() {
    let root = temp_dir("hygiene");
    let secret_token = "cds_hygiene_token_111";
    let state = Arc::new(Mutex::new(MockDeskState::new(secret_token)));
    state
        .lock()
        .expect("lock")
        .claimed_jobs
        .push_back(make_claimed_job("req-hyg-1", "lease-hyg-1"));
    let (base_url, srv) = spawn_mock_desk(Arc::clone(&state)).await;

    let dirty_probe = FakeDeviceProbe::with_hygiene(
        make_android_probe().devices,
        HygieneReport::from_findings(vec![HygieneFinding {
            check: "ssh_private_keys".to_string(),
            detail: "found 1 ssh private key file(s)".to_string(),
        }]),
    );
    let calls = Arc::new(AtomicUsize::new(0));
    let fake_exec = Arc::new(CountingExecutor {
        calls: Arc::clone(&calls),
        output: ExecutionOutput {
            verdict: QaVerdict::Pass,
            code: None,
            built_commit_sha: None,
            checkout_sha: None,
            artifact_sha256: None,
            installed_sha256: None,
            app_qa_run_id: "dq-req-hyg-1-android-1".to_string(),
            device_id: None,
            device_name: None,
            os_version: None,
            required_test_ids: Vec::new(),
            tests: Vec::new(),
            failed_step: None,
            artifacts: Vec::new(),
        },
    });

    let cfg = make_config(&base_url, secret_token);
    let mut opts = RunOptions::from_config_path(&root.join("config.json"));
    opts.once = true;
    opts.enforce_hygiene = true;

    let runner = QaNodeRunner::new(cfg, Arc::new(dirty_probe), fake_exec, opts).expect("runner");
    let outcome = runner.run_once().await.expect("run_once");
    assert!(matches!(outcome, RunOnceOutcome::HygieneBlocked { .. }));
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    assert!(
        state.lock().expect("lock").requests.is_empty(),
        "hygiene failure must issue zero server calls"
    );

    assert!(is_ssh_private_key_filename("id_ed25519"));
    assert!(is_ssh_private_key_filename("id_rsa"));
    assert!(is_ssh_private_key_filename("deploy.pem"));
    assert!(!is_ssh_private_key_filename("id_ed25519.pub"));
    assert!(!is_ssh_private_key_filename("known_hosts"));
    assert!(!is_ssh_private_key_filename("config"));

    srv.abort();
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn journal_blocks_duplicate_or_unwritable_exec_and_reaps_stale_pgid_before_report() {
    let root = temp_dir("journal");
    let secret_token = "cds_journal_token_222";
    let state = Arc::new(Mutex::new(MockDeskState::new(secret_token)));
    state
        .lock()
        .expect("lock")
        .claimed_jobs
        .push_back(make_claimed_job("req-dup-1", "lease-dup-1"));
    let (base_url, srv) = spawn_mock_desk(Arc::clone(&state)).await;

    let cfg_path = root.join("config.json");
    let opts = RunOptions::from_config_path(&cfg_path);
    let journal = JobJournal::new(opts.journal_dir.clone());
    let existing = JournalEntry::new_reserved(
        "req-dup-1".to_string(),
        "android".to_string(),
        1,
        "dq-req-dup-1-android-1".to_string(),
        "lease-old".to_string(),
    );
    journal
        .reserve_exclusive(&existing)
        .expect("seed existing journal");

    let calls = Arc::new(AtomicUsize::new(0));
    let fake_exec = Arc::new(CountingExecutor {
        calls: Arc::clone(&calls),
        output: ExecutionOutput {
            verdict: QaVerdict::Pass,
            code: None,
            built_commit_sha: None,
            checkout_sha: None,
            artifact_sha256: None,
            installed_sha256: None,
            app_qa_run_id: "dq-req-dup-1-android-1".to_string(),
            device_id: None,
            device_name: None,
            os_version: None,
            required_test_ids: Vec::new(),
            tests: Vec::new(),
            failed_step: None,
            artifacts: Vec::new(),
        },
    });

    let cfg = make_config(&base_url, secret_token);
    let runner = QaNodeRunner::new(
        cfg.clone(),
        Arc::new(make_android_probe()),
        Arc::clone(&fake_exec) as Arc<dyn QaExecutor>,
        opts,
    )
    .expect("runner");
    let outcome = runner.run_once().await.expect("run_once dup");
    assert_eq!(
        outcome,
        RunOnceOutcome::SkippedAlreadyReserved {
            request_id: "req-dup-1".to_string(),
            platform: "android".to_string(),
            attempt: 1,
        }
    );
    assert_eq!(calls.load(Ordering::SeqCst), 0);

    let file_blocking_dir = root.join("not-a-dir");
    fs::write(&file_blocking_dir, b"occupied").expect("write blocker file");
    state
        .lock()
        .expect("lock")
        .claimed_jobs
        .push_back(make_claimed_job("req-io-1", "lease-io-1"));
    let mut bad_opts = RunOptions::from_config_path(&cfg_path);
    bad_opts.journal_dir = file_blocking_dir;
    let bad_runner = QaNodeRunner::new(
        cfg.clone(),
        Arc::new(make_android_probe()),
        Arc::clone(&fake_exec) as Arc<dyn QaExecutor>,
        bad_opts,
    )
    .expect("bad runner");
    let io_err = bad_runner
        .run_once()
        .await
        .expect_err("unwritable journal must fail before exec");
    assert!(matches!(io_err, RunnerError::Journal(_)));
    assert_eq!(calls.load(Ordering::SeqCst), 0);

    #[cfg(unix)]
    {
        let mut cmd = StdCommand::new("/bin/sleep");
        cmd.arg("30")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .process_group(0);
        let mut child = cmd.spawn().expect("spawn sleep child");
        let pgid = child.id();
        let reaper = std::thread::spawn(move || {
            let _ = child.wait();
        });
        assert!(is_process_group_alive(pgid));

        let rec_dir = root.join("recover-journal");
        let rec_journal = JobJournal::new(rec_dir.clone());
        let crashed = JournalEntry {
            request_id: "req-crash-1".to_string(),
            platform: "android".to_string(),
            attempt: 1,
            app_qa_run_id: "dq-req-crash-1-android-1".to_string(),
            reserved_at: "2026-12-03T00:00:00.000Z".to_string(),
            updated_at: "2026-12-03T00:00:01.000Z".to_string(),
            state: JournalState::Started {
                lease_id: "lease-crash-1".to_string(),
                pgid: Some(pgid),
            },
        };
        rec_journal
            .reserve_exclusive(&crashed)
            .expect("write crashed journal");

        state.lock().expect("lock").watch_pgid_on_report = Some(pgid);
        let mut rec_opts = RunOptions::from_config_path(&cfg_path);
        rec_opts.journal_dir = rec_dir;
        let rec_runner =
            QaNodeRunner::new(cfg, Arc::new(make_android_probe()), fake_exec, rec_opts)
                .expect("rec runner");
        let recovered = rec_runner
            .recover_stale_journals()
            .await
            .expect("recover stale journals");
        let _ = reaper.join();
        assert_eq!(recovered, 1);

        let st = state.lock().expect("lock");
        assert_eq!(
            st.observed_pgid_alive_on_report,
            Some((pgid, false)),
            "stale child pgid must be reaped BEFORE sending BLOCKED report"
        );
        let crash_report = st
            .requests
            .iter()
            .find(|r| r.path == "/api/qa-node/jobs/req-crash-1/android/1/report")
            .expect("crash report must be posted");
        assert_eq!(crash_report.json()["leaseId"], "lease-crash-1");
        assert_eq!(crash_report.json()["verdict"], "BLOCKED");
        assert_eq!(crash_report.json()["code"], "interrupted");
    }

    srv.abort();
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn device_probe_parsers_parse_adb_and_simctl_outputs() {
    let adb_out = "List of devices attached\nemulator-5554          device product:sdk_gphone64_arm64 model:Pixel_8 device:emu64a\nemulator-5556          offline\n";
    let android = parse_adb_devices_output(adb_out);
    assert_eq!(android.len(), 1);
    assert_eq!(android[0].id, "emulator-5554");
    assert_eq!(android[0].name, "Pixel_8");

    let simctl_out = r#"{
        "devices": {
            "com.apple.CoreSimulator.SimRuntime.iOS-18-1": [
                { "udid": "UDID-BOOTED", "name": "iPhone 16 Pro", "state": "Booted" },
                { "udid": "UDID-SHUT", "name": "iPhone 15", "state": "Shutdown" }
            ]
        }
    }"#;
    let ios = parse_simctl_booted_json(simctl_out).expect("parse simctl");
    assert_eq!(ios.len(), 1);
    assert_eq!(ios[0].id, "UDID-BOOTED");
    assert_eq!(ios[0].name, "iPhone 16 Pro");
    assert_eq!(ios[0].os_version.as_deref(), Some("18.1"));
}
