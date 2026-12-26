#![forbid(unsafe_code)]

#[path = "../support/child_server.rs"]
mod child_server;
#[path = "../support/prebuilt_bin.rs"]
mod prebuilt_bin;

use std::fs;
#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use af_desk_db::DeskDb;
use bytes::Bytes;
use child_server::{ChildServer, TEST_TOKEN};
use http::{Method, Request, Response, StatusCode};
use http_body_util::{BodyExt, Full};
use hyper::body::Incoming;
use hyper::service::service_fn;
use hyper_util::rt::TokioIo;
use serde_json::Value;
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{Notify, oneshot};

const NODE_ID: &str = "node-evidence";
const PROJECT_ID: &str = "proj-evidence";
const PLAN_ID: &str = "plan-evidence";
const OTHER_PLAN_ID: &str = "plan-evidence-other-build";
const OTHER_COMMIT_SHA: &str = "fedcba0987654321fedcba0987654321fedcba09";
const COMMIT_SHA: &str = "1234567890abcdef1234567890abcdef12345678";
const DEVICE: &str = "emulator-5554";
const ARTIFACT_SHA: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
const GATE_NODE_ID: &str = "node-gate";
const GATE_PROJECT_ID: &str = "proj-gate";
const RESTART_NODE_ID: &str = "node-restart";
const RESTART_PROJECT_ID: &str = "proj-restart";

fn qa_node_bin() -> PathBuf {
    static BIN: OnceLock<PathBuf> = OnceLock::new();
    BIN.get_or_init(|| {
        if let Some(prebuilt) = prebuilt_bin::from_env("AFDESK_QA_NODE_BIN") {
            return prebuilt;
        }
        let manifest = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../Cargo.toml");
        let build = Command::new(env!("CARGO"))
            .args([
                "build",
                "--locked",
                "--message-format=json",
                "--manifest-path",
            ])
            .arg(manifest)
            .args(["-p", "af-qa-node", "--bin", "qa-node"])
            .output()
            .expect("run cargo build");
        assert!(
            build.status.success(),
            "{}",
            String::from_utf8_lossy(&build.stderr)
        );
        String::from_utf8(build.stdout)
            .expect("cargo json")
            .lines()
            .filter_map(|line| {
                let message: Value = serde_json::from_str(line).ok()?;
                (message["target"]["name"] == "qa-node")
                    .then(|| message["executable"].as_str().map(PathBuf::from))
                    .flatten()
            })
            .next()
            .expect("qa-node executable")
    })
    .clone()
}

fn write_executable(path: &Path, body: &str) {
    fs::write(path, body).expect("write executable");
    #[cfg(unix)]
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).expect("chmod executable");
}

struct NodeHost {
    bin: PathBuf,
    dir: PathBuf,
    path_env: String,
}

impl NodeHost {
    fn new(root: &Path) -> Self {
        let dir = root.join("node");
        let fake_bin = dir.join("bin");
        fs::create_dir_all(&fake_bin).expect("mkdir fake bin");
        fs::create_dir_all(dir.join("home")).expect("mkdir node home");
        write_executable(
            &fake_bin.join("adb"),
            &format!("#!/bin/sh\nprintf 'List of devices attached\\n{DEVICE}\\tdevice\\n'\n"),
        );
        write_executable(&fake_bin.join("gh"), "#!/bin/sh\nexit 1\n");
        write_executable(&fake_bin.join("ssh-add"), "#!/bin/sh\nexit 1\n");
        write_executable(
            &fake_bin.join("security"),
            "#!/bin/sh\nprintf '     0 valid identities found\\n'\n",
        );
        let summary = dir.join("summary.json");
        write_executable(
            &dir.join("app-qa"),
            &format!(
                "#!/bin/sh\nout=\nwhile [ $# -gt 0 ]; do\n  if [ \"$1\" = --result-json ]; then out=\"$2\"; shift; fi\n  shift\ndone\ncat '{}' > \"$out\"\n",
                summary.display()
            ),
        );
        let path_env = format!("{}:/usr/bin:/bin", fake_bin.display());
        let host = Self {
            bin: qa_node_bin(),
            dir,
            path_env,
        };
        host.write_fail_summary(PLAN_ID, COMMIT_SHA);
        host
    }

    fn write_fail_summary(&self, plan_id: &str, built_sha: &str) {
        fs::write(
            self.dir.join("summary.json"),
            serde_json::json!({
                "$schema": "app-qa/summary/v2",
                "runId": format!("dq-oncall-{plan_id}-android-1"),
                "qaStatus": "FAIL",
                "deviceId": DEVICE,
                "devices": [{ "platform": "android", "id": DEVICE }],
                "builtCommitSha": built_sha,
                "checkoutSha": built_sha,
                "artifactSha256": ARTIFACT_SHA,
                "installedSha256": ARTIFACT_SHA,
                "tests": [{ "id": "repro", "qaStatus": "FAIL", "deviceId": DEVICE }]
            })
            .to_string(),
        )
        .expect("write summary");
    }

    fn write_fail_summary_with_report(&self, plan_id: &str, built_sha: &str) {
        fs::write(
            self.dir.join("summary.json"),
            serde_json::json!({
                "$schema": "app-qa/summary/v2",
                "runId": format!("dq-oncall-{plan_id}-android-1"),
                "qaStatus": "FAIL",
                "deviceId": DEVICE,
                "devices": [{ "platform": "android", "id": DEVICE }],
                "builtCommitSha": built_sha,
                "checkoutSha": built_sha,
                "artifactSha256": ARTIFACT_SHA,
                "installedSha256": ARTIFACT_SHA,
                "reportPath": "report.html",
                "tests": [{ "id": "repro", "qaStatus": "FAIL", "deviceId": DEVICE }]
            })
            .to_string(),
        )
        .expect("write summary with report");
    }

    fn run(&self, args: &[&str]) -> std::process::Output {
        Command::new(&self.bin)
            .args(args)
            .env("HOME", self.dir.join("home"))
            .env("PATH", &self.path_env)
            .output()
            .expect("run qa-node")
    }

    fn config(&self) -> String {
        self.dir.join("config.json").display().to_string()
    }

    fn run_once(&self) -> std::process::Output {
        let app_qa = self.dir.join("app-qa").display().to_string();
        let journal = self.dir.join("journal").display().to_string();
        self.run(&[
            "run",
            "--config",
            &self.config(),
            "--once",
            "--app-qa-bin",
            &app_qa,
            "--journal-dir",
            &journal,
            "--json",
        ])
    }

    fn spawn_run_once(&self, tag: &str) -> ChildGuard {
        let app_qa = self.dir.join("app-qa").display().to_string();
        let journal = self.dir.join("journal").display().to_string();
        let stdout = fs::File::create(self.dir.join(format!("qa-node-{tag}.stdout")))
            .expect("create stdout log");
        let stderr = fs::File::create(self.dir.join(format!("qa-node-{tag}.stderr")))
            .expect("create stderr log");
        let child = Command::new(&self.bin)
            .args([
                "run",
                "--config",
                &self.config(),
                "--once",
                "--app-qa-bin",
                &app_qa,
                "--journal-dir",
                &journal,
                "--json",
            ])
            .env("HOME", self.dir.join("home"))
            .env("PATH", &self.path_env)
            .stdin(Stdio::null())
            .stdout(Stdio::from(stdout))
            .stderr(Stdio::from(stderr))
            .spawn()
            .expect("spawn qa-node");
        ChildGuard(Some(child))
    }
}

struct ChildGuard(Option<Child>);

