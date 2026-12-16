#![forbid(unsafe_code)]

#[path = "support/child_server.rs"]
mod child_server;

use std::fs;
#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};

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

fn qa_node_bin() -> PathBuf {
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
