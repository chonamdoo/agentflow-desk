#![forbid(unsafe_code)]

use std::collections::VecDeque;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command as StdCommand, Stdio};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use af_qa_node::client::{
    ClaimedJob, ClientError, QaNodeClient, ReportAttemptRequest, build_curl_config,
    validate_content_type,
};
use af_qa_node::config::{NodeConfig, load_config, save_config_atomic, validate_desk_url};
use af_qa_node::executor::{
    AppQaCliExecutor, ExecutionHandle, ExecutionOutput, ProducedArtifact, QaExecutor, QaJobContext,
    QaVerdict, capture_process_identity, is_process_group_alive, is_safe_child_pgid,
    map_closed_world_verdict, parse_app_qa_summary_v2, validate_suite_id, verify_process_identity,
};
use af_qa_node::journal::{JobJournal, JournalEntry, JournalState, ProcessIdentity};
use af_qa_node::probe::{
    DeviceProbe, DeviceProbeResult, FakeDeviceProbe, HygieneFinding, HygieneReport, ProbedDevice,
    SystemDeviceProbe, check_ssh_dir_private_key_names, is_ssh_private_key_filename,
    parse_adb_devices_output, parse_simctl_booted_json,
};
use af_qa_node::runner::{
    ArtifactUploadFailure, DEFAULT_LEASE_TTL_MS, QaNodeRunner, RECOVERY_REPORT_4XX_MAX_ATTEMPTS,
    RunOnceOutcome, RunOptions, RunnerError, gate_lease_check_budget, run_once_exit_code,
    run_status,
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
use af_qa_node::executor::{ReapOutcome, reap_verified_process_group_async};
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

#[derive(Debug, Clone)]
enum HeartbeatMode {
    Ok,
    CancelRequested,
    StaleLease409,
    StaleLeaseCancelRequested409,
    Unavailable503,
    Body(Value),
    Rejected(StatusCode),
    Hang(Duration),
}

#[derive(Debug, Clone)]
enum ReportResponse {
    Ok,
    StaleCancelRequested,
    Error {
        status: StatusCode,
        code: String,
        message: String,
    },
}

struct MockDeskState {
    requests: Vec<RecordedRequest>,
    expected_pair_code: String,
    issued_token: String,
    issued_session_id: String,
    pair_fail_status: Option<StatusCode>,
    claimed_jobs: VecDeque<ClaimedJob>,
    heartbeat_mode: HeartbeatMode,
    fail_cancel_ack_409: bool,
    cancel_ack_unavailable: u32,
    cancel_ack_rejections: VecDeque<StatusCode>,
    cancel_ack_pid_file: Option<PathBuf>,
    observed_pgid_alive_on_first_cancel_ack: Option<(Option<u32>, bool)>,
    artifact_mode: ArtifactMode,
    observed_pgid_alive_on_report: Option<(u32, bool)>,
    watch_pgid_on_report: Option<u32>,
    report_unavailable: u32,
    report_responses: VecDeque<ReportResponse>,
    gate_journal_dir: Option<PathBuf>,
    gate_process: Option<ProcessIdentity>,
    lock_journal_dir_on_heartbeat: bool,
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
            heartbeat_mode: HeartbeatMode::Ok,
            fail_cancel_ack_409: false,
            cancel_ack_unavailable: 0,
            cancel_ack_rejections: VecDeque::new(),
            cancel_ack_pid_file: None,
            observed_pgid_alive_on_first_cancel_ack: None,
            artifact_mode: ArtifactMode::Ok,
            observed_pgid_alive_on_report: None,
            watch_pgid_on_report: None,
            report_unavailable: 0,
            report_responses: VecDeque::new(),
            gate_journal_dir: None,
            gate_process: None,
            lock_journal_dir_on_heartbeat: false,
        }
    }
}

