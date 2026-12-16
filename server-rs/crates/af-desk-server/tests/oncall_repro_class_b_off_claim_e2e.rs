#![forbid(unsafe_code)]

use std::fs;
use std::io::{BufRead, BufReader};
#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::process::{Child, Stdio};
use std::time::Duration;

use af_desk_db::DeskDb;
use af_desk_db::qa_oncall_repro::OncallReproDispatch;
use bytes::Bytes;
use http::{Method, Request, StatusCode};
use http_body_util::{BodyExt, Full};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::TcpStream;

const TEST_TOKEN: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
const NODE_ID: &str = "node-boff";
const PROJECT_ID: &str = "proj-boff";
const PLAN_ID: &str = "plan-boff";

struct ChildServer {
    child: Child,
    port: u16,
    root: PathBuf,
}

impl Drop for ChildServer {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = fs::remove_dir_all(&self.root);
    }
}

impl ChildServer {
    async fn start(tag: &str, class_b_off: bool) -> Self {
        let root =
            std::env::temp_dir().join(format!("af-oncall-boff-{tag}-{}", uuid::Uuid::new_v4()));
        for dir in ["home", "lock", "data"] {
            fs::create_dir_all(root.join(dir)).expect("mkdir");
        }
        let token_path = root.join("token.txt");
        fs::write(&token_path, format!("{TEST_TOKEN}\n")).expect("token");
        #[cfg(unix)]
        fs::set_permissions(&token_path, fs::Permissions::from_mode(0o600)).expect("chmod");
        let stderr = fs::File::create(root.join("server.stderr")).expect("stderr");
        let mut cmd = af_desk_server::git_env::command_std_without_git_env(env!(
            "CARGO_BIN_EXE_af-desk-server"
        ));
        cmd.env(
            "AFDESK_MIGRATIONS_DIR",
            af_desk_db::test_support::migrations_dir(),
        )
        .env("HOME", root.join("home"))
        .env_remove("AFDESK_TEST_PROVIDER_BIN")
        .env_remove("AFDESK_B_OFF");
        if class_b_off {
            cmd.env("AFDESK_B_OFF", "1");
        }
        let mut child = cmd
            .args(["--host", "127.0.0.1", "--port", "0"])
            .args(["--token-file", token_path.to_str().expect("token path")])
            .args(["--lock-home", root.join("lock").to_str().expect("lock")])
            .args(["--data-dir", root.join("data").to_str().expect("data")])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::from(stderr))
            .spawn()
            .expect("spawn server");
        let mut reader = BufReader::new(child.stdout.take().expect("stdout"));
        let mut line = String::new();
        assert!(reader.read_line(&mut line).expect("ready line") > 0);
        let ready: Value = serde_json::from_str(line.trim()).expect("ready json");
        let port = u16::try_from(ready["port"].as_u64().expect("port")).expect("port range");
        std::thread::spawn(move || {
            let _ = std::io::Read::read_to_end(&mut reader, &mut Vec::new());
        });
        let server = Self { child, port, root };
        let deadline = tokio::time::Instant::now() + Duration::from_secs(30);
        while tokio::time::Instant::now() < deadline {
            if server
                .try_send(Method::GET, "/api/health", Some(TEST_TOKEN), None)
                .await
                .is_some_and(|(st, _)| st == StatusCode::OK)
            {
                return server;
            }
            tokio::time::sleep(Duration::from_millis(30)).await;
        }
        panic!("server did not become healthy");
    }

    async fn try_send(
        &self,
        method: Method,
        path: &str,
        token: Option<&str>,
        body: Option<Value>,
    ) -> Option<(StatusCode, Value)> {
        let stream = TcpStream::connect(("127.0.0.1", self.port)).await.ok()?;
        let (mut tx, conn) = hyper::client::conn::http1::handshake(TokioIo::new(stream))
            .await
            .ok()?;
        tokio::spawn(async move {
            let _ = conn.await;
        });
        let bytes = body
            .map(|v| serde_json::to_vec(&v).expect("encode body"))
            .unwrap_or_default();
        let mut req = Request::builder()
            .method(method)
            .uri(path)
            .header("host", format!("127.0.0.1:{}", self.port));
        if let Some(token) = token {
            req = req.header("authorization", format!("Bearer {token}"));
        }
        if !bytes.is_empty() {
            req = req.header("content-type", "application/json");
        }
        let resp = tx
            .send_request(req.body(Full::new(Bytes::from(bytes))).expect("request"))
            .await
            .ok()?;
        let st = resp.status();
        let raw = resp.into_body().collect().await.ok()?.to_bytes();
        Some((st, serde_json::from_slice(&raw).unwrap_or(Value::Null)))
    }

    async fn send(
        &self,
        method: Method,
        path: &str,
        token: Option<&str>,
        body: Option<Value>,
    ) -> (StatusCode, Value) {
        self.try_send(method, path, token, body)
            .await
            .expect("http round trip")
    }

    async fn pair_and_register_node(&self) -> String {
        let (st, issued) = self
            .send(
                Method::POST,
                "/api/network/mobile-pair",
                Some(TEST_TOKEN),
                Some(json!({
                    "scope": "qa:node",
                    "nodeId": NODE_ID,
                    "projectIds": [PROJECT_ID],
                    "platforms": ["android"],
                    "allowLoopback": true
                })),
            )
            .await;
        assert_eq!(st, StatusCode::OK, "qa:node pair: {issued}");
        let (st, exchanged) = self
            .send(
                Method::POST,
                "/api/auth/pair/exchange",
                None,
                Some(json!({
                    "code": issued["code"],
                    "deviceName": NODE_ID,
                    "scope": "qa:node"
                })),
            )
            .await;
        assert_eq!(st, StatusCode::OK, "qa:node exchange: {exchanged}");
        let token = exchanged["sessionToken"]
            .as_str()
            .expect("qa node token")
            .to_string();
        let (st, registered) = self
            .send(
                Method::POST,
                "/api/qa-node/register",
                Some(&token),
                Some(json!({ "simulators": [{ "platform": "android", "udidOrAvd": "emu-boff" }] })),
            )
            .await;
        assert_eq!(st, StatusCode::OK, "qa:node register: {registered}");
        token
    }

    fn dispatch_oncall_repro(&self) {
        let db = DeskDb::open(
            &self.root.join("data").join("agentflow.db"),
            Some(&af_desk_db::test_support::migrations_dir()),
        )
        .expect("open server db");
        db.dispatch_oncall_repro_attempt(&OncallReproDispatch {
            plan_id: PLAN_ID.to_string(),
            project_id: PROJECT_ID.to_string(),
            platform: "android".to_string(),
            commit_sha: "1234567890abcdef1234567890abcdef12345678".to_string(),
            suite_version: "a".repeat(64),
            target_node_id: NODE_ID.to_string(),
            approved_by: "local-human".to_string(),
            approved_by_kind: "desktop_owner".to_string(),
            force_reassign: false,
        })
        .expect("dispatch oncall repro attempt");
        db.close().expect("close server db");
    }
}

async fn claim_once(class_b_off: bool) -> Value {
    let tag = if class_b_off { "off" } else { "on" };
    let server = ChildServer::start(tag, class_b_off).await;
    let token = server.pair_and_register_node().await;
    server.dispatch_oncall_repro();
    let (st, claimed) = server
        .send(
            Method::POST,
            "/api/qa-node/claim",
            Some(&token),
            Some(json!({})),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "claim ({tag}): {claimed}");
    claimed
}

#[tokio::test]
async fn class_b_off_claim_route_hides_oncall_repro_jobs_from_the_target_node() {
    let enabled = claim_once(false).await;
    assert_eq!(
        enabled["job"]["requestId"],
        format!("oncall-{PLAN_ID}"),
        "with Class B on, the target node claims the oncall repro job: {enabled}"
    );

    let disabled = claim_once(true).await;
    assert!(
        disabled["job"].is_null(),
        "AFDESK_B_OFF=1 must add excludeOncallRepro on /api/qa-node/claim: {disabled}"
    );
}