impl ChildGuard {
    fn kill_and_wait(&mut self) {
        if let Some(mut child) = self.0.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

impl Drop for ChildGuard {
    fn drop(&mut self) {
        self.kill_and_wait();
    }
}

fn describe(out: &std::process::Output) -> String {
    format!(
        "status={:?} stdout={} stderr={}",
        out.status.code(),
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    )
}

#[tokio::test]
async fn real_node_downgrades_a_fail_without_report_evidence_and_the_real_server_records_it() {
    let server = ChildServer::start("evidence", false).await;
    let node = NodeHost::new(&server.root);
    let code = server.issue_pair_code(NODE_ID, PROJECT_ID).await;
    let url = format!("http://127.0.0.1:{}", server.port);
    let paired = node.run(&[
        "pair",
        "--url",
        &url,
        "--code",
        &code,
        "--node-id",
        NODE_ID,
        "--config",
        &node.config(),
        "--platform",
        "android",
        "--project-id",
        PROJECT_ID,
    ]);
    assert!(paired.status.success(), "pair: {}", describe(&paired));

    let registered = node.run_once();
    assert!(
        registered.status.success(),
        "register: {}",
        describe(&registered)
    );
    server.dispatch_oncall_repro(PLAN_ID, PROJECT_ID, NODE_ID);

    let executed = node.run_once();
    assert!(
        executed.status.success(),
        "a FAIL without report evidence must not stop the node: {}",
        describe(&executed)
    );

    let (st, request) = server
        .send(
            Method::GET,
            &format!("/api/qa/requests/oncall-{PLAN_ID}"),
            Some(TEST_TOKEN),
            None,
        )
        .await;
    assert_eq!(st, StatusCode::OK, "request: {request}");
    let attempt = &request["attempts"][0];
    assert_eq!(attempt["verdict"], "BLOCKED", "attempt: {attempt}");
    assert_eq!(attempt["code"], "no_report", "attempt: {attempt}");
    assert_eq!(
        attempt["failedStep"], "report_artifact_missing",
        "attempt: {attempt}"
    );

    let follow_up = node.run_once();
    assert!(
        follow_up.status.success(),
        "the node keeps polling after the downgraded report: {}",
        describe(&follow_up)
    );

    node.write_fail_summary(OTHER_PLAN_ID, OTHER_COMMIT_SHA);
    server.dispatch_oncall_repro(OTHER_PLAN_ID, PROJECT_ID, NODE_ID);
    let other_build = node.run_once();
    assert!(
        other_build.status.success(),
        "a FAIL from another build is reported, not refused: {}",
        describe(&other_build)
    );
    let (st, request) = server
        .send(
            Method::GET,
            &format!("/api/qa/requests/oncall-{OTHER_PLAN_ID}"),
            Some(TEST_TOKEN),
            None,
        )
        .await;
    assert_eq!(st, StatusCode::OK, "request: {request}");
    let attempt = &request["attempts"][0];
    assert_eq!(attempt["verdict"], "BLOCKED", "attempt: {attempt}");
    assert_eq!(
        attempt["code"], "binding_mismatch",
        "a broken binding chain must stay visible instead of no_report: {attempt}"
    );
}

#[derive(Clone, Copy, Debug)]
enum GateFault {
    ExpireLease,
    RevokeNode,
}

struct GateHook {
    upstream: u16,
    data_dir: PathBuf,
    fault: Option<GateFault>,
    session_id: String,
    seen: Vec<String>,
}

fn expire_running_qa_leases(data_dir: &Path) {
    let db = DeskDb::open(
        &data_dir.join("agentflow.db"),
        Some(&af_desk_db::test_support::migrations_dir()),
    )
    .expect("open server db");
    let expired = db
        .with_conn(|conn| {
            Ok(conn.execute(
                "UPDATE qa_attempts SET lease_expires_mono_ms = 0 WHERE state = 'running'",
                [],
            )?)
        })
        .expect("expire running lease");
    assert_eq!(expired, 1, "exactly the gated attempt is running");
    db.close().expect("close server db");
}

async fn forward(
    upstream: u16,
    method: Method,
    path: &str,
    headers: &http::HeaderMap,
    body: Bytes,
) -> Response<Full<Bytes>> {
    let stream = TcpStream::connect(("127.0.0.1", upstream))
        .await
        .expect("connect upstream");
    let (mut tx, conn) = hyper::client::conn::http1::handshake(TokioIo::new(stream))
        .await
        .expect("upstream handshake");
    tokio::spawn(async move {
        let _ = conn.await;
    });
    let mut req = Request::builder()
        .method(method)
        .uri(path)
        .header("host", format!("127.0.0.1:{upstream}"));
    for name in [http::header::AUTHORIZATION, http::header::CONTENT_TYPE] {
        if let Some(value) = headers.get(&name) {
            req = req.header(name, value);
        }
    }
    let resp = tx
        .send_request(req.body(Full::new(body)).expect("upstream request"))
        .await
        .expect("upstream round trip");
    let status = resp.status();
    let content_type = resp.headers().get(http::header::CONTENT_TYPE).cloned();
    let raw = resp
        .into_body()
        .collect()
        .await
        .expect("upstream body")
        .to_bytes();
    let mut out = Response::builder().status(status);
    if let Some(value) = content_type {
        out = out.header(http::header::CONTENT_TYPE, value);
    }
    out.body(Full::new(raw)).expect("proxy response")
}

async fn spawn_gate_proxy(hook: Arc<Mutex<GateHook>>) -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind proxy");
    let port = listener.local_addr().expect("proxy addr").port();
    tokio::spawn(async move {
        loop {
            let Ok((stream, _)) = listener.accept().await else {
                return;
            };
            let hook = Arc::clone(&hook);
            tokio::spawn(async move {
                let service = service_fn(move |req: Request<Incoming>| {
                    let hook = Arc::clone(&hook);
                    async move {
                        let method = req.method().clone();
                        let path = req
                            .uri()
                            .path_and_query()
                            .map(|p| p.as_str().to_string())
                            .unwrap_or_default();
                        let headers = req.headers().clone();
                        let body = req
                            .into_body()
                            .collect()
                            .await
                            .map(|b| b.to_bytes())
                            .unwrap_or_default();
                        let gate_heartbeat = method == Method::POST
                            && path.starts_with("/api/qa-node/jobs/")
                            && path.ends_with("/heartbeat");
                        let (upstream, data_dir, session_id, fault) = {
                            let mut h = hook.lock().expect("hook");
                            h.seen.push(format!("{method} {path}"));
                            let fault = if gate_heartbeat { h.fault.take() } else { None };
                            (h.upstream, h.data_dir.clone(), h.session_id.clone(), fault)
                        };
                        match fault {
                            Some(GateFault::ExpireLease) => expire_running_qa_leases(&data_dir),
                            Some(GateFault::RevokeNode) => {
                                let revoked = forward(
                                    upstream,
                                    Method::DELETE,
                                    &format!("/api/network/devices/{session_id}"),
                                    &{
                                        let mut auth = http::HeaderMap::new();
                                        auth.insert(
                                            http::header::AUTHORIZATION,
                                            format!("Bearer {TEST_TOKEN}")
                                                .parse()
                                                .expect("auth header"),
                                        );
                                        auth
                                    },
                                    Bytes::new(),
                                )
                                .await;
                                assert_eq!(revoked.status(), StatusCode::OK, "revoke node");
                            }
                            None => {}
                        }
                        Ok::<_, std::convert::Infallible>(
                            forward(upstream, method, &path, &headers, body).await,
                        )
                    }
                });
                let _ = hyper::server::conn::http1::Builder::new()
                    .serve_connection(TokioIo::new(stream), service)
                    .await;
            });
        }
    });
    port
}

async fn run_gate_fault(fault: GateFault) {
    let server = ChildServer::start("gate-lease-lost", false).await;
    let node = NodeHost::new(&server.root);
    let touched = node.dir.join("app-qa-touched");
    write_executable(
        &node.dir.join("app-qa"),
        &format!("#!/bin/sh\ntouch '{}'\n", touched.display()),
    );
    let hook = Arc::new(Mutex::new(GateHook {
        upstream: server.port,
        data_dir: server.root.join("data"),
        fault: None,
        session_id: String::new(),
        seen: Vec::new(),
    }));
    let proxy_port = spawn_gate_proxy(Arc::clone(&hook)).await;
    let code = server.issue_pair_code(GATE_NODE_ID, GATE_PROJECT_ID).await;
    let url = format!("http://127.0.0.1:{proxy_port}");
    let node = Arc::new(node);
    let paired = {
        let node = Arc::clone(&node);
        tokio::task::spawn_blocking(move || {
            node.run(&[
                "pair",
                "--url",
                &url,
                "--code",
                &code,
                "--node-id",
                GATE_NODE_ID,
                "--config",
                &node.config(),
                "--platform",
                "android",
                "--project-id",
                GATE_PROJECT_ID,
            ])
        })
        .await
        .expect("pair task")
    };
    assert!(paired.status.success(), "pair: {}", describe(&paired));
    let config: Value =
        serde_json::from_str(&fs::read_to_string(node.config()).expect("read node config"))
            .expect("node config json");
    let session_id = config["sessionId"]
        .as_str()
        .expect("paired session id")
        .to_string();

    let run_node = || {
        let node = Arc::clone(&node);
        async move {
            tokio::task::spawn_blocking(move || node.run_once())
                .await
                .expect("run task")
        }
    };
    let registered = run_node().await;
    assert!(
        registered.status.success(),
        "register: {}",
        describe(&registered)
    );
    server.dispatch_oncall_repro(PLAN_ID, GATE_PROJECT_ID, GATE_NODE_ID);
    {
        let mut h = hook.lock().expect("hook");
        h.session_id = session_id;
        h.fault = Some(fault);
        h.seen.clear();
    }

    let gated = run_node().await;
    assert_eq!(
        gated.status.code(),
        Some(7),
        "{fault:?}: gate lease loss must exit with code 7: {}",
        describe(&gated)
    );
    let stdout: Value = serde_json::from_slice(&gated.stdout).unwrap_or(Value::Null);
    assert_eq!(
        stdout["outcome"],
        "lease_lost",
        "{fault:?}: {}",
        describe(&gated)
    );
    assert!(!touched.exists(), "{fault:?}: app-qa never ran");
    let seen = hook.lock().expect("hook").seen.clone();
    assert!(
        seen.iter().any(|r| r.ends_with("/started")),
        "{fault:?}: the attempt reached started: {seen:?}"
    );
    assert_eq!(
        seen.iter().filter(|r| r.ends_with("/heartbeat")).count(),
        1,
        "{fault:?}: the gate asked once: {seen:?}"
    );
    assert!(
        !seen
            .iter()
            .any(|r| r.ends_with("/report") || r.ends_with("/cancel-ack")),
        "{fault:?}: no report and no cancel-ack after the gate lost the lease: {seen:?}"
    );
    let journal = node.dir.join("journal");
    let entries: Vec<Value> = fs::read_dir(&journal)
        .expect("journal dir")
        .filter_map(|e| fs::read_to_string(e.ok()?.path()).ok())
        .filter_map(|raw| serde_json::from_str(&raw).ok())
        .collect();
    assert_eq!(entries.len(), 1, "{fault:?}: journal {entries:?}");
    assert_eq!(
        (&entries[0]["state"], &entries[0]["outcome"]),
        (&Value::from("completed"), &Value::from("lease_lost")),
        "{fault:?}: journal {entries:?}"
    );

    if matches!(fault, GateFault::RevokeNode) {
        expire_running_qa_leases(&server.root.join("data"));
    }
    let (st, request) = server
        .send(
            Method::GET,
            &format!("/api/qa/requests/oncall-{PLAN_ID}"),
            Some(TEST_TOKEN),
            None,
        )
        .await;
    assert_eq!(st, StatusCode::OK, "request: {request}");
    let attempt = &request["attempts"][0];
    assert_eq!(attempt["state"], "unknown", "{fault:?}: attempt {attempt}");
    assert_eq!(
        (
            &attempt["verdict"],
            &attempt["code"],
            &attempt["cancelRequestedAt"]
        ),
        (
            &Value::from("unknown"),
            &Value::from("lease_expired"),
            &Value::Null
        ),
        "{fault:?}: only the server's own expiry is recorded, no node result: {attempt}"
    );
}

#[tokio::test]
async fn real_node_closes_the_journal_without_a_result_when_the_real_server_expires_the_lease_at_the_gate()
 {
    run_gate_fault(GateFault::ExpireLease).await;
}

#[tokio::test]
async fn real_node_closes_the_journal_without_a_result_when_the_real_server_revokes_the_node_at_the_gate()
 {
    run_gate_fault(GateFault::RevokeNode).await;
}

const LATE_NODE_ID: &str = "node-late-report";
const LATE_REQUEST_ID: &str = "req-late-report";

struct LateReportHook {
    upstream: u16,
    data_dir: PathBuf,
    cancel_before_expiry: bool,
    armed: bool,
    seen: Vec<String>,
    report_responses: Vec<(u16, Value)>,
    heartbeat_responses: Vec<(&'static str, u16, Value)>,
    mismatch_responses: Vec<(String, u16, &'static str, Value)>,
}

async fn send_upstream(
    upstream: u16,
    method: Method,
    path: &str,
    headers: &http::HeaderMap,
    body: Bytes,
) -> (u16, Bytes) {
    let resp = forward(upstream, method, path, headers, body).await;
    let status = resp.status().as_u16();
    let raw = resp
        .into_body()
        .collect()
        .await
        .expect("upstream body")
        .to_bytes();
    (status, raw)
}

fn json_headers(auth: Option<&http::HeaderValue>) -> http::HeaderMap {
    let mut map = http::HeaderMap::new();
    map.insert(
        http::header::CONTENT_TYPE,
        http::HeaderValue::from_static("application/json"),
    );
    if let Some(value) = auth {
        map.insert(http::header::AUTHORIZATION, value.clone());
    }
    map
}

async fn cancel_and_expire_before_report(
    hook: &Arc<Mutex<LateReportHook>>,
    path: &str,
    headers: &http::HeaderMap,
    body: &Bytes,
) {
    let (upstream, data_dir, cancel) = {
        let h = hook.lock().expect("late hook");
        (h.upstream, h.data_dir.clone(), h.cancel_before_expiry)
    };
    let segs: Vec<&str> = path
        .trim_start_matches("/api/qa-node/jobs/")
        .split('/')
        .collect();
    let (request_id, platform, attempt) = (segs[0], segs[1], segs[2]);
    if cancel {
        let user_auth: http::HeaderValue = format!("Bearer {TEST_TOKEN}")
            .parse()
            .expect("user auth header");
        let (st, raw) = send_upstream(
            upstream,
            Method::POST,
            &format!("/api/qa/requests/{request_id}/jobs/{platform}/{attempt}/cancel"),
            &json_headers(Some(&user_auth)),
            Bytes::from_static(b"{}"),
        )
        .await;
        assert_eq!(
            st,
            200,
            "user cancel of the running attempt: {}",
            String::from_utf8_lossy(&raw)
        );
    }
    expire_running_qa_leases(&data_dir);
    let report: Value = serde_json::from_slice(body).expect("report body json");
    let lease_id = report["leaseId"].as_str().expect("report leaseId");
    let node_headers = json_headers(headers.get(http::header::AUTHORIZATION));
    let probes = [
        (
            "jobs",
            format!("/api/qa-node/jobs/{request_id}/{platform}/{attempt}/heartbeat"),
            serde_json::json!({ "leaseId": lease_id }),
        ),
        (
            "flat",
            "/api/qa-node/heartbeat".to_string(),
            serde_json::json!({
                "requestId": request_id,
                "platform": platform,
                "attempt": attempt.parse::<i64>().expect("attempt number"),
                "leaseId": lease_id,
            }),
        ),
    ];
    for (route, probe_path, probe_body) in probes {
        let (st, raw) = send_upstream(
            upstream,
            Method::POST,
            &probe_path,
            &node_headers,
            Bytes::from(probe_body.to_string()),
        )
        .await;
        let parsed = serde_json::from_slice(&raw).unwrap_or(Value::Null);
        hook.lock()
            .expect("late hook")
            .heartbeat_responses
            .push((route, st, parsed));
    }
    send_mismatch_probes(hook, upstream, &node_headers, request_id, &report).await;
}

async fn send_mismatch_probes(
    hook: &Arc<Mutex<LateReportHook>>,
    upstream: u16,
    node_headers: &http::HeaderMap,
    request_id: &str,
    report: &Value,
) {
    let lease_id = report["leaseId"].as_str().expect("report leaseId");
    let install_auth: http::HeaderValue = format!("Bearer {TEST_TOKEN}")
        .parse()
        .expect("install auth header");
    let install_headers = json_headers(Some(&install_auth));
    let jobs = format!("/api/qa-node/jobs/{request_id}/android/1");
    let target = serde_json::json!({
        "requestId": request_id,
        "platform": "android",
        "attempt": 1,
    });
    let cases = [
        (
            "foreign-lease",
            node_headers,
            "lease-not-held",
            None,
            "stale_lease",
        ),
        (
            "bound-other-node",
            node_headers,
            lease_id,
            Some("node-other"),
            "qa_node_identity_mismatch",
        ),
        (
            "install-other-node",
            &install_headers,
            lease_id,
            Some("node-other"),
            "lease_owner_mismatch",
        ),
    ];
    for (case, headers, lid, node, want) in cases {
        let mut report_body = report.clone();
        report_body["leaseId"] = Value::from(lid);
        let mut heartbeat_body = serde_json::json!({ "leaseId": lid });
        if let Some(nid) = node {
            report_body["nodeId"] = Value::from(nid);
            heartbeat_body["nodeId"] = Value::from(nid);
        }
        let mut flat_report = report_body.clone();
        let mut flat_heartbeat = heartbeat_body.clone();
        for (key, value) in target.as_object().expect("target object") {
            flat_report[key] = value.clone();
            flat_heartbeat[key] = value.clone();
        }
        let probes = [
            ("jobs-report", format!("{jobs}/report"), report_body),
            (
                "flat-report",
                "/api/qa-node/report".to_string(),
                flat_report,
            ),
            (
                "jobs-heartbeat",
                format!("{jobs}/heartbeat"),
                heartbeat_body,
            ),
            (
                "flat-heartbeat",
                "/api/qa-node/heartbeat".to_string(),
                flat_heartbeat,
            ),
        ];
        for (route, path, body) in probes {
            let (st, raw) = send_upstream(
                upstream,
                Method::POST,
                &path,
                headers,
                Bytes::from(body.to_string()),
            )
            .await;
            let parsed = serde_json::from_slice(&raw).unwrap_or(Value::Null);
            hook.lock().expect("late hook").mismatch_responses.push((
                format!("{case} {route}"),
                st,
                want,
                parsed,
            ));
        }
    }
}

fn assert_mismatch_probes_carry_no_cancel_flag(hook: &LateReportHook) {
    assert_eq!(hook.mismatch_responses.len(), 12, "{:?}", hook.seen);
    for (label, st, want, body) in &hook.mismatch_responses {
        let want_status = if *want == "stale_lease" { 409 } else { 403 };
        assert_eq!(*st, want_status, "{label}: {body}");
        assert_eq!(body["error"]["code"], *want, "{label}: {body}");
        assert!(
            body["error"].get("cancelRequested").is_none(),
            "{label}: {body}"
        );
    }
}

async fn spawn_late_report_proxy(hook: Arc<Mutex<LateReportHook>>) -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind late proxy");
    let port = listener.local_addr().expect("late proxy addr").port();
    tokio::spawn(async move {
        loop {
            let Ok((stream, _)) = listener.accept().await else {
                return;
            };
            let hook = Arc::clone(&hook);
            tokio::spawn(async move {
                let service = service_fn(move |req: Request<Incoming>| {
                    let hook = Arc::clone(&hook);
                    async move {
                        let method = req.method().clone();
                        let path = req
                            .uri()
                            .path_and_query()
                            .map(|p| p.as_str().to_string())
                            .unwrap_or_default();
                        let headers = req.headers().clone();
                        let body = req
                            .into_body()
                            .collect()
                            .await
                            .map(|b| b.to_bytes())
                            .unwrap_or_default();
                        let is_report = method == Method::POST
                            && path.starts_with("/api/qa-node/jobs/")
                            && path.ends_with("/report");
                        let (upstream, fire) = {
                            let mut h = hook.lock().expect("late hook");
                            h.seen.push(format!("{method} {path}"));
                            let fire = is_report && h.armed;
                            if fire {
                                h.armed = false;
                            }
                            (h.upstream, fire)
                        };
                        if fire {
                            cancel_and_expire_before_report(&hook, &path, &headers, &body).await;
                        }
                        let resp = forward(upstream, method, &path, &headers, body).await;
                        if !is_report {
                            return Ok::<_, std::convert::Infallible>(resp);
                        }
                        let status = resp.status();
                        let raw = resp
                            .into_body()
                            .collect()
                            .await
                            .expect("report body")
                            .to_bytes();
                        hook.lock().expect("late hook").report_responses.push((
                            status.as_u16(),
                            serde_json::from_slice(&raw).unwrap_or(Value::Null),
                        ));
                        Ok(Response::builder()
                            .status(status)
                            .header(http::header::CONTENT_TYPE, "application/json")
                            .body(Full::new(raw))
                            .expect("report response"))
                    }
                });
                let _ = hyper::server::conn::http1::Builder::new()
                    .serve_connection(TokioIo::new(stream), service)
                    .await;
            });
        }
    });
    port
}

struct LateReportRun {
    hook: Arc<Mutex<LateReportHook>>,
    node: Arc<NodeHost>,
    out: std::process::Output,
    attempt: Value,
    _server: ChildServer,
}

async fn run_late_report(tag: &str, cancel_before_expiry: bool) -> LateReportRun {
    let server = ChildServer::start(tag, false).await;
    let node = Arc::new(NodeHost::new(&server.root));
    let hook = Arc::new(Mutex::new(LateReportHook {
        upstream: server.port,
        data_dir: server.root.join("data"),
        cancel_before_expiry,
        armed: false,
        seen: Vec::new(),
        report_responses: Vec::new(),
        heartbeat_responses: Vec::new(),
        mismatch_responses: Vec::new(),
    }));
    let proxy_port = spawn_late_report_proxy(Arc::clone(&hook)).await;
    let repo_dir = server.root.join("late-repo");
    fs::create_dir_all(&repo_dir).expect("mkdir late repo");
    let (st, project) = server
        .send(
            Method::POST,
            "/api/projects",
            Some(TEST_TOKEN),
            Some(serde_json::json!({
                "name": "LateReportRepo",
                "path": repo_dir.display().to_string()
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "project: {project}");
    let project_id = project["project"]["id"]
        .as_str()
        .expect("project id")
        .to_string();
    let code = server.issue_pair_code(LATE_NODE_ID, &project_id).await;
    let url = format!("http://127.0.0.1:{proxy_port}");
    let paired = {
        let node = Arc::clone(&node);
        let project_id = project_id.clone();
        tokio::task::spawn_blocking(move || {
            node.run(&[
                "pair",
                "--url",
                &url,
                "--code",
                &code,
                "--node-id",
                LATE_NODE_ID,
                "--config",
                &node.config(),
                "--platform",
                "android",
                "--project-id",
                &project_id,
            ])
        })
        .await
        .expect("pair task")
    };
    assert!(paired.status.success(), "pair: {}", describe(&paired));
    let registered = run_node_once_blocking(&node).await;
    assert!(
        registered.status.success(),
        "register: {}",
        describe(&registered)
    );
    let (st, created) = server
        .send(
            Method::POST,
            "/api/qa/requests",
            Some(TEST_TOKEN),
            Some(serde_json::json!({
                "requestId": LATE_REQUEST_ID,
                "projectId": project_id,
                "afRun": "run-late-report",
                "cardKey": "card:late-report",
                "commitSha": COMMIT_SHA,
                "suiteId": "smoke",
                "suiteVersion": "1",
                "requiredPlatforms": ["android"]
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "request: {created}");
    let (st, approved) = server
        .send(
            Method::POST,
            &format!("/api/qa/requests/{LATE_REQUEST_ID}/approve"),
            Some(TEST_TOKEN),
            Some(serde_json::json!({})),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "approve: {approved}");
    {
        let mut h = hook.lock().expect("late hook");
        h.armed = true;
        h.seen.clear();
    }
    let out = run_node_once_blocking(&node).await;
    let (st, request) = server
        .send(
            Method::GET,
            &format!("/api/qa/requests/{LATE_REQUEST_ID}"),
            Some(TEST_TOKEN),
            None,
        )
        .await;
    assert_eq!(st, StatusCode::OK, "request: {request}");
    LateReportRun {
        hook,
        node,
        out,
        attempt: request["attempts"][0].clone(),
        _server: server,
    }
}

fn late_journal_entries(node: &NodeHost) -> Vec<Value> {
    fs::read_dir(node.dir.join("journal"))
        .expect("journal dir")
        .filter_map(|e| fs::read_to_string(e.ok()?.path()).ok())
        .filter_map(|raw| serde_json::from_str(&raw).ok())
        .collect()
}

#[tokio::test]
async fn real_node_acks_a_user_cancel_when_the_real_server_rejects_its_late_report_as_stale() {
    let run = run_late_report("late-report-cancel", true).await;
    assert!(run.out.status.success(), "node: {}", describe(&run.out));
    let stdout: Value = serde_json::from_slice(&run.out.stdout).unwrap_or(Value::Null);
    assert_eq!(stdout["outcome"], "cancelled", "{}", describe(&run.out));

    let hook = run.hook.lock().expect("late hook");
    assert_eq!(
        hook.report_responses.len(),
        1,
        "one report: {:?}",
        hook.seen
    );
    let (status, body) = &hook.report_responses[0];
    assert_eq!(*status, 409, "report response: {body}");
    assert_eq!(body["error"]["code"], "stale_lease", "{body}");
    assert_eq!(body["error"]["cancelRequested"], true, "{body}");
    for (route, st, body) in &hook.heartbeat_responses {
        assert_eq!(*st, 409, "{route} heartbeat: {body}");
        assert_eq!(body["error"]["code"], "stale_lease", "{route}: {body}");
        assert_eq!(body["error"]["cancelRequested"], true, "{route}: {body}");
    }
    assert_eq!(hook.heartbeat_responses.len(), 2);
    assert_mismatch_probes_carry_no_cancel_flag(&hook);
    let report_idx = hook
        .seen
        .iter()
        .position(|r| r.ends_with("/report"))
        .expect("report sent");
    let acks: Vec<usize> = hook
        .seen
        .iter()
        .enumerate()
        .filter(|(_, r)| r.ends_with("/cancel-ack"))
        .map(|(i, _)| i)
        .collect();
    assert_eq!(acks.len(), 1, "one cancel-ack: {:?}", hook.seen);
    assert!(
        acks[0] > report_idx,
        "ack follows the report: {:?}",
        hook.seen
    );
    drop(hook);

    assert_eq!(run.attempt["state"], "cancelled", "attempt {}", run.attempt);
    assert!(
        run.attempt["verdict"].is_null(),
        "no node result is recorded: {}",
        run.attempt
    );
    assert!(
        run.attempt["cancelRequestedAt"].is_string(),
        "{}",
        run.attempt
    );

    let entries = late_journal_entries(&run.node);
    assert_eq!(entries.len(), 1, "journal {entries:?}");
    assert_eq!(
        (&entries[0]["state"], &entries[0]["outcome"]),
        (&Value::from("completed"), &Value::from("cancelled")),
        "journal {entries:?}"
    );
}

#[tokio::test]
async fn real_node_leaves_a_late_report_unknown_when_no_cancel_was_requested() {
    let run = run_late_report("late-report-plain", false).await;
    assert!(run.out.status.success(), "node: {}", describe(&run.out));

    let hook = run.hook.lock().expect("late hook");
    assert_eq!(
        hook.report_responses.len(),
        1,
        "one report: {:?}",
        hook.seen
    );
    let (status, body) = &hook.report_responses[0];
    assert_eq!(*status, 409, "report response: {body}");
    assert_eq!(body["error"]["code"], "stale_lease", "{body}");
    assert!(
        body["error"].get("cancelRequested").is_none(),
        "no cancel flag without a cancel request: {body}"
    );
    for (route, st, body) in &hook.heartbeat_responses {
        assert_eq!(*st, 409, "{route} heartbeat: {body}");
        assert_eq!(body["error"]["code"], "stale_lease", "{route}: {body}");
        assert!(
            body["error"].get("cancelRequested").is_none(),
            "{route}: {body}"
        );
    }
    assert_eq!(hook.heartbeat_responses.len(), 2);
    assert_mismatch_probes_carry_no_cancel_flag(&hook);
    assert!(
        !hook.seen.iter().any(|r| r.ends_with("/cancel-ack")),
        "no cancel-ack without a cancel request: {:?}",
        hook.seen
    );
    drop(hook);

    assert_eq!(
        (
            &run.attempt["state"],
            &run.attempt["verdict"],
            &run.attempt["code"],
            &run.attempt["cancelRequestedAt"]
        ),
        (
            &Value::from("unknown"),
            &Value::from("unknown"),
            &Value::from("lease_expired"),
            &Value::Null
        ),
        "attempt {}",
        run.attempt
    );
    let entries = late_journal_entries(&run.node);
    assert_eq!(entries.len(), 1, "journal {entries:?}");
    assert_eq!(
        (&entries[0]["state"], &entries[0]["outcome"]),
        (&Value::from("completed"), &Value::from("report_terminal")),
        "journal {entries:?}"
    );
}

enum RestartProxyFault {
    PauseAfterStartedAndHoldGate {
        started_forwarded: Option<oneshot::Sender<()>>,
        release_started: Option<oneshot::Receiver<()>>,
    },
    HoldGateHeartbeat {
        reached: Option<oneshot::Sender<()>>,
    },
    HoldReportBeforeForward {
        reached: Option<oneshot::Sender<()>>,
    },
    HoldReportAfterCommit {
        committed: Option<oneshot::Sender<()>>,
    },
}

struct RestartProxyState {
    upstream: u16,
    fault: Option<RestartProxyFault>,
    release_holds: Arc<Notify>,
    seen: Vec<String>,
    forwarded_reports: usize,
    upstream_report_statuses: Vec<u16>,
}

struct RestartProxy {
    port: u16,
    state: Arc<Mutex<RestartProxyState>>,
    release_holds: Arc<Notify>,
    accept_task: tokio::task::JoinHandle<()>,
}

impl RestartProxy {
    async fn start(upstream: u16) -> Self {
        let release_holds = Arc::new(Notify::new());
        let state = Arc::new(Mutex::new(RestartProxyState {
            upstream,
            fault: None,
            release_holds: Arc::clone(&release_holds),
            seen: Vec::new(),
            forwarded_reports: 0,
            upstream_report_statuses: Vec::new(),
        }));
        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind restart proxy");
        let port = listener.local_addr().expect("restart proxy addr").port();
        let state_for_accept = Arc::clone(&state);
        let accept_task = tokio::spawn(async move {
            loop {
                let Ok((stream, _)) = listener.accept().await else {
                    return;
                };
                let state = Arc::clone(&state_for_accept);
                tokio::spawn(async move {
                    let service = service_fn(move |req: Request<Incoming>| {
                        let state = Arc::clone(&state);
                        async move {
                            let method = req.method().clone();
                            let path = req
                                .uri()
                                .path_and_query()
                                .map(|p| p.as_str().to_string())
                                .unwrap_or_default();
                            let headers = req.headers().clone();
                            let body = req
                                .into_body()
                                .collect()
                                .await
                                .map(|b| b.to_bytes())
                                .unwrap_or_default();
                            let is_started = method == Method::POST
                                && path.starts_with("/api/qa-node/jobs/")
                                && path.ends_with("/started");
                            let is_heartbeat = method == Method::POST
                                && path.starts_with("/api/qa-node/jobs/")
                                && path.ends_with("/heartbeat");
                            let is_report = method == Method::POST
                                && path.starts_with("/api/qa-node/jobs/")
                                && path.ends_with("/report");

                            enum Action {
                                PassThrough,
                                PauseAfterStarted {
                                    forwarded: oneshot::Sender<()>,
                                    release: oneshot::Receiver<()>,
                                },
                                HoldBeforeForward {
                                    reached: Option<oneshot::Sender<()>>,
                                },
                                HoldAfterCommit {
                                    committed: oneshot::Sender<()>,
                                },
                            }

                            let (upstream, release_holds, action) = {
                                let mut guard = state.lock().expect("restart proxy state");
                                guard.seen.push(format!("{method} {path}"));
                                let action = match guard.fault.as_mut() {
                                    Some(RestartProxyFault::PauseAfterStartedAndHoldGate {
                                        started_forwarded,
                                        release_started,
                                    }) if is_started => {
                                        match (started_forwarded.take(), release_started.take()) {
                                            (Some(forwarded), Some(release)) => {
                                                Action::PauseAfterStarted { forwarded, release }
                                            }
                                            _ => Action::PassThrough,
                                        }
                                    }
                                    Some(RestartProxyFault::PauseAfterStartedAndHoldGate {
                                        ..
                                    }) if is_heartbeat => {
                                        Action::HoldBeforeForward { reached: None }
                                    }
                                    Some(RestartProxyFault::HoldGateHeartbeat { reached })
                                        if is_heartbeat =>
                                    {
                                        Action::HoldBeforeForward {
                                            reached: reached.take(),
                                        }
                                    }
                                    Some(RestartProxyFault::HoldReportBeforeForward {
                                        reached,
                                    }) if is_report => Action::HoldBeforeForward {
                                        reached: reached.take(),
                                    },
                                    Some(RestartProxyFault::HoldReportAfterCommit {
                                        committed,
                                    }) if is_report => match committed.take() {
                                        Some(committed) => Action::HoldAfterCommit { committed },
                                        None => Action::PassThrough,
                                    },
                                    _ => Action::PassThrough,
                                };
                                (guard.upstream, Arc::clone(&guard.release_holds), action)
                            };

                            let resp = match action {
                                Action::PassThrough => {
                                    let resp =
                                        forward(upstream, method, &path, &headers, body).await;
                                    if is_report {
                                        let mut guard = state.lock().expect("restart proxy state");
                                        guard.forwarded_reports += 1;
                                        guard.upstream_report_statuses.push(resp.status().as_u16());
                                    }
                                    resp
                                }
                                Action::PauseAfterStarted { forwarded, release } => {
                                    let resp =
                                        forward(upstream, method, &path, &headers, body).await;
                                    assert_eq!(resp.status(), StatusCode::OK, "started response");
                                    let _ = forwarded.send(());
                                    let _ = release.await;
                                    resp
                                }
                                Action::HoldBeforeForward { reached } => {
                                    if let Some(tx) = reached {
                                        let _ = tx.send(());
                                    }
                                    release_holds.notified().await;
                                    Response::builder()
                                        .status(StatusCode::SERVICE_UNAVAILABLE)
                                        .body(Full::new(Bytes::new()))
                                        .expect("held response")
                                }
                                Action::HoldAfterCommit { committed } => {
                                    let resp =
                                        forward(upstream, method, &path, &headers, body).await;
                                    assert_eq!(resp.status(), StatusCode::OK, "committed report");
                                    {
                                        let mut guard = state.lock().expect("restart proxy state");
                                        guard.forwarded_reports += 1;
                                        guard.upstream_report_statuses.push(resp.status().as_u16());
                                    }
                                    let _ = committed.send(());
                                    release_holds.notified().await;
                                    resp
                                }
                            };
                            Ok::<_, std::convert::Infallible>(resp)
                        }
                    });
                    let _ = hyper::server::conn::http1::Builder::new()
                        .serve_connection(TokioIo::new(stream), service)
                        .await;
                });
            }
        });
        Self {
            port,
            state,
            release_holds,
            accept_task,
        }
    }

    fn set_fault(&self, fault: Option<RestartProxyFault>) {
        let mut guard = self.state.lock().expect("restart proxy state");
        guard.fault = fault;
        guard.seen.clear();
        guard.forwarded_reports = 0;
        guard.upstream_report_statuses.clear();
    }

    fn clear_fault_and_release(&self) {
        let mut guard = self.state.lock().expect("restart proxy state");
        guard.fault = None;
        drop(guard);
        self.release_holds.notify_waiters();
    }

    fn snapshot(&self) -> (Vec<String>, usize, Vec<u16>) {
        let guard = self.state.lock().expect("restart proxy state");
        (
            guard.seen.clone(),
            guard.forwarded_reports,
            guard.upstream_report_statuses.clone(),
        )
    }
}

impl Drop for RestartProxy {
    fn drop(&mut self) {
        self.release_holds.notify_waiters();
        self.accept_task.abort();
    }
}

fn journal_entry_path(journal_dir: &Path, request_id: &str) -> PathBuf {
    journal_dir.join(format!("{request_id}__android__1.json"))
}

fn read_journal_entry(journal_dir: &Path, request_id: &str) -> Option<Value> {
    let raw = fs::read_to_string(journal_entry_path(journal_dir, request_id)).ok()?;
    serde_json::from_str(&raw).ok()
}

fn count_qa_attempt_rows(data_dir: &Path, request_id: &str) -> i64 {
    let db = DeskDb::open(
        &data_dir.join("agentflow.db"),
        Some(&af_desk_db::test_support::migrations_dir()),
    )
    .expect("open server db");
    let count = db
        .with_conn(|conn| {
            Ok(conn.query_row(
                "SELECT COUNT(*) FROM qa_attempts WHERE request_id = ?1",
                [request_id],
                |row| row.get::<_, i64>(0),
            )?)
        })
        .expect("count qa_attempts");
    db.close().expect("close server db");
    count
}

fn qa_result_events_for_request(data_dir: &Path, request_id: &str) -> Vec<Value> {
    let db = DeskDb::open(
        &data_dir.join("agentflow.db"),
        Some(&af_desk_db::test_support::migrations_dir()),
    )
    .expect("open server db");
    let events = db
        .with_conn(|conn| {
            let mut stmt = conn.prepare("SELECT payload FROM events WHERE type = 'qa.result'")?;
            let rows = stmt.query_map([], |row| row.get::<_, String>(0))?;
            let mut matched = Vec::new();
            for row in rows {
                let raw = row?;
                if let Ok(val) = serde_json::from_str::<Value>(&raw)
                    && val["requestId"].as_str() == Some(request_id)
                {
                    matched.push(val);
                }
            }
            Ok(matched)
        })
        .expect("query qa.result events");
    db.close().expect("close server db");
    events
}

#[cfg(unix)]
fn probe_kill_zero(target: &str) -> bool {
    for kill_bin in ["/bin/kill", "/usr/bin/kill"] {
        match Command::new(kill_bin)
            .args(["-0", "--", target])
            .env("LC_ALL", "C")
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .output()
        {
            Ok(out) => {
                if out.status.success() {
                    return true;
                }
                let stderr = String::from_utf8_lossy(&out.stderr).to_ascii_lowercase();
                return stderr.contains("operation not permitted") || stderr.contains("eperm");
            }
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => continue,
            Err(_) => return false,
        }
    }
    false
}

#[cfg(unix)]
fn is_process_group_alive(pgid: u32) -> bool {
    if pgid <= 1 || pgid == std::process::id() {
        return false;
    }
    probe_kill_zero(&format!("-{pgid}"))
}

#[cfg(not(unix))]
fn is_process_group_alive(_pgid: u32) -> bool {
    false
}

#[cfg(unix)]
fn is_pid_alive(pid: u32) -> bool {
    if pid <= 1 || pid == std::process::id() {
        return false;
    }
    probe_kill_zero(&pid.to_string())
}

#[cfg(not(unix))]
fn is_pid_alive(_pid: u32) -> bool {
    false
}

async fn setup_paired_restart_node(
    tag: &str,
    plan_id: &str,
) -> (ChildServer, RestartProxy, Arc<NodeHost>) {
    let server = ChildServer::start(tag, false).await;
    let node = Arc::new(NodeHost::new(&server.root));
    let proxy = RestartProxy::start(server.port).await;
    let code = server
        .issue_pair_code(RESTART_NODE_ID, RESTART_PROJECT_ID)
        .await;
    let url = format!("http://127.0.0.1:{}", proxy.port);
    let paired = {
        let node = Arc::clone(&node);
        tokio::task::spawn_blocking(move || {
            node.run(&[
                "pair",
                "--url",
                &url,
                "--code",
                &code,
                "--node-id",
                RESTART_NODE_ID,
                "--config",
                &node.config(),
                "--platform",
                "android",
                "--project-id",
                RESTART_PROJECT_ID,
            ])
        })
        .await
        .expect("pair task")
    };
    assert!(paired.status.success(), "pair: {}", describe(&paired));
    let registered = {
        let node = Arc::clone(&node);
        tokio::task::spawn_blocking(move || node.run_once())
            .await
            .expect("register task")
    };
    assert!(
        registered.status.success(),
        "register: {}",
        describe(&registered)
    );
    server.dispatch_oncall_repro(plan_id, RESTART_PROJECT_ID, RESTART_NODE_ID);
    (server, proxy, node)
}

async fn run_node_once_blocking(node: &Arc<NodeHost>) -> std::process::Output {
    let node = Arc::clone(node);
    tokio::task::spawn_blocking(move || node.run_once())
        .await
        .expect("run_once task")
}

async fn wait_for_file(path: &Path, timeout: Duration) -> String {
    let deadline = tokio::time::Instant::now() + timeout;
    while tokio::time::Instant::now() < deadline {
        if let Ok(contents) = fs::read_to_string(path) {
            return contents;
        }
        tokio::time::sleep(Duration::from_millis(15)).await;
    }
    panic!("timed out waiting for {}", path.display());
}

#[cfg(unix)]
struct ExpectedReport<'a> {
    verdict: &'a str,
    code: Option<&'a str>,
    failed_step: Option<&'a str>,
    forwarded_reports: usize,
}

#[cfg(unix)]
async fn assert_single_recorded_report(
    server: &ChildServer,
    proxy: &RestartProxy,
    node: &Arc<NodeHost>,
    request_id: &str,
    expected: ExpectedReport<'_>,
) -> Value {
    let journal_dir = node.dir.join("journal");
    let entry = read_journal_entry(&journal_dir, request_id).expect("completed journal");
    assert_eq!(entry["state"], "completed", "journal: {entry}");
    assert_eq!(entry["outcome"], "reported", "journal: {entry}");

    let (seen, forwarded_reports, report_statuses) = proxy.snapshot();
    assert_eq!(
        forwarded_reports, expected.forwarded_reports,
        "seen: {seen:?}"
    );
    assert_eq!(
        report_statuses,
        vec![200; expected.forwarded_reports],
        "seen: {seen:?}"
    );

    let (st, request) = server
        .send(
            Method::GET,
            &format!("/api/qa/requests/{request_id}"),
            Some(TEST_TOKEN),
            None,
        )
        .await;
    assert_eq!(st, StatusCode::OK, "request: {request}");
    assert_eq!(
        request["attempts"].as_array().map(Vec::len),
        Some(1),
        "request: {request}"
    );
    let attempt = request["attempts"][0].clone();
    assert_eq!(attempt["state"], "reported", "attempt: {attempt}");
    assert_eq!(attempt["verdict"], expected.verdict, "attempt: {attempt}");
    if let Some(code) = expected.code {
        assert_eq!(attempt["code"], code, "attempt: {attempt}");
    }
    if let Some(step) = expected.failed_step {
        assert_eq!(attempt["failedStep"], step, "attempt: {attempt}");
    }

    let data_dir = server.root.join("data");
    assert_eq!(count_qa_attempt_rows(&data_dir, request_id), 1);
    let events = qa_result_events_for_request(&data_dir, request_id);
    assert_eq!(events.len(), 1, "events: {events:?}");
    assert_eq!(events[0]["status"], expected.verdict);
    if let Some(code) = expected.code {
        assert_eq!(events[0]["code"], code);
    }

    let follow_up = run_node_once_blocking(node).await;
    assert!(
        follow_up.status.success(),
        "follow-up poll: {}",
        describe(&follow_up)
    );
    let (_, forwarded_after, _) = proxy.snapshot();
    assert_eq!(forwarded_after, expected.forwarded_reports);
    assert_eq!(qa_result_events_for_request(&data_dir, request_id).len(), 1);
    attempt
}

#[cfg(unix)]
#[tokio::test]
async fn real_node_kill_after_starting_restarts_and_records_a_single_interrupted_report() {
    let plan_id = "restart-starting";
    let request_id = format!("oncall-{plan_id}");
    let (server, proxy, node) = setup_paired_restart_node("restart-starting", plan_id).await;
    let touched = node.dir.join("app-qa-touched");
    write_executable(
        &node.dir.join("app-qa"),
        &format!("#!/bin/sh\ntouch '{}'\nsleep 20\n", touched.display()),
    );

    let (started_tx, started_rx) = oneshot::channel();
    let (release_tx, release_rx) = oneshot::channel();
    proxy.set_fault(Some(RestartProxyFault::PauseAfterStartedAndHoldGate {
        started_forwarded: Some(started_tx),
        release_started: Some(release_rx),
    }));

    let child = node.spawn_run_once("starting-first");
    tokio::time::timeout(Duration::from_secs(10), started_rx)
        .await
        .expect("started request reached proxy")
        .expect("started signal");

    let journal_dir = node.dir.join("journal");
    let request_id_for_watch = request_id.clone();
    let journal_dir_for_watch = journal_dir.clone();
    let killed_state = tokio::task::spawn_blocking(move || {
        let mut child = child;
        let _ = release_tx.send(());
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        while std::time::Instant::now() < deadline {
            if let Some(entry) = read_journal_entry(&journal_dir_for_watch, &request_id_for_watch) {
                let state = entry["state"].as_str().unwrap_or_default().to_string();
                if state != "reserved" {
                    child.kill_and_wait();
                    return read_journal_entry(&journal_dir_for_watch, &request_id_for_watch)
                        .and_then(|e| e["state"].as_str().map(str::to_string))
                        .unwrap_or(state);
                }
            }
            std::thread::sleep(Duration::from_micros(100));
        }
        child.kill_and_wait();
        panic!("journal never left reserved state");
    })
    .await
    .expect("watch starting task");

    assert_eq!(
        killed_state, "starting",
        "qa-node must be killed right after journaling Starting"
    );
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(
        !touched.exists(),
        "app-qa must never run when qa-node dies in Starting"
    );
    let data_dir = server.root.join("data");
    assert_eq!(
        qa_result_events_for_request(&data_dir, &request_id).len(),
        0,
        "no report recorded before restart"
    );
    assert_eq!(proxy.snapshot().1, 0);

    proxy.clear_fault_and_release();
    let restarted = run_node_once_blocking(&node).await;
    assert!(
        restarted.status.success(),
        "restart after Starting: {}",
        describe(&restarted)
    );
    let stdout: Value = serde_json::from_slice(&restarted.stdout).unwrap_or(Value::Null);
    assert_eq!(stdout["outcome"], "idle", "{}", describe(&restarted));
    assert!(
        !touched.exists(),
        "app-qa must remain untouched after recovery"
    );
    let (seen, _, _) = proxy.snapshot();
    assert!(
        !seen.iter().any(|req| req.ends_with("/heartbeat")),
        "Starting recovery must not need gate heartbeat: {seen:?}"
    );
    assert_single_recorded_report(
        &server,
        &proxy,
        &node,
        &request_id,
        ExpectedReport {
            verdict: "BLOCKED",
            code: Some("interrupted"),
            failed_step: Some("recovered_interrupted_attempt"),
            forwarded_reports: 1,
        },
    )
    .await;
}

#[cfg(unix)]
#[tokio::test]
async fn real_node_kill_after_gated_restarts_and_records_a_single_interrupted_report() {
    let plan_id = "restart-gated";
    let request_id = format!("oncall-{plan_id}");
    let (server, proxy, node) = setup_paired_restart_node("restart-gated", plan_id).await;
    let touched = node.dir.join("app-qa-touched");
    write_executable(
        &node.dir.join("app-qa"),
        &format!("#!/bin/sh\ntouch '{}'\nsleep 20\n", touched.display()),
    );

    let (reached_tx, reached_rx) = oneshot::channel();
    proxy.set_fault(Some(RestartProxyFault::HoldGateHeartbeat {
        reached: Some(reached_tx),
    }));

    let mut child = node.spawn_run_once("gated-first");
    tokio::time::timeout(Duration::from_secs(10), reached_rx)
        .await
        .expect("gate heartbeat reached proxy")
        .expect("gate heartbeat signal");

    let journal_dir = node.dir.join("journal");
    let gated_entry = read_journal_entry(&journal_dir, &request_id).expect("gated journal");
    assert_eq!(gated_entry["state"], "gated", "journal: {gated_entry}");
    let gate_pgid = u32::try_from(
        gated_entry["process"]["pgid"]
            .as_u64()
            .expect("gated process pgid"),
    )
    .expect("pgid range");

    child.kill_and_wait();
    assert_eq!(proxy.snapshot().1, 0);
    proxy.clear_fault_and_release();

    let restarted = run_node_once_blocking(&node).await;
    assert!(
        restarted.status.success(),
        "restart after Gated: {}",
        describe(&restarted)
    );
    let stdout: Value = serde_json::from_slice(&restarted.stdout).unwrap_or(Value::Null);
    assert_eq!(stdout["outcome"], "idle", "{}", describe(&restarted));
    assert!(
        !is_process_group_alive(gate_pgid),
        "gated process group {gate_pgid} must not remain alive after recovery"
    );
    assert!(
        !touched.exists(),
        "app-qa must never run when killed at gate"
    );
    assert_single_recorded_report(
        &server,
        &proxy,
        &node,
        &request_id,
        ExpectedReport {
            verdict: "BLOCKED",
            code: Some("interrupted"),
            failed_step: Some("recovered_interrupted_attempt"),
            forwarded_reports: 1,
        },
    )
    .await;
}

#[cfg(unix)]
#[tokio::test]
async fn real_node_kill_after_started_reaps_slow_app_qa_group_and_records_a_single_report() {
    let plan_id = "restart-started";
    let request_id = format!("oncall-{plan_id}");
    let (server, proxy, node) = setup_paired_restart_node("restart-started", plan_id).await;
    let ready_tmp = node.dir.join("app-qa-ready.tmp");
    let ready_file = node.dir.join("app-qa-ready");
    write_executable(
        &node.dir.join("app-qa"),
        &format!(
            "#!/bin/sh\npgid=$(ps -o pgid= -p $$ | tr -d ' ')\nsleep 20 </dev/null >/dev/null 2>&1 &\nchild_pid=$!\nprintf '%s %s %s\\n' \"$$\" \"$pgid\" \"$child_pid\" > '{}'\nmv '{}' '{}'\nwait \"$child_pid\"\n",
            ready_tmp.display(),
            ready_tmp.display(),
            ready_file.display(),
        ),
    );
    proxy.set_fault(None);

    let mut child = node.spawn_run_once("started-first");
    let ready_raw = wait_for_file(&ready_file, Duration::from_secs(10)).await;
    let parts: Vec<u32> = ready_raw
        .split_whitespace()
        .map(|s| s.parse::<u32>().expect("pid/pgid integer"))
        .collect();
    assert_eq!(parts.len(), 3, "ready file: {ready_raw:?}");
    let (app_qa_pid, script_pgid, grandchild_pid) = (parts[0], parts[1], parts[2]);

    let journal_dir = node.dir.join("journal");
    let started_entry = read_journal_entry(&journal_dir, &request_id).expect("started journal");
    assert_eq!(
        started_entry["state"], "started",
        "journal: {started_entry}"
    );
    let journal_pgid = u32::try_from(
        started_entry["process"]["pgid"]
            .as_u64()
            .expect("started process pgid"),
    )
    .expect("pgid range");
    assert_eq!(
        journal_pgid, script_pgid,
        "journal pgid must match running app-qa process group"
    );
    assert!(
        is_process_group_alive(journal_pgid),
        "app-qa process group must be alive before killing qa-node"
    );
    assert!(
        is_pid_alive(grandchild_pid),
        "app-qa grandchild must be alive before killing qa-node"
    );

    child.kill_and_wait();

    assert!(
        is_process_group_alive(journal_pgid),
        "orphaned app-qa process group remains alive until restart recovery reaps it"
    );
    assert!(
        is_pid_alive(grandchild_pid),
        "orphaned app-qa grandchild remains alive until restart recovery reaps it"
    );
    let data_dir = server.root.join("data");
    assert_eq!(
        qa_result_events_for_request(&data_dir, &request_id).len(),
        0,
        "no report recorded before restart"
    );
    assert_eq!(proxy.snapshot().1, 0);

    let restarted = run_node_once_blocking(&node).await;
    assert!(
        restarted.status.success(),
        "restart after Started: {}",
        describe(&restarted)
    );
    let stdout: Value = serde_json::from_slice(&restarted.stdout).unwrap_or(Value::Null);
    assert_eq!(stdout["outcome"], "idle", "{}", describe(&restarted));

    assert!(
        !is_process_group_alive(journal_pgid),
        "app-qa process group {journal_pgid} must be reaped after restart"
    );
    assert!(
        !is_pid_alive(app_qa_pid),
        "app-qa process {app_qa_pid} must be reaped after restart"
    );
    assert!(
        !is_pid_alive(grandchild_pid),
        "app-qa grandchild {grandchild_pid} must be reaped after restart"
    );
    assert_single_recorded_report(
        &server,
        &proxy,
        &node,
        &request_id,
        ExpectedReport {
            verdict: "BLOCKED",
            code: Some("interrupted"),
            failed_step: Some("recovered_interrupted_attempt"),
            forwarded_reports: 1,
        },
    )
    .await;
}

#[cfg(unix)]
fn write_slow_reporting_app_qa(node: &NodeHost, plan_id: &str, pgid_file: &Path) {
    node.write_fail_summary_with_report(plan_id, COMMIT_SHA);
    let summary = node.dir.join("summary.json");
    let pgid_tmp = node.dir.join("reporting-pgid.tmp");
    write_executable(
        &node.dir.join("app-qa"),
        &format!(
            "#!/bin/sh\npgid=$(ps -o pgid= -p $$ | tr -d ' ')\nprintf '%s\\n' \"$pgid\" > '{}'\nmv '{}' '{}'\nsleep 0.2\nout=\nwhile [ $# -gt 0 ]; do\n  if [ \"$1\" = --result-json ]; then out=\"$2\"; shift; fi\n  shift\ndone\nprintf '<html><body>fail evidence</body></html>' > \"$(dirname \"$out\")/report.html\"\ncat '{}' > \"$out\"\n",
            pgid_tmp.display(),
            pgid_tmp.display(),
            pgid_file.display(),
            summary.display(),
        ),
    );
}

#[cfg(unix)]
#[tokio::test]
async fn real_node_kill_after_reporting_before_commit_replays_once_on_restart() {
    let plan_id = "restart-reporting-pre";
    let request_id = format!("oncall-{plan_id}");
    let (server, proxy, node) = setup_paired_restart_node("restart-reporting-pre", plan_id).await;
    let pgid_file = node.dir.join("reporting-pgid");
    write_slow_reporting_app_qa(&node, plan_id, &pgid_file);

    let (reached_tx, reached_rx) = oneshot::channel();
    proxy.set_fault(Some(RestartProxyFault::HoldReportBeforeForward {
        reached: Some(reached_tx),
    }));

    let mut child = node.spawn_run_once("reporting-pre-first");
    tokio::time::timeout(Duration::from_secs(10), reached_rx)
        .await
        .expect("report reached proxy")
        .expect("report signal");

    let script_pgid: u32 = fs::read_to_string(&pgid_file)
        .expect("read pgid file")
        .trim()
        .parse()
        .expect("parse pgid");
    assert!(
        !is_process_group_alive(script_pgid),
        "app-qa process group {script_pgid} must already be gone at Reporting"
    );

    let journal_dir = node.dir.join("journal");
    let reporting_entry = read_journal_entry(&journal_dir, &request_id).expect("reporting journal");
    assert_eq!(
        reporting_entry["state"], "reporting",
        "journal: {reporting_entry}"
    );

    let data_dir = server.root.join("data");
    assert_eq!(
        qa_result_events_for_request(&data_dir, &request_id).len(),
        0,
        "report was held before reaching the real server"
    );
    assert_eq!(proxy.snapshot().1, 0);

    child.kill_and_wait();
    proxy.clear_fault_and_release();

    let restarted = run_node_once_blocking(&node).await;
    assert!(
        restarted.status.success(),
        "restart after Reporting (pre-commit): {}",
        describe(&restarted)
    );
    let stdout: Value = serde_json::from_slice(&restarted.stdout).unwrap_or(Value::Null);
    assert_eq!(stdout["outcome"], "idle", "{}", describe(&restarted));
    assert!(!is_process_group_alive(script_pgid));
    assert_single_recorded_report(
        &server,
        &proxy,
        &node,
        &request_id,
        ExpectedReport {
            verdict: "FAIL",
            code: None,
            failed_step: None,
            forwarded_reports: 1,
        },
    )
    .await;
}

#[cfg(unix)]
#[tokio::test]
async fn real_node_kill_after_reporting_after_commit_replays_idempotently_with_single_record() {
    let plan_id = "restart-reporting-post";
    let request_id = format!("oncall-{plan_id}");
    let (server, proxy, node) = setup_paired_restart_node("restart-reporting-post", plan_id).await;
    let pgid_file = node.dir.join("reporting-pgid");
    write_slow_reporting_app_qa(&node, plan_id, &pgid_file);

    let (committed_tx, committed_rx) = oneshot::channel();
    proxy.set_fault(Some(RestartProxyFault::HoldReportAfterCommit {
        committed: Some(committed_tx),
    }));

    let mut child = node.spawn_run_once("reporting-post-first");
    tokio::time::timeout(Duration::from_secs(10), committed_rx)
        .await
        .expect("report committed on real server")
        .expect("commit signal");

    let script_pgid: u32 = fs::read_to_string(&pgid_file)
        .expect("read pgid file")
        .trim()
        .parse()
        .expect("parse pgid");
    assert!(
        !is_process_group_alive(script_pgid),
        "app-qa process group {script_pgid} must already be gone at Reporting"
    );

    let journal_dir = node.dir.join("journal");
    let reporting_entry = read_journal_entry(&journal_dir, &request_id).expect("reporting journal");
    assert_eq!(
        reporting_entry["state"], "reporting",
        "journal must remain Reporting while response is held: {reporting_entry}"
    );

    let (st, before_restart) = server
        .send(
            Method::GET,
            &format!("/api/qa/requests/{request_id}"),
            Some(TEST_TOKEN),
            None,
        )
        .await;
    assert_eq!(st, StatusCode::OK, "before_restart: {before_restart}");
    let first_attempt = &before_restart["attempts"][0];
    assert_eq!(first_attempt["state"], "reported", "{first_attempt}");
    assert_eq!(first_attempt["verdict"], "FAIL", "{first_attempt}");
    let first_updated_at = first_attempt["updatedAt"]
        .as_str()
        .expect("first updatedAt")
        .to_string();
    let first_result_sha = first_attempt["result"]["resultSha256"]
        .as_str()
        .expect("first resultSha256")
        .to_string();
    assert_eq!(first_result_sha.len(), 64, "sha: {first_result_sha}");

    let data_dir = server.root.join("data");
    assert_eq!(
        qa_result_events_for_request(&data_dir, &request_id).len(),
        1
    );

    child.kill_and_wait();
    proxy.clear_fault_and_release();

    let restarted = run_node_once_blocking(&node).await;
    assert!(
        restarted.status.success(),
        "restart after Reporting (post-commit): {}",
        describe(&restarted)
    );
    let stdout: Value = serde_json::from_slice(&restarted.stdout).unwrap_or(Value::Null);
    assert_eq!(stdout["outcome"], "idle", "{}", describe(&restarted));
    assert!(!is_process_group_alive(script_pgid));

    let attempt = assert_single_recorded_report(
        &server,
        &proxy,
        &node,
        &request_id,
        ExpectedReport {
            verdict: "FAIL",
            code: None,
            failed_step: None,
            forwarded_reports: 2,
        },
    )
    .await;
    assert_eq!(
        attempt["updatedAt"], first_updated_at,
        "idempotent replay must not overwrite the recorded attempt: {attempt}"
    );
    assert_eq!(
        attempt["result"]["resultSha256"], first_result_sha,
        "idempotent replay must preserve resultSha256: {attempt}"
    );
}