fn stale_lease_cancel_requested_body() -> Value {
    json!({
        "error": {
            "code": "stale_lease",
            "message": "QA attempt lease has expired",
            "cancelRequested": true
        }
    })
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

    let mut response_delay: Option<Duration> = None;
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
            if st.gate_process.is_none()
                && let Some(dir) = st.gate_journal_dir.clone()
            {
                st.gate_process = JobJournal::new(dir)
                    .list_entries()
                    .unwrap_or_default()
                    .into_iter()
                    .find_map(|entry| match entry.state {
                        JournalState::Gated {
                            process: Some(process),
                            ..
                        }
                        | JournalState::Started {
                            process: Some(process),
                            ..
                        } => Some(process),
                        _ => None,
                    });
            }
            if st.lock_journal_dir_on_heartbeat {
                st.lock_journal_dir_on_heartbeat = false;
                #[cfg(unix)]
                if let Some(ref dir) = st.gate_journal_dir {
                    let _ = fs::set_permissions(dir, fs::Permissions::from_mode(0o500));
                }
            }
            let child_ready = st.cancel_ack_pid_file.as_ref().is_none_or(|pid_file| {
                fs::read_to_string(pid_file)
                    .ok()
                    .and_then(|raw| raw.trim().parse::<u32>().ok())
                    .is_some()
            });
            let mode = if child_ready {
                st.heartbeat_mode.clone()
            } else {
                HeartbeatMode::Ok
            };
            match mode {
                HeartbeatMode::Ok => (
                    StatusCode::OK,
                    json!({
                        "ok": true,
                        "state": "running",
                        "cancelRequested": false,
                        "leaseExpiresInMs": 60000
                    }),
                ),
                HeartbeatMode::CancelRequested => (
                    StatusCode::OK,
                    json!({
                        "ok": true,
                        "state": "running",
                        "cancelRequested": true,
                        "leaseExpiresInMs": 60000
                    }),
                ),
                HeartbeatMode::Body(body) => (StatusCode::OK, body),
                HeartbeatMode::Unavailable503 => (
                    StatusCode::SERVICE_UNAVAILABLE,
                    json!({
                        "error": {
                            "code": "unavailable",
                            "message": "try again"
                        }
                    }),
                ),
                HeartbeatMode::StaleLease409 => (
                    StatusCode::CONFLICT,
                    json!({
                        "error": {
                            "code": "stale_lease",
                            "message": "Lease is invalid or expired"
                        }
                    }),
                ),
                HeartbeatMode::StaleLeaseCancelRequested409 => {
                    (StatusCode::CONFLICT, stale_lease_cancel_requested_body())
                }
                HeartbeatMode::Rejected(status) => (
                    status,
                    json!({
                        "error": {
                            "code": if status == StatusCode::UNAUTHORIZED { "unauthorized" } else { "forbidden" },
                            "message": "Node token rejected"
                        }
                    }),
                ),
                HeartbeatMode::Hang(delay) => {
                    response_delay = Some(delay);
                    (
                        StatusCode::OK,
                        json!({
                            "ok": true,
                            "state": "running",
                            "cancelRequested": false,
                            "leaseExpiresInMs": 60000
                        }),
                    )
                }
            }
        } else if method == "POST" && path.ends_with("/cancel-ack") {
            if st.observed_pgid_alive_on_first_cancel_ack.is_none()
                && let Some(pid_file) = st.cancel_ack_pid_file.clone()
            {
                let pgid = fs::read_to_string(&pid_file)
                    .ok()
                    .and_then(|raw| raw.trim().parse::<u32>().ok());
                let alive = pgid.is_none_or(is_process_group_alive);
                st.observed_pgid_alive_on_first_cancel_ack = Some((pgid, alive));
            }
            if let Some(status) = st.cancel_ack_rejections.pop_front() {
                let code = if status == StatusCode::UNAUTHORIZED {
                    "unauthorized"
                } else {
                    "forbidden"
                };
                (
                    status,
                    json!({
                        "error": {
                            "code": code,
                            "message": "Node token rejected"
                        }
                    }),
                )
            } else if st.cancel_ack_unavailable > 0 {
                st.cancel_ack_unavailable -= 1;
                (
                    StatusCode::SERVICE_UNAVAILABLE,
                    json!({
                        "error": {
                            "code": "unavailable",
                            "message": "Server busy"
                        }
                    }),
                )
            } else if st.fail_cancel_ack_409 {
                (
                    StatusCode::CONFLICT,
                    json!({
                        "error": {
                            "code": "stale_lease",
                            "message": "Lease already cleared on cancel"
                        }
                    }),
                )
            } else {
                (StatusCode::OK, json!({ "ok": true, "state": "cancelled" }))
            }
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
            if let Some(resp) = st.report_responses.pop_front() {
                match resp {
                    ReportResponse::Ok => (
                        StatusCode::OK,
                        json!({
                            "ok": true,
                            "verdict": parsed["verdict"],
                            "state": "reported"
                        }),
                    ),
                    ReportResponse::StaleCancelRequested => {
                        (StatusCode::CONFLICT, stale_lease_cancel_requested_body())
                    }
                    ReportResponse::Error {
                        status,
                        code,
                        message,
                    } => (
                        status,
                        json!({
                            "error": {
                                "code": code,
                                "message": message
                            }
                        }),
                    ),
                }
            } else if st.report_unavailable > 0 {
                st.report_unavailable -= 1;
                (
                    StatusCode::SERVICE_UNAVAILABLE,
                    json!({
                        "error": {
                            "code": "unavailable",
                            "message": "Server busy"
                        }
                    }),
                )
            } else {
                (
                    StatusCode::OK,
                    json!({
                        "ok": true,
                        "verdict": parsed["verdict"],
                        "state": "reported"
                    }),
                )
            }
        } else {
            (
                StatusCode::NOT_FOUND,
                json!({ "error": { "code": "not_found", "message": "not found" } }),
            )
        }
    };

    if let Some(delay) = response_delay {
        tokio::time::sleep(delay).await;
    }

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
        ExecutionHandle::new(
            None,
            None,
            || Box::pin(async {}),
            Box::pin(async move { out }),
        )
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
        "#!/bin/sh\nset -eu\nprintf '%s\\n' \"$@\" > \"{}\"\nresult_json=\"\"\nwhile [ $# -gt 0 ]; do\n  if [ \"$1\" = \"--result-json\" ]; then\n    result_json=\"$2\"\n    shift 2\n  else\n    shift\n  fi\ndone\nsleep 0.14\nresult_dir=$(dirname \"$result_json\")\ncp \"{}\" \"$result_dir/shot-1.png\"\nprintf '<html>happy</html>' > \"$result_dir/report.html\"\ncat <<'EOF' > \"$result_json\"\n{{\n  \"$schema\": \"app-qa/summary/v2\",\n  \"runId\": \"dq-req-happy-1-android-1\",\n  \"reportPath\": \"report.html\",\n  \"qaStatus\": \"PASS\",\n  \"deviceId\": \"emulator-5554\",\n  \"devices\": [{{\"platform\": \"android\", \"id\": \"emulator-5554\", \"name\": \"Pixel_8\"}}],\n  \"builtCommitSha\": \"abc123456789\",\n  \"checkoutSha\": \"abc123456789\",\n  \"artifactSha256\": \"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa\",\n  \"installedSha256\": \"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa\",\n  \"tests\": [{{\"id\": \"smoke.login\", \"qaStatus\": \"PASS\", \"deviceId\": \"emulator-5554\", \"durationMs\": 42}}],\n  \"artifacts\": [{{\"relPath\": \"shot-1.png\", \"path\": \"shot-1.png\", \"contentType\": \"image/png\"}}]\n}}\nEOF\n",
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
            artifacts_uploaded: 3,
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
    assert_eq!(st.requests[2].json()["deviceId"], "emulator-5554");
    assert_eq!(
        st.requests[0].json()["simulators"][0]["udidOrAvd"],
        "emulator-5554"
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
            assert!(body["resultSha256"].as_str().is_some());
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
        st.heartbeat_mode = HeartbeatMode::CancelRequested;
    }
    let (base_url, srv) = spawn_mock_desk(Arc::clone(&state)).await;

    let pid_file = root.join("child.pid");
    state.lock().expect("lock").cancel_ack_pid_file = Some(pid_file.clone());
    let slow_script = root.join("slow-app-qa.sh");
    let script = format!(
        "#!/bin/sh\nps -o pgid= -p $$ | tr -d ' ' > \"{}\"\nsleep 30 &\nwait\n",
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

    assert_child_dead_before_first_cancel_ack(&state, &pid_file);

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

#[tokio::test]
async fn cancel_ack_is_retried_after_transient_server_errors() {
    let root = temp_dir("cancel-retry");
    let secret_token = "cds_cancel_retry_token_4455";
    let state = Arc::new(Mutex::new(MockDeskState::new(secret_token)));
    {
        let mut st = state.lock().expect("lock");
        st.claimed_jobs
            .push_back(make_claimed_job("req-cancel-retry", "lease-cancel-retry"));
        st.heartbeat_mode = HeartbeatMode::CancelRequested;
        st.cancel_ack_unavailable = 2;
    }
    let (base_url, srv) = spawn_mock_desk(Arc::clone(&state)).await;

    let pid_file = root.join("child.pid");
    state.lock().expect("lock").cancel_ack_pid_file = Some(pid_file.clone());
    let slow_script = root.join("slow-app-qa.sh");
    let script = format!(
        "#!/bin/sh\nps -o pgid= -p $$ | tr -d ' ' > \"{}\"\nsleep 30 &\nwait\n",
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

    let outcome = tokio::time::timeout(Duration::from_secs(10), runner.run_once())
        .await
        .expect("cancel must complete promptly")
        .expect("run_once cancel");
    assert_eq!(
        outcome,
        RunOnceOutcome::Cancelled {
            request_id: "req-cancel-retry".to_string(),
            platform: "android".to_string(),
            attempt: 1,
            lease_id: "lease-cancel-retry".to_string(),
        }
    );

    assert_child_dead_before_first_cancel_ack(&state, &pid_file);

    let st = state.lock().expect("lock");
    let acks: Vec<_> = st
        .requests
        .iter()
        .filter(|r| r.path == "/api/qa-node/jobs/req-cancel-retry/android/1/cancel-ack")
        .collect();
    assert_eq!(acks.len(), 3);
    assert!(
        acks.iter()
            .all(|r| r.json()["leaseId"] == "lease-cancel-retry")
    );
    assert_eq!(st.cancel_ack_unavailable, 0);
    assert!(
        !st.requests.iter().any(|r| r.path.ends_with("/report")),
        "cancelled attempt must not post report"
    );

    srv.abort();
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn cancel_ack_left_pending_is_sent_again_by_journal_recovery() {
    let root = temp_dir("cancel-pending");
    let secret_token = "cds_cancel_pending_token_7788";
    let state = Arc::new(Mutex::new(MockDeskState::new(secret_token)));
    {
        let mut st = state.lock().expect("lock");
        st.claimed_jobs.push_back(make_claimed_job(
            "req-cancel-pending",
            "lease-cancel-pending",
        ));
        st.heartbeat_mode = HeartbeatMode::CancelRequested;
        st.cancel_ack_unavailable = 4;
    }
    let (base_url, srv) = spawn_mock_desk(Arc::clone(&state)).await;

    let pid_file = root.join("child.pid");
    state.lock().expect("lock").cancel_ack_pid_file = Some(pid_file.clone());
    let slow_script = root.join("slow-app-qa.sh");
    let script = format!(
        "#!/bin/sh\nps -o pgid= -p $$ | tr -d ' ' > \"{}\"\nsleep 30 &\nwait\n",
        pid_file.display()
    );
    write_executable_script(&slow_script, &script);

    let cfg = make_config(&base_url, secret_token);
    let mut opts = RunOptions::from_config_path(&root.join("config.json"));
    let jdir = opts.journal_dir.clone();
    opts.once = true;
    opts.heartbeat_interval = Duration::from_millis(75);

    let runner = QaNodeRunner::new(
        cfg,
        Arc::new(make_android_probe()),
        Arc::new(AppQaCliExecutor::new(&slow_script)),
        opts,
    )
    .expect("create runner");

    let outcome = tokio::time::timeout(Duration::from_secs(10), runner.run_once())
        .await
        .expect("cancel must complete promptly")
        .expect("run_once cancel");
    assert_eq!(
        outcome,
        RunOnceOutcome::Cancelled {
            request_id: "req-cancel-pending".to_string(),
            platform: "android".to_string(),
            attempt: 1,
            lease_id: "lease-cancel-pending".to_string(),
        }
    );

    assert_child_dead_before_first_cancel_ack(&state, &pid_file);

    let pending = JobJournal::new(jdir.clone())
        .list_entries()
        .expect("list journal");
    assert!(pending.iter().any(|e| matches!(
        &e.state,
        JournalState::CancelAcking { lease_id } if lease_id == "lease-cancel-pending"
    )));
    assert_eq!(state.lock().expect("lock").cancel_ack_unavailable, 0);

    assert_eq!(runner.recover_stale_journals().await.expect("recover"), 1);
    let settled = JobJournal::new(jdir).list_entries().expect("list journal");
    assert!(settled.iter().any(|e| matches!(
        &e.state,
        JournalState::Completed { lease_id, outcome }
            if lease_id == "lease-cancel-pending" && outcome == "cancelled"
    )));
    let st = state.lock().expect("lock");
    assert_eq!(
        st.requests
            .iter()
            .filter(|r| r.path == "/api/qa-node/jobs/req-cancel-pending/android/1/cancel-ack")
            .count(),
        5
    );
    drop(st);

    srv.abort();
    let _ = fs::remove_dir_all(&root);
}

fn assert_child_dead_before_first_cancel_ack(state: &Arc<Mutex<MockDeskState>>, pid_file: &Path) {
    let pgid = fs::read_to_string(pid_file)
        .expect("child must write its pid file")
        .trim()
        .parse::<u32>()
        .expect("child pid file must hold a valid pid");
    assert!(
        is_safe_child_pgid(pgid),
        "child pid {pgid} must be a real child"
    );
    assert_eq!(
        state
            .lock()
            .expect("lock")
            .observed_pgid_alive_on_first_cancel_ack,
        Some((Some(pgid), false)),
        "child process group must be dead when the first cancel-ack arrives"
    );
    assert!(!is_process_group_alive(pgid));
}

#[tokio::test]
async fn cancel_ack_rejected_by_auth_stays_pending_until_recovery_succeeds() {
    let root = temp_dir("cancel-auth");
    let secret_token = "cds_cancel_auth_token_6611";
    let state = Arc::new(Mutex::new(MockDeskState::new(secret_token)));
    {
        let mut st = state.lock().expect("lock");
        st.claimed_jobs
            .push_back(make_claimed_job("req-cancel-auth", "lease-cancel-auth"));
        st.heartbeat_mode = HeartbeatMode::CancelRequested;
        st.cancel_ack_rejections =
            VecDeque::from([StatusCode::UNAUTHORIZED, StatusCode::FORBIDDEN]);
    }
    let (base_url, srv) = spawn_mock_desk(Arc::clone(&state)).await;

    let pid_file = root.join("child.pid");
    state.lock().expect("lock").cancel_ack_pid_file = Some(pid_file.clone());
    let slow_script = root.join("slow-app-qa.sh");
    let script = format!(
        "#!/bin/sh\nps -o pgid= -p $$ | tr -d ' ' > \"{}\"\nsleep 30 &\nwait\n",
        pid_file.display()
    );
    write_executable_script(&slow_script, &script);

    let cfg = make_config(&base_url, secret_token);
    let mut opts = RunOptions::from_config_path(&root.join("config.json"));
    let jdir = opts.journal_dir.clone();
    opts.once = true;
    opts.heartbeat_interval = Duration::from_millis(75);

    let runner = QaNodeRunner::new(
        cfg,
        Arc::new(make_android_probe()),
        Arc::new(AppQaCliExecutor::new(&slow_script)),
        opts,
    )
    .expect("create runner");

    let outcome = tokio::time::timeout(Duration::from_secs(10), runner.run_once())
        .await
        .expect("cancel must complete promptly")
        .expect("run_once cancel");
    assert_eq!(
        outcome,
        RunOnceOutcome::Cancelled {
            request_id: "req-cancel-auth".to_string(),
            platform: "android".to_string(),
            attempt: 1,
            lease_id: "lease-cancel-auth".to_string(),
        }
    );
    assert_child_dead_before_first_cancel_ack(&state, &pid_file);

    let pending_state = |dir: &PathBuf| {
        JobJournal::new(dir.clone())
            .list_entries()
            .expect("list journal")
            .into_iter()
            .map(|e| e.state)
            .collect::<Vec<_>>()
    };
    let acking = JournalState::CancelAcking {
        lease_id: "lease-cancel-auth".to_string(),
    };
    assert_eq!(pending_state(&jdir), vec![acking.clone()]);

    assert_eq!(runner.recover_stale_journals().await.expect("recover"), 0);
    assert_eq!(pending_state(&jdir), vec![acking]);

    assert_eq!(runner.recover_stale_journals().await.expect("recover"), 1);
    assert_eq!(
        pending_state(&jdir),
        vec![JournalState::Completed {
            lease_id: "lease-cancel-auth".to_string(),
            outcome: "cancelled".to_string(),
        }]
    );

    let st = state.lock().expect("lock");
    assert!(st.cancel_ack_rejections.is_empty());
    assert_eq!(
        st.requests
            .iter()
            .filter(|r| r.path == "/api/qa-node/jobs/req-cancel-auth/android/1/cancel-ack")
            .count(),
        3
    );
    assert!(
        !st.requests.iter().any(|r| r.path.ends_with("/report")),
        "cancelled attempt must not post report"
    );
    drop(st);

    srv.abort();
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn real_server_cancel_409_stale_lease_aborts_kills_child_closes_journal_without_report() {
    let root = temp_dir("stale409");
    let secret_token = "cds_stale_409_token_1234";
    let state = Arc::new(Mutex::new(MockDeskState::new(secret_token)));
    {
        let mut st = state.lock().expect("lock");
        st.claimed_jobs
            .push_back(make_claimed_job("req-stale-1", "lease-stale-409"));
        st.heartbeat_mode = HeartbeatMode::StaleLease409;
        st.fail_cancel_ack_409 = true;
    }
    let (base_url, srv) = spawn_mock_desk(Arc::clone(&state)).await;

    let pid_file = root.join("child.pid");
    state.lock().expect("lock").cancel_ack_pid_file = Some(pid_file.clone());
    let slow_script = root.join("slow-app-qa.sh");
    let script = format!(
        "#!/bin/sh\nps -o pgid= -p $$ | tr -d ' ' > \"{}\"\nsleep 30 &\nwait\n",
        pid_file.display()
    );
    write_executable_script(&slow_script, &script);

    let cfg_path = root.join("config.json");
    let cfg = make_config(&base_url, secret_token);
    let mut opts = RunOptions::from_config_path(&cfg_path);
    let jdir = opts.journal_dir.clone();
    opts.once = true;
    opts.heartbeat_interval = Duration::from_millis(60);

    let runner = QaNodeRunner::new(
        cfg,
        Arc::new(make_android_probe()),
        Arc::new(AppQaCliExecutor::new(&slow_script)),
        opts,
    )
    .expect("create runner");

    let outcome = tokio::time::timeout(Duration::from_secs(5), runner.run_once())
        .await
        .expect("409 stale_lease abort must complete promptly")
        .expect("run_once must return Cancelled even when cancel-ack 409s");
    assert_eq!(
        outcome,
        RunOnceOutcome::Cancelled {
            request_id: "req-stale-1".to_string(),
            platform: "android".to_string(),
            attempt: 1,
            lease_id: "lease-stale-409".to_string(),
        }
    );

    assert_child_dead_before_first_cancel_ack(&state, &pid_file);

    let entries = JobJournal::new(jdir).list_entries().expect("list journal");
    assert_eq!(entries.len(), 1);
    assert_eq!(
        entries[0].state,
        JournalState::Completed {
            lease_id: "lease-stale-409".to_string(),
            outcome: "cancelled".to_string(),
        }
    );

    let st = state.lock().expect("lock");
    assert!(
        !st.requests.iter().any(|r| r.path.ends_with("/report")),
        "409 stale_lease cancel must never post report"
    );
    assert_eq!(
        st.requests
            .iter()
            .filter(|r| r.path.ends_with("/cancel-ack"))
            .count(),
        1
    );

    srv.abort();
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn closed_world_verdict_mapping_never_fabricates_binding_or_required_test_ids() {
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
        expected_artifact_sha256: None,
        result_json_path: root.join("summary.json"),
    };
    fs::write(root.join("report.html"), "<html>report</html>").expect("write report");
    fs::write(root.join("empty-report.html"), "").expect("write empty report");

    let malformed = parse_app_qa_summary_v2("{not valid json", &job);
    assert_eq!(malformed.verdict, QaVerdict::Blocked);
    assert_eq!(malformed.code.as_deref(), Some("report_parse_error"));
    assert!(malformed.built_commit_sha.is_none());
    assert!(malformed.app_qa_run_id.is_none());

    let missing_schema = parse_app_qa_summary_v2(
        r#"{"qaStatus":"PASS","builtCommitSha":"deadbeef","artifactSha256":"a","installedSha256":"a","tests":[{"id":"t1","qaStatus":"PASS"}]}"#,
        &job,
    );
    assert_eq!(missing_schema.verdict, QaVerdict::Blocked);
    assert_eq!(
        missing_schema.code.as_deref(),
        Some("unsupported_summary_schema")
    );

    let bad_schema = parse_app_qa_summary_v2(
        r#"{"$schema":"app-qa/summary/v1","qaStatus":"PASS","tests":[{"id":"t1","qaStatus":"PASS"}]}"#,
        &job,
    );
    assert_eq!(bad_schema.verdict, QaVerdict::Blocked);
    assert_eq!(
        bad_schema.code.as_deref(),
        Some("unsupported_summary_schema")
    );

    let missing_binding = parse_app_qa_summary_v2(
        r#"{"$schema":"app-qa/summary/v2","qaStatus":"PASS","tests":[{"id":"t1","qaStatus":"PASS"}]}"#,
        &job,
    );
    assert_eq!(missing_binding.verdict, QaVerdict::Blocked);
    assert_eq!(missing_binding.code.as_deref(), Some("binding_mismatch"));
    assert!(missing_binding.built_commit_sha.is_none());
    assert!(missing_binding.checkout_sha.is_none());
    assert!(missing_binding.app_qa_run_id.is_none());

    let fail_missing_binding = parse_app_qa_summary_v2(
        r#"{"$schema":"app-qa/summary/v2","qaStatus":"FAIL","tests":[{"id":"t1","qaStatus":"FAIL"}]}"#,
        &job,
    );
    assert_eq!(fail_missing_binding.verdict, QaVerdict::Blocked);
    assert_eq!(
        fail_missing_binding.code.as_deref(),
        Some("binding_mismatch")
    );

    let sha = "a".repeat(64);
    let empty_tests = parse_app_qa_summary_v2(
        &format!(
            r#"{{"$schema":"app-qa/summary/v2","qaStatus":"PASS","builtCommitSha":"deadbeef","artifactSha256":"{sha}","installedSha256":"{sha}","tests":[]}}"#
        ),
        &job,
    );
    assert_eq!(empty_tests.verdict, QaVerdict::Blocked);

    let flaky_test = parse_app_qa_summary_v2(
        &format!(
            r#"{{"$schema":"app-qa/summary/v2","qaStatus":"PASS","builtCommitSha":"deadbeef","artifactSha256":"{sha}","installedSha256":"{sha}","tests":[{{"id":"t1","qaStatus":"FLAKY"}}]}}"#
        ),
        &job,
    );
    assert_eq!(flaky_test.verdict, QaVerdict::Blocked);

    let missing_required = parse_app_qa_summary_v2(
        &format!(
            r#"{{"$schema":"app-qa/summary/v2","qaStatus":"PASS","builtCommitSha":"deadbeef","artifactSha256":"{sha}","installedSha256":"{sha}","tests":[{{"id":"other","qaStatus":"PASS"}}]}}"#
        ),
        &job,
    );
    assert_eq!(missing_required.verdict, QaVerdict::Blocked);

    let mut job_no_req = job.clone();
    job_no_req.required_test_ids.clear();
    let no_req_ids = parse_app_qa_summary_v2(
        &format!(
            r#"{{"$schema":"app-qa/summary/v2","runId":"dq-req-v1-android-1","qaStatus":"PASS","builtCommitSha":"deadbeef","artifactSha256":"{sha}","installedSha256":"{sha}","tests":[{{"id":"t1","qaStatus":"PASS"}}]}}"#
        ),
        &job_no_req,
    );
    assert_eq!(no_req_ids.verdict, QaVerdict::Blocked);
    assert_eq!(no_req_ids.code.as_deref(), Some("required_missing"));
    assert!(no_req_ids.required_test_ids.is_empty());

    let fail_with_binding = parse_app_qa_summary_v2(
        &format!(
            r#"{{"$schema":"app-qa/summary/v2","runId":"dq-req-v1-android-1","qaStatus":"PASS","reportPath":"report.html","deviceId":"emulator-5554","builtCommitSha":"deadbeef","artifactSha256":"{sha}","installedSha256":"{sha}","tests":[{{"id":"t1","qaStatus":"FAIL","deviceId":"emulator-5554"}}]}}"#
        ),
        &job,
    );
    assert_eq!(fail_with_binding.verdict, QaVerdict::Fail);

    let bad_device_summaries = [
        (
            "missing_device",
            format!(
                r#"{{"$schema":"app-qa/summary/v2","runId":"dq-req-v1-android-1","qaStatus":"PASS","builtCommitSha":"deadbeef","checkoutSha":"deadbeef","artifactSha256":"{sha}","installedSha256":"{sha}","tests":[{{"id":"t1","qaStatus":"PASS"}}]}}"#
            ),
        ),
        (
            "foreign_device_top",
            format!(
                r#"{{"$schema":"app-qa/summary/v2","runId":"dq-req-v1-android-1","qaStatus":"PASS","deviceId":"foreign-device","builtCommitSha":"deadbeef","checkoutSha":"deadbeef","artifactSha256":"{sha}","installedSha256":"{sha}","tests":[{{"id":"t1","qaStatus":"PASS"}}]}}"#
            ),
        ),
        (
            "mixed_foreign_platform_null",
            format!(
                r#"{{"$schema":"app-qa/summary/v2","runId":"dq-req-v1-android-1","qaStatus":"PASS","deviceId":"emulator-5554","devices":[{{"platform":"android","id":"emulator-5554"}},{{"platform":null,"id":"foreign-device"}}],"builtCommitSha":"deadbeef","checkoutSha":"deadbeef","artifactSha256":"{sha}","installedSha256":"{sha}","tests":[{{"id":"t1","qaStatus":"PASS","deviceId":"emulator-5554"}}]}}"#
            ),
        ),
        (
            "same_device_platform_null",
            format!(
                r#"{{"$schema":"app-qa/summary/v2","runId":"dq-req-v1-android-1","qaStatus":"PASS","deviceId":"emulator-5554","devices":[{{"platform":null,"id":"emulator-5554"}}],"builtCommitSha":"deadbeef","checkoutSha":"deadbeef","artifactSha256":"{sha}","installedSha256":"{sha}","tests":[{{"id":"t1","qaStatus":"PASS","deviceId":"emulator-5554"}}]}}"#
            ),
        ),
        (
            "missing_id_in_devices_array",
            format!(
                r#"{{"$schema":"app-qa/summary/v2","runId":"dq-req-v1-android-1","qaStatus":"PASS","deviceId":"emulator-5554","devices":[{{"platform":"android","id":"emulator-5554"}},{{"platform":"android"}}],"builtCommitSha":"deadbeef","checkoutSha":"deadbeef","artifactSha256":"{sha}","installedSha256":"{sha}","tests":[{{"id":"t1","qaStatus":"PASS","deviceId":"emulator-5554"}}]}}"#
            ),
        ),
        (
            "missing_platform_with_foreign",
            format!(
                r#"{{"$schema":"app-qa/summary/v2","runId":"dq-req-v1-android-1","qaStatus":"PASS","deviceId":"emulator-5554","devices":[{{"id":"foreign-device"}}],"builtCommitSha":"deadbeef","checkoutSha":"deadbeef","artifactSha256":"{sha}","installedSha256":"{sha}","tests":[{{"id":"t1","qaStatus":"PASS","deviceId":"emulator-5554"}}]}}"#
            ),
        ),
        (
            "test_level_null_device",
            format!(
                r#"{{"$schema":"app-qa/summary/v2","runId":"dq-req-v1-android-1","qaStatus":"PASS","deviceId":"emulator-5554","devices":[{{"platform":"android","id":"emulator-5554"}}],"builtCommitSha":"deadbeef","checkoutSha":"deadbeef","artifactSha256":"{sha}","installedSha256":"{sha}","tests":[{{"id":"t1","qaStatus":"PASS","deviceId":null}}]}}"#
            ),
        ),
    ];
    for (label, raw) in bad_device_summaries {
        let out = parse_app_qa_summary_v2(&raw, &job);
        assert_eq!(out.verdict, QaVerdict::Blocked, "{label} must be BLOCKED");
        assert_eq!(
            out.code.as_deref(),
            Some("binding_mismatch"),
            "{label} code must be binding_mismatch"
        );
        assert!(out.device_id.is_none(), "{label} must clear device_id");
    }

    let valid_device_summary = parse_app_qa_summary_v2(
        &format!(
            r#"{{"$schema":"app-qa/summary/v2","runId":"dq-req-v1-android-1","qaStatus":"PASS","reportPath":"report.html","deviceId":"emulator-5554","devices":[{{"platform":"android","id":"emulator-5554","name":"Pixel_8"}}],"builtCommitSha":"deadbeef","checkoutSha":"deadbeef","artifactSha256":"{sha}","installedSha256":"{sha}","tests":[{{"id":"t1","qaStatus":"PASS","deviceId":"emulator-5554"}}]}}"#
        ),
        &job,
    );
    assert_eq!(valid_device_summary.verdict, QaVerdict::Pass);
    assert_eq!(
        valid_device_summary.device_id.as_deref(),
        Some("emulator-5554")
    );
    assert_eq!(valid_device_summary.devices.len(), 1);

    let valid_pass = parse_app_qa_summary_v2(
        &format!(
            r#"{{"$schema":"app-qa/summary/v2","runId":"dq-req-v1-android-1","qaStatus":"PASS","reportPath":"report.html","deviceId":"emulator-5554","devices":[{{"platform":"android","id":"emulator-5554"}}],"builtCommitSha":"deadbeef","checkoutSha":"deadbeef","artifactSha256":"{sha}","installedSha256":"{sha}","tests":[{{"id":"t1","qaStatus":"PASS","reportPath":"report.html","deviceId":"emulator-5554"}}]}}"#
        ),
        &job,
    );
    assert_eq!(valid_pass.verdict, QaVerdict::Pass);
    assert_eq!(
        valid_pass.app_qa_run_id.as_deref(),
        Some("dq-req-v1-android-1")
    );

    for (label, report_field) in [
        ("no_report_path", ""),
        ("missing_report_file", r#""reportPath":"absent.html","#),
        ("empty_report_file", r#""reportPath":"empty-report.html","#),
    ] {
        for status in ["PASS", "FAIL"] {
            let out = parse_app_qa_summary_v2(
                &format!(
                    r#"{{"$schema":"app-qa/summary/v2","runId":"dq-req-v1-android-1","qaStatus":"{status}",{report_field}"deviceId":"emulator-5554","devices":[{{"platform":"android","id":"emulator-5554"}}],"builtCommitSha":"deadbeef","checkoutSha":"deadbeef","artifactSha256":"{sha}","installedSha256":"{sha}","tests":[{{"id":"t1","qaStatus":"{status}","deviceId":"emulator-5554"}}]}}"#
                ),
                &job,
            );
            assert_eq!(out.verdict, QaVerdict::Blocked, "{label} {status}");
            assert_eq!(out.code.as_deref(), Some("no_report"), "{label} {status}");
            assert_eq!(
                out.failed_step.as_deref(),
                Some("report_artifact_missing"),
                "{label} {status}"
            );
        }
    }

    for (label, built_sha, run_id) in [
        ("other_commit", "cafef00d", "dq-req-v1-android-1"),
        ("other_run_id", "deadbeef", "dq-other-android-1"),
    ] {
        let out = parse_app_qa_summary_v2(
            &format!(
                r#"{{"$schema":"app-qa/summary/v2","runId":"{run_id}","qaStatus":"FAIL","deviceId":"emulator-5554","devices":[{{"platform":"android","id":"emulator-5554"}}],"builtCommitSha":"{built_sha}","checkoutSha":"{built_sha}","artifactSha256":"{sha}","installedSha256":"{sha}","tests":[{{"id":"t1","qaStatus":"FAIL","deviceId":"emulator-5554"}}]}}"#
            ),
            &job,
        );
        assert_eq!(
            out.verdict,
            QaVerdict::Fail,
            "{label}: a broken binding chain is left for the server to record as binding_mismatch"
        );
        assert_ne!(out.code.as_deref(), Some("no_report"), "{label}");
    }

    let other_sha = "b".repeat(64);
    let upper_sha = "A".repeat(64);
    let short_hex = "a".repeat(63);
    let non_hex = "z".repeat(64);
    let upper_other_sha = "B".repeat(64);
    for (label, checkout_sha, artifact_sha, installed_sha) in [
        ("other_checkout", "cafef00d", sha.as_str(), sha.as_str()),
        (
            "installed_differs",
            "deadbeef",
            sha.as_str(),
            other_sha.as_str(),
        ),
        (
            "artifact_not_sha256",
            "deadbeef",
            short_hex.as_str(),
            short_hex.as_str(),
        ),
        (
            "artifact_not_hex",
            "deadbeef",
            non_hex.as_str(),
            non_hex.as_str(),
        ),
    ] {
        for status in ["PASS", "FAIL"] {
            let out = parse_app_qa_summary_v2(
                &format!(
                    r#"{{"$schema":"app-qa/summary/v2","runId":"dq-req-v1-android-1","qaStatus":"{status}","deviceId":"emulator-5554","devices":[{{"platform":"android","id":"emulator-5554"}}],"builtCommitSha":"deadbeef","checkoutSha":"{checkout_sha}","artifactSha256":"{artifact_sha}","installedSha256":"{installed_sha}","tests":[{{"id":"t1","qaStatus":"{status}","deviceId":"emulator-5554"}}]}}"#
                ),
                &job,
            );
            assert_ne!(
                out.code.as_deref(),
                Some("no_report"),
                "{label} {status}: a broken checkout or artifact link is left for the server to record as binding_mismatch"
            );
            assert_ne!(
                out.failed_step.as_deref(),
                Some("report_artifact_missing"),
                "{label} {status}"
            );
        }
    }

    let pinned_job = QaJobContext {
        expected_artifact_sha256: Some(other_sha.clone()),
        ..job.clone()
    };
    let pinned_mismatch = parse_app_qa_summary_v2(
        &format!(
            r#"{{"$schema":"app-qa/summary/v2","runId":"dq-req-v1-android-1","qaStatus":"FAIL","deviceId":"emulator-5554","devices":[{{"platform":"android","id":"emulator-5554"}}],"builtCommitSha":"deadbeef","checkoutSha":"deadbeef","artifactSha256":"{sha}","installedSha256":"{sha}","tests":[{{"id":"t1","qaStatus":"FAIL","deviceId":"emulator-5554"}}]}}"#
        ),
        &pinned_job,
    );
    assert_eq!(
        pinned_mismatch.verdict,
        QaVerdict::Fail,
        "an install that differs from the expected artifact is left for the server to record as binding_mismatch"
    );
    assert_ne!(pinned_mismatch.code.as_deref(), Some("no_report"));

    for (label, artifact_sha) in [
        ("same_case", other_sha.as_str()),
        ("upper_case", upper_other_sha.as_str()),
    ] {
        let pinned_match = parse_app_qa_summary_v2(
            &format!(
                r#"{{"$schema":"app-qa/summary/v2","runId":"dq-req-v1-android-1","qaStatus":"FAIL","deviceId":"emulator-5554","devices":[{{"platform":"android","id":"emulator-5554"}}],"builtCommitSha":"DEADBEEF","checkoutSha":"DeadBeef","artifactSha256":"{artifact_sha}","installedSha256":"{other_sha}","tests":[{{"id":"t1","qaStatus":"FAIL","deviceId":"emulator-5554"}}]}}"#
            ),
            &pinned_job,
        );
        assert_eq!(pinned_match.verdict, QaVerdict::Blocked, "{label}");
        assert_eq!(pinned_match.code.as_deref(), Some("no_report"), "{label}");
        assert_eq!(
            pinned_match.failed_step.as_deref(),
            Some("report_artifact_missing"),
            "{label}"
        );
    }

    let upper_unpinned = parse_app_qa_summary_v2(
        &format!(
            r#"{{"$schema":"app-qa/summary/v2","runId":"dq-req-v1-android-1","qaStatus":"PASS","deviceId":"emulator-5554","devices":[{{"platform":"android","id":"emulator-5554"}}],"builtCommitSha":"deadbeef","checkoutSha":"deadbeef","artifactSha256":"{upper_sha}","installedSha256":"{sha}","tests":[{{"id":"t1","qaStatus":"PASS","deviceId":"emulator-5554"}}]}}"#
        ),
        &job,
    );
    assert_eq!(upper_unpinned.code.as_deref(), Some("no_report"));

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
                artifact_sha256: Some("a".repeat(64)),
                installed_sha256: Some("a".repeat(64)),
                app_qa_run_id: Some("dq-req-art-err-android-1".to_string()),
                device_id: Some("emulator-5554".to_string()),
                device_name: Some("Pixel_8".to_string()),
                os_version: Some("14".to_string()),
                devices: Vec::new(),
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
            app_qa_run_id: None,
            device_id: None,
            device_name: None,
            os_version: None,
            devices: Vec::new(),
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
async fn journal_blocks_duplicate_or_unwritable_exec_and_reaps_verified_pgid_only() {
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
            app_qa_run_id: None,
            device_id: None,
            device_name: None,
            os_version: None,
            devices: Vec::new(),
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
        let identity = capture_process_identity(pgid).expect("capture child process identity");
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
                process: Some(identity),
            },
        };
        rec_journal
            .reserve_exclusive(&crashed)
            .expect("write crashed journal");

        state.lock().expect("lock").watch_pgid_on_report = Some(pgid);
        let mut rec_opts = RunOptions::from_config_path(&cfg_path);
        rec_opts.journal_dir = rec_dir;
        let rec_runner = QaNodeRunner::new(
            cfg.clone(),
            Arc::new(make_android_probe()),
            Arc::clone(&fake_exec) as Arc<dyn QaExecutor>,
            rec_opts,
        )
        .expect("rec runner");
        let recovered = rec_runner
            .recover_stale_journals()
            .await
            .expect("recover stale journals");
        let _ = reaper.join();
        assert_eq!(recovered, 1);

        {
            let st = state.lock().expect("lock");
            assert_eq!(
                st.observed_pgid_alive_on_report,
                Some((pgid, false)),
                "verified stale child pgid must be reaped BEFORE sending BLOCKED report"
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

        let mut bystander_cmd = StdCommand::new("/bin/sleep");
        bystander_cmd
            .arg("30")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .process_group(0);
        let mut bystander = bystander_cmd.spawn().expect("spawn bystander sleep");
        let bystander_pgid = bystander.id();
        let mut mismatched_ident =
            capture_process_identity(bystander_pgid).expect("capture bystander identity");
        mismatched_ident.lstart = "Thu Jan  1 00:00:00 1970".to_string();

        let reuse_dir = root.join("reuse-journal");
        let reuse_journal = JobJournal::new(reuse_dir.clone());
        let reused_entry = JournalEntry {
            request_id: "req-reuse-1".to_string(),
            platform: "android".to_string(),
            attempt: 1,
            app_qa_run_id: "dq-req-reuse-1-android-1".to_string(),
            reserved_at: "2026-12-03T00:00:00.000Z".to_string(),
            updated_at: "2026-12-03T00:00:01.000Z".to_string(),
            state: JournalState::Started {
                lease_id: "lease-reuse-1".to_string(),
                process: Some(mismatched_ident),
            },
        };
        reuse_journal
            .reserve_exclusive(&reused_entry)
            .expect("write reused journal");

        state.lock().expect("lock").watch_pgid_on_report = None;
        let mut reuse_opts = RunOptions::from_config_path(&cfg_path);
        reuse_opts.journal_dir = reuse_dir;
        let reuse_runner =
            QaNodeRunner::new(cfg, Arc::new(make_android_probe()), fake_exec, reuse_opts)
                .expect("reuse runner");
        let recovered_reuse = reuse_runner
            .recover_stale_journals()
            .await
            .expect("recover reused pgid");
        assert_eq!(recovered_reuse, 1);
        assert!(
            is_process_group_alive(bystander_pgid),
            "PID-reused bystander process must NOT be signaled"
        );
        let _ = bystander.kill();
        let _ = bystander.wait();
    }

    srv.abort();
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn journal_reporting_replays_pass_verdict_and_reserved_recovery_releases_lease() {
    let root = temp_dir("replay");
    let secret_token = "cds_replay_token_333";
    let state = Arc::new(Mutex::new(MockDeskState::new(secret_token)));
    let (base_url, srv) = spawn_mock_desk(Arc::clone(&state)).await;

    let cfg_path = root.join("config.json");
    let opts = RunOptions::from_config_path(&cfg_path);
    let journal = JobJournal::new(opts.journal_dir.clone());

    let pass_report = ReportAttemptRequest {
        lease_id: "lease-replay-1".to_string(),
        node_id: "mac-qa-01".to_string(),
        af_run: Some("run-replay-1".to_string()),
        verdict: "PASS".to_string(),
        code: None,
        reason_code: None,
        built_commit_sha: Some("abc1234".to_string()),
        checkout_sha: Some("abc1234".to_string()),
        artifact_sha256: Some("b".repeat(64)),
        installed_sha256: Some("b".repeat(64)),
        app_qa_run_id: Some("dq-req-replay-1-android-1".to_string()),
        device_id: Some("emulator-5554".to_string()),
        device_name: Some("Pixel_8".to_string()),
        os_version: Some("14".to_string()),
        devices: Vec::new(),
        required_test_ids: vec!["smoke.1".to_string()],
        tests: Vec::new(),
        failed_step: None,
        result_sha256: Some("c".repeat(64)),
    };
    let reporting_entry = JournalEntry {
        request_id: "req-replay-1".to_string(),
        platform: "android".to_string(),
        attempt: 1,
        app_qa_run_id: "dq-req-replay-1-android-1".to_string(),
        reserved_at: "2026-12-03T00:00:00.000Z".to_string(),
        updated_at: "2026-12-03T00:00:02.000Z".to_string(),
        state: JournalState::Reporting {
            lease_id: "lease-replay-1".to_string(),
            body: Box::new(pass_report),
            result_sha256: "c".repeat(64),
            client_error_retries: 0,
        },
    };
    journal
        .reserve_exclusive(&reporting_entry)
        .expect("seed reporting entry");

    let reserved_entry = JournalEntry::new_reserved(
        "req-res-1".to_string(),
        "android".to_string(),
        1,
        "dq-req-res-1-android-1".to_string(),
        "lease-res-1".to_string(),
    );
    journal
        .reserve_exclusive(&reserved_entry)
        .expect("seed reserved entry");

    let calls = Arc::new(AtomicUsize::new(0));
    let fake_exec = Arc::new(CountingExecutor {
        calls,
        output: ExecutionOutput {
            verdict: QaVerdict::Blocked,
            code: None,
            built_commit_sha: None,
            checkout_sha: None,
            artifact_sha256: None,
            installed_sha256: None,
            app_qa_run_id: None,
            device_id: None,
            device_name: None,
            os_version: None,
            devices: Vec::new(),
            required_test_ids: Vec::new(),
            tests: Vec::new(),
            failed_step: None,
            artifacts: Vec::new(),
        },
    });

    let cfg = make_config(&base_url, secret_token);
    let runner = QaNodeRunner::new(cfg, Arc::new(make_android_probe()), fake_exec, opts)
        .expect("create runner");
    let recovered = runner
        .recover_stale_journals()
        .await
        .expect("recover reporting + reserved");
    assert_eq!(recovered, 2);

    let st = state.lock().expect("lock");
    let replayed = st
        .requests
        .iter()
        .find(|r| r.path == "/api/qa-node/jobs/req-replay-1/android/1/report")
        .expect("replayed report must be sent");
    assert_eq!(replayed.json()["verdict"], "PASS");
    assert_eq!(replayed.json()["leaseId"], "lease-replay-1");

    let released = st
        .requests
        .iter()
        .find(|r| r.path == "/api/qa-node/jobs/req-res-1/android/1/release")
        .expect("reserved journal must release lease on recovery");
    assert_eq!(released.json()["leaseId"], "lease-res-1");

    srv.abort();
    let _ = fs::remove_dir_all(&root);
}

fn blocked_output() -> ExecutionOutput {
    ExecutionOutput {
        verdict: QaVerdict::Blocked,
        code: None,
        built_commit_sha: None,
        checkout_sha: None,
        artifact_sha256: None,
        installed_sha256: None,
        app_qa_run_id: None,
        device_id: None,
        device_name: None,
        os_version: None,
        devices: Vec::new(),
        required_test_ids: Vec::new(),
        tests: Vec::new(),
        failed_step: None,
        artifacts: Vec::new(),
    }
}

fn journal_state_of(journal: &JobJournal, request_id: &str) -> JournalState {
    journal
        .list_entries()
        .expect("list journal entries")
        .into_iter()
        .find(|e| e.request_id == request_id)
        .expect("journal entry must exist")
        .state
}

#[tokio::test]
async fn interrupted_recovery_report_stays_in_journal_until_the_server_takes_it() {
    let root = temp_dir("recovery-retry");
    let secret_token = "cds_recovery_retry_token_5566";
    let state = Arc::new(Mutex::new(MockDeskState::new(secret_token)));
    state.lock().expect("lock").report_unavailable = 2;
    let (base_url, srv) = spawn_mock_desk(Arc::clone(&state)).await;

    let cfg_path = root.join("config.json");
    let opts = RunOptions::from_config_path(&cfg_path);
    let journal = JobJournal::new(opts.journal_dir.clone());
    let starting = JournalEntry {
        request_id: "req-rec-starting".to_string(),
        platform: "android".to_string(),
        attempt: 1,
        app_qa_run_id: "dq-req-rec-starting-android-1".to_string(),
        reserved_at: "2026-12-03T00:00:00.000Z".to_string(),
        updated_at: "2026-12-03T00:00:01.000Z".to_string(),
        state: JournalState::Starting {
            lease_id: "lease-rec-starting".to_string(),
        },
    };
    let started = JournalEntry {
        request_id: "req-rec-started".to_string(),
        platform: "android".to_string(),
        attempt: 1,
        app_qa_run_id: "dq-req-rec-started-android-1".to_string(),
        reserved_at: "2026-12-03T00:00:00.000Z".to_string(),
        updated_at: "2026-12-03T00:00:01.000Z".to_string(),
        state: JournalState::Started {
            lease_id: "lease-rec-started".to_string(),
            process: None,
        },
    };
    journal.reserve_exclusive(&starting).expect("seed starting");
    journal.reserve_exclusive(&started).expect("seed started");

    let fake_exec = Arc::new(CountingExecutor {
        calls: Arc::new(AtomicUsize::new(0)),
        output: blocked_output(),
    });
    let runner = QaNodeRunner::new(
        make_config(&base_url, secret_token),
        Arc::new(make_android_probe()),
        fake_exec,
        opts,
    )
    .expect("create runner");

    let first = runner
        .recover_stale_journals()
        .await
        .expect("first recovery pass");
    assert_eq!(first, 0, "undelivered recovery reports must not close");
    for (request_id, lease_id) in [
        ("req-rec-starting", "lease-rec-starting"),
        ("req-rec-started", "lease-rec-started"),
    ] {
        match journal_state_of(&journal, request_id) {
            JournalState::Reporting {
                lease_id: lid,
                body,
                ..
            } => {
                assert_eq!(lid, lease_id);
                assert_eq!(body.verdict, "BLOCKED");
                assert_eq!(body.code.as_deref(), Some("interrupted"));
            }
            other => panic!("{request_id} must stay Reporting after 503, got {other:?}"),
        }
    }

    let second = runner
        .recover_stale_journals()
        .await
        .expect("second recovery pass");
    assert_eq!(second, 2);
    for request_id in ["req-rec-starting", "req-rec-started"] {
        assert!(
            matches!(
                journal_state_of(&journal, request_id),
                JournalState::Completed { .. }
            ),
            "{request_id} must close once the server takes the report"
        );
        let sent = state
            .lock()
            .expect("lock")
            .requests
            .iter()
            .filter(|r| r.path == format!("/api/qa-node/jobs/{request_id}/android/1/report"))
            .count();
        assert_eq!(sent, 2, "{request_id} report must be sent again");
    }

    srv.abort();
    let _ = fs::remove_dir_all(&root);
}

fn gate_job_context(root: &Path, request_id: &str) -> QaJobContext {
    QaJobContext {
        request_id: request_id.to_string(),
        project_id: "proj-1".to_string(),
        af_run: "run-1".to_string(),
        platform: "android".to_string(),
        attempt: 1,
        lease_id: format!("lease-{request_id}"),
        commit_sha: "abc123456789".to_string(),
        suite_id: "smoke".to_string(),
        suite_version: "v1".to_string(),
        app_qa_run_id: format!("dq-{request_id}-android-1"),
        device_id: "emulator-5554".to_string(),
        device_name: "Pixel_8".to_string(),
        os_version: Some("14".to_string()),
        required_test_ids: vec!["smoke.login".to_string()],
        expected_artifact_sha256: None,
        result_json_path: root.join(request_id).join("summary.json"),
    }
}

#[cfg(unix)]
#[tokio::test]
async fn node_death_before_started_journal_never_lets_app_qa_touch_the_device() {
    let root = temp_dir("spawn-gate");
    let touched = root.join("touched");
    let script = root.join("app-qa.sh");
    write_executable_script(
        &script,
        &format!("#!/bin/sh\ntouch \"{}\"\n", touched.display()),
    );

    let handle = AppQaCliExecutor::new(&script).start(gate_job_context(&root, "req-gate-crash"));
    let pgid = handle.pgid;
    drop(handle);

    tokio::time::sleep(Duration::from_millis(600)).await;
    assert!(
        !touched.exists(),
        "app-qa must not run before the node journals Started"
    );
    if let Some(group) = pgid {
        assert!(
            !is_process_group_alive(group),
            "gated child must exit once the node is gone"
        );
    }

    let mut released =
        AppQaCliExecutor::new(&script).start(gate_job_context(&root, "req-gate-released"));
    let identity = released
        .wait_ready()
        .await
        .expect("gated child identity is known before release");
    assert_eq!(Some(identity.pgid), released.pgid);
    assert!(
        !touched.exists(),
        "app-qa must wait for the gate after the child is ready"
    );
    released.release().await;
    let _ = tokio::time::timeout(Duration::from_secs(5), released.result)
        .await
        .expect("released child finishes");
    assert!(touched.exists(), "released gate must run app-qa");

    let _ = fs::remove_dir_all(&root);
}

#[cfg(unix)]
#[tokio::test]
async fn release_without_a_journaled_process_identity_never_runs_app_qa() {
    let root = temp_dir("spawn-gate-no-identity");
    let touched = root.join("touched");
    let script = root.join("app-qa.sh");
    write_executable_script(
        &script,
        &format!("#!/bin/sh\ntouch \"{}\"\n", touched.display()),
    );

    let mut handle =
        AppQaCliExecutor::new(&script).start(gate_job_context(&root, "req-gate-no-identity"));
    assert!(
        handle.wait_ready().await.is_some(),
        "the gated child reports ready"
    );
    handle.process_identity = None;
    handle.release().await;
    let output = tokio::time::timeout(Duration::from_secs(5), handle.result)
        .await
        .expect("gated child exits without the go signal");
    assert!(
        !touched.exists(),
        "app-qa must not run when restart recovery could not reap it"
    );
    assert_eq!(output.verdict, QaVerdict::Blocked);
    assert_eq!(output.code.as_deref(), Some("infra_error"));
    assert_eq!(
        output.failed_step.as_deref(),
        Some("process_identity_unavailable")
    );

    let _ = fs::remove_dir_all(&root);
}

#[cfg(unix)]
#[tokio::test]
async fn a_failed_app_qa_run_never_reports_a_summary_left_by_an_earlier_run() {
    let root = temp_dir("stale-summary");
    let job = gate_job_context(&root, "req-stale-summary");
    let run_dir = job
        .result_json_path
        .parent()
        .expect("run dir")
        .to_path_buf();
    fs::create_dir_all(&run_dir).expect("mkdir run dir");
    fs::write(run_dir.join("report.html"), "<html>old</html>").expect("write old report");
    fs::write(
        &job.result_json_path,
        r#"{"$schema":"app-qa/summary/v2","runId":"dq-req-stale-summary-android-1","qaStatus":"PASS","reportPath":"report.html","deviceId":"emulator-5554","devices":[{"platform":"android","id":"emulator-5554"}],"builtCommitSha":"abc123456789","checkoutSha":"abc123456789","artifactSha256":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","installedSha256":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","tests":[{"id":"smoke.login","qaStatus":"PASS","deviceId":"emulator-5554"}]}"#,
    )
    .expect("write stale summary");
    let script = root.join("failing-app-qa.sh");
    write_executable_script(&script, "#!/bin/sh\nexit 1\n");

    let mut handle = AppQaCliExecutor::new(&script).start(job);
    assert!(
        handle.wait_ready().await.is_some(),
        "the gated child reports ready"
    );
    handle.release().await;
    let output = tokio::time::timeout(Duration::from_secs(5), handle.result)
        .await
        .expect("failed app-qa finishes");
    assert_eq!(
        output.verdict,
        QaVerdict::Blocked,
        "a summary this run did not write must not become a verdict"
    );
    assert_eq!(output.code.as_deref(), Some("no_report"));

    let _ = fs::remove_dir_all(&root);
}

#[cfg(unix)]
#[tokio::test]
async fn a_run_that_writes_no_report_never_attaches_a_report_left_by_an_earlier_run() {
    let root = temp_dir("stale-report");
    let request_id = "req-stale-report";
    let base = gate_job_context(&root, request_id);
    let run_dir = root.join("work").join(&base.app_qa_run_id);
    let job = QaJobContext {
        result_json_path: run_dir.join("summary.json"),
        ..base
    };
    fs::create_dir_all(run_dir.join("reports")).expect("mkdir run dir");
    fs::write(run_dir.join("report.html"), "<html>old</html>").expect("write old report");
    fs::write(
        run_dir.join("reports").join("index.html"),
        "<html>old</html>",
    )
    .expect("write old nested report");
    let summary = format!(
        r#"{{"$schema":"app-qa/summary/v2","runId":"{run_id}","qaStatus":"FAIL","reportPath":"report.html","deviceId":"emulator-5554","devices":[{{"platform":"android","id":"emulator-5554"}}],"builtCommitSha":"abc123456789","checkoutSha":"abc123456789","artifactSha256":"{sha}","installedSha256":"{sha}","tests":[{{"id":"smoke.login","qaStatus":"FAIL","deviceId":"emulator-5554"}}]}}"#,
        run_id = job.app_qa_run_id,
        sha = "a".repeat(64),
    );
    let summary_src = root.join("fresh-summary.json");
    fs::write(&summary_src, &summary).expect("write fresh summary");
    let script = root.join("summary-only-app-qa.sh");
    write_executable_script(
        &script,
        &format!(
            "#!/bin/sh\ncp \"{}\" \"{}\"\n",
            summary_src.display(),
            job.result_json_path.display()
        ),
    );

    let mut handle = AppQaCliExecutor::new(&script).start(job.clone());
    assert!(
        !run_dir.join("report.html").exists(),
        "the stale report must be gone before app-qa starts"
    );
    assert!(
        !run_dir.join("reports").exists(),
        "stale nested report files must be gone before app-qa starts"
    );
    assert!(
        handle.wait_ready().await.is_some(),
        "the gated child reports ready"
    );
    handle.release().await;
    let output = tokio::time::timeout(Duration::from_secs(5), handle.result)
        .await
        .expect("app-qa finishes");
    assert!(
        !output.artifacts.iter().any(|a| a.rel_path == "report.html"),
        "a report this run did not write must not be attached"
    );
    assert_eq!(output.verdict, QaVerdict::Blocked);
    assert_eq!(output.code.as_deref(), Some("no_report"));
    assert_eq!(
        output.failed_step.as_deref(),
        Some("report_artifact_missing")
    );

    let _ = fs::remove_dir_all(&root);
}

#[cfg(unix)]
#[tokio::test]
async fn a_stale_run_dir_that_cannot_be_removed_blocks_before_app_qa_starts() {
    let root = temp_dir("stale-run-dir-blocked");
    let base = gate_job_context(&root, "req-stale-blocked");
    let run_dir = root.join("work").join(&base.app_qa_run_id);
    let job = QaJobContext {
        result_json_path: run_dir.join("summary.json"),
        ..base
    };
    fs::create_dir_all(run_dir.parent().expect("work dir")).expect("mkdir work dir");
    fs::write(&run_dir, "not a directory").expect("occupy run dir path with a file");
    let touched = root.join("touched");
    let script = root.join("app-qa.sh");
    write_executable_script(
        &script,
        &format!("#!/bin/sh\ntouch \"{}\"\n", touched.display()),
    );

    let handle = AppQaCliExecutor::new(&script).start(job);
    assert!(handle.pgid.is_none(), "app-qa must not be spawned");
    let output = tokio::time::timeout(Duration::from_secs(5), handle.result)
        .await
        .expect("blocked start resolves");
    assert!(!touched.exists(), "app-qa must not run");
    assert_eq!(output.verdict, QaVerdict::Blocked);
    assert_eq!(output.code.as_deref(), Some("infra_error"));
    assert_eq!(
        output.failed_step.as_deref(),
        Some("stale_run_dir_not_removable")
    );

    let _ = fs::remove_dir_all(&root);
}

#[cfg(unix)]
#[tokio::test]
async fn a_gate_that_never_reports_ready_is_withheld_as_spawn_gate_not_ready() {
    let root = temp_dir("spawn-gate-not-ready");
    let touched = root.join("touched");
    let script = root.join("app-qa.sh");
    write_executable_script(
        &script,
        &format!("#!/bin/sh\ntouch \"{}\"\n", touched.display()),
    );

    let mut handle =
        AppQaCliExecutor::new(&script).start(gate_job_context(&root, "req-gate-not-ready"));
    assert!(
        handle.wait_ready().await.is_some(),
        "the first ready byte is consumed"
    );
    assert!(
        handle.wait_ready().await.is_none(),
        "a gate whose ready signal is gone is not ready"
    );
    assert!(handle.process_identity.is_none());
    handle.release().await;
    let output = tokio::time::timeout(Duration::from_secs(5), handle.result)
        .await
        .expect("gated child exits without the go signal");
    assert!(
        !touched.exists(),
        "app-qa must not run when the gate never reported ready"
    );
    assert_eq!(output.verdict, QaVerdict::Blocked);
    assert_eq!(output.code.as_deref(), Some("infra_error"));
    assert_eq!(output.failed_step.as_deref(), Some("spawn_gate_not_ready"));

    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn cancel_requested_while_the_gate_waits_never_starts_app_qa() {
    let root = temp_dir("gate-cancel");
    let secret_token = "cds_gate_cancel_token_445566";
    let journal_dir = RunOptions::from_config_path(&root.join("config.json")).journal_dir;
    let state = Arc::new(Mutex::new(MockDeskState::new(secret_token)));
    {
        let mut st = state.lock().expect("lock");
        st.claimed_jobs
            .push_back(make_claimed_job("req-gate-cancel", "lease-gate-cancel"));
        st.heartbeat_mode = HeartbeatMode::CancelRequested;
        st.gate_journal_dir = Some(journal_dir);
    }
    let (base_url, srv) = spawn_mock_desk(Arc::clone(&state)).await;

    let touched = root.join("touched");
    let script = root.join("app-qa.sh");
    write_executable_script(
        &script,
        &format!("#!/bin/sh\ntouch \"{}\"\n", touched.display()),
    );

    let cfg = make_config(&base_url, secret_token);
    let mut opts = RunOptions::from_config_path(&root.join("config.json"));
    opts.once = true;
    opts.heartbeat_interval = Duration::from_secs(3600);
    let runner = QaNodeRunner::new(
        cfg,
        Arc::new(make_android_probe()),
        Arc::new(AppQaCliExecutor::new(&script)),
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
            request_id: "req-gate-cancel".to_string(),
            platform: "android".to_string(),
            attempt: 1,
            lease_id: "lease-gate-cancel".to_string(),
        }
    );
    let gate_process = state.lock().expect("lock").gate_process.clone();
    assert!(
        gate_process.is_some(),
        "the gate child must be started and journaled before cancel"
    );
    assert!(
        !gate_process.as_ref().is_some_and(verify_process_identity),
        "the gate child must be reaped before run_once returns"
    );
    assert!(
        !touched.exists(),
        "app-qa must not start once the server asked to cancel"
    );
    let st = state.lock().expect("lock");
    assert!(
        st.requests
            .iter()
            .any(|r| r.path == "/api/qa-node/jobs/req-gate-cancel/android/1/cancel-ack"),
        "cancel-ack must be posted"
    );
    assert_eq!(
        st.requests
            .iter()
            .filter(|r| r.path.ends_with("/heartbeat"))
            .count(),
        1,
        "only the gate recheck heartbeat may run; the cancel must not wait for a heartbeat tick"
    );
    assert!(
        !st.requests.iter().any(|r| r.path.ends_with("/report")),
        "cancelled attempt must not post report"
    );
    drop(st);

    srv.abort();
    let _ = fs::remove_dir_all(&root);
}

struct GateRun {
    outcome: RunOnceOutcome,
    ran: bool,
    requests: Vec<RecordedRequest>,
    journal: Vec<JournalState>,
    gate_process: Option<ProcessIdentity>,
    gate_alive_on_return: bool,
    recovered_after: usize,
    requests_after_recovery: usize,
}

impl GateRun {
    fn heartbeats(&self) -> usize {
        self.requests
            .iter()
            .filter(|r| r.path.ends_with("/heartbeat"))
            .count()
    }
}

async fn run_gate_job_with_heartbeat(tag: &str, mode: HeartbeatMode) -> GateRun {
    let root = temp_dir(tag);
    let secret_token = "cds_gate_heartbeat_token_778800";
    let journal_dir = RunOptions::from_config_path(&root.join("config.json")).journal_dir;
    let state = Arc::new(Mutex::new(MockDeskState::new(secret_token)));
    {
        let mut st = state.lock().expect("lock");
        st.claimed_jobs.push_back(make_claimed_job(
            &format!("req-{tag}"),
            &format!("lease-{tag}"),
        ));
        st.heartbeat_mode = mode;
        st.gate_journal_dir = Some(journal_dir.clone());
    }
    let (base_url, srv) = spawn_mock_desk(Arc::clone(&state)).await;
    let touched = root.join("touched");
    let script = root.join("app-qa.sh");
    write_executable_script(
        &script,
        &format!("#!/bin/sh\ntouch \"{}\"\n", touched.display()),
    );
    let make_runner = || {
        let mut opts = RunOptions::from_config_path(&root.join("config.json"));
        opts.once = true;
        opts.heartbeat_interval = Duration::from_millis(75);
        QaNodeRunner::new(
            make_config(&base_url, secret_token),
            Arc::new(make_android_probe()),
            Arc::new(AppQaCliExecutor::new(&script)),
            opts,
        )
        .expect("create runner")
    };
    let outcome = tokio::time::timeout(Duration::from_secs(10), make_runner().run_once())
        .await
        .expect("run_once finishes")
        .expect("run_once");
    let gate_process = state.lock().expect("lock").gate_process.clone();
    let gate_alive_on_return = gate_process.as_ref().is_some_and(verify_process_identity);
    let ran = touched.exists();
    let requests = state.lock().expect("lock").requests.clone();
    let recovered_after = make_runner()
        .recover_stale_journals()
        .await
        .expect("recover after the gate");
    let requests_after_recovery = state.lock().expect("lock").requests.len() - requests.len();
    srv.abort();
    let journal = JobJournal::new(journal_dir)
        .list_entries()
        .expect("list journal")
        .into_iter()
        .map(|e| e.state)
        .collect();
    let _ = fs::remove_dir_all(&root);
    GateRun {
        outcome,
        ran,
        requests,
        journal,
        gate_process,
        gate_alive_on_return,
        recovered_after,
        requests_after_recovery,
    }
}

fn assert_gate_withheld(tag: &str, run: &GateRun) {
    assert!(
        !run.ran,
        "{tag}: app-qa must not touch the device: {:?}",
        run.outcome
    );
    assert!(
        matches!(&run.outcome, RunOnceOutcome::Reported { verdict, .. } if verdict == "BLOCKED"),
        "{tag}: outcome {:?}",
        run.outcome
    );
    let report = run
        .requests
        .iter()
        .find(|r| r.path.ends_with("/report"))
        .unwrap_or_else(|| panic!("{tag}: the withheld run is reported"));
    assert_eq!(report.json()["code"], "infra_error", "{tag}");
    assert_eq!(
        report.json()["failedStep"],
        "lease_check_unavailable",
        "{tag}"
    );
    assert_eq!(run.heartbeats(), 3, "{tag}: the gate asks three times");
    assert!(
        !run.requests.iter().any(|r| r.path.ends_with("/cancel-ack")),
        "{tag}: nobody asked to cancel"
    );
    assert!(
        run.gate_process.is_some(),
        "{tag}: the gate child was started"
    );
    assert!(
        !run.gate_alive_on_return,
        "{tag}: the gate child is gone when run_once returns"
    );
}

#[tokio::test]
async fn gate_stays_closed_while_the_server_cannot_confirm_the_lease() {
    let run = run_gate_job_with_heartbeat("gate-503", HeartbeatMode::Unavailable503).await;
    assert_gate_withheld("gate-503", &run);
}

#[tokio::test]
async fn gate_lease_lost_closes_the_journal_without_a_report_or_cancel_ack() {
    for (tag, mode) in [
        ("gate-stale", HeartbeatMode::StaleLease409),
        (
            "gate-401",
            HeartbeatMode::Rejected(StatusCode::UNAUTHORIZED),
        ),
        ("gate-403", HeartbeatMode::Rejected(StatusCode::FORBIDDEN)),
    ] {
        let run = run_gate_job_with_heartbeat(tag, mode).await;
        assert!(!run.ran, "{tag}: app-qa must not start on a lost lease");
        assert_eq!(
            run.outcome,
            RunOnceOutcome::LeaseLost {
                request_id: format!("req-{tag}"),
                platform: "android".to_string(),
                attempt: 1,
                lease_id: format!("lease-{tag}"),
            },
            "{tag}"
        );
        assert_eq!(run.heartbeats(), 1, "{tag}: a lost lease is not retried");
        assert!(
            !run.requests
                .iter()
                .any(|r| r.path.ends_with("/report") || r.path.ends_with("/cancel-ack")),
            "{tag}: a lost lease leaves the attempt unknown on the server, so the node sends no result"
        );
        assert!(
            run.gate_process.is_some(),
            "{tag}: the gate child was started"
        );
        assert!(
            !run.gate_alive_on_return,
            "{tag}: the gate child is reaped before the journal closes"
        );
        assert_eq!(
            run.journal,
            vec![JournalState::Completed {
                lease_id: format!("lease-{tag}"),
                outcome: "lease_lost".to_string(),
            }],
            "{tag}"
        );
        assert_eq!(
            (run.recovered_after, run.requests_after_recovery),
            (0, 0),
            "{tag}: restart recovery leaves a lease_lost journal alone"
        );
    }
}

#[cfg(unix)]
#[tokio::test]
async fn gate_lease_lost_journal_write_failure_never_reports_interrupted_on_recovery() {
    for (tag, mode) in [
        ("gate-io-stale", HeartbeatMode::StaleLease409),
        (
            "gate-io-401",
            HeartbeatMode::Rejected(StatusCode::UNAUTHORIZED),
        ),
        (
            "gate-io-403",
            HeartbeatMode::Rejected(StatusCode::FORBIDDEN),
        ),
    ] {
        let root = temp_dir(tag);
        let secret_token = "cds_gate_journal_fail_token_9911";
        let journal_dir = RunOptions::from_config_path(&root.join("config.json")).journal_dir;
        let state = Arc::new(Mutex::new(MockDeskState::new(secret_token)));
        {
            let mut st = state.lock().expect("lock");
            st.claimed_jobs.push_back(make_claimed_job(
                &format!("req-{tag}"),
                &format!("lease-{tag}"),
            ));
            st.heartbeat_mode = mode;
            st.gate_journal_dir = Some(journal_dir.clone());
            st.lock_journal_dir_on_heartbeat = true;
        }
        let (base_url, srv) = spawn_mock_desk(Arc::clone(&state)).await;
        let touched = root.join("touched");
        let script = root.join("app-qa.sh");
        write_executable_script(
            &script,
            &format!("#!/bin/sh\ntouch \"{}\"\n", touched.display()),
        );
        let make_runner = || {
            let mut opts = RunOptions::from_config_path(&root.join("config.json"));
            opts.once = true;
            opts.heartbeat_interval = Duration::from_millis(75);
            QaNodeRunner::new(
                make_config(&base_url, secret_token),
                Arc::new(make_android_probe()),
                Arc::new(AppQaCliExecutor::new(&script)),
                opts,
            )
            .expect("create runner")
        };

        let first = tokio::time::timeout(Duration::from_secs(10), make_runner().run_once())
            .await
            .expect("run_once finishes");
        let _ = fs::set_permissions(&journal_dir, fs::Permissions::from_mode(0o700));
        assert!(
            matches!(first, Err(RunnerError::Journal(_))),
            "{tag}: expected journal write error after locking dir, got {first:?}"
        );
        assert!(
            !touched.exists(),
            "{tag}: app-qa must never run on gate lease loss"
        );
        let before_recovery: Vec<JournalState> = JobJournal::new(journal_dir.clone())
            .list_entries()
            .expect("list journal before recovery")
            .into_iter()
            .map(|e| e.state)
            .collect();
        assert!(
            matches!(before_recovery.as_slice(), [JournalState::Gated { .. }]),
            "{tag}: failed lease_lost close must leave Gated, not Started: {before_recovery:?}"
        );

        let recovered = make_runner()
            .recover_stale_journals()
            .await
            .expect("recover stale journals");
        assert_eq!(recovered, 1, "{tag}: recovery closes the Gated entry");
        let after_recovery: Vec<JournalState> = JobJournal::new(journal_dir)
            .list_entries()
            .expect("list journal after recovery")
            .into_iter()
            .map(|e| e.state)
            .collect();
        assert_eq!(
            after_recovery,
            vec![JournalState::Completed {
                lease_id: format!("lease-{tag}"),
                outcome: "lease_lost".to_string(),
            }],
            "{tag}: recovery closes journal as lease_lost"
        );
        let requests = state.lock().expect("lock").requests.clone();
        assert!(
            !requests
                .iter()
                .any(|r| r.path.ends_with("/report") || r.path.ends_with("/cancel-ack")),
            "{tag}: recovery after failed LeaseLost journal write must never send report or cancel-ack: {requests:?}"
        );

        srv.abort();
        let _ = fs::remove_dir_all(&root);
    }
}

#[cfg(unix)]
#[test]
fn verify_process_identity_ignores_unreaped_zombie_child() {
    let mut child = StdCommand::new("/bin/sh")
        .args(["-c", "printf r; IFS= read -r _"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .process_group(0)
        .spawn()
        .expect("spawn child");
    let pid = child.id();
    let mut ready = [0u8; 1];
    std::io::Read::read_exact(child.stdout.as_mut().expect("stdout"), &mut ready)
        .expect("read ready");
    let ident = capture_process_identity(pid).expect("live child identity");
    assert!(verify_process_identity(&ident), "live child must verify");

    drop(child.stdin.take());
    let deadline = std::time::Instant::now() + Duration::from_secs(3);
    let mut saw_zombie = false;
    while std::time::Instant::now() < deadline {
        if let Ok(out) = StdCommand::new("/bin/ps")
            .args(["-p", &pid.to_string(), "-o", "stat="])
            .env("LC_ALL", "C")
            .output()
        {
            let stat = String::from_utf8_lossy(&out.stdout).trim().to_string();
            if stat.starts_with('Z') || stat.starts_with('z') {
                saw_zombie = true;
                break;
            }
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(saw_zombie, "child must become zombie before wait");
    assert!(
        !verify_process_identity(&ident),
        "zombie child must not be treated as alive"
    );
    let _ = child.wait();
}

#[test]
fn run_once_exit_code_distinguishes_lease_lost_from_success_and_other_failures() {
    assert_eq!(run_once_exit_code(&RunOnceOutcome::Idle), 0);
    assert_eq!(
        run_once_exit_code(&RunOnceOutcome::Reported {
            request_id: "req-1".to_string(),
            platform: "android".to_string(),
            attempt: 1,
            lease_id: "lease-1".to_string(),
            verdict: "PASS".to_string(),
            artifacts_uploaded: 2,
        }),
        0
    );
    assert_eq!(
        run_once_exit_code(&RunOnceOutcome::HygieneBlocked {
            findings: Vec::new(),
        }),
        3
    );
    assert_eq!(
        run_once_exit_code(&RunOnceOutcome::ArtifactUploadFailed {
            request_id: "req-1".to_string(),
            platform: "android".to_string(),
            attempt: 1,
            lease_id: "lease-1".to_string(),
            failure: ArtifactUploadFailure {
                artifact_id: "summary.json".to_string(),
                status_code: 507,
                code: "insufficient_disk_space".to_string(),
                message: "full".to_string(),
            },
            reported_blocked: true,
        }),
        6
    );
    assert_eq!(
        run_once_exit_code(&RunOnceOutcome::LeaseLost {
            request_id: "req-1".to_string(),
            platform: "android".to_string(),
            attempt: 1,
            lease_id: "lease-1".to_string(),
        }),
        7
    );
}

#[test]
fn gate_lease_check_budget_stays_strictly_below_lease_ttl() {
    assert!(
        gate_lease_check_budget(DEFAULT_LEASE_TTL_MS) < Duration::from_millis(DEFAULT_LEASE_TTL_MS)
    );
    assert_eq!(
        gate_lease_check_budget(DEFAULT_LEASE_TTL_MS),
        Duration::from_secs(15)
    );
    assert_eq!(gate_lease_check_budget(1_000), Duration::from_millis(500));
    assert_eq!(gate_lease_check_budget(10_000), Duration::from_secs(5));
}

#[tokio::test]
async fn gate_lease_check_respects_total_time_budget_when_heartbeat_stalls() {
    let root = temp_dir("gate-hang");
    let secret_token = "cds_gate_hang_token_112233";
    let journal_dir = RunOptions::from_config_path(&root.join("config.json")).journal_dir;
    let state = Arc::new(Mutex::new(MockDeskState::new(secret_token)));
    {
        let mut st = state.lock().expect("lock");
        st.claimed_jobs
            .push_back(make_claimed_job("req-gate-hang", "lease-gate-hang"));
        st.heartbeat_mode = HeartbeatMode::Hang(Duration::from_secs(5));
        st.gate_journal_dir = Some(journal_dir);
    }
    let (base_url, srv) = spawn_mock_desk(Arc::clone(&state)).await;
    let touched = root.join("touched");
    let script = root.join("app-qa.sh");
    write_executable_script(
        &script,
        &format!("#!/bin/sh\ntouch \"{}\"\n", touched.display()),
    );
    let mut opts = RunOptions::from_config_path(&root.join("config.json"));
    opts.once = true;
    opts.lease_ttl_ms = 1_000;
    opts.heartbeat_interval = Duration::from_millis(75);
    let runner = QaNodeRunner::new(
        make_config(&base_url, secret_token),
        Arc::new(make_android_probe()),
        Arc::new(AppQaCliExecutor::new(&script)),
        opts,
    )
    .expect("create runner");

    let started = std::time::Instant::now();
    let outcome = tokio::time::timeout(Duration::from_secs(3), runner.run_once())
        .await
        .expect("bounded gate check must finish well before stalled heartbeat delay")
        .expect("run_once");
    let elapsed = started.elapsed();
    assert!(
        elapsed < Duration::from_secs(2),
        "gate check took {elapsed:?}, expected bounded wait under 2s"
    );
    assert!(!touched.exists(), "stalled gate must never run app-qa");
    assert!(
        matches!(outcome, RunOnceOutcome::Reported { ref verdict, .. } if verdict == "BLOCKED"),
        "expected withheld BLOCKED report, got {outcome:?}"
    );
    let st = state.lock().expect("lock");
    let report = st
        .requests
        .iter()
        .find(|r| r.path.ends_with("/report"))
        .expect("withheld report must be posted");
    assert_eq!(report.json()["code"], "infra_error");
    assert_eq!(report.json()["failedStep"], "lease_check_unavailable");
    drop(st);

    srv.abort();
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn gate_opens_only_on_an_ok_running_heartbeat_with_a_live_lease() {
    for (tag, body) in [
        ("gate-empty", json!({})),
        (
            "gate-not-ok",
            json!({ "ok": false, "state": "running", "leaseExpiresInMs": 60000 }),
        ),
        (
            "gate-unknown",
            json!({ "ok": true, "state": "unknown", "leaseExpiresInMs": 60000 }),
        ),
        (
            "gate-no-ttl",
            json!({ "ok": true, "state": "running", "leaseExpiresInMs": 0 }),
        ),
    ] {
        let run = run_gate_job_with_heartbeat(tag, HeartbeatMode::Body(body)).await;
        assert_gate_withheld(tag, &run);
    }
}

#[test]
fn curl_config_rejects_crlf_nul_and_invalid_content_type() {
    let tmp = temp_dir("curlcfg");
    let resp = tmp.join("resp.bin");

    assert!(
        build_curl_config(
            "https://desk.example.ts.net/api/health",
            "GET",
            30,
            &resp,
            Some("cds_valid_token"),
            Some("application/json"),
            None,
        )
        .is_ok()
    );

    assert!(
        build_curl_config(
            "https://desk.example.ts.net/api/health",
            "GET",
            30,
            &resp,
            Some("cds_bad\nurl = https://evil.example"),
            None,
            None,
        )
        .is_err()
    );
    assert!(
        build_curl_config(
            "https://desk.example.ts.net/api/health",
            "PUT",
            30,
            &resp,
            Some("cds_valid"),
            Some("image/png\r\nurl = https://evil.example"),
            None,
        )
        .is_err()
    );
    assert!(validate_content_type("image/png\nX-Inject: 1").is_err());
    assert!(validate_content_type("image/png; charset=utf-8").is_err());
    assert_eq!(
        validate_content_type("Image/PNG").expect("valid ct"),
        "image/png"
    );

    let shot_path = tmp.join("shot.png");
    fs::write(&shot_path, VALID_PNG).expect("write shot");
    let sha = "a".repeat(64);
    let summary = format!(
        r#"{{"$schema":"app-qa/summary/v2","runId":"dq-r-android-1","qaStatus":"PASS","builtCommitSha":"abc","artifactSha256":"{sha}","installedSha256":"{sha}","tests":[{{"id":"t1","qaStatus":"PASS"}}],"artifacts":[{{"relPath":"shot.png","path":"shot.png","contentType":"image/png\nurl = https://evil.example"}}]}}"#
    );
    let job = QaJobContext {
        request_id: "r".to_string(),
        project_id: "p".to_string(),
        af_run: "run".to_string(),
        platform: "android".to_string(),
        attempt: 1,
        lease_id: "l".to_string(),
        commit_sha: "abc".to_string(),
        suite_id: "smoke".to_string(),
        suite_version: "v1".to_string(),
        app_qa_run_id: "dq-r-android-1".to_string(),
        device_id: "dev".to_string(),
        device_name: "dev".to_string(),
        os_version: None,
        required_test_ids: vec!["t1".to_string()],
        expected_artifact_sha256: None,
        result_json_path: tmp.join("summary.json"),
    };
    let parsed = parse_app_qa_summary_v2(&summary, &job);
    let shot = parsed
        .artifacts
        .iter()
        .find(|a| a.rel_path == "shot.png")
        .expect("shot artifact");
    assert_eq!(shot.content_type, "image/png");

    let _ = fs::remove_dir_all(&tmp);
}

#[tokio::test]
async fn executor_allowlist_env_and_suite_id_validation() {
    assert!(validate_suite_id("smoke").is_ok());
    assert!(validate_suite_id("ios.v2_suite-1").is_ok());
    assert!(validate_suite_id("-evil").is_err());
    assert!(validate_suite_id("--flag").is_err());
    assert!(validate_suite_id("../escape").is_err());
    assert!(validate_suite_id("").is_err());

    let root = temp_dir("envallow");
    let env_dump = root.join("child-env.txt");
    let script_path = root.join("dump-env.sh");
    let script = format!("#!/bin/sh\nenv > \"{}\"\n", env_dump.display());
    write_executable_script(&script_path, &script);

    let bad_job = QaJobContext {
        request_id: "req-env".to_string(),
        project_id: "p".to_string(),
        af_run: "run".to_string(),
        platform: "android".to_string(),
        attempt: 1,
        lease_id: "lease".to_string(),
        commit_sha: "abc".to_string(),
        suite_id: "--inject-flag".to_string(),
        suite_version: "v1".to_string(),
        app_qa_run_id: "dq-req-env-android-1".to_string(),
        device_id: "emu".to_string(),
        device_name: "Pixel".to_string(),
        os_version: None,
        required_test_ids: vec!["t1".to_string()],
        expected_artifact_sha256: None,
        result_json_path: root.join("summary.json"),
    };
    let exec = AppQaCliExecutor::new(&script_path);
    let bad_out = exec.start(bad_job).result.await;
    assert_eq!(bad_out.verdict, QaVerdict::Blocked);
    assert_eq!(bad_out.code.as_deref(), Some("invalid_suite_id"));
    assert!(!env_dump.exists(), "invalid suite_id must not spawn child");

    let good_job = QaJobContext {
        request_id: "req-env".to_string(),
        project_id: "p".to_string(),
        af_run: "run".to_string(),
        platform: "android".to_string(),
        attempt: 1,
        lease_id: "lease".to_string(),
        commit_sha: "abc".to_string(),
        suite_id: "smoke".to_string(),
        suite_version: "v1".to_string(),
        app_qa_run_id: "dq-req-env-android-1".to_string(),
        device_id: "emu".to_string(),
        device_name: "Pixel".to_string(),
        os_version: None,
        required_test_ids: vec!["t1".to_string()],
        expected_artifact_sha256: None,
        result_json_path: root.join("summary.json"),
    };
    let mut good_handle = exec.start(good_job);
    let _ = good_handle.wait_ready().await;
    good_handle.release().await;
    let _ = good_handle.result.await;
    let dumped = fs::read_to_string(&env_dump).expect("read child env");
    for line in dumped.lines() {
        let Some((k, _)) = line.split_once('=') else {
            continue;
        };
        assert!(
            matches!(
                k,
                "PATH"
                    | "HOME"
                    | "LANG"
                    | "TMPDIR"
                    | "DEVELOPER_DIR"
                    | "ANDROID_HOME"
                    | "ANDROID_SDK_ROOT"
                    | "JAVA_HOME"
                    | "PWD"
                    | "SHLVL"
                    | "_"
            ),
            "unexpected non-allowlisted env var leaked to app-qa child: {k}"
        );
    }

    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn loopback_only_http_validation_and_zero_devices_idle_without_claim() {
    assert!(validate_desk_url("http://127.0.0.1:4317").is_ok());
    assert!(validate_desk_url("http://localhost:4317").is_ok());
    assert!(validate_desk_url("http://[::1]:4317").is_ok());
    assert!(validate_desk_url("https://desk.example.ts.net").is_ok());
    assert!(validate_desk_url("http://192.168.1.50:4317").is_err());
    assert!(validate_desk_url("http://desk.example.ts.net").is_err());

    let root = temp_dir("zerodev");
    let secret_token = "cds_zerodev_token_444";
    let state = Arc::new(Mutex::new(MockDeskState::new(secret_token)));
    state
        .lock()
        .expect("lock")
        .claimed_jobs
        .push_back(make_claimed_job("req-no-dev", "lease-no-dev"));
    let (base_url, srv) = spawn_mock_desk(Arc::clone(&state)).await;

    let empty_probe = FakeDeviceProbe::with_devices(DeviceProbeResult::default());
    let calls = Arc::new(AtomicUsize::new(0));
    let fake_exec = Arc::new(CountingExecutor {
        calls: Arc::clone(&calls),
        output: ExecutionOutput {
            verdict: QaVerdict::Blocked,
            code: None,
            built_commit_sha: None,
            checkout_sha: None,
            artifact_sha256: None,
            installed_sha256: None,
            app_qa_run_id: None,
            device_id: None,
            device_name: None,
            os_version: None,
            devices: Vec::new(),
            required_test_ids: Vec::new(),
            tests: Vec::new(),
            failed_step: None,
            artifacts: Vec::new(),
        },
    });

    let cfg = make_config(&base_url, secret_token);
    let opts = RunOptions::from_config_path(&root.join("config.json"));
    let runner = QaNodeRunner::new(cfg, Arc::new(empty_probe), fake_exec, opts).expect("runner");
    let outcome = runner.run_once().await.expect("run_once");
    assert_eq!(outcome, RunOnceOutcome::Idle);
    assert_eq!(calls.load(Ordering::SeqCst), 0);

    let st = state.lock().expect("lock");
    assert!(
        !st.requests.iter().any(|r| r.path == "/api/qa-node/claim"),
        "runner must not claim jobs when 0 matching devices are available"
    );

    srv.abort();
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn system_probe_timeout_symlink_and_codesign_fail_closed() {
    let root = temp_dir("sysprobe");
    let ssh_dir = root.join("ssh");
    fs::create_dir_all(&ssh_dir).expect("mkdir ssh");
    let target_file = root.join("external-key");
    fs::write(&target_file, b"placeholder").expect("write target");

    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(&target_file, ssh_dir.join("id_ed25519"))
            .expect("create symlink");
        let finding = check_ssh_dir_private_key_names(&ssh_dir);
        assert!(
            finding.is_some(),
            "symlinked ssh private key must be detected by name"
        );
    }

    let slow_security = root.join("slow-security.sh");
    write_executable_script(&slow_security, "#!/bin/sh\nsleep 5\n");
    let missing_bin = root.join("does-not-exist-bin");
    let probe_timeout = SystemDeviceProbe {
        ssh_dir_override: Some(root.join("empty-ssh")),
        probe_timeout: Duration::from_millis(80),
        adb_bin: slow_security.clone(),
        xcrun_bin: missing_bin.clone(),
        ssh_add_bin: missing_bin.clone(),
        security_bin: slow_security,
        gh_bin: missing_bin.clone(),
    };

    let dev_res = tokio::time::timeout(Duration::from_secs(2), probe_timeout.probe_devices())
        .await
        .expect("device probe must respect timeout");
    assert!(dev_res.warnings.iter().any(|w| w.contains("timed out")));

    let hyg_res = tokio::time::timeout(Duration::from_secs(2), probe_timeout.probe_hygiene())
        .await
        .expect("hygiene probe must respect timeout");
    assert!(!hyg_res.clean);
    assert!(
        hyg_res
            .findings
            .iter()
            .any(|f| f.check == "codesigning_identity")
    );

    let fail_security = root.join("fail-security.sh");
    write_executable_script(&fail_security, "#!/bin/sh\nexit 1\n");
    let probe_fail_closed = SystemDeviceProbe {
        ssh_dir_override: Some(root.join("empty-ssh")),
        probe_timeout: Duration::from_secs(2),
        adb_bin: missing_bin.clone(),
        xcrun_bin: missing_bin.clone(),
        ssh_add_bin: missing_bin.clone(),
        security_bin: fail_security,
        gh_bin: missing_bin,
    };
    let hyg_fail = probe_fail_closed.probe_hygiene().await;
    assert!(!hyg_fail.clean);
    assert!(
        hyg_fail
            .findings
            .iter()
            .any(|f| f.check == "codesigning_identity")
    );

    let ten_id_security = root.join("ten-identities-security.sh");
    write_executable_script(
        &ten_id_security,
        "#!/bin/sh\nprintf '     10 valid identities found\\n'\nexit 0\n",
    );
    let probe_ten_identities = SystemDeviceProbe {
        ssh_dir_override: Some(root.join("empty-ssh")),
        probe_timeout: Duration::from_secs(2),
        adb_bin: root.join("does-not-exist-bin"),
        xcrun_bin: root.join("does-not-exist-bin"),
        ssh_add_bin: root.join("does-not-exist-bin"),
        security_bin: ten_id_security,
        gh_bin: root.join("does-not-exist-bin"),
    };
    let hyg_ten = probe_ten_identities.probe_hygiene().await;
    assert!(
        !hyg_ten.clean,
        "10 valid identities found must NOT match 0 valid identities found"
    );
    assert!(
        hyg_ten
            .findings
            .iter()
            .any(|f| f.check == "codesigning_identity")
    );

    let secret_token = "cds_ten_id_token_999";
    let state = Arc::new(Mutex::new(MockDeskState::new(secret_token)));
    state
        .lock()
        .expect("lock")
        .claimed_jobs
        .push_back(make_claimed_job("req-ten-id", "lease-ten-id"));
    let (base_url, srv) = spawn_mock_desk(Arc::clone(&state)).await;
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
            app_qa_run_id: None,
            device_id: None,
            device_name: None,
            os_version: None,
            devices: Vec::new(),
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
    let runner =
        QaNodeRunner::new(cfg, Arc::new(probe_ten_identities), fake_exec, opts).expect("runner");
    let outcome = runner.run_once().await.expect("run_once");
    assert!(matches!(outcome, RunOnceOutcome::HygieneBlocked { .. }));
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    assert!(
        !state
            .lock()
            .expect("lock")
            .requests
            .iter()
            .any(|r| r.path == "/api/qa-node/claim"),
        "10 valid identities must block before claim"
    );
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

fn report_err(status: StatusCode, code: &str, message: &str) -> ReportResponse {
    ReportResponse::Error {
        status,
        code: code.to_string(),
        message: message.to_string(),
    }
}

fn sample_blocked_report(lease_id: &str) -> ReportAttemptRequest {
    ReportAttemptRequest {
        lease_id: lease_id.to_string(),
        node_id: "mac-qa-01".to_string(),
        af_run: None,
        verdict: "BLOCKED".to_string(),
        code: Some("interrupted".to_string()),
        reason_code: Some("interrupted".to_string()),
        built_commit_sha: None,
        checkout_sha: None,
        artifact_sha256: None,
        installed_sha256: None,
        app_qa_run_id: None,
        device_id: None,
        device_name: None,
        os_version: None,
        devices: Vec::new(),
        required_test_ids: Vec::new(),
        tests: Vec::new(),
        failed_step: Some("recovered_interrupted_attempt".to_string()),
        result_sha256: Some("d".repeat(64)),
    }
}

#[tokio::test]
async fn recovery_report_closes_immediately_on_409_qa_request_not_active_without_retrying() {
    let root = temp_dir("rec-not-active");
    let secret_token = "cds_rec_not_active_token_1508";
    let state = Arc::new(Mutex::new(MockDeskState::new(secret_token)));
    {
        let mut st = state.lock().expect("lock");
        for _ in 0..3 {
            st.report_responses.push_back(report_err(
                StatusCode::CONFLICT,
                "qa_request_not_active",
                "QA request is closed",
            ));
        }
    }
    let (base_url, srv) = spawn_mock_desk(Arc::clone(&state)).await;

    let cfg_path = root.join("config.json");
    let opts = RunOptions::from_config_path(&cfg_path);
    let journal = JobJournal::new(opts.journal_dir.clone());

    let entries = [
        JournalEntry {
            request_id: "req-na-starting".to_string(),
            platform: "android".to_string(),
            attempt: 1,
            app_qa_run_id: "dq-req-na-starting-android-1".to_string(),
            reserved_at: "2026-12-16T00:00:00.000Z".to_string(),
            updated_at: "2026-12-16T00:00:01.000Z".to_string(),
            state: JournalState::Starting {
                lease_id: "lease-na-starting".to_string(),
            },
        },
        JournalEntry {
            request_id: "req-na-started".to_string(),
            platform: "android".to_string(),
            attempt: 1,
            app_qa_run_id: "dq-req-na-started-android-1".to_string(),
            reserved_at: "2026-12-16T00:00:00.000Z".to_string(),
            updated_at: "2026-12-16T00:00:01.000Z".to_string(),
            state: JournalState::Started {
                lease_id: "lease-na-started".to_string(),
                process: None,
            },
        },
        JournalEntry {
            request_id: "req-na-reporting".to_string(),
            platform: "android".to_string(),
            attempt: 1,
            app_qa_run_id: "dq-req-na-reporting-android-1".to_string(),
            reserved_at: "2026-12-16T00:00:00.000Z".to_string(),
            updated_at: "2026-12-16T00:00:01.000Z".to_string(),
            state: JournalState::Reporting {
                lease_id: "lease-na-reporting".to_string(),
                body: Box::new(sample_blocked_report("lease-na-reporting")),
                result_sha256: "d".repeat(64),
                client_error_retries: 0,
            },
        },
    ];
    for entry in &entries {
        journal.reserve_exclusive(entry).expect("seed journal");
    }

    let fake_exec = Arc::new(CountingExecutor {
        calls: Arc::new(AtomicUsize::new(0)),
        output: blocked_output(),
    });
    let runner = QaNodeRunner::new(
        make_config(&base_url, secret_token),
        Arc::new(make_android_probe()),
        fake_exec,
        opts,
    )
    .expect("create runner");

    assert_eq!(
        runner.recover_stale_journals().await.expect("first pass"),
        3,
        "all three entries must close on first 409 qa_request_not_active"
    );
    for (request_id, lease_id) in [
        ("req-na-starting", "lease-na-starting"),
        ("req-na-started", "lease-na-started"),
        ("req-na-reporting", "lease-na-reporting"),
    ] {
        assert_eq!(
            journal_state_of(&journal, request_id),
            JournalState::Completed {
                lease_id: lease_id.to_string(),
                outcome: "report_terminal".to_string(),
            }
        );
    }

    assert_eq!(
        runner.recover_stale_journals().await.expect("second pass"),
        0,
        "closed entries must not be retried"
    );
    let st = state.lock().expect("lock");
    for request_id in ["req-na-starting", "req-na-started", "req-na-reporting"] {
        let count = st
            .requests
            .iter()
            .filter(|r| r.path == format!("/api/qa-node/jobs/{request_id}/android/1/report"))
            .count();
        assert_eq!(count, 1, "{request_id} must be reported exactly once");
    }
    drop(st);

    srv.abort();
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn live_report_and_artifact_blocked_report_close_on_409_qa_request_not_active() {
    let root = temp_dir("live-not-active");
    let secret_token = "cds_live_not_active_token_1508";
    let state = Arc::new(Mutex::new(MockDeskState::new(secret_token)));
    {
        let mut st = state.lock().expect("lock");
        st.claimed_jobs
            .push_back(make_claimed_job("req-live-na", "lease-live-na"));
        st.report_responses.push_back(report_err(
            StatusCode::CONFLICT,
            "qa_request_not_active",
            "QA request is closed",
        ));
    }
    let (base_url, srv) = spawn_mock_desk(Arc::clone(&state)).await;

    let cfg_path = root.join("config.json");
    let mut opts = RunOptions::from_config_path(&cfg_path);
    opts.once = true;
    let journal = JobJournal::new(opts.journal_dir.clone());
    let fake_exec = Arc::new(CountingExecutor {
        calls: Arc::new(AtomicUsize::new(0)),
        output: blocked_output(),
    });
    let runner = QaNodeRunner::new(
        make_config(&base_url, secret_token),
        Arc::new(make_android_probe()),
        fake_exec,
        opts,
    )
    .expect("create runner");

    let outcome = runner
        .run_once()
        .await
        .expect("409 qa_request_not_active must settle cleanly");
    assert_eq!(
        outcome,
        RunOnceOutcome::Cancelled {
            request_id: "req-live-na".to_string(),
            platform: "android".to_string(),
            attempt: 1,
            lease_id: "lease-live-na".to_string(),
        }
    );
    assert_eq!(
        journal_state_of(&journal, "req-live-na"),
        JournalState::Completed {
            lease_id: "lease-live-na".to_string(),
            outcome: "report_terminal".to_string(),
        }
    );
    assert_eq!(runner.recover_stale_journals().await.expect("recover"), 0);

    {
        let mut st = state.lock().expect("lock");
        st.artifact_mode = ArtifactMode::StorageFull507;
        st.claimed_jobs
            .push_back(make_claimed_job("req-art-na", "lease-art-na"));
        st.report_responses.push_back(report_err(
            StatusCode::CONFLICT,
            "qa_request_not_active",
            "QA request is closed",
        ));
    }
    let mut art_opts = RunOptions::from_config_path(&cfg_path);
    art_opts.once = true;
    let mut art_output = blocked_output();
    art_output.artifacts.push(ProducedArtifact {
        rel_path: "shot.png".to_string(),
        content_type: "image/png".to_string(),
        bytes: VALID_PNG.to_vec(),
    });
    let art_runner = QaNodeRunner::new(
        make_config(&base_url, secret_token),
        Arc::new(make_android_probe()),
        Arc::new(CountingExecutor {
            calls: Arc::new(AtomicUsize::new(0)),
            output: art_output,
        }),
        art_opts,
    )
    .expect("create art runner");
    let art_outcome = art_runner.run_once().await.expect("art run_once");
    assert!(matches!(
        art_outcome,
        RunOnceOutcome::ArtifactUploadFailed {
            reported_blocked: false,
            ..
        }
    ));
    assert_eq!(
        journal_state_of(&journal, "req-art-na"),
        JournalState::Completed {
            lease_id: "lease-art-na".to_string(),
            outcome: "report_terminal".to_string(),
        }
    );
    assert_eq!(
        art_runner.recover_stale_journals().await.expect("recover"),
        0
    );

    let st = state.lock().expect("lock");
    for req_id in ["req-live-na", "req-art-na"] {
        let count = st
            .requests
            .iter()
            .filter(|r| r.path == format!("/api/qa-node/jobs/{req_id}/android/1/report"))
            .count();
        assert_eq!(count, 1, "{req_id} must not be retried after closure");
    }
    drop(st);

    srv.abort();
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn recovery_report_caps_non_terminal_4xx_and_preserves_transient_retries() {
    assert_eq!(RECOVERY_REPORT_4XX_MAX_ATTEMPTS, 3);
    let root = temp_dir("rec-4xx-cap");
    let secret_token = "cds_rec_4xx_cap_token_1508";
    let state = Arc::new(Mutex::new(MockDeskState::new(secret_token)));
    {
        let mut st = state.lock().expect("lock");
        st.report_responses = VecDeque::from([
            report_err(
                StatusCode::CONFLICT,
                "report_target_mismatch",
                "target mismatch",
            ),
            report_err(
                StatusCode::SERVICE_UNAVAILABLE,
                "unavailable",
                "transient 503",
            ),
            report_err(
                StatusCode::TOO_MANY_REQUESTS,
                "rate_limited",
                "transient 429",
            ),
            report_err(
                StatusCode::REQUEST_TIMEOUT,
                "request_timeout",
                "transient 408",
            ),
            report_err(
                StatusCode::BAD_REQUEST,
                "invalid_request",
                "malformed payload",
            ),
            report_err(
                StatusCode::NOT_FOUND,
                "qa_attempt_not_found",
                "attempt removed",
            ),
        ]);
    }
    let (base_url, srv) = spawn_mock_desk(Arc::clone(&state)).await;

    let cfg_path = root.join("config.json");
    let opts = RunOptions::from_config_path(&cfg_path);
    let journal = JobJournal::new(opts.journal_dir.clone());
    fs::create_dir_all(&opts.journal_dir).expect("mkdir journal");
    let legacy_reporting_json = json!({
        "requestId": "req-4xx-cap",
        "platform": "android",
        "attempt": 1,
        "appQaRunId": "dq-req-4xx-cap-android-1",
        "reservedAt": "2026-12-16T00:00:00.000Z",
        "updatedAt": "2026-12-16T00:00:01.000Z",
        "state": "reporting",
        "lease_id": "lease-4xx-cap",
        "body": sample_blocked_report("lease-4xx-cap"),
        "result_sha256": "d".repeat(64)
    });
    fs::write(
        journal
            .entry_path("req-4xx-cap", "android", 1)
            .expect("entry path"),
        serde_json::to_vec_pretty(&legacy_reporting_json).expect("serialize legacy json"),
    )
    .expect("write legacy reporting journal");

    let fake_exec = Arc::new(CountingExecutor {
        calls: Arc::new(AtomicUsize::new(0)),
        output: blocked_output(),
    });
    let runner = QaNodeRunner::new(
        make_config(&base_url, secret_token),
        Arc::new(make_android_probe()),
        Arc::clone(&fake_exec) as Arc<dyn QaExecutor>,
        opts,
    )
    .expect("create runner");

    assert_eq!(runner.recover_stale_journals().await.expect("409 #1"), 0);
    assert!(matches!(
        journal_state_of(&journal, "req-4xx-cap"),
        JournalState::Reporting {
            client_error_retries: 1,
            ..
        }
    ));

    for label in ["503", "429", "408"] {
        assert_eq!(
            runner.recover_stale_journals().await.expect(label),
            0,
            "{label} must stay pending"
        );
        assert!(
            matches!(
                journal_state_of(&journal, "req-4xx-cap"),
                JournalState::Reporting {
                    client_error_retries: 1,
                    ..
                }
            ),
            "{label} must not increment 4xx retry count"
        );
    }

    assert_eq!(runner.recover_stale_journals().await.expect("400 #2"), 0);
    assert!(matches!(
        journal_state_of(&journal, "req-4xx-cap"),
        JournalState::Reporting {
            client_error_retries: 2,
            ..
        }
    ));

    assert_eq!(
        runner.recover_stale_journals().await.expect("404 #3 cap"),
        1,
        "third non-terminal 4xx must close the journal"
    );
    assert_eq!(
        journal_state_of(&journal, "req-4xx-cap"),
        JournalState::Completed {
            lease_id: "lease-4xx-cap".to_string(),
            outcome: "report_rejected_4xx".to_string(),
        }
    );

    assert_eq!(
        runner.recover_stale_journals().await.expect("after cap"),
        0,
        "exhausted 4xx entry must never retry again"
    );
    let sent_before_extra = state
        .lock()
        .expect("lock")
        .requests
        .iter()
        .filter(|r| r.path == "/api/qa-node/jobs/req-4xx-cap/android/1/report")
        .count();
    assert_eq!(sent_before_extra, 6);

    let ok_on_third = JournalEntry {
        request_id: "req-4xx-recovers".to_string(),
        platform: "android".to_string(),
        attempt: 1,
        app_qa_run_id: "dq-req-4xx-recovers-android-1".to_string(),
        reserved_at: "2026-12-16T00:00:00.000Z".to_string(),
        updated_at: "2026-12-16T00:00:01.000Z".to_string(),
        state: JournalState::Reporting {
            lease_id: "lease-4xx-recovers".to_string(),
            body: Box::new(sample_blocked_report("lease-4xx-recovers")),
            result_sha256: "d".repeat(64),
            client_error_retries: 0,
        },
    };
    journal
        .reserve_exclusive(&ok_on_third)
        .expect("seed recovering entry");
    {
        let mut st = state.lock().expect("lock");
        st.report_responses = VecDeque::from([
            report_err(StatusCode::CONFLICT, "evidence_missing", "missing file"),
            report_err(
                StatusCode::FORBIDDEN,
                "qa_node_scope_mismatch",
                "scope pending",
            ),
            ReportResponse::Ok,
        ]);
    }
    assert_eq!(runner.recover_stale_journals().await.expect("try 1"), 0);
    assert_eq!(runner.recover_stale_journals().await.expect("try 2"), 0);
    assert_eq!(runner.recover_stale_journals().await.expect("try 3 ok"), 1);
    assert_eq!(
        journal_state_of(&journal, "req-4xx-recovers"),
        JournalState::Completed {
            lease_id: "lease-4xx-recovers".to_string(),
            outcome: "reported".to_string(),
        }
    );

    let auth_exhausted = JournalEntry {
        request_id: "req-4xx-auth".to_string(),
        platform: "android".to_string(),
        attempt: 1,
        app_qa_run_id: "dq-req-4xx-auth-android-1".to_string(),
        reserved_at: "2026-12-16T00:00:00.000Z".to_string(),
        updated_at: "2026-12-16T00:00:01.000Z".to_string(),
        state: JournalState::Reporting {
            lease_id: "lease-4xx-auth".to_string(),
            body: Box::new(sample_blocked_report("lease-4xx-auth")),
            result_sha256: "d".repeat(64),
            client_error_retries: 0,
        },
    };
    journal
        .reserve_exclusive(&auth_exhausted)
        .expect("seed auth entry");
    {
        let mut st = state.lock().expect("lock");
        st.report_responses = VecDeque::from([
            report_err(StatusCode::UNAUTHORIZED, "unauthorized", "revoked"),
            report_err(StatusCode::FORBIDDEN, "lease_owner_mismatch", "wrong node"),
            report_err(
                StatusCode::UNPROCESSABLE_ENTITY,
                "invalid_summary_json",
                "bad summary",
            ),
        ]);
    }
    assert_eq!(runner.recover_stale_journals().await.expect("auth 1"), 0);
    assert_eq!(runner.recover_stale_journals().await.expect("auth 2"), 0);
    assert_eq!(runner.recover_stale_journals().await.expect("auth 3"), 1);
    assert_eq!(
        journal_state_of(&journal, "req-4xx-auth"),
        JournalState::Completed {
            lease_id: "lease-4xx-auth".to_string(),
            outcome: "report_rejected_4xx".to_string(),
        }
    );
    assert_eq!(runner.recover_stale_journals().await.expect("auth 4"), 0);
    assert_eq!(
        state
            .lock()
            .expect("lock")
            .requests
            .iter()
            .filter(|r| r.path == "/api/qa-node/jobs/req-4xx-auth/android/1/report")
            .count(),
        3
    );

    srv.abort();
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn live_report_non_terminal_4xx_counts_toward_recovery_retry_cap() {
    let root = temp_dir("live-4xx-cap");
    let secret_token = "cds_live_4xx_cap_token_1508";
    let state = Arc::new(Mutex::new(MockDeskState::new(secret_token)));
    {
        let mut st = state.lock().expect("lock");
        st.claimed_jobs
            .push_back(make_claimed_job("req-live-4xx", "lease-live-4xx"));
        for _ in 0..3 {
            st.report_responses.push_back(report_err(
                StatusCode::CONFLICT,
                "report_target_mismatch",
                "device mismatch",
            ));
        }
    }
    let (base_url, srv) = spawn_mock_desk(Arc::clone(&state)).await;

    let cfg_path = root.join("config.json");
    let mut opts = RunOptions::from_config_path(&cfg_path);
    opts.once = true;
    let journal = JobJournal::new(opts.journal_dir.clone());
    let runner = QaNodeRunner::new(
        make_config(&base_url, secret_token),
        Arc::new(make_android_probe()),
        Arc::new(CountingExecutor {
            calls: Arc::new(AtomicUsize::new(0)),
            output: blocked_output(),
        }),
        opts,
    )
    .expect("create runner");

    let err = runner
        .run_once()
        .await
        .expect_err("non-terminal 4xx on live report must return error");
    assert!(matches!(
        err,
        RunnerError::Client(ClientError::HttpStatus { status: 409, .. })
    ));
    assert!(matches!(
        journal_state_of(&journal, "req-live-4xx"),
        JournalState::Reporting {
            client_error_retries: 1,
            ..
        }
    ));

    assert_eq!(runner.recover_stale_journals().await.expect("rec 1"), 0);
    assert!(matches!(
        journal_state_of(&journal, "req-live-4xx"),
        JournalState::Reporting {
            client_error_retries: 2,
            ..
        }
    ));

    assert_eq!(runner.recover_stale_journals().await.expect("rec 2"), 1);
    assert_eq!(
        journal_state_of(&journal, "req-live-4xx"),
        JournalState::Completed {
            lease_id: "lease-live-4xx".to_string(),
            outcome: "report_rejected_4xx".to_string(),
        }
    );

    assert_eq!(runner.recover_stale_journals().await.expect("rec 3"), 0);
    assert_eq!(
        state
            .lock()
            .expect("lock")
            .requests
            .iter()
            .filter(|r| r.path == "/api/qa-node/jobs/req-live-4xx/android/1/report")
            .count(),
        3,
        "live + recovery must total exactly 3 attempts"
    );

    srv.abort();
    let _ = fs::remove_dir_all(&root);
}

#[cfg(unix)]
struct PgidDropGuard {
    pgid: Option<u32>,
    leader_identity: Option<ProcessIdentity>,
}

#[cfg(unix)]
impl PgidDropGuard {
    fn new(pgid: u32) -> Self {
        Self {
            pgid: Some(pgid),
            leader_identity: None,
        }
    }

    fn with_identity(identity: ProcessIdentity) -> Self {
        Self {
            pgid: Some(identity.pgid),
            leader_identity: Some(identity),
        }
    }

    fn set_identity(&mut self, identity: ProcessIdentity) {
        self.leader_identity = Some(identity);
    }

    fn disarm(&mut self) {
        self.pgid = None;
    }

    fn is_reused_by_other(&self, pgid: u32) -> bool {
        self.leader_identity.as_ref().is_some_and(|ident| {
            matches!(
                capture_process_identity(pgid),
                Some(live) if live != *ident
            )
        })
    }

    fn kill_and_wait_gone(&mut self) {
        let Some(pgid) = self.pgid.take() else {
            return;
        };
        if !is_safe_child_pgid(pgid) || self.is_reused_by_other(pgid) {
            return;
        }
        let target = format!("-{pgid}");
        let _ = StdCommand::new("/bin/kill")
            .args(["-KILL", "--", target.as_str()])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
        let deadline = std::time::Instant::now() + Duration::from_secs(3);
        while is_process_group_alive(pgid) && std::time::Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(
            !is_process_group_alive(pgid),
            "process group {pgid} must be gone after SIGKILL"
        );
    }
}

#[cfg(unix)]
impl Drop for PgidDropGuard {
    fn drop(&mut self) {
        let Some(pgid) = self.pgid.take() else {
            return;
        };
        if !is_safe_child_pgid(pgid) || self.is_reused_by_other(pgid) {
            return;
        }
        let target = format!("-{pgid}");
        let _ = StdCommand::new("/bin/kill")
            .args(["-KILL", "--", target.as_str()])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
}

#[cfg(unix)]
fn spawn_orphaned_member_process_group() -> (ProcessIdentity, PgidDropGuard) {
    let mut cmd = StdCommand::new("/bin/sh");
    cmd.args([
        "-c",
        "/bin/sleep 30 </dev/null >/dev/null 2>&1 & printf r; IFS= read -r _",
    ])
    .stdin(Stdio::piped())
    .stdout(Stdio::piped())
    .stderr(Stdio::null())
    .process_group(0);
    let mut child = cmd.spawn().expect("spawn orphaned-member leader");
    let pgid = child.id();
    let mut guard = PgidDropGuard::new(pgid);
    let mut ready = [0u8; 1];
    std::io::Read::read_exact(child.stdout.as_mut().expect("stdout"), &mut ready)
        .expect("read ready byte");
    assert_eq!(ready[0], b'r');
    let identity = capture_process_identity(pgid).expect("capture leader identity");
    guard.set_identity(identity.clone());
    drop(child.stdin.take());
    let _ = child.wait();
    assert!(
        capture_process_identity(pgid).is_none(),
        "leader pid must be gone after exit and wait"
    );
    assert!(
        is_process_group_alive(pgid),
        "orphaned member must keep process group alive"
    );
    (identity, guard)
}

#[cfg(unix)]
#[tokio::test]
async fn started_recovery_withholds_interrupted_report_while_process_group_is_still_alive() {
    let root = temp_dir("reap-fail-started");
    let secret_token = "cds_reap_fail_started_token_1509";
    let state = Arc::new(Mutex::new(MockDeskState::new(secret_token)));
    state
        .lock()
        .expect("lock")
        .claimed_jobs
        .push_back(make_claimed_job("req-next-android", "lease-next-android"));
    let (base_url, srv) = spawn_mock_desk(Arc::clone(&state)).await;

    let (identity, mut guard) = spawn_orphaned_member_process_group();

    let cfg_path = root.join("config.json");
    let mut opts = RunOptions::from_config_path(&cfg_path);
    opts.once = true;
    let journal = JobJournal::new(opts.journal_dir.clone());
    let entry = JournalEntry {
        request_id: "req-unreaped-started".to_string(),
        platform: "android".to_string(),
        attempt: 1,
        app_qa_run_id: "dq-req-unreaped-started-android-1".to_string(),
        reserved_at: "2026-12-03T00:00:00.000Z".to_string(),
        updated_at: "2026-12-03T00:00:01.000Z".to_string(),
        state: JournalState::Started {
            lease_id: "lease-unreaped-started".to_string(),
            process: Some(identity),
        },
    };
    journal
        .reserve_exclusive(&entry)
        .expect("seed started journal");

    let mut cfg = make_config(&base_url, secret_token);
    cfg.platforms = vec!["android".to_string()];
    let runner = QaNodeRunner::new(
        cfg,
        Arc::new(make_android_probe()),
        Arc::new(CountingExecutor {
            calls: Arc::new(AtomicUsize::new(0)),
            output: blocked_output(),
        }),
        opts,
    )
    .expect("create runner");

    let recovered_first = runner
        .recover_stale_journals()
        .await
        .expect("first recovery pass");
    assert_eq!(
        recovered_first, 0,
        "must not recover Started entry while process group is still alive"
    );
    assert!(
        matches!(
            journal_state_of(&journal, "req-unreaped-started"),
            JournalState::Started { .. }
        ),
        "journal must remain Started while process group is still alive"
    );
    assert!(
        !state
            .lock()
            .expect("lock")
            .requests
            .iter()
            .any(|r| r.path.ends_with("/report")),
        "must never send interrupted report before process group is reaped"
    );

    let run_outcome = runner
        .run_once()
        .await
        .expect("run_once with unreaped platform");
    assert_eq!(run_outcome, RunOnceOutcome::Idle);
    assert!(
        !state
            .lock()
            .expect("lock")
            .requests
            .iter()
            .any(|r| r.path == "/api/qa-node/claim" || r.path.ends_with("/report")),
        "must not claim a new job or report while platform process group is still alive"
    );

    guard.kill_and_wait_gone();

    let recovered_second = runner
        .recover_stale_journals()
        .await
        .expect("second recovery pass after process group gone");
    assert_eq!(recovered_second, 1);
    assert_eq!(
        journal_state_of(&journal, "req-unreaped-started"),
        JournalState::Completed {
            lease_id: "lease-unreaped-started".to_string(),
            outcome: "reported".to_string(),
        }
    );
    let report = state
        .lock()
        .expect("lock")
        .requests
        .iter()
        .find(|r| r.path == "/api/qa-node/jobs/req-unreaped-started/android/1/report")
        .cloned()
        .expect("interrupted report must be sent once process group is gone");
    assert_eq!(report.json()["verdict"], "BLOCKED");
    assert_eq!(report.json()["code"], "interrupted");

    srv.abort();
    let _ = fs::remove_dir_all(&root);
}

#[cfg(unix)]
#[tokio::test]
async fn run_once_filters_only_unreaped_platform_and_still_claims_other_platform() {
    let root = temp_dir("reap-multi-platform");
    let secret_token = "cds_reap_multi_platform_token_1509";
    let state = Arc::new(Mutex::new(MockDeskState::new(secret_token)));
    let mut ios_job = make_claimed_job("req-ios-ok", "lease-ios-ok");
    ios_job.platform = "ios".to_string();
    state.lock().expect("lock").claimed_jobs.push_back(ios_job);
    let (base_url, srv) = spawn_mock_desk(Arc::clone(&state)).await;

    let (identity, mut guard) = spawn_orphaned_member_process_group();

    let cfg_path = root.join("config.json");
    let mut opts = RunOptions::from_config_path(&cfg_path);
    opts.once = true;
    let journal = JobJournal::new(opts.journal_dir.clone());
    let entry = JournalEntry {
        request_id: "req-unreaped-android-only".to_string(),
        platform: "android".to_string(),
        attempt: 1,
        app_qa_run_id: "dq-req-unreaped-android-only-android-1".to_string(),
        reserved_at: "2026-12-03T00:00:00.000Z".to_string(),
        updated_at: "2026-12-03T00:00:01.000Z".to_string(),
        state: JournalState::Started {
            lease_id: "lease-unreaped-android-only".to_string(),
            process: Some(identity),
        },
    };
    journal
        .reserve_exclusive(&entry)
        .expect("seed android started journal");

    let runner = QaNodeRunner::new(
        make_config(&base_url, secret_token),
        Arc::new(make_android_probe()),
        Arc::new(CountingExecutor {
            calls: Arc::new(AtomicUsize::new(0)),
            output: blocked_output(),
        }),
        opts,
    )
    .expect("create runner");

    let outcome = runner
        .run_once()
        .await
        .expect("run_once with android unreaped and ios healthy");
    assert!(
        matches!(
            outcome,
            RunOnceOutcome::Reported {
                ref request_id,
                ref platform,
                ..
            } if request_id == "req-ios-ok" && platform == "ios"
        ),
        "ios job must still be claimed and reported while android is unreaped, got {outcome:?}"
    );
    {
        let st = state.lock().expect("lock");
        let claim_req = st
            .requests
            .iter()
            .find(|r| r.path == "/api/qa-node/claim")
            .expect("claim request must be sent for ios");
        assert_eq!(claim_req.json()["platforms"], json!(["ios"]));
        assert!(
            !st.requests
                .iter()
                .any(|r| r.path.contains("req-unreaped-android-only")),
            "unreaped android entry must not report while still alive"
        );
    }

    guard.kill_and_wait_gone();
    assert_eq!(runner.recover_stale_journals().await.expect("recover"), 1);

    srv.abort();
    let _ = fs::remove_dir_all(&root);
}

#[cfg(unix)]
#[tokio::test]
async fn gated_recovery_withholds_lease_actions_while_process_group_is_still_alive() {
    let root = temp_dir("reap-fail-gated");
    let secret_token = "cds_reap_fail_gated_token_1509";
    let state = Arc::new(Mutex::new(MockDeskState::new(secret_token)));
    state.lock().expect("lock").heartbeat_mode = HeartbeatMode::StaleLease409;
    let (base_url, srv) = spawn_mock_desk(Arc::clone(&state)).await;

    let (identity, mut guard) = spawn_orphaned_member_process_group();

    let cfg_path = root.join("config.json");
    let opts = RunOptions::from_config_path(&cfg_path);
    let journal = JobJournal::new(opts.journal_dir.clone());
    let entry = JournalEntry {
        request_id: "req-unreaped-gated".to_string(),
        platform: "android".to_string(),
        attempt: 1,
        app_qa_run_id: "dq-req-unreaped-gated-android-1".to_string(),
        reserved_at: "2026-12-03T00:00:00.000Z".to_string(),
        updated_at: "2026-12-03T00:00:01.000Z".to_string(),
        state: JournalState::Gated {
            lease_id: "lease-unreaped-gated".to_string(),
            process: Some(identity),
        },
    };
    journal
        .reserve_exclusive(&entry)
        .expect("seed gated journal");

    let runner = QaNodeRunner::new(
        make_config(&base_url, secret_token),
        Arc::new(make_android_probe()),
        Arc::new(CountingExecutor {
            calls: Arc::new(AtomicUsize::new(0)),
            output: blocked_output(),
        }),
        opts,
    )
    .expect("create runner");

    assert_eq!(
        runner
            .recover_stale_journals()
            .await
            .expect("first gated recovery pass"),
        0
    );
    assert!(
        matches!(
            journal_state_of(&journal, "req-unreaped-gated"),
            JournalState::Gated { .. }
        ),
        "journal must remain Gated while process group is still alive"
    );
    assert!(
        state.lock().expect("lock").requests.is_empty(),
        "must not check lease, report, or cancel-ack before process group is reaped"
    );

    guard.kill_and_wait_gone();

    assert_eq!(
        runner
            .recover_stale_journals()
            .await
            .expect("second gated recovery pass"),
        1
    );
    assert_eq!(
        journal_state_of(&journal, "req-unreaped-gated"),
        JournalState::Completed {
            lease_id: "lease-unreaped-gated".to_string(),
            outcome: "lease_lost".to_string(),
        }
    );
    assert!(
        !state
            .lock()
            .expect("lock")
            .requests
            .iter()
            .any(|r| r.path.ends_with("/report") || r.path.ends_with("/cancel-ack")),
        "lease_lost gated recovery must not send report or cancel-ack"
    );

    srv.abort();
    let _ = fs::remove_dir_all(&root);
}

#[cfg(unix)]
#[tokio::test]
async fn started_recovery_escalates_sigkill_when_leader_exits_on_term_and_grandchild_traps_term() {
    let root = temp_dir("reap-grandchild-kill");
    let secret_token = "cds_reap_grandchild_token_1509";
    let state = Arc::new(Mutex::new(MockDeskState::new(secret_token)));
    let (base_url, srv) = spawn_mock_desk(Arc::clone(&state)).await;

    let mut cmd = StdCommand::new("/bin/sh");
    cmd.args([
        "-c",
        "trap 'exit 0' TERM; /bin/sh -c 'trap \"\" TERM; printf r; exec >/dev/null; exec /bin/sleep 30' </dev/null & wait",
    ])
    .stdin(Stdio::null())
    .stdout(Stdio::piped())
    .stderr(Stdio::null())
    .process_group(0);
    let mut child = cmd
        .spawn()
        .expect("spawn leader with term-ignoring grandchild");
    let pgid = child.id();
    let mut guard = PgidDropGuard::new(pgid);
    let mut ready = [0u8; 1];
    std::io::Read::read_exact(child.stdout.as_mut().expect("stdout"), &mut ready)
        .expect("read grandchild ready byte");
    assert_eq!(ready[0], b'r');
    let identity = capture_process_identity(pgid).expect("capture leader identity");
    guard.set_identity(identity.clone());
    let reaper = std::thread::spawn(move || {
        let _ = child.wait();
    });

    let cfg_path = root.join("config.json");
    let opts = RunOptions::from_config_path(&cfg_path);
    let journal = JobJournal::new(opts.journal_dir.clone());
    let entry = JournalEntry {
        request_id: "req-grandchild-term".to_string(),
        platform: "android".to_string(),
        attempt: 1,
        app_qa_run_id: "dq-req-grandchild-term-android-1".to_string(),
        reserved_at: "2026-12-03T00:00:00.000Z".to_string(),
        updated_at: "2026-12-03T00:00:01.000Z".to_string(),
        state: JournalState::Started {
            lease_id: "lease-grandchild-term".to_string(),
            process: Some(identity),
        },
    };
    journal
        .reserve_exclusive(&entry)
        .expect("seed grandchild journal");

    state.lock().expect("lock").watch_pgid_on_report = Some(pgid);
    let runner = QaNodeRunner::new(
        make_config(&base_url, secret_token),
        Arc::new(make_android_probe()),
        Arc::new(CountingExecutor {
            calls: Arc::new(AtomicUsize::new(0)),
            output: blocked_output(),
        }),
        opts,
    )
    .expect("create runner");

    let recovered = runner
        .recover_stale_journals()
        .await
        .expect("recover grandchild pgrp");
    let _ = reaper.join();
    assert_eq!(recovered, 1);
    assert!(
        !is_process_group_alive(pgid),
        "SIGKILL must reap term-ignoring grandchild even after leader exits on SIGTERM"
    );
    guard.disarm();
    assert_eq!(
        state.lock().expect("lock").observed_pgid_alive_on_report,
        Some((pgid, false)),
        "process group must be dead before interrupted report is sent"
    );

    srv.abort();
    let _ = fs::remove_dir_all(&root);
}

#[cfg(unix)]
#[tokio::test]
async fn reap_verified_process_group_async_distinguishes_unreaped_boot_mismatch_and_reaped() {
    let mut boot_cmd = StdCommand::new("/bin/sleep");
    boot_cmd
        .arg("30")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .process_group(0);
    let mut boot_child = boot_cmd.spawn().expect("spawn boot mismatch child");
    let boot_pgid = boot_child.id();
    let mut wrong_boot = capture_process_identity(boot_pgid).expect("capture boot child");
    let mut boot_guard = PgidDropGuard::with_identity(wrong_boot.clone());
    wrong_boot.boot_id = "different-boot-id-1509".to_string();
    assert_eq!(
        reap_verified_process_group_async(&wrong_boot, Duration::from_millis(50)).await,
        ReapOutcome::AlreadyGone
    );
    assert!(
        is_process_group_alive(boot_pgid),
        "different boot_id must not signal live process"
    );
    let _ = boot_child.kill();
    let _ = boot_child.wait();
    boot_guard.disarm();

    let mut zombie_cmd = StdCommand::new("/bin/sleep");
    zombie_cmd
        .arg("30")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .process_group(0);
    let mut zombie_child = zombie_cmd.spawn().expect("spawn unwaited child");
    let zombie_pgid = zombie_child.id();
    let zombie_ident = capture_process_identity(zombie_pgid).expect("capture unwaited child");
    let mut zombie_guard = PgidDropGuard::with_identity(zombie_ident.clone());
    assert_eq!(
        reap_verified_process_group_async(&zombie_ident, Duration::from_millis(50)).await,
        ReapOutcome::StillAlive,
        "unreaped child still in process table must report StillAlive"
    );
    let _ = zombie_child.wait();
    zombie_guard.disarm();
    assert_eq!(
        reap_verified_process_group_async(&zombie_ident, Duration::from_millis(50)).await,
        ReapOutcome::AlreadyGone,
        "reaped child must report AlreadyGone"
    );

    let mut live_cmd = StdCommand::new("/bin/sleep");
    live_cmd
        .arg("30")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .process_group(0);
    let mut live_child = live_cmd.spawn().expect("spawn live child");
    let live_pgid = live_child.id();
    let live_ident = capture_process_identity(live_pgid).expect("capture live child");
    let mut live_guard = PgidDropGuard::with_identity(live_ident.clone());
    let reaper = std::thread::spawn(move || {
        let _ = live_child.wait();
    });
    assert_eq!(
        reap_verified_process_group_async(&live_ident, Duration::from_millis(200)).await,
        ReapOutcome::Reaped
    );
    let _ = reaper.join();
    assert!(!is_process_group_alive(live_pgid));
    live_guard.disarm();
}

#[cfg(unix)]
fn identity_as_recorded_by_the_previous_version(pgid: u32) -> ProcessIdentity {
    let read = |bin: &str, args: &[&str]| {
        let out = StdCommand::new(bin)
            .args(args)
            .env("LC_ALL", "C")
            .output()
            .expect("read process record");
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    };
    let pid = pgid.to_string();
    let boot_id = fs::read_to_string("/proc/sys/kernel/random/boot_id")
        .map(|raw| raw.trim().to_string())
        .unwrap_or_else(|_| read("/usr/sbin/sysctl", &["-n", "kern.boottime"]));
    ProcessIdentity {
        pgid,
        lstart: read("/bin/ps", &["-p", &pid, "-o", "lstart="]),
        exe: read("/bin/ps", &["-p", &pid, "-o", "comm="]),
        boot_id,
    }
}

#[cfg(unix)]
#[tokio::test]
async fn a_process_recorded_by_the_previous_version_is_still_recognized_and_reaped() {
    let mut child = StdCommand::new("/bin/sleep")
        .arg("30")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .process_group(0)
        .spawn()
        .expect("spawn child");
    let recorded = identity_as_recorded_by_the_previous_version(child.id());
    let mut guard = PgidDropGuard::with_identity(recorded.clone());
    assert!(verify_process_identity(&recorded), "{recorded:?}");
    let reaper = std::thread::spawn(move || {
        let _ = child.wait();
    });
    assert_eq!(
        reap_verified_process_group_async(&recorded, Duration::from_secs(2)).await,
        ReapOutcome::Reaped
    );
    let _ = reaper.join();
    assert!(!is_process_group_alive(recorded.pgid));
    guard.disarm();
}

fn cancel_acks_for(state: &Arc<Mutex<MockDeskState>>, request_id: &str) -> Vec<Value> {
    state
        .lock()
        .expect("lock")
        .requests
        .iter()
        .filter(|r| r.path == format!("/api/qa-node/jobs/{request_id}/android/1/cancel-ack"))
        .map(RecordedRequest::json)
        .collect()
}

#[tokio::test]
async fn live_report_stale_lease_with_cancel_requested_sends_cancel_ack_and_plain_stale_does_not() {
    let root = temp_dir("live-stale-cancel");
    let secret_token = "cds_live_stale_cancel_token_1460";
    let state = Arc::new(Mutex::new(MockDeskState::new(secret_token)));
    {
        let mut st = state.lock().expect("lock");
        st.claimed_jobs
            .push_back(make_claimed_job("req-stale-cancel", "lease-stale-cancel"));
        st.report_responses
            .push_back(ReportResponse::StaleCancelRequested);
    }
    let (base_url, srv) = spawn_mock_desk(Arc::clone(&state)).await;
    let cfg_path = root.join("config.json");
    let make_runner = || {
        let mut opts = RunOptions::from_config_path(&cfg_path);
        opts.once = true;
        QaNodeRunner::new(
            make_config(&base_url, secret_token),
            Arc::new(make_android_probe()),
            Arc::new(CountingExecutor {
                calls: Arc::new(AtomicUsize::new(0)),
                output: blocked_output(),
            }),
            opts,
        )
        .expect("create runner")
    };
    let journal = JobJournal::new(RunOptions::from_config_path(&cfg_path).journal_dir);

    let runner = make_runner();
    let outcome = runner.run_once().await.expect("run_once");
    assert_eq!(
        outcome,
        RunOnceOutcome::Cancelled {
            request_id: "req-stale-cancel".to_string(),
            platform: "android".to_string(),
            attempt: 1,
            lease_id: "lease-stale-cancel".to_string(),
        }
    );
    assert_eq!(
        journal_state_of(&journal, "req-stale-cancel"),
        JournalState::Completed {
            lease_id: "lease-stale-cancel".to_string(),
            outcome: "cancelled".to_string(),
        }
    );
    let acks = cancel_acks_for(&state, "req-stale-cancel");
    assert_eq!(acks.len(), 1, "a pending user cancel is acked once");
    assert_eq!(acks[0]["leaseId"], "lease-stale-cancel");
    assert_eq!(runner.recover_stale_journals().await.expect("recover"), 0);

    {
        let mut st = state.lock().expect("lock");
        st.claimed_jobs
            .push_back(make_claimed_job("req-stale-plain", "lease-stale-plain"));
        st.report_responses.push_back(report_err(
            StatusCode::CONFLICT,
            "stale_lease",
            "QA attempt lease has expired",
        ));
    }
    let plain = make_runner();
    plain.run_once().await.expect("plain run_once");
    assert_eq!(
        journal_state_of(&journal, "req-stale-plain"),
        JournalState::Completed {
            lease_id: "lease-stale-plain".to_string(),
            outcome: "report_terminal".to_string(),
        }
    );
    assert!(
        cancel_acks_for(&state, "req-stale-plain").is_empty(),
        "a late report without a cancel request leaves the attempt unknown"
    );

    srv.abort();
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn recovery_report_stale_lease_with_cancel_requested_keeps_cancel_acking_until_acked() {
    let root = temp_dir("rec-stale-cancel");
    let secret_token = "cds_rec_stale_cancel_token_1460";
    let state = Arc::new(Mutex::new(MockDeskState::new(secret_token)));
    {
        let mut st = state.lock().expect("lock");
        st.report_responses
            .push_back(ReportResponse::StaleCancelRequested);
        st.cancel_ack_unavailable = 4;
    }
    let (base_url, srv) = spawn_mock_desk(Arc::clone(&state)).await;
    let opts = RunOptions::from_config_path(&root.join("config.json"));
    let journal = JobJournal::new(opts.journal_dir.clone());
    journal
        .reserve_exclusive(&JournalEntry {
            request_id: "req-rec-sc".to_string(),
            platform: "android".to_string(),
            attempt: 1,
            app_qa_run_id: "dq-req-rec-sc-android-1".to_string(),
            reserved_at: "2026-12-17T00:00:00.000Z".to_string(),
            updated_at: "2026-12-17T00:00:01.000Z".to_string(),
            state: JournalState::Reporting {
                lease_id: "lease-rec-sc".to_string(),
                body: Box::new(sample_blocked_report("lease-rec-sc")),
                result_sha256: "d".repeat(64),
                client_error_retries: 0,
            },
        })
        .expect("seed journal");
    let runner = QaNodeRunner::new(
        make_config(&base_url, secret_token),
        Arc::new(make_android_probe()),
        Arc::new(CountingExecutor {
            calls: Arc::new(AtomicUsize::new(0)),
            output: blocked_output(),
        }),
        opts,
    )
    .expect("create runner");

    assert_eq!(
        runner.recover_stale_journals().await.expect("first pass"),
        0
    );
    assert_eq!(
        journal_state_of(&journal, "req-rec-sc"),
        JournalState::CancelAcking {
            lease_id: "lease-rec-sc".to_string(),
        }
    );
    assert_eq!(
        runner.recover_stale_journals().await.expect("second pass"),
        1
    );
    assert_eq!(
        journal_state_of(&journal, "req-rec-sc"),
        JournalState::Completed {
            lease_id: "lease-rec-sc".to_string(),
            outcome: "cancelled".to_string(),
        }
    );
    let reports = state
        .lock()
        .expect("lock")
        .requests
        .iter()
        .filter(|r| r.path == "/api/qa-node/jobs/req-rec-sc/android/1/report")
        .count();
    assert_eq!(reports, 1, "the rejected report is not sent again");
    assert_eq!(cancel_acks_for(&state, "req-rec-sc").len(), 5);

    srv.abort();
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn gate_stale_lease_with_cancel_requested_reaps_the_child_and_acks_the_cancel() {
    let tag = "gate-stale-cancel";
    let run = run_gate_job_with_heartbeat(tag, HeartbeatMode::StaleLeaseCancelRequested409).await;
    assert!(!run.ran, "app-qa must not start on a cancelled attempt");
    assert_eq!(
        run.outcome,
        RunOnceOutcome::Cancelled {
            request_id: format!("req-{tag}"),
            platform: "android".to_string(),
            attempt: 1,
            lease_id: format!("lease-{tag}"),
        }
    );
    assert!(
        !run.requests.iter().any(|r| r.path.ends_with("/report")),
        "a cancelled attempt sends no result"
    );
    assert_eq!(
        run.requests
            .iter()
            .filter(|r| r.path.ends_with("/cancel-ack"))
            .count(),
        1
    );
    assert!(run.gate_process.is_some(), "the gate child was started");
    assert!(
        !run.gate_alive_on_return,
        "the gate child is reaped before the cancel-ack"
    );
    assert_eq!(
        run.journal,
        vec![JournalState::Completed {
            lease_id: format!("lease-{tag}"),
            outcome: "cancelled".to_string(),
        }]
    );
    assert_eq!((run.recovered_after, run.requests_after_recovery), (0, 0));
}

#[cfg(unix)]
mod verified_cli_process {
    use super::*;
    use af_qa_node::process_identity::{
        RestartReapOutcome, VerifiedCliProcessIdentity, capture_verified_cli_process_identity,
        is_process_group_alive, probe_verified_cli_process_state,
        reap_verified_cli_process_group_async,
    };
    use std::io::Read;

    struct WaitChildReap(std::process::Child);

    impl Drop for WaitChildReap {
        fn drop(&mut self) {
            drop(self.0.stdin.take());
            if self.0.try_wait().ok().flatten().is_none() {
                let _ = self.0.kill();
                let _ = self.0.wait();
            }
        }
    }

    fn process_stat(pid: u32) -> String {
        let output = StdCommand::new("/bin/ps")
            .args(["-o", "stat=", "-p", &pid.to_string()])
            .output()
            .expect("run ps");
        String::from_utf8_lossy(&output.stdout).trim().to_string()
    }

    fn spawn_wait_child() -> (WaitChildReap, VerifiedCliProcessIdentity) {
        let mut child = WaitChildReap(
            StdCommand::new("/bin/sh")
                .args(["-c", "printf r; IFS= read -r _"])
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .process_group(0)
                .spawn()
                .expect("spawn child"),
        );
        let mut ready = [0u8; 1];
        child
            .0
            .stdout
            .as_mut()
            .expect("stdout")
            .read_exact(&mut ready)
            .expect("read ready");
        let pid = child.0.id();
        let ident =
            capture_verified_cli_process_identity(pid).expect("capture child process identity");
        assert!(
            ident.start_time.is_some(),
            "live child must capture start_time"
        );
        assert!(ident.boot_id.is_some(), "live child must capture boot_id");
        (child, ident)
    }

    #[test]
    fn probe_verified_cli_distinguishes_unreaped_zombie_from_live_child() {
        let (mut zombie, zombie_ident) = spawn_wait_child();
        let (_live, live_ident) = spawn_wait_child();

        drop(zombie.0.stdin.take());
        let deadline = std::time::Instant::now() + Duration::from_secs(3);
        let mut saw_zombie = false;
        while std::time::Instant::now() < deadline {
            if process_stat(zombie_ident.pid).starts_with('Z') {
                saw_zombie = true;
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(saw_zombie, "child must become zombie before wait");
        assert_eq!(
            probe_verified_cli_process_state(&zombie_ident),
            RestartReapOutcome::AlreadyGone
        );
        let zombie_capture =
            capture_verified_cli_process_identity(zombie_ident.pid).expect("capture zombie ident");
        assert!(
            zombie_capture.start_time.is_some(),
            "zombie capture must preserve start_time so PID reuse cannot block permanently"
        );
        assert_eq!(
            probe_verified_cli_process_state(&live_ident),
            RestartReapOutcome::UnprovableAlive
        );
        let _ = zombie.0.wait();
    }

    #[test]
    fn probe_verified_cli_refuses_current_process_group_leader() {
        let self_pid = std::process::id();
        let out = StdCommand::new("/bin/ps")
            .args(["-p", &self_pid.to_string(), "-o", "pgid="])
            .output()
            .expect("run ps for self pgid");
        let self_pgid: u32 = String::from_utf8_lossy(&out.stdout)
            .trim()
            .parse()
            .expect("parse self pgid");
        if self_pgid <= 1 {
            return;
        }
        let (start_time, boot_id) = if self_pgid == self_pid {
            assert!(
                capture_verified_cli_process_identity(self_pgid).is_none(),
                "capture must refuse self pid when self is its own pgid leader"
            );
            (None, None)
        } else {
            let ident =
                capture_verified_cli_process_identity(self_pgid).expect("capture self pgid");
            (ident.start_time, ident.boot_id)
        };
        let expected = VerifiedCliProcessIdentity {
            pid: self_pgid,
            pgid: self_pgid,
            start_time,
            boot_id,
        };
        assert_eq!(
            probe_verified_cli_process_state(&expected),
            RestartReapOutcome::ClearMismatch
        );
    }

    struct GroupKillGuard(u32);

    impl Drop for GroupKillGuard {
        fn drop(&mut self) {
            let _ = StdCommand::new("/bin/kill")
                .args(["-KILL", "--", &format!("-{}", self.0)])
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status();
        }
    }

    #[tokio::test]
    async fn reap_verified_cli_waits_and_sigkills_term_ignoring_child_after_leader_exit() {
        let dir =
            std::env::temp_dir().join(format!("af-qa-node-reap-child-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).expect("create temp dir");
        let tmp_file = dir.join("child.tmp");
        let ready_file = dir.join("child.pid");
        let script = format!(
            "/bin/sh -c 'trap \"\" TERM; printf \"%s\" \"$$\" > \"$1\" && mv \"$1\" \"$2\"; sleep 30' _ \"{tmp}\" \"{ready}\" >/dev/null 2>&1 </dev/null & exec sleep 30",
            tmp = tmp_file.display(),
            ready = ready_file.display(),
        );
        let mut leader = StdCommand::new("/bin/sh")
            .args(["-c", &script])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .process_group(0)
            .spawn()
            .expect("spawn shell leader");
        let leader_pid = leader.id();
        let _kill_guard = GroupKillGuard(leader_pid);

        let ready_deadline = std::time::Instant::now() + Duration::from_secs(5);
        let grandchild_pid: u32 = loop {
            if let Ok(raw) = std::fs::read_to_string(&ready_file)
                && let Ok(pid) = raw.trim().parse::<u32>()
            {
                break pid;
            }
            assert!(
                std::time::Instant::now() < ready_deadline,
                "timed out waiting for TERM-ignoring child pid"
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        };

        let ident = capture_verified_cli_process_identity(leader_pid)
            .expect("capture shell leader identity");
        let reaper = std::thread::spawn(move || {
            let _ = leader.wait();
        });

        let grace = Duration::from_millis(250);
        let started = std::time::Instant::now();
        let outcome = reap_verified_cli_process_group_async(&ident, grace).await;
        let elapsed = started.elapsed();

        assert_eq!(outcome, RestartReapOutcome::Reaped);
        assert!(
            elapsed >= Duration::from_millis(200),
            "must wait through grace period before SIGKILL even if leader exits first (elapsed={elapsed:?})"
        );
        let _ = reaper.join();

        let gone_deadline = std::time::Instant::now() + Duration::from_secs(2);
        while is_process_group_alive(ident.pgid) {
            let stat = process_stat(grandchild_pid);
            if stat.is_empty() || stat.starts_with('Z') || stat.starts_with('z') {
                break;
            }
            assert!(
                std::time::Instant::now() < gone_deadline,
                "TERM-ignoring grandchild pid={grandchild_pid} stat={stat} survived reap"
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        let final_stat = process_stat(grandchild_pid);
        assert!(
            final_stat.is_empty() || final_stat.starts_with('Z') || final_stat.starts_with('z'),
            "TERM-ignoring grandchild must be dead after reap (stat={final_stat})"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
